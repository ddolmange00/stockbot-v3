//! `ui.runtime_pnl.v1` (`surface_http::runtime::pnl`) over fixture state directories the
//! production writers filled:
//!
//! * **KR paper** — `stockctl paper adopt` enters two round trips of KR-PAPER-1 (005930 bought
//!   10-20 and sold 10-21; 000660 bought 10-22 and sold 10-23 at ten times its price; 035420
//!   bought and sold 10-26) and an open lot (035720 bought 10-21), then `stockctl paper restate-fill` sets
//!   that sell to the price it filled at (runtime generation 30, the PAX shape); the runner's
//!   session rows are written by `day_records::write_account_day` for 10-20, 10-22 (no fees
//!   stated) and 10-26 (fees 0) — 10-21 and 10-23 have none — and the opening record says the
//!   ledger opened after the 10-19 close; execd's status file holds the broker's total of 10-27
//!   10:59 KST; the lake holds the KRX daily closes of 10-20…10-26 except 035720's 10-23. Read at
//!   10-27 11:00 KST: 10-21 is restored from the fills (cash + 035720 at its 10-21 close), 10-23
//!   is blank naming 035720's missing close, 10-26 keeps the broker's row and its 0 fees with the
//!   schedule's fees beside, the week's first endpoint (10-23) is missing so the week is blank,
//!   the restated sell's realized P&L is the true price's, each sell dated by its fill notice.
//! * **US** — a runtime holding US-ACCT-1 only, its one session row (the broker's dollar pieces
//!   added, no fees: KIS 모의 해외 states none): the fee is blank with the broker's reason.
//! * **Toss** — the published `ui.account.v1` market curve and realized windows, mapped with
//!   `flows_unknown`.

#[path = "support/world.rs"]
mod world;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::quality::Quality;
use stock_domain::sqlite::day_records::{self, AccountDay};
use stock_domain::sqlite::{LeaseClock, LeasePolicy};
use stock_host::packages::{self, Member};
use stock_host::paper_adopt::{self, AdoptRequest};
use stock_host::paper_restate;
use stock_host::service::{HostService, Time};
use stock_host::shadow_config::{PAPER_ACCOUNT_OPENINGS_FILE, PaperOpeningRecord};
use stock_host::surface_http::analysis::InstrumentReads;
use stock_host::surface_http::blank;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::{self, RuntimeConfig, pnl};
use stock_runtime::lifecycle::ServiceKind;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};
use world::{Temp, World, us};

const NS: i64 = 1_000_000_000;
const ACCOUNT: &str = "KR-PAPER-1";
const SESSION: &str = "stock-host.execution.v1";

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn instant(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("ns")
}

fn time(at: i64) -> Time {
    Time {
        monotonic_ns: at,
        unix_ns: at,
    }
}

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn weekdays(from: NaiveDate, to: NaiveDate) -> BTreeSet<NaiveDate> {
    use chrono::Datelike;
    from.iter_days()
        .take_while(|d| *d <= to)
        .filter(|d| d.weekday().number_from_monday() <= 5)
        .collect()
}

fn kr_calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (from, to) = (
        NaiveDate::from_ymd_opt(2026, 10, 12).unwrap(),
        NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
    );
    Arc::new(TradingDaySet::kr(weekdays(from, to), (from, to), "test-kr").unwrap())
}

#[allow(clippy::too_many_arguments)]
fn day_row(
    account: &str,
    market: &str,
    session: &str,
    total: i64,
    scale: u8,
    fees: Option<i64>,
    source: &str,
    as_of: &str,
) -> AccountDay {
    AccountDay {
        session: session.into(),
        account_id: account.into(),
        market: market.into(),
        currency: if market == "KR" { "KRW" } else { "USD" }.into(),
        scale,
        total_eval_raw: total,
        cash_raw: total,
        orderable_raw: Some(total),
        realized_pnl_raw: None,
        fees_raw: fees,
        tax_raw: None,
        nav_raw: None,
        source: source.into(),
        as_of_ns: instant(as_of),
    }
}

fn write_days(runtime: &Path, rows: &[AccountDay]) {
    let mut conn = Connection::open(runtime).expect("runtime.sqlite");
    let tx = conn.transaction().expect("tx");
    for row in rows {
        day_records::write_account_day(&tx, row).expect("a session row");
    }
    tx.commit().expect("commit");
}

fn write_opening(state: &Path, account: &str, market: MarketId, cash: Money, opened: &str) {
    let at = instant(opened);
    let record = PaperOpeningRecord {
        schema: "paper_account_opening.v1".into(),
        account_id: account.into(),
        market,
        execution_mode: "PAPER".into(),
        venue: "KIS_PAPER".into(),
        opening_cash: cash,
        deposit_source_tr: "VTTC8434R".into(),
        deposit_as_of_ns: at - 2 * NS,
        held_instruments: 0,
        cash_source_tr: "VTTC8908R".into(),
        cash_as_of_ns: at - NS,
        observed_at_ns: at - NS,
        opened_at_ns: at,
        config_sha256: "0".repeat(64),
    };
    let mut line = serde_json::to_string(&record).unwrap();
    line.push('\n');
    std::fs::write(state.join(PAPER_ACCOUNT_OPENINGS_FILE), line).expect("openings");
}

/// The broker's total the executor last published, as of `as_of`.
fn write_broker_total(execd: &Path, total: i64, as_of: i64, now: i64) {
    let status = stock_host::execution::kis_venue::PaperVenueStatus {
        account_id: ACCOUNT.to_string(),
        venue: "KIS_PAPER",
        state: "ENABLED",
        reason_code: None,
        order_capability: true,
        new_risk_ready: true,
        degraded: Vec::new(),
        universe_generation: None,
        manual_intervention: Vec::new(),
        broker_cash: Some(stock_host::execution::BrokerCashObservation {
            account_id: ACCOUNT.to_string(),
            market: MarketId::Kr,
            venue: "KIS_PAPER".to_string(),
            orderable_cash: Some(Money::new(total, 0).unwrap()),
            deposit: Some(Money::new(total, 0).unwrap()),
            as_of_ns: Some(as_of),
            observed_at_ns: as_of,
            valid_until_ns: now + 50 * NS,
            source_tr: "VTTC8908R".to_string(),
            quality: Quality::Healthy,
            daily_new_risk_sent: None,
            reason: None,
            balance: Some(stock_host::execution::BrokerBalanceFacts {
                source_tr: "VTTC8434R".to_string(),
                as_of_ns: as_of,
                held_instruments: Some(0),
                total_eval: Some(Money::new(total, 0).unwrap()),
                fees_today: Some(Money::new(1_234, 0).unwrap()),
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: None,
                unsettled_cash: None,
                account_totals: std::collections::BTreeMap::new(),
                holdings: Vec::new(),
                active_after: Vec::new(),
                orders_read: None,
            }),
            reads: None,
        }),
        notices_connected: Some(true),
        account_truth: Some(Quality::Healthy),
    };
    let mut file = stock_host::shadow_config::PaperStatusFile::new(execd, true);
    assert_eq!(file.step(&[status], time(now)), None);
}

/// The KRX daily row of `day`: labelled at 09:00 KST, received at 16:05 (`surface_analysis`'s).
fn kr_row(instrument: &str, day: &str, close: i64) -> BarRow {
    let at = |hour: u32, minute: u32| instant(&format!("{day}T{hour:02}:{minute:02}:00+09:00"));
    let received = at(16, 5);
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: at(9, 0),
        open: close - 500,
        high: close + 1_000,
        low: close - 1_500,
        close,
        price_scale: 0,
        volume: 1_000,
        turnover: Some(close * 1_000),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

/// The October KR `D1` month under `<root>/data/lake/canonical`: every held name's close of
/// 10-20 … 10-26, except 035720's of 10-23.
fn install_lake(root: &Path) {
    let lake = root.join("data/lake/canonical");
    std::fs::create_dir_all(&lake).unwrap();
    let mut rows = vec![
        kr_row("005930", "2026-10-20", 235_000),
        kr_row("005930", "2026-10-21", 240_500),
        kr_row("000660", "2026-10-22", 101_000),
        kr_row("000660", "2026-10-23", 110_500),
        kr_row("035720", "2026-10-21", 52_000),
        kr_row("035720", "2026-10-22", 53_000),
        kr_row("035720", "2026-10-26", 54_000),
        kr_row("035420", "2026-10-26", 210_000),
    ];
    rows.sort_by_key(BarRow::key);
    LakeWriter::new(&lake, "fixture-pnl")
        .commit(&CommitUnit {
            partition: "market=KR/tf=D1/period=2026-10".to_string(),
            rows,
            source_revisions: vec!["id-scheme:raw".to_string()],
        })
        .unwrap();
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/runtime/golden")
}

fn golden(name: &str, actual: &Value) {
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, &expected, "golden {name} differs");
}

/// `{data, files}` with the temp directory as `<state>`.
fn normalized(answer: runtime::Answer, state: &Path) -> Value {
    let (data, files) = answer.expect("an answer");
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let text = state.display().to_string();
    let raw = serde_json::to_string(&json!({"data": data, "files": files}))
        .unwrap()
        .replace(&text.replace('\\', "\\\\"), "<state>")
        .replace(&text, "<state>");
    let mut out: Value = serde_json::from_str(&raw).unwrap();
    fn slash(value: &mut Value) {
        match value {
            Value::String(t) if t.starts_with("<state>") => *t = t.replace('\\', "/"),
            Value::Object(map) => map.values_mut().for_each(slash),
            Value::Array(items) => items.iter_mut().for_each(slash),
            _ => {}
        }
    }
    slash(&mut out);
    // The status file names the writing process.
    for file in out["files"].as_array_mut().into_iter().flatten() {
        if let Some(Value::String(path)) = file.get_mut("path") {
            *path = path.replace(&std::process::id().to_string(), "<pid>");
        }
    }
    out
}

fn reasoned(name: &str, value: &Value) {
    let paths = blank::reasonless_nulls(value);
    assert!(
        paths.is_empty(),
        "{name}: null without a reason at {paths:?}"
    );
}

fn day<'v>(data: &'v Value, session: &str) -> &'v Value {
    data["days"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["session"] == session)
        .unwrap_or_else(|| panic!("no day {session}: {}", data["days"]))
}

/// The KR paper state: two adopted round trips, the second's sell restated.
fn kr_state(temp: &Temp) -> (PathBuf, PathBuf) {
    let t0 = instant("2026-10-27T08:00:00+09:00");
    let state = temp.0.join("state");
    let execd = state.join("paper-execd");
    for (dir, kind) in [(&state, ServiceKind::Runtime), (&execd, ServiceKind::Execd)] {
        let mut host = HostService::open(
            dir,
            kind,
            SESSION,
            time(t0 - 600 * NS),
            LeasePolicy::DEFAULT,
            60 * NS,
        )
        .expect("first boot opens");
        host.release_offline(time(t0 - 599 * NS)).expect("released");
    }
    packages::register(
        &state,
        &[repo("strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml")],
        &At(t0 - 500 * NS),
        "test",
    )
    .expect("HUMAN_MANUAL registers");
    packages::activate(
        &state,
        &[Member::parse("HUMAN_MANUAL@1.0.0").expect("member")],
        0,
        &At(t0 - 400 * NS),
        "test",
    )
    .expect("HUMAN_MANUAL activates");
    let shadow = temp.0.join("shadow_config.json");
    let instruments: Vec<Value> = ["005930", "000660", "035720", "035420"]
        .iter()
        .map(|id| json!({"instrument_id": id, "venue_symbol": {"market": "KR", "symbol": id}}))
        .collect();
    std::fs::write(
        &shadow,
        json!({
            "schema": "shadow_config.v1",
            "paper": [{"account_id": ACCOUNT, "venue": "KIS_PAPER", "market": "KR",
                       "money_scale": 0, "cost_effective_from": "2026-10-12"}],
            "live": [],
            "instruments": instruments
        })
        .to_string(),
    )
    .expect("shadow config");
    let order = |odno: &str, price: i64, at: &str| {
        json!({"odno": odno, "org_no": "00950", "qty": 1, "limit_price": price, "submitted_at": at,
               "fills": [{"qty": 1, "price": price, "at": at}]})
    };
    let file = temp.0.join("adopt.json");
    std::fs::write(
        &file,
        json!({
            "schema": "paper_adopt.v1",
            "account_id": ACCOUNT,
            "opening_cash": 100_000_000,
            "note": "two round trips, the second sold at ten times its price",
            "lots": [
                {"instrument_id": "005930", "stop": 230_000, "note": "closed",
                 "buy": order("0000034922", 233_500, "2026-10-20T10:00:00+09:00"),
                 "sell": order("0000034930", 240_000, "2026-10-21T10:00:00+09:00")},
                {"instrument_id": "000660", "stop": 95_000, "note": "closed",
                 "buy": order("0000034940", 100_000, "2026-10-22T10:00:00+09:00"),
                 "sell": order("0000034950", 1_100_000, "2026-10-23T10:00:00+09:00")},
                {"instrument_id": "035420", "stop": 190_000, "note": "closed the same day",
                 "buy": order("0000034970", 200_000, "2026-10-26T10:00:00+09:00"),
                 "sell": order("0000034980", 201_000, "2026-10-26T14:00:00+09:00")},
                {"instrument_id": "035720", "stop": 45_000, "note": "open",
                 "buy": order("0000034960", 50_000, "2026-10-21T11:00:00+09:00")}
            ]
        })
        .to_string(),
    )
    .expect("adopt file");
    paper_adopt::adopt(
        &AdoptRequest {
            state_dir: state.clone(),
            execd_dir: execd.clone(),
            shadow_config: shadow.clone(),
            file,
            check: false,
        },
        t0,
    )
    .expect("adopted");
    // The wrong sell set to the price it filled at.
    let fill_id: String = Connection::open(state.join("runtime.sqlite"))
        .unwrap()
        .query_row(
            "SELECT fill_id FROM execution_lot_events WHERE account_id=?1 AND instrument_id='000660' \
             AND json_extract(allocator_json, '$.side') = 'SELL'",
            [ACCOUNT],
            |r| r.get(0),
        )
        .expect("the wrong sell");
    let restate = temp.0.join("restate.json");
    std::fs::write(
        &restate,
        json!({"schema": paper_restate::RESTATE_SCHEMA, "fills": [{
            "account_id": ACCOUNT, "instrument_id": "000660", "fill_id": fill_id,
            "price": "110000", "fee": "33", "source": "test: the broker's record states 110,000"}]})
        .to_string(),
    )
    .expect("restate file");
    let report =
        paper_restate::restate_fill(&state, &restate, false, &At(t0 + 120 * NS)).expect("restated");
    assert_eq!(report.fills[0].outcome, "RESTATED");
    // The runner's session rows: 10-21 and 10-23 have none.
    let src = "VTTC8434R";
    write_days(
        &state.join("runtime.sqlite"),
        &[
            day_row(
                ACCOUNT,
                "KR",
                "2026-10-20",
                99_990_000,
                0,
                Some(1_000),
                src,
                "2026-10-20T15:41:00+09:00",
            ),
            day_row(
                ACCOUNT,
                "KR",
                "2026-10-22",
                99_995_000,
                0,
                None,
                src,
                "2026-10-22T15:41:00+09:00",
            ),
            day_row(
                ACCOUNT,
                "KR",
                "2026-10-26",
                100_010_000,
                0,
                Some(0),
                src,
                "2026-10-26T20:51:00+09:00",
            ),
        ],
    );
    write_opening(
        &state,
        ACCOUNT,
        MarketId::Kr,
        Money::new(100_000_000, 0).unwrap(),
        "2026-10-19T16:24:00+09:00",
    );
    install_lake(&temp.0);
    let now = instant("2026-10-27T11:00:00+09:00");
    write_broker_total(
        &execd,
        100_050_000,
        instant("2026-10-27T10:59:00+09:00"),
        now,
    );
    (state, shadow)
}

#[test]
fn golden_paper_kr_series_with_a_gap_a_restated_sell_and_a_provisional_today() {
    let temp = Temp::new();
    let (state, shadow) = kr_state(&temp);
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let now_us = instant("2026-10-27T11:00:00+09:00") / 1_000;
    let reads = InstrumentReads::new(&temp.0);
    let answer = pnl::paper(
        &config,
        &NameIndex::default(),
        Some(&reads),
        Some("KR"),
        Ok(kr_calendar()),
        now_us,
    );
    let out = normalized(answer, &temp.0);
    reasoned("runtime_pnl_kr", &out);
    let data = &out["data"];
    assert_eq!(data["basis"], "BROKER_ACCOUNT_DAY");
    assert_eq!(data["account_id"], ACCOUNT);
    assert_eq!(data["baseline"]["amount"], "100000000");
    assert_eq!(
        data["baseline"]["session"], "2026-10-19",
        "opened after the 10-19 close"
    );
    // 10-19 is the baseline session, before the first row.
    assert_eq!(
        day(data, "2026-10-19")["close_total_blank_reason"]["reason_code"],
        "DESK_PNL_BEFORE_RECORDING{session=2026-10-19}"
    );
    // 10-21 has no broker row: restored from the fills — the opening cash less 005930's buy and
    // 035720's, plus 005930's sell, less each fill's fee at the contest schedule, plus 035720's
    // share at its 10-21 close.
    let fee = |sell: bool, notional: i64| {
        let exact =
            notional as f64 * 0.000_140_527 + if sell { notional as f64 * 0.002 } else { 0.0 };
        exact.ceil() as i64
    };
    let restored = day(data, "2026-10-21");
    assert_eq!(restored["close_basis"], pnl::RESTORED_FROM_BROKER_FILLS);
    assert_eq!(
        restored["close_basis_text"],
        "증권사 체결 내역과 그날 종가로 복원"
    );
    let cash_10_21 = 100_000_000 - 233_500 - fee(false, 233_500) + 240_000
        - fee(true, 240_000)
        - 50_000
        - fee(false, 50_000);
    assert_eq!(restored["restored"]["cash"], cash_10_21.to_string());
    assert_eq!(restored["restored"]["holdings_value"], "52000");
    assert_eq!(restored["close_total"], (cash_10_21 + 52_000).to_string());
    assert_eq!(restored["restored"]["fill_count"], 2);
    assert_eq!(restored["restored"]["fills_through"], 3);
    assert_eq!(restored["restored"]["prices"][0]["instrument_id"], "035720");
    assert_eq!(restored["restored"]["prices"][0]["bar_day"], "2026-10-21");
    assert_eq!(
        restored["restored"]["prices"][0]["source_id"],
        "krx_openapi"
    );
    assert_eq!(restored["fees_basis"], pnl::PAPER_COST_SCHEDULE);
    assert_eq!(
        restored["fees"],
        (fee(true, 240_000) + fee(false, 50_000)).to_string()
    );
    assert_eq!(restored["change_from"], "CLOSE");
    assert_eq!(restored["change_from_session"], "2026-10-20");
    // 10-23 has no broker row and 035720 has no 10-23 close: blank, naming it.
    let gap = day(data, "2026-10-23");
    assert!(gap["close_total"].is_null());
    assert!(gap["close_basis"].is_null());
    assert_eq!(
        gap["blank_reason"]["reason_code"],
        "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-23,instrument=035720}"
    );
    // The restored cash reads the restated sell at 110,000 (its fee at the schedule).
    let cash_10_23 = cash_10_21 - 100_000 - fee(false, 100_000) + 110_000 - fee(true, 110_000);
    assert_eq!(gap["restored"]["cash"], cash_10_23.to_string());
    // The runner's fee of that sell is the one its ledger holds after the restatement (the
    // restate file's 33, its `LOT_FEE` row), not the 2,355 booked on the wrong price (owner
    // 2026-10-28: the desk showed US-PAPER-1 PAX's $72,593 after the ledger held $7.3155).
    assert_eq!(gap["fees_runner_accrued"], "33");
    // The held name is listed with its shares and its missing close (the desk draws it).
    let held = &gap["restored"]["prices"][0];
    assert_eq!(held["instrument_id"], "035720");
    assert_eq!(held["qty"], "1");
    assert!(held["close"].is_null());
    assert_eq!(
        held["close_blank_reason"]["reason_code"],
        "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-23,instrument=035720}"
    );
    // The first recorded session compares with the baseline; the session after a gap has none.
    assert_eq!(day(data, "2026-10-20")["change"], "-10000");
    assert_eq!(day(data, "2026-10-20")["change_from"], "BASELINE");
    assert_eq!(
        day(data, "2026-10-20")["close_basis"],
        pnl::BROKER_ACCOUNT_DAY
    );
    assert_eq!(
        day(data, "2026-10-26")["change_blank_reason"]["reason_code"],
        "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-23,instrument=035720}"
    );
    // KR 10-22 states no fees; 10-26's row is shown as stored (fees 0, its 20:51 read) with the
    // schedule's fees of its fills beside.
    assert_eq!(
        day(data, "2026-10-22")["fees_blank_reason"]["reason_code"],
        "DESK_PNL_BROKER_FEES_NOT_STATED{session=2026-10-22}"
    );
    assert_eq!(
        day(data, "2026-10-22")["fees_restored"],
        fee(false, 100_000).to_string()
    );
    let broker = day(data, "2026-10-26");
    assert_eq!(broker["close_basis"], pnl::BROKER_ACCOUNT_DAY);
    assert_eq!(broker["close_total"], "100010000");
    assert_eq!(broker["fees"], "0");
    assert_eq!(
        broker["fees_restored"],
        (fee(false, 200_000) + fee(true, 201_000)).to_string()
    );
    assert_eq!(broker["fees_restored_basis"], pnl::PAPER_COST_SCHEDULE);
    assert_eq!(
        broker["fees_restored_schedule"],
        "KR-KIS-PAPER-CONTEST-2026"
    );
    assert_eq!(broker["close_read_at"], "2026-10-26T11:51:00.000000Z");
    assert_eq!(
        broker["restored"]["total"],
        (cash_10_23 - 200_000 - fee(false, 200_000) + 201_000 - fee(true, 201_000) + 54_000)
            .to_string()
    );
    // Each sell dated by its fill notice; the restated one at the true price.
    let sells = data["realized"]["sells"].as_array().unwrap();
    assert_eq!(sells.len(), 3);
    assert!(sells.iter().all(|s| s["date_source"] == "BROKER_FILL"));
    let restated = sells
        .iter()
        .find(|s| s["instrument_id"] == "000660")
        .unwrap();
    assert_eq!(restated["session"], "2026-10-23");
    let gain: i64 = restated["realized"].as_str().unwrap().parse().unwrap();
    assert!(
        (0..10_000).contains(&gain),
        "the 110,000 sell's gain net of fees, not the 1,100,000 one's: {gain}"
    );
    assert_eq!(day(data, "2026-10-23")["realized"], restated["realized"]);
    // Σ realized since the opening = the ledger's realized P&L (no unattributed restatement).
    let ledger: i64 = Connection::open(state.join("runtime.sqlite"))
        .unwrap()
        .query_row(
            "SELECT realized_pnl_raw FROM execution_accounts WHERE account_id=?1",
            [ACCOUNT],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        data["periods"]["since_opening"]["realized"],
        ledger.to_string()
    );
    // The trade statistics: each round trip one sale of an adopted lot — a person's lot, so its
    // setup is that code, counted; every period's tally is that period's realized.
    let stats = &data["trade_stats"];
    assert_eq!(stats["unit"], "LOT_SELL_ORDER_SESSION");
    let all = &stats["periods"]["since_opening"];
    assert_eq!(all["sales"], 3);
    assert_eq!(all["by_strategy"][0]["strategy"], "HUMAN_MANUAL");
    assert_eq!(all["by_strategy"][0]["sales"], 3);
    assert_eq!(
        all["by_setup"][0]["reason_code"],
        "DESK_PNL_SETUP_HUMAN_LOT"
    );
    assert_eq!(all["by_setup"][0]["sales"], 3);
    for period in ["today", "week", "month", "year", "since_opening"] {
        assert_eq!(
            stats["periods"][period]["realized"], data["periods"][period]["realized"],
            "{period}"
        );
    }
    let trades = stats["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 3);
    let restated_trade = trades
        .iter()
        .find(|t| t["instrument_id"] == "000660")
        .unwrap();
    assert_eq!(restated_trade["realized"], restated["realized"]);
    assert_eq!(restated_trade["session"], "2026-10-23");
    assert_eq!(
        restated_trade["setup_blank_reason"]["reason_code"],
        "DESK_PNL_SETUP_HUMAN_LOT"
    );
    // 정민님 2026-11-03 ("평단 근처면 본절"): 035420's +540 on 200,029 (+0.27 %) lies within KR's
    // ±0.5 % band — 본절 (EVEN), not a win — while +2.55 % and +9.95 % are wins.
    let result =
        |id: &str| trades.iter().find(|t| t["instrument_id"] == id).unwrap()["result"].clone();
    assert_eq!(
        [result("035420"), result("005930"), result("000660")],
        [json!("EVEN"), json!("WIN"), json!("WIN")]
    );
    assert_eq!(
        (&all["wins"], &all["losses"], &all["even"]),
        (&json!(2), &json!(0), &json!(1))
    );
    // The drawdown reads the day closes; 10-23 has none and is counted, not filled in.
    let drawdown = &all["drawdown"];
    assert_eq!(drawdown["start"], "BASELINE");
    assert!(drawdown["sessions_unvalued"].as_u64().unwrap() >= 1);
    assert_eq!(drawdown["provisional"], true);
    // Today is the broker's total now, provisional; the week's first endpoint (10-23) is missing.
    assert_eq!(data["today"]["provisional"], true);
    assert_eq!(data["today"]["total"], "100050000");
    assert_eq!(data["today"]["change"], "40000");
    let week = &data["periods"]["week"];
    assert!(week["change"].is_null());
    assert_eq!(week["from_session"], "2026-10-23");
    assert_eq!(
        week["change_blank_reason"]["reason_code"],
        "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-23,instrument=035720}"
    );
    assert_eq!(data["periods"]["month"]["from"], "BASELINE");
    assert_eq!(data["periods"]["month"]["change"], "50000");
    let curve_day = data["curve"]["day"].as_array().unwrap();
    assert_eq!(curve_day.last().unwrap()["provisional"], true);
    assert_eq!(
        curve_day.last().unwrap()["close_basis"],
        pnl::BROKER_BALANCE_NOW
    );
    assert_eq!(data["months"][0]["sessions_restored"], 1);
    // Nothing stored moved: the runner's session rows are the three written.
    let rows: i64 = Connection::open(state.join("runtime.sqlite"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM account_day", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 3);
    golden("runtime_pnl_kr", &out);
}

/// The broker book of [`write_broker_total`] holding 035720 (1 share bought at 50,000, the
/// broker's 현재가 52,000), read at `as_of`.
fn write_broker_book_holding(execd: &Path, total: i64, as_of: i64, now: i64) {
    let row = stock_host::execution::BrokerHoldingFacts {
        symbol: "035720".into(),
        instrument_id: Some("035720".into()),
        qty: Some(1),
        orderable_qty: Some(1),
        avg_price: Some("50000".into()),
        price: Some("52000".into()),
        purchase_amount: Some("50000".into()),
        eval_amount: Some("52000".into()),
        pnl: Some("2000".into()),
        pnl_rate_pct: Some("4.00".into()),
    };
    write_broker_total(execd, total, as_of, now);
    // The same answer with its holding row (the writer above states none held).
    let path = execd.join(stock_host::shadow_config::PAPER_STATUS_FILE);
    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let balance = &mut file["venues"][0]["broker_cash"]["balance"];
    balance["held_instruments"] = json!(1);
    balance["holdings"] = json!([row]);
    std::fs::write(&path, serde_json::to_string(&file).unwrap()).unwrap();
}

/// 정민님 2026-10-28 ("왤케 장부 맞는게없냐 도대체 한곳에서 불러서 계산하는게 아니야??"): on one fixture
/// every screen's figure is the account's one `pnl` block — the setup strip (`ui.runtime_auto.v1`),
/// the account answer (`ui.runtime_account.v1`, whose fill rows' realized P&L sum to its today), the
/// portfolio (`ui.runtime_portfolio.v1`, whose holding rows sum to its unrealized) and the P&L page
/// (`ui.runtime_pnl.v1` today and since the opening) agree to the won. Read 10-26 15:00 KST: 035420
/// was bought at 10:00 and sold at 14:00 (realized 540 after fees), 005930 and 000660 sold before
/// (since the opening 5,953 + 9,952 + 540 = 16,445), 035720 held (52,000 − 50,000 = 2,000).
#[test]
fn every_screen_reads_one_pnl_block_and_the_figures_agree_to_the_won() {
    let temp = Temp::new();
    let (state, shadow) = kr_state(&temp);
    let now = instant("2026-10-26T15:00:00+09:00");
    write_broker_book_holding(&state.join("paper-execd"), 100_010_000, now - 10 * NS, now);
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let now_us = now / 1_000;
    let read = runtime::RuntimeRead::poll(&config, now_us);
    let names = NameIndex::default();
    let account = runtime::account(&read, "KR", &names).data;
    let auto = runtime::auto(&read, "KR", &names).data;
    let (portfolio, _) = runtime::portfolio::portfolio(&config, &names, Some("KR"), now_us)
        .expect("portfolio answers");
    let (page, _) = pnl::paper(&config, &names, None, Some("KR"), Ok(kr_calendar()), now_us)
        .expect("pnl answers");
    let block = &account["pnl"];
    reasoned("account pnl", block);
    reasoned("auto pnl", &auto["pnl"]);
    reasoned("portfolio pnl", &portfolio["pnl"]);

    // Realized today: the strip, the block, the P&L page, the fill rows.
    let today = &block["realized_today"];
    assert_eq!(today["amount"], "540", "{today}");
    assert_eq!(today["session"], "2026-10-26");
    assert_eq!(today["sells"], 1);
    assert_eq!(today["label"], "오늘 실현");
    assert_eq!(auto["pnl"]["realized_today"]["amount"], today["amount"]);
    assert_eq!(
        portfolio["pnl"]["realized_today"]["amount"],
        today["amount"]
    );
    assert_eq!(page["periods"]["today"]["realized"], today["amount"]);
    let fills_today: i64 = account["fills"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["side"] == "SELL")
        .filter(|f| {
            f["occurred_at"]
                .as_str()
                .is_some_and(|at| at.starts_with("2026-10-26"))
        })
        .map(|f| f["realized"].as_str().unwrap().parse::<i64>().unwrap())
        .sum();
    assert_eq!(fills_today.to_string(), today["amount"]);

    // No whole-ledger replay (정민님 "장부 전체 훑을 일인가?"): the realized figures read the stored
    // account row and today's fills, replaying only the instrument a sell touched today — not
    // 005930, 000660 (sold earlier) or 035720 (held).
    assert_eq!(
        block["basis"]["ledger_replayed"],
        json!(["035420"]),
        "{}",
        block["basis"]
    );
    assert_eq!(auto["pnl"]["basis"]["ledger_replayed"], json!(["035420"]));
    assert_eq!(
        block["realized_since_opening"]["source"],
        "LOT_LEDGER_ACCOUNT_ROW"
    );

    // Realized since the opening: the block, the strip, the P&L page.
    let since = &block["realized_since_opening"];
    assert_eq!(since["amount"], "16445", "{since}");
    assert_eq!(
        auto["pnl"]["realized_since_opening"]["amount"],
        since["amount"]
    );
    assert_eq!(
        page["periods"]["since_opening"]["realized"],
        since["amount"]
    );

    // The opening is the broker's recorded one (the P&L page's baseline).
    let opening = &block["since_opening"];
    assert_eq!(opening["base"], "100000000");
    assert_eq!(opening["base"], page["baseline"]["amount"]);
    assert_eq!(opening["base_source"], "PAPER_OPENING_RECORD");
    assert_eq!(block["total_eval"]["amount"], "100010000");
    assert_eq!(block["total_eval"]["source"], "BROKER_TOTAL_EVAL");
    assert_eq!(opening["amount"], "10000");
    assert_eq!(opening["pct"], "0.01");

    // Unrealized: Σ qty × mark − 매입금액 of the broker's rows; the rows sum to it, and the
    // portfolio's lot rows carry the same row (the table's column sums to the top cell).
    let unrealized = &block["unrealized"];
    assert_eq!(unrealized["amount"], "2000", "{unrealized}");
    assert_eq!(unrealized["pct"], "4.00");
    let rows: i64 = block["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["unrealized"].as_str().unwrap().parse::<i64>().unwrap())
        .sum();
    assert_eq!(rows.to_string(), unrealized["amount"]);
    let column: i64 = portfolio["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h["pnl_row"]["unrealized"].as_str())
        .map(|t| t.parse::<i64>().unwrap())
        .sum();
    assert_eq!(column.to_string(), unrealized["amount"]);
    assert_eq!(
        portfolio["pnl"]["unrealized"]["amount"],
        unrealized["amount"]
    );
    assert_eq!(auto["pnl"]["unrealized"]["amount"], unrealized["amount"]);

    // After fees: the entry fee still on the open lot is the ledger's (035720's 50,000 buy); this
    // fixture's deployment file is not a full deployment, so the account has no fee schedule for
    // the hypothetical close fee — the after-fees figure and the identity's gap are blank with
    // that reason, never 0.
    let after = &block["unrealized_after_fees"];
    assert!(
        after["entry_fees"]
            .as_str()
            .is_some_and(|fee| fee.parse::<i64>().unwrap() > 0),
        "{after}"
    );
    assert!(after["amount"].is_null(), "{after}");
    let why = after["blank_reason"]["text"].as_str().unwrap_or_default();
    assert!(why.contains("수수료 표"), "{after}");
    let basis = &block["basis"];
    assert!(basis["gap"].is_null(), "{basis}");
    assert!(basis["gap_blank_reason"]["text"].is_string(), "{basis}");
    // The headline total P&L = realized since the opening + unrealized after fees — blank with the
    // after-fees reason here (no fee schedule), never the NAV change (that is `basis.nav_change`).
    let total = &block["total_pnl"];
    assert_eq!(total["label"], "총손익");
    assert!(total["amount"].is_null(), "{total}");
    assert!(
        total["blank_reason"]["text"]
            .as_str()
            .is_some_and(|t| t.contains("수수료 표")),
        "{total}"
    );
    assert_eq!(basis["nav_change"], "10000");
    assert_eq!(auto["pnl"]["total_pnl"], block["total_pnl"]);
    // The broker's own fees of the day, the ledger's beside them.
    assert_eq!(block["fees_today"]["amount"], "1234");
    assert_eq!(
        block["fees_today"]["ledger_amount"],
        day(&page, "2026-10-26")["fees_runner_accrued"]
    );
}

/// Without the opening record the figures since the opening are blank with the P&L page's own
/// code — never 0 — while today's realized still reads.
#[test]
fn without_the_opening_record_since_the_opening_is_blank_with_its_code() {
    let temp = Temp::new();
    let (state, shadow) = kr_state(&temp);
    std::fs::remove_file(state.join(PAPER_ACCOUNT_OPENINGS_FILE)).unwrap();
    let now = instant("2026-10-26T15:00:00+09:00");
    write_broker_book_holding(&state.join("paper-execd"), 100_010_000, now - 10 * NS, now);
    let config = RuntimeConfig {
        state_dirs: vec![state],
        shadow_configs: vec![shadow],
    };
    let read = runtime::RuntimeRead::poll(&config, now / 1_000);
    let block = &runtime::account(&read, "KR", &NameIndex::default()).data["pnl"];
    reasoned("account pnl", block);
    for key in ["since_opening", "realized_since_opening"] {
        assert!(block[key]["amount"].is_null(), "{key}: {}", block[key]);
        assert_eq!(
            block[key]["blank_reason"]["reason_code"], "DESK_PNL_NO_BASELINE",
            "{key}: {}",
            block[key]
        );
    }
    assert_eq!(block["realized_today"]["amount"], "540");
    assert!(block["basis"]["gap"].is_null());
}

#[test]
fn golden_us_fees_are_blank_with_the_brokers_reason() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_000_000_000, 4).unwrap(), now)
        .unwrap();
    let state = world.dir.0.clone();
    let basis =
        "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수";
    write_days(
        &state.join("runtime.sqlite"),
        &[day_row(
            "US-ACCT-1",
            "US",
            "2026-10-26",
            986_577_300,
            4,
            None,
            basis,
            "2026-10-26T20:05:00Z",
        )],
    );
    write_opening(
        &state,
        "US-ACCT-1",
        MarketId::Us,
        Money::new(1_000_000_000, 4).unwrap(),
        "2026-10-21T17:39:00Z",
    );
    let shadow = state.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({"schema": "shadow_config.v1", "instruments": []}).to_string(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let calendar: Arc<dyn MarketCalendar + Send + Sync> =
        Arc::new(UsRuleCalendar::new(BTreeSet::new(), "test-us"));
    // 10-27 08:00 ET: before the open of the 10-27 session — today is it, with no broker total
    // (no executor status file), so it is provisional and blank.
    let now_us = instant("2026-10-27T12:00:00Z") / 1_000;
    let out = normalized(
        pnl::paper(
            &config,
            &NameIndex::default(),
            None,
            Some("US"),
            Ok(calendar),
            now_us,
        ),
        &state,
    );
    reasoned("runtime_pnl_us", &out);
    let data = &out["data"];
    assert_eq!(data["currency"], "USD");
    assert_eq!(
        data["baseline"]["session"], "2026-10-20",
        "opened in the 10-21 session"
    );
    let row = day(data, "2026-10-26");
    assert_eq!(row["close_total"], "98657.7300");
    assert_eq!(row["close_source"], basis);
    assert!(row["fees"].is_null());
    assert_eq!(
        row["fees_blank_reason"]["reason_code"],
        "DESK_PNL_BROKER_FEES_NOT_STATED{session=2026-10-26}"
    );
    // No fill: nothing realized, a fact, not a blank.
    assert_eq!(row["realized"], "0");
    // No fill and nothing held: a session without a row restores to the deposit, no close read.
    let restored = day(data, "2026-10-21");
    assert_eq!(restored["close_total"], "100000.0000");
    assert_eq!(restored["close_basis"], pnl::RESTORED_FROM_BROKER_FILLS);
    assert_eq!(restored["restored"]["fills_through"], 0);
    assert_eq!(restored["change"], "0.0000");
    assert_eq!(row["change_from_session"], "2026-10-23");
    assert_eq!(data["today"]["session"], "2026-10-27");
    assert_eq!(data["today"]["provisional"], true);
    assert_eq!(
        data["today"]["total_blank_reason"]["reason_code"],
        "DESK_PNL_NO_BROKER_TOTAL{session=2026-10-27}"
    );
    golden("runtime_pnl_us", &out);
    drop(world);
}

/// A KIS 모의 US broker book execd last published for `account`, as of `as_of`: no dollar total;
/// one holding row of 평가금액 87,329.56, 주문가능현금 10,962.63, no buy working (the 2026-10-28
/// 07:36 KST figures once IBM's expired buy is out).
/// `hold` = the working buys' hold execd states (raw, scale 4) — execd's flow estimate (O-26 #3).
fn write_us_broker_book(dir: &Path, account: &str, as_of: i64, now: i64, hold: i64) {
    let usd = |raw: i64| Money::new(raw, 4).unwrap();
    let status = stock_host::execution::kis_venue::PaperVenueStatus {
        account_id: account.to_string(),
        venue: "KIS_PAPER",
        state: "ENABLED",
        reason_code: None,
        order_capability: true,
        new_risk_ready: true,
        degraded: Vec::new(),
        universe_generation: None,
        manual_intervention: Vec::new(),
        broker_cash: Some(stock_host::execution::BrokerCashObservation {
            account_id: account.to_string(),
            market: MarketId::Us,
            venue: "KIS_PAPER".to_string(),
            orderable_cash: Some(usd(109_626_300)),
            deposit: Some(usd(0)),
            as_of_ns: Some(as_of),
            observed_at_ns: as_of,
            valid_until_ns: now + 50 * NS,
            source_tr: "VTTS3007R".to_string(),
            quality: Quality::Healthy,
            daily_new_risk_sent: None,
            reason: None,
            balance: Some(stock_host::execution::BrokerBalanceFacts {
                source_tr: "VTTS3012R".to_string(),
                as_of_ns: as_of,
                held_instruments: Some(1),
                total_eval: None,
                fees_today: None,
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: Some(usd(hold)),
                unsettled_cash: Some(usd(0)),
                account_totals: std::collections::BTreeMap::new(),
                holdings: vec![stock_host::execution::BrokerHoldingFacts {
                    symbol: "LIN".to_string(),
                    instrument_id: Some("US:LIN".to_string()),
                    qty: Some(10),
                    orderable_qty: Some(10),
                    avg_price: Some("8800.0000".to_string()),
                    price: Some("8732.9560".to_string()),
                    purchase_amount: Some("88000.0000".to_string()),
                    eval_amount: Some("87329.5600".to_string()),
                    pnl: Some("-670.4400".to_string()),
                    pnl_rate_pct: Some("-0.76".to_string()),
                }],
                active_after: Vec::new(),
                orders_read: None,
            }),
            reads: None,
        }),
        notices_connected: Some(true),
        account_truth: Some(Quality::Healthy),
    };
    let mut file = stock_host::shadow_config::PaperStatusFile::new(dir, true);
    assert_eq!(file.step(&[status], time(now)), None);
}

/// 2026-10-28 (정민님 07:39 KST, 총손익 +$728.09): a US session that has closed but whose close
/// row the runner has not taken yet — it waits for KIS's KST-morning batch, 07:45 KST at the
/// earliest — stays today's provisional value with its cause beside it (`provisional_reason`
/// on the day and `today`, `to_provisional_reason` on a period ending there): before 07:45 KST
/// the batch may not have handed back the expired and cancelled buys' cash, from it the row
/// waits for the cash to stand still. Once the row is in, the close is the broker's row and no
/// cause is left.
#[test]
fn a_closed_us_session_without_its_row_is_provisional_with_the_settle_cause() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_000_000_000, 4).unwrap(), now)
        .unwrap();
    let state = world.dir.0.clone();
    write_opening(
        &state,
        "US-ACCT-1",
        MarketId::Us,
        Money::new(1_000_000_000, 4).unwrap(),
        "2026-10-21T17:39:00Z",
    );
    let shadow = state.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({"schema": "shadow_config.v1", "instruments": []}).to_string(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let answer_held = |now: &str, hold: i64| {
        let calendar: Arc<dyn MarketCalendar + Send + Sync> =
            Arc::new(UsRuleCalendar::new(BTreeSet::new(), "test-us"));
        let now_ns = instant(now);
        write_us_broker_book(&state, "US-ACCT-1", now_ns - 60 * NS, now_ns, hold);
        let out = normalized(
            pnl::paper(
                &config,
                &NameIndex::default(),
                None,
                Some("US"),
                Ok(calendar),
                now_ns / 1_000,
            ),
            &state,
        );
        reasoned("runtime_pnl_us_unsettled", &out);
        out["data"].clone()
    };
    let answer = |now: &str| answer_held(now, 0);
    let code = "DESK_PNL_US_SETTLE_PENDING{session=2026-10-26}";
    // 07:36 KST 10-27 (18:36 EDT 10-26): the 10-26 session closed at 05:00 KST, no row yet.
    let data = answer("2026-10-26T22:36:00Z");
    assert_eq!(data["today"]["session"], "2026-10-26");
    assert_eq!(data["today"]["provisional"], true);
    assert_eq!(data["today"]["total"], "98292.1900");
    assert_eq!(data["today"]["provisional_reason"]["reason_code"], code);
    let text = data["today"]["provisional_reason"]["text"]
        .as_str()
        .expect("words");
    assert!(text.contains("증권사 정산 전"), "{text}");
    let row = day(&data, "2026-10-26");
    assert_eq!(row["provisional"], true);
    assert_eq!(row["close_basis"], pnl::BROKER_BALANCE_NOW);
    assert_eq!(row["provisional_reason"]["reason_code"], code);
    assert_eq!(
        data["periods"]["since_opening"]["to_provisional_reason"]["reason_code"],
        code
    );
    // 07:50 KST: past the floor, the runner still waiting for the cash to stand still.
    let data = answer("2026-10-26T22:50:00Z");
    let text = data["today"]["provisional_reason"]["text"]
        .as_str()
        .expect("words");
    assert!(text.contains("마감 기록 전"), "{text}");
    // The runner's row is in: the close is the broker's row, no cause left.
    write_days(
        &state.join("runtime.sqlite"),
        &[day_row(
            "US-ACCT-1",
            "US",
            "2026-10-26",
            982_921_900,
            4,
            None,
            "US 합산",
            "2026-10-26T22:51:00Z",
        )],
    );
    let data = answer("2026-10-26T22:55:00Z");
    let row = day(&data, "2026-10-26");
    assert_eq!(row["close_basis"], pnl::BROKER_ACCOUNT_DAY);
    assert_eq!(row["close_total"], "98292.1900");
    assert!(row.get("provisional_reason").is_none(), "{row}");
    assert!(data["today"].get("provisional_reason").is_none());
    // O-26 #3: 11:00 EDT 10-27, mid-session with a working buy — the live total carries execd's
    // estimated hold, said beside today's point (no close window applies).
    let data = answer_held("2026-10-27T15:00:00Z", 48_818_600);
    assert_eq!(data["today"]["session"], "2026-10-27");
    assert_eq!(data["today"]["provisional"], true);
    assert_eq!(
        data["today"]["provisional_reason"]["reason_code"],
        "DESK_PNL_US_ESTIMATED_FLOWS{session=2026-10-27}"
    );
    let text = data["today"]["provisional_reason"]["text"]
        .as_str()
        .expect("words");
    assert!(text.contains("걸린 매수가 묶은 현금 4881.8600"), "{text}");
    // No working buy: the broker's figures alone, no cause.
    let data = answer_held("2026-10-27T15:00:00Z", 0);
    assert!(
        data["today"].get("provisional_reason").is_none(),
        "{}",
        data["today"]
    );
    drop(world);
}

/// Generation 31 (정민님 2026-10-28, the US 10-27 close read before KIS's batch): a recorded close
/// with a correction is the correction's total — the day's change from the session before and
/// the next session's change from it both follow it — marked `close_restated`, the recorded row
/// kept under `original` and the correction's cause under `restatement`; the basis stays the
/// broker's record. A close without a correction is as recorded.
#[test]
fn a_corrected_close_is_the_correction_and_both_changes_follow_it() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_000_000_000, 4).unwrap(), now)
        .unwrap();
    let state = world.dir.0.clone();
    let basis = "US 합산";
    let runtime_db = state.join("runtime.sqlite");
    write_days(
        &runtime_db,
        &[
            day_row(
                "US-ACCT-1",
                "US",
                "2026-10-26",
                990_000_000,
                4,
                None,
                basis,
                "2026-10-26T20:05:00Z",
            ),
            day_row(
                "US-ACCT-1",
                "US",
                "2026-10-27",
                976_551_890,
                4,
                None,
                basis,
                "2026-10-27T20:00:15Z",
            ),
            day_row(
                "US-ACCT-1",
                "US",
                "2026-10-28",
                985_000_000,
                4,
                None,
                basis,
                "2026-10-28T20:00:15Z",
            ),
        ],
    );
    {
        let mut conn = Connection::open(&runtime_db).expect("runtime.sqlite");
        let tx = conn.transaction().expect("tx");
        day_records::restate_account_day(
            &tx,
            &day_records::AccountDayCorrection {
                session: "2026-10-27".into(),
                account_id: "US-ACCT-1".into(),
                market: "US".into(),
                scale: 4,
                total_eval_raw: 982_812_890,
                cash_raw: 109_626_300,
                orderable_raw: Some(109_626_300),
                approval: "정민님 2026-10-28 08:1x KST 승인".into(),
                cause: "증권사 정산 전 마감 기록".into(),
                applied_at_ns: instant("2026-10-28T06:40:00Z"),
            },
        )
        .expect("a correction");
        tx.commit().expect("commit");
    }
    write_opening(
        &state,
        "US-ACCT-1",
        MarketId::Us,
        Money::new(1_000_000_000, 4).unwrap(),
        "2026-10-21T17:39:00Z",
    );
    let shadow = state.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({"schema": "shadow_config.v1", "instruments": []}).to_string(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let calendar: Arc<dyn MarketCalendar + Send + Sync> =
        Arc::new(UsRuleCalendar::new(BTreeSet::new(), "test-us"));
    // 10-29 10:00 EDT: the 10-28 session is recorded; today is 10-29.
    let out = normalized(
        pnl::paper(
            &config,
            &NameIndex::default(),
            None,
            Some("US"),
            Ok(calendar),
            instant("2026-10-29T14:00:00Z") / 1_000,
        ),
        &state,
    );
    reasoned("runtime_pnl_us_restated", &out);
    let data = &out["data"];
    let fixed = day(data, "2026-10-27");
    assert_eq!(fixed["close_total"], "98281.2890");
    assert_eq!(fixed["close_basis"], pnl::BROKER_ACCOUNT_DAY);
    assert_eq!(fixed["close_restated"], true);
    assert_eq!(fixed["original"]["close_total"], "97655.1890");
    // `day_row` records the total as its cash.
    assert_eq!(fixed["original"]["cash"], "97655.1890");
    assert_eq!(fixed["restatement"]["cause"], "증권사 정산 전 마감 기록");
    assert_eq!(fixed["restatement"]["no"], 1);
    // 10-27 from 10-26: 98,281.2890 − 99,000.0000; 10-28 from 10-27: 98,500.0000 − 98,281.2890.
    assert_eq!(fixed["change"], "-718.7110");
    let next = day(data, "2026-10-28");
    assert_eq!(next["change"], "218.7110");
    assert_eq!(next["change_from_session"], "2026-10-27");
    assert!(next.get("close_restated").is_none(), "{next}");
    drop(world);
}

/// 정민님 2026-11-04 (수익 탭 · 모의투자 · 미장 · 이번 달 "+6.33 % · 10-30 → 지금"): November's
/// change runs from the last close before the month — Friday 10-30 for the US account (10-31 and
/// 11-01 are no sessions) — and once that close has a correction, from the correction
/// (98,173.55, the recorded 91,211.65 kept under `original`); the curve's 10-30 point is the
/// correction too, and the month block of October ends on it.
#[test]
fn the_month_runs_from_the_last_close_before_it_and_takes_its_correction() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_000_000_000, 4).unwrap(), now)
        .unwrap();
    let state = world.dir.0.clone();
    let basis = "US 합산";
    let runtime_db = state.join("runtime.sqlite");
    write_days(
        &runtime_db,
        &[
            day_row(
                "US-ACCT-1",
                "US",
                "2026-10-29",
                985_206_700,
                4,
                None,
                basis,
                "2026-10-29T22:48:38Z",
            ),
            day_row(
                "US-ACCT-1",
                "US",
                "2026-10-30",
                912_116_500,
                4,
                None,
                basis,
                "2026-10-30T22:50:15Z",
            ),
            day_row(
                "US-ACCT-1",
                "US",
                "2026-11-02",
                973_964_800,
                4,
                None,
                basis,
                "2026-11-02T22:50:12Z",
            ),
            day_row(
                "US-ACCT-1",
                "US",
                "2026-11-03",
                972_000_000,
                4,
                None,
                basis,
                "2026-11-03T22:50:00Z",
            ),
        ],
    );
    write_opening(
        &state,
        "US-ACCT-1",
        MarketId::Us,
        Money::new(1_000_000_000, 4).unwrap(),
        "2026-10-21T17:39:00Z",
    );
    let shadow = state.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({"schema": "shadow_config.v1", "instruments": []}).to_string(),
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![state.clone()],
        shadow_configs: vec![shadow],
    };
    let read = || {
        let calendar: Arc<dyn MarketCalendar + Send + Sync> =
            Arc::new(UsRuleCalendar::new(BTreeSet::new(), "test-us"));
        // 11-04 09:00 EST: the 11-03 session is recorded; today is 11-04.
        normalized(
            pnl::paper(
                &config,
                &NameIndex::default(),
                None,
                Some("US"),
                Ok(calendar),
                instant("2026-11-04T14:00:00Z") / 1_000,
            ),
            &state,
        )
    };
    // As recorded: November from 10-30's 91,211.65.
    let out = read();
    let month = &out["data"]["periods"]["month"];
    assert_eq!(month["start"], "2026-11-01");
    assert_eq!(month["from"], "CLOSE");
    assert_eq!(month["from_session"], "2026-10-30");
    assert_eq!(month["from_total"], "91211.6500");

    {
        let mut conn = Connection::open(&runtime_db).expect("runtime.sqlite");
        let tx = conn.transaction().expect("tx");
        day_records::restate_account_day(
            &tx,
            &day_records::AccountDayCorrection {
                session: "2026-10-30".into(),
                account_id: "US-ACCT-1".into(),
                market: "US".into(),
                scale: 4,
                total_eval_raw: 981_735_500,
                cash_raw: 369_800_900,
                orderable_raw: Some(369_800_900),
                approval: "정민님 2026-11-04 04:5x KST 승인 (US 10-30 마감 정정 기록 추가)".into(),
                cause: "증권사 정산 전 마감 기록 — 금요일 매도 대금 미정산(토요일 조회)".into(),
                applied_at_ns: instant("2026-11-04T07:40:00Z"),
            },
        )
        .expect("a correction");
        tx.commit().expect("commit");
    }
    let out = read();
    reasoned("runtime_pnl_us_month_from_restated", &out);
    let data = &out["data"];
    let month = &data["periods"]["month"];
    assert_eq!(month["from"], "CLOSE");
    assert_eq!(month["from_session"], "2026-10-30");
    assert_eq!(month["from_total"], "98173.5500");
    let friday = day(data, "2026-10-30");
    assert_eq!(friday["close_total"], "98173.5500");
    assert_eq!(friday["close_restated"], true);
    assert_eq!(friday["original"]["close_total"], "91211.6500");
    // 10-30 from 10-29: 98,173.55 − 98,520.67 (the dip gone); 11-02 from 10-30 follows it.
    assert_eq!(friday["change"], "-347.1200");
    assert_eq!(day(data, "2026-11-02")["change"], "-777.0700");
    let curve = data["curve"]["day"].as_array().expect("the day curve");
    let point = curve
        .iter()
        .find(|p| p["session"] == "2026-10-30")
        .expect("10-30 on the curve");
    assert_eq!(point["value"], "98173.5500");
    let october = data["months"]
        .as_array()
        .expect("months")
        .iter()
        .find(|m| m["to_session"] == "2026-10-30")
        .unwrap_or_else(|| panic!("October ends on 10-30: {}", data["months"]));
    assert_eq!(october["to_total"], "98173.5500");
    drop(world);
}

/// The published `ui.account.v1` fields the Toss mapping reads (`account_toss`'s shapes).
fn toss_account() -> Value {
    let point = |date: &str, value: Option<&str>, basis: &str| {
        json!({"date": date, "value": value, "basis": basis, "change": null,
               "blank_reason": if value.is_none() { json!("이 날 표본에 국장 보유 평가액이 없음 — 시장별 평가액 기록 전 표본") } else { Value::Null }})
    };
    let window = |amount: &str, start: &str| {
        json!({"amount": amount, "start": start, "through": "2026-10-27", "fill_count": 1,
               "realized_count": 1, "unmatched_sells": 0, "blank_reason": null})
    };
    json!({
        "markets": {"KR": {"realized": {"currency": "KRW", "tz_basis": "MARKET_LOCAL", "today": "2026-10-27",
            "periods": {"today": window("0", "2026-10-27"), "week": window("1500", "2026-10-26"),
                        "month": window("-2500", "2026-10-01"), "year": window("12000", "2026-01-01")},
            "unstamped": 0, "blank_reason": null}}},
        "curve": {"markets": {"KR": {"market": "KR", "currency": "KRW", "points": [
            point("2026-09-29", Some("1000000"), "MARKET_SAMPLE"),
            point("2026-09-30", Some("1010000"), "MARKET_SAMPLE"),
            point("2026-10-01", None, "NOT_RECORDED"),
            point("2026-10-02", Some("1020000"), "CASH_ONLY"),
            point("2026-10-25", Some("1030000"), "MARKET_SAMPLE"),
            point("2026-10-26", Some("1035000"), "MARKET_SAMPLE"),
            point("2026-10-27", Some("1040000"), "LIVE_SNAPSHOT"),
        ], "stats": null, "blank_reason": null}}},
    })
}

#[test]
fn golden_toss_maps_the_published_curve_with_flows_unknown() {
    let account = toss_account();
    let data = pnl::toss(Some(&account), "KR");
    let out = json!({"data": data});
    reasoned("runtime_pnl_toss_kr", &out);
    let data = &out["data"];
    assert_eq!(data["basis"], "TOSS_PNL_SAMPLE");
    assert_eq!(data["flows_unknown"], true);
    assert_eq!(data["period_label"], "입출금 포함");
    // A day without a sample value, and the day after it.
    assert_eq!(
        day(data, "2026-10-01")["blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_NO_VALUE{date=2026-10-01}"
    );
    assert!(day(data, "2026-10-02")["change"].is_null());
    assert_eq!(day(data, "2026-09-30")["change"], "10000");
    assert_eq!(
        day(data, "2026-09-30")["realized_blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED"
    );
    assert_eq!(data["today"]["provisional"], true);
    assert_eq!(data["periods"]["week"]["realized"], "1500");
    assert_eq!(data["periods"]["week"]["from_session"], "2026-10-25");
    assert_eq!(data["periods"]["week"]["change"], "10000");
    // A day the follow-up wrote no sample of is a gap point: no change spans it.
    assert_eq!(
        day(data, "2026-10-24")["blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_NO_VALUE{date=2026-10-24}"
    );
    assert_eq!(
        day(data, "2026-10-25")["change_blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_NO_VALUE{date=2026-10-24}"
    );
    assert_eq!(data["periods"]["month"]["change"], "30000");
    // The month's first endpoint is the last sample of September.
    assert_eq!(data["periods"]["month"]["from_session"], "2026-09-30");
    assert_eq!(data["periods"]["since_opening"]["from"], "FIRST_SAMPLE");
    assert_eq!(data["periods"]["since_opening"]["change"], "40000");
    // No sale is published per sale, and the curve carries deposits: the statistics state none.
    let month = &data["trade_stats"]["periods"]["month"];
    assert!(month["win_rate"].is_null());
    assert_eq!(
        month["win_rate_blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED"
    );
    assert!(month["drawdown"].is_null());
    assert_eq!(
        month["drawdown_blank_reason"]["reason_code"],
        "DESK_PNL_DRAWDOWN_FLOWS_MIXED"
    );
    // Unpublished: a blank model, every block with its reason.
    let missing = pnl::toss(None, "KR");
    assert_eq!(
        missing["blank_reason"]["reason_code"],
        "DESK_PNL_TOSS_NOT_PUBLISHED"
    );
    reasoned("runtime_pnl_toss_missing", &missing);
    golden("runtime_pnl_toss_kr", &out);
}
