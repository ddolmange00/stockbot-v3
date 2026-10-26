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
pub fn seed_intraday_lanes(
    truth: &mut RuntimeComposition,
    bars: &mut BarStore,
    history: &IntradayHistory,
    now: Time,
) -> Result<IntradaySeedReport, SourceError> {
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
    let sessions = read_sessions(
        history,
        &plan,
        calendar.as_ref(),
        &targets,
        now,
        &mut report,
    )?;
    let named = history.instruments.iter().filter(|instrument| {
        sessions
            .iter()
            .any(|session| session.minutes.contains_key(*instrument))
    });
    let with_rows = named.count();
    report.without_rows = history.instruments.len() - with_rows;

    let mut to_truth = Vec::new();
    for instrument in &history.instruments {
        let seeded = roll_up(instrument, &sessions, &plan, calendar.as_ref(), &mut report);
        for (timeframe, route, capacity, _) in &targets {
            let Some(series) = seeded.get(timeframe.code()) else {
                continue;
            };
            if let Some(fact) = admit(
                bars,
                instrument,
                *timeframe,
                route,
                *capacity,
                series,
                &plan,
                market,
                now,
                &mut report,
            )? {
                to_truth.push(fact);
            }
        }
    }
    report.truth_offered = to_truth.len();
    if !to_truth.is_empty() {
        report.truth_queued = truth.seed_bar_lanes(to_truth, now)?;
    }
    Ok(report)
}

/// The newest usable sessions before `now`'s local date, read for the named
/// instruments, oldest first (module doc, "What is read").
fn read_sessions(
    history: &IntradayHistory,
    plan: &LaneSeedPlan,
    calendar: &dyn MarketCalendar,
    targets: &[(Timeframe, String, usize, i64)],
    now: Time,
    report: &mut IntradaySeedReport,
) -> Result<Vec<ReadSession>, SourceError> {
    let market = history.market;
    let today = local_datetime(now.unix_ns, market_tz(market)).date_naive();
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
        // The newest session sets how many are needed: each seeded lane's
        // capacity over the bars one regular session holds of it.
        let wanted = *needed.get_or_insert_with(|| {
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
        });
        if wanted > MAX_SEED_SESSIONS {
            report.short = true;
        }
        if read.len() >= wanted.min(MAX_SEED_SESSIONS) {
            break;
        }
        let (session, used) = read_one(history, plan, date, day.end_ns, now, report)?;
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

/// Reads one session's partition (module doc, "What is read", "One minute
/// row"): the report's entry, and the session when it is used.
fn read_one(
    history: &IntradayHistory,
    plan: &LaneSeedPlan,
    date: NaiveDate,
    close_ns: i64,
    now: Time,
    report: &mut IntradaySeedReport,
) -> Result<(SeedSession, Option<ReadSession>), SourceError> {
    let label = MinuteLabel {
        provider: plan.provider.clone(),
        route: plan.tape_route.clone(),
    };
    let (entry, used, dropped) = read_minute_partition(
        &history.root,
        history.market,
        date,
        close_ns,
        now,
        Some(&history.instruments),
        &label,
        None,
    )?;
    for reason in dropped {
        report.dropped += 1;
        report.note(reason);
    }
    Ok((entry, used))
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

/// Admits the newest `capacity` bars of `series` older than the store's
/// oldest held bar of the lane (module doc, "Into the bar store"); the newest
/// one taken as a fact for common truth when the lane was empty.
#[allow(clippy::too_many_arguments)]
fn admit(
    bars: &mut BarStore,
    instrument: &str,
    timeframe: Timeframe,
    route: &str,
    capacity: usize,
    series: &BTreeMap<i64, HeldBar>,
    plan: &LaneSeedPlan,
    market: MarketId,
    now: Time,
    report: &mut IntradaySeedReport,
) -> Result<Option<NormalizedFact>, SourceError> {
    let floor = bars
        .completed(instrument, timeframe)
        .next()
        .map(|held| held.provenance.occurred_at_ns);
    let capability = CapabilityId(format!("{OHLCV_FAMILY}.{}", timeframe.code()));
    let skip = series.len().saturating_sub(capacity);
    report.beyond_capacity += skip;
    let mut newest = None;
    for bar in series.values().skip(skip) {
        if floor.is_some_and(|floor| bar.provenance.occurred_at_ns >= floor) {
            report.behind_held += 1;
            continue;
        }
        let fact = derived_fact(bar, &plan.provider, instrument, market, route)
            .map_err(|refused| SourceError::Row(format!("{instrument} {capability}: {refused}")))?;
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
            Err(refused) => {
                report.store_refused += 1;
                report.note(format!(
                    "{instrument} {capability}: the bar store refused: {refused}"
                ));
            }
        }
    }
    Ok(if floor.is_none() { newest } else { None })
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
