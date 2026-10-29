//! `scan-setups` — the [R]-lane measurement of the expanded discovery screens
//! (`docs/research/2026-10-04-scan-setups/README.md` §6): every instrument of a market is judged
//! as of past sessions (`stock_data::screen::setups::scan` on the bars up to and including that
//! session — nothing after it), bucketed (candidate / ready / watch) and then followed through
//! the next `horizon` sessions under each setup's timing rule (`setups::track`).
//!
//! Read-only: the bars come from the canonical lake on the market's back-adjusted basis (the
//! `edge` command's view, DAT-13); a lane whose view still cuts inside the window the scan reads
//! or the horizon is skipped and counted. The rows go to Parquet files the caller names, never to
//! the lake. Nothing here is a signal, score or order input.
//!
//! Point in time at the judged session `T`: the setups read the bars up to `T` only; the liquidity
//! floors read the 20 sessions up to `T` (turnover is basis-free — the view divides volume by the
//! price multiplier); the price floor reads the **as-traded** close at `T` (the adjusted close
//! divided by the view's multiplier), so a reverse split after `T` does not lift a sub-floor price
//! over it. One run keeps every instrument over the lowest floor and states each floor of the
//! design (§4) from the same rows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use arrow::array::{ArrayRef, BooleanArray, Float64Array, Int32Array, StringArray, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use stock_data::adjust::Ratio;
use stock_data::bar::{Bar, to_f64};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::edge::events::CensorReason;
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, Segment, series_segments};
use stock_data::screen::patterns::daily;
use stock_data::screen::pyf::{Ohlcv, ohlcv_of};
use stock_data::screen::setups::{self, SETUP_RULE, ScanContext, SetupHit, Track};
use stock_data::structure::breakout::{momentum_52w_facts, rectangle_facts};
use stock_domain::market::MarketId;
use stock_lake::daily_values::{DailyValue, DailyValueBook};
use stock_strategy::universe::{GATE_TURNOVER_MIN_SESSIONS, GATE_TURNOVER_SESSIONS};

use crate::bars::BarsLoad;
use crate::edge::{MarketBasis, instrument_view};
use crate::error::{Result, invalid};

/// Bars a judged session needs behind it, its own included: the setups judge's minimum
/// (`setups::JUDGE_MIN_BARS`, lead 46 C1-1 2026-10-13). A setup needing more history (the 252-bar
/// setups, A8's weeks) is absent with its own `BARS_SHORT` and the counts — the lane's other
/// setups are judged, never withheld for the longest one's need. The §2 gates admit a new listing
/// from 5 sessions; its setups say `BARS_SHORT_FOR_SETUP:<n>/<LOOKBACK>` until it has these.
pub const LOOKBACK: usize = setups::JUDGE_MIN_BARS;
/// Bars the scan reads behind a judged session at most: the weekly setup's 60 weeks (A8) besides
/// the 252-bar setups. A window never reads across a cut of the view ([`judge_window`]); a lane
/// with less history gets the setups its bars allow.
pub const SCAN_WINDOW: usize = 310;

/// Why the setups of a session are not judged ([`judge_window`]) — the cause the runner's fact
/// (`setups_unjudged`), the lake scan's skip and the desk's eligibility state, in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupsUnjudged {
    /// The lane holds `bars` < [`LOOKBACK`] bars through the session and no cut: a new listing or
    /// a short history.
    BarsShort {
        /// Bars through the session.
        bars: usize,
    },
    /// A price break the corporate-actions ledger does not explain (a cut of the view: the
    /// adjusted series bridges every explained one) leaves `bars` < [`LOOKBACK`] bars after it.
    PriceBreakUnadjusted {
        /// Bars from the cut through the session.
        bars: usize,
    },
    /// A calendar gap over `DEFAULT_GAP_DAYS` (a long halt) leaves `bars` < [`LOOKBACK`] bars
    /// after it.
    SessionGap {
        /// Bars from the gap through the session.
        bars: usize,
    },
    /// The horizon the scan follows after the session crosses a cut (the lake's research run only:
    /// its forward return would read across it).
    HorizonCut,
}

impl SetupsUnjudged {
    /// The cause code: `BARS_SHORT_FOR_SETUP:<n>/<need>`, `PRICE_BREAK_UNADJUSTED:<n>/<need>`,
    /// `SESSION_GAP_OVER_20D:<n>/<need>` (`n` bars read, `need` = [`LOOKBACK`]) or
    /// `PRICE_BREAK_IN_HORIZON`.
    pub fn code(&self) -> String {
        match self {
            Self::BarsShort { bars } => format!("{BARS_SHORT_FOR_SETUP}:{bars}/{LOOKBACK}"),
            Self::PriceBreakUnadjusted { bars } => {
                format!("{PRICE_BREAK_UNADJUSTED}:{bars}/{LOOKBACK}")
            }
            Self::SessionGap { bars } => format!("{SESSION_GAP_OVER_20D}:{bars}/{LOOKBACK}"),
            Self::HorizonCut => PRICE_BREAK_IN_HORIZON.to_string(),
        }
    }

    /// The code without its counts (the desk's eligibility code, the glossary's key).
    pub fn kind(&self) -> &'static str {
        match self {
            Self::BarsShort { .. } => BARS_SHORT_FOR_SETUP,
            Self::PriceBreakUnadjusted { .. } => PRICE_BREAK_UNADJUSTED,
            Self::SessionGap { .. } => SESSION_GAP_OVER_20D,
            Self::HorizonCut => PRICE_BREAK_IN_HORIZON,
        }
    }

    /// The scan's skip key ([`ScanRun::skips`], [`Unjudged::reason`]).
    pub fn reason(&self) -> &'static str {
        match self {
            Self::BarsShort { .. } => "short_history",
            Self::PriceBreakUnadjusted { .. } => "price_break_unadjusted",
            Self::SessionGap { .. } => "session_gap_over_20d",
            Self::HorizonCut => "price_break_in_horizon",
        }
    }
}

/// [`SetupsUnjudged::BarsShort`]'s code.
pub const BARS_SHORT_FOR_SETUP: &str = "BARS_SHORT_FOR_SETUP";
/// [`SetupsUnjudged::PriceBreakUnadjusted`]'s code.
pub const PRICE_BREAK_UNADJUSTED: &str = "PRICE_BREAK_UNADJUSTED";
/// [`SetupsUnjudged::SessionGap`]'s code.
pub const SESSION_GAP_OVER_20D: &str = "SESSION_GAP_OVER_20D";
/// [`SetupsUnjudged::HorizonCut`]'s code.
pub const PRICE_BREAK_IN_HORIZON: &str = "PRICE_BREAK_IN_HORIZON";

/// The segments of a lane read as stored — no view of it to read (the runner's lane no ledger row
/// reaches, the desk chart without a view): every KR close outside the price limit in force
/// (`kr_price_limit`, the `series_segments` rule — the lake's view of such a lane cuts there) and
/// every calendar gap over `DEFAULT_GAP_DAYS`; a US close is never a cut (a ratio the ledger names
/// nothing for is a flag, `adjust::view` "Remaining breaks"), so a US lane — and a lane already on
/// its view's basis after its last cut — is cut at its gaps only (`kr_price_limit` false). Never
/// empty for a non-empty lane.
pub fn lane_segments(bars: &[Bar], kr_price_limit: bool) -> Vec<Segment> {
    if kr_price_limit {
        return series_segments(bars, true, DEFAULT_GAP_DAYS);
    }
    let gap = DEFAULT_GAP_DAYS.saturating_mul(DAY_NS);
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..bars.len() {
        if bars[i].ts_ns().saturating_sub(bars[i - 1].ts_ns()) > gap {
            out.push(Segment {
                start,
                end: i,
                tail: CensorReason::CalendarGap,
            });
            start = i;
        }
    }
    if !bars.is_empty() {
        out.push(Segment {
            start,
            end: bars.len(),
            tail: CensorReason::SeriesEnd,
        });
    }
    out
}

/// Nanoseconds in a calendar day — the unit of the lake's calendar-gap cut.
const DAY_NS: i64 = 86_400_000_000_000;

/// The first bar of the window the setups of bar `t` are judged on — the [`SCAN_WINDOW`] bars
/// through `t`, after the last cut of the view before it (`segments`, `AdjustedSeries::segments`:
/// an unexplained price break or a calendar gap; every explained break is bridged by the
/// adjusted series) — or why `t` is not judged: under [`LOOKBACK`] bars there, or (`horizon` > 0,
/// the lake's research run) the `horizon` bars followed after `t` crossing a cut (no further than
/// the lane's last bar, `len` bars; `t < len`). One function for the scan, the runner's fact
/// (`stock-host` `derive`) and the desk chart's setups block (horizon 0), so they cannot drift
/// apart (lead 46 C1-1, 2026-10-13: a cut inside the window no longer withholds a lane whose bars
/// after it suffice).
pub fn judge_window(
    segments: &[Segment],
    t: usize,
    horizon: usize,
    len: usize,
) -> std::result::Result<usize, SetupsUnjudged> {
    let Some(at) = segments.iter().position(|s| s.start <= t && t < s.end) else {
        return Err(SetupsUnjudged::BarsShort { bars: 0 });
    };
    let segment = segments[at];
    let bars = t + 1 - segment.start;
    if bars < LOOKBACK {
        return Err(
            match at.checked_sub(1).map(|before| segments[before].tail) {
                None => SetupsUnjudged::BarsShort { bars },
                Some(CensorReason::CalendarGap) => SetupsUnjudged::SessionGap { bars },
                Some(_) => SetupsUnjudged::PriceBreakUnadjusted { bars },
            },
        );
    }
    if segment.end <= (t + horizon).min(len - 1) {
        return Err(SetupsUnjudged::HorizonCut);
    }
    Ok((t + 1).saturating_sub(SCAN_WINDOW).max(segment.start))
}

/// The 20-session turnover at bar `t` of a view's bars — the mean close × volume of
/// `t − 19 ..= t`, in the market's currency — the liquidity the floor reads; `None` with fewer
/// than 20 bars. The scan's own reading, shared with the desk's setups overlay (STR-31 §6
/// eligibility), so both state one floor.
pub fn turnover20(ohlcv: &[Ohlcv], t: usize) -> Option<f64> {
    (t + 1 >= 20 && t < ohlcv.len()).then(|| {
        ohlcv[t + 1 - 20..=t]
            .iter()
            .map(|b| b.close * b.volume)
            .sum::<f64>()
            / 20.0
    })
}

/// The as-traded close of a view bar: the adjusted close over its exact multiplier (`f64` is
/// enough for a floor test); `NaN` without a usable multiplier, which fails the price floor.
pub fn as_traded_close(close: f64, multiplier: Ratio) -> f64 {
    if multiplier.num() > 0 {
        close * multiplier.den() as f64 / multiplier.num() as f64
    } else {
        f64::NAN
    }
}

/// Whether a judged session clears the liquidity floor — the as-traded close at or over
/// `min_price` and the 20-session turnover at or over `floor`; a `NaN` is under either. Under
/// it the scan skips the lane (`below_liquidity_floor`): the facts never name it.
pub fn over_floor(close_raw: f64, turnover20: f64, min_price: f64, floor: f64) -> bool {
    !(close_raw.is_nan() || close_raw < min_price || turnover20.is_nan() || turnover20 < floor)
}

/// Cause code of a lane whose official traded value is not ready for want of sessions:
/// `TURNOVER_HISTORY_SHORT:<n>` (the runner's §2 gates' code, `n` = sessions of a known value).
pub const TURNOVER_HISTORY_SHORT: &str = "TURNOVER_HISTORY_SHORT";
/// Cause code of a lane whose official traded value is not ready because bars of a trade state
/// none (on the bar or beside it): `TURNOVER_NOT_OFFICIAL:<n>/<window>` — the data lacks the
/// value, the lane is not new.
pub const TURNOVER_NOT_OFFICIAL: &str = "TURNOVER_NOT_OFFICIAL";

/// One session of the official traded-value window ([`TurnoverReading`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SessionTurnover {
    /// The session's official traded value, money units — 0 for a session of no trade.
    Official(f64),
    /// A bar of a trade whose official value neither the bar nor the value observed beside it
    /// states: not one of the `n` — never 0, never `close × volume`.
    NotOfficial,
    /// No bar of the lane on the session (knowable at the reading): not one of the `n`.
    NoBar,
}

/// The session's official traded value of a lane's bar (the runner's
/// `universe_gate::session_turnover` and `us_universe_gate::window_from_store`): the bar's own
/// statement (`own`, `stock_data::official_value::bar_value`), else — a bar of a trade stating none
/// — the positive value observed beside it (`beside`, `daily_values.v1` knowable at the reading);
/// else [`SessionTurnover::NotOfficial`].
pub fn session_turnover(
    own: Option<f64>,
    beside: impl FnOnce() -> Option<DailyValue>,
) -> SessionTurnover {
    match own {
        Some(value) => SessionTurnover::Official(value),
        None => match beside().filter(|value| value.value_raw > 0) {
            Some(value) => SessionTurnover::Official(value.amount()),
            None => SessionTurnover::NotOfficial,
        },
    }
}

/// The liquidity floor's reading of the official traded value — the runner's §2 rule for both
/// markets (owner 2026-10-13 05:0x; `stock-host` `composition/universe_gate.rs` `mean_turnover`,
/// `stock_strategy::us_universe::us_floors`): the mean over the sessions of a known official value
/// among the [`GATE_TURNOVER_SESSIONS`] sessions through the judged one, judged when that `n` is at
/// least [`GATE_TURNOVER_MIN_SESSIONS`]; fewer is not ready — never a pass, never 0, never the
/// `close × volume` proxy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnoverReading {
    /// The mean, money units; `None` when fewer than [`GATE_TURNOVER_MIN_SESSIONS`] sessions had a
    /// known value.
    pub mean: Option<f64>,
    /// Sessions of a known official value (`n`; a no-trade session counts, as 0).
    pub known: usize,
    /// Sessions with a bar of a trade but no official value.
    pub not_official: usize,
    /// Sessions without a bar, and the sessions a window shorter than [`GATE_TURNOVER_SESSIONS`]
    /// lacks.
    pub no_bar: usize,
}

impl TurnoverReading {
    /// The reading of a window of at most [`GATE_TURNOVER_SESSIONS`] sessions (any further ones are
    /// not read).
    pub fn of(window: impl IntoIterator<Item = SessionTurnover>) -> TurnoverReading {
        let mut reading = TurnoverReading {
            mean: None,
            known: 0,
            not_official: 0,
            no_bar: 0,
        };
        let mut sum = 0.0_f64;
        for session in window.into_iter().take(GATE_TURNOVER_SESSIONS) {
            match session {
                SessionTurnover::Official(value) => {
                    sum += value;
                    reading.known += 1;
                }
                SessionTurnover::NotOfficial => reading.not_official += 1,
                SessionTurnover::NoBar => reading.no_bar += 1,
            }
        }
        reading.no_bar +=
            GATE_TURNOVER_SESSIONS - (reading.known + reading.not_official + reading.no_bar);
        reading.mean =
            (reading.known >= GATE_TURNOVER_MIN_SESSIONS).then(|| sum / reading.known as f64);
        reading
    }

    /// Why the reading is not ready, `None` when it is: [`TURNOVER_NOT_OFFICIAL`]`:<n>/<window>`
    /// when a bar of a trade lacked the value, else [`TURNOVER_HISTORY_SHORT`]`:<n>`.
    pub fn not_ready_code(&self) -> Option<String> {
        if self.mean.is_some() {
            None
        } else if self.not_official > 0 {
            Some(format!(
                "{TURNOVER_NOT_OFFICIAL}:{}/{GATE_TURNOVER_SESSIONS}",
                self.known
            ))
        } else {
            Some(format!("{TURNOVER_HISTORY_SHORT}:{}", self.known))
        }
    }
}

/// What the liquidity floor of a run compares.
#[derive(Clone, Debug)]
pub enum FloorBasis {
    /// The 20-bar mean close × volume ([`turnover20`]) — the research measurement's floors (design
    /// §4), unchanged.
    Proxy,
    /// The mean official traded value ([`TurnoverReading`], the runner's §2 rule) over the market
    /// calendar's sessions: each session's the lane's bar's own statement
    /// ([`crate::bars::RawBar::official_value`]), else the value `values` holds of it — both
    /// knowable at `cutoff_ns`. A lane whose reading is not ready at a judged session is not
    /// judged and is stated with its cause ([`ScanRun::not_ready`]).
    Official {
        /// The official values observed beside the bars (`daily_values.v1`), read for the market.
        values: Arc<DailyValueBook>,
        /// The reading's knowledge instant, UTC ns: bars and values knowable by then.
        cutoff_ns: i64,
    },
}

/// Lanes a date needs a bar on to be a market session (`tag_edge::MIN_SESSION_INSTRUMENTS`, the
/// legacy archive's 100-close probe): one stray lane's bar on a date the market's D1 has not been
/// ingested for yet (2026-10-06: 1 KR lane of 2,660) must not become the latest session.
pub const MIN_SESSION_LANES: usize = 100;

/// The sessions (ascending) of `lanes_on` (date → lanes with a bar) holding at least `min` lanes.
pub fn session_calendar(lanes_on: &BTreeMap<i32, usize>, min: usize) -> Vec<i32> {
    lanes_on
        .iter()
        .filter(|&(_, &n)| n >= min)
        .map(|(&d, _)| d)
        .collect()
}

/// What the measurement is asked.
#[derive(Clone, Debug)]
pub struct ScanParams {
    /// Sessions before the market's latest session to judge at (e.g. `[20, 25, 30]`).
    pub offsets: Vec<usize>,
    /// Sessions followed after each judged one.
    pub horizon: usize,
    /// Liquidity floors (20-session mean close × volume, in the market's currency), ascending:
    /// the run keeps every instrument at or over the lowest and states each.
    pub floors: Vec<f64>,
    /// The design's primary floor (one of `floors`): the full tables are stated at it.
    pub primary_floor: f64,
    /// Minimum as-traded close at the judged session (US penny filter; 0 for KR).
    pub min_price: f64,
    /// Instruments allowed (`None` = every lane); the US common-stock master.
    pub allow: Option<HashSet<String>>,
    /// Instruments never judged (index series).
    pub exclude: HashSet<String>,
    /// What the floors compare: the proxy (the research measurement) or the official traded value
    /// (the published setup facts, `setup_facts`).
    pub floor_basis: FloorBasis,
    /// What the judge reads beyond the bars ([`ScanFeeds`], FLOW-1018 §1-5 — F4); `None` (the
    /// research runs) = F4 absent with `EVENTS_UNSTATED`.
    pub feeds: Option<Arc<ScanFeeds>>,
}

/// What the judge reads beyond the bars (`setups::ScanContext`, rule `.8` — F4 alone reads it),
/// per instrument: the receipt days of its filings of the reduce categories
/// (`stock_strategy::disclosure::REDUCE_CATEGORIES` — 감자 · 불성실공시 · 유증 · CB/BW, an SEC 8-K
/// 3.02 / 3.03 and a counted offering form read as them) and how far back its feed is complete, and
/// the quality gate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanFeeds {
    /// Ticker → the receipt days (`Date32`, ascending) of its reduce-category filings known by the
    /// run's cutoff — the judge counts one from the first session on or after its day.
    pub adverse: HashMap<String, Vec<i32>>,
    /// Ticker → the day its adverse feed is complete from (KR the DART list's, the market's; US
    /// its filer's read); absent = not collected.
    pub adverse_since: HashMap<String, i32>,
    /// Ticker → the quality gate (the junk filter passed and the cash quality, FLOW-1018 §1-1);
    /// absent = not stated, F4 absent with `QUALITY_UNSTATED` — the first filter's judgement
    /// (T1.1) states it.
    pub quality: HashMap<String, bool>,
}

impl ScanFeeds {
    /// The judge's context for `id` at the last session of `days` ([`f4_context`]).
    pub fn context<'a>(&'a self, id: &str, days: &[i32]) -> ScanContext<'a> {
        f4_context(
            self.adverse.get(id).map(Vec::as_slice),
            self.adverse_since.get(id).copied(),
            self.quality.get(id).copied(),
            days,
        )
    }
}

/// F4's quality gate (FLOW-1018 §1-5 ②, the one definition every producer states it by): the
/// first filter passed — the junk filter's run read and no rule of it holds (rules not judged do
/// not fail it: that is the first filter passed, `stock-host` `junk_filter::JunkVerdict::passed`)
/// — and the cash quality (STRATEGY §3-2a: operating cash flow and operating profit over zero on
/// the newest annual statement, the story run's `q_cash_quality`). A known failure of either
/// decides it; otherwise a side not stated leaves it not stated (F4 `QUALITY_UNSTATED`).
pub const fn f4_quality(junk_passed: Option<bool>, cash_quality: Option<bool>) -> Option<bool> {
    match (junk_passed, cash_quality) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// F4's context at the last session of `days` (`setups::ScanContext`, the lake's and the
/// runner's one reading): the instrument's adverse days (`adverse`, receipt days `Date32`) when
/// its feed is complete (`since`) over the F4 window — the [`setups::F4_EVENT_SESSIONS`]
/// sessions before the judged one; a feed that cannot show the window is not "no filing"
/// (`EVENTS_UNSTATED`) — and its quality gate as stated.
pub fn f4_context<'a>(
    adverse: Option<&'a [i32]>,
    since: Option<i32>,
    quality: Option<bool>,
    days: &[i32],
) -> ScanContext<'a> {
    let from = days
        .len()
        .checked_sub(1 + setups::F4_EVENT_SESSIONS)
        .map_or(days.first().copied(), |i| days.get(i).copied());
    let covered = matches!((since, from), (Some(since), Some(from)) if since <= from);
    ScanContext {
        adverse_days: covered.then(|| adverse.unwrap_or(&[])),
        quality_ok: quality,
    }
}

/// The F4 feeds of `market` for the instruments `ids` as of `clock` (module doc of
/// [`ScanFeeds`]): KR the DART list's titles, complete since the list's first complete day; US
/// the SEC filings list's 8-Ks and counted offering forms, each ticker's filer read deciding its
/// window. A source not collected leaves every instrument uncovered. The quality gate is not
/// stated here (T1.1).
///
/// # Errors
///
/// An unreadable partition or bucket.
pub fn adverse_feeds<'a>(
    analysis: &Path,
    market: MarketId,
    ids: impl Iterator<Item = &'a str>,
    clock: crate::screen_inputs::Clock,
) -> Result<ScanFeeds> {
    use stock_strategy::disclosure::{classify, classify_offering};
    // The F4 window is 20 sessions: 45 calendar days hold it with holidays to spare.
    let from_day = clock.as_of - 45;
    let mut feeds = ScanFeeds::default();
    match market {
        MarketId::Kr => {
            let Some(dart) = crate::screen_sources::read_dart_shared(analysis, clock, from_day)?
            else {
                return Ok(feeds);
            };
            for id in ids {
                let mut days: Vec<i32> = dart
                    .by_ticker
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter(|filing| classify(&filing.title).reduces())
                    .map(|filing| filing.day)
                    .collect();
                days.sort_unstable();
                days.dedup();
                if let Some(since) = dart.since {
                    feeds.adverse_since.insert(id.to_owned(), since);
                }
                feeds.adverse.insert(id.to_owned(), days);
            }
        }
        MarketId::Us => {
            let Some(book) = crate::screen_sources::read_sec_shared(analysis, clock, from_day)?
            else {
                return Ok(feeds);
            };
            for id in ids {
                let cik = book.cik_of.get(id).copied();
                let mut days: Vec<i32> = book
                    .of(cik, from_day)
                    .filter(|filing| {
                        classify_offering(&filing.text)
                            .unwrap_or_else(|| classify(&filing.text))
                            .reduces()
                    })
                    .map(|filing| filing.day)
                    .collect();
                days.sort_unstable();
                days.dedup();
                if let Ok(since) = book.window(cik, from_day, clock.cutoff_ns) {
                    feeds.adverse_since.insert(id.to_owned(), since);
                }
                feeds.adverse.insert(id.to_owned(), days);
            }
        }
    }
    Ok(feeds)
}

/// One setup of one instrument at one judged session, with its path.
#[derive(Clone, Debug)]
pub struct Row {
    pub as_of: i32,
    pub offset: usize,
    pub instrument: String,
    pub turnover20: f64,
    pub hit: SetupHit,
    /// C6's surge-day low (`daily::detect_momentum_pullback`'s, the level the anchor study reads;
    /// rule `.4`'s C6 invalidation line is no longer it); `None` for every other setup.
    pub surge_low: Option<f64>,
    pub track: Track,
    pub net: Option<f64>,
    /// The instrument's own `T → T + horizon` close-to-close return (the selection, held
    /// regardless of the setup's fill and exit).
    pub fwd: Option<f64>,
}

/// One instrument that passed the lowest floor at one judged session (the universe the counts
/// and the median are taken over).
#[derive(Clone, Debug)]
pub struct Member {
    pub as_of: i32,
    pub offset: usize,
    pub instrument: String,
    pub turnover20: f64,
    /// The official traded-value reading the floor compared ([`FloorBasis::Official`]); `None` in
    /// a proxy run.
    pub official: Option<TurnoverReading>,
    /// As-traded close at `T`.
    pub close_raw: f64,
    /// `close[T + horizon] / close[T] − 1` on the adjusted basis; `None` when the horizon is not
    /// complete.
    pub fwd: Option<f64>,
    /// The runner's two screens (`D1_BREAKOUT_DETECTORS_V1`: `Momentum52wFacts::is_breakout`,
    /// `RectangleFacts::is_rectangle_breakout` — what `detection()` admits) confirm here.
    pub baseline: bool,
}

/// An instrument over the lowest floor at a judged session that could not be judged (short
/// history, a price break or gap in the window) — `Unknown`, not "no setup".
#[derive(Clone, Debug)]
pub struct Unjudged {
    pub as_of: i32,
    pub instrument: String,
    /// The proxy ([`turnover20`]); `None` with fewer than 20 bars (an official-floor run reads a
    /// lane from 5 sessions).
    pub turnover20: Option<f64>,
    /// The official traded-value reading the floor compared ([`FloorBasis::Official`]); `None` in
    /// a proxy run.
    pub official: Option<TurnoverReading>,
    pub reason: &'static str,
}

/// A lane whose official traded value the floor could not judge at a judged session
/// ([`FloorBasis::Official`]): neither judged nor a member — its cause stated, never read as under
/// or over the floor.
#[derive(Clone, Debug)]
pub struct TurnoverNotReady {
    /// The judged session (`Date32`).
    pub as_of: i32,
    /// The lane.
    pub instrument: String,
    /// [`TurnoverReading::not_ready_code`].
    pub code: String,
    /// What was read.
    pub reading: TurnoverReading,
    /// The proxy at the session ([`turnover20`]; `None` with fewer than 20 bars) — what a proxy
    /// floor would have compared.
    pub turnover20: Option<f64>,
}

/// Why lanes were not judged, by reason and session.
#[derive(Clone, Debug, Default)]
pub struct Skips {
    pub by_reason: BTreeMap<String, usize>,
}

impl Skips {
    fn add(&mut self, why: &str) {
        *self.by_reason.entry(why.to_string()).or_default() += 1;
    }
}

/// The run: rows, the judged universe per session and the skips.
#[derive(Debug, Default)]
pub struct ScanRun {
    pub market: String,
    /// `(offset, Date32)` of every judged session.
    pub sessions: Vec<(usize, i32)>,
    pub rows: Vec<Row>,
    /// Every instrument over the lowest floor, per judged session.
    pub members: Vec<Member>,
    /// Over the lowest floor but not judgeable, per judged session.
    pub unjudged: Vec<Unjudged>,
    /// Lanes whose official traded value was not ready, per judged session
    /// ([`FloorBasis::Official`]; empty in a proxy run).
    pub not_ready: Vec<TurnoverNotReady>,
    pub skips: Skips,
    /// Round-trip cost fraction applied to `net`.
    pub round_trip_cost: f64,
    /// The floors stated (ascending) and the primary one.
    pub floors: Vec<f64>,
    pub primary_floor: f64,
    pub horizon: usize,
    /// The market's latest session in the lake (the watermark the offsets count back from).
    pub latest_session: i32,
}

/// Round trip of one long position as a fraction of notional: commission both sides, the
/// sell-side tax/fee, slippage both sides (`stock_data::cost` 2026 schedules; US TAF omitted).
pub fn round_trip_cost(market: &str) -> Result<f64> {
    let k = |e: stock_data::error::KernelError| invalid(e.to_string());
    Ok(if market == "KR" {
        let m = KrCostModel::default_2026().map_err(k)?;
        2.0 * to_f64(m.commission_rate()) + to_f64(m.tax_rate()) + 2.0 * to_f64(m.slippage_rate())
    } else {
        let m = UsCostModel::default_2026().map_err(k)?;
        2.0 * to_f64(m.commission_rate())
            + to_f64(m.sec_fee_rate())
            + 2.0 * to_f64(m.slippage_rate())
    })
}

/// Every instrument of `bars` judged at the requested sessions on `threads` workers.
pub fn run(
    market: &str,
    bars: &BarsLoad,
    basis: &MarketBasis,
    params: &ScanParams,
    threads: usize,
) -> Result<ScanRun> {
    let tz = crate::time::market_tz(market)?;
    let cost = round_trip_cost(market)?;
    let money_floor = setup_money_floor(market);
    // The market calendar: the dates at least `MIN_SESSION_LANES` judged lanes hold a bar on (the
    // excluded index series — committed ahead of the board, e.g. KOSPI the evening of the
    // session — never count).
    let mut lanes_on: BTreeMap<i32, usize> = BTreeMap::new();
    for (_, lane) in bars
        .series
        .iter()
        .filter(|(id, _)| !params.exclude.contains(id.as_str()))
    {
        let days: BTreeSet<i32> = lane
            .iter()
            .filter_map(|b| crate::time::session_date(tz, b.ts_ns).map(crate::time::date32))
            .collect();
        for d in days {
            *lanes_on.entry(d).or_default() += 1;
        }
    }
    let calendar = session_calendar(&lanes_on, MIN_SESSION_LANES);
    let sessions: Vec<(usize, i32)> = params
        .offsets
        .iter()
        .filter_map(|&o| calendar.len().checked_sub(1 + o).map(|i| (o, calendar[i])))
        .collect();
    if sessions.is_empty() {
        return Err(invalid(
            "scan-setups: the calendar is shorter than the offsets",
        ));
    }
    let mut ids: Vec<&String> = bars
        .series
        .keys()
        .filter(|id| !params.exclude.contains(id.as_str()))
        .collect();
    ids.sort_unstable();
    let mut floors = params.floors.clone();
    floors.sort_by(f64::total_cmp);
    if floors.is_empty() || !floors.contains(&params.primary_floor) {
        return Err(invalid(
            "scan-setups: the primary floor must be one of the floors",
        ));
    }
    // The official values are keyed by market (`daily_values.v1`): a proxy run reads none.
    let market_id = match params.floor_basis {
        FloorBasis::Proxy => None,
        FloorBasis::Official { .. } => Some(
            MarketId::from_code(market)
                .map_err(|e| invalid(format!("scan-setups: market {market}: {e}")))?,
        ),
    };
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Row>> = Mutex::new(Vec::new());
    let members: Mutex<Vec<Member>> = Mutex::new(Vec::new());
    let unjudged: Mutex<Vec<Unjudged>> = Mutex::new(Vec::new());
    let not_ready: Mutex<Vec<TurnoverNotReady>> = Mutex::new(Vec::new());
    let skips: Mutex<Skips> = Mutex::new(Skips::default());
    let sessions = Arc::new(sessions);
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let (mut local_rows, mut local_skips) = (Vec::new(), Skips::default());
                let mut local_members: Vec<Member> = Vec::new();
                let mut local_unjudged: Vec<Unjudged> = Vec::new();
                let mut local_not_ready: Vec<TurnoverNotReady> = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(id) = ids.get(i) else { break };
                    one(
                        id,
                        tz,
                        &bars.series[*id],
                        bars.volume_unknown.get(*id),
                        &bars.sources,
                        basis,
                        params,
                        floors[0],
                        money_floor,
                        &sessions,
                        &calendar,
                        market_id,
                        cost,
                        &mut local_rows,
                        &mut local_skips,
                        &mut local_members,
                        &mut local_unjudged,
                        &mut local_not_ready,
                    );
                }
                rows.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local_rows);
                members
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local_members);
                unjudged
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local_unjudged);
                not_ready
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local_not_ready);
                let mut s = skips.lock().unwrap_or_else(PoisonError::into_inner);
                for (k, v) in local_skips.by_reason {
                    *s.by_reason.entry(k).or_default() += v;
                }
            });
        }
    });
    let mut rows = rows.into_inner().unwrap_or_else(PoisonError::into_inner);
    rows.sort_by(|a, b| {
        (a.as_of, &a.instrument, a.hit.setup, a.hit.timing).cmp(&(
            b.as_of,
            &b.instrument,
            b.hit.setup,
            b.hit.timing,
        ))
    });
    let mut members = members.into_inner().unwrap_or_else(PoisonError::into_inner);
    members.sort_by(|a, b| (a.as_of, &a.instrument).cmp(&(b.as_of, &b.instrument)));
    let mut unjudged = unjudged
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    unjudged.sort_by(|a, b| (a.as_of, &a.instrument).cmp(&(b.as_of, &b.instrument)));
    let mut not_ready = not_ready
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    not_ready.sort_by(|a, b| (a.as_of, &a.instrument).cmp(&(b.as_of, &b.instrument)));
    Ok(ScanRun {
        market: market.to_string(),
        sessions: sessions.to_vec(),
        rows,
        members,
        unjudged,
        not_ready,
        skips: skips.into_inner().unwrap_or_else(PoisonError::into_inner),
        round_trip_cost: cost,
        floors,
        primary_floor: params.primary_floor,
        horizon: params.horizon,
        latest_session: calendar.last().copied().unwrap_or_default(),
    })
}

/// The setup whose rows carry `surge_low`.
const C6: &str = "C6_SURGE_PULLBACK";

/// The money floor the setups judge C6's surge day under (`setups::scan`): KR's stated floor
/// (`daily::KRW_MONEY_FLOOR`, the legacy engine's), none for any other market — no guessed
/// conversion (rule `.4`, decision D-5: no C6 there).
pub fn setup_money_floor(market: &str) -> Option<f64> {
    (market == "KR").then_some(stock_data::screen::patterns::daily::KRW_MONEY_FLOOR)
}

#[allow(clippy::too_many_arguments)]
fn one(
    id: &str,
    tz: chrono_tz::Tz,
    raw: &[crate::bars::RawBar],
    volume_unknown: Option<&BTreeSet<i64>>,
    sources: &[String],
    basis: &MarketBasis,
    params: &ScanParams,
    lowest_floor: f64,
    money_floor: Option<f64>,
    sessions: &[(usize, i32)],
    calendar: &[i32],
    market_id: Option<MarketId>,
    cost: f64,
    rows: &mut Vec<Row>,
    skips: &mut Skips,
    members: &mut Vec<Member>,
    unjudged: &mut Vec<Unjudged>,
    not_ready: &mut Vec<TurnoverNotReady>,
) {
    if params.allow.as_ref().is_some_and(|a| !a.contains(id)) {
        skips.add("not_in_allow_list");
        return;
    }
    let (view, days) = match instrument_view(id, tz, raw, sources, basis) {
        Ok(v) => v,
        Err(_) => {
            skips.add("view_error");
            return;
        }
    };
    if view.lookahead_risk {
        // Migrated history adjusted past the view's last date (DAT-13): judged, and counted.
        skips.add("note:lookahead_risk_view_judged");
    }
    let kernel = view.kernel_bars();
    let segments = view.segments(DEFAULT_GAP_DAYS);
    let ohlcv: Vec<Ohlcv> = ohlcv_of(&kernel);
    let index: HashMap<i32, usize> = days.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    // The sessions whose kernel volume is unknown (`bars::apply_regular_volume`): a window that
    // reads one is not judged — never at the daily volume, never at 0.
    let unknown_days: BTreeSet<i32> = volume_unknown
        .into_iter()
        .flatten()
        .filter_map(|ts| crate::time::session_date(tz, *ts).map(crate::time::date32))
        .collect();
    let volume_unknown_at: Vec<bool> = days.iter().map(|d| unknown_days.contains(d)).collect();
    for &(offset, day) in sessions {
        let Some(&t) = index.get(&day) else {
            skips.add("no_bar_on_session");
            continue;
        };
        // The 20-session turnover whenever the bars allow it: an unjudgeable lane over the floor is
        // stated (`Unjudged`), one under it is simply out of range.
        let turnover = turnover20(&ohlcv, t);
        // The official reading (`FloorBasis::Official`), the floor's value in its place; a lane
        // whose reading is not ready is stated with its cause, neither over nor under the floor.
        let official = match (&params.floor_basis, market_id) {
            (FloorBasis::Official { values, cutoff_ns }, Some(market)) => Some(official_reading(
                id, raw, tz, calendar, day, market, values, *cutoff_ns,
            )),
            _ => None,
        };
        if let Some((reading, code)) =
            official.and_then(|reading| reading.not_ready_code().map(|code| (reading, code)))
        {
            skips.add("turnover_not_ready");
            not_ready.push(TurnoverNotReady {
                as_of: day,
                instrument: id.to_string(),
                code,
                reading,
                turnover20: turnover,
            });
            continue;
        }
        let floor_value = match official {
            Some(reading) => reading.mean,
            None => turnover,
        };
        let mut unjudgeable = |why: &'static str| {
            skips.add(why);
            if floor_value.is_some_and(|value| value >= lowest_floor) {
                unjudged.push(Unjudged {
                    as_of: day,
                    instrument: id.to_string(),
                    turnover20: turnover,
                    official,
                    reason: why,
                });
            }
        };
        // The bars after the last cut, at least `LOOKBACK` of them, and the horizon inside their
        // segment (`judge_window`).
        let from = match judge_window(&segments, t, params.horizon, kernel.len()) {
            Ok(from) => from,
            Err(why) => {
                unjudgeable(why.reason());
                continue;
            }
        };
        let end = (t + params.horizon).min(kernel.len() - 1);
        if volume_unknown_at[from..=end].iter().any(|&unknown| unknown) {
            unjudgeable("regular_volume_unknown");
            continue;
        }
        let turnover = turnover.unwrap_or(f64::NAN);
        let close_raw = as_traded_close(ohlcv[t].close, view.bars[t].multiplier);
        if !over_floor(
            close_raw,
            floor_value.unwrap_or(f64::NAN),
            params.min_price,
            lowest_floor,
        ) {
            skips.add("below_liquidity_floor");
            continue;
        }
        let fwd = (t + params.horizon < ohlcv.len() && ohlcv[t].close > 0.0)
            .then(|| ohlcv[t + params.horizon].close / ohlcv[t].close - 1.0);
        let window = &kernel[from..=t];
        let baseline = momentum_52w_facts(window, None)
            .ok()
            .flatten()
            .is_some_and(|f| f.is_breakout)
            || rectangle_facts(window, None)
                .ok()
                .flatten()
                .is_some_and(|r| r.is_rectangle_breakout);
        members.push(Member {
            as_of: day,
            offset,
            instrument: id.to_string(),
            turnover20: turnover,
            official,
            close_raw,
            fwd,
            baseline,
        });
        // FLOW-1018 §1-5: F4 reads the instrument's adverse filings and its quality gate.
        let judged_days = &days[from..=t];
        let context = params
            .feeds
            .as_deref()
            .map_or(ScanContext::NONE, |feeds| feeds.context(id, judged_days));
        let hits = setups::scan_in(window, judged_days, money_floor, &context);
        // C6's surge-day low: the detector the judge read, on the same window and floor (read
        // only when C6 holds).
        let surge_low = hits
            .iter()
            .any(|h| h.setup == C6)
            .then(
                || match daily::detect_momentum_pullback(&ohlcv[from..=t], money_floor) {
                    Some(daily::Outcome::Decided(m)) if m.surge_idx.is_some() => Some(m.surge_low),
                    _ => None,
                },
            )
            .flatten();
        let after = &ohlcv[t + 1..=end];
        for hit in hits {
            let track = setups::track(&hit, after);
            let net = track.gross.map(|g| g - cost);
            let surge_low = surge_low.filter(|_| hit.setup == C6);
            rows.push(Row {
                as_of: day,
                offset,
                instrument: id.to_string(),
                turnover20: turnover,
                hit,
                surge_low,
                track,
                net,
                fwd,
            });
        }
    }
}

/// The official traded-value reading ([`FloorBasis::Official`]) of lane `id` (`raw`, its stored
/// bars) at session `day`: the [`GATE_TURNOVER_SESSIONS`] sessions of `calendar` through `day` —
/// each the lane's bar of that session knowable at `cutoff_ns` ([`session_turnover`]: its own
/// statement, else the value `values` holds of it knowable then), [`SessionTurnover::NoBar`] when
/// it has none.
#[allow(clippy::too_many_arguments)]
fn official_reading(
    id: &str,
    raw: &[crate::bars::RawBar],
    tz: chrono_tz::Tz,
    calendar: &[i32],
    day: i32,
    market: MarketId,
    values: &DailyValueBook,
    cutoff_ns: i64,
) -> TurnoverReading {
    let end = calendar.partition_point(|session| *session <= day);
    let window = &calendar[end.saturating_sub(GATE_TURNOVER_SESSIONS)..end];
    let Some(&first) = window.first() else {
        return TurnoverReading::of(std::iter::empty());
    };
    // The lane's bars of the window's sessions, newest back (one bar per session in a load).
    let mut by_session: HashMap<i32, &crate::bars::RawBar> = HashMap::new();
    for bar in raw.iter().rev() {
        let Some(session) = crate::time::session_date(tz, bar.ts_ns).map(crate::time::date32)
        else {
            continue;
        };
        if session < first {
            break;
        }
        if bar.available_ns <= cutoff_ns && session <= day {
            by_session.entry(session).or_insert(bar);
        }
    }
    TurnoverReading::of(
        window
            .iter()
            .rev()
            .map(|session| match by_session.get(session) {
                None => SessionTurnover::NoBar,
                Some(bar) => session_turnover(bar.official_value, || {
                    crate::time::date_of(*session)
                        .and_then(|date| values.value(market, id, date, cutoff_ns))
                }),
            }),
    )
}

/// The rows as one Parquet file (zstd), the rule version in the file metadata.
pub fn write_parquet(run: &ScanRun, path: &Path) -> Result<()> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("as_of", DataType::Int32, false),
        Field::new("offset", DataType::UInt32, false),
        Field::new("instrument", DataType::Utf8, false),
        Field::new("turnover20", DataType::Float64, false),
        Field::new("setup", DataType::Utf8, false),
        Field::new("archetype", DataType::Utf8, false),
        Field::new("playbook", DataType::Utf8, false),
        Field::new("timing", DataType::Utf8, false),
        Field::new("bucket", DataType::Utf8, false),
        Field::new("fired", DataType::Boolean, false),
        Field::new("close", DataType::Float64, false),
        Field::new("entry", DataType::Float64, false),
        Field::new("invalidation", DataType::Float64, false),
        Field::new("surge_low", DataType::Float64, true),
        Field::new("hard_stop", DataType::Float64, false),
        Field::new("atr", DataType::Float64, false),
        Field::new("outcome", DataType::Utf8, false),
        Field::new("fill_after", DataType::UInt32, true),
        Field::new("end_after", DataType::UInt32, false),
        Field::new("fill", DataType::Float64, true),
        Field::new("exit", DataType::Float64, true),
        Field::new("gross", DataType::Float64, true),
        Field::new("net", DataType::Float64, true),
        Field::new("r", DataType::Float64, true),
        Field::new("mfe_r", DataType::Float64, true),
        Field::new("mae_r", DataType::Float64, true),
        Field::new("fwd", DataType::Float64, true),
    ]));
    let r = &run.rows;
    let u32_of = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let cols: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![run.market.as_str(); r.len()])),
        Arc::new(Int32Array::from_iter_values(r.iter().map(|x| x.as_of))),
        Arc::new(UInt32Array::from_iter_values(
            r.iter().map(|x| u32_of(x.offset)),
        )),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.instrument.as_str()),
        )),
        Arc::new(Float64Array::from_iter_values(
            r.iter().map(|x| x.turnover20),
        )),
        Arc::new(StringArray::from_iter_values(r.iter().map(|x| x.hit.setup))),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.hit.archetype.code()),
        )),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.hit.playbook),
        )),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.hit.timing.code()),
        )),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.hit.bucket.code()),
        )),
        Arc::new(BooleanArray::from(
            r.iter().map(|x| x.hit.fired).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from_iter_values(
            r.iter().map(|x| x.hit.close),
        )),
        Arc::new(Float64Array::from_iter_values(
            r.iter().map(|x| x.hit.entry),
        )),
        Arc::new(Float64Array::from_iter_values(
            r.iter().map(|x| x.hit.invalidation),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.surge_low).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from_iter_values(
            r.iter().map(|x| x.hit.hard_stop),
        )),
        Arc::new(Float64Array::from_iter_values(r.iter().map(|x| x.hit.atr))),
        Arc::new(StringArray::from_iter_values(
            r.iter().map(|x| x.track.outcome.code()),
        )),
        Arc::new(UInt32Array::from(
            r.iter()
                .map(|x| x.track.fill_after.map(u32_of))
                .collect::<Vec<_>>(),
        )),
        Arc::new(UInt32Array::from_iter_values(
            r.iter().map(|x| u32_of(x.track.end_after)),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.fill).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.exit).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.gross).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.net).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.r).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.mfe_r).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.track.mae_r).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            r.iter().map(|x| x.fwd).collect::<Vec<_>>(),
        )),
    ];
    write_batch(schema, cols, path)
}

/// The universe members (every instrument over the lowest floor, per judged session) as one
/// Parquet file — what the per-floor counts and the medians are taken over.
pub fn write_members_parquet(run: &ScanRun, path: &Path) -> Result<()> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("as_of", DataType::Int32, false),
        Field::new("offset", DataType::UInt32, false),
        Field::new("instrument", DataType::Utf8, false),
        Field::new("turnover20", DataType::Float64, false),
        Field::new("close_raw", DataType::Float64, false),
        Field::new("fwd", DataType::Float64, true),
        Field::new("baseline", DataType::Boolean, false),
    ]));
    let m = &run.members;
    let cols: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![run.market.as_str(); m.len()])),
        Arc::new(Int32Array::from_iter_values(m.iter().map(|x| x.as_of))),
        Arc::new(UInt32Array::from_iter_values(
            m.iter()
                .map(|x| u32::try_from(x.offset).unwrap_or(u32::MAX)),
        )),
        Arc::new(StringArray::from_iter_values(
            m.iter().map(|x| x.instrument.as_str()),
        )),
        Arc::new(Float64Array::from_iter_values(
            m.iter().map(|x| x.turnover20),
        )),
        Arc::new(Float64Array::from_iter_values(
            m.iter().map(|x| x.close_raw),
        )),
        Arc::new(Float64Array::from(
            m.iter().map(|x| x.fwd).collect::<Vec<_>>(),
        )),
        Arc::new(BooleanArray::from(
            m.iter().map(|x| x.baseline).collect::<Vec<_>>(),
        )),
    ];
    write_batch(schema, cols, path)
}

fn write_batch(schema: Arc<Schema>, cols: Vec<ArrayRef>, path: &Path) -> Result<()> {
    let batch = RecordBatch::try_new(schema.clone(), cols).map_err(|e| invalid(e.to_string()))?;
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_key_value_metadata(Some(vec![parquet::file::metadata::KeyValue::new(
            "setup_rule".to_string(),
            SETUP_RULE.to_string(),
        )]))
        .build();
    let file = File::create(path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    let mut writer =
        ArrowWriter::try_new(file, schema, Some(props)).map_err(|e| invalid(e.to_string()))?;
    writer.write(&batch).map_err(|e| invalid(e.to_string()))?;
    writer.close().map_err(|e| invalid(e.to_string()))?;
    Ok(())
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        f64::NAN
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

/// The median of the finite values (`NaN` when none).
pub fn median(v: &[f64]) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return f64::NAN;
    }
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

/// The universe median of the `T → T + horizon` return at each judged session, over the members
/// at or over `floor`.
pub fn universe_medians(run: &ScanRun, floor: f64) -> BTreeMap<i32, f64> {
    let mut by: BTreeMap<i32, Vec<f64>> = BTreeMap::new();
    for m in run.members.iter().filter(|m| m.turnover20 >= floor) {
        if let Some(f) = m.fwd {
            by.entry(m.as_of).or_default().push(f);
        }
    }
    by.into_iter().map(|(day, v)| (day, median(&v))).collect()
}

/// One session at one floor: the universe and what the setups made of it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionCount {
    pub as_of: i32,
    pub offset: usize,
    pub floor: f64,
    pub universe: usize,
    /// Instruments with at least one setup.
    pub candidates: usize,
    /// Instruments with at least one setup ready for the next session.
    pub ready: usize,
    /// Instruments the runner's two screens confirm (`Member::baseline`).
    pub baseline_confirmed: usize,
    /// Instruments with an A1 or A2 row (confirmed or near).
    pub baseline_rows: usize,
    /// Universe median `T → T + horizon` return.
    pub universe_fwd_median: f64,
}

/// Every judged session at every floor (floors ascending, then sessions as judged).
pub fn session_counts(run: &ScanRun) -> Vec<SessionCount> {
    let mut out = Vec::new();
    for &floor in &run.floors {
        let medians = universe_medians(run, floor);
        for &(offset, day) in &run.sessions {
            let universe = run
                .members
                .iter()
                .filter(|m| m.as_of == day && m.turnover20 >= floor)
                .count();
            let baseline_confirmed = run
                .members
                .iter()
                .filter(|m| m.as_of == day && m.turnover20 >= floor && m.baseline)
                .count();
            let rows: Vec<&Row> = run
                .rows
                .iter()
                .filter(|r| r.as_of == day && r.turnover20 >= floor)
                .collect();
            let uniq = |f: &dyn Fn(&Row) -> bool| -> usize {
                rows.iter()
                    .filter(|r| f(r))
                    .map(|r| r.instrument.as_str())
                    .collect::<HashSet<_>>()
                    .len()
            };
            out.push(SessionCount {
                as_of: day,
                offset,
                floor,
                universe,
                candidates: uniq(&|_| true),
                ready: uniq(&|r| r.hit.bucket == setups::Bucket::Ready),
                baseline_confirmed,
                baseline_rows: uniq(&|r| matches!(r.hit.setup, "A1_52W_HIGH" | "A2_BOX_BREAKOUT")),
                universe_fwd_median: medians.get(&day).copied().unwrap_or(f64::NAN),
            });
        }
    }
    out
}

/// The counts the design asks (§6), as text lines: the universe at every floor and session; at
/// the primary floor, setup × timing over every judged session (fills and outcomes, R, the net
/// return against the universe median), per archetype, the overlap and the watch survival.
pub fn summary(run: &ScanRun) -> Vec<String> {
    let pct = |x: f64| x * 100.0;
    let mut out = vec![format!(
        "scan-setups {} rule={} latest_session={} round_trip_cost={:.4}% horizon={} floors={:?} primary={}",
        run.market,
        SETUP_RULE,
        crate::time::date_label(run.latest_session),
        run.round_trip_cost * 100.0,
        run.horizon,
        run.floors,
        run.primary_floor
    )];
    out.push(format!("  skips: {:?}", run.skips.by_reason));
    out.push(
        "  as_of       T-off           floor  universe  candidates  ready  watch_only  baseline_confirmed  A1A2_rows  universe_fwd_median%"
            .to_string(),
    );
    for c in session_counts(run) {
        out.push(format!(
            "  {} T-{:<3} {:>15.0} {:>9} {:>11} {:>6} {:>11} {:>19} {:>10} {:>21.2}",
            crate::time::date_label(c.as_of),
            c.offset,
            c.floor,
            c.universe,
            c.candidates,
            c.ready,
            c.candidates - c.ready,
            c.baseline_confirmed,
            c.baseline_rows,
            pct(c.universe_fwd_median),
        ));
    }
    let floor = run.primary_floor;
    let medians = universe_medians(run, floor);
    let rows: Vec<&Row> = run.rows.iter().filter(|r| r.turnover20 >= floor).collect();
    let excess =
        |r: &Row, v: Option<f64>| v.zip(medians.get(&r.as_of).copied()).map(|(x, m)| x - m);
    out.push(format!(
        "  primary floor {floor:.0} — setup × timing over {} judged sessions (filled rows for R and returns; sel = the instrument's own T→T+{} close return, every row)",
        run.sessions.len(),
        run.horizon
    ));
    out.push(
        "  setup                timing            hits ready watch | filled target  stop inval  t/o | wInv wOpen |  meanR  mfeR  maeR | gross%   net% medNet% | selMed% selExMed% netExMean%"
            .to_string(),
    );
    let mut by: BTreeMap<(&str, &str), Vec<&Row>> = BTreeMap::new();
    for r in &rows {
        by.entry((r.hit.setup, r.hit.timing.code()))
            .or_default()
            .push(r);
    }
    for ((setup, timing), rs) in &by {
        let filled: Vec<&Row> = rs
            .iter()
            .copied()
            .filter(|r| r.track.fill.is_some())
            .collect();
        let count = |o: setups::Outcome| rs.iter().filter(|r| r.track.outcome == o).count();
        let of_filled = |f: &dyn Fn(&Row) -> Option<f64>| {
            filled.iter().filter_map(|r| f(r)).collect::<Vec<f64>>()
        };
        let ready = rs
            .iter()
            .filter(|r| r.hit.bucket == setups::Bucket::Ready)
            .count();
        let net = of_filled(&|r| r.net);
        let sel: Vec<f64> = rs.iter().filter_map(|r| r.fwd).collect();
        let sel_excess: Vec<f64> = rs.iter().filter_map(|r| excess(r, r.fwd)).collect();
        out.push(format!(
            "  {:<20} {:<17} {:>4} {:>5} {:>5} | {:>6} {:>6} {:>5} {:>5} {:>4} | {:>4} {:>5} | {:>6.2} {:>5.2} {:>5.2} | {:>6.2} {:>6.2} {:>6.2} | {:>7.2} {:>9.2} {:>10.2}",
            setup,
            timing,
            rs.len(),
            ready,
            rs.len() - ready,
            filled.len(),
            count(setups::Outcome::Target),
            count(setups::Outcome::Stop),
            count(setups::Outcome::Invalidated),
            count(setups::Outcome::Timeout),
            count(setups::Outcome::WatchInvalidated),
            count(setups::Outcome::WatchOpen),
            mean(&of_filled(&|r| r.track.r)),
            mean(&of_filled(&|r| r.track.mfe_r)),
            mean(&of_filled(&|r| r.track.mae_r)),
            pct(mean(&of_filled(&|r| r.track.gross))),
            pct(mean(&net)),
            pct(median(&net)),
            pct(median(&sel)),
            pct(median(&sel_excess)),
            pct(mean(&of_filled(&|r| excess(r, r.net)))),
        ));
    }
    // Per archetype (every setup and timing of it).
    let mut by_arch: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for r in &rows {
        by_arch.entry(r.hit.archetype.code()).or_default().push(r);
    }
    for (arch, rs) in &by_arch {
        let nets: Vec<f64> = rs
            .iter()
            .filter(|r| r.track.fill.is_some())
            .filter_map(|r| r.net)
            .collect();
        out.push(format!(
            "  archetype {:<9} rows={} instruments={} filled={} meanNet%={:.2} medNet%={:.2}",
            arch,
            rs.len(),
            rs.iter()
                .map(|r| (r.as_of, r.instrument.as_str()))
                .collect::<HashSet<_>>()
                .len(),
            nets.len(),
            pct(mean(&nets)),
            pct(median(&nets)),
        ));
    }
    // Overlap: distinct setups per candidate instrument and session.
    let mut per: BTreeMap<(i32, &str), BTreeSet<&str>> = BTreeMap::new();
    for r in &rows {
        per.entry((r.as_of, r.instrument.as_str()))
            .or_default()
            .insert(r.hit.setup);
    }
    let mut hist: BTreeMap<usize, usize> = BTreeMap::new();
    for setups_of in per.values() {
        *hist.entry(setups_of.len().min(4)).or_default() += 1;
    }
    out.push(format!(
        "  overlap (distinct setups per candidate instrument and session; 4 = 4+): {hist:?}"
    ));
    // Watch survival: unfilled watch rows still valid after 5 / 10 / 20 sessions.
    let watch: Vec<&&Row> = rows
        .iter()
        .filter(|r| r.hit.bucket == setups::Bucket::Watch && r.track.fill.is_none())
        .collect();
    let alive = |k: usize| {
        watch
            .iter()
            .filter(|r| r.track.outcome == setups::Outcome::WatchOpen || r.track.end_after > k)
            .count()
    };
    out.push(format!(
        "  watch never filled: {} — still valid after 5/10/20 sessions: {} / {} / {}",
        watch.len(),
        alive(5),
        alive(10),
        alive(20)
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::screen::setups::{Archetype, Bucket, Outcome, Timing};

    /// The setups' window (`judge_window`, lead 46 C1-1): the bars after the last cut through `t`,
    /// at most `SCAN_WINDOW`, judged from `LOOKBACK` of them; a cut that leaves fewer names its
    /// kind and the counts; the horizon inside the segment.
    #[test]
    fn a_window_reads_the_bars_after_the_last_cut_from_the_judges_minimum() {
        let seg = |start, end, tail| Segment { start, end, tail };
        let end = CensorReason::SeriesEnd;
        let one = [seg(0, 500, end)];
        // One segment: the 310 bars through bar 400.
        assert_eq!(judge_window(&one, 400, 0, 500), Ok(91));
        // A cut at 200 inside that window: the 201 bars after it are judged, never withheld.
        let cut = [seg(0, 200, CensorReason::PriceBreak), seg(200, 500, end)];
        assert_eq!(judge_window(&cut, 400, 0, 500), Ok(200));
        // 59 bars after the cut: under the judge's 60 — the unexplained break is the cause.
        let short = judge_window(&cut, 258, 0, 500).unwrap_err();
        assert_eq!(short, SetupsUnjudged::PriceBreakUnadjusted { bars: 59 });
        assert_eq!(short.code(), "PRICE_BREAK_UNADJUSTED:59/60");
        assert_eq!(judge_window(&cut, 259, 0, 500), Ok(200));
        // A long halt: the gap is the cause.
        let gap = [seg(0, 200, CensorReason::CalendarGap), seg(200, 500, end)];
        assert_eq!(
            judge_window(&gap, 210, 0, 500).unwrap_err().code(),
            "SESSION_GAP_OVER_20D:11/60"
        );
        // A new listing: 12 bars, no cut — the lane is short.
        let new = judge_window(&[seg(0, 12, end)], 11, 0, 12).unwrap_err();
        assert_eq!(new.code(), "BARS_SHORT_FOR_SETUP:12/60");
        assert_eq!(new.kind(), BARS_SHORT_FOR_SETUP);
        assert_eq!(judge_window(&[seg(0, 60, end)], 59, 0, 60), Ok(0));
        // The horizon: 20 sessions after bar 400 stay before the cut at 500, 120 cross it; it
        // stops at the lane's last bar.
        let later = [seg(0, 500, CensorReason::PriceBreak), seg(500, 600, end)];
        assert_eq!(judge_window(&later, 400, 20, 600), Ok(91));
        assert_eq!(
            judge_window(&later, 400, 120, 600),
            Err(SetupsUnjudged::HorizonCut)
        );
        assert_eq!(judge_window(&one, 490, 20, 500), Ok(181));
    }

    #[test]
    fn a_date_a_handful_of_lanes_hold_is_not_a_session() {
        // 2026-10-06: 2,660 lanes on 10-02, one stray bar on 10-06 (the evening before the board).
        let lanes_on: BTreeMap<i32, usize> = [(20_726, 2_659), (20_727, 2_660), (20_732, 1)].into();
        assert_eq!(
            session_calendar(&lanes_on, MIN_SESSION_LANES),
            vec![20_726, 20_727]
        );
    }

    fn member(day: i32, id: &str, turnover: f64, fwd: Option<f64>, baseline: bool) -> Member {
        Member {
            as_of: day,
            offset: 20,
            instrument: id.to_string(),
            turnover20: turnover,
            official: None,
            close_raw: 10.0,
            fwd,
            baseline,
        }
    }

    fn row(day: i32, id: &str, setup: &'static str, turnover: f64, bucket: Bucket) -> Row {
        Row {
            as_of: day,
            offset: 20,
            instrument: id.to_string(),
            turnover20: turnover,
            hit: SetupHit {
                setup,
                archetype: Archetype::Breakout,
                playbook: "S04",
                timing: Timing::LineCross,
                entry: 10.0,
                invalidation: 9.0,
                hard_stop: 8.5,
                atr: 1.0,
                close: 9.8,
                fired: false,
                bucket,
            },
            surge_low: None,
            track: Track {
                outcome: Outcome::WatchOpen,
                fill_after: None,
                fill: None,
                exit: None,
                end_after: 20,
                gross: None,
                r: None,
                mfe_r: None,
                mae_r: None,
            },
            net: None,
            fwd: Some(0.05),
        }
    }

    /// Each floor counts the members and rows at or over it; the median is the members' own (an
    /// even count averages the middle two); a missing horizon is not a zero.
    #[test]
    fn floors_count_from_one_run_and_the_median_skips_missing_horizons() {
        let run = ScanRun {
            market: "KR".to_string(),
            sessions: vec![(20, 100)],
            rows: vec![
                row(100, "A", "A1_52W_HIGH", 6e9, Bucket::Ready),
                row(100, "A", "C4_SUPPORT_ZONE", 6e9, Bucket::Watch),
                row(100, "B", "A6_DONCHIAN_20", 1.5e9, Bucket::Watch),
            ],
            members: vec![
                member(100, "A", 6e9, Some(0.10), true),
                member(100, "B", 1.5e9, Some(-0.02), false),
                member(100, "C", 3e9, Some(0.04), false),
                member(100, "D", 2.5e9, None, false),
            ],
            floors: vec![1e9, 5e9],
            primary_floor: 5e9,
            horizon: 20,
            ..ScanRun::default()
        };
        let counts = session_counts(&run);
        assert_eq!(counts.len(), 2);
        let low = &counts[0];
        assert_eq!((low.universe, low.candidates, low.ready), (4, 2, 1));
        assert_eq!((low.baseline_confirmed, low.baseline_rows), (1, 1));
        // The fwd of A, B and C (D has none): the median of [-0.02, 0.04, 0.10].
        assert!((low.universe_fwd_median - 0.04).abs() < 1e-12);
        let high = &counts[1];
        assert_eq!((high.universe, high.candidates, high.ready), (1, 1, 1));
        assert!((high.universe_fwd_median - 0.10).abs() < 1e-12);
        assert!((median(&[1.0, 3.0, f64::NAN, 2.0, 4.0]) - 2.5).abs() < 1e-12);
        assert!(median(&[]).is_nan());
        assert!(!summary(&run).is_empty());
    }

    /// SB-70: a session's official value — the bar's own, else a positive value beside it, else
    /// not official (never 0, never the proxy).
    #[test]
    fn a_session_takes_its_bars_value_then_the_one_beside_it() {
        let beside = DailyValue {
            value_raw: 30_000,
            value_scale: 0,
            available_at_ns: 0,
            knowable_ns: 0,
            revision: 0,
            generation: 1,
        };
        assert_eq!(
            session_turnover(Some(5.0), || Some(beside)),
            SessionTurnover::Official(5.0)
        );
        assert_eq!(
            session_turnover(Some(0.0), || Some(beside)),
            SessionTurnover::Official(0.0),
            "a no-trade bar states 0 itself"
        );
        assert_eq!(
            session_turnover(None, || Some(beside)),
            SessionTurnover::Official(30_000.0)
        );
        assert_eq!(
            session_turnover(None, || Some(DailyValue {
                value_raw: 0,
                ..beside
            })),
            SessionTurnover::NotOfficial
        );
        assert_eq!(
            session_turnover(None, || None),
            SessionTurnover::NotOfficial
        );
    }

    /// SB-70: the floor's reading over the calendar's 20 sessions through the judged one — the
    /// mean of the sessions of a known official value (a no-trade session is one, as 0), judged
    /// from 5; the proxy over the floor does not lift an official mean under it; a bar not yet
    /// knowable is no bar; too few known sessions state their cause.
    #[test]
    fn the_official_reading_is_the_mean_of_known_sessions() {
        use crate::bars::RawBar;
        let tz = crate::time::market_tz("KR").expect("KR");
        let first = 20_700;
        let calendar: Vec<i32> = (first..first + 25).collect();
        let day = first + 24;
        let bar = |session: i32, official_value: Option<f64>, available_ns: i64| RawBar {
            ts_ns: crate::time::day_start_ns(tz, session).expect("a day") + 9 * 3_600_000_000_000,
            open: 10_000,
            high: 10_000,
            low: 10_000,
            close: 10_000,
            volume: 1_000_000,
            official_value,
            available_ns,
            revision: 0,
            scale: 0,
            source: 0,
        };
        let book = DailyValueBook::from_lake(None);
        let read = |raw: &[RawBar], cutoff_ns: i64| {
            official_reading(
                "000001",
                raw,
                tz,
                &calendar,
                day,
                MarketId::Kr,
                &book,
                cutoff_ns,
            )
        };
        // Every session: close × volume = ₩100억 (the proxy far over ₩10억), the official value
        // ₩2억 — one session of no trade (0), one bar of a trade without a value.
        let mut lane: Vec<RawBar> = calendar
            .iter()
            .map(|&session| bar(session, Some(2e8), 0))
            .collect();
        lane[23].official_value = Some(0.0);
        lane[22].official_value = None;
        let ohlcv: Vec<Ohlcv> = lane
            .iter()
            .map(|b| Ohlcv {
                open: 1e4,
                high: 1e4,
                low: 1e4,
                close: 1e4,
                volume: b.volume as f64,
            })
            .collect();
        assert_eq!(turnover20(&ohlcv, 24), Some(1e10));
        let reading = read(&lane, i64::MAX);
        assert_eq!(
            (reading.known, reading.not_official, reading.no_bar),
            (19, 1, 0)
        );
        assert_eq!(reading.mean, Some(18.0 * 2e8 / 19.0));
        assert!(!over_floor(1e4, reading.mean.expect("ready"), 0.0, 1e9));
        assert_eq!(reading.not_ready_code(), None);
        // The judged session's bar not yet knowable at the cutoff: no bar, not 0.
        lane[24].available_ns = 100;
        let reading = read(&lane, 99);
        assert_eq!((reading.known, reading.no_bar), (18, 1));
        // A listing of four sessions: not ready, never a pass.
        let young: Vec<RawBar> = calendar[21..]
            .iter()
            .map(|&session| bar(session, Some(5e9), 0))
            .collect();
        let reading = read(&young, i64::MAX);
        assert_eq!((reading.known, reading.no_bar, reading.mean), (4, 16, None));
        assert_eq!(
            reading.not_ready_code().as_deref(),
            Some("TURNOVER_HISTORY_SHORT:4")
        );
        // Five sessions judge.
        let five: Vec<RawBar> = calendar[20..]
            .iter()
            .map(|&session| bar(session, Some(5e9), 0))
            .collect();
        assert_eq!(read(&five, i64::MAX).mean, Some(5e9));
        // Bars of a trade without an official value: the data lacks it, the lane is not new.
        let unofficial: Vec<RawBar> = calendar
            .iter()
            .enumerate()
            .map(|(i, &session)| bar(session, (i >= 22).then_some(3e9), 0))
            .collect();
        assert_eq!(
            read(&unofficial, i64::MAX).not_ready_code().as_deref(),
            Some("TURNOVER_NOT_OFFICIAL:3/20")
        );
    }

    /// FLOW-1018 §1-5: F4 reads an instrument's adverse days only where its feed is complete over
    /// the 20 sessions before the judged one; elsewhere the feed is unstated, never "no filing".
    /// The quality gate is stated or not.
    #[test]
    fn the_f4_context_reads_a_feed_only_where_it_covers_the_window() {
        let days: Vec<i32> = (100..130).collect();
        let feeds = ScanFeeds {
            adverse: HashMap::from([("A".to_owned(), vec![120]), ("B".to_owned(), Vec::new())]),
            adverse_since: HashMap::from([("A".to_owned(), 90), ("B".to_owned(), 110)]),
            quality: HashMap::from([("A".to_owned(), true)]),
        };
        let a = feeds.context("A", &days);
        assert_eq!(a.adverse_days, Some(&[120][..]));
        assert_eq!(a.quality_ok, Some(true));
        // The window's first session is day 109: B's feed starts after it.
        assert_eq!(feeds.context("B", &days).adverse_days, None);
        assert_eq!(feeds.context("C", &days).adverse_days, None);
        assert_eq!(feeds.context("C", &days).quality_ok, None);
    }

    /// FLOW-1018 §1-5 ②: F4's quality is the first filter passed and the cash quality — a known failure of either decides it, a side
    /// not stated otherwise leaves it not stated.
    #[test]
    fn f4_quality_is_the_first_filter_and_the_cash_quality() {
        assert_eq!(f4_quality(Some(true), Some(true)), Some(true));
        assert_eq!(f4_quality(Some(false), None), Some(false), "junk decides");
        assert_eq!(
            f4_quality(None, Some(false)),
            Some(false),
            "no cash quality decides"
        );
        assert_eq!(f4_quality(Some(true), Some(false)), Some(false));
        assert_eq!(f4_quality(Some(true), None), None);
        assert_eq!(
            f4_quality(None, Some(true)),
            None,
            "no junk run: not stated"
        );
        assert_eq!(f4_quality(None, None), None);
    }
}
