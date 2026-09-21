//! No-Trade memory goldens (`plan/impl/IMP-70-VALIDATION.md` §15 and its
//! acceptance *no-trade memory populated*, `STRATEGY.md` §11 *No-Trade 반사실
//! 기억*, `PLAN.md` S8 §G).
//!
//! What is pinned here is what a reviewer cannot check by reading: that the
//! eight §15 codes survive the round trip a shadow comparison puts them
//! through, that a refusal without evidence or without a reason cannot be
//! stored at all, that a `DATA_NOT_READY` claim carries the quality axis it is
//! claimed on, that the pinned package is the strategy the candidate id names,
//! that the forward outcome can only ever be attached once and
//! only after the decision it follows, that a replayed run rebuilds the same
//! memory while a contradicting one is refused by name, and that every refusal
//! leaves the memory exactly as it was.

use stock_domain::candidate::CandidateId;
use stock_domain::instrument::InstrumentId;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;

use stock_runtime::error::TrialError;
use stock_runtime::no_trade::{
    ForwardOutcome, NoTradeKey, NoTradeMemory, NoTradeReason, NoTradeRecord, R_MULTIPLE_BP_PER_R,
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

/// A refusal of `instrument`'s candidate at `decision_ns`, with the given
/// reasons and quality axis.
fn record_with(
    instrument_code: &str,
    epoch: u32,
    decision_ns: i64,
    reasons: Vec<NoTradeReason>,
    data_quality: Quality,
) -> NoTradeRecord {
    NoTradeRecord::new(
        candidate(instrument_code, epoch),
        instrument(instrument_code),
        pit(decision_ns),
        reasons,
        vec!["tape://run-1/step-42".to_string()],
        data_quality,
        package(),
    )
    .expect("record")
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
  "reasons": ["ENTRY_NOT_TRIGGERED"],
  "evidence_refs": ["tape://run-1/step-42"],
  "data_quality": "HEALTHY",
  "strategy_package": {
    "strategy_package_id": "orb",
    "package_hash": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "package_version": "v1.2.0"
  },
  "forward_outcome": null
}"#;

// ── §15 reason vocabulary ────────────────────────────────────────────────────

/// The eight codes are the record's identity on the wire and in every shadow
/// comparison; each must survive `code -> enum -> code` unchanged.
#[test]
fn the_eight_reason_codes_round_trip() {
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
        ]
    );
    assert_eq!(NoTradeReason::ALL.len(), 8);
}

/// A ninth code is not a new reason to be absorbed; the list is closed.
#[test]
fn an_unknown_reason_code_is_refused() {
    assert!(matches!(
        NoTradeReason::from_code("WAIT_TRIGGER"),
        Err(TrialError::UnknownCode(code)) if code == "WAIT_TRIGGER"
    ));
    assert!(serde_json::from_str::<NoTradeReason>("\"NO_REASON\"").is_err());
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
    let row = record_with(SAMSUNG, 7, 100_000, reasons.clone(), Quality::Healthy);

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
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        Vec::new(),
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        package(),
    );
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.reasons"
    ));
}

/// De-duplicating would make two engines that refused for the same causes
/// disagree about how many causes there were.
#[test]
fn a_repeated_reason_is_refused_by_name() {
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![
            NoTradeReason::CapitalDeny,
            NoTradeReason::SafetyDeny,
            NoTradeReason::CapitalDeny,
        ],
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        package(),
    );
    assert!(matches!(
        refused,
        Err(TrialError::DuplicateNoTradeReason { code }) if code == "CAPITAL_DENY"
    ));
}

/// §15 preserves *evidence*; a refusal citing none answers no later question.
#[test]
fn a_record_needs_evidence() {
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![NoTradeReason::EntryNotTriggered],
        Vec::new(),
        Quality::Healthy,
        package(),
    );
    assert!(matches!(
        refused,
        Err(TrialError::InvalidField { ref field, .. }) if field == "no_trade_record.evidence_refs"
    ));
}

/// A blank reference is a missing reference wearing a string.
#[test]
fn a_blank_evidence_reference_is_refused() {
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![NoTradeReason::EntryNotTriggered],
        vec!["tape://run-1/step-42".to_string(), "   ".to_string()],
        Quality::Healthy,
        package(),
    );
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
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(HYNIX),
        pit(100_000),
        vec![NoTradeReason::EntryNotTriggered],
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        package(),
    );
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
    let refused_id = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![NoTradeReason::EntryNotTriggered],
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        PackagePin::new("pkg-W27", PACKAGE_HASH, STRATEGY_VERSION).expect("package pin"),
    );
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

    let refused_version = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![NoTradeReason::EntryNotTriggered],
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        PackagePin::new(STRATEGY_ID, PACKAGE_HASH, "1.0.0").expect("package pin"),
    );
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
    let refused = NoTradeRecord::new(
        candidate(SAMSUNG, 7),
        instrument(SAMSUNG),
        pit(100_000),
        vec![NoTradeReason::DataNotReady],
        vec!["tape://run-1/step-42".to_string()],
        Quality::Healthy,
        package(),
    );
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
