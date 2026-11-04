//! Runner-source read models (`plan/UI.md` §16, `source.kind = "RUNTIME"`):
//! the Rust runner's state, read through [`read`] — never written.
//!
//! | model | route | built |
//! |---|---|---|
//! | `ui.runtime_auto.v1` | `/api/v1/runtime/auto?market=[&account=]` | every importer tick, per market; with `account=` on request ([`auto_named`]) |
//! | `ui.runtime_account.v1` | `/api/v1/runtime/account?market=[&account=]` | every tick, per market; with `account=` on request ([`account_named`]) |
//! | `ui.runtime_health.v1` | `/api/v1/runtime/system` | every tick |
//! | `ui.runtime_holding_events.v1` | `/api/v1/runtime/holding-events?market=` | request time ([`holding_events`]) |
//! | `ui.alert_feed.v1` | `/api/v1/runtime/alert-feed?market=` | request time ([`alert_feed`] — the desk alert centre's state transitions, DESK-1018 C4) |
//! | `ui.lists.v1` | `/api/v1/lists?market=` | request time ([`lists`] — the owner's interest list, the runner's watch and candidate lists and today's moves between them in one read, DESK-1018 C9) |
//! | `ui.runtime_gates.v1` | `/api/v1/runtime/gates?market=` | request time ([`gates`] — the runner's gate preview verdicts on its A·B candidates' day rows, `candidate_day.gate_*`, FIX-1025 E9) |
//! | `ui.runtime_paper.v1` · `ui.runtime_paper_accounts.v1` | `/api/v1/runtime/paper?market=&account=` · `/api/v1/runtime/paper-accounts` | request time ([`paper`]) |
//! | `ui.runtime_live_accounts.v1` | `/api/v1/runtime/live-accounts` | request time ([`live`] — the declared live accounts and the live execd's status: ON, the six ON prerequisites, the venue) |
//! | `ui.runtime_live_book.v1` | `/api/v1/runtime/live-book?account=` | request time ([`live_book`] — one live account's holdings by lot with each lot's book, its execd's orders and fills, Toss's side of each, the backup stops, the runner's P&L; where the two sides disagree, both) |
//! | `ui.runtime_lane.v1` · `ui.runtime_candidate.v1` · `ui.runtime_position.v1` | request time | [`lane`], [`candidate`], [`position`] |
//! | `ui.runtime_portfolio.v1` | `/api/v1/runtime/portfolio?market=[&account=]` | request time ([`portfolio`]) |
//!
//! Nothing here computes a price, a P&L, a score or a verdict: the current
//! mark, the distances, the unrealized P&L and the NAV are the runner's own
//! display valuation (generation 10, projected by [`display`]); a value the
//! runner does not persist is a `gaps[]` entry, and a section whose source
//! could not be read is `null` with its reason (never an empty list or a 0).
//! Capital is per market: a market model carries that market's account rows
//! only — by default its paper account (the first declared `paper` account
//! of the market; there is no Shadow account, 정민님 2026-10-21); `accounts[]`
//! lists the market's declared order accounts (every account of the market
//! when the deployment declares none) with the venue its stored facts state
//! ([`RuntimeRead::venue`]), and `account=` selects another (e.g. a live
//! account).

pub mod account_pnl;
pub mod ai_measure;
pub mod ai_selection;
pub mod ai_spend;
pub mod alert_feed;
pub mod broker_book;
pub mod capital;
pub mod display;
pub mod evidence;
pub mod fill_pnl;
pub mod focus;
pub mod gate;
pub mod gates;
pub mod holding_events;
pub mod ledger;
pub mod lists;
pub mod live;
pub mod live_book;
pub mod paper;
pub mod pipeline;
pub mod pnl;
pub mod portfolio;
pub mod portfolio_risk;
pub mod read;
pub mod scenario_board;
pub mod strategies;
pub mod truth;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{Map, Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::candidate::CandidateTerminalReason;
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;

use self::read::{
    Candidate, DbFile, Doc, ExecFacts, HealthDocs, InstrumentMap, Position, RuntimeFacts, decimal,
    fixed,
};
use super::blank;
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::models::ModelOutput;
use crate::composition::manage::{ManageMemory, ZoneBandView};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{kst_text_or_raw, rfc3339_micros};
use stock_domain::sqlite::{EXECUTION_SCHEMA_VERSION, RUNTIME_SCHEMA_VERSION};
use stock_runtime::no_trade::NoTradeReason;

/// `source.kind` of every model in this module.
pub const SOURCE_KIND: &str = "RUNTIME";
/// `ui.runtime_auto.v1`.
pub const RUNTIME_AUTO: &str = "ui.runtime_auto.v1";
/// `ui.runtime_account.v1`.
pub const RUNTIME_ACCOUNT: &str = "ui.runtime_account.v1";
/// `ui.runtime_health.v1`.
pub const RUNTIME_HEALTH: &str = "ui.runtime_health.v1";
/// `ui.runtime_lane.v1`.
pub const RUNTIME_LANE: &str = "ui.runtime_lane.v1";
/// `ui.runtime_candidate.v1`.
pub const RUNTIME_CANDIDATE: &str = "ui.runtime_candidate.v1";
/// `ui.runtime_position.v1`.
pub const RUNTIME_POSITION: &str = "ui.runtime_position.v1";

/// The two markets, in page order.
pub const MARKETS: [&str; 2] = ["KR", "US"];
/// Rows of a published list (`waiting`, `observing`): past it the list is cut
/// and says so.
pub const LIST_CAP: usize = 200;
/// What `ui.runtime_auto.v1` carries of a waiting or observing candidate — these keys, each with
/// its `<key>_blank_reason`, and the row's `blank_reason` ([`list_row`]): who it is, its lane and
/// the runner's distance to its lines, all the 자동매매 page reads of a row (DESK-1101-RUN P0-9:
/// the US model was 1,046,842 B, cut by the 1 MiB envelope and rebuilt and serialized each runner
/// tick for a count and the nearest entry). The rest of a row is read on request: the candidate
/// drawer (`ui.runtime_candidate.v1`, [`candidate`]) and the lane (`ui.runtime_lane.v1`, [`lane`]).
pub const AUTO_CANDIDATE_KEYS: [&str; 8] = [
    "candidate_id",
    "instrument_id",
    "market",
    "symbol",
    "name",
    "state",
    "entry_state",
    "distance",
];
/// What `ui.runtime_auto.v1` carries of a lot ([`list_row`]): who it is and whether it holds
/// shares. Its valuation, thesis, management, zone and lines are the position drawer's
/// (`ui.runtime_position.v1`, [`position`]) and the portfolio's, read on request.
pub const AUTO_POSITION_KEYS: [&str; 9] = [
    "position_id",
    "account_id",
    "lot_id",
    "instrument_id",
    "symbol",
    "name",
    "qty",
    "held",
    "not_held_reason",
];
/// Timeline rows.
pub const TIMELINE_CAP: usize = 100;
/// `fills` rows of the account model.
pub const ACCOUNT_FILLS: usize = 100;
/// `orders` rows of the account model.
pub const ACCOUNT_ORDERS: usize = 50;
/// Largest page of a request-time list.
pub const PAGE_MAX: usize = 200;

/// Candidate states, in `CandidateState` order (`stock-domain/src/candidate.rs`).
pub const CANDIDATE_STATES: [&str; 4] = ["DISCOVERED", "OBSERVING", "SCENARIO_READY", "CLOSED"];
/// The contract strings of a closed list, in its declared order — read from the owning enum's
/// `ALL` and `code()`, so the surface keeps no copy of its own (reason registry design §5: one
/// definition per list; the two hand-written copies here and in `attribution` are gone).
macro_rules! contract_codes {
    ($list:ty) => {{
        const N: usize = <$list>::ALL.len();
        let mut out = [""; N];
        let mut i = 0;
        while i < N {
            out[i] = <$list>::ALL[i].code();
            i += 1;
        }
        out
    }};
}

/// Entry states, in `EntryState` order (`stock-domain/src/entry.rs`).
pub const ENTRY_STATES: [&str; EntryState::ALL.len()] = contract_codes!(EntryState);
/// Terminal reasons, in `CandidateTerminalReason` order.
pub const TERMINAL_REASONS: [&str; CandidateTerminalReason::ALL.len()] =
    contract_codes!(CandidateTerminalReason);
/// No-trade reasons, in IMP-70 §15 order (`NoTradeReason::ALL`, the `no_trade_reason` CHECK).
pub const NO_TRADE_REASONS: [&str; NoTradeReason::ALL.len()] = contract_codes!(NoTradeReason);

const NANOS_PER_MICRO: i64 = 1_000;

/// ns since the epoch → RFC 3339 UTC.
fn at_ns(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(NANOS_PER_MICRO))
}

/// [`at_ns`] for a reason sentence: the stored value itself when it is no instant (SB-62).
fn at_text(ns: i64) -> String {
    at_ns(ns).unwrap_or_else(|| format!("변환할 수 없는 시각 값 {ns}ns"))
}

fn at_value(ns: Option<i64>) -> Value {
    ns.and_then(at_ns).map_or(Value::Null, Value::String)
}

fn market_id(market: &str) -> Option<MarketId> {
    match market {
        "KR" => Some(MarketId::Kr),
        "US" => Some(MarketId::Us),
        _ => None,
    }
}

/// The market-local date of `ns` (`YYYY-MM-DD`).
pub fn local_date(market: &str, ns: i64) -> Option<String> {
    let market = market_id(market)?;
    Some(
        local_datetime(ns, market_tz(market))
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// The session date a daily bar's timestamp labels (`YYYY-MM-DD`): its UTC
/// date — how the runner's own grade reads an as-of bar
/// (`composition/derive_grade.rs` `day_of`), and the same date for an instant
/// inside the KR or US regular session.
pub fn session_date(ns: i64) -> String {
    chrono::DateTime::from_timestamp_nanos(ns)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

/// What `stock-surface serve` was told to read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeConfig {
    /// `--runtime-state` directories.
    pub state_dirs: Vec<PathBuf>,
    /// `--shadow-config` files.
    pub shadow_configs: Vec<PathBuf>,
}

impl RuntimeConfig {
    /// Whether a Rust deployment was named at all.
    pub fn configured(&self) -> bool {
        !self.state_dirs.is_empty()
    }
}

/// One state directory as a poll found it.
#[derive(Debug)]
pub struct Deployment {
    /// The directory.
    pub state_dir: PathBuf,
    /// `runtime.sqlite`.
    pub runtime: DbFile,
    /// `execution.sqlite`.
    pub execution: DbFile,
    /// `runtime.sqlite` facts (when it opened at its generation and was read).
    pub facts: Option<RuntimeFacts>,
    /// `execution.sqlite` facts.
    pub exec: Option<ExecFacts>,
    /// Each read fill's candidate, by order id ([`read::fill_candidates`]); empty while either
    /// store is unread.
    pub fill_candidates: read::FillCandidates,
    /// What the runner's ledger states of the fills an account answer carries — a sell's
    /// realized P&L, a restated price and fee ([`fill_pnl::FillLedger`]).
    pub fill_ledger: fill_pnl::FillLedger,
    /// Each account's realized set — the P&L page's own replay, read once per poll
    /// ([`account_pnl::ledger_realized`]) for the answers' `pnl` block — by account id; empty
    /// while `runtime.sqlite` is unread.
    pub realized: BTreeMap<String, account_pnl::LedgerRealized>,
    /// Published health documents.
    pub health: HealthDocs,
}

impl Deployment {
    /// The markets of its accounts (empty while unknown).
    pub fn markets(&self) -> Vec<String> {
        self.facts
            .as_ref()
            .map(|facts| {
                facts
                    .accounts
                    .iter()
                    .map(|account| account.market.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default()
    }
}

thread_local! {
    /// Where this thread's runner reads spent their time while it collects ([`collect_read_parts`]),
    /// by step. Observation only.
    static READ_PARTS: std::cell::RefCell<Option<Vec<(&'static str, std::time::Duration)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Starts collecting where this thread's runner reads ([`read_deployment`]) spend their time, by
/// step; [`take_read_parts`] ends it (the importer's traced tick notes them, `runtime_read_ms`).
/// Observation only.
pub(crate) fn collect_read_parts() {
    READ_PARTS.with(|parts| *parts.borrow_mut() = Some(Vec::new()));
}

/// The steps collected since [`collect_read_parts`], each step's time summed over the
/// deployments; collecting ends.
pub(crate) fn take_read_parts() -> Vec<(&'static str, std::time::Duration)> {
    READ_PARTS.with(|parts| parts.borrow_mut().take().unwrap_or_default())
}

/// Adds the time since `since` to `step` while this thread collects; restarts `since`.
fn read_part(step: &'static str, since: &mut std::time::Instant) {
    let now = std::time::Instant::now();
    let took = now.saturating_duration_since(*since);
    *since = now;
    READ_PARTS.with(|parts| {
        if let Some(parts) = parts.borrow_mut().as_mut() {
            match parts.iter_mut().find(|(name, _)| *name == step) {
                Some((_, sum)) => *sum += took,
                None => parts.push((step, took)),
            }
        }
    });
}

/// Reads one directory's databases (a failed read is the file's status); `sessions` = each
/// market's session today ([`account_pnl::session_today`]). `kept` = the `runtime.sqlite` facts
/// of the last read, standing because that store committed nothing but rows the read restates
/// (and `alerts`) since ([`Reread::Execution`]): only its heartbeat, lease, tick mark and alerts
/// are read again; everything else is read as always.
fn read_deployment(
    state_dir: &std::path::Path,
    now_ns: i64,
    sessions: &BTreeMap<&str, Result<chrono::NaiveDate, String>>,
    kept: Option<read::RuntimeFacts>,
) -> Deployment {
    let mut since = std::time::Instant::now();
    let restating = kept.is_some();
    let (mut runtime, runtime_conn) =
        read::open_checked(state_dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
    let facts = runtime_conn.as_ref().and_then(|conn| {
        let read = match kept {
            // The rows `runtime.sqlite` restates (`change_gate::RUNTIME_RESTATED`) and `alerts`.
            Some(mut facts) => {
                read::liveness(conn, read::RUNTIME_DB).and_then(|(heartbeat, lease)| {
                    facts.heartbeat = heartbeat;
                    facts.lease = lease;
                    facts.tick_at_ns = read::tick_mark(conn)?;
                    facts.alerts = read::alerts(conn)?;
                    read::restate_order_readings(conn, &mut facts);
                    Ok(facts)
                })
            }
            None => read::runtime_facts(conn, now_ns),
        };
        match read {
            Ok(facts) => Some(facts),
            Err(error) => {
                runtime.status = SourceStatus::Unreadable;
                runtime.reason = Some(format!("{} 읽기 실패 — {error}", read::RUNTIME_DB));
                None
            }
        }
    });
    read_part(if restating { "restate" } else { "facts" }, &mut since);
    let (mut execution, execution_conn) =
        read::open_checked(state_dir, read::EXECUTION_DB, EXECUTION_SCHEMA_VERSION);
    let exec = execution_conn
        .as_ref()
        .and_then(|conn| match read::exec_facts(conn) {
            Ok(facts) => Some(facts),
            Err(error) => {
                execution.status = SourceStatus::Unreadable;
                execution.reason = Some(format!("{} 읽기 실패 — {error}", read::EXECUTION_DB));
                None
            }
        });
    read_part("exec", &mut since);
    let fill_candidates = match (&runtime_conn, &execution_conn, &exec) {
        (Some(runtime), Some(execution), Some(exec)) => {
            read::fill_candidates(runtime, execution, &exec.fills)
        }
        _ => read::FillCandidates::new(),
    };
    read_part("fill_candidates", &mut since);
    let fill_ledger = match (&runtime_conn, &exec) {
        (Some(conn), Some(exec)) => fill_pnl::FillLedger::read(conn, &exec.fills, ACCOUNT_FILLS),
        _ => fill_pnl::FillLedger::unread(runtime.reason.clone().unwrap_or_else(|| {
            format!("{}을 열지 못함", read::db_text(read::RUNTIME_DB))
        })),
    };
    read_part("fill_ledger", &mut since);
    // Each order's plan purpose, from the runner's own request (`execution_intents`), in one
    // query: what the order book says an order was for.
    let mut exec = exec;
    if let Some(exec) = exec.as_mut() {
        let ids = exec
            .orders
            .iter()
            .filter_map(|(_, row)| row.get("intent_id").and_then(Value::as_str));
        let unopened = || {
            runtime
                .reason
                .clone()
                .unwrap_or_else(|| format!("{}을 열지 못함", read::db_text(read::RUNTIME_DB)))
        };
        let (purposes, error) = match &runtime_conn {
            Some(conn) => match read::plan_purposes(conn, ids) {
                Ok(purposes) => (purposes, None),
                Err(error) => (BTreeMap::new(), Some(error.to_string())),
            },
            None => (BTreeMap::new(), Some(unopened())),
        };
        for (_, row) in &mut exec.orders {
            read::put_purpose(row, &purposes, error.as_deref());
        }
    }
    read_part("purposes", &mut since);
    let realized = match (&runtime_conn, &facts) {
        (Some(conn), Some(facts)) => facts
            .accounts
            .iter()
            .map(|account| {
                let session = sessions
                    .get(account.market.as_str())
                    .cloned()
                    .unwrap_or_else(|| Err(format!("시장 {} 의 달력 없음", account.market)));
                let set = account_pnl::ledger_realized(
                    conn,
                    execution_conn.as_ref().filter(|_| exec.is_some()),
                    state_dir,
                    account,
                    session,
                    now_ns,
                );
                (account.account_id.clone(), set)
            })
            .collect(),
        _ => BTreeMap::new(),
    };
    read_part("realized", &mut since);
    let health = HealthDocs::read(state_dir);
    read_part("health", &mut since);
    Deployment {
        state_dir: state_dir.to_path_buf(),
        runtime,
        execution,
        facts,
        exec,
        fill_candidates,
        fill_ledger,
        realized,
        health,
    }
}

/// How much of one deployment a tick reads again, by what its change gate saw commit to its
/// stores since the last read (`materializer` "# Change gate", `change_gate::WalWatch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reread {
    /// Both stores committed only rows the read restates or does not read
    /// (`change_gate::Profile`: the runtime's heartbeat and tick mark, the writer leases, the IPC
    /// session, an `execution.sqlite` table the read does not read): the last read's facts stand;
    /// the heartbeat, the tick mark, the leases and the health documents are read again.
    Liveness,
    /// [`Reread::Liveness`], and `runtime.sqlite` committed `alerts` rows: those are read again.
    Alerts,
    /// `execution.sqlite` committed rows the read reads, `runtime.sqlite` only rows of the two
    /// above: the `runtime.sqlite` facts stand (its heartbeat, lease, tick mark and alerts read
    /// again), everything else is read.
    Execution,
    /// Read whole, as [`RuntimeRead::poll`].
    Whole,
}

/// [`Reread::Liveness`] of `kept`: its heartbeat, tick mark, leases and health documents read
/// again — and its alerts when `alerts` —, the rest standing. `false` when a store that was read
/// no longer opens at its generation or a row read fails, or when a store's last read was
/// refused for another reason than a missing file — the caller reads the deployment whole, which
/// states why.
fn restate(kept: &mut Deployment, alerts: bool) -> bool {
    let missing = |db: &read::DbFile| db.status == SourceStatus::Missing;
    if (kept.facts.is_none() && !missing(&kept.runtime))
        || (kept.exec.is_none() && !missing(&kept.execution))
    {
        return false;
    }
    let mut runtime = None;
    if kept.facts.is_some() {
        let (db, conn) =
            read::open_checked(&kept.state_dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
        let Some(conn) = conn else {
            return false;
        };
        let restated = || -> rusqlite::Result<_> {
            let (heartbeat, lease) = read::liveness(&conn, read::RUNTIME_DB)?;
            let tick_at_ns = read::tick_mark(&conn)?;
            let alerts = if alerts {
                Some(read::alerts(&conn)?)
            } else {
                None
            };
            Ok((heartbeat, lease, tick_at_ns, alerts))
        };
        let Ok(rows) = restated() else {
            return false;
        };
        runtime = Some((db, rows, conn));
    }
    let mut execution = None;
    if kept.exec.is_some() {
        let (db, conn) = read::open_checked(
            &kept.state_dir,
            read::EXECUTION_DB,
            EXECUTION_SCHEMA_VERSION,
        );
        let Some(Ok((_, lease))) = conn.map(|conn| read::liveness(&conn, read::EXECUTION_DB))
        else {
            return false;
        };
        execution = Some((db, lease));
    }
    if let (Some((db, (heartbeat, lease, tick_at_ns, alerts), conn)), Some(facts)) =
        (runtime, kept.facts.as_mut())
    {
        kept.runtime = db;
        facts.heartbeat = heartbeat;
        facts.lease = lease;
        facts.tick_at_ns = tick_at_ns;
        if let Some(alerts) = alerts {
            facts.alerts = alerts;
        }
        read::restate_order_readings(&conn, facts);
    }
    if let (Some((db, lease)), Some(exec)) = (execution, kept.exec.as_mut()) {
        kept.execution = db;
        exec.lease = lease;
    }
    kept.health = HealthDocs::read(&kept.state_dir);
    true
}

/// `venue_kind` of a stored `execution_mode`: `SHADOW` the runner's virtual
/// book, `PAPER` the KIS paper (모의투자) venue, the other `ExecutionMode`
/// codes as themselves; any other string is `UNKNOWN` (shown with the raw
/// mode, never read as one of the known kinds).
pub fn venue_kind(execution_mode: &str) -> &'static str {
    match execution_mode {
        "SHADOW" => "SHADOW",
        "PAPER" => "KIS_PAPER",
        "REPLAY" => "REPLAY",
        "LIVE_DRY_RUN" => "LIVE_DRY_RUN",
        "LIMITED_LIVE" => "LIMITED_LIVE",
        "PRODUCTION_LIVE" => "PRODUCTION_LIVE",
        _ => "UNKNOWN",
    }
}

/// What an account trades through, as far as the stored facts say
/// ([`RuntimeRead::venue`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Venue {
    /// [`venue_kind`] of the mode, or `UNKNOWN`.
    pub kind: &'static str,
    /// The stored mode string (`null` when the facts do not settle one).
    pub execution_mode: Option<String>,
    /// `ORDERS` (the account's own orders) or `RUNTIME_HEARTBEAT`.
    pub source: Option<&'static str>,
    /// Why the kind is `UNKNOWN`.
    pub reason: Option<String>,
}

impl Venue {
    fn stated(mode: &str, source: &'static str) -> Venue {
        let kind = venue_kind(mode);
        Venue {
            kind,
            execution_mode: Some(mode.to_string()),
            source: Some(source),
            reason: (kind == "UNKNOWN").then(|| format!("알 수 없는 실행 모드 '{mode}'")),
        }
    }

    fn unknown(reason: String) -> Venue {
        Venue {
            kind: "UNKNOWN",
            execution_mode: None,
            source: None,
            reason: Some(reason),
        }
    }
}

/// What an account's venue is judged on ([`judge_venue`]): the poll's
/// ([`RuntimeRead::venue`]).
pub(crate) struct VenueEvidence<'a> {
    /// The account's market (`execution_accounts.market`).
    pub market: &'a str,
    /// The `execution_mode` of the account's own orders.
    pub order_modes: BTreeSet<&'a str>,
    /// The deployment's runner heartbeat mode.
    pub heartbeat: Option<&'a str>,
    /// The deployment's accounts of the market the shadow config does not
    /// declare paper.
    pub siblings: usize,
    /// The account's `shadow_config.v1` `paper[]` declaration.
    pub paper: Option<&'a read::PaperDecl>,
    /// The account is a `shadow_config.v1` `live[]` declaration: its orders are its own execd's
    /// (`live-execd`), not in the book these modes were read from.
    pub live: bool,
}

/// The rule [`RuntimeRead::venue`] states, over its evidence.
pub(crate) fn judge_venue(evidence: &VenueEvidence<'_>) -> Venue {
    let VenueEvidence {
        market,
        order_modes: modes,
        heartbeat,
        siblings,
        paper,
        live,
    } = evidence;
    let (heartbeat, siblings, paper) = (*heartbeat, *siblings, *paper);
    // A declared live account trades `LIMITED_LIVE` (STAGE-BOUNDARIES §9-1, the planner's mode for
    // a live account) by its declaration; an order of another mode in this book contradicts it.
    if *live {
        return match modes.iter().find(|mode| **mode != "LIMITED_LIVE") {
            Some(other) => Venue::unknown(format!(
                "배포 설정은 이 계좌를 실거래로 선언했으나 이 계좌 주문의 실행 모드는 {other}"
            )),
            None => Venue::stated("LIMITED_LIVE", "SHADOW_CONFIG"),
        };
    }
    if let Some(decl) = paper
        && decl.market.as_deref().is_some_and(|m| m != *market)
    {
        return Venue::unknown(format!(
            "배포 설정의 모의 계좌 선언 시장 {} 와 이 계좌의 시장 {market} 가 다름",
            decl.market.as_deref().unwrap_or_default(),
        ));
    }
    let attributable = heartbeat.filter(|_| siblings == 1 && paper.is_none());
    let mut ordered = modes.iter();
    match (ordered.next(), ordered.next(), attributable) {
        (Some(_), Some(_), _) => Venue::unknown(format!(
            "이 계좌 주문의 실행 모드가 섞임 — {}",
            modes.iter().copied().collect::<Vec<_>>().join(", ")
        )),
        (Some(order), None, Some(beat)) if *order != beat => Venue::unknown(format!(
            "이 계좌 주문의 실행 모드 {order} 와 러너 heartbeat 의 {beat} 가 다름"
        )),
        (Some(order), None, _) if paper.is_some() && *order != "PAPER" => Venue::unknown(format!(
            "배포 설정은 이 계좌를 모의 계좌로 선언했으나 이 계좌 주문의 실행 모드는 {order}"
        )),
        (Some(order), None, _) => Venue::stated(order, "ORDERS"),
        (None, _, _) if paper.is_some() => Venue::stated("PAPER", "SHADOW_CONFIG"),
        (None, _, Some(beat)) => Venue::stated(beat, "RUNTIME_HEARTBEAT"),
        (None, _, None) => Venue::unknown(match heartbeat {
            Some(_) => format!(
                "한 배포에 이 시장 계좌가 {siblings}개 — 러너 heartbeat 의 실행 모드를 이 계좌에 귀속할 수 없고 이 계좌의 주문 기록 없음"
            ),
            None => "이 계좌의 주문 기록도 러너 heartbeat 도 없음".to_string(),
        }),
    }
}

/// One poll of every configured deployment.
#[derive(Debug)]
pub struct RuntimeRead {
    /// What was configured.
    pub config: RuntimeConfig,
    /// `instrument → market` from the shadow configs.
    pub instruments: InstrumentMap,
    /// Each state directory.
    pub deployments: Vec<Deployment>,
    /// When the poll ran, µs.
    pub now_us: i64,
}

impl RuntimeRead {
    /// Reads everything the published models need.
    pub fn poll(config: &RuntimeConfig, now_us: i64) -> RuntimeRead {
        let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
        // Each market's session today on the deployment's calendar, once per poll (the `pnl`
        // block's today figures are of it).
        let sessions: BTreeMap<&str, Result<chrono::NaiveDate, String>> = MARKETS
            .iter()
            .map(|market| (*market, account_pnl::session_today(config, market, now_ns)))
            .collect();
        RuntimeRead {
            config: config.clone(),
            instruments: InstrumentMap::load_cached(&config.shadow_configs),
            deployments: config
                .state_dirs
                .iter()
                .map(|dir| read_deployment(dir, now_ns, &sessions, None))
                .collect(),
            now_us,
        }
    }

    /// [`RuntimeRead::poll`] that keeps of `kept` (the last read) what `plan` says stands, one
    /// [`Reread`] per state directory in order: the importer tick's change gate
    /// (`materializer` "# Change gate"). A `kept` of other directories, or a `plan` of another
    /// length, is read whole. Returns the read and, per directory, what was read — a
    /// [`Reread::Liveness`] whose restatement could not be made is an [`Reread::Execution`].
    pub fn poll_reusing(
        config: &RuntimeConfig,
        now_us: i64,
        kept: Option<RuntimeRead>,
        plan: &[Reread],
    ) -> (RuntimeRead, Vec<Reread>) {
        let Some(kept) = kept.filter(|kept| {
            plan.len() == config.state_dirs.len()
                && kept.deployments.len() == config.state_dirs.len()
                && kept
                    .deployments
                    .iter()
                    .zip(&config.state_dirs)
                    .all(|(deployment, dir)| deployment.state_dir == *dir)
        }) else {
            let whole = vec![Reread::Whole; config.state_dirs.len()];
            return (RuntimeRead::poll(config, now_us), whole);
        };
        let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
        let sessions: BTreeMap<&str, Result<chrono::NaiveDate, String>> = MARKETS
            .iter()
            .map(|market| (*market, account_pnl::session_today(config, market, now_ns)))
            .collect();
        let mut done = Vec::with_capacity(plan.len());
        let deployments = kept
            .deployments
            .into_iter()
            .zip(plan)
            .map(|(mut deployment, reread)| match reread {
                Reread::Liveness | Reread::Alerts
                    if restate(&mut deployment, *reread == Reread::Alerts) =>
                {
                    done.push(*reread);
                    deployment
                }
                // A restatement that could not be made reads the rest as an `execution.sqlite`
                // move would (the runtime store committed only rows it restates).
                Reread::Execution | Reread::Liveness | Reread::Alerts => {
                    done.push(Reread::Execution);
                    let facts = deployment.facts.take();
                    read_deployment(&deployment.state_dir, now_ns, &sessions, facts)
                }
                Reread::Whole => {
                    done.push(Reread::Whole);
                    read_deployment(&deployment.state_dir, now_ns, &sessions, None)
                }
            })
            .collect();
        let read = RuntimeRead {
            config: config.clone(),
            instruments: InstrumentMap::load_cached(&config.shadow_configs),
            deployments,
            now_us,
        };
        (read, done)
    }

    pub(crate) fn now_ns(&self) -> i64 {
        self.now_us.saturating_mul(NANOS_PER_MICRO)
    }

    /// `source.files[]`: every database, shadow config and health document.
    pub fn files(&self) -> Vec<SourceFile> {
        let mut files = Vec::new();
        for (path, status, reason) in &self.instruments.files {
            files.push(SourceFile {
                name: "shadow_config",
                path: path.display().to_string(),
                mtime: None,
                status: *status,
                blank_reason: reason.clone(),
            });
        }
        for deployment in &self.deployments {
            for (name, db) in [
                ("runtime_db", &deployment.runtime),
                ("execution_db", &deployment.execution),
            ] {
                files.push(SourceFile {
                    name,
                    path: db.path.display().to_string(),
                    mtime: None,
                    status: db.status,
                    blank_reason: db.reason.clone(),
                });
            }
            let health = crate::supervisor::health::directory(&deployment.state_dir);
            let (status, reason) = doc_status(&deployment.health.stockctl);
            files.push(SourceFile {
                name: "health_stockctl",
                path: health.join("stockctl.json").display().to_string(),
                mtime: None,
                status,
                blank_reason: reason,
            });
            for (stem, doc) in &deployment.health.children {
                let (status, reason) = doc_status(doc);
                files.push(SourceFile {
                    name: "health_service",
                    path: health.join(format!("{stem}.json")).display().to_string(),
                    mtime: None,
                    status,
                    blank_reason: reason,
                });
            }
        }
        files
    }

    /// Every account of `market` in a readable deployment, with the deployment
    /// holding it, in deployment then `account_id` order.
    fn market_accounts(&self, market: &str) -> Vec<(usize, &read::Account)> {
        self.deployments
            .iter()
            .enumerate()
            .filter_map(|(index, deployment)| deployment.facts.as_ref().map(|facts| (index, facts)))
            .flat_map(|(index, facts)| {
                facts
                    .accounts
                    .iter()
                    .filter(|a| a.market == market)
                    .map(move |a| (index, a))
            })
            .collect()
    }

    /// What the stored facts say `account` trades through ([`Venue`]).
    ///
    /// `execution_accounts` has no mode column, so the evidence is, in order:
    /// the `execution_mode` of the account's own orders in `execution.sqlite`
    /// (the newest [`read::ROW_CAP`]), then the deployment's
    /// `runtime_heartbeat` mode — the latter only when the deployment holds
    /// no other account of the market (a Shadow boot holds one account per
    /// market and refuses any mode but `SHADOW`, `shadow_config.rs`), since a
    /// process-wide mode cannot be pinned on one of two accounts. A paper
    /// account the deployment's `shadow_config.v1` declares (`paper[]`, the
    /// account beside the market's Shadow account in the same runtime) is
    /// `PAPER` by that declaration until its orders say otherwise
    /// (`SHADOW_CONFIG`; an order of another mode contradicts it), and it is
    /// not counted against the heartbeat's attribution — the process mode is
    /// the Shadow book's. A live account the declaration names (`live[]`) is
    /// `LIMITED_LIVE` by that declaration in the same way (its orders are its
    /// own execd's, `super::runtime::live_book`), and is not counted either. Mixed or contradicting modes, or no evidence, are
    /// `UNKNOWN` with the reason — never a guess from the account's name.
    pub fn venue(&self, index: usize, account: &read::Account) -> Venue {
        let deployment = &self.deployments[index];
        let mut modes: BTreeSet<&str> = BTreeSet::new();
        if let Some(exec) = &deployment.exec {
            for (owner, row) in &exec.orders {
                if *owner == account.account_id
                    && let Some(mode) = row.get("execution_mode").and_then(Value::as_str)
                {
                    modes.insert(mode);
                }
            }
        }
        // Declared paper and live accounts are not the Shadow book's siblings: their venue is their
        // declaration's, so the heartbeat's mode stays attributable to the Shadow account.
        let declared = |a: &read::Account| {
            self.instruments.paper_decl(&a.account_id).is_some()
                || self.instruments.is_live(&a.account_id)
        };
        let siblings = deployment.facts.as_ref().map_or(0, |facts| {
            facts
                .accounts
                .iter()
                .filter(|a| a.market == account.market && !declared(a))
                .count()
        });
        let heartbeat = deployment
            .facts
            .as_ref()
            .and_then(|facts| facts.heartbeat.as_ref())
            .map(|h| h.execution_mode.as_str());
        judge_venue(&VenueEvidence {
            market: &account.market,
            order_modes: modes,
            heartbeat,
            siblings,
            paper: self.instruments.paper_decl(&account.account_id),
            live: self.instruments.is_live(&account.account_id),
        })
    }

    /// The account a market model shows, and the deployment holding it, or
    /// why there is none.
    ///
    /// `named` = the request's `account=` (that account of `market`, or why
    /// not). Without it the market's paper account (정민님 2026-10-21 — no
    /// Shadow account): the first `paper` account the deployment declares for
    /// the market ([`InstrumentMap::paper`] order) that a deployment holds;
    /// with no paper declaration, the market's only account that is not a
    /// declared live one (a deployment that declares nothing reads its one
    /// account as it always did). Several undeclared accounts never refuse the
    /// model, they leave the choice to `account=`.
    pub fn select_account(
        &self,
        market: &str,
        named: Option<&str>,
    ) -> Result<(usize, &read::Account), String> {
        let found = self.market_accounts(market);
        if let Some(id) = named {
            return found
                .into_iter()
                .find(|(_, a)| a.account_id == id)
                .ok_or_else(|| format!("{} 계좌 {id} 없음", market_word(market)));
        }
        let paper = self.instruments.paper.iter().find_map(|decl| {
            found
                .iter()
                .copied()
                .find(|(_, a)| a.account_id == decl.account_id)
        });
        if let Some(paper) = paper {
            return Ok(paper);
        }
        let listed = |rows: &[(usize, &read::Account)]| {
            rows.iter()
                .map(|(index, a)| format!("{}({})", a.account_id, self.venue(*index, a).kind))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let undeclared: Vec<(usize, &read::Account)> = found
            .iter()
            .copied()
            .filter(|(_, a)| !self.instruments.is_live(&a.account_id))
            .collect();
        match undeclared.as_slice() {
            [one] => Ok(*one),
            [] if found.is_empty() => Err(format!(
                "{} 모의 계좌가 열린 러너 배포 없음",
                market_word(market)
            )),
            [] => Err(format!(
                "{} 모의 계좌 없음 — 이 시장 계좌는 실거래 {} 뿐, account= 로 지정",
                market_word(market),
                listed(&found)
            )),
            _ => Err(format!(
                "{} 모의 계좌를 정할 수 없음 — 배포 설정에 모의 선언 없음, 계좌 {}; account= 로 지정",
                market_word(market),
                listed(&found)
            )),
        }
    }

    /// The market's default (paper) account ([`RuntimeRead::select_account`]).
    fn account_of(&self, market: &str) -> Result<(usize, &read::Account), String> {
        self.select_account(market, None)
    }

    /// `accounts[]` of a market model: the declared order accounts of
    /// `market` (`paper` · `live` — a retired Shadow account's rows stay in the
    /// runtime's tables and are not listed), or every account of the market
    /// when the deployment declares none, with what the stored facts say it
    /// trades through.
    fn accounts_json(&self, market: &str) -> Value {
        let found = self.market_accounts(market);
        let declared = |a: &read::Account| {
            self.instruments.paper_decl(&a.account_id).is_some()
                || self.instruments.is_live(&a.account_id)
        };
        let any_declared = found.iter().any(|(_, a)| declared(a));
        Value::Array(
            found
                .into_iter()
                .filter(|(_, a)| !any_declared || declared(a))
                .map(|(index, account)| {
                    let venue = self.venue(index, account);
                    json!({
                        "account_id": account.account_id,
                        "venue_kind": venue.kind,
                        "execution_mode": venue.execution_mode,
                        "execution_mode_source": venue.source,
                        "blank_reason": venue.reason,
                    })
                })
                .collect(),
        )
    }

    /// `runtime_source` for a market model (`None` = the system model).
    pub fn source_block(&self, market: Option<&str>) -> (Value, &'static str) {
        self.source_block_for(market, None)
    }

    /// [`RuntimeRead::source_block`] for the account `account=` named.
    fn source_block_for(&self, market: Option<&str>, named: Option<&str>) -> (Value, &'static str) {
        let mut reasons: Vec<String> = Vec::new();
        let status = if !self.config.configured() {
            reasons.push(
                "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
            );
            "NOT_CONFIGURED"
        } else {
            for deployment in &self.deployments {
                for db in [&deployment.runtime, &deployment.execution] {
                    if db.status != SourceStatus::Ok
                        && let Some(reason) = &db.reason
                    {
                        reasons.push(reason.clone());
                    }
                }
            }
            if let Some(market) = market {
                if let Err(reason) = self.select_account(market, named) {
                    reasons.push(reason);
                }
                if !self.instruments.configured() {
                    reasons.push(
                        "배포 설정(--shadow-config)이 없어 후보의 시장을 정할 수 없음".to_string(),
                    );
                }
            }
            if reasons.is_empty() {
                "READY"
            } else {
                "NOT_READY"
            }
        };
        let as_of = self
            .deployments
            .iter()
            .filter_map(|d| d.facts.as_ref().and_then(|f| f.tick_at_ns))
            .max();
        let as_of_reason =
            (self.config.configured() && as_of.is_none()).then(|| "러너 틱 기록 없음".to_string());
        let deployments: Vec<Value> = self
            .deployments
            .iter()
            .map(|d| {
                json!({
                    "state_dir": d.state_dir.display().to_string(),
                    "markets": d.markets(),
                    "runtime": db_json(&d.runtime),
                    "execution": db_json(&d.execution),
                })
            })
            .collect();
        (
            json!({
                "kind": SOURCE_KIND,
                "status": status,
                "blank_reason": join(&reasons),
                "as_of": at_value(as_of),
                "as_of_basis": "RUNNER_TICK",
                "as_of_blank_reason": as_of_reason,
                "deployments": deployments,
            }),
            status,
        )
    }

    fn market_of(&self, instrument_id: &str) -> Option<&str> {
        self.instruments.market(instrument_id)
    }
}

fn market_word(market: &str) -> &'static str {
    match market {
        "KR" => "국장",
        "US" => "미장",
        _ => "시장",
    }
}

fn join(reasons: &[String]) -> Option<String> {
    // Several deployments often give the same reason — say it once.
    let mut unique: Vec<&str> = Vec::new();
    for reason in reasons {
        if !unique.contains(&reason.as_str()) {
            unique.push(reason);
        }
    }
    (!unique.is_empty()).then(|| unique.join("; "))
}

fn doc_status<T>(doc: &Doc<T>) -> (SourceStatus, Option<String>) {
    match doc {
        Doc::Missing => (
            SourceStatus::Missing,
            Some("감독기가 이 문서를 게시하지 않음".to_string()),
        ),
        Doc::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
        Doc::Loaded(..) => (SourceStatus::Ok, None),
    }
}

fn db_json(db: &DbFile) -> Value {
    json!({
        "status": db.status.code(),
        "generation": db.generation,
        "expected_generation": db.expected,
        "blank_reason": db.reason,
    })
}

/// The name of `symbol` in `market` from the symbol dictionary.
fn named(names: &NameIndex, market: Option<&str>, symbol: Option<&str>) -> (Value, Option<String>) {
    match symbol {
        None => (
            Value::Null,
            Some("배포 설정에 이 종목의 시장 기호 없음".to_string()),
        ),
        Some(symbol) => match names.resolve(market, symbol) {
            Ok((name, _)) => (Value::String(name), None),
            Err(reason) => (Value::Null, Some(reason)),
        },
    }
}

/// Why a request-time model's `market` is blank (SB-52): the deployment's instrument map has
/// no entry for the instrument, or there is no map (`--shadow-config` not given).
fn market_unmapped(instruments: &InstrumentMap) -> Value {
    if instruments.configured() {
        blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목이 없음 — 시장을 정할 수 없음",
            "배포 설정 종목 지도",
            "종목 없음",
        )
    } else {
        blank::unjudgeable(
            "배포 설정(--shadow-config)이 없어 종목의 시장을 정할 수 없음",
            "배포 설정",
            "설정 없음",
        )
    }
}

/// `row` as a list of `ui.runtime_auto.v1` carries it: `keys` (absent ones stay absent), each
/// one's `<key>_blank_reason` and the row's `blank_reason` — the values as the full row has them
/// ([`AUTO_CANDIDATE_KEYS`], [`AUTO_POSITION_KEYS`]).
pub fn list_row(row: Value, keys: &[&str]) -> Value {
    let Value::Object(mut full) = row else {
        return row;
    };
    let mut kept = Map::new();
    for key in keys.iter().copied().chain(std::iter::once("blank_reason")) {
        if let Some(value) = full.remove(key) {
            kept.insert(key.to_string(), value);
        }
        let why = format!("{key}_blank_reason");
        if let Some(value) = full.remove(&why) {
            kept.insert(why, value);
        }
    }
    Value::Object(kept)
}

/// The published list and its `_total_count`/`_truncated` siblings.
fn capped(map: &mut Map<String, Value>, key: &str, mut rows: Vec<Value>, cap: usize) {
    if rows.len() > cap {
        map.insert(format!("{key}_total_count"), Value::from(rows.len()));
        map.insert(format!("{key}_truncated"), Value::Bool(true));
        rows.truncate(cap);
    }
    map.insert(key.to_string(), Value::Array(rows));
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

fn defects_json(defects: &[&read::Defect]) -> Value {
    Value::Array(
        defects
            .iter()
            .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
            .collect(),
    )
}

// ── row projections ─────────────────────────────────────────────────────────

/// One candidate as Z4/P-02/P-04 carry it.
pub fn candidate_row(
    candidate: &Candidate,
    read: &InstrumentMap,
    families: Option<&BTreeMap<String, (String, i64)>>,
    names: &NameIndex,
) -> Value {
    let record = &candidate.record;
    let id = &record.id;
    let market = read.market(&candidate.instrument_id);
    let symbol = read.symbol(&candidate.instrument_id);
    let (name, name_reason) = named(names, market, symbol);
    let scenario = record.scenario.as_ref().map(|s| {
        let c = s.coordinates();
        json!({
            "scenario_id": s.scenario_id(),
            "revision": s.revision(),
            "entry": fixed(c.entry()),
            "stop": c.stop().map(fixed),
            "target": c.target().map(fixed),
            // The structure level the scenario froze (`STRATEGY.md` §4-1:
            // the invalidation line X of a `SWING_SCENARIO_FACTORY_V2`
            // scenario, whose `stop` is the hard stop H).
            "structure_floor": c.structure_floor().map(fixed),
            "wait_label": c.wait_label(),
            "expiry_at": at_ns(c.expiry_at_ns()),
            "market_sentence": s.market_sentence(),
            "entry_opportunities": s.entry_opportunities(),
            "invalidation": s.invalidation().iter().map(|i| json!({"kind": i.kind.code(), "spec": i.spec})).collect::<Vec<_>>(),
            "policy_version": s.policy_version(),
        })
    });
    let family = families
        .and_then(|f| f.get(&candidate.instrument_id))
        .map(|(family, at)| json!({"family": family, "at": at_ns(*at)}));
    let mut row = json!({
        "candidate_id": id.as_str(),
        "instrument_id": candidate.instrument_id,
        "market": market,
        "symbol": symbol,
        "name": name,
        "strategy_id": id.strategy_id(),
        "strategy_version": id.strategy_version(),
        "structural_scope": id.structural_scope(),
        "horizon": id.horizon().code(),
        "discovery_axis": record.discovery_axis.code(),
        "state": record.state.code(),
        "entry_state": record.entry.map(|e| e.code()),
        "revision": record.revision,
        "created_at": at_ns(record.created.decision_at_ns()),
        "observing_at": at_value(record.observing_at_ns),
        "ready_at": at_value(record.ready_at_ns),
        "last_step_at": at_value(record.last_step_at_ns),
        "decision": record.decision.as_ref().map(|d| json!({"at": at_ns(d.at_ns), "read": d.read})),
        "last_why_not": record.last_why_not,
        "order": record.order.as_ref().map(|o| json!({"intent_id": o.intent_id, "at": at_ns(o.at_ns)})),
        "family": family,
        "scenario": scenario,
        "terminal_reason": record.terminal.map(|t| t.reason.code()),
        "ended_at": at_value(record.terminal.map(|t| t.at_ns)),
        "blank_reason": name_reason,
    });
    reason_candidate(&mut row, candidate, families.is_some());
    row
}

/// The capital actions the reducer applied to a lot (LIVE-12, the position
/// state's `rebases`), as it states them: the ledger action and revision, the
/// first session on the new basis, the share and price factors, the quantity
/// before and the quantity the broker must show — `PROVISIONAL` until its
/// holdings show it — the fraction paid as cash in lieu, and how many later
/// revisions corrected it.
fn capital_actions(state: &stock_position::state::PositionState) -> Vec<Value> {
    let factor = |f: stock_position::state::QtyFactor| format!("{}/{}", f.num(), f.den());
    state
        .rebases()
        .iter()
        .map(|rebase| {
            json!({
                "action_id": rebase.action_id,
                "revision": rebase.revision,
                "ex_date": stock_analysis::time::date_label(rebase.ex_date),
                "qty_factor": factor(rebase.qty_factor),
                "price_factor": factor(rebase.price_factor),
                "qty_before": fixed(rebase.qty_before),
                "expected_qty": fixed(rebase.expected_qty),
                "fraction_rem": rebase.fraction_rem,
                "removed_cost": fixed(rebase.removed_cost),
                "status": rebase.status.code(),
                "corrections": rebase.corrections.len(),
            })
        })
        .collect()
}

/// Why an open lot holds nothing yet (review G-07): which of its buys can still fill into it
/// (`PositionPhase::Open` holds a lot with no shares while one can).
fn not_held_reason(state: &stock_position::state::PositionState) -> &'static str {
    if state.has_unknown_buy() {
        "진입 매수 결과 미확인(UNKNOWN) — 대조가 체결 여부를 정할 때까지 수량 0"
    } else if state.entry_is_live() {
        "진입 대기 — 진입 주문이 브로커에 걸려 있고 아직 체결 없음(평단 = 진입 지정가)"
    } else if state.has_live_buy() {
        "진입 대기 — 청산이 취소를 요청한 매수를 브로커가 아직 확인하지 않음"
    } else {
        "수량 0 — 살아 있는 매수 없음(닫히지 않은 로트)"
    }
}

/// One position as Z5/P-03 carry it.
pub fn position_row(position: &Position, read: &InstrumentMap, names: &NameIndex) -> Value {
    let state = &position.state;
    let pin = state.pin();
    let held = state.qty().raw() > 0;
    let market = read.market(&position.instrument_id);
    let symbol = read.symbol(&position.instrument_id);
    let (name, name_reason) = named(names, market, symbol);
    // The runner's record beside the reducer, read as the runner reads it.
    let memory = serde_json::from_value::<ManageMemory>(position.sidecar.clone())
        .map_err(|error| error.to_string());
    let mut row = json!({
        "position_id": position.position_id,
        "account_id": position.account_id,
        "lot_id": position.lot_id,
        "instrument_id": position.instrument_id,
        "symbol": symbol,
        "name": name,
        "strategy": pin.management_owner_strategy(),
        "package_version": pin.package_version(),
        "scenario_id": pin.scenario_id(),
        "scenario_revision": pin.originating_scenario_revision(),
        "entry_decision_id": pin.entry_decision_id(),
        "qty": fixed(state.qty()),
        // G-07: shares held, or an entry still waiting (then `avg_price` is its price).
        "held": held,
        "not_held_reason": (!held).then(|| not_held_reason(state)),
        "avg_price": fixed(state.avg_price()),
        "cost_basis": fixed(state.cost_basis()),
        "stop": state.stop().map(fixed),
        // The lot's entry-frozen invalidation line `X`, read through the runner's own
        // accessor (`ManageMemory::entry_structure_lo` — never a raw sidecar path, whose
        // shape is the runner's): the desk shows E / X / H.
        "x": memory
            .as_ref()
            .ok()
            .and_then(ManageMemory::entry_structure_lo)
            .map(fixed),
        "initial_stop": state.initial_stop().map(fixed),
        // FLOW-1018 §1-7: the guarded half's stop (the reducer's `tp1_guard`) and the TP1 / TP2 lines
        // the runner froze (`ManageMemory::tp_lines` — the accessor, never the raw sidecar).
        "tp1_guard": state.tp1_guard().map(|guard| json!({
            "qty": fixed(guard.qty()),
            "line": fixed(guard.line()),
            "order": guard.order().map(|order| order.as_str()),
        })),
        "tp_lines": memory.as_ref().ok().and_then(ManageMemory::tp_lines).map(|tp| json!({
            "state": tp.state,
            "tp1": tp.tp1.map(fixed),
            "tp2": tp.tp2.map(fixed),
            "tp1_basis": tp.tp1_basis,
            "tp2_basis": tp.tp2_basis,
            "covers_lot": tp.covers_lot,
        })),
        "initial_risk_1r": fixed(state.initial_risk_1r()),
        "per_share_risk": state.per_share_risk().map(fixed),
        "mark": state.mark().map(fixed),
        "phase": state.phase().code(),
        "sleeve": state.sleeve().code(),
        "kill": state.kill().code(),
        "protection_due_at": at_value(state.protection_due_ns()),
        "exit_orders": state.exit_orders().len(),
        "capital_actions": capital_actions(state),
        "applied_cursor": position.applied_cursor,
        "row_version": position.row_version,
        "updated_at": at_ns(position.updated_at_ns),
        "sidecar": published_sidecar(&position.sidecar, held),
        "blank_reason": name_reason,
    });
    if let Value::Object(map) = &mut row {
        scenario_now(map, position, held);
        match &memory {
            Ok(memory) => {
                map.insert("management".into(), management_cell(memory));
            }
            Err(error) => {
                map.insert("management".into(), Value::Null);
                map.insert(
                    "management_blank_reason".into(),
                    blank::unjudgeable(
                        format!("러너 관리 기록을 읽지 못함 — 관리 프로필 · 저항대 판단을 보일 수 없음: {error}"),
                        "runtime.sqlite position_state sidecar_json",
                        "기록 해석 실패",
                    ),
                );
            }
        }
    }
    reason_position(&mut row, position, memory.as_ref().err());
    row
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필' (T1): the lot's management profile (단타 · 스윙 · 미정), its
/// strong-band judgment (the band watched, the latest bar judged with its verdict and
/// confirmation), the day surge, the day climax and the rebuy watch — as the runner keeps them,
/// read through its own accessor (`ManageMemory::profile_facts`, display only: no decision reads
/// this cell). Shown as the desk shows every runner value: prices as decimal strings, instants
/// RFC 3339 (`<key>_ns` → `<key>`), sessions `YYYY-MM-DD`; a part the lot does not have is null
/// with its reason (a part the runner records only in some cases is left out, as the runner leaves
/// it out).
fn management_cell(memory: &ManageMemory) -> Value {
    management_of(memory.profile_facts())
}

/// [`management_cell`] of the accessor's document `facts`.
fn management_of(facts: Value) -> Value {
    fn shown(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                // A `Fixed` (`{raw, scale}`) is a decimal string.
                if map.len() == 2
                    && let (Some(raw), Some(scale)) = (
                        map.get("raw").and_then(Value::as_i64),
                        map.get("scale").and_then(Value::as_i64),
                    )
                {
                    return Value::String(read::decimal(raw, scale));
                }
                let mut out = Map::new();
                for (key, child) in map {
                    if let Some(stem) = key.strip_suffix("_ns") {
                        out.insert(stem.to_string(), at_value(child.as_i64()));
                    } else if matches!(key.as_str(), "exit_day" | "until_day" | "story_session") {
                        let day = child.as_i64().map_or(Value::Null, |d| {
                            Value::String(format!(
                                "{:04}-{:02}-{:02}",
                                d / 10_000,
                                d / 100 % 100,
                                d % 100
                            ))
                        });
                        out.insert(key, day);
                    } else {
                        out.insert(key, shown(child));
                    }
                }
                Value::Object(out)
            }
            Value::Array(items) => Value::Array(items.into_iter().map(shown).collect()),
            other => other,
        }
    }
    let mut cell = shown(facts);
    blank::reason_nulls(&mut cell, |key| {
        blank::not_applicable(match key {
            "profile" => {
                "관리 프로필 없음 — 첫 판단 봉 전이거나 플레이북 로트가 아님(사람 로트 · 이전 판의 로트)"
            }
            "band" => "강한 저항대 판단 기록 없음 — 아직 닿은 강한 띠가 없음",
            "day_surge" => {
                "급등 기록 없음 — 단타 로트만, 장중 종가가 전일 종가 + 일봉 ATR 두 배를 넘은 적 없음"
            }
            "day_climax" => "장중 과열 봉 기록 없음 — 단타 로트만",
            "rebuy" => "재매수 대기 없음 — 스윙 로트가 강한 띠 거부로 익절한 뒤에만(등급 S · A)",
            _ => "러너가 이 칸을 기록하지 않음",
        })
    });
    cell
}

/// The runner's management memory as stored (`sidecar`, the desk's raw view), each blank with
/// its reason beside it (SB-52, [`truth::memory_blank`]) — the stored values unchanged.
fn published_sidecar(sidecar: &Value, held: bool) -> Value {
    fn reason(value: &mut Value, held: bool) {
        match value {
            Value::Object(map) => map.values_mut().for_each(|child| reason(child, held)),
            Value::Array(items) => items.iter_mut().for_each(|item| reason(item, held)),
            _ => return,
        }
        blank::reason_nulls(value, |key| truth::memory_blank(key, held));
    }
    let mut out = sidecar.clone();
    reason(&mut out, held);
    out
}

/// The lot's scenario now and its zone machine (§15; TRADING-PIPELINE §12-D 9 "보유 행에 현재
/// revision(X·H·존·종류·사유)"), from the runner's record beside the reducer
/// (`ManageMemory::zone`, SB-74 B):
/// * `scenario_revision_now` — the zone machine's revision, else the entry's (`scenario_revision`,
///   the pin's) while the machine holds no record of the lot; `scenario_revision_now_basis` says
///   which (`ZONE_MACHINE` · `ENTRY_PIN`);
/// * `zone{rev, x, h, support, watch, last, retested, pending_add, m5_close_over_hi, touched,
///   take_profit, noted, revision_link}` — `x` the lot's invalidation line now
///   (`entry_structure_lo`: after a breakout the broken band's low less the buffer), `h` = `x`
///   less the raise cushion the runner's raises keep (the entry's cushion floored at its D1 ATR
///   at entry), never under the entry's hard stop (`manage::zone_hard_stop`: the hard stop the
///   revision plans; the stop in force is the row's `stop`), `support` the band last broken, `watch` the band the price came near, `last` the
///   band of the last event (breakout, rejection or retest), `touched` whether the watched band
///   was touched (a rejection needs it), `take_profit` a strong rejection's take-profit not out
///   yet, `noted` the last event recorded only, `revision_link` the lot's latest zone revision
///   on the tape (CODEMAP A5).
fn scenario_now(map: &mut Map<String, Value>, position: &Position, held: bool) {
    let memory = match serde_json::from_value::<ManageMemory>(position.sidecar.clone()) {
        Ok(memory) => memory,
        Err(error) => {
            let why = blank::error(
                "러너 관리 기록(sidecar)을 ManageMemory 로 읽지 못함 — 현재 시나리오 개정과 존 기계를 읽지 못함",
                "runtime.sqlite position_state sidecar_json",
                &error.to_string(),
                None,
            );
            for key in [
                "scenario_revision_now",
                "scenario_revision_now_basis",
                "zone",
            ] {
                map.insert(key.into(), Value::Null);
                map.insert(format!("{key}_blank_reason"), why.clone());
            }
            return;
        }
    };
    let Some(zone) = memory.zone() else {
        map.insert(
            "scenario_revision_now".into(),
            json!(position.state.pin().originating_scenario_revision()),
        );
        map.insert("scenario_revision_now_basis".into(), json!("ENTRY_PIN"));
        map.insert("zone".into(), Value::Null);
        let why = if !held {
            blank::not_applicable("보유 수량 0 — 존 기계는 체결 뒤 보유 중인 로트만 판정")
        } else if memory.entry_structure_lo().is_none() || position.state.initial_stop().is_none() {
            blank::not_applicable("진입 X·H 가 없는 로트 — 존 기계는 X 와 H 가 있어야 기록을 시작")
        } else {
            blank::not_ready(
                "존 기계 기록 없음 — 플레이북 로트의 체결 뒤 관리 판정(세션 열림·정상 품질·일봉 ATR·무효선 버퍼가 있을 때)의 첫 판정에서 기록을 만듦. 플레이북이 아닌 로트는 존 기계가 돌지 않음",
                None,
                None,
                "",
            )
        };
        map.insert("zone_blank_reason".into(), why);
        return;
    };
    map.insert("scenario_revision_now".into(), json!(zone.rev));
    map.insert("scenario_revision_now_basis".into(), json!("ZONE_MACHINE"));
    let x = memory.entry_structure_lo();
    let h = x.and_then(|x| {
        let h = crate::composition::manage::zone_hard_stop(
            x,
            zone.cushion,
            memory.atr_at_entry(),
            position.state.initial_stop(),
        );
        stock_domain::numeric::Price::new(h, x.scale()).ok()
    });
    let broken = zone.broken.is_some();
    let mut block = json!({
        "rev": zone.rev,
        "x": x.map(fixed),
        "h": h.map(fixed),
        "support": zone.broken.map(zone_band_json),
        "watch": zone.watch.map(zone_band_json),
        "last": zone.last.map(zone_band_json),
        "retested": zone.retested,
        "pending_add": zone.pending_add,
        "m5_close_over_hi": zone.m5_close_over_hi,
        "touched": zone.touched,
        "noted": zone.noted,
        "revision_link": zone.revision_link,
    });
    blank::reason_nulls(&mut block, |key| match key {
        "x" => blank::unjudgeable(
            "러너 관리 기록에 무효선 X(entry_structure_lo)가 없음",
            "runtime.sqlite position_state sidecar_json entry_structure_lo",
            "값 없음",
        ),
        "h" if x.is_none() => blank::unjudgeable(
            "X 가 없어 H(= X − 진입 때 쿠션)를 셈하지 못함",
            "runtime.sqlite position_state sidecar_json entry_structure_lo",
            "값 없음",
        ),
        "h" => blank::unjudgeable(
            "X − 진입 때 쿠션이 가격 범위 밖",
            "runtime.sqlite position_state sidecar_json zone.cushion",
            "범위 밖",
        ),
        "support" => blank::not_applicable("아직 돌파한 저항 띠 없음 — 지지는 진입 때의 X"),
        "watch" => blank::not_applicable(
            "지켜보는 저항 띠 없음 — 가격이 첫 저항 띠 아래 0.3 일봉 ATR 안으로 오지 않았거나, 지켜보던 띠가 돌파·거부로 끝남",
        ),
        "last" => blank::not_applicable("존 사건(돌파·거부·되돌림 확인) 없음 — 지켜보기만 함"),
        "pending_add" => blank::not_applicable(
            "존 사건이 요청한 불타기 없음 — 돌파·되돌림 확인 때만 요청하고, 불타기를 했거나 가격이 돌파한 띠 하단 아래로 오면 거둠",
        ),
        "m5_close_over_hi" if !broken => {
            blank::not_applicable("돌파 전 — 돌파 때의 M5 종가만 기록(판정에 쓰지 않음)")
        }
        "m5_close_over_hi" => blank::not_applicable("돌파 때 읽을 M5 봉이 없어 기록하지 않음"),
        "noted" => blank::not_applicable(
            "기록만 한 존 사건 없음 — 존 기계 시작 전(다리 남음·돌파 전)의 거부만 기록만 함",
        ),
        "revision_link" => blank::not_applicable(
            "보유 중 개정 없음 — 진입 시나리오 그대로(돌파·작동한 거부 때 개정)",
        ),
        other => column_blank(other, "runtime.sqlite position_state sidecar_json zone"),
    });
    map.insert("zone".into(), block);
}

/// One band of a lot's zone machine ([`scenario_now`]): its edges, af's id and strength when the
/// fact stated them, and when it broke.
fn zone_band_json(band: ZoneBandView<'_>) -> Value {
    let broke_at = (band.at_ns != 0).then(|| at_ns(band.at_ns)).flatten();
    let mut row = json!({
        "lo": fixed(band.lo),
        "hi": fixed(band.hi),
        "id": band.id,
        "strength_milli": band.strength_milli,
        "broke_at": broke_at,
    });
    blank::reason_nulls(&mut row, |key| match key {
        "id" => blank::not_applicable(
            "af 의 CONFLUENCE 사실이 이 띠의 id 를 싣지 않음 — 존 기계는 같은 띠를 가장자리로 가림",
        ),
        "strength_milli" => {
            blank::not_applicable("af 의 CONFLUENCE 사실이 이 띠의 세기를 싣지 않음")
        }
        "broke_at" if band.at_ns == 0 => blank::not_applicable("이 띠는 돌파된 적 없음"),
        "broke_at" => blank::unjudgeable(
            "돌파 시각(ns)을 RFC 3339 로 쓸 수 없음",
            "runtime.sqlite position_state sidecar_json zone",
            "범위 밖",
        ),
        other => column_blank(other, "runtime.sqlite position_state sidecar_json zone"),
    });
    row
}

// ── SB-52: why a row's cell is blank ─────────────────────────────────────────
//
// Each row builder ([`candidate_row`], [`position_row`], [`fill_row`],
// [`lanes_json`]) puts the reason beside every blank cell it writes, read from the record
// behind the row: a candidate's lifecycle marks say which stage it has not reached (or that it
// ended first), a lot's stops and marks what it has not got, a no-trade record its
// counterfactual class and whether it is labelled yet. A caller that adds a cell gives that
// cell's reason where it adds it.

/// Why a row's market, symbol or name is blank: the deployment's instrument map or the
/// name index has no entry (`why`, [`named`]'s reason, when the row kept one).
fn name_blank(why: Option<&str>) -> Value {
    blank::unjudgeable(
        why.unwrap_or("배포 설정 종목 지도·종목 사전에 이 종목이 없음"),
        "배포 설정 종목 지도 · 종목 사전",
        "없음",
    )
}

/// Why a time cell is blank although its record holds the instant: the nanoseconds are
/// outside what RFC 3339 writes ([`at_ns`]).
fn instant_blank(source: &str) -> Value {
    blank::unjudgeable(
        "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
        source,
        "범위 밖",
    )
}

/// A cell of `source` that a builder left blank with no cause stated for it — a column added
/// without its reason; names the column so the gap reads as what it is.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음 — 이 칸의 빈 사유가 정의되지 않음(개발 누락)"),
        source,
        "값 없음",
    )
}

/// Why each blank cell of a candidate row ([`candidate_row`]) is blank; `families_given` =
/// whether the caller read the runner's scan families at all.
fn reason_candidate(row: &mut Value, candidate: &Candidate, families_given: bool) {
    let record = &candidate.record;
    let closed = record.terminal.is_some();
    let ready = record.ready_at_ns.is_some();
    let before_ready = if closed {
        "시나리오 준비(SCENARIO_READY)에 이르지 못하고 종료됨"
    } else {
        "시나리오 준비(SCENARIO_READY) 전"
    };
    let name_why = row["blank_reason"].as_str().map(str::to_string);
    if let Some(scenario) = row.get_mut("scenario").filter(|s| s.is_object()) {
        blank::reason_nulls(scenario, |key| match key {
            "structure_floor" => blank::not_applicable(
                "이 시나리오는 구조 무효선 X 를 얼리지 않음 — 구조 시나리오(SWING_SCENARIO_FACTORY_V2) 아님",
            ),
            "stop" => blank::not_applicable("적립(ACCUMULATE) 시나리오 — 구조 손절가 없음"),
            "target" => blank::not_applicable("추적(trail) 모드 시나리오 — 고정 목표가 없음"),
            "expiry_at" => instant_blank("runtime.sqlite candidate_record scenario expiry_at_ns"),
            _ => column_blank(key, "runtime.sqlite candidate_record scenario"),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "market" | "symbol" | "name" => name_blank(name_why.as_deref()),
        "observing_at" => blank::not_applicable("관찰(OBSERVING) 단계에 들어간 적 없음"),
        "ready_at" | "scenario" | "entry_state" => {
            blank::not_applicable(format!("{before_ready} — 시나리오·진입 상태 없음"))
        }
        "last_step_at" | "decision" | "last_why_not" | "order" if !ready => {
            blank::not_applicable(format!("{before_ready} — 진입 단계·판단·주문 없음"))
        }
        "last_step_at" if closed => blank::not_applicable(
            "진입 단계 이동 없이 종료됨 — 첫 진입 상태(WATCH)에서 움직이지 않음",
        ),
        "last_step_at" => blank::not_applicable(
            "진입 단계 이동 없음 — 첫 진입 상태(WATCH)에서 아직 움직이지 않음",
        ),
        "decision" if closed => blank::not_applicable("진입 판단 기록 없이 종료됨"),
        "decision" => blank::not_ready(
            "러너가 이 후보의 진입 판단을 아직 기록하지 않음",
            None,
            None,
            "",
        ),
        "last_why_not" => blank::not_applicable("진입을 거절한 기록 없음"),
        "order" if closed => blank::not_applicable(
            "종료된 후보 — 주문 표지는 주문 대기(ORDER_PENDING)·보유(ACTIVE) 상태에만 실림",
        ),
        "order" => blank::not_applicable("진입 주문 전(ORDER_PENDING 전) — 주문 없음"),
        "family" if families_given => blank::unjudgeable(
            "이 종목의 스캔 가족 판정 기록 없음",
            "러너 스캔 가족 사실",
            "기록 없음",
        ),
        "family" => blank::not_applicable(
            "이 조회는 러너 스캔 가족 사실을 읽지 않음 — 가족은 시장 모델·발굴·종목 분석의 후보 행에 실림",
        ),
        "ended_at" if closed => instant_blank("runtime.sqlite candidate_record terminal at_ns"),
        "ended_at" => blank::not_applicable("진행 중 — 종료 전"),
        "created_at" => instant_blank("runtime.sqlite candidate_record created"),
        _ => column_blank(key, "runtime.sqlite candidate_record"),
    });
}

/// Why each blank cell of a position row ([`position_row`]) is blank.
/// `memory_error` = why the runner's record beside the reducer did not read as `ManageMemory`.
fn reason_position(row: &mut Value, position: &Position, memory_error: Option<&String>) {
    let state = &position.state;
    let name_why = row["blank_reason"].as_str().map(str::to_string);
    if let Some(guard) = row.get_mut("tp1_guard").filter(|g| g.is_object()) {
        blank::reason_nulls(guard, |key| match key {
            "order" => blank::not_applicable(
                "guard 몫의 보호 매도 없음 — guard 선 이탈 전(이탈하면 TP1_GUARD_STOP)",
            ),
            _ => column_blank(key, "runtime.sqlite position_state tp1_guard"),
        });
    }
    if let Some(lines) = row.get_mut("tp_lines").filter(|l| l.is_object()) {
        let machine = lines["state"].as_str().unwrap_or_default().to_owned();
        blank::reason_nulls(lines, |key| match key {
            "tp1" | "tp2" | "tp1_basis" | "tp2_basis" => blank::not_applicable(format!(
                "TP1 기계 {machine} — 이 선을 그리지 못함(진입선 E 또는 진입 때 D1 ATR 없음, \
                 PM_TP1_LINE_UNKNOWN): guard 없이 구조 관리만"
            )),
            _ => column_blank(key, "runtime.sqlite position_state sidecar_json tp"),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "symbol" | "name" => name_blank(name_why.as_deref()),
        "mark" => blank::not_ready(
            "이 로트에 시세 반영 전 — 러너가 아직 기준가를 받지 않음",
            None,
            None,
            "",
        ),
        "protection_due_at" => blank::not_applicable("무장된 보호 행동 없음 — 보호 기한 없음"),
        // `x` is blank when the record froze no line, or when the record does not read.
        "x" => match memory_error {
            None => blank::not_applicable("이 로트는 진입 때 구조 무효선 X 를 얼리지 않음"),
            Some(error) => blank::unjudgeable(
                format!(
                    "러너 관리 기록(sidecar)을 ManageMemory 로 읽지 못함 — 구조 무효선 X 를 읽지 못함: {error}"
                ),
                "runtime.sqlite position_state sidecar_json",
                "형식 오류",
            ),
        },
        "stop" | "initial_stop" => blank::not_applicable("이 슬리브에는 손절가가 없음"),
        "tp1_guard" => blank::not_applicable(
            "TP1 절반 손절(guard) 없음 — TP1 전이거나 TP1 기계가 이 로트를 지키지 않음(Waived · Deferred)",
        ),
        "tp_lines" => match memory_error {
            None => blank::not_applicable(
                "TP1 · TP2 선 그리기 전 — 체결 뒤 첫 판정 봉 전이거나 플레이북 로트가 아님",
            ),
            Some(error) => blank::unjudgeable(
                format!(
                    "러너 관리 기록(sidecar)을 ManageMemory 로 읽지 못함 — TP 선을 읽지 못함: {error}"
                ),
                "runtime.sqlite position_state sidecar_json",
                "형식 오류",
            ),
        },
        "per_share_risk" if state.stop().is_none() => {
            blank::not_applicable("손절가 없음 — 1주 계획 손실 없음")
        }
        "per_share_risk" => {
            blank::not_applicable("손절가가 평단 이상(본절 이상) — 1주 계획 손실 없음")
        }
        "sidecar" => blank::unjudgeable(
            "로트 사이드카 기록이 null",
            "runtime.sqlite position_state sidecar_json",
            "null",
        ),
        "updated_at" => instant_blank("runtime.sqlite position_state updated_at_ns"),
        _ => column_blank(key, "runtime.sqlite position_state"),
    });
}

/// The runner's record of lot `position_id` beside its reducer (`position_state` sidecar,
/// [`ManageMemory`]): `None` without its `position_state` row, `Err` when it does not read.
fn lot_memory(facts: &RuntimeFacts, position_id: &str) -> Option<Result<ManageMemory, String>> {
    facts
        .positions
        .iter()
        .find(|p| p.position_id == position_id)
        .map(|p| {
            serde_json::from_value::<ManageMemory>(p.sidecar.clone())
                .map_err(|error| error.to_string())
        })
}

/// One cell of a lot from its runner record ([`lot_memory`]): what `pick` reads, or why not — no
/// `position_state` row, a record that does not read, or `absent` when the record states none.
fn sidecar_cell(
    memory: Option<&Result<ManageMemory, String>>,
    what: &str,
    pick: impl Fn(&ManageMemory) -> Option<Value>,
    absent: &str,
) -> (Value, Value) {
    match memory {
        None => (
            Value::Null,
            blank::unjudgeable(
                format!(
                    "러너 관리 상태(position_state)에 이 로트가 없음 — {what}을 읽을 행이 없음"
                ),
                "runtime.sqlite position_state",
                "행 없음",
            ),
        ),
        Some(Err(error)) => (
            Value::Null,
            blank::error(
                format!("러너 관리 기록(sidecar)을 읽지 못함 — {what}을 읽지 못함"),
                "runtime.sqlite position_state sidecar_json",
                error,
                None,
            ),
        ),
        Some(Ok(memory)) => match pick(memory) {
            Some(value) => (value, Value::Null),
            None => (Value::Null, blank::not_applicable(absent)),
        },
    }
}

/// Who opened the lot (§9-3, de a9dfc7d9d): `HUMAN` — the record carries a person's mark, set at
/// the lot's opening from its entry intent's actor and never changed — or `AUTO`, the record
/// carrying none (the system's lots, and every lot opened before the mark existed, were the
/// system's). Whether a person touched the lot since is `intervention`, not this.
fn origin_cell(memory: Option<&Result<ManageMemory, String>>) -> (Value, Value) {
    sidecar_cell(
        memory,
        "로트를 연 쪽",
        |m| Some(Value::String(m.origin().code().to_string())),
        "로트를 연 쪽 기록 없음",
    )
}

/// The keys [`put_order_reading`] puts on an `open_orders` row.
const ORDER_READING_KEYS: [&str; 6] = [
    "human",
    "working",
    "cancelling",
    "position_id",
    "filled",
    "take_profit",
];

/// Puts on one `open_orders` row how a person's `ORDER_CANCEL` / `ORDER_MODIFY` reads that order
/// (§9-3, [`read::OrderReading`] — the runtime's own reader): `human`, `working`, `cancelling`,
/// `position_id` (the lot it was placed for), `filled` and `take_profit` (a person's take-profit,
/// U9: its correction moves the price alone); each `null` with its reason when the
/// order could not be read. A cancel or a correction is a person's working order's alone (`human`,
/// `working`, not `cancelling`) — the runtime refuses any other.
fn put_order_reading(
    row: &mut Value,
    readings: &BTreeMap<String, Result<read::OrderReading, String>>,
) {
    let Some(object) = row.as_object_mut() else {
        return;
    };
    let reading = object
        .get("intent_id")
        .and_then(Value::as_str)
        .and_then(|id| readings.get(id));
    let why = match reading {
        Some(Ok(r)) => {
            object.insert("human".into(), Value::Bool(r.human));
            object.insert("working".into(), Value::Bool(r.working));
            object.insert("cancelling".into(), Value::Bool(r.cancelling));
            object.insert("position_id".into(), Value::String(r.position_id.clone()));
            object.insert("filled".into(), Value::String(r.filled.clone()));
            object.insert("take_profit".into(), Value::Bool(r.take_profit));
            return;
        }
        Some(Err(error)) => blank::error(
            "이 주문이 사람의 취소 · 정정 대상인지 읽지 못함",
            "runtime.sqlite execution_intents",
            error,
            None,
        ),
        None => blank::unjudgeable(
            "이 주문의 집행 기록이 없음 — 사람의 취소 · 정정 대상인지 읽을 행이 없음",
            "runtime.sqlite execution_intents",
            "행 없음",
        ),
    };
    for key in ORDER_READING_KEYS {
        object.insert(key.into(), Value::Null);
        object.insert(format!("{key}_blank_reason"), why.clone());
    }
}

/// One fill as the runner pages carry it; `candidate_id` is the candidate behind its order
/// (`candidates`, [`read::fill_candidates`] — FIX-1021 B4), or why none.
pub(crate) fn fill_row(
    fill: &read::Fill,
    read: &InstrumentMap,
    names: &NameIndex,
    candidates: &read::FillCandidates,
) -> Value {
    let market = read.market(&fill.instrument_id);
    let symbol = read.symbol(&fill.instrument_id);
    let (name, name_reason) = named(names, market, symbol);
    let candidate = candidates.get(&fill.order_id);
    let mut row = json!({
        "fill_id": fill.fill_id,
        "order_id": fill.order_id,
        "candidate_id": candidate.and_then(|c| c.as_ref().ok()),
        "instrument_id": fill.instrument_id,
        "symbol": symbol,
        "name": name,
        "side": fill.side,
        "qty": fill.qty,
        "price": fill.price,
        "fee": fill.fee,
        "attribution": fill.attribution,
        "occurred_at": at_ns(fill.occurred_at_ns),
        "blank_reason": name_reason,
    });
    let name_why = row["blank_reason"].as_str().map(str::to_string);
    blank::reason_nulls(&mut row, |key| match key {
        "symbol" | "name" => name_blank(name_why.as_deref()),
        "occurred_at" => instant_blank("execution.sqlite fills occurred_at_ns"),
        "candidate_id" => match candidate {
            Some(Err(why)) => why.clone(),
            _ => blank::unjudgeable(
                "체결의 주문 · 집행 의도 기록을 함께 읽지 못함 — 후보를 잇지 못함",
                "execution.sqlite orders · runtime.sqlite execution_intents",
                "읽지 못함",
            ),
        },
        _ => column_blank(key, "execution.sqlite fills"),
    });
    row
}

fn account_json(account: &read::Account) -> Value {
    let money = |raw: i64| decimal(raw, account.scale);
    json!({
        "account_id": account.account_id,
        "currency": account.currency,
        "scale": account.scale,
        "opening": money(account.opening),
        "cash": money(account.cash),
        "reserved": money(account.reserved),
        "deployed": money(account.deployed),
        "open_fee_basis": money(account.open_fee_basis),
        "accrued_fee": money(account.accrued_fee),
        "realized_pnl": money(account.realized_pnl),
        "revision": account.revision,
    })
}

/// `control` of a market model: the rows' detail (who, why, when) under the
/// runtime's own reading of them (`state` = `ABSENT|CLEAR|ENGAGED|UNREADABLE`,
/// [`read::ControlView`]). Rows the runtime cannot read are not shown as an
/// open account: their flags and revision are `null` and the reason says the
/// gates treat the account as killed (plan/UI.md §22).
fn control_json(control: Option<&read::Control>, view: Option<&read::ControlView>) -> Value {
    if let Some(read::ControlView::Unreadable(why)) = view {
        return json!({
            "state": "UNREADABLE",
            "kill": {
                "engaged": null, "reason": null, "actor": null, "engaged_at": null,
                "blank_reason": blank::error(
                    "제어 기록 판독 불가 — 러너는 킬이 켜진 것으로 취급(신규 진입 차단)",
                    "runtime.sqlite kill_switch · human_account_control",
                    why,
                    None,
                ),
            },
            "paused": null,
            "reconcile_requested": null,
            "revision": null,
            "updated_at": null,
            "blank_reason": format!("제어 기록 판독 불가 — 러너는 킬이 켜진 것으로 취급(신규 진입 차단): {why}"),
        });
    }
    let mut value = control_rows_json(control);
    if let Value::Object(map) = &mut value {
        map.insert(
            "state".into(),
            view.map_or(Value::Null, |v| Value::String(v.code().into())),
        );
    }
    value
}

fn control_rows_json(control: Option<&read::Control>) -> Value {
    let control = control.cloned().unwrap_or_default();
    let blank = (control.kill.is_none() && control.human.is_none()).then_some("제어 기록 없음");
    let kill = match &control.kill {
        Some((engaged, reason, actor, at_s)) => json!({
            "engaged": engaged,
            "reason": reason,
            "actor": actor,
            "engaged_at": at_ns(at_s.saturating_mul(1_000_000_000)),
            "blank_reason": null,
        }),
        None => json!({
            "engaged": false, "reason": null, "actor": null, "engaged_at": null,
            "blank_reason": blank::not_applicable(
                "킬 기록 없음 — 러너는 킬 작동 아님으로 읽음(계좌 개설 상태)",
            ),
        }),
    };
    let (revision, paused, reconcile, updated) = match control.human {
        Some((revision, paused, reconcile, updated)) => (
            Value::from(revision),
            paused,
            reconcile,
            at_value(Some(updated)),
        ),
        None => (Value::Null, false, false, Value::Null),
    };
    json!({
        "kill": kill,
        "paused": paused,
        "reconcile_requested": reconcile,
        "revision": revision,
        "updated_at": updated,
        "blank_reason": blank,
    })
}

// ── ui.runtime_auto.v1 ──────────────────────────────────────────────────────

struct MarketScope<'a> {
    market: &'a str,
    /// `(deployment index, account)`.
    account: Option<(usize, &'a read::Account)>,
    account_reason: Option<String>,
    /// Whether `account=` named the account (else the market's default).
    picked: bool,
}

impl<'a> MarketScope<'a> {
    fn new(read: &'a RuntimeRead, market: &'a str, named: Option<&str>) -> MarketScope<'a> {
        let picked = named.is_some();
        match read.select_account(market, named) {
            Ok(found) => MarketScope {
                market,
                account: Some(found),
                account_reason: None,
                picked,
            },
            Err(reason) => MarketScope {
                market,
                account: None,
                account_reason: Some(reason),
                picked,
            },
        }
    }

    fn account_id(&self) -> Option<&str> {
        self.account.map(|(_, a)| a.account_id.as_str())
    }

    /// The facts of the deployment holding the account.
    fn home<'r>(&self, read: &'r RuntimeRead) -> Option<&'r Deployment> {
        self.account.map(|(index, _)| &read.deployments[index])
    }

    /// The selected account's venue.
    fn venue(&self, read: &RuntimeRead) -> Option<Venue> {
        self.account
            .map(|(index, account)| read.venue(index, account))
    }

    /// `account_id` · `accounts` · `broker` · `broker_blank_reason` of a
    /// market model.
    fn insert_selection(&self, read: &RuntimeRead, data: &mut Map<String, Value>) {
        data.insert(
            "account_id".into(),
            self.account_id()
                .map_or(Value::Null, |id| Value::String(id.to_string())),
        );
        data.insert("accounts".into(), read.accounts_json(self.market));
        let venue = self.venue(read);
        let (broker, reason) = match venue.as_ref().map(|v| (v.kind, v.reason.as_deref())) {
            None => (Value::Null, Value::from(self.account_reason.clone())),
            Some(("SHADOW", _)) => (
                Value::Null,
                Value::from("Shadow 가상 장부 — 브로커 계좌·브로커 주문 없음"),
            ),
            // The market's only account read as it always was (the Shadow
            // tab): its venue is unsettled, so no broker fields are declared
            // for it — `accounts[]` carries why.
            Some(("UNKNOWN", why)) if !self.picked => (
                Value::Null,
                Value::from(format!(
                    "실행 장소 미확인 — {}",
                    why.unwrap_or("저장된 실행 모드 없음")
                )),
            ),
            Some(_) => (
                json!({
                    "broker_cash": null,
                    "broker_cash_as_of": null,
                    "broker_order_id": null,
                    "unknown_orders": null,
                    "reconcile_divergence": null,
                    // The cells' reason (FIX-1025 gaps sweep: on the cells, not a gaps list).
                    "blank_reason": "모의 계좌의 증권사 현금·주문번호·미확인 주문·대조 차이는 모의투자 탭이 집행기 상태 기록에서 읽음 — 이 장부 모델에는 싣지 않음",
                }),
                Value::Null,
            ),
        };
        data.insert("broker".into(), broker);
        data.insert("broker_blank_reason".into(), reason);
    }
}

/// Why candidate facts of a market cannot be stated, when they cannot.
pub(super) fn candidate_blank(read: &RuntimeRead) -> Option<String> {
    if !read.config.configured() {
        return Some("러너 상태 폴더가 지정되지 않음".to_string());
    }
    if !read.instruments.configured() {
        return Some("배포 설정(--shadow-config)이 없어 후보의 시장을 정할 수 없음".to_string());
    }
    let unread: Vec<String> = read
        .deployments
        .iter()
        .filter(|d| d.facts.is_none())
        .map(|d| {
            d.runtime
                .reason
                .clone()
                .unwrap_or_else(|| "러너 기록을 읽지 못함".to_string())
        })
        .collect();
    join(&unread)
}

/// Candidates of every readable deployment attributed to `market`.
pub(super) fn market_candidates<'r>(
    read: &'r RuntimeRead,
    market: &str,
    open: bool,
) -> Vec<(&'r Candidate, &'r RuntimeFacts)> {
    read.deployments
        .iter()
        .filter_map(|d| d.facts.as_ref())
        .flat_map(|facts| {
            let list = if open {
                &facts.open
            } else {
                &facts.recently_closed
            };
            list.iter().map(move |c| (c, facts))
        })
        .filter(|(c, _)| read.market_of(&c.instrument_id) == Some(market))
        .collect()
}

/// The runner's own interest in `market` (lead 6e 2026-10-14: interest is read only from the
/// runner's statements), in two parts: the held venue symbols (`open_positions` with a quantity —
/// the `deploy.rs` held rule, oldest first) and the open candidates' that are not held, each
/// symbol once — the one rule the desk's calendar and the `interest-symbols` command
/// (`super::interest`) both read. A stopped runner's last statement is what its database holds.
/// Whether a lot still holds shares — a fully sold lot keeps its row at zero (`qty` "0").
fn lot_is_held(lot: &read::Lot) -> bool {
    lot.qty.bytes().any(|b| (b'1'..=b'9').contains(&b))
}

/// Whether an execd order row executed (the account record's rows): execd holds a fill row of it,
/// or its filled quantity is positive, or that quantity is unknown (never read as zero).
fn executed(row: &read::Row) -> bool {
    if row.get("has_fill_row") == Some(&Value::Bool(true)) {
        return true;
    }
    match row.get("filled_qty") {
        Some(Value::String(qty)) => {
            !qty.starts_with('-') && qty.bytes().any(|b| (b'1'..=b'9').contains(&b))
        }
        _ => true,
    }
}

pub(super) fn interest_parts(read: &RuntimeRead, market: &str) -> (Vec<String>, Vec<String>) {
    let held_ids = read
        .deployments
        .iter()
        .filter_map(|d| d.facts.as_ref())
        .flat_map(|facts| {
            facts
                .lots
                .iter()
                .rev()
                .filter(|lot| lot_is_held(lot))
                .map(|lot| lot.instrument_id.as_str())
        });
    let open_ids = market_candidates(read, market, true)
        .into_iter()
        .map(|(candidate, _)| candidate.instrument_id.as_str());
    let held = venue_symbols(read, market, held_ids, &[]);
    let open = venue_symbols(read, market, open_ids, &held);
    (held, open)
}

/// The runner's priority names in `market` (`stock-surface interest-symbols --priority-out`, lead
/// 2026-10-29 — what `stock-filings finnhub-earnings` reads first): the held venue symbols
/// ([`interest_parts`]' first part), then the open candidates at the scenario stage
/// (`SCENARIO_READY`) not held, each symbol once.
pub(super) fn interest_priority(read: &RuntimeRead, market: &str) -> Vec<String> {
    let (held, _) = interest_parts(read, market);
    let ready = market_candidates(read, market, true)
        .into_iter()
        .filter(|(candidate, _)| {
            matches!(
                candidate.record.state,
                stock_domain::candidate::CandidateState::ScenarioReady
            )
        })
        .map(|(candidate, _)| candidate.instrument_id.as_str());
    let scenario = venue_symbols(read, market, ready, &held);
    held.into_iter().chain(scenario).collect()
}

/// The venue symbols of `ids` in `market`, in order, each once and none of `known`.
fn venue_symbols<'a>(
    read: &RuntimeRead,
    market: &str,
    ids: impl Iterator<Item = &'a str>,
    known: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        if read.market_of(id) != Some(market) {
            continue;
        }
        if let Some(symbol) = read.instruments.symbol(id)
            && !known.iter().chain(&out).any(|seen| seen == symbol)
        {
            out.push(symbol.to_owned());
        }
    }
    out
}

pub(super) fn lanes_json(read: &RuntimeRead, market: &str) -> Value {
    let mut open: BTreeMap<(usize, usize), i64> = BTreeMap::new();
    for (candidate, _) in market_candidates(read, market, true) {
        let state = candidate.record.state.code();
        let s = CANDIDATE_STATES
            .iter()
            .position(|k| *k == state)
            .unwrap_or(0);
        let e = candidate
            .record
            .entry
            .map(|e| {
                ENTRY_STATES
                    .iter()
                    .position(|k| *k == e.code())
                    .map_or(usize::MAX, |i| i + 1)
            })
            .unwrap_or(0);
        *open.entry((s, e)).or_default() += 1;
    }
    let mut rows = Vec::new();
    let mut open_total = 0;
    for (s, state) in CANDIDATE_STATES.iter().enumerate().take(3) {
        let entries: Vec<Option<&str>> = if *state == "SCENARIO_READY" {
            ENTRY_STATES.iter().map(|e| Some(*e)).collect()
        } else {
            vec![None]
        };
        for entry in entries {
            let e = entry
                .and_then(|e| ENTRY_STATES.iter().position(|k| *k == e))
                .map_or(0, |i| i + 1);
            let count = open.get(&(s, e)).copied().unwrap_or(0);
            open_total += count;
            let mut row = json!({"state": state, "entry_state": entry, "count": count});
            blank::reason_nulls(&mut row, |_| {
                blank::not_applicable("진입 상태는 시나리오 준비(SCENARIO_READY) 레인에만 있음")
            });
            rows.push(row);
        }
    }
    let mut closed: BTreeMap<&str, i64> = BTreeMap::new();
    for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
        for (instrument, reason, count) in &facts.closed_counts {
            if read.market_of(instrument) == Some(market) {
                *closed.entry(reason.as_str()).or_default() += count;
            }
        }
    }
    let closed_total: i64 = closed.values().sum();
    let closed_rows: Vec<Value> = TERMINAL_REASONS
        .iter()
        .map(|reason| json!({"terminal_reason": reason, "count": closed.get(reason).copied().unwrap_or(0)}))
        .collect();
    json!({"open": rows, "closed": closed_rows, "open_total": open_total, "closed_total": closed_total})
}

pub(crate) fn waiting_order(a: &Candidate, b: &Candidate) -> std::cmp::Ordering {
    let expiry = |c: &Candidate| {
        c.record
            .scenario
            .as_ref()
            .map_or(i64::MAX, |s| s.coordinates().expiry_at_ns())
    };
    expiry(a)
        .cmp(&expiry(b))
        .then_with(|| a.record.id.as_str().cmp(b.record.id.as_str()))
}

fn unattributed_json(read: &RuntimeRead) -> Value {
    let mut instruments = BTreeSet::new();
    for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
        for candidate in &facts.open {
            if read.market_of(&candidate.instrument_id).is_none() {
                instruments.insert(candidate.instrument_id.clone());
            }
        }
    }
    let count: usize = read
        .deployments
        .iter()
        .filter_map(|d| d.facts.as_ref())
        .map(|f| {
            f.open
                .iter()
                .filter(|c| read.market_of(&c.instrument_id).is_none())
                .count()
        })
        .sum();
    json!({"count": count, "instruments": instruments.into_iter().collect::<Vec<_>>()})
}

/// The candidate funnel of `market` as far as the runner states it
/// (plan/UI.md §16, 2026-09-29): the open candidates at each stage now
/// (a candidate at a later stage counts at every earlier one), the orders
/// waiting in the runtime now, and today's (market-local date) orders and
/// fills of the market account. Each stage names its basis; a stage the
/// runner has no fact for says why instead of a zero.
fn funnel_json(read: &RuntimeRead, scope: &MarketScope<'_>) -> Value {
    let market = scope.market;
    let open = market_candidates(read, market, true);
    let entry_rank = |c: &Candidate| {
        c.record
            .entry
            .and_then(|e| ENTRY_STATES.iter().position(|k| *k == e.code()))
    };
    let at_least = |min: usize| {
        open.iter()
            .filter(|(c, _)| {
                c.record.state.code() == "SCENARIO_READY" && entry_rank(c).is_some_and(|r| r >= min)
            })
            .count()
    };
    let ready = open
        .iter()
        .filter(|(c, _)| c.record.state.code() == "SCENARIO_READY")
        .count();
    let stage = |key: &str, count: Option<usize>, basis: &str, reason: Option<String>| json!({"stage": key, "count": count, "basis": basis, "blank_reason": reason});
    let today = local_date(market, read.now_ns());
    let account = scope.account_id();
    let home = scope.home(read);
    let runtime_facts = home.and_then(|d| d.facts.as_ref());
    let exec = home.and_then(|d| d.exec.as_ref());
    let no_account = || {
        scope
            .account_reason
            .clone()
            .unwrap_or_else(|| "이 시장 계좌 없음".to_string())
    };
    let waiting_orders = match (account, runtime_facts) {
        (Some(account), Some(facts)) => Some(
            facts
                .pending_buys
                .iter()
                .filter(|(a, _)| a == account)
                .count()
                + facts
                    .open_orders
                    .iter()
                    .filter(|(a, _)| a == account)
                    .count(),
        ),
        _ => None,
    };
    let is_today = |ns: Option<i64>| {
        ns.and_then(|ns| local_date(market, ns))
            .is_some_and(|d| Some(&d) == today.as_ref())
    };
    let orders_today = match (account, exec) {
        (Some(account), Some(exec)) => Some(
            exec.orders
                .iter()
                .filter(|(a, row)| {
                    a == account
                        && is_today(
                            row.get("submitted_at")
                                .and_then(Value::as_str)
                                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                                .and_then(|t| t.timestamp_nanos_opt()),
                        )
                })
                .count(),
        ),
        _ => None,
    };
    let fills_today = match (account, exec) {
        (Some(account), Some(exec)) => Some(
            exec.fills
                .iter()
                .filter(|f| f.account_id == account && is_today(Some(f.occurred_at_ns)))
                .count(),
        ),
        _ => None,
    };
    let candidates_reason = candidate_blank(read);
    let candidate_stage = |key: &str, count: usize| {
        stage(
            key,
            candidates_reason.is_none().then_some(count),
            "OPEN_NOW",
            candidates_reason.clone(),
        )
    };
    let account_stage = |key: &str, count: Option<usize>, basis: &str, db: &str| {
        let reason = count.is_none().then(|| {
            if account.is_none() {
                no_account()
            } else {
                format!("{}을 읽지 못함", read::db_text(db))
            }
        });
        stage(key, count, basis, reason)
    };
    json!({
        "date": today,
        "stages": [
            candidate_stage("CANDIDATES", open.len()),
            candidate_stage("SCENARIO_READY", ready),
            candidate_stage("ARMED", at_least(1)),
            candidate_stage("TRIGGERED", at_least(2)),
            account_stage("ORDERS_WAITING", waiting_orders, "OPEN_NOW", read::RUNTIME_DB),
            account_stage("ORDERS_TODAY", orders_today, "TODAY", read::EXECUTION_DB),
            account_stage("FILLS_TODAY", fills_today, "TODAY", read::EXECUTION_DB),
        ],
        "rule": "열린 후보는 지금 상태(뒤 단계에 있는 후보는 앞 단계에도 센다 · 진입 조건 대기 이후 = 진입 조건 대기·진입 신호·주문 대기·보유 중, 진입 신호 이후 = 진입 신호·주문 대기·보유 중) · 주문 대기 = 러너의 매수 대기·열린 주문 · 오늘 주문·체결 = 시장 현지 날짜의 이 시장 계좌 주문(제출 시각)·체결",
    })
}

fn timeline_json(read: &RuntimeRead, scope: &MarketScope<'_>, names: &NameIndex) -> Vec<Value> {
    let market = scope.market;
    let mut events: Vec<(i64, u8, String, Value)> = Vec::new();
    let mut push_candidate = |candidate: &Candidate| {
        let record = &candidate.record;
        let base = |at: i64, state: &str, terminal: Option<&str>| {
            let market_of = read.instruments.market(&candidate.instrument_id);
            let symbol = read.instruments.symbol(&candidate.instrument_id);
            let (name, reason) = named(names, market_of, symbol);
            let mut row = json!({
                "at": at_ns(at),
                "kind": "CANDIDATE",
                "state": state,
                "terminal_reason": terminal,
                "candidate_id": record.id.as_str(),
                // The candidate's entry state now (its record), on each of its rows (FIX-1021 B4).
                "entry_state": record.entry.map(|e| e.code()),
                "instrument_id": candidate.instrument_id,
                "symbol": symbol,
                "name": name,
                "blank_reason": reason,
            });
            if row["entry_state"].is_null() {
                row["entry_state_blank_reason"] =
                    blank::not_applicable("시나리오 준비(SCENARIO_READY) 전 후보 — 진입 상태 없음");
            }
            row
        };
        let id = record.id.as_str().to_string();
        let created = record.created.decision_at_ns();
        events.push((created, 0, id.clone(), base(created, "DISCOVERED", None)));
        if let Some(at) = record.observing_at_ns {
            events.push((at, 1, id.clone(), base(at, "OBSERVING", None)));
        }
        if let Some(at) = record.ready_at_ns {
            events.push((at, 2, id.clone(), base(at, "SCENARIO_READY", None)));
        }
        if let Some(terminal) = record.terminal {
            events.push((
                terminal.at_ns,
                3,
                id,
                base(terminal.at_ns, "CLOSED", Some(terminal.reason.code())),
            ));
        }
    };
    for (candidate, _) in market_candidates(read, market, true) {
        push_candidate(candidate);
    }
    for (candidate, _) in market_candidates(read, market, false) {
        push_candidate(candidate);
    }
    if let (Some(account), Some(home)) = (scope.account_id(), scope.home(read))
        && let Some(exec) = &home.exec
    {
        for fill in exec.fills.iter().filter(|f| f.account_id == account) {
            let mut row = fill_row(fill, &read.instruments, names, &home.fill_candidates);
            if let Value::Object(map) = &mut row {
                map.insert("at".into(), at_value(Some(fill.occurred_at_ns)));
                map.insert("kind".into(), Value::String("FILL".into()));
            }
            events.push((fill.occurred_at_ns, 5, fill.fill_id.clone(), row));
        }
    }
    events.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    events
        .into_iter()
        .take(TIMELINE_CAP)
        .map(|(_, _, _, row)| row)
        .collect()
}

/// `ui.runtime_auto.v1` for `market` and its default (paper) account.
pub fn auto(read: &RuntimeRead, market: &str, names: &NameIndex) -> ModelOutput {
    auto_for(read, market, None, names, None)
}

/// [`auto`] with the desk's lake reads (`reads`: the daily closes a mark falls back to — the
/// importer tick's model, [`display::Book`]).
pub fn auto_reading(
    read: &RuntimeRead,
    market: &str,
    names: &NameIndex,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> ModelOutput {
    auto_for(read, market, None, names, reads)
}

/// `ui.runtime_auto.v1` for `market` and the account `pick` (`None` = the
/// market's default (paper) account, [`RuntimeRead::select_account`]). The
/// candidates and lanes are the market's (the runtime keeps no account on a
/// candidate); the account, control, positions, today and the timeline's fills
/// are the selected account's. Generation 29 keeps no no-trade ledger and no
/// decision tape, so the model carries neither.
pub fn auto_for(
    read: &RuntimeRead,
    market: &str,
    pick: Option<&str>,
    names: &NameIndex,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> ModelOutput {
    let (source, _) = read.source_block_for(Some(market), pick);
    let scope = MarketScope::new(read, market, pick);
    // The account's broker read: its holding rows mark the held symbols (`display::BROKER_ROW`) and
    // the `pnl` block reads it — the same marks and figures as the account answer's.
    let broker_read = scope.account.map(|(index, account)| {
        broker_book::block_marked(
            read,
            index,
            market,
            &account.account_id,
            &account.currency,
            names,
        )
    });
    let book = display::Book::new(&read.config, &read.instruments, reads, read.now_ns())
        .with_broker_rows(broker_read.as_ref().and_then(|r| r.marks.clone()));
    let shown = book.display();
    let mut data = Map::new();
    data.insert("market".into(), Value::String(market.to_string()));
    data.insert("runtime_source".into(), source);
    scope.insert_selection(read, &mut data);
    data.insert(
        "account".into(),
        scope.account.map_or(Value::Null, |(_, a)| account_json(a)),
    );
    data.insert(
        "account_blank_reason".into(),
        scope
            .account_reason
            .clone()
            .map_or(Value::Null, Value::String),
    );
    let control = scope.account.map(|(index, account)| {
        let facts = read.deployments[index].facts.as_ref();
        control_json(
            facts.and_then(|f| f.controls.get(&account.account_id)),
            facts.and_then(|f| f.control_views.get(&account.account_id)),
        )
    });
    if control.is_none() {
        data.insert(
            "control_blank_reason".into(),
            scope
                .account_reason
                .clone()
                .map_or(Value::Null, Value::String),
        );
    }
    data.insert("control".into(), control.unwrap_or(Value::Null));

    let blank = candidate_blank(read);
    let mut defects: Vec<&read::Defect> = Vec::new();
    for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
        defects.extend(facts.defects.iter());
    }
    match &blank {
        Some(reason) => {
            for key in ["lanes", "waiting", "observing"] {
                data.insert(key.into(), Value::Null);
                data.insert(format!("{key}_blank_reason"), Value::String(reason.clone()));
            }
            data.insert(
                "candidates_blank_reason".into(),
                Value::String(reason.clone()),
            );
        }
        None => {
            data.insert("lanes".into(), lanes_json(read, market));
            let open = market_candidates(read, market, true);
            let mut waiting: Vec<(&Candidate, &RuntimeFacts)> = open
                .iter()
                .copied()
                .filter(|(c, _)| {
                    c.record.state.code() == "SCENARIO_READY"
                        && c.record.entry.map(|e| e.code()) != Some("ACTIVE")
                })
                .collect();
            waiting.sort_by(|a, b| waiting_order(a.0, b.0));
            let now_ns = read.now_ns();
            // 정민님 2026-10-22: only the rows near their line (or working) in full, the rest
            // counted by why (`focus`) — the US list held 1,729 and was cut silently. A row is
            // built only when the split carries it, as the page lists it (AUTO_CANDIDATE_KEYS).
            let focus = focus::Focus::read(&read.config.state_dirs, now_ns);
            let judged = |rows: &[(&Candidate, &RuntimeFacts)]| -> Vec<Option<&'static str>> {
                rows.iter()
                    .map(|(c, _)| {
                        focus.verdict(
                            &c.instrument_id,
                            c.record.state.code(),
                            c.record.entry.map(|e| e.code()),
                        )
                    })
                    .collect()
            };
            let listed = |(c, facts): (&Candidate, &RuntimeFacts)| {
                let mut row = candidate_row(c, &read.instruments, Some(&facts.families), names);
                display::decorate_candidate(&mut row, shown);
                list_row(row, &AUTO_CANDIDATE_KEYS)
            };
            let verdicts = judged(&waiting[..]);
            focus::insert_built(
                &mut data, "waiting", waiting, verdicts, &focus, LIST_CAP, &listed,
            );
            let observing: Vec<(&Candidate, &RuntimeFacts)> = open
                .iter()
                .copied()
                .filter(|(c, _)| matches!(c.record.state.code(), "DISCOVERED" | "OBSERVING"))
                .collect();
            let verdicts = judged(&observing[..]);
            focus::insert_built(
                &mut data,
                "observing",
                observing,
                verdicts,
                &focus,
                LIST_CAP,
                &listed,
            );
            data.insert("candidates_blank_reason".into(), Value::Null);
        }
    }
    data.insert("unattributed".into(), unattributed_json(read));
    data.insert("funnel".into(), funnel_json(read, &scope));

    // Positions and today are the market account's.
    match (
        scope.account,
        scope.home(read).and_then(|d| d.facts.as_ref()),
    ) {
        (Some((_, account)), Some(facts)) => {
            // Each lot as the page lists it ([`AUTO_POSITION_KEYS`]): its valuation, thesis and
            // management are the position drawer's (`ui.runtime_position.v1`) and the
            // portfolio's, read on request.
            let rows: Vec<Value> = facts
                .positions
                .iter()
                .filter(|p| p.account_id == account.account_id)
                .map(|p| {
                    list_row(
                        position_row(p, &read.instruments, names),
                        &AUTO_POSITION_KEYS,
                    )
                })
                .collect();
            capped(&mut data, "positions", rows, LIST_CAP);
            data.insert(
                "risk_budget".into(),
                truth::risk_budget_json(account, &facts.positions),
            );
            data.insert("valuation".into(), shown.account(&account.account_id));
            data.insert(
                "closed_positions".into(),
                Value::from(
                    facts
                        .closed_positions
                        .get(&account.account_id)
                        .copied()
                        .unwrap_or(0),
                ),
            );
            data.insert("positions_blank_reason".into(), Value::Null);
        }
        _ => {
            let why = scope
                .account_reason
                .clone()
                .map_or(Value::Null, Value::String);
            for key in ["positions", "risk_budget", "valuation", "closed_positions"] {
                data.insert(key.into(), Value::Null);
                data.insert(format!("{key}_blank_reason"), why.clone());
            }
        }
    }
    // The setup strip's 오늘 실현 · 누적 실현 are the account's `pnl` block (2026-10-28) — the same
    // figures as the account answer's, the P&L page's and the fill list's total.
    let (pnl_block, pnl_why) = pnl_of(read, &scope, broker_read.as_ref(), shown);
    data.insert("pnl".into(), pnl_block);
    data.insert("pnl_blank_reason".into(), pnl_why);
    data.insert("today".into(), today_json(read, &scope));
    data.insert(
        "timeline".into(),
        Value::Array(timeline_json(read, &scope, names)),
    );
    // FIX-1025 gaps sweep: notes about what this model does not carry are not gaps.
    data.insert("gaps".into(), Value::Array(Vec::new()));
    data.insert("row_defects".into(), defects_json(&defects));
    ModelOutput {
        data: Value::Object(data),
        files: read.files(),
        volatile: &[],
    }
}

/// The `pnl` block ([`account_pnl`]) of the scope's account from the answer's one broker read
/// (`broker`) and its marks (`shown`, a book built with that read's rows), and the poll's realized
/// set; `(null, why)` without an account.
fn pnl_of(
    read: &RuntimeRead,
    scope: &MarketScope<'_>,
    broker: Option<&broker_book::BookRead>,
    shown: display::Display<'_>,
) -> (Value, Value) {
    let (Some((index, account)), Some(broker)) = (scope.account, broker) else {
        return (
            Value::Null,
            json!(
                scope
                    .account_reason
                    .clone()
                    .unwrap_or_else(|| "이 시장의 계좌를 정하지 못함".to_string())
            ),
        );
    };
    let deployment = &read.deployments[index];
    let realized = deployment
        .realized
        .get(&account.account_id)
        .ok_or_else(|| {
            deployment
                .runtime
                .reason
                .clone()
                .unwrap_or_else(|| format!("{}을 읽지 못함", read::db_text(read::RUNTIME_DB)))
        });
    let block = account_pnl::block(&account_pnl::Inputs {
        account,
        broker_book: &broker.block,
        broker_why: None,
        balance: broker.balance.as_ref(),
        shown,
        realized,
        session: account_pnl::session_today(&read.config, &account.market, read.now_ns()),
        now_ns: read.now_ns(),
    });
    (block, Value::Null)
}

fn today_json(read: &RuntimeRead, scope: &MarketScope<'_>) -> Value {
    let market = scope.market;
    let Some(date) = local_date(market, read.now_ns()) else {
        return Value::Null;
    };
    let fills = match (
        scope.account_id(),
        scope.home(read).and_then(|d| d.exec.as_ref()),
    ) {
        (Some(account), Some(exec)) => {
            let today: Vec<&read::Fill> = exec
                .fills
                .iter()
                .filter(|f| {
                    f.account_id == account
                        && local_date(market, f.occurred_at_ns).as_deref() == Some(date.as_str())
                })
                .collect();
            json!({
                "buy": today.iter().filter(|f| f.side == "BUY").count(),
                "sell": today.iter().filter(|f| f.side == "SELL").count(),
            })
        }
        _ => Value::Null,
    };
    let fills_reason = fills.is_null().then(|| {
        scope
            .account_reason
            .clone()
            .unwrap_or_else(|| format!("{}을 읽지 못함", read::db_text(read::EXECUTION_DB)))
    });
    json!({"date": date, "fills": fills, "fills_blank_reason": fills_reason})
}

// ── ui.runtime_account.v1 ───────────────────────────────────────────────────

/// `ui.runtime_account.v1` for `market`, without a USD/KRW rate: `combined`
/// is then `null` with its reason ([`account_with_fx`]).
pub fn account(read: &RuntimeRead, market: &str, names: &NameIndex) -> ModelOutput {
    account_with_fx(
        read,
        market,
        names,
        &display::fx_from_strip(&Value::Null),
        None,
    )
}

/// `ui.runtime_account.v1` for `market`; `fx` is the desk strip's USD/KRW
/// ([`display::fx_from_strip`]), used only for the display-only `combined`.
pub fn account_with_fx(
    read: &RuntimeRead,
    market: &str,
    names: &NameIndex,
    fx: &Value,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> ModelOutput {
    account_model(read, market, None, names, Some(fx), reads)
}

/// `ui.runtime_account.v1` for `market` and the account `pick`
/// ([`auto_for`]). With `fx` (the market's default account only) `combined`
/// is the display-only KR+US sum of the two markets' default accounts; a picked
/// account's model carries no sum (`fx` · `combined` `null`, the reason in
/// `combined_blank_reason`) — that sum is the default accounts', not this
/// account's.
fn account_model(
    read: &RuntimeRead,
    market: &str,
    pick: Option<&str>,
    names: &NameIndex,
    fx: Option<&Value>,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> ModelOutput {
    let (source, _) = read.source_block_for(Some(market), pick);
    let scope = MarketScope::new(read, market, pick);
    let mut data = Map::new();
    data.insert("market".into(), Value::String(market.to_string()));
    data.insert("runtime_source".into(), source);
    scope.insert_selection(read, &mut data);
    data.insert(
        "account".into(),
        scope.account.map_or(Value::Null, |(_, a)| account_json(a)),
    );
    data.insert(
        "account_blank_reason".into(),
        scope
            .account_reason
            .clone()
            .map_or(Value::Null, Value::String),
    );
    let home = scope.home(read);
    let facts = home.and_then(|d| d.facts.as_ref());
    let exec = home.and_then(|d| d.exec.as_ref());
    let account_id = scope.account_id().unwrap_or_default().to_string();
    // The account as the broker states it (FIX-1025 E5) — the screen's account truth, beside the
    // selection's `broker` (the paper tab's broker fields, `insert_selection`).
    let mut files = read.files();
    // Its holding rows are the held symbols' mark too (`display::BROKER_ROW`, 2026-10-28): the
    // same answer the block shows, read once.
    let broker_read = match scope.account {
        Some((index, account)) => {
            let book_read = broker_book::block_marked(
                read,
                index,
                market,
                &account.account_id,
                &account.currency,
                names,
            );
            data.insert("broker_book".into(), book_read.block.clone());
            data.insert("broker_book_blank_reason".into(), Value::Null);
            files.push(book_read.file.clone());
            Some(book_read)
        }
        None => {
            data.insert("broker_book".into(), Value::Null);
            data.insert(
                "broker_book_blank_reason".into(),
                json!(
                    scope
                        .account_reason
                        .clone()
                        .unwrap_or_else(|| "이 시장의 계좌를 정하지 못함".to_string())
                ),
            );
            None
        }
    };
    let book = display::Book::new(&read.config, &read.instruments, reads, read.now_ns())
        .with_broker_rows(broker_read.as_ref().and_then(|r| r.marks.clone()));
    let shown = book.display();
    // 정민님 2026-10-28 ("한곳에서 불러서 계산"): the account's P&L in one block, from this read.
    let (pnl_block, pnl_why) = pnl_of(read, &scope, broker_read.as_ref(), shown);
    data.insert("pnl".into(), pnl_block);
    data.insert("pnl_blank_reason".into(), pnl_why);
    data.insert(
        "control".into(),
        scope.account.map_or(Value::Null, |_| {
            control_json(
                facts.and_then(|f| f.controls.get(&account_id)),
                facts.and_then(|f| f.control_views.get(&account_id)),
            )
        }),
    );
    let with_names = |mut row: read::Row| {
        let instrument = row
            .get("instrument_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(instrument) = instrument {
            let symbol = read.instruments.symbol(&instrument).map(str::to_string);
            let (name, reason) = named(
                names,
                read.instruments.market(&instrument),
                symbol.as_deref(),
            );
            row.insert("symbol".into(), symbol.map_or(Value::Null, Value::String));
            row.insert("name".into(), name);
            row.insert(
                "blank_reason".into(),
                reason.map_or(Value::Null, Value::String),
            );
        }
        if row.get("limit_price").is_some_and(Value::is_null) {
            let reason = if row.get("order_kind").and_then(Value::as_str) == Some("MARKET") {
                blank::not_applicable("시장가 주문 — 지정가 없음")
            } else {
                blank::unjudgeable(
                    "주문 행에 지정가 없음",
                    "execution.sqlite orders limit_price",
                    "값 없음",
                )
            };
            row.insert("limit_price_blank_reason".into(), reason);
        }
        Value::Object(row)
    };
    let mine = |rows: &[(String, read::Row)]| -> Vec<Value> {
        rows.iter()
            .filter(|(account, _)| *account == account_id)
            .map(|(_, row)| with_names(row.clone()))
            .collect()
    };
    match facts {
        Some(facts) if scope.account.is_some() => {
            // Held lots only: a fully sold lot keeps its open_positions row at zero shares, and the
            // order ticket read such a row as a holding ("보유 0주", 정민님 10-28).
            let lots: Vec<Value> = facts
                .lots
                .iter()
                .filter(|lot| lot.account_id == account_id && lot_is_held(lot))
                .map(|lot| {
                    let symbol = read.instruments.symbol(&lot.instrument_id);
                    let (name, reason) = named(names, Some(lot.market.as_str()), symbol);
                    // The stop in force (position_state): the order popup draws it and a person's
                    // STOP_RAISE must go above it (§9-3, raise-only).
                    let position = facts
                        .positions
                        .iter()
                        .find(|p| p.position_id == lot.position_id);
                    let state = position.map(|p| &p.state);
                    // The runner's record beside the reducer: a person's take-profit line (§9-3 U9 —
                    // the popup lists its resting order and moves it by its line) and who opened
                    // the lot (origin, de a9dfc7d9d).
                    let memory = lot_memory(facts, &lot.position_id);
                    let (tp_line, tp_why) = sidecar_cell(
                        memory.as_ref(),
                        "익절선",
                        |m| m.human_tp().map(|line| Value::String(fixed(line))),
                        "익절선 없음 — 사람이 정하지 않았거나 해제함",
                    );
                    let (origin, origin_why) = origin_cell(memory.as_ref());
                    let stop = state.and_then(|s| s.stop()).map(fixed);
                    let stop_why = match (state, &stop) {
                        (_, Some(_)) => Value::Null,
                        (None, None) => blank::unjudgeable(
                            "러너 관리 상태(position_state)에 이 로트가 없음 — 손절가를 읽을 행이 없음",
                            "runtime.sqlite position_state",
                            "행 없음",
                        ),
                        (Some(_), None) => blank::not_applicable("이 로트에는 손절가가 없음 — 손절 없는 슬리브"),
                    };
                    json!({
                        "position_id": lot.position_id,
                        "instrument_id": lot.instrument_id,
                        "symbol": symbol,
                        "name": name,
                        "qty": lot.qty,
                        "avg_price": lot.avg_price,
                        "strategy": lot.strategy,
                        "package_version": lot.package_version,
                        "scenario_id": lot.scenario_id,
                        "scenario_revision": lot.scenario_revision,
                        "opened_at": at_ns(lot.opened_at_ns),
                        "updated_at": at_ns(lot.updated_at_ns),
                        "state_revision": lot.state_revision,
                        "valuation": shown.lot(&lot.position_id, &lot.instrument_id),
                        "stop": stop,
                        "stop_blank_reason": stop_why,
                        "tp_line": tp_line,
                        "tp_line_blank_reason": tp_why,
                        "origin": origin,
                        "origin_blank_reason": origin_why,
                        "blank_reason": reason,
                    })
                })
                .collect();
            data.insert("lots".into(), Value::Array(lots));
            data.insert("valuation".into(), shown.account(&account_id));
            data.insert(
                "reservations".into(),
                Value::Array(mine(&facts.reservations)),
            );
            data.insert(
                "pending_buys".into(),
                Value::Array(mine(&facts.pending_buys)),
            );
            // Each open order as a person's ORDER_CANCEL / ORDER_MODIFY reads it (§9-3): the
            // order popup offers a cancel or a correction on a person's working order only.
            let open_orders: Vec<Value> = mine(&facts.open_orders)
                .into_iter()
                .map(|mut row| {
                    put_order_reading(&mut row, &facts.order_readings);
                    row
                })
                .collect();
            data.insert("open_orders".into(), Value::Array(open_orders));
            data.insert("book_blank_reason".into(), Value::Null);
        }
        _ => {
            for key in [
                "lots",
                "valuation",
                "reservations",
                "pending_buys",
                "open_orders",
            ] {
                data.insert(key.into(), Value::Null);
            }
            data.insert(
                "book_blank_reason".into(),
                Value::String(
                    scope.account_reason.clone().unwrap_or_else(|| {
                        format!("{}을 읽지 못함", read::db_text(read::RUNTIME_DB))
                    }),
                ),
            );
        }
    }
    // 정민님 2026-10-28: the account's money in one block — the broker's total and holdings, the
    // runner's working buys and plan reservation ([`capital`]).
    let (capital, capital_why) = match scope.account {
        Some((index, account)) => {
            let deployment = &read.deployments[index];
            let working = match data.get("reservations").and_then(Value::as_array) {
                Some(rows) => capital::working_of(rows, &account.account_id),
                None => Err(blank::unjudgeable(
                    data.get("book_blank_reason")
                        .and_then(Value::as_str)
                        .unwrap_or("러너 예약을 읽지 못함")
                        .to_string(),
                    "runtime.sqlite capital_reservations",
                    "읽지 못함",
                )),
            };
            let plan = capital::plan_read(
                &deployment.state_dir,
                &account.account_id,
                u8::try_from(account.scale).unwrap_or(u8::MAX),
                deployment
                    .facts
                    .as_ref()
                    .and_then(|facts| facts.heartbeat.as_ref()),
                read.now_ns(),
            );
            let block = capital::block(&capital::Inputs {
                currency: &account.currency,
                broker_book: data.get("broker_book").unwrap_or(&Value::Null),
                broker_why: data.get("broker_book_blank_reason").and_then(Value::as_str),
                working,
                read_at: at_ns(read.now_ns()),
                plan,
            });
            (block, Value::Null)
        }
        None => (
            Value::Null,
            json!(
                scope
                    .account_reason
                    .clone()
                    .unwrap_or_else(|| "이 시장의 계좌를 정하지 못함".to_string())
            ),
        ),
    };
    data.insert("capital".into(), capital);
    data.insert("capital_blank_reason".into(), capital_why);
    let live = read.instruments.is_live(&account_id);
    match exec {
        // A live account's orders and fills are its own execd's (`live-execd/execution.sqlite`),
        // never this deployment's Shadow / paper book: an empty list here would read as none.
        _ if live && scope.account.is_some() => {
            data.insert("orders".into(), Value::Null);
            data.insert("unexecuted_orders".into(), Value::Null);
            data.insert("fills".into(), Value::Null);
            data.insert(
                "execution_blank_reason".into(),
                Value::String(
                    "실거래 계좌 — 주문 · 체결은 실거래 집행의 장부에 있음(자동매매 페이지의 실거래 장부)"
                        .to_string(),
                ),
            );
        }
        Some(exec) if scope.account.is_some() => {
            // The order and fill record lists executions (정민님 2026-10-28 "매수 0 매도 0 이딴 게
            // 체결기록에 왜 있노"): an order is a row when it executed — a filled share, or a fill row
            // of its own — or when its filled quantity is unknown (never read as zero). An order that
            // executed nothing is no row: ended (rejected, cancelled unfilled) it is counted in
            // `unexecuted_orders`; working, it is the account's `open_orders` (the position window).
            let orders: Vec<Value> = exec
                .orders
                .iter()
                .filter(|(account, row)| *account == account_id && executed(row))
                .take(ACCOUNT_ORDERS)
                .map(|(_, row)| with_names(row.clone()))
                .collect();
            let unexecuted: Vec<Value> = exec
                .unexecuted
                .iter()
                .filter(|u| u.account_id == account_id)
                .map(|u| {
                    json!({
                        "state": u.state,
                        "count": u.count,
                        "last_at": rfc3339_micros(u.last_at_ns.div_euclid(1_000)),
                    })
                })
                .collect();
            data.insert("unexecuted_orders".into(), Value::Array(unexecuted));
            let fills: Vec<Value> = exec
                .fills
                .iter()
                .filter(|f| f.account_id == account_id)
                .take(ACCOUNT_FILLS)
                .map(|f| {
                    let mut row = fill_row(
                        f,
                        &read.instruments,
                        names,
                        home.map_or(&read::FillCandidates::new(), |d| &d.fill_candidates),
                    );
                    match home {
                        Some(home) => home.fill_ledger.put(&mut row, f, market),
                        None => fill_pnl::FillLedger::unread(format!(
                            "{}을 열지 못함",
                            read::db_text(read::RUNTIME_DB)
                        ))
                        .put(&mut row, f, market),
                    }
                    row
                })
                .collect();
            data.insert("orders".into(), Value::Array(orders));
            data.insert("fills".into(), Value::Array(fills));
            data.insert("execution_blank_reason".into(), Value::Null);
        }
        _ => {
            data.insert("orders".into(), Value::Null);
            data.insert("unexecuted_orders".into(), Value::Null);
            data.insert("fills".into(), Value::Null);
            data.insert(
                "execution_blank_reason".into(),
                Value::String(scope.account_reason.clone().unwrap_or_else(|| {
                    format!("{}을 읽지 못함", read::db_text(read::EXECUTION_DB))
                })),
            );
        }
    }
    // No count of unexecuted orders where the orders were not read: the record's reason.
    let unexecuted_why = match data.get("unexecuted_orders") {
        Some(Value::Array(_)) => Value::Null,
        _ => data
            .get("execution_blank_reason")
            .cloned()
            .unwrap_or(Value::Null),
    };
    data.insert("unexecuted_orders_blank_reason".into(), unexecuted_why);
    let mut defects: Vec<&read::Defect> = Vec::new();
    if let Some(facts) = facts {
        defects.extend(facts.defects.iter().filter(|d| d.table == "position_state"));
    }
    // FIX-1025 gaps sweep: only a missing value of a drawn cell, with which input and why — no
    // notes about what this model does not carry.
    let gaps: Vec<Value> = Vec::new();
    data.insert("gaps".into(), Value::Array(gaps));
    match fx {
        Some(fx) => {
            data.insert("fx".into(), fx.clone());
            data.insert("combined".into(), display::combined(read, fx, shown));
            data.insert("combined_blank_reason".into(), Value::Null);
        }
        None => {
            data.insert("fx".into(), Value::Null);
            data.insert("combined".into(), Value::Null);
            data.insert(
                "combined_blank_reason".into(),
                Value::from(
                    "계좌 지정 조회 — 국장+미장 표시용 합산은 두 시장 기본(모의) 계좌의 것이라 기본 조회(account 없이)에만 실음",
                ),
            );
        }
    }
    data.insert("row_defects".into(), defects_json(&defects));
    ModelOutput {
        data: Value::Object(data),
        files,
        volatile: &[],
    }
}

// ── ui.runtime_health.v1 · ui.safety.v1.runner ──────────────────────────────

/// How fresh a supervisor document is at `now`.
fn supervisor_fresh(
    doc: &crate::supervisor::health::SupervisorHealth,
    now_ns: i64,
) -> Result<(), String> {
    let budget_ns = i64::try_from(doc.health_stale_after_ms)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000_000);
    if now_ns.saturating_sub(doc.observed_at_ns) > budget_ns {
        return Err(format!(
            "감독기 문서가 {} 이후 갱신되지 않음(기준 {}ms) — 감독기가 멈췄을 수 있음",
            kst_text_or_raw(doc.observed_at_ns.div_euclid(NANOS_PER_MICRO)),
            doc.health_stale_after_ms
        ));
    }
    Ok(())
}

/// The supervisor judgement of one deployment: `(alive, pid, lifecycle,
/// last_check_ns, heartbeat_age_sec, broker_write_capable, reason)`.
pub(super) struct RunnerFacts {
    pub(super) alive: Option<bool>,
    pid: Option<u32>,
    pub(super) lifecycle: Option<String>,
    last_check_ns: Option<i64>,
    heartbeat_age_sec: Option<f64>,
    broker_write_capable: Option<bool>,
    /// Why `broker_write_capable` is not known once the runner's own documents were read (the
    /// executor's document absent, unreadable, without its state or without the flag); an
    /// earlier stop leaves it `None` and `reason` says why.
    broker_write_reason: Option<String>,
    pub(super) reason: Option<String>,
    /// The supervisor document's phase, time and whether it is stale — stale only
    /// matters for a phase that should still be writing (module doc of
    /// [`runner_facts`]).
    supervisor_phase: Option<&'static str>,
    supervisor_observed_ns: Option<i64>,
    supervisor_stale: Option<bool>,
}

/// The judgement of one state directory's supervisor documents — also what
/// the operator-command gate asks before it forwards (plan/UI.md §22).
///
/// A supervisor in a live phase (STARTING … STOPPING) writes its document on a
/// budget; past it the document is frozen and nothing it says is a fact now
/// (`alive` unknown, `supervisor_stale` true). A supervisor that has **stopped**
/// (phase STOPPED or FAILED) writes no more: its last document — and the
/// runtime child's last document beside it — stays the standing fact until the
/// next start, so the judgement reads them as usual (not running, the child's
/// lifecycle), with `supervisor_stale` false and the document's time.
pub(super) fn runner_facts(health: &HealthDocs, now_ns: i64) -> RunnerFacts {
    let mut out = RunnerFacts {
        alive: None,
        pid: None,
        lifecycle: None,
        last_check_ns: None,
        heartbeat_age_sec: None,
        broker_write_capable: None,
        broker_write_reason: None,
        reason: None,
        supervisor_phase: None,
        supervisor_observed_ns: None,
        supervisor_stale: None,
    };
    let supervisor = match &health.stockctl {
        Doc::Missing => {
            out.reason = Some(
                "감독기 문서(health/stockctl.json) 없음 — stockctl 이 이 폴더를 감독하지 않음"
                    .into(),
            );
            return out;
        }
        Doc::Unreadable(reason) => {
            out.reason = Some(format!("감독기 문서를 읽을 수 없음 — {reason}"));
            return out;
        }
        Doc::Loaded(doc, _) => doc,
    };
    let terminal = matches!(supervisor.phase.code(), "FAILED" | "STOPPED");
    out.supervisor_phase = Some(supervisor.phase.code());
    out.supervisor_observed_ns = Some(supervisor.observed_at_ns);
    let fresh = supervisor_fresh(supervisor, now_ns);
    out.supervisor_stale = Some(fresh.is_err() && !terminal);
    if let Err(reason) = fresh
        && !terminal
    {
        out.reason = Some(reason);
        return out;
    }
    let child = match health.child("stock-runtime") {
        None | Some(Doc::Missing) => {
            out.reason = Some("stock-runtime 건강 문서 없음".into());
            if matches!(supervisor.phase.code(), "FAILED" | "STOPPED") {
                out.alive = Some(false);
                out.reason = Some(format!("감독기 단계 {}", supervisor.phase.code()));
            }
            return out;
        }
        Some(Doc::Unreadable(reason)) => {
            out.reason = Some(format!("stock-runtime 건강 문서를 읽을 수 없음 — {reason}"));
            return out;
        }
        Some(Doc::Loaded(doc, _)) => doc,
    };
    let meta = &child.supervisor;
    out.pid = meta.pid;
    out.last_check_ns = Some(meta.observed_at_ns);
    out.heartbeat_age_sec = meta
        .last_snapshot_ns
        .map(|at| (meta.observed_at_ns.saturating_sub(at)) as f64 / 1e9)
        .map(|age| (age * 10.0).round() / 10.0);
    let snapshot = child.snapshot.as_ref();
    out.lifecycle = snapshot
        .and_then(|s| s.get("lifecycle_state"))
        .and_then(Value::as_str)
        .map(str::to_string);
    // SB-48 D-6: the service that writes to a broker is execd — its own flag
    // (`READY`, not fenced, a paper venue taking orders); the runtime's is
    // always false. No execd document = not known, and why (the desk's 주문 권한 cell states
    // it — never a blank without a cause).
    let (capable, capable_why) = match health.child("stock-execd") {
        None | Some(Doc::Missing) => (
            None,
            Some(
                "집행기 건강 기록 없음 — 감독기가 이 배포의 집행기를 아직 띄우지 않았거나 기록 전"
                    .to_string(),
            ),
        ),
        Some(Doc::Unreadable(reason)) => (
            None,
            Some(format!("집행기 건강 기록을 읽지 못함 — {reason}")),
        ),
        Some(Doc::Loaded(execd, _)) => match execd.snapshot.as_ref() {
            None => (
                None,
                Some("집행기가 아직 상태를 내지 않음 — 기동 중이거나 첫 보고 전".to_string()),
            ),
            Some(snapshot) => match snapshot
                .get("broker_write_capable")
                .and_then(Value::as_bool)
            {
                Some(flag) => (Some(flag), None),
                None => (
                    None,
                    Some(
                        "집행기 상태에 주문 권한 값이 없음 — 이 값을 싣기 전 판본의 집행기"
                            .to_string(),
                    ),
                ),
            },
        },
    };
    out.broker_write_capable = capable;
    out.broker_write_reason = capable_why;
    let phase = supervisor.phase.code();
    let mut reasons = Vec::new();
    if matches!(phase, "FAILED" | "STOPPED") {
        reasons.push(format!("감독기 단계 {phase}"));
    }
    if !meta.running {
        reasons.push(match meta.exit_code {
            Some(code) => format!("stock-runtime 종료(코드 {code})"),
            None => "stock-runtime 가동 중 아님".to_string(),
        });
    }
    if meta.health_stale {
        reasons.push("stock-runtime 스냅샷이 감독기 기준보다 오래됨".to_string());
    }
    if snapshot.is_none() {
        reasons.push("stock-runtime 이 아직 스냅샷을 내지 않음".to_string());
    }
    if out.lifecycle.as_deref() == Some("STOPPED") {
        reasons.push("stock-runtime 수명 상태 STOPPED".to_string());
    }
    if let Some(fault) = &meta.fault {
        reasons.push(format!("감독기 판정 결함 — {fault}"));
    }
    out.alive = Some(reasons.is_empty());
    out.reason = join(&reasons);
    out
}

/// Seconds from `at_ns` to `now_ns`, one decimal.
fn age_sec(now_ns: i64, at_ns: i64) -> f64 {
    (now_ns.saturating_sub(at_ns) as f64 / 1e8).round() / 10.0
}

/// `ui.safety.v1.runner` from the Rust deployments (§16).
pub fn runner_block(read: &RuntimeRead) -> Value {
    let now_ns = read.now_ns();
    let per: Vec<(String, RunnerFacts)> = read
        .deployments
        .iter()
        .map(|d| {
            (
                d.state_dir.display().to_string(),
                runner_facts(&d.health, now_ns),
            )
        })
        .collect();
    let alive = if per.iter().any(|(_, f)| f.alive == Some(false)) {
        Some(false)
    } else if per.iter().all(|(_, f)| f.alive == Some(true)) && !per.is_empty() {
        Some(true)
    } else {
        None
    };
    let reasons: Vec<String> = per
        .iter()
        .filter_map(|(dir, f)| {
            f.reason.as_ref().map(|r| {
                if per.len() > 1 {
                    format!("{dir}: {r}")
                } else {
                    r.clone()
                }
            })
        })
        .collect();
    let first = per.first().map(|(_, f)| f);
    let broker = if per
        .iter()
        .any(|(_, f)| f.broker_write_capable == Some(true))
    {
        Some(true)
    } else if per
        .iter()
        .all(|(_, f)| f.broker_write_capable == Some(false))
        && !per.is_empty()
    {
        Some(false)
    } else {
        None
    };
    // Why the order capability is not known: each deployment that states no flag, by the
    // executor's document, else by the runner's own reason (an earlier stop of the read).
    let broker_why: Vec<String> = per
        .iter()
        .filter(|(_, f)| f.broker_write_capable.is_none())
        .map(|(dir, f)| {
            let why = f.broker_write_reason.clone().unwrap_or_else(|| {
                f.reason.as_ref().map_or_else(
                    || "집행기 주문 권한을 판정할 기록 없음".to_string(),
                    |r| format!("러너 상태를 판정하지 못해 주문 권한도 판정 안 됨 — {r}"),
                )
            });
            if per.len() > 1 {
                format!("{dir}: {why}")
            } else {
                why
            }
        })
        .collect();
    let mut block = json!({
        "source": "RUST_RUNTIME",
        "alive": alive,
        "pid": first.and_then(|f| f.pid),
        "lifecycle_state": first.and_then(|f| f.lifecycle.clone()),
        "last_check_at": at_value(first.and_then(|f| f.last_check_ns)),
        "heartbeat_age_sec": first.and_then(|f| f.heartbeat_age_sec),
        "watchdog_verdict": null,
        "watchdog_verdict_blank_reason": blank::not_applicable(
            "Rust 러너에는 구 Python 감시견(watchdog) 판정이 없음 — 생존은 감독기 phase·heartbeat 로 판정(alive)",
        ),
        "broker_write_capable": broker,
        "supervisor_phase": first.and_then(|f| f.supervisor_phase),
        "supervisor_observed_at": at_value(first.and_then(|f| f.supervisor_observed_ns)),
        "supervisor_age_sec": first.and_then(|f| f.supervisor_observed_ns).map(|at| age_sec(now_ns, at)),
        "supervisor_stale": first.and_then(|f| f.supervisor_stale),
        "deployments": per.iter().map(|(dir, f)| json!({
            "state_dir": dir,
            "alive": f.alive,
            "lifecycle_state": f.lifecycle,
            "supervisor_phase": f.supervisor_phase,
            "supervisor_observed_at": at_value(f.supervisor_observed_ns),
            "supervisor_age_sec": f.supervisor_observed_ns.map(|at| age_sec(now_ns, at)),
            "supervisor_stale": f.supervisor_stale,
            "blank_reason": f.reason,
        })).collect::<Vec<_>>(),
        "blank_reason": join(&reasons),
    });
    if broker.is_none() {
        block["broker_write_capable_blank_reason"] =
            json!(join(&broker_why).unwrap_or_else(|| {
                "읽은 러너 배포 없음 — 주문 권한을 판정할 기록 없음".to_string()
            }));
    }
    block
}

/// `ui.safety.v1.runner` (§16): with a Rust deployment named, the Rust
/// runner's block replaces the legacy PID judgement and its supervisor
/// documents join `source.files`; without one the legacy block stays and
/// says so (`source: "LEGACY_PID"`).
pub fn apply_runner(safety: &mut ModelOutput, read: &RuntimeRead) {
    let Value::Object(data) = &mut safety.data else {
        return;
    };
    if read.config.configured() {
        data.insert("runner".into(), runner_block(read));
        // The mode badge is the runner's own heartbeat from here on, never
        // the legacy export's `system.mode` (generation 10).
        let (mode, at, reason) = display::execution_mode(read);
        data.insert("mode".into(), mode.map_or(Value::Null, Value::String));
        data.insert("mode_source".into(), Value::String("RUST_RUNTIME".into()));
        let as_of = at_value(at);
        let as_of_why = match (&as_of, reason.as_deref()) {
            (Value::Null, Some(why)) => json!(why),
            (Value::Null, None) => blank::unjudgeable(
                "러너 신호 시각(ns)을 RFC 3339 로 쓸 수 없음",
                "runtime.sqlite runner heartbeat sent_at_ns",
                "범위 밖",
            ),
            _ => Value::Null,
        };
        data.insert("mode_as_of".into(), as_of);
        data.insert("mode_as_of_blank_reason".into(), as_of_why);
        data.insert(
            "mode_blank_reason".into(),
            reason.map_or(Value::Null, Value::String),
        );
        safety.files.extend(read.files().into_iter().filter(|file| {
            file.name == "health_stockctl"
                || (file.name == "health_service" && file.path.ends_with("stock-runtime.json"))
        }));
    } else if let Some(Value::Object(runner)) = data.get_mut("runner") {
        runner.insert("source".into(), Value::String("LEGACY_PID".into()));
    }
}

fn clock_json(snapshot: Option<&Value>) -> Value {
    let Some(clock) = snapshot.and_then(|s| s.get("clock")) else {
        return Value::Null;
    };
    json!({
        "status": clock.get("status"),
        "healthy": clock.get("healthy"),
        "offset_ns": clock.get("offset_ns"),
        "skew_budget_ns": clock.get("skew_budget_ns"),
        "sync_fault": clock.get("sync_fault"),
    })
}

/// A child the supervisor adopted rather than spawned (the live execd, `supervisor::adopt`, lead
/// 2026-10-14): `adopted` = the supervisor's record of it as written (`task`, `control_connected`,
/// `status_file_age_ms`), and while it is not up `unavailable_code` = the code its supervisor fault
/// leads with (`LIVE_EXECD_NOT_ADOPTED: …`), `null` with the reason when the fault names none. Live
/// may be off by the owner's choice, so the desk draws this as a caution with the code's words, not
/// as a stopped service. Every other child's row carries neither key.
fn adopted_service(row: &mut Value, raw: &Value, running: bool, fault: Option<&str>) {
    let Some(adopted) = raw.pointer("/supervisor/adopted").filter(|a| a.is_object()) else {
        return;
    };
    row["adopted"] = adopted.clone();
    if running {
        row["unavailable_code"] = Value::Null;
        row["unavailable_code_blank_reason"] =
            blank::not_applicable("실거래 집행이 떠 있음 — 미가동 사유 없음");
        return;
    }
    let code = fault.and_then(|fault| {
        let head = fault.split(':').next().unwrap_or("").trim();
        (!head.is_empty()
            && head
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
        .then(|| head.to_string())
    });
    match code {
        Some(code) => row["unavailable_code"] = Value::String(code),
        None => {
            row["unavailable_code"] = Value::Null;
            row["unavailable_code_blank_reason"] = blank::unjudgeable(
                "감독기가 실거래 집행 미가동의 원인 코드를 적지 않음 — 제어 통로가 아직 연결되지 않음",
                "health/<service>.json supervisor.fault",
                "코드 없음",
            );
        }
    }
}

/// The supervisor child a `services[]` row names, by its contract string (`None` = a name this
/// build does not know).
fn child_of(service: &str) -> Option<crate::supervisor::health::Child> {
    use crate::supervisor::health::Child;
    [Child::Collector, Child::BrokerView, Child::LiveExecd]
        .into_iter()
        .chain(
            stock_runtime::lifecycle::ServiceKind::ALL
                .into_iter()
                .map(Child::Service),
        )
        .find(|child| child.code() == service)
}

/// Puts the cells of a `services[]` row that read wrong as the child states them, before the
/// row's generic reasons ([`reason_service`]):
///
/// * `lifecycle_state` `STARTING` of a child that declares no readiness — the read model (§8
///   names no readiness conditions for it), the collector and the Toss account reader: that is
///   their steady state while they serve (`supervisor::health::child_serving`), never a start
///   that did not finish, so it is `null` with why (the desk reads the supervisor's `running`);
///   `DRAINING` / `STOPPED` pass through;
/// * `new_risk_blocked` of an execd (Shadow / paper and live): execd keeps no clock-sync worker,
///   so its own flag is always set, and it gates nothing — the runtime is the one admission point
///   of new risk. `null` with why.
fn restate_service(row: &mut Value, service: &str) {
    use crate::supervisor::health::Child;
    use stock_runtime::lifecycle::ServiceKind;
    let Some(child) = child_of(service) else {
        return;
    };
    let steady_starting = match child {
        Child::Service(kind) => kind.required_conditions().is_empty(),
        Child::Collector | Child::BrokerView => true,
        Child::LiveExecd => false,
    };
    if steady_starting && row["lifecycle_state"] == "STARTING" {
        row["lifecycle_state"] = Value::Null;
        row["lifecycle_state_blank_reason"] = blank::not_applicable(
            "준비 조건이 없는 자식 — 수명 단계가 기동(STARTING)에 머무는 것이 정상 가동 상태라 싣지 않음(가동 여부 = 감독기 실행 기록)",
        );
    }
    if matches!(child, Child::Service(ServiceKind::Execd) | Child::LiveExecd)
        && row["new_risk_blocked"].is_boolean()
    {
        row["new_risk_blocked"] = Value::Null;
        row["new_risk_blocked_blank_reason"] = blank::not_applicable(
            "집행기는 신규 진입을 막거나 열지 않음 — 신규 진입 관문은 러너(stock-runtime) 하나",
        );
    }
}

/// Why each blank cell of a `services[]` row of [`system`] is blank: what the supervisor's
/// record of the child (`supervisor::health::ChildMeta`) and the child's own snapshot
/// (`service::Snapshot`) leave out. `running` / `started` = the supervisor's word on the
/// process; without a snapshot the row's own reason covers the snapshot's cells.
fn reason_service(row: &mut Value, running: bool, started: bool, has_snapshot: bool) {
    if let Some(supervisor) = row.get_mut("supervisor") {
        blank::reason_nulls(supervisor, |key| match key {
            "pid" | "started_at" => {
                blank::not_applicable("감독기가 아직 이 자식 프로세스를 띄우지 않음")
            }
            "last_snapshot_at" => {
                blank::not_ready("자식이 아직 스냅샷을 내지 않음", None, None, "")
            }
            "exit_code" if running => blank::not_applicable("실행 중 — 종료 코드 없음"),
            "exit_code" if !started => blank::not_applicable(
                "감독기가 아직 이 자식 프로세스를 띄우지 않음 — 종료 코드 없음",
            ),
            "exit_code" => blank::unjudgeable(
                "자식이 멈췄으나 감독기가 종료 코드를 받지 못함",
                "health/<service>.json supervisor.exit_code",
                "값 없음",
            ),
            "fault" => {
                blank::not_applicable("감독기가 이 자식을 실패로 보지 않음 — 실패 사유 없음")
            }
            "observed_at" => instant_blank("health/<service>.json supervisor.observed_at_ns"),
            _ => column_blank(key, "health/<service>.json supervisor"),
        });
    }
    if let Some(clock) = row.get_mut("clock").filter(|clock| clock.is_object()) {
        let unmeasured = clock["status"] == "UNKNOWN";
        blank::reason_nulls(clock, |key| match key {
            "sync_fault" if unmeasured => blank::not_ready(
                "외부 시각 측정을 아직 받지 못함(UNKNOWN) — 측정 실패 코드 없음",
                None,
                None,
                "",
            ),
            "sync_fault" => {
                blank::not_applicable("마지막 외부 시각 측정이 실패하지 않음 — 실패 코드 없음")
            }
            _ => column_blank(key, "health/<service>.json snapshot.clock"),
        });
    }
    if let Some(Value::Array(missing)) = row.get_mut("missing") {
        for item in missing.iter_mut() {
            let refuted = item["reason"] == "REFUTED";
            blank::reason_nulls(item, |key| match key {
                "evidence" if refuted => blank::unjudgeable(
                    "반박(REFUTED) 진술에 근거가 실리지 않음",
                    "health/<service>.json snapshot.missing[].evidence",
                    "근거 없음",
                ),
                "evidence" => blank::not_applicable(
                    "이 조건을 아직 아무 진술자도 진술하지 않음(NO_STATEMENT) — 반박 근거 없음",
                ),
                _ => column_blank(key, "health/<service>.json snapshot.missing[]"),
            });
        }
    }
    if !has_snapshot {
        return;
    }
    blank::reason_nulls(row, |key| match key {
        "fault" => blank::not_applicable("자식 서비스가 이상(fault)을 보고하지 않음"),
        "release_identity" => blank::not_applicable(
            "배포 어댑터가 이 프로세스에 릴리스 묶음을 지정하지 않음(select_release 없음) — 릴리스 식별 없음",
        ),
        _ => blank::unjudgeable(
            format!("자식 스냅샷에 {key} 칸 없음 — 이 칸을 싣기 전 빌드"),
            "health/<service>.json snapshot",
            "키 없음",
        ),
    });
}

/// `ui.runtime_health.v1`.
pub fn system(read: &RuntimeRead) -> ModelOutput {
    let now_ns = read.now_ns();
    let (source, _) = read.source_block(None);
    let mut supervisors = Vec::new();
    let mut services = Vec::new();
    let mut leases = Vec::new();
    let mut generations = Vec::new();
    let mut alerts = Vec::new();
    let mut members = Vec::new();
    let mut active_revision = Value::Null;
    let mut packages_reason: Option<String> = None;
    let mut collector_seen = false;
    let mut heartbeats = Vec::new();
    for deployment in &read.deployments {
        let dir = deployment.state_dir.display().to_string();
        heartbeats.push(match &deployment.facts {
            Some(facts) => display::heartbeat_json(&dir, facts.heartbeat.as_ref(), now_ns),
            None => json!({
                "state_dir": dir, "writer": null, "pid": null, "sequence": null,
                "execution_mode": null, "phase": null, "sent_at": null, "age_sec": null,
                "status": "UNREADABLE",
                "blank_reason": format!("{}을 읽지 못함", read::db_text(read::RUNTIME_DB)),
            }),
        });
        let supervisor_stale = match &deployment.health.stockctl {
            Doc::Loaded(doc, _) => supervisor_fresh(doc, now_ns).err(),
            _ => None,
        };
        supervisors.push(match &deployment.health.stockctl {
            Doc::Loaded(doc, _) => {
                let mut row = json!({
                    "state_dir": dir,
                    "status": if supervisor_stale.is_some() { "STALE" } else { "OK" },
                    "phase": doc.phase.code(),
                    "pid": doc.pid,
                    "started_at": at_ns(doc.started_at_ns),
                    "observed_at": at_ns(doc.observed_at_ns),
                    "health_stale_after_ms": doc.health_stale_after_ms,
                    "legacy_daemon_detected": doc.legacy_daemon_detected,
                    "legacy_autostart_detected": doc.legacy_autostart_detected,
                    "legacy_scan_incomplete": doc.legacy_scan_incomplete,
                    "services": doc.services,
                    "fault": doc.fault,
                    "blank_reason": supervisor_stale,
                });
                blank::reason_nulls(&mut row, |key| match key {
                    "fault" => blank::not_applicable("감독기 실패 없음 — 실패 사유 없음"),
                    "started_at" | "observed_at" => instant_blank("health/stockctl.json"),
                    _ => column_blank(key, "health/stockctl.json"),
                });
                row
            }
            other => {
                let (status, reason) = doc_status(other);
                json!({"state_dir": dir, "status": status.code(), "phase": null, "pid": null, "started_at": null,
                       "observed_at": null, "health_stale_after_ms": null, "legacy_daemon_detected": null,
                       "legacy_autostart_detected": null, "legacy_scan_incomplete": null, "services": null,
                       "fault": null, "blank_reason": reason})
            }
        });
        for (stem, doc) in &deployment.health.children {
            if stem.contains("stream") || stem.contains("collector") {
                collector_seen = true;
            }
            services.push(match doc {
                Doc::Loaded(child, raw) => {
                    let meta = &child.supervisor;
                    let snapshot = child.snapshot.as_ref();
                    let get = |key: &str| snapshot.and_then(|s| s.get(key)).cloned().unwrap_or(Value::Null);
                    let mut reasons = Vec::new();
                    if let Some(stale) = &supervisor_stale {
                        reasons.push(stale.clone());
                    }
                    if snapshot.is_none() {
                        reasons.push("자식이 아직 스냅샷을 내지 않음".to_string());
                    }
                    let mut row = json!({
                        "state_dir": dir,
                        "service": child.service,
                        "file": stem,
                        "status": if supervisor_stale.is_some() { "STALE" } else { "OK" },
                        "supervisor": {
                            "pid": meta.pid,
                            "running": meta.running,
                            "restarts": meta.restarts,
                            "started_at": at_value(meta.started_at_ns),
                            "last_snapshot_at": at_value(meta.last_snapshot_ns),
                            "observed_at": at_ns(meta.observed_at_ns),
                            "health_stale": meta.health_stale,
                            "exit_code": meta.exit_code,
                            "fault": meta.fault,
                        },
                        "lifecycle_state": get("lifecycle_state"),
                        "fenced": get("fenced"),
                        "fault": get("fault"),
                        "execution_connected": get("execution_connected"),
                        "broker_truth_healthy": get("broker_truth_healthy"),
                        "broker_write_capable": get("broker_write_capable"),
                        "new_risk_blocked": get("new_risk_blocked"),
                        "dirty_restart": get("dirty_restart"),
                        "host_safety_verified": get("host_safety_verified"),
                        "release_identity": get("release_identity"),
                        "missing": get("missing"),
                        "unacked_frames": get("unacked_frames"),
                        "clock": clock_json(snapshot),
                        // Execd's driver failing tick after tick (lead 46
                        // 2026-10-13), as its document states it; absent = it steps.
                        "driver_stall": get("driver_stall"),
                        "blank_reason": join(&reasons),
                    });
                    // O-30: risk-reducing broker orders execd holds unsent past a minute — only
                    // while it states some (an absent key is a quiet tick, as `driver_stall`'s
                    // absence is a stepping driver).
                    if let Some(held) = snapshot
                        .and_then(|s| s.get("exits_held"))
                        .filter(|v| !v.is_null())
                    {
                        row["exits_held"] = held.clone();
                    }
                    restate_service(&mut row, &child.service);
                    reason_service(&mut row, meta.running, meta.pid.is_some(), snapshot.is_some());
                    adopted_service(&mut row, raw, meta.running, meta.fault.as_deref());
                    row
                }
                other => {
                    let (status, reason) = doc_status(other);
                    json!({"state_dir": dir, "service": null, "file": stem, "status": status.code(), "supervisor": null,
                           "lifecycle_state": null, "fenced": null, "fault": null, "execution_connected": null,
                           "broker_truth_healthy": null, "broker_write_capable": null, "new_risk_blocked": null,
                           "dirty_restart": null, "host_safety_verified": null, "release_identity": null,
                           "missing": null, "unacked_frames": null, "clock": null, "driver_stall": null, "blank_reason": reason})
                }
            });
        }
        let leases_of = [
            deployment.facts.as_ref().and_then(|f| f.lease.clone()),
            deployment.exec.as_ref().and_then(|f| f.lease.clone()),
        ];
        for lease in leases_of.into_iter().flatten() {
            leases.push(json!({
                "state_dir": dir,
                "db": lease.db,
                "writer": lease.writer,
                "pid": lease.pid,
                "acquired_at": at_ns(lease.acquired_at_ns),
                "heartbeat_at": at_ns(lease.heartbeat_ns),
            }));
        }
        let human = read::open_checked(
            &deployment.state_dir,
            read::HUMAN_DB,
            stock_domain::sqlite::HUMAN_SCHEMA_VERSION,
        )
        .0;
        for db in [&deployment.runtime, &deployment.execution, &human] {
            generations.push(json!({
                "state_dir": dir,
                "db": db.db,
                "generation": db.generation,
                "expected_generation": db.expected,
                "status": db.status.code(),
                "blank_reason": db.reason,
            }));
        }
        match &deployment.facts {
            Some(facts) => {
                for alert in &facts.alerts {
                    alerts.push(json!({
                        "state_dir": dir,
                        "alert_id": alert.alert_id,
                        "severity": alert.severity,
                        "state": alert.state,
                        "incident_id": alert.incident_id,
                        "first_seen": at_ns(alert.first_seen_ns),
                        "last_seen": at_ns(alert.last_seen_ns),
                        "count": alert.count,
                        "evidence": alert.evidence,
                    }));
                }
                if let Some(revision) = facts.packages.active_revision {
                    active_revision = Value::from(revision);
                }
                if facts.packages.active_revision.is_none() {
                    packages_reason = Some("활성 배포 세트 없음 — 배포 세트를 켜기 전".to_string());
                }
                for (strategy, package, version, state) in &facts.packages.members {
                    members.push(json!({"state_dir": dir, "strategy_id": strategy, "package_id": package, "version": version, "runtime_state": state, "held": false}));
                }
                // FIX-1025 C6(c): an older version held `NO_NEW` beside its strategy's member
                // manages the lots it entered and takes no new entry (the ledger admits it only so).
                for (strategy, package, version) in &facts.packages.held {
                    members.push(json!({"state_dir": dir, "strategy_id": strategy, "package_id": package, "version": version, "runtime_state": "NO_NEW", "held": true}));
                }
            }
            None => {
                packages_reason = Some(format!("{}을 읽지 못함", read::db_text(read::RUNTIME_DB)));
            }
        }
    }
    alerts.sort_by(|a, b| b["last_seen"].as_str().cmp(&a["last_seen"].as_str()));
    let mut gaps = Vec::new();
    if !collector_seen {
        gaps.push(gap(
            "collector",
            "수집기(stock-stream)는 감독기가 상태를 게시하지 않음",
        ));
    }
    let (mode, mode_at, mode_reason) = display::execution_mode(read);
    let data = json!({
        "runtime_source": source,
        "heartbeats": heartbeats,
        "execution_mode": {
            "mode": mode,
            "as_of": at_value(mode_at),
            "source": "RUNTIME_HEARTBEAT",
            "blank_reason": if read.config.configured() { mode_reason } else { Some("러너 상태 폴더가 지정되지 않음".to_string()) },
        },
        "supervisors": supervisors,
        "services": services,
        "leases": leases,
        "generations": generations,
        "alerts": alerts,
        "packages": {
            "active_revision": active_revision,
            "members": members,
            "blank_reason": if read.config.configured() { packages_reason } else { Some("러너 상태 폴더가 지정되지 않음".to_string()) },
        },
        "gaps": gaps,
    });
    ModelOutput {
        data,
        files: read.files(),
        volatile: &[],
    }
}

// ── request-time models ─────────────────────────────────────────────────────

/// Why a request-time read refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// A parameter outside the contract (`422`).
    Invalid(&'static str, String),
    /// Nothing by that id (`404`).
    NotFound(String),
    /// The database could not be read right now (`503` + `Retry-After`).
    Unavailable(String),
}

/// A request-time answer: `data`, `files`.
pub type Answer = Result<(Value, Vec<SourceFile>), Refused>;

fn check_market(market: Option<&str>) -> Result<&'static str, Refused> {
    match market {
        Some("KR") => Ok("KR"),
        Some("US") => Ok("US"),
        _ => Err(Refused::Invalid(
            "INVALID_MARKET",
            "market 은 KR 또는 US".into(),
        )),
    }
}

/// The poll a request naming `account=` reads, once the account is known to
/// be one of `market`'s (`404` otherwise; `422` for an empty id).
fn named_read(
    config: &RuntimeConfig,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
) -> Result<(RuntimeRead, &'static str, String), Refused> {
    let market = check_market(market)?;
    let account = account
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            Refused::Invalid(
                "INVALID_ACCOUNT",
                "account 는 비어 있지 않은 계좌 ID".into(),
            )
        })?
        .to_string();
    let read = RuntimeRead::poll(config, now_us);
    if let Err(reason) = read.select_account(market, Some(&account)) {
        let unread: Vec<String> = read
            .deployments
            .iter()
            .filter(|d| d.facts.is_none())
            .map(|d| {
                format!(
                    "계좌를 찾지 못함 — {}",
                    d.runtime
                        .reason
                        .as_deref()
                        .unwrap_or("러너 기록을 읽지 못함")
                )
            })
            .collect();
        let mut reasons = vec![reason];
        if !read.config.configured() {
            reasons.push("러너 상태 폴더가 지정되지 않음".to_string());
        }
        reasons.extend(unread);
        return Err(Refused::NotFound(reasons.join("; ")));
    }
    Ok((read, market, account))
}

/// `ui.runtime_auto.v1` for `market` and the account `account=` names, read
/// on request ([`auto_for`]).
pub fn auto_named(
    config: &RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let (read, market, account) = named_read(config, market, account, now_us)?;
    let out = auto_for(&read, market, Some(&account), names, reads);
    Ok((out.data, out.files))
}

/// `ui.runtime_account.v1` for `market` and the account `account=` names,
/// read on request ([`account_model`] without the KR+US sum).
pub fn account_named(
    config: &RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let (read, market, account) = named_read(config, market, account, now_us)?;
    let out = account_model(&read, market, Some(&account), names, None, reads);
    Ok((out.data, out.files))
}

/// `(offset, limit)` with the contract's bounds.
pub fn page(offset: Option<&str>, limit: Option<&str>) -> Result<(usize, usize), Refused> {
    let offset = match offset {
        None => 0,
        Some(text) => text
            .parse::<usize>()
            .map_err(|_| Refused::Invalid("INVALID_OFFSET", "offset 은 0 이상 정수".into()))?,
    };
    let limit = match limit {
        None => 50,
        Some(text) => text
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=PAGE_MAX).contains(n))
            .ok_or_else(|| Refused::Invalid("INVALID_LIMIT", format!("limit 은 1–{PAGE_MAX}")))?,
    };
    Ok((offset, limit))
}

/// The deployments a request-time read opens: `(state_dir, runtime, execution)`.
pub(crate) struct Opened {
    pub(crate) deployments: Vec<(
        PathBuf,
        Option<rusqlite::Connection>,
        Option<rusqlite::Connection>,
    )>,
    pub(crate) files: Vec<SourceFile>,
    pub(crate) instruments: InstrumentMap,
}

pub(crate) fn open_all(config: &RuntimeConfig) -> Opened {
    let instruments = InstrumentMap::load_cached(&config.shadow_configs);
    let mut files = Vec::new();
    for (path, status, reason) in &instruments.files {
        files.push(SourceFile {
            name: "shadow_config",
            path: path.display().to_string(),
            mtime: None,
            status: *status,
            blank_reason: reason.clone(),
        });
    }
    let mut deployments = Vec::new();
    for dir in &config.state_dirs {
        let (runtime, runtime_conn) =
            read::open_checked(dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
        let (execution, execution_conn) =
            read::open_checked(dir, read::EXECUTION_DB, EXECUTION_SCHEMA_VERSION);
        for (name, db) in [("runtime_db", &runtime), ("execution_db", &execution)] {
            files.push(SourceFile {
                name,
                path: db.path.display().to_string(),
                mtime: None,
                status: db.status,
                blank_reason: db.reason.clone(),
            });
        }
        deployments.push((dir.clone(), runtime_conn, execution_conn));
    }
    Opened {
        deployments,
        files,
        instruments,
    }
}

pub(crate) fn sql_refused(error: rusqlite::Error) -> Refused {
    Refused::Unavailable(format!("러너 DB 읽기 실패 — {error}"))
}

fn not_ready(files: &[SourceFile]) -> Option<String> {
    let reasons: Vec<String> = files
        .iter()
        .filter(|f| f.status != SourceStatus::Ok && f.name == "runtime_db")
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    join(&reasons)
}

/// `ui.runtime_lane.v1` (P-04).
pub fn lane(
    config: &RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    lane: Option<&str>,
    offset: Option<&str>,
    limit: Option<&str>,
) -> Answer {
    let market = check_market(market)?;
    let (offset, limit) = page(offset, limit)?;
    let lane = lane.ok_or_else(|| Refused::Invalid("INVALID_LANE", "lane 필요".into()))?;
    let (state, detail) = match lane.split_once(':') {
        Some((state, detail)) => (state, Some(detail)),
        None => (lane, None),
    };
    let valid = match (state, detail) {
        ("DISCOVERED" | "OBSERVING" | "CLOSED" | "SCENARIO_READY", None) => true,
        ("SCENARIO_READY", Some(entry)) => ENTRY_STATES.contains(&entry),
        ("CLOSED", Some(reason)) => TERMINAL_REASONS.contains(&reason),
        _ => false,
    };
    if !valid {
        return Err(Refused::Invalid(
            "INVALID_LANE",
            format!("lane {lane} 은 계약 어휘가 아님"),
        ));
    }
    let opened = open_all(config);
    let mut rows = Vec::new();
    let mut defects = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        if let Some(conn) = runtime {
            for candidate in
                read::lane_rows(conn, state, detail, &mut defects).map_err(sql_refused)?
            {
                if opened.instruments.market(&candidate.instrument_id) == Some(market) {
                    rows.push(candidate);
                }
            }
        }
    }
    let total = rows.len();
    let page: Vec<Value> = rows
        .iter()
        .skip(offset)
        .take(limit)
        .map(|c| candidate_row(c, &opened.instruments, None, names))
        .collect();
    let blank = if !opened.instruments.configured() {
        Some("배포 설정(--shadow-config)이 없어 후보의 시장을 정할 수 없음".to_string())
    } else {
        not_ready(&opened.files)
    };
    Ok((
        json!({
            "market": market, "lane": lane, "offset": offset, "limit": limit, "total_count": total,
            "rows": page, "row_defects": defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
            "blank_reason": blank,
        }),
        opened.files,
    ))
}

/// `ui.runtime_candidate.v1` (P-02). The playbook card is the runner's day record of the name
/// under its package (`candidate_day`, [`evidence::insert_day_card`], FIX-1025 E11); runtime
/// generation 29 keeps no tags, no scenario valuation and no decision tape, so the grade
/// document is blank with that cause and no tags are carried.
pub fn candidate(
    config: &RuntimeConfig,
    names: &NameIndex,
    id: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let id = id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| Refused::Invalid("INVALID_ID", "id 필요".into()))?;
    let opened = open_all(config);
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let Some(found) = read::candidate_by_id(conn, id).map_err(sql_refused)? else {
            continue;
        };
        let candidate = found
            .map_err(|reason| Refused::NotFound(format!("후보 {id} 를 읽을 수 없음 — {reason}")))?;
        let defects: Vec<read::Defect> = Vec::new();
        let positions: Vec<Value> = read::position_ids_for(conn, &candidate.instrument_id)
            .map_err(sql_refused)?
            .into_iter()
            .map(|(position_id, account_id)| json!({"position_id": position_id, "account_id": account_id}))
            .collect();
        let market = opened.instruments.market(&candidate.instrument_id);
        let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
        let mut row = candidate_row(&candidate, &opened.instruments, None, names);
        let book = display::Book::new(config, &opened.instruments, reads, now_ns);
        display::decorate_candidate(&mut row, book.display());
        // The grade document: the card in the runner's day record (`bot::card_grade`).
        let mut day = crate::surface_http::analysis::bot::DayCards::default();
        match market {
            Some(market) => day.read(conn, market, Some(std::slice::from_ref(&candidate.instrument_id))),
            None => day.unread(
                "종목의 시장을 배포 설정에서 찾지 못해 그 시장의 일일 후보 기록을 고르지 못함"
                    .into(),
            ),
        }
        let admitted = crate::surface_http::analysis::bot::entry_grades(config);
        let mut data = json!({
            "market": market,
            "market_blank_reason": market.is_none().then(|| market_unmapped(&opened.instruments)),
            "candidate": row,
            "candidate_grade": crate::surface_http::analysis::bot::card_grade(
                &candidate,
                &day,
                (&admitted.0, admitted.1.as_deref()),
            ),
            "capital_rank": super::setup_screen::candidate_capital_rank(config, &candidate, now_ns),
            "positions": positions,
            "row_defects": defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
        });
        // §15 / E11: the runner's day card of the name under its package.
        if let Value::Object(map) = &mut data {
            let id = &candidate.record.id;
            let strategy = format!("{}@{}", id.strategy_id(), id.strategy_version());
            let found = match market {
                Some(market) => {
                    evidence::newest_day_card(conn, market, &candidate.instrument_id, &strategy)
                }
                None => Ok(None),
            };
            evidence::insert_day_card(map, found);
        }
        return Ok((data, opened.files));
    }
    Err(Refused::NotFound(format!("후보 {id} 없음")))
}

/// `ui.runtime_position.v1` (P-03). The last stop raise is the lot's newest `lot_note`
/// `STOP_RAISE` and the playbook card the runner's day record of the name under the lot's
/// package (FIX-1025 E11, [`evidence`]).
pub fn position(
    config: &RuntimeConfig,
    names: &NameIndex,
    id: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let id = id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| Refused::Invalid("INVALID_ID", "id 필요".into()))?;
    let opened = open_all(config);
    for (_, runtime, execution) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let Some(found) = read::position_by_id(conn, id).map_err(sql_refused)? else {
            continue;
        };
        let position = found.map_err(|reason| {
            Refused::NotFound(format!("포지션 {id} 를 읽을 수 없음 — {reason}"))
        })?;
        let lot_events = read::lot_events(conn, &position.account_id, &position.instrument_id)
            .map_err(sql_refused)?;
        let (fills, fills_reason) = match execution {
            Some(exec) => {
                let fills = read::fills_of(exec, &position.account_id, &position.instrument_id)
                    .map_err(sql_refused)?;
                let candidates = read::fill_candidates(conn, exec, &fills);
                (
                    Value::Array(
                        fills
                            .iter()
                            .map(|f| fill_row(f, &opened.instruments, names, &candidates))
                            .collect(),
                    ),
                    Value::Null,
                )
            }
            None => (
                Value::Null,
                Value::String(format!("{}을 읽지 못함", read::db_text(read::EXECUTION_DB))),
            ),
        };
        let mut row = position_row(&position, &opened.instruments, names);
        let defects: Vec<read::Defect> = Vec::new();
        let market = opened.instruments.market(&position.instrument_id);
        // The lot is held: its account's broker holding rows (execd's last balance answer, the
        // portfolio answer's reader) are its mark too (`display::BROKER_ROW`, 2026-10-28).
        let broker_rows = market
            .and_then(|market| portfolio::broker_mark_rows(config, &position.account_id, market));
        let book = display::Book::new(
            config,
            &opened.instruments,
            reads,
            now_us.saturating_mul(NANOS_PER_MICRO),
        )
        .with_broker_rows(broker_rows);
        display::decorate_position(&mut row, book.display());
        if let Value::Object(map) = &mut row {
            for (key, wire) in [
                ("ladder", "ladder"),
                ("exit_order_list", "exit_orders"),
                ("fill_ledger", "fills"),
            ] {
                let value = position.state_raw.get(wire).cloned().unwrap_or(Value::Null);
                if value.is_null() {
                    // `PositionState` always writes these; a row without one predates them.
                    map.insert(
                        format!("{key}_blank_reason"),
                        blank::unjudgeable(
                            format!("로트 상태 JSON(state_json)에 {wire} 칸이 없음 — 현재 상태 형식은 이 칸을 항상 씀"),
                            "runtime.sqlite position_state state_json",
                            "칸 없음",
                        ),
                    );
                }
                map.insert(key.into(), value);
            }
            map.insert(
                "thesis".into(),
                truth::thesis_json(&position, |candidate| candidate_record(conn, candidate)),
            );
            // §15 / E11: why the stop went where it is — the lot's latest raise note — and the
            // runner's day card of the name under the lot's package.
            let notes = stock_domain::sqlite::day_records::lot_notes(conn, &position.lot_id)
                .map_err(|error| error.to_string());
            evidence::insert_last_raise(map, notes);
            let pin = position.state.pin();
            let strategy = format!(
                "{}@{}",
                pin.management_owner_strategy(),
                pin.package_version()
            );
            let found = match market {
                Some(market) => {
                    evidence::newest_day_card(conn, market, &position.instrument_id, &strategy)
                }
                None => Ok(None),
            };
            evidence::insert_day_card(map, found);
            // T1.7: a capital action moved the person's take-profit line or dropped a memory.
            let rebases = evidence::RebaseNotes::read(conn).map_err(|error| error.to_string());
            evidence::insert_rebase_notes(map, &rebases, &position.position_id);
            // Owner ticket design 2026-10-19: the lot's lines with their money — the sell slot's
            // own builder (`analysis::order_preview::lines`). The positions list carries none (the
            // held entry fee is a lot-journal replay per lot, too heavy for every poll).
            let (lines, why) = position_lines(config, conn, &position, now_us);
            map.insert("lines".into(), lines);
            if !why.is_null() {
                map.insert("lines_blank_reason".into(), why);
            }
        }
        return Ok((
            json!({
                "market": market,
                "market_blank_reason": market.is_none().then(|| market_unmapped(&opened.instruments)),
                "position": row,
                "lot_events": lot_events,
                "fills": fills,
                "fills_blank_reason": fills_reason,
                "row_defects": defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
            }),
            opened.files,
        ));
    }
    Err(Refused::NotFound(format!("포지션 {id} 없음")))
}

/// `ui.runtime_position.v1` `position.lines` (owner ticket design 2026-10-19): the lot's lines
/// as the sell slot states them (`analysis::order_preview::lines::lot_lines`, its own builder) —
/// a take-profit line's status from the lot's record alone (its order works, or it waits: the
/// sell slot judges the bid and the slot) — or why none.
fn position_lines(
    config: &RuntimeConfig,
    conn: &rusqlite::Connection,
    position: &Position,
    now_us: i64,
) -> (Value, Value) {
    use super::analysis::order_preview::lines;
    use crate::composition::manage::{highest_stop_line, nearer_stop, tp_window};
    let memory = match serde_json::from_value::<ManageMemory>(position.sidecar.clone()) {
        Ok(memory) => memory,
        Err(error) => {
            return (
                Value::Null,
                blank::unjudgeable(
                    format!("러너 관리 기록을 읽지 못함 — 줄을 보일 수 없음: {error}"),
                    "runtime.sqlite position_state sidecar_json",
                    "기록 해석 실패",
                ),
            );
        }
    };
    let state = &position.state;
    let market = memory.market();
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let shadow = super::outlook::shadow(config)
        .ok()
        .map(|(shadow, _)| shadow);
    let fees = shadow
        .as_ref()
        .and_then(|shadow| shadow.order_fees(&position.account_id));
    let fee_fn = fees.as_ref().map(lines::fee_fn);
    let calendar = shadow
        .as_ref()
        .and_then(|shadow| shadow.market_calendar(market));
    let unit = lines::Unit::read(
        conn,
        config,
        shadow.as_deref(),
        &position.account_id,
        market,
        now_ns,
    );
    let resting = memory.take_profit_working();
    let stop_line = nearer_stop(
        false,
        highest_stop_line(&memory, state),
        state.tp1_guard().map(|guard| guard.line()),
    );
    let tps = lines::tp_lines_of(&memory, state);
    let nearest = tps.first().map(|line| line.price);
    let tp_status = |_: usize, line: lines::Line, _: bool| -> lines::TpStatus {
        let rests = resting.is_some_and(|(_, limit)| limit.is_none_or(|limit| limit == line.price));
        if rests {
            let window = tp_window(line.price, stop_line, memory.atr_at_entry());
            return Ok((
                "RESTING",
                json!({
                    "code": "DESK_TP_RESTS",
                    "args": {"basis": window.basis.code(), "rest_from": fixed(window.rest_from)},
                }),
            ));
        }
        let cause = if nearest == Some(line.price) {
            "NOT_RESTING"
        } else {
            "NOT_NEAREST"
        };
        Ok((
            "WAITING",
            json!({
                "code": "PM_HUMAN_TP_WAITING",
                "args": {
                    "line": fixed(line.price),
                    "nearest": fixed(nearest.unwrap_or(line.price)),
                    "cause": cause,
                },
            }),
        ))
    };
    let found = lines::lot_lines(&lines::LotIn {
        state,
        memory: &memory,
        held_entry_fee: lines::held_entry_fee(conn, &position.account_id, &position.lot_id, state),
        fee: fee_fn
            .as_ref()
            .map(|fee| fee as super::analysis::order_preview::sizing::FeeOf<'_>),
        unit: &unit,
        calendar: calendar
            .as_deref()
            .map(|calendar| calendar as &dyn stock_data::calendar::MarketCalendar),
        now_ns,
        tp_status: &tp_status,
    });
    match found {
        Ok(cell) => (cell, Value::Null),
        Err(why) => (Value::Null, why),
    }
}

/// A candidate's record by id, for a position's `thesis` at request time:
/// `None` when no row names it, `Err` when it cannot be read.
pub(crate) fn candidate_record(
    conn: &rusqlite::Connection,
    candidate_id: &str,
) -> Option<Result<stock_strategy::lifecycle::CandidateRecordWire, String>> {
    match read::candidate_by_id(conn, candidate_id) {
        Ok(found) => found.map(|c| c.map(|c| c.record)),
        Err(error) => Some(Err(format!("candidate_record 읽기 실패 — {error}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The management cell: `Fixed` as decimals, `_ns` as instants, sessions as dates, nested
    /// arrays read too, and a part the lot has not got null with its reason.
    #[test]
    fn management_cell_reads_as_the_desk_reads() {
        let price = |raw: i64| json!({"raw": raw, "scale": 2});
        let cell = management_of(json!({
            "profile": {"profile": "DAY", "family": "BREAKOUT", "grade": "B", "story_session": 20261016,
                        "source": "FIRST_BAR", "set_at_ns": 1_760_000_000_000_000_000_i64},
            "band": {"watch": {"lo": price(71_250), "hi": price(72_000), "strength_milli": 850,
                               "tf": "M15", "touched_end_ns": 1_760_000_000_000_000_000_i64, "judged": 2},
                     "last": {"verdict": "UNCLEAR", "tf": "M15", "basis": "TOD_RVOL",
                              "bar_end_ns": 1_760_000_900_000_000_000_i64, "close": price(71_900),
                              "lo": price(71_250), "hi": price(72_000), "volume": 1200, "volume_mean": 900},
                     "passed": [price(70_000)]},
            "day_surge": null,
            "day_climax": null,
            "rebuy": {"exit_price": price(80_000), "exit_day": 20261016, "until_day": 20261023,
                      "grade": "A", "band_lo": price(79_000), "band_hi": price(80_500),
                      "armed_at_ns": 1_760_000_000_000_000_000_i64},
        }));
        assert_eq!(cell["profile"]["story_session"], "2026-10-16");
        assert!(cell["profile"]["set_at"].is_string(), "{cell}");
        assert!(cell["profile"].get("set_at_ns").is_none());
        assert_eq!(cell["band"]["watch"]["lo"], "712.50");
        assert_eq!(cell["band"]["last"]["close"], "719.00");
        assert_eq!(cell["band"]["last"]["basis"], "TOD_RVOL");
        assert_eq!(cell["band"]["passed"][0], "700.00");
        assert_eq!(cell["rebuy"]["until_day"], "2026-10-23");
        assert_eq!(cell["day_surge_blank_reason"]["code"], "NOT_APPLICABLE");
        assert!(
            cell["day_climax_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("단타")
        );
        assert!(blank::reasonless_nulls(&cell).is_empty(), "{cell}");
    }

    /// The registry's closed no-trade list (`stock_reasons::NoTradeCode`, the desk dictionary's
    /// source) and the runtime's `NoTradeReason` are one contract: same strings, same order.
    #[test]
    fn the_no_trade_list_is_the_registry_list() {
        assert_eq!(
            NO_TRADE_REASONS,
            stock_reasons::NoTradeCode::ALL.map(stock_reasons::NoTradeCode::code)
        );
        assert_eq!(
            ENTRY_STATES,
            ["WATCH", "ARMED", "TRIGGERED", "ORDER_PENDING", "ACTIVE"]
        );
        assert_eq!(TERMINAL_REASONS.len(), CandidateTerminalReason::ALL.len());
    }

    /// A declared live account is `LIMITED_LIVE` by its declaration (its orders are its own
    /// execd's, never in the book these modes come from); an order of another mode here
    /// contradicts it.
    #[test]
    fn a_declared_live_account_reads_limited_live_by_its_declaration() {
        let evidence = |modes: &[&'static str], live: bool| VenueEvidence {
            market: "KR",
            order_modes: modes.iter().copied().collect(),
            heartbeat: Some("SHADOW"),
            siblings: 1,
            paper: None,
            live,
        };
        let declared = judge_venue(&evidence(&[], true));
        assert_eq!(
            (declared.kind, declared.source),
            ("LIMITED_LIVE", Some("SHADOW_CONFIG"))
        );
        assert_eq!(judge_venue(&evidence(&["SHADOW"], true)).kind, "UNKNOWN");
        assert_eq!(judge_venue(&evidence(&[], false)).kind, "SHADOW");
    }

    /// An open order carries the runtime's own reading of it for a person's cancel /
    /// correction (§9-3): read, unreadable (the reader's error as the reason), or without an
    /// execution record — every null with its reason.
    #[test]
    fn an_open_order_carries_its_reading_for_a_persons_cancel_or_correction() {
        let readings = BTreeMap::from([
            (
                "I-1".to_string(),
                Ok(read::OrderReading {
                    human: true,
                    working: true,
                    cancelling: false,
                    position_id: "KR-SHADOW-1:L-1".into(),
                    filled: "3".into(),
                    take_profit: true,
                }),
            ),
            ("I-2".to_string(), Err("record unreadable".to_string())),
        ]);
        let put = |id: &str| {
            let mut row = json!({"intent_id": id, "qty": "10"});
            put_order_reading(&mut row, &readings);
            row
        };
        let read = put("I-1");
        assert_eq!(
            (&read["human"], &read["working"], &read["cancelling"]),
            (&json!(true), &json!(true), &json!(false))
        );
        assert_eq!(read["position_id"], "KR-SHADOW-1:L-1");
        assert_eq!(read["filled"], "3");
        assert_eq!(read["take_profit"], true);
        assert!(read.get("human_blank_reason").is_none());
        // Who opened a lot (de a9dfc7d9d): no row and an unreadable record are named blanks.
        let (none, why) = origin_cell(None);
        assert!(
            none.is_null() && why.to_string().contains("행 없음"),
            "{why}"
        );
        let unread = Err("bad sidecar".to_string());
        let (none, why) = origin_cell(Some(&unread));
        assert!(
            none.is_null() && why.to_string().contains("bad sidecar"),
            "{why}"
        );
        for (id, needle) in [("I-2", "record unreadable"), ("I-3", "행 없음")] {
            let row = put(id);
            for key in ORDER_READING_KEYS {
                assert_eq!(row[key], Value::Null, "{id} {key}");
                let why = row[format!("{key}_blank_reason")].to_string();
                assert!(why.contains(needle), "{id} {key}: {why}");
            }
        }
    }

    /// A child that declares no readiness serves at `STARTING`: the read model, the collector
    /// and the account reader show no lifecycle (the supervisor's `running` says up); their
    /// `DRAINING` passes through, and the runtime's `STARTING` stays. An execd's
    /// `new_risk_blocked` gates nothing and is blank; the runtime's stays.
    #[test]
    fn steady_starting_children_and_execd_risk_flags_are_restated() {
        let row = |service: &str, state: &str| {
            let mut row =
                json!({"service": service, "lifecycle_state": state, "new_risk_blocked": true});
            restate_service(&mut row, service);
            row
        };
        for service in ["STOCK_SURFACE", "STOCK_STREAM", "STOCK_BROKER_VIEW"] {
            let r = row(service, "STARTING");
            assert_eq!(r["lifecycle_state"], Value::Null, "{service}");
            assert_eq!(
                r["lifecycle_state_blank_reason"]["code"], "NOT_APPLICABLE",
                "{service}"
            );
            assert_eq!(r["new_risk_blocked"], true, "{service}");
            assert_eq!(row(service, "DRAINING")["lifecycle_state"], "DRAINING");
        }
        let runtime = row("STOCK_RUNTIME", "STARTING");
        assert_eq!(runtime["lifecycle_state"], "STARTING");
        assert_eq!(runtime["new_risk_blocked"], true);
        for service in ["STOCK_EXECD", "STOCK_EXECD_LIVE"] {
            let r = row(service, "STARTING");
            assert_eq!(r["lifecycle_state"], "STARTING", "{service}");
            assert_eq!(r["new_risk_blocked"], Value::Null, "{service}");
            assert_eq!(
                r["new_risk_blocked_blank_reason"]["code"], "NOT_APPLICABLE",
                "{service}"
            );
        }
        let unknown = row("STOCK_SOMETHING", "STARTING");
        assert_eq!(unknown["lifecycle_state"], "STARTING");
    }
}
