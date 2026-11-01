//! `stockctl paper restate-fill` (`stock_host::paper_restate`, 정민님 2026-10-27, runtime
//! generation 30) over a paper ledger whose closing sell went in at ten times its price — the
//! shape of US-PAPER-1's PAX sell of 2026-10-26 — with a session close recorded after it and one
//! before: the restated ledger is the one the true prices give (cash, realized P&L, the
//! identity), the close after the sell carries the correction and the one before none, the lot
//! event and execd's fill keep what was received; `--check` and a second run write nothing, a
//! fill no lot event names is refused. And the repository's restate file states the fee the US
//! paper schedule charges at its price.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::sqlite::{LeaseClock, LeasePolicy};
use stock_execution::LotId;
use stock_host::execution::Restatement;
use stock_host::execution::kis_venue::PaperCostSchedule;
use stock_host::packages::{self, Member};
use stock_host::paper_adopt::{self, AdoptRequest};
use stock_host::paper_restate::{self, RestateError};
use stock_host::service::{HostService, Time};
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::{self, RuntimeConfig};
use stock_position::{FillId, Side};
use stock_runtime::lifecycle::ServiceKind;

const NS: i64 = 1_000_000_000;
/// 2026-10-22 01:00 KST.
const T0: i64 = 1_792_598_400 * NS;
const ACCOUNT: &str = "KR-PAPER-1";
const SESSION: &str = "stock-host.execution.v1";
/// The round trip's prices: bought at 233,500, sold at 233,000 — entered at 2,330,000.
const BUY: i64 = 233_500;
const SELL: i64 = 233_000;
const WRONG: i64 = 2_330_000;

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
            "stock-paper-restate-test-{}-{}",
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

fn db(path: &Path) -> Connection {
    Connection::open(path).expect("db")
}

/// A paper state with one adopted round trip of 005930, its sell at `sell`.
struct State {
    temp: Temp,
    state: PathBuf,
}

impl State {
    fn runtime(&self) -> Connection {
        db(&self.state.join("runtime.sqlite"))
    }
}

fn adopted(sell: i64) -> State {
    adopted_lot(
        serde_json::json!({
            "instrument_id": "005930",
            "stop": SELL,
            "note": "closed",
            "buy": {"odno": "0000034922", "org_no": "00950", "qty": 1, "limit_price": BUY,
                    "submitted_at": "2026-10-13T14:22:05+09:00",
                    "fills": [{"qty": 1, "price": BUY, "at": "2026-10-13T14:22:05+09:00"}]},
            "sell": {"odno": "0000034930", "org_no": "00950", "qty": 1, "limit_price": sell,
                     "submitted_at": "2026-10-13T14:22:11+09:00",
                     "fills": [{"qty": 1, "price": sell, "at": "2026-10-13T14:22:11+09:00"}]}
        }),
        T0,
    )
}

/// A paper state with `lot` adopted at `t0`.
fn adopted_lot(lot: serde_json::Value, t0: i64) -> State {
    let temp = Temp::new();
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
    std::fs::write(
        &shadow,
        serde_json::json!({
            "schema": "shadow_config.v1",
            "paper": [{"account_id": ACCOUNT, "venue": "KIS_PAPER", "market": "KR",
                       "money_scale": 0, "cost_effective_from": "2026-10-12"}],
            "live": []
        })
        .to_string(),
    )
    .expect("shadow config");
    let file = temp.0.join("adopt.json");
    std::fs::write(
        &file,
        serde_json::json!({
            "schema": "paper_adopt.v1",
            "account_id": ACCOUNT,
            "opening_cash": 100_000_000,
            "note": "a round trip whose sell the ledger may take at a wrong price",
            "lots": [lot]
        })
        .to_string(),
    )
    .expect("adopt file");
    paper_adopt::adopt(
        &AdoptRequest {
            state_dir: state.clone(),
            execd_dir: execd,
            shadow_config: shadow,
            file,
            check: false,
        },
        t0,
    )
    .expect("adopted");
    State { temp, state }
}

/// cash, realized, accrued fees, and whether `opening + restated = cash + reserved + deployed +
/// fee basis − realized` holds.
fn account(conn: &Connection) -> (i64, i64, i64, bool) {
    conn.query_row(
        "SELECT cash_raw, realized_pnl_raw, accrued_fee_raw, \
         opening_raw + restated_raw = cash_raw + reserved_raw + deployed_raw \
           + open_fee_basis_raw - realized_pnl_raw \
         FROM execution_accounts WHERE account_id=?1",
        [ACCOUNT],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .expect("account")
}

/// The sell's lot event: its fill id and the price it was received at.
fn sell_event(conn: &Connection) -> (String, i64) {
    conn.query_row(
        "SELECT fill_id, price_raw FROM execution_lot_events \
         WHERE account_id=?1 AND json_extract(allocator_json, '$.side') = 'SELL'",
        [ACCOUNT],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .expect("the sell's lot event")
}

/// A close of `date` at `closed_at`, as the runner's display pass records one.
fn close(conn: &Connection, date: &str, closed_at: i64, book: i64) {
    close_recorded(conn, date, closed_at, closed_at, book);
}

/// [`close`], recorded at `recorded_at`.
fn close_recorded(conn: &Connection, date: &str, closed_at: i64, recorded_at: i64, book: i64) {
    conn.execute(
        "INSERT INTO runtime_nav_point (account_id, market, session_date, closed_at_ns, \
         recorded_at_ns, currency, scale, account_revision, book_at_cost_raw, flow_raw, \
         cumulative_flow_raw, flow_adjusted_raw, flow_basis, valuation_nav, valuation_reason) \
         VALUES (?1,'KR',?2,?3,?4,'KRW',0,1,?5,0,0,?5,'OPENING_IMMUTABLE',?6,NULL)",
        rusqlite::params![
            ACCOUNT,
            date,
            closed_at,
            recorded_at,
            book,
            book.to_string()
        ],
    )
    .expect("a close");
}

fn kst(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("ns")
}

fn restate_file(state: &State, fill_id: &str, fee: i64) -> PathBuf {
    let path = state.temp.0.join("restate.json");
    std::fs::write(
        &path,
        serde_json::json!({
            "schema": paper_restate::RESTATE_SCHEMA,
            "fills": [{
                "account_id": ACCOUNT,
                "instrument_id": "005930",
                "fill_id": fill_id,
                "price": SELL.to_string(),
                "fee": fee.to_string(),
                "source": "test: the broker's record states 233,000"
            }]
        })
        .to_string(),
    )
    .expect("restate file");
    path
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect(sql)
}

#[test]
fn a_sell_taken_at_ten_times_its_price_is_restated_to_the_ledger_the_true_price_gives() {
    // What the true prices give: the same round trip adopted at 233,000.
    let truth = adopted(SELL);
    let (true_cash, true_realized, true_fees, _) = account(&truth.runtime());
    let true_sell_fee: i64 = db(&truth.state.join("paper-execd").join("execution.sqlite"))
        .query_row(
            "SELECT fee_raw FROM fills WHERE account_id=?1 AND side='SELL'",
            [ACCOUNT],
            |r| r.get(0),
        )
        .expect("the true sell's fee");

    let state = adopted(WRONG);
    let runtime = state.runtime();
    let (wrong_cash, wrong_realized, _, holds) = account(&runtime);
    assert!(holds);
    assert!(
        wrong_realized > true_realized + 2_000_000,
        "the wrong sell's gain"
    );
    let (fill_id, received) = sell_event(&runtime);
    assert_eq!(received, WRONG);
    // A close before the sell and one after it.
    close(
        &runtime,
        "2026-10-12",
        kst("2026-10-12T15:30:00+09:00"),
        100_000_000,
    );
    close(
        &runtime,
        "2026-10-13",
        kst("2026-10-13T15:30:00+09:00"),
        wrong_cash,
    );
    drop(runtime);
    let file = restate_file(&state, &fill_id, true_sell_fee);

    // --check: the report, nothing written.
    let checked =
        paper_restate::restate_fill(&state.state, &file, true, &At(T0 + 60 * NS)).expect("check");
    assert!(checked.check);
    assert_eq!(checked.fills[0].outcome, "RESTATED");
    let runtime = state.runtime();
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM execution_restatements"),
        0
    );
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM runtime_nav_restatement"),
        0
    );
    assert_eq!(account(&runtime).0, wrong_cash);
    drop(runtime);

    let report =
        paper_restate::restate_fill(&state.state, &file, false, &At(T0 + 120 * NS)).expect("run");
    let fill = &report.fills[0];
    assert_eq!(fill.outcome, "RESTATED");
    assert_eq!(
        (fill.price_before.as_str(), fill.price_after.as_str()),
        ("2330000", "233000")
    );
    assert_eq!(fill.closes, ["2026-10-13"]);
    let change = true_realized - wrong_realized;
    assert_eq!(fill.realized_change, change.to_string());

    let runtime = state.runtime();
    let (cash, realized, fees, holds) = account(&runtime);
    assert!(holds, "the identity holds");
    assert_eq!(
        (cash, realized, fees),
        (true_cash, true_realized, true_fees),
        "the ledger the true prices give"
    );
    assert_eq!(
        count(
            &runtime,
            "SELECT count(*) FROM execution_restatements WHERE kind='FILL_PRICE' \
             AND before_raw=2330000 AND after_raw=233000"
        ),
        1
    );
    assert_eq!(
        count(
            &runtime,
            "SELECT count(*) FROM execution_restatements WHERE kind='LOT_FEE'"
        ),
        1
    );
    // What was received stays: the lot event and execd's fill.
    assert_eq!(sell_event(&runtime).1, WRONG);
    let execd_price: i64 = db(&state.state.join("paper-execd").join("execution.sqlite"))
        .query_row(
            "SELECT price_raw FROM fills WHERE account_id=?1 AND side='SELL'",
            [ACCOUNT],
            |r| r.get(0),
        )
        .expect("execd's sell");
    assert_eq!(execd_price, WRONG);
    drop(runtime);

    // The daily loss limit's opening: the close after the sell with the correction, the one
    // before without.
    let mut host = HostService::open(
        &state.state,
        ServiceKind::Runtime,
        SESSION,
        time(T0 + 180 * NS),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("runtime reopens");
    assert_eq!(
        host.nav_close_before(ACCOUNT, "2026-10-14").expect("close"),
        Some((Some(wrong_cash.to_string()), wrong_cash, change))
    );
    assert_eq!(
        host.nav_close_before(ACCOUNT, "2026-10-13").expect("close"),
        Some((Some("100000000".to_owned()), 100_000_000, 0))
    );
    host.release_offline(time(T0 + 181 * NS)).expect("released");

    // Again: nothing to do.
    let again =
        paper_restate::restate_fill(&state.state, &file, false, &At(T0 + 240 * NS)).expect("again");
    assert_eq!(again.fills[0].outcome, "UNCHANGED");
    let runtime = state.runtime();
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM execution_restatements"),
        2
    );
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM runtime_nav_restatement"),
        1
    );
}

/// 정민님 2026-10-27: once restated, the account answer's sell states the price and fee the
/// ledger holds, execd's original beside them with why and when, and the realized P&L the true
/// price gives — the one round trip's, so the ledger's own account total — of what the share
/// cost with its entry fee.
#[test]
fn the_account_answer_states_the_restated_sell_and_its_realized_pnl() {
    let truth = adopted(SELL);
    let true_realized = account(&truth.runtime()).1;
    let execd_fees = |state: &State| -> (i64, i64) {
        let execd = db(&state.state.join("paper-execd").join("execution.sqlite"));
        let fee = |side: &str| -> i64 {
            execd
                .query_row(
                    "SELECT fee_raw FROM fills WHERE account_id=?1 AND side=?2",
                    [ACCOUNT, side],
                    |r| r.get(0),
                )
                .expect("a fill's fee")
        };
        (fee("BUY"), fee("SELL"))
    };
    let (buy_fee, true_sell_fee) = execd_fees(&truth);
    let state = adopted(WRONG);
    let (_, wrong_sell_fee) = execd_fees(&state);
    assert_ne!(wrong_sell_fee, true_sell_fee);
    let (fill_id, _) = sell_event(&state.runtime());
    let file = restate_file(&state, &fill_id, true_sell_fee);
    paper_restate::restate_fill(&state.state, &file, false, &At(T0 + 120 * NS)).expect("run");

    let config = RuntimeConfig {
        state_dirs: vec![state.state.clone()],
        shadow_configs: vec![state.temp.0.join("shadow_config.json")],
    };
    let (data, _) = runtime::account_named(
        &config,
        &NameIndex::default(),
        Some("KR"),
        Some(ACCOUNT),
        (T0 + 300 * NS) / 1_000,
        None,
    )
    .expect("the account answer");
    let fills = data["fills"].as_array().expect("fills");
    let sell = fills
        .iter()
        .find(|f| f["side"] == "SELL")
        .expect("the sell");
    assert_eq!(sell["price"], SELL.to_string(), "{sell}");
    assert_eq!(sell["fee"], true_sell_fee.to_string(), "{sell}");
    let restated = &sell["restated"];
    assert_eq!(restated["price"], WRONG.to_string(), "{restated}");
    assert_eq!(restated["fee"], wrong_sell_fee.to_string());
    assert_eq!(restated["reason"], "증권사 기록으로 체결가 · 수수료 정정");
    assert_eq!(
        restated["source"],
        "test: the broker's record states 233,000"
    );
    assert!(restated["applied_at"].is_string(), "{restated}");
    assert_eq!(sell["realized"], true_realized.to_string(), "{sell}");
    assert_eq!(sell["realized_basis"], (BUY + buy_fee).to_string());
    // (233,000 − 233,500 − buy fee − sell fee) ÷ (233,500 + buy fee), a loss.
    assert!(
        sell["realized_pct"]
            .as_str()
            .is_some_and(|p| p.starts_with('-')),
        "{sell}"
    );
    // The buy was never restated and realizes nothing.
    let buy = fills.iter().find(|f| f["side"] == "BUY").expect("the buy");
    assert_eq!(buy["restated"], serde_json::Value::Null);
    assert_eq!(buy["restated_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(buy["realized_blank_reason"]["code"], "NOT_APPLICABLE");
}

#[test]
fn a_fill_no_lot_event_names_is_refused_and_nothing_is_written() {
    let state = adopted(WRONG);
    let file = restate_file(&state, "kis-paper:no-such-fill", 499);
    let refused = paper_restate::restate_fill(&state.state, &file, false, &At(T0 + 60 * NS))
        .expect_err("refused");
    assert!(matches!(refused, RestateError::Refused(_)), "{refused}");
    assert_eq!(refused.code(), "FILL_RESTATE_REFUSED");
    assert_eq!(
        count(
            &state.runtime(),
            "SELECT count(*) FROM execution_restatements"
        ),
        0
    );
}

/// The repository's restate file (`scripts/ops/deploy/fill-restatements.v1.json`, the install's
/// step o) states PAX's sell at 10.0000 with the fee the US paper schedule charges there.
#[test]
fn the_repositorys_pax_restatement_states_the_schedules_fee() {
    let text = std::fs::read_to_string(repo("scripts/ops/deploy/fill-restatements.v1.json"))
        .expect("the restate file");
    let file: paper_restate::RestateFile = serde_json::from_str(&text).expect("it reads");
    assert_eq!(file.schema, paper_restate::RESTATE_SCHEMA);
    let pax = file
        .fills
        .iter()
        .find(|fill| fill.instrument_id == "PAX")
        .expect("PAX");
    assert_eq!(pax.account_id, "US-PAPER-1");
    assert_eq!(pax.price, "10.0000");
    let fee = PaperCostSchedule::kis_paper_us_2026("2026-10-21")
        .expect("schedule")
        .fill_fee(
            Side::Sell,
            Price::new(100_000, 4).expect("price"),
            Qty::new(288, 0).expect("qty"),
            4,
        )
        .expect("fee");
    assert_eq!(
        pax.fee,
        format!("{}.{:04}", fee.raw() / 10_000, fee.raw() % 10_000)
    );
}

// ── KR-PAPER-1 2026-10-27: 028670's sell fees given back (정민님 2026-10-27 승인) ──────────────

/// The approval every KR record of the repository's restate file names first.
const FEE_APPROVAL: &str = "정민님 2026-10-27 승인(수수료 정정 기록 추가) — KIS 모의 국장은 \
                            금일제비용을 0으로 답함(수수료 미기재); 0 정정을 수수료표 값으로 되돌림";

/// 028670's protective sell of 2026-10-27 (order 16162) as KR-PAPER-1's ledger holds it — six
/// fills, `(time, qty, price)` — whose fee-table fees the runner wrote to 0 at 18:59:48 KST from
/// the paper balance's reset 금일제비용.
const SELL_028670: [(&str, i64, i64); 6] = [
    ("10:14:55", 16, 5_850),
    ("10:14:56", 1, 5_855),
    ("10:14:56", 24, 5_850),
    ("10:15:00", 11, 5_850),
    ("10:15:00", 2, 5_860),
    ("10:15:01", 1_240, 5_850),
];

/// The fill id execd and the runtime gave each of them.
fn sell_028670_ids() -> Vec<String> {
    SELL_028670
        .iter()
        .map(|(at, qty, price)| {
            format!(
                "kis-paper:20261027:16162:{}:{qty}:{price}",
                at.replace(':', "")
            )
        })
        .collect()
}

/// The repository's restate file's records.
fn repository_records() -> Vec<paper_restate::FillDecl> {
    let text = std::fs::read_to_string(repo("scripts/ops/deploy/fill-restatements.v1.json"))
        .expect("the restate file");
    let file: paper_restate::RestateFile = serde_json::from_str(&text).expect("it reads");
    file.fills
}

/// The repository's restate file's KR-PAPER-1 records of 028670's 10-27 sell (order 16162).
fn kr_records() -> Vec<paper_restate::FillDecl> {
    repository_records()
        .into_iter()
        .filter(|fill| {
            fill.account_id == ACCOUNT && fill.fill_id.starts_with("kis-paper:20261027:16162:")
        })
        .collect()
}

/// The repository's file gives each of 028670's six zeroed sell fills the fee the contest's fee
/// table charges it — together the 16,207 won the runner wrote to 0 — at the price the ledger
/// already holds (no price is restated), each naming the owner's approval.
#[test]
fn the_repositorys_kr_records_give_028670s_sell_its_table_fees() {
    let records = kr_records();
    let ids: Vec<&str> = records.iter().map(|fill| fill.fill_id.as_str()).collect();
    assert_eq!(ids, sell_028670_ids());
    let schedule = PaperCostSchedule::kis_contest_2026("2026-10-12").expect("schedule");
    let mut total = 0;
    for (fill, (_, qty, price)) in records.iter().zip(SELL_028670) {
        assert_eq!(fill.instrument_id, "028670");
        assert_eq!(fill.price, price.to_string());
        let fee = schedule
            .fill_fee(
                Side::Sell,
                Price::new(price, 0).expect("price"),
                Qty::new(qty, 0).expect("qty"),
                0,
            )
            .expect("fee");
        assert_eq!(fill.fee, fee.raw().to_string(), "{}", fill.fill_id);
        assert!(fill.source.starts_with(FEE_APPROVAL), "{}", fill.source);
        total += fee.raw();
    }
    assert_eq!(total, 16_207);
}

/// KR-PAPER-1's 10-27 shape: 028670 bought on 10-26 and sold in six fills on 10-27, the 10-27
/// close recorded at 15:30:05 with the table fees, the runner's six zero corrections after it
/// (realized +16,207), a later close that counted them. The repository's KR records, run by
/// `stockctl paper restate-fill`: six `LOT_FEE` rows appended (0 → the table fee, nothing
/// deleted or updated), realized back by 16,207 to what the table fees give, the close that
/// counted the zeros corrected by −16,207 and the 10-27 close — which never counted them — not
/// at all. A second run is `UNCHANGED` and writes nothing.
#[test]
fn giving_the_zeroed_fees_back_moves_realized_by_16207_once() {
    let t1 = kst("2026-10-28T20:00:00+09:00");
    let fills: Vec<serde_json::Value> = SELL_028670
        .iter()
        .map(|(at, qty, price)| {
            serde_json::json!({"qty": qty, "price": price, "at": format!("2026-10-27T{at}+09:00")})
        })
        .collect();
    let state = adopted_lot(
        serde_json::json!({
            "instrument_id": "028670",
            "stop": 5_850,
            "note": "closed",
            "buy": {"odno": "5482", "org_no": "00950", "qty": 1_294, "limit_price": 6_020,
                    "submitted_at": "2026-10-26T09:05:10+09:00",
                    "fills": [{"qty": 1_294, "price": 6_020, "at": "2026-10-26T09:05:10+09:00"}]},
            "sell": {"odno": "16162", "org_no": "00950", "qty": 1_294, "limit_price": 5_850,
                     "submitted_at": "2026-10-27T10:14:55+09:00", "fills": fills}
        }),
        t1,
    );
    let runtime = state.runtime();
    let mut sells: Vec<String> = runtime
        .prepare(
            "SELECT fill_id FROM execution_lot_events \
             WHERE account_id=?1 AND json_extract(allocator_json, '$.side') = 'SELL'",
        )
        .expect("sql")
        .query_map([ACCOUNT], |r| r.get(0))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("rows");
    sells.sort();
    let mut ids = sell_028670_ids();
    ids.sort();
    assert_eq!(sells, ids, "the live fill ids");
    let (_, table_realized, _, holds) = account(&runtime);
    assert!(holds);
    close_recorded(
        &runtime,
        "2026-10-27",
        kst("2026-10-27T15:30:00+09:00"),
        kst("2026-10-27T15:30:05+09:00"),
        100_000_000,
    );
    let lot: String = runtime
        .query_row(
            "SELECT json_extract(allocator_json, '$.entries[0].lot_id') FROM execution_lot_events \
             WHERE account_id=?1 AND json_extract(allocator_json, '$.side') = 'SELL' LIMIT 1",
            [ACCOUNT],
            |r| r.get(0),
        )
        .expect("the lot");
    drop(runtime);

    // The old build's six zero corrections.
    let mut host = HostService::open(
        &state.state,
        ServiceKind::Runtime,
        SESSION,
        time(t1 + 30 * NS),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("runtime opens");
    let zeros: Vec<Restatement> = sell_028670_ids()
        .into_iter()
        .map(|fill| Restatement::LotFee {
            instrument: InstrumentId::new("028670").expect("instrument"),
            lot_id: LotId::new(lot.clone()).expect("lot"),
            fill_id: FillId::new(fill).expect("fill"),
            fee: Money::new(0, 0).expect("0"),
        })
        .collect();
    let zeroed = host
        .restate(ACCOUNT, &zeros, t1 + 29 * NS, "VTTC8434R", t1 + 30 * NS)
        .expect("the zeros");
    assert_eq!(zeroed.written, 6, "{zeroed:?}");
    host.release_offline(time(t1 + 31 * NS)).expect("released");
    drop(host);
    let runtime = state.runtime();
    assert_eq!(account(&runtime).1, table_realized + 16_207);
    // A close after the zeros: it counted them.
    close_recorded(
        &runtime,
        "2026-10-28",
        kst("2026-10-28T15:30:00+09:00"),
        t1 + 60 * NS,
        100_016_207,
    );
    drop(runtime);

    // The repository's KR records, as step o runs them.
    let file = state.temp.0.join("restate-kr.json");
    let records: Vec<serde_json::Value> = kr_records()
        .into_iter()
        .map(|fill| {
            serde_json::json!({"account_id": fill.account_id, "instrument_id": fill.instrument_id,
                "fill_id": fill.fill_id, "price": fill.price, "fee": fill.fee,
                "source": fill.source})
        })
        .collect();
    std::fs::write(
        &file,
        serde_json::json!({"schema": paper_restate::RESTATE_SCHEMA, "fills": records}).to_string(),
    )
    .expect("restate file");
    let report =
        paper_restate::restate_fill(&state.state, &file, false, &At(t1 + 120 * NS)).expect("run");
    assert_eq!(report.fills.len(), 6);
    let mut moved = 0;
    for fill in &report.fills {
        assert_eq!(fill.outcome, "RESTATED", "{fill:?}");
        assert_eq!(fill.price_before, fill.price_after, "no price restated");
        assert_eq!(fill.closes, ["2026-10-28"], "{fill:?}");
        moved += fill.realized_change.parse::<i64>().expect("a change");
    }
    assert_eq!(moved, -16_207);
    let runtime = state.runtime();
    let (_, realized, _, holds) = account(&runtime);
    assert!(holds, "the identity holds");
    assert_eq!(realized, table_realized, "what the table fees give");
    // Appended: the six zeros stay, six rows give the fees back.
    let rows: Vec<(String, i64, i64)> = runtime
        .prepare(
            "SELECT fill_id, before_raw, after_raw FROM execution_restatements \
             WHERE kind='LOT_FEE' ORDER BY restatement_seq",
        )
        .expect("sql")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("rows");
    let fees: Vec<i64> = kr_records()
        .iter()
        .map(|fill| fill.fee.parse().expect("fee"))
        .collect();
    let want: Vec<(String, i64, i64)> = sell_028670_ids()
        .into_iter()
        .zip(&fees)
        .map(|(fill, fee)| (fill, *fee, 0))
        .chain(
            sell_028670_ids()
                .into_iter()
                .zip(&fees)
                .map(|(fill, fee)| (fill, 0, *fee)),
        )
        .collect();
    assert_eq!(rows, want);
    assert_eq!(
        count(
            &runtime,
            "SELECT count(*) FROM execution_restatements WHERE kind='FILL_PRICE'"
        ),
        0
    );
    assert_eq!(
        count(
            &runtime,
            "SELECT COALESCE(SUM(delta_raw), 0) FROM runtime_nav_restatement \
             WHERE session_date='2026-10-28'"
        ),
        -16_207
    );
    assert_eq!(
        count(
            &runtime,
            "SELECT count(*) FROM runtime_nav_restatement WHERE session_date<>'2026-10-28'"
        ),
        0,
        "the 10-27 close counted the table fees"
    );
    drop(runtime);
    let mut host = HostService::open(
        &state.state,
        ServiceKind::Runtime,
        SESSION,
        time(t1 + 180 * NS),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("runtime reopens");
    assert_eq!(
        host.nav_close_before(ACCOUNT, "2026-10-28").expect("close"),
        Some((Some("100000000".to_owned()), 100_000_000, 0))
    );
    assert_eq!(
        host.nav_close_before(ACCOUNT, "2026-10-29").expect("close"),
        Some((Some("100016207".to_owned()), 100_016_207, -16_207))
    );
    host.release_offline(time(t1 + 181 * NS)).expect("released");

    // Again (an install resumed): nothing to do.
    let again =
        paper_restate::restate_fill(&state.state, &file, false, &At(t1 + 240 * NS)).expect("again");
    assert!(
        again.fills.iter().all(|fill| fill.outcome == "UNCHANGED"
            && fill.realized_change == "0"
            && fill.closes.is_empty()),
        "{:?}",
        again.fills
    );
    let runtime = state.runtime();
    assert_eq!(account(&runtime).1, table_realized);
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM execution_restatements"),
        12
    );
    assert_eq!(
        count(&runtime, "SELECT count(*) FROM runtime_nav_restatement"),
        6
    );
}

// ── KR-PAPER-1 2026-10-22·23: the unnamed steps' fees (정민님 2026-10-28 13:0x 승인) ────────────

/// The approval every 10-22·23 record of the repository's restate file names first.
const STEP_FEE_APPROVAL: &str = "정민님 2026-10-28 13:0x KST 승인 (10-22·23 국장 · 10-26 미장 PAX \
                                 수수료 정정 기록 추가) — 체결통보 없이 증권사 일별주문 행으로만 \
                                 잡힌 체결(unnamed step)이라 장부가 수수료 대신 ";

/// KR-PAPER-1's lot events of 2026-10-22 and 10-23 as the live ledger holds them — every one an
/// unnamed step (`unnamed:kis-paper:<date>:<ODNO>:<cumulative>`: no fill notice, the broker's
/// daily-order row counted the shares) — `(instrument, id after "unnamed:kis-paper:", side, qty,
/// price, the fee it was booked with)`: a buy's share of its plan's fee budget, a sell's 0.
#[rustfmt::skip]
const STEPS_1022_1023: [(&str, &str, Side, i64, i64, i64); 49] = [
    ("067310", "20261022:0000004466:261", Side::Buy, 261, 38451, 1677),
    ("067310", "20261022:0000004466:277", Side::Buy, 16, 38503, 102),
    ("018880", "20261022:0000004607:146", Side::Buy, 146, 3810, 226),
    ("096530", "20261022:0000004599:20", Side::Buy, 20, 35200, 121),
    ("018880", "20261022:0000004607:1396", Side::Buy, 1250, 3810, 1933),
    ("096530", "20261022:0000004599:216", Side::Buy, 196, 35150, 1185),
    ("018880", "20261022:0000004607:3794", Side::Buy, 2398, 3812, 3709),
    ("096530", "20261022:0000004599:376", Side::Buy, 160, 35159, 967),
    ("096530", "20261022:0000005184:376", Side::Sell, 376, 34345, 0),
    ("006280", "20261022:0000036243:31", Side::Buy, 31, 131600, 605),
    ("215200", "20261022:0000038355:139", Side::Buy, 139, 39350, 912),
    ("215200", "20261022:0000038355:182", Side::Buy, 43, 39397, 282),
    ("215200", "20261022:0000038833:1", Side::Buy, 1, 39250, 7),
    ("215200", "20261022:0000038833:2", Side::Buy, 1, 39250, 7),
    ("018880", "20261023:0000002371:2989", Side::Sell, 2989, 3675, 0),
    ("018880", "20261023:0000002371:3794", Side::Sell, 805, 3670, 0),
    ("096770", "20261023:0000003340:87", Side::Buy, 87, 138401, 1791),
    ("000080", "20261023:0000005363:5", Side::Buy, 5, 15780, 17),
    ("000080", "20261023:0000005363:9", Side::Buy, 4, 15780, 12),
    ("000080", "20261023:0000005363:14", Side::Buy, 5, 15780, 16),
    ("000080", "20261023:0000005363:24", Side::Buy, 10, 15780, 33),
    ("000080", "20261023:0000005363:33", Side::Buy, 9, 15766, 29),
    ("000080", "20261023:0000005363:43", Side::Buy, 10, 15781, 32),
    ("000080", "20261023:0000005363:87", Side::Buy, 44, 15779, 141),
    ("000080", "20261023:0000005363:95", Side::Buy, 8, 15778, 26),
    ("000080", "20261023:0000005363:140", Side::Buy, 45, 15772, 144),
    ("067310", "20261023:0000005805:277", Side::Sell, 277, 34998, 0),
    ("000080", "20261023:0000005363:148", Side::Buy, 8, 15758, 26),
    ("000080", "20261023:0000005363:262", Side::Buy, 114, 15750, 366),
    ("121600", "20261023:0000008635:1", Side::Buy, 1, 55400, 10),
    ("121600", "20261023:0000008635:8", Side::Buy, 7, 55414, 63),
    ("121600", "20261023:0000008635:16", Side::Buy, 8, 55300, 72),
    ("121600", "20261023:0000008635:29", Side::Buy, 13, 55200, 118),
    ("121600", "20261023:0000008635:42", Side::Buy, 13, 55093, 118),
    ("121600", "20261023:0000008635:47", Side::Buy, 5, 55095, 45),
    ("121600", "20261023:0000008635:113", Side::Buy, 66, 55005, 597),
    ("121600", "20261023:0000008635:157", Side::Buy, 44, 55099, 398),
    ("121600", "20261023:0000008635:197", Side::Buy, 40, 55039, 362),
    ("121600", "20261023:0000008635:217", Side::Buy, 20, 55202, 181),
    ("121600", "20261023:0000008635:229", Side::Buy, 12, 55189, 109),
    ("121600", "20261023:0000008635:320", Side::Buy, 91, 55299, 823),
    ("000080", "20261023:0000027218:148", Side::Sell, 148, 15810, 0),
    ("000080", "20261023:0000027218:190", Side::Sell, 42, 15800, 0),
    ("000080", "20261023:0000027218:262", Side::Sell, 72, 15811, 0),
    ("000080", "20261023:0000027466:14", Side::Buy, 14, 15820, 46),
    ("000080", "20261023:0000027466:190", Side::Buy, 176, 15820, 567),
    ("000080", "20261023:0000027466:210", Side::Buy, 20, 15820, 64),
    ("000080", "20261023:0000027466:260", Side::Buy, 50, 15820, 161),
    ("121600", "20261023:0000037907:320", Side::Sell, 320, 55800, 0),
];

/// The repository's file gives each of KR-PAPER-1's 49 unnamed steps of 10-22·23 the fee the
/// contest's fee table charges its shares at the price the ledger booked it at (no price is
/// restated): buys down from the plan's budget, sells up from 0 by the commission and the 0.20%
/// sell tax — 10-22 11,733 → 34,628, 10-23 6,367 → 103,025 (119,553 more in all; per step, each
/// rounded up, so 5 and 13 above the desk's per-order restoration 34,623 / 103,012). Each names
/// the owner's approval; the file's KR-PAPER-1 records are these and 028670's six, nothing else.
#[test]
fn the_repositorys_1022_1023_records_give_the_unnamed_steps_their_table_fees() {
    let records: Vec<paper_restate::FillDecl> = repository_records()
        .into_iter()
        .filter(|fill| fill.account_id == ACCOUNT && fill.source.starts_with(STEP_FEE_APPROVAL))
        .collect();
    let ids: Vec<String> = STEPS_1022_1023
        .iter()
        .map(|(_, id, ..)| format!("unnamed:kis-paper:{id}"))
        .collect();
    assert_eq!(
        records
            .iter()
            .map(|fill| fill.fill_id.clone())
            .collect::<Vec<_>>(),
        ids
    );
    let schedule = PaperCostSchedule::kis_contest_2026("2026-10-12").expect("schedule");
    let (mut booked, mut table) = (
        std::collections::BTreeMap::<&str, i64>::new(),
        std::collections::BTreeMap::<&str, i64>::new(),
    );
    for (fill, (instrument, id, side, qty, price, fee)) in records.iter().zip(STEPS_1022_1023) {
        assert_eq!(fill.instrument_id, instrument, "{id}");
        assert_eq!(fill.price, price.to_string(), "{id}: the price as booked");
        let want = schedule
            .fill_fee(
                side,
                Price::new(price, 0).expect("price"),
                Qty::new(qty, 0).expect("qty"),
                0,
            )
            .expect("fee");
        assert_eq!(fill.fee, want.raw().to_string(), "{id}");
        assert_ne!(
            want.raw(),
            fee,
            "{id}: only a fee the ledger holds otherwise"
        );
        assert!(
            fill.source.len() <= 1000 && fill.source.contains(&format!("= {}.", want.raw())),
            "{}",
            fill.source
        );
        let day = &id[..8];
        *booked.entry(day).or_default() += fee;
        *table.entry(day).or_default() += want.raw();
    }
    assert_eq!(
        booked,
        std::collections::BTreeMap::from([("20261022", 11_733), ("20261023", 6_367)])
    );
    assert_eq!(
        table,
        std::collections::BTreeMap::from([("20261022", 34_628), ("20261023", 103_025)])
    );
    let kr = repository_records()
        .into_iter()
        .filter(|fill| fill.account_id == ACCOUNT)
        .count();
    assert_eq!(kr, kr_records().len() + records.len() + 3);
    assert_eq!(
        kr,
        6 + 49 + 3,
        "028670's six, the 49 steps, 10-26·27's three"
    );
}

// ── the same cause, KR-PAPER-1's other unnamed steps (정민님 승인 확장 2026-10-28) ──────────────

/// The approval every same-cause record names first.
const SAME_CAUSE_APPROVAL: &str = "정민님 2026-10-28 13:0x KST 승인 (10-22·23 국장 · 10-26 미장 PAX \
                                   수수료 정정 기록 추가) (같은 원인 — 체결 통보 없는 체결의 예산 \
                                   수수료) — 체결통보 없이 증권사 일별주문 행으로만 잡힌 \
                                   체결(unnamed step)이라 장부가 수수료 대신 ";

/// KR-PAPER-1's other unnamed steps (10-26·27) as the live ledger holds them — `(instrument, id
/// after "unnamed:kis-paper:", side, qty, price, the fee it was booked with)`: a buy's share of
/// its plan's fee budget, a sell's 0.
#[rustfmt::skip]
const SAME_CAUSE_STEPS: [(&str, &str, Side, i64, i64, i64); 3] = [
    ("028670", "20261026:0000005482:1296", Side::Buy, 5, 6018, 9),
    ("056190", "20261026:0000005434:558", Side::Buy, 20, 25249, 90),
    ("028670", "20261027:0000016162:1296", Side::Sell, 2, 5837, 0),
];

/// The repository's file gives KR-PAPER-1's other unnamed steps — the same cause, its fee the
/// plan's budget — the contest table's fee of their shares at the price the ledger booked (no
/// price restated): 10-26 99 → 76, 10-27 0 → 25. US-PAPER-1's unnamed steps get no record
/// (lead decision 2026-10-28, AGENTS §2: with the US paper table's fees the ledger's cash would
/// move away from the broker's — +$51.47 to about +$283 — so the broker did not charge them;
/// the table is `[U]`, `kis_venue.rs` `kis_paper_us_2026`).
#[test]
fn the_repositorys_same_cause_records_give_the_other_kr_unnamed_steps_their_table_fees() {
    let records: Vec<paper_restate::FillDecl> = repository_records()
        .into_iter()
        .filter(|fill| fill.source.starts_with(SAME_CAUSE_APPROVAL))
        .collect();
    assert_eq!(records.len(), SAME_CAUSE_STEPS.len());
    let schedule = PaperCostSchedule::kis_contest_2026("2026-10-12").expect("schedule");
    let mut sums = std::collections::BTreeMap::<&str, (i64, i64)>::new();
    for (fill, (instrument, id, side, qty, price, booked)) in records.iter().zip(SAME_CAUSE_STEPS) {
        assert_eq!(fill.account_id, ACCOUNT, "{id}");
        assert_eq!(fill.instrument_id, instrument, "{id}");
        assert_eq!(fill.fill_id, format!("unnamed:kis-paper:{id}"));
        assert_eq!(fill.price, price.to_string(), "{id}: the price as booked");
        let want = schedule
            .fill_fee(
                side,
                Price::new(price, 0).expect("price"),
                Qty::new(qty, 0).expect("qty"),
                0,
            )
            .expect("fee");
        assert_eq!(fill.fee, want.raw().to_string(), "{id}");
        assert_ne!(
            want.raw(),
            booked,
            "{id}: only a fee the ledger holds otherwise"
        );
        assert!(
            fill.source.len() <= 1000 && fill.source.ends_with(&format!("= {}.", want.raw())),
            "{}",
            fill.source
        );
        let entry = sums.entry(&id[..8]).or_default();
        entry.0 += booked;
        entry.1 += want.raw();
    }
    assert_eq!(
        sums,
        std::collections::BTreeMap::from([("20261026", (99, 76)), ("20261027", (0, 25))])
    );
    let all = repository_records();
    // No US-PAPER-1 unnamed step is restated; PAX 10-26 is the US account's one record.
    assert_eq!(
        all.iter()
            .filter(|fill| fill.account_id == "US-PAPER-1")
            .map(|fill| fill.fill_id.as_str())
            .collect::<Vec<_>>(),
        ["kis-paper:20261026:35899:223024:288:1000000000"]
    );
    // No fill is named twice in the file.
    let ids: std::collections::BTreeSet<&str> =
        all.iter().map(|fill| fill.fill_id.as_str()).collect();
    assert_eq!(ids.len(), all.len());
    assert_eq!(all.len(), 7 + 49 + 3);
}

/// The daily loss limit's broker close (audit 11-01, US-PAPER-1 10-30: the runner valued its close
/// at 117,619.94 while the broker's close read 91,211.65): the broker's row of the session the
/// runner's last close names, the newest approved correction of it when there is one, nothing for
/// a session the broker states no close of.
#[test]
fn the_broker_close_is_read_for_the_runners_last_close_and_its_correction_wins() {
    let state = adopted(SELL);
    let runtime = state.runtime();
    close(
        &runtime,
        "2026-10-29",
        kst("2026-10-29T15:30:00+09:00"),
        100_000_000,
    );
    close(
        &runtime,
        "2026-10-30",
        kst("2026-10-30T15:30:00+09:00"),
        117_000_000,
    );
    let day = |session: &str, total: i64| {
        runtime
            .execute(
                "INSERT INTO account_day (session, account_id, market, currency, scale, \
                 total_eval_raw, cash_raw, orderable_raw, realized_pnl_raw, fees_raw, tax_raw, \
                 nav_raw, source, as_of_ns) \
                 VALUES (?1, ?2, 'KR', 'KRW', 0, ?3, 0, NULL, NULL, NULL, NULL, NULL, 'VTTC8434R', ?4)",
                rusqlite::params![session, ACCOUNT, total, kst(&format!("{session}T15:40:00+09:00"))],
            )
            .expect("a broker close")
    };
    day("2026-10-29", 99_000_000);
    day("2026-10-30", 91_000_000);
    drop(runtime);
    let read = |at: i64, before: &str| {
        let mut host = HostService::open(
            &state.state,
            ServiceKind::Runtime,
            SESSION,
            time(at),
            LeasePolicy::DEFAULT,
            60 * NS,
        )
        .expect("runtime opens");
        let got = host
            .broker_close_before(ACCOUNT, before)
            .expect("broker close");
        host.release_offline(time(at + NS)).expect("released");
        got
    };
    // The runner's last close before 11-02 is 10-30: the broker's 10-30 row.
    assert_eq!(read(T0 + 180 * NS, "2026-11-02"), Some((91_000_000, 0)));
    // Before 10-30: the 10-29 row.
    assert_eq!(read(T0 + 190 * NS, "2026-10-30"), Some((99_000_000, 0)));
    // Before any close of the runner: none.
    assert_eq!(read(T0 + 200 * NS, "2026-10-01"), None);
    // An approved correction of the 10-30 close replaces its total.
    state
        .runtime()
        .execute(
            "INSERT INTO account_day_restatement (session, account_id, market, restatement_no, \
             scale, total_eval_raw, cash_raw, orderable_raw, approval, cause, applied_at_ns) \
             VALUES ('2026-10-30', ?1, 'KR', 1, 0, 93000000, 0, NULL, 'test', 'test', ?2)",
            rusqlite::params![ACCOUNT, T0 + 205 * NS],
        )
        .expect("a correction");
    assert_eq!(read(T0 + 210 * NS, "2026-11-02"), Some((93_000_000, 0)));
    // A runner close the broker states nothing of: none (10-31 recorded, no broker row).
    close(
        &state.runtime(),
        "2026-10-31",
        kst("2026-10-31T15:30:00+09:00"),
        90_000_000,
    );
    assert_eq!(read(T0 + 220 * NS, "2026-11-02"), None);
}
