//! The D1 volume readings (`plan/impl/STR-32-playbooks.md` §0-2, the playbook score's
//! `pullback_volume_ratio`; PB-BRK-PB / PB-RET P2 reads the same reading). Moved from the host's
//! `composition/score_inputs.rs` with its `Missing` / `Reading` words, which the host re-exports
//! from here at de's S6 switch (one implementation; the other score readings move with the score
//! family).
//!
//! A reading is never `0` for "not known": it is the value, or the exact cause it has none.

use stock_data::bar::Bar;
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};

use super::{undefined, unreadable, warmup};

/// The sessions a volume reading's mean is taken over `[U]`.
pub const MEAN_SESSIONS: usize = 50;

/// Why a reading has no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// Stable cause code.
    pub code: &'static str,
    /// The cause's one number, stated on the decision row
    /// (`score_missing_<id>__<CODE>` = it): the minutes missing, the bars or
    /// sessions held, the members known, the book's age in s; `1` when the
    /// cause has none.
    pub value: i64,
    /// What was read, in words.
    pub detail: String,
}

/// A reading: the value, or why there is none.
pub type Reading = Result<f64, Missing>;

/// A cause with no number.
pub fn missing(code: &'static str, detail: impl Into<String>) -> Reading {
    counted(code, 1, detail)
}

/// A cause with its number.
pub fn counted(code: &'static str, value: i64, detail: impl Into<String>) -> Reading {
    Err(Missing {
        code,
        value,
        detail: detail.into(),
    })
}

/// `n` as a cause's number.
pub fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The mean volume of `bars`; `None` for none.
pub fn mean_volume(bars: &[Bar]) -> Option<f64> {
    (!bars.is_empty())
        .then(|| bars.iter().map(|bar| bar.volume() as f64).sum::<f64>() / bars.len() as f64)
}

/// `numerator ÷` the mean of the [`MEAN_SESSIONS`] bars of `d1` ending before `end` (exclusive).
pub fn over_mean(numerator: f64, d1: &[Bar], end: usize) -> Reading {
    if end < MEAN_SESSIONS {
        return counted(
            "D1_HISTORY_SHORT",
            count(end),
            format!("{end} D1 bars before the window, {MEAN_SESSIONS} needed"),
        );
    }
    match mean_volume(&d1[end - MEAN_SESSIONS..end]) {
        Some(mean) if mean > 0.0 => Ok(numerator / mean),
        _ => missing("ZERO_MEAN_VOLUME", "the 50-session mean volume is 0"),
    }
}

/// The mean volume of the D1 bars after the latest confirmed D1 swing high (the pivot table's D1
/// row) ÷ the mean of the [`MEAN_SESSIONS`] bars ending at that high.
pub fn pullback_volume_ratio(d1: &[Bar]) -> Reading {
    let swings = match detect_confirmed_swings(d1, &pivot_params(PivotTimeframe::D1), None) {
        Ok(swings) => swings,
        Err(error) => return missing("D1_UNREADABLE", error.to_string()),
    };
    let Some(high) = swings
        .iter()
        .filter(|confirmed| confirmed.swing.kind == SwingKind::High)
        .max_by_key(|confirmed| confirmed.swing.idx)
    else {
        return counted(
            "NO_CONFIRMED_SWING_HIGH",
            count(d1.len()),
            format!("{} D1 bars held", d1.len()),
        );
    };
    let pullback = &d1[high.swing.idx + 1..];
    let Some(mean) = mean_volume(pullback) else {
        return missing("NO_PULLBACK_BAR", "the swing high is the latest bar");
    };
    over_mean(mean, d1, high.swing.idx + 1)
}

/// The feature-layer cause of a reading `feature` has none of: a short history is a warmup, an
/// unreadable lane an input state, the rest undefined with the reading's own code.
pub(crate) fn cause(feature: &str, missing: &Missing) -> String {
    match missing.code {
        "D1_HISTORY_SHORT" => warmup(
            feature,
            usize::try_from(missing.value).unwrap_or(0),
            MEAN_SESSIONS,
        ),
        "D1_UNREADABLE" => unreadable("bars_d1"),
        code => undefined(feature, code),
    }
}
