//! Committed D1 bars of one market, every instrument at once, from the canonical lake.
//!
//! Month partitions (`bars/market=<M>/tf=D1/period=YYYY-MM`) are read newest first through the
//! sha256-verified committed-generation reader; a month with a quarantined file is not used
//! (the instruments' series would be short without saying so) and is named in
//! [`BarsLoad::skipped_months`]. Each month is read one bar per instrument and session date
//! (`stock_lake::d1_session`: the exchange print over migrated history, two disagreeing prints =
//! no bar), what that dropped summed in [`BarsLoad::sessions`]. Of several revisions of one bar the
//! highest is taken.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use arrow::array::{Array, Int64Array, StringArray, UInt8Array, UInt32Array};
use stock_lake::d1_session::{SessionReport, read_d1_partition};
use stock_lake::layout;
use stock_lake::reader::Verify;

use crate::error::Result;
use crate::table::column;

/// Dataset directory of the bars.
pub const BARS_DATASET: &str = "bars";

/// One completed session of one instrument (raw ticks at `scale`).
/// `PartialEq` only: [`RawBar::official_value`] is an `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawBar {
    /// Session open instant (the bar label), UTC ns.
    pub ts_ns: i64,
    /// Open, raw ticks.
    pub open: i64,
    /// High, raw ticks.
    pub high: i64,
    /// Low, raw ticks.
    pub low: i64,
    /// Close, raw ticks.
    pub close: i64,
    /// Traded quantity.
    pub volume: i64,
    /// The bar's own statement of its session's official traded value, in money units, as stored
    /// (`stock_data::official_value::bar_value` on the lake row, read before any volume is
    /// replaced): its positive `turnover`, 0 for a bar of no volume and no value (nothing traded);
    /// `None` for a bar of a trade that states none (a value observed beside it may give one —
    /// `scan_setups::FloorBasis::Official`). Basis-free: a price view leaves it as it is.
    pub official_value: Option<f64>,
    /// When the bar became knowable, UTC ns.
    pub available_ns: i64,
    /// Revision of the bar.
    pub revision: u32,
    /// Decimal places of the raw ticks.
    pub scale: u8,
    /// Index into [`BarsLoad::sources`].
    pub source: u16,
}

impl RawBar {
    /// `raw` at this bar's scale as a decimal number.
    pub fn value(&self, raw: i64) -> f64 {
        raw as f64 / 10f64.powi(i32::from(self.scale))
    }
}

/// A stored row's own statement of its official traded value ([`RawBar::official_value`]):
/// `stock_data::official_value::bar_value`'s rule on the row's `turnover` (at the price scale),
/// volume and scale — a positive turnover, 0 for no volume and no value, else `None`.
pub fn own_official_value(turnover: Option<i64>, volume: i64, scale: u8) -> Option<f64> {
    match turnover {
        Some(value) if value > 0 => Some(value as f64 / stock_data::bar::scale_factor(scale)),
        _ if volume == 0 => Some(0.0),
        _ => None,
    }
}

/// Every instrument's D1 series of one market.
#[derive(Debug, Default)]
pub struct BarsLoad {
    /// Instrument → bars, oldest first, one per session (highest revision).
    pub series: HashMap<String, Vec<RawBar>>,
    /// Source ids seen, indexed by [`RawBar::source`].
    pub sources: Vec<String>,
    /// Month partitions read (`period=YYYY-MM`, newest first).
    pub months: Vec<String>,
    /// Months not used and why.
    pub skipped_months: Vec<String>,
    /// Rows decoded.
    pub rows: usize,
    /// What the one-bar-per-session rule dropped, over every month read.
    pub sessions: SessionReport,
    /// Lane cuts applied (`ticker@valid_from`) and the bars they kept out ([`LaneCuts`]).
    pub lane_cuts: Vec<String>,
    /// Bars before a lane's `valid_from`, not loaded.
    pub lane_cut_bars: usize,
    /// Instrument → the sessions (bar `ts_ns`) whose kernel volume is unknown
    /// ([`apply_regular_volume`]): a scan holds every window that reads one unjudgeable.
    pub volume_unknown: HashMap<String, BTreeSet<i64>>,
}

/// What [`apply_regular_volume`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegularVolumeReport {
    /// `regular_session_values` partitions read, with their generations.
    pub partitions: Vec<(String, u64)>,
    /// KR bars from the KRX after-market's first session given their regular-session volume.
    pub regular: usize,
    /// Of those, bars whose volume it changed.
    pub changed: usize,
    /// KR bars from that session with no regular-session day: listed in
    /// [`BarsLoad::volume_unknown`], their daily volume left in place for nothing to read.
    pub unknown: usize,
}

/// The kernels' daily volume (owner decision 2026-10-12, `regular_session_values.v1`): every KR
/// bar from the KRX after-market's first session (2026-09-14, from which the daily bar counts the
/// 16:00–20:00 after-market) takes its regular-session volume — the latest the lake holds, as the
/// bars themselves are read — and the bars before it keep theirs, the regular session as the daily
/// bar had it. A bar with no regular-session day is listed in [`BarsLoad::volume_unknown`]. Another
/// market is left as it is.
pub fn apply_regular_volume(
    load: &mut BarsLoad,
    root: &Path,
    market: &str,
) -> Result<RegularVolumeReport> {
    use stock_domain::market::MarketId;
    use stock_lake::regular_session_values::{
        RegularSessionValueBook, krx_after_market_first_session,
    };
    let mut report = RegularVolumeReport::default();
    if MarketId::from_code(market).ok() != Some(MarketId::Kr) {
        return Ok(report);
    }
    let tz = crate::time::market_tz(market)?;
    let mut book = RegularSessionValueBook::from_lake(Some(root.to_path_buf()));
    report.partitions = book
        .refresh(&[MarketId::Kr])
        .map_err(crate::error::invalid)?;
    let first = krx_after_market_first_session();
    let BarsLoad {
        series,
        volume_unknown,
        ..
    } = load;
    for (id, bars) in series.iter_mut() {
        for bar in bars.iter_mut() {
            let Some(day) = crate::time::session_date(tz, bar.ts_ns) else {
                continue;
            };
            if day < first {
                continue;
            }
            match book.kernel_volume(MarketId::Kr, id, day, bar.volume, i64::MAX) {
                Some(volume) => {
                    report.regular += 1;
                    if volume != bar.volume {
                        report.changed += 1;
                        bar.volume = volume;
                    }
                }
                None => {
                    report.unknown += 1;
                    volume_unknown
                        .entry(id.clone())
                        .or_default()
                        .insert(bar.ts_ns);
                }
            }
        }
    }
    Ok(report)
}

/// US lanes that join two securities under one ticker (`plan/DAT.md` DAT-30): read by the one
/// shared reader, `stock_lake::lane_cuts` (the runner's backfill reads the same file).
pub use stock_lake::lane_cuts::LaneCuts;

/// `period=YYYY-MM` month partitions of the market's D1 directory, newest first.
pub fn month_partitions(root: &Path, market: &str) -> Result<Vec<String>> {
    let dir = root
        .join(BARS_DATASET)
        .join(format!("market={market}"))
        .join("tf=D1");
    let mut months: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix("period=").is_some_and(|m| {
                    m.len() == 7
                        && m.as_bytes()[4] == b'-'
                        && m.bytes().filter(u8::is_ascii_digit).count() == 6
                })
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    months.sort_unstable_by(|a, b| b.cmp(a));
    Ok(months)
}

/// Reads the newest `max_months` months of the market's D1 bars.
pub fn load_d1(root: &Path, market: &str, max_months: usize) -> Result<BarsLoad> {
    load_d1_of(root, market, max_months, None)
}

/// [`load_d1`] keeping only the lanes of `only` (`None` = every lane): each month is still read
/// whole, the other lanes' rows dropped as they are decoded — a few instruments' history without
/// holding the market's (the missed-movers producer, `crate::capture`).
pub fn load_d1_of(
    root: &Path,
    market: &str,
    max_months: usize,
    only: Option<&BTreeSet<String>>,
) -> Result<BarsLoad> {
    let mut load = BarsLoad::default();
    let mut source_index: HashMap<String, u16> = HashMap::new();
    for month in month_partitions(root, market)?.into_iter().take(max_months) {
        let partition = format!("market={market}/tf=D1/{month}");
        let dir = layout::partition_dir(root, BARS_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            load.skipped_months
                .push(format!("{month}: 커밋된 세대 없음"));
            continue;
        }
        let read = read_d1_partition(root, BARS_DATASET, &partition, Verify::Sha256, None)?;
        let outcome = read.outcome;
        if !outcome.quarantined.is_empty() {
            load.skipped_months.push(format!(
                "{month}: 세대 {} 에 검증 실패 파일 {}개 — 이 달은 쓰지 않음",
                outcome.generation,
                outcome.quarantined.len()
            ));
            continue;
        }
        load.months.push(month.clone());
        load.sessions.absorb(read.sessions);
        for batch in &outcome.batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let ts = column::<Int64Array>(batch, "ts_ns")?;
            let open = column::<Int64Array>(batch, "open")?;
            let high = column::<Int64Array>(batch, "high")?;
            let low = column::<Int64Array>(batch, "low")?;
            let close = column::<Int64Array>(batch, "close")?;
            let volume = column::<Int64Array>(batch, "volume")?;
            // Nullable: not every provider states a traded value; absent stays absent.
            let turnover = batch
                .column_by_name("turnover")
                .and_then(|array| array.as_any().downcast_ref::<Int64Array>());
            let scale = column::<UInt8Array>(batch, "price_scale")?;
            let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
            let source = column::<StringArray>(batch, "source_id")?;
            let revision = column::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                load.rows += 1;
                if only.is_some_and(|only| !only.contains(ids.value(i))) {
                    continue;
                }
                let src = source.value(i);
                let src_idx = match source_index.get(src) {
                    Some(&idx) => idx,
                    None => {
                        let idx = u16::try_from(load.sources.len()).unwrap_or(u16::MAX);
                        load.sources.push(src.to_string());
                        source_index.insert(src.to_string(), idx);
                        idx
                    }
                };
                let bar = RawBar {
                    ts_ns: ts.value(i),
                    open: open.value(i),
                    high: high.value(i),
                    low: low.value(i),
                    close: close.value(i),
                    volume: volume.value(i),
                    official_value: own_official_value(
                        turnover.and_then(|t| t.is_valid(i).then(|| t.value(i))),
                        volume.value(i),
                        scale.value(i),
                    ),
                    available_ns: available.value(i),
                    revision: revision.value(i),
                    scale: scale.value(i),
                    source: src_idx,
                };
                let id = ids.value(i);
                match load.series.get_mut(id) {
                    Some(series) => series.push(bar),
                    None => {
                        load.series.insert(id.to_string(), vec![bar]);
                    }
                }
            }
        }
    }
    // One bar per session: sort by (session, revision) and keep the last of each session.
    for series in load.series.values_mut() {
        series.sort_unstable_by_key(|bar| (bar.ts_ns, bar.revision));
        let mut kept: Vec<RawBar> = Vec::with_capacity(series.len());
        for bar in series.drain(..) {
            match kept.last_mut() {
                Some(last) if last.ts_ns == bar.ts_ns => *last = bar,
                _ => kept.push(bar),
            }
        }
        kept.shrink_to_fit();
        *series = kept;
    }
    if let Ok(market_id) = stock_domain::market::MarketId::from_code(market) {
        let cuts = LaneCuts::load(root, market_id).map_err(crate::error::invalid)?;
        for (ticker, from_ns) in cuts.iter() {
            if let Some(series) = load.series.get_mut(ticker) {
                let before = series.len();
                series.retain(|bar| cuts.admits(ticker, bar.ts_ns));
                load.lane_cut_bars += before - series.len();
                load.lane_cuts.push(format!("{ticker}@{from_ns}"));
            }
        }
    }
    Ok(load)
}
