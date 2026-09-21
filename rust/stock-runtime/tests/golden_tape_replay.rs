//! Golden Decision Tape / replay goldens
//! (`plan/impl/IMP-70-VALIDATION.md` §9~§12, `PLAN.md` S8 §G, `IN-0021`).
//!
//! The rows worth pinning here are the ones a reviewer cannot check by reading:
//! that a causally impossible step cannot be recorded at all, that a comparison
//! locates a divergence at the exact link rather than merely saying "different",
//! that every one of the sixteen axes (fourteen §11 + two IN-0083) reaches the digest, and that
//! the framing cannot be talked into a collision by a value containing a
//! separator.
//!
//! Every digest assertion is a literal computed by this crate and pinned here,
//! so a change to the framing fails loudly instead of quietly renaming every
//! historical replay.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use stock_domain::abi::{ABI_VERSION, SemanticAbiV1};
use stock_domain::time::OrderingKey;
use stock_runtime::error::TapeError;
use stock_runtime::event::EventId;
use stock_runtime::replay::{
    DatasetRestoreDraft, DeterminismVerdict, InputSnapshot, NotComparableReason, ORDERING_RULE_V1,
    REPLAY_HASH_RULE_ID, ReplayHash, ReplayHashDraft, ReplayHashInput, ReplayMode, ReproCapsule,
    ReproCapsuleDraft,
};
use stock_runtime::tape::{
    CapitalOpening, DecisionStep, DecisionTape, NumericDivergenceKind, NumericObservation,
    NumericTolerance, StepItem, StepKind, TerminalAccounting, TerminalAccountingDivergence,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

/// 64 lower-case hex characters, distinguishable at a glance in a failure.
fn hex64(c: char) -> String {
    core::iter::repeat_n(c, 64).collect()
}

fn event(id: &str) -> EventId {
    EventId::new(id).expect("event id")
}

fn ordering(seq: u64, stable: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 2,
        source_seq: seq,
        stable_id: stable.to_string(),
    }
}

fn number(label: &str, raw: i128, scale: u8) -> NumericObservation {
    NumericObservation::new(label, raw, scale).expect("numeric observation")
}

fn item(kind: StepKind, id: &str, fingerprint: &str, seq: u64) -> StepItem {
    StepItem::new(
        kind,
        id,
        fingerprint,
        ordering(seq, &format!("{}-{seq}", kind.code())),
        Vec::new(),
    )
    .expect("step item")
}

fn item_with(
    kind: StepKind,
    id: &str,
    fingerprint: &str,
    seq: u64,
    numeric: Vec<NumericObservation>,
) -> StepItem {
    StepItem::new(
        kind,
        id,
        fingerprint,
        ordering(seq, &format!("{}-{seq}", kind.code())),
        numeric,
    )
    .expect("step item")
}

/// The full causal chain of one decision, links seeded from `base`.
fn full_step(base: u64) -> DecisionStep {
    DecisionStep::new(
        vec![event("fact-a"), event("fact-b")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), base),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), base + 1),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), base + 2),
            item_with(
                StepKind::CapitalDecision,
                "cap-1",
                &hex64('d'),
                base + 3,
                vec![number("reserved", 1_250_000, 2)],
            ),
            item_with(
                StepKind::OrderIntent,
                "ord-1",
                &hex64('e'),
                base + 4,
                vec![number("qty", 10, 0), number("limit_price", 71_500, 0)],
            ),
            item(StepKind::Fill, "fill-1", &hex64('f'), base + 5),
            item(StepKind::PositionMutation, "pos-1", &hex64('0'), base + 6),
            item(StepKind::Outcome, "out-1", &hex64('1'), base + 7),
        ],
    )
    .expect("full step")
}

fn terminal() -> TerminalAccounting {
    TerminalAccounting::new(8_000, 1_000, 1_100, 0, -20, -80, 2).expect("terminal accounting")
}

/// Balances [`terminal`] exactly: 8,000 + 1,000 + 1,100 + 0 - 20 - 80 = 10,000.
fn opening() -> CapitalOpening {
    CapitalOpening::new(10_000, 0, 0, 2).expect("capital opening")
}

/// The opening that balances a terminal accounting whose six axes sum to
/// `total`, with no external flows. Written as a call rather than a literal so
/// each golden states the total it means.
fn opening_of(total: i128) -> CapitalOpening {
    CapitalOpening::new(total, 0, 0, 2).expect("capital opening")
}

fn tape() -> DecisionTape {
    let mut tape = DecisionTape::new();
    tape.push(full_step(10)).expect("push first");
    tape.push(full_step(30)).expect("push second");
    tape.seal(terminal(), &opening()).expect("seal");
    tape
}

fn capsule_draft() -> ReproCapsuleDraft {
    let tape = tape();
    ReproCapsuleDraft {
        release_bundle_id: "bundle-2026-09-21".to_string(),
        trial_spec_hash: hex64('2'),
        package_set_hash: hex64('3'),
        config_hash: hex64('4'),
        dataset_generation_ids: vec!["gen-kr-1".to_string(), "gen-us-1".to_string()],
        dataset_restores: vec![DatasetRestoreDraft {
            generation_id: "gen-kr-1".to_string(),
            location: "archive://lake/canonical/bars/gen-kr-1.tar.zst".to_string(),
            sha256: hex64('5'),
        }],
        input_snapshot: InputSnapshot::Fixed,
        universe_snapshot_id: "universe-2026-09-21".to_string(),
        calendar_revision: "cal-7".to_string(),
        corporate_action_revision: "ca-3".to_string(),
        fill_model_version: "fill.realistic.v1".to_string(),
        cost_model_version: "cost.kr.v2".to_string(),
        seed: 42,
        rng_algorithm_version: "chacha20.v1".to_string(),
        stream_partition_version: "stream.v1".to_string(),
        replay_mode: ReplayMode::Shadow,
        decision_tape_hash: tape.causal_hash(),
        terminal_accounting_hash: terminal().accounting_hash(),
    }
}

fn replay_draft() -> ReplayHashDraft {
    ReplayHashDraft {
        event_tape_ids: vec![event("evt-1"), event("evt-2")],
        semantic_fingerprint: hex64('a'),
        seed: 7,
        rng_algorithm_version: "chacha20.v1".to_string(),
        stream_partition_version: "stream.v1".to_string(),
        ordering_rule: ORDERING_RULE_V1,
        engine_build: "stock-runtime 0.1.0+abc123".to_string(),
        release_bundle_id: Some("bundle-2026-09-21".to_string()),
        numeric_mode: "fixed_i64/scale<=18/half_up".to_string(),
        fill_model_version: "fill.realistic.v1".to_string(),
        cost_model_version: "cost.kr.v2".to_string(),
        corporate_action_revision: "ca-3".to_string(),
        calendar_revision: "cal-7".to_string(),
        initial_account_state_hash: hex64('b'),
        adapter_capability_profile_hash: hex64('c'),
        runtime_config_hash: hex64('d'),
    }
}

fn replay_input(draft: ReplayHashDraft) -> ReplayHashInput {
    ReplayHashInput::try_from(draft).expect("replay hash input")
}

/// The project framing rule, written out here so the assertions below compare
/// two independent implementations rather than one implementation with itself.
fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}

// ── §10 axis 1/2: event count and exact causal order ─────────────────────────

#[test]
fn same_steps_twice_are_byte_identical_and_compare_clean() {
    let left = tape();
    let right = tape();
    assert_eq!(left.causal_hash(), right.causal_hash());
    assert_eq!(left.event_count(), 16);
    assert_eq!(left.step_count(), 2);

    let diff = left.compare(&right, &NumericTolerance::exact());
    assert!(diff.is_identical(), "{diff:?}");
    assert_eq!(diff.event_count_mismatch, None);
    assert_eq!(diff.first_causal_divergence, None);
    assert!(diff.terminal_accounting.is_ok());
}

#[test]
fn causal_hash_depends_on_step_order() {
    let mut forward = DecisionTape::new();
    forward.push(full_step(10)).expect("push");
    forward.push(full_step(30)).expect("push");

    let mut single = DecisionTape::new();
    single.push(full_step(10)).expect("push");

    assert_ne!(forward.causal_hash(), single.causal_hash());
    assert_ne!(forward.causal_hash(), DecisionTape::new().causal_hash());
}

#[test]
fn causal_hash_is_framed_against_market_fact_injection() {
    let injected = DecisionStep::new(
        vec![event("fact-a\nmarket_fact_id=fact-b")],
        vec![item(
            StepKind::CandidateTransition,
            "cand-1",
            &hex64('a'),
            10,
        )],
    )
    .expect("step");
    let split = DecisionStep::new(
        vec![event("fact-a"), event("fact-b")],
        vec![item(
            StepKind::CandidateTransition,
            "cand-1",
            &hex64('a'),
            10,
        )],
    )
    .expect("step");

    let mut left = DecisionTape::new();
    left.push(injected).expect("push");
    let mut right = DecisionTape::new();
    right.push(split).expect("push");

    assert_ne!(left.causal_hash(), right.causal_hash());
}

#[test]
fn fill_without_order_intent_is_refused() {
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 11),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 12),
            item(StepKind::Fill, "fill-1", &hex64('f'), 13),
        ],
    )
    .expect_err("a fill with no order intent must be refused");
    assert_eq!(
        err,
        TapeError::CausalOrder {
            present: "FILL",
            missing: "ORDER_INTENT",
        }
    );
}

#[test]
fn outcome_without_the_required_chain_is_refused() {
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![item(StepKind::Outcome, "out-1", &hex64('1'), 10)],
    )
    .expect_err("an outcome with no decision behind it must be refused");
    assert_eq!(
        err,
        TapeError::CausalOrder {
            present: "OUTCOME",
            missing: "CANDIDATE_TRANSITION",
        }
    );
}

#[test]
fn capital_decision_and_outcome_are_optional_links() {
    // `IMP-70` §6 runs arms with the capital brain out of the loop, and §13
    // leaves an open position without an outcome.
    let step = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 11),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 12),
            item(StepKind::OrderIntent, "ord-1", &hex64('e'), 13),
            item(StepKind::Fill, "fill-1", &hex64('f'), 14),
            item(StepKind::PositionMutation, "pos-1", &hex64('0'), 15),
        ],
    )
    .expect("capital decision and outcome may be absent");
    assert_eq!(step.item_count(), 6);
    assert!(step.item(StepKind::CapitalDecision).is_none());
    assert!(step.item(StepKind::Outcome).is_none());
}

#[test]
fn a_step_whose_links_run_backwards_is_refused() {
    // `GPT-AUTO-CHECK-0019` P0-2: presence alone is not the causal chain. A
    // scenario revision processed *before* the candidate transition it revises
    // is a run this engine could not have produced.
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 20),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 10),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 30),
        ],
    )
    .expect_err("a link that goes backwards inside one step");
    assert_eq!(
        err,
        TapeError::StepOrderingRegression {
            earlier: "CANDIDATE_TRANSITION",
            later: "SCENARIO_REVISION",
        }
    );

    // Equality is refused too: two links at one causal position is an
    // ambiguity, not an order. The keys must be *identical*, so they are built
    // directly rather than through the seq-derived fixture.
    let same_key = |kind: StepKind, id: &str, fingerprint: &str| {
        StepItem::new(
            kind,
            id,
            fingerprint,
            ordering(20, "one-position"),
            Vec::new(),
        )
        .expect("step item")
    };
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            same_key(StepKind::CandidateTransition, "cand-1", &hex64('a')),
            same_key(StepKind::ScenarioRevision, "scn-1", &hex64('b')),
        ],
    )
    .expect_err("two links on one causal position");
    assert_eq!(
        err,
        TapeError::StepOrderingRegression {
            earlier: "CANDIDATE_TRANSITION",
            later: "SCENARIO_REVISION",
        }
    );

    // The regression is judged on the whole key, not on the delivery sequence
    // alone: a later link that ties on `engine_delivery_seq` but sorts earlier
    // on the `stable_id` tie-break still runs backwards.
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            StepItem::new(
                StepKind::CandidateTransition,
                "cand-1",
                hex64('a'),
                ordering(20, "s-b"),
                Vec::new(),
            )
            .expect("step item"),
            StepItem::new(
                StepKind::ScenarioRevision,
                "scn-1",
                hex64('b'),
                ordering(20, "s-a"),
                Vec::new(),
            )
            .expect("step item"),
        ],
    )
    .expect_err("tie-break runs backwards");
    assert_eq!(
        err,
        TapeError::StepOrderingRegression {
            earlier: "CANDIDATE_TRANSITION",
            later: "SCENARIO_REVISION",
        }
    );

    // Skipped optional links do not create a false regression: the comparison
    // is against the previous *present* link.
    DecisionStep::new(
        vec![event("fact-a")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 11),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 12),
            item(StepKind::OrderIntent, "ord-1", &hex64('e'), 13),
            item(StepKind::Fill, "fill-1", &hex64('f'), 14),
            item(StepKind::PositionMutation, "pos-1", &hex64('0'), 15),
        ],
    )
    .expect("a skipped capital decision is not a regression");

    // Several market facts may share a delivery position: they are inputs, not
    // links, and are deliberately not order-checked.
    DecisionStep::new(
        vec![event("fact-z"), event("fact-a"), event("fact-m")],
        vec![item(
            StepKind::CandidateTransition,
            "cand-1",
            &hex64('a'),
            10,
        )],
    )
    .expect("market fact ids carry no order of their own");
}

#[test]
fn a_candidate_only_step_is_valid() {
    let step = DecisionStep::new(
        vec![event("fact-a")],
        vec![item(
            StepKind::CandidateTransition,
            "cand-1",
            &hex64('a'),
            10,
        )],
    )
    .expect("a candidate that went nowhere is a legitimate step");
    assert_eq!(step.item_count(), 1);
}

#[test]
fn empty_and_unsourced_steps_are_refused() {
    assert_eq!(
        DecisionStep::new(vec![event("fact-a")], Vec::new()).expect_err("empty"),
        TapeError::EmptyStep
    );
    let err = DecisionStep::new(
        Vec::new(),
        vec![item(
            StepKind::CandidateTransition,
            "cand-1",
            &hex64('a'),
            10,
        )],
    )
    .expect_err("no market fact");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "decision_step.market_fact_ids"),
        "got {err}"
    );
}

#[test]
fn duplicate_step_kind_is_refused() {
    let err = DecisionStep::new(
        vec![event("fact-a")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
            item(StepKind::CandidateTransition, "cand-2", &hex64('b'), 11),
        ],
    )
    .expect_err("two candidate transitions in one step");
    assert_eq!(err, TapeError::DuplicateStepKind("CANDIDATE_TRANSITION"));
}

#[test]
fn step_item_refuses_blank_id_bad_fingerprint_and_duplicate_label() {
    let err = StepItem::new(
        StepKind::Fill,
        "   ",
        hex64('a'),
        ordering(1, "s"),
        Vec::new(),
    )
    .expect_err("blank id");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "step_item.id"),
        "got {err}"
    );

    let err = StepItem::new(
        StepKind::Fill,
        "fill-1",
        "ABCD",
        ordering(1, "s"),
        Vec::new(),
    )
    .expect_err("short, upper-case fingerprint");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "step_item.semantic_fingerprint"),
        "got {err}"
    );

    let err = StepItem::new(
        StepKind::Fill,
        "fill-1",
        hex64('a'),
        OrderingKey {
            engine_delivery_seq: 1,
            priority_class: 2,
            source_seq: 1,
            stable_id: "  ".to_string(),
        },
        Vec::new(),
    )
    .expect_err("blank stable id");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "step_item.ordering.stable_id"),
        "got {err}"
    );

    let err = StepItem::new(
        StepKind::Fill,
        "fill-1",
        hex64('a'),
        ordering(1, "s"),
        vec![number("qty", 1, 0), number("qty", 2, 0)],
    )
    .expect_err("duplicate numeric label");
    assert_eq!(err, TapeError::DuplicateNumericLabel("qty".to_string()));

    assert_eq!(
        NumericObservation::new("qty", 1, 19).expect_err("scale above MAX_SCALE"),
        TapeError::InvalidField {
            field: "numeric.scale".to_string(),
            reason: "must be at most stock_domain::numeric::MAX_SCALE".to_string(),
        }
    );
}

// ── §10: append-only ordering (IN-0021) ──────────────────────────────────────

#[test]
fn ordering_key_regression_push_is_refused() {
    let mut tape = DecisionTape::new();
    tape.push(full_step(30)).expect("push later step first");
    let err = tape
        .push(full_step(10))
        .expect_err("a step that goes backwards in ordering key");
    match err {
        TapeError::OrderingRegression { previous, pushed } => {
            assert_eq!(previous.engine_delivery_seq, 37);
            assert_eq!(pushed.engine_delivery_seq, 10);
        }
        other => panic!("got {other}"),
    }
    assert_eq!(tape.step_count(), 1, "the refused step must not be kept");
}

#[test]
fn ordering_key_equal_push_is_refused() {
    // Two steps at one causal position is the ambiguity the queue already
    // refuses upstream; a tape may not resolve it by a hidden rule either.
    let mut tape = DecisionTape::new();
    tape.push(full_step(10)).expect("push");
    let overlapping = DecisionStep::new(
        vec![event("fact-a")],
        vec![item(
            StepKind::CandidateTransition,
            "cand-9",
            &hex64('a'),
            17,
        )],
    )
    .expect("step");
    let err = tape.push(overlapping).expect_err("equal ordering key");
    assert!(
        matches!(err, TapeError::OrderingRegression { .. }),
        "got {err}"
    );
}

#[test]
fn a_sealed_tape_takes_no_further_step_or_seal() {
    let mut sealed = tape();
    assert_eq!(
        sealed.push(full_step(50)).expect_err("push after seal"),
        TapeError::Sealed
    );
    assert_eq!(
        sealed
            .seal(terminal(), &opening())
            .expect_err("second seal"),
        TapeError::Sealed
    );
}

// ── §10 axis 3: semantic fingerprint ─────────────────────────────────────────

#[test]
fn fingerprint_change_is_located_exactly() {
    let left = tape();

    let mut right = DecisionTape::new();
    right.push(full_step(10)).expect("push");
    let mutated = DecisionStep::new(
        vec![event("fact-a"), event("fact-b")],
        vec![
            item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 30),
            item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 31),
            item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 32),
            item_with(
                StepKind::CapitalDecision,
                "cap-1",
                &hex64('d'),
                33,
                vec![number("reserved", 1_250_000, 2)],
            ),
            item_with(
                StepKind::OrderIntent,
                "ord-1",
                // Same id, same ordering, same numbers — only the meaning moved.
                &hex64('9'),
                34,
                vec![number("qty", 10, 0), number("limit_price", 71_500, 0)],
            ),
            item(StepKind::Fill, "fill-1", &hex64('f'), 35),
            item(StepKind::PositionMutation, "pos-1", &hex64('0'), 36),
            item(StepKind::Outcome, "out-1", &hex64('1'), 37),
        ],
    )
    .expect("step");
    right.push(mutated).expect("push");
    right.seal(terminal(), &opening()).expect("seal");

    let diff = left.compare(&right, &NumericTolerance::exact());
    assert_eq!(diff.event_count_mismatch, None, "{diff:?}");
    assert_eq!(
        diff.first_causal_divergence, None,
        "a fingerprint move is not a causal move"
    );
    assert_eq!(diff.fingerprint_divergences.len(), 1);
    let divergence = &diff.fingerprint_divergences[0];
    assert_eq!(divergence.step_index, 1);
    assert_eq!(divergence.kind, StepKind::OrderIntent);
    assert_eq!(divergence.left, hex64('e'));
    assert_eq!(divergence.right, hex64('9'));
    assert!(!diff.is_identical());
}

#[test]
fn semantic_fingerprints_are_listed_in_causal_order() {
    let tape = tape();
    let entries = tape.semantic_fingerprints();
    assert_eq!(entries.len(), 16);
    assert_eq!(entries[0].step_index, 0);
    assert_eq!(entries[0].kind, StepKind::CandidateTransition);
    assert_eq!(entries[7].kind, StepKind::Outcome);
    assert_eq!(entries[8].step_index, 1);
    assert_eq!(entries[8].kind, StepKind::CandidateTransition);
}

// ── §10 axis 2: causal shape divergence ──────────────────────────────────────

#[test]
fn a_missing_link_is_reported_as_the_first_causal_divergence() {
    let mut left = DecisionTape::new();
    left.push(full_step(10)).expect("push");

    let mut right = DecisionTape::new();
    right
        .push(
            DecisionStep::new(
                vec![event("fact-a"), event("fact-b")],
                vec![
                    item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
                    item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 11),
                    item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 12),
                    item_with(
                        StepKind::OrderIntent,
                        "ord-1",
                        &hex64('e'),
                        14,
                        vec![number("qty", 10, 0), number("limit_price", 71_500, 0)],
                    ),
                    item(StepKind::Fill, "fill-1", &hex64('f'), 15),
                    item(StepKind::PositionMutation, "pos-1", &hex64('0'), 16),
                    item(StepKind::Outcome, "out-1", &hex64('1'), 17),
                ],
            )
            .expect("step without a capital decision"),
        )
        .expect("push");

    let diff = left.compare(&right, &NumericTolerance::exact());
    assert_eq!(diff.event_count_mismatch, Some((8, 7)));
    assert_eq!(
        diff.first_causal_divergence,
        Some((0, "capital_decision.presence"))
    );
}

#[test]
fn a_different_id_and_a_different_market_fact_are_causal_divergences() {
    let mut left = DecisionTape::new();
    left.push(
        DecisionStep::new(
            vec![event("fact-a")],
            vec![item(
                StepKind::CandidateTransition,
                "cand-1",
                &hex64('a'),
                10,
            )],
        )
        .expect("step"),
    )
    .expect("push");

    let mut right = DecisionTape::new();
    right
        .push(
            DecisionStep::new(
                vec![event("fact-a")],
                vec![item(
                    StepKind::CandidateTransition,
                    "cand-2",
                    &hex64('a'),
                    10,
                )],
            )
            .expect("step"),
        )
        .expect("push");
    assert_eq!(
        left.compare(&right, &NumericTolerance::exact())
            .first_causal_divergence,
        Some((0, "candidate_transition.id"))
    );

    let mut other_fact = DecisionTape::new();
    other_fact
        .push(
            DecisionStep::new(
                vec![event("fact-z")],
                vec![item(
                    StepKind::CandidateTransition,
                    "cand-1",
                    &hex64('a'),
                    10,
                )],
            )
            .expect("step"),
        )
        .expect("push");
    assert_eq!(
        left.compare(&other_fact, &NumericTolerance::exact())
            .first_causal_divergence,
        Some((0, "market_fact_ids"))
    );
}

#[test]
fn a_different_ordering_key_is_a_causal_divergence() {
    let mut left = DecisionTape::new();
    left.push(
        DecisionStep::new(
            vec![event("fact-a")],
            vec![item(
                StepKind::CandidateTransition,
                "cand-1",
                &hex64('a'),
                10,
            )],
        )
        .expect("step"),
    )
    .expect("push");

    let mut right = DecisionTape::new();
    right
        .push(
            DecisionStep::new(
                vec![event("fact-a")],
                vec![item(
                    StepKind::CandidateTransition,
                    "cand-1",
                    &hex64('a'),
                    11,
                )],
            )
            .expect("step"),
        )
        .expect("push");

    assert_eq!(
        left.compare(&right, &NumericTolerance::exact())
            .first_causal_divergence,
        Some((0, "candidate_transition.ordering"))
    );
}

#[test]
fn a_shorter_tape_is_reported_as_a_step_count_divergence() {
    let long = tape();
    let mut short = DecisionTape::new();
    short.push(full_step(10)).expect("push");
    short.seal(terminal(), &opening()).expect("seal");

    let diff = long.compare(&short, &NumericTolerance::exact());
    assert_eq!(diff.event_count_mismatch, Some((16, 8)));
    assert_eq!(diff.first_causal_divergence, Some((1, "step_count")));
    assert!(diff.terminal_accounting.is_ok());
}

#[test]
fn an_earlier_divergence_wins_over_a_length_mismatch() {
    // `GPT-AUTO-CHECK-0019` P1-3: a tape that both diverges at step 0 and stops
    // early must report step 0, not the position where it ran out of steps.
    let mut left = DecisionTape::new();
    left.push(
        DecisionStep::new(
            vec![event("fact-a")],
            vec![item(
                StepKind::CandidateTransition,
                "cand-1",
                &hex64('a'),
                10,
            )],
        )
        .expect("step"),
    )
    .expect("push");
    left.push(
        DecisionStep::new(
            vec![event("fact-b")],
            vec![item(
                StepKind::CandidateTransition,
                "cand-2",
                &hex64('a'),
                20,
            )],
        )
        .expect("step"),
    )
    .expect("push");

    let mut right = DecisionTape::new();
    right
        .push(
            DecisionStep::new(
                vec![event("fact-z")],
                vec![item(
                    StepKind::CandidateTransition,
                    "cand-9",
                    &hex64('a'),
                    10,
                )],
            )
            .expect("step"),
        )
        .expect("push");

    let diff = left.compare(&right, &NumericTolerance::exact());
    assert_eq!(
        diff.first_causal_divergence,
        Some((0, "market_fact_ids")),
        "the earliest real divergence, not the missing tail"
    );
    // The length mismatch is still reported, on its own axis.
    assert_eq!(diff.event_count_mismatch, Some((2, 1)));
    assert!(!diff.is_identical());
}

// ── §10 axis 4: numeric tolerance ────────────────────────────────────────────

/// One-step tapes differing only in the `qty` of the order intent.
fn numeric_pair(
    left_raw: i128,
    left_scale: u8,
    right_raw: i128,
    right_scale: u8,
) -> (DecisionTape, DecisionTape) {
    let build = |raw: i128, scale: u8| {
        let step = DecisionStep::new(
            vec![event("fact-a")],
            vec![
                item(StepKind::CandidateTransition, "cand-1", &hex64('a'), 10),
                item(StepKind::ScenarioRevision, "scn-1", &hex64('b'), 11),
                item(StepKind::EntryPmIntent, "intent-1", &hex64('c'), 12),
                item_with(
                    StepKind::OrderIntent,
                    "ord-1",
                    &hex64('e'),
                    13,
                    vec![number("qty", raw, scale)],
                ),
            ],
        )
        .expect("step");
        let mut tape = DecisionTape::new();
        tape.push(step).expect("push");
        // Both runs are closed: the numeric axis is what these goldens are
        // about, and an unsealed pair would diverge on axis 5 instead.
        tape.seal(terminal(), &opening()).expect("seal");
        tape
    };
    (build(left_raw, left_scale), build(right_raw, right_scale))
}

#[test]
fn numeric_inside_tolerance_is_not_a_divergence() {
    let (left, right) = numeric_pair(1_000, 2, 1_002, 2);
    let tolerance = NumericTolerance::exact()
        .with_label("qty", 2)
        .expect("tolerance");
    let diff = left.compare(&right, &tolerance);
    assert!(diff.numeric_divergences.is_empty(), "{diff:?}");
    assert!(diff.is_identical(), "{diff:?}");
}

#[test]
fn numeric_outside_tolerance_reports_the_delta_and_the_allowance() {
    let (left, right) = numeric_pair(1_000, 2, 1_003, 2);
    let tolerance = NumericTolerance::exact()
        .with_label("qty", 2)
        .expect("tolerance");
    let diff = left.compare(&right, &tolerance);
    assert_eq!(diff.numeric_divergences.len(), 1);
    let divergence = &diff.numeric_divergences[0];
    assert_eq!(divergence.step_index, 0);
    assert_eq!(divergence.kind, StepKind::OrderIntent);
    assert_eq!(divergence.label, "qty");
    assert_eq!(divergence.left_raw, Some(1_000));
    assert_eq!(divergence.right_raw, Some(1_003));
    assert_eq!(
        divergence.detail,
        NumericDivergenceKind::OutOfTolerance {
            delta_abs_raw: 3,
            allowed_abs_raw: 2,
        }
    );

    // The allowance is per label: a default of zero still applies elsewhere.
    let exact = left.compare(&right, &NumericTolerance::exact());
    assert_eq!(exact.numeric_divergences.len(), 1);
    assert_eq!(
        exact.numeric_divergences[0].detail,
        NumericDivergenceKind::OutOfTolerance {
            delta_abs_raw: 3,
            allowed_abs_raw: 0,
        }
    );
}

#[test]
fn a_rescaled_number_is_a_divergence_and_is_never_silently_converted() {
    // 10.00 and 10.0 are the same quantity but not the same contract, and a
    // tolerance counted in raw units cannot mean two things at once.
    let (left, right) = numeric_pair(1_000, 2, 100, 1);
    let tolerance = NumericTolerance::with_default(1_000_000);
    let diff = left.compare(&right, &tolerance);
    assert_eq!(diff.numeric_divergences.len(), 1);
    assert_eq!(
        diff.numeric_divergences[0].detail,
        NumericDivergenceKind::ScaleMismatch {
            left_scale: 2,
            right_scale: 1,
        }
    );
}

#[test]
fn a_label_only_one_run_recorded_is_a_divergence() {
    let with_label = {
        let step = DecisionStep::new(
            vec![event("fact-a")],
            vec![item_with(
                StepKind::CandidateTransition,
                "cand-1",
                &hex64('a'),
                10,
                vec![number("score", 55, 0)],
            )],
        )
        .expect("step");
        let mut tape = DecisionTape::new();
        tape.push(step).expect("push");
        tape
    };
    let without_label = {
        let step = DecisionStep::new(
            vec![event("fact-a")],
            vec![item(
                StepKind::CandidateTransition,
                "cand-1",
                &hex64('a'),
                10,
            )],
        )
        .expect("step");
        let mut tape = DecisionTape::new();
        tape.push(step).expect("push");
        tape
    };

    let tolerance = NumericTolerance::with_default(u128::MAX);
    let diff = with_label.compare(&without_label, &tolerance);
    assert_eq!(diff.numeric_divergences.len(), 1);
    assert_eq!(
        diff.numeric_divergences[0].detail,
        NumericDivergenceKind::MissingRight
    );
    let diff = without_label.compare(&with_label, &tolerance);
    assert_eq!(
        diff.numeric_divergences[0].detail,
        NumericDivergenceKind::MissingLeft
    );
}

// ── §10 axis 5: terminal accounting (IMP-40 §8) ──────────────────────────────

#[test]
fn terminal_accounting_invariant_holds_and_fails_closed() {
    // opening 10,000 + 0 inflow - 0 outflow == 8,000 + 1,000 + 1,100 + 0 - 20 - 80
    let opening = CapitalOpening::new(10_000, 0, 0, 2).expect("opening");
    assert!(terminal().invariant_holds(&opening));

    let broken = TerminalAccounting::new(8_001, 1_000, 1_100, 0, -20, -80, 2).expect("terminal");
    assert!(!broken.invariant_holds(&opening));

    // Inflow/outflow move the left-hand side.
    let moved = CapitalOpening::new(9_500, 700, 200, 2).expect("opening");
    assert!(terminal().invariant_holds(&moved));

    // A scale that disagrees is refused rather than rescaled.
    let other_scale = CapitalOpening::new(10_000, 0, 0, 0).expect("opening");
    assert!(!terminal().invariant_holds(&other_scale));

    assert_eq!(
        TerminalAccounting::new(0, 0, 0, 0, 0, 0, 19).expect_err("scale above MAX_SCALE"),
        TapeError::ScaleOutOfRange
    );
    assert_eq!(
        CapitalOpening::new(0, 0, 0, 19).expect_err("scale above MAX_SCALE"),
        TapeError::ScaleOutOfRange
    );
}

#[test]
fn terminal_accounting_divergence_names_every_axis_that_moved() {
    let left = tape();
    let mut right = DecisionTape::new();
    right.push(full_step(10)).expect("push");
    right.push(full_step(30)).expect("push");
    right
        .seal(
            TerminalAccounting::new(8_000, 1_000, 1_100, 0, -21, -79, 2).expect("terminal"),
            // Same total, moved between the fee and P&L axes.
            &opening_of(10_000),
        )
        .expect("seal");

    let diff = left.compare(&right, &NumericTolerance::exact());
    match diff.terminal_accounting {
        Err(TerminalAccountingDivergence::Fields(fields)) => {
            let names: Vec<&str> = fields.iter().map(|field| field.field).collect();
            assert_eq!(names, vec!["fees", "realized_pnl"]);
            assert_eq!(fields[0].left, -20);
            assert_eq!(fields[0].right, -21);
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn an_unsealed_tape_is_not_zero_books() {
    let sealed = tape();
    let mut unsealed = DecisionTape::new();
    unsealed.push(full_step(10)).expect("push");
    unsealed.push(full_step(30)).expect("push");

    let diff = sealed.compare(&unsealed, &NumericTolerance::exact());
    assert_eq!(
        diff.terminal_accounting,
        Err(TerminalAccountingDivergence::Presence {
            left_sealed: true,
            right_sealed: false,
        })
    );
    assert!(!diff.is_identical());

    // `GPT-AUTO-CHECK-0016` P0-2: two unclosed runs are not agreement either.
    let mut other_unsealed = DecisionTape::new();
    other_unsealed.push(full_step(10)).expect("push");
    other_unsealed.push(full_step(30)).expect("push");
    let diff = unsealed.compare(&other_unsealed, &NumericTolerance::exact());
    assert_eq!(
        diff.terminal_accounting,
        Err(TerminalAccountingDivergence::Presence {
            left_sealed: false,
            right_sealed: false,
        })
    );
    assert!(
        !diff.is_identical(),
        "an unfinished run is not a reproduced run"
    );
    assert_eq!(diff.event_count_mismatch, None);
    assert_eq!(diff.first_causal_divergence, None);
}

#[test]
fn a_broken_terminal_accounting_cannot_be_sealed() {
    // `GPT-AUTO-CHECK-0016` P0-1 / IN-0023: 8,000 + 1,000 + 1,100 + 0 - 20 - 80
    // is 10,000, so an opening of 9,000 does not balance and the run may not
    // become a completed one.
    let mut direct = DecisionTape::new();
    direct.push(full_step(10)).expect("push");
    assert_eq!(
        direct
            .seal(terminal(), &opening_of(9_000))
            .expect_err("conservation violated"),
        TapeError::TerminalAccountingViolated
    );
    assert!(!direct.is_sealed(), "a refused seal leaves the tape open");
    assert_eq!(direct.terminal(), None);
    assert_eq!(direct.opening(), None);

    // A scale that disagrees fails closed rather than rescaling.
    assert_eq!(
        direct
            .seal(
                terminal(),
                &CapitalOpening::new(10_000, 0, 0, 0).expect("opening")
            )
            .expect_err("scale mismatch"),
        TapeError::TerminalAccountingViolated
    );

    // External flows are part of the equation: 9,500 + 700 - 200 == 10,000.
    let mut flows = DecisionTape::new();
    flows.push(full_step(10)).expect("push");
    flows
        .seal(
            terminal(),
            &CapitalOpening::new(9_500, 700, 200, 2).expect("opening"),
        )
        .expect("inflow and outflow balance the equation");
    assert!(flows.is_sealed());

    // The wire goes through the same proof: a hand-written document cannot
    // become a completed run by being syntactically valid.
    let json = serde_json::to_string(&tape()).expect("serialize");
    let unbalanced = json.replacen(
        "\"opening\":{\"opening_cash\":10000",
        "\"opening\":{\"opening_cash\":9000",
        1,
    );
    assert_ne!(unbalanced, json, "the opening must be on the wire");
    let err = serde_json::from_str::<DecisionTape>(&unbalanced).expect_err("wire conservation");
    assert!(
        err.to_string().contains("capital conservation"),
        "got {err}"
    );

    // A terminal accounting with no opening is not a proof, and an opening with
    // no terminal accounting seals nothing.
    let no_opening = json.replacen(",\"opening\":{", ",\"unused\":{", 1);
    assert!(serde_json::from_str::<DecisionTape>(&no_opening).is_err());
    let hand_written = r#"{"steps":[],"terminal":null,"opening":{"opening_cash":0,"external_inflows":0,"external_outflows":0,"scale":2}}"#;
    let err = serde_json::from_str::<DecisionTape>(hand_written).expect_err("opening without seal");
    assert!(err.to_string().contains("seals nothing"), "got {err}");
}

#[test]
fn terminal_accounting_hash_moves_with_every_axis() {
    let base = terminal().accounting_hash();
    assert_eq!(base.len(), 64);
    let variants = [
        TerminalAccounting::new(8_001, 1_000, 1_100, 0, -20, -80, 2),
        TerminalAccounting::new(8_000, 1_001, 1_100, 0, -20, -80, 2),
        TerminalAccounting::new(8_000, 1_000, 1_101, 0, -20, -80, 2),
        TerminalAccounting::new(8_000, 1_000, 1_100, 1, -20, -80, 2),
        TerminalAccounting::new(8_000, 1_000, 1_100, 0, -21, -80, 2),
        TerminalAccounting::new(8_000, 1_000, 1_100, 0, -20, -81, 2),
        TerminalAccounting::new(8_000, 1_000, 1_100, 0, -20, -80, 3),
    ];
    let mut seen = BTreeSet::new();
    seen.insert(base);
    for variant in variants {
        let hash = variant.expect("terminal").accounting_hash();
        assert!(seen.insert(hash), "an axis did not reach the digest");
    }
    assert_eq!(seen.len(), 8);
}

// ── wire ─────────────────────────────────────────────────────────────────────

#[test]
fn tape_wire_round_trips() {
    let original = tape();
    let json = serde_json::to_string(&original).expect("serialize");
    let restored: DecisionTape = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, original);
    assert_eq!(restored.causal_hash(), original.causal_hash());
}

#[test]
fn tape_wire_refuses_unknown_fields_and_smuggled_shapes() {
    let json = serde_json::to_string(&tape()).expect("serialize");

    let with_unknown = json.replacen("{\"steps\"", "{\"trust_me\":1,\"steps\"", 1);
    let err = serde_json::from_str::<DecisionTape>(&with_unknown).expect_err("unknown field");
    assert!(err.to_string().contains("trust_me"), "got {err}");

    // A link filed under the wrong slot is refused rather than relocated.
    let relocated = json.replacen(
        "\"fill\":{\"kind\":\"FILL\"",
        "\"fill\":{\"kind\":\"OUTCOME\"",
        1,
    );
    let err = serde_json::from_str::<DecisionTape>(&relocated).expect_err("slot mismatch");
    assert!(err.to_string().contains("step kind mismatch"), "got {err}");
}

#[test]
fn tape_wire_revalidates_the_ordering_rule() {
    // Hand-built: two steps whose ordering keys go backwards. A tape that only
    // assigned the vector would accept this.
    let json = r#"{
      "steps": [
        {"market_fact_ids":["fact-a"],
         "candidate_transition":{"kind":"CANDIDATE_TRANSITION","id":"cand-2","semantic_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","ordering":{"engine_delivery_seq":30,"priority_class":2,"source_seq":30,"stable_id":"s2"},"numeric":[]}},
        {"market_fact_ids":["fact-a"],
         "candidate_transition":{"kind":"CANDIDATE_TRANSITION","id":"cand-1","semantic_fingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","ordering":{"engine_delivery_seq":10,"priority_class":2,"source_seq":10,"stable_id":"s1"},"numeric":[]}}
      ],
      "terminal": null
    }"#;
    let err = serde_json::from_str::<DecisionTape>(json).expect_err("ordering regression");
    assert!(
        err.to_string().contains("ordering key regression"),
        "got {err}"
    );
}

#[test]
fn repro_capsule_wire_round_trips_and_refuses_unknown_fields() {
    let capsule = ReproCapsule::try_from(capsule_draft()).expect("capsule");
    let json = serde_json::to_string(&capsule).expect("serialize");
    let restored: ReproCapsule = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, capsule);
    assert_eq!(restored.replay_mode(), ReplayMode::Shadow);
    assert_eq!(restored.seed(), 42);
    assert_eq!(restored.dataset_generation_ids().len(), 2);

    let with_unknown = json.replacen('{', "{\"trust_me\":1,", 1);
    let err = serde_json::from_str::<ReproCapsule>(&with_unknown).expect_err("unknown field");
    assert!(err.to_string().contains("trust_me"), "got {err}");
}

#[test]
fn repro_capsule_refuses_a_half_specified_identity() {
    let mut draft = capsule_draft();
    draft.trial_spec_hash = "abc".to_string();
    let err = ReproCapsule::try_from(draft).expect_err("short hash");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "repro_capsule.trial_spec_hash"),
        "got {err}"
    );

    let mut draft = capsule_draft();
    draft.dataset_generation_ids = Vec::new();
    let err = ReproCapsule::try_from(draft).expect_err("no dataset generation");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "repro_capsule.dataset_generation_ids"),
        "got {err}"
    );

    let mut draft = capsule_draft();
    draft.dataset_generation_ids = vec!["  ".to_string()];
    let err = ReproCapsule::try_from(draft).expect_err("blank dataset generation");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "repro_capsule.dataset_generation_ids[]"),
        "got {err}"
    );
}

/// GPT-AUTO-CHECK-0027 P1-2 / IN-0098: a generation may be deleted by retention
/// only once the capsule records where to restore it from and the checksum of
/// what will come back; a run that reached a live provider is never
/// reproducible.
#[test]
fn repro_capsule_records_restore_references_and_gates_retention() {
    let capsule = ReproCapsule::try_from(capsule_draft()).expect("capsule");
    assert_eq!(capsule.restore_gaps(), ["gen-us-1"]);
    let kr = capsule
        .retention_may_delete("gen-kr-1")
        .expect("restore reference recorded");
    assert_eq!(
        kr.location(),
        "archive://lake/canonical/bars/gen-kr-1.tar.zst"
    );
    assert_eq!(kr.sha256(), hex64('5'));
    assert!(
        matches!(
            capsule.retention_may_delete("gen-us-1"),
            Err(TapeError::InvalidField { field, .. }) if field == "repro_capsule.dataset_restores"
        ),
        "a generation without a restore reference must be retained"
    );
    assert!(
        matches!(
            capsule.retention_may_delete("gen-never-read"),
            Err(TapeError::InvalidField { field, .. })
                if field == "repro_capsule.dataset_generation_ids"
        ),
        "a generation this capsule never read is not its business"
    );
    assert!(capsule.reproducible());

    let mut live = capsule_draft();
    live.input_snapshot = InputSnapshot::LiveProvider;
    let live = ReproCapsule::try_from(live).expect("capsule");
    assert!(
        !live.reproducible(),
        "IN-0098: live provider call = not reproducible"
    );

    // Wire: the references round-trip and the rules hold on the way in.
    let json = serde_json::to_string(&capsule).expect("serialize");
    assert!(
        json.contains("\"dataset_restores\"") && json.contains("\"FIXED\""),
        "{json}"
    );
    let restored: ReproCapsule = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, capsule);
    assert_eq!(restored.restore_gaps(), ["gen-us-1"]);

    for (label, mutate) in [
        (
            "orphan generation",
            Box::new(|d: &mut ReproCapsuleDraft| {
                d.dataset_restores[0].generation_id = "gen-never-read".to_string()
            }) as Box<dyn Fn(&mut ReproCapsuleDraft)>,
        ),
        (
            "duplicate generation",
            Box::new(|d: &mut ReproCapsuleDraft| {
                let twin = DatasetRestoreDraft {
                    generation_id: "gen-kr-1".to_string(),
                    location: "archive://elsewhere".to_string(),
                    sha256: hex64('6'),
                };
                d.dataset_restores.push(twin)
            }),
        ),
        (
            "blank location",
            Box::new(|d: &mut ReproCapsuleDraft| d.dataset_restores[0].location = " ".to_string()),
        ),
        (
            "short checksum",
            Box::new(|d: &mut ReproCapsuleDraft| d.dataset_restores[0].sha256 = "abc".to_string()),
        ),
    ] {
        let mut draft = capsule_draft();
        mutate(&mut draft);
        assert!(
            matches!(
                ReproCapsule::try_from(draft),
                Err(TapeError::InvalidField { field, .. })
                    if field.starts_with("repro_capsule.dataset_restores")
            ),
            "{label}"
        );
    }
    let mut value: serde_json::Value = serde_json::from_str(&json).expect("value");
    value["dataset_restores"][0]["surprise"] = serde_json::Value::from(1);
    assert!(serde_json::from_value::<ReproCapsule>(value).is_err());
}

#[test]
fn repro_capsule_matches_only_its_own_tape() {
    let capsule = ReproCapsule::try_from(capsule_draft()).expect("capsule");
    assert!(capsule.matches(&tape()));

    let mut different_books = DecisionTape::new();
    different_books.push(full_step(10)).expect("push");
    different_books.push(full_step(30)).expect("push");
    different_books
        .seal(
            TerminalAccounting::new(8_001, 1_000, 1_100, 0, -20, -80, 2).expect("terminal"),
            &opening_of(10_001),
        )
        .expect("seal");
    assert!(
        !capsule.matches(&different_books),
        "same decisions, different books is not a reproduction"
    );

    let mut unsealed = DecisionTape::new();
    unsealed.push(full_step(10)).expect("push");
    unsealed.push(full_step(30)).expect("push");
    assert!(!capsule.matches(&unsealed));
}

// ── §9/§11: replay mode and replay hash ──────────────────────────────────────

#[test]
fn replay_mode_codes_round_trip() {
    for mode in ReplayMode::ALL {
        assert_eq!(ReplayMode::from_code(mode.code()).expect("mode"), mode);
        assert_eq!(mode.to_string(), mode.code());
        let json = serde_json::to_string(&mode).expect("serialize");
        assert_eq!(json, format!("\"{}\"", mode.code()));
        assert_eq!(
            serde_json::from_str::<ReplayMode>(&json).expect("deserialize"),
            mode
        );
    }
    assert_eq!(ReplayMode::ALL.len(), 3);
    assert_eq!(
        ReplayMode::from_code("IDEAL").expect_err("unknown"),
        TapeError::UnknownCode("IDEAL".to_string())
    );
}

#[test]
fn step_kind_codes_round_trip() {
    for kind in StepKind::ALL {
        assert_eq!(StepKind::from_code(kind.code()).expect("kind"), kind);
        assert_eq!(kind.to_string(), kind.code());
        assert_eq!(StepKind::ALL[kind.index()], kind);
    }
    assert_eq!(
        StepKind::from_code("FILLS").expect_err("unknown"),
        TapeError::UnknownCode("FILLS".to_string())
    );
}

#[test]
fn replay_hash_refuses_an_under_specified_identity() {
    let mut draft = replay_draft();
    draft.event_tape_ids = Vec::new();
    assert!(ReplayHashInput::try_from(draft).is_err());

    let mut draft = replay_draft();
    draft.engine_build = "  ".to_string();
    let err = ReplayHashInput::try_from(draft).expect_err("blank engine build");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "replay_hash.engine_build"),
        "got {err}"
    );

    let mut draft = replay_draft();
    draft.release_bundle_id = Some(String::new());
    assert!(ReplayHashInput::try_from(draft).is_err());

    let mut draft = replay_draft();
    draft.runtime_config_hash = "deadbeef".to_string();
    let err = ReplayHashInput::try_from(draft).expect_err("short config hash");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "replay_hash.runtime_config_hash"),
        "got {err}"
    );

    let mut draft = replay_draft();
    draft.ordering_rule = "   ";
    assert!(ReplayHashInput::try_from(draft).is_err());
}

#[test]
fn replay_hash_moves_with_every_one_of_the_fourteen_axes() {
    let base = ReplayHash::derive(&replay_input(replay_draft()));
    let mut variants: Vec<ReplayHashDraft> = Vec::new();

    let mut draft = replay_draft();
    draft.event_tape_ids = vec![event("evt-1"), event("evt-3")];
    variants.push(draft);

    let mut draft = replay_draft();
    draft.semantic_fingerprint = hex64('e');
    variants.push(draft);

    let mut draft = replay_draft();
    draft.seed = 8;
    variants.push(draft);

    let mut draft = replay_draft();
    draft.rng_algorithm_version = "chacha20.v2".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.stream_partition_version = "stream.v2".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.ordering_rule = "ordering_key.v2:stable_id_only";
    variants.push(draft);

    let mut draft = replay_draft();
    draft.engine_build = "stock-runtime 0.1.0+def456".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.release_bundle_id = None;
    variants.push(draft);

    let mut draft = replay_draft();
    draft.numeric_mode = "fixed_i64/scale<=18/half_even".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.fill_model_version = "fill.stressed.v1".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.cost_model_version = "cost.kr.v3".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.corporate_action_revision = "ca-4".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.calendar_revision = "cal-8".to_string();
    variants.push(draft);

    let mut draft = replay_draft();
    draft.initial_account_state_hash = hex64('f');
    variants.push(draft);

    let mut draft = replay_draft();
    draft.adapter_capability_profile_hash = hex64('9');
    variants.push(draft);

    let mut draft = replay_draft();
    draft.runtime_config_hash = hex64('8');
    variants.push(draft);

    assert_eq!(
        variants.len(),
        16,
        "IMP-70 §11 names fourteen axes; IN-0083 adds the RNG pair"
    );

    let mut seen = BTreeSet::new();
    seen.insert(base.as_str().to_string());
    for (index, draft) in variants.into_iter().enumerate() {
        let hash = ReplayHash::derive(&replay_input(draft));
        assert!(
            seen.insert(hash.as_str().to_string()),
            "axis {index} did not reach the digest"
        );
    }
    assert_eq!(seen.len(), 17, "base + sixteen single-axis variants");
}

#[test]
fn replay_hash_framing_resists_injection() {
    // Without the length prefix these two would frame to the same bytes.
    let mut left = replay_draft();
    left.event_tape_ids = vec![event("evt-1\nevent_tape_id=evt-2")];
    let mut right = replay_draft();
    right.event_tape_ids = vec![event("evt-1"), event("evt-2")];
    assert_ne!(
        ReplayHash::derive(&replay_input(left)),
        ReplayHash::derive(&replay_input(right))
    );

    // A value that tries to open the next field.
    let mut spoofed = replay_draft();
    spoofed.engine_build = "build\nnumeric_mode=8:injected".to_string();
    let mut plain = replay_draft();
    plain.engine_build = "build".to_string();
    assert_ne!(
        ReplayHash::derive(&replay_input(spoofed)),
        ReplayHash::derive(&replay_input(plain))
    );

    // `None` and a `Some` that looks like the absent marker stay apart.
    let mut absent = replay_draft();
    absent.release_bundle_id = None;
    let mut dash = replay_draft();
    dash.release_bundle_id = Some("-".to_string());
    assert_ne!(
        ReplayHash::derive(&replay_input(absent)),
        ReplayHash::derive(&replay_input(dash))
    );
}

#[test]
fn replay_hash_parse_refuses_a_malformed_digest() {
    assert!(ReplayHash::parse(hex64('a')).is_ok());
    assert!(ReplayHash::parse("ABCDEF").is_err());
    assert!(ReplayHash::parse(hex64('A')).is_err());
    let json = format!("\"{}\"", hex64('z'));
    assert!(serde_json::from_str::<ReplayHash>(&json).is_err());
}

// ── pinned digests and framing ───────────────────────────────────────────────

#[test]
fn decision_tape_pinned_causal_hash() {
    assert_eq!(
        DecisionTape::new().causal_hash(),
        "e63f9551a352a313490201c0a0f10e9665fd945a45f7ff52fb8a0f37fbdf4d15",
        "empty-tape genesis digest"
    );
    assert_eq!(
        tape().causal_hash(),
        "20c85fc0d4aa775b78cc8bb2289f86f6cd0aa531f830c8348dd1e1624dedcb8c",
        "two-step tape digest"
    );
    assert_eq!(
        terminal().accounting_hash(),
        "6e810228414353ecc9fca0a065d97b9c7859dad4ed9136bf2953b4ce0f39d782",
        "terminal accounting digest"
    );
}

#[test]
fn replay_hash_pinned_digest() {
    assert_eq!(
        ReplayHash::derive(&replay_input(replay_draft())).as_str(),
        "78702ac25f328d57c45b50c2df53e7988ebe0c7bb1032e07b5c470b3e76df56f",
        "IMP-70 §11 fourteen axes + IN-0083 RNG pair, replay_hash.v2"
    );
}

/// IN-0083: a seed without its generator, or a generator without its stream
/// partitioning rule, is not reproducibility evidence. Both replay hash input
/// and capsule refuse the half-specified form.
#[test]
fn rng_provenance_must_be_complete() {
    for (field, mutate) in [
        (
            "replay_hash.rng_algorithm_version",
            Box::new(|d: &mut ReplayHashDraft| d.rng_algorithm_version = " ".to_string())
                as Box<dyn Fn(&mut ReplayHashDraft)>,
        ),
        (
            "replay_hash.stream_partition_version",
            Box::new(|d: &mut ReplayHashDraft| d.stream_partition_version = String::new()),
        ),
    ] {
        let mut draft = replay_draft();
        mutate(&mut draft);
        assert!(
            matches!(
                ReplayHashInput::try_from(draft),
                Err(TapeError::InvalidField { field: got, .. }) if got == field
            ),
            "{field}"
        );
    }
    let mut draft = capsule_draft();
    draft.rng_algorithm_version = String::new();
    assert!(matches!(
        ReproCapsule::try_from(draft),
        Err(TapeError::InvalidField { field, .. }) if field == "repro_capsule.rng_algorithm_version"
    ));
    let mut draft = capsule_draft();
    draft.stream_partition_version = "  ".to_string();
    assert!(matches!(
        ReproCapsule::try_from(draft),
        Err(TapeError::InvalidField { field, .. })
            if field == "repro_capsule.stream_partition_version"
    ));

    let capsule = ReproCapsule::try_from(capsule_draft()).expect("capsule");
    assert_eq!(capsule.rng_algorithm_version(), "chacha20.v1");
    assert_eq!(capsule.stream_partition_version(), "stream.v1");
    let input = replay_input(replay_draft());
    assert_eq!(input.rng_algorithm_version(), "chacha20.v1");
    assert_eq!(input.stream_partition_version(), "stream.v1");
}

#[test]
fn tape_framing_matches_stock_domain_rule() {
    // 1. The local helper reproduces `decision_semantic_fingerprint.v1`
    //    byte-for-byte, so it *is* `stock_domain::package`'s framing.
    let abi = SemanticAbiV1 {
        schema_version: ABI_VERSION.to_string(),
        strategy_id: "orb-kr".to_string(),
        strategy_version: "1.2.0".to_string(),
        grammar_version: "g1".to_string(),
        feature_contract_version: "f1".to_string(),
        scenario_factory_version: "s1".to_string(),
        pm_policy_version: "p1".to_string(),
        capital_policy_compatibility: "c1".to_string(),
        execution_semantics_version: "e1".to_string(),
        unknown_policy: "ABSTAIN".to_string(),
        numeric_semantics: "fixed_i64/scale<=18/half_up".to_string(),
        time_semantics: "pit4".to_string(),
        ordering_key_spec: ORDERING_RULE_V1.to_string(),
        family_classifier_version: "fam1".to_string(),
        transition_commit_policy_version: "tc1".to_string(),
    };
    let data_revision = "rev-9";
    let mut buf = String::new();
    buf.push_str(ABI_VERSION);
    buf.push('\n');
    for (key, value) in abi.fields() {
        buf.push_str(key);
        buf.push('=');
        framed(&mut buf, value);
        buf.push('\n');
    }
    buf.push_str("data_revision=");
    framed(&mut buf, data_revision);
    buf.push('\n');
    assert_eq!(
        hex::encode(Sha256::digest(buf.as_bytes())),
        stock_domain::fingerprint::compute(&abi, data_revision),
        "the local framing helper must equal stock-domain's"
    );

    // 2. The same helper reproduces this crate's replay hash, so the two
    //    framings are one rule rather than two that happen to look alike.
    let draft = replay_draft();
    let mut buf = String::new();
    buf.push_str(REPLAY_HASH_RULE_ID);
    buf.push('\n');
    buf.push_str("event_tape_count=");
    framed(&mut buf, &draft.event_tape_ids.len().to_string());
    buf.push('\n');
    for id in &draft.event_tape_ids {
        buf.push_str("event_tape_id=");
        framed(&mut buf, id.as_str());
        buf.push('\n');
    }
    for (field, value) in [
        ("semantic_fingerprint", draft.semantic_fingerprint.as_str()),
        ("seed", &draft.seed.to_string()),
        (
            "rng_algorithm_version",
            draft.rng_algorithm_version.as_str(),
        ),
        (
            "stream_partition_version",
            draft.stream_partition_version.as_str(),
        ),
        ("ordering_rule", draft.ordering_rule),
        ("engine_build", draft.engine_build.as_str()),
    ] {
        buf.push_str(field);
        buf.push('=');
        framed(&mut buf, value);
        buf.push('\n');
    }
    buf.push_str("release_bundle_id=+");
    framed(
        &mut buf,
        draft.release_bundle_id.as_deref().expect("some bundle"),
    );
    buf.push('\n');
    for (field, value) in [
        ("numeric_mode", draft.numeric_mode.as_str()),
        ("fill_model_version", draft.fill_model_version.as_str()),
        ("cost_model_version", draft.cost_model_version.as_str()),
        (
            "corporate_action_revision",
            draft.corporate_action_revision.as_str(),
        ),
        ("calendar_revision", draft.calendar_revision.as_str()),
        (
            "initial_account_state_hash",
            draft.initial_account_state_hash.as_str(),
        ),
        (
            "adapter_capability_profile_hash",
            draft.adapter_capability_profile_hash.as_str(),
        ),
        ("runtime_config_hash", draft.runtime_config_hash.as_str()),
    ] {
        buf.push_str(field);
        buf.push('=');
        framed(&mut buf, value);
        buf.push('\n');
    }
    assert_eq!(
        hex::encode(Sha256::digest(buf.as_bytes())),
        ReplayHash::derive(&replay_input(replay_draft())).as_str(),
        "the replay hash must use the same framing"
    );
}

// ── §11: determinism verdict ─────────────────────────────────────────────────

#[test]
fn determinism_reproduced_when_hash_and_tape_agree() {
    let hash = ReplayHash::derive(&replay_input(replay_draft()));
    let verdict =
        DeterminismVerdict::check(&hash, &tape(), &hash, &tape(), &NumericTolerance::exact());
    assert!(verdict.is_reproduced(), "{verdict:?}");
    assert_eq!(verdict, DeterminismVerdict::Reproduced);
}

#[test]
fn same_replay_hash_with_a_different_tape_is_a_determinism_failure() {
    let hash = ReplayHash::derive(&replay_input(replay_draft()));
    let mut drifted = DecisionTape::new();
    drifted.push(full_step(10)).expect("push");
    drifted.push(full_step(30)).expect("push");
    drifted
        .seal(
            TerminalAccounting::new(7_999, 1_000, 1_100, 0, -20, -80, 2).expect("terminal"),
            &opening_of(9_999),
        )
        .expect("seal");

    let verdict =
        DeterminismVerdict::check(&hash, &tape(), &hash, &drifted, &NumericTolerance::exact());
    match verdict {
        DeterminismVerdict::Failure(failure) => {
            assert!(failure.replay_hash_equal);
            assert_eq!(failure.replay_hash, hash);
            assert!(failure.diff.terminal_accounting.is_err());
            assert!(!failure.diff.is_identical());
        }
        other => panic!("got {other:?}"),
    }
}

#[test]
fn different_replay_hashes_are_not_a_determinism_claim() {
    let left = ReplayHash::derive(&replay_input(replay_draft()));
    let mut other = replay_draft();
    other.seed = 99;
    let right = ReplayHash::derive(&replay_input(other));

    let mut drifted = DecisionTape::new();
    drifted.push(full_step(10)).expect("push");

    let verdict =
        DeterminismVerdict::check(&left, &tape(), &right, &drifted, &NumericTolerance::exact());
    assert_eq!(
        verdict,
        DeterminismVerdict::NotComparable {
            reason: NotComparableReason::DifferentReplayHash {
                left: left.clone(),
                right,
            },
        }
    );
    assert!(!verdict.is_reproduced());
}

#[test]
fn two_unsealed_runs_are_not_a_determinism_claim() {
    // `GPT-AUTO-CHECK-0016` P0-2: same replay hash, byte-identical decisions,
    // but neither run closed its books — that is not a reproduction.
    let hash = ReplayHash::derive(&replay_input(replay_draft()));
    let unsealed = || {
        let mut tape = DecisionTape::new();
        tape.push(full_step(10)).expect("push");
        tape.push(full_step(30)).expect("push");
        tape
    };
    let left = unsealed();
    let right = unsealed();
    assert_eq!(
        left.causal_hash(),
        right.causal_hash(),
        "the decisions really are identical"
    );

    let verdict =
        DeterminismVerdict::check(&hash, &left, &hash, &right, &NumericTolerance::exact());
    assert_eq!(
        verdict,
        DeterminismVerdict::NotComparable {
            reason: NotComparableReason::Unsealed {
                left: false,
                right: false,
            },
        }
    );
    assert!(!verdict.is_reproduced());

    // One side closed is still not comparable.
    let verdict =
        DeterminismVerdict::check(&hash, &tape(), &hash, &right, &NumericTolerance::exact());
    assert_eq!(
        verdict,
        DeterminismVerdict::NotComparable {
            reason: NotComparableReason::Unsealed {
                left: true,
                right: false,
            },
        }
    );
}
