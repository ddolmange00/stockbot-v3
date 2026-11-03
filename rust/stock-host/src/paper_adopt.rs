//! `stockctl paper adopt` — a paper account's broker trades this platform never sent, entered
//! into both ledgers through their own write paths while the platform is stopped (owner
//! 2026-10-21: after the fresh state, the KIS 모의 account's real trades go in again so the
//! bot's books match the broker's).
//!
//! ```text
//! stockctl paper adopt <state-dir> --execd <execd-state-dir> --shadow-config <shadow_config.json>
//!     --file <adopt.json> [--check]
//! ```
//!
//! The file ([`ADOPT_SCHEMA`]) names one account and its lots, each a `BUY` the broker filled
//! and, for a closed lot, the `SELL` that closed it: the KIS order number, the broker's instants
//! and every fill. The account must be a `KIS_PAPER` account the shadow config declares
//! (`[[paper]]`, market `KR`); anything else is refused before a file is opened.
//!
//! What it writes, every row through the service that owns it (`HostService` over
//! `runtime.sqlite` and execd's `execution.sqlite`, the two linked in-process exactly as the
//! transport links them):
//!
//! * the account's ledger, when it is not open — a fresh state over a holding never opens it
//!   (`PAPER_ACCOUNT_HOLDINGS_PRESENT`) — at the file's `opening_cash`; the runner then plans
//!   the account from its next boot (`RunnerPaper::new`: a ledger that is open is admitted);
//! * each order as a `HUMAN_MANUAL` plan (`composition::human::entry`, the package of every lot a
//!   person opens) handed off `PAPER` with the broker's record attached
//!   (`IntentHandoff::adopted`): the runtime reserves and registers it as any order, execd records
//!   `PreflightPassed` (warning `ADOPTED_BROKER_ORDER`), `Submitted` with the venue's order id
//!   (`kis-paper:<date>:<ODNO>`), `Ack` and each `Fill` at the broker's own instants — nothing is
//!   sent, no venue is asked — and the fills reach the runtime's lots, cash and realized P&L, and
//!   execd's `fills` (the desk's contest figures) like any other;
//! * an open lot (no `SELL`) as the runner's managed lot (`position_state`): opened by
//!   `ManageRuntime::open_entry` with the file's `stop` as its stop line, its fills applied, and
//!   committed as a tick of positions alone — so the next boot manages it (stop, exits) like
//!   any lot, its planned rungs none. A closed lot needs none: its facts are history.
//!
//! The broker is not asked here (no key is read). Where execd already holds a balance answer for
//! a pair (`execution_truth`), a quantity other than what the ledger will hold after the file is
//! refused before anything is written (`BROKER_QTY_MISMATCH`); otherwise the next boot's
//! reconcile judges it — a mismatch then shows as the pair's divergence, never forced to agree.
//!
//! Each order's ids follow from the file alone, so a second run finds every order registered and
//! writes nothing (`ALREADY_ADOPTED`). `--check` runs the same command over a consistent copy of
//! both files in a scratch directory, prints what it would write and removes the copy: the files
//! themselves are not touched. Run it while the platform is stopped: the services claim each
//! file's writer lease (a held one is refused) and release it at the end.
//!
//! One JSON line is printed: `{"verb":"paper.adopt","ok":true,…}` or
//! `{"verb":"paper.adopt","ok":false,"reason":<code>,"detail":…}`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_data::calendar::TradingDaySet;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::ActionActor;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::sqlite::LeasePolicy;
use stock_domain::time::Pit4;
use stock_execution::{AccountKey, IntentId, StrategyId, StrategyIntent, TimeInForce};
use stock_position::{FillId, OrderId, Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::ir::RuntimeState;

use crate::composition::human::{self, EntryAsk, EntryTerms, HUMAN_MANUAL};
use crate::composition::manage::{EntryOpening, ExecutionFact, ManageRuntime};
use crate::execution::kis_venue::{BROKER_ORDER_PREFIX, PaperCostSchedule, broker_order_id};
use crate::execution::{AdoptedFill, AdoptedOrder, ExecutionPlan, PositionCommit, TickCommit};
use crate::service::{HostError, HostService, Time};

/// The verb printed.
pub const VERB: &str = "paper.adopt";
/// The file's schema.
pub const ADOPT_SCHEMA: &str = "paper_adopt.v1";

/// The prefix of the one market fact an adopted lot's entry decision names (`adopt:<broker buy
/// id>`): what tells an adopted lot from an entry the runner judged on a view — the runner freezes
/// the entry ATR of the former only (`composition/runner/entry_atr.rs`, OVERHAUL-1103 item 1).
pub const ADOPT_FACT_PREFIX: &str = "adopt:";
const NS: i64 = 1_000_000_000;
const KST_OFFSET_S: i64 = 9 * 3_600;

/// The adopt file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptFile {
    /// [`ADOPT_SCHEMA`].
    pub schema: String,
    /// The paper account (its label, never the broker account number).
    pub account_id: String,
    /// The ledger's opening cash in whole won, used only when the account's ledger is not open.
    #[serde(default)]
    pub opening_cash: Option<i64>,
    /// Where the figures come from (kept with the file, never read).
    #[serde(default)]
    pub note: Option<String>,
    /// The lots.
    pub lots: Vec<AdoptLot>,
}

/// One lot: a filled `BUY`, and the `SELL` that closed it when it is closed.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptLot {
    /// The runner's instrument id (`068270`).
    pub instrument_id: String,
    /// The lot's stop line in won, below the buy's limit: an open lot's initial stop.
    pub stop: i64,
    /// The buy.
    pub buy: AdoptOrderDecl,
    /// The sell that closed it, all of it; absent = the lot is open and managed from now on.
    #[serde(default)]
    pub sell: Option<AdoptOrderDecl>,
    /// Where the figures come from (kept with the file, never read).
    #[serde(default)]
    pub note: Option<String>,
}

/// One broker order.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptOrderDecl {
    /// KIS `ODNO`.
    pub odno: String,
    /// KIS `KRX_FWDG_ORD_ORGNO`, when known.
    #[serde(default)]
    pub org_no: Option<String>,
    /// Shares ordered.
    pub qty: i64,
    /// The `LIMIT` price, won.
    pub limit_price: i64,
    /// When the broker took it (RFC 3339 with offset).
    pub submitted_at: String,
    /// Its fills, the whole order.
    pub fills: Vec<AdoptFillDecl>,
}

/// One fill.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptFillDecl {
    /// Shares.
    pub qty: i64,
    /// Price, won.
    pub price: i64,
    /// When it filled (RFC 3339 with offset).
    pub at: String,
}

/// What `stockctl paper adopt` was asked.
#[derive(Clone, Debug)]
pub struct AdoptRequest {
    /// The runtime's state directory (`runtime.sqlite`).
    pub state_dir: PathBuf,
    /// Execd's state directory (`execution.sqlite`).
    pub execd_dir: PathBuf,
    /// The deployment's shadow config (its `paper` list).
    pub shadow_config: PathBuf,
    /// The adopt file.
    pub file: PathBuf,
    /// Rehearse on a copy, write nothing.
    pub check: bool,
}

/// Why the command did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum AdoptError {
    /// The command line.
    #[error("{0}")]
    Usage(String),
    /// The adopt file or the shadow config.
    #[error("{0}")]
    File(String),
    /// The account is no `KIS_PAPER` KR account of the shadow config.
    #[error("{0}")]
    NotPaper(String),
    /// Execd's balance answer for a pair disagrees with the file.
    #[error("{0}")]
    BrokerQty(String),
    /// The ledger, the package set or a write refused.
    #[error("{0}")]
    Refused(String),
    /// A storage failure.
    #[error("{0}")]
    Storage(String),
}

impl AdoptError {
    /// The stable code printed as `reason`.
    pub fn code(&self) -> &'static str {
        match self {
            AdoptError::Usage(_) => "USAGE",
            AdoptError::File(_) => "FILE",
            AdoptError::NotPaper(_) => "NOT_PAPER_ACCOUNT",
            AdoptError::BrokerQty(_) => "BROKER_QTY_MISMATCH",
            AdoptError::Refused(_) => "REFUSED",
            AdoptError::Storage(_) => "STORAGE",
        }
    }
}

fn host(context: &str) -> impl Fn(HostError) -> AdoptError + '_ {
    move |error| match error {
        HostError::Contract(reason) => AdoptError::Refused(format!("{context}: {reason}")),
        other => AdoptError::Storage(format!("{context}: {other}")),
    }
}

/// One fill as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FillReport {
    /// Its id (`kis-paper:<date>:<ODNO>:<HHMMSS>:<qty>:<price>`, the venue's own rule).
    pub fill_id: String,
    /// Shares.
    pub qty: i64,
    /// Price.
    pub price: i64,
    /// Fee (the account's cost schedule).
    pub fee: i64,
    /// Wall ns.
    pub at_ns: i64,
}

/// One order as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OrderReport {
    /// `BUY` / `SELL`.
    pub side: &'static str,
    /// The intent id both ledgers key it by.
    pub intent_id: String,
    /// The venue's order id.
    pub broker_order_id: String,
    /// `ADOPTED`, or `ALREADY_ADOPTED` when the runtime holds it already.
    pub outcome: &'static str,
    /// Its fills.
    pub fills: Vec<FillReport>,
}

/// One lot as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LotReport {
    /// The instrument.
    pub instrument_id: String,
    /// `<account>:<lot id>`.
    pub position_id: String,
    /// Open (managed from now on) or closed.
    pub open: bool,
    /// The stop line.
    pub stop: i64,
    /// Its orders.
    pub orders: Vec<OrderReport>,
    /// An open lot's managed state: `WRITTEN`, `PRESENT` (written before), or `CLOSED_NONE`.
    pub managed: &'static str,
}

/// What `stockctl paper adopt` did, or with `--check` would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdoptReport {
    /// `--check`: nothing written.
    pub check: bool,
    /// The account.
    pub account_id: String,
    /// The opening cash the ledger was opened on here; `None` = it was open already.
    pub opened_with: Option<i64>,
    /// Every lot.
    pub lots: Vec<LotReport>,
    /// The ledger after the command: cash free, deployed, realized P&L (whole won).
    pub ledger: BTreeMap<String, i64>,
    /// What execd's balance answer said of each pair, or that it has none.
    pub broker: Vec<String>,
}

/// `stockctl paper adopt` (module doc). `at_ns` is the wall instant the command starts at.
///
/// # Errors
///
/// [`AdoptError`]; nothing is written by a refusal found before the first write.
pub fn adopt(request: &AdoptRequest, at_ns: i64) -> Result<AdoptReport, AdoptError> {
    let file = read_file(&request.file)?;
    let paper = paper_decl(&request.shadow_config, &file.account_id)?;
    validate(&file)?;
    if !request.check {
        return run(
            &request.state_dir,
            &request.execd_dir,
            &file,
            &paper,
            false,
            at_ns,
        );
    }
    let scratch = std::env::temp_dir().join(format!(
        "stock-paper-adopt-{}-{}",
        std::process::id(),
        at_ns
    ));
    let result = rehearse(request, &scratch, &file, &paper, at_ns);
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

fn rehearse(
    request: &AdoptRequest,
    scratch: &Path,
    file: &AdoptFile,
    paper: &PaperDecl,
    at_ns: i64,
) -> Result<AdoptReport, AdoptError> {
    let runtime = scratch.join("runtime");
    let execd = scratch.join("execd");
    for (from, dir, name) in [
        (&request.state_dir, &runtime, "runtime.sqlite"),
        (&request.execd_dir, &execd, "execution.sqlite"),
    ] {
        std::fs::create_dir_all(dir).map_err(|e| AdoptError::Storage(e.to_string()))?;
        let source = from.join(name);
        if !source.is_file() {
            return Err(AdoptError::Refused(format!(
                "{} does not exist",
                source.display()
            )));
        }
        let src = rusqlite::Connection::open_with_flags(
            &source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|e| AdoptError::Storage(format!("{}: {e}", source.display())))?;
        src.execute(
            "VACUUM INTO ?1",
            [dir.join(name).to_string_lossy().as_ref()],
        )
        .map_err(|e| AdoptError::Storage(format!("copy {}: {e}", source.display())))?;
    }
    run(&runtime, &execd, file, paper, true, at_ns)
}

fn read_file(path: &Path) -> Result<AdoptFile, AdoptError> {
    let bytes =
        std::fs::read(path).map_err(|e| AdoptError::File(format!("{}: {e}", path.display())))?;
    let file: AdoptFile = serde_json::from_slice(&bytes)
        .map_err(|e| AdoptError::File(format!("{}: {e}", path.display())))?;
    if file.schema != ADOPT_SCHEMA {
        return Err(AdoptError::File(format!(
            "{}: schema is not {ADOPT_SCHEMA}",
            path.display()
        )));
    }
    Ok(file)
}

/// The account's `[[paper]]` entry, as far as this command reads it.
#[derive(Clone, Debug)]
struct PaperDecl {
    market: MarketId,
    money_scale: u8,
    cost_effective_from: String,
}

fn paper_decl(path: &Path, account: &str) -> Result<PaperDecl, AdoptError> {
    let bytes =
        std::fs::read(path).map_err(|e| AdoptError::File(format!("{}: {e}", path.display())))?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|e| AdoptError::File(format!("{}: {e}", path.display())))?;
    let live = document
        .get("live")
        .and_then(Value::as_array)
        .is_some_and(|live| {
            live.iter()
                .any(|entry| entry.get("account_id").and_then(Value::as_str) == Some(account))
        });
    let entry = document
        .get("paper")
        .and_then(Value::as_array)
        .and_then(|paper| {
            paper
                .iter()
                .find(|entry| entry.get("account_id").and_then(Value::as_str) == Some(account))
        });
    let Some(entry) = entry.filter(|_| !live) else {
        return Err(AdoptError::NotPaper(format!(
            "{account} is no paper account of {}",
            path.display()
        )));
    };
    let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
    if text("venue") != "KIS_PAPER" || text("market") != "KR" {
        return Err(AdoptError::NotPaper(format!(
            "{account} is not a KIS_PAPER KR account (venue {}, market {}): only that one is \
             adopted",
            text("venue"),
            text("market")
        )));
    }
    let money_scale = entry
        .get("money_scale")
        .and_then(Value::as_u64)
        .and_then(|scale| u8::try_from(scale).ok())
        .filter(|scale| *scale == 0)
        .ok_or_else(|| AdoptError::NotPaper(format!("{account}: money_scale is not 0")))?;
    Ok(PaperDecl {
        market: MarketId::Kr,
        money_scale,
        cost_effective_from: text("cost_effective_from").to_owned(),
    })
}

fn instant(text: &str) -> Result<i64, AdoptError> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|at| at.timestamp_nanos_opt())
        .ok_or_else(|| AdoptError::File(format!("`{text}` is no RFC 3339 instant")))
}

/// The KST date of `at_ns`, as `YYYYMMDD`, and its time as `HHMMSS` (the venue's own spelling,
/// `kis_venue::kst_date`).
fn kst(at_ns: i64) -> (NaiveDate, String, String) {
    let at = DateTime::from_timestamp(at_ns.div_euclid(NS) + KST_OFFSET_S, 0)
        .unwrap_or_default()
        .naive_utc();
    (
        at.date(),
        at.format("%Y%m%d").to_string(),
        at.format("%H%M%S").to_string(),
    )
}

fn validate(file: &AdoptFile) -> Result<(), AdoptError> {
    let bad = |what: String| Err(AdoptError::File(what));
    if file.lots.is_empty() {
        return bad("the file names no lot".to_owned());
    }
    if file.opening_cash.is_some_and(|cash| cash <= 0) {
        return bad("opening_cash is above zero".to_owned());
    }
    let mut odnos = BTreeSet::new();
    for lot in &file.lots {
        InstrumentId::new(lot.instrument_id.clone())
            .map_err(|e| AdoptError::File(format!("{}: {e}", lot.instrument_id)))?;
        for (side, order) in
            std::iter::once(("BUY", &lot.buy)).chain(lot.sell.iter().map(|s| ("SELL", s)))
        {
            let name = format!("{} {side} {}", lot.instrument_id, order.odno);
            if order.odno.trim().is_empty() || !odnos.insert(order.odno.trim().to_owned()) {
                return bad(format!("{name}: an ODNO is given once and not blank"));
            }
            let submitted = instant(&order.submitted_at)?;
            let total: i64 = order.fills.iter().map(|fill| fill.qty).sum();
            if order.qty <= 0
                || order.limit_price <= 0
                || order.fills.is_empty()
                || total != order.qty
            {
                return bad(format!("{name}: fills are the whole order, above zero"));
            }
            for fill in &order.fills {
                if fill.qty <= 0 || fill.price <= 0 || instant(&fill.at)? < submitted {
                    return bad(format!(
                        "{name}: a fill is above zero, at or after the order"
                    ));
                }
            }
        }
        if lot.stop <= 0 || lot.stop >= lot.buy.limit_price {
            return bad(format!(
                "{}: the stop is below the buy's limit",
                lot.instrument_id
            ));
        }
        if let Some(sell) = &lot.sell
            && (sell.qty != lot.buy.qty
                || instant(&sell.submitted_at)? < instant(&lot.buy.submitted_at)?)
        {
            return bad(format!(
                "{}: the sell closes the whole lot, after the buy",
                lot.instrument_id
            ));
        }
    }
    Ok(())
}

/// A wall clock that never runs back: the start plus the process's elapsed time.
struct Clock {
    start_ns: i64,
    started: Instant,
}

impl Clock {
    fn now(&self) -> Time {
        let elapsed = i64::try_from(self.started.elapsed().as_nanos()).unwrap_or(i64::MAX);
        let at = self.start_ns.saturating_add(elapsed);
        Time {
            monotonic_ns: at,
            unix_ns: at,
        }
    }
}

fn pump(
    runtime: &mut HostService,
    execd: &mut HostService,
    clock: &Clock,
) -> Result<(), AdoptError> {
    for _ in 0..256 {
        let now = clock.now();
        let mut moved = false;
        for frame in runtime.replay(now).map_err(host("runtime replay"))? {
            moved = true;
            if let Some(ack) = execd
                .receive_frame(frame, now)
                .map_err(host("execd receive"))?
            {
                runtime
                    .receive_frame(ack, now)
                    .map_err(host("runtime ack"))?;
            }
        }
        for frame in execd.replay(now).map_err(host("execd replay"))? {
            moved = true;
            if let Some(ack) = runtime
                .receive_frame(frame, now)
                .map_err(host("runtime receive"))?
            {
                execd.receive_frame(ack, now).map_err(host("execd ack"))?;
            }
        }
        if !moved {
            return Ok(());
        }
    }
    Err(AdoptError::Refused(
        "execution frames never settled".to_owned(),
    ))
}

/// The broker's quantity of each pair execd holds a balance answer for.
fn broker_quantities(
    execd_dir: &Path,
    account: &str,
) -> Result<BTreeMap<String, (i64, i64)>, AdoptError> {
    let path = execd_dir.join("execution.sqlite");
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| AdoptError::Storage(format!("{}: {e}", path.display())))?;
    let mut stmt = conn
        .prepare("SELECT instrument_id, evidence_json, observed_at_ns FROM execution_truth WHERE account_id=?1")
        .map_err(|e| AdoptError::Storage(e.to_string()))?;
    let rows = stmt
        .query_map([account], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| AdoptError::Storage(e.to_string()))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| AdoptError::Storage(e.to_string()))?;
    let mut held = BTreeMap::new();
    for (instrument, evidence, at) in rows {
        let qty = serde_json::from_str::<Value>(&evidence)
            .ok()
            .and_then(|v| v.pointer("/position_qty/raw").and_then(Value::as_i64));
        if let Some(qty) = qty {
            held.insert(instrument, (qty, at));
        }
    }
    Ok(held)
}

fn run(
    state_dir: &Path,
    execd_dir: &Path,
    file: &AdoptFile,
    paper: &PaperDecl,
    check: bool,
    at_ns: i64,
) -> Result<AdoptReport, AdoptError> {
    for path in [
        state_dir.join("runtime.sqlite"),
        execd_dir.join("execution.sqlite"),
    ] {
        if !path.is_file() {
            return Err(AdoptError::Refused(format!(
                "{} does not exist: adopt runs over a state the platform booted once",
                path.display()
            )));
        }
    }
    let observed = broker_quantities(execd_dir, &file.account_id)?;
    let clock = Clock {
        start_ns: at_ns,
        started: Instant::now(),
    };
    let session = crate::local::DEFAULT_SESSION_ID;
    let mut runtime = HostService::open(
        state_dir,
        ServiceKind::Runtime,
        session,
        clock.now(),
        LeasePolicy::DEFAULT,
        60 * NS,
    )
    .map_err(host("runtime open"))?;
    let mut execd = match HostService::open(
        execd_dir,
        ServiceKind::Execd,
        session,
        clock.now(),
        LeasePolicy::DEFAULT,
        60 * NS,
    ) {
        Ok(execd) => execd,
        Err(error) => {
            let _ = runtime.release_offline(clock.now());
            return Err(host("execd open")(error));
        }
    };
    let result = adopt_open(
        &mut runtime,
        &mut execd,
        file,
        paper,
        &observed,
        check,
        &clock,
    );
    let released = runtime
        .release_offline(clock.now())
        .and_then(|()| execd.release_offline(clock.now()));
    let report = result?;
    released.map_err(host("lease release"))?;
    Ok(report)
}

#[allow(clippy::too_many_lines)]
fn adopt_open(
    runtime: &mut HostService,
    execd: &mut HostService,
    file: &AdoptFile,
    paper: &PaperDecl,
    observed: &BTreeMap<String, (i64, i64)>,
    check: bool,
    clock: &Clock,
) -> Result<AdoptReport, AdoptError> {
    let now = clock.now();
    let hello_runtime = runtime
        .begin_connection(now)
        .map_err(host("runtime connect"))?;
    let hello_execd = execd.begin_connection(now).map_err(host("execd connect"))?;
    runtime
        .receive_frame(hello_execd, now)
        .map_err(host("runtime handshake"))?;
    execd
        .receive_frame(hello_runtime, now)
        .map_err(host("execd handshake"))?;
    pump(runtime, execd, clock)?;

    let account = AccountKey::new(file.account_id.clone(), paper.market)
        .map_err(|e| AdoptError::File(e.to_string()))?;
    let scale = paper.money_scale;
    let money = |raw: i64| Money::new(raw, scale).map_err(|e| AdoptError::File(e.to_string()));

    // The ledger as the fresh state left it: a held instrument keeps it shut.
    let before = match runtime.capital_view(&account, clock.now()) {
        Ok(view) => {
            if file
                .opening_cash
                .is_some_and(|cash| cash != view.opening.raw())
            {
                return Err(AdoptError::Refused(format!(
                    "the ledger of {} is open on {}, the file says {}",
                    file.account_id,
                    view.opening.raw(),
                    file.opening_cash.unwrap_or_default()
                )));
            }
            Some(view)
        }
        Err(HostError::Contract("capital account is not initialized")) => None,
        Err(error) => return Err(host("ledger read")(error)),
    };

    // The active HUMAN_MANUAL, as the runner places a person's entry.
    let ctx = crate::packages::context(clock.now().unix_ns)
        .map_err(|e| AdoptError::Refused(format!("compile context: {e}")))?;
    let active = runtime.active_set(&ctx).map_err(host("package set"))?;
    let member = active
        .members
        .get(HUMAN_MANUAL)
        .filter(|member| member.runtime_state == RuntimeState::Active)
        .ok_or_else(|| {
            AdoptError::Refused("HUMAN_MANUAL is not ACTIVE in the deployed set".to_owned())
        })?;
    let costs = PaperCostSchedule::kis_contest_2026(&paper.cost_effective_from)
        .map_err(|e| AdoptError::File(format!("cost schedule: {e}")))?;
    let terms = Terms {
        package: &member.verified.compiled,
        account: &account,
        market: paper.market,
        fees: costs.schedule(),
        scale,
    };

    // The broker check, before anything is written: what each pair will hold against what
    // execd's balance answer says, where it holds one.
    let mut expected: BTreeMap<String, i64> = BTreeMap::new();
    let registered: BTreeSet<String> = match &before {
        Some(view) => {
            for lot in runtime.open_lots(&account).map_err(host("open lots"))? {
                *expected
                    .entry(lot.instrument_id.as_str().to_owned())
                    .or_default() += lot.qty.raw();
            }
            view.registered_intents.clone()
        }
        None => BTreeSet::new(),
    };
    for lot in &file.lots {
        let (entry, _) =
            terms.entry(lot, before.as_ref().map_or(0, |view| view.account_revision))?;
        if lot.sell.is_none() && !registered.contains(entry.plan.intents[0].intent_id().as_str()) {
            *expected.entry(lot.instrument_id.clone()).or_default() += lot.buy.qty;
        }
    }
    let mut broker = Vec::new();
    for lot in &file.lots {
        let want = expected.get(&lot.instrument_id).copied().unwrap_or(0);
        match observed.get(&lot.instrument_id) {
            Some((qty, at)) if *qty != want => {
                return Err(AdoptError::BrokerQty(format!(
                    "{}: execd's balance answer at {at} holds {qty}, the ledger would hold {want}: \
                     nothing adopted",
                    lot.instrument_id
                )));
            }
            Some((qty, at)) => broker.push(format!("{}: the broker held {qty} at {at}, as adopted", lot.instrument_id)),
            None => broker.push(format!(
                "{}: execd holds no balance answer for the pair; the next boot's reconcile judges {want}",
                lot.instrument_id
            )),
        }
    }

    // The ledger: opened on the file's opening cash when a fresh state left it shut.
    let mut opened_with = None;
    match before {
        Some(_) => {}
        None => {
            let cash = file.opening_cash.ok_or_else(|| {
                AdoptError::Refused(format!(
                    "the ledger of {} is not open: the file states no opening_cash",
                    file.account_id
                ))
            })?;
            runtime
                .initialize_execution_account(&account, money(cash)?, clock.now())
                .map_err(host("ledger open"))?;
            opened_with = Some(cash);
        }
    }

    // The runner's lots, to commit an open lot's managed state.
    let state = runtime.runner_state().map_err(host("runner state"))?;
    let stored: BTreeSet<String> = state
        .positions
        .iter()
        .map(|p| p.position_id.clone())
        .collect();
    let mut manage = ManageRuntime::new([&member.verified])
        .map_err(|e| AdoptError::Refused(format!("manage: {e}")))?;
    let mut positions = Vec::new();
    let mut lots = Vec::new();
    for lot in &file.lots {
        let instrument = InstrumentId::new(lot.instrument_id.clone())
            .map_err(|e| AdoptError::File(e.to_string()))?;
        // Each plan is decided against the account as the orders before it left it.
        let revision = runtime
            .capital_view(&account, clock.now())
            .map_err(host("ledger read"))?
            .account_revision;
        let (entry, cursor) = terms.entry(lot, revision)?;
        let intent = &entry.plan.intents[0];
        let registered = registered.contains(intent.intent_id().as_str());
        let buy_intent = intent.intent_id().as_str().to_owned();
        let lot_id = intent
            .lot_id()
            .cloned()
            .ok_or_else(|| AdoptError::Refused("an entry plan names no lot".to_owned()))?;
        let position_id = format!("{}:{}", file.account_id, lot_id.as_str());
        let buy = adopted_order(&lot.buy, Side::Buy, &costs, scale)?;
        let mut orders = vec![order_report("BUY", &buy_intent, &buy, registered)];
        if !registered {
            runtime
                .submit_adopted_plan(entry.plan.clone(), buy.clone(), clock.now())
                .map_err(host(&format!("{} buy", lot.instrument_id)))?;
        }
        pump(runtime, execd, clock)?;
        execd
            .apply_adopted(&buy_intent, clock.now())
            .map_err(host(&format!("{} buy record", lot.instrument_id)))?;
        pump(runtime, execd, clock)?;

        let managed = match &lot.sell {
            Some(sell_decl) => {
                let sell = adopted_order(sell_decl, Side::Sell, &costs, scale)?;
                let sell_intent = format!(
                    "adopt-sell:{}#{}",
                    sell.broker_order_id.as_str(),
                    file.account_id
                );
                let view = runtime
                    .capital_view(&account, clock.now())
                    .map_err(host("ledger read"))?;
                let sold = view.registered_intents.contains(&sell_intent);
                if !sold {
                    let plan = sell_plan(
                        &entry.plan,
                        intent,
                        &sell_intent,
                        sell_decl,
                        &view,
                        &costs,
                        scale,
                    )?;
                    runtime
                        .submit_adopted_plan(plan, sell.clone(), clock.now())
                        .map_err(host(&format!("{} sell", lot.instrument_id)))?;
                }
                pump(runtime, execd, clock)?;
                execd
                    .apply_adopted(&sell_intent, clock.now())
                    .map_err(host(&format!("{} sell record", lot.instrument_id)))?;
                pump(runtime, execd, clock)?;
                orders.push(order_report("SELL", &sell_intent, &sell, sold));
                "CLOSED_NONE"
            }
            None if stored.contains(&position_id) => "PRESENT",
            None => {
                let submitted = instant(&lot.buy.submitted_at)?;
                let (date, _, _) = kst(submitted);
                let calendar = TradingDaySet::new(
                    paper.market,
                    BTreeSet::from([date]),
                    BTreeSet::new(),
                    BTreeSet::new(),
                    (date, date),
                    "paper-adopt-v1",
                )
                .map_err(|e| AdoptError::Refused(format!("calendar: {e}")))?;
                let at = Pit4::new(submitted, submitted, submitted, submitted)
                    .map_err(|e| AdoptError::Refused(e.to_string()))?;
                let mut seq = cursor;
                manage
                    .open_entry(
                        &EntryOpening {
                            plan: &entry.plan,
                            draft: &entry.draft,
                            // No view here: the runner freezes the ATR of the sessions before
                            // the entry date at its first tick holding the lot (its entry names
                            // `ADOPT_FACT_PREFIX`; `composition/runner/entry_atr.rs`,
                            // OVERHAUL-1103 item 1).
                            atr: None,
                            starter: entry.starter.as_ref(),
                            playbook: None,
                            take_profit: None,
                            ticket: entry.ticket.as_ref(),
                            stop: None,
                        },
                        &calendar,
                        &mut seq,
                        at,
                    )
                    .map_err(|e| AdoptError::Refused(format!("{}: lot: {e}", lot.instrument_id)))?;
                let facts = facts_of(runtime, &buy_intent)?;
                manage.on_execution(&facts, &mut seq).map_err(|e| {
                    AdoptError::Refused(format!("{}: fills: {e}", lot.instrument_id))
                })?;
                let managed = manage.lot(&position_id).ok_or_else(|| {
                    AdoptError::Refused(format!("{position_id}: the lot did not open"))
                })?;
                if managed.state().qty().raw() != lot.buy.qty {
                    return Err(AdoptError::Refused(format!(
                        "{position_id}: the lot holds {} after its fills, the order {}",
                        managed.state().qty().raw(),
                        lot.buy.qty
                    )));
                }
                positions.push(PositionCommit {
                    position_id: position_id.clone(),
                    account_id: file.account_id.clone(),
                    lot_id: lot_id.clone(),
                    state: managed.state().clone(),
                    sidecar: managed
                        .sidecar()
                        .map_err(|e| AdoptError::Refused(format!("{position_id}: {e}")))?,
                    applied_cursor: managed.applied_cursor(),
                    expected_row_version: None,
                });
                "WRITTEN"
            }
        };
        lots.push(LotReport {
            instrument_id: instrument.as_str().to_owned(),
            position_id,
            open: lot.sell.is_none(),
            stop: lot.stop,
            orders,
            managed,
        });
    }
    if !positions.is_empty() {
        let state = runtime.runner_state().map_err(host("runner state"))?;
        runtime
            .commit_tick(
                TickCommit {
                    tick_seq: state.last_tick_seq + 1,
                    issued_seq: state.issued_seq,
                    positions,
                    ..TickCommit::default()
                },
                ExecutionMode::Shadow,
                clock.now(),
                crate::execution::CrashPoint::None,
            )
            .map_err(host("lot commit"))?;
    }
    pump(runtime, execd, clock)?;
    let after = runtime
        .capital_view(&account, clock.now())
        .map_err(host("ledger read"))?;
    let ledger = BTreeMap::from([
        ("opening".to_owned(), after.opening.raw()),
        ("cash_available".to_owned(), after.cash_available.raw()),
        ("hard_reserved".to_owned(), after.hard_reserved.raw()),
        ("deployed".to_owned(), after.deployed.raw()),
        ("realized_pnl".to_owned(), after.realized_pnl.raw()),
    ]);
    Ok(AdoptReport {
        check,
        account_id: file.account_id.clone(),
        opened_with,
        lots,
        ledger,
        broker,
    })
}

/// What a person's entry is placed against (`composition::human::entry`).
struct Terms<'a> {
    package: &'a stock_strategy::ir::CompiledPackage,
    account: &'a AccountKey,
    market: MarketId,
    fees: &'a stock_execution::FeeSchedule,
    scale: u8,
}

impl Terms<'_> {
    /// `lot`'s buy as the runner places a person's `LIMIT` entry, decided at the broker's instant
    /// with the engine sequence at 0: its ids, draft and plan follow from the file alone.
    fn entry(&self, lot: &AdoptLot, revision: u64) -> Result<(human::HumanEntry, u64), AdoptError> {
        let bad = |e: String| AdoptError::File(e);
        let price = |raw: i64| Price::new(raw, self.scale).map_err(|e| bad(e.to_string()));
        let instrument =
            InstrumentId::new(lot.instrument_id.clone()).map_err(|e| bad(e.to_string()))?;
        let submitted = instant(&lot.buy.submitted_at)?;
        let command = format!("adopt:{}", lot.buy.odno.trim());
        let ask = EntryAsk {
            command_id: &command,
            instrument: &instrument,
            quantity: Qty::new(lot.buy.qty, 0).map_err(|e| bad(e.to_string()))?,
            limit: Some(price(lot.buy.limit_price)?),
            tif: TimeInForce::Day,
            stop_line: price(lot.stop)?,
            tp_line: None,
            legs: &[],
            stop_lines: &[],
            tp_lines: &[],
            invalidation: None,
            playbook: None,
            confirm_high_value: false,
            expires_at_ns: submitted.saturating_add(86_400 * NS),
        };
        let buy_id = buy_broker_id(&lot.buy)?;
        let facts =
            [EventId::new(format!("{ADOPT_FACT_PREFIX}{buy_id}"))
                .map_err(|e| bad(e.to_string()))?];
        let terms = EntryTerms {
            package: self.package,
            account: self.account,
            instrument_market: Some(self.market),
            mode: ExecutionMode::Paper,
            fees: self.fees,
            account_revision: revision,
            money_scale: self.scale,
            ask: Err(human::QUOTE_ABSENT),
            price_band: None,
            band: None,
            fact_ids: &facts,
            read_digest: &buy_id,
            decided_at_ns: submitted,
            delivery_seq: 0,
        };
        human::entry(&ask, &terms, 0).map_err(|refusal| {
            AdoptError::Refused(format!(
                "{}: {}: {}",
                lot.instrument_id, refusal.code, refusal.cause
            ))
        })
    }
}

fn buy_broker_id(order: &AdoptOrderDecl) -> Result<String, AdoptError> {
    let (_, date, _) = kst(instant(&order.submitted_at)?);
    Ok(broker_order_id(&date, &order.odno))
}

/// The broker's record of `order`: the venue's order id and fill ids, each fill's fee on the
/// account's cost schedule.
fn adopted_order(
    order: &AdoptOrderDecl,
    side: Side,
    costs: &PaperCostSchedule,
    scale: u8,
) -> Result<AdoptedOrder, AdoptError> {
    let bad = |e: String| AdoptError::File(e);
    let submitted = instant(&order.submitted_at)?;
    let (_, date, _) = kst(submitted);
    let mut fills = Vec::new();
    for fill in &order.fills {
        let at = instant(&fill.at)?;
        let (_, _, time) = kst(at);
        let qty = Qty::new(fill.qty, 0).map_err(|e| bad(e.to_string()))?;
        let price = Price::new(fill.price, scale).map_err(|e| bad(e.to_string()))?;
        let fee = costs
            .fill_fee(side, price, qty, scale)
            .map_err(|e| bad(format!("fee: {e}")))?;
        fills.push(AdoptedFill {
            fill_id: FillId::new(format!(
                "{BROKER_ORDER_PREFIX}:{date}:{}:{time}:{}:{}",
                order.odno.trim(),
                fill.qty,
                fill.price
            ))
            .map_err(|e| bad(e.to_string()))?,
            qty,
            price,
            fee,
            at_ns: at,
        });
    }
    Ok(AdoptedOrder {
        broker_order_id: OrderId::new(broker_order_id(&date, &order.odno))
            .map_err(|e| bad(e.to_string()))?,
        broker_org_no: order.org_no.clone(),
        submitted_at_ns: submitted,
        fills,
    })
}

fn order_report(
    side: &'static str,
    intent: &str,
    order: &AdoptedOrder,
    registered: bool,
) -> OrderReport {
    OrderReport {
        side,
        intent_id: intent.to_owned(),
        broker_order_id: order.broker_order_id.as_str().to_owned(),
        outcome: if registered {
            "ALREADY_ADOPTED"
        } else {
            "ADOPTED"
        },
        fills: order
            .fills
            .iter()
            .map(|fill| FillReport {
                fill_id: fill.fill_id.as_str().to_owned(),
                qty: fill.qty.raw(),
                price: fill.price.raw(),
                fee: fill.fee.raw(),
                at_ns: fill.at_ns,
            })
            .collect(),
    }
}

/// The closing `SELL` of a closed lot: its whole quantity, the lot's pin and the person's book,
/// on the entry's decision.
fn sell_plan(
    buy: &ExecutionPlan,
    intent: &StrategyIntent,
    sell_intent: &str,
    sell: &AdoptOrderDecl,
    view: &crate::execution::CapitalView,
    costs: &PaperCostSchedule,
    scale: u8,
) -> Result<ExecutionPlan, AdoptError> {
    let bad = |e: String| AdoptError::Refused(e);
    let limit = Price::new(sell.limit_price, scale).map_err(|e| bad(e.to_string()))?;
    let qty = Qty::new(sell.qty, 0).map_err(|e| bad(e.to_string()))?;
    let mut ordering = intent.ordering().clone();
    ordering.stable_id = sell_intent.to_owned();
    let provenance = intent
        .provenance()
        .filter(|provenance| provenance.actor == ActionActor::Human)
        .ok_or_else(|| bad("the entry is not a person's".to_owned()))?;
    let sell_strategy = StrategyIntent::new(
        IntentId::new(sell_intent).map_err(|e| bad(e.to_string()))?,
        StrategyId::new(HUMAN_MANUAL).map_err(|e| bad(e.to_string()))?,
        intent.pin().clone(),
        intent.lot_id().cloned(),
        intent.account().clone(),
        intent.instrument_id().clone(),
        Side::Sell,
        qty,
        Some(limit),
        ordering,
    )
    .map_err(|e| bad(e.to_string()))?
    .with_provenance(provenance);
    let fee = costs
        .fill_fee(Side::Sell, limit, qty, scale)
        .map_err(|e| bad(format!("fee: {e}")))?;
    Ok(ExecutionPlan {
        intents: vec![sell_strategy],
        intent_revision: 1,
        expected_account_revision: view.account_revision,
        expected_position_revision: buy.expected_position_revision,
        purpose: Purpose::Exit,
        tif: TimeInForce::Day,
        reservation_price: limit,
        fee_budget: fee,
        decision: buy.decision.clone(),
        price_band: None,
        session: Default::default(),
    })
}

/// The runtime's execution facts of `intent`, as the runner reads them.
fn facts_of(runtime: &HostService, intent: &str) -> Result<Vec<ExecutionFact>, AdoptError> {
    let mut facts = Vec::new();
    let mut cursor = 0;
    loop {
        let page = runtime
            .execution_events_after(cursor, 1_024)
            .map_err(host("execution events"))?;
        let Some(last) = page.last().map(|record| record.causal_seq) else {
            break;
        };
        for record in page.into_iter().filter(|record| record.intent_id == intent) {
            facts.push(ExecutionFact {
                causal_seq: record.causal_seq,
                event_id: record.event_id,
                intent_id: record.intent_id,
                account_id: record.account_id,
                instrument_id: record.instrument_id,
                side: record.side,
                event: record.event,
                occurred_at_ns: record.occurred_at_ns,
                order_id: record.order_id,
                state: record.state,
                cumulative_filled: record.cumulative_filled,
                remaining: record.remaining,
                cancelled: record.cancelled,
            });
        }
        cursor = last;
    }
    Ok(facts)
}

/// The command's one JSON line.
///
/// # Errors
///
/// A report that does not serialize (none does).
pub fn render(outcome: &Result<AdoptReport, AdoptError>) -> Result<String, serde_json::Error> {
    let line = match outcome {
        Ok(report) => {
            let mut line = json!({ "verb": VERB, "ok": true });
            if let (Value::Object(line), Value::Object(fields)) =
                (&mut line, serde_json::to_value(report)?)
            {
                line.extend(fields);
            }
            line
        }
        Err(error) => json!({
            "verb": VERB,
            "ok": false,
            "reason": error.code(),
            "detail": error.to_string(),
        }),
    };
    serde_json::to_string(&line)
}
