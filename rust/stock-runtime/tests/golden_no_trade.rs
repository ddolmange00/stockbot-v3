//! No-Trade memory goldens (`plan/impl/IMP-70-VALIDATION.md` §15 and its
//! acceptance *no-trade memory populated*, `STRATEGY.md` §11 *No-Trade 반사실
//! 기억*, `PLAN.md` S8 §G).
//!
//! What is pinned here is what a reviewer cannot check by reading: that the
//! nine §15 codes survive the round trip a shadow comparison puts them
//! through, that a refusal without evidence or without a reason cannot be
//! stored at all, that a `DATA_NOT_READY` claim carries the quality axis it is
//! claimed on, that the pinned package is the strategy the candidate id names,
//! that the forward outcome can only ever be attached once and
//! only after the decision it follows, that a replayed run rebuilds the same
//! memory while a contradicting one is refused by name, and that every refusal
//! leaves the memory exactly as it was.
//!
//! The second half pins `STRATEGY.md` §11's counterfactual classification: the
//! three class codes, the one evidence axis each class owes and the two it may
//! not carry (`missing_condition` / `capital_denial` / `order_ref`), the
//! candidate a `COMPETING_OPPORTUNITY` must name and may not be, the policy
//! class a `THESIS_INVALIDATED` may sit on and no other, and the partition
//! `by_counterfactual` reports Discovery / Strategy / Capital / Execution
//! quality from.

use stock_domain::candidate::CandidateId;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Money;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;

use stock_runtime::error::TrialError;
use stock_runtime::no_trade::{
    CapitalDenial, Counterfactual, ForwardOutcome, NoTradeKey, NoTradeMemory, NoTradeReason,
    NoTradeRecord, NoTradeRecordDraft, R_MULTIPLE_BP_PER_R,
};
use stock_runtime::trial::PackagePin;

// ── fixtures ─────────────────────────────────────────────────────────────────

/// 64 lower-case hex, the only shape `PackagePin` accepts for a content
/// address.
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const SAMSUNG: &str = "KRX:005930";
const HYNIX: &str = "KRX:000660";

/// The one strategy identity in this file: it is both the candidate's
/// `strategy_id`/`strategy_version` and the pin's
/// `strategy_package_id`/`package_version`, because the record requires them to
/// be the same fact.
const STRATEGY_ID: &str = "orb";
const STRATEGY_VERSION: &str = "v1.2.0";

fn candidate(instrument: &str, epoch: u32) -> CandidateId {
    CandidateId::new(
        instrument,
        STRATEGY_ID,
        STRATEGY_VERSION,
        "range-a",
        Horizon::Days,
        epoch,
    )
    .expect("candidate id")
}

fn instrument(instrument: &str) -> InstrumentId {
    InstrumentId::new(instrument).expect("instrument id")
}

/// Four PIT clocks ending at `decision_ns`, strictly ordered so that the
/// availability axis is a real fact and not a copy of the decision instant.
fn pit(decision_ns: i64) -> Pit4 {
    Pit4::new(
        decision_ns - 3_000,
        decision_ns - 2_000,
        decision_ns - 1_000,
        decision_ns,
    )
    .expect("pit4")
}

/// The package the fixture candidate belongs to: `STRATEGY.md` §3-5 identity
/// (`strategy_id` + `version`) spelled exactly as `candidate` carries it.
fn package() -> PackagePin {
    PackagePin::new(STRATEGY_ID, PACKAGE_HASH, STRATEGY_VERSION).expect("package pin")
}

/// The strategy condition a `POLICY_COUNTERFACTUAL` names.
const MISSING_CONDITION: &str = "orb.range_break_confirmed";

/// The order an `EXECUTION_COUNTERFACTUAL` names.
const ORDER_REF: &str = "order://run-1/ord-7";

/// The condition a `THESIS_INVALIDATED` row names in `missing_condition`: the
/// package's `entry.invalidate` guard as written.
const INVALIDATION: &str = "entry.invalidate: close < scenario.invalidation_price";

/// Money at the fixture's one scale: two decimals, integer minor units.
fn money(raw: i64) -> Money {
    Money::new(raw, 2).expect("money")
}

/// The capital refusal a `CAPITAL_COUNTERFACTUAL` records: the precise code is
/// `stock-position`'s, carried here as text (module `SPEC_CONFLICT`).
fn denial() -> CapitalDenial {
    CapitalDenial::new("INSUFFICIENT_CASH", money(1_000_000), money(0)).expect("capital denial")
}

/// The baseline draft: a policy counterfactual of `instrument_code`'s
/// candidate, refused at `decision_ns` because entry never triggered.
///
/// Every other fixture in this file is this draft with the axes under test
/// replaced, so a test reads as exactly the difference it is about.
fn draft(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        candidate_id: candidate(instrument_code, epoch),
        instrument_id: instrument(instrument_code),
        decided_at: pit(decision_ns),
        counterfactual: Counterfactual::Policy,
        reasons: vec![NoTradeReason::EntryNotTriggered],
        evidence_refs: vec!["tape://run-1/step-42".to_string()],
        data_quality: Quality::Healthy,
        strategy_package: package(),
        missing_condition: Some(MISSING_CONDITION.to_string()),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    }
}

/// A policy refusal of `instrument`'s candidate at `decision_ns`, with the
/// given reasons and quality axis.
fn record_with(
    instrument_code: &str,
    epoch: u32,
    decision_ns: i64,
    reasons: Vec<NoTradeReason>,
    data_quality: Quality,
) -> NoTradeRecord {
    NoTradeRecord::new(NoTradeRecordDraft {
        reasons,
        data_quality,
        ..draft(instrument_code, epoch, decision_ns)
    })
    .expect("record")
}

/// A capital counterfactual: the strategy wanted the trade, the account did
/// not fund it.
fn capital_draft(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        counterfactual: Counterfactual::Capital,
        reasons: vec![NoTradeReason::CapitalDeny],
        missing_condition: None,
        capital_denial: Some(denial()),
        ..draft(instrument_code, epoch, decision_ns)
    }
}

fn capital_record(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecord {
    NoTradeRecord::new(capital_draft(instrument_code, epoch, decision_ns)).expect("capital record")
}

/// An execution counterfactual: an order existed and the market did not fill
/// it before the candidate's window closed.
fn execution_draft(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        counterfactual: Counterfactual::Execution,
        reasons: vec![NoTradeReason::Expired],
        missing_condition: None,
        order_ref: Some(ORDER_REF.to_string()),
        ..draft(instrument_code, epoch, decision_ns)
    }
}

fn execution_record(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecord {
    NoTradeRecord::new(execution_draft(instrument_code, epoch, decision_ns))
        .expect("execution record")
}

/// A thesis invalidated before entry: the policy class, the invalidation
/// condition as the evidence axis.
fn thesis_draft(instrument_code: &str, epoch: u32, decision_ns: i64) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        reasons: vec![NoTradeReason::ThesisInvalidated],
        missing_condition: Some(INVALIDATION.to_string()),
        ..draft(instrument_code, epoch, decision_ns)
    }
}

/// The baseline refusal: entry never triggered, data healthy.
fn record(instrument_code: &str, decision_ns: i64) -> NoTradeRecord {
    record_with(
        instrument_code,
        7,
        decision_ns,
        vec![NoTradeReason::EntryNotTriggered],
        Quality::Healthy,
    )
}

fn outcome(observed_at_ns: i64, r_multiple_bp: i64) -> ForwardOutcome {
    ForwardOutcome::new(observed_at_ns, r_multiple_bp, "replay://run-1/forward").expect("outcome")
}

/// The wire shape of the baseline refusal, written out so the field names are
/// pinned by hand rather than by whatever the serializer happens to emit.
const RECORD_JSON: &str = r#"{
  "candidate_id": "KRX:005930:orb@v1.2.0:range-a:DAYS:7",
  "instrument_id": "KRX:005930",
  "decided_at": {
    "occurred_at_ns": 97000,
    "available_at_ns": 98000,
    "ingested_at_ns": 99000,
    "decision_at_ns": 100000
  },
  "counterfactual": "POLICY_COUNTERFACTUAL",
  "reasons": ["ENTRY_NOT_TRIGGERED"],
  "evidence_refs": ["tape://run-1/step-42"],
  "data_quality": "HEALTHY",
  "strategy_package": {
    "strategy_package_id": "orb",
    "package_hash": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "package_version": "v1.2.0"
  },
  "missing_condition": "orb.range_break_confirmed",
  "capital_denial": null,
  "competing_opportunity": null,
  "order_ref": null,
  "forward_outcome": null
}"#;

/// The wire shape of a capital counterfactual, written out by hand for the
/// same reason: the three §11 axes and the money shape are the contract.
const CAPITAL_RECORD_JSON: &str = r#"{
  "candidate_id": "KRX:005930:orb@v1.2.0:range-a:DAYS:7",
  "instrument_id": "KRX:005930",
  "decided_at": {
    "occurred_at_ns": 97000,
    "available_at_ns": 98000,
    "ingested_at_ns": 99000,
    "decision_at_ns": 100000
  },
  "counterfactual": "CAPITAL_COUNTERFACTUAL",
  "reasons": ["CAPITAL_DENY", "COMPETING_OPPORTUNITY"],
  "evidence_refs": ["tape://run-1/step-42"],
  "data_quality": "HEALTHY",
  "strategy_package": {
    "strategy_package_id": "orb",
    "package_hash": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "package_version": "v1.2.0"
  },
  "missing_condition": null,
  "capital_denial": {
    "reason_code": "INSUFFICIENT_CASH",
    "requested": {"raw": 1000000, "scale": 2},
    "granted": {"raw": 0, "scale": 2}
  },
  "competing_opportunity": "KRX:000660:orb@v1.2.0:range-a:DAYS:7",
  "order_ref": null,
  "forward_outcome": null
}"#;

// ── §15 reason vocabulary ────────────────────────────────────────────────────

/// The nine codes are the record's identity on the wire and in every shadow
/// comparison; each must survive `code -> enum -> code` unchanged.
#[test]
fn the_nine_reason_codes_round_trip() {
    for reason in NoTradeReason::ALL {
        assert_eq!(
            NoTradeReason::from_code(reason.code()).expect("known code"),
            reason
        );
        assert_eq!(reason.to_string(), reason.code());
        let json = serde_json::to_string(&reason).expect("serialize");
        assert_eq!(json, format!("\"{}\"", reason.code()));
        assert_eq!(
            serde_json::from_str::<NoTradeReason>(&json).expect("deserialize"),
            reason
        );
    }
}

/// `IMP-70` §15 lists the reasons in one order and aggregates are reported in
/// it. A reordering would silently renumber every stored report.
#[test]
fn all_pins_the_imp70_section_15_order() {
    let codes: Vec<&str> = NoTradeReason::ALL
        .into_iter()
        .map(NoTradeReason::code)
        .collect();
    assert_eq!(
        codes,
        vec![
            "DATA_NOT_READY",
            "FAMILY_MISMATCH",
            "ENTRY_NOT_TRIGGERED",
            "SAFETY_DENY",
            "CAPITAL_DENY",
            "LIQUIDITY_DENY",
            "EXPIRED",
            "COMPETING_OPPORTUNITY",
            "THESIS_INVALIDATED",
        ]
    );
    assert_eq!(NoTradeReason::ALL.len(), 9);

    // The ninth joined at the end (대표님 2026-09-24): the first eight keep
    // their positions, and the derived `Ord` is the `ALL` order, so neither an
    // aggregate iterating `ALL` nor a `BTreeMap` keyed by reason renumbers.
    assert_eq!(NoTradeReason::ALL[7], NoTradeReason::CompetingOpportunity);
    assert_eq!(NoTradeReason::ALL[8], NoTradeReason::ThesisInvalidated);
    assert!(NoTradeReason::ALL.windows(2).all(|pair| pair[0] < pair[1]));
}

/// A code outside the nine is not a new reason to be absorbed; the list is
/// closed, and a near miss of the ninth is no more a code than any other.
#[test]
fn an_unknown_reason_code_is_refused() {
    assert!(matches!(
        NoTradeReason::from_code("WAIT_TRIGGER"),
        Err(TrialError::UnknownCode(code)) if code == "WAIT_TRIGGER"
    ));
    assert!(serde_json::from_str::<NoTradeReason>("\"NO_REASON\"").is_err());
    for near_miss in [
        "THESIS_INVALIDATION",
        "thesis_invalidated",
        "THESIS_INVALIDATED ",
    ] {
        assert!(
            matches!(
                NoTradeReason::from_code(near_miss),
                Err(TrialError::UnknownCode(ref code)) if code == near_miss
            ),
            "{near_miss:?}"
        );
        assert!(serde_json::from_str::<NoTradeReason>(&format!("\"{near_miss}\"")).is_err());
    }
}

/// The sequence `stock-execution`'s `DecisionSide::why_not` carries. That
/// crate compares the strings without interpreting them, so this crate's enum
/// and these strings must be the same fact.
#[test]
fn why_not_codes_are_the_strings_the_shadow_comparison_carries() {
    let reasons = vec![
        NoTradeReason::CapitalDeny,
        NoTradeReason::CompetingOpportunity,
    ];
    let row = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: reasons.clone(),
        competing_opportunity: Some(candidate(HYNIX, 7)),
        ..capital_draft(SAMSUNG, 7, 100_000)
    })
    .expect("record");

    assert_eq!(row.why_not(), vec!["CAPITAL_DENY", "COMPETING_OPPORTUNITY"]);

    let parsed: Vec<NoTradeReason> = row
        .why_not()
        .iter()
        .map(|code| NoTradeReason::from_code(code).expect("known code"))
        .collect();
    assert_eq!(parsed, reasons);
}

/// Order is a fact: it is the order the engine emitted, and the shadow
/// comparison treats a reordering as a divergence.
#[test]
fn the_reason_order_is_preserved_as_emitted() {
    let forward = record_with(
        SAMSUNG,
        7,
        100_000,
        vec![NoTradeReason::SafetyDeny, NoTradeReason::CapitalDeny],
        Quality::Healthy,
    );
    let reversed = record_with(
        SAMSUNG,
        8,
        100_000,
        vec![NoTradeReason::CapitalDeny, NoTradeReason::SafetyDeny],
        Quality::Healthy,
    );
    assert_eq!(forward.why_not(), vec!["SAFETY_DENY", "CAPITAL_DENY"]);
    assert_eq!(reversed.why_not(), vec!["CAPITAL_DENY", "SAFETY_DENY"]);
    assert_ne!(forward.reasons(), reversed.reasons());
}

// ── record invariants ────────────────────────────────────────────────────────

/// A refusal with no named reason is the free text §11 bans from this record.
#[test]
fn a_record_needs_at_least_one_reason() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: Vec::new(),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.reasons"
    ));
}

/// De-duplicating would make two engines that refused for the same causes
/// disagree about how many causes there were.
#[test]
fn a_repeated_reason_is_refused_by_name() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![
            NoTradeReason::CapitalDeny,
            NoTradeReason::SafetyDeny,
            NoTradeReason::CapitalDeny,
        ],
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::DuplicateNoTradeReason { code }) if code == "CAPITAL_DENY"
    ));
}

/// §15 preserves *evidence*; a refusal citing none answers no later question.
#[test]
fn a_record_needs_evidence() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        evidence_refs: Vec::new(),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.evidence_refs"
    ));
}

/// A blank reference is a missing reference wearing a string.
#[test]
fn a_blank_evidence_reference_is_refused() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        evidence_refs: vec!["tape://run-1/step-42".to_string(), "   ".to_string()],
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.evidence_refs[]"
    ));
}

/// Two fields that must always agree are two fields that can disagree, so the
/// constructor refuses instead of trusting one of them.
#[test]
fn the_instrument_must_be_the_one_the_candidate_names() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        instrument_id: instrument(HYNIX),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.instrument_id"
    ));
}

/// The candidate id carries `strategy_id`/`strategy_version`, which
/// `STRATEGY.md` §3-5 makes the package identity. A pin naming another package
/// would let one package's refusal be read back as another's, so both axes are
/// checked and a match is what a record needs to exist at all.
#[test]
fn the_package_must_be_the_strategy_the_candidate_names() {
    let refused_id = NoTradeRecord::new(NoTradeRecordDraft {
        strategy_package: PackagePin::new("pkg-W27", PACKAGE_HASH, STRATEGY_VERSION)
            .expect("package pin"),
        ..draft(SAMSUNG, 7, 100_000)
    });
    match refused_id {
        Err(TrialError::InvalidField {
            ref field,
            ref reason,
        }) => {
            assert_eq!(
                field,
                "no_trade_record.strategy_package.strategy_package_id"
            );
            assert!(
                reason.contains("candidate orb") && reason.contains("package pkg-W27"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("unexpected result: {other:?}"),
    }

    let refused_version = NoTradeRecord::new(NoTradeRecordDraft {
        strategy_package: PackagePin::new(STRATEGY_ID, PACKAGE_HASH, "1.0.0").expect("package pin"),
        ..draft(SAMSUNG, 7, 100_000)
    });
    match refused_version {
        Err(TrialError::InvalidField {
            ref field,
            ref reason,
        }) => {
            assert_eq!(field, "no_trade_record.strategy_package.package_version");
            assert!(
                reason.contains("candidate v1.2.0") && reason.contains("package 1.0.0"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("unexpected result: {other:?}"),
    }

    // The agreeing pin is the only accepted one, and it is preserved verbatim.
    let accepted = record(SAMSUNG, 100_000);
    assert_eq!(accepted.strategy_package().strategy_package_id(), "orb");
    assert_eq!(accepted.strategy_package().package_version(), "v1.2.0");
    assert_eq!(
        accepted.candidate_id().strategy_id(),
        accepted.strategy_package().strategy_package_id()
    );
    assert_eq!(
        accepted.candidate_id().strategy_version(),
        accepted.strategy_package().package_version()
    );
}

/// `DATA_NOT_READY` is claimed on the quality axis. Claimed against `HEALTHY`
/// data it is unfalsifiable, which is the inverse of what §15 stores.
#[test]
fn data_not_ready_cannot_be_claimed_against_healthy_data() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::DataNotReady],
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.data_quality"
    ));

    for quality in [
        Quality::Degraded,
        Quality::Stale,
        Quality::Missing,
        Quality::Unsupported,
        Quality::Conflicted,
    ] {
        let row = record_with(
            SAMSUNG,
            7,
            100_000,
            vec![NoTradeReason::DataNotReady],
            quality,
        );
        assert_eq!(row.data_quality(), quality);
    }
}

/// Other reasons say nothing about the data, so healthy data is compatible
/// with them: the invariant is one-directional on purpose.
#[test]
fn a_non_data_reason_may_sit_on_healthy_data() {
    let row = record(SAMSUNG, 100_000);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert!(row.has_reason(NoTradeReason::EntryNotTriggered));
    assert!(!row.has_reason(NoTradeReason::DataNotReady));
}

// ── forward outcome ──────────────────────────────────────────────────────────

/// The number must be re-derivable, so where it came from is required.
#[test]
fn a_forward_outcome_needs_a_source_ref() {
    assert!(matches!(
        ForwardOutcome::new(200_000, R_MULTIPLE_BP_PER_R, "  "),
        Err(TrialError::InvalidField { ref field, .. }) if field == "forward_outcome.source_ref"
    ));
}

/// A window that starts at or before the decision is not forward: at the
/// decision instant it is the decision read back.
#[test]
fn a_forward_outcome_at_or_before_the_decision_is_refused() {
    let row = record(SAMSUNG, 100_000);

    assert!(matches!(
        row.with_forward_outcome(outcome(100_000, 5_000)),
        Err(TrialError::ForwardOutcomeRegression {
            observed_at_ns: 100_000,
            decided_at_ns: 100_000,
            ..
        })
    ));
    assert!(matches!(
        row.with_forward_outcome(outcome(99_999, 5_000)),
        Err(TrialError::ForwardOutcomeRegression { .. })
    ));

    let labelled = row
        .with_forward_outcome(outcome(100_001, -5_000))
        .expect("one nanosecond later is forward");
    assert_eq!(
        labelled
            .forward_outcome()
            .map(ForwardOutcome::r_multiple_bp),
        Some(-5_000)
    );
    assert_eq!(row.forward_outcome(), None);
}

/// A label that can be replaced is a label chosen after seeing which answer
/// was convenient.
#[test]
fn a_second_forward_outcome_is_refused() {
    let labelled = record(SAMSUNG, 100_000)
        .with_forward_outcome(outcome(200_000, R_MULTIPLE_BP_PER_R))
        .expect("first outcome");
    let samsung = candidate(SAMSUNG, 7).as_str().to_string();

    assert!(matches!(
        labelled.with_forward_outcome(outcome(300_000, -R_MULTIPLE_BP_PER_R)),
        Err(TrialError::ForwardOutcomeAlreadyObserved { ref candidate_id, decided_at_ns })
            if *candidate_id == samsung && decided_at_ns == 100_000
    ));
    assert_eq!(
        labelled
            .forward_outcome()
            .map(ForwardOutcome::r_multiple_bp),
        Some(R_MULTIPLE_BP_PER_R)
    );
}

// ── memory: append-only ──────────────────────────────────────────────────────

/// A restart replay must rebuild the same memory as a continuous run, so the
/// identical row arriving twice is one row, not a refusal.
#[test]
fn recording_the_same_refusal_twice_is_idempotent() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("first");
    memory.record(record(SAMSUNG, 100_000)).expect("replay");

    assert_eq!(memory.len(), 1);
    assert!(!memory.is_empty());
}

/// Two rows that disagree are a fault to be reconciled; the stored one stays.
#[test]
fn a_contradicting_row_names_the_axis_and_keeps_the_stored_one() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("first");
    let before = serde_json::to_string(&memory).expect("serialize");

    let other = record_with(
        SAMSUNG,
        7,
        100_000,
        vec![NoTradeReason::CapitalDeny],
        Quality::Healthy,
    );
    assert!(matches!(
        memory.record(other),
        Err(TrialError::NoTradeContradiction { field, decided_at_ns, .. })
            if field == "reasons" && decided_at_ns == 100_000
    ));

    assert_eq!(memory.len(), 1);
    assert_eq!(serde_json::to_string(&memory).expect("serialize"), before);
    assert_eq!(
        memory
            .get(&NoTradeKey::new(candidate(SAMSUNG, 7), 100_000))
            .expect("row")
            .reasons(),
        &[NoTradeReason::EntryNotTriggered]
    );
}

/// The same candidate refused again on later data is a different fact about a
/// different moment, so it is a second row rather than a contradiction.
#[test]
fn two_refusals_of_one_candidate_at_different_instants_are_two_rows() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 200_000)).expect("second");
    memory.record(record(SAMSUNG, 100_000)).expect("first");

    assert_eq!(memory.len(), 2);
    let instants: Vec<i64> = memory.rows().map(NoTradeRecord::decided_at_ns).collect();
    assert_eq!(instants, vec![100_000, 200_000]);
}

/// Creating the row here would hide a wiring fault behind a successful-looking
/// label.
#[test]
fn attaching_to_an_unrecorded_key_is_refused() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("record");

    let unknown = NoTradeKey::new(candidate(HYNIX, 7), 100_000);
    let hynix = candidate(HYNIX, 7).as_str().to_string();
    assert!(matches!(
        memory.attach_forward_outcome(&unknown, outcome(200_000, 1)),
        Err(TrialError::UnknownNoTradeRecord { ref candidate_id, decided_at_ns })
            if *candidate_id == hynix && decided_at_ns == 100_000
    ));
    assert_eq!(memory.len(), 1);
}

/// A refused attach must leave the stored row exactly as it was — including
/// the outcome it already carried.
#[test]
fn a_refused_attach_leaves_the_row_unchanged() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("record");
    let key = NoTradeKey::new(candidate(SAMSUNG, 7), 100_000);

    // An outcome that does not follow the decision changes nothing.
    assert!(
        memory
            .attach_forward_outcome(&key, outcome(100_000, 1))
            .is_err()
    );
    assert_eq!(
        memory.get(&key).expect("row").forward_outcome(),
        None,
        "a refused attach must not label the row"
    );

    memory
        .attach_forward_outcome(&key, outcome(200_000, 2_500))
        .expect("first outcome");
    let after_first = serde_json::to_string(&memory).expect("serialize");

    assert!(matches!(
        memory.attach_forward_outcome(&key, outcome(300_000, -9_999)),
        Err(TrialError::ForwardOutcomeAlreadyObserved { .. })
    ));
    assert_eq!(
        serde_json::to_string(&memory).expect("serialize"),
        after_first
    );
}

// ── memory: reads ────────────────────────────────────────────────────────────

/// Builds four rows: two unlabelled, one labelled, one carrying two reasons.
fn populated() -> (NoTradeMemory, NoTradeKey) {
    let mut memory = NoTradeMemory::new();
    // Inserted out of key order on purpose.
    memory.record(record(SAMSUNG, 200_000)).expect("samsung 2");
    memory
        .record(record_with(
            HYNIX,
            7,
            150_000,
            vec![NoTradeReason::CapitalDeny, NoTradeReason::SafetyDeny],
            Quality::Healthy,
        ))
        .expect("hynix");
    memory.record(record(SAMSUNG, 100_000)).expect("samsung 1");

    let labelled = NoTradeKey::new(candidate(SAMSUNG, 7), 100_000);
    memory
        .attach_forward_outcome(&labelled, outcome(500_000, 12_345))
        .expect("attach");
    (memory, labelled)
}

/// The work list §15 implies: refusals whose forward window has not been read
/// yet, in one deterministic order.
#[test]
fn unresolved_lists_only_unlabelled_rows_in_key_order() {
    let (memory, labelled) = populated();

    let unresolved: Vec<(String, i64)> = memory
        .unresolved()
        .iter()
        .map(|row| (row.candidate_id().as_str().to_string(), row.decided_at_ns()))
        .collect();

    assert_eq!(
        unresolved,
        vec![
            (candidate(HYNIX, 7).as_str().to_string(), 150_000),
            (candidate(SAMSUNG, 7).as_str().to_string(), 200_000),
        ]
    );
    assert_eq!(
        memory
            .get(&labelled)
            .expect("row")
            .forward_outcome()
            .map(ForwardOutcome::r_multiple_bp),
        Some(12_345)
    );
}

/// Insertion order must not reach the reader: the same three rows recorded in
/// a different sequence produce the same memory and the same listing.
#[test]
fn the_memory_is_independent_of_insertion_order() {
    let (one, _) = populated();

    let mut two = NoTradeMemory::new();
    two.record(record(SAMSUNG, 100_000)).expect("samsung 1");
    two.record(record(SAMSUNG, 200_000)).expect("samsung 2");
    two.record(record_with(
        HYNIX,
        7,
        150_000,
        vec![NoTradeReason::CapitalDeny, NoTradeReason::SafetyDeny],
        Quality::Healthy,
    ))
    .expect("hynix");
    two.attach_forward_outcome(
        &NoTradeKey::new(candidate(SAMSUNG, 7), 100_000),
        outcome(500_000, 12_345),
    )
    .expect("attach");

    assert_eq!(one, two);
    assert_eq!(
        serde_json::to_string(&one).expect("serialize"),
        serde_json::to_string(&two).expect("serialize")
    );
}

/// The aggregate is traceable: the count is the length of the rows behind it,
/// and a row with several reasons is counted under each of them because the
/// reasons are a sequence, not a partition.
#[test]
fn by_reason_collects_every_row_carrying_it() {
    let (memory, _) = populated();

    assert_eq!(memory.by_reason(NoTradeReason::EntryNotTriggered).len(), 2);
    assert_eq!(memory.by_reason(NoTradeReason::CapitalDeny).len(), 1);
    assert_eq!(memory.by_reason(NoTradeReason::SafetyDeny).len(), 1);
    assert!(memory.by_reason(NoTradeReason::Expired).is_empty());

    let capital = memory.by_reason(NoTradeReason::CapitalDeny);
    let safety = memory.by_reason(NoTradeReason::SafetyDeny);
    assert_eq!(capital, safety, "one row carries both reasons");
    assert_eq!(
        capital[0].candidate_id().as_str(),
        candidate(HYNIX, 7).as_str()
    );

    // The listing is in key order, like every other read.
    let entry_rows: Vec<i64> = memory
        .by_reason(NoTradeReason::EntryNotTriggered)
        .iter()
        .map(|row| row.decided_at_ns())
        .collect();
    assert_eq!(entry_rows, vec![100_000, 200_000]);
}

// ── wire ─────────────────────────────────────────────────────────────────────

/// The hand-written wire shape is the contract; the serializer must emit it
/// and the deserializer must rebuild the identical record.
#[test]
fn a_record_round_trips_through_the_hand_written_wire() {
    let parsed: NoTradeRecord = serde_json::from_str(RECORD_JSON).expect("deserialize");
    assert_eq!(parsed, record(SAMSUNG, 100_000));

    let json = serde_json::to_string(&parsed).expect("serialize");
    let again: NoTradeRecord = serde_json::from_str(&json).expect("re-deserialize");
    assert_eq!(again, parsed);
    assert_eq!(parsed.strategy_package().package_hash(), PACKAGE_HASH);
    assert_eq!(
        parsed.evidence_refs(),
        &["tape://run-1/step-42".to_string()]
    );
}

/// A payload may not carry a field nobody validated — including inside the
/// nested package pin and PIT block.
#[test]
fn an_unknown_wire_field_is_refused() {
    let with_extra = RECORD_JSON.replace(
        "\"data_quality\": \"HEALTHY\"",
        "\"data_quality\": \"HEALTHY\",\n  \"note\": \"looked risky\"",
    );
    assert!(serde_json::from_str::<NoTradeRecord>(&with_extra).is_err());

    let nested = RECORD_JSON.replace(
        "\"package_version\": \"v1.2.0\"",
        "\"package_version\": \"v1.2.0\", \"extra\": 1",
    );
    assert!(serde_json::from_str::<NoTradeRecord>(&nested).is_err());

    assert!(
        serde_json::from_str::<ForwardOutcome>(
            r#"{"observed_at_ns": 1, "r_multiple_bp": 0, "source_ref": "x", "note": "y"}"#
        )
        .is_err()
    );
    assert!(serde_json::from_str::<NoTradeMemory>(r#"{"records": [], "note": "y"}"#).is_err());
}

/// Deserialization goes through the constructors, so a stored row cannot carry
/// an invariant the constructors refuse.
#[test]
fn a_stored_row_cannot_smuggle_an_invariant_past_the_constructor() {
    let backdated = RECORD_JSON.replace(
        "\"forward_outcome\": null",
        "\"forward_outcome\": {\"observed_at_ns\": 99000, \"r_multiple_bp\": 10000, \"source_ref\": \"replay://x\"}",
    );
    let error = serde_json::from_str::<NoTradeRecord>(&backdated).expect_err("backdated outcome");
    assert!(
        error.to_string().contains("does not follow the decision"),
        "unexpected error: {error}"
    );

    let no_reason = RECORD_JSON.replace("[\"ENTRY_NOT_TRIGGERED\"]", "[]");
    assert!(serde_json::from_str::<NoTradeRecord>(&no_reason).is_err());

    let wrong_instrument = RECORD_JSON.replace(
        "\"instrument_id\": \"KRX:005930\"",
        "\"instrument_id\": \"KRX:000660\"",
    );
    assert!(serde_json::from_str::<NoTradeRecord>(&wrong_instrument).is_err());

    let unready = RECORD_JSON.replace("[\"ENTRY_NOT_TRIGGERED\"]", "[\"DATA_NOT_READY\"]");
    assert!(serde_json::from_str::<NoTradeRecord>(&unready).is_err());
}

/// The stored row is where an unbound package would actually arrive, so the
/// §3-5 binding is refused on the way in on both axes — not only at the
/// in-process constructor.
#[test]
fn a_stored_row_cannot_pin_another_strategys_package() {
    let foreign_id = RECORD_JSON.replace(
        "\"strategy_package_id\": \"orb\"",
        "\"strategy_package_id\": \"pkg-W27\"",
    );
    let error = serde_json::from_str::<NoTradeRecord>(&foreign_id).expect_err("foreign package id");
    assert!(
        error.to_string().contains("candidate orb")
            && error.to_string().contains("package pkg-W27"),
        "unexpected error: {error}"
    );

    let foreign_version = RECORD_JSON.replace(
        "\"package_version\": \"v1.2.0\"",
        "\"package_version\": \"1.0.0\"",
    );
    let error =
        serde_json::from_str::<NoTradeRecord>(&foreign_version).expect_err("foreign version");
    assert!(
        error.to_string().contains("candidate v1.2.0")
            && error.to_string().contains("package 1.0.0"),
        "unexpected error: {error}"
    );

    // The agreeing payload is the one that parses.
    assert!(serde_json::from_str::<NoTradeRecord>(RECORD_JSON).is_ok());
}

/// The memory is a record list in key order, and reading it back replays every
/// row through `record`.
#[test]
fn the_memory_round_trips_through_the_wire() {
    let (memory, _) = populated();
    let json = serde_json::to_string(&memory).expect("serialize");
    let parsed: NoTradeMemory = serde_json::from_str(&json).expect("deserialize");

    assert_eq!(parsed, memory);
    assert_eq!(parsed.len(), 3);
    assert!(json.starts_with("{\"records\":["));

    let empty: NoTradeMemory = serde_json::from_str(r#"{"records": []}"#).expect("empty");
    assert!(empty.is_empty());
    assert_eq!(empty, NoTradeMemory::new());
}

/// A payload holding two different rows under one key is refused on the way in
/// rather than silently keeping whichever arrived last.
#[test]
fn a_wire_memory_with_two_contradictory_rows_is_refused() {
    let other = RECORD_JSON.replace("[\"ENTRY_NOT_TRIGGERED\"]", "[\"CAPITAL_DENY\"]");
    let payload = format!("{{\"records\": [{RECORD_JSON}, {other}]}}");
    let error = serde_json::from_str::<NoTradeMemory>(&payload).expect_err("contradiction");
    assert!(
        error
            .to_string()
            .contains("already recorded with a different reasons"),
        "unexpected error: {error}"
    );

    // The identical row twice is the idempotent case and stays legal.
    let duplicated = format!("{{\"records\": [{RECORD_JSON}, {RECORD_JSON}]}}");
    let parsed: NoTradeMemory = serde_json::from_str(&duplicated).expect("idempotent");
    assert_eq!(parsed.len(), 1);
}

// ── §11 counterfactual classification ────────────────────────────────────────

/// The three class codes are the record's identity on the wire and in every
/// §11 report; each must survive `code -> enum -> code` unchanged.
#[test]
fn the_three_counterfactual_codes_round_trip() {
    for class in Counterfactual::ALL {
        assert_eq!(
            Counterfactual::from_code(class.code()).expect("known code"),
            class
        );
        assert_eq!(class.to_string(), class.code());
        let json = serde_json::to_string(&class).expect("serialize");
        assert_eq!(json, format!("\"{}\"", class.code()));
        assert_eq!(
            serde_json::from_str::<Counterfactual>(&json).expect("deserialize"),
            class
        );
    }
}

/// §11 lists the three in one order and the quality report is read in it.
#[test]
fn counterfactual_all_pins_the_section_11_order() {
    let codes: Vec<&str> = Counterfactual::ALL
        .into_iter()
        .map(Counterfactual::code)
        .collect();
    assert_eq!(
        codes,
        vec![
            "POLICY_COUNTERFACTUAL",
            "CAPITAL_COUNTERFACTUAL",
            "EXECUTION_COUNTERFACTUAL",
        ]
    );
    assert_eq!(Counterfactual::ALL.len(), 3);
}

/// A fourth class is not absorbed; §11's list is closed.
#[test]
fn an_unknown_counterfactual_code_is_refused() {
    assert!(matches!(
        Counterfactual::from_code("DISCOVERY_COUNTERFACTUAL"),
        Err(TrialError::UnknownCode(code)) if code == "DISCOVERY_COUNTERFACTUAL"
    ));
    assert!(serde_json::from_str::<Counterfactual>("\"POLICY\"").is_err());
}

/// *전략 조건 때문에 안 삼* with no condition named is the claim without the
/// evidence, which is what §11 stores the record to prevent.
#[test]
fn a_policy_counterfactual_must_name_the_missing_condition() {
    let absent = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: None,
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        absent,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.missing_condition"
    ));

    let blank = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: Some("   ".to_string()),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        blank,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.missing_condition" && reason == "must not be blank"
    ));

    let accepted = record(SAMSUNG, 100_000);
    assert_eq!(accepted.counterfactual(), Counterfactual::Policy);
    assert_eq!(accepted.missing_condition(), Some(MISSING_CONDITION));
    assert_eq!(accepted.capital_denial(), None);
    assert_eq!(accepted.order_ref(), None);
}

/// A class that carries another class's evidence would report its cause under
/// the wrong quality, so each foreign axis is refused by name.
#[test]
fn a_class_may_not_carry_another_classs_evidence() {
    let capital_with_condition = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: Some(MISSING_CONDITION.to_string()),
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    match capital_with_condition {
        Err(TrialError::InvalidField {
            ref field,
            ref reason,
        }) => {
            assert_eq!(field, "no_trade_record.missing_condition");
            assert!(
                reason.contains("CAPITAL_COUNTERFACTUAL"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("unexpected result: {other:?}"),
    }

    let execution_with_condition = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: Some(MISSING_CONDITION.to_string()),
        ..execution_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        execution_with_condition,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.missing_condition"
    ));

    let policy_with_denial = NoTradeRecord::new(NoTradeRecordDraft {
        capital_denial: Some(denial()),
        ..draft(SAMSUNG, 7, 100_000)
    });
    match policy_with_denial {
        Err(TrialError::InvalidField {
            ref field,
            ref reason,
        }) => {
            assert_eq!(field, "no_trade_record.capital_denial");
            assert!(
                reason.contains("POLICY_COUNTERFACTUAL"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("unexpected result: {other:?}"),
    }

    let execution_with_denial = NoTradeRecord::new(NoTradeRecordDraft {
        capital_denial: Some(denial()),
        ..execution_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        execution_with_denial,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.capital_denial"
    ));

    let policy_with_order = NoTradeRecord::new(NoTradeRecordDraft {
        order_ref: Some(ORDER_REF.to_string()),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        policy_with_order,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.order_ref"
    ));

    let capital_with_order = NoTradeRecord::new(NoTradeRecordDraft {
        order_ref: Some(ORDER_REF.to_string()),
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        capital_with_order,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.order_ref"
    ));
}

/// *자본 경쟁 탈락* with no record of what was asked and what was given cannot
/// answer the Capital-quality question §11 asks it.
#[test]
fn a_capital_counterfactual_must_record_the_denial() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        capital_denial: None,
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.capital_denial"
    ));

    let accepted = capital_record(SAMSUNG, 7, 100_000);
    assert_eq!(accepted.counterfactual(), Counterfactual::Capital);
    assert_eq!(accepted.missing_condition(), None);
    let recorded = accepted.capital_denial().expect("denial");
    assert_eq!(recorded.reason_code(), "INSUFFICIENT_CASH");
    assert_eq!(recorded.requested(), money(1_000_000));
    assert_eq!(recorded.granted(), money(0));
}

/// §11's own wording binds the class to the reason: a capital counterfactual
/// that names neither capital cause is a class nobody can trace to a refusal.
#[test]
fn a_capital_counterfactual_must_carry_a_capital_reason() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::EntryNotTriggered],
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.reasons"
                && reason.contains("CAPITAL_DENY or COMPETING_OPPORTUNITY")
    ));

    // Either of the two is enough.
    let competing = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::CompetingOpportunity],
        competing_opportunity: Some(candidate(HYNIX, 7)),
        ..capital_draft(SAMSUNG, 7, 100_000)
    })
    .expect("competing-opportunity capital record");
    assert_eq!(competing.counterfactual(), Counterfactual::Capital);
}

/// Beyond the implications §11 states, the policy and execution classes stay
/// unconstrained on the reason axis: §11 and §15 publish no table, and
/// refusing a combination neither document forbids would drop refusals that
/// really happened (module `SPEC_CONFLICT`).
#[test]
fn an_uncontracted_class_reason_pair_is_accepted() {
    let safety_policy = record_with(
        SAMSUNG,
        7,
        100_000,
        vec![NoTradeReason::SafetyDeny, NoTradeReason::CapitalDeny],
        Quality::Healthy,
    );
    assert_eq!(safety_policy.counterfactual(), Counterfactual::Policy);
    assert!(safety_policy.has_reason(NoTradeReason::CapitalDeny));

    let liquidity_execution = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::LiquidityDeny],
        ..execution_draft(SAMSUNG, 7, 100_000)
    })
    .expect("liquidity execution record");
    assert_eq!(
        liquidity_execution.counterfactual(),
        Counterfactual::Execution
    );
}

/// The ninth code (대표님 2026-09-24): a thesis invalidated before entry is the
/// strategy's own condition, so it is a policy counterfactual whose evidence
/// is the invalidation condition — and it is read back under its own reason
/// and inside the policy partition.
#[test]
fn a_thesis_invalidated_refusal_is_a_policy_counterfactual() {
    let row = NoTradeRecord::new(thesis_draft(SAMSUNG, 7, 100_000)).expect("policy row");
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(row.why_not(), vec!["THESIS_INVALIDATED"]);
    assert_eq!(row.missing_condition(), Some(INVALIDATION));
    assert_eq!(row.capital_denial(), None);
    assert_eq!(row.order_ref(), None);

    let json = serde_json::to_string(&row).expect("serialize");
    assert!(
        json.contains("\"reasons\":[\"THESIS_INVALIDATED\"]"),
        "{json}"
    );
    let back: NoTradeRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, row);

    // It sits beside the other policy reasons the engine emitted, in order.
    let with_trigger = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![
            NoTradeReason::EntryNotTriggered,
            NoTradeReason::ThesisInvalidated,
        ],
        ..thesis_draft(SAMSUNG, 8, 100_000)
    })
    .expect("two policy reasons");
    assert_eq!(
        with_trigger.why_not(),
        vec!["ENTRY_NOT_TRIGGERED", "THESIS_INVALIDATED"]
    );

    let mut memory = NoTradeMemory::new();
    memory.record(row).expect("thesis row");
    memory
        .record(capital_record(HYNIX, 7, 150_000))
        .expect("capital row");
    let thesis = memory.by_reason(NoTradeReason::ThesisInvalidated);
    assert_eq!(thesis.len(), 1);
    assert_eq!(memory.by_counterfactual(Counterfactual::Policy), thesis);
}

/// `THESIS_INVALIDATED` ⇒ `POLICY_COUNTERFACTUAL` (`STRATEGY.md` §11 *반사실은
/// POLICY_COUNTERFACTUAL 만*). Each refused row below satisfies every other
/// rule of its class, so the pairing is the only thing refused; and the same
/// row without the ninth code is legal, which is the success boundary.
#[test]
fn thesis_invalidated_is_refused_on_the_capital_and_execution_classes() {
    let capital = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::CapitalDeny, NoTradeReason::ThesisInvalidated],
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(
        matches!(
            capital,
            Err(TrialError::InvalidField { ref field, ref reason })
                if field == "no_trade_record.counterfactual"
                    && reason.contains("POLICY_COUNTERFACTUAL only")
                    && reason.contains("CAPITAL_COUNTERFACTUAL")
        ),
        "{capital:?}"
    );

    let execution = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::ThesisInvalidated],
        ..execution_draft(SAMSUNG, 7, 100_000)
    });
    assert!(
        matches!(
            execution,
            Err(TrialError::InvalidField { ref field, ref reason })
                if field == "no_trade_record.counterfactual"
                    && reason.contains("EXECUTION_COUNTERFACTUAL")
        ),
        "{execution:?}"
    );

    // Alone on a capital row it is the same refusal: the pairing is judged
    // before the capital class's own reason rule.
    let alone = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::ThesisInvalidated],
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(
        matches!(
            alone,
            Err(TrialError::InvalidField { ref field, .. })
                if field == "no_trade_record.counterfactual"
        ),
        "{alone:?}"
    );

    // Without the ninth code both rows are legal.
    let capital_row = NoTradeRecord::new(capital_draft(SAMSUNG, 7, 100_000)).expect("capital");
    assert!(!capital_row.has_reason(NoTradeReason::ThesisInvalidated));
    let execution_row = execution_record(SAMSUNG, 7, 100_000);
    assert!(!execution_row.has_reason(NoTradeReason::ThesisInvalidated));
}

/// The evidence axis is the policy class's own: a thesis invalidated with no
/// condition named is the claim without the evidence.
#[test]
fn thesis_invalidated_must_name_the_invalidation_condition() {
    let unnamed = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: None,
        ..thesis_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        unnamed,
        Err(TrialError::InvalidField { ref field, .. })
            if field == "no_trade_record.missing_condition"
    ));

    let blank = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: Some("  ".to_string()),
        ..thesis_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        blank,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.missing_condition" && reason == "must not be blank"
    ));
}

/// A stored row goes through the same rule: the ninth code on a capital row is
/// refused on the way in, and on a policy row it parses.
#[test]
fn a_stored_row_cannot_carry_thesis_invalidated_off_the_policy_class() {
    let capital = CAPITAL_RECORD_JSON.replace(
        "[\"CAPITAL_DENY\", \"COMPETING_OPPORTUNITY\"]",
        "[\"CAPITAL_DENY\", \"COMPETING_OPPORTUNITY\", \"THESIS_INVALIDATED\"]",
    );
    assert_ne!(
        capital, CAPITAL_RECORD_JSON,
        "the reasons must be on the wire"
    );
    let error = serde_json::from_str::<NoTradeRecord>(&capital).expect_err("thesis on capital");
    assert!(
        error.to_string().contains("POLICY_COUNTERFACTUAL only"),
        "unexpected error: {error}"
    );

    let policy = RECORD_JSON.replace("[\"ENTRY_NOT_TRIGGERED\"]", "[\"THESIS_INVALIDATED\"]");
    assert_ne!(policy, RECORD_JSON, "the reasons must be on the wire");
    let parsed: NoTradeRecord = serde_json::from_str(&policy).expect("policy thesis row");
    assert_eq!(parsed.reasons(), &[NoTradeReason::ThesisInvalidated]);
    assert_eq!(parsed.counterfactual(), Counterfactual::Policy);
}

/// *주문했으나 미체결·부분 체결* is a statement about an order, so the order is
/// what makes it checkable.
#[test]
fn an_execution_counterfactual_must_name_the_order() {
    let absent = NoTradeRecord::new(NoTradeRecordDraft {
        order_ref: None,
        ..execution_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        absent,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.order_ref"
    ));

    let blank = NoTradeRecord::new(NoTradeRecordDraft {
        order_ref: Some("  ".to_string()),
        ..execution_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        blank,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.order_ref" && reason == "must not be blank"
    ));

    let accepted = execution_record(SAMSUNG, 7, 100_000);
    assert_eq!(accepted.counterfactual(), Counterfactual::Execution);
    assert_eq!(accepted.order_ref(), Some(ORDER_REF));
    assert_eq!(accepted.missing_condition(), None);
    assert_eq!(accepted.capital_denial(), None);
}

/// The competing candidate is bound to the reason, not to the class: claiming
/// `COMPETING_OPPORTUNITY` without naming the winner, or naming one without
/// claiming it, are both refused.
#[test]
fn a_competing_opportunity_is_required_exactly_when_it_is_claimed() {
    let unnamed = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::CompetingOpportunity],
        competing_opportunity: None,
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        unnamed,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.competing_opportunity"
                && reason.contains("took the capital")
    ));

    let unexpected = NoTradeRecord::new(NoTradeRecordDraft {
        competing_opportunity: Some(candidate(HYNIX, 7)),
        ..draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        unexpected,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.competing_opportunity"
                && reason.contains("only a COMPETING_OPPORTUNITY")
    ));

    let accepted = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![
            NoTradeReason::CapitalDeny,
            NoTradeReason::CompetingOpportunity,
        ],
        competing_opportunity: Some(candidate(HYNIX, 7)),
        ..capital_draft(SAMSUNG, 7, 100_000)
    })
    .expect("record");
    assert_eq!(
        accepted.competing_opportunity().map(CandidateId::as_str),
        Some(candidate(HYNIX, 7).as_str())
    );
}

/// A candidate cannot outrank itself; a record that said so would report a
/// competition that never took place.
#[test]
fn a_competing_opportunity_may_not_be_the_record_itself() {
    let refused = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::CompetingOpportunity],
        competing_opportunity: Some(candidate(SAMSUNG, 7)),
        ..capital_draft(SAMSUNG, 7, 100_000)
    });
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "no_trade_record.competing_opportunity"
                && reason.contains("cannot outrank itself")
    ));

    // The same instrument at a different epoch is a different candidate, so it
    // is a legal competitor.
    let other_epoch = NoTradeRecord::new(NoTradeRecordDraft {
        reasons: vec![NoTradeReason::CompetingOpportunity],
        competing_opportunity: Some(candidate(SAMSUNG, 8)),
        ..capital_draft(SAMSUNG, 7, 100_000)
    })
    .expect("record");
    assert_eq!(
        other_epoch.competing_opportunity().map(CandidateId::as_str),
        Some(candidate(SAMSUNG, 8).as_str())
    );
}

/// The denial must be a code and two comparable amounts, or the Capital
/// measurement is a number nobody can read back.
#[test]
fn a_capital_denial_needs_a_code_and_two_comparable_amounts() {
    assert!(matches!(
        CapitalDenial::new("   ", money(100), money(0)),
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "capital_denial.reason_code" && reason == "must not be blank"
    ));
    assert!(matches!(
        CapitalDenial::new("insufficient cash", money(100), money(0)),
        Err(TrialError::InvalidField { ref field, .. }) if field == "capital_denial.reason_code"
    ));
    assert!(matches!(
        CapitalDenial::new("1ST_LIMIT", money(100), money(0)),
        Err(TrialError::InvalidField { ref field, .. }) if field == "capital_denial.reason_code"
    ));

    assert!(matches!(
        CapitalDenial::new(
            "INSUFFICIENT_CASH",
            money(100),
            Money::new(0, 4).expect("money")
        ),
        Err(TrialError::ScaleMismatch { ref field, expected: 2, found: 4 })
            if field == "capital_denial.granted"
    ));

    assert!(matches!(
        CapitalDenial::new("INSUFFICIENT_CASH", money(0), money(0)),
        Err(TrialError::InvalidField { ref field, .. }) if field == "capital_denial.requested"
    ));
    assert!(matches!(
        CapitalDenial::new("INSUFFICIENT_CASH", money(100), money(-1)),
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "capital_denial.granted" && reason == "must not be negative"
    ));
    assert!(matches!(
        CapitalDenial::new("INSUFFICIENT_CASH", money(100), money(100)),
        Err(TrialError::InvalidField { ref field, ref reason })
            if field == "capital_denial.granted" && reason.contains("full grant is not a denial")
    ));

    // A partial grant is a denial of the rest, and the two amounts say how much.
    let partial =
        CapitalDenial::new("PENDING_EXPOSURE_LIMIT", money(100), money(40)).expect("partial");
    assert_eq!(partial.reason_code(), "PENDING_EXPOSURE_LIMIT");
    assert_eq!(partial.requested().raw(), 100);
    assert_eq!(partial.granted().raw(), 40);
    assert_eq!(partial.requested().scale(), partial.granted().scale());
}

/// The §11 read: each row has exactly one class, so the three results are
/// disjoint and together they are the whole memory.
#[test]
fn by_counterfactual_partitions_the_memory() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("policy 1");
    memory.record(record(SAMSUNG, 200_000)).expect("policy 2");
    memory
        .record(capital_record(HYNIX, 7, 150_000))
        .expect("capital");
    memory
        .record(execution_record(HYNIX, 8, 150_000))
        .expect("execution");

    let policy = memory.by_counterfactual(Counterfactual::Policy);
    let capital = memory.by_counterfactual(Counterfactual::Capital);
    let execution = memory.by_counterfactual(Counterfactual::Execution);

    assert_eq!(policy.len(), 2);
    assert_eq!(capital.len(), 1);
    assert_eq!(execution.len(), 1);
    assert_eq!(policy.len() + capital.len() + execution.len(), memory.len());

    // In key order, like every other read.
    let policy_instants: Vec<i64> = policy.iter().map(|row| row.decided_at_ns()).collect();
    assert_eq!(policy_instants, vec![100_000, 200_000]);

    assert_eq!(
        capital[0].candidate_id().as_str(),
        candidate(HYNIX, 7).as_str()
    );
    assert_eq!(
        execution[0].candidate_id().as_str(),
        candidate(HYNIX, 8).as_str()
    );

    // The class partition and the reason grouping answer different questions:
    // a capital reason can sit on a policy row, so the two are not the same cut.
    let capital_reason = memory.by_reason(NoTradeReason::CapitalDeny);
    assert_eq!(capital_reason.len(), 1);
    assert_eq!(capital_reason, capital);
}

/// Two rows of one key that disagree about the class or about a class axis are
/// a contradiction like any other: the axis is named and the stored row stays.
#[test]
fn a_contradicting_class_axis_names_itself_and_keeps_the_stored_row() {
    let mut memory = NoTradeMemory::new();
    memory.record(record(SAMSUNG, 100_000)).expect("stored");
    let before = serde_json::to_string(&memory).expect("serialize");

    assert!(matches!(
        memory.record(capital_record(SAMSUNG, 7, 100_000)),
        Err(TrialError::NoTradeContradiction { field, .. }) if field == "counterfactual"
    ));

    let other_condition = NoTradeRecord::new(NoTradeRecordDraft {
        missing_condition: Some("orb.volume_confirmed".to_string()),
        ..draft(SAMSUNG, 7, 100_000)
    })
    .expect("record");
    assert!(matches!(
        memory.record(other_condition),
        Err(TrialError::NoTradeContradiction { field, .. }) if field == "missing_condition"
    ));

    assert_eq!(memory.len(), 1);
    assert_eq!(serde_json::to_string(&memory).expect("serialize"), before);
    assert_eq!(
        memory
            .get(&NoTradeKey::new(candidate(SAMSUNG, 7), 100_000))
            .expect("row")
            .missing_condition(),
        Some(MISSING_CONDITION)
    );
}

/// The hand-written capital wire shape is the contract — the class, the three
/// §11 axes and the money shape — and it must round-trip unchanged.
#[test]
fn a_capital_record_round_trips_through_the_hand_written_wire() {
    let parsed: NoTradeRecord = serde_json::from_str(CAPITAL_RECORD_JSON).expect("deserialize");

    assert_eq!(parsed.counterfactual(), Counterfactual::Capital);
    assert_eq!(
        parsed.why_not(),
        vec!["CAPITAL_DENY", "COMPETING_OPPORTUNITY"]
    );
    assert_eq!(
        parsed.capital_denial().map(CapitalDenial::reason_code),
        Some("INSUFFICIENT_CASH")
    );
    assert_eq!(
        parsed.capital_denial().map(CapitalDenial::requested),
        Some(money(1_000_000))
    );
    assert_eq!(
        parsed.competing_opportunity().map(CandidateId::as_str),
        Some(candidate(HYNIX, 7).as_str())
    );
    assert_eq!(parsed.missing_condition(), None);
    assert_eq!(parsed.order_ref(), None);

    let json = serde_json::to_string(&parsed).expect("serialize");
    let again: NoTradeRecord = serde_json::from_str(&json).expect("re-deserialize");
    assert_eq!(again, parsed);

    // The execution class round-trips through the serializer's own output too.
    let execution = execution_record(SAMSUNG, 7, 100_000);
    let json = serde_json::to_string(&execution).expect("serialize");
    let back: NoTradeRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, execution);
    assert_eq!(back.order_ref(), Some(ORDER_REF));
}

/// Deserialization goes through the constructor, so the class rules hold on
/// the way in — which is where a hand-edited or migrated row actually arrives.
#[test]
fn a_stored_row_cannot_smuggle_a_class_rule_past_the_constructor() {
    // A class is required: there is no default counterfactual.
    let classless = RECORD_JSON.replace("\"counterfactual\": \"POLICY_COUNTERFACTUAL\",", "");
    assert!(serde_json::from_str::<NoTradeRecord>(&classless).is_err());

    let unknown_class = RECORD_JSON.replace("POLICY_COUNTERFACTUAL", "DISCOVERY_COUNTERFACTUAL");
    assert!(serde_json::from_str::<NoTradeRecord>(&unknown_class).is_err());

    // A policy row that dropped its condition.
    let conditionless = RECORD_JSON.replace(
        "\"missing_condition\": \"orb.range_break_confirmed\"",
        "\"missing_condition\": null",
    );
    let error =
        serde_json::from_str::<NoTradeRecord>(&conditionless).expect_err("no missing_condition");
    assert!(
        error.to_string().contains("missing_condition"),
        "unexpected error: {error}"
    );

    // A capital row whose denial granted everything it asked for.
    let full_grant = CAPITAL_RECORD_JSON.replace(
        "\"granted\": {\"raw\": 0, \"scale\": 2}",
        "\"granted\": {\"raw\": 1000000, \"scale\": 2}",
    );
    let error = serde_json::from_str::<NoTradeRecord>(&full_grant).expect_err("full grant");
    assert!(
        error.to_string().contains("full grant is not a denial"),
        "unexpected error: {error}"
    );

    // A capital row naming itself as its own competitor.
    let self_competing = CAPITAL_RECORD_JSON.replace(
        "\"competing_opportunity\": \"KRX:000660:orb@v1.2.0:range-a:DAYS:7\"",
        "\"competing_opportunity\": \"KRX:005930:orb@v1.2.0:range-a:DAYS:7\"",
    );
    let error =
        serde_json::from_str::<NoTradeRecord>(&self_competing).expect_err("self competition");
    assert!(
        error.to_string().contains("cannot outrank itself"),
        "unexpected error: {error}"
    );

    // A policy row wearing an order reference.
    let policy_order = RECORD_JSON.replace("\"order_ref\": null", "\"order_ref\": \"order://x\"");
    let error = serde_json::from_str::<NoTradeRecord>(&policy_order).expect_err("policy order");
    assert!(
        error.to_string().contains("order_ref"),
        "unexpected error: {error}"
    );

    // The nested denial validates its own fields, and takes no extra ones.
    let nested_extra = CAPITAL_RECORD_JSON.replace(
        "\"reason_code\": \"INSUFFICIENT_CASH\"",
        "\"reason_code\": \"INSUFFICIENT_CASH\", \"note\": \"tight day\"",
    );
    assert!(serde_json::from_str::<NoTradeRecord>(&nested_extra).is_err());

    let lower_case = CAPITAL_RECORD_JSON.replace("INSUFFICIENT_CASH", "insufficient_cash");
    assert!(serde_json::from_str::<NoTradeRecord>(&lower_case).is_err());

    // The agreeing payloads are the ones that parse.
    assert!(serde_json::from_str::<NoTradeRecord>(RECORD_JSON).is_ok());
    assert!(serde_json::from_str::<NoTradeRecord>(CAPITAL_RECORD_JSON).is_ok());
}
