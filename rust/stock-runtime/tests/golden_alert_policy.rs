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
//! * **A restart is conservative, never louder.** The rows and the storm
//!   budget come back exactly; the delivery cadence, which the nine durable
//!   axes do not hold, comes back as "last sighting = last delivery = start of
//!   the episode", so a restart can hold a reminder back or start an
//!   escalation over, and can never deliver twice inside a cooldown or page
//!   early.

use stock_runtime::alert::{
    AlertId, AlertLedger, AlertPolicy, AlertRecord, AlertState, COOLDOWN_NS_V2, Delivery,
    DeliveryReason, ESCALATION_LADDER, ESCALATION_TIMEOUT_NS_V2, EvidenceRef, Fingerprint,
    MAX_ESCALATION_STEP, STORM_BUDGET_V2, STORM_FINGERPRINT, STORM_SUPPRESSED_PREFIX, Severity,
    SuppressionReason,
};
use stock_runtime::error::RuntimeError;

// ── fixtures ─────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * SECOND;
/// The v2 cooldown and storm window.
const WINDOW: i64 = 10 * MINUTE;

fn fingerprint(value: &str) -> Fingerprint {
    Fingerprint::new(value).expect("fingerprint")
}

fn evidence(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).expect("evidence ref")
}

/// The v2 policy, spelled out so a change to the constants shows up here.
fn v2() -> AlertPolicy {
    let policy = AlertPolicy::v2();
    assert_eq!(policy.cooldown_ns(), WINDOW, "v2 cooldown: ten minutes");
    assert_eq!(policy.cooldown_ns(), COOLDOWN_NS_V2);
    assert_eq!(
        policy.escalation_timeout_ns(),
        30 * MINUTE,
        "v2 escalation timeout: the IMP-40 §17 30-minute operator tier"
    );
    assert_eq!(policy.escalation_timeout_ns(), ESCALATION_TIMEOUT_NS_V2);
    assert_eq!(
        policy.storm_budget(),
        10,
        "v2 storm budget: ten new causes per ten-minute window"
    );
    assert_eq!(policy.storm_budget(), STORM_BUDGET_V2);
    policy
}

/// The default policy is v2, so every ledger that does not name a policy —
/// the host's SLA alerter among them — runs it.
#[test]
fn the_default_policy_is_v2() {
    assert_eq!(AlertPolicy::default(), v2());
    assert_eq!(AlertLedger::new().policy(), &AlertPolicy::v2());
    // v2 is itself a policy the constructor accepts: the escalation step spans
    // three cooldown windows.
    assert_eq!(
        AlertPolicy::new(COOLDOWN_NS_V2, ESCALATION_TIMEOUT_NS_V2, STORM_BUDGET_V2),
        Ok(AlertPolicy::v2())
    );
    assert_eq!(ESCALATION_TIMEOUT_NS_V2, 3 * COOLDOWN_NS_V2);
}

/// Round trip through the durable representation, exactly as the store reads
/// it back.
fn stored(record: &AlertRecord) -> AlertRecord {
    serde_json::from_str(&serde_json::to_string(record).expect("serialize")).expect("deserialize")
}

// ── cooldown ─────────────────────────────────────────────────────────────────

/// Inside the cooldown window the row keeps counting and nothing is delivered;
/// the first sighting of each new window is delivered again. The boundary is
/// the v2 window itself: 600 s − 1 ns is inside, 600 s is the next window.
#[test]
fn cooldown_suppresses_redelivery_but_keeps_counting() {
    let mut ledger = AlertLedger::with_policy(v2());
    let cause = fingerprint("provider.kis.ws.disconnect");
    let refs = [evidence("log://stream/ws#1")];

    let first = ledger
        .raise(&cause, Severity::Warn, &refs, 0)
        .expect("first");
    assert_eq!(first.delivery, Delivery::Deliver(DeliveryReason::First));
    assert_eq!(first.count, 1);
    let id = first.alert_id.clone();

    // Three sightings inside the first window — one of them a full minute
    // later: counted, not delivered.
    for (index, at) in [SECOND, MINUTE, WINDOW - 1].into_iter().enumerate() {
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
        .raise(&cause, Severity::Warn, &refs, WINDOW)
        .expect("second window");
    assert_eq!(
        elapsed.delivery,
        Delivery::Deliver(DeliveryReason::CooldownElapsed)
    );
    assert_eq!(elapsed.count, 5);
    assert_eq!(
        ledger
            .raise(&cause, Severity::Warn, &refs, 2 * WINDOW - 1)
            .expect("still the second window")
            .delivery,
        Delivery::Suppressed(SuppressionReason::WithinCooldown)
    );
    assert_eq!(
        ledger
            .raise(&cause, Severity::Warn, &refs, 2 * WINDOW)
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
    assert_eq!(record.last_seen_ns(), 2 * WINDOW);
    assert_eq!(record.evidence_refs().len(), 1, "evidence is a union");
}

/// A cause that fails at every one-minute SLA sample for ten minutes is one
/// delivery, not ten — the reason the cooldown is ten minutes and not the
/// sampling interval (ISA-18.2's flood line is ten alarms in ten minutes).
#[test]
fn a_cause_failing_every_minute_is_delivered_once_per_window() {
    let mut ledger = AlertLedger::with_policy(v2());
    let cause = fingerprint("sla.POSITION.POSITION_INTENT_P95_NS");
    let delivered: Vec<i64> = (0..=20)
        .map(|minute| minute * MINUTE)
        .filter(|at| {
            ledger
                .raise(&cause, Severity::Critical, &[], *at)
                .expect("sighting")
                .delivery
                .is_delivered()
        })
        .collect();
    assert_eq!(
        delivered,
        vec![0, WINDOW, 2 * WINDOW],
        "twenty-one sightings, three deliveries"
    );
    assert_eq!(
        ledger.get(&AlertId::derive(&cause)).expect("row").count(),
        21,
        "every sighting is counted"
    );
}

/// A muted row delivers nothing and still counts every sighting.
#[test]
fn mute_suppresses_delivery_but_not_counting() {
    let mut ledger = AlertLedger::with_policy(v2());
    let cause = fingerprint("provider.dart.rate_limit");
    let id = ledger
        .raise(&cause, Severity::Warn, &[], 0)
        .expect("first")
        .alert_id;
    ledger
        .transition(&id, AlertState::Muted)
        .expect("an operator may mute");

    // Inside the window a muted row is suppressed for the window, and in the
    // next one for the mute.
    let within = ledger
        .raise(&cause, Severity::Warn, &[], MINUTE)
        .expect("a muted cause still counts");
    assert_eq!(
        within.delivery,
        Delivery::Suppressed(SuppressionReason::WithinCooldown)
    );
    let muted = ledger
        .raise(&cause, Severity::Warn, &[], WINDOW)
        .expect("a muted cause still counts");
    assert_eq!(
        muted.delivery,
        Delivery::Suppressed(SuppressionReason::Muted)
    );
    assert_eq!(muted.count, 3);

    // Step 1 floors the row at WARN, which it already is: nothing got worse,
    // and the mute holds.
    let stepped = ledger
        .raise(&cause, Severity::Warn, &[], 30 * MINUTE)
        .expect("the cause did not clear");
    assert_eq!(stepped.escalation_step, 1);
    assert_eq!(
        stepped.delivery,
        Delivery::Suppressed(SuppressionReason::Muted)
    );
    let record = ledger.get(&id).expect("row");
    assert_eq!(record.state(), AlertState::Muted, "mute is not lifted");
    assert_eq!(record.count(), 4);
}

/// Only a rise in severity pierces a mute. A muted INFO cause that reaches
/// step 1 became a WARN and is delivered; a muted CRITICAL cause stepping to
/// the WARN and CRITICAL floors changed nothing and stays quiet, and is
/// delivered only when the PAGING floor lifts it.
#[test]
fn only_a_rise_in_severity_pierces_a_mute() {
    let mut ledger = AlertLedger::with_policy(v2());
    let quiet = fingerprint("provider.krx.feed.slow");
    let loud = fingerprint("execd.reconcile.mismatch");
    for (cause, severity) in [(&quiet, Severity::Info), (&loud, Severity::Critical)] {
        let id = ledger
            .raise(cause, severity, &[], 0)
            .expect("first")
            .alert_id;
        ledger.transition(&id, AlertState::Muted).expect("mute");
    }
    // Both recur every ten minutes, so each is one unbroken episode.
    let mut seen = Vec::new();
    for tick in 1..=9 {
        let at = tick * 10 * MINUTE;
        for (cause, severity) in [(&quiet, Severity::Info), (&loud, Severity::Critical)] {
            let outcome = ledger.raise(cause, severity, &[], at).expect("recurrence");
            if outcome.delivery.is_delivered() {
                seen.push((cause.as_str().to_string(), at, outcome.severity));
            }
        }
    }
    assert_eq!(
        seen,
        vec![
            (
                "provider.krx.feed.slow".to_string(),
                30 * MINUTE,
                Severity::Warn
            ),
            (
                "provider.krx.feed.slow".to_string(),
                60 * MINUTE,
                Severity::Critical
            ),
            (
                "provider.krx.feed.slow".to_string(),
                90 * MINUTE,
                Severity::Paging
            ),
            (
                "execd.reconcile.mismatch".to_string(),
                90 * MINUTE,
                Severity::Paging
            ),
        ],
        "every delivery through a mute is a rise in severity"
    );
}

/// A recurrence on a resolved row is delivered even inside the cooldown: the
/// operator was told it was over.
#[test]
fn a_reopened_row_is_delivered_inside_the_cooldown() {
    let mut ledger = AlertLedger::with_policy(v2());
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

/// A cooldown is counted from the row's last delivery, so no two deliveries of
/// one cause are closer than it. On a fixed grid a sighting at the end of one
/// window and another a nanosecond later, at the start of the next, would both
/// have been delivered.
#[test]
fn no_two_deliveries_are_closer_than_one_cooldown() {
    let mut ledger = AlertLedger::with_policy(v2());
    let cause = fingerprint("provider.kis.rest.timeout");
    let raise = |ledger: &mut AlertLedger, at: i64| {
        ledger
            .raise(&cause, Severity::Warn, &[], at)
            .expect("sighting")
            .delivery
    };
    assert_eq!(
        raise(&mut ledger, 0),
        Delivery::Deliver(DeliveryReason::First)
    );
    let late = 2 * WINDOW - 1;
    assert_eq!(
        raise(&mut ledger, late),
        Delivery::Deliver(DeliveryReason::CooldownElapsed)
    );
    assert_eq!(
        raise(&mut ledger, late + 1),
        Delivery::Suppressed(SuppressionReason::WithinCooldown),
        "one nanosecond after a delivery"
    );
    assert_eq!(
        raise(&mut ledger, late + WINDOW - 1),
        Delivery::Suppressed(SuppressionReason::WithinCooldown)
    );
    assert_eq!(
        raise(&mut ledger, late + WINDOW),
        Delivery::Deliver(DeliveryReason::CooldownElapsed),
        "exactly one cooldown after the last delivery"
    );
}

// ── escalation ───────────────────────────────────────────────────────────────

/// Escalation counts one unbroken episode, not the row's age: a gap of one
/// escalation timeout continues the episode, one nanosecond more starts a new
/// one at step 0, and a cause that comes back after two quiet hours is not
/// paged on sight.
#[test]
fn escalation_counts_one_unbroken_episode_not_the_row_s_age() {
    let mut ledger = AlertLedger::with_policy(v2());
    let steady = fingerprint("provider.dart.slow.steady");
    let broken = fingerprint("provider.dart.slow.broken");
    let revived = fingerprint("provider.dart.slow.revived");
    for cause in [&steady, &broken, &revived] {
        ledger.raise(cause, Severity::Info, &[], 0).expect("first");
    }
    let steady_outcome = ledger
        .raise(&steady, Severity::Info, &[], 30 * MINUTE)
        .expect("a gap of exactly one escalation timeout");
    assert_eq!(steady_outcome.escalation_step, 1);
    assert_eq!(steady_outcome.severity, Severity::Warn);

    let broken_outcome = ledger
        .raise(&broken, Severity::Info, &[], 30 * MINUTE + 1)
        .expect("one nanosecond longer");
    assert_eq!(broken_outcome.escalation_step, 0, "a new episode");
    assert_eq!(broken_outcome.severity, Severity::Info);

    let revived_outcome = ledger
        .raise(&revived, Severity::Info, &[], 120 * MINUTE)
        .expect("two quiet hours");
    assert_eq!(revived_outcome.escalation_step, 0);
    assert_eq!(
        revived_outcome.severity,
        Severity::Info,
        "the row's age is not a recurrence"
    );
    assert_eq!(
        revived_outcome.delivery,
        Delivery::Deliver(DeliveryReason::CooldownElapsed)
    );
}

/// A cause that keeps coming back climbs the ladder one step per escalation
/// timeout, never falls back, and stops at `PAGING`.
#[test]
fn sustained_recurrence_escalates_monotonically() {
    let mut ledger = AlertLedger::with_policy(v2());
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
                "each ten-minute sighting opens the next ten-minute window"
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
    let mut ledger = AlertLedger::with_policy(v2());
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
            // The summary goes out at the first collapse of the window, and
            // again when cause 4 raises it to CRITICAL; cause 5 only counts.
            assert_eq!(
                outcome.delivery,
                Delivery::Storm {
                    summary_alert_id: summary_id.clone(),
                    suppressed_count: collapsed,
                    summary_delivered: index != 5,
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

/// The v2 storm budget is the flood line itself: ten new causes inside one
/// ten-minute window are delivered one by one, the eleventh collapses, and the
/// window closes at 600 s exactly — one nanosecond earlier is still inside.
#[test]
fn the_v2_storm_budget_is_ten_new_causes_per_ten_minute_window() {
    let mut ledger = AlertLedger::with_policy(v2());
    let summary_id = AlertId::derive(&fingerprint(STORM_FINGERPRINT));
    for index in 0..10 {
        // Spread across the window; the tenth lands on its last nanosecond.
        let at = if index == 9 {
            WINDOW - 1
        } else {
            index * MINUTE
        };
        let outcome = ledger
            .raise(
                &fingerprint(&format!("provider.storm.{index}")),
                Severity::Warn,
                &[],
                at,
            )
            .expect("raise");
        assert_eq!(
            outcome.delivery,
            Delivery::Deliver(DeliveryReason::First),
            "cause {index} is inside the budget"
        );
    }
    assert_eq!(ledger.new_in_window(WINDOW - 1), 10);

    let eleventh = ledger
        .raise(
            &fingerprint("provider.storm.10"),
            Severity::Warn,
            &[],
            WINDOW - 1,
        )
        .expect("raise");
    assert_eq!(
        eleventh.delivery,
        Delivery::Storm {
            summary_alert_id: summary_id.clone(),
            suppressed_count: 1,
            summary_delivered: true,
        },
        "the eleventh new cause in one window collapses"
    );
    let twelfth = ledger
        .raise(
            &fingerprint("provider.storm.twelfth"),
            Severity::Warn,
            &[],
            WINDOW - 1,
        )
        .expect("raise");
    assert_eq!(
        twelfth.delivery,
        Delivery::Storm {
            summary_alert_id: summary_id,
            suppressed_count: 2,
            summary_delivered: false,
        },
        "the summary has gone out once this window"
    );

    let next = ledger
        .raise(
            &fingerprint("provider.storm.11"),
            Severity::Warn,
            &[],
            WINDOW,
        )
        .expect("raise");
    assert_eq!(
        next.delivery,
        Delivery::Deliver(DeliveryReason::First),
        "600 s opens the next window with a fresh budget"
    );
    assert_eq!(ledger.new_in_window(WINDOW), 1);
    assert_eq!(
        ledger.len(),
        14,
        "thirteen causes and one summary: nothing merged away"
    );
}

/// The storm summary is sent once per storm window: a later storm window sends
/// it again, the same window does not.
#[test]
fn the_storm_summary_is_sent_once_per_storm_window() {
    let policy = AlertPolicy::new(MINUTE, 30 * MINUTE, 1).expect("policy");
    let mut ledger = AlertLedger::with_policy(policy);
    let summary_id = AlertId::derive(&fingerprint(STORM_FINGERPRINT));
    let storm = |count, delivered| Delivery::Storm {
        summary_alert_id: summary_id.clone(),
        suppressed_count: count,
        summary_delivered: delivered,
    };
    let mut raise = |name: &str, at: i64| {
        ledger
            .raise(&fingerprint(name), Severity::Warn, &[], at)
            .expect("raise")
            .delivery
    };
    assert_eq!(raise("a", 0), Delivery::Deliver(DeliveryReason::First));
    assert_eq!(raise("b", 1), storm(1, true));
    assert_eq!(raise("c", 2), storm(2, false));
    assert_eq!(raise("d", MINUTE), Delivery::Deliver(DeliveryReason::First));
    assert_eq!(raise("e", MINUTE + 1), storm(3, true), "a new storm window");
    assert_eq!(raise("f", MINUTE + 2), storm(4, false));
}

/// A producer cannot raise the summary row directly.
#[test]
fn the_storm_summary_fingerprint_is_reserved() {
    let mut ledger = AlertLedger::with_policy(v2());
    let refused = ledger
        .raise(&fingerprint(STORM_FINGERPRINT), Severity::Warn, &[], SECOND)
        .expect_err("only the policy raises the summary");
    assert!(matches!(refused, RuntimeError::InvalidField { .. }));
    assert!(ledger.is_empty());
}

// ── restart ──────────────────────────────────────────────────────────────────

/// A ledger rebuilt with `admit` holds exactly the rows and the storm budget
/// the process that died held. Its delivery cadence — which §12's nine axes do
/// not store — resumes conservatively: every row's last sighting stands for its
/// last delivery and for the start of its current episode. The script below
/// shows both sides of that: the restored ledger never delivers where the dead
/// one would have suppressed, and it escalates later, never earlier.
#[test]
fn a_restart_restores_rows_and_budget_exactly_and_cadence_conservatively() {
    let policy = AlertPolicy::new(MINUTE, 30 * MINUTE, 3).expect("policy");
    let mut live = AlertLedger::with_policy(policy);

    // A cause that has recurred every ten minutes for an hour: step 2.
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
    assert_eq!(
        restored.records().cloned().collect::<Vec<AlertRecord>>(),
        live.records().cloned().collect::<Vec<AlertRecord>>(),
        "every row is the row the live ledger held"
    );
    assert_eq!(
        restored.new_in_window(90 * MINUTE),
        2,
        "the storm window is rebuilt from the rows"
    );

    // (instant, live delivery and step, restored delivery and step)
    let script: Vec<(Fingerprint, i64, Delivery, u32, Delivery, u32)> = vec![
        // Two nanoseconds after the last delivery: both hold it back.
        (
            sustained.clone(),
            60 * MINUTE + 2,
            Delivery::Suppressed(SuppressionReason::WithinCooldown),
            2,
            Delivery::Suppressed(SuppressionReason::WithinCooldown),
            0,
        ),
        // A cooldown later: both deliver.
        (
            sustained.clone(),
            61 * MINUTE,
            Delivery::Deliver(DeliveryReason::CooldownElapsed),
            2,
            Delivery::Deliver(DeliveryReason::CooldownElapsed),
            0,
        ),
        // Ninety minutes into the episode the live ledger pages; the restored
        // one counts its episode from the restart and is at step 1.
        (
            sustained.clone(),
            90 * MINUTE,
            Delivery::Deliver(DeliveryReason::Escalated),
            3,
            Delivery::Deliver(DeliveryReason::CooldownElapsed),
            1,
        ),
        // The storm budget is exact on both sides.
        (
            fingerprint("sla.HOST.QUEUE_DEPTH.2"),
            90 * MINUTE + 2,
            Delivery::Deliver(DeliveryReason::First),
            0,
            Delivery::Deliver(DeliveryReason::First),
            0,
        ),
        (
            fingerprint("sla.HOST.QUEUE_DEPTH.3"),
            90 * MINUTE + 3,
            Delivery::Storm {
                summary_alert_id: AlertId::derive(&fingerprint(STORM_FINGERPRINT)),
                suppressed_count: 1,
                summary_delivered: true,
            },
            0,
            Delivery::Storm {
                summary_alert_id: AlertId::derive(&fingerprint(STORM_FINGERPRINT)),
                suppressed_count: 1,
                summary_delivered: true,
            },
            0,
        ),
    ];
    for (cause, at, live_delivery, live_step, restored_delivery, restored_step) in script {
        let expected = live.raise(&cause, Severity::Warn, &[], at).expect("live");
        let actual = restored
            .raise(&cause, Severity::Warn, &[], at)
            .expect("restored");
        assert_eq!(expected.delivery, live_delivery, "live at {at}");
        assert_eq!(expected.escalation_step, live_step, "live at {at}");
        assert_eq!(actual.delivery, restored_delivery, "restored at {at}");
        assert_eq!(actual.escalation_step, restored_step, "restored at {at}");
        assert!(
            actual.severity <= expected.severity,
            "a restart never escalates early at {at}"
        );
        assert_eq!(actual.count, expected.count, "the count is exact at {at}");
    }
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
        "a zero cooldown delivers every sighting"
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
    let mut live = AlertLedger::with_policy(v2());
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
    let mut restored = AlertLedger::with_policy(v2());
    restored.admit(good.clone()).expect("first restore");
    assert!(matches!(
        restored.admit(good),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert_eq!(restored.len(), 1);
}
