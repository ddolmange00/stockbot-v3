//! Alert and incident goldens (`plan/impl/IMP-60-HUMAN-OPS.md` §12, §13,
//! `aibrain/intake/IN-0038.md`).
//!
//! Three rows are the reason this file exists:
//!
//! * **A storm is one row.** A thousand sightings of one fingerprint leave one
//!   record with `count == 1000`, the original `first_seen_ns` and the last
//!   `last_seen_ns` (`IMP-60` Acceptance "alert storm dedup").
//! * **A failed send loses nothing.** After the sink fails the row is still
//!   there, still at its severity, with the failure recorded beside it (§12
//!   "전송 실패로 AlertRecord 삭제 금지").
//! * **Reviewed needs all three artefacts.** Drop any one of §13's three and the
//!   incident cannot leave `RESOLVED`.

use stock_runtime::alert::{
    ALERT_RECORD_AXES, AlertId, AlertLedger, AlertRecord, AlertState, EvidenceRef, Fingerprint,
    IncidentFsm, IncidentId, IncidentState, ReviewGate, Severity, SinkId,
};
use stock_runtime::error::RuntimeError;

// ── fixtures ─────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;

fn fingerprint(value: &str) -> Fingerprint {
    Fingerprint::new(value).expect("fingerprint")
}

fn evidence(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).expect("evidence ref")
}

fn incident(value: &str) -> IncidentId {
    IncidentId::new(value).expect("incident id")
}

fn telegram() -> SinkId {
    SinkId::new("TELEGRAM").expect("sink id")
}

fn gate() -> ReviewGate {
    ReviewGate::new(
        evidence("tests/golden_provider_flap.rs::reconnect_storm"),
        evidence("docs/research/2026-09-21-provider-flap/bundle.zip"),
        "no invariant bound the reconnect backoff to the capability quality",
    )
    .expect("review gate")
}

/// An incident driven to `RESOLVED`.
fn resolved_incident() -> IncidentFsm {
    let mut fsm = IncidentFsm::open(incident("INC-2026-09-21-01"), 100 * SECOND).expect("open");
    fsm.advance(IncidentState::Contained, 101 * SECOND)
        .expect("contained");
    fsm.advance(IncidentState::Recovering, 102 * SECOND)
        .expect("recovering");
    fsm.advance(IncidentState::Resolved, 103 * SECOND)
        .expect("resolved");
    fsm
}

// ── §12 dedup ───────────────────────────────────────────────────────────────

#[test]
fn a_storm_of_one_thousand_sightings_is_one_row() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("provider.kis.ws.disconnect");
    let refs = [evidence("log://stream/ws#1")];
    let mut outcome = ledger
        .raise(&cause, Severity::Warn, &refs, SECOND)
        .expect("first");
    assert!(outcome.first);
    for tick in 1..1_000 {
        outcome = ledger
            .raise(&cause, Severity::Warn, &refs, SECOND + tick)
            .expect("repeat");
        assert!(!outcome.first);
    }
    assert_eq!(ledger.len(), 1);
    let record = ledger.get(&outcome.alert_id).expect("row");
    assert_eq!(record.count(), 1_000);
    assert_eq!(record.first_seen_ns(), SECOND);
    assert_eq!(record.last_seen_ns(), SECOND + 999);
    assert_eq!(record.evidence_refs().len(), 1);
    assert_eq!(record.state(), AlertState::Open);
}

#[test]
fn different_causes_are_different_rows() {
    let mut ledger = AlertLedger::new();
    let first = ledger
        .raise(
            &fingerprint("provider.kis.ws.disconnect"),
            Severity::Warn,
            &[],
            SECOND,
        )
        .expect("first");
    let second = ledger
        .raise(
            &fingerprint("execd.reconcile.mismatch"),
            Severity::Critical,
            &[],
            SECOND,
        )
        .expect("second");
    assert_ne!(first.alert_id, second.alert_id);
    assert_eq!(ledger.len(), 2);
    assert_eq!(ledger.records().count(), 2);
}

#[test]
fn severity_escalates_and_never_falls_back() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("execd.credential.expired");
    let id = ledger
        .raise(&cause, Severity::Warn, &[], SECOND)
        .expect("warn")
        .alert_id;
    ledger
        .raise(&cause, Severity::Paging, &[], 2 * SECOND)
        .expect("paging");
    let outcome = ledger
        .raise(&cause, Severity::Info, &[], 3 * SECOND)
        .expect("info repeat");
    assert_eq!(outcome.severity, Severity::Paging);
    assert_eq!(ledger.get(&id).expect("row").severity(), Severity::Paging);
}

#[test]
fn evidence_accumulates_as_a_union() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("runtime.queue.p1.backpressure");
    let id = ledger
        .raise(
            &cause,
            Severity::Warn,
            &[evidence("tape://step/41"), evidence("tape://step/41")],
            SECOND,
        )
        .expect("first")
        .alert_id;
    ledger
        .raise(
            &cause,
            Severity::Warn,
            &[evidence("tape://step/41"), evidence("tape://step/58")],
            2 * SECOND,
        )
        .expect("repeat");
    let refs: Vec<&str> = ledger
        .get(&id)
        .expect("row")
        .evidence_refs()
        .iter()
        .map(EvidenceRef::as_str)
        .collect();
    assert_eq!(refs, vec!["tape://step/41", "tape://step/58"]);
}

#[test]
fn a_sighting_before_the_last_one_is_refused_and_changes_nothing() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("host.clock.skew");
    let id = ledger
        .raise(&cause, Severity::Critical, &[], 10 * SECOND)
        .expect("first")
        .alert_id;
    let refused = ledger
        .raise(&cause, Severity::Critical, &[], 9 * SECOND)
        .expect_err("a sighting cannot precede the last one");
    assert_eq!(
        refused,
        RuntimeError::ClockRegression {
            field: "AlertRecord.last_seen_ns",
            now_ns: 9 * SECOND,
            previous_ns: 10 * SECOND,
        }
    );
    let record = ledger.get(&id).expect("row");
    assert_eq!(record.count(), 1);
    assert_eq!(record.last_seen_ns(), 10 * SECOND);
}

#[test]
fn a_negative_instant_is_refused() {
    let mut ledger = AlertLedger::new();
    assert!(matches!(
        ledger.raise(&fingerprint("x"), Severity::Info, &[], -1),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(ledger.is_empty());
}

// ── §12 the sink never deletes ──────────────────────────────────────────────

#[test]
fn a_failed_send_leaves_the_row_and_records_the_failure() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("surface.telegram.timeout");
    let id = ledger
        .raise(
            &cause,
            Severity::Critical,
            &[evidence("log://surface/notify#7")],
            SECOND,
        )
        .expect("raise")
        .alert_id;
    ledger
        .mark_sink_failed(
            &id,
            &telegram(),
            "HTTP 502 from api.telegram.org",
            2 * SECOND,
        )
        .expect("mark");
    ledger
        .mark_sink_failed(&id, &telegram(), "connection reset", 3 * SECOND)
        .expect("mark");
    assert_eq!(ledger.len(), 1);
    let record = ledger.get(&id).expect("the row survives its sink");
    assert_eq!(record.severity(), Severity::Critical);
    assert_eq!(record.count(), 1);
    let failures = ledger.sink_failures(&id);
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[0].sink.as_str(), "TELEGRAM");
    assert_eq!(failures[1].at_ns, 3 * SECOND);
}

#[test]
fn a_sink_failure_for_an_unraised_alert_is_refused() {
    let mut ledger = AlertLedger::new();
    let id = AlertId::derive(&fingerprint("never.raised"));
    let refused = ledger
        .mark_sink_failed(&id, &telegram(), "timeout", SECOND)
        .expect_err("a delivery failure does not create a row");
    assert_eq!(refused, RuntimeError::UnknownAlert(id.as_str().to_string()));
    assert!(ledger.is_empty());
    assert!(ledger.sink_failures(&id).is_empty());
}

#[test]
fn a_blank_failure_reason_is_refused() {
    let mut ledger = AlertLedger::new();
    let id = ledger
        .raise(
            &fingerprint("surface.telegram.timeout"),
            Severity::Warn,
            &[],
            SECOND,
        )
        .expect("raise")
        .alert_id;
    assert!(matches!(
        ledger.mark_sink_failed(&id, &telegram(), "   ", 2 * SECOND),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(ledger.sink_failures(&id).is_empty());
}

// ── operator states ─────────────────────────────────────────────────────────

#[test]
fn muting_changes_notification_and_nothing_else() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("provider.dart.rate_limit");
    let id = ledger
        .raise(&cause, Severity::Critical, &[], SECOND)
        .expect("raise")
        .alert_id;
    ledger
        .transition(&id, AlertState::Muted)
        .expect("an operator may mute");
    let outcome = ledger
        .raise(&cause, Severity::Critical, &[], 2 * SECOND)
        .expect("a muted cause still counts");
    assert_eq!(outcome.count, 2);
    let record = ledger.get(&id).expect("row");
    assert_eq!(record.state(), AlertState::Muted);
    assert_eq!(record.severity(), Severity::Critical);
    assert_eq!(record.last_seen_ns(), 2 * SECOND);
}

#[test]
fn a_recurrence_reopens_a_resolved_row() {
    let mut ledger = AlertLedger::new();
    let cause = fingerprint("execd.broker.read.fail");
    let id = ledger
        .raise(&cause, Severity::Warn, &[], SECOND)
        .expect("raise")
        .alert_id;
    ledger
        .transition(&id, AlertState::Resolved)
        .expect("resolve");
    let outcome = ledger
        .raise(&cause, Severity::Warn, &[], 5 * SECOND)
        .expect("recurrence");
    assert!(outcome.reopened);
    let record = ledger.get(&id).expect("row");
    assert_eq!(record.state(), AlertState::Open);
    assert_eq!(record.count(), 2);
    assert_eq!(record.first_seen_ns(), SECOND);
}

#[test]
fn an_operator_cannot_walk_back_out_of_resolved() {
    let mut ledger = AlertLedger::new();
    let id = ledger
        .raise(
            &fingerprint("runtime.calendar.stale"),
            Severity::Warn,
            &[],
            SECOND,
        )
        .expect("raise")
        .alert_id;
    ledger.transition(&id, AlertState::Acked).expect("ack");
    ledger
        .transition(&id, AlertState::Resolved)
        .expect("resolve");
    let refused = ledger
        .transition(&id, AlertState::Acked)
        .expect_err("only a recurrence reopens");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "AlertState",
            from: "RESOLVED",
            to: "ACKED",
        }
    );
    assert_eq!(ledger.get(&id).expect("row").state(), AlertState::Resolved);
}

#[test]
fn transitioning_an_unknown_alert_is_refused() {
    let mut ledger = AlertLedger::new();
    let id = AlertId::derive(&fingerprint("never.raised"));
    assert!(matches!(
        ledger.transition(&id, AlertState::Acked),
        Err(RuntimeError::UnknownAlert(_))
    ));
}

#[test]
fn a_flapping_provider_gathers_into_one_incident() {
    let mut ledger = AlertLedger::new();
    let incident_id = incident("INC-2026-09-21-01");
    let causes = [
        fingerprint("provider.kis.ws.disconnect"),
        fingerprint("provider.kis.ws.reconnect_failed"),
    ];
    for cause in &causes {
        let id = ledger
            .raise(cause, Severity::Critical, &[], SECOND)
            .expect("raise")
            .alert_id;
        ledger.bind_incident(&id, &incident_id).expect("bind");
        ledger
            .bind_incident(&id, &incident_id)
            .expect("binding the same incident twice is a no-op");
    }
    assert_eq!(ledger.of_incident(&incident_id).count(), 2);
    let stray = ledger
        .raise(&fingerprint("host.disk.low"), Severity::Warn, &[], SECOND)
        .expect("raise")
        .alert_id;
    assert_eq!(ledger.of_incident(&incident_id).count(), 2);
    ledger.bind_incident(&stray, &incident_id).expect("bind");
    let refused = ledger
        .bind_incident(&stray, &incident("INC-2026-09-21-02"))
        .expect_err("an alert does not change incidents mid-flight");
    assert!(matches!(refused, RuntimeError::InvalidField { .. }));
    assert_eq!(
        ledger
            .get(&stray)
            .expect("row")
            .incident_id()
            .map(IncidentId::as_str),
        Some("INC-2026-09-21-01")
    );
}

// ── §13 incident ────────────────────────────────────────────────────────────

#[test]
fn an_incident_walks_the_five_states_in_order() {
    let mut fsm = resolved_incident();
    assert_eq!(fsm.state(), IncidentState::Resolved);
    fsm.review(gate(), 200 * SECOND).expect("review");
    assert_eq!(fsm.state(), IncidentState::Reviewed);
    assert_eq!(fsm.last_transition_ns(), 200 * SECOND);
    assert_eq!(
        fsm.review_gate()
            .expect("gate")
            .regression_fixture_ref()
            .as_str(),
        "tests/golden_provider_flap.rs::reconnect_storm"
    );
}

#[test]
fn skipping_an_incident_state_is_refused() {
    let mut fsm = IncidentFsm::open(incident("INC-1"), SECOND).expect("open");
    let refused = fsm
        .advance(IncidentState::Resolved, 2 * SECOND)
        .expect_err("containment does not happen by itself");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "IncidentFsm",
            from: "DETECTED",
            to: "RESOLVED",
        }
    );
    assert_eq!(fsm.state(), IncidentState::Detected);
    assert_eq!(fsm.last_transition_ns(), SECOND);
}

#[test]
fn an_incident_does_not_walk_backwards() {
    let mut fsm = IncidentFsm::open(incident("INC-1"), SECOND).expect("open");
    fsm.advance(IncidentState::Contained, 2 * SECOND)
        .expect("contained");
    let refused = fsm
        .advance(IncidentState::Detected, 3 * SECOND)
        .expect_err("a relapse is a new sighting, not a rewind");
    assert!(matches!(refused, RuntimeError::IllegalTransition { .. }));
    assert_eq!(fsm.state(), IncidentState::Contained);
}

#[test]
fn reviewed_is_not_reachable_by_asserting_it() {
    let mut fsm = resolved_incident();
    let refused = fsm
        .advance(IncidentState::Reviewed, 200 * SECOND)
        .expect_err("REVIEWED has its own door");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "IncidentFsm",
            from: "RESOLVED",
            to: "REVIEWED",
        }
    );
    assert_eq!(fsm.state(), IncidentState::Resolved);
    assert!(fsm.review_gate().is_none());
}

#[test]
fn an_unresolved_incident_cannot_be_reviewed() {
    let mut fsm = IncidentFsm::open(incident("INC-1"), SECOND).expect("open");
    fsm.advance(IncidentState::Contained, 2 * SECOND)
        .expect("contained");
    let refused = fsm
        .review(gate(), 3 * SECOND)
        .expect_err("a system that has not come back cannot be reviewed");
    assert!(matches!(refused, RuntimeError::IllegalTransition { .. }));
    assert_eq!(fsm.state(), IncidentState::Contained);
    assert!(fsm.review_gate().is_none());
}

#[test]
fn each_of_the_three_review_artefacts_is_required() {
    // regression/fault fixture
    assert!(matches!(
        EvidenceRef::new("  "),
        Err(RuntimeError::InvalidField { .. })
    ));
    // invariant gap
    assert!(matches!(
        ReviewGate::new(evidence("tests/fixture.rs"), evidence("bundle.zip"), "   ",),
        Err(RuntimeError::InvalidField { .. })
    ));
    // and the wire form refuses each one in turn
    for (fixture, bundle, gap) in [
        ("", "bundle.zip", "gap"),
        ("tests/fixture.rs", "", "gap"),
        ("tests/fixture.rs", "bundle.zip", ""),
    ] {
        let json = format!(
            r#"{{"regression_fixture_ref":"{fixture}","evidence_bundle_ref":"{bundle}","invariant_gap":"{gap}"}}"#
        );
        assert!(
            serde_json::from_str::<ReviewGate>(&json).is_err(),
            "missing artefact accepted: {json}"
        );
    }
}

#[test]
fn an_incident_transition_before_the_last_one_is_refused() {
    let mut fsm = IncidentFsm::open(incident("INC-1"), 10 * SECOND).expect("open");
    let refused = fsm
        .advance(IncidentState::Contained, 9 * SECOND)
        .expect_err("clock ran backwards");
    assert!(matches!(refused, RuntimeError::ClockRegression { .. }));
    assert_eq!(fsm.state(), IncidentState::Detected);
}

// ── wire shape ──────────────────────────────────────────────────────────────

#[test]
fn the_alert_record_carries_exactly_the_nine_axes_of_section_12() {
    let mut ledger = AlertLedger::new();
    let id = ledger
        .raise(
            &fingerprint("provider.kis.ws.disconnect"),
            Severity::Critical,
            &[evidence("log://stream/ws#1")],
            SECOND,
        )
        .expect("raise")
        .alert_id;
    let record = ledger.get(&id).expect("row").clone();
    let json = serde_json::to_value(&record).expect("serialize");
    let object = json.as_object().expect("object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut expected: Vec<&str> = ALERT_RECORD_AXES.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected);
    let parsed: AlertRecord = serde_json::from_value(json).expect("deserialize");
    assert_eq!(parsed, record);
}

#[test]
fn an_alert_id_is_derived_from_its_fingerprint_and_nothing_else() {
    let cause = fingerprint("provider.kis.ws.disconnect");
    let id = AlertId::derive(&cause);
    assert_eq!(
        id,
        AlertId::derive(&fingerprint("provider.kis.ws.disconnect"))
    );
    assert_ne!(
        id,
        AlertId::derive(&fingerprint("provider.kis.ws.disconnec"))
    );
    assert_eq!(id.as_str().len(), 64);
    assert_eq!(AlertId::parse(id.as_str()).expect("parse"), id);
    assert!(matches!(
        AlertId::parse("not-a-digest"),
        Err(RuntimeError::InvalidField { .. })
    ));
}

#[test]
fn a_record_whose_id_does_not_match_its_fingerprint_is_refused() {
    let json = format!(
        r#"{{"alert_id":"{}","fingerprint":"other.cause","severity":"WARN","incident_id":null,"first_seen_ns":1,"last_seen_ns":2,"count":3,"state":"OPEN","evidence_refs":[]}}"#,
        AlertId::derive(&fingerprint("provider.kis.ws.disconnect")).as_str()
    );
    let refused = serde_json::from_str::<AlertRecord>(&json)
        .expect_err("the id and the fingerprint must agree");
    assert!(
        refused
            .to_string()
            .contains("must be the id the fingerprint derives")
    );
}

#[test]
fn a_row_with_an_impossible_window_or_count_is_refused() {
    let id = AlertId::derive(&fingerprint("cause")).as_str().to_string();
    for (first, last, count) in [(5, 4, 1), (1, 2, 0)] {
        let json = format!(
            r#"{{"alert_id":"{id}","fingerprint":"cause","severity":"WARN","incident_id":null,"first_seen_ns":{first},"last_seen_ns":{last},"count":{count},"state":"OPEN","evidence_refs":[]}}"#
        );
        assert!(
            serde_json::from_str::<AlertRecord>(&json).is_err(),
            "accepted first={first} last={last} count={count}"
        );
    }
}

#[test]
fn an_incident_round_trips_through_json() {
    let mut fsm = resolved_incident();
    fsm.review(gate(), 200 * SECOND).expect("review");
    let json = serde_json::to_string(&fsm).expect("serialize");
    let parsed: IncidentFsm = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, fsm);
    assert_eq!(parsed.state(), IncidentState::Reviewed);
}

#[test]
fn a_reviewed_incident_without_its_gate_is_refused_on_the_wire() {
    let json = r#"{"incident_id":"INC-1","state":"REVIEWED","opened_at_ns":1,"last_transition_ns":2,"review":null}"#;
    let refused = serde_json::from_str::<IncidentFsm>(json)
        .expect_err("REVIEWED without the artefacts is the §13 gate bypassed");
    assert!(refused.to_string().contains("must carry its review gate"));
    let json = r#"{"incident_id":"INC-1","state":"DETECTED","opened_at_ns":1,"last_transition_ns":2,"review":{"regression_fixture_ref":"f","evidence_bundle_ref":"b","invariant_gap":"g"}}"#;
    assert!(serde_json::from_str::<IncidentFsm>(json).is_err());
}

#[test]
fn unknown_contract_strings_are_errors_not_defaults() {
    assert!(matches!(
        Severity::from_code("NOISY"),
        Err(RuntimeError::UnknownCode(_))
    ));
    assert!(matches!(
        AlertState::from_code("IGNORED"),
        Err(RuntimeError::UnknownCode(_))
    ));
    assert!(matches!(
        IncidentState::from_code("CLOSED"),
        Err(RuntimeError::UnknownCode(_))
    ));
    for severity in Severity::ALL {
        assert_eq!(
            Severity::from_code(severity.code()).expect("round trip"),
            severity
        );
    }
    for state in IncidentState::ALL {
        assert_eq!(
            IncidentState::from_code(state.code()).expect("round trip"),
            state
        );
    }
}
