//! Confirmation kernels of the playbooks (`plan/impl/STR-32-playbooks.md` §2, rule
//! [`CONFIRM_RULE`]): the lower-timeframe conditions a playbook waits for after its arm —
//! [`reclaim`] (PB-PULL · PB-RET · PB-REV), [`higher_low`] (PM-PULL's break-even step),
//! [`failed_breakout`] (PB-BRK's stop: an M15 close under the buffered pivot **and** the breakout
//! bar's low broken, STR-32 v0.5 — `.2`), [`retest_hold`] (PB-BRK's missed-breakout entry) and
//! [`volume_climax`] (PB-REV). Pure: no clock, no calendar, no resampling, no I/O.
//!
//! **Input (every kernel).** `bars` = the caller's **completed** confirmation-timeframe bars (M5
//! for the four playbooks, M15 for PM-PULL — the runner's own bar lane, its one definition; the
//! kernels never roll bars up) of **one regular session**, that **began at or after** the
//! instant the condition starts from (`since`: the band touch, the arm, the scenario's ready —
//! the caller's), oldest first, one price scale (`check_series`). The caller cuts the slice; a
//! bar outside it is never read. A verdict names the bar it was decided on: `at_ns` = its
//! **start** (`Bar::ts_ns`, the lane's label) and `index` = its position in `bars`. The kernels
//! hold no timeframe, so the bar's completion (the instant the verdict became knowable, for the
//! runner's PIT and latency rows) is the caller's: `at_ns` + the confirmation TF's width, or the
//! lane's own completion stamp.
//!
//! **Three answers, never two** ([`Decision`]): `Confirmed` — the condition held on a bar;
//! `Invalidated` — the playbook's own failure came first (a close under the band, under the
//! pivot); `NotYet` — neither happened yet, including a slice still too short for the rule (one
//! bar since the touch is normal waiting, not missing data — c2 2026-10-13); `Unknown` — the bars
//! cannot decide: an empty slice ([`Unknown::NoBars`]), or for [`volume_climax`] fewer bars than
//! its sample floor ([`Unknown::TooFewBars`]) — the caller records `NOT_READY`, not "no".
//! Malformed input (a non-positive level, a buffer of 100 % or more, an unordered or mixed-scale
//! slice, an overflow) is a [`KernelError`], never a verdict.
//!
//! **Exactness.** Every price comparison is in integers at the operands' common (larger) scale
//! (`i128`), the way `structure::breakout_geometry` and `structure::setup_entry` compare (their
//! helpers are private to them; the three lines are repeated here rather than widened while
//! `setup_entry` is being integrated). Buffers are basis points of the level: `level × (1 − b)`.
//!
//! | kernel | `Confirmed` on the first bar `t` with | `Invalidated` on the first bar with |
//! |---|---|---|
//! | [`reclaim`] | `t ≥ 1`, `low[t] > low[t−1]` (a higher low) and `close[t] > high[t−1]` (a close over the previous high) | `close < band_low × (1 − b)`, before `t` or on it |
//! | [`higher_low`] | `t ≥ 1`, `low[t−1]` the lowest low of `bars[..t]` and `low[t] > low[t−1]` | — |
//! | [`failed_breakout`] | `close[t] < pivot × (1 − b)` and some `low` of `bars[..=t]` under the breakout bar's low (the failure is the verdict) | — |
//! | [`retest_hold`] | a bar of `bars[..=t]` traded at or under `pivot × (1 + touch)` (the retest), and bar `t` closed over the pivot and over its open (a bullish hold) | `close < pivot × (1 − b)`, before `t` or on it |
//! | [`volume_climax`] | bar `t`'s volume is at or over the `rank`-th largest of `bars[..=t]` with at least `min_bars` bars read — asked of one bar (`at`) | — |
//!
//! The thresholds (`b`, `touch`, the climax rank) are the packages' (`[U]`, §7); the kernels take
//! them as arguments and hold no default. The climax is a **rank** (the `rank` largest volumes
//! so far), not the table's "upper quantile": a package states the quantile as a rank over the
//! session's bars read, so the kernel needs no interpolation rule.

use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::error::KernelError;

/// Rule version of this module (bump on any change of a rule).
pub const CONFIRM_RULE: &str = "confirm.2026-10-13.2";

/// Basis points per unit (`10 000 bp = 100 %`).
const BP_PER_UNIT: i64 = 10_000;

/// The bar a condition was decided on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The bar's start (`Bar::ts_ns`).
    pub at_ns: i64,
    /// Its position in the slice the caller passed.
    pub index: usize,
}

/// Why the bars cannot decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// No bar in the slice.
    NoBars,
    /// Fewer bars than [`volume_climax`]'s sample floor (`min_bars`, or `rank`).
    TooFewBars {
        /// Bars needed.
        need: usize,
        /// Bars passed.
        have: usize,
    },
}

/// A kernel's answer (module doc, "Three answers").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The condition held on this bar.
    Confirmed(Verdict),
    /// The playbook's failure came first, on this bar.
    Invalidated(Verdict),
    /// The bars decide: neither yet.
    NotYet,
    /// The bars cannot decide.
    Unknown(Unknown),
}

/// PB-PULL · PB-RET · PB-REV: an M5 reclaim after the band touch — a higher low and a close over
/// the previous bar's high — unless a bar closed under the band's floor first (`band_low ×
/// (1 − buffer)`, the playbook's invalidation). `bars` start at the bar the touch was on.
pub fn reclaim(bars: &[Bar], band_low: Price, buffer_bp: u32) -> Result<Decision, KernelError> {
    check_series(bars)?;
    let floor = level_times(band_low, "band_low", BP_PER_UNIT - buffer(buffer_bp)?)?;
    if bars.is_empty() {
        return Ok(Decision::Unknown(Unknown::NoBars));
    }
    for (index, bar) in bars.iter().enumerate() {
        if close_under(bar, &floor)? {
            return Ok(Decision::Invalidated(verdict(bars, index)));
        }
        if index >= 1 {
            let before = &bars[index - 1];
            let [low, low_before, close, high_before] =
                common([bar.low(), before.low(), bar.close(), before.high()])?;
            if low > low_before && close > high_before {
                return Ok(Decision::Confirmed(verdict(bars, index)));
            }
        }
    }
    Ok(Decision::NotYet)
}

/// PM-PULL: the first higher low — a bar that did not undercut the lowest low before it, right
/// after the bar that made that low.
pub fn higher_low(bars: &[Bar]) -> Result<Decision, KernelError> {
    check_series(bars)?;
    let Some(first) = bars.first() else {
        return Ok(Decision::Unknown(Unknown::NoBars));
    };
    let mut lowest = first.low();
    let mut lowest_at = 0;
    for index in 1..bars.len() {
        let [low, floor] = common([bars[index].low(), lowest])?;
        if lowest_at == index - 1 && low > floor {
            return Ok(Decision::Confirmed(verdict(bars, index)));
        }
        if low <= floor {
            lowest = bars[index].low();
            lowest_at = index;
        }
    }
    Ok(Decision::NotYet)
}

/// PB-BRK: the breakout failed — the first close under `pivot × (1 − buffer)` once the breakout
/// bar's low (`breakout_low`) has been traded under, on that bar or before it (STR-32 v0.5: both).
/// The failure is the verdict (`Confirmed`); the caller stops on it. `bars` = M15 bars from the
/// one after the breakout bar.
pub fn failed_breakout(
    bars: &[Bar],
    pivot: Price,
    buffer_bp: u32,
    breakout_low: Price,
) -> Result<Decision, KernelError> {
    check_series(bars)?;
    let floor = level_times(pivot, "pivot", BP_PER_UNIT - buffer(buffer_bp)?)?;
    let under_low = level_times(breakout_low, "breakout_low", BP_PER_UNIT)?;
    if bars.is_empty() {
        return Ok(Decision::Unknown(Unknown::NoBars));
    }
    let mut broke_low = false;
    for (index, bar) in bars.iter().enumerate() {
        let [low, line] = scaled(bar.low(), &under_low)?;
        broke_low |= low < line;
        if broke_low && close_under(bar, &floor)? {
            return Ok(Decision::Confirmed(verdict(bars, index)));
        }
    }
    Ok(Decision::NotYet)
}

/// PB-BRK's missed-breakout entry: after a retest of the pivot (a low at or under `pivot × (1 +
/// touch)`), a bullish bar closing over the pivot — unless a close under `pivot × (1 − buffer)`
/// failed the breakout first. `bars` start after the missed entry (the caller's instant).
pub fn retest_hold(
    bars: &[Bar],
    pivot: Price,
    touch_bp: u32,
    buffer_bp: u32,
) -> Result<Decision, KernelError> {
    check_series(bars)?;
    let floor = level_times(pivot, "pivot", BP_PER_UNIT - buffer(buffer_bp)?)?;
    let reach = level_times(
        pivot,
        "pivot",
        BP_PER_UNIT
            .checked_add(i64::from(touch_bp))
            .ok_or(KernelError::Overflow)?,
    )?;
    let at_pivot = level_times(pivot, "pivot", BP_PER_UNIT)?;
    if bars.is_empty() {
        return Ok(Decision::Unknown(Unknown::NoBars));
    }
    let mut retested = false;
    for (index, bar) in bars.iter().enumerate() {
        if close_under(bar, &floor)? {
            return Ok(Decision::Invalidated(verdict(bars, index)));
        }
        let [low, reach_at] = scaled(bar.low(), &reach)?;
        retested |= low <= reach_at;
        let [close, pivot_at] = scaled(bar.close(), &at_pivot)?;
        let [close_again, open] = common([bar.close(), bar.open()])?;
        if retested && close > pivot_at && close_again > open {
            return Ok(Decision::Confirmed(verdict(bars, index)));
        }
    }
    Ok(Decision::NotYet)
}

/// PB-REV: bar `at` is a volume climax — its volume is at or over the `rank`-th largest volume of
/// `bars[..=at]` (`rank` ≥ 1: 1 = the session's largest so far), with at least `min_bars` bars
/// read. `bars` = the session's bars from its first (the caller's cut for this kernel).
pub fn volume_climax(
    bars: &[Bar],
    at: usize,
    rank: usize,
    min_bars: usize,
) -> Result<Decision, KernelError> {
    check_series(bars)?;
    if rank == 0 || min_bars == 0 {
        return Err(KernelError::InvalidParameter {
            name: if rank == 0 { "rank" } else { "min_bars" },
            reason: "at least 1".to_owned(),
        });
    }
    if bars.is_empty() {
        return Ok(Decision::Unknown(Unknown::NoBars));
    }
    if at >= bars.len() {
        return Err(KernelError::InvalidParameter {
            name: "at",
            reason: format!("bar {at} of {}", bars.len()),
        });
    }
    let read = &bars[..=at];
    if read.len() < min_bars.max(rank) {
        return Ok(Decision::Unknown(Unknown::TooFewBars {
            need: min_bars.max(rank),
            have: read.len(),
        }));
    }
    let mut volumes: Vec<i64> = read.iter().map(Bar::volume).collect();
    volumes.sort_unstable_by(|a, b| b.cmp(a));
    Ok(if bars[at].volume() >= volumes[rank - 1] {
        Decision::Confirmed(verdict(bars, at))
    } else {
        Decision::NotYet
    })
}

fn verdict(bars: &[Bar], index: usize) -> Verdict {
    Verdict {
        at_ns: bars[index].ts_ns(),
        index,
    }
}

/// A level times `multiplier` / 10 000, kept as `(raw × multiplier, scale)` so a price compares
/// against it exactly (`price × 10 000` at the common scale).
struct Scaled {
    raw: i128,
    scale: u8,
}

fn level_times(level: Price, name: &'static str, multiplier: i64) -> Result<Scaled, KernelError> {
    if level.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("a level must be positive, got raw {}", level.raw()),
        });
    }
    Ok(Scaled {
        raw: i128::from(level.raw())
            .checked_mul(i128::from(multiplier))
            .ok_or(KernelError::Overflow)?,
        scale: level.scale(),
    })
}

/// `[price × 10 000, level]` at their common scale.
fn scaled(price: Price, level: &Scaled) -> Result<[i128; 2], KernelError> {
    let scale = price.scale().max(level.scale);
    let price = widen(price.raw(), price.scale(), scale)?
        .checked_mul(i128::from(BP_PER_UNIT))
        .ok_or(KernelError::Overflow)?;
    Ok([price, widen_i128(level.raw, level.scale, scale)?])
}

fn close_under(bar: &Bar, floor: &Scaled) -> Result<bool, KernelError> {
    let [close, floor] = scaled(bar.close(), floor)?;
    Ok(close < floor)
}

fn buffer(buffer_bp: u32) -> Result<i64, KernelError> {
    let b = i64::from(buffer_bp);
    if b >= BP_PER_UNIT {
        return Err(KernelError::InvalidParameter {
            name: "buffer_bp",
            reason: format!("a buffer under 100 %, got {buffer_bp} bp"),
        });
    }
    Ok(b)
}

/// Prices at their common (largest) scale.
fn common<const N: usize>(prices: [Price; N]) -> Result<[i128; N], KernelError> {
    let scale = prices.iter().map(|p| p.scale()).max().unwrap_or(0);
    let mut out = [0_i128; N];
    for (slot, price) in out.iter_mut().zip(prices) {
        *slot = widen(price.raw(), price.scale(), scale)?;
    }
    Ok(out)
}

fn widen(raw: i64, from: u8, to: u8) -> Result<i128, KernelError> {
    widen_i128(i128::from(raw), from, to)
}

fn widen_i128(raw: i128, from: u8, to: u8) -> Result<i128, KernelError> {
    let factor = 10_i128
        .checked_pow(u32::from(to - from))
        .ok_or(KernelError::Overflow)?;
    raw.checked_mul(factor).ok_or(KernelError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M5: i64 = 5 * 60_000_000_000;

    /// `(open, high, low, close, volume)` per bar, KR scale 0, five minutes apart.
    fn bars(rows: &[(i64, i64, i64, i64, i64)]) -> Vec<Bar> {
        rows.iter()
            .enumerate()
            .map(|(i, &(o, h, l, c, v))| {
                let p = |raw: i64| Price::new(raw, 0).expect("a price");
                Bar::new(i as i64 * M5, p(o), p(h), p(l), p(c), v).expect("a bar")
            })
            .collect()
    }

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("a price")
    }

    #[test]
    fn a_reclaim_is_a_higher_low_and_a_close_over_the_previous_high() {
        // Touch bar, a lower bar, an inside bar (higher low, close under the high), the reclaim.
        let b = bars(&[
            (1010, 1012, 1000, 1004, 10),
            (1004, 1006, 995, 998, 10),
            (998, 1005, 996, 1004, 10),
            (1004, 1010, 1001, 1008, 10),
        ]);
        assert_eq!(
            reclaim(&b, p(990), 50),
            Ok(Decision::Confirmed(Verdict {
                at_ns: 3 * M5,
                index: 3
            }))
        );
        // A close under 990 × (1 − 0.5 %) = 985.05 first: invalidated.
        let b = bars(&[(1000, 1001, 980, 984, 10), (984, 1010, 983, 1008, 10)]);
        assert_eq!(
            reclaim(&b, p(990), 50),
            Ok(Decision::Invalidated(Verdict { at_ns: 0, index: 0 }))
        );
        // 985.05 is not under: a close of 986 stands; one bar is still waiting, not unknown.
        let b = bars(&[(1000, 1001, 980, 986, 10)]);
        assert_eq!(reclaim(&b, p(990), 50), Ok(Decision::NotYet));
        assert_eq!(
            reclaim(&[], p(990), 50),
            Ok(Decision::Unknown(Unknown::NoBars))
        );
        assert!(reclaim(&b, p(990), 10_000).is_err());
        assert!(reclaim(&b, p(0), 50).is_err());
    }

    #[test]
    fn a_higher_low_follows_the_bar_that_made_the_lowest_low() {
        let b = bars(&[
            (100, 101, 95, 96, 1),
            (96, 97, 93, 94, 1),
            (94, 96, 93, 95, 1), // equal low: not higher
            (95, 97, 94, 96, 1), // two bars after the low: the lowest is at index 2 now
        ]);
        assert_eq!(
            higher_low(&b),
            Ok(Decision::Confirmed(Verdict {
                at_ns: 3 * M5,
                index: 3
            }))
        );
        let falling = bars(&[(100, 101, 95, 96, 1), (96, 97, 93, 94, 1)]);
        assert_eq!(higher_low(&falling), Ok(Decision::NotYet));
        assert_eq!(higher_low(&falling[..1]), Ok(Decision::NotYet));
        assert_eq!(higher_low(&[]), Ok(Decision::Unknown(Unknown::NoBars)));
    }

    #[test]
    fn a_failed_breakout_is_a_close_under_the_buffered_pivot_and_the_breakout_bars_low_broken() {
        let b = bars(&[(1010, 1015, 1001, 1012, 1), (1012, 1013, 990, 994, 1)]);
        // Breakout bar's low 992: bar 1 trades at 990 and closes at 994 < 995 — both.
        assert_eq!(
            failed_breakout(&b, p(1000), 50, p(992)),
            Ok(Decision::Confirmed(Verdict {
                at_ns: M5,
                index: 1
            }))
        );
        // The breakout bar's low at 985 is not broken: a close under the pivot alone is no failure.
        assert_eq!(
            failed_breakout(&b, p(1000), 50, p(985)),
            Ok(Decision::NotYet)
        );
        // The low broken earlier, the close under the pivot later: failed on the later bar.
        let later = bars(&[
            (1001, 1003, 984, 1000, 1),
            (1000, 1004, 996, 998, 1),
            (998, 999, 990, 994, 1),
        ]);
        assert_eq!(
            failed_breakout(&later, p(1000), 50, p(985)),
            Ok(Decision::Confirmed(Verdict {
                at_ns: 2 * M5,
                index: 2
            }))
        );
        assert_eq!(
            failed_breakout(&b[..1], p(1000), 50, p(992)),
            Ok(Decision::NotYet)
        );
        assert!(failed_breakout(&b, p(1000), 50, p(0)).is_err());
    }

    #[test]
    fn a_retest_hold_is_a_touch_then_a_bullish_close_over_the_pivot() {
        // Above the pivot, a dip to 1003 (≤ 1000 × 1.005), then a bullish close over it.
        let b = bars(&[
            (1030, 1035, 1020, 1025, 1),
            (1025, 1026, 1003, 1006, 1),
            (1006, 1015, 1004, 1012, 1),
        ]);
        assert_eq!(
            retest_hold(&b, p(1000), 50, 50),
            Ok(Decision::Confirmed(Verdict {
                at_ns: 2 * M5,
                index: 2
            }))
        );
        // A bullish bar before any retest does not confirm.
        assert_eq!(retest_hold(&b[..1], p(1000), 50, 50), Ok(Decision::NotYet));
        // A close under 995 first fails it.
        let failed = bars(&[(1010, 1011, 990, 994, 1), (994, 1010, 994, 1008, 1)]);
        assert_eq!(
            retest_hold(&failed, p(1000), 50, 50),
            Ok(Decision::Invalidated(Verdict { at_ns: 0, index: 0 }))
        );
    }

    #[test]
    fn a_volume_climax_ranks_the_bar_among_the_session_so_far() {
        let b = bars(&[
            (10, 11, 9, 10, 100),
            (10, 11, 9, 10, 300),
            (10, 11, 9, 10, 200),
            (10, 11, 9, 10, 250),
        ]);
        // Bar 3 (250) is the 2nd largest of the four: a climax at rank 2, not at rank 1.
        assert_eq!(
            volume_climax(&b, 3, 2, 4),
            Ok(Decision::Confirmed(Verdict {
                at_ns: 3 * M5,
                index: 3
            }))
        );
        assert_eq!(volume_climax(&b, 3, 1, 4), Ok(Decision::NotYet));
        // Bars after `at` are not read; too few read is unknown.
        assert_eq!(
            volume_climax(&b, 1, 1, 4),
            Ok(Decision::Unknown(Unknown::TooFewBars { need: 4, have: 2 }))
        );
        assert!(volume_climax(&b, 4, 1, 1).is_err());
        assert!(volume_climax(&b, 0, 0, 1).is_err());
    }
}
