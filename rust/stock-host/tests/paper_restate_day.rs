//! `stockctl paper restate-day` (`stock_host::paper_restate_day`, 정민님 2026-10-28 08:1x KST
//! 승인, runtime generation 31) over a runtime whose US-PAPER-1 close of 2026-10-27 was recorded
//! before KIS's overnight batch (97,655.1890) and whose close of 2026-10-30 was read on Saturday
//! with part of Friday's sales out of 주문가능현금 (91,211.6500, 정민님 2026-11-04 04:5x KST
//! 승인): the repository's file appends one correction to each (98,281.2890 · 98,507.3942) and the
//! recorded rows stay; a second run is `UNCHANGED`; an install after the 10-27 correction is in
//! leaves it `UNCHANGED` and adds the 10-30 one; `--check` writes nothing; a file whose original
//! is not the recorded row (a figure or the scale) is refused and writes nothing. And the
//! repository's records are the recorded holdings plus the settled cash.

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
/// The basis the live US rows of 10-27 and 10-30 state.
const LIVE_BASIS: &str = "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + \
                          VTTS3035R 미체결매수 · 현금 = 주문가능현금 + 미체결매수 (모의 해외는 \
                          달러 총평가 없음)";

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

/// The 10-27 close as the runner recorded it at 05:00:15 KST 10-28 (the live row).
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
        source: LIVE_BASIS.into(),
        as_of_ns: 1_793_131_215_176_472_600,
    }
}

/// The 10-30 close as the runner recorded it at 07:50:15 KST Saturday 10-31 (the live row).
fn recorded_1030() -> AccountDay {
    AccountDay {
        session: "2026-10-30".into(),
        total_eval_raw: 912_116_500,
        cash_raw: 300_181_900,
        orderable_raw: Some(300_181_900),
        as_of_ns: 1_793_400_615_469_297_900,
        ..recorded()
    }
}

/// A released runtime at this build's generation holding `closes`.
fn state(temp: &Temp, closes: &[AccountDay]) -> PathBuf {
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
    for close in closes {
        day_records::write_account_day(&tx, close).expect("the recorded close");
    }
    tx.commit().expect("commit");
    state
}

fn runtime(state: &Path) -> Connection {
    Connection::open(state.join("runtime.sqlite")).expect("runtime.sqlite")
}

fn corrections(state: &Path, session: &str) -> Vec<day_records::AccountDayRestatement> {
    day_records::account_day_restatements(&runtime(state), session, "US-PAPER-1", "US")
        .expect("corrections")
}

/// `(session, outcome, restatement_no, total_before, total_after)` of each close of a report.
fn outcomes(
    report: &paper_restate_day::RestateDayReport,
) -> Vec<(&str, &'static str, i64, &str, &str)> {
    report
        .days
        .iter()
        .map(|day| {
            assert_eq!(
                (day.account_id.as_str(), day.market.as_str()),
                ("US-PAPER-1", "US")
            );
            (
                day.session.as_str(),
                day.outcome,
                day.restatement_no,
                day.total_before.as_str(),
                day.total_after.as_str(),
            )
        })
        .collect()
}

#[test]
fn each_us_close_is_corrected_once_and_its_recorded_row_stays() {
    let temp = Temp::new();
    let state = state(&temp, &[recorded(), recorded_1030()]);
    let file = repo(FILE);
    // --check: what it would write, nothing written.
    let checked = paper_restate_day::restate_day(&state, &file, true, &At(T0)).expect("checked");
    assert!(checked.check);
    assert_eq!(
        checked
            .days
            .iter()
            .map(|day| day.outcome)
            .collect::<Vec<_>>(),
        ["RESTATED", "RESTATED"]
    );
    assert!(
        corrections(&state, "2026-10-27").is_empty(),
        "--check writes nothing"
    );
    assert!(
        corrections(&state, "2026-10-30").is_empty(),
        "--check writes nothing"
    );

    let report =
        paper_restate_day::restate_day(&state, &file, false, &At(T0 + NS)).expect("restated");
    assert_eq!(
        outcomes(&report),
        [
            ("2026-10-27", "RESTATED", 1, "97655.1890", "98281.2890"),
            ("2026-10-30", "RESTATED", 1, "91211.6500", "98507.3942"),
        ]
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

    let stored = corrections(&state, "2026-10-27");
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
    let stored = corrections(&state, "2026-10-30");
    assert_eq!(stored.len(), 1);
    let fixed = &stored[0].correction;
    assert_eq!(
        (
            fixed.scale,
            fixed.total_eval_raw,
            fixed.cash_raw,
            fixed.orderable_raw
        ),
        (4, 985_073_942, 373_139_342, Some(300_181_900))
    );
    assert_eq!(
        fixed.approval,
        "정민님 2026-11-04 04:5x KST 승인 (US 10-30 마감 정정 기록 추가)"
    );
    assert!(
        fixed
            .cause
            .starts_with("증권사 정산 전 마감 기록 — 금요일 매도 대금 미정산(토요일"),
        "{}",
        fixed.cause
    );
    for close in [recorded(), recorded_1030()] {
        assert_eq!(
            day_records::account_day(&runtime(&state), &close.session, "US-PAPER-1", "US")
                .expect("row"),
            Some(close),
            "the recorded row stays"
        );
    }

    // A resumed install: nothing again.
    let again =
        paper_restate_day::restate_day(&state, &file, false, &At(T0 + 2 * NS)).expect("again");
    assert_eq!(
        outcomes(&again),
        [
            ("2026-10-27", "UNCHANGED", 1, "98281.2890", "98281.2890"),
            ("2026-10-30", "UNCHANGED", 1, "98507.3942", "98507.3942"),
        ]
    );
    assert_eq!(corrections(&state, "2026-10-27").len(), 1);
    assert_eq!(corrections(&state, "2026-10-30").len(), 1);
}

/// The live runtime: the 10-27 close was corrected by the 10-28 install (its file then held that
/// close alone). This file leaves that correction as it is and adds the 10-30 one.
#[test]
fn an_install_after_the_1027_correction_adds_the_1030_one_alone() {
    let temp = Temp::new();
    let state = state(&temp, &[recorded(), recorded_1030()]);
    let earlier = temp.0.join("restate-1028.json");
    let mut file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(repo(FILE)).expect("the file"))
            .expect("JSON");
    file["days"]
        .as_array_mut()
        .expect("days")
        .retain(|day| day["session"] == "2026-10-27");
    std::fs::write(&earlier, file.to_string()).expect("the 10-28 file");
    paper_restate_day::restate_day(&state, &earlier, false, &At(T0)).expect("10-28 install");
    let applied = corrections(&state, "2026-10-27")[0]
        .correction
        .applied_at_ns;

    let report = paper_restate_day::restate_day(&state, &repo(FILE), false, &At(T0 + NS))
        .expect("this install");
    assert_eq!(
        outcomes(&report),
        [
            ("2026-10-27", "UNCHANGED", 1, "98281.2890", "98281.2890"),
            ("2026-10-30", "RESTATED", 1, "91211.6500", "98507.3942"),
        ]
    );
    let kept = corrections(&state, "2026-10-27");
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].correction.applied_at_ns, applied,
        "not written again"
    );
    assert_eq!(corrections(&state, "2026-10-30").len(), 1);
}

#[test]
fn a_close_that_is_not_the_files_original_is_refused_and_nothing_is_written() {
    let file = repo(FILE);
    for (what, closes) in [
        (
            "a total",
            vec![
                AccountDay {
                    total_eval_raw: 976_551_891,
                    ..recorded()
                },
                recorded_1030(),
            ],
        ),
        (
            "the 주문가능현금",
            vec![
                AccountDay {
                    orderable_raw: None,
                    ..recorded()
                },
                recorded_1030(),
            ],
        ),
        (
            "the scale",
            vec![
                AccountDay {
                    scale: 2,
                    ..recorded()
                },
                recorded_1030(),
            ],
        ),
        (
            "the 10-30 cash",
            vec![
                recorded(),
                AccountDay {
                    cash_raw: 300_181_901,
                    ..recorded_1030()
                },
            ],
        ),
        // No recorded 10-30 close at all.
        ("a missing close", vec![recorded()]),
    ] {
        let temp = Temp::new();
        let state = state(&temp, &closes);
        let refused =
            paper_restate_day::restate_day(&state, &file, false, &At(T0)).expect_err("refused");
        assert!(
            matches!(refused, RestateDayError::Refused(_)),
            "{what}: {refused}"
        );
        assert_eq!(refused.code(), "DAY_RESTATE_REFUSED", "{what}");
        assert!(
            corrections(&state, "2026-10-27").is_empty(),
            "{what}: nothing written"
        );
        assert!(
            corrections(&state, "2026-10-30").is_empty(),
            "{what}: nothing written"
        );
    }
}

/// The repository's records. 10-27: the recorded holdings (total − cash of the recorded row) plus
/// the 주문가능현금 after KIS's batch, 10,962.63 — the cash is all orderable (no buy works after
/// the close). 10-30: the recorded holdings (61,193.46) plus the cash by the day's flows — the
/// 10-29 close's 12,351.28 + sold 35,845.20 − bought 10,765.20 − the schedule's fees 117.3458
/// (`kis-paper:20261030:*` fills) = 37,313.9342, of which the broker's 30,018.19 is orderable.
#[test]
fn the_repositorys_records_are_the_recorded_holdings_plus_the_settled_cash() {
    let days = paper_restate_day::read_file(&repo(FILE)).expect("the file reads");
    assert_eq!(days.len(), 2);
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

    let day = &days[1];
    assert_eq!(
        (day.session.as_str(), day.account_id.as_str(), day.scale),
        ("2026-10-30", "US-PAPER-1", 4)
    );
    let holdings = day.original.total_eval_raw - day.original.cash_raw;
    assert_eq!(holdings, 611_934_600, "61,193.46 held at the close");
    let flows = 123_512_800 + 358_452_000 - 107_652_000 - 1_173_458;
    assert_eq!(flows, 373_139_342, "37,313.9342");
    assert_eq!(day.restated.cash_raw, flows);
    assert_eq!(
        day.restated.orderable_raw, day.original.orderable_raw,
        "the broker's 주문가능현금 as read"
    );
    assert_eq!(
        day.restated.total_eval_raw,
        holdings + day.restated.cash_raw
    );
    assert_eq!(
        day.restated.cash_raw - day.original.cash_raw,
        72_957_442,
        "7,295.7442 of Friday's sales not yet orderable"
    );
    assert!(day.cause.contains("37,313.9342"), "{}", day.cause);
    let original = recorded_1030();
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
