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
//! * **price break** — [`is_series_break`]: KR outside the ±30 % daily limit,
//!   US below 0.56 or above 1.79 (a 2:1 split or 1:2 reverse split on a ±10 %
//!   day; a 3:2 split is not caught — a known limit). The same test the
//!   stage-1 analysis cuts its series with (`stock_analysis::compute`).
//! * **calendar gap** — more than `gap_days` calendar days between the two
//!   bar labels (a trading halt or a hole in the data; the longest market
//!   holiday is well inside the default).

use serde::{Deserialize, Serialize};

use crate::bar::Bar;
use crate::edge::events::CensorReason;

/// Rule version of the segmentation (bump on any change of a threshold).
pub const SEGMENT_RULE: &str = "edge-segments.2026-10-03.1";
/// KRX daily price limit.
pub const KR_PRICE_LIMIT: f64 = 0.30;
/// Float slack of the limit test (prices are integer won, the ratio is exact).
pub const RATIO_SLACK: f64 = 1e-9;
/// US close ratio below which a session is taken as a split.
pub const US_BREAK_LOW: f64 = 0.56;
/// US close ratio above which a session is taken as a reverse split.
pub const US_BREAK_HIGH: f64 = 1.79;
/// Calendar days between two consecutive bar labels beyond which the series
/// is cut.
pub const DEFAULT_GAP_DAYS: i64 = 20;

const DAY_NS: i64 = 86_400_000_000_000;

/// Whether a close-to-close `ratio` is one no session can produce (`kr` = the
/// KRX limit rule, otherwise the US split rule). A non-finite or non-positive
/// ratio is a break.
pub fn is_series_break(kr: bool, ratio: f64) -> bool {
    if !ratio.is_finite() || ratio <= 0.0 {
        return true;
    }
    if kr {
        !(1.0 - KR_PRICE_LIMIT - RATIO_SLACK..=1.0 + KR_PRICE_LIMIT + RATIO_SLACK).contains(&ratio)
    } else {
        !(US_BREAK_LOW..=US_BREAK_HIGH).contains(&ratio)
    }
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
        let prev = bars[i - 1].close().raw();
        let ratio = if prev > 0 {
            bars[i].close().raw() as f64 / prev as f64
        } else {
            f64::NAN
        };
        let reason = if is_series_break(kr, ratio) {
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
