//! A daily panel read from committed `D1` partitions: the bars of a session range, one value per
//! bar, as the readers that replaced the per-date JSON ledgers need it (`plan/DAT.md`, the US
//! OHLCV ledger → lake move).
//!
//! The lake keeps every revision of a bar; a reader picks one. The rule is the one the runner's
//! backfill and the 52-week count already use: of the rows of one `(instrument_id, ts_ns)` that
//! were **known** at `known_at_ns` (`pit_available_at_ns <= known_at_ns`, every row when no instant
//! is given), the highest `revision`; of equal revisions the first read. A bar whose first
//! revision was not known yet is no bar.
//!
//! A row's session is its `ts_ns` (the regular open) as a date in the market's own time zone —
//! never a UTC date, which for a US open is the same day but for an evening print is not.
//!
//! Besides the bars, the builder counts how many instruments had a known bar on each session
//! (every instrument, not only the wanted ones: "how much of the market was collected that day"
//! is a fact about the session) and which sessions a `coverage:` marker of the partition lineage
//! says were collected. Readers decide with those whether a session is usable; the builder does not
//! guess a threshold.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use chrono_tz::Tz;

use super::IngestError;
use super::markers::bar_coverage_of;
use crate::calendar::local_datetime;

/// The columns the panel reads from one lake row.
#[derive(Clone, Copy, Debug)]
pub struct PanelRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns` — the session's regular open.
    pub ts_ns: i64,
    /// `open` ticks.
    pub open: i64,
    /// `high` ticks.
    pub high: i64,
    /// `low` ticks.
    pub low: i64,
    /// `close` ticks.
    pub close: i64,
    /// `price_scale`.
    pub price_scale: u8,
    /// `volume`.
    pub volume: i64,
    /// `turnover` ticks at `price_scale`.
    pub turnover: Option<i64>,
    /// `pit_available_at_ns`.
    pub pit_available_at_ns: i64,
    /// `source_id`.
    pub source_id: &'a str,
    /// `revision`.
    pub revision: i64,
}

/// One chosen bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelBar {
    /// The session (market-local date of `ts_ns`).
    pub day: NaiveDate,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `open` ticks.
    pub open: i64,
    /// `high` ticks.
    pub high: i64,
    /// `low` ticks.
    pub low: i64,
    /// `close` ticks.
    pub close: i64,
    /// `price_scale` of this row.
    pub price_scale: u8,
    /// `volume`.
    pub volume: i64,
    /// `turnover` ticks at `price_scale`.
    pub turnover: Option<i64>,
    /// Index into [`DailyPanel::sources`].
    pub source: usize,
    /// The chosen revision.
    pub revision: i64,
    /// `pit_available_at_ns` of the chosen row — when this system received it (the
    /// corporate-action view reads a migrated row's basis through its receipt day).
    pub pit_available_at_ns: i64,
}

/// The finished panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DailyPanel {
    /// Instrument → its bars, oldest session first.
    pub bars: BTreeMap<String, Vec<PanelBar>>,
    /// `source_id`s, in first-read order ([`PanelBar::source`] indexes this).
    pub sources: Vec<String>,
    /// Session → instruments with a known bar that session (all instruments).
    pub session_rows: BTreeMap<NaiveDate, usize>,
    /// Sessions a `D1` `coverage:` marker of a read partition names (any source, any scope).
    pub covered: BTreeSet<NaiveDate>,
    /// Rows not known at `known_at_ns`.
    pub unknown_yet: usize,
}

/// Folds partitions into a [`DailyPanel`].
pub struct DailyPanelBuilder {
    tz: Tz,
    start: NaiveDate,
    end: NaiveDate,
    wanted: Option<HashSet<String>>,
    known_at_ns: Option<i64>,
    best: HashMap<String, BTreeMap<i64, PanelBar>>,
    sources: Vec<String>,
    source_at: HashMap<String, usize>,
    session_rows: BTreeMap<NaiveDate, usize>,
    covered: BTreeSet<NaiveDate>,
    unknown_yet: usize,
}

impl DailyPanelBuilder {
    /// Sessions `start..=end` (market-local dates in `tz`); `wanted` = the instruments to keep
    /// (every instrument when `None`); `known_at_ns` = the reading instant (every row when `None`).
    pub fn new(
        tz: Tz,
        start: NaiveDate,
        end: NaiveDate,
        wanted: Option<HashSet<String>>,
        known_at_ns: Option<i64>,
    ) -> DailyPanelBuilder {
        DailyPanelBuilder {
            tz,
            start,
            end,
            wanted,
            known_at_ns,
            best: HashMap::new(),
            sources: Vec::new(),
            source_at: HashMap::new(),
            session_rows: BTreeMap::new(),
            covered: BTreeSet::new(),
            unknown_yet: 0,
        }
    }

    /// The month partitions `start..=end` touches, as their first days.
    pub fn month_starts(start: NaiveDate, end: NaiveDate) -> Vec<NaiveDate> {
        crate::kr_derive::highs_lows::HistoryBuilder::month_starts(start, end)
    }

    /// One partition's lineage: the `D1` sessions its `coverage:` markers name.
    ///
    /// # Errors
    ///
    /// A malformed marker, or a marker date that is not a date.
    pub fn add_lineage<S: AsRef<str>>(
        &mut self,
        source_revisions: &[S],
    ) -> Result<(), IngestError> {
        let coverage = bar_coverage_of(source_revisions)?;
        for ((timeframe, day_iso), _sources) in &coverage.coverage {
            if timeframe != "D1" {
                continue;
            }
            let day = NaiveDate::parse_from_str(day_iso, "%Y-%m-%d").map_err(|_| {
                IngestError::Runtime(format!("Invalid isoformat string: {day_iso:?}"))
            })?;
            if self.start <= day && day <= self.end {
                self.covered.insert(day);
            }
        }
        Ok(())
    }

    /// The market-local session of a `ts_ns`.
    pub fn day_of(&self, ts_ns: i64) -> NaiveDate {
        local_datetime(ts_ns, self.tz).date_naive()
    }

    /// One row.
    pub fn add_row(&mut self, row: PanelRow<'_>) {
        let day = self.day_of(row.ts_ns);
        if day < self.start || day > self.end {
            return;
        }
        if let Some(at) = self.known_at_ns
            && row.pit_available_at_ns > at
        {
            self.unknown_yet += 1;
            return;
        }
        // Revision 0 is every bar's first row and the earliest known of its revisions (a
        // correction is received later), so it counts the bar exactly once.
        if row.revision == 0 {
            *self.session_rows.entry(day).or_insert(0) += 1;
        }
        if let Some(wanted) = &self.wanted
            && !wanted.contains(row.instrument_id)
        {
            return;
        }
        let source = match self.source_at.get(row.source_id) {
            Some(&at) => at,
            None => {
                self.sources.push(row.source_id.to_string());
                self.source_at
                    .insert(row.source_id.to_string(), self.sources.len() - 1);
                self.sources.len() - 1
            }
        };
        let slot = self.best.entry(row.instrument_id.to_string()).or_default();
        if slot
            .get(&row.ts_ns)
            .is_some_and(|held| held.revision >= row.revision)
        {
            return;
        }
        slot.insert(
            row.ts_ns,
            PanelBar {
                day,
                ts_ns: row.ts_ns,
                open: row.open,
                high: row.high,
                low: row.low,
                close: row.close,
                price_scale: row.price_scale,
                volume: row.volume,
                turnover: row.turnover,
                source,
                revision: row.revision,
                pit_available_at_ns: row.pit_available_at_ns,
            },
        );
    }

    /// The panel. Instruments wanted but never seen are absent here — the caller knows its list.
    pub fn finish(self) -> DailyPanel {
        let bars = self
            .best
            .into_iter()
            .map(|(instrument, by_ts)| (instrument, by_ts.into_values().collect()))
            .collect();
        DailyPanel {
            bars,
            sources: self.sources,
            session_rows: self.session_rows,
            covered: self.covered,
            unknown_yet: self.unknown_yet,
        }
    }
}

/// `int / 10**scale` as Python's correctly rounded true division (the conversion the per-date
/// ledgers' readers handed their callers as `float`).
pub fn ticks_to_f64(ticks: i64, scale: i64) -> f64 {
    if ticks.unsigned_abs() < (1u64 << 53) && (0..=22).contains(&scale) {
        ticks as f64 / 10f64.powi(scale as i32)
    } else {
        format!("{ticks}e-{scale}").parse().unwrap_or(f64::NAN)
    }
}

/// `ticks` at `from` re-expressed at `to >= from` (exact; `None` on overflow).
pub fn rescale(ticks: i64, from: u8, to: u8) -> Option<i64> {
    let factor = 10i64.checked_pow(u32::from(to.checked_sub(from)?))?;
    ticks.checked_mul(factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// 09:30 America/New_York on 2026-09-15 (EDT) = 13:30 UTC.
    const OPEN: i64 = 1_789_479_000_000_000_000;

    fn row<'a>(id: &'a str, ts: i64, close: i64, pit: i64, rev: i64) -> PanelRow<'a> {
        PanelRow {
            instrument_id: id,
            ts_ns: ts,
            open: close,
            high: close,
            low: close,
            close,
            price_scale: 4,
            volume: 1,
            turnover: None,
            pit_available_at_ns: pit,
            source_id: "kis_overseas_dailyprice",
            revision: rev,
        }
    }

    #[test]
    fn highest_known_revision_wins_and_counts_each_bar_once() {
        let mut b = DailyPanelBuilder::new(
            chrono_tz::America::New_York,
            d("2026-09-01"),
            d("2026-09-30"),
            Some(HashSet::from(["AAA".to_string()])),
            Some(OPEN + 10),
        );
        b.add_row(row("AAA", OPEN, 100, OPEN + 1, 0));
        b.add_row(row("AAA", OPEN, 101, OPEN + 5, 1));
        b.add_row(row("AAA", OPEN, 102, OPEN + 99, 2)); // not known at the instant
        b.add_row(row("BBB", OPEN, 7, OPEN + 1, 0)); // counted, not kept
        let panel = b.finish();
        assert_eq!(panel.bars["AAA"].len(), 1);
        assert_eq!(panel.bars["AAA"][0].close, 101);
        assert_eq!(panel.bars["AAA"][0].day, d("2026-09-15"));
        assert!(!panel.bars.contains_key("BBB"));
        assert_eq!(panel.session_rows[&d("2026-09-15")], 2);
        assert_eq!(panel.unknown_yet, 1);
    }

    #[test]
    fn coverage_markers_name_collected_sessions() {
        let mut b = DailyPanelBuilder::new(
            chrono_tz::America::New_York,
            d("2026-09-01"),
            d("2026-09-30"),
            None,
            None,
        );
        b.add_lineage(&[
            "coverage:D1:2026-09-15:kis_overseas_dailyprice:LISTED:3:abcdef0123456789",
            "coverage:M1:2026-09-16:kis_minute:ALL",
            "coverage:D1:2026-10-01:kis_overseas_dailyprice:ALL",
            "id-scheme:raw",
        ])
        .unwrap();
        let panel = b.finish();
        assert_eq!(panel.covered, BTreeSet::from([d("2026-09-15")]));
    }

    #[test]
    fn rescale_is_exact() {
        assert_eq!(rescale(1234, 2, 4), Some(123_400));
        assert_eq!(rescale(1234, 4, 2), None);
        assert_eq!(ticks_to_f64(1_535_500, 4), 153.55);
    }
}
