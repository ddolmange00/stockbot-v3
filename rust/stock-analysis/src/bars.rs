//! Committed D1 bars of one market, every instrument at once, from the canonical lake.
//!
//! Month partitions (`bars/market=<M>/tf=D1/period=YYYY-MM`) are read newest first through the
//! sha256-verified committed-generation reader; a month with a quarantined file is not used
//! (the instruments' series would be short without saying so) and is named in
//! [`BarsLoad::skipped_months`]. Each month is read one bar per instrument and session date
//! (`stock_lake::d1_session`: the exchange print over migrated history, two disagreeing prints =
//! no bar), what that dropped summed in [`BarsLoad::sessions`]. Of several revisions of one bar the
//! highest is taken.

use std::collections::HashMap;
use std::path::Path;

use arrow::array::{Int64Array, StringArray, UInt8Array, UInt32Array};
use stock_lake::d1_session::{SessionReport, read_d1_partition};
use stock_lake::layout;
use stock_lake::reader::Verify;

use crate::error::Result;
use crate::table::column;

/// Dataset directory of the bars.
pub const BARS_DATASET: &str = "bars";

/// One completed session of one instrument (raw ticks at `scale`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// Lane cuts applied (`ticker@valid_from`) and the bars they kept out ([`LANE_CUTS_REL`]).
    pub lane_cuts: Vec<String>,
    /// Bars before a lane's `valid_from`, not loaded.
    pub lane_cut_bars: usize,
}

/// US lanes that join two securities under one ticker (`plan/DAT.md` DAT-30, lead 2026-10-07):
/// `ticker,valid_from[,reason]` under the data root. A D1 lane holds a security's history under
/// the label of its last bar; where the vendor's lane instead runs into another security's bars
/// (an unexplained hand-over — Barnes Group → Barrick under `B`), the bars before `valid_from`
/// are not this holder's and are not loaded. The lake rows are untouched — a read rule.
pub const LANE_CUTS_REL: &str = "state/symbol_master/us_lane_cuts.csv";

/// `ticker → valid_from` (UTC ns of 00:00 UTC of the date) from [`LANE_CUTS_REL`] next to the
/// canonical lake `root` (`<data>/lake/canonical`); empty when the file is absent.
pub fn lane_cuts(root: &Path) -> Result<HashMap<String, i64>> {
    let Some(data_root) = root.parent().and_then(Path::parent) else {
        return Ok(HashMap::new());
    };
    let path = data_root.join(LANE_CUTS_REL);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => return Err(crate::error::invalid(format!("{}: {e}", path.display()))),
    };
    let mut out = HashMap::new();
    for line in text.lines().skip(1) {
        let mut cols = line.split(',');
        let (Some(ticker), Some(day)) = (cols.next(), cols.next()) else {
            continue;
        };
        let day = chrono::NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d")
            .map_err(|e| crate::error::invalid(format!("{}: {line:?}: {e}", path.display())))?;
        let ns = day
            .and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_utc().timestamp_nanos_opt())
            .ok_or_else(|| crate::error::invalid(format!("{}: {line:?}", path.display())))?;
        out.insert(ticker.trim().to_string(), ns);
    }
    Ok(out)
}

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
            let scale = column::<UInt8Array>(batch, "price_scale")?;
            let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
            let source = column::<StringArray>(batch, "source_id")?;
            let revision = column::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                load.rows += 1;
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
    if market == "US" {
        let cuts = lane_cuts(root)?;
        let mut applied: Vec<String> = Vec::new();
        for (ticker, from_ns) in &cuts {
            if let Some(series) = load.series.get_mut(ticker) {
                let before = series.len();
                series.retain(|bar| bar.ts_ns >= *from_ns);
                load.lane_cut_bars += before - series.len();
                applied.push(format!("{ticker}@{from_ns}"));
            }
        }
        applied.sort();
        load.lane_cuts = applied;
    }
    Ok(load)
}

#[cfg(test)]
mod lane_cut_tests {
    use super::*;

    #[test]
    fn lane_cuts_read_next_to_the_canonical_lake_and_absent_means_none() {
        let base = std::env::temp_dir().join(format!("lane-cuts-{}", std::process::id()));
        let lake = base.join("lake").join("canonical");
        std::fs::create_dir_all(&lake).unwrap();
        assert!(lane_cuts(&lake).unwrap().is_empty(), "no file: no cut");
        let file = base.join(LANE_CUTS_REL);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "ticker,valid_from,reason\nB,2025-05-09,gap 70d\n").unwrap();
        let cuts = lane_cuts(&lake).unwrap();
        assert_eq!(cuts.get("B"), Some(&1_746_748_800_000_000_000));
        std::fs::write(&file, "ticker,valid_from\nB,not-a-date\n").unwrap();
        assert!(
            lane_cuts(&lake).is_err(),
            "a malformed cut is an error, not ignored"
        );
        std::fs::remove_dir_all(&base).ok();
    }
}
