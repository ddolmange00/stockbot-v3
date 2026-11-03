//! `stockctl paper adopt` (`stock_host::paper_adopt`) over a fresh state as a first boot leaves it
//! — `runtime.sqlite` with the deployed package set and no paper ledger (a held instrument keeps
//! it shut), execd's `execution.sqlite` empty — with the repository's
//! `scripts/ops/paper_adopt_20261022.json`: the ledger opens, the closed 005930 round trip and the
//! open 068270 lot land in both ledgers with the broker's instants, the 068270 lot is the
//! runner's managed lot at its stop, execd's next balance answer of 38 matches; a second run and
//! `--check` write nothing; a non-paper account and a disagreeing balance are refused.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Qty;
use stock_domain::sqlite::{LeaseClock, LeasePolicy};
use stock_host::composition::manage::{LotSnapshot, ManageRuntime, ManageSnapshot};
use stock_host::execution::{ObservationScope, ReconcileObservation};
use stock_host::packages::{self, Member};
use stock_host::paper_adopt::{self, AdoptRequest};
use stock_host::service::{HostService, Time};
use stock_runtime::lifecycle::ServiceKind;

const NS: i64 = 1_000_000_000;
/// 2026-10-22 01:00 KST.
const T0: i64 = 1_792_598_400 * NS;
const ACCOUNT: &str = "KR-PAPER-1";
const SESSION: &str = "stock-host.execution.v1";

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
            "stock-paper-adopt-test-{}-{}",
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

/// A state as the first boot after the wipe leaves it: both files, the deployed set with
/// `HUMAN_MANUAL@1.0.0` active, no ledger for the paper account.
struct State {
    _temp: Temp,
    state: PathBuf,
    execd: PathBuf,
    shadow: PathBuf,
}

fn fresh_state() -> State {
    let temp = Temp::new();
    let state = temp.0.join("state");
    let execd = temp.0.join("state").join("paper-execd");
    for (dir, kind) in [(&state, ServiceKind::Runtime), (&execd, ServiceKind::Execd)] {
        let mut host = HostService::open(
            dir,
            kind,
            SESSION,
            time(T0 - 600 * NS),
            LeasePolicy::DEFAULT,
            60 * NS,
        )
        .expect("first boot opens");
        host.release_offline(time(T0 - 599 * NS)).expect("released");
    }
    packages::register(
        &state,
        &[repo("strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml")],
        &At(T0 - 500 * NS),
        "test",
    )
    .expect("HUMAN_MANUAL registers");
    packages::activate(
        &state,
        &[Member::parse("HUMAN_MANUAL@1.0.0").expect("member")],
        0,
        &At(T0 - 400 * NS),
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
    State {
        _temp: temp,
        state,
        execd,
        shadow,
    }
}

fn request(state: &State, check: bool) -> AdoptRequest {
    AdoptRequest {
        state_dir: state.state.clone(),
        execd_dir: state.execd.clone(),
        shadow_config: state.shadow.clone(),
        file: repo("scripts/ops/paper_adopt_20261022.json"),
        check,
    }
}

fn db(path: &Path) -> Connection {
    Connection::open(path).expect("db")
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect(sql)
}

/// Every row count of both files: what "writes nothing" is checked against.
fn footprint(state: &State) -> Vec<i64> {
    let runtime = db(&state.state.join("runtime.sqlite"));
    let execd = db(&state.execd.join("execution.sqlite"));
    let mut counts = Vec::new();
    for table in [
        "execution_accounts",
        "execution_intents",
        "execution_events",
        "execution_lot_events",
        "position_state",
        "ipc_outbox",
    ] {
        counts.push(count(&runtime, &format!("SELECT count(*) FROM {table}")));
    }
    for table in [
        "orders",
        "fills",
        "execution_events",
        "execution_truth",
        "ipc_outbox",
    ] {
        counts.push(count(&execd, &format!("SELECT count(*) FROM {table}")));
    }
    counts
}

/// Both services back up, linked, as the next boot links them.
fn reopen(state: &State, at: i64) -> (HostService, HostService) {
    let mut runtime = HostService::open(
        &state.state,
        ServiceKind::Runtime,
        SESSION,
        time(at),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("runtime reopens");
    let mut execd = HostService::open(
        &state.execd,
        ServiceKind::Execd,
        SESSION,
        time(at),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .expect("execd reopens");
    let hello_runtime = runtime.begin_connection(time(at)).expect("hello");
    let hello_execd = execd.begin_connection(time(at)).expect("hello");
    runtime
        .receive_frame(hello_execd, time(at))
        .expect("handshake");
    execd
        .receive_frame(hello_runtime, time(at))
        .expect("handshake");
    (runtime, execd)
}

/// Execd takes a balance answer of `held` for the pair and states its truth.
fn observe(execd: &mut HostService, file: &Path, instrument: &str, held: i64, at: i64) -> String {
    execd
        .reconcile_execution(
            ReconcileObservation {
                observation_id: format!("paper-reconcile:{ACCOUNT}:{instrument}:{at}"),
                account_id: ACCOUNT.to_owned(),
                instrument_id: InstrumentId::new(instrument).expect("instrument"),
                observed_at_ns: at,
                valid_until_ns: at + 15 * NS,
                position_qty: Some(Qty::new(held, 0).expect("qty")),
                orders: Vec::new(),
                scope: ObservationScope::OpenOrders,
            },
            time(at),
        )
        .expect("reconciled");
    db(file)
        .query_row(
            "SELECT state FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
            [ACCOUNT, instrument],
            |r| r.get(0),
        )
        .expect("a truth row")
}

/// An execd order joined with one of its fills: broker id, state, mode, submitted, side, qty,
/// price, filled.
type FillRow = (String, String, String, i64, String, i64, i64, i64);

#[test]
fn the_two_trades_land_in_both_ledgers_and_the_open_lot_is_managed_at_its_stop() {
    let state = fresh_state();
    let report = paper_adopt::adopt(&request(&state, false), T0).expect("adopted");
    assert!(!report.check);
    assert_eq!(report.opened_with, Some(100_000_000));
    assert_eq!(report.lots.len(), 2);
    assert!(
        report
            .lots
            .iter()
            .flat_map(|lot| &lot.orders)
            .all(|order| order.outcome == "ADOPTED")
    );
    assert_eq!(report.lots[0].managed, "CLOSED_NONE");
    assert_eq!(report.lots[1].managed, "WRITTEN");

    // execd: three orders FILLED under the venue's ids, their fills at the broker's instants.
    let execd = db(&state.execd.join("execution.sqlite"));
    let mut stmt = execd
        .prepare(
            "SELECT o.broker_order_id, o.state, o.execution_mode, o.submitted_at_ns, f.side, \
             f.qty_raw, f.price_raw, f.occurred_at_ns FROM orders o JOIN fills f ON f.order_id=o.order_id \
             WHERE o.account_id=?1 ORDER BY f.occurred_at_ns",
        )
        .expect("query");
    let rows: Vec<FillRow> = stmt
        .query_map([ACCOUNT], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("rows");
    let at = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    };
    assert_eq!(
        rows,
        vec![
            (
                "kis-paper:20261013:0000034922".into(),
                "FILLED".into(),
                "PAPER".into(),
                at("2026-10-13T14:22:05+09:00"),
                "BUY".into(),
                1,
                233_500,
                at("2026-10-13T14:22:05+09:00")
            ),
            (
                "kis-paper:20261013:0000034930".into(),
                "FILLED".into(),
                "PAPER".into(),
                at("2026-10-13T14:22:11+09:00"),
                "SELL".into(),
                1,
                233_000,
                at("2026-10-13T14:22:11+09:00")
            ),
            (
                "kis-paper:20261021:0000028937".into(),
                "FILLED".into(),
                "PAPER".into(),
                at("2026-10-21T12:42:48+09:00"),
                "BUY".into(),
                38,
                197_518,
                at("2026-10-21T12:43:08+09:00")
            ),
        ]
    );
    assert_eq!(
        count(&execd, "SELECT count(*) FROM execution_broker_submits"),
        0,
        "nothing was sent"
    );
    assert_eq!(
        count(&execd, "SELECT count(*) FROM execution_would_submits"),
        0
    );

    // The runtime's ledger: 068270 held 38 at 197,518, the round trip's loss realized.
    let execd_file = state.execd.join("execution.sqlite");
    let (mut runtime, mut execd_host) = reopen(&state, T0 + 60 * NS);
    let account = stock_execution::AccountKey::new(ACCOUNT, stock_domain::market::MarketId::Kr)
        .expect("account");
    let lots = runtime.open_lots(&account).expect("lots");
    assert_eq!(lots.len(), 1);
    assert_eq!(lots[0].instrument_id.as_str(), "068270");
    assert_eq!(lots[0].qty.raw(), 38);
    assert_eq!(lots[0].avg_cost.raw(), 197_518);
    let view = runtime
        .capital_view(&account, time(T0 + 60 * NS))
        .expect("view");
    assert_eq!(view.opening.raw(), 100_000_000);
    assert_eq!(view.hard_reserved.raw(), 0, "every reservation settled");
    // 005930: −500, buy fee ⌈233,500 × 0.0140527 %⌉ = 33, sell fee + 0.20 % tax ⌈32.74 + 466⌉ = 499.
    assert_eq!(view.realized_pnl.raw(), -500 - 33 - 499);

    // The runner's lot: HUMAN_MANUAL, 38 at 197,518, stop 184,000, no ladder — and it restores.
    let runner = runtime.runner_state().expect("runner state");
    assert_eq!(runner.positions.len(), 1);
    let lot = &runner.positions[0];
    assert_eq!(lot.state.pin().management_owner_strategy(), "HUMAN_MANUAL");
    assert_eq!(lot.state.qty().raw(), 38);
    assert_eq!(lot.state.avg_price().raw(), 197_518);
    assert_eq!(lot.state.stop().map(|p| p.raw()), Some(184_000));
    assert_eq!(lot.state.initial_stop().map(|p| p.raw()), Some(184_000));
    assert!(lot.state.ladder().rungs().is_empty());
    let ctx = packages::context(T0).expect("ctx");
    let active = runtime.active_set(&ctx).expect("active");
    let human = &active.members["HUMAN_MANUAL"].verified;
    let restored = ManageRuntime::restore(
        [human],
        ManageSnapshot {
            issued_seq: runner.issued_seq,
            lots: runner
                .positions
                .iter()
                .map(|p| LotSnapshot {
                    position_id: p.position_id.clone(),
                    account_id: p.account_id.clone(),
                    lot_id: p.lot_id.clone(),
                    state: p.state.clone(),
                    sidecar: p.sidecar.clone(),
                    applied_cursor: p.applied_cursor,
                })
                .collect(),
        },
    )
    .expect("the runner restores the lot");
    // OVERHAUL-1103 item 1: the adopted lot froze no entry ATR (no view at its entry) — the
    // runner's to freeze from the sessions before 10-21 (`runner/entry_atr.rs`).
    assert_eq!(
        restored
            .lots_without_entry_atr()
            .into_iter()
            .map(|(_, _, instrument, date)| (instrument, date.to_string()))
            .collect::<Vec<_>>(),
        [("068270".to_owned(), "2026-10-21".to_owned())]
    );
    // Every execution fact the lot owns is applied: the runner adds no fill to it again.
    let last = runtime
        .execution_events_after(0, 1_024)
        .expect("events")
        .into_iter()
        .filter(|e| e.instrument_id.as_str() == "068270")
        .map(|e| e.causal_seq)
        .max()
        .expect("068270 events");
    assert_eq!(lot.applied_cursor, last);

    // The broker's 38 matches; another figure is a divergence, never forced.
    assert_eq!(
        observe(&mut execd_host, &execd_file, "068270", 38, T0 + 61 * NS),
        "MATCHED"
    );
    assert_eq!(
        observe(&mut execd_host, &execd_file, "005930", 0, T0 + 62 * NS),
        "MATCHED"
    );
    assert_ne!(
        observe(&mut execd_host, &execd_file, "068270", 37, T0 + 63 * NS),
        "MATCHED"
    );
    // The broker answers 38 again before the second run.
    assert_eq!(
        observe(&mut execd_host, &execd_file, "068270", 38, T0 + 64 * NS),
        "MATCHED"
    );
    runtime
        .release_offline(time(T0 + 70 * NS))
        .expect("release");
    execd_host
        .release_offline(time(T0 + 70 * NS))
        .expect("release");
    drop((runtime, execd_host));

    // A second run finds everything and writes nothing.
    let before = footprint(&state);
    let again = paper_adopt::adopt(&request(&state, false), T0 + 120 * NS).expect("again");
    assert_eq!(again.opened_with, None);
    assert!(
        again
            .lots
            .iter()
            .flat_map(|lot| &lot.orders)
            .all(|order| order.outcome == "ALREADY_ADOPTED")
    );
    assert_eq!(again.lots[1].managed, "PRESENT");
    assert_eq!(footprint(&state), before);
}

#[test]
fn check_rehearses_on_a_copy_and_writes_nothing() {
    let state = fresh_state();
    let before = footprint(&state);
    let report = paper_adopt::adopt(&request(&state, true), T0).expect("rehearsed");
    assert!(report.check);
    assert_eq!(report.opened_with, Some(100_000_000));
    assert_eq!(report.lots[1].managed, "WRITTEN");
    assert_eq!(footprint(&state), before);
    let line = paper_adopt::render(&Ok(report)).expect("line");
    let line: serde_json::Value = serde_json::from_str(&line).expect("json");
    assert_eq!(line["verb"], "paper.adopt");
    assert_eq!(line["ok"], true);
}

#[test]
fn a_non_paper_account_is_refused_before_anything_opens() {
    let state = fresh_state();
    std::fs::write(
        &state.shadow,
        serde_json::json!({"paper": [], "live": [{"account_id": ACCOUNT}]}).to_string(),
    )
    .expect("shadow");
    let before = footprint(&state);
    let refused = paper_adopt::adopt(&request(&state, false), T0).expect_err("refused");
    assert_eq!(refused.code(), "NOT_PAPER_ACCOUNT");
    assert_eq!(footprint(&state), before);
}

#[test]
fn a_balance_answer_other_than_the_file_is_reported_and_nothing_adopted() {
    let state = fresh_state();
    // The running stack took a balance answer of 37 for the pair before it stopped.
    let (mut runtime, mut execd) = reopen(&state, T0 - 60 * NS);
    observe(
        &mut execd,
        &state.execd.join("execution.sqlite"),
        "068270",
        37,
        T0 - 60 * NS,
    );
    let at = time(T0 - 59 * NS);
    for frame in execd.replay(at).expect("replay") {
        if let Some(ack) = runtime.receive_frame(frame, at).expect("receive") {
            execd.receive_frame(ack, at).expect("ack");
        }
    }
    runtime
        .release_offline(time(T0 - 58 * NS))
        .expect("release");
    execd.release_offline(time(T0 - 58 * NS)).expect("release");
    drop((runtime, execd));
    let before = footprint(&state);
    let refused = paper_adopt::adopt(&request(&state, false), T0).expect_err("refused");
    assert_eq!(refused.code(), "BROKER_QTY_MISMATCH", "{refused}");
    assert!(refused.to_string().contains("holds 37"));
    assert_eq!(footprint(&state), before);
}
