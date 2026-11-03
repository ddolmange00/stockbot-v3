//! The held lane: the extended-session minutes of a market's lots and working orders while the
//! collector's window is not that market's (lead 6e 2026-10-14, decision ⑦'s input).
//!
//! # Why a lane beside the windows
//!
//! One KIS websocket serves both markets in turn ([`crate::schedule`]), so a market's REST tape
//! ([`crate::tape`]) runs only inside its window, and the windows cut the extended sessions:
//!
//! | market | extended session | its window | outside the window, inside the session |
//! |---|---|---|---|
//! | KR | 08:00–20:00 KST (NXT pre-market from 08:00) | 08:50–20:10 KST | the NXT pre-market 08:00–08:50 |
//! | US, daylight saving | 04:00–20:00 EDT | 07:10–19:50 EDT (clamped to the KR windows) | 04:00–07:10 and 19:50–20:00 |
//! | US, winter | 04:00–20:00 EST | 06:10–18:50 EST | 04:00–06:10 and 18:50–20:00 |
//!
//! An extended-session stop guards a lot over those minutes too, and a minute paged back at the
//! window's open is a late fact, not a live one. So this lane — a long-lived task like the desk's
//! live watch, REST only, no socket — polls, for each market served whose window is not open, the
//! minutes of the lots and working orders that market's extended session prints.
//!
//! # What it polls
//!
//! The runtime's demand (`hot_demand.v1`, which the runner states for every lot of every market at
//! each tick): its `OPEN_POSITION` and `PENDING_ORDER` entries of the market ([`held_targets`]),
//! as [`TapeTarget`]s with `held_due` — no book, never the socket. A US id whose listing venue
//! neither the id, another entry of the document nor the venue map names is not polled (counted:
//! `unsupported`). A stale or unreadable demand keeps its last list (a lot does not vanish when
//! the runner is quiet); the view says which.
//!
//! # When
//!
//! A market's lane runs when the market's calendar says the local date trades, the instant lies in
//! that date's extended session ([`extended_hours`], from its first complete minute to
//! [`AFTER_CLOSE_NS`] past its end), outside the regular phase (the regular session is the
//! window's), with a target, and the market's window has not claimed it ([`LaneGates`]).
//!
//! # How
//!
//! An activation is one market's date: a fresh [`Tape`] over the targets, one cycle a minute
//! ([`POLL_OFFSET`] after the boundary), and fresh lake writers. The tape's own extended phase does
//! the work: a US cycle polls the lots first under its call cap and writes the pre- and
//! after-market minutes ([`TAPE_EXT_DATASET`], `bars_rest_ext`); a KR cycle before the open polls
//! the NXT minutes only (`crate::nxt`, `bars_nxt`). Regular-session bars a first contact pages
//! through and books are not the lane's ([`lane_batch`]): `bars_rest` is the window's.
//!
//! # One writer per partition at a time
//!
//! The lane writes the same partitions as the market's window (`bars_rest_ext` /
//! `bars_nxt`, `market=<M>/tf=M1/date/bucket`). A [`LaneGates`] gate per market keeps them apart:
//! the window claims its market before it opens its tape's writers and holds the claim until its
//! last commit; the lane holds the gate only while an activation is open, looks every
//! [`CLAIM_CHECK`] — in a cycle or between them — whether the window wants it, and if so stops,
//! commits what it holds and lets go. Each activation's writers are fresh, so each seeds from the
//! committed generation (`LakeWriter`: a restart is a continuous run; an identical re-derivation is
//! no row, a differing one the next revision). The writer's generation guard is the backstop: a
//! lost race is a refused commit, never a corrupt partition.
//!
//! # The call budget
//!
//! KIS meters REST calls per app key. While the other market's window is open, the lane calls on
//! that window's tape client ([`HeldLaneInput::window_api`]), so the one pacer bounds the sum of
//! both per second, and the window's tape view's REST counters include the lane's calls; between
//! windows it calls on its own client of the same key, then the key's only collector spender.
//! Per minute the tape's caps apply (`EXT_CALLS_PER_MINUTE`, `NXT_CALLS_PER_MINUTE`), lots first.
//!
//! # What health says
//!
//! [`HeldLaneView`]: per market, a state code ([`HeldLaneState`]), the date, the demand's
//! standing, the targets and unsupported ids, cycles, calls, capped cycles, rows committed, the
//! failing lanes and their errors, the last cycle's instant, the newest committed minute's end and
//! the lag between the two.
//!
//! # Lake gc
//!
//! The lane writes no dataset the window does not; its generations of a date are collected by
//! that market's passes: the pre-market's by the window that follows it, the US after-market's by
//! the US window's queued close passes, which start from the collector's idle loop — after the KR
//! window the lane runs beside.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use stock_data::calendar::{
    MarketCalendar, TradingDaySet, UsRuleCalendar, local_datetime, market_tz,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::DemandReason;
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, watch};

use crate::collector::{DemandStanding, TapeWriters, commit_tape_batch, wire_instrument};
use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::hot::UsVenue;
use crate::hot_demand::HotDemandDocument;
use crate::pipeline::LakeWriter;
use crate::rest::SharedRest;
use crate::tape::{
    AFTER_CLOSE_NS, CYCLE_BUDGET, POLL_OFFSET, QuoteApi, TAPE_EXT_DATASET, Tape, TapeBatch,
    TapePhase, TapeTarget, extended_hours, tape_phase,
};

const MINUTE_NS: i64 = 60 * 1_000_000_000;

/// How often the lane looks whether a window claimed the market it holds.
pub const CLAIM_CHECK: Duration = Duration::from_millis(250);

/// How often a window still waiting for its market logs the wait.
const CLAIM_LOG_EVERY: Duration = Duration::from_secs(5);

/// Errors kept in a market's view.
const ERRORS_KEPT: usize = 5;

// ── the gates ────────────────────────────────────────────────────────────────

/// One market's writer token: the window's or the lane's, never both (module doc).
#[derive(Clone, Debug, Default)]
struct MarketGate {
    lock: Arc<Mutex<()>>,
    wanted: Arc<AtomicBool>,
}

/// The per-market gates the windows and the lane share (module doc, "One writer per partition at
/// a time").
#[derive(Clone, Debug, Default)]
pub struct LaneGates {
    kr: MarketGate,
    us: MarketGate,
}

impl LaneGates {
    fn gate(&self, market: MarketId) -> &MarketGate {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        }
    }

    /// The window's claim on `market`: from now the lane opens no activation of it, and one it
    /// holds stops within [`CLAIM_CHECK`] and a commit. Resolves once the lane has let go.
    pub async fn claim(&self, market: MarketId) -> WindowClaim {
        let gate = self.gate(market);
        gate.wanted.store(true, Ordering::SeqCst);
        let started = tokio::time::Instant::now();
        let guard = loop {
            match tokio::time::timeout(CLAIM_LOG_EVERY, Arc::clone(&gate.lock).lock_owned()).await {
                Ok(guard) => break guard,
                Err(_) => tracing::warn!(
                    market = market.code(),
                    waited_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    "the window waits for the held lane to hand its market back"
                ),
            }
        };
        WindowClaim {
            wanted: Arc::clone(&gate.wanted),
            waited: started.elapsed(),
            _guard: guard,
        }
    }

    /// Whether `market`'s window has claimed it.
    pub fn wanted(&self, market: MarketId) -> bool {
        self.gate(market).wanted.load(Ordering::SeqCst)
    }

    /// The lane's hold on `market`, unless its window claimed it or holds it.
    pub fn try_hold(&self, market: MarketId) -> Option<OwnedMutexGuard<()>> {
        let gate = self.gate(market);
        if gate.wanted.load(Ordering::SeqCst) {
            return None;
        }
        Arc::clone(&gate.lock).try_lock_owned().ok()
    }
}

/// A window's hold on its market's partitions; dropping it hands them back to the lane.
#[derive(Debug)]
pub struct WindowClaim {
    wanted: Arc<AtomicBool>,
    /// How long the claim waited for the lane to let go.
    pub waited: Duration,
    _guard: OwnedMutexGuard<()>,
}

impl Drop for WindowClaim {
    fn drop(&mut self) {
        self.wanted.store(false, Ordering::SeqCst);
    }
}

// ── the targets ──────────────────────────────────────────────────────────────

/// The lots and working orders of `market` in the runtime's demand as the lane's targets (module
/// doc, "What it polls"), then the candidates the runner seated for the morning batch
/// (`HotDemandDocument::pre_open_seats`, OVERHAUL-1103 D10: KR their NXT pre-market minutes
/// 08:00–08:50, the batch's price) as `pre_open_due` targets, and how many held ids it cannot
/// poll.
pub fn held_targets(
    document: Option<&HotDemandDocument>,
    us_venues: &BTreeMap<String, UsVenue>,
    market: MarketId,
) -> (Vec<TapeTarget>, usize) {
    let (mut targets, unsupported) = held_targets_of(
        document,
        us_venues,
        market,
        &[DemandReason::OpenPosition, DemandReason::PendingOrder],
    );
    let Some(document) = document else {
        return (targets, unsupported);
    };
    for id in document.pre_open_seats_of(market) {
        let Ok(wire) = wire_instrument(&id, Some(market)) else {
            continue;
        };
        let us_venue = match market {
            MarketId::Kr => None,
            MarketId::Us => match wire
                .us_venue
                .or_else(|| us_venues.get(&wire.ticker).copied())
            {
                Some(venue) => Some(venue),
                None => continue,
            },
        };
        if InstrumentId::new(wire.ticker.as_str()).is_err()
            || targets
                .iter()
                .any(|target| target.instrument_id == wire.ticker)
        {
            continue;
        }
        targets.push(TapeTarget {
            instrument_id: wire.ticker,
            us_venue,
            ws_held: false,
            book_due: false,
            held_due: false,
            exit_due: false,
            pre_open_due: true,
        });
    }
    (targets, unsupported)
}

/// [`held_targets`] of the entries of `reasons` only (the desk's live watch follows the lots'
/// prices: `OPEN_POSITION` alone, `crate::live::watch`).
pub fn held_targets_of(
    document: Option<&HotDemandDocument>,
    us_venues: &BTreeMap<String, UsVenue>,
    market: MarketId,
    reasons: &[DemandReason],
) -> (Vec<TapeTarget>, usize) {
    let Some(document) = document else {
        return (Vec::new(), 0);
    };
    let entries: Vec<_> = document
        .entries
        .iter()
        .filter(|entry| entry.market == market)
        .collect();
    // A venue any entry of the document names (`NAS:AAPL`) holds for its bare spelling too, as
    // the HOT set declares it.
    let mut venues = us_venues.clone();
    for entry in &entries {
        if let Ok(wire) = wire_instrument(&entry.instrument_id, Some(market))
            && let Some(venue) = wire.us_venue
        {
            venues.entry(wire.ticker).or_insert(venue);
        }
    }
    let mut targets: Vec<TapeTarget> = Vec::new();
    let mut unsupported: BTreeSet<&str> = BTreeSet::new();
    for entry in entries {
        if !reasons.contains(&entry.reason) {
            continue;
        }
        let Ok(wire) = wire_instrument(&entry.instrument_id, Some(market)) else {
            unsupported.insert(entry.instrument_id.as_str());
            continue;
        };
        if InstrumentId::new(wire.ticker.as_str()).is_err() {
            unsupported.insert(entry.instrument_id.as_str());
            continue;
        }
        let us_venue = match market {
            MarketId::Kr => None,
            MarketId::Us => match wire.us_venue.or_else(|| venues.get(&wire.ticker).copied()) {
                Some(venue) => Some(venue),
                None => {
                    unsupported.insert(entry.instrument_id.as_str());
                    continue;
                }
            },
        };
        if targets
            .iter()
            .any(|target| target.instrument_id == wire.ticker)
        {
            continue;
        }
        targets.push(TapeTarget {
            instrument_id: wire.ticker,
            us_venue,
            ws_held: false,
            book_due: false,
            held_due: true,
            exit_due: false,
            pre_open_due: false,
        });
    }
    (targets, unsupported.len())
}

/// What a lane cycle's batch writes: its extended-session and NXT minutes only (module doc,
/// "How") — the regular-session bars a first contact paged through and the books are the
/// window's.
pub fn lane_batch(batch: TapeBatch) -> TapeBatch {
    TapeBatch {
        ext_bars: batch.ext_bars,
        nxt_bars: batch.nxt_bars,
        ..TapeBatch::default()
    }
}

// ── what the collector hands it, what it says ────────────────────────────────

/// What the collector hands the lane, replaced as it changes.
#[derive(Clone, Debug, Default)]
pub struct HeldLaneInput {
    /// The KR targets ([`held_targets`]).
    pub kr: Vec<TapeTarget>,
    /// The US targets ([`held_targets`]).
    pub us: Vec<TapeTarget>,
    /// Held KR ids the lane cannot poll.
    pub kr_unsupported: usize,
    /// Held US ids the lane cannot poll.
    pub us_unsupported: usize,
    /// Where the runtime's demand stands.
    pub demand: DemandStanding,
    /// The open window's tape client (its first key), whose pacer the lane shares (module doc,
    /// "The call budget"); `None` between windows.
    pub window_api: Option<SharedRest>,
}

impl HeldLaneInput {
    fn targets(&self, market: MarketId) -> &[TapeTarget] {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        }
    }

    fn unsupported(&self, market: MarketId) -> usize {
        match market {
            MarketId::Kr => self.kr_unsupported,
            MarketId::Us => self.us_unsupported,
        }
    }
}

/// Where a market's lane stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HeldLaneState {
    /// Not judged yet.
    #[default]
    Starting,
    /// An activation is open: its last cycle ran.
    Active,
    /// The market's window holds its partitions: its tape polls the lots.
    WindowHeld,
    /// Outside the date's extended session.
    OutOfSpan,
    /// Inside the regular phase: the window's.
    RegularSession,
    /// The market's calendar says the date does not trade.
    NotATradingDay,
    /// The market's calendar has no verdict for the date.
    CalendarUnknown,
    /// No lot and no working order of the market in the demand.
    NoTargets,
    /// The last cycle or commit failed (`last_failure`); the activation was closed and the next
    /// minute opens a fresh one.
    Failed,
}

/// One market's lane, for the collector's snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HeldLaneMarketView {
    /// Where it stands.
    pub state: HeldLaneState,
    /// The market's local date judged last.
    pub date: Option<String>,
    /// Where the runtime's demand stood.
    pub demand: DemandStanding,
    /// Lots and working orders polled.
    pub targets: usize,
    /// Held ids it cannot poll (no wire identity, or a US id without a venue).
    pub unsupported: usize,
    /// Cycles run, this process.
    pub cycles: u64,
    /// Calls spent, this process.
    pub calls: u64,
    /// Cycles stopped at a call cap, this process.
    pub capped_cycles: u64,
    /// `bars_rest_ext` rows committed, this process.
    pub ext_rows_committed: u64,
    /// `bars_nxt` rows committed, this process.
    pub nxt_rows_committed: u64,
    /// The open activation's failing instruments.
    pub failing: usize,
    /// The open activation's last errors (codes, at most five).
    pub errors: Vec<String>,
    /// When the last cycle ended, Unix ns.
    pub last_cycle_at_ns: Option<i64>,
    /// The end of the newest minute committed for `date`, Unix ns.
    pub newest_minute_end_ns: Option<i64>,
    /// `last_cycle_at_ns` − `newest_minute_end_ns`: how far the committed minutes trail.
    pub lag_ns: Option<i64>,
    /// The last failed cycle or commit (`cycle: <code>` / `commit: <code>`).
    pub last_failure: Option<String>,
}

/// The held lane, for the collector's snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HeldLaneView {
    /// Per market served, by market code.
    pub markets: BTreeMap<String, HeldLaneMarketView>,
    /// The lane's task ended (the collector continues without it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
}

// ── the lane ─────────────────────────────────────────────────────────────────

/// How the lane is set up.
#[derive(Clone)]
pub struct HeldLaneConfig {
    /// Markets served.
    pub markets: Vec<MarketId>,
    /// Canonical lake root; `None` writes nothing.
    pub lake_root: Option<PathBuf>,
    /// Poll, commit nothing.
    pub dry_run: bool,
    /// The KR calendar.
    pub kr: TradingDaySet,
    /// The US calendar.
    pub us: UsRuleCalendar,
}

/// What a market's lane does at an instant.
enum Decision {
    Idle(HeldLaneState, Option<String>),
    Run(SessionSpec),
}

/// The lane's decision for `market` at `now_ns` (module doc, "When").
fn decide(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now_ns: i64,
    targets: usize,
    wanted: bool,
) -> Result<Decision, StreamError> {
    let date = local_datetime(now_ns, market_tz(market)).date_naive();
    let date_iso = date.format("%Y-%m-%d").to_string();
    let early_close = match crate::schedule::verdict(calendar, date)? {
        None => {
            return Ok(Decision::Idle(
                HeldLaneState::CalendarUnknown,
                Some(date_iso),
            ));
        }
        Some(None) => {
            return Ok(Decision::Idle(
                HeldLaneState::NotATradingDay,
                Some(date_iso),
            ));
        }
        Some(Some(early_close)) => early_close,
    };
    let hours = calendar
        .session_hours(date)
        .map_err(|error| StreamError::Config {
            field: "session hours",
            reason: error.to_string(),
        })?;
    let spec =
        SessionSpec::resolve(market, &date_iso, true, early_close)?.with_session_hours(hours)?;
    let (start_ns, end_ns) = extended_hours(&spec);
    let state = if now_ns < start_ns + MINUTE_NS || now_ns > end_ns + AFTER_CLOSE_NS {
        HeldLaneState::OutOfSpan
    } else if tape_phase(&spec, now_ns) == TapePhase::Regular {
        HeldLaneState::RegularSession
    } else if wanted {
        HeldLaneState::WindowHeld
    } else if targets == 0 {
        HeldLaneState::NoTargets
    } else {
        return Ok(Decision::Run(spec));
    };
    Ok(Decision::Idle(state, Some(date_iso)))
}

/// One market's open date.
struct Activation {
    date: String,
    tape: Tape,
    ext_writer: Option<LakeWriter>,
    nxt_writer: Option<LakeWriter>,
    newest_end_ns: Option<i64>,
    _hold: OwnedMutexGuard<()>,
}

impl Activation {
    fn open(config: &HeldLaneConfig, spec: SessionSpec, hold: OwnedMutexGuard<()>) -> Activation {
        let writer = |dataset: &'static str, tag: &str| match (&config.lake_root, config.dry_run) {
            (Some(root), false) => Some(LakeWriter::for_dataset(
                root.clone(),
                format!("stock-stream-held-{tag}-{}", std::process::id()),
                dataset,
                Timeframe::M1,
            )),
            _ => None,
        };
        let market = spec.market();
        Activation {
            date: spec.date_iso().to_string(),
            ext_writer: if market == MarketId::Us {
                writer(TAPE_EXT_DATASET, "ext")
            } else {
                None
            },
            nxt_writer: if market == MarketId::Kr {
                writer(crate::nxt::NXT_DATASET, "nxt")
            } else {
                None
            },
            tape: Tape::new(spec, stock_domain::lake::INTRADAY_DEFAULT_BUCKETS, false),
            newest_end_ns: None,
            _hold: hold,
        }
    }
}

/// The lane's state across minutes.
pub struct HeldLane {
    config: HeldLaneConfig,
    gates: LaneGates,
    /// KR's, US's.
    activations: [Option<Activation>; 2],
    view: HeldLaneView,
}

const fn slot(market: MarketId) -> usize {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 1,
    }
}

impl HeldLane {
    /// A lane with no activation.
    pub fn new(config: HeldLaneConfig, gates: LaneGates) -> HeldLane {
        let view = HeldLaneView {
            markets: config
                .markets
                .iter()
                .map(|market| (market.code().to_string(), HeldLaneMarketView::default()))
                .collect(),
            fault: None,
        };
        HeldLane {
            config,
            gates,
            activations: [None, None],
            view,
        }
    }

    /// The lane's view.
    pub fn view(&self) -> &HeldLaneView {
        &self.view
    }

    /// Whether `market` has an open activation.
    pub fn holds(&self, market: MarketId) -> bool {
        self.activations[slot(market)].is_some()
    }

    /// Closes `market`'s activation: its writers and its hold on the gate go.
    fn release(&mut self, market: MarketId) {
        self.activations[slot(market)] = None;
    }

    /// Closes every activation a window claimed.
    fn release_claimed(&mut self) {
        for market in [MarketId::Kr, MarketId::Us] {
            if self.holds(market) && self.gates.wanted(market) {
                self.release(market);
                self.market_view(market).state = HeldLaneState::WindowHeld;
            }
        }
    }

    fn market_view(&mut self, market: MarketId) -> &mut HeldLaneMarketView {
        self.view
            .markets
            .entry(market.code().to_string())
            .or_default()
    }

    /// One minute of `market` (module doc): judge, then open or keep its activation and run one
    /// cycle on `api`, commit its minutes, and close it when its window claimed it or it failed.
    pub async fn step<A: QuoteApi>(
        &mut self,
        market: MarketId,
        now_ns: i64,
        input: &HeldLaneInput,
        api: &mut A,
        shutdown: &watch::Receiver<bool>,
    ) {
        let targets = input.targets(market).to_vec();
        let decision = {
            let calendar: &dyn MarketCalendar = match market {
                MarketId::Kr => &self.config.kr,
                MarketId::Us => &self.config.us,
            };
            decide(
                calendar,
                market,
                now_ns,
                targets.len(),
                self.gates.wanted(market),
            )
        };
        {
            let view = self.market_view(market);
            view.demand = input.demand;
            view.targets = targets.len();
            view.unsupported = input.unsupported(market);
        }
        let spec = match decision {
            Ok(Decision::Run(spec)) => spec,
            Ok(Decision::Idle(state, date)) => {
                self.release(market);
                let view = self.market_view(market);
                view.state = state;
                view.date = date;
                view.failing = 0;
                view.errors.clear();
                return;
            }
            Err(error) => {
                self.release(market);
                let view = self.market_view(market);
                view.state = HeldLaneState::Failed;
                view.last_failure = Some(format!("calendar: {}", error.code()));
                return;
            }
        };
        if self.activations[slot(market)]
            .as_ref()
            .is_some_and(|activation| activation.date != spec.date_iso())
        {
            self.release(market);
        }
        if self.activations[slot(market)].is_none() {
            let date = spec.date_iso().to_string();
            let Some(hold) = self.gates.try_hold(market) else {
                let view = self.market_view(market);
                view.state = HeldLaneState::WindowHeld;
                view.date = Some(date);
                return;
            };
            self.activations[slot(market)] = Some(Activation::open(&self.config, spec, hold));
            let view = self.market_view(market);
            view.newest_minute_end_ns = None;
            view.lag_ns = None;
        }
        let gates = self.gates.clone();
        let dry_run = self.config.dry_run;
        let Some(activation) = self.activations[slot(market)].as_mut() else {
            return;
        };
        let (calls_before, capped_before) = spent(&activation.tape);
        let deadline = tokio::time::Instant::now() + CYCLE_BUDGET / 2;
        let (sink, mut rows) = mpsc::channel::<TapeBatch>(64);
        let mut batches: Vec<TapeBatch> = Vec::new();
        let mut claimed = false;
        let outcome = {
            let cycle = activation.tape.cycle(api, &targets, false, deadline, &sink);
            tokio::pin!(cycle);
            let mut check = tokio::time::interval(CLAIM_CHECK);
            loop {
                tokio::select! {
                    outcome = &mut cycle => break outcome,
                    Some(batch) = rows.recv() => batches.push(batch),
                    _ = check.tick() => {
                        if gates.wanted(market) || *shutdown.borrow() {
                            claimed = true;
                            break Ok(());
                        }
                    }
                }
            }
        };
        drop(sink);
        while let Ok(batch) = rows.try_recv() {
            batches.push(batch);
        }
        let mut failure = outcome
            .err()
            .map(|error| format!("cycle: {}", error.code()));
        let (mut ext_rows, mut nxt_rows) = (0_u64, 0_u64);
        for batch in batches {
            let batch = lane_batch(batch);
            let newest = batch
                .ext_bars
                .iter()
                .chain(batch.nxt_bars.iter())
                .flat_map(|unit| unit.rows.iter())
                .map(|row| row.ts_ns + MINUTE_NS)
                .max();
            match commit_tape_batch(
                TapeWriters {
                    bars: None,
                    ext_bars: activation.ext_writer.as_mut(),
                    nxt_bars: activation.nxt_writer.as_mut(),
                    // The session's tape states the coverage (`lane_batch` keeps none).
                    coverage: None,
                    quotes: None,
                },
                dry_run,
                &batch,
            ) {
                Ok(committed) => {
                    ext_rows += committed.ext_bars;
                    nxt_rows += committed.nxt_bars;
                    activation.newest_end_ns = activation.newest_end_ns.max(newest);
                }
                Err(error) => {
                    failure = Some(format!("commit: {}", error.code()));
                    break;
                }
            }
        }
        let (calls_after, capped_after) = spent(&activation.tape);
        let tape_view = activation.tape.view();
        let failing = tape_view.failing + tape_view.nxt.failing;
        let errors: Vec<String> = tape_view
            .errors
            .iter()
            .chain(tape_view.nxt.errors.iter())
            .take(ERRORS_KEPT)
            .cloned()
            .collect();
        let date = activation.date.clone();
        let newest_end_ns = activation.newest_end_ns;
        let ended_at_ns = crate::wall_clock_ns().ok();
        let view = self.market_view(market);
        view.state = if failure.is_some() {
            HeldLaneState::Failed
        } else if claimed {
            HeldLaneState::WindowHeld
        } else {
            HeldLaneState::Active
        };
        view.date = Some(date);
        view.cycles += 1;
        view.calls += calls_after.saturating_sub(calls_before);
        view.capped_cycles += capped_after.saturating_sub(capped_before);
        view.ext_rows_committed += ext_rows;
        view.nxt_rows_committed += nxt_rows;
        view.failing = failing;
        view.errors = errors;
        view.last_cycle_at_ns = ended_at_ns;
        view.newest_minute_end_ns = newest_end_ns;
        view.lag_ns = ended_at_ns
            .zip(newest_end_ns)
            .map(|(ended, newest)| ended - newest);
        if failure.is_some() {
            view.last_failure = failure.clone();
        }
        if failure.is_some() || claimed {
            self.release(market);
        }
    }
}

/// The calls and capped cycles a tape has spent: its extended phases' and its NXT pass's.
fn spent(tape: &Tape) -> (u64, u64) {
    let view = tape.view();
    (
        view.ext_calls + view.nxt.calls,
        view.ext_capped_cycles + view.nxt.capped_cycles,
    )
}

/// Runs the lane until `shutdown` turns true (module doc): a pass over the markets at once, then
/// one [`POLL_OFFSET`] after every minute boundary; between passes it lets go within
/// [`CLAIM_CHECK`] of any market a window claims. The view is replaced after each pass.
///
/// # Errors
///
/// A clock that cannot be read. A failed call, cycle or commit is the market's, in its view.
pub async fn run(
    config: HeldLaneConfig,
    gates: LaneGates,
    own_api: SharedRest,
    input: watch::Receiver<HeldLaneInput>,
    view_tx: watch::Sender<HeldLaneView>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let markets = config.markets.clone();
    let mut lane = HeldLane::new(config, gates);
    let mut first = true;
    let mut check = tokio::time::interval(CLAIM_CHECK);
    'minutes: loop {
        let now = crate::wall_clock_ns()?;
        let wake_ns = if first {
            now
        } else {
            now - now.rem_euclid(MINUTE_NS)
                + MINUTE_NS
                + i64::try_from(POLL_OFFSET.as_nanos()).unwrap_or(0)
        };
        first = false;
        let wake = tokio::time::Instant::now()
            + Duration::from_nanos(u64::try_from(wake_ns.saturating_sub(now)).unwrap_or(0));
        loop {
            tokio::select! {
                () = tokio::time::sleep_until(wake) => break,
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break 'minutes;
                    }
                }
                _ = check.tick() => lane.release_claimed(),
            }
        }
        let input_now = input.borrow().clone();
        for &market in &markets {
            if *shutdown.borrow() {
                break 'minutes;
            }
            let mut api = input_now
                .window_api
                .clone()
                .unwrap_or_else(|| own_api.clone());
            let now = crate::wall_clock_ns()?;
            lane.step(market, now, &input_now, &mut api, &shutdown)
                .await;
        }
        view_tx.send_replace(lane.view().clone());
    }
    for market in [MarketId::Kr, MarketId::Us] {
        lane.release(market);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use chrono::{NaiveDate, TimeZone};
    use serde_json::{Value, json};

    use super::*;
    use crate::hot_demand::{HotDemandEntry, PreOpenSeat};
    use crate::rest::RestStats;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    fn at(market: MarketId, text: &str) -> i64 {
        let naive =
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("date time");
        market_tz(market)
            .from_local_datetime(&naive)
            .single()
            .and_then(|local| local.timestamp_nanos_opt())
            .expect("instant")
    }

    fn kr_calendar() -> TradingDaySet {
        let open: BTreeSet<NaiveDate> = ["2026-10-14", "2026-10-15", "2026-11-02"]
            .into_iter()
            .map(date)
            .collect();
        TradingDaySet::kr(open, (date("2026-10-10"), date("2026-11-08")), "test").expect("kr")
    }

    fn entry(market: MarketId, id: &str, reason: DemandReason) -> HotDemandEntry {
        HotDemandEntry {
            market,
            instrument_id: id.to_string(),
            reason,
            strategy_id: None,
            requested_at_ns: 1,
            priority: None,
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: None,
            proximity_cause: None,
            watch_source: None,
        }
    }

    fn state(decision: Decision) -> HeldLaneState {
        match decision {
            Decision::Idle(state, _) => state,
            Decision::Run(_) => HeldLaneState::Active,
        }
    }

    /// OVERHAUL-1103 D10: the candidates the runner seated for the morning batch are the lane's
    /// targets too — after the lots, `pre_open_due` and not `held_due` (no first-contact paging, no
    /// extended-session stop) — once each, a lot's name staying the lot's; another market's seat
    /// is not this market's, and a US seat without a venue is not polled.
    #[test]
    fn the_seated_candidates_follow_the_lots_as_pre_open_targets() {
        let document = HotDemandDocument::new(
            1,
            "test",
            vec![
                entry(MarketId::Kr, "005930", DemandReason::OpenPosition),
                entry(MarketId::Kr, "000660", DemandReason::EntryNearCandidate),
            ],
            Vec::new(),
        )
        .with_pre_open_seats(vec![
            PreOpenSeat {
                market: MarketId::Kr,
                instrument_id: "000660".to_owned(),
            },
            PreOpenSeat {
                market: MarketId::Kr,
                instrument_id: "005930".to_owned(),
            },
            PreOpenSeat {
                market: MarketId::Us,
                instrument_id: "ZZZZ".to_owned(),
            },
            PreOpenSeat {
                market: MarketId::Us,
                instrument_id: "KO".to_owned(),
            },
        ]);
        let map: BTreeMap<String, UsVenue> =
            [("KO".to_string(), UsVenue::Nys)].into_iter().collect();
        let (kr, unsupported) = held_targets(Some(&document), &map, MarketId::Kr);
        assert_eq!(
            kr.iter()
                .map(|t| (t.instrument_id.as_str(), t.held_due, t.pre_open_due))
                .collect::<Vec<_>>(),
            [("005930", true, false), ("000660", false, true)]
        );
        assert_eq!(unsupported, 0);
        let (us, _) = held_targets(Some(&document), &map, MarketId::Us);
        assert_eq!(
            us.iter()
                .map(|t| (t.instrument_id.as_str(), t.us_venue, t.pre_open_due))
                .collect::<Vec<_>>(),
            [("KO", Some(UsVenue::Nys), true)],
            "ZZZZ: no venue anywhere"
        );
    }

    /// The lots and working orders of the market, once each, with their venue; a candidate is
    /// not held; a US id no entry nor the map gives a venue is counted, not polled.
    #[test]
    fn the_targets_are_the_lots_and_working_orders_with_a_venue() {
        let document = HotDemandDocument::new(
            1,
            "test",
            vec![
                entry(MarketId::Kr, "005930", DemandReason::OpenPosition),
                entry(MarketId::Kr, "005930", DemandReason::PendingOrder),
                entry(MarketId::Kr, "000660", DemandReason::EntryNearCandidate),
                entry(MarketId::Us, "NAS:AAPL", DemandReason::OpenPosition),
                entry(MarketId::Us, "KO", DemandReason::PendingOrder),
                entry(MarketId::Us, "MSFT", DemandReason::OpenPosition),
                entry(MarketId::Us, "NYS:XOM", DemandReason::EntryNearCandidate),
                entry(MarketId::Us, "XOM", DemandReason::OpenPosition),
                entry(MarketId::Us, "ZZZZ", DemandReason::OpenPosition),
            ],
            Vec::new(),
        );
        let map: BTreeMap<String, UsVenue> = [
            ("KO".to_string(), UsVenue::Nys),
            ("MSFT".to_string(), UsVenue::Nas),
        ]
        .into_iter()
        .collect();
        let (kr, kr_unsupported) = held_targets(Some(&document), &map, MarketId::Kr);
        assert_eq!(
            kr.iter()
                .map(|t| (t.instrument_id.as_str(), t.held_due, t.book_due, t.ws_held))
                .collect::<Vec<_>>(),
            [("005930", true, false, false)]
        );
        assert_eq!(kr_unsupported, 0);
        let (us, us_unsupported) = held_targets(Some(&document), &map, MarketId::Us);
        let mut got: Vec<(String, Option<UsVenue>)> = us
            .iter()
            .map(|t| (t.instrument_id.clone(), t.us_venue))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("AAPL".to_string(), Some(UsVenue::Nas)),
                ("KO".to_string(), Some(UsVenue::Nys)),
                ("MSFT".to_string(), Some(UsVenue::Nas)),
                // Its venue from the candidate entry that named it.
                ("XOM".to_string(), Some(UsVenue::Nys)),
            ]
        );
        assert_eq!(us_unsupported, 1, "ZZZZ: no venue anywhere");
        assert_eq!(held_targets(None, &map, MarketId::Us), (Vec::new(), 0));
        // The live watch's held lots: the lots alone — KO is only a working order.
        let (lots, lots_unsupported) = held_targets_of(
            Some(&document),
            &map,
            MarketId::Us,
            &[DemandReason::OpenPosition],
        );
        let mut got: Vec<(String, Option<UsVenue>)> = lots
            .iter()
            .map(|t| (t.instrument_id.clone(), t.us_venue))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("AAPL".to_string(), Some(UsVenue::Nas)),
                ("MSFT".to_string(), Some(UsVenue::Nas)),
                ("XOM".to_string(), Some(UsVenue::Nys)),
            ]
        );
        assert_eq!(lots_unsupported, 1, "ZZZZ: no venue anywhere");
    }

    /// The spans the lane serves, at the windows' edges: the KR NXT pre-market, the US pre- and
    /// after-market in daylight saving and in winter; the regular phase, a closed day, the
    /// window's claim and an empty demand are not the lane's.
    #[test]
    fn the_lane_runs_in_the_extended_session_outside_the_regular_phase() {
        let kr = kr_calendar();
        let us = UsRuleCalendar::nyse("test").expect("us");
        let judge = |calendar: &dyn MarketCalendar, market, text: &str, targets, wanted| {
            state(decide(calendar, market, at(market, text), targets, wanted).expect("decide"))
        };
        use HeldLaneState::*;
        // KR 2026-10-14: the NXT pre-market from its first complete minute.
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 08:00", 2, false),
            OutOfSpan
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 08:01", 2, false),
            Active
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 08:49", 2, false),
            Active
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 10:00", 2, false),
            RegularSession
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 08:10", 2, true),
            WindowHeld
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 08:10", 0, false),
            NoTargets
        );
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-14 20:04", 2, false),
            OutOfSpan
        );
        // 10-17 is a Saturday inside the table: closed.
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-10-17 08:10", 2, false),
            NotATradingDay
        );
        // Outside the table: no verdict.
        assert_eq!(
            judge(&kr, MarketId::Kr, "2026-12-01 08:10", 2, false),
            CalendarUnknown
        );
        // US 2026-10-14 (EDT): 04:01 to 09:29 and 16:04 to 20:03.
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 04:01", 1, false),
            Active
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 07:09", 1, false),
            Active
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 12:00", 1, false),
            RegularSession
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 19:55", 1, false),
            Active
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 20:03", 1, false),
            Active
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 20:04", 1, false),
            OutOfSpan
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-10-14 03:59", 1, false),
            OutOfSpan
        );
        // US 2026-11-02 (EST): the after-market from 18:50 on is the lane's.
        assert_eq!(
            judge(&us, MarketId::Us, "2026-11-02 05:00", 1, false),
            Active
        );
        assert_eq!(
            judge(&us, MarketId::Us, "2026-11-02 19:00", 1, false),
            Active
        );
    }

    /// A window's claim waits for the lane to let go, the lane holds nothing while it is claimed,
    /// and dropping the claim hands the market back.
    #[tokio::test]
    async fn a_window_claim_waits_for_the_lane_and_hands_the_market_back() {
        let gates = LaneGates::default();
        let hold = gates.try_hold(MarketId::Us).expect("the lane holds US");
        assert!(gates.try_hold(MarketId::Us).is_none(), "one holder");
        assert!(gates.try_hold(MarketId::Kr).is_some(), "markets apart");
        let claiming = {
            let gates = gates.clone();
            tokio::spawn(async move { gates.claim(MarketId::Us).await })
        };
        while !gates.wanted(MarketId::Us) {
            tokio::task::yield_now().await;
        }
        assert!(!claiming.is_finished());
        drop(hold);
        let claim = claiming.await.expect("claim");
        assert!(
            gates.try_hold(MarketId::Us).is_none(),
            "the window holds it"
        );
        drop(claim);
        assert!(!gates.wanted(MarketId::Us));
        assert!(gates.try_hold(MarketId::Us).is_some(), "handed back");
    }

    /// A lane batch keeps the extended-session and NXT minutes only.
    #[test]
    fn a_lane_batch_writes_no_regular_bar_and_no_book() {
        let unit = |partition: &str| crate::pipeline::CommitUnit {
            partition: partition.to_string(),
            rows: Vec::new(),
            source_revisions: Vec::new(),
        };
        let batch = TapeBatch {
            bars: vec![unit("regular")],
            ext_bars: vec![unit("ext")],
            nxt_bars: vec![unit("nxt")],
            ..TapeBatch::default()
        };
        let kept = lane_batch(batch);
        assert!(kept.bars.is_empty());
        assert!(kept.quotes.is_empty());
        assert_eq!(kept.ext_bars[0].partition, "ext");
        assert_eq!(kept.nxt_bars[0].partition, "nxt");
    }

    /// A scripted quote API: answers in order, every call recorded.
    struct Scripted {
        now: i64,
        answers: VecDeque<Value>,
        calls: Vec<Vec<(String, String)>>,
    }

    impl QuoteApi for Scripted {
        fn get(
            &mut self,
            _path: &str,
            _tr_id: &str,
            params: &[(&str, &str)],
        ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
            self.calls.push(
                params
                    .iter()
                    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                    .collect(),
            );
            self.now += 100_000_000;
            let answer = self.answers.pop_front().ok_or_else(|| StreamError::Rest {
                reason: "no answer scripted".to_string(),
            });
            std::future::ready(answer)
        }

        fn now_ns(&self) -> Result<i64, StreamError> {
            Ok(self.now)
        }

        fn stats(&self) -> RestStats {
            RestStats {
                calls: self.calls.len() as u64,
                ..RestStats::default()
            }
        }
    }

    fn lane() -> HeldLane {
        HeldLane::new(
            HeldLaneConfig {
                markets: vec![MarketId::Kr, MarketId::Us],
                lake_root: None,
                dry_run: true,
                kr: kr_calendar(),
                us: UsRuleCalendar::nyse("test").expect("us"),
            },
            LaneGates::default(),
        )
    }

    fn us_lot() -> HeldLaneInput {
        HeldLaneInput {
            us: vec![TapeTarget {
                instrument_id: "AAPL".to_string(),
                us_venue: Some(UsVenue::Nas),
                ws_held: false,
                book_due: false,
                held_due: true,
                exit_due: false,
                pre_open_due: false,
            }],
            demand: DemandStanding::Fresh,
            ..HeldLaneInput::default()
        }
    }

    /// In the US pre-market the lane opens an activation, polls the lot and counts its call; a
    /// claimed market is let go and not polled.
    #[tokio::test]
    async fn a_pre_market_step_polls_the_lot_and_a_claim_closes_the_activation() {
        let (_tx, shutdown) = watch::channel(false);
        let mut lane = lane();
        let now = at(MarketId::Us, "2026-10-14 05:00") + 2_000_000_000;
        let mut api = Scripted {
            now,
            answers: VecDeque::from([json!({"rt_cd": "0", "output2": [
                {"xymd": "20261014", "xhms": "045800", "kymd": "20261014", "khms": "000000",
                 "open": "250.0000", "high": "250.0000", "low": "250.0000", "last": "250.0000",
                 "evol": "10", "eamt": "2500"},
                {"xymd": "20261013", "xhms": "195900", "kymd": "20261013", "khms": "000000",
                 "open": "249.0000", "high": "249.0000", "low": "249.0000", "last": "249.0000",
                 "evol": "1", "eamt": "249"},
            ]})]),
            calls: Vec::new(),
        };
        lane.step(MarketId::Us, now, &us_lot(), &mut api, &shutdown)
            .await;
        assert_eq!(api.calls.len(), 1);
        assert!(lane.holds(MarketId::Us));
        let view = &lane.view().markets["US"];
        assert_eq!(view.state, HeldLaneState::Active);
        assert_eq!(view.date.as_deref(), Some("2026-10-14"));
        assert_eq!((view.cycles, view.calls, view.targets), (1, 1, 1));
        // Dry run: nothing committed.
        assert_eq!(view.ext_rows_committed, 0);
        // The window claims US: the lane lets go and polls nothing.
        let gates = lane.gates.clone();
        let claiming = tokio::spawn(async move { gates.claim(MarketId::Us).await });
        while !lane.gates.wanted(MarketId::Us) {
            tokio::task::yield_now().await;
        }
        lane.release_claimed();
        assert!(!lane.holds(MarketId::Us));
        let claim = claiming.await.expect("claim");
        lane.step(
            MarketId::Us,
            now + MINUTE_NS,
            &us_lot(),
            &mut api,
            &shutdown,
        )
        .await;
        assert_eq!(api.calls.len(), 1, "no call while the window holds US");
        assert_eq!(lane.view().markets["US"].state, HeldLaneState::WindowHeld);
        drop(claim);
    }
}
