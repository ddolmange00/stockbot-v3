//! Golden Decision Tape v2 goldens: the link log and the paths derived from it
//! (`plan/impl/IMP-70-VALIDATION.md` §10, rule `golden_decision_tape.v2`).
//!
//! A live run interleaves its chains, fills one order in parts and decides on
//! a position from the scenario the position was opened on. What is pinned
//! here is that a tape records those links once each, in the order they were
//! issued, and derives one path per leaf; that `after` keeps an exit from being
//! recorded before the position it manages exists; that every link counts once
//! and is hashed with its own facts; that a replayed log is the same tape; and
//! that what no run could have produced — two links on one key anywhere, a
//! second copy of a link however it differs, a cause recorded after its
//! effect, a link caused by a later kind — is refused by name, in an order
//! that does not depend on how the links arrived.

use sha2::{Digest, Sha256};
use stock_domain::time::OrderingKey;
use stock_runtime::error::TapeError;
use stock_runtime::event::EventId;
use stock_runtime::tape::{
    CapitalOpening, DecisionStep, DecisionTape, NumericTolerance, StepItem, StepKind, TAPE_RULE_ID,
    TapeLink, TerminalAccounting, assemble_paths,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

const CAND: StepKind = StepKind::CandidateTransition;
const SCN: StepKind = StepKind::ScenarioRevision;
const INTENT: StepKind = StepKind::EntryPmIntent;
const CAPITAL: StepKind = StepKind::CapitalDecision;
const ORDER: StepKind = StepKind::OrderIntent;
const FILL: StepKind = StepKind::Fill;
const POSITION: StepKind = StepKind::PositionMutation;
const OUTCOME: StepKind = StepKind::Outcome;

fn hex64(c: char) -> String {
    core::iter::repeat_n(c, 64).collect()
}

/// One fingerprint per kind, distinguishable at a glance in a failure.
fn fingerprint(kind: StepKind) -> String {
    hex64(['a', 'b', 'c', 'd', 'e', 'f', '0', '1'][kind.index()])
}

fn event(id: &str) -> EventId {
    EventId::new(id).expect("event id")
}

/// The causal key of the link `item_id` at delivery position `seq`; the
/// `stable_id` is the item id, as the scan producer writes it.
fn key(seq: u64, item_id: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 2,
        source_seq: seq,
        stable_id: item_id.to_string(),
    }
}

fn item_at(kind: StepKind, item_id: &str, ordering: OrderingKey) -> StepItem {
    StepItem::new(kind, item_id, fingerprint(kind), ordering, Vec::new()).expect("step item")
}

/// The link naming `item_id` as a `kind` at `seq`, caused by `parent`
/// (`None` for a root), having read `facts`.
fn link(
    kind: StepKind,
    item_id: &str,
    seq: u64,
    parent: Option<(StepKind, &str)>,
    facts: &[&str],
) -> TapeLink {
    TapeLink::new(
        parent.map(|(kind, id)| TapeLink::link_id_for(kind, id)),
        facts.iter().map(|fact| event(fact)).collect(),
        item_at(kind, item_id, key(seq, item_id)),
    )
}

/// A tape recording `links` in the order given.
fn tape_of(links: impl IntoIterator<Item = TapeLink>) -> DecisionTape {
    DecisionTape::from_links(links).expect("links in issuance order")
}

fn sealed(mut tape: DecisionTape) -> DecisionTape {
    tape.seal(
        TerminalAccounting::new(10_000, 0, 0, 0, 0, 0, 2).expect("terminal"),
        &CapitalOpening::new(10_000, 0, 0, 2).expect("opening"),
    )
    .expect("seal");
    tape
}

/// The item ids of a path, root first.
fn ids(step: &DecisionStep) -> Vec<&str> {
    step.slots()
        .into_iter()
        .filter_map(|(_, item)| item.map(StepItem::id))
        .collect()
}

/// The market facts of a path, in the order the path carries them.
fn facts(step: &DecisionStep) -> Vec<&str> {
    step.market_fact_ids().iter().map(EventId::as_str).collect()
}

/// Candidate A's prefix, then candidate B's, then A's capital decision and
/// order, then B's, then A's fill — the order a live run interleaves them in.
/// Each capital decision read the account snapshot, the fill its execution
/// update.
fn interleaved(base: u64) -> Vec<TapeLink> {
    vec![
        link(CAND, "a", base + 1, None, &["fact-a"]),
        link(SCN, "a-scn", base + 2, Some((CAND, "a")), &[]),
        link(INTENT, "a-entry", base + 3, Some((SCN, "a-scn")), &[]),
        link(CAND, "b", base + 4, None, &["fact-b"]),
        link(SCN, "b-scn", base + 5, Some((CAND, "b")), &[]),
        link(INTENT, "b-entry", base + 6, Some((SCN, "b-scn")), &[]),
        link(
            CAPITAL,
            "a-cap",
            base + 7,
            Some((INTENT, "a-entry")),
            &["account-1"],
        ),
        link(ORDER, "a-ord", base + 8, Some((CAPITAL, "a-cap")), &[]),
        link(
            CAPITAL,
            "b-cap",
            base + 9,
            Some((INTENT, "b-entry")),
            &["account-1"],
        ),
        link(ORDER, "b-ord", base + 10, Some((CAPITAL, "b-cap")), &[]),
        link(
            FILL,
            "a-fill",
            base + 11,
            Some((ORDER, "a-ord")),
            &["exec-a-1"],
        ),
    ]
}

/// One entry whose order filled in two parts, each part mutating the
/// position: nine links.
fn partial_fills(base: u64) -> Vec<TapeLink> {
    vec![
        link(CAND, "c", base + 1, None, &["fact-c"]),
        link(SCN, "c-scn", base + 2, Some((CAND, "c")), &[]),
        link(INTENT, "c-entry", base + 3, Some((SCN, "c-scn")), &[]),
        link(CAPITAL, "c-cap", base + 4, Some((INTENT, "c-entry")), &[]),
        link(ORDER, "c-ord", base + 5, Some((CAPITAL, "c-cap")), &[]),
        link(
            FILL,
            "c-fill-1",
            base + 6,
            Some((ORDER, "c-ord")),
            &["exec-c-1"],
        ),
        link(POSITION, "c-pos-1", base + 7, Some((FILL, "c-fill-1")), &[]),
        link(
            FILL,
            "c-fill-2",
            base + 8,
            Some((ORDER, "c-ord")),
            &["exec-c-2"],
        ),
        link(POSITION, "c-pos-2", base + 9, Some((FILL, "c-fill-2")), &[]),
    ]
}

/// An entry that filled, then a position-management exit decided on the
/// scenario revision the position was opened on and following the position's
/// latest mutation. Exits carry no capital link.
fn entry_and_exit(base: u64) -> Vec<TapeLink> {
    vec![
        link(CAND, "d", base + 1, None, &["fact-d"]),
        link(SCN, "d-scn", base + 2, Some((CAND, "d")), &[]),
        link(INTENT, "d-entry", base + 3, Some((SCN, "d-scn")), &[]),
        link(CAPITAL, "d-cap", base + 4, Some((INTENT, "d-entry")), &[]),
        link(ORDER, "d-ord", base + 5, Some((CAPITAL, "d-cap")), &[]),
        link(
            FILL,
            "d-fill",
            base + 6,
            Some((ORDER, "d-ord")),
            &["exec-d-1"],
        ),
        link(POSITION, "d-pos", base + 7, Some((FILL, "d-fill")), &[]),
        link(
            INTENT,
            "d-exit",
            base + 8,
            Some((SCN, "d-scn")),
            &["fact-d-stop"],
        )
        .with_after(TapeLink::link_id_for(POSITION, "d-pos")),
        link(ORDER, "d-exit-ord", base + 9, Some((INTENT, "d-exit")), &[]),
        link(
            FILL,
            "d-exit-fill",
            base + 10,
            Some((ORDER, "d-exit-ord")),
            &["exec-d-2"],
        ),
        link(
            POSITION,
            "d-exit-pos",
            base + 11,
            Some((FILL, "d-exit-fill")),
            &[],
        ),
        link(
            OUTCOME,
            "d-outcome",
            base + 12,
            Some((POSITION, "d-exit-pos")),
            &[],
        ),
    ]
}

/// An ARM transition — a candidate-only root, item id
/// `entry-arm:<candidate>@<scenario revision>` — and the entry prefix the same
/// candidate produced when it later triggered.
fn armed_then_entered(base: u64) -> Vec<TapeLink> {
    vec![
        link(CAND, "entry-arm:e@1", base + 1, None, &["bar-e-1"]),
        link(CAND, "e", base + 2, None, &["bar-e-2"]),
        link(SCN, "e-scn", base + 3, Some((CAND, "e")), &[]),
        link(INTENT, "e-entry", base + 4, Some((SCN, "e-scn")), &[]),
    ]
}

/// Every scenario above in one run, each on its own stretch of the sequence,
/// in issuance order.
fn everything() -> Vec<TapeLink> {
    let mut links = interleaved(0);
    links.extend(partial_fills(100));
    links.extend(entry_and_exit(200));
    links.extend(armed_then_entered(300));
    links
}

/// `links` in the order their keys say they were issued.
fn by_key(mut links: Vec<TapeLink>) -> Vec<TapeLink> {
    links.sort_by(|left, right| left.item.ordering().cmp(right.item.ordering()));
    links
}

/// The wire of `tape` with `edit` applied to its link list.
fn edited_wire(tape: &DecisionTape, edit: impl FnOnce(&mut Vec<serde_json::Value>)) -> String {
    let mut value = serde_json::to_value(tape).expect("serialize");
    edit(
        value["links"]
            .as_array_mut()
            .expect("the wire carries a link list"),
    );
    value.to_string()
}

// ── the rule id and the framing ──────────────────────────────────────────────

/// The digest leads with the rule the tape was admitted under. Computed here
/// independently of the crate, so the pin is two implementations agreeing.
#[test]
fn the_v2_rule_id_leads_every_digest() {
    assert_eq!(TAPE_RULE_ID, "golden_decision_tape.v2");
    let genesis = "golden_decision_tape.v2\ngenesis=23:golden_decision_tape.v2\n";
    assert_eq!(
        DecisionTape::new().causal_hash(),
        hex::encode(Sha256::digest(genesis.as_bytes()))
    );
}

/// The project framing rule, written out here so the digest below compares
/// two independent implementations.
fn framed(value: &str) -> String {
    format!("{}:{value}", value.len())
}

fn framed_option(value: Option<&str>) -> String {
    value.map_or_else(|| "-".to_string(), |value| format!("+{}", framed(value)))
}

/// A link is framed with its id, both causal references, its own facts and
/// its item — pinned against a re-implementation, with an `after` present.
#[test]
fn a_link_is_framed_with_its_references_and_its_own_facts() {
    let first = link(CAND, "r1", 1, None, &["f1"]);
    let second =
        link(CAND, "r2", 2, None, &["f2", "f3"]).with_after(TapeLink::link_id_for(CAND, "r1"));
    let tape = tape_of([first.clone(), second.clone()]);

    let item_frame = |kind: StepKind, id: &str, seq: u64| {
        let ordering = format!(
            "engine_delivery_seq={}\npriority_class={}\nsource_seq={}\nstable_id={}\n",
            framed(&seq.to_string()),
            framed("2"),
            framed(&seq.to_string()),
            framed(id)
        );
        format!(
            "kind={}\nid={}\nsemantic_fingerprint={}\nordering={}\nnumeric_count={}\n",
            framed(kind.code()),
            framed(id),
            framed(&fingerprint(kind)),
            framed(&ordering),
            framed("0")
        )
    };
    let link_frame = |link: &TapeLink, facts: &[&str], seq: u64| {
        let mut frame = format!(
            "link_id={}\nparent={}\nafter={}\nmarket_fact_count={}\n",
            framed(&link.link_id),
            framed_option(link.parent.as_deref()),
            framed_option(link.after.as_deref()),
            framed(&facts.len().to_string())
        );
        for fact in facts {
            frame.push_str(&format!("market_fact_id={}\n", framed(fact)));
        }
        frame.push_str(&format!(
            "item={}\n",
            framed(&item_frame(link.item.kind(), link.item.id(), seq))
        ));
        frame
    };
    let digest = |input: String| hex::encode(Sha256::digest(input.as_bytes()));

    let mut previous = digest(format!(
        "{TAPE_RULE_ID}\ngenesis={}\n",
        framed(TAPE_RULE_ID)
    ));
    for (index, (link, facts, seq)) in [(&first, &["f1"][..], 1), (&second, &["f2", "f3"][..], 2)]
        .into_iter()
        .enumerate()
    {
        previous = digest(format!(
            "{TAPE_RULE_ID}\nprevious={}\nindex={}\nlink={}\n",
            framed(&previous),
            framed(&index.to_string()),
            framed(&link_frame(link, facts, seq))
        ));
    }
    assert_eq!(tape.causal_hash(), previous);
}

// ── the log and its paths ────────────────────────────────────────────────────

#[test]
fn interleaved_chains_are_one_log_and_two_paths() {
    let links = interleaved(0);
    let tape = tape_of(links.clone());
    assert_eq!(tape.links(), links.as_slice(), "recorded as issued");
    assert_eq!(tape.event_count(), 11);
    assert_eq!(tape.step_count(), 2);

    // B's order (seq 10) was issued before A's fill (seq 11), so B's path
    // comes first although A's began first.
    let paths = tape.paths().expect("paths");
    assert_eq!(ids(&paths[0]), ["b", "b-scn", "b-entry", "b-cap", "b-ord"]);
    assert_eq!(facts(&paths[0]), ["fact-b", "account-1"]);
    assert_eq!(
        ids(&paths[1]),
        ["a", "a-scn", "a-entry", "a-cap", "a-ord", "a-fill"]
    );
    assert_eq!(facts(&paths[1]), ["fact-a", "account-1", "exec-a-1"]);
    assert_eq!(assemble_paths(&links).expect("assemble"), paths);
}

/// "9 links = 9": each link counts once however many paths it lies on.
#[test]
fn a_partially_filled_order_is_nine_links_on_two_paths() {
    let tape = tape_of(partial_fills(0));
    assert_eq!(tape.event_count(), 9);
    assert_eq!(tape.semantic_fingerprints().len(), 9);
    assert_eq!(tape.step_count(), 2);

    let paths = tape.paths().expect("paths");
    assert_eq!(
        ids(&paths[0]),
        [
            "c", "c-scn", "c-entry", "c-cap", "c-ord", "c-fill-1", "c-pos-1"
        ]
    );
    assert_eq!(facts(&paths[0]), ["fact-c", "exec-c-1"]);
    assert_eq!(
        ids(&paths[1]),
        [
            "c", "c-scn", "c-entry", "c-cap", "c-ord", "c-fill-2", "c-pos-2"
        ]
    );
    assert_eq!(facts(&paths[1]), ["fact-c", "exec-c-2"]);
    // Derived paths repeat the shared prefix; the log does not.
    assert_eq!(
        paths.iter().map(DecisionStep::item_count).sum::<usize>(),
        14
    );
    for kind in [CAND, SCN, INTENT, CAPITAL, ORDER] {
        assert_eq!(paths[0].item(kind), paths[1].item(kind), "{kind}");
    }

    // One step cannot hold both fills — which is why a path is derived.
    let both_fills: Vec<StepItem> = partial_fills(0)
        .into_iter()
        .filter(|link| link.item.kind() != POSITION)
        .map(|link| link.item)
        .collect();
    assert_eq!(
        DecisionStep::new(vec![event("fact-c")], both_fills).expect_err("two fills"),
        TapeError::DuplicateStepKind("FILL")
    );

    // A run that filled once differs by the two links it did not issue.
    let once = tape_of(partial_fills(0).into_iter().take(7));
    let diff = tape.compare(&once, &NumericTolerance::exact());
    assert_eq!(diff.event_count_mismatch, Some((9, 7)));
    assert_eq!(diff.first_causal_divergence, Some((7, "link_count")));
}

#[test]
fn an_arm_transition_is_a_root_of_its_own() {
    let links = armed_then_entered(0);
    assert_eq!(links[0].link_id, "CANDIDATE_TRANSITION:entry-arm:e@1");
    let paths = tape_of(links).paths().expect("paths");
    assert_eq!(paths.len(), 2);
    assert_eq!(ids(&paths[0]), ["entry-arm:e@1"]);
    assert_eq!(paths[0].item_count(), 1);
    assert_eq!(facts(&paths[0]), ["bar-e-1"]);
    assert_eq!(ids(&paths[1]), ["e", "e-scn", "e-entry"]);
    assert_eq!(facts(&paths[1]), ["bar-e-2"]);
}

#[test]
fn a_path_keeps_each_fact_where_it_first_appears() {
    let paths = tape_of([
        link(CAND, "f", 1, None, &["f1", "f2"]),
        link(SCN, "f-scn", 2, Some((CAND, "f")), &["f2", "f3"]),
        link(INTENT, "f-entry", 3, Some((SCN, "f-scn")), &["f1", "f4"]),
    ])
    .paths()
    .expect("paths");
    assert_eq!(facts(&paths[0]), ["f1", "f2", "f3", "f4"]);
}

/// A path merges the facts of its links; the tape keeps each link's own.
/// Two runs whose paths read the same facts through different links are two
/// different runs.
#[test]
fn which_link_read_a_fact_reaches_the_digest() {
    let on_root = tape_of([
        link(CAND, "g", 1, None, &["f1", "f2"]),
        link(SCN, "g-scn", 2, Some((CAND, "g")), &[]),
    ]);
    let on_child = tape_of([
        link(CAND, "g", 1, None, &["f1"]),
        link(SCN, "g-scn", 2, Some((CAND, "g")), &["f2"]),
    ]);
    assert_eq!(
        on_root.paths().expect("paths"),
        on_child.paths().expect("paths"),
        "the merged paths cannot tell them apart"
    );
    assert_ne!(on_root.causal_hash(), on_child.causal_hash());
    assert_eq!(
        on_root
            .compare(&on_child, &NumericTolerance::exact())
            .first_causal_divergence,
        Some((0, "market_fact_ids"))
    );
}

#[test]
fn no_links_is_no_paths_and_the_genesis_tape() {
    assert!(assemble_paths(&[]).expect("assemble").is_empty());
    let tape = tape_of([]);
    assert_eq!(tape, DecisionTape::new());
    assert!(tape.paths().expect("paths").is_empty());
    assert_eq!(tape.step_count(), 0);
    assert_eq!(tape.causal_hash(), DecisionTape::new().causal_hash());
}

// ── after: the position a decision manages ───────────────────────────────────

#[test]
fn an_exit_cannot_be_recorded_before_the_position_it_manages() {
    let links = entry_and_exit(0);
    let exit = links[7].clone();
    assert_eq!(exit.after.as_deref(), Some("POSITION_MUTATION:d-pos"));

    // The entry has an order and no fill: there is no position to follow.
    let mut tape = tape_of(links[..5].to_vec());
    let before = tape.clone();
    assert_eq!(
        tape.push_link(exit.clone())
            .expect_err("exit before the entry filled"),
        TapeError::UnknownAfter {
            link: "ENTRY_PM_INTENT:d-exit".to_string(),
            after: "POSITION_MUTATION:d-pos".to_string(),
        }
    );
    assert_eq!(tape, before, "a refused link leaves the tape as it was");

    // Success boundary: once the entry filled and mutated the position, the
    // same exit is recorded, and so is everything it caused.
    for filled in links[5..7].iter().cloned() {
        tape.push_link(filled).expect("the entry fills");
    }
    tape.push_link(exit).expect("the exit follows the position");
    for rest in links[8..].iter().cloned() {
        tape.push_link(rest).expect("the exit runs");
    }
    assert_eq!(tape, tape_of(entry_and_exit(0)));

    let paths = tape.paths().expect("paths");
    assert_eq!(
        ids(&paths[0]),
        ["d", "d-scn", "d-entry", "d-cap", "d-ord", "d-fill", "d-pos"]
    );
    assert_eq!(
        ids(&paths[1]),
        [
            "d",
            "d-scn",
            "d-exit",
            "d-exit-ord",
            "d-exit-fill",
            "d-exit-pos",
            "d-outcome"
        ]
    );
    assert_eq!(facts(&paths[1]), ["fact-d", "fact-d-stop", "exec-d-2"]);
    assert_eq!(paths[0].item(SCN), paths[1].item(SCN));
    assert_eq!(
        paths[1].item(CAPITAL),
        None,
        "an exit carries no capital link"
    );
}

#[test]
fn after_names_a_predecessor_outside_the_link_s_own_path() {
    let links = entry_and_exit(0);
    let mut tape = tape_of(links[..7].to_vec());
    let before = tape.clone();

    // Its own parent is already its cause: saying so twice is refused.
    let on_parent = link(INTENT, "d-exit", 8, Some((SCN, "d-scn")), &[])
        .with_after(TapeLink::link_id_for(SCN, "d-scn"));
    let err = tape.push_link(on_parent).expect_err("after = parent");
    assert!(
        matches!(&err, TapeError::InvalidField { field, reason }
            if field == "tape_link.after" && reason.contains("SCENARIO_REVISION:d-scn")),
        "got {err}"
    );
    // So is the root it descends from.
    let on_root = link(INTENT, "d-exit", 8, Some((SCN, "d-scn")), &[])
        .with_after(TapeLink::link_id_for(CAND, "d"));
    assert!(matches!(
        tape.push_link(on_root).expect_err("after = root"),
        TapeError::InvalidField { field, .. } if field == "tape_link.after"
    ));
    assert_eq!(tape, before);
}

#[test]
fn after_reaches_the_digest_and_the_causal_axis() {
    let followed = tape_of(entry_and_exit(0));
    let mut links = entry_and_exit(0);
    links[7].after = None;
    let unfollowed = tape_of(links);
    assert_ne!(followed.causal_hash(), unfollowed.causal_hash());
    assert_eq!(
        followed
            .compare(&unfollowed, &NumericTolerance::exact())
            .first_causal_divergence,
        Some((7, "after"))
    );
}

// ── one link, one key ────────────────────────────────────────────────────────

/// Two different links on one causal position are refused wherever they sit —
/// here neither would have been a leaf.
#[test]
fn two_links_on_one_key_are_refused_off_the_leaves_too() {
    // Recording: B's candidate issued on the key A's intent already holds.
    let mut tape = tape_of(interleaved(0).into_iter().take(3));
    let shared = key(3, "a-entry");
    let b = TapeLink::new(
        None,
        vec![event("fact-b")],
        item_at(CAND, "b", shared.clone()),
    );
    assert_eq!(
        tape.push_link(b).expect_err("B's candidate on A's key"),
        TapeError::OrderingRegression {
            previous: shared.clone(),
            pushed: shared,
        }
    );

    // Assembling: B's scenario on the key of A's scenario. Both would have
    // parents and children; the tie is refused all the same.
    let mut links = interleaved(0);
    links[4].item = item_at(SCN, "b-scn", key(2, "a-scn"));
    assert_eq!(
        assemble_paths(&links).expect_err("two scenarios on one key"),
        TapeError::OrderingRegression {
            previous: key(2, "a-scn"),
            pushed: key(2, "a-scn"),
        }
    );
}

/// Two fills of one order on one key — leaves both — are the same refusal.
#[test]
fn two_fills_on_one_key_are_refused() {
    let shared = key(6, "exec-batch-6");
    let fill = |item_id: &str| {
        TapeLink::new(
            Some(TapeLink::link_id_for(ORDER, "c-ord")),
            vec![event("exec-c")],
            item_at(FILL, item_id, shared.clone()),
        )
    };
    let mut links: Vec<TapeLink> = partial_fills(0).into_iter().take(5).collect();
    links.push(fill("c-fill-1"));
    links.push(fill("c-fill-2"));
    let expected = TapeError::OrderingRegression {
        previous: shared.clone(),
        pushed: shared.clone(),
    };
    assert_eq!(assemble_paths(&links).expect_err("assemble"), expected);
    let reversed: Vec<TapeLink> = links.iter().rev().cloned().collect();
    assert_eq!(assemble_paths(&reversed).expect_err("reversed"), expected);
    assert_eq!(
        DecisionTape::from_links(links).expect_err("record"),
        expected
    );
}

#[test]
fn the_log_is_the_issuance_order_and_is_not_sorted() {
    let links = interleaved(0);

    // A's fill (seq 11) handed over before B's order (seq 10): each link's
    // cause is recorded, and the log is still refused, because the log is the
    // order the run issued its links in.
    let mut late_order = links.clone();
    late_order.swap(9, 10);
    assert_eq!(
        DecisionTape::from_links(late_order).expect_err("keys out of order"),
        TapeError::OrderingRegression {
            previous: key(11, "a-fill"),
            pushed: key(10, "b-ord"),
        }
    );

    // B's scenario handed over before B's candidate: the effect arrives
    // before its cause is recorded.
    let mut swapped = links.clone();
    swapped.swap(3, 4);
    assert_eq!(
        DecisionTape::from_links(swapped.clone()).expect_err("effect before cause"),
        TapeError::UnknownParent {
            link: "SCENARIO_REVISION:b-scn".to_string(),
            parent: "CANDIDATE_TRANSITION:b".to_string(),
        }
    );
    // The same set, assembled, is put back in issuance order.
    assert_eq!(
        assemble_paths(&swapped).expect("assemble"),
        tape_of(links).paths().expect("paths")
    );
}

// ── permutation ──────────────────────────────────────────────────────────────

/// Paths are a function of the set of links: every rotation of the arrival
/// order, forwards and reversed, assembles the same paths, and the tape of the
/// set in issuance order has one digest.
#[test]
fn the_paths_do_not_depend_on_the_order_links_arrive_in() {
    let links = everything();
    let tape = sealed(tape_of(links.clone()));
    assert_eq!(tape.event_count(), 11 + 9 + 12 + 4);
    let paths = tape.paths().expect("paths");
    assert_eq!(paths.len(), 8);
    let tails: Vec<u64> = paths
        .iter()
        .map(|path| path.tail_ordering().expect("tail").engine_delivery_seq)
        .collect();
    assert_eq!(tails, [10, 11, 107, 109, 207, 212, 301, 304]);

    for shift in 0..links.len() {
        let mut rotated = links.clone();
        rotated.rotate_left(shift);
        let reversed: Vec<TapeLink> = rotated.iter().rev().cloned().collect();
        for (label, order) in [("rotated", rotated), ("reversed", reversed)] {
            assert_eq!(
                assemble_paths(&order).expect("assemble permuted"),
                paths,
                "{label} by {shift}"
            );
            let again = sealed(tape_of(by_key(order)));
            assert_eq!(
                again.causal_hash(),
                tape.causal_hash(),
                "{label} by {shift}"
            );
            assert!(
                tape.compare(&again, &NumericTolerance::exact())
                    .is_identical(),
                "{label} by {shift}"
            );
        }
    }
}

// ── the wire replays the log ─────────────────────────────────────────────────

/// Deserializing is replaying: the same tape, the same digest, the same paths.
#[test]
fn a_replayed_tape_is_the_same_tape() {
    let tape = sealed(tape_of(everything()));
    let json = serde_json::to_string(&tape).expect("serialize");
    let restored: DecisionTape = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, tape);
    assert_eq!(restored.causal_hash(), tape.causal_hash());
    assert_eq!(
        restored.paths().expect("paths"),
        tape.paths().expect("paths")
    );
}

/// A document that holds a link twice is refused on the way in, however the
/// second copy differs — (a) another fingerprint, (b) another parent, (c) the
/// same prefix recorded alone and again inside its completion. A tape that
/// recorded paths would have held such copies; a log has one place per link.
#[test]
fn a_document_cannot_hold_a_second_copy_of_a_link() {
    let tape = sealed(tape_of(partial_fills(0)));
    let order = serde_json::to_value(&tape.links()[4]).expect("order link");

    // (a) The order again, with another meaning, where the second fill's path
    // would have repeated it.
    let other_meaning = edited_wire(&tape, |links| {
        let mut copy = order.clone();
        copy["item"]["semantic_fingerprint"] = serde_json::Value::from(hex64('9'));
        links.insert(7, copy);
    });
    // (b) The order again, under the intent instead of the capital decision.
    let other_parent = edited_wire(&tape, |links| {
        let mut copy = order.clone();
        copy["parent"] = serde_json::Value::from("ENTRY_PM_INTENT:c-entry");
        links.insert(7, copy);
    });
    // (c) The prefix up to the order recorded alone, then the whole chain.
    let prefix_twice = edited_wire(&tape, |links| {
        let prefix: Vec<serde_json::Value> = links[..5].to_vec();
        for (offset, value) in prefix.into_iter().enumerate() {
            links.insert(offset, value);
        }
    });

    for (label, document, id) in [
        ("other meaning", other_meaning, "ORDER_INTENT:c-ord"),
        ("other parent", other_parent, "ORDER_INTENT:c-ord"),
        ("prefix twice", prefix_twice, "CANDIDATE_TRANSITION:c"),
    ] {
        let err = serde_json::from_str::<DecisionTape>(&document).expect_err(label);
        assert!(
            err.to_string()
                .contains(&format!("duplicate tape link id: {id}")),
            "{label}: {err}"
        );
    }

    // In memory the second copy is the same refusal, identical or not.
    let mut open = tape_of(partial_fills(0));
    let copy = open.links()[4].clone();
    assert_eq!(
        open.push_link(copy).expect_err("identical copy"),
        TapeError::DuplicateLinkId("ORDER_INTENT:c-ord".to_string())
    );
}

#[test]
fn a_tape_link_round_trips_through_the_wire_and_refuses_unknown_fields() {
    let original = entry_and_exit(0)[7].clone();
    let json = serde_json::to_string(&original).expect("serialize");
    let restored: TapeLink = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, original);
    assert_eq!(restored.link_id, "ENTRY_PM_INTENT:d-exit");
    assert_eq!(restored.parent.as_deref(), Some("SCENARIO_REVISION:d-scn"));
    assert_eq!(restored.after.as_deref(), Some("POSITION_MUTATION:d-pos"));

    let with_unknown = json.replacen('{', "{\"trust_me\":1,", 1);
    let err = serde_json::from_str::<TapeLink>(&with_unknown).expect_err("unknown field");
    assert!(err.to_string().contains("trust_me"), "got {err}");

    let tape_json = serde_json::to_string(&tape_of(partial_fills(0))).expect("serialize");
    let with_steps = tape_json.replacen("{\"links\"", "{\"steps\":[],\"links\"", 1);
    let err = serde_json::from_str::<DecisionTape>(&with_steps).expect_err("steps field");
    assert!(err.to_string().contains("steps"), "got {err}");
}

// ── hostile links ────────────────────────────────────────────────────────────

/// Which duplicate is named does not depend on arrival order, and it is named
/// before the other faults of the same set.
#[test]
fn a_duplicate_id_is_named_whatever_the_arrival_order() {
    let mut links = interleaved(0);
    // A second copy of A's fill, reading another execution update.
    links.push(link(
        FILL,
        "a-fill",
        12,
        Some((ORDER, "a-ord")),
        &["exec-a-2"],
    ));
    // Faults a record would otherwise reach first: a root with no fact at the
    // very first key, and a fill whose order was never recorded.
    links.push(link(CAND, "lonely", 0, None, &[]));
    links.push(link(
        FILL,
        "ghost",
        20,
        Some((ORDER, "ghost-ord")),
        &["exec-x"],
    ));

    let expected = TapeError::DuplicateLinkId("FILL:a-fill".to_string());
    for shift in 0..links.len() {
        let mut rotated = links.clone();
        rotated.rotate_left(shift);
        assert_eq!(
            assemble_paths(&rotated).expect_err("duplicate"),
            expected,
            "rotated by {shift}"
        );
        rotated.reverse();
        assert_eq!(
            assemble_paths(&rotated).expect_err("duplicate"),
            expected,
            "reversed at {shift}"
        );
    }

    // Two ids carried twice: the smaller is named.
    links.push(link(CAND, "b", 30, None, &["fact-b-again"]));
    assert_eq!(
        assemble_paths(&links).expect_err("two duplicates"),
        TapeError::DuplicateLinkId("CANDIDATE_TRANSITION:b".to_string())
    );
}

#[test]
fn a_link_id_not_spelled_from_its_item_is_refused() {
    let mut links = interleaved(0);
    links[1].link_id = "SCENARIO:a-scn".to_string();
    let err = DecisionTape::from_links(links).expect_err("kind code misspelled");
    assert!(
        matches!(&err, TapeError::InvalidField { field, reason }
            if field == "tape_link.link_id" && reason.contains("SCENARIO:a-scn")),
        "got {err}"
    );

    // An id that is well formed but names another item is the same refusal
    // when recorded. Assembled with the item it names, the two ids collide,
    // and identity is judged first.
    let mut links = interleaved(0);
    links[1].link_id = TapeLink::link_id_for(SCN, "b-scn");
    let err = DecisionTape::from_links(links.clone()).expect_err("another item's id");
    assert!(
        matches!(&err, TapeError::InvalidField { field, .. } if field == "tape_link.link_id"),
        "got {err}"
    );
    assert_eq!(
        assemble_paths(&links).expect_err("collides with that item's own link"),
        TapeError::DuplicateLinkId("SCENARIO_REVISION:b-scn".to_string())
    );
}

#[test]
fn a_root_must_name_a_market_fact() {
    let err = DecisionTape::from_links([link(CAND, "a", 1, None, &[])]).expect_err("no facts");
    assert!(
        matches!(&err, TapeError::InvalidField { field, reason }
            if field == "tape_link.market_fact_ids"
                && reason.contains("CANDIDATE_TRANSITION:a")),
        "got {err}"
    );

    // Success boundary: one fact on the root, none on the link below it.
    let tape = tape_of([
        link(CAND, "a", 1, None, &["fact-a"]),
        link(SCN, "a-scn", 2, Some((CAND, "a")), &[]),
    ]);
    assert_eq!(facts(&tape.paths().expect("paths")[0]), ["fact-a"]);
}

#[test]
fn a_parent_not_recorded_before_its_child_is_refused() {
    // Never recorded at all.
    let mut tape = tape_of(interleaved(0));
    let before = tape.clone();
    assert_eq!(
        tape.push_link(link(
            FILL,
            "ghost-fill",
            20,
            Some((ORDER, "ghost-ord")),
            &["exec-x"]
        ))
        .expect_err("parent never recorded"),
        TapeError::UnknownParent {
            link: "FILL:ghost-fill".to_string(),
            parent: "ORDER_INTENT:ghost-ord".to_string(),
        }
    );
    assert_eq!(tape, before);

    // In the set, but issued after its child: from the child's side, the
    // cause is not recorded before it.
    let late_parent = [
        link(CAND, "h", 1, None, &["fact-h"]),
        link(SCN, "h-scn", 3, Some((CAND, "h")), &[]),
        link(INTENT, "h-entry", 2, Some((SCN, "h-scn")), &[]),
    ];
    assert_eq!(
        assemble_paths(&late_parent).expect_err("cause after effect"),
        TapeError::UnknownParent {
            link: "ENTRY_PM_INTENT:h-entry".to_string(),
            parent: "SCENARIO_REVISION:h-scn".to_string(),
        }
    );
}

#[test]
fn a_child_kind_at_or_before_its_parents_is_refused() {
    // Equal kinds: a fill caused by a fill.
    let mut tape = tape_of(partial_fills(0));
    assert_eq!(
        tape.push_link(link(FILL, "c-fill-3", 20, Some((FILL, "c-fill-1")), &[]))
            .expect_err("fill under fill"),
        TapeError::LinkKindOrder {
            parent: "FILL:c-fill-1".to_string(),
            child: "FILL:c-fill-3".to_string(),
            parent_kind: "FILL",
            child_kind: "FILL",
        }
    );

    // An earlier kind: an order caused by a fill.
    assert_eq!(
        tape.push_link(link(ORDER, "c-ord-2", 20, Some((FILL, "c-fill-1")), &[]))
            .expect_err("order under fill"),
        TapeError::LinkKindOrder {
            parent: "FILL:c-fill-1".to_string(),
            child: "ORDER_INTENT:c-ord-2".to_string(),
            parent_kind: "FILL",
            child_kind: "ORDER_INTENT",
        }
    );

    // A candidate transition has no kind before it, so it is never a child.
    assert_eq!(
        tape.push_link(link(CAND, "c-again", 20, Some((POSITION, "c-pos-2")), &[]))
            .expect_err("candidate under position"),
        TapeError::LinkKindOrder {
            parent: "POSITION_MUTATION:c-pos-2".to_string(),
            child: "CANDIDATE_TRANSITION:c-again".to_string(),
            parent_kind: "POSITION_MUTATION",
            child_kind: "CANDIDATE_TRANSITION",
        }
    );

    // Success boundary: the next kind is accepted.
    tape.push_link(link(
        OUTCOME,
        "c-outcome",
        20,
        Some((POSITION, "c-pos-2")),
        &[],
    ))
    .expect("outcome under position");
    assert_eq!(
        ids(tape.paths().expect("paths").last().expect("a path")).last(),
        Some(&"c-outcome")
    );
}

#[test]
fn a_key_at_or_before_the_last_one_is_refused() {
    let prefix = || tape_of(interleaved(0).into_iter().take(3));
    let capital_at = |ordering: OrderingKey| {
        TapeLink::new(
            Some(TapeLink::link_id_for(INTENT, "a-entry")),
            Vec::new(),
            item_at(CAPITAL, "a-cap", ordering),
        )
    };
    for (label, ordering) in [
        ("the intent's own key", key(3, "a-entry")),
        ("an earlier delivery position", key(2, "a-cap")),
        (
            "the intent's position, earlier on the stable id",
            key(3, "a-cap"),
        ),
    ] {
        let mut tape = prefix();
        let before = tape.clone();
        assert_eq!(
            tape.push_link(capital_at(ordering.clone()))
                .expect_err(label),
            TapeError::OrderingRegression {
                previous: key(3, "a-entry"),
                pushed: ordering,
            },
            "{label}"
        );
        assert_eq!(tape, before, "{label}");
    }

    // Success boundary: one position later.
    let mut tape = prefix();
    tape.push_link(capital_at(key(4, "a-cap")))
        .expect("capital after its intent");
    assert_eq!(tape.event_count(), 4);
}

#[test]
fn a_path_that_skips_a_required_link_is_refused() {
    // A fill whose parent is the intent: no order stands between them.
    let mut tape = tape_of([
        link(CAND, "a", 1, None, &["fact-a"]),
        link(SCN, "a-scn", 2, Some((CAND, "a")), &[]),
        link(INTENT, "a-entry", 3, Some((SCN, "a-scn")), &[]),
    ]);
    let before = tape.clone();
    assert_eq!(
        tape.push_link(link(
            FILL,
            "a-fill",
            4,
            Some((INTENT, "a-entry")),
            &["exec-a"]
        ))
        .expect_err("fill without an order"),
        TapeError::CausalOrder {
            present: "FILL",
            missing: "ORDER_INTENT",
        }
    );
    assert_eq!(tape, before);

    // A root that is not a candidate transition.
    assert_eq!(
        DecisionTape::from_links([link(SCN, "s", 1, None, &["fact-s"])])
            .expect_err("scenario root"),
        TapeError::CausalOrder {
            present: "SCENARIO_REVISION",
            missing: "CANDIDATE_TRANSITION",
        }
    );
}

#[test]
fn a_sealed_tape_takes_no_further_link() {
    let mut tape = sealed(tape_of(interleaved(0)));
    assert_eq!(
        tape.push_link(link(CAND, "z", 50, None, &["fact-z"]))
            .expect_err("push after seal"),
        TapeError::Sealed
    );
    assert_eq!(tape.event_count(), 11);
}
