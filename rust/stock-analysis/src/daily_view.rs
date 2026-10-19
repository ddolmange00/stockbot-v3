//! The `D1` panel of a market as the research reads it (`stockcore.bars_view_panel`, used by
//! `scripts/research/acc_factor_search.py`): the month partitions a range touches, one bar per
//! instrument and session as known at an instant (`stock_lake::d1_session`), then each lane on
//! its corporate-action view ([`crate::market_breadth::view_lane`]) with the sessions that follow
//! a cut. One reader for the Python binding and the Rust producers (`screen-inputs`
//! `scrin_select`, STR-30), so a producer judges exactly the bars the research measured.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use arrow::array::{
    Array, BooleanArray, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use arrow::compute::filter_record_batch;
use chrono::NaiveDate;
use stock_data::bars_ingest::panel::{DailyPanel, DailyPanelBuilder, PanelRow, ticks_to_f64};
use stock_data::calendar::market_tz;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake as domain_lake;
use stock_domain::market::MarketId;
use stock_lake::d1_session::{
    Classify, MissingSessions, SessionReport, SourceBasis, normalize, read_d1_partition,
};
use stock_lake::error::LakeError;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};

use crate::error::{AnalysisError, Result, invalid};
use crate::market_breadth::{PanelBasis, view_lane};
use crate::price_basis::BasisCache;
use crate::table::column;

/// Dataset of the daily bars.
const BARS: &str = "bars";

fn typed<'a, T: 'static>(batch: &'a arrow::array::RecordBatch, name: &str) -> Result<&'a T> {
    column::<T>(batch, name)
}

/// What a panel read gave: the panel, the partitions read at their generations, and what the
/// one-bar-per-session rule dropped.
pub struct PanelRead {
    pub panel: DailyPanel,
    pub generations: Vec<(String, u64)>,
    pub sessions: SessionReport,
}

/// The `D1` month partitions of `market` that `start..=end` touches, read into a panel as known
/// at `known_at_ns` (`None` = every committed row). A partition with quarantined files is
/// refused (a short history read as whole would be a false fact).
///
/// # Errors
///
/// An end before the start, an unreadable partition or one with quarantined files.
pub fn read_daily_panel(
    root: &Path,
    market: MarketId,
    start: NaiveDate,
    end: NaiveDate,
    wanted: Option<HashSet<String>>,
    known_at_ns: Option<i64>,
) -> Result<PanelRead> {
    if end < start {
        return Err(invalid(format!("끝 {end} 가 시작 {start} 보다 앞이다")));
    }
    let mut builder = DailyPanelBuilder::new(market_tz(market), start, end, wanted, known_at_ns);
    let mut generations = Vec::new();
    let mut sessions = SessionReport::default();
    for month in DailyPanelBuilder::month_starts(start, end) {
        let domain = domain_lake::bars_partition(market, Timeframe::D1, &month.to_string())
            .map_err(|e| invalid(e.to_string()))?;
        let partition = layout::from_domain_partition(BARS, &domain)?;
        let dir = layout::partition_dir(root, BARS, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let read = read_d1_partition(root, BARS, &partition, Verify::Sha256, known_at_ns)?;
        if !read.outcome.quarantined.is_empty() {
            return Err(invalid(format!(
                "bars {partition} generation {} 에 격리된 파일이 있다 — 짧아진 이력을 온전한 것으로 읽지 않는다",
                read.outcome.generation
            )));
        }
        let manifest = read_manifest_at(root, BARS, &partition, read.outcome.generation)?;
        sessions.absorb(read.sessions);
        builder
            .add_lineage(manifest.source_revisions())
            .map_err(|e| invalid(format!("{e:?}")))?;
        add_batches(&mut builder, &read.outcome.batches)?;
        generations.push((partition, read.outcome.generation));
    }
    Ok(PanelRead {
        panel: builder.finish(),
        generations,
        sessions,
    })
}

/// Every row of `batches` into `builder` (the builder keeps what it keeps).
fn add_batches(builder: &mut DailyPanelBuilder, batches: &[RecordBatch]) -> Result<()> {
    for batch in batches {
        let instrument = typed::<StringArray>(batch, "instrument_id")?;
        let ts = typed::<Int64Array>(batch, "ts_ns")?;
        let open = typed::<Int64Array>(batch, "open")?;
        let high = typed::<Int64Array>(batch, "high")?;
        let low = typed::<Int64Array>(batch, "low")?;
        let close = typed::<Int64Array>(batch, "close")?;
        let scale = typed::<UInt8Array>(batch, "price_scale")?;
        let volume = typed::<Int64Array>(batch, "volume")?;
        let turnover = typed::<Int64Array>(batch, "turnover")?;
        let pit = typed::<Int64Array>(batch, "pit_available_at_ns")?;
        let source = typed::<StringArray>(batch, "source_id")?;
        let revision = typed::<UInt32Array>(batch, "revision")?;
        for i in 0..batch.num_rows() {
            builder.add_row(PanelRow {
                instrument_id: instrument.value(i),
                ts_ns: ts.value(i),
                open: open.value(i),
                high: high.value(i),
                low: low.value(i),
                close: close.value(i),
                price_scale: scale.value(i),
                volume: volume.value(i),
                turnover: (!turnover.is_null(i)).then(|| turnover.value(i)),
                pit_available_at_ns: pit.value(i),
                source_id: source.value(i),
                revision: i64::from(revision.value(i)),
            });
        }
    }
    Ok(())
}

/// The rows of `batches` whose `instrument_id` is in `wanted`, in their order (a batch left with
/// none is dropped).
fn only_wanted(batches: Vec<RecordBatch>, wanted: &HashSet<String>) -> Result<Vec<RecordBatch>> {
    let mut out = Vec::with_capacity(batches.len());
    for batch in batches {
        let ids = typed::<StringArray>(&batch, "instrument_id")?;
        let keep: BooleanArray = (0..batch.num_rows())
            .map(|i| Some(!ids.is_null(i) && wanted.contains(ids.value(i))))
            .collect();
        let kept = keep.true_count();
        if kept == 0 {
            continue;
        }
        if kept == batch.num_rows() {
            out.push(batch);
        } else {
            out.push(filter_record_batch(&batch, &keep)?);
        }
    }
    Ok(out)
}

/// [`read_daily_panel`] of the lanes `wanted` alone, without the per-row work over the rest of
/// the market (2026-10-20, the desk's 종목분석 report: one US instrument and its two indices over
/// five years took 9 s — 70–290 ms a month partition — almost all of it the session rule and the
/// panel builder run over each month's ~100 k rows of every instrument; verifying and decoding
/// the month and keeping one instrument's rows takes 10–17 ms).
///
/// Each month is read and checked exactly as [`read_daily_panel`] reads it — the committed
/// generation, every file's sha256, row count and full decode, a partition with quarantined
/// files refused — and then only `wanted`'s rows go through the session rule
/// (`stock_lake::d1_session::normalize`) and the builder. Every step of that rule is decided
/// within one instrument's chains and sessions, and the builder keeps only `wanted`'s bars, so
/// `panel.bars`, `panel.sources` (first-read order of the wanted rows), `panel.covered` and
/// `generations` are what [`read_daily_panel`] gives for the same `wanted` — and so is every
/// [`view_series`] of them.
///
/// What is **not** the market's: `panel.session_rows` and `panel.unknown_yet` count `wanted`'s
/// rows only, and `sessions` reports what the rule did to `wanted`'s rows only. A reader of those
/// as market facts (how much of the market a session holds — `us_core_screen_forward`'s session
/// read) uses [`read_daily_panel`].
///
/// The partition's migration lineage — which the rule asks for only when one of `wanted`'s
/// sessions is split or may hold a rule 7 gap — comes from the process-wide [`BasisCache`] at
/// the generation read (the lineage [`view_series`] reads next, kept per generation), and the
/// `MISSING` markers from the generation's manifest, read once. So one refusal of the
/// whole-market read is not made here: a lineage that cannot be read for a partition whose split
/// sessions are all other instruments' (the whole read needs it, this one does not).
///
/// # Errors
///
/// As [`read_daily_panel`].
pub fn read_daily_lanes(
    root: &Path,
    market: MarketId,
    start: NaiveDate,
    end: NaiveDate,
    wanted: &HashSet<String>,
    known_at_ns: Option<i64>,
) -> Result<PanelRead> {
    if end < start {
        return Err(invalid(format!("끝 {end} 가 시작 {start} 보다 앞이다")));
    }
    let mut builder = DailyPanelBuilder::new(
        market_tz(market),
        start,
        end,
        Some(wanted.clone()),
        known_at_ns,
    );
    let mut generations = Vec::new();
    let mut sessions = SessionReport::default();
    for month in DailyPanelBuilder::month_starts(start, end) {
        let domain = domain_lake::bars_partition(market, Timeframe::D1, &month.to_string())
            .map_err(|e| invalid(e.to_string()))?;
        let partition = layout::from_domain_partition(BARS, &domain)?;
        let dir = layout::partition_dir(root, BARS, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let outcome = read_partition(root, BARS, &partition, Verify::Sha256)?;
        let generation = outcome.generation;
        let manifest = read_manifest_at(root, BARS, &partition, generation)?;
        let batches = only_wanted(outcome.batches, wanted)?;
        let (batches, report) = normalize(
            market,
            batches,
            &mut || cached_classify(root, &partition, generation),
            &mut || Ok::<_, LakeError>(MissingSessions::from_lineage(manifest.source_revisions())),
            known_at_ns,
        )?;
        if !outcome.quarantined.is_empty() {
            return Err(invalid(format!(
                "bars {partition} generation {generation} 에 격리된 파일이 있다 — 짧아진 이력을 온전한 것으로 읽지 않는다"
            )));
        }
        sessions.absorb(report);
        builder
            .add_lineage(manifest.source_revisions())
            .map_err(|e| invalid(format!("{e:?}")))?;
        add_batches(&mut builder, &batches)?;
        generations.push((partition, generation));
    }
    Ok(PanelRead {
        panel: builder.finish(),
        generations,
        sessions,
    })
}

/// The session rule's source classifier of `partition` from the shared [`BasisCache`] — the
/// migration lineage `stock_lake::d1_session::lineage_basis` reads, kept per generation.
fn cached_classify(
    root: &Path,
    partition: &str,
    generation: u64,
) -> std::result::Result<Classify, LakeError> {
    let lineage = BasisCache::global()
        .lineage(root, &[(partition.to_owned(), generation)])
        .map_err(|e| match e {
            AnalysisError::Lake(e) => e,
            other => LakeError::InvalidArgument {
                field: "lineage".to_owned(),
                reason: other.to_string(),
            },
        })?;
    Ok(Box::new(move |source: &str| {
        SourceBasis::of(lineage.is_migrated(source))
    }))
}

/// One lane on its view, as the research's panel holds it: per view bar, the session and the
/// adjusted prices, the stored traded value (`None` when the bar states none) and volume, and the
/// sessions that follow a cut.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewSeries {
    pub days: Vec<NaiveDate>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
    pub turnover: Vec<Option<f64>>,
    pub cuts: BTreeSet<NaiveDate>,
}

/// Every lane of `read` (or of `ids`) on its view as known at `known_at_ns` — the
/// `bars_view_panel` values. A lane the view refuses is left out and named in the second map.
///
/// # Errors
///
/// An unreadable corporate-action basis.
pub fn view_series(
    root: &Path,
    market: MarketId,
    read: &PanelRead,
    known_at_ns: i64,
) -> Result<(BTreeMap<String, ViewSeries>, BTreeMap<String, String>)> {
    let basis = PanelBasis::load(root, market, &read.generations, &read.panel, known_at_ns)?;
    let tz = market_tz(market);
    let mut out = BTreeMap::new();
    let mut refused = BTreeMap::new();
    for (instrument, lane) in &read.panel.bars {
        let view = match view_lane(instrument, lane, &read.panel.sources, &basis, tz) {
            Ok(v) => v,
            Err(e) => {
                refused.insert(instrument.clone(), e.to_string());
                continue;
            }
        };
        if view.bars.is_empty() {
            continue;
        }
        let mut s = ViewSeries {
            cuts: view.cuts.clone(),
            ..ViewSeries::default()
        };
        for (day, bar) in &view.bars {
            let scale = i64::from(bar.price_scale());
            s.days.push(*day);
            s.open.push(ticks_to_f64(bar.open().raw(), scale));
            s.high.push(ticks_to_f64(bar.high().raw(), scale));
            s.low.push(ticks_to_f64(bar.low().raw(), scale));
            s.close.push(ticks_to_f64(bar.close().raw(), scale));
            s.volume.push(bar.volume() as f64);
            s.turnover
                .push(bar.turnover().map(|t| ticks_to_f64(t, scale)));
        }
        out.insert(instrument.clone(), s);
    }
    Ok((out, refused))
}
