//! MEA-16 conditional outcome frequencies (`stock_data::edge`) over the canonical D1 bars —
//! **display and research only**: no trading path reads these datasets, and a weight in one
//! goes through the MEA-15 promotion route.
//!
//! * [`instrument_edge_view`] — one instrument: the back-adjusted view of its bars as of the
//!   run (`crate::price_basis`, DAT-13) cut into continuous segments where the view still cuts
//!   (an unexplained price break or a calendar gap, `AdjustedSeries::segments` — a split a
//!   knowable factor explains is one segment), the events of each segment labelled
//!   (`stock_data::edge::events`) on the adjusted bars, each with its market-local session date;
//!   the instrument's own history starts at its last knowable `IDENTITY_CHANGE`
//!   ([`own_history_from`]: the bars before are another security's, counted nowhere).
//!   [`instrument_edge`] is the same over a series no action touches (no ledger): the stored
//!   bars and exactly the MEA-16 cuts (`stock_data::edge::segments`) — what the chart route
//!   computes an instrument's own statistics with on request.
//! * [`summarize_groups`] — the frequency summary (`stock_data::edge::stats`) of every event
//!   group (kind · side · condition) over one or many instruments; across instruments the
//!   session date is the cross-sectional cluster.
//! * [`run_market_with`] / [`commit_market`] — every instrument of a market at once (worker
//!   threads over the instruments, deterministic output order) on the market's price basis
//!   ([`MarketBasis`]: the corporate-action ledger, the migration lineage, the sessions and the
//!   run's instant), committed to `edge_events.v1` (one row per event) and `edge_stats.v1` (one
//!   row per group, `scope = MARKET`). [`run_market`] = the same with no ledger.
//! * [`MarketEdgeCache`] — the stats partition decoded once per committed generation for the
//!   chart route.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use arrow::array::{
    BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, ListArray, RecordBatch,
    StringArray,
};
use stock_data::adjust::{AdjustedSeries, AsOf, CutReason};
use stock_data::bar::Bar;
use stock_data::edge::events::{
    CensorReason, EDGE_EVENT_RULE, EdgeCondition, EdgeEvent, EdgeKind, EdgeParams,
    overlap_clusters, segment_events,
};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, SEGMENT_RULE};
use stock_data::edge::stats::{
    EDGE_STATS_RULE, EdgeSummary, Estimate, Observation, Quartiles, SampleStatus, YearEstimate,
    recent_cutoff, summarize,
};
use stock_data::structure::fvg::Bias;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_lake::analysis_schema::{
    EDGE_EVENTS_DATASET, EDGE_EVENTS_V1, EDGE_STATS_DATASET, EDGE_STATS_V1, edge_events_schema_v1,
    edge_stats_schema_v1,
};
use stock_lake::layout;

use crate::bars::{BarsLoad, RawBar};
use crate::compute::{CommitReport, commit_one, rescale};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::price_basis::{self, BasisLineage, Ledger};
use crate::table::{
    Cell, Table, column, f64_list, opt_bool, opt_date, opt_f64, opt_i32, opt_str, str_list,
};
use crate::time::{date32, session_date};

/// The scope of a market-wide summary row.
pub const SCOPE_MARKET: &str = "MARKET";

/// One labelled event of one instrument with its dates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DatedEvent {
    /// The event, its indices shifted to the instrument's whole series.
    pub event: EdgeEvent,
    /// Segment number (0 = oldest).
    pub segment: u32,
    /// Session date of the event bar (`Date32`).
    pub day: i32,
    /// Session date of the anchor's confirmation.
    pub anchor_day: i32,
    /// Session date of the resolution.
    pub resolved_day: Option<i32>,
    /// Bar label of the event bar (UTC ns).
    pub ts_ns: i64,
}

/// One instrument's events.
#[derive(Clone, Debug, Default)]
pub struct InstrumentEdge {
    /// Events, by event bar (then the kernel's order).
    pub events: Vec<DatedEvent>,
    /// Session dates of every bar (the recent window's calendar).
    pub sessions: Vec<i32>,
    /// Segments the series was cut into.
    pub segments: u32,
    /// Why each segment after the first started (`PRICE_BREAK` / `CALENDAR_GAP`) and on which date.
    pub cuts: Vec<(i32, CensorReason)>,
}

fn kernel(error: stock_data::error::KernelError) -> crate::error::AnalysisError {
    invalid(format!("edge kernel: {error}"))
}

/// The events of one instrument's completed daily bars (oldest first, one scale) with their
/// session dates `days` (`Date32`, one per bar), no corporate action known: the view of a
/// series no action touches is the stored series, cut at the MEA-16 price breaks (`kr` = the
/// KRX limit rule) and calendar gaps (`stock_data::edge::segments`).
pub fn instrument_edge(
    bars: &[Bar],
    days: &[i32],
    kr: bool,
    params: Option<&EdgeParams>,
) -> Result<InstrumentEdge> {
    let market = if kr { MarketId::Kr } else { MarketId::Us };
    let view = price_basis::view(
        "",
        market,
        bars,
        days,
        None,
        &Ledger::default(),
        &[],
        &AsOf::LEDGER,
    )
    .map_err(kernel)?;
    instrument_edge_view(&view, days, params)
}

/// The events of one instrument's back-adjusted view (`crate::price_basis::view`) with its
/// bars' session dates `days`: the view's bars, cut where the view still cuts
/// (`AdjustedSeries::segments` at [`DEFAULT_GAP_DAYS`]), from the start of the instrument's own
/// history — its last knowable `IDENTITY_CHANGE` ([`own_history_from`]): the bars before it are
/// another security's, so neither its events nor its sessions are counted. Every other cut (a
/// wrong bar, an action without a factor) splits one security's history into segments.
pub fn instrument_edge_view(
    view: &AdjustedSeries,
    days: &[i32],
    params: Option<&EdgeParams>,
) -> Result<InstrumentEdge> {
    let bars = view.kernel_bars();
    if bars.len() != days.len() {
        return Err(invalid(format!(
            "edge: {} bars but {} dates",
            bars.len(),
            days.len()
        )));
    }
    let bars = bars.as_slice();
    let from = own_history_from(view);
    // A cut starts a segment, so one starts exactly at `from`.
    let segments: Vec<_> = view
        .segments(DEFAULT_GAP_DAYS)
        .into_iter()
        .filter(|seg| seg.start >= from)
        .collect();
    let mut out = InstrumentEdge {
        sessions: days[from..].to_vec(),
        segments: u32::try_from(segments.len()).unwrap_or(u32::MAX),
        ..InstrumentEdge::default()
    };
    for (n, seg) in segments.iter().enumerate() {
        if n > 0 {
            out.cuts.push((days[seg.start], segments[n - 1].tail));
        }
        let found = segment_events(&bars[seg.start..seg.end], seg.tail, params).map_err(kernel)?;
        for e in found.events {
            let shift = |i: usize| i + seg.start;
            let event = EdgeEvent {
                anchor_confirmed_idx: shift(e.anchor_confirmed_idx),
                idx: shift(e.idx),
                label_from: shift(e.label_from),
                window_end: shift(e.window_end),
                resolved_idx: e.resolved_idx.map(shift),
                ..e
            };
            out.events.push(DatedEvent {
                event,
                segment: u32::try_from(n).unwrap_or(u32::MAX),
                day: days[event.idx],
                anchor_day: days[event.anchor_confirmed_idx],
                resolved_day: event.resolved_idx.map(|r| days[r]),
                ts_ns: bars[event.idx].ts_ns(),
            });
        }
    }
    Ok(out)
}

/// The first bar of the instrument's own history in `view`: where its last knowable
/// `IDENTITY_CHANGE` cuts it (`CutReason::VerifiedIdentityChange` — the bars before are another
/// security's: a reused ticker, the old shares a reorganization cancelled), else the first bar
/// (lead 97 2026-10-12, SB-14 — the lake's edge job and the chart's `self` alike).
pub fn own_history_from(view: &AdjustedSeries) -> usize {
    view.cuts
        .iter()
        .filter(|cut| matches!(cut.reason, CutReason::VerifiedIdentityChange { .. }))
        .map(|cut| cut.index)
        .max()
        .unwrap_or(0)
}

/// One group's summary.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupSummary {
    /// Event family.
    pub kind: EdgeKind,
    /// Implied reaction.
    pub side: Bias,
    /// Condition within the kind.
    pub condition: EdgeCondition,
    /// Instruments with at least one event of the group.
    pub instruments: u32,
    /// The summary.
    pub summary: EdgeSummary,
}

type GroupKey = (EdgeKind, &'static str, EdgeCondition);

fn group_key(e: &EdgeEvent) -> GroupKey {
    (e.kind, e.side.code(), e.condition)
}

fn bias_of(code: &str) -> Option<Bias> {
    match code {
        "BULL" => Some(Bias::Bull),
        "BEAR" => Some(Bias::Bear),
        _ => None,
    }
}

/// The summary of every group present in `instruments` (each one instrument's events, in a
/// fixed order — the caller's), groups in kind · side · condition order.
///
/// Within an instrument, events of one group that share an anchor or overlap in their label
/// windows are one cluster (`overlap_clusters`); with `cross_sectional`, the session date is
/// the second clustering. The recent window starts at the 250th most recent of `sessions`.
pub fn summarize_groups(
    instruments: &[&[DatedEvent]],
    sessions: impl IntoIterator<Item = i32>,
    cross_sectional: bool,
) -> Vec<GroupSummary> {
    let recent = recent_cutoff(sessions);
    let mut groups: BTreeMap<GroupKey, (Vec<Observation>, u32)> = BTreeMap::new();
    for (ii, events) in instruments.iter().enumerate() {
        let mut by_group: BTreeMap<GroupKey, Vec<&DatedEvent>> = BTreeMap::new();
        for d in events.iter() {
            by_group.entry(group_key(&d.event)).or_default().push(d);
        }
        for (key, list) in by_group {
            // Anchors are indices within a segment: one segment's anchor 3 is not another's.
            let mut clusters: Vec<u64> = vec![0; list.len()];
            let mut by_segment: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
            for (k, d) in list.iter().enumerate() {
                by_segment.entry(d.segment).or_default().push(k);
            }
            let mut next = 0u64;
            for members in by_segment.values() {
                let refs: Vec<&EdgeEvent> = members.iter().map(|&k| &list[k].event).collect();
                let local = overlap_clusters(&refs);
                let top = local.iter().copied().max().map_or(0, |m| u64::from(m) + 1);
                for (&k, &c) in members.iter().zip(&local) {
                    clusters[k] = next + u64::from(c);
                }
                next += top;
            }
            let slot = groups.entry(key).or_insert_with(|| (Vec::new(), 0));
            slot.1 += 1;
            for (d, c) in list.iter().zip(clusters) {
                slot.0.push(Observation {
                    outcome: d.event.outcome,
                    censor: d.event.censor,
                    day: d.day,
                    cluster: ((ii as u64) << 32) | c,
                    cross_cluster: cross_sectional.then_some(d.day as u64),
                    bars_to_outcome: d.event.bars_to_outcome,
                    mfe_atr: d.event.mfe_atr,
                    mae_atr: d.event.mae_atr,
                });
            }
        }
    }
    groups
        .into_iter()
        .filter_map(|((kind, side, condition), (obs, instruments))| {
            Some(GroupSummary {
                kind,
                side: bias_of(side)?,
                condition,
                instruments,
                summary: summarize(&obs, recent),
            })
        })
        .collect()
}

// ── one market ──────────────────────────────────────────────────────────────

/// Every instrument of a market, computed.
#[derive(Debug, Default)]
pub struct MarketRun {
    /// `(instrument id, edge)`, by id.
    pub instruments: Vec<(String, InstrumentEdge)>,
    /// Instruments not computed and why, by id.
    pub skipped: Vec<(String, String)>,
    /// The latest session date of any instrument.
    pub as_of_day: Option<i32>,
    /// Wall time of each instrument's computation in microseconds, by id (diagnostics).
    pub instrument_micros: Vec<u64>,
    /// Instrument → the factor revision of its view, for every view that applied a factor
    /// (`crate::price_basis::lineage_line`); empty on an empty ledger.
    pub price_basis: BTreeMap<String, String>,
}

/// The price basis of one market's run (`crate::price_basis`, module doc "Inputs").
#[derive(Clone, Debug)]
pub struct MarketBasis {
    /// The market.
    pub market: MarketId,
    /// Layer-1 rows keyed by the lanes' tickers.
    pub ledger: Ledger,
    /// The `D1` partitions' migration lineage (read only when the ledger has rows).
    pub lineage: BasisLineage,
    /// The market's session dates (only when the ledger has rows).
    pub sessions: Vec<i32>,
    /// The run's instant.
    pub as_of: AsOf,
}

impl MarketBasis {
    /// No ledger: every lane is its stored series.
    pub fn none(market: MarketId) -> MarketBasis {
        MarketBasis {
            market,
            ledger: Ledger::default(),
            lineage: BasisLineage::default(),
            sessions: Vec::new(),
            as_of: AsOf::LEDGER,
        }
    }

    /// The basis of `market`'s run over `bars` at `now_ns`, from the canonical lake `root`: the
    /// ledger ([`price_basis::load_ledger`]); when it has rows, the lineage of the months `bars`
    /// read and the sessions the board holds ([`price_basis::observed_sessions`]).
    pub fn load(
        root: &Path,
        market: MarketId,
        bars: &BarsLoad,
        now_ns: i64,
    ) -> Result<MarketBasis> {
        let ledger = price_basis::load_ledger(root, market)?;
        let mut basis = MarketBasis {
            market,
            ledger,
            lineage: BasisLineage::default(),
            sessions: Vec::new(),
            as_of: price_basis::as_of(market, now_ns),
        };
        if !basis.ledger.is_empty() {
            let partitions: Vec<String> = bars
                .months
                .iter()
                .map(|month| format!("market={}/tf=D1/{month}", market.code()))
                .collect();
            basis.lineage = BasisLineage::read(root, &partitions)?;
            let dates: Vec<Vec<i32>> = bars
                .series
                .values()
                .map(|lane| {
                    lane.iter()
                        .map(|b| price_basis::bar_date(market, b.ts_ns))
                        .collect()
                })
                .collect();
            basis.sessions = price_basis::observed_sessions(dates.iter().map(Vec::as_slice));
        }
        Ok(basis)
    }
}

/// One instrument's back-adjusted view on the market's basis ([`crate::price_basis::view`]) with
/// its bars' session dates (`Date32`, one per bar).
pub fn instrument_view(
    id: &str,
    tz: chrono_tz::Tz,
    raw: &[RawBar],
    sources: &[String],
    basis: &MarketBasis,
) -> std::result::Result<(AdjustedSeries, Vec<i32>), String> {
    let raw = rescale(raw);
    let mut bars = Vec::with_capacity(raw.len());
    let mut days = Vec::with_capacity(raw.len());
    for b in &raw {
        let p = |v: i64| Price::new(v, b.scale).map_err(|e| e.to_string());
        let bar = Bar::new(
            b.ts_ns,
            p(b.open)?,
            p(b.high)?,
            p(b.low)?,
            p(b.close)?,
            b.volume,
        )
        .map_err(|e| format!("봉 {}: {e}", b.ts_ns))?;
        let day = session_date(tz, b.ts_ns)
            .map(date32)
            .ok_or_else(|| format!("거래일을 정할 수 없는 봉 {}", b.ts_ns))?;
        bars.push(bar);
        days.push(day);
    }
    // A bar's basis matters only to a lane the ledger has rows for.
    let with_rows = bars
        .last()
        .is_some_and(|last| basis.ledger.for_ticker(id, last.ts_ns()).is_some());
    let bar_basis = with_rows.then(|| {
        let names: Vec<&str> = raw
            .iter()
            .map(|b| {
                sources
                    .get(usize::from(b.source))
                    .map_or("", String::as_str)
            })
            .collect();
        let received: Vec<i32> = raw
            .iter()
            .zip(&days)
            .map(|(b, day)| session_date(tz, b.available_ns).map_or(*day, date32))
            .collect();
        basis.lineage.basis_received(&days, &names, &received)
    });
    let view = price_basis::view(
        id,
        basis.market,
        &bars,
        &days,
        bar_basis.as_deref(),
        &basis.ledger,
        &basis.sessions,
        &basis.as_of,
    )
    .map_err(|e| e.to_string())?;
    Ok((view, days))
}

/// One instrument's edge on the market's basis, and its view's factor revision when the view
/// applied a factor.
fn one_instrument(
    id: &str,
    tz: chrono_tz::Tz,
    raw: &[RawBar],
    sources: &[String],
    basis: &MarketBasis,
    params: Option<&EdgeParams>,
) -> std::result::Result<(InstrumentEdge, Option<String>), String> {
    let (view, days) = instrument_view(id, tz, raw, sources, basis)?;
    let revision = (!view.applied.is_empty()).then(|| view.factor_revision.clone());
    let edge = instrument_edge_view(&view, &days, params).map_err(|e| e.to_string())?;
    Ok((edge, revision))
}

/// [`run_market_with`] with no ledger: every lane is its stored series.
pub fn run_market(
    market: &str,
    bars: &BarsLoad,
    exclude: &HashSet<&str>,
    threads: usize,
    params: Option<&EdgeParams>,
) -> Result<MarketRun> {
    let id = MarketId::from_code(market).map_err(|e| invalid(e.to_string()))?;
    run_market_with(
        market,
        bars,
        exclude,
        threads,
        params,
        &MarketBasis::none(id),
    )
}

/// Every instrument of `bars` except `exclude` (index series) on the market's price basis, on
/// `threads` worker threads. The output order is the instrument id order whatever the
/// scheduling.
pub fn run_market_with(
    market: &str,
    bars: &BarsLoad,
    exclude: &HashSet<&str>,
    threads: usize,
    params: Option<&EdgeParams>,
    basis: &MarketBasis,
) -> Result<MarketRun> {
    let tz = crate::time::market_tz(market)?;
    let mut ids: Vec<&String> = bars
        .series
        .keys()
        .filter(|id| !exclude.contains(id.as_str()))
        .collect();
    ids.sort_unstable();
    let next = AtomicUsize::new(0);
    type Done = (
        usize,
        std::result::Result<(InstrumentEdge, Option<String>), String>,
        u64,
    );
    let results: Mutex<Vec<Done>> = Mutex::new(Vec::with_capacity(ids.len()));
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(id) = ids.get(i) else { break };
                    let series = &bars.series[*id];
                    let started = std::time::Instant::now();
                    let edge = one_instrument(id, tz, series, &bars.sources, basis, params);
                    let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
                    local.push((i, edge, micros));
                }
                results
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(local);
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    results.sort_unstable_by_key(|(i, _, _)| *i);
    let mut run = MarketRun::default();
    for (i, result, micros) in results {
        let id = ids[i].clone();
        run.instrument_micros.push(micros);
        match result {
            Ok((edge, revision)) => {
                if let Some(&last) = edge.sessions.last() {
                    run.as_of_day = Some(run.as_of_day.map_or(last, |d| d.max(last)));
                }
                if let Some(revision) = revision {
                    run.price_basis.insert(id.clone(), revision);
                }
                run.instruments.push((id, edge));
            }
            Err(why) => run.skipped.push((id, why)),
        }
    }
    Ok(run)
}

/// The market-wide summaries of a run.
pub fn market_summaries(run: &MarketRun) -> Vec<GroupSummary> {
    let lists: Vec<&[DatedEvent]> = run
        .instruments
        .iter()
        .map(|(_, e)| e.events.as_slice())
        .collect();
    let sessions = run
        .instruments
        .iter()
        .flat_map(|(_, e)| e.sessions.iter().copied());
    summarize_groups(&lists, sessions, true)
}

// ── lake rows ───────────────────────────────────────────────────────────────

fn i32_of(n: impl TryInto<i32>) -> Cell {
    n.try_into().map_or(Cell::Null, Cell::I32)
}

/// The `edge_events.v1` batch of a run.
pub fn events_batch(market: &str, run: &MarketRun) -> Result<RecordBatch> {
    let table = Table::new(edge_events_schema_v1());
    let as_of = run
        .as_of_day
        .ok_or_else(|| invalid("edge: no session in the run"))?;
    let mut rows = Vec::new();
    for (id, edge) in &run.instruments {
        for d in &edge.events {
            let e = &d.event;
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "instrument_id", s(id))?;
            table.set(&mut c, "market", s(market))?;
            table.set(&mut c, "as_of_date", Cell::Date(as_of))?;
            table.set(&mut c, "event_rule", s(EDGE_EVENT_RULE))?;
            table.set(&mut c, "kind", s(e.kind.code()))?;
            table.set(&mut c, "side", s(e.side.code()))?;
            table.set(&mut c, "condition", s(e.condition.code()))?;
            table.set(&mut c, "segment", i32_of(d.segment))?;
            table.set(&mut c, "anchor", i32_of(e.anchor))?;
            table.set(&mut c, "anchor_confirmed_date", Cell::Date(d.anchor_day))?;
            table.set(&mut c, "ordinal", i32_of(e.ordinal))?;
            table.set(&mut c, "event_date", Cell::Date(d.day))?;
            table.set(&mut c, "event_ts_ns", Cell::I64(d.ts_ns))?;
            table.set(
                &mut c,
                "window_bars",
                i32_of(e.window_end + 1 - e.label_from),
            )?;
            table.set(&mut c, "outcome", s(e.outcome.code()))?;
            table.set(
                &mut c,
                "censor_reason",
                Cell::opt_str(e.censor.map(|r| r.code())),
            )?;
            table.set(&mut c, "resolved_date", Cell::opt_date(d.resolved_day))?;
            table.set(
                &mut c,
                "bars_to_outcome",
                e.bars_to_outcome.map_or(Cell::Null, i32_of),
            )?;
            table.set(&mut c, "reference", Cell::I64(e.reference.raw()))?;
            table.set(&mut c, "target", Cell::I64(e.target.raw()))?;
            table.set(
                &mut c,
                "invalidation",
                Cell::opt_i64(e.invalidation.map(|p| p.raw())),
            )?;
            table.set(
                &mut c,
                "price_scale",
                Cell::I32(i32::from(e.reference.scale())),
            )?;
            table.set(&mut c, "atr", Cell::opt_f64(e.atr))?;
            table.set(&mut c, "mfe_atr", Cell::opt_f64(e.mfe_atr))?;
            table.set(&mut c, "mae_atr", Cell::opt_f64(e.mae_atr))?;
            rows.push(c);
        }
    }
    table.batch(&rows)
}

fn set_estimate(table: &Table, c: &mut [Cell], prefix: &str, e: Option<&Estimate>) -> Result<()> {
    let name = |n: &str| format!("{prefix}{n}");
    let Some(e) = e else {
        return Ok(());
    };
    table.set(c, &name("n"), i32_of(e.n))?;
    table.set(c, &name("hits"), i32_of(e.hits))?;
    table.set(c, &name("n_eff"), Cell::opt_f64(e.n_eff))?;
    table.set(c, &name("clusters"), i32_of(e.clusters))?;
    table.set(c, &name("rate"), Cell::opt_f64(e.rate))?;
    table.set(c, &name("ci_lo"), Cell::opt_f64(e.ci_lo))?;
    table.set(c, &name("ci_hi"), Cell::opt_f64(e.ci_hi))?;
    table.set(c, &name("status"), Cell::Str(e.status.code().to_string()))
}

fn set_quartiles(table: &Table, c: &mut [Cell], block: &str, q: Option<&Quartiles>) -> Result<()> {
    for (name, v) in [
        ("p25", q.map(|q| q.p25)),
        ("p50", q.map(|q| q.p50)),
        ("p75", q.map(|q| q.p75)),
    ] {
        table.set(c, &format!("{block}_{name}"), Cell::opt_f64(v))?;
    }
    Ok(())
}

/// The `edge_stats.v1` batch of market summaries.
pub fn stats_batch(
    market: &str,
    as_of_day: i32,
    groups: &[GroupSummary],
    params: &EdgeParams,
    computed_at_ns: i64,
) -> Result<RecordBatch> {
    let table = Table::new(edge_stats_schema_v1());
    let params_json = serde_json::to_string(params).map_err(|e| invalid(e.to_string()))?;
    let mut rows = Vec::with_capacity(groups.len());
    for g in groups {
        let s = &g.summary;
        let mut c = table.row();
        let text = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", text(market))?;
        table.set(&mut c, "as_of_date", Cell::Date(as_of_day))?;
        table.set(&mut c, "scope", text(SCOPE_MARKET))?;
        table.set(&mut c, "event_rule", text(EDGE_EVENT_RULE))?;
        table.set(&mut c, "stats_rule", text(EDGE_STATS_RULE))?;
        table.set(&mut c, "segment_rule", text(SEGMENT_RULE))?;
        table.set(&mut c, "params", text(&params_json))?;
        table.set(&mut c, "kind", text(g.kind.code()))?;
        table.set(&mut c, "side", text(g.side.code()))?;
        table.set(&mut c, "condition", text(g.condition.code()))?;
        table.set(&mut c, "instruments", i32_of(g.instruments))?;
        table.set(&mut c, "events", i32_of(s.events))?;
        table.set(&mut c, "fails", i32_of(s.fails))?;
        table.set(&mut c, "timeouts", i32_of(s.timeouts))?;
        table.set(&mut c, "ambiguous", i32_of(s.ambiguous))?;
        table.set(&mut c, "censored", i32_of(s.censored))?;
        for (name, n) in [
            "censored_series_end",
            "censored_price_break",
            "censored_calendar_gap",
            "censored_zero_volume",
        ]
        .into_iter()
        .zip(s.censored_by)
        {
            table.set(&mut c, name, i32_of(n))?;
        }
        set_estimate(&table, &mut c, "", Some(&s.overall))?;
        set_estimate(&table, &mut c, "half1_", Some(&s.halves[0]))?;
        set_estimate(&table, &mut c, "half2_", Some(&s.halves[1]))?;
        table.set(&mut c, "stable", Cell::opt_bool(s.stable))?;
        let years = &s.years;
        table.set(
            &mut c,
            "year_labels",
            Cell::StrList(years.iter().map(|y| y.year.to_string()).collect()),
        )?;
        let list = |f: &dyn Fn(&Estimate) -> Option<f64>| {
            Cell::F64List(years.iter().map(|y| f(&y.estimate)).collect())
        };
        table.set(&mut c, "year_n", list(&|e| Some(f64::from(e.n))))?;
        table.set(&mut c, "year_hits", list(&|e| Some(f64::from(e.hits))))?;
        table.set(&mut c, "year_n_eff", list(&|e| e.n_eff))?;
        table.set(
            &mut c,
            "year_clusters",
            list(&|e| Some(f64::from(e.clusters))),
        )?;
        table.set(&mut c, "year_rate", list(&|e| e.rate))?;
        table.set(&mut c, "year_ci_lo", list(&|e| e.ci_lo))?;
        table.set(&mut c, "year_ci_hi", list(&|e| e.ci_hi))?;
        table.set(
            &mut c,
            "year_status",
            Cell::StrList(
                years
                    .iter()
                    .map(|y| y.estimate.status.code().to_string())
                    .collect(),
            ),
        )?;
        table.set(
            &mut c,
            "recent_from_date",
            Cell::opt_date(s.recent_from_day),
        )?;
        set_estimate(&table, &mut c, "recent_", s.recent.as_ref())?;
        set_quartiles(&table, &mut c, "bars_to_hit", s.bars_to_hit.as_ref())?;
        set_quartiles(&table, &mut c, "bars_to_fail", s.bars_to_fail.as_ref())?;
        set_quartiles(&table, &mut c, "mfe_atr", s.mfe_atr.as_ref())?;
        set_quartiles(&table, &mut c, "mae_atr", s.mae_atr.as_ref())?;
        table.set(&mut c, "first_date", Cell::opt_date(s.first_day))?;
        table.set(&mut c, "last_date", Cell::opt_date(s.last_day))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(computed_at_ns))?;
        rows.push(c);
    }
    table.batch(&rows)
}

/// Partition of both datasets.
pub fn partition(market: &str) -> String {
    format!("market={market}")
}

/// Commits a run's events and summaries to the analysis lake `root` (a re-run with unchanged
/// content writes nothing). `inputs` are the bar months' revisions (lineage).
pub fn commit_market(
    root: &Path,
    market: &str,
    events: RecordBatch,
    stats: RecordBatch,
    inputs: &[String],
) -> Result<Vec<CommitReport>> {
    let part = partition(market);
    Ok(vec![
        commit_one(
            root,
            EDGE_EVENTS_DATASET,
            EDGE_EVENTS_V1,
            &part,
            events,
            &[
                "instrument_id",
                "segment",
                "kind",
                "side",
                "condition",
                "anchor",
                "ordinal",
                "event_ts_ns",
            ],
            inputs,
        )?,
        commit_one(
            root,
            EDGE_STATS_DATASET,
            EDGE_STATS_V1,
            &part,
            stats,
            &["scope", "kind", "side", "condition"],
            inputs,
        )?,
    ])
}

// ── reading the market summaries ────────────────────────────────────────────

/// The committed market summaries of one market.
#[derive(Clone, Debug)]
pub struct MarketEdge {
    /// `KR` | `US`.
    pub market: String,
    /// Committed generation read.
    pub generation: u64,
    /// Latest session date of the run.
    pub as_of_day: i32,
    /// Rule versions the rows name (`event_rule`, `stats_rule`, `segment_rule`).
    pub rules: (String, String, String),
    /// Summaries, in stored order.
    pub groups: Vec<GroupSummary>,
    /// When the run computed them (UTC ns).
    pub computed_at_ns: i64,
}

fn read_estimate(batch: &RecordBatch, i: usize, prefix: &str) -> Result<Option<Estimate>> {
    let int = |n: &str| -> Result<Option<i32>> {
        Ok(opt_i32(
            column::<Int32Array>(batch, &format!("{prefix}{n}"))?,
            i,
        ))
    };
    let float = |n: &str| -> Result<Option<f64>> {
        Ok(opt_f64(
            column::<Float64Array>(batch, &format!("{prefix}{n}"))?,
            i,
        ))
    };
    let status = opt_str(column::<StringArray>(batch, &format!("{prefix}status"))?, i);
    let Some(status) = status else {
        return Ok(None);
    };
    let status = SampleStatus::from_code(status)
        .ok_or_else(|| invalid(format!("edge_stats: status {status:?}")))?;
    let u = |v: Option<i32>| v.and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
    Ok(Some(Estimate {
        n: u(int("n")?),
        hits: u(int("hits")?),
        n_eff: float("n_eff")?,
        clusters: u(int("clusters")?),
        rate: float("rate")?,
        ci_lo: float("ci_lo")?,
        ci_hi: float("ci_hi")?,
        status,
    }))
}

fn read_quartiles(batch: &RecordBatch, i: usize, block: &str) -> Result<Option<Quartiles>> {
    let q = |n: &str| -> Result<Option<f64>> {
        Ok(opt_f64(
            column::<Float64Array>(batch, &format!("{block}_{n}"))?,
            i,
        ))
    };
    Ok(match (q("p25")?, q("p50")?, q("p75")?) {
        (Some(p25), Some(p50), Some(p75)) => Some(Quartiles { p25, p50, p75 }),
        _ => None,
    })
}

fn group_row(batch: &RecordBatch, i: usize) -> Result<GroupSummary> {
    let text = |n: &str| -> Result<String> {
        opt_str(column::<StringArray>(batch, n)?, i)
            .map(str::to_string)
            .ok_or_else(|| invalid(format!("edge_stats: {n} absent")))
    };
    let int = |n: &str| -> Result<u32> {
        Ok(opt_i32(column::<Int32Array>(batch, n)?, i)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0))
    };
    let kind = text("kind")?;
    let side = text("side")?;
    let condition = text("condition")?;
    let years_labels = str_list(column::<ListArray>(batch, "year_labels")?, i);
    let ylist =
        |n: &str| -> Result<Vec<Option<f64>>> { Ok(f64_list(column::<ListArray>(batch, n)?, i)) };
    let (yn, yh, ye, yc, yr, ylo, yhi) = (
        ylist("year_n")?,
        ylist("year_hits")?,
        ylist("year_n_eff")?,
        ylist("year_clusters")?,
        ylist("year_rate")?,
        ylist("year_ci_lo")?,
        ylist("year_ci_hi")?,
    );
    let ystatus = str_list(column::<ListArray>(batch, "year_status")?, i);
    let at = |v: &[Option<f64>], k: usize| v.get(k).copied().flatten();
    let years = years_labels
        .iter()
        .enumerate()
        .map(|(k, label)| {
            Ok(YearEstimate {
                year: label
                    .parse()
                    .map_err(|_| invalid(format!("edge_stats: year {label:?}")))?,
                estimate: Estimate {
                    n: at(&yn, k).map_or(0, |v| v as u32),
                    hits: at(&yh, k).map_or(0, |v| v as u32),
                    n_eff: at(&ye, k),
                    clusters: at(&yc, k).map_or(0, |v| v as u32),
                    rate: at(&yr, k),
                    ci_lo: at(&ylo, k),
                    ci_hi: at(&yhi, k),
                    status: ystatus
                        .get(k)
                        .and_then(|s| SampleStatus::from_code(s))
                        .unwrap_or(SampleStatus::NoEstimate),
                },
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let date =
        |n: &str| -> Result<Option<i32>> { Ok(opt_date(column::<Date32Array>(batch, n)?, i)) };
    let summary = EdgeSummary {
        events: int("events")?,
        timeouts: int("timeouts")?,
        fails: int("fails")?,
        ambiguous: int("ambiguous")?,
        censored: int("censored")?,
        censored_by: [
            int("censored_series_end")?,
            int("censored_price_break")?,
            int("censored_calendar_gap")?,
            int("censored_zero_volume")?,
        ],
        overall: read_estimate(batch, i, "")?.unwrap_or(Estimate::EMPTY),
        halves: [
            read_estimate(batch, i, "half1_")?.unwrap_or(Estimate::EMPTY),
            read_estimate(batch, i, "half2_")?.unwrap_or(Estimate::EMPTY),
        ],
        stable: opt_bool(column::<BooleanArray>(batch, "stable")?, i),
        years,
        recent_from_day: date("recent_from_date")?,
        recent: read_estimate(batch, i, "recent_")?,
        bars_to_hit: read_quartiles(batch, i, "bars_to_hit")?,
        bars_to_fail: read_quartiles(batch, i, "bars_to_fail")?,
        mfe_atr: read_quartiles(batch, i, "mfe_atr")?,
        mae_atr: read_quartiles(batch, i, "mae_atr")?,
        first_day: date("first_date")?,
        last_day: date("last_date")?,
    };
    Ok(GroupSummary {
        kind: EdgeKind::from_code(&kind)
            .ok_or_else(|| invalid(format!("edge_stats: kind {kind:?}")))?,
        side: bias_of(&side).ok_or_else(|| invalid(format!("edge_stats: side {side:?}")))?,
        condition: EdgeCondition::from_code(&condition)
            .ok_or_else(|| invalid(format!("edge_stats: condition {condition:?}")))?,
        instruments: int("instruments")?,
        summary,
    })
}

/// Reads the committed market summaries of `market` under the analysis lake `root` (`None`
/// when none was committed).
pub fn read_market(root: &Path, market: &str) -> Result<Option<MarketEdge>> {
    let Some((generation, batches)) = read_committed(root, EDGE_STATS_DATASET, &partition(market))?
    else {
        return Ok(None);
    };
    let mut out = MarketEdge {
        market: market.to_string(),
        generation,
        as_of_day: 0,
        rules: Default::default(),
        groups: Vec::new(),
        computed_at_ns: 0,
    };
    for batch in &batches {
        let scope = column::<StringArray>(batch, "scope")?;
        let as_of = column::<Date32Array>(batch, "as_of_date")?;
        let computed = column::<Int64Array>(batch, "computed_at_ns")?;
        let rule = |n: &str| -> Result<&StringArray> { column::<StringArray>(batch, n) };
        for i in 0..batch.num_rows() {
            if scope.value(i) != SCOPE_MARKET {
                continue;
            }
            out.as_of_day = out.as_of_day.max(as_of.value(i));
            out.computed_at_ns = out.computed_at_ns.max(computed.value(i));
            out.rules = (
                rule("event_rule")?.value(i).to_string(),
                rule("stats_rule")?.value(i).to_string(),
                rule("segment_rule")?.value(i).to_string(),
            );
            out.groups.push(group_row(batch, i)?);
        }
    }
    Ok(Some(out))
}

/// The market summaries decoded once per committed generation, shared by every request.
#[derive(Debug, Default)]
pub struct MarketEdgeCache {
    held: Mutex<HashMap<(PathBuf, String), Arc<MarketEdge>>>,
}

impl MarketEdgeCache {
    /// The process-wide cache.
    pub fn global() -> &'static MarketEdgeCache {
        static CACHE: OnceLock<MarketEdgeCache> = OnceLock::new();
        CACHE.get_or_init(MarketEdgeCache::default)
    }

    /// The newest committed summaries of `market` under the analysis lake `root` (`None` when
    /// never committed). A request reads the partition's `CURRENT` (a few bytes); the rows are
    /// decoded only when it moved.
    pub fn get(&self, root: &Path, market: &str) -> Result<Option<Arc<MarketEdge>>> {
        let dir = layout::partition_dir(root, EDGE_STATS_DATASET, &partition(market))?;
        let Some(current) = layout::read_current(&dir)? else {
            return Ok(None);
        };
        let key = (root.to_path_buf(), market.to_string());
        if let Some(held) = self
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            && held.generation == current
        {
            return Ok(Some(held.clone()));
        }
        let Some(loaded) = read_market(root, market)? else {
            return Ok(None);
        };
        let loaded = Arc::new(loaded);
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, loaded.clone());
        Ok(Some(loaded))
    }
}
