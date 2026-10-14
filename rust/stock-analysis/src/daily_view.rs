//! The `D1` panel of a market as the research reads it (`stockcore.bars_view_panel`, used by
//! `scripts/research/acc_factor_search.py`): the month partitions a range touches, one bar per
//! instrument and session as known at an instant (`stock_lake::d1_session`), then each lane on
//! its corporate-action view ([`crate::market_breadth::view_lane`]) with the sessions that follow
//! a cut. One reader for the Python binding and the Rust producers (`screen-inputs`
//! `scrin_select`, STR-30), so a producer judges exactly the bars the research measured.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use arrow::array::{Int64Array, StringArray, UInt8Array, UInt32Array};
use chrono::NaiveDate;
use stock_data::bars_ingest::panel::{DailyPanel, DailyPanelBuilder, PanelRow, ticks_to_f64};
use stock_data::calendar::market_tz;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake as domain_lake;
use stock_domain::market::MarketId;
use stock_lake::d1_session::{SessionReport, read_d1_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at};

use crate::error::{Result, invalid};
use crate::market_breadth::{PanelBasis, view_lane};
use crate::table::column;

/// Dataset of the daily bars.
const BARS: &str = "bars";

fn typed<'a, T: 'static>(batch: &'a arrow::array::RecordBatch, name: &str) -> Result<&'a T> {
    column::<T>(batch, name)
}

/// `symbol`'s last completed D1 close known at `known_at_ns`, as traded, with its session — the
/// price every valuation multiple divides (`crate::valuation::basis`, G4). The month before the
/// instant's date covers any run of closed sessions; `None` when no bar is known in it.
///
/// # Errors
///
/// As [`read_daily_panel`].
pub fn last_close(
    root: &Path,
    market: MarketId,
    symbol: &str,
    known_at_ns: i64,
) -> Result<Option<(NaiveDate, f64)>> {
    let end = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(known_at_ns).date_naive();
    let start = end - chrono::Duration::days(31);
    let wanted = HashSet::from([symbol.to_owned()]);
    let read = read_daily_panel(root, market, start, end, Some(wanted), Some(known_at_ns))?;
    Ok(read
        .panel
        .bars
        .get(symbol)
        .and_then(|bars| bars.last())
        .map(|bar| (bar.day, ticks_to_f64(bar.close, i64::from(bar.price_scale))))
        .filter(|(_, close)| close.is_finite() && *close > 0.0))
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
        for batch in &read.outcome.batches {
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
                    turnover: (!arrow::array::Array::is_null(turnover, i))
                        .then(|| turnover.value(i)),
                    pit_available_at_ns: pit.value(i),
                    source_id: source.value(i),
                    revision: i64::from(revision.value(i)),
                });
            }
        }
        generations.push((partition, read.outcome.generation));
    }
    Ok(PanelRead {
        panel: builder.finish(),
        generations,
        sessions,
    })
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
