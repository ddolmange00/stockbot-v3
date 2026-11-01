//! The intraday bar lanes seeded from the lake's committed minute history —
//! the intraday counterpart of the daily backfill (`lake_daily.rs`).
//!
//! The bar store holds finalized bars in memory only, and the bar lanes
//! (`bars.rs`, "Derived lanes") fill only from the live tape. At a boot, and
//! for an instrument the tape has never carried, every declared intraday lane
//! (`OHLCV.M15`/`M30`/`H1` for S04) is empty until the tape has run one
//! interval of each: 2026-09-28 … 10-04, `no_trade_record` rows
//! `OHLCV.H1=MISSING, OHLCV.M30=MISSING` at the cutover, after an overnight
//! restart, at every boot and for symbols newly HOT — lost decisions, not a
//! rule (STRATEGY has no opening-window ban). A lane is short twice over: the
//! store's completed bars (the requirement's `warmup_bars`) and common
//! truth's sample of the derived route (the capability's quality and age —
//! `scan.rs` "Readiness"). Both are filled here.
//!
//! # What is read
//!
//! The canonical lake's `market=<M>/tf=M1/date=YYYY-MM-DD` partitions (the
//! provider minute history: `stockbot_io` `kis_minute.py`, KR
//! `kis_domestic_minute_history`, US `kis_overseas_minute`), one committed
//! generation per session, for the instruments the caller names. Only
//! sessions **dated before the boot instant's market-local date** — the first
//! date the tails read and today's journal starts at (`runner.rs`
//! `day_start`) — so a seeded interval is never one the live tape, a tail or
//! the journal can deliver again. Walking back from that date over at most
//! [`LOOKBACK_DAYS`] calendar days, the newest sessions are taken until every
//! seeded lane can reach its capacity, never more than [`MAX_SEED_SESSIONS`].
//!
//! A session's generation is used only when it was knowable as a whole day at
//! the boot instant: committed at or after the session's completion (the
//! provider writes a day only once it was received to its open — a commit
//! before the close cannot hold the whole day) and at or before the boot
//! instant, with every file verified. Any other session is skipped and
//! reported ([`SessionSkip`]), never read in part. Under `bars.v2` a row is
//! received at its own ingest clock; an instrument's day holding a row not
//! received by the boot instant is not used.
//!
//! # One minute row
//!
//! | minute | from |
//! |---|---|
//! | `occurred_at_ns` | the minute's end (`ts_ns` + 1 min; `ts_ns` labels the start) |
//! | `available_at_ns` | the row's `pit_available_at_ns` — the page's receipt |
//! | `ingested_at_ns` | `bars.v2`: the row's own; `bars.v1`: the generation's commit instant (the only one recorded) |
//! | revision, values | the row's, at the market's price scale (`source.rs` "One price scale per market") |
//! | quality | the row's label — except a KIS minute-history row (US `kis_overseas_minute`, KR `kis_domestic_minute_history` from 2026-10-26), whose quality is re-derived from its values (`stock_data::volume_basis::effective_bar_quality`: the prices' — `HEALTHY` with a turnover inside the bar or none, `DEGRADED` only for one that contradicts it), so a row published before 2026-10-05 under the blanket `DEGRADED` and one published after read alike, and a KR 09:00 minute without its turnover keeps its prices |
//!
//! Of each minute the highest revision is read. An instrument's day with a
//! row that is not a completed-bar observation (a quality other than
//! `HEALTHY`/`DEGRADED`), breaks the PIT-4 order, is malformed, or is dated
//! outside its partition is **dropped whole** ([`IntradaySeedReport::dropped`]):
//! a day with a member missing would roll up into bars that look whole. A
//! minute without a row is a minute without a trade or one never received;
//! either way no bar is made of it — the roll-up below never fills one.
//!
//! # The roll-up is the live one
//!
//! Each instrument's minutes, oldest session first, go through the very
//! [`BarLanes`] of the composition's declaration (its spec, its session
//! policy) by the minute intake ([`BarLanes::push_minute`], `bars.rs`
//! "Minute intake"), and each session is closed at its completion on the boot
//! calendar ([`BarLanes::close`], "Session close") before the session's
//! later rows: the order the runner applies a minute tape and its calendar
//! close in. So a seeded bar is the live lane's bar of the same minutes —
//! its interval, its `session_truncated` cut at the close (KR `H1`
//! `[15:00, 16:00)` ends at 15:30), its policy exclusions (the KR 15:30
//! closing-auction row is outside `REGULAR_ONLY`), its worst-member quality
//! (a `DEGRADED` minute makes its hour `DEGRADED`), its clocks: `occurred` =
//! the interval end (or the close), `available`/`ingested` = the latest of
//! its members' and its witness's — the close's witness being the session's
//! completion, received at the generation's commit. A lane that refuses a
//! minute drops the instrument's seeds of every lane it feeds.
//!
//! # Into the bar store
//!
//! Per instrument and seeded timeframe, the newest [`BarStore::capacity`]
//! bars are admitted at the boot instant as `OHLCV.<TF>` facts of the derived
//! route under the tape's provider (`derived_fact`, as the lanes publish
//! them), with the store's own admission rules (PIT-4, revisions). Only bars
//! **older than the oldest bar the store already holds** for the lane are
//! offered: a lane the journal replay or a tail already filled keeps its
//! bars, and a seed slots in behind them or, at capacity, is not taken
//! ([`IntradaySeedReport::behind_held`], `outside_window`). A timeframe the store keeps no
//! capacity for is not seeded.
//!
//! # Into common truth
//!
//! For a lane the store held nothing of, the newest seeded bar is handed to
//! [`RuntimeComposition::seed_bar_lanes`]: queued on the derived route like a
//! bar the lanes derived, and delivered only when common truth holds no
//! sample of that `(route, instrument)` lane — so a view of the instrument
//! carries the derived route's last completed bar, its quality the row's and
//! its age measured, as every capability's is, in regular-session time
//! (`scan.rs` "Readiness"). The seed proves nothing more: a bar from before
//! today's open is still `STALE` past the package's `max_staleness_ms`, and
//! the entry trigger lane still restarts at a new session's open. A
//! `DEGRADED` minute (one whose turnover could not be trusted) makes its
//! seeded bars `DEGRADED`; the capability gate still wants `HEALTHY`. The US
//! minute history's volume counts exchange prints only
//! (`stock_data::volume_basis::volume_basis`) — a property of the source, not
//! of the quality; until 2026-10-05 it made every US minute `DEGRADED`, and
//! the read above re-derives those rows. The US 16:00:00 close minute
//! (13:00:00 early), written since 2026-10-05, is the US counterpart of the
//! KR 15:30 row: a member outside `REGULAR_ONLY`, excluded by the lanes'
//! policy, never a refusal.
//!
//! The caller drains the queued facts with its own drain (the runner's: bar
//! store, derivation), at the instant it passed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{Days, NaiveDate};
use serde_json::json;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::resample::session_interval;
use stock_data::volume_basis::effective_bar_quality;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, OHLCV_FAMILY};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{
    BARS_DATASET, BARS_V1, BARS_V2, BarRow, read_committed_bars_within, read_generation_bars_within,
};

use super::bars::{Admitted, BarLanes, BarRejected, BarStore, HeldBar, LaneOutput, derived_fact};
use super::source::at_market_scale;
use super::truth::LaneSeedPlan;
use super::{RuntimeComposition, SourceError, interval_ns};
use crate::service::Time;

/// Sessions read at most. The intraday lanes' capacity is the deepest
/// `warmup_bars` the active packages declare (`runner.rs` `lane_depths`): 1
/// for every S04 intraday lane, which one session fills. A KR session's
/// partition decodes to ~570k rows (2026-10-02, generation 54: 572,182 rows),
/// so the bound keeps a boot's read to a few partitions, one at a time.
pub const MAX_SEED_SESSIONS: usize = 5;

/// Calendar days walked back from the boot's local date for sessions: twice
/// the longest KR closure run (a Chuseok week and its weekends).
pub const LOOKBACK_DAYS: u64 = 21;

/// Rows a partition may record before it is decoded
/// (`read_committed_bars_within`): the whole KR board (~2,850 instruments ×
/// 382 minutes ≈ 1.09M) twice over.
const MAX_PARTITION_ROWS: u64 = 2_200_000;

/// Reasons kept per kind in a report; the counts are whole.
const REASONS_KEPT: usize = 16;

/// Threads a seed reads its sessions and rolls its instruments up on, at most
/// ([`seed_intraday_lanes`], "Threads" in [`seed_intraday_lanes_on`]).
pub const SEED_THREADS: usize = 8;

/// Session partitions decoded at once, at most: each one's rows are held until
/// its minutes are kept (a US session ~1M rows, 2026-10-30).
const SESSIONS_READ_AT_ONCE: usize = 3;

/// Instruments rolled up and offered to the store per round: what one round
/// holds of seeded bars beside the sessions' minutes.
const ROLL_UP_ROUND: usize = 512;

/// What [`seed_intraday_lanes`] reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntradayHistory {
    /// The lake root the `bars` dataset lies under (`data/lake/canonical`).
    pub root: PathBuf,
    /// The market whose minute partitions are read.
    pub market: MarketId,
    /// The instruments seeded.
    pub instruments: BTreeSet<String>,
}

/// Why a session's partition was not read (module doc, "What is read").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionSkip {
    /// The partition has no committed generation.
    NotCommitted,
    /// The generation has files that did not verify: its day is not whole.
    Quarantined(Vec<String>),
    /// Committed before the session completed: not the whole day.
    CommittedBeforeClose {
        /// The generation's commit instant.
        committed_at_ns: i64,
    },
    /// Committed after the boot instant: not knowable then.
    NotYetKnowable {
        /// The generation's commit instant.
        committed_at_ns: i64,
    },
}

impl SessionSkip {
    /// The report code.
    pub const fn code(&self) -> &'static str {
        match self {
            SessionSkip::NotCommitted => "NOT_COMMITTED",
            SessionSkip::Quarantined(_) => "QUARANTINED",
            SessionSkip::CommittedBeforeClose { .. } => "COMMITTED_BEFORE_CLOSE",
            SessionSkip::NotYetKnowable { .. } => "NOT_YET_KNOWABLE",
        }
    }
}

/// One session the seed looked at, newest first in the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeedSession {
    /// The session's market-local date.
    pub date: NaiveDate,
    /// Its completion on the boot calendar.
    pub close_ns: i64,
    /// The partition, below the `bars` dataset.
    pub partition: String,
    /// The generation read or judged, when one is committed.
    pub generation: Option<u64>,
    /// Its schema version, when one is committed.
    pub schema_version: Option<String>,
    /// Why it was not read; `None` = read.
    pub skipped: Option<SessionSkip>,
    /// Rows of the named instruments read from it.
    pub rows: usize,
}

/// What one [`seed_intraday_lanes`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntradaySeedReport {
    /// The composition declares bar lanes in the market with a tape route.
    pub lanes: bool,
    /// The seeded timeframes (declared, fixed-width, kept by the store),
    /// narrowest first.
    pub timeframes: Vec<Timeframe>,
    /// The sessions looked at, newest first.
    pub sessions: Vec<SeedSession>,
    /// The sessions needed to fill every seeded lane's capacity exceeded
    /// [`MAX_SEED_SESSIONS`], or the walk-back found fewer usable sessions.
    pub short: bool,
    /// The calendar has no verdict for a date of the walk-back: it stopped
    /// there.
    pub calendar_ends: Option<NaiveDate>,
    /// Bars the store took (a new interval), by timeframe code.
    pub admitted: BTreeMap<&'static str, usize>,
    /// Of those, `DEGRADED` ones, by timeframe code.
    pub degraded: BTreeMap<&'static str, usize>,
    /// Seeded bars the store already held (a duplicate) or held a later
    /// revision of.
    pub unchanged: usize,
    /// Rolled-up bars older than the newest `capacity` of their lane: never
    /// offered (the lane could not hold them).
    pub beyond_capacity: usize,
    /// Seeded bars not offered because the lane already holds a bar of that
    /// interval or an older one (the live lane's or the journal's).
    pub behind_held: usize,
    /// Seeded bars offered and refused as older than the store's full window
    /// (`BarRejected::LateBeyondWindow`): not a fault.
    pub outside_window: usize,
    /// Facts handed to common truth (`RuntimeComposition::seed_bar_lanes`)
    /// and how many it queued.
    pub truth_offered: usize,
    /// See [`IntradaySeedReport::truth_offered`].
    pub truth_queued: usize,
    /// Instrument days dropped whole (module doc, "One minute row").
    pub dropped: usize,
    /// Instruments whose lane refused a minute: their seeds of every lane it
    /// feeds are dropped.
    pub lane_refused: usize,
    /// Bars the store refused for another reason than its window.
    pub store_refused: usize,
    /// The first [`REASONS_KEPT`] reasons of each kind, for the log.
    pub reasons: Vec<String>,
    /// Named instruments with no row in any session read.
    pub without_rows: usize,
}

impl IntradaySeedReport {
    /// Bars the store took, every timeframe.
    pub fn admitted_total(&self) -> usize {
        self.admitted.values().sum()
    }

    /// The report as one log record (`INTRADAY_SEED`).
    pub fn to_json(&self, market: MarketId) -> serde_json::Value {
        json!({
            "event": "INTRADAY_SEED",
            "market": market.code(),
            "lanes": self.lanes,
            "timeframes": self.timeframes.iter().map(|tf| tf.code()).collect::<Vec<_>>(),
            "sessions": self.sessions.iter().map(|session| json!({
                "date": session.date.to_string(),
                "partition": session.partition,
                "generation": session.generation,
                "schema_version": session.schema_version,
                "skipped": session.skipped.as_ref().map(SessionSkip::code),
                "rows": session.rows,
            })).collect::<Vec<_>>(),
            "short": self.short,
            "calendar_ends": self.calendar_ends.map(|date| date.to_string()),
            "admitted": self.admitted,
            "degraded": self.degraded,
            "unchanged": self.unchanged,
            "beyond_capacity": self.beyond_capacity,
            "behind_held": self.behind_held,
            "outside_window": self.outside_window,
            "truth_offered": self.truth_offered,
            "truth_queued": self.truth_queued,
            "dropped": self.dropped,
            "lane_refused": self.lane_refused,
            "store_refused": self.store_refused,
            "without_rows": self.without_rows,
            "reasons": self.reasons,
        })
    }

    fn note(&mut self, reason: String) {
        if self.reasons.len() < REASONS_KEPT * 3 {
            self.reasons.push(reason);
        }
    }
}

/// One session read: its completion, the instant its day was received
/// whole, and the named instruments' minutes by instrument, then start.
pub(super) struct ReadSession {
    pub(super) date: NaiveDate,
    pub(super) close_ns: i64,
    /// The generation's commit instant: the close's witness is received then.
    pub(super) received_ns: i64,
    pub(super) minutes: BTreeMap<String, BTreeMap<i64, HeldBar>>,
}

/// The provider and route a read minute is labelled with: the tape's, for a
/// seed (module doc, "One minute row"); a reader that only sums the minutes
/// names its own — the facts are never published.
pub(super) struct MinuteLabel {
    pub(super) provider: ProviderId,
    pub(super) route: String,
}

/// Seeds `history.market`'s declared intraday bar lanes from the lake's
/// committed minute history (module doc), as knowable at `now`: the bar store
/// takes the seeded bars, and common truth is handed the newest of each lane
/// the store held nothing of ([`RuntimeComposition::seed_bar_lanes`]), to be
/// drained by the caller at `now`.
///
/// Nothing is seeded — and nothing read — when the composition declares no
/// bar lanes in the market, or none of its declared timeframes is a
/// fixed-width one the store keeps a capacity for. Refused: no instrument, a
/// blank one; a generation of another schema than `bars.v1`/`bars.v2`, or
/// recording more rows than [`MAX_PARTITION_ROWS`]; a calendar refusal other
/// than an unknown day; and every refusal of the composition. A session that
/// cannot be read whole is skipped and reported, an instrument's day that
/// cannot be read whole dropped and counted — neither is a refusal.
///
/// On up to [`SEED_THREADS`] threads, as many as the machine runs at once
/// ([`seed_intraday_lanes_on`]).
pub fn seed_intraday_lanes(
    truth: &mut RuntimeComposition,
    bars: &mut BarStore,
    history: &IntradayHistory,
    now: Time,
) -> Result<IntradaySeedReport, SourceError> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(SEED_THREADS);
    seed_intraday_lanes_on(truth, bars, history, now, threads)
}

/// [`seed_intraday_lanes`] on `threads` threads (`1` = the calling thread
/// alone).
///
/// # Threads
///
/// What a seed computes of one session's partition, and of one instrument's
/// minutes, reads nothing another computes (DESK-1101 P3-4: the 2026-11-01
/// boot spent 77 s seeding 10 sessions, ~7.6M minutes, on one thread). So the
/// sessions the walk-back reads first are read at once (at most
/// [`SESSIONS_READ_AT_ONCE`]), and each round of [`ROLL_UP_ROUND`] instruments
/// is rolled up, and its bars made the store's offers, on `threads` threads.
/// Everything that moves the store, common truth or the report happens on the
/// calling thread in the order the one-thread seed does it — the sessions in
/// walk-back order, the instruments in id order, each one's timeframes
/// narrowest first — so the store, common truth's queue and the report are
/// the same whatever `threads` is.
pub fn seed_intraday_lanes_on(
    truth: &mut RuntimeComposition,
    bars: &mut BarStore,
    history: &IntradayHistory,
    now: Time,
    threads: usize,
) -> Result<IntradaySeedReport, SourceError> {
    let threads = threads.max(1);
    if history.instruments.is_empty()
        || history
            .instruments
            .iter()
            .any(|instrument| instrument.trim().is_empty())
    {
        return Err(SourceError::Contract(
            "an intraday seed names at least one instrument, none blank".into(),
        ));
    }
    let market = history.market;
    let mut report = IntradaySeedReport::default();
    let Some(plan) = truth.bar_lane_seed_plan(market)? else {
        return Ok(report);
    };
    report.lanes = true;
    // The declared fixed-width timeframes the store keeps, with their routes.
    let mut targets: Vec<(Timeframe, String, usize, i64)> = Vec::new();
    for timeframe in plan.spec.declared() {
        // A seed rolls the lake's minutes into the wider lanes; an `M1` lane
        // (SB-47: a market whose lanes roll from `S1`) is not seeded from them —
        // the lake's minutes are another provider's tape.
        if *timeframe == Timeframe::M1 {
            continue;
        }
        let (Some(width), Some(capacity), Some(route)) = (
            interval_ns(*timeframe),
            bars.capacity(*timeframe),
            plan.targets.get(timeframe.code()),
        ) else {
            continue;
        };
        targets.push((*timeframe, route.clone(), capacity, width));
    }
    if targets.is_empty() {
        return Ok(report);
    }
    report.timeframes = targets.iter().map(|(timeframe, ..)| *timeframe).collect();
    let calendar = truth.calendar_handle(market);
    let calendar: &(dyn MarketCalendar + Send + Sync) = calendar.as_ref();
    let sessions = read_sessions(
        history,
        &plan,
        calendar,
        &targets,
        now,
        &mut report,
        threads,
    )?;
    let named = history.instruments.iter().filter(|instrument| {
        sessions
            .iter()
            .any(|session| session.minutes.contains_key(*instrument))
    });
    let with_rows = named.count();
    report.without_rows = history.instruments.len() - with_rows;

    let instruments: Vec<&String> = history.instruments.iter().collect();
    let mut to_truth = Vec::new();
    for round in instruments.chunks(ROLL_UP_ROUND) {
        // Each instrument's roll-up and offers, apart (the store only read: an
        // admission moves its own lane, which no other offer reads).
        let store: &BarStore = bars;
        let prepared = ordered_map(round, threads, |instrument| {
            let mut own = IntradaySeedReport::default();
            let seeded = roll_up(instrument, &sessions, &plan, calendar, &mut own);
            let offers = targets
                .iter()
                .filter_map(|(timeframe, route, capacity, _)| {
                    let series = seeded.get(timeframe.code())?;
                    Some(offer(
                        store, instrument, *timeframe, route, *capacity, series, &plan, market,
                    ))
                })
                .collect::<Vec<_>>();
            (own, offers)
        });
        // Then into the store, common truth's list and the report, in order.
        for (own, offers) in prepared {
            report.lane_refused += own.lane_refused;
            for reason in own.reasons {
                report.note(reason);
            }
            for offer in offers {
                if let Some(fact) = offer.admit(bars, now, &mut report)? {
                    to_truth.push(fact);
                }
            }
        }
    }
    report.truth_offered = to_truth.len();
    if !to_truth.is_empty() {
        report.truth_queued = truth.seed_bar_lanes(to_truth, now)?;
    }
    Ok(report)
}

/// How many sessions the walk-back needs, set by its newest session `day`:
/// each seeded lane's capacity over the bars one regular session holds of it.
fn sessions_wanted(
    day: &stock_data::resample::SessionInterval,
    targets: &[(Timeframe, String, usize, i64)],
) -> usize {
    let length = (day.end_ns - day.start_ns).max(1);
    targets
        .iter()
        .map(|(_, _, capacity, width)| {
            let per_session = usize::try_from((length + width - 1) / width)
                .unwrap_or(1)
                .max(1);
            capacity.div_ceil(per_session)
        })
        .max()
        .unwrap_or(1)
}

/// What [`read_partition`] gives of one session.
type PartitionRead = (SeedSession, Option<ReadSession>, Vec<String>);

/// The newest usable sessions before `now`'s local date, read for the named
/// instruments, oldest first (module doc, "What is read"). On more than one
/// thread the sessions the walk-back reads first — the newest it wants — are
/// read at once beforehand; the walk takes each read when it reaches it, so
/// what it reads, skips and reports is the one-thread walk's.
fn read_sessions(
    history: &IntradayHistory,
    plan: &LaneSeedPlan,
    calendar: &(dyn MarketCalendar + Send + Sync),
    targets: &[(Timeframe, String, usize, i64)],
    now: Time,
    report: &mut IntradaySeedReport,
    threads: usize,
) -> Result<Vec<ReadSession>, SourceError> {
    let market = history.market;
    let today = local_datetime(now.unix_ns, market_tz(market)).date_naive();
    let mut ahead: BTreeMap<NaiveDate, Result<PartitionRead, SourceError>> = BTreeMap::new();
    if threads > 1 {
        let first = first_sessions(calendar, targets, today);
        let reads = ordered_map(
            &first,
            threads.min(SESSIONS_READ_AT_ONCE),
            |(date, close_ns)| read_partition(history, plan, *date, *close_ns, now),
        );
        ahead = first.iter().map(|(date, _)| *date).zip(reads).collect();
    }
    let mut needed: Option<usize> = None;
    let mut read = Vec::new();
    for back in 1..=LOOKBACK_DAYS {
        let Some(date) = today.checked_sub_days(Days::new(back)) else {
            break;
        };
        let day = match session_interval(Timeframe::D1, calendar, date) {
            Ok(Some(day)) => day,
            Ok(None) => continue,
            Err(KernelError::CalendarUnknown(_)) => {
                report.calendar_ends = Some(date);
                break;
            }
            Err(other) => {
                return Err(SourceError::Contract(format!(
                    "the {market} calendar refused {date}: {other}"
                )));
            }
        };
        // The newest session sets how many are needed.
        let wanted = *needed.get_or_insert_with(|| sessions_wanted(&day, targets));
        if wanted > MAX_SEED_SESSIONS {
            report.short = true;
        }
        if read.len() >= wanted.min(MAX_SEED_SESSIONS) {
            break;
        }
        let (session, used, dropped) = match ahead.remove(&date) {
            Some(done) => done?,
            None => read_partition(history, plan, date, day.end_ns, now)?,
        };
        for reason in dropped {
            report.dropped += 1;
            report.note(reason);
        }
        report.sessions.push(session);
        if let Some(used) = used {
            read.push(used);
        }
    }
    if needed.is_none_or(|wanted| read.len() < wanted.min(MAX_SEED_SESSIONS)) {
        report.short = true;
    }
    read.reverse();
    Ok(read)
}

/// The sessions the walk-back of [`read_sessions`] reads first when none is
/// skipped — the newest `wanted` (at most [`MAX_SEED_SESSIONS`]) before
/// `today`, each with its completion — stopping where the walk would stop at
/// a calendar refusal.
fn first_sessions(
    calendar: &dyn MarketCalendar,
    targets: &[(Timeframe, String, usize, i64)],
    today: NaiveDate,
) -> Vec<(NaiveDate, i64)> {
    let mut first = Vec::new();
    let mut wanted = None;
    for back in 1..=LOOKBACK_DAYS {
        let Some(date) = today.checked_sub_days(Days::new(back)) else {
            break;
        };
        let day = match session_interval(Timeframe::D1, calendar, date) {
            Ok(Some(day)) => day,
            Ok(None) => continue,
            Err(_) => break,
        };
        let wanted = *wanted.get_or_insert_with(|| sessions_wanted(&day, targets));
        if first.len() >= wanted.min(MAX_SEED_SESSIONS) {
            break;
        }
        first.push((date, day.end_ns));
    }
    first
}

/// Reads one session's partition (module doc, "What is read", "One minute
/// row"): the report's entry, the session when it is used, and why each
/// instrument's day dropped was.
fn read_partition(
    history: &IntradayHistory,
    plan: &LaneSeedPlan,
    date: NaiveDate,
    close_ns: i64,
    now: Time,
) -> Result<PartitionRead, SourceError> {
    let label = MinuteLabel {
        provider: plan.provider.clone(),
        route: plan.tape_route.clone(),
    };
    read_minute_partition(
        &history.root,
        history.market,
        date,
        close_ns,
        now,
        Some(&history.instruments),
        &label,
        None,
    )
}

/// `f` of every item, in the items' order, on up to `threads` threads — one
/// contiguous part of `items` each; on the calling thread alone when
/// `threads` ≤ 1 or there is one item, and a part whose thread could not be
/// started is computed there too. A panic of a thread is the caller's.
pub(super) fn ordered_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(&f).collect();
    }
    let part = items.len().div_ceil(threads);
    let f = &f;
    std::thread::scope(|scope| {
        let parts: Vec<_> = items
            .chunks(part)
            .map(|chunk| {
                let spawned = std::thread::Builder::new()
                    .spawn_scoped(scope, move || chunk.iter().map(f).collect::<Vec<R>>());
                (chunk, spawned)
            })
            .collect();
        let mut out = Vec::with_capacity(items.len());
        for (chunk, spawned) in parts {
            match spawned {
                Ok(handle) => out.extend(
                    handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                ),
                Err(_) => out.extend(chunk.iter().map(f)),
            }
        }
        out
    })
}

/// Reads one session's minute partition of `market` under `root` (module doc,
/// "What is read", "One minute row"), as knowable at `now`: the entry that
/// says what was read or why not, the session when its generation can be used
/// — the minutes of the instruments `wanted` names (every one when `None`),
/// labelled `label` — and why each instrument's day that could not be read
/// whole was dropped. `generation` = `CURRENT` when `None`, else that one —
/// an earlier generation, as it was committed. Shared by the seed and the
/// regular-session totals (`regular_sessions.rs`), so both read a day by the
/// same rules.
#[allow(clippy::too_many_arguments)]
pub(super) fn read_minute_partition(
    root: &std::path::Path,
    market: MarketId,
    date: NaiveDate,
    close_ns: i64,
    now: Time,
    wanted: Option<&BTreeSet<String>>,
    label: &MinuteLabel,
    generation: Option<u64>,
) -> Result<(SeedSession, Option<ReadSession>, Vec<String>), SourceError> {
    let partition = minute_partition(market, date)?;
    let mut entry = SeedSession {
        date,
        close_ns,
        partition: partition.clone(),
        generation: None,
        schema_version: None,
        skipped: None,
        rows: 0,
    };
    let mut drops = Vec::new();
    let committed = match generation {
        None => read_committed_bars_within(root, &partition, MAX_PARTITION_ROWS)?,
        Some(generation) => read_generation_bars_within(
            root,
            BARS_DATASET,
            &partition,
            generation,
            MAX_PARTITION_ROWS,
        )?,
    };
    let Some(committed) = committed else {
        entry.skipped = Some(SessionSkip::NotCommitted);
        return Ok((entry, None, drops));
    };
    entry.generation = Some(committed.generation);
    entry.schema_version = Some(committed.schema_version.clone());
    let row_clock = match committed.schema_version.as_str() {
        BARS_V1 => false,
        BARS_V2 => true,
        other => {
            return Err(SourceError::Contract(format!(
                "{partition:?} generation {} is {other}, neither {BARS_V1} nor {BARS_V2}",
                committed.generation
            )));
        }
    };
    let committed_at_ns = committed.committed_at_ns;
    if !committed.quarantined.is_empty() {
        entry.skipped = Some(SessionSkip::Quarantined(committed.quarantined.clone()));
    } else if committed_at_ns < close_ns {
        entry.skipped = Some(SessionSkip::CommittedBeforeClose { committed_at_ns });
    } else if committed_at_ns > now.unix_ns {
        entry.skipped = Some(SessionSkip::NotYetKnowable { committed_at_ns });
    }
    if entry.skipped.is_some() {
        return Ok((entry, None, drops));
    }
    let zone = market_tz(market);
    let mut minutes: BTreeMap<String, BTreeMap<i64, HeldBar>> = BTreeMap::new();
    let mut dropped: BTreeSet<String> = BTreeSet::new();
    for mut row in committed.rows {
        if wanted.is_some_and(|wanted| !wanted.contains(&row.instrument_id))
            || dropped.contains(&row.instrument_id)
        {
            continue;
        }
        entry.rows += 1;
        let refused = if local_datetime(row.ts_ns, zone).date_naive() != date {
            Err(format!("a minute of {} in the {date} partition", {
                local_datetime(row.ts_ns, zone).date_naive()
            }))
        } else {
            minute(&mut row, label, market, row_clock, committed_at_ns, now)
        };
        match refused {
            Ok(held) => {
                let day = minutes.entry(row.instrument_id).or_default();
                let start = held.bar.ts_ns();
                if day
                    .get(&start)
                    .is_none_or(|kept| kept.provenance.revision < held.provenance.revision)
                {
                    day.insert(start, held);
                }
            }
            Err(reason) => {
                drops.push(format!("{} {date}: dropped: {reason}", row.instrument_id));
                minutes.remove(&row.instrument_id);
                dropped.insert(row.instrument_id);
            }
        }
    }
    Ok((
        entry,
        Some(ReadSession {
            date,
            close_ns,
            received_ns: committed_at_ns,
            minutes,
        }),
        drops,
    ))
}

/// One minute row as a lane's member (module doc, "One minute row"), or why
/// its day cannot be read whole.
fn minute(
    row: &mut BarRow,
    label: &MinuteLabel,
    market: MarketId,
    row_clock: bool,
    committed_at_ns: i64,
    now: Time,
) -> Result<HeldBar, String> {
    at_market_scale(row).map_err(|error| error.to_string())?;
    if MarketId::from_code(&row.market).ok() != Some(market) {
        return Err(format!("a {} row in a {market} partition", row.market));
    }
    let ingested_at_ns = if row_clock {
        row.ingested_at_ns
            .ok_or_else(|| "a bars.v2 row without its receipt instant".to_string())?
    } else {
        committed_at_ns
    };
    if ingested_at_ns > now.unix_ns {
        return Err(format!(
            "received at {ingested_at_ns}, after the seed's instant {}",
            now.unix_ns
        ));
    }
    let width = interval_ns(Timeframe::M1).unwrap_or(60_000_000_000);
    let price = |raw: i64| Fixed::new(raw, row.price_scale).map_err(|error| error.to_string());
    let mut values = BTreeMap::from([
        ("open".to_string(), price(row.open)?),
        ("high".to_string(), price(row.high)?),
        ("low".to_string(), price(row.low)?),
        ("close".to_string(), price(row.close)?),
        (
            "volume".to_string(),
            Fixed::new(row.volume, 0).map_err(|error| error.to_string())?,
        ),
    ]);
    // A re-derived source's turnover only when it agrees with the bar
    // (`stock_data::volume_basis::trusted_turnover`, lead 46 2026-10-13).
    if let Some(turnover) = stock_data::volume_basis::trusted_turnover(
        market,
        &row.source_id,
        row.low,
        row.high,
        row.volume,
        row.turnover,
    ) {
        values.insert("turnover".to_string(), price(turnover)?);
    }
    let fact = NormalizedFact {
        // The tape's: a member is read for its bar and provenance only, and
        // the seeded bars are published under the tape's provider.
        provider: label.provider.clone(),
        route: label.route.clone(),
        instrument: row.instrument_id.clone(),
        market,
        occurred_at_ns: row
            .ts_ns
            .checked_add(width)
            .ok_or_else(|| "the minute's end overflows".to_string())?,
        available_at_ns: row.pit_available_at_ns,
        ingested_at_ns,
        revision: row.revision,
        // The quality its values earn for a KIS minute-history row, its
        // label otherwise (module doc, "One minute row").
        quality: effective_bar_quality(
            market,
            &row.source_id,
            Quality::from_code(&row.quality).map_err(|error| error.to_string())?,
            row.low,
            row.high,
            row.volume,
            row.turnover,
        ),
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    fact.validate(now.unix_ns)?;
    HeldBar::from_m1(&fact).map_err(|refused| refused.to_string())
}

/// One instrument's seeded bars by timeframe code then end, rolled up by the
/// declaration's own lanes (module doc, "The roll-up is the live one"). A
/// lane's refusal drops the timeframes it feeds.
fn roll_up(
    instrument: &str,
    sessions: &[ReadSession],
    plan: &LaneSeedPlan,
    calendar: &dyn MarketCalendar,
    report: &mut IntradaySeedReport,
) -> BTreeMap<&'static str, BTreeMap<i64, HeldBar>> {
    let mut seeded: BTreeMap<&'static str, BTreeMap<i64, HeldBar>> = BTreeMap::new();
    let mut poisoned: BTreeSet<&'static str> = BTreeSet::new();
    let mut lanes: Option<BarLanes> = None;
    for session in sessions {
        let Some(day) = session.minutes.get(instrument) else {
            continue;
        };
        let lanes = lanes.get_or_insert_with(|| BarLanes::new(&plan.spec));
        let mut take = |output: LaneOutput, report: &mut IntradaySeedReport| {
            for (lane, refused) in &output.refused {
                report.lane_refused += 1;
                report.note(format!(
                    "{instrument} {}: the {} lane refused: {refused}",
                    session.date,
                    lane.code()
                ));
                for timeframe in plan.spec.downstream(*lane) {
                    poisoned.insert(timeframe.code());
                }
            }
            for (timeframe, bar) in output.emitted {
                let kept = seeded.entry(timeframe.code()).or_default();
                let end = bar.provenance.occurred_at_ns;
                if kept
                    .get(&end)
                    .is_none_or(|held| held.provenance.revision < bar.provenance.revision)
                {
                    kept.insert(end, bar);
                }
            }
        };
        let (before, after): (Vec<&HeldBar>, Vec<&HeldBar>) = day
            .values()
            .partition(|minute| minute.provenance.occurred_at_ns <= session.close_ns);
        for minute in before {
            take(lanes.push_minute(*minute, &plan.spec, calendar), report);
        }
        take(
            lanes.close(session.close_ns, session.received_ns, &plan.spec, calendar),
            report,
        );
        for minute in after {
            take(lanes.push_minute(*minute, &plan.spec, calendar), report);
        }
    }
    for timeframe in poisoned {
        seeded.remove(timeframe);
    }
    seeded
}

/// What a seed offers the store of one instrument's lane ([`offer`]), to be
/// admitted in order ([`Offer::admit`]).
struct Offer {
    instrument: String,
    timeframe: Timeframe,
    capability: CapabilityId,
    /// The store held no bar of the lane when the offer was made.
    empty: bool,
    beyond_capacity: usize,
    behind_held: usize,
    /// The facts offered, oldest first.
    facts: Vec<NormalizedFact>,
    /// The bar that could not become a fact, after `facts`: the seed's refusal.
    refused: Option<SourceError>,
}

/// The newest `capacity` bars of `series` older than the store's oldest held
/// bar of the lane, as facts of the derived route (module doc, "Into the bar
/// store"). Reads the store only: the lane's oldest bar is moved by an
/// admission of this lane alone.
#[allow(clippy::too_many_arguments)]
fn offer(
    bars: &BarStore,
    instrument: &str,
    timeframe: Timeframe,
    route: &str,
    capacity: usize,
    series: &BTreeMap<i64, HeldBar>,
    plan: &LaneSeedPlan,
    market: MarketId,
) -> Offer {
    let floor = bars
        .completed(instrument, timeframe)
        .next()
        .map(|held| held.provenance.occurred_at_ns);
    let capability = CapabilityId(format!("{OHLCV_FAMILY}.{}", timeframe.code()));
    let skip = series.len().saturating_sub(capacity);
    let mut offer = Offer {
        instrument: instrument.to_owned(),
        timeframe,
        capability,
        empty: floor.is_none(),
        beyond_capacity: skip,
        behind_held: 0,
        facts: Vec::new(),
        refused: None,
    };
    for bar in series.values().skip(skip) {
        if floor.is_some_and(|floor| bar.provenance.occurred_at_ns >= floor) {
            offer.behind_held += 1;
            continue;
        }
        match derived_fact(bar, &plan.provider, instrument, market, route) {
            Ok(fact) => offer.facts.push(fact),
            Err(refused) => {
                offer.refused = Some(SourceError::Row(format!(
                    "{instrument} {}: {refused}",
                    offer.capability
                )));
                break;
            }
        }
    }
    offer
}

impl Offer {
    /// Admits the offered facts in order; the newest one taken as a fact for
    /// common truth when the lane was empty. A bar that could not become a
    /// fact refuses the seed after the ones before it were admitted.
    fn admit(
        self,
        bars: &mut BarStore,
        now: Time,
        report: &mut IntradaySeedReport,
    ) -> Result<Option<NormalizedFact>, SourceError> {
        let Offer {
            instrument,
            timeframe,
            capability,
            empty,
            beyond_capacity,
            behind_held,
            facts,
            refused,
        } = self;
        report.beyond_capacity += beyond_capacity;
        report.behind_held += behind_held;
        let mut newest = None;
        for fact in facts {
            match bars.admit(&capability, &fact, now.unix_ns) {
                Ok(Admitted::Appended | Admitted::Revised { .. }) => {
                    *report.admitted.entry(timeframe.code()).or_default() += 1;
                    if fact.quality == Quality::Degraded {
                        *report.degraded.entry(timeframe.code()).or_default() += 1;
                    }
                    newest = Some(fact);
                }
                Ok(Admitted::Duplicate | Admitted::Superseded { .. }) => report.unchanged += 1,
                Err(BarRejected::LateBeyondWindow { .. }) => report.outside_window += 1,
                Err(error) => {
                    report.store_refused += 1;
                    report.note(format!(
                        "{instrument} {capability}: the bar store refused: {error}"
                    ));
                }
            }
        }
        if let Some(refused) = refused {
            return Err(refused);
        }
        Ok(if empty { newest } else { None })
    }
}

/// The minute partition of `market` for `date` below the `bars` dataset —
/// `stock_domain::lake::bars_partition`'s placement, relative to the lake
/// root the reader opens.
pub(super) fn minute_partition(market: MarketId, date: NaiveDate) -> Result<String, SourceError> {
    let path = bars_partition(market, Timeframe::M1, &date.to_string())
        .map_err(|error| SourceError::Contract(error.to_string()))?;
    let prefix = format!("{LAKE_CANONICAL}/{BARS_DATASET}/");
    path.strip_prefix(&prefix)
        .map(str::to_string)
        .ok_or_else(|| SourceError::Contract(format!("{path} is not below {prefix}")))
}

#[cfg(test)]
mod tests {
    use super::ordered_map;

    /// Every item's result in the items' order, whatever the threads and however the parts
    /// fall: fewer items than threads, uneven parts, one thread, none.
    #[test]
    fn ordered_map_keeps_the_items_order() {
        for len in [0_usize, 1, 2, 5, 17, 64] {
            let items: Vec<usize> = (0..len).collect();
            let expected: Vec<usize> = items.iter().map(|n| n * n + 1).collect();
            for threads in [0, 1, 2, 3, 4, 8, 100] {
                assert_eq!(
                    ordered_map(&items, threads, |n| n * n + 1),
                    expected,
                    "{len} items on {threads} threads"
                );
            }
        }
    }
}
