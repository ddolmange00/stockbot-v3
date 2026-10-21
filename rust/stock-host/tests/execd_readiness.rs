//! Execd's Shadow broker conditions and its rate-bounded log
//! (`stock_host::shadow_config::{VenueReadiness, ExecdLog}`).
//!
//! * `VenueReadiness` states `CREDENTIAL_HEALTH`, `BROKER_READ` and
//!   `RECONCILE` from the whole-book reconcile: met only while the last one is
//!   fresh and agreed, and a divergence, a refusal or an old reconcile is
//!   named in the statement rather than read as agreement.
//! * `ExecdLog` writes a line when execd acts or a condition sets in, and one
//!   summary a minute — not one line per step for as long as a backlog lasts
//!   (the full-board cutover of 2026-09-27 wrote one per 50 ms step).

use stock_host::execution::BookReconcile;
use stock_host::execution::driver::{
    DriverReport, PaperTickReport, RECONCILE_VALIDITY_NS, ReconcileRefusal,
};
use stock_host::service::{HostError, Time};
use stock_host::shadow_config::{EXECD_SUMMARY_INTERVAL_NS, ExecdLog, VenueReadiness};
use stock_runtime::lifecycle::{ConditionStatement, ConditionStatus, ReadyCondition as C};

const SECOND: i64 = 1_000_000_000;

fn at(second: i64) -> Time {
    Time {
        monotonic_ns: second * SECOND,
        unix_ns: 1_790_000_000 * SECOND + second * SECOND,
    }
}

fn agreed() -> BookReconcile {
    BookReconcile {
        accounts: 2,
        orders: 3,
        working: 0,
        positions: 2,
        divergences: Vec::new(),
    }
}

fn status(statements: &[ConditionStatement], condition: C) -> (ConditionStatus, String) {
    let stated = statements
        .iter()
        .find(|s| s.condition() == condition)
        .unwrap_or_else(|| panic!("{condition:?} is stated"));
    (stated.status(), stated.evidence().to_string())
}

#[test]
fn broker_conditions_are_met_only_on_a_fresh_agreeing_reconcile_and_name_what_is_not() {
    let mut readiness = VenueReadiness::new();
    // Nothing reconciled yet: read and reconcile are not met; credentials are.
    let none = readiness.statements(at(0)).unwrap();
    assert_eq!(status(&none, C::CredentialHealth).0, ConditionStatus::Met);
    assert_eq!(status(&none, C::BrokerRead).0, ConditionStatus::NotMet);
    assert_eq!(status(&none, C::Reconcile).0, ConditionStatus::NotMet);
    assert!(readiness.due(at(0), false));

    let first = readiness.note(at(0), Ok(agreed())).unwrap();
    assert!(first.is_some_and(
        |line| line.contains("SHADOW_BOOK_RECONCILE") && line.contains("\"matched\":true")
    ));
    let fresh = readiness.statements(at(1)).unwrap();
    assert_eq!(status(&fresh, C::BrokerRead).0, ConditionStatus::Met);
    let (met, evidence) = status(&fresh, C::Reconcile);
    assert_eq!(met, ConditionStatus::Met);
    assert!(evidence.contains("agree on 3 orders"), "{evidence}");
    // Every statement is made at the instant it is asked for.
    assert!(fresh.iter().all(|s| s.observed_at_ns() == at(1).unix_ns));
    // Not due again inside the interval, unless draining.
    assert!(!readiness.due(at(1), false));
    assert!(readiness.due(at(1), true));
    // The same verdict again is not logged again.
    assert_eq!(readiness.note(at(5), Ok(agreed())).unwrap(), None);

    // Older than the validity: nothing is met on it any more.
    let later = at(5).monotonic_ns / SECOND + RECONCILE_VALIDITY_NS / SECOND + 1;
    let stale = readiness.statements(at(later)).unwrap();
    assert_eq!(status(&stale, C::BrokerRead).0, ConditionStatus::NotMet);
    let (met, evidence) = status(&stale, C::Reconcile);
    assert_eq!(met, ConditionStatus::NotMet);
    assert!(evidence.starts_with("SHADOW_BOOK_STALE"), "{evidence}");

    // A divergence: read, not reconciled, and named — and logged as a change.
    let diverged = BookReconcile {
        divergences: vec![
            "order int-1: execd FILLED vs venue ACK".to_string(),
            "position KR-SHADOW-1/005930: execd 10 vs venue 0".to_string(),
        ],
        ..agreed()
    };
    let line = readiness.note(at(30), Ok(diverged)).unwrap().unwrap();
    assert!(line.contains("\"matched\":false"), "{line}");
    let named = readiness.statements(at(30)).unwrap();
    assert_eq!(status(&named, C::BrokerRead).0, ConditionStatus::Met);
    let (met, evidence) = status(&named, C::Reconcile);
    assert_eq!(met, ConditionStatus::NotMet);
    assert!(
        evidence.starts_with("SHADOW_BOOK_DIVERGED")
            && evidence.contains("2 divergences")
            && evidence.contains("order int-1: execd FILLED vs venue ACK")
            && evidence.contains("execd 10 vs venue 0"),
        "{evidence}"
    );

    // A refused reconcile reads nothing and reconciles nothing.
    let refused = readiness
        .note(
            at(31),
            Err(HostError::Contract("execution book unreadable")),
        )
        .unwrap();
    assert!(refused.is_some_and(|line| line.contains("execution book unreadable")));
    let named = readiness.statements(at(31)).unwrap();
    assert_eq!(status(&named, C::BrokerRead).0, ConditionStatus::NotMet);
    let (met, evidence) = status(&named, C::Reconcile);
    assert_eq!(met, ConditionStatus::NotMet);
    assert!(evidence.starts_with("SHADOW_BOOK_REFUSED"), "{evidence}");
}

fn backlog() -> DriverReport {
    DriverReport {
        reconcile_deferred: 2_975,
        ..DriverReport::default()
    }
}

fn events(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["event"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn a_lasting_backlog_is_one_line_when_it_sets_in_and_a_summary_a_minute() {
    let mut log = ExecdLog::new();
    let step_ns = 50_000_000;
    let mut lines = Vec::new();
    // Ninety seconds of 50 ms steps, each with the full-board reconcile backlog.
    let steps = 90 * SECOND / step_ns;
    for step in 0..steps {
        let now = Time {
            monotonic_ns: step * step_ns,
            unix_ns: at(0).unix_ns + step * step_ns,
        };
        lines.extend(log.step(&backlog(), now).unwrap());
    }
    assert_eq!(
        events(&lines),
        vec!["SHADOW_EXECD_STATE", "SHADOW_EXECD_SUMMARY"],
        "1,800 steps, two lines"
    );
    let state: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(state["set"], serde_json::json!(["reconcile_backlog"]));
    assert_eq!(state["reconcile_deferred"], 2_975);
    let summary: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(summary["levels"]["reconcile_backlog"], true);
    assert_eq!(summary["cleared"], serde_json::json!([]));
    assert_eq!(
        summary["window"]["steps"],
        EXECD_SUMMARY_INTERVAL_NS / step_ns + 1,
        "the window closes on the first step a minute after it opened"
    );
    assert_eq!(summary["window"]["reconcile_deferred_max"], 2_975);
}

/// 2026-10-21: the first paper order's notices produced no fill, and the
/// paper venue's own account of that tick (a notice it could not use, an
/// event it refused) never reached the log, because only drives, fills and
/// refused drives made a tick line. A paper venue that acted now does;
/// waiting for a row does not.
#[test]
fn a_paper_venue_that_acted_is_logged_and_one_that_waits_is_not() {
    let mut log = ExecdLog::new();
    let waiting = DriverReport {
        paper: vec![PaperTickReport {
            account_id: "KR-PAPER-1".into(),
            rows_waiting: 1,
            unknown_pending: 1,
            ..PaperTickReport::default()
        }],
        ..DriverReport::default()
    };
    assert!(log.step(&waiting, at(0)).unwrap().is_empty());
    let unusable = DriverReport {
        paper: vec![PaperTickReport {
            account_id: "KR-PAPER-1".into(),
            anomalies: vec!["a fill notice of paper-1 states side \"01\"".into()],
            ..PaperTickReport::default()
        }],
        ..DriverReport::default()
    };
    let lines = log.step(&unusable, at(1)).unwrap();
    assert_eq!(events(&lines), vec!["SHADOW_EXECD_TICK"]);
    assert!(lines[0].contains("states side"), "{lines:?}");
    let restated = DriverReport {
        paper: vec![PaperTickReport {
            account_id: "KR-PAPER-1".into(),
            rows_resolved: 1,
            ..PaperTickReport::default()
        }],
        ..DriverReport::default()
    };
    assert_eq!(
        events(&log.step(&restated, at(2)).unwrap()),
        vec!["SHADOW_EXECD_TICK"]
    );
}

#[test]
fn an_action_is_logged_at_once_and_a_condition_that_stops_is_cleared_at_the_summary() {
    let mut log = ExecdLog::new();
    // A poll the venue answered with nothing is routine.
    let quiet_poll = DriverReport {
        drives: 1,
        polls: 1,
        ..DriverReport::default()
    };
    assert!(log.step(&quiet_poll, at(0)).unwrap().is_empty());
    // A submission is an action: the whole report at once.
    let submitted = DriverReport {
        drives: 1,
        intents_driven: 1,
        submissions: 1,
        ..DriverReport::default()
    };
    let lines = log.step(&submitted, at(1)).unwrap();
    assert_eq!(events(&lines), vec!["SHADOW_EXECD_TICK"]);
    // A poll that brought a fill is an action too.
    let filled = DriverReport {
        drives: 1,
        polls: 1,
        polls_answered: 1,
        fills: 1,
        filled_qty: 10,
        ..DriverReport::default()
    };
    assert_eq!(
        events(&log.step(&filled, at(2)).unwrap()),
        vec!["SHADOW_EXECD_TICK"]
    );
    // A refused reconcile sets in once, with its reason; repeats say nothing.
    let refusing = DriverReport {
        reconcile_refused: vec![ReconcileRefusal {
            account_id: "KR-SHADOW-1".into(),
            instrument_id: "005930".into(),
            reason: "no shadow venue books the account".into(),
        }],
        ..DriverReport::default()
    };
    let lines = log.step(&refusing, at(3)).unwrap();
    assert_eq!(events(&lines), vec!["SHADOW_EXECD_STATE"]);
    assert!(lines[0].contains("no shadow venue books the account"));
    assert!(log.step(&refusing, at(4)).unwrap().is_empty());
    // The first summary still sees it; the next one, a minute without it, clears it.
    let lines = log.step(&DriverReport::default(), at(60)).unwrap();
    let summary: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_eq!(summary["event"], "SHADOW_EXECD_SUMMARY");
    assert_eq!(summary["levels"]["reconcile_refused"], true);
    assert_eq!(
        summary["window"]["refusal_samples"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(summary["window"]["fills"], 1);
    for second in 61..120 {
        assert!(
            log.step(&DriverReport::default(), at(second))
                .unwrap()
                .is_empty()
        );
    }
    let lines = log.step(&DriverReport::default(), at(120)).unwrap();
    let summary: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_eq!(summary["levels"]["reconcile_refused"], false);
    assert_eq!(summary["cleared"], serde_json::json!(["reconcile_refused"]));
    // And it is reported again the moment it recurs.
    assert_eq!(
        events(&log.step(&refusing, at(121)).unwrap()),
        vec!["SHADOW_EXECD_STATE"]
    );
}

/// An account no venue books (`DriverReport::isolated`) is a condition of
/// its own: one `SHADOW_EXECD_STATE` line naming it when it sets in, its
/// level and samples in the summary.
#[test]
fn an_isolated_account_is_a_condition_named_when_it_sets_in() {
    let mut log = ExecdLog::new();
    let why = "KR-PAPER-1: an account no venue books: its orders are not driven";
    let isolated = DriverReport {
        isolated: vec![why.to_string()],
        ..DriverReport::default()
    };
    let lines = log.step(&isolated, at(0)).unwrap();
    assert_eq!(events(&lines), vec!["SHADOW_EXECD_STATE"]);
    let state: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(state["set"], serde_json::json!(["isolated"]));
    assert_eq!(state["isolated"], serde_json::json!([why]));
    assert!(log.step(&isolated, at(1)).unwrap().is_empty(), "once");
    let lines = log.step(&isolated, at(60)).unwrap();
    let summary: serde_json::Value = serde_json::from_str(lines.last().unwrap()).unwrap();
    assert_eq!(summary["levels"]["isolated"], true);
    assert_eq!(
        summary["window"]["isolated_samples"],
        serde_json::json!([why])
    );
}
