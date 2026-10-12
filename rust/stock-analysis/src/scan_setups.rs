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
use stock_data::bar::to_f64;
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, Segment};
use stock_data::screen::patterns::daily;
use stock_data::screen::pyf::{Ohlcv, ohlcv_of};
use stock_data::screen::setups::{self, SETUP_RULE, SetupHit, Track};
use stock_data::structure::breakout::{momentum_52w_facts, rectangle_facts};

use crate::bars::BarsLoad;
use crate::edge::{MarketBasis, instrument_view};
use crate::error::{Result, invalid};

/// Bars a judged session needs behind it: the 252-bar setups and their averages (the universe's
/// minimum history).
pub const LOOKBACK: usize = 260;
/// Bars the scan reads behind a judged session at most: the weekly setup's 60 weeks (A8) besides
/// the 252-bar setups. The break check covers exactly this window, so no setup reads across a cut;
/// a lane with less history gets the setups its bars allow (A8 needs its weeks).
pub const SCAN_WINDOW: usize = 310;

/// Whether the window a verdict on bar `t` reads — the [`SCAN_WINDOW`] bars through `t` — and the
/// `horizon` bars followed after it (no further than the lane's last bar, `len` bars; `t < len`)
/// lie inside one segment of the view (`AdjustedSeries::segments`): the continuity gate of the
/// scan (`price_break_or_gap_in_window`, the run's horizon) and of the desk chart's setups block
/// (`PRICE_BREAK_OR_GAP_IN_WINDOW`, horizon 0) — one function, so the two cannot drift apart.
pub fn window_is_continuous(segments: &[Segment], t: usize, horizon: usize, len: usize) -> bool {
    let from = (t + 1).saturating_sub(SCAN_WINDOW);
    let end = (t + horizon).min(len - 1);
    segments.iter().any(|s| s.start <= from && s.end > end)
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
    pub turnover20: f64,
    pub reason: &'static str,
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
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Row>> = Mutex::new(Vec::new());
    let members: Mutex<Vec<Member>> = Mutex::new(Vec::new());
    let unjudged: Mutex<Vec<Unjudged>> = Mutex::new(Vec::new());
    let skips: Mutex<Skips> = Mutex::new(Skips::default());
    let sessions = Arc::new(sessions);
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let (mut local_rows, mut local_skips) = (Vec::new(), Skips::default());
                let mut local_members: Vec<Member> = Vec::new();
                let mut local_unjudged: Vec<Unjudged> = Vec::new();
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
                        cost,
                        &mut local_rows,
                        &mut local_skips,
                        &mut local_members,
                        &mut local_unjudged,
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
    Ok(ScanRun {
        market: market.to_string(),
        sessions: sessions.to_vec(),
        rows,
        members,
        unjudged,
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
    cost: f64,
    rows: &mut Vec<Row>,
    skips: &mut Skips,
    members: &mut Vec<Member>,
    unjudged: &mut Vec<Unjudged>,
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
        let mut unjudgeable = |why: &'static str| {
            skips.add(why);
            if let Some(tv) = turnover.filter(|&tv| tv >= lowest_floor) {
                unjudged.push(Unjudged {
                    as_of: day,
                    instrument: id.to_string(),
                    turnover20: tv,
                    reason: why,
                });
            }
        };
        if t + 1 < LOOKBACK {
            unjudgeable("short_history");
            continue;
        }
        let from = (t + 1).saturating_sub(SCAN_WINDOW);
        let end = (t + params.horizon).min(kernel.len() - 1);
        // One continuous segment over what the scan reads and the horizon.
        if !window_is_continuous(&segments, t, params.horizon, kernel.len()) {
            unjudgeable("price_break_or_gap_in_window");
            continue;
        }
        if volume_unknown_at[from..=end].iter().any(|&unknown| unknown) {
            unjudgeable("regular_volume_unknown");
            continue;
        }
        let turnover = turnover.unwrap_or(f64::NAN);
        let close_raw = as_traded_close(ohlcv[t].close, view.bars[t].multiplier);
        if !over_floor(close_raw, turnover, params.min_price, lowest_floor) {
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
            close_raw,
            fwd,
            baseline,
        });
        let hits = setups::scan(window, &days[from..=t], money_floor);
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

    /// The continuity gate of the scan and of the desk chart (`window_is_continuous`): the window
    /// ending at bar `t` and the horizon after it inside one segment of the view.
    #[test]
    fn a_window_is_judged_only_inside_one_segment_of_the_view() {
        use stock_data::edge::events::CensorReason;
        let seg = |start, end| Segment {
            start,
            end,
            tail: CensorReason::SeriesEnd,
        };
        // One segment over the lane: the window ending at bar 400 is inside it.
        assert!(window_is_continuous(&[seg(0, 500)], 400, 0, 500));
        // A cut at 200: the window [91 ..= 400] crosses it — the lake does not judge it.
        assert!(!window_is_continuous(
            &[seg(0, 200), seg(200, 500)],
            400,
            0,
            500
        ));
        // A cut at 100: the window [191 ..= 500] lies inside the second segment.
        assert!(window_is_continuous(
            &[seg(0, 100), seg(100, 600)],
            500,
            0,
            600
        ));
        // The horizon: 20 sessions after bar 400 stay before the cut at 500, 120 cross it.
        let cut = [seg(0, 500), seg(500, 600)];
        assert!(window_is_continuous(&cut, 400, 20, 600));
        assert!(!window_is_continuous(&cut, 400, 120, 600));
        // It stops at the lane's last bar: 20 sessions after bar 490 of a 500-bar lane.
        assert!(window_is_continuous(&[seg(0, 500)], 490, 20, 500));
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
}
