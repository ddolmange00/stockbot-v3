//! The supervised collector: `stock-stream <state-dir> …`, a long-lived child
//! of `stockctl` that serves every configured market's sessions in turn.
//!
//! ```text
//!  stockctl ──stdin {"request":"HEALTH"|"DRAIN"|"STOP"}──▶ stock-stream <state-dir>
//!           ◀──stdout one JSON snapshot per change / per HEALTH──
//!
//!  loop:  schedule::plan(now)          (KR 08:50–20:10 KST, US 03:50–20:10 ET clamped to the KR windows)
//!         ├─ no window: idle, no socket, until the next window or a control
//!         └─ a window:  SessionSpec(market, date) ─▶ Pipeline + LakeWriter (+ QuoteWriter)
//!                       HotSet(market, cap 40) ◀── hot_demand.v1 (runtime) + --symbols
//!                       KisWsSession ── targets follow the demand, acks decide what is held
//!                       (--rest-tape) tape::run ── every demanded instrument's M1 bars and,
//!                                    for the ones the socket does not carry, the REST book
//!                                 vi::run (KR) ── the VI state of the runner's KR lots, orders and
//!                                    ready candidates, every 10 s, on the tape's client
//!                                 (--ranks) ranks::run (KR) ── the KRX ranking lists named, each
//!                                    board, every 60 s, on the tape's client (`rank_snap`)
//!                                 sector_index::run ── KR the 46 KIS industry indexes and
//!                                    0001/1001, US the 11 SPDRs, SPY and QQQ, every 60 s (`sector_index_snap`, SB-64)
//!                                 investor_intraday::run ── KR the tape's first 60 targets, three KIS
//!                                    investor TRs each, every 5 min (`investor_intraday`, DESK-1018 §5.1)
//!                       at the window's end: close the open second, commit, close the socket
//!
//!  always (unless --no-live): live::watch ── the desk's ui_demand.v1 → live_view.v2 cache,
//!                       every session, in and out of the windows (module doc, "The desk")
//!  always (unless --no-sweep): live::sweep ── the desk map's sweep_demand.v1 → live_sweep.v1,
//!                       each market's regular session (a display tier: REST, never the runner's)
//!  always (--rest-tape): held_lane::run ── the extended-session minutes of the lots and working
//!                       orders of a market whose window is not open (module doc, "The held lane")
//! ```
//!
//! # The desk
//!
//! The desk server asks for the instrument a person opens (`ui_demand.v1`,
//! a lease it renews while the page is open). Two things follow, neither of
//! which touches a trading fact:
//!
//! * Inside a window the instrument is an `ON_DEMAND_UI` claim on the HOT
//!   set. IN-0065 decides whether it gets a slot, and its rule is kept as it
//!   is: a desk claim takes only capacity no trading claim wanted, and none at
//!   all in a cycle where a trading claim was refused. An open position or a
//!   working order is therefore never pushed off the socket by a person
//!   looking at a chart — nor is an entry-near candidate, whose live book
//!   sizes its entry (`quote_max_age_ns`). A desk claim is never polled by the
//!   REST tape (the runner's `bars_rest`); prints of a slot it holds reach the
//!   live view from the pipeline's last print.
//! * Always, the live watch (`crate::live::watch`) fetches it over REST with
//!   its own pacer and keeps the minutes of every session, the forming minute
//!   and the quote in `live_view.v2.sqlite`, the desk's cache.
//!
//! # Tiers
//!
//! With `--rest-tape` every supported demand is fed: the socket's 40 wire
//! units carry the `S1` prints and the live book of the instruments the
//! allocator ranks first (tier WS), and the REST tape (`crate::tape`) carries
//! every demanded instrument's minute bars plus a REST book at each `M15`
//! boundary for the rest (tier REST). The snapshot's `tiers` says how many are
//! in each and how many have neither (`unfed`: no slot and no live tape yet —
//! a first contact still paging back to the open, a failing poll, an
//! unsupported id). Without the flag the socket is the only feed, as before.
//!
//! # Why a session per window
//!
//! A `Pipeline` is bound to one market and one session date (its session clock
//! and its partitions are that date's), and the KIS subscription cap belongs
//! to the connection. KR and US windows never overlap, so each window gets a
//! fresh pipeline, a fresh HOT set with the whole cap, and a fresh connection;
//! nothing of one market's day leaks into the next.
//!
//! # Two keys (SB-42)
//!
//! With `KIS_QUOTE_2_*` configured (`StreamCredentials::all_from_env_file`) a
//! window opens a connection per key, the HOT set's cap is the provider's cap
//! times the keys, and `hot::split_targets` places the granted feeds on the
//! connections — an instrument's feeds together, on the connection it was on —
//! with none over a connection's cap. A connection that drops is retried on its
//! own while the other serves its share. The REST tape stays on the first key;
//! the VI poll and the desk's live watch run on the
//! second key's client and pacer (KIS meters REST calls per app key). Health
//! adds `sessions` (each key's namespace, fingerprint and wire counts) only
//! with two keys. A restart inside a window
//! continues the day's partitions: the lake writer seeds itself from the
//! committed generation.
//!
//! # The held lane
//!
//! The windows cut the extended sessions (KR's NXT pre-market before 08:50, the US pre- and
//! after-market outside the clamped US window), where a lot's extended-session stop still
//! needs live minutes. With `--rest-tape` the held lane (`crate::held_lane`) polls them for the
//! lots and working orders of the demand, beside the windows: REST only, on the first key —
//! on the open window's tape client, whose pacer then bounds both. A window claims its market
//! from the lane (`LaneGates`) before it opens its tape's writers and hands it back after its
//! last commit, so the window and the lane never write a market's partitions at once. Its
//! state per market is the snapshot's `held_lane`.
//!
//! # The control channel
//!
//! The same stdin/stdout contract the three platform services speak
//! (`stock_host::local`), so the supervisor's reader consumes it unchanged:
//! `HEALTH` prints the snapshot, `DRAIN` and `STOP` both end the run the one
//! way the collector can end — close the socket, close the open second, commit
//! what is held, exit 0. End of input means the supervisor is gone, and the
//! collector ends the same way rather than keep a socket and a lake writer
//! nobody supervises.
//!
//! # What health says
//!
//! [`CollectorState`] is the collector's own verdict, and only `IDLE` and
//! `STREAMING` are serving. Every other state is a reason intraday facts are
//! not arriving, named: the calendar does not know today, the runtime is not
//! publishing its demand, the socket is not held, the feed went silent, an
//! open position did not fit under the cap. The snapshot also lists, per
//! demanded instrument, whether it is subscribed and if not why — what does
//! not fit is recorded, never dropped in silence.
//!
//! # Commits off the loop
//!
//! The loop forwards frames and hands every due unit to a commit lane
//! (`crate::commit_lane`): one writer thread per dataset group (`bars_s1` with the
//! socket's coverage, `quotes` with flow and large prints and the tape's books,
//! `bars_rest` with its extended, NXT and coverage datasets, and one each for VI,
//! rankings, industry indexes and intraday investors), each fed by a bounded
//! channel and coalescing what queued for one partition into one full rewrite.
//! A writer failure ends the window with its error, as an on-loop commit did; at
//! the window's end every lane commits what it was handed and is joined before
//! the held lane gets the market back. The snapshot is published on the poll
//! tick and on `HEALTH`, not per frame, and its change detection reads no clock;
//! `feeds` and `writers` show each socket's hand-over and each lane's queue.
//!
//! # Lake gc
//!
//! Every commit is a snapshot generation of its partition's day, so the
//! superseded ones are collected (`crate::lake_gc`, which owns the rules, the
//! grace values and the lock budget) for the session being served:
//!
//! * in the window, a pass over that market and date every
//!   `lake_gc::GC_PASS_INTERVAL` (2 min);
//! * after the window, a close pass, and once every grace has run out
//!   (`lake_gc::POST_SESSION_GC_DELAY_NS` after the close) the last one —
//!   both queued and started from the idle loop. The last one also purges
//!   the market's earlier dates' tombstones (`lake_gc` module doc,
//!   "Tombstones") — tombstones only, no generation of another date.
//!
//! A pass is a blocking-thread task the event loop never awaits, one at a
//! time, so a slow pass delays the next pass, never a commit or a `HEALTH`
//! answer. A stop cancels it at its next chunk and waits at most
//! [`GC_STOP_WAIT`]. The trial-pinned datasets are collected only with
//! `--runtime-db`. Other dates' generations are not this process's: a session whose last
//! pass a restart lost, and the history from before gc existed, are the
//! operator's `stock-stream --lake-gc … --apply`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, KIS_WS_SUBSCRIPTION_CAP_DEFAULT};
use stock_feed::sequence::SeqState;
use tokio::sync::{mpsc, watch};

use crate::commit_lane::{
    LANE_CAPACITY, Lane, QuoteJob, SLOT_BARS, SLOT_EXT, SLOT_TAPE_BOOKS, SocketJob, SocketWriter,
    TAPE_COMMIT_WINDOW, TapeWriter, WriterView, investor_lane_writer, rank_lane_writer,
    sector_index_lane_writer, vi_lane_writer,
};
use crate::config::{EnvFile, SessionSpec, StreamCredentials};
use crate::coverage::{COVERAGE_COMMIT_EVERY_NS, CoverageTracker, CoverageWriter};
use crate::error::StreamError;
use crate::held_lane::{
    HeldLaneConfig, HeldLaneInput, HeldLaneView, LaneGates, held_targets, held_targets_of,
};
use crate::hot::{BookFeed, HotConfig, HotSet, HotUpdate, UsVenue, is_krx_short_code};
use crate::hot_demand::{HOT_DEMAND_STALE_NS, HotDemandDocument};
use crate::investor_intraday::{
    InvestorCommitUnit, InvestorInterestView, InvestorIntradayPoll, InvestorIntradayView,
    InvestorIntradayWriter, MAX_TARGETS as INVESTOR_MAX_TARGETS, targets_with_interest,
};
use crate::lake_gc::{self, PinAuthority};
use crate::live::demand::{UiDemandKind, UiWatch, read_watches};
use crate::live::interest::DeskInterestCopy;
use crate::live::sweep::{QuietWindow, SweepConfig, SweepView};
use crate::live::watch::{LiveCalendars, LiveConfig, LiveInput, LiveView};
use crate::pipeline::{CommitUnit, LakeWriter, Pipeline, PipelineConfig};
use crate::quotes::{QuoteCommitUnit, QuoteWriter};
use crate::ranks::{RankCommitUnit, RankList, RankPoll, RankView, RankWriter};
use crate::rest::{KisRest, RestConfig, SharedRest};
use crate::rest_coverage::RestCoverageWriter;
use crate::schedule::{self, ClampReason, Plan, Window};
use crate::sector_index::{
    SectorIndexCommitUnit, SectorIndexPoll, SectorIndexView, SectorIndexWriter,
};
use crate::session::{
    ApprovalSource, KisApproval, KisWsSession, SessionConfig, SessionEvent, SessionMetrics,
    SubscribeAction, Subscription,
};
use crate::tape::{TAPE_DATASET, TAPE_EXT_DATASET, Tape, TapeEvent, TapeTarget, TapeView};
use crate::vi::{ViCommitUnit, ViPoll, ViTargets, ViView, ViWriter, vi_targets};
use crate::wall_clock_ns;

/// Contract string the collector publishes as its `service`.
pub const SERVICE_CODE: &str = "STOCK_STREAM";
/// Bounded capacity of the session event channel. Full means the session waits.
pub const EVENT_CHANNEL_CAPACITY: usize = 2048;
/// Eviction cooldown handed to the HOT allocator.
pub const HOT_COOLDOWN_NS: i64 = 30 * 1_000_000_000;
/// Timeout on the approval exchange.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the runtime's demand is read again inside a window.
pub const DEMAND_POLL: Duration = Duration::from_secs(2);
/// How often an idle collector re-plans even with no window in sight.
pub const IDLE_RECHECK: Duration = Duration::from_secs(60);
/// Wait before a session that failed (refused approval, …) is opened again
/// inside its window.
pub const SESSION_RETRY: Duration = Duration::from_secs(60);
/// Margin a held candidate is credited off its `HotDemandEntry::urgency` before a nearer one
/// takes its socket slot: 0.05 ATR of the proximity field (lead 46 2026-10-13, HOT proximity
/// A-1 3 — the old margin was 50 bp of the distance). `[U]`, `hot_demand::URGENCY_HYSTERESIS`.
pub const HOT_URGENCY_HYSTERESIS: u64 = crate::hot_demand::URGENCY_HYSTERESIS;
/// How long an instrument whose feed KIS refused is held out of the HOT set.
pub const REFUSAL_HOLD_NS: i64 = 5 * 60 * 1_000_000_000;
/// How often counters are logged.
pub const REPORT_INTERVAL: Duration = Duration::from_secs(10);
/// Between windows, how often the snapshot is re-checked for the live view.
pub const LIVE_PUBLISH_IDLE: Duration = Duration::from_secs(5);
/// On a stop, how long a running lake gc pass is waited for. It ends at its
/// next chunk (`lake_gc::MAX_COLLECT_PER_LOCK` renames and removals, about a
/// second); the supervisor's own stop timeout is 120 s.
pub const GC_STOP_WAIT: Duration = Duration::from_secs(30);

// ── control ─────────────────────────────────────────────────────────────────

/// A supervisor request, read from stdin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// Print the snapshot now.
    Health,
    /// `DRAIN` or `STOP`: end the run.
    Stop,
    /// End of input: the supervisor is gone. Ends the run like `STOP`.
    Closed,
}

/// Reads one control line in the platform's request vocabulary
/// (`{"request":"HEALTH"}`). `None` for a line that is not a request this
/// process answers — `RECONCILE` included: the collector reconciles nothing.
pub fn parse_control(line: &str) -> Option<Control> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    match value.get("request")?.as_str()? {
        "HEALTH" => Some(Control::Health),
        "DRAIN" | "STOP" => Some(Control::Stop),
        _ => None,
    }
}

/// Reads stdin on its own thread, a line at a time and bounded, as the
/// platform services do: a blocked read never holds up the session loop.
fn control_channel() -> mpsc::Receiver<Control> {
    let (send, receive) = mpsc::channel(16);
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            match stdin.by_ref().take(65_537).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => {
                    let _ = send.blocking_send(Control::Closed);
                    break;
                }
                Ok(_) if line.len() > 65_536 => {
                    eprintln!("control request exceeds 65536 bytes");
                    let _ = send.blocking_send(Control::Closed);
                    break;
                }
                Ok(_) => match parse_control(&String::from_utf8_lossy(&line)) {
                    Some(control) => {
                        if send.blocking_send(control).is_err() {
                            break;
                        }
                    }
                    None => eprintln!("control request not answered by the collector"),
                },
            }
        }
    });
    receive
}

// ── identity on the wire ──────────────────────────────────────────────────────

/// An instrument id, read as a KIS wire identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireInstrument {
    /// Market it trades on.
    pub market: MarketId,
    /// The ticker KIS subscribes by (a six-character KRX short code for KR).
    pub ticker: String,
    /// The US listing venue, when the id named one.
    pub us_venue: Option<UsVenue>,
}

/// Reads an instrument id as a wire identity.
///
/// Accepted spellings, each of which names its venue or is unambiguous:
/// `KRX:005930` and `005930` (KR), `NAS:AAPL` / `NYS:KO` / `AMS:…` (US, the
/// venue spellings [`UsVenue::parse`] takes), and a bare US ticker when the
/// market is known to be US — its venue must then come from the configured
/// venue map, or the HOT set refuses it. Anything else is refused, never
/// guessed: the wrong key subscribes to another security.
///
/// # Errors
///
/// [`StreamError::UnsupportedTarget`] for an id that names no wire identity,
/// or names one of another market than `market`.
pub fn wire_instrument(id: &str, market: Option<MarketId>) -> Result<WireInstrument, StreamError> {
    let id = id.trim();
    let refused = |reason: String| StreamError::UnsupportedTarget { reason };
    let wire = match id.split_once(':') {
        Some((venue, ticker)) if venue.eq_ignore_ascii_case("KRX") => WireInstrument {
            market: MarketId::Kr,
            ticker: ticker.trim().to_ascii_uppercase(),
            us_venue: None,
        },
        Some((venue, ticker)) => WireInstrument {
            market: MarketId::Us,
            ticker: ticker.trim().to_ascii_uppercase(),
            us_venue: Some(UsVenue::parse(venue).map_err(|_| {
                refused(format!(
                    "{id:?} names venue {venue:?}, which is not KRX or a US venue"
                ))
            })?),
        },
        None => {
            let krx_code = is_krx_short_code(&id.to_ascii_uppercase());
            let market = match market {
                Some(market) => market,
                None if krx_code => MarketId::Kr,
                None => {
                    return Err(refused(format!(
                        "{id:?} names no venue; spell it KRX:<code> or <NAS|NYS|AMS>:<ticker>"
                    )));
                }
            };
            WireInstrument {
                market,
                ticker: id.to_ascii_uppercase(),
                us_venue: None,
            }
        }
    };
    if let Some(expected) = market
        && expected != wire.market
    {
        return Err(refused(format!(
            "{id:?} is a {} instrument, demanded for {}",
            wire.market.code(),
            expected.code()
        )));
    }
    if wire.ticker.is_empty() {
        return Err(refused(format!("{id:?} names no ticker")));
    }
    Ok(wire)
}

/// Reads a US venue map file: a JSON object `{"AAPL": "NAS", "KO": "NYS"}`.
///
/// # Errors
///
/// [`StreamError::Config`] for an unreadable or malformed file, or a venue
/// [`UsVenue::parse`] refuses.
pub fn load_us_venues(path: &Path) -> Result<BTreeMap<String, UsVenue>, StreamError> {
    let refused = |reason: String| StreamError::Config {
        field: "--us-venues",
        reason,
    };
    let bytes =
        std::fs::read(path).map_err(|error| refused(format!("{}: {error}", path.display())))?;
    let raw: BTreeMap<String, String> = serde_json::from_slice(&bytes)
        .map_err(|error| refused(format!("not a ticker → venue object: {error}")))?;
    raw.into_iter()
        .map(|(ticker, venue)| Ok((ticker.trim().to_ascii_uppercase(), UsVenue::parse(&venue)?)))
        .collect()
}

// ── health ────────────────────────────────────────────────────────────────────

/// The collector's own verdict on its feed. Only [`CollectorState::Idle`] and
/// [`CollectorState::Streaming`] are serving.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CollectorState {
    /// No session window is open, or one is and nothing is demanded HOT: no
    /// socket is held, by design.
    Idle,
    /// A window is open and demands are waiting for their acknowledgements.
    Connecting,
    /// A window is open, feeds are held and data arrives.
    Streaming,
    /// Feeds are held and nothing has arrived for the tracker's tolerance.
    FeedStale,
    /// No window can be planned: a market's calendar has no verdict for the
    /// date in question.
    CalendarUnknown,
    /// A window is open and the runtime has published no demand.
    DemandMissing,
    /// The demand is older than its tolerance; the last one is followed.
    DemandStale,
    /// The demand file cannot be read; the last good one is followed.
    DemandInvalid,
    /// An open position or working order has no feed: capital unwatched.
    CapacityBreach,
    /// The websocket session ended with a failure and is retried.
    SessionFailed,
}

/// Everything [`collector_state`] judges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateInputs {
    /// A session window is open.
    pub in_window: bool,
    /// A market's calendar has no verdict where a window was looked for.
    pub calendar_unknown: bool,
    /// The demand's standing.
    pub demand: DemandStanding,
    /// Wire subscriptions the HOT set wants held.
    pub wanted: usize,
    /// Wire subscriptions the connection holds by acknowledgement.
    pub held: u64,
    /// The pipeline's sequence tracker reports the feed stale.
    pub feed_stale: bool,
    /// A protective instrument was left without a feed.
    pub capacity_breach: bool,
    /// The session task ended in failure and waits for its retry.
    pub session_failed: bool,
}

/// Where the runtime's demand stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DemandStanding {
    /// No `hot_demand.v1.json` exists.
    #[default]
    Missing,
    /// The last read failed; the last good document is followed.
    Invalid,
    /// Older than [`HOT_DEMAND_STALE_NS`].
    Stale,
    /// Current.
    Fresh,
}

/// The collector's state from what it observes. Pure.
pub fn collector_state(inputs: StateInputs) -> CollectorState {
    if !inputs.in_window {
        return if inputs.calendar_unknown {
            CollectorState::CalendarUnknown
        } else {
            CollectorState::Idle
        };
    }
    if inputs.session_failed {
        return CollectorState::SessionFailed;
    }
    if inputs.capacity_breach {
        return CollectorState::CapacityBreach;
    }
    match inputs.demand {
        DemandStanding::Missing => return CollectorState::DemandMissing,
        DemandStanding::Invalid => return CollectorState::DemandInvalid,
        DemandStanding::Stale => return CollectorState::DemandStale,
        DemandStanding::Fresh => {}
    }
    if inputs.wanted == 0 {
        return CollectorState::Idle;
    }
    if inputs.held == 0 {
        return CollectorState::Connecting;
    }
    if inputs.feed_stale {
        return CollectorState::FeedStale;
    }
    CollectorState::Streaming
}

/// Whether the feed is silent where silence is an outage ([`StateInputs::feed_stale`]):
/// the pipeline's tracker is [`SeqState::Stale`] — no market-data record admitted for its
/// tolerance — and `now_ns` is inside the served window's continuous trading
/// ([`Window::in_continuous_trading`]). Pure.
///
/// The window also spans the lead, the pre-market, the after-market and the lag (the REST
/// tape's minutes, `crate::schedule`), where prints are thin, and the KR closing call
/// (15:20–15:30), which prints nothing until its one closing print: a quiet feed there is the
/// market, not an outage.
fn feed_silent(session: Option<&Window>, now_ns: i64, sequence: &SeqState) -> bool {
    session.is_some_and(|window| window.in_continuous_trading(now_ns))
        && matches!(sequence, SeqState::Stale { .. })
}

/// A session window, as published.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WindowView {
    /// Market.
    pub market: MarketId,
    /// Exchange-local date.
    pub date: String,
    /// Early close that day.
    pub early_close: bool,
    /// Socket opens, Unix ns.
    pub start_ns: i64,
    /// Socket closes, Unix ns.
    pub end_ns: i64,
    /// Where the market's schedule opens the window, before a clamp
    /// (`crate::schedule`, "One window at a time, KR first").
    pub planned_start_ns: i64,
    /// Where the market's schedule closes the window, before a clamp.
    pub planned_end_ns: i64,
    /// Why the start moved (`KR_WINDOW_END` · `KR_DAY_UNKNOWN`), when it did:
    /// the live tape does not cover `planned_start_ns..start_ns`.
    pub start_clamp: Option<&'static str>,
    /// Why the end moved (`NEXT_KR_WINDOW` · `KR_DAY_UNKNOWN`), when it did:
    /// the live tape does not cover `end_ns..planned_end_ns`.
    pub end_clamp: Option<&'static str>,
}

impl From<&Window> for WindowView {
    fn from(window: &Window) -> WindowView {
        WindowView {
            market: window.market,
            date: window.date_iso(),
            early_close: window.early_close,
            start_ns: window.start_ns,
            end_ns: window.end_ns,
            planned_start_ns: window.planned_start_ns,
            planned_end_ns: window.planned_end_ns,
            start_clamp: window.start_clamp.map(ClampReason::code),
            end_clamp: window.end_clamp.map(ClampReason::code),
        }
    }
}

/// A market and date without a calendar verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnknownView {
    /// Market.
    pub market: MarketId,
    /// Exchange-local date.
    pub date: String,
}

/// The runtime's demand, as read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DemandView {
    /// Standing.
    pub standing: DemandStanding,
    /// `produced_at_ns` of the document followed.
    pub produced_at_ns: Option<i64>,
    /// Who wrote it.
    pub producer: Option<String>,
    /// Entries per market code.
    pub entries: BTreeMap<String, usize>,
    /// Entries for a market this collector does not serve.
    pub unserved: usize,
    /// Instruments the producer could not place in a market.
    pub unplaced: usize,
    /// Why the last read failed.
    pub error: Option<String>,
}

/// One demanded instrument's standing in the active session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DemandLine {
    /// The id the demand named.
    pub instrument_id: String,
    /// The ticker it subscribes by, when it has one.
    pub wire: Option<String>,
    /// The allocator reason.
    pub reason: DemandReason,
    /// `SUBSCRIBED`, `REJECTED`, `REST_ONLY` (beyond one ATR of its line: the REST tape's by
    /// design), `UNSUPPORTED` or `NOT_ALLOCATED`.
    pub status: &'static str,
    /// Why, when it is not subscribed.
    pub detail: Option<String>,
}

/// The HOT set of the active session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HotView {
    /// Wire subscriptions the targets hold.
    pub wire_units: usize,
    /// The cap.
    pub limit: usize,
    /// Per demanded instrument.
    pub demands: Vec<DemandLine>,
    /// Protective instruments without a feed.
    pub capacity_breach: Vec<String>,
}

/// What the connection holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WireView {
    /// Held by acknowledgement.
    pub held: u64,
    /// Sent, not yet acknowledged.
    pub pending: u64,
    /// Refused by KIS, over the session.
    pub refused: u64,
    /// Reconnects scheduled, over the session.
    pub reconnects: u64,
}

/// One key's websocket session (SB-42).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionKeyView {
    /// `KIS_QUOTE_*`, `KIS_*` or `KIS_QUOTE_2_*`.
    pub namespace: &'static str,
    /// The key's fingerprint, as the token cache file names it (`rest::fingerprint`; no secret).
    pub key_fingerprint: String,
    /// What this session holds.
    pub wire: WireView,
}

/// One websocket session's hand-over to the loop (`crate::commit_lane`): how much it forwarded,
/// how often it had to wait for the loop, how much waits now, and the newest exchange time the
/// loop has processed from it. Instants, not ages: a reader ages them against its own clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SocketFeedView {
    /// The session's index (the key it runs on).
    pub session: usize,
    /// Market-data frames the session handed over, this connection.
    pub frames_forwarded: u64,
    /// Hand-overs that found the loop's channel full and waited, this connection.
    pub backpressure_waits: u64,
    /// Events waiting in the channel for the loop now.
    pub queued_events: usize,
    /// The newest market event time the loop processed from this session, Unix ns.
    pub newest_event_ns: Option<i64>,
    /// When the loop processed this session's last frame, Unix ns.
    pub last_frame_ns: Option<i64>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// How the demanded instruments are fed (module doc, "Tiers").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TierView {
    /// Carried by the socket (prints and book).
    pub ws: usize,
    /// Not on the socket, fed by a live REST tape (bars, boundary books).
    pub rest: usize,
    /// Neither: no slot, no live tape, or no wire identity at all.
    pub unfed: usize,
}

/// One snapshot, printed on change and on every `HEALTH`.
///
/// No timestamp of its own, like the read model's: when it was seen is the
/// supervisor's fact (`ChildMeta::last_snapshot_ns`), and a document that
/// changed every tick would make "on change" mean always.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CollectorSnapshot {
    /// Always [`SERVICE_CODE`].
    pub service: &'static str,
    /// `STARTING` while it serves (no readiness is declared for it),
    /// `DRAINING` while it closes its last window, then `STOPPED`.
    pub lifecycle_state: &'static str,
    /// No readiness conditions are declared for the collector.
    pub readiness_declared: bool,
    /// No execution transport exists here.
    pub execution_connected: bool,
    /// The credential has no account field: nothing here can order.
    pub broker_write_capable: bool,
    /// The collector's verdict.
    pub collector_state: CollectorState,
    /// Markets served.
    pub markets: Vec<MarketId>,
    /// The window being served.
    pub session: Option<WindowView>,
    /// The next window.
    pub next_session: Option<WindowView>,
    /// A second live window, not served (a configuration error).
    pub overlapping_session: Option<WindowView>,
    /// Dates without a calendar verdict.
    pub calendar_unknown: Vec<UnknownView>,
    /// The runtime's demand.
    pub demand: DemandView,
    /// The active session's HOT set.
    pub hot: Option<HotView>,
    /// The connection: every session's total.
    pub wire: WireView,
    /// Per key's session, with two keys (SB-42); absent with one, so a one-key snapshot is the
    /// document it always was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<SessionKeyView>,
    /// HOT targets the allocator granted that no session had room for (`hot::split_targets`).
    #[serde(skip_serializing_if = "is_zero")]
    pub unplaced_targets: usize,
    /// The REST tapes: `--tape-keys` asked, and how many run — one when the env file holds one
    /// quote key, whatever was asked. Absent without `--rest-tape`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tape_keys: Option<TapeKeysView>,
    /// Bar rows committed, this process.
    pub rows_committed: u64,
    /// Quote rows committed, this process.
    pub quote_rows_committed: u64,
    /// How the active session's demand is fed; `None` outside a window.
    pub tiers: Option<TierView>,
    /// Where each demanded instrument of the active window landed — socket
    /// rank, REST order, why it is not on the socket (`crate::placement`);
    /// empty outside a window.
    pub hot_placement: Vec<crate::placement::Placement>,
    /// The REST tape of the active session; `None` without `--rest-tape`.
    pub tape: Option<TapeView>,
    /// REST minute bars committed, this process.
    pub tape_rows_committed: u64,
    /// REST extended-session minute bars committed (`bars_rest_ext`), this
    /// process.
    pub tape_ext_rows_committed: u64,
    /// REST books committed, this process.
    pub tape_quote_rows_committed: u64,
    /// The KR session's VI poll (`crate::vi`); `None` outside a KR window or
    /// without `--rest-tape`.
    pub vi: Option<ViView>,
    /// VI rows committed, this process.
    pub vi_rows_committed: u64,
    /// The KR session's ranking poll (`crate::ranks`); `None` outside a KR
    /// window, without `--rest-tape` or `--ranks`, or before its first sweep.
    pub ranks: Option<RankView>,
    /// Ranking rows committed, this process.
    pub rank_rows_committed: u64,
    /// The KR session's industry index poll (`crate::sector_index`, SB-64): it
    /// runs beside the ranking poll; `None` outside a KR window, without the
    /// ranking poll, or before its first sweep.
    pub sector_indexes: Option<SectorIndexView>,
    /// Industry index rows committed, this process.
    pub sector_index_rows_committed: u64,
    /// The KR session's intraday investor poll (`crate::investor_intraday`, DESK-1018 §5.1): it
    /// runs beside the index poll over the tape's targets; `None` outside a KR window, without
    /// `--rest-tape`, or before its first sweep.
    pub investor_intraday: Option<InvestorIntradayView>,
    /// Intraday investor rows committed, this process.
    pub investor_rows_committed: u64,
    /// The owner's interest list (C10) as the investor poll takes it — the desk's copy in the state
    /// directory (`crate::live::interest`): read or not, how many joined, what the cap left out;
    /// `None` before the first read.
    pub investor_interest: Option<InvestorInterestView>,
    /// The desk's live view; `None` with `--no-live`.
    pub live: Option<LiveView>,
    /// The desk map's sweep (`crate::live::sweep`); `None` with `--no-sweep`.
    pub sweep: Option<SweepView>,
    /// The held lane (`crate::held_lane`): the extended-session minutes of the lots and working
    /// orders of a market whose window is not open; `None` without `--rest-tape`.
    pub held_lane: Option<HeldLaneView>,
    /// Per websocket session of the active window (`SocketFeedView`); empty outside a window.
    pub feeds: Vec<SocketFeedView>,
    /// The active window's commit lanes (`crate::commit_lane`): queue depth, last and longest
    /// commit, waits on a full queue; empty outside a window.
    pub writers: Vec<WriterView>,
    /// Last failure, safe to show.
    pub fault: Option<String>,
}

// ── the collector ─────────────────────────────────────────────────────────────

/// `stock-stream <state-dir> …` options.
#[derive(Clone, Debug)]
pub struct CollectorOptions {
    /// The state directory the supervisor started it in; the runtime's demand
    /// is read from it.
    pub state_dir: PathBuf,
    /// Explicit env file.
    pub env_file: PathBuf,
    /// Markets served, each in its own windows.
    pub markets: Vec<MarketId>,
    /// Canonical lake root.
    pub lake_root: Option<PathBuf>,
    /// The runtime's boot document, for its calendar section.
    pub calendar: PathBuf,
    /// Also hold and persist the book of every market served (KRX ten levels, US level 1).
    pub quotes: bool,
    /// Operator demands (`ON_DEMAND_UI`), `KRX:005930` / `NAS:AAPL`.
    pub symbols: Vec<String>,
    /// Ticker → venue map for bare US tickers.
    pub us_venues: BTreeMap<String, UsVenue>,
    /// Connect, subscribe and aggregate; commit nothing.
    pub dry_run: bool,
    /// Also run the REST tape (module doc, "Tiers"); `None` = the socket only.
    pub rest_tape: Option<RestConfig>,
    /// The desk's live view (module doc, "The desk") and its REST client;
    /// `None` = off (`--no-live`).
    pub live: Option<RestConfig>,
    /// The desk map's sweep (`crate::live::sweep`) and its REST client;
    /// `None` = off (`--no-sweep`).
    pub sweep: Option<SweepOptions>,
    /// The runtime's `runtime.sqlite`, the lake pin authority
    /// (`crate::lake_gc`). `None` = the trial-pinned datasets (`bars` S1,
    /// `bars_rest`) are not collected; the others are.
    pub runtime_db: Option<PathBuf>,
    /// The ranking lists polled on the REST tape's client, each in its
    /// market's window (`crate::ranks`, `--ranks VOLUME,FLUCT,US_UP,US_AMOUNT`);
    /// empty = off, the default.
    /// Needs `--rest-tape`.
    pub ranks: Vec<RankList>,
    /// The app keys the REST tape runs on (`--tape-keys`, 1 = the first key only, the default;
    /// 2 = one tape per key, the targets split by `tape::tape_key_of`, each key's head its own —
    /// lead 46 2026-10-13). Takes effect with two keys in the env file; with one it is 1.
    pub tape_keys: usize,
}

/// The sweep's client and quiet windows.
#[derive(Clone, Debug)]
pub struct SweepOptions {
    /// Its REST client (own pacer, shared token cache).
    pub rest: RestConfig,
    /// Host-clock (KST) windows in which the stock tier thins out.
    pub quiet: Vec<QuietWindow>,
}

/// How a window ended.
enum Served {
    Stop,
    WindowEnded,
}

/// A running websocket session.
struct Link {
    events: mpsc::Receiver<SessionEvent>,
    shutdown: watch::Sender<bool>,
    targets: watch::Sender<Vec<Subscription>>,
    handle: tokio::task::JoinHandle<Result<(), StreamError>>,
    metrics: std::sync::Arc<SessionMetrics>,
}

impl Link {
    async fn close(self) -> Result<(), StreamError> {
        let _ = self.shutdown.send(true);
        drop(self.events);
        match self.handle.await {
            Ok(Ok(()) | Err(StreamError::EventChannelClosed)) => Ok(()),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(StreamError::Config {
                field: "session task",
                reason: "did not finish cleanly".to_string(),
            }),
        }
    }
}

struct Collector {
    options: CollectorOptions,
    /// One or two account-less quote keys (`StreamCredentials::all_from_env_file`, SB-42): a
    /// websocket per key in each window, the HOT targets split over them (`hot::split_targets`);
    /// the REST tape on the first key, the VI poll and the desk's live watch on the last one.
    credentials: Vec<StreamCredentials>,
    /// Per session: its key's namespace and fingerprint (the token cache file's), shown in health.
    session_keys: Vec<(&'static str, String)>,
    /// Per session: what it holds, and the targets no session had room for, from the last split.
    session_wires: Vec<WireView>,
    unplaced: usize,
    kr: TradingDaySet,
    us: UsRuleCalendar,
    started_at_ns: i64,
    lifecycle: &'static str,
    plan: Plan,
    demand: Option<HotDemandDocument>,
    demand_view: DemandView,
    session: Option<Window>,
    hot_view: Option<HotView>,
    wire: WireView,
    feed_stale: bool,
    capacity_breach: bool,
    session_failed: bool,
    rows_committed: u64,
    quote_rows_committed: u64,
    tape_rows_committed: u64,
    tape_ext_rows_committed: u64,
    tape_quote_rows_committed: u64,
    /// The tape's targets, in poll order, from the last allocation.
    tape_targets: Vec<TapeTarget>,
    tape_view: Option<TapeView>,
    /// Each key's tape view, by key; `tape_view` is their merge.
    tape_views: BTreeMap<usize, TapeView>,
    /// The VI poll's targets, in poll order, from the last allocation.
    vi_targets: ViTargets,
    vi_view: Option<ViView>,
    /// The active window's placements (`crate::placement`).
    placements: Vec<crate::placement::Placement>,
    rank_view: Option<RankView>,
    rank_rows_committed: u64,
    sector_index_view: Option<SectorIndexView>,
    sector_index_rows_committed: u64,
    /// The intraday investor poll's targets: the tape's KR runner claims, the owner's KR interest
    /// list, then the tape's observed-only targets, within the cap (`targets_with_interest`).
    investor_targets: Vec<String>,
    investor_view: Option<InvestorIntradayView>,
    investor_rows_committed: u64,
    /// The KR interest list of the desk's last readable copy, in the owner's order.
    interest_kr: Vec<String>,
    investor_interest: Option<InvestorInterestView>,
    vi_rows_committed: u64,
    fault: Option<String>,
    printed: Option<String>,
    /// The live watch task.
    live: Option<LiveLink>,
    /// The held US lots last handed to the live watch, and the held ids without a venue.
    live_followed: Option<(Vec<(String, UsVenue)>, usize)>,
    sweep: Option<SweepLink>,
    /// The held lane task (`crate::held_lane`).
    held_lane: Option<HeldLaneLink>,
    /// The desk's demand, as last read.
    ui: Vec<UiWatch>,
    /// UI tickers the socket holds, per market, as last told to the watch.
    ui_ws: BTreeMap<&'static str, Vec<String>>,
    /// The newest print forwarded per UI ticker.
    ui_forwarded: BTreeMap<String, i64>,
    /// The book instant (`ingested_at`) last forwarded per UI ticker.
    ui_book_forwarded: BTreeMap<String, i64>,
    /// When prints were last forwarded.
    ui_forwarded_at: Option<tokio::time::Instant>,
    /// Lake gc passes still due for sessions this process served (module
    /// doc, "Lake gc"), started in due order when no pass is running.
    gc_pending: Vec<PendingGc>,
    /// The lake gc pass running on a blocking thread, if any.
    gc_task: Option<tokio::task::JoinHandle<()>>,
    /// Set on a stop: a running pass ends at its next chunk.
    gc_cancel: Arc<AtomicBool>,
    /// Per session of the active window: the newest market event time processed from it and
    /// when its last frame was processed (`SocketFeedView`).
    socket_marks: Vec<(Option<i64>, Option<i64>)>,
    /// Per session of the active window, from the last `note_wire`.
    feeds: Vec<SocketFeedView>,
    /// The active window's commit lanes, from the last poll tick.
    writers: Vec<WriterView>,
}

/// The window's commit lanes (`crate::commit_lane`); a `None` lane = no lake, or a dry run.
/// Declared after the held lane's claim in `serve`, so an early return joins (and flushes) every
/// lane before the claim goes back.
#[derive(Default)]
struct WindowLanes {
    socket: Option<Lane<SocketJob>>,
    quotes: Option<Lane<QuoteJob>>,
    tape: Option<Lane<crate::tape::TapeBatch>>,
    vi: Option<Lane<Vec<ViCommitUnit>>>,
    ranks: Option<Lane<Vec<RankCommitUnit>>>,
    sector_indexes: Option<Lane<Vec<SectorIndexCommitUnit>>>,
    investors: Option<Lane<Vec<InvestorCommitUnit>>>,
}

fn lane_view<J: Send + 'static>(lane: Option<&Lane<J>>, views: &mut Vec<WriterView>) {
    if let Some(lane) = lane {
        views.push(lane.view());
    }
}

fn lane_rows<J: Send + 'static>(lane: Option<&Lane<J>>, slot: usize) -> u64 {
    lane.map_or(0, |lane| lane.stats().rows(slot))
}

fn lane_fault<J: Send + 'static>(lane: Option<&Lane<J>>) -> Option<StreamError> {
    lane.and_then(Lane::take_fault)
}

fn close_lane<J: Send + 'static>(lane: Option<&mut Lane<J>>, first: &mut Option<StreamError>) {
    if let Some(lane) = lane
        && let Err(error) = lane.close()
    {
        tracing::error!(
            lane = lane.name(),
            code = error.code(),
            "commit lane: {error}"
        );
        if first.is_none() {
            *first = Some(error);
        }
    }
}

impl WindowLanes {
    fn views(&self) -> Vec<WriterView> {
        let mut views = Vec::new();
        lane_view(self.socket.as_ref(), &mut views);
        lane_view(self.quotes.as_ref(), &mut views);
        lane_view(self.tape.as_ref(), &mut views);
        lane_view(self.vi.as_ref(), &mut views);
        lane_view(self.ranks.as_ref(), &mut views);
        lane_view(self.sector_indexes.as_ref(), &mut views);
        lane_view(self.investors.as_ref(), &mut views);
        views
    }

    /// The failure a lane stored (what its fault announcement was about).
    fn take_fault(&self) -> Option<StreamError> {
        lane_fault(self.socket.as_ref())
            .or_else(|| lane_fault(self.quotes.as_ref()))
            .or_else(|| lane_fault(self.tape.as_ref()))
            .or_else(|| lane_fault(self.vi.as_ref()))
            .or_else(|| lane_fault(self.ranks.as_ref()))
            .or_else(|| lane_fault(self.sector_indexes.as_ref()))
            .or_else(|| lane_fault(self.investors.as_ref()))
    }

    /// Closes every lane: each commits what it was handed, then is joined. Blocks (call it
    /// under `block_in_place`). The first failure is returned; all lanes are closed regardless.
    fn close(&mut self) -> Result<(), StreamError> {
        let mut first = None;
        close_lane(self.tape.as_mut(), &mut first);
        close_lane(self.socket.as_mut(), &mut first);
        close_lane(self.quotes.as_mut(), &mut first);
        close_lane(self.vi.as_mut(), &mut first);
        close_lane(self.ranks.as_mut(), &mut first);
        close_lane(self.sector_indexes.as_mut(), &mut first);
        close_lane(self.investors.as_mut(), &mut first);
        first.map_or(Ok(()), Err)
    }
}

/// The window's row counters at its start: the snapshot's totals are these plus the lanes'.
#[derive(Clone, Copy, Debug, Default)]
struct LaneBase {
    rows: u64,
    quotes: u64,
    tape: u64,
    tape_ext: u64,
    tape_quotes: u64,
    vi: u64,
    ranks: u64,
    sector_indexes: u64,
    investors: u64,
}

/// Hands `units` to `lane`; without a lane (no lake, a dry run) nothing is written, as before.
async fn submit_units<U: Send + 'static>(
    lane: Option<&Lane<Vec<U>>>,
    units: Vec<U>,
) -> Result<(), StreamError> {
    match lane {
        Some(lane) if !units.is_empty() => lane.send(units).await,
        _ => Ok(()),
    }
}

/// The next lane failure announced; never ready while none is.
async fn next_fault(faults: &mut mpsc::UnboundedReceiver<&'static str>) -> &'static str {
    match faults.recv().await {
        Some(name) => name,
        None => std::future::pending().await,
    }
}

/// `CoverageWriter::due` on the loop's side: `force`, or [`COVERAGE_COMMIT_EVERY_NS`] since the
/// last coverage handed to the lane.
fn coverage_due(last_ns: Option<i64>, now_ns: i64, force: bool) -> bool {
    force || last_ns.is_none_or(|last| now_ns.saturating_sub(last) >= COVERAGE_COMMIT_EVERY_NS)
}

/// A lake gc pass due for a served session.
struct PendingGc {
    market: MarketId,
    date: String,
    due_ns: i64,
    stage: &'static str,
}

/// The running live watch.
struct LiveLink {
    inputs: mpsc::Sender<LiveInput>,
    view: watch::Receiver<LiveView>,
    shutdown: watch::Sender<bool>,
    handle: Option<tokio::task::JoinHandle<Result<(), StreamError>>>,
    fault: Option<String>,
}

/// The running sweep.
struct SweepLink {
    view: watch::Receiver<SweepView>,
    shutdown: watch::Sender<bool>,
    handle: Option<tokio::task::JoinHandle<Result<(), StreamError>>>,
    fault: Option<String>,
}

/// The REST tapes, for the snapshot (`--tape-keys`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TapeKeysView {
    /// Tapes asked (`--tape-keys`).
    pub asked: usize,
    /// Tapes running: one per quote key, at most the keys the env file holds.
    pub running: usize,
}

/// The running held lane (`crate::held_lane`).
struct HeldLaneLink {
    /// The lots and working orders of the demand, and the open window's tape client.
    input: watch::Sender<HeldLaneInput>,
    view: watch::Receiver<HeldLaneView>,
    /// The per-market writer gates a window claims (`serve`).
    gates: LaneGates,
    shutdown: watch::Sender<bool>,
    handle: Option<tokio::task::JoinHandle<Result<(), StreamError>>>,
    fault: Option<String>,
}

/// How often the socket's last prints of UI instruments are forwarded.
pub const UI_FORWARD_EVERY: Duration = Duration::from_millis(200);

/// A running REST tape.
struct TapeLink {
    events: mpsc::Receiver<TapeEvent>,
    shutdown: watch::Sender<bool>,
    plan: watch::Sender<Vec<TapeTarget>>,
    /// The second key's tape's targets, when the tape runs on two keys (`tape_keys`).
    plan_second: Option<watch::Sender<Vec<TapeTarget>>>,
    /// The VI poll's targets (a KR session's; empty elsewhere).
    vi_plan: watch::Sender<ViTargets>,
    /// The intraday investor poll's targets (a KR session's; empty elsewhere).
    investor_plan: watch::Sender<Vec<String>>,
    handle: tokio::task::JoinHandle<Result<(), StreamError>>,
    /// The tape's first-key client: the held lane calls on it while the window is open.
    api: SharedRest,
}

async fn next_tape(link: &mut Option<TapeLink>) -> Option<TapeEvent> {
    match link {
        Some(link) => link.events.recv().await,
        None => std::future::pending().await,
    }
}

impl Collector {
    fn calendars(&self) -> Vec<&dyn MarketCalendar> {
        self.options
            .markets
            .iter()
            .map(|market| -> &dyn MarketCalendar {
                match market {
                    MarketId::Kr => &self.kr,
                    MarketId::Us => &self.us,
                }
            })
            .collect()
    }

    /// The snapshot, its placement ages measured at `now_ns` (`None` = no ages: what the change
    /// detection compares, so the clock alone never makes a document new).
    fn snapshot_at(&self, now_ns: Option<i64>) -> CollectorSnapshot {
        let state = collector_state(StateInputs {
            in_window: self.session.is_some(),
            calendar_unknown: !self.plan.unknown.is_empty(),
            demand: self.demand_view.standing,
            wanted: self.hot_view.as_ref().map_or(0, |hot| hot.wire_units),
            held: self.wire.held,
            feed_stale: self.feed_stale,
            capacity_breach: self.capacity_breach,
            session_failed: self.session_failed,
        });
        CollectorSnapshot {
            service: SERVICE_CODE,
            lifecycle_state: self.lifecycle,
            readiness_declared: false,
            execution_connected: false,
            broker_write_capable: false,
            collector_state: state,
            markets: self.options.markets.clone(),
            session: self.session.as_ref().map(WindowView::from),
            next_session: self.plan.next.as_ref().map(WindowView::from),
            overlapping_session: self.plan.overlapping.as_ref().map(WindowView::from),
            calendar_unknown: self
                .plan
                .unknown
                .iter()
                .map(|day| UnknownView {
                    market: day.market,
                    date: day.date.format("%Y-%m-%d").to_string(),
                })
                .collect(),
            demand: self.demand_view.clone(),
            hot: self.hot_view.clone(),
            wire: self.wire,
            sessions: if self.credentials.len() > 1 {
                self.session_keys
                    .iter()
                    .enumerate()
                    .map(|(index, (namespace, fingerprint))| SessionKeyView {
                        namespace,
                        key_fingerprint: fingerprint.clone(),
                        wire: self.session_wires.get(index).copied().unwrap_or_default(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            unplaced_targets: self.unplaced,
            tape_keys: self.options.rest_tape.is_some().then(|| TapeKeysView {
                asked: self.options.tape_keys,
                running: self.tape_keys_running(),
            }),
            rows_committed: self.rows_committed,
            quote_rows_committed: self.quote_rows_committed,
            tiers: self.tiers(),
            hot_placement: crate::placement::with_tape(
                &self.placements,
                self.tape_view.as_ref(),
                now_ns,
            ),
            tape: self.tape_view.clone(),
            tape_rows_committed: self.tape_rows_committed,
            tape_ext_rows_committed: self.tape_ext_rows_committed,
            tape_quote_rows_committed: self.tape_quote_rows_committed,
            vi: self.vi_view.clone(),
            vi_rows_committed: self.vi_rows_committed,
            ranks: self.rank_view.clone(),
            rank_rows_committed: self.rank_rows_committed,
            sector_indexes: self.sector_index_view.clone(),
            sector_index_rows_committed: self.sector_index_rows_committed,
            investor_intraday: self.investor_view.clone(),
            investor_rows_committed: self.investor_rows_committed,
            investor_interest: self.investor_interest.clone(),
            live: self.live.as_ref().map(|link| {
                let mut view = link.view.borrow().clone();
                if view.fault.is_none() {
                    view.fault.clone_from(&link.fault);
                }
                view
            }),
            sweep: self.sweep.as_ref().map(|link| {
                let mut view = link.view.borrow().clone();
                if view.fault.is_none() {
                    view.fault.clone_from(&link.fault);
                }
                view
            }),
            held_lane: self.held_lane.as_ref().map(|link| {
                let mut view = link.view.borrow().clone();
                if view.fault.is_none() {
                    view.fault.clone_from(&link.fault);
                }
                view
            }),
            feeds: self.feeds.clone(),
            writers: self.writers.clone(),
            fault: self.fault.clone(),
        }
    }

    /// The REST tapes that run: two when `--tape-keys 2` asked it and the env file holds two
    /// quote keys, else one.
    fn tape_keys_running(&self) -> usize {
        if self.options.tape_keys > 1 && self.credentials.len() > 1 {
            2
        } else {
            1
        }
    }

    /// Notes a live watch that ended (it only ends on a failure before the
    /// collector stops it): its fault goes to the snapshot, the collector goes
    /// on — the watch is display.
    async fn check_live(&mut self) {
        if let Some(link) = self.live.as_mut()
            && link.handle.as_ref().is_some_and(|h| h.is_finished())
            && let Some(handle) = link.handle.take()
        {
            let fault = match handle.await {
                Ok(Ok(())) => "live view: ended".to_string(),
                Ok(Err(error)) => format!("live view: {error}"),
                Err(_) => "live view: task did not finish".to_string(),
            };
            tracing::error!(fault = %fault, "live view stopped; the collector continues");
            link.fault = Some(fault);
        }
        if let Some(link) = self.sweep.as_mut()
            && link.handle.as_ref().is_some_and(|h| h.is_finished())
            && let Some(handle) = link.handle.take()
        {
            let fault = match handle.await {
                Ok(Ok(())) => "sweep: ended".to_string(),
                Ok(Err(error)) => format!("sweep: {error}"),
                Err(_) => "sweep: task did not finish".to_string(),
            };
            tracing::error!(fault = %fault, "sweep stopped; the collector continues");
            link.fault = Some(fault);
        }
        if let Some(link) = self.held_lane.as_mut()
            && link.handle.as_ref().is_some_and(|h| h.is_finished())
            && let Some(handle) = link.handle.take()
        {
            let fault = match handle.await {
                Ok(Ok(())) => "held lane: ended".to_string(),
                Ok(Err(error)) => format!("held lane: {error}"),
                Err(_) => "held lane: task did not finish".to_string(),
            };
            tracing::error!(fault = %fault, "held lane stopped; the collector continues");
            link.fault = Some(fault);
        }
    }

    /// Reads the desk's interest copy (`crate::live::interest`): a missing copy is no list, an
    /// unreadable one keeps the last readable list and says why.
    fn refresh_interest(&mut self) {
        let mut view = self.investor_interest.take().unwrap_or_default();
        match DeskInterestCopy::read(&self.options.state_dir) {
            Ok(Some(copy)) => {
                view.copy = "READ";
                view.produced_at_ns = Some(copy.produced_at_ns);
                view.error = None;
                self.interest_kr = copy.kr;
            }
            Ok(None) => {
                view.copy = "ABSENT";
                view.produced_at_ns = None;
                view.error = None;
                self.interest_kr.clear();
            }
            Err(error) => {
                tracing::warn!(error = %error, "desk interest copy not read; the last list is followed");
                view.copy = "UNREADABLE";
                view.error = Some(error.to_string());
            }
        }
        view.listed = self.interest_kr.len() as u64;
        self.investor_interest = Some(view);
    }

    /// Reads the desk's demand (a failed read keeps the last one).
    fn refresh_ui(&mut self, now_ns: i64) {
        if self.live.is_none() {
            return;
        }
        match read_watches(&self.options.state_dir, now_ns) {
            Ok(Some((live, _))) => self.ui = live,
            Ok(None) => self.ui.clear(),
            Err(error) => {
                tracing::warn!(error = %error, "ui demand not read; the last one is followed");
            }
        }
    }

    /// Tells the watch which UI tickers of `market` the socket holds, when
    /// that changed.
    fn tell_ws_held(&mut self, market: MarketId, symbols: Vec<String>) {
        let Some(link) = &self.live else {
            return;
        };
        if self.ui_ws.get(market.code()) == Some(&symbols) {
            return;
        }
        if link
            .inputs
            .try_send(LiveInput::WsHeld {
                market,
                symbols: symbols.clone(),
            })
            .is_ok()
        {
            self.ui_ws.insert(market.code(), symbols);
        }
    }

    /// Forwards the socket's newest prints and books of the UI tickers it
    /// holds, at most every [`UI_FORWARD_EVERY`] (≤ 6 tickers: ≤ 60 messages a
    /// second). Never waits: a full channel drops the message (the next one
    /// replaces it) — the socket loop is the runner's feed. A book is looked up
    /// by its wire ticker (`Pipeline::latest_quote_of_ticker`), read at the
    /// market's quote scale, and sent only when newer than the last sent.
    fn forward_prints(&mut self, market: MarketId, pipeline: &Pipeline) {
        let Some(link) = &self.live else {
            return;
        };
        let Some(held) = self.ui_ws.get(market.code()) else {
            return;
        };
        if held.is_empty()
            || self
                .ui_forwarded_at
                .is_some_and(|at| at.elapsed() < UI_FORWARD_EVERY)
        {
            return;
        }
        self.ui_forwarded_at = Some(tokio::time::Instant::now());
        for symbol in held {
            let Some(print) = pipeline.latest_print(symbol) else {
                continue;
            };
            if self
                .ui_forwarded
                .get(symbol)
                .is_some_and(|at| *at >= print.occurred_at_ns)
            {
                continue;
            }
            if link
                .inputs
                .try_send(LiveInput::Print {
                    market,
                    symbol: symbol.clone(),
                    price: print.price,
                    price_scale: print.price_scale,
                    occurred_at_ns: print.occurred_at_ns,
                    received_ns: print.received_ns,
                })
                .is_ok()
            {
                self.ui_forwarded
                    .insert(symbol.clone(), print.occurred_at_ns);
            }
        }
        let scale = match market {
            MarketId::Kr => crate::live::fetch::KR_SCALE,
            MarketId::Us => crate::live::fetch::US_SCALE,
        };
        for symbol in held {
            let Some(book) = pipeline.latest_quote_of_ticker(symbol) else {
                continue;
            };
            let at = book.pit().ingested_at_ns();
            if self
                .ui_book_forwarded
                .get(symbol)
                .is_some_and(|sent| *sent >= at)
            {
                continue;
            }
            let Some(facts) = crate::live::fetch::socket_book_facts(book, scale) else {
                continue;
            };
            if link
                .inputs
                .try_send(LiveInput::Book {
                    market,
                    symbol: symbol.clone(),
                    facts: Box::new(facts),
                    received_ns: at,
                })
                .is_ok()
            {
                self.ui_book_forwarded.insert(symbol.clone(), at);
            }
        }
    }

    /// Module doc, "Tiers": by distinct wire ticker of the active session.
    fn tiers(&self) -> Option<TierView> {
        let hot = self.hot_view.as_ref()?;
        tier_view(&hot.demands, self.tape_view.as_ref())
    }

    /// Prints the snapshot when it changed, or always when asked. "Changed" is judged on the
    /// document without its clock (`snapshot_at(None)`): ages alone never make it new. Inside a
    /// window it is called on the poll tick and on `HEALTH`, never per frame.
    fn publish(&mut self, asked: bool) -> Result<(), StreamError> {
        use std::io::Write;
        let render = |snapshot: &CollectorSnapshot| {
            serde_json::to_string(snapshot).map_err(|_| StreamError::Config {
                field: "snapshot",
                reason: "could not be serialized".to_string(),
            })
        };
        let unclocked = render(&self.snapshot_at(None))?;
        if asked || self.printed.as_deref() != Some(unclocked.as_str()) {
            let document = render(&self.snapshot_at(crate::wall_clock_ns().ok()))?;
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "{document}")
                .and_then(|()| stdout.flush())
                .map_err(|error| StreamError::Io {
                    path: "<stdout>".to_string(),
                    kind: error.kind().to_string(),
                })?;
            self.printed = Some(unclocked);
        }
        Ok(())
    }

    /// The snapshot's row totals and lane views from the window's lanes.
    fn sync_lanes(&mut self, lanes: &WindowLanes, base: &LaneBase) {
        self.rows_committed = base.rows + lane_rows(lanes.socket.as_ref(), SLOT_BARS);
        self.quote_rows_committed = base.quotes + lane_rows(lanes.quotes.as_ref(), SLOT_BARS);
        self.tape_rows_committed = base.tape + lane_rows(lanes.tape.as_ref(), SLOT_BARS);
        self.tape_ext_rows_committed = base.tape_ext + lane_rows(lanes.tape.as_ref(), SLOT_EXT);
        self.tape_quote_rows_committed =
            base.tape_quotes + lane_rows(lanes.quotes.as_ref(), SLOT_TAPE_BOOKS);
        self.vi_rows_committed = base.vi + lane_rows(lanes.vi.as_ref(), SLOT_BARS);
        self.rank_rows_committed = base.ranks + lane_rows(lanes.ranks.as_ref(), SLOT_BARS);
        self.sector_index_rows_committed =
            base.sector_indexes + lane_rows(lanes.sector_indexes.as_ref(), SLOT_BARS);
        self.investor_rows_committed =
            base.investors + lane_rows(lanes.investors.as_ref(), SLOT_BARS);
        self.writers = lanes.views();
    }

    /// Hands the pipeline's due units to the socket and quote lanes; without lanes (no lake, a
    /// dry run) says what would have been written, as before.
    async fn submit_socket(
        &self,
        pipeline: &mut Pipeline,
        lanes: &WindowLanes,
        now_ns: i64,
        force: bool,
    ) -> Result<(), StreamError> {
        let dry_run = self.options.dry_run;
        let units = pipeline.take_ready(now_ns, force)?;
        match &lanes.socket {
            Some(lane) if !units.is_empty() => lane.send(SocketJob::Bars(units)).await?,
            Some(_) => {}
            None => commit_bars(pipeline, None, dry_run, &units)?,
        }
        let quotes = pipeline.take_ready_quotes(now_ns, force)?;
        let flow = pipeline.take_ready_flow(now_ns, force)?;
        let large = pipeline.take_ready_large(now_ns, force)?;
        match &lanes.quotes {
            Some(lane) => {
                if !quotes.is_empty() {
                    lane.send(QuoteJob::Quotes(quotes)).await?;
                }
                if !flow.is_empty() {
                    lane.send(QuoteJob::Flow(flow)).await?;
                }
                if !large.is_empty() {
                    lane.send(QuoteJob::Large(large)).await?;
                }
            }
            None => {
                commit_quotes(pipeline, None, dry_run, &quotes)?;
                commit_flow(None, dry_run, &flow)?;
                commit_large_prints(None, dry_run, &large)?;
            }
        }
        Ok(())
    }

    /// Hands one REST tape batch over: its books to the quote lane, the rest to the tape lane
    /// (which commits the coverage after the bars). Without a tape lane, what a dry run says.
    async fn submit_tape(
        &self,
        lanes: &WindowLanes,
        mut batch: crate::tape::TapeBatch,
    ) -> Result<(), StreamError> {
        let Some(lane) = &lanes.tape else {
            commit_tape_batch(
                TapeWriters {
                    bars: None,
                    ext_bars: None,
                    nxt_bars: None,
                    coverage: None,
                    quotes: None,
                },
                self.options.dry_run,
                &batch,
            )?;
            return Ok(());
        };
        let books = std::mem::take(&mut batch.quotes);
        if let Some(quotes) = &lanes.quotes
            && !books.is_empty()
        {
            quotes.send(QuoteJob::TapeBooks(books)).await?;
        }
        if !batch.is_empty() {
            lane.send(batch).await?;
        }
        Ok(())
    }

    fn replan(&mut self, now_ns: i64) -> Result<(), StreamError> {
        let plan = schedule::plan(now_ns, &self.calendars())?;
        self.plan = plan;
        Ok(())
    }

    /// Reads the runtime's demand. A failed read keeps the last good document.
    fn refresh_demand(&mut self, now_ns: i64) {
        match HotDemandDocument::read(&self.options.state_dir) {
            Ok(Some(document)) => {
                self.demand = Some(document);
                self.demand_view.error = None;
                self.demand_view.standing = DemandStanding::Fresh;
            }
            Ok(None) => {
                self.demand = None;
                self.demand_view.error = None;
                self.demand_view.standing = DemandStanding::Missing;
            }
            Err(error) => {
                self.demand_view.error = Some(error.to_string());
                self.demand_view.standing = DemandStanding::Invalid;
            }
        }
        if let Some(document) = &self.demand {
            if self.demand_view.standing == DemandStanding::Fresh
                && now_ns.saturating_sub(document.produced_at_ns) > HOT_DEMAND_STALE_NS
            {
                self.demand_view.standing = DemandStanding::Stale;
            }
            self.demand_view.produced_at_ns = Some(document.produced_at_ns);
            self.demand_view.producer = Some(document.producer.clone());
            let mut entries: BTreeMap<String, usize> = BTreeMap::new();
            let mut unserved = 0;
            for entry in &document.entries {
                *entries.entry(entry.market.code().to_string()).or_default() += 1;
                if !self.options.markets.contains(&entry.market) {
                    unserved += 1;
                }
            }
            self.demand_view.entries = entries;
            self.demand_view.unserved = unserved;
            self.demand_view.unplaced = document.unplaced.len();
        } else {
            self.demand_view.produced_at_ns = None;
            self.demand_view.producer = None;
            self.demand_view.entries = BTreeMap::new();
            self.demand_view.unserved = 0;
            self.demand_view.unplaced = 0;
        }
        self.send_held_targets();
        self.send_followed_lots();
    }

    /// Hands the live watch the US lots of the demand as last read (`OPEN_POSITION` only — their
    /// price is followed outside the regular session, `crate::live::watch` "Held lots"), when the
    /// list changed. A full input queue is tried again at the next read.
    fn send_followed_lots(&mut self) {
        let Some(link) = &self.live else {
            return;
        };
        if !self.options.markets.contains(&MarketId::Us) {
            return;
        }
        let (targets, unsupported) = held_targets_of(
            self.demand.as_ref(),
            &self.options.us_venues,
            MarketId::Us,
            &[DemandReason::OpenPosition],
        );
        let lots: Vec<(String, UsVenue)> = targets
            .into_iter()
            .filter_map(|target| Some((target.instrument_id, target.us_venue?)))
            .collect();
        if self
            .live_followed
            .as_ref()
            .is_some_and(|(sent, held)| *sent == lots && *held == unsupported)
        {
            return;
        }
        match link.inputs.try_send(LiveInput::HeldUs {
            lots: lots.clone(),
            unsupported,
        }) {
            Ok(()) => self.live_followed = Some((lots, unsupported)),
            Err(error) => {
                tracing::warn!(error = %error, "live view: held lots not handed over; tried again");
            }
        }
    }

    /// Hands the held lane the lots and working orders of the demand as last read
    /// (`crate::held_lane::held_targets`), when they or the demand's standing changed.
    fn send_held_targets(&self) {
        let Some(link) = &self.held_lane else {
            return;
        };
        let document = self.demand.as_ref();
        let (kr, kr_unsupported) = held_targets(document, &self.options.us_venues, MarketId::Kr);
        let (us, us_unsupported) = held_targets(document, &self.options.us_venues, MarketId::Us);
        let demand = self.demand_view.standing;
        link.input.send_if_modified(|input| {
            let changed = input.kr != kr
                || input.us != us
                || input.kr_unsupported != kr_unsupported
                || input.us_unsupported != us_unsupported
                || input.demand != demand;
            if changed {
                input.kr = kr;
                input.us = us;
                input.kr_unsupported = kr_unsupported;
                input.us_unsupported = us_unsupported;
                input.demand = demand;
            }
            changed
        });
    }

    fn hot_config(&self, market: MarketId) -> HotConfig {
        collector_hot_config(market, self.options.quotes, &self.options.us_venues)
    }

    /// One allocation cycle over the runtime's demand and the operator's list
    /// for `market`, with the per-instrument standing recorded.
    fn allocate(&mut self, hot: &mut HotSet, now_ns: i64) -> Result<HotUpdate, StreamError> {
        let market = hot.market();
        let mut demands: Vec<Demand> = Vec::new();
        let mut lines: Vec<DemandLine> = Vec::new();
        // Ticker → the ids that named it, for the per-instrument record.
        let mut named: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut claims: Vec<(String, DemandReason, Option<String>, i64, u64, bool)> = Vec::new();
        if let Some(document) = &self.demand {
            for entry in document.entries.iter().filter(|e| e.market == market) {
                claims.push((
                    entry.instrument_id.clone(),
                    entry.reason,
                    entry.strategy_id.clone(),
                    entry.requested_at_ns,
                    entry.urgency(),
                    entry.socket(),
                ));
            }
        }
        for symbol in &self.options.symbols {
            if wire_instrument(symbol, None).is_ok_and(|wire| wire.market == market) {
                // A human request: it may take spare capacity but never push a
                // trading claim out (IN-0065).
                claims.push((
                    symbol.clone(),
                    DemandReason::OnDemandUi,
                    None,
                    self.started_at_ns,
                    stock_feed::alloc::NO_URGENCY,
                    true,
                ));
            }
        }
        // The desk's claims (module doc, "The desk"): the same lowest rank. What the desk opened
        // (`WATCH`) is kept off the REST tape below — the live view fetches it; a listed or
        // searched name (`ui_demand.v2` `EXPOSED` / `SEARCH`, decision ⑩) rides the tape at its
        // end, so its minutes reach the lake and the chart, never ahead of a trading claim.
        let desk_from = claims.len();
        let watch_kinds: Vec<UiDemandKind> = self
            .ui
            .iter()
            .filter(|w| w.market == market)
            .map(|w| w.kind)
            .collect();
        for watch in self.ui.iter().filter(|w| w.market == market) {
            let id = match watch.us_venue {
                Some(venue) => format!("{}:{}", venue.realtime_code(), watch.symbol),
                None => watch.symbol.clone(),
            };
            claims.push((
                id,
                DemandReason::OnDemandUi,
                None,
                watch.requested_at_ns.min(now_ns),
                stock_feed::alloc::NO_URGENCY,
                true,
            ));
        }
        let mut desk_demands: Vec<usize> = Vec::new();
        for (claim, (instrument_id, reason, strategy_id, requested_at_ns, urgency, socket)) in
            claims.into_iter().enumerate()
        {
            let index = lines.len();
            let mut line = DemandLine {
                instrument_id: instrument_id.clone(),
                wire: None,
                reason,
                status: "UNSUPPORTED",
                detail: None,
            };
            let wire = wire_instrument(&instrument_id, Some(market)).and_then(|wire| {
                if let Some(venue) = wire.us_venue {
                    hot.declare_us_venue(&wire.ticker, venue)?;
                }
                let id = InstrumentId::new(wire.ticker.as_str())?;
                Ok((wire, id))
            });
            match wire {
                Ok((wire, id)) => {
                    line.wire = Some(wire.ticker.clone());
                    line.status = "NOT_ALLOCATED";
                    named.entry(wire.ticker).or_default().push(index);
                    if claim >= desk_from
                        && watch_kinds.get(claim - desk_from) == Some(&UiDemandKind::Watch)
                    {
                        desk_demands.push(demands.len());
                    }
                    demands.push(Demand {
                        instrument_id: id,
                        reason,
                        strategy_id,
                        requested_at_ns,
                        weight: 1,
                        urgency,
                        socket,
                    });
                }
                Err(error) => line.detail = Some(error.to_string()),
            }
            lines.push(line);
        }
        let update = hot.apply(&demands, now_ns)?;
        let (mut targets, desk_held) = runner_tape_targets(hot, &demands, &desk_demands, &update);
        // OVERHAUL-1103 D10: the candidates the runner seated for the morning batch read their
        // pre-open prices as the lots do (`TapeTarget::pre_open_due`).
        if let Some(document) = &self.demand {
            let seats: std::collections::BTreeSet<String> = document
                .pre_open_seats_of(market)
                .iter()
                .filter_map(|id| wire_instrument(id, Some(market)).ok())
                .map(|wire| wire.ticker)
                .collect();
            for target in &mut targets {
                target.pre_open_due = seats.contains(&target.instrument_id);
            }
            // A seat the runner names without another claim of it (none expected: a seated
            // candidate is an `ENTRY_NEAR_CANDIDATE`) is polled all the same — no book.
            for ticker in seats {
                if targets.iter().any(|target| target.instrument_id == ticker) {
                    continue;
                }
                let us_venue = hot.us_venue(&ticker);
                if market == MarketId::Us && us_venue.is_none() {
                    continue;
                }
                targets.push(TapeTarget {
                    instrument_id: ticker,
                    us_venue,
                    ws_held: false,
                    book_due: false,
                    held_due: false,
                    exit_due: false,
                    pre_open_due: true,
                });
            }
        }
        self.tape_targets = targets;
        let polled: &[TapeTarget] = if self.options.rest_tape.is_some() {
            &self.tape_targets
        } else {
            &[]
        };
        self.placements = crate::placement::placements(&demands, &update, polled);
        self.vi_targets = vi_targets(market, &demands, &desk_demands);
        // The investor poll follows the tape's KR runner claims, then the owner's interest list,
        // then the tape's observed-only targets, within its cap (DESK-1018 §5.1, C10).
        self.investor_targets = if market == MarketId::Kr {
            let picked =
                targets_with_interest(&self.tape_targets, &self.interest_kr, INVESTOR_MAX_TARGETS);
            if let Some(view) = self.investor_interest.as_mut() {
                view.asked = picked.interest_asked as u64;
                view.cut = picked.cut_reason(INVESTOR_MAX_TARGETS);
            }
            picked.targets
        } else {
            Vec::new()
        };
        self.tell_ws_held(market, desk_held);
        let mut mark = |ticker: &str, status: &'static str, detail: Option<String>| {
            for index in named.get(ticker).into_iter().flatten() {
                lines[*index].status = status;
                lines[*index].detail = detail.clone();
            }
        };
        for granted in &update.allocation.subscribed {
            mark(granted.instrument_id.as_str(), "SUBSCRIBED", None);
        }
        // Beyond one ATR of its line, or at an unknown distance: the REST tape's by design
        // (`crate::hot_demand`, "Within reach of the socket").
        for instrument in &update.allocation.rest_only {
            mark(
                instrument.as_str(),
                "REST_ONLY",
                Some("beyond one ATR of its entry line, or its distance unknown".to_string()),
            );
        }
        for rejection in &update.allocation.rejected {
            mark(
                rejection.instrument_id.as_str(),
                "REJECTED",
                Some(rejection.reason.code().to_string()),
            );
        }
        for unsupported in &update.unsupported {
            mark(
                unsupported.instrument_id.as_str(),
                "UNSUPPORTED",
                Some(unsupported.reason.clone()),
            );
        }
        // Logged when its standing changes, not on every poll: the snapshot
        // carries the standing all the time.
        let previous: Vec<DemandLine> = self
            .hot_view
            .as_ref()
            .map(|hot| hot.demands.clone())
            .unwrap_or_default();
        for line in lines
            .iter()
            // A REST-only name is on the tape by design (`crate::hot_demand`): nothing to warn of.
            .filter(|line| {
                !matches!(line.status, "SUBSCRIBED" | "REST_ONLY") && !previous.contains(line)
            })
        {
            tracing::warn!(
                instrument = %line.instrument_id,
                reason = line.reason.code(),
                status = line.status,
                detail = line.detail.as_deref().unwrap_or(""),
                "HOT demand without a feed: its intraday facts stay not ready"
            );
        }
        self.capacity_breach = update.capacity_breach.is_some();
        self.hot_view = Some(HotView {
            wire_units: update.wire_units(),
            limit: hot.limit(),
            demands: lines,
            capacity_breach: update
                .capacity_breach
                .as_ref()
                .map(|breach| {
                    breach
                        .unsubscribed
                        .iter()
                        .map(|id| id.as_str().to_string())
                        .collect()
                })
                .unwrap_or_default(),
        });
        Ok(update)
    }

    /// Starts the REST tape of the window's session over the current targets
    /// and, beside it, in a KR session, the VI poll (`crate::vi`, module doc
    /// "budget"): one task, all ending with the session.
    fn start_tape(&self, spec: &SessionSpec, config: &RestConfig) -> Result<TapeLink, StreamError> {
        let api = SharedRest::new(KisRest::new(&self.credentials[0], config)?);
        let lane_api = api.clone();
        // With a second key, the polls beside the tape run on its own client and pacer: KIS meters
        // REST calls per app key (EGW00201), so the second key's budget is added, not shared (SB-42).
        let side_api = match self.credentials.get(1) {
            Some(second) => SharedRest::new(KisRest::new(second, config)?),
            None => api.clone(),
        };
        let buckets = stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
        let tape = Tape::new(spec.clone(), buckets, self.options.quotes);
        // One tape per key when asked and two keys are configured (`tape_keys`): the second on
        // the second key's client, beside its book, VI and ranking polls under one pacer.
        let split = self.tape_keys_running() > 1;
        let keys = if split { 2 } else { 1 };
        let (plan, plan_rx) =
            watch::channel(crate::tape::targets_of_key(&self.tape_targets, 0, keys));
        let (vi_plan, vi_plan_rx) = watch::channel(self.vi_targets.clone());
        let (investor_plan, investor_plan_rx) = watch::channel(self.investor_targets.clone());
        let (events_tx, events) = mpsc::channel(256);
        let (shutdown, shutdown_rx) = watch::channel(false);
        let tape_task =
            crate::tape::run(api, tape, plan_rx, events_tx.clone(), shutdown_rx.clone());
        let (plan_second, second_task) = if split {
            let (sender, receiver) =
                watch::channel(crate::tape::targets_of_key(&self.tape_targets, 1, keys));
            let second = Tape::new(spec.clone(), buckets, self.options.quotes).with_key(1);
            (
                Some(sender),
                Some(crate::tape::run(
                    side_api.clone(),
                    second,
                    receiver,
                    events_tx.clone(),
                    shutdown_rx.clone(),
                )),
            )
        } else {
            (None, None)
        };
        let second_task = async move {
            match second_task {
                Some(task) => task.await,
                None => Ok(()),
            }
        };
        // The ranking lists: KR only, off unless named (`--ranks`).
        // The lists of the window's market (`--ranks` names KR and US lists alike).
        let lists: Vec<RankList> = self
            .options
            .ranks
            .iter()
            .copied()
            .filter(|list| list.market() == spec.market())
            .collect();
        let rank_poll = (!lists.is_empty()).then(|| {
            // The ranking polls ride the second key beside the book and VI polls (SB-42); with one key
            // `side_api` is the tape's client.
            crate::ranks::run(
                side_api.clone(),
                RankPoll::new(spec.clone(), lists)
                    .with_raw_dir(self.options.state_dir.join("logs").join("rank_raw")),
                events_tx.clone(),
                shutdown_rx.clone(),
            )
        });
        // The index poll (SB-64; KR industry indexes, US index ETFs — lead 46 2026-10-13) rides
        // the ranking polls' key in every REST-tape window.
        let sector_poll = crate::sector_index::run(
            side_api.clone(),
            SectorIndexPoll::new(spec.clone()),
            events_tx.clone(),
            shutdown_rx.clone(),
        );
        // The intraday investor poll (DESK-1018 §5.1): KR only (no US source), on the same key.
        let investor_poll = (spec.market() == MarketId::Kr).then(|| {
            crate::investor_intraday::run(
                side_api.clone(),
                InvestorIntradayPoll::new(spec.clone()),
                investor_plan_rx,
                events_tx.clone(),
                shutdown_rx.clone(),
            )
        });
        let rank_task = async move {
            let ranks = async move {
                match rank_poll {
                    Some(poll) => poll.await,
                    None => Ok(()),
                }
            };
            let investors = async move {
                match investor_poll {
                    Some(poll) => poll.await,
                    None => Ok(()),
                }
            };
            tokio::try_join!(ranks, sector_poll, investors).map(|_| ())
        };
        let vi_task = (spec.market() == MarketId::Kr).then(|| {
            crate::vi::run(
                side_api,
                ViPoll::new(spec.clone(), buckets),
                vi_plan_rx,
                events_tx,
                shutdown_rx,
            )
        });
        let handle = tokio::spawn(async move {
            match vi_task {
                Some(vi_task) => {
                    tokio::try_join!(tape_task, second_task, vi_task, rank_task).map(|_| ())
                }
                None => tokio::try_join!(tape_task, second_task, rank_task).map(|_| ()),
            }
        });
        Ok(TapeLink {
            api: lane_api,
            events,
            shutdown,
            plan,
            plan_second,
            vi_plan,
            investor_plan,
            handle,
        })
    }

    /// Opens the websocket session of key `index` over `targets`.
    fn connect(&self, index: usize, targets: Vec<Subscription>) -> Result<Link, StreamError> {
        let credentials = &self.credentials[index];
        let (targets_tx, targets_rx) = watch::channel::<Vec<Subscription>>(targets);
        let (events_tx, events) = mpsc::channel::<SessionEvent>(EVENT_CHANNEL_CAPACITY);
        let (shutdown, shutdown_rx) = watch::channel(false);
        let http = reqwest::Client::builder()
            .timeout(APPROVAL_TIMEOUT)
            .build()
            .map_err(|_| StreamError::ApprovalTransport {
                stage: "building the http client",
            })?;
        // Re-issued on every connect, as the Python reference implementation does.
        let approval = ApprovalSource::Kis(KisApproval::new(
            http,
            credentials.rest_base(),
            credentials.app_key().clone(),
            credentials.app_secret().clone(),
        ));
        let session = KisWsSession::new(SessionConfig::new(credentials.ws_url())?, approval);
        let metrics = session.metrics();
        let handle = tokio::spawn(session.run(targets_rx, events_tx, shutdown_rx));
        Ok(Link {
            events,
            shutdown,
            targets: targets_tx,
            handle,
            metrics,
        })
    }

    fn note_wire(&mut self, links: &[Option<Link>], pipeline: &Pipeline, now_ns: i64) {
        self.session_wires = links
            .iter()
            .map(|link| match link {
                Some(link) => WireView {
                    held: link.metrics.held(),
                    pending: link.metrics.pending(),
                    refused: link.metrics.refused(),
                    reconnects: link.metrics.reconnects(),
                },
                None => WireView::default(),
            })
            .collect();
        // `wire` is every session's total, as it was the one session's.
        self.wire = self
            .session_wires
            .iter()
            .fold(WireView::default(), |sum, one| WireView {
                held: sum.held + one.held,
                pending: sum.pending + one.pending,
                refused: sum.refused + one.refused,
                reconnects: sum.reconnects + one.reconnects,
            });
        // Silence is judged inside continuous trading only: before the open,
        // in the closing call and after the close a quiet feed is the market,
        // not an outage.
        self.feed_stale = feed_silent(self.session.as_ref(), now_ns, &pipeline.sequence_state());
        self.feeds = links
            .iter()
            .enumerate()
            .map(|(session, link)| {
                let (newest_event_ns, last_frame_ns) =
                    self.socket_marks.get(session).copied().unwrap_or_default();
                let mut view = SocketFeedView {
                    session,
                    newest_event_ns,
                    last_frame_ns,
                    ..SocketFeedView::default()
                };
                if let Some(link) = link {
                    view.frames_forwarded = link.metrics.frames_forwarded();
                    view.backpressure_waits = link.metrics.backpressure_waits();
                    view.queued_events = link.events.len();
                }
                view
            })
            .collect();
    }

    /// The pin authority lake gc consults (`crate::lake_gc`).
    fn gc_authority(&self) -> PinAuthority {
        self.options
            .runtime_db
            .clone()
            .map_or(PinAuthority::Absent, PinAuthority::Runtime)
    }

    /// The lake root gc runs on: none in a dry run.
    fn gc_root(&self) -> Option<PathBuf> {
        match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) => Some(root.clone()),
            _ => None,
        }
    }

    /// Whether no lake gc pass is running.
    fn gc_idle(&self) -> bool {
        self.gc_task
            .as_ref()
            .is_none_or(tokio::task::JoinHandle::is_finished)
    }

    /// Starts a pass over `market`'s `date` partitions unless one is running.
    /// Never waits: the pass is a blocking-thread task the event loop does not
    /// await (module doc, "Lake gc").
    fn start_gc(&mut self, market: MarketId, date: String, stage: &'static str) {
        let Some(root) = self.gc_root() else {
            return;
        };
        if !self.gc_idle() {
            return;
        }
        self.gc_task = Some(lake_gc::spawn_session_pass(
            root,
            market,
            date,
            self.gc_authority(),
            stage,
            stage == "post-session",
            self.gc_cancel.clone(),
        ));
    }

    /// Starts the earliest pending pass that is due, if no pass is running.
    fn start_due_gc(&mut self) -> Result<(), StreamError> {
        if !self.gc_idle() {
            return Ok(());
        }
        let now = wall_clock_ns()?;
        let Some(index) = self
            .gc_pending
            .iter()
            .enumerate()
            .filter(|(_, pending)| pending.due_ns <= now)
            .min_by_key(|(_, pending)| pending.due_ns)
            .map(|(index, _)| index)
        else {
            return Ok(());
        };
        let pending = self.gc_pending.remove(index);
        self.start_gc(pending.market, pending.date, pending.stage);
        Ok(())
    }

    /// On a stop: a running pass ends at its next chunk; waited for at most
    /// `GC_STOP_WAIT` (the supervisor's stop timeout is 120 s).
    async fn stop_gc(&mut self) {
        self.gc_cancel.store(true, Ordering::Relaxed);
        if let Some(task) = self.gc_task.take()
            && tokio::time::timeout(GC_STOP_WAIT, task).await.is_err()
        {
            tracing::error!("lake gc pass did not stop within {GC_STOP_WAIT:?}; left to finish");
        }
    }

    /// Serves one window until it ends or a stop arrives.
    async fn serve(
        &mut self,
        window: Window,
        control: &mut mpsc::Receiver<Control>,
    ) -> Result<Served, StreamError> {
        let market = window.market;
        let calendar: &dyn MarketCalendar = match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        };
        let hours = calendar
            .session_hours(window.date)
            .map_err(|error| StreamError::Config {
                field: "session hours",
                reason: error.to_string(),
            })?;
        let spec = SessionSpec::resolve(market, &window.date_iso(), true, window.early_close)?
            .with_session_hours(hours)?;
        tracing::info!(market = market.code(), date = %spec.date_iso(), "session window opened");
        // The flag that subscribes the book is the one that persists it, for
        // either market's book (KRX `H0STASP0`, US `HDFSASP0`).
        let persist_quotes = self.options.quotes;
        let mut pipeline = Pipeline::new(PipelineConfig {
            persist_quotes,
            ..PipelineConfig::for_session(spec.clone())
        })?;
        let writer_id = format!("stock-stream-{}", std::process::id());
        let (writer, quote_writer) = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) => (
                Some(LakeWriter::new(root.clone(), writer_id.clone())),
                persist_quotes.then(|| QuoteWriter::new(root.clone(), writer_id)),
            ),
            _ => (None, None),
        };
        // One websocket per key, each with the provider's cap (SB-42): the allocator ranks for all of
        // them, `split_targets` places what it granted.
        let keys = self.credentials.len();
        let mut hot = HotSet::new(
            self.hot_config(market),
            KIS_WS_SUBSCRIPTION_CAP_DEFAULT * keys,
            HOT_COOLDOWN_NS,
        )?
        .with_hysteresis(HOT_URGENCY_HYSTERESIS);
        let base = LaneBase {
            rows: self.rows_committed,
            quotes: self.quote_rows_committed,
            tape: self.tape_rows_committed,
            tape_ext: self.tape_ext_rows_committed,
            tape_quotes: self.tape_quote_rows_committed,
            vi: self.vi_rows_committed,
            ranks: self.rank_rows_committed,
            sector_indexes: self.sector_index_rows_committed,
            investors: self.investor_rows_committed,
        };
        self.socket_marks = vec![(None, None); keys];
        self.session = Some(window.clone());
        self.session_failed = false;
        let now = wall_clock_ns()?;
        self.refresh_demand(now);
        self.refresh_ui(now);
        self.refresh_interest();
        let update = self.allocate(&mut hot, now)?;
        pipeline.set_book_symbols(hot.book_symbols());
        let mut groups = self.split(&update.targets, &[]);
        let mut links: Vec<Option<Link>> = Vec::with_capacity(keys);
        for (index, group) in groups.iter().enumerate() {
            links.push(Some(self.connect(index, group.clone())?));
        }
        let mut retry_at: Vec<Option<tokio::time::Instant>> = vec![None; keys];
        // The tape's datasets are the held lane's too (`crate::held_lane`): this market's
        // partitions are claimed before the tape's writers open and held past the last commit.
        let lane_gates = self.held_lane.as_ref().map(|link| link.gates.clone());
        let lane_claim = match lane_gates {
            Some(gates) => {
                let claim = gates.claim(market).await;
                if claim.waited >= Duration::from_secs(1) {
                    tracing::info!(
                        market = market.code(),
                        waited_ms = u64::try_from(claim.waited.as_millis()).unwrap_or(u64::MAX),
                        "the held lane handed the market to its window"
                    );
                }
                Some(claim)
            }
            None => None,
        };
        let tape_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() => {
                Some(LakeWriter::for_dataset(
                    root.clone(),
                    format!("stock-stream-tape-{}", std::process::id()),
                    TAPE_DATASET,
                    stock_domain::arrow_schema::Timeframe::M1,
                ))
            }
            _ => None,
        };
        // The tape's extended-session minutes: a dataset of their own, one
        // writer (`crate::tape` module doc, "Extended sessions").
        let tape_ext_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() => {
                Some(LakeWriter::for_dataset(
                    root.clone(),
                    format!("stock-stream-tape-ext-{}", std::process::id()),
                    TAPE_EXT_DATASET,
                    stock_domain::arrow_schema::Timeframe::M1,
                ))
            }
            _ => None,
        };
        // What the tape received (`crate::rest_coverage`, `bars_rest_coverage`): committed after
        // each batch's bars.
        let tape_coverage_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() => {
                Some(RestCoverageWriter::new(
                    root.clone(),
                    format!("stock-stream-tape-coverage-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        // KR NXT pre-/after-market minutes (`crate::nxt`, `bars_nxt`): the tape's third dataset.
        let tape_nxt_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() && market == MarketId::Kr => {
                Some(LakeWriter::for_dataset(
                    root.clone(),
                    format!("stock-stream-tape-nxt-{}", std::process::id()),
                    crate::nxt::NXT_DATASET,
                    stock_domain::arrow_schema::Timeframe::M1,
                ))
            }
            _ => None,
        };
        // The KRX opening call's expected prices before the open (`crate::open_auction`, FIX-1025
        // D4): the tape lane's, KR windows only.
        let tape_open_auction_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() && market == MarketId::Kr => {
                Some(crate::open_auction::OpenAuctionWriter::new(
                    root.clone(),
                    format!("stock-stream-open-auction-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        let vi_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() && market == MarketId::Kr => {
                Some(ViWriter::new(
                    root.clone(),
                    format!("stock-stream-vi-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        let rank_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false)
                if self.options.rest_tape.is_some()
                    && self
                        .options
                        .ranks
                        .iter()
                        .any(|list| list.market() == market) =>
            {
                Some(RankWriter::new(
                    root.clone(),
                    format!("stock-stream-ranks-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        // The index poll's writer (SB-64): every REST-tape window, KR and US.
        let sector_index_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() => {
                Some(SectorIndexWriter::new(
                    root.clone(),
                    format!("stock-stream-sector-indexes-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        // The intraday investor poll's writer (DESK-1018 §5.1): every REST-tape window (KR polls).
        let investor_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) if self.options.rest_tape.is_some() => {
                Some(InvestorIntradayWriter::new(
                    root.clone(),
                    format!("stock-stream-investor-intraday-{}", std::process::id()),
                ))
            }
            _ => None,
        };
        // What the socket covered (`crate::coverage`, SB-47): intervals from
        // the session's acknowledgements, proof from the pipeline's prints.
        let mut coverage = CoverageTracker::new(market.code());
        let coverage_writer = match (&self.options.lake_root, self.options.dry_run) {
            (Some(root), false) => Some(CoverageWriter::new(
                root.clone(),
                format!("stock-stream-coverage-{}", std::process::id()),
            )),
            _ => None,
        };
        // An interval closed since the last coverage commit: commit at once.
        let mut coverage_closed = false;
        let mut coverage_last_ns: Option<i64> = None;
        // The window's commits, off the loop (`crate::commit_lane`). Declared after the held
        // lane's claim: on any return every lane commits what it holds and is joined before the
        // claim goes back.
        let (fault_tx, mut faults) = mpsc::unbounded_channel::<&'static str>();
        let mut lanes = WindowLanes::default();
        if let (Some(bars), Some(coverage)) = (writer, coverage_writer) {
            lanes.socket = Some(Lane::spawn(
                "bars_s1",
                SocketWriter {
                    bars,
                    coverage,
                    market,
                    date_iso: spec.date_iso().to_string(),
                },
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        if let Some(quote_writer) = quote_writer {
            lanes.quotes = Some(Lane::spawn(
                "quotes",
                quote_writer,
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        if let (Some(bars), Some(ext_bars), Some(coverage)) =
            (tape_writer, tape_ext_writer, tape_coverage_writer)
        {
            // Windowed: at most one commit per bucket per `TAPE_COMMIT_WINDOW`
            // (`crate::commit_lane`, "The tape lane's window").
            lanes.tape = Some(Lane::spawn_windowed(
                "bars_rest",
                TapeWriter {
                    bars,
                    ext_bars,
                    nxt_bars: tape_nxt_writer,
                    coverage,
                    open_auction: tape_open_auction_writer,
                },
                LANE_CAPACITY,
                TAPE_COMMIT_WINDOW,
                fault_tx.clone(),
            )?);
        }
        if let Some(writer) = vi_writer {
            // No window: the runner's X-3 gate reads a VI row at the commit cycle, and the
            // poll already hands over once a sweep (`crate::vi`, "Hand-over").
            lanes.vi = Some(Lane::spawn(
                "vi",
                vi_lane_writer(writer),
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        if let Some(writer) = rank_writer {
            lanes.ranks = Some(Lane::spawn(
                "ranks",
                rank_lane_writer(writer),
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        if let Some(writer) = sector_index_writer {
            lanes.sector_indexes = Some(Lane::spawn(
                "sector_indexes",
                sector_index_lane_writer(writer),
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        if let Some(writer) = investor_writer {
            lanes.investors = Some(Lane::spawn(
                "investor_intraday",
                investor_lane_writer(writer),
                LANE_CAPACITY,
                fault_tx.clone(),
            )?);
        }
        drop(fault_tx);
        let mut tape = match &self.options.rest_tape {
            Some(config) => Some(self.start_tape(&spec, config)?),
            None => None,
        };
        // Meanwhile the held lane calls on this tape's client: one pacer for both.
        if let (Some(link), Some(tape)) = (&self.held_lane, &tape) {
            link.input
                .send_modify(|input| input.window_api = Some(tape.api.clone()));
        }
        self.note_wire(&links, &pipeline, now);
        self.publish(false)?;

        let remaining = u64::try_from(window.end_ns.saturating_sub(now)).unwrap_or(0);
        let window_end = tokio::time::sleep(Duration::from_nanos(remaining));
        tokio::pin!(window_end);
        let mut poll = tokio::time::interval(DEMAND_POLL);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut report = tokio::time::interval(REPORT_INTERVAL);
        report.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Lake gc of this session's partitions (module doc, "Lake gc"): a
        // pass every `GC_PASS_INTERVAL`, off the event loop, one at a time.
        let mut gc_tick = tokio::time::interval_at(
            tokio::time::Instant::now() + lake_gc::GC_PASS_INTERVAL,
            lake_gc::GC_PASS_INTERVAL,
        );
        gc_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let outcome = loop {
            let event = tokio::select! {
                () = &mut window_end => break Served::WindowEnded,
                request = control.recv() => match request {
                    Some(Control::Health) => {
                        self.publish(true)?;
                        continue;
                    }
                    Some(Control::Stop | Control::Closed) | None => break Served::Stop,
                },
                // A writer that cannot write is data loss: fatal, as an on-loop commit was.
                name = next_fault(&mut faults) => {
                    let error = lanes.take_fault().unwrap_or_else(|| StreamError::Config {
                        field: "commit lane",
                        reason: format!("{name} writer stopped"),
                    });
                    tracing::error!(lane = name, code = error.code(), "commit lane failed: {error}");
                    return Err(error);
                }
                (from, event) = next_event_any(&mut links) => (from, event),
                tape_event = next_tape(&mut tape) => {
                    match tape_event {
                        Some(TapeEvent::Rows(batch)) => self.submit_tape(&lanes, batch).await?,
                        Some(TapeEvent::View(view)) => {
                            self.tape_views.insert(view.key, *view);
                            let views: Vec<&TapeView> = self.tape_views.values().collect();
                            self.tape_view = crate::tape::merge_views(&views);
                        }
                        Some(TapeEvent::Vi(units)) => submit_units(lanes.vi.as_ref(), units).await?,
                        Some(TapeEvent::ViView(view)) => self.vi_view = Some(view),
                        Some(TapeEvent::Ranks(units)) => {
                            submit_units(lanes.ranks.as_ref(), units).await?;
                        }
                        Some(TapeEvent::RanksView(view)) => self.rank_view = Some(view),
                        Some(TapeEvent::SectorIndexes(units)) => {
                            submit_units(lanes.sector_indexes.as_ref(), units).await?;
                        }
                        Some(TapeEvent::SectorIndexesView(view)) => {
                            self.sector_index_view = Some(view);
                        }
                        Some(TapeEvent::InvestorIntraday(units)) => {
                            submit_units(lanes.investors.as_ref(), units).await?;
                        }
                        Some(TapeEvent::InvestorIntradayView(view)) => {
                            self.investor_view = Some(view);
                        }
                        // The tape ended: its session is over, or it failed.
                        None => {
                            if let Some(ended) = tape.take() {
                                match ended.handle.await {
                                    Ok(Ok(())) => {}
                                    Ok(Err(error)) => {
                                        tracing::error!(
                                            code = error.code(),
                                            "REST tape ended: {error}"
                                        );
                                        self.fault = Some(format!("tape: {}", error.code()));
                                    }
                                    Err(_) => {
                                        self.fault = Some("tape: task did not finish".to_string());
                                    }
                                }
                            }
                        }
                    }
                    continue;
                }
                index = retry_any(&retry_at) => {
                    retry_at[index] = None;
                    self.session_failed = retry_at.iter().any(Option::is_some);
                    links[index] = Some(self.connect(index, groups[index].clone())?);
                    continue;
                }
                _ = poll.tick() => {
                    let now = wall_clock_ns()?;
                    if now >= window.end_ns {
                        break Served::WindowEnded;
                    }
                    self.refresh_demand(now);
                    self.refresh_ui(now);
                    self.refresh_interest();
                    self.check_live().await;
                    let update = self.allocate(&mut hot, now)?;
                    pipeline.set_book_symbols(hot.book_symbols());
                    groups = self.send_split(&links, &update.targets, groups);
                    if let Some(tape) = &tape {
                        match &tape.plan_second {
                            Some(second) => {
                                let _ = tape.plan.send(crate::tape::targets_of_key(
                                    &self.tape_targets,
                                    0,
                                    2,
                                ));
                                let _ = second.send(crate::tape::targets_of_key(
                                    &self.tape_targets,
                                    1,
                                    2,
                                ));
                            }
                            None => {
                                let _ = tape.plan.send(self.tape_targets.clone());
                            }
                        }
                        let _ = tape.vi_plan.send(self.vi_targets.clone());
                        let _ = tape.investor_plan.send(self.investor_targets.clone());
                    }
                    pipeline.on_idle(now)?;
                    self.note_wire(&links, &pipeline, now);
                    self.sync_lanes(&lanes, &base);
                    self.publish(false)?;
                    continue;
                }
                _ = gc_tick.tick() => {
                    self.start_gc(market, window.date_iso(), "in-session");
                    continue;
                }
                _ = report.tick() => {
                    let counters = pipeline.counters();
                    tracing::info!(
                        market = market.code(),
                        frames = counters.frames,
                        records = counters.records,
                        bars_finalized = counters.bars_finalized,
                        rows_committed = lane_rows(lanes.socket.as_ref(), SLOT_BARS),
                        quote_rows_committed = lane_rows(lanes.quotes.as_ref(), SLOT_BARS),
                        control_rejected = counters.control_rejected,
                        held = self.wire.held,
                        pending = self.wire.pending,
                        "stock-stream heartbeat"
                    );
                    continue;
                }
            };
            let now = wall_clock_ns()?;
            let (from, event) = event;
            match event {
                // The session task ended: a refused approval, or a transport it
                // gave up on. The window stays open and the session is retried;
                // another key's session keeps serving its own targets meanwhile.
                None => {
                    // The socket is gone: its intervals end here, and the
                    // retried session opens new ones (a gap is never merged).
                    // The other key's session keeps its own.
                    coverage.socket_ended(from, now);
                    coverage_closed = true;
                    if let Some(ended) = links[from].take()
                        && let Err(error) = ended.close().await
                    {
                        tracing::error!(
                            code = error.code(),
                            session = from,
                            "kis session ended: {error}"
                        );
                        self.fault = Some(format!("session {from}: {}", error.code()));
                    }
                    self.session_failed = true;
                    retry_at[from] = Some(tokio::time::Instant::now() + SESSION_RETRY);
                }
                Some(SessionEvent::Frame(frame)) => {
                    // Refusals are acted on from the session's acknowledgement,
                    // which knows which request was answered.
                    // A TR's liveness proves only the session whose frame
                    // moved it (module doc of `crate::coverage`).
                    let before: Vec<(&'static str, i64)> = pipeline.tr_alive_through().collect();
                    let _ = pipeline.on_frame(frame.as_str(), now)?;
                    self.forward_prints(market, &pipeline);
                    let mut newest: Option<i64> = None;
                    for (tr, alive) in pipeline.tr_alive_through() {
                        if !before.contains(&(tr, alive)) {
                            coverage.print_seen(from, tr, alive);
                            newest = newest.max(Some(alive));
                        }
                    }
                    if let Some(mark) = self.socket_marks.get_mut(from) {
                        mark.0 = mark.0.max(newest);
                        mark.1 = Some(now);
                    }
                }
                Some(SessionEvent::Acknowledged {
                    action,
                    subscription,
                    accepted,
                    msg_cd,
                }) => {
                    if !accepted {
                        tracing::error!(
                            tr_id = %subscription.tr_id,
                            tr_key = %subscription.tr_key,
                            action = action.tr_type(),
                            msg_cd = msg_cd.as_deref().unwrap_or("<absent>"),
                            "KIS refused a request"
                        );
                    }
                    if accepted && let Some(owner) = hot.owner_of(&subscription) {
                        let owner = owner.as_str().to_owned();
                        if action == SubscribeAction::Subscribe {
                            coverage.subscribed(from, &owner, &subscription.tr_id, now);
                        } else {
                            coverage.unsubscribed(from, &owner, &subscription.tr_id, now);
                            coverage_closed = true;
                        }
                    }
                    if action == SubscribeAction::Subscribe && !accepted {
                        hot.hold_refused(&subscription, now.saturating_add(REFUSAL_HOLD_NS));
                        let update = self.allocate(&mut hot, now)?;
                        pipeline.set_book_symbols(hot.book_symbols());
                        groups = self.send_split(&links, &update.targets, groups);
                    }
                }
                Some(SessionEvent::Disconnected { .. } | SessionEvent::Reconnecting { .. }) => {
                    coverage.socket_ended(from, now);
                    coverage_closed = true;
                    pipeline.on_idle(now)?;
                }
                Some(SessionEvent::Idle) => pipeline.on_idle(now)?,
                Some(SessionEvent::Heartbeat) => pipeline.on_transport_keepalive(now)?,
                Some(SessionEvent::Connected | SessionEvent::Requested { .. }) => {}
            }
            // Handed over, not committed here (`crate::commit_lane`); the poll tick publishes.
            self.submit_socket(&mut pipeline, &lanes, now, false)
                .await?;
            if let Some(lane) = &lanes.socket
                && coverage_due(coverage_last_ns, now, coverage_closed)
            {
                lane.send(SocketJob::Coverage {
                    rows: coverage.rows(now),
                    buckets: pipeline.bucket_count(),
                    now_ns: now,
                })
                .await?;
                coverage_last_ns = Some(now);
                coverage_closed = false;
            }
            self.note_wire(&links, &pipeline, now);
        };

        // The tape's last rows first, then the socket's.
        if let Some(ended) = tape.take() {
            let _ = ended.shutdown.send(true);
            let TapeLink {
                mut events, handle, ..
            } = ended;
            while let Some(event) = events.recv().await {
                match event {
                    TapeEvent::Rows(batch) => self.submit_tape(&lanes, batch).await?,
                    TapeEvent::Vi(units) => submit_units(lanes.vi.as_ref(), units).await?,
                    TapeEvent::Ranks(units) => submit_units(lanes.ranks.as_ref(), units).await?,
                    TapeEvent::SectorIndexes(units) => {
                        submit_units(lanes.sector_indexes.as_ref(), units).await?;
                    }
                    TapeEvent::InvestorIntraday(units) => {
                        submit_units(lanes.investors.as_ref(), units).await?;
                    }
                    TapeEvent::View(_)
                    | TapeEvent::ViView(_)
                    | TapeEvent::RanksView(_)
                    | TapeEvent::SectorIndexesView(_)
                    | TapeEvent::InvestorIntradayView(_) => {}
                }
            }
            if let Ok(Err(error)) = handle.await {
                tracing::error!(code = error.code(), "REST tape ended: {error}");
            }
        }
        // The window is over or a stop arrived: close the socket, then close
        // the open second and write what is held, so the tail of the session
        // is not lost with the process.
        for (index, link) in links.iter_mut().enumerate() {
            if let Some(link) = link.take()
                && let Err(error) = link.close().await
            {
                tracing::error!(
                    code = error.code(),
                    session = index,
                    "kis session ended: {error}"
                );
            }
        }
        let now = wall_clock_ns()?;
        pipeline.close_bars_until(now, now)?;
        self.submit_socket(&mut pipeline, &lanes, now, true).await?;
        coverage.all_ended(now);
        if let Some(lane) = &lanes.socket {
            lane.send(SocketJob::Coverage {
                rows: coverage.rows(now),
                buckets: pipeline.bucket_count(),
                now_ns: now,
            })
            .await?;
        }
        // Every lane commits everything it was handed and is joined before the market goes back
        // to the held lane: a stop loses no rows, and a writer failure stays fatal.
        let closed = tokio::task::block_in_place(|| lanes.close());
        self.sync_lanes(&lanes, &base);
        closed?;
        // Every commit of the window is done: the market goes back to the held lane, which
        // calls on its own client again.
        if let Some(link) = &self.held_lane {
            link.input.send_modify(|input| input.window_api = None);
        }
        drop(lane_claim);
        // A window that ended gets its close pass and, once every grace has
        // run out, its last one — both started from `run`'s idle loop when no
        // pass is running, never awaited (module doc, "Lake gc"). A stop is
        // `run`'s to handle.
        if matches!(outcome, Served::WindowEnded) && self.gc_root().is_some() {
            let closed = wall_clock_ns()?;
            for (due_ns, stage) in [
                (closed, "session-close"),
                (
                    closed.saturating_add(lake_gc::POST_SESSION_GC_DELAY_NS),
                    "post-session",
                ),
            ] {
                self.gc_pending.push(PendingGc {
                    market,
                    date: window.date_iso(),
                    due_ns,
                    stage,
                });
            }
        }
        tracing::info!(
            market = market.code(),
            date = %window.date_iso(),
            rows_committed = self.rows_committed.saturating_sub(base.rows),
            quote_rows_committed = self.quote_rows_committed.saturating_sub(base.quotes),
            "session window closed"
        );
        self.tell_ws_held(market, Vec::new());
        self.session = None;
        self.hot_view = None;
        self.tape_view = None;
        self.tape_views.clear();
        self.tape_targets = Vec::new();
        self.placements = Vec::new();
        self.vi_view = None;
        self.vi_targets = ViTargets::default();
        self.investor_targets = Vec::new();
        self.investor_view = None;
        self.capacity_breach = false;
        self.session_failed = false;
        self.wire = WireView::default();
        self.session_wires = Vec::new();
        self.socket_marks = Vec::new();
        self.feeds = Vec::new();
        self.writers = Vec::new();
        self.unplaced = 0;
        self.feed_stale = false;
        Ok(outcome)
    }

    /// `targets` placed on the sessions (`hot::split_targets`, the provider's cap each), keeping
    /// each instrument on the session `previous` had it on; what no session had room for is counted
    /// in health and logged, never sent.
    fn split(
        &mut self,
        targets: &[Subscription],
        previous: &[Vec<Subscription>],
    ) -> Vec<Vec<Subscription>> {
        let (groups, unplaced) = crate::hot::split_targets(
            targets,
            self.credentials.len(),
            KIS_WS_SUBSCRIPTION_CAP_DEFAULT,
            previous,
        );
        if !unplaced.is_empty() && unplaced.len() != self.unplaced {
            tracing::error!(
                unplaced = unplaced.len(),
                "HOT targets no session had room for (uneven feeds per instrument); not sent"
            );
        }
        self.unplaced = unplaced.len();
        groups
    }

    /// Splits `targets` again and tells every session whose share changed.
    fn send_split(
        &mut self,
        links: &[Option<Link>],
        targets: &[Subscription],
        previous: Vec<Vec<Subscription>>,
    ) -> Vec<Vec<Subscription>> {
        let groups = self.split(targets, &previous);
        for (index, group) in groups.iter().enumerate() {
            if previous.get(index) != Some(group)
                && let Some(Some(link)) = links.get(index)
            {
                let _ = link.targets.send(group.clone());
            }
        }
        groups
    }
}

async fn next_event(link: &mut Option<Link>) -> Option<SessionEvent> {
    match link {
        Some(link) => link.events.recv().await,
        None => std::future::pending().await,
    }
}

async fn retry(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// The next event of any session (one or two keys, SB-42), with the index of the session it came
/// from; never ready while no session is open.
async fn next_event_any(links: &mut [Option<Link>]) -> (usize, Option<SessionEvent>) {
    match links {
        [only] => (0, next_event(only).await),
        [first, second] => tokio::select! {
            event = next_event(first) => (0, event),
            event = next_event(second) => (1, event),
        },
        _ => std::future::pending().await,
    }
}

/// The session whose retry falls due first; never ready while none is scheduled.
async fn retry_any(at: &[Option<tokio::time::Instant>]) -> usize {
    match at {
        [only] => {
            retry(*only).await;
            0
        }
        [first, second] => tokio::select! {
            () = retry(*first) => 0,
            () = retry(*second) => 1,
        },
        _ => std::future::pending().await,
    }
}

/// Module doc, "Tiers", counted by distinct wire ticker: with a tape, its own
/// tally plus the demands without a wire identity; without one, the socket's
/// subscriptions and everything else unfed.
pub fn tier_view(demands: &[DemandLine], tape: Option<&TapeView>) -> Option<TierView> {
    fn distinct(mut ids: Vec<&str>) -> Vec<&str> {
        ids.sort_unstable();
        ids.dedup();
        ids
    }
    let unsupported = distinct(
        demands
            .iter()
            .filter(|line| line.wire.is_none())
            .map(|line| line.instrument_id.as_str())
            .collect(),
    )
    .len();
    Some(match tape {
        Some(tape) => TierView {
            ws: tape.ws,
            rest: tape.rest,
            unfed: tape.unfed + unsupported,
        },
        None => {
            let subscribed = distinct(
                demands
                    .iter()
                    .filter(|line| line.status == "SUBSCRIBED")
                    .filter_map(|line| line.wire.as_deref())
                    .collect(),
            );
            let mut others = distinct(
                demands
                    .iter()
                    .filter(|line| line.status != "SUBSCRIBED")
                    .filter_map(|line| line.wire.as_deref())
                    .collect(),
            );
            others.retain(|wire| !subscribed.contains(wire));
            TierView {
                ws: subscribed.len(),
                rest: 0,
                unfed: others.len() + unsupported,
            }
        }
    })
}

/// The collector's HOT config of `market` (`quotes` = `--quotes`).
///
/// The book for held names only (FIX-1021 §2-5, `crate::hot` "The book is for held names"):
/// every other name's top of book is its trade feed's, one wire unit a name — 40 subscriptions ×
/// 2 keys carry up to 80 names. No `H0NXCNT0`: the pipeline counts NXT prints and uses them for
/// nothing (`pipeline` § "NXT is observed, not merged"). No `R` day-market feed: no prints inside
/// the session window (`HotConfig::include_day_market`).
pub fn collector_hot_config(
    market: MarketId,
    quotes: bool,
    us_venues: &BTreeMap<String, UsVenue>,
) -> HotConfig {
    let book = if quotes {
        BookFeed::Held
    } else {
        BookFeed::Off
    };
    match market {
        MarketId::Kr => HotConfig {
            book,
            include_nxt: false,
            ..HotConfig::kr()
        },
        MarketId::Us => HotConfig {
            book,
            include_day_market: false,
            ..HotConfig::us(us_venues.clone())
        },
    }
}

/// The tape's targets after one allocation: every supported demand once, in
/// the allocator's own order — rank, urgency with the socket's holder credited
/// its [`HOT_URGENCY_HYSTERESIS`] as the allocator credits it, the claim's
/// FIFO — so the instruments nearest their trigger in ATR are polled first
/// and the tape's head is the socket's order (HOT proximity A-1 5); `ws_held`
/// = the socket carries it. A US ticker without a known venue has no minute
/// chart key and is left out (the HOT set already reports it unsupported).
pub fn tape_targets(hot: &HotSet, demands: &[Demand], update: &HotUpdate) -> Vec<TapeTarget> {
    let granted: std::collections::BTreeSet<&str> = update
        .allocation
        .subscribed
        .iter()
        .map(|subscription| subscription.instrument_id.as_str())
        .collect();
    let mut order: Vec<(u8, u64, i64, &str)> = demands
        .iter()
        .map(|demand| {
            let held = granted.contains(demand.instrument_id.as_str());
            (
                demand.reason.rank(),
                if held && demand.urgency != stock_feed::alloc::NO_URGENCY {
                    demand.urgency.saturating_sub(HOT_URGENCY_HYSTERESIS)
                } else {
                    demand.urgency
                },
                demand.requested_at_ns,
                demand.instrument_id.as_str(),
            )
        })
        .collect();
    order.sort();
    let unsupported: std::collections::BTreeSet<&str> = update
        .unsupported
        .iter()
        .map(|unsupported| unsupported.instrument_id.as_str())
        .collect();
    let mut targets: Vec<TapeTarget> = Vec::new();
    for (_, _, _, ticker) in order {
        if unsupported.contains(ticker)
            || targets.iter().any(|target| target.instrument_id == ticker)
        {
            continue;
        }
        let us_venue = hot.us_venue(ticker);
        if hot.market() == MarketId::Us && us_venue.is_none() {
            continue;
        }
        // Every claim of it an `OBSERVING` candidate's, or the desk's (a listed or searched name,
        // `ui_demand.v2`): no boundary book (`TapeTarget::book_due`) — nothing is sized on it.
        let observing_only = demands
            .iter()
            .filter(|demand| demand.instrument_id.as_str() == ticker)
            .all(|demand| {
                matches!(
                    demand.reason,
                    DemandReason::OnDemandUi | DemandReason::SetupWatch
                ) || (demand.reason == DemandReason::EntryNearCandidate
                    && crate::hot_demand::urgency_tier(demand.urgency)
                        == Some(crate::hot_demand::PRIORITY_OBSERVING))
            });
        // A lot held or an order working on it: the extended phases poll it first, and in KR its
        // NXT minutes too — the extended-session stop's input (`crate::nxt`, de 2026-10-14; the
        // same depth in both markets, lead 6e 2026-10-14).
        let held_due = demands.iter().any(|demand| {
            demand.instrument_id.as_str() == ticker
                && matches!(
                    demand.reason,
                    DemandReason::OpenPosition | DemandReason::PendingOrder
                )
        });
        // FIX-1025 D3: a lot on it wants out — its book every regular cycle (`TapeTarget::exit_due`).
        let exit_due = demands.iter().any(|demand| {
            demand.instrument_id.as_str() == ticker
                && demand.reason == DemandReason::OpenPosition
                && crate::hot_demand::urgency_tier(demand.urgency)
                    == Some(crate::hot_demand::PRIORITY_EXIT_PENDING)
        });
        targets.push(TapeTarget {
            instrument_id: ticker.to_string(),
            us_venue,
            ws_held: granted.contains(ticker),
            book_due: !observing_only,
            held_due,
            exit_due,
            pre_open_due: false,
        });
    }
    targets
}

/// The tape's targets without the desk's claims, and the desk tickers the
/// socket granted (module doc, "The desk"): the runner's REST tape follows
/// the runner's (and the operator's) demand only — a desk claim is the live
/// view's to fetch — while an instrument the runner also demands stays on the
/// tape through its own claim. `desk` indexes `demands`.
pub fn runner_tape_targets(
    hot: &HotSet,
    demands: &[Demand],
    desk: &[usize],
    update: &HotUpdate,
) -> (Vec<TapeTarget>, Vec<String>) {
    let tape_demands: Vec<Demand> = demands
        .iter()
        .enumerate()
        .filter(|(i, _)| !desk.contains(i))
        .map(|(_, demand)| demand.clone())
        .collect();
    let mut held: Vec<String> = desk
        .iter()
        .filter_map(|i| demands.get(*i))
        .map(|demand| demand.instrument_id.as_str().to_string())
        .filter(|ticker| {
            update
                .allocation
                .subscribed
                .iter()
                .any(|s| s.instrument_id.as_str() == ticker)
        })
        .collect();
    held.sort();
    held.dedup();
    (tape_targets(hot, &tape_demands, update), held)
}

/// The writers one REST tape batch goes through (`crate::tape`): the
/// regular minutes' ([`TAPE_DATASET`]), the extended-session minutes'
/// ([`TAPE_EXT_DATASET`]), what the tape received (`bars_rest_coverage`) and
/// the session's one quote writer. `None` = no lake.
pub struct TapeWriters<'a> {
    /// Regular-session minute bars.
    pub bars: Option<&'a mut LakeWriter>,
    /// Extended-session minute bars.
    pub ext_bars: Option<&'a mut LakeWriter>,
    /// KR NXT pre-/after-market minute bars (`crate::nxt::NXT_DATASET`).
    pub nxt_bars: Option<&'a mut LakeWriter>,
    /// What the tape received (`crate::rest_coverage`), committed after the bars.
    pub coverage: Option<&'a mut RestCoverageWriter>,
    /// REST books.
    pub quotes: Option<&'a mut QuoteWriter>,
}

/// What [`commit_tape_batch`] committed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TapeCommitted {
    /// Regular-session minute bars.
    pub bars: u64,
    /// Extended-session minute bars.
    pub ext_bars: u64,
    /// KR NXT pre-/after-market minute bars.
    pub nxt_bars: u64,
    /// Coverage statements appended (`bars_rest_coverage`).
    pub coverage: u64,
    /// REST books.
    pub books: u64,
}

/// Commits one REST tape batch (`crate::tape`): regular and extended-session
/// bars into the tape's datasets, then what the tape received
/// (`bars_rest_coverage`, after the bars it vouches for — never ahead of them),
/// then books through the session's one quote writer. Returns the rows
/// committed; a dry run writes and counts nothing.
///
/// # Errors
///
/// The writers'.
pub fn commit_tape_batch(
    writers: TapeWriters<'_>,
    dry_run: bool,
    batch: &crate::tape::TapeBatch,
) -> Result<TapeCommitted, StreamError> {
    let mut committed = TapeCommitted::default();
    for (writer, units, count, what) in [
        (
            writers.bars,
            &batch.bars,
            &mut committed.bars,
            "REST minute bars",
        ),
        (
            writers.ext_bars,
            &batch.ext_bars,
            &mut committed.ext_bars,
            "REST extended-session minute bars",
        ),
        (
            writers.nxt_bars,
            &batch.nxt_bars,
            &mut committed.nxt_bars,
            "REST NXT minute bars",
        ),
    ] {
        match writer {
            Some(writer) if !dry_run => {
                for unit in units {
                    tokio::task::block_in_place(|| writer.commit(unit))?;
                    *count += unit.rows() as u64;
                }
            }
            _ if !units.is_empty() => {
                let rows: usize = units.iter().map(CommitUnit::rows).sum();
                tracing::info!(rows, what, "dry-run: not committed");
            }
            _ => {}
        }
    }
    match writers.coverage {
        Some(writer) if !dry_run => {
            for unit in &batch.coverage {
                committed.coverage += tokio::task::block_in_place(|| writer.commit(unit))?;
            }
        }
        _ if !batch.coverage.is_empty() => {
            tracing::info!(
                statements = batch.coverage.len(),
                what = "REST tape coverage",
                "dry-run: not committed"
            );
        }
        _ => {}
    }
    if !batch.open_auction.is_empty() {
        // The tape lane commits them (`commit_lane::TapeWriter`); this path has no writer.
        tracing::info!(
            rows = batch
                .open_auction
                .iter()
                .map(|unit| unit.rows())
                .sum::<usize>(),
            what = "open auction expected prices",
            "no writer on this path: not committed"
        );
    }
    if let Some(writer) = writers.quotes
        && !dry_run
    {
        for unit in &batch.quotes {
            tokio::task::block_in_place(|| writer.commit(unit))?;
            committed.books += unit.rows() as u64;
        }
    }
    Ok(committed)
}

/// Commits the due bar units, or reports what a dry run would have written.
///
/// A lake failure propagates: a writer that cannot write is data loss, not a
/// gap, and continuing would accumulate a session's bars in memory behind a
/// broken destination.
///
/// # Errors
///
/// The writer's.
pub fn commit_bars(
    pipeline: &mut Pipeline,
    writer: Option<&mut LakeWriter>,
    dry_run: bool,
    units: &[CommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                let rows = unit.rows();
                // fsync-bound; kept off the reactor thread.
                tokio::task::block_in_place(|| writer.commit(unit))?;
                pipeline.record_commit(rows);
            }
        }
        _ => {
            let rows: usize = units.iter().map(CommitUnit::rows).sum();
            tracing::info!(rows, units = units.len(), "dry-run: bars not committed");
        }
    }
    Ok(())
}

/// [`commit_bars`] for the end-of-second books.
///
/// # Errors
///
/// The writer's.
pub fn commit_quotes(
    pipeline: &mut Pipeline,
    writer: Option<&mut QuoteWriter>,
    dry_run: bool,
    units: &[QuoteCommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                let rows = unit.rows();
                // fsync-bound; kept off the reactor thread.
                tokio::task::block_in_place(|| writer.commit(unit))?;
                pipeline.record_quote_commit(rows);
            }
        }
        _ => {
            let rows: usize = units.iter().map(QuoteCommitUnit::rows).sum();
            tracing::info!(
                rows,
                units = units.len(),
                "dry-run: quote rows not committed"
            );
        }
    }
    Ok(())
}

/// Commits the large-print units through the quote writer's large-print writer
/// (`crate::large_prints`, DESK-1018 §5.2); a dry run or a run without a lake writes nothing and
/// says so.
///
/// # Errors
///
/// The writer's.
pub fn commit_large_prints(
    writer: Option<&mut QuoteWriter>,
    dry_run: bool,
    units: &[crate::large_prints::LargePrintCommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                tokio::task::block_in_place(|| writer.large_mut().commit(unit))?;
            }
        }
        _ => {
            let rows: usize = units.iter().map(|unit| unit.rows.len()).sum();
            tracing::info!(
                rows,
                units = units.len(),
                "dry-run: large print rows not committed"
            );
        }
    }
    Ok(())
}

/// Commits the closed trade-flow units through the quote writer's flow writer (`crate::flow`,
/// SB-64); a dry run or a run without a lake writes nothing and says so.
///
/// # Errors
///
/// The writer's.
pub fn commit_flow(
    writer: Option<&mut QuoteWriter>,
    dry_run: bool,
    units: &[crate::flow::FlowCommitUnit],
) -> Result<(), StreamError> {
    if units.is_empty() {
        return Ok(());
    }
    match (writer, dry_run) {
        (Some(writer), false) => {
            for unit in units {
                tokio::task::block_in_place(|| writer.flow_mut().commit(unit))?;
            }
        }
        _ => {
            let rows: usize = units.iter().map(|unit| unit.rows.len()).sum();
            tracing::info!(
                rows,
                units = units.len(),
                "dry-run: trade flow rows not committed"
            );
        }
    }
    Ok(())
}

/// Runs the supervised collector until `STOP`, `DRAIN` or end of input.
///
/// # Errors
///
/// A refused configuration before anything connects, a lake write failure, or
/// a snapshot that cannot be written. A websocket failure is not an error
/// here: it is retried inside the window and published.
pub async fn run(options: CollectorOptions) -> Result<(), StreamError> {
    if options.markets.is_empty() {
        return Err(StreamError::Config {
            field: "--market",
            reason: "names no market".to_string(),
        });
    }
    let env_file = EnvFile::read(&options.env_file)?;
    // One key, or two with `KIS_QUOTE_2_*` (SB-42); the file itself is dropped right after.
    let credentials = StreamCredentials::all_from_env_file(&env_file)?;
    drop(env_file);
    let session_keys: Vec<(&'static str, String)> = credentials
        .iter()
        .map(|key| {
            (
                key.namespace().code(),
                crate::rest::fingerprint(key.app_key(), key.app_secret()),
            )
        })
        .collect();
    let boot = std::fs::read(&options.calendar).map_err(|error| StreamError::Config {
        field: "--calendar",
        reason: format!("{}: {error}", options.calendar.display()),
    })?;
    let (kr, us) = schedule::calendars_from_boot(&boot)?;
    for symbol in &options.symbols {
        // Refused at boot rather than at the first window: a typo in the
        // operator's list must not wait for the open to surface.
        wire_instrument(symbol, None)?;
    }
    tracing::info!(
        keys = ?session_keys,
        env = credentials[0].env().code(),
        markets = ?options.markets.iter().map(|m| m.code()).collect::<Vec<_>>(),
        dry_run = options.dry_run,
        "stock-stream supervised boot"
    );
    if options.rest_tape.is_some() && options.tape_keys > credentials.len() {
        tracing::warn!(
            asked = options.tape_keys,
            keys = credentials.len(),
            "--tape-keys asks for more tapes than the env file holds quote keys: one tape, on the first key"
        );
    }
    let mut control = control_channel();
    let started_at_ns = wall_clock_ns()?;
    let live = match &options.live {
        Some(rest) => {
            // The desk's watch on the last key: with two, off the REST tape's budget (SB-42).
            let api = KisRest::new(&credentials[credentials.len() - 1], rest)?;
            let config = LiveConfig {
                state_dir: options.state_dir.clone(),
                markets: options.markets.clone(),
                us_venues: options.us_venues.clone(),
                calendars: LiveCalendars {
                    kr: Some(kr.clone()),
                    us: Some(us.clone()),
                },
            };
            let (inputs, inputs_rx) = mpsc::channel(256);
            let (view_tx, view) = watch::channel(LiveView::default());
            let (shutdown, shutdown_rx) = watch::channel(false);
            let handle = tokio::spawn(crate::live::watch::run(
                api,
                config,
                inputs_rx,
                view_tx,
                shutdown_rx,
            ));
            tracing::info!(rate = rest.rate_per_sec, "live view watch started");
            Some(LiveLink {
                inputs,
                view,
                shutdown,
                handle: Some(handle),
                fault: None,
            })
        }
        None => None,
    };
    let sweep = match &options.sweep {
        Some(sweep) => {
            // The desk's sweep on the last key, beside the live watch: with two keys it stays off the
            // REST tape's budget (SB-42); with one it is that key, as before.
            let api = KisRest::new(&credentials[credentials.len() - 1], &sweep.rest)?;
            let config = SweepConfig {
                state_dir: options.state_dir.clone(),
                markets: options.markets.clone(),
                us_venues: options.us_venues.clone(),
                calendars: LiveCalendars {
                    kr: Some(kr.clone()),
                    us: Some(us.clone()),
                },
                quiet: sweep.quiet.clone(),
            };
            let (view_tx, view) = watch::channel(SweepView::default());
            let (shutdown, shutdown_rx) = watch::channel(false);
            let handle = tokio::spawn(crate::live::sweep::run(api, config, view_tx, shutdown_rx));
            tracing::info!(
                rate = sweep.rest.rate_per_sec,
                quiet = sweep.quiet.len(),
                "map sweep started"
            );
            Some(SweepLink {
                view,
                shutdown,
                handle: Some(handle),
                fault: None,
            })
        }
        None => None,
    };
    // The held lane (`crate::held_lane`), with the REST tape: its own client on the first key
    // between windows, the open window's tape client within one.
    let held_lane = match &options.rest_tape {
        Some(rest) => {
            let own_api = SharedRest::new(KisRest::new(&credentials[0], rest)?);
            let gates = LaneGates::default();
            let config = HeldLaneConfig {
                markets: options.markets.clone(),
                lake_root: options.lake_root.clone(),
                dry_run: options.dry_run,
                kr: kr.clone(),
                us: us.clone(),
            };
            let (input, input_rx) = watch::channel(HeldLaneInput::default());
            let (view_tx, view) = watch::channel(HeldLaneView::default());
            let (shutdown, shutdown_rx) = watch::channel(false);
            let handle = tokio::spawn(crate::held_lane::run(
                config,
                gates.clone(),
                own_api,
                input_rx,
                view_tx,
                shutdown_rx,
            ));
            tracing::info!(rate = rest.rate_per_sec, "held lane started");
            Some(HeldLaneLink {
                input,
                view,
                gates,
                shutdown,
                handle: Some(handle),
                fault: None,
            })
        }
        None => None,
    };
    let mut collector = Collector {
        options,
        credentials,
        session_keys,
        session_wires: Vec::new(),
        unplaced: 0,
        kr,
        us,
        started_at_ns,
        lifecycle: "STARTING",
        plan: Plan::default(),
        demand: None,
        demand_view: DemandView::default(),
        session: None,
        hot_view: None,
        wire: WireView::default(),
        feed_stale: false,
        capacity_breach: false,
        session_failed: false,
        rows_committed: 0,
        quote_rows_committed: 0,
        tape_rows_committed: 0,
        tape_ext_rows_committed: 0,
        tape_quote_rows_committed: 0,
        tape_targets: Vec::new(),
        tape_view: None,
        tape_views: BTreeMap::new(),
        vi_targets: ViTargets::default(),
        vi_view: None,
        placements: Vec::new(),
        rank_view: None,
        rank_rows_committed: 0,
        sector_index_view: None,
        sector_index_rows_committed: 0,
        investor_targets: Vec::new(),
        investor_view: None,
        investor_rows_committed: 0,
        interest_kr: Vec::new(),
        investor_interest: None,
        vi_rows_committed: 0,
        fault: None,
        printed: None,
        live,
        live_followed: None,
        sweep,
        held_lane,
        ui: Vec::new(),
        ui_ws: BTreeMap::new(),
        ui_forwarded: BTreeMap::new(),
        ui_book_forwarded: BTreeMap::new(),
        ui_forwarded_at: None,
        gc_pending: Vec::new(),
        gc_task: None,
        gc_cancel: Arc::new(AtomicBool::new(false)),
        socket_marks: Vec::new(),
        feeds: Vec::new(),
        writers: Vec::new(),
    };
    loop {
        let now = wall_clock_ns()?;
        collector.replan(now)?;
        collector.refresh_demand(now);
        if let Some(window) = collector.plan.active.clone() {
            if let Some(overlap) = &collector.plan.overlapping {
                tracing::error!(
                    served = window.market.code(),
                    not_served = overlap.market.code(),
                    "two market windows overlap; the one that began first is served"
                );
            }
            collector.publish(false)?;
            match collector.serve(window, &mut control).await? {
                Served::Stop => break,
                Served::WindowEnded => continue,
            }
        }
        collector.check_live().await;
        collector.start_due_gc()?;
        collector.publish(false)?;
        let mut wait = collector.plan.next.as_ref().map_or(IDLE_RECHECK, |next| {
            let until = u64::try_from(next.start_ns.saturating_sub(now)).unwrap_or(0);
            Duration::from_nanos(until).min(IDLE_RECHECK)
        });
        if collector.live.is_some() || collector.sweep.is_some() || collector.held_lane.is_some() {
            // The live view's standing reaches the snapshot between windows too.
            wait = wait.min(LIVE_PUBLISH_IDLE);
        }
        tokio::select! {
            request = control.recv() => match request {
                Some(Control::Health) => collector.publish(true)?,
                Some(Control::Stop | Control::Closed) | None => break,
            },
            () = tokio::time::sleep(wait) => {}
        }
    }
    collector.lifecycle = "DRAINING";
    collector.publish(false)?;
    collector.stop_gc().await;
    if let Some(mut link) = collector.sweep.take() {
        let _ = link.shutdown.send(true);
        if let Some(handle) = link.handle.take() {
            // A cycle in flight finishes its call; bounded so it cannot hold the stop.
            let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
        }
    }
    if let Some(mut link) = collector.held_lane.take() {
        let _ = link.shutdown.send(true);
        if let Some(handle) = link.handle.take() {
            // A cycle in flight stops at its next claim check and commits what it holds;
            // bounded so it cannot hold the stop.
            let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
        }
    }
    if let Some(mut link) = collector.live.take() {
        let _ = link.shutdown.send(true);
        if let Some(handle) = link.handle.take() {
            // Marks the watched rows idle; bounded so a stuck call cannot hold
            // the stop.
            let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;
        }
    }
    collector.lifecycle = "STOPPED";
    collector.publish(true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FIX-1021 §2-5 over the collector's own config: with `--quotes` the ten-level book is
    /// subscribed for a held name only — a working order and a candidate take the trade feed
    /// alone — and a candidate beyond one ATR of its line has no feed yet stays on the REST tape
    /// (`ws_held = false`), its standing `REST_ONLY` in the allocation.
    #[test]
    fn the_collector_subscribes_the_book_for_held_names_only() {
        let config = collector_hot_config(MarketId::Kr, true, &BTreeMap::new());
        let mut hot = HotSet::new(config, 80, 0).expect("hot set");
        let claim = |id: &str, reason: DemandReason, socket: bool| Demand {
            instrument_id: InstrumentId::new(id).expect("id"),
            reason,
            strategy_id: Some("S03S".to_owned()),
            requested_at_ns: 1,
            weight: 1,
            urgency: stock_feed::alloc::NO_URGENCY,
            socket,
        };
        let demands = [
            claim("005930", DemandReason::OpenPosition, true),
            claim("035420", DemandReason::PendingOrder, true),
            claim("000660", DemandReason::EntryNearCandidate, true),
            claim("207940", DemandReason::EntryNearCandidate, false),
        ];
        let update = hot.apply(&demands, 2).expect("allocation");
        let feeds: Vec<String> = update
            .targets
            .iter()
            .map(|feed| format!("{}:{}", feed.tr_id, feed.tr_key))
            .collect();
        assert_eq!(
            feeds,
            [
                "H0STASP0:005930",
                "H0STCNT0:000660",
                "H0STCNT0:005930",
                "H0STCNT0:035420",
            ],
            "the book for the held name only, no NXT"
        );
        assert_eq!(
            update
                .allocation
                .rest_only
                .iter()
                .map(InstrumentId::as_str)
                .collect::<Vec<_>>(),
            ["207940"]
        );
        let tape: Vec<(String, bool)> = tape_targets(&hot, &demands, &update)
            .into_iter()
            .map(|target| (target.instrument_id, target.ws_held))
            .collect();
        assert!(
            tape.contains(&("207940".to_owned(), false)),
            "REST only stays on the tape: {tape:?}"
        );
        assert!(tape.contains(&("000660".to_owned(), true)));
        let without = collector_hot_config(MarketId::Kr, false, &BTreeMap::new());
        assert_eq!(without.book, BookFeed::Off);
    }

    /// The health contract: only an idle or a streaming collector serves, and
    /// every reason intraday facts are not arriving has its own name.
    #[test]
    fn only_idle_and_streaming_are_serving_states() {
        let streaming = StateInputs {
            in_window: true,
            demand: DemandStanding::Fresh,
            wanted: 6,
            held: 6,
            ..StateInputs::default()
        };
        assert_eq!(collector_state(streaming), CollectorState::Streaming);
        for (label, inputs, expected) in [
            (
                "between sessions",
                StateInputs::default(),
                CollectorState::Idle,
            ),
            (
                "calendar blind",
                StateInputs {
                    calendar_unknown: true,
                    ..StateInputs::default()
                },
                CollectorState::CalendarUnknown,
            ),
            (
                "nothing demanded",
                StateInputs {
                    wanted: 0,
                    held: 0,
                    ..streaming
                },
                CollectorState::Idle,
            ),
            (
                "runtime silent",
                StateInputs {
                    demand: DemandStanding::Missing,
                    ..streaming
                },
                CollectorState::DemandMissing,
            ),
            (
                "runtime quiet too long",
                StateInputs {
                    demand: DemandStanding::Stale,
                    ..streaming
                },
                CollectorState::DemandStale,
            ),
            (
                "no ack yet",
                StateInputs {
                    held: 0,
                    ..streaming
                },
                CollectorState::Connecting,
            ),
            (
                "feed silent",
                StateInputs {
                    feed_stale: true,
                    ..streaming
                },
                CollectorState::FeedStale,
            ),
            (
                "position unwatched",
                StateInputs {
                    capacity_breach: true,
                    ..streaming
                },
                CollectorState::CapacityBreach,
            ),
            (
                "session failed",
                StateInputs {
                    session_failed: true,
                    ..streaming
                },
                CollectorState::SessionFailed,
            ),
        ] {
            assert_eq!(collector_state(inputs), expected, "{label}");
        }
    }

    /// 2026-10-28 06:58 KST = 17:58 EDT, the US after-market, and 15:25 KST, the KR closing
    /// call: the tracker's silence there is the market and the collector stays STREAMING; the
    /// same silence in continuous trading (15:41 EDT, 15:19 KST) is FEED_STALE.
    #[test]
    fn silence_outside_continuous_trading_is_not_a_stale_feed() {
        use CollectorState::{FeedStale, Streaming};
        let date = chrono::NaiveDate::from_ymd_opt(2026, 10, 27).expect("date");
        let at = |market: MarketId, hour: u8, minute: u8| {
            let minute =
                stock_data::calendar::session::LocalMinute::new(hour, minute).expect("minute");
            schedule::local_instant(market, date, minute).expect("instant")
        };
        let streaming = StateInputs {
            in_window: true,
            demand: DemandStanding::Fresh,
            wanted: 6,
            held: 6,
            ..StateInputs::default()
        };
        let (us, kr) = (MarketId::Us, MarketId::Kr);
        for (label, market, hour, minute, expected) in [
            ("US pre-market 08:00 EDT", us, 8, 0, Streaming),
            ("US continuous 15:41 EDT", us, 15, 41, FeedStale),
            ("US after-market 17:58 EDT", us, 17, 58, Streaming),
            ("KR continuous 10:00 KST", kr, 10, 0, FeedStale),
            ("KR continuous 15:19 KST", kr, 15, 19, FeedStale),
            ("KR closing call 15:20 KST", kr, 15, 20, Streaming),
            ("KR closing call 15:25 KST", kr, 15, 25, Streaming),
            ("KR after-market 16:30 KST", kr, 16, 30, Streaming),
        ] {
            let now_ns = at(market, hour, minute);
            let window = schedule::window_on(market, date, false).expect("window");
            assert!(window.contains(now_ns), "{label}");
            let stale = SeqState::Stale {
                since_ns: now_ns - 1,
                underlying: Box::new(SeqState::DegradedNoSequence),
            };
            let inputs = StateInputs {
                feed_stale: feed_silent(Some(&window), now_ns, &stale),
                ..streaming
            };
            assert_eq!(collector_state(inputs), expected, "{label}");
        }
        // Prints arriving, or no window served: never stale.
        let window = schedule::window_on(us, date, false).expect("window");
        let stale = SeqState::Stale {
            since_ns: at(us, 15, 40),
            underlying: Box::new(SeqState::DegradedNoSequence),
        };
        let flowing = SeqState::DegradedNoSequence;
        assert!(!feed_silent(Some(&window), at(us, 15, 41), &flowing));
        assert!(!feed_silent(None, at(us, 15, 41), &stale));
    }

    #[test]
    fn a_wire_identity_names_its_venue_or_is_refused() {
        let kr = wire_instrument("KRX:005930", None).expect("KRX id");
        assert_eq!((kr.market, kr.ticker.as_str()), (MarketId::Kr, "005930"));
        assert_eq!(
            wire_instrument("005930", None).expect("bare code").market,
            MarketId::Kr
        );
        // KRX alphanumeric short codes are KR codes too; a six-letter
        // ticker without a leading digit is not.
        for code in ["0009K0", "28513K", "00279K"] {
            let wire = wire_instrument(code, None).expect("alphanumeric KRX code");
            assert_eq!((wire.market, wire.ticker.as_str()), (MarketId::Kr, code));
        }
        assert!(wire_instrument("GOOGLE", None).is_err());
        let us = wire_instrument("NAS:aapl", None).expect("US id");
        assert_eq!(
            (us.market, us.ticker.as_str(), us.us_venue),
            (MarketId::Us, "AAPL", Some(UsVenue::Nas))
        );
        // A bare ticker is US only when the demand said so.
        assert!(wire_instrument("AAPL", None).is_err());
        assert_eq!(
            wire_instrument("AAPL", Some(MarketId::Us))
                .expect("US demand")
                .us_venue,
            None
        );
        // A market the id contradicts, and a venue that is not one.
        assert!(wire_instrument("KRX:005930", Some(MarketId::Us)).is_err());
        assert!(wire_instrument("LSE:VOD", None).is_err());
    }

    #[test]
    fn control_lines_are_the_platform_request_vocabulary() {
        assert_eq!(
            parse_control(r#"{"request":"HEALTH"}"#),
            Some(Control::Health)
        );
        assert_eq!(parse_control(r#"{"request":"DRAIN"}"#), Some(Control::Stop));
        assert_eq!(
            parse_control("{\"request\":\"STOP\"}\n"),
            Some(Control::Stop)
        );
        assert_eq!(
            parse_control(r#"{"request":"RECONCILE","request_id":"r"}"#),
            None
        );
        assert_eq!(parse_control("STOP"), None);
    }
}
