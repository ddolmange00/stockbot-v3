//! Lane cuts — the one reader of `<data>/state/symbol_master/<market>_lane_cuts.csv`
//! (`plan/DAT.md` DAT-30, lead 2026-10-07).
//!
//! A `D1` lane holds a security's history under the label of its last bar. Where
//! a lane instead runs into **another** security's bars under the same ticker (an
//! unexplained hand-over — Barnes Group, then Barrick, under `B`), the bars before
//! the lane's `valid_from` are not the current holder's. Every reader of `D1`
//! lanes (the analysis loader, the runner's backfill) asks this module and leaves
//! those bars out; the lake rows themselves are never rewritten — a read rule.
//!
//! File: `ticker,valid_from[,reason]` (header line first), `valid_from` a
//! `YYYY-MM-DD` date; a lane's bars labelled at or after 00:00 UTC of that date
//! are kept. No file = no cut. A malformed row is an error, never skipped — a
//! cut that silently did not apply would mix two securities again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use stock_domain::market::MarketId;

/// The file of `market`'s cuts, relative to the data root.
pub fn relative_path(market: MarketId) -> String {
    format!(
        "state/symbol_master/{}_lane_cuts.csv",
        market.code().to_ascii_lowercase()
    )
}

/// The data root of a canonical lake root (`<data>/lake/canonical` → `<data>`).
fn data_root(lake_root: &Path) -> Option<&Path> {
    lake_root.parent().and_then(Path::parent)
}

/// One market's cuts: ticker → the first instant (UTC ns) the lane is the holder's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneCuts {
    cuts: BTreeMap<String, i64>,
    /// The file read, when there was one.
    pub source: Option<PathBuf>,
}

impl LaneCuts {
    /// Reads `market`'s cuts next to the canonical lake `lake_root`.
    pub fn load(lake_root: &Path, market: MarketId) -> Result<LaneCuts, String> {
        let Some(root) = data_root(lake_root) else {
            return Ok(LaneCuts::default());
        };
        let path = root.join(relative_path(market));
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LaneCuts::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut cuts = LaneCuts::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        cuts.source = Some(path);
        Ok(cuts)
    }

    /// Parses the file text (header line first).
    pub fn parse(text: &str) -> Result<LaneCuts, String> {
        let mut cuts = BTreeMap::new();
        for (n, line) in text.lines().enumerate().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            let mut cols = line.split(',');
            let ticker = cols.next().map(str::trim).filter(|t| !t.is_empty());
            let day = cols.next().map(str::trim);
            let (Some(ticker), Some(day)) = (ticker, day) else {
                return Err(format!(
                    "line {}: {line:?} is not `ticker,valid_from`",
                    n + 1
                ));
            };
            let day = NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_err(|e| format!("line {}: {line:?}: {e}", n + 1))?;
            let ns = day
                .and_hms_opt(0, 0, 0)
                .and_then(|t| t.and_utc().timestamp_nanos_opt())
                .ok_or_else(|| format!("line {}: {line:?}: out of range", n + 1))?;
            if cuts.insert(ticker.to_string(), ns).is_some() {
                return Err(format!("line {}: {ticker} is cut twice", n + 1));
            }
        }
        Ok(LaneCuts { cuts, source: None })
    }

    /// The instant `ticker`'s lane becomes the holder's, when it is cut.
    pub fn valid_from(&self, ticker: &str) -> Option<i64> {
        self.cuts.get(ticker).copied()
    }

    /// Whether a bar of `ticker` labelled at `ts_ns` belongs to the lane's holder.
    pub fn admits(&self, ticker: &str, ts_ns: i64) -> bool {
        self.valid_from(ticker).is_none_or(|from| ts_ns >= from)
    }

    /// Every cut, `ticker` order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, i64)> {
        self.cuts.iter().map(|(t, ns)| (t.as_str(), *ns))
    }

    /// Number of cut lanes.
    pub fn len(&self) -> usize {
        self.cuts.len()
    }

    /// No cut.
    pub fn is_empty(&self) -> bool {
        self.cuts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_keeps_bars_from_its_date_and_refuses_malformed_rows() {
        let cuts = LaneCuts::parse("ticker,valid_from,reason\nB,2025-05-09,gap 70d\n").unwrap();
        let from = cuts.valid_from("B").unwrap();
        assert_eq!(from, 1_746_748_800_000_000_000);
        assert!(!cuts.admits("B", from - 1) && cuts.admits("B", from));
        assert!(cuts.admits("AAPL", 0), "an uncut lane keeps everything");
        assert!(LaneCuts::parse("ticker,valid_from\nB,someday\n").is_err());
        assert!(LaneCuts::parse("ticker,valid_from\nB\n").is_err());
        assert!(LaneCuts::parse("ticker,valid_from\nB,2025-05-09\nB,2025-06-01\n").is_err());
        assert_eq!(
            relative_path(MarketId::Us),
            "state/symbol_master/us_lane_cuts.csv"
        );
    }

    #[test]
    fn no_file_is_no_cut() {
        let base = std::env::temp_dir().join(format!("lane-cuts-none-{}", std::process::id()));
        let lake = base.join("lake").join("canonical");
        assert!(LaneCuts::load(&lake, MarketId::Us).unwrap().is_empty());
    }
}
