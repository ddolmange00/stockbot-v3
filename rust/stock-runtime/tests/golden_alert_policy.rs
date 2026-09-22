//! Alert delivery policy goldens — cooldown, escalation, storm budget
//! (`aibrain/intake/IN-0038.md`, `plan/OPS.md` OPS-17,
//! `plan/impl/IMP-60-HUMAN-OPS.md` §12).
//!
//! `golden_alert_incident.rs` pins the durable row. This file pins what
//! `IN-0038` says happens *around* it, and every test here exists because the
//! obvious shortcut loses something:
//!
//! * **Suppressing a message is not suppressing a count.** "fingerprint +
//!   cooldown 으로 dedup 하고 count 를 누적" — a cooldown that skips the raise
//!   makes `count` a count of notifications instead of a count of the cause.
//! * **A cause that will not clear gets louder.** "escalation timeout" — and
//!   only upwards, because a severity that can fall is a `CRITICAL` that can be
//!   talked out of ("CRITICAL 유실 0").
//! * **A storm collapses deliveries, never rows.** "alert storm budget" and the
//!   acceptance "수천 건 이벤트가 한 incident 로 집약": the summary stands in
//!   for the messages, and every collapsed cause is still its own row with its
//!   own severity.
//! * **A restart is not a new opinion.** The policy state is derived from the
//!   nine durable axes, so a re-admitted ledger must decide exactly what the
//!   process that died would have decided.

use stock_runtime::alert::{
    AlertId, AlertLedger, AlertPolicy, AlertRecord, AlertState, Delivery, DeliveryReason,
    ESCALATION_LADDER, EvidenceRef, Fingerprint, MAX_ESCALATION_STEP, STORM_FINGERPRINT,
    STORM_SUPPRESSED_PREFIX, Severity, SuppressionReason,
};
use stock_runtime::error::RuntimeError;

// ── fixtures ─────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * SECOND;

fn fingerprint(value: &str) -> Fingerprint {
    Fingerprint::new(value).expect("fingerprint")
}

fn evidence(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).expect("evidence ref")
}

/// The v1 policy, spelled out so a change to the constants shows up here.
fn v1() -> AlertPolicy {
    let policy = AlertPolicy::v1();
    assert_eq!(policy.cooldown_ns(), MINUTE, "v1 cooldown");
    assert_eq!(
        policy.escalation_timeout_ns(),
        30 * MINUTE,
        "v1 escalation timeout"
    );
    assert_eq!(policy.storm_budget(), 10, "v1 storm budget");
    policy
}

/// Round trip through the durable representation, exactly as the store reads
/// it back.
fn stored(record: &AlertRecord) -> AlertRecord {
    serde_json::from_str(&serde_json::to_string(record).expect("serialize")).expect("deserialize")
}

// ── cooldown ─────────────────────────────────────────────────────────────────

/// Inside the cooldown window the row keeps counting and nothing is delivered;
/// the first sighting of each new window is delivered again.
#[test]
fn cooldown_suppresses_redelivery_but_keeps_counting() {
    let mut ledger = AlertLedger::with_policy(v1());
    let cause = fingerprint("provider.kis.ws.disconnect");
    let refs = [evidence("log://stream/ws#1")];

    let first = ledger
        .raise(&cause, Severity::Warn, &refs, 0)
        .expect("first");
    assert_eq!(first.delivery, Delivery::Deliver(DeliveryReason::First));
    assert_eq!(first.count, 1);
    let id = first.alert_id.clone();

    // Three sightings inside the first window: counted, not delivered.
    for (index, at) in [SECOND, 30 * SECOND, MINUTE - 1].into_iter().enumerate() {
        let outcome = ledger
            .raise(&cause, Severity::Warn, &refs, at)
            .expect("recurrence");
        assert_eq!(
            outcome.delivery,
            Delivery::Suppressed(SuppressionReason::WithinCooldown),
            "sighting at {at} is inside the cooldown"
        );
        assert_eq!(outcome.count, 2 + index as u64, "the count still moves");
        assert_eq!(
            ledger.get(&id).expect("row").last_seen_ns(),
            at,
            "so does the last sighting"
        );
    }

    // The next window delivers once, then suppresses again.
    let elapsed = ledger
        .raise(&cause, Severity::Warn, &refs, MINUTE)
        .expect("second window");
    assert_eq!(
        elapsed.delivery,
        Delivery::Deliver(DeliveryReason::CooldownElapsed)
    );
    assert_eq!(elapsed.count, 5);
    assert_eq!(
        ledger
            .raise(&cause, Severity::Warn, &refs, 2 * MINUTE - 1)
            .expect("still the second window")
            .delivery,
        Delivery::Suppressed(SuppressionReason::WithinCooldown)
    );
    assert_eq!(
        ledger
            .raise(&cause, Severity::Warn, &refs, 2 * MINUTE)
            .expect("third window")
            .delivery,
        Delivery::Deliver(DeliveryReason::CooldownElapsed)
    );

    let record = ledger.get(&id).expect("row");
    assert_eq!(ledger.len(), 1, "a storm is one row");
    assert_eq!(record.count(), 7, "every sighting is counted");
    assert_eq!(
        record.first_seen_ns(),
        0,
        "the first sighting does not move"
    );
    assert_eq!(record.last_seen_ns(), 2 * MINUTE);
    assert_eq!(record.evidence_refs().len(), 1, "evidence is a union");
}

/// A muted row delivers nothing — except an escalation step, which is a new
/// fact about a cause the operator muted as it stood.
#[test]
fn mute_suppresses_delivery_but_not_escalation_or_counting() {
    let mut ledger = AlertLedger::with_policy(v1());
    let cause = fingerprint("provider.dart.rate_limit");
    let id = ledger
        .raise(&cause, Severity::Warn, &[], 0)
        .expect("first")
        .alert_id;
    ledger
        .transition(&id, AlertState::Muted)
        .expect("an operator may mute");

    let muted = ledger
        .raise(&cause, Severity::Warn, &[], MINUTE)
        .expect("a muted cause still counts");
    assert_eq!(
        muted.delivery,
        Delivery::Suppressed(SuppressionReason::Muted)
    );
    assert_eq!(muted.count, 2);

    let escalated = ledger
        .raise(&cause, Severity::Warn, &[], 30 * MINUTE)
        .expect("the cause did not clear");
    assert_eq!(
        escalated.delivery,
        Delivery::Deliver(DeliveryReason::Escalated),
        "mute is a decision about the cause as it stood"
    );
    let record = ledger.get(&id).expect("row");
    assert_eq!(record.state(), AlertState::Muted, "mute is not lifted");
    assert_eq!(record.count(), 3);
}

/// A recurrence on a resolved row is delivered even inside the cooldown: the
/// operator was told it was over.
#[test]
fn a_reopened_row_is_delivered_inside_the_cooldown() {
    let mut ledger = AlertLedger::with_policy(v1());
    let cause = fingerprint("execd.broker.read.fail");
    let id = ledger
        .raise(&cause, Severity::Critical, &[], 0)
        .expect("first")
        .alert_id;
    ledger
        .transition(&id, AlertState::Resolved)
        .expect("resolve");
    let outcome = ledger
        .raise(&cause, Severity::Critical, &[], SECOND)
        .expect("recurrence");
    assert!(outcome.reopened);
    assert_eq!(
        outcome.delivery,
        Delivery::Deliver(DeliveryReason::Reopened)
    );
    assert_eq!(ledger.get(&id).expect("row").state(), AlertState::Open);
}

// ── escalation ───────────────────────────────────────────────────────────────

/// A cause that keeps coming back climbs the ladder one step per escalation
/// timeout, never falls back, and stops at `PAGING`.
#[test]
fn sustained_recurrence_escalates_monotonically() {
    let mut ledger = AlertLedger::with_policy(v1());
    let cause = fingerprint("runtime.queue.p1.backpressure");
    let id = ledger
        .raise(&cause, Severity::Info, &[], 0)
        .expect("first")
        .alert_id;

    // Sightings every ten minutes for three hours, always raised at INFO: the
    // producer never says it got worse, the policy does.
    let mut last_step = 0;
    let mut last_severity = Severity::Info;
    let mut escalations = Vec::new();
    for tick in 1..=18 {
        let at = tick * 10 * MINUTE;
        let outcome = ledger
            .raise(&cause, Severity::Info, &[], at)
            .expect("recurrence");
        assert!(
            outcome.escalation_step >= last_step,
            "step fell at {at}: {} → {}",
            last_step,
            outcome.escalation_step
        );
        assert!(
            outcome.severity >= last_severity,
            "severity fell at {at}: {last_severity} → {}",
            outcome.severity
        );
        assert_eq!(
            outcome.severity, ESCALATION_LADDER[outcome.escalation_step as usize],
            "the step is the floor"
        );
        if outcome.escalation_step > last_step {
            assert_eq!(
                outcome.delivery,
                Delivery::Deliver(DeliveryReason::Escalated),
                "an escalation is always delivered"
            );
            escalations.push((at, outcome.escalation_step, outcome.severity));
        } else {
            assert_eq!(
                outcome.delivery,
                Delivery::Deliver(DeliveryReason::CooldownElapsed),
                "ten minutes is past the one-minute cooldown"
            );
        }
        last_step = outcome.escalation_step;
        last_severity = outcome.severity;
    }

    assert_eq!(
        escalations,
        vec![
            (30 * MINUTE, 1, Severity::Warn),
            (60 * MINUTE, 2, Severity::Critical),
            (90 * MINUTE, 3, Severity::Paging),
        ],
        "one step per escalation timeout, and the ladder ends at PAGING"
    );
    assert_eq!(last_step, MAX_ESCALATION_STEP);
    assert_eq!(
        ledger.get(&id).expect("row").severity(),
        Severity::Paging,
        "the durable row carries the escalated severity"
    );
}

/// The escalated severity is a floor, not a replacement: a producer raising
/// `CRITICAL` on a step-1 row keeps `CRITICAL`.
#[test]
fn the_escalation_floor_never_lowers_a_raised_severity() {
    let mut ledger = AlertLedger::with_policy(v1());
    let cause = fingerprint("execd.credential.expired");
    let id = ledger
        .raise(&cause, Severity::Critical, &[], 0)
        .expect("first")
        .alert_id;
    let outcome = ledger
        .raise(&cause, Severity::Info, &[], 30 * MINUTE)
        .expect("step 1, raised at INFO");
    assert_eq!(outcome.escalation_step, 1);
    assert_eq!(
        outcome.severity,
        Severity::Critical,
        "the step-1 floor is WARN and the row is CRITICAL"
    );
    assert_eq!(ledger.get(&id).expect("row").severity(), Severity::Critical);
}

// ── storm budget ─────────────────────────────────────────────────────────────

/// Past the budget the deliveries collapse into one summary row and every
/// collapsed cause is still its own row.
#[test]
fn storm_budget_collapses_to_one_summary_without_losing_rows() {
    let policy = AlertPolicy::new(MINUTE, 30 * MINUTE, 3).expect("policy");
    let mut ledger = AlertLedger::with_policy(policy);
    let causes: Vec<Fingerprint> = (0..6)
        .map(|index| fingerprint(&format!("provider.kis.ws.reconnect.{index}")))
        .collect();
    let severities = [
        Severity::Warn,
        Severity::Warn,
        Severity::Warn,
        Severity::Warn,
        Severity::Critical,
        Severity::Warn,
    ];

    let summary_id = AlertId::derive(&fingerprint(STORM_FINGERPRINT));
    let mut collapsed = 0u64;
    for (index, cause) in causes.iter().enumerate() {
        let at = index as i64;
        let outcome = ledger
            .raise(
                cause,
                severities[index],
                &[evidence("log://ws/reconnect")],
                at,
            )
            .expect("raise");
        if index < 3 {
            assert_eq!(
                outcome.delivery,
                Delivery::Deliver(DeliveryReason::First),
                "cause {index} is inside the budget"
            );
        } else {
            collapsed += 1;
            assert_eq!(
                outcome.delivery,
                Delivery::Storm {
                    summary_alert_id: summary_id.clone(),
                    suppressed_count: collapsed,
                },
                "cause {index} is over the budget"
            );
        }
    }

    // Six causes and one summary. Nothing was merged away.
    assert_eq!(ledger.len(), 7);
    for (index, cause) in causes.iter().enumerate() {
        let record = ledger
            .get(&AlertId::derive(cause))
            .expect("the row is kept");
        assert_eq!(record.count(), 1);
        assert_eq!(record.state(), AlertState::Open);
        assert_eq!(
            record.severity(),
            severities[index],
            "a collapsed delivery does not rewrite the row"
        );
        assert_eq!(record.evidence_refs().len(), 1);
    }

    // The summary carries the suppressed count and the list of fingerprints.
    let summary = ledger.get(&summary_id).expect("summary row");
    assert_eq!(summary.count(), 3, "three deliveries were stood in for");
    assert_eq!(
        summary.severity(),
        Severity::Critical,
        "the highest severity it swallowed"
    );
    let named: Vec<String> = summary
        .evidence_refs()
        .iter()
        .map(|reference| reference.as_str().to_string())
        .collect();
    assert_eq!(
        named,
        causes[3..]
            .iter()
            .map(|cause| format!("{STORM_SUPPRESSED_PREFIX}{cause}"))
            .collect::<Vec<String>>(),
        "the evidence union is the list of collapsed fingerprints"
    );

    // The summary is not itself a new cause in the window.
    assert_eq!(ledger.new_in_window(0), 6);

    // A recurrence of a collapsed cause is an ordinary sighting again: the
    // budget is about *new* causes.
    let recurrence = ledger
        .raise(&causes[5], Severity::Warn, &[], 10)
        .expect("recurrence");
    assert_eq!(
        recurrence.delivery,
        Delivery::Suppressed(SuppressionReason::WithinCooldown)
    );
    assert_eq!(recurrence.count, 2);

    // The next window starts a fresh budget.
    let next = ledger
        .raise(
            &fingerprint("provider.kis.ws.reconnect.next"),
            Severity::Warn,
            &[],
            MINUTE,
        )
        .expect("a new window");
    assert_eq!(next.delivery, Delivery::Deliver(DeliveryReason::First));
    assert_eq!(ledger.new_in_window(MINUTE), 1);
}

/// A producer cannot raise the summary row directly.
#[test]
fn the_storm_summary_fingerprint_is_reserved() {
    let mut ledger = AlertLedger::with_policy(v1());
    let refused = ledger
        .raise(&fingerprint(STORM_FINGERPRINT), Severity::Warn, &[], SECOND)
        .expect_err("only the policy raises the summary");
    assert!(matches!(refused, RuntimeError::InvalidField { .. }));
    assert!(ledger.is_empty());
}

// ── restart ──────────────────────────────────────────────────────────────────

/// A ledger rebuilt with `admit` decides exactly what the process that died
/// would have decided — cooldown window, escalation step and storm budget.
#[test]
fn policy_state_survives_restart_exactly() {
    let policy = AlertPolicy::new(MINUTE, 30 * MINUTE, 3).expect("policy");
    let mut live = AlertLedger::with_policy(policy);

    // A cause that has been failing for an hour: step 2, mid-window.
    let sustained = fingerprint("sla.MEMORY.RSS_SLOPE_BYTES_PER_HOUR");
    live.raise(&sustained, Severity::Warn, &[evidence("soak:run:1")], 0)
        .expect("first");
    for tick in 1..=6 {
        live.raise(&sustained, Severity::Warn, &[], tick * 10 * MINUTE)
            .expect("recurrence");
    }
    // Two more causes born in one storm window, so that window is one short of
    // its budget of three when the process dies.
    for index in 0..2 {
        live.raise(
            &fingerprint(&format!("sla.HOST.QUEUE_DEPTH.{index}")),
            Severity::Critical,
            &[],
            90 * MINUTE + index,
        )
        .expect("raise");
    }
    // An operator's standing decision rides along.
    let acked = AlertId::derive(&fingerprint("sla.HOST.QUEUE_DEPTH.0"));
    live.transition(&acked, AlertState::Acked).expect("ack");

    let rows: Vec<AlertRecord> = live.records().map(stored).collect();
    assert_eq!(
        rows,
        live.records().cloned().collect::<Vec<AlertRecord>>(),
        "the wire form is lossless"
    );
    let mut restored = AlertLedger::with_policy(policy);
    for record in &rows {
        restored.admit(record.clone()).expect("re-admitted");
    }
    assert_eq!(restored.len(), live.len());
    assert_eq!(
        restored.new_in_window(90 * MINUTE),
        2,
        "the storm window is rebuilt from the rows"
    );
    assert_eq!(
        restored.new_in_window(90 * MINUTE),
        live.new_in_window(90 * MINUTE)
    );

    // Drive both ledgers with the same sightings and require identical
    // decisions: inside the cooldown, past it, one more escalation step, and a
    // new cause that tips the window over its budget.
    let script: Vec<(Fingerprint, Severity, i64)> = vec![
        (sustained.clone(), Severity::Warn, 60 * MINUTE + 2),
        (sustained.clone(), Severity::Warn, 61 * MINUTE),
        (sustained.clone(), Severity::Warn, 90 * MINUTE),
        (
            fingerprint("sla.HOST.QUEUE_DEPTH.2"),
            Severity::Warn,
            90 * MINUTE + 2,
        ),
        (
            fingerprint("sla.HOST.QUEUE_DEPTH.3"),
            Severity::Warn,
            90 * MINUTE + 3,
        ),
    ];
    let mut seen = Vec::new();
    for (cause, severity, at) in &script {
        let expected = live.raise(cause, *severity, &[], *at).expect("live");
        let actual = restored
            .raise(cause, *severity, &[], *at)
            .expect("restored");
        assert_eq!(actual, expected, "the restart changed a decision at {at}");
        seen.push(expected.delivery.clone());
    }
    assert_eq!(
        seen,
        vec![
            Delivery::Suppressed(SuppressionReason::WithinCooldown),
            Delivery::Deliver(DeliveryReason::CooldownElapsed),
            Delivery::Deliver(DeliveryReason::Escalated),
            Delivery::Deliver(DeliveryReason::First),
            Delivery::Storm {
                summary_alert_id: AlertId::derive(&fingerprint(STORM_FINGERPRINT)),
                suppressed_count: 1,
            },
        ],
        "the script exercises all three axes"
    );
    assert_eq!(
        restored.records().cloned().collect::<Vec<AlertRecord>>(),
        live.records().cloned().collect::<Vec<AlertRecord>>(),
        "every row is the row the live ledger holds"
    );
    assert_eq!(
        restored.get(&acked).expect("the acknowledged row").state(),
        AlertState::Acked,
        "a restart may not edit an operator's decision"
    );
}

// ── counterexamples ──────────────────────────────────────────────────────────

/// A policy that would deliver nothing, or escalate on what it suppresses, is
/// refused at construction.
#[test]
fn a_policy_that_means_nothing_is_refused() {
    for (cooldown, escalation, budget, why) in [
        (MINUTE, 30 * MINUTE, 0, "a budget of zero delivers nothing"),
        (-1, 30 * MINUTE, 3, "a negative cooldown"),
        (MINUTE, -1, 3, "a negative escalation timeout"),
        (
            10 * MINUTE,
            MINUTE,
            3,
            "escalating faster than the cooldown counts suppressed repeats",
        ),
    ] {
        assert!(
            matches!(
                AlertPolicy::new(cooldown, escalation, budget),
                Err(RuntimeError::InvalidField { .. })
            ),
            "{why} must be refused"
        );
    }
    // The permitted "off" shapes.
    let no_cooldown =
        AlertPolicy::new(0, 0, 1).expect("everything is delivered, nothing escalates");
    assert_eq!(no_cooldown.escalation_step(10 * 30 * MINUTE), 0);
    let mut ledger = AlertLedger::with_policy(no_cooldown);
    let cause = fingerprint("host.clock.skew");
    ledger
        .raise(&cause, Severity::Warn, &[], SECOND)
        .expect("first");
    assert_eq!(
        ledger
            .raise(&cause, Severity::Warn, &[], 2 * SECOND)
            .expect("recurrence")
            .delivery,
        Delivery::Deliver(DeliveryReason::CooldownElapsed),
        "a zero cooldown makes every distinct instant its own window"
    );
}

/// A sighting before the row's last one is refused, and a refused storm
/// collapse leaves no half-made row behind.
#[test]
fn a_clock_that_ran_backwards_changes_nothing() {
    let policy = AlertPolicy::new(MINUTE, 30 * MINUTE, 1).expect("policy");
    let mut ledger = AlertLedger::with_policy(policy);
    let first = fingerprint("provider.a");
    ledger
        .raise(&first, Severity::Warn, &[], 100 * SECOND)
        .expect("first");
    // Over budget: the delivery collapses and the summary's last sighting is
    // 110 s.
    let collapsed = ledger
        .raise(
            &fingerprint("provider.b"),
            Severity::Warn,
            &[],
            110 * SECOND,
        )
        .expect("collapsed");
    assert!(matches!(collapsed.delivery, Delivery::Storm { .. }));
    assert_eq!(ledger.len(), 3);

    // A third cause at an instant the summary has already passed: refused, and
    // the row is not created.
    let late = fingerprint("provider.c");
    let refused = ledger
        .raise(&late, Severity::Warn, &[], 105 * SECOND)
        .expect_err("the summary cannot take a sighting that precedes its last");
    assert_eq!(
        refused,
        RuntimeError::ClockRegression {
            field: "AlertRecord.last_seen_ns",
            now_ns: 105 * SECOND,
            previous_ns: 110 * SECOND,
        }
    );
    assert_eq!(ledger.len(), 3, "no row was left behind");
    assert!(ledger.get(&AlertId::derive(&late)).is_none());

    // And the ordinary case: a recurrence before the row's own last sighting.
    let refused = ledger
        .raise(&first, Severity::Warn, &[], 99 * SECOND)
        .expect_err("a sighting cannot precede the last one");
    assert_eq!(
        refused,
        RuntimeError::ClockRegression {
            field: "AlertRecord.last_seen_ns",
            now_ns: 99 * SECOND,
            previous_ns: 100 * SECOND,
        }
    );
    let record = ledger.get(&AlertId::derive(&first)).expect("row");
    assert_eq!(record.count(), 1);
    assert_eq!(record.last_seen_ns(), 100 * SECOND);
}

/// A stored row that contradicts itself is refused at the door, so the policy
/// never derives a window or a step from an impossible row.
#[test]
fn a_self_contradictory_row_is_refused_on_restore() {
    let mut live = AlertLedger::with_policy(v1());
    let cause = fingerprint("sla.MEMORY.RSS_BYTES");
    live.raise(
        &cause,
        Severity::Critical,
        &[evidence("soak:run:1")],
        MINUTE,
    )
    .expect("first");
    live.raise(&cause, Severity::Critical, &[], 2 * MINUTE)
        .expect("recurrence");
    let good = live.records().next().expect("a row").clone();
    let json = serde_json::to_string(&good).expect("serialize");

    for (from, to, why) in [
        (
            r#""count":2"#,
            r#""count":0"#,
            "a row exists because it was raised",
        ),
        (
            r#""last_seen_ns":120000000000"#,
            r#""last_seen_ns":1"#,
            "a window that ends before it starts",
        ),
        (
            r#""first_seen_ns":60000000000"#,
            r#""first_seen_ns":-1"#,
            "an instant before the epoch",
        ),
    ] {
        assert!(json.contains(from), "the fixture must contain {from}");
        let broken = json.replace(from, to);
        assert!(
            serde_json::from_str::<AlertRecord>(&broken).is_err(),
            "{why} must be refused"
        );
    }

    // An id the fingerprint does not derive.
    let other = AlertId::derive(&fingerprint("something.else"));
    let mislabelled = json.replace(good.alert_id().as_str(), other.as_str());
    assert!(serde_json::from_str::<AlertRecord>(&mislabelled).is_err());

    // And a duplicate restore cannot overwrite a live row.
    let mut restored = AlertLedger::with_policy(v1());
    restored.admit(good.clone()).expect("first restore");
    assert!(matches!(
        restored.admit(good),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert_eq!(restored.len(), 1);
}
