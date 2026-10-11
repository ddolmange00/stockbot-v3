//! Continuous stretches of one instrument's completed daily bars.
//!
//! The lake's D1 is exchange price beside migrated adjusted history, with no
//! adjustment-factor layer yet (DAT-13), so a split shows up as a close ratio
//! no session can produce. Zones, structure and outcome labels are computed
//! **per segment**: an event never reads a bar across a cut, and a label window
//! that reaches the end of its segment is censored with the cut's reason.
//!
//! Cuts between bars `i − 1` and `i`:
//!
//! * **price break** — [`is_series_break`]: KR outside the daily price limit
//!   **in force on that session** (±15 % before 2015-06-15, ±30 % from then;
//!   [`crate::price_limit`]), with the two roundings stored data carries
//!   allowed for (a re-based reference price on the tick grid, whole-won
//!   rounding of adjusted history); US below 0.56 or above 1.79 (a 2:1 split or
//!   1:2 reverse split on a ±10 % day; a 3:2 split is not caught — a known
//!   limit; US equities have no daily limit, so this stays a ratio rule). The
//!   same test the stage-1 analysis cuts its series with
//!   (`stock_analysis::compute`).
//! * **calendar gap** — more than `gap_days` calendar days between the two
//!   bar labels (a trading halt or a hole in the data; the longest market
//!   holiday is well inside the default).

use chrono::{DateTime, Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::bar::Bar;
use crate::edge::events::CensorReason;
use crate::price_limit::kr_within_limit;

/// Rule version of the segmentation (bump on any change of a threshold).
///
/// `2026-10-04.2`: the KR price break reads the dated limit table and its
/// rounding allowances ([`crate::price_limit::KR_PRICE_LIMIT_RULE`]) instead of
/// a flat ±30 % ratio.
///
/// `2026-10-12.3` (SB-14, lead 97): an instrument's edge history starts at its
/// last knowable `IDENTITY_CHANGE` — the segments before it are another
/// security's and are not counted (`stock_analysis::edge::own_history_from`).
/// A table written under `.2` still counts them on the lanes a verdict names.
pub const SEGMENT_RULE: &str = "edge-segments.2026-10-12.3";
/// US close ratio below which a session is taken as a split.
pub const US_BREAK_LOW: f64 = 0.56;
/// US close ratio above which a session is taken as a reverse split.
pub const US_BREAK_HIGH: f64 = 1.79;
/// Calendar days between two consecutive bar labels beyond which the series
/// is cut.
pub const DEFAULT_GAP_DAYS: i64 = 20;

const DAY_NS: i64 = 86_400_000_000_000;
/// KST is UTC+9 all year (no DST), so a KR bar label maps to its session date
/// by a fixed shift.
const KST_OFFSET_NS: i64 = 9 * 3_600 * 1_000_000_000;

/// Session date (KST) of a KR daily bar labelled `ts_ns` (UTC ns of the
/// session open).
pub fn kr_session_date(ts_ns: i64) -> NaiveDate {
    (DateTime::from_timestamp_nanos(ts_ns) + Duration::nanoseconds(KST_OFFSET_NS)).date_naive()
}

/// Whether a session closing at `close` after a previous close of `prev` is
/// one no session can produce.
///
/// * `kr` = the KRX rule: outside the price limit of the session labelled
///   `ts_ns` ([`crate::price_limit::kr_within_limit`]); prices in won, `prev`
///   on the later bar's basis; `rebased` = an adjustment factor sits between
///   the two bars (the reference price was a theoretical price on the tick
///   grid).
/// * otherwise the US split rule on `close / prev` (`ts_ns` and `rebased` are
///   not read).
///
/// A non-finite or non-positive price is a break.
pub fn is_series_break(kr: bool, ts_ns: i64, prev: f64, close: f64, rebased: bool) -> bool {
    if !prev.is_finite() || !close.is_finite() || prev <= 0.0 || close <= 0.0 {
        return true;
    }
    if kr {
        !kr_within_limit(kr_session_date(ts_ns), prev, close, rebased)
    } else {
        !(US_BREAK_LOW..=US_BREAK_HIGH).contains(&(close / prev))
    }
}

/// Close of `bar` in currency units (won, dollars) — the limit rule is stated
/// in won (ticks, whole-won rounding), not in raw integer ticks.
pub fn close_units(bar: &Bar) -> f64 {
    bar.close().raw() as f64 / 10f64.powi(i32::from(bar.price_scale()))
}

/// One continuous stretch `[start, end)` of a series and why it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// First bar.
    pub start: usize,
    /// One past the last bar.
    pub end: usize,
    /// Why the segment ends: the next segment's cut, or the end of the series.
    pub tail: CensorReason,
}

impl Segment {
    /// Bars in the segment.
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    /// Whether the segment holds no bar.
    pub const fn is_empty(&self) -> bool {
        self.end == self.start
    }
}

/// The segments of `bars` (completed daily bars, oldest first) under the KR
/// (`kr = true`) or US price-break rule and a `gap_days` calendar cut. An
/// empty series has no segment.
pub fn series_segments(bars: &[Bar], kr: bool, gap_days: i64) -> Vec<Segment> {
    let mut out = Vec::new();
    if bars.is_empty() {
        return out;
    }
    let mut start = 0usize;
    for i in 1..bars.len() {
        let reason = if is_series_break(
            kr,
            bars[i].ts_ns(),
            close_units(&bars[i - 1]),
            close_units(&bars[i]),
            false,
        ) {
            Some(CensorReason::PriceBreak)
        } else if bars[i].ts_ns().saturating_sub(bars[i - 1].ts_ns())
            > gap_days.saturating_mul(DAY_NS)
        {
            Some(CensorReason::CalendarGap)
        } else {
            None
        };
        if let Some(tail) = reason {
            out.push(Segment {
                start,
                end: i,
                tail,
            });
            start = i;
        }
    }
    out.push(Segment {
        start,
        end: bars.len(),
        tail: CensorReason::SeriesEnd,
    });
    out
}
