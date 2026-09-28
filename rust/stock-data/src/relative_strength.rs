//! Window returns and cap-weighted group returns over completed daily closes —
//! the relative-strength arithmetic of the atlas (`plan/UI.md` §21.1) and the
//! input side of `SECTOR_RS.MAP` ([`crate::sector_rs::compute_sector_rs_map`]).
//!
//! No Python original: the legacy scan built the same numbers inline
//! (`stockbot/app/scan/live_providers.py` `build_sector_rs_provider`), and this
//! module keeps its two load-bearing rules:
//!
//! * **one horizon per cross-section** — a window is two fixed session dates on
//!   the market's session axis (the benchmark's completed bars), and an
//!   instrument has a return only when it has a close on *both* dates. An
//!   instrument that misses either end is left out ([`WindowMiss`]), never
//!   measured over a shorter or shifted span;
//! * **honest aggregation** — a group's return is the kernel's
//!   [`cap_weighted_return`] (non-finite or non-positive caps and non-finite
//!   returns skipped, never coerced to zero), and a group with fewer usable
//!   members than the floor has no return ([`GroupReturn::TooFew`]).
//!
//! Pure: the caller decides which closes are knowable (point-in-time
//! availability, bar quality, revision) before handing them in; nothing here
//! reads a clock or a file.

use std::collections::BTreeMap;

use crate::sector_rs::{SectorMemberReturn, cap_weighted_return};

/// The start and end session of a `window`-session span ending on the last
/// session of `axis` (ascending): `(axis[n-1-window], axis[n-1])`.
///
/// `None` when the axis holds fewer than `window + 1` sessions or `window` is
/// zero — the window cannot be measured, and it is not shortened.
pub fn window_ends<D: Clone>(axis: &[D], window: usize) -> Option<(D, D)> {
    let n = axis.len();
    if window == 0 || n < window + 1 {
        return None;
    }
    Some((axis[n - 1 - window].clone(), axis[n - 1].clone()))
}

/// Why an instrument has no return over a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMiss {
    /// No close on the window's last session (the as-of date).
    NoEndBar,
    /// No close on the window's first session.
    NoStartBar,
    /// A close at either end is not a finite positive number.
    NonPositiveClose,
}

impl WindowMiss {
    /// Stable code: `NO_END_BAR` · `NO_START_BAR` · `NON_POSITIVE_CLOSE`.
    pub const fn code(self) -> &'static str {
        match self {
            WindowMiss::NoEndBar => "NO_END_BAR",
            WindowMiss::NoStartBar => "NO_START_BAR",
            WindowMiss::NonPositiveClose => "NON_POSITIVE_CLOSE",
        }
    }
}

/// `close(end) / close(start) - 1`, in percent.
pub fn window_return_pct<D: Ord>(
    closes: &BTreeMap<D, f64>,
    start: &D,
    end: &D,
) -> Result<f64, WindowMiss> {
    let last = *closes.get(end).ok_or(WindowMiss::NoEndBar)?;
    let first = *closes.get(start).ok_or(WindowMiss::NoStartBar)?;
    if !(first.is_finite() && first > 0.0 && last.is_finite() && last > 0.0) {
        return Err(WindowMiss::NonPositiveClose);
    }
    Ok((last / first - 1.0) * 100.0)
}

/// A group's return over one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupReturn {
    /// The cap-weighted return (%) and the members it was computed from.
    Measured {
        /// Cap-weighted return, percent.
        return_pct: f64,
        /// Members with a finite positive cap and a finite return.
        used: usize,
    },
    /// Fewer usable members than the floor; no return.
    TooFew {
        /// Members with a finite positive cap and a finite return.
        used: usize,
    },
}

impl GroupReturn {
    /// The return, when measured.
    pub fn value(self) -> Option<f64> {
        match self {
            GroupReturn::Measured { return_pct, .. } => Some(return_pct),
            GroupReturn::TooFew { .. } => None,
        }
    }

    /// Members the answer was (or would have been) computed from.
    pub fn used(self) -> usize {
        match self {
            GroupReturn::Measured { used, .. } | GroupReturn::TooFew { used } => used,
        }
    }
}

/// Cap-weighted return of `(market_cap, return_pct)` pairs through the
/// kernel's [`cap_weighted_return`], in the caller's order (the float sum is
/// order-dependent, so the caller fixes the order), with `min_members` usable
/// members required.
pub fn group_return(members: &[(f64, f64)], min_members: usize) -> GroupReturn {
    let rows: Vec<SectorMemberReturn> = members
        .iter()
        .filter(|(cap, ret)| cap.is_finite() && *cap > 0.0 && ret.is_finite())
        .map(|&(cap, ret)| SectorMemberReturn {
            symbol: String::new(),
            sector: String::new(),
            market_cap_krw: cap,
            return_pct: ret,
        })
        .collect();
    let used = rows.len();
    if used < min_members.max(1) {
        return GroupReturn::TooFew { used };
    }
    match cap_weighted_return(&rows) {
        Some((return_pct, _)) => GroupReturn::Measured { return_pct, used },
        None => GroupReturn::TooFew { used },
    }
}

/// Where one member stands among the members of its group over one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Standing {
    /// 1 = the largest value of the group.
    pub rank: usize,
    /// Members ranked (those with a finite value).
    pub of: usize,
    /// `(of − rank) / (of − 1) × 100` — 100 = the largest, 0 = the smallest;
    /// `None` when `of < 2` (one member has no position among others).
    pub percentile: Option<f64>,
    /// Inside the top `max(1, round(of·q))` ([`crate::sector_rs`]'s cut).
    pub leading: bool,
    /// Inside the bottom cut and not leading.
    pub lagging: bool,
}

/// Ranks `values` (one per member, `None` or non-finite = not ranked)
/// descending, ties by the caller's `keys` ascending so the order is
/// deterministic, and marks the top and bottom `quantile` with the sector
/// kernel's cut (`max(1, round_half_even(of·q))`). Marks need `min_ranked`
/// ranked members — a thin group gets ranks and no marks.
///
/// The answer is one slot per input, `None` for a member that was not ranked.
pub fn standing(
    values: &[Option<f64>],
    keys: &[&str],
    quantile: f64,
    min_ranked: usize,
) -> Vec<Option<Standing>> {
    let mut order: Vec<usize> = (0..values.len())
        .filter(|&i| values[i].is_some_and(f64::is_finite))
        .collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (values[a].unwrap_or(0.0), values[b].unwrap_or(0.0));
        y.total_cmp(&x).then_with(|| keys.get(a).cmp(&keys.get(b)))
    });
    let of = order.len();
    let markable = of >= min_ranked.max(2) && quantile > 0.0 && quantile < 1.0;
    let cut = if markable {
        crate::sector_rs::quantile_cut(of, quantile)
    } else {
        0
    };
    let mut out = vec![None; values.len()];
    for (i, &member) in order.iter().enumerate() {
        let rank = i + 1;
        let leading = markable && rank <= cut;
        out[member] = Some(Standing {
            rank,
            of,
            percentile: (of >= 2).then(|| (of - rank) as f64 / (of - 1) as f64 * 100.0),
            leading,
            lagging: markable && rank > of.saturating_sub(cut) && !leading,
        });
    }
    out
}
