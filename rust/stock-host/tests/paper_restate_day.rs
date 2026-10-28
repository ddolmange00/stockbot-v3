//! `stockctl paper restate-day` (`stock_host::paper_restate_day`, 정민님 2026-10-28 08:1x KST
//! 승인, runtime generation 31) over a runtime whose US-PAPER-1 close of 2026-10-27 was recorded
//! before KIS's overnight batch (97,655.1890): the repository's file appends one correction
//! (98,281.2890) and the recorded row stays; a second run is `UNCHANGED`; `--check` writes
//! nothing; a file whose original is not the recorded row (a figure or the scale) is refused and
//! writes nothing. And the repository's record is the recorded holdings plus the settled cash.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::error::DomainError;
use stock_domain::sqlite::day_records::{self, AccountDay};
use stock_domain::sqlite::{LeaseClock, LeasePolicy};
use stock_host::paper_restate_day::{self, RestateDayError};
use stock_host::service::{HostService, Time};
use stock_runtime::lifecycle::ServiceKind;

const NS: i64 = 1_000_000_000;
/// 2026-10-28 15:40 KST, the install.
const T0: i64 = 1_793_169_600 * NS;
const SESSION: &str = "stock-host.execution.v1";
const FILE: &str = "scripts/ops/deploy/account-day-restatements.v1.json";

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-paper-restate-day-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("temp");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// The close as the runner recorded it at 05:00:15 KST 10-28 (the live row).
fn recorded() -> AccountDay {
    AccountDay {
        session: "2026-10-27".into(),
        account_id: "US-PAPER-1".into(),
        market: "US".into(),
        currency: "USD".into(),
        scale: 4,
        total_eval_raw: 976_551_890,
        cash_raw: 103_365_300,
        orderable_raw: Some(79_006_300),
        realized_pnl_raw: None,
        fees_raw: None,
        tax_raw: None,
        nav_raw: None,
        source:
            "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수"
                .into(),
        as_of_ns: 1_793_131_215_176_472_600,
    }
}

/// A released runtime at this build's generation holding `close`.
fn state(temp: &Temp, close: &AccountDay) -> PathBuf {
    let state = temp.0.join("state");
    let at = |ns: i64| Time {
        monotonic_ns: ns,
        unix_ns: ns,
    };
    let mut host = HostService::open(
        &state,
        ServiceKind::Runtime,
        SESSION,
        at(T0 - 600 * NS),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("first boot opens");
    host.release_offline(at(T0 - 599 * NS)).expect("released");
    drop(host);
    let mut conn = Connection::open(state.join("runtime.sqlite")).expect("runtime.sqlite");
    let tx = conn.transaction().expect("tx");
    day_records::write_account_day(&tx, close).expect("the recorded close");
    tx.commit().expect("commit");
    state
}

fn runtime(state: &Path) -> Connection {
    Connection::open(state.join("runtime.sqlite")).expect("runtime.sqlite")
}

fn corrections(state: &Path) -> Vec<day_records::AccountDayRestatement> {
    day_records::account_day_restatements(&runtime(state), "2026-10-27", "US-PAPER-1", "US")
        .expect("corrections")
}

#[test]
fn the_us_1027_close_is_corrected_once_and_its_recorded_row_stays() {
    let temp = Temp::new();
    let state = state(&temp, &recorded());
    let file = repo(FILE);
    // --check: what it would write, nothing written.
    let checked = paper_restate_day::restate_day(&state, &file, true, &At(T0)).expect("checked");
    assert!(checked.check);
    assert_eq!(checked.days[0].outcome, "RESTATED");
    assert!(corrections(&state).is_empty(), "--check writes nothing");

    let report =
        paper_restate_day::restate_day(&state, &file, false, &At(T0 + NS)).expect("restated");
    let day = &report.days[0];
    assert_eq!(
        (
            day.account_id.as_str(),
            day.market.as_str(),
            day.session.as_str(),
            day.outcome,
            day.restatement_no
        ),
        ("US-PAPER-1", "US", "2026-10-27", "RESTATED", 1)
    );
    assert_eq!(
        (day.total_before.as_str(), day.total_after.as_str()),
        ("97655.1890", "98281.2890")
    );
    let line: serde_json::Value =
        serde_json::from_str(&paper_restate_day::render(&Ok(report.clone())).expect("line"))
            .expect("one JSON line");
    assert_eq!(
        (&line["verb"], &line["ok"], &line["days"][0]["outcome"]),
        (
            &serde_json::json!("paper.restate-day"),
            &serde_json::json!(true),
            &serde_json::json!("RESTATED")
        )
    );

    let stored = corrections(&state);
    assert_eq!(stored.len(), 1);
    let fixed = &stored[0].correction;
    assert_eq!(
        (
            fixed.scale,
            fixed.total_eval_raw,
            fixed.cash_raw,
            fixed.orderable_raw
        ),
        (4, 982_812_890, 109_626_300, Some(109_626_300))
    );
    assert_eq!(
        fixed.approval,
        "정민님 2026-10-28 08:1x KST 승인 (US 10-27 마감 정정 기록 추가)"
    );
    assert!(
        fixed.cause.starts_with("증권사 정산 전 마감 기록"),
        "{}",
        fixed.cause
    );
    assert_eq!(fixed.applied_at_ns, T0 + NS);
    assert_eq!(
        day_records::account_day(&runtime(&state), "2026-10-27", "US-PAPER-1", "US").expect("row"),
        Some(recorded()),
        "the recorded row stays"
    );

    // A resumed install: nothing again.
    let again =
        paper_restate_day::restate_day(&state, &file, false, &At(T0 + 2 * NS)).expect("again");
    assert_eq!(
        (again.days[0].outcome, again.days[0].restatement_no),
        ("UNCHANGED", 1)
    );
    assert_eq!(
        (
            again.days[0].total_before.as_str(),
            again.days[0].total_after.as_str()
        ),
        ("98281.2890", "98281.2890")
    );
    assert_eq!(corrections(&state).len(), 1);
}

#[test]
fn a_close_that_is_not_the_files_original_is_refused_and_nothing_is_written() {
    let file = repo(FILE);
    for (what, close) in [
        (
            "a total",
            AccountDay {
                total_eval_raw: 976_551_891,
                ..recorded()
            },
        ),
        (
            "the 주문가능현금",
            AccountDay {
                orderable_raw: None,
                ..recorded()
            },
        ),
        (
            "the scale",
            AccountDay {
                scale: 2,
                ..recorded()
            },
        ),
    ] {
        let temp = Temp::new();
        let state = state(&temp, &close);
        let refused =
            paper_restate_day::restate_day(&state, &file, false, &At(T0)).expect_err("refused");
        assert!(
            matches!(refused, RestateDayError::Refused(_)),
            "{what}: {refused}"
        );
        assert_eq!(refused.code(), "DAY_RESTATE_REFUSED", "{what}");
        assert!(corrections(&state).is_empty(), "{what}: nothing written");
    }
    // No recorded close at all.
    let temp = Temp::new();
    let state = state(
        &temp,
        &AccountDay {
            session: "2026-10-26".into(),
            ..recorded()
        },
    );
    let refused =
        paper_restate_day::restate_day(&state, &file, false, &At(T0)).expect_err("refused");
    assert_eq!(refused.code(), "DAY_RESTATE_REFUSED");
}

/// The repository's record: the recorded holdings (total − cash of the recorded row) plus the
/// 주문가능현금 after KIS's batch, 10,962.63 — the cash is all orderable (no buy works after the
/// close) — at the recorded row's scale.
#[test]
fn the_repositorys_record_is_the_recorded_holdings_plus_the_settled_cash() {
    let days = paper_restate_day::read_file(&repo(FILE)).expect("the file reads");
    assert_eq!(days.len(), 1);
    let day = &days[0];
    assert_eq!(day.scale, 4);
    let holdings = day.original.total_eval_raw - day.original.cash_raw;
    assert_eq!(holdings, 873_186_590, "87,318.6590 held at the close");
    assert_eq!(day.restated.cash_raw, 109_626_300, "10,962.63");
    assert_eq!(day.restated.orderable_raw, Some(day.restated.cash_raw));
    assert_eq!(
        day.restated.total_eval_raw,
        holdings + day.restated.cash_raw
    );
    assert!(day.cause.contains("10,962.63"), "{}", day.cause);
    let original = recorded();
    assert_eq!(
        (
            day.original.total_eval_raw,
            day.original.cash_raw,
            day.original.orderable_raw
        ),
        (
            original.total_eval_raw,
            original.cash_raw,
            original.orderable_raw
        ),
        "the guard is the live row's figures"
    );
}
