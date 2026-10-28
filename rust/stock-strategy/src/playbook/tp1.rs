//! Where a playbook lot's TP1 and TP2 lie (`plan/impl/FLOW-1018.md` §1-7, 정민님 2026-10-18 #7
//! → 06:2x; its numbers are [`super::pm::PM_RULE`]'s — a change of them bumps that rule).
//!
//! TP1 sells nothing: the first actionable mark at or over it sets the TP1 line ([`split_line`],
//! `TP1 − ⌈0.3·D⌉`) by the lot's profile (`super::profile`, FLOW-1018 §1-7 '구현 10-18 — 프로필') —
//! a swing lot guards half its shares there (the host's `pm.tp1` machine, the reducer's TP1
//! guard), the rest kept on structure; a day lot raises the whole lot's stop to it. TP2 is drawn
//! and recorded, never sold by itself: every strong band over the lot, TP1's and TP2's included,
//! is the strong-band judgment's (`super::profile::judge_band`). Both lines are drawn once, at the
//! first fill, from the scenario's entry line `E` and the D1 ATR frozen at entry `D` (G-1: ATR
//! units — R units go absurdly far on a laddered lot): TP1 = [`locate`]`(E)`, TP2 =
//! [`locate`]`(TP1)`.
//!
//! [`locate`] from a base:
//! 1. the nearest `STRUCTURE.CONFLUENCE` resistance band whose strength is the zone machine's
//!    "strong" (≥ the caller's threshold, `ZONE_TP_MIN_STRENGTH_MILLI` — one definition) **and**
//!    whose low lies in `[base + 1.0·D, base + 3.0·D]` ([`STRONG_WINDOW_PPM`]): one tick under its
//!    low ([`Basis::StrongBand`]). A strong band nearer than 1.0·D is passed — the price has to
//!    clear it anyway, and a line that near would be taken on noise — for the next strong band in
//!    the window;
//! 2. else, in `[base + 1.5·D, base + 3.0·D]` ([`FALLBACK_WINDOW_PPM`] — a strong band too far or
//!    too near): the nearest band of any strength, one tick under its low ([`Basis::Band`]), else
//!    the latest confirmed D1 swing high in that window, one tick under it
//!    ([`Basis::SwingHigh`]);
//! 3. else `base + 3.0·D` on the tick grid, rounded down ([`Basis::Cap`]).
//!
//! The windows and the cushion are [U] (FLOW-1018 §G-1/G-2: measured by the counterfactual arms).

use stock_data::error::KernelError;
use stock_data::tick::{round_to_market_tick, tick_size};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, RoundMode};

/// The strong band's window over the base, in `D` ppm: its low in `[base + 1.0·D, base + 3.0·D]`.
pub const STRONG_WINDOW_PPM: (u32, u32) = (1_000_000, 3_000_000);

/// The fallback window over the base, in `D` ppm: `[base + 1.5·D, base + 3.0·D]`; its far edge is
/// also the cap.
pub const FALLBACK_WINDOW_PPM: (u32, u32) = (1_500_000, 3_000_000);

/// The TP1 split line's cushion under TP1, in `D` ppm: `⌈0.3·D⌉` (정민님 '노이즈에 털리지 않게' —
/// the TP1 price itself would leave on the touching tick's one-tick wobble).
pub const SPLIT_CUSHION_PPM: u32 = 300_000;

/// One `STRUCTURE.CONFLUENCE` resistance band, on the lot's price scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResistanceBand {
    /// Its low.
    pub lo: Price,
    /// Its high.
    pub hi: Price,
    /// Its strength (`res{k}_strength`, scale 3), when the fact states it.
    pub strength_milli: Option<i64>,
}

/// What a located line stands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Basis {
    /// The nearest strong band in the strong window.
    StrongBand,
    /// The nearest band of any strength in the fallback window.
    Band,
    /// The latest confirmed D1 swing high in the fallback window.
    SwingHigh,
    /// `base + 3.0·D`.
    Cap,
}

impl Basis {
    /// The basis's spelling on the decision record (`tp1_basis`, `tp2_basis`).
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::StrongBand => "STRONG_BAND",
            Self::Band => "BAND",
            Self::SwingHigh => "SWING_HIGH",
            Self::Cap => "ATR_CAP",
        }
    }
}

/// A located take-profit line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Located {
    /// The line, on the market's tick grid, over the base.
    pub line: Price,
    /// What it stands on.
    pub basis: Basis,
}

/// The line over `base` (module doc): `bands` in any order, `swing_highs` the confirmed D1 swing
/// highs oldest first, `d` the D1 ATR frozen at entry, `strong_milli` the strong-band threshold.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `d` or `base` is not positive or a price is off the
/// base's scale; what [`tick_size`] refuses; an overflow.
pub fn locate(
    market: MarketId,
    base: Price,
    bands: &[ResistanceBand],
    swing_highs: &[Price],
    d: Price,
    strong_milli: i64,
) -> Result<Located, KernelError> {
    let scale = base.scale();
    if base.raw() <= 0 || d.raw() <= 0 {
        return Err(invalid("base_or_d", "not positive"));
    }
    let off_scale = d.scale() != scale
        || bands
            .iter()
            .any(|band| band.lo.scale() != scale || band.hi.scale() != scale)
        || swing_highs.iter().any(|high| high.scale() != scale);
    if off_scale {
        return Err(invalid("scale", "off the base's scale"));
    }
    let edge = |ppm: u32| -> Result<i64, KernelError> {
        let add = i128::from(d.raw()) * i128::from(ppm) / 1_000_000;
        i64::try_from(i128::from(base.raw()) + add).map_err(|_| invalid("window", "overflow"))
    };
    let within = |raw: i64, (near, far): (i64, i64)| raw >= near && raw <= far;
    let strong = (edge(STRONG_WINDOW_PPM.0)?, edge(STRONG_WINDOW_PPM.1)?);
    let fallback = (edge(FALLBACK_WINDOW_PPM.0)?, edge(FALLBACK_WINDOW_PPM.1)?);
    let nearest = |window: (i64, i64), strong_only: bool| {
        bands
            .iter()
            .filter(|band| band.lo.raw() < band.hi.raw() && within(band.lo.raw(), window))
            .filter(|band| !strong_only || band.strength_milli.is_some_and(|s| s >= strong_milli))
            .map(|band| band.lo)
            .min_by_key(|lo| lo.raw())
    };
    if let Some(lo) = nearest(strong, true) {
        return Ok(Located {
            line: tick_under(market, lo)?,
            basis: Basis::StrongBand,
        });
    }
    if let Some(lo) = nearest(fallback, false) {
        return Ok(Located {
            line: tick_under(market, lo)?,
            basis: Basis::Band,
        });
    }
    if let Some(high) = swing_highs
        .iter()
        .rev()
        .find(|high| within(high.raw(), fallback))
    {
        return Ok(Located {
            line: tick_under(market, *high)?,
            basis: Basis::SwingHigh,
        });
    }
    let cap = Price::new(fallback.1, scale)?;
    Ok(Located {
        line: round_to_market_tick(market, cap, RoundMode::Down)?,
        basis: Basis::Cap,
    })
}

/// The records of a lot's TP1 (the host's `Cause::Tp1`): the lines drawn or not, the guard set,
/// deferred or waived, the legs the touch withdraws, the guard covering the whole lot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tp1Mark {
    /// The lines drawn (`PM_TP1_SET`).
    Set,
    /// The lines cannot be drawn — no `E` or no `D` (`PM_TP1_LINE_UNKNOWN`).
    LineUnknown,
    /// TP1 touched: the guard set (`PM_TP1_GUARD_SET`).
    GuardSet,
    /// TP1 touched while a sale or a buy worked: the guard waits (`PM_TP1_GUARD_DEFERRED`).
    Deferred,
    /// TP1 touched with fewer than two shares: no guard (`PM_TP1_WAIVED_QTY`).
    WaivedQty,
    /// The legs the touch withdraws (`PM_TP1_LEGS_WITHDRAWN`).
    LegsWithdrawn,
    /// The lot down to its guarded shares: the guard's line their stop (`PM_TP1_GUARD_COVERS_LOT`).
    CoversLot,
    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': a day lot's TP1 touched — the whole lot's stop raised
    /// to the TP1 line `TP1 − ⌈0.3·D⌉` (`PM_TP1_LINE_SET`, every share; the swing profile's guard
    /// takes half).
    LineSet,
    /// G2 audits 10-18 (safety LOW 5 · strategy H2): the TP1 line could not be the stop — the
    /// price is at or under it already (a raise never goes at or over the price) — so the whole
    /// lot is sold as the take-profit the touch earned (`PM_TP1_LINE_SELL`).
    LineSell,
    /// G2 safety audit 2 LOW ⑥: the TP1 line's sale ended with the lot still holding shares —
    /// asked again (`PM_TP1_LINE_SELL_RETRY`, the day lot's own word).
    LineSellRetry,
    /// 2026-10-29 (the lead's PM-1): TP1 touched — the first partial due (`PM_TP1_PART_DUE`; the
    /// exit table sells it on the lot's next bar). `GuardSet`, `Deferred`'s guard wait, `WaivedQty`,
    /// `LineSet`, `LineSell` and `LineSellRetry` are older lots' records, no longer made.
    PartDue,
}

impl Tp1Mark {
    /// Every record.
    pub const ALL: [Tp1Mark; 11] = [
        Tp1Mark::Set,
        Tp1Mark::LineUnknown,
        Tp1Mark::GuardSet,
        Tp1Mark::Deferred,
        Tp1Mark::WaivedQty,
        Tp1Mark::LegsWithdrawn,
        Tp1Mark::CoversLot,
        Tp1Mark::LineSet,
        Tp1Mark::LineSell,
        Tp1Mark::LineSellRetry,
        Tp1Mark::PartDue,
    ];

    /// The reason registry's code (owner `pm`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Tp1Mark::Set => "PM_TP1_SET",
            Tp1Mark::LineUnknown => "PM_TP1_LINE_UNKNOWN",
            Tp1Mark::GuardSet => "PM_TP1_GUARD_SET",
            Tp1Mark::Deferred => "PM_TP1_GUARD_DEFERRED",
            Tp1Mark::WaivedQty => "PM_TP1_WAIVED_QTY",
            Tp1Mark::LegsWithdrawn => "PM_TP1_LEGS_WITHDRAWN",
            Tp1Mark::CoversLot => "PM_TP1_GUARD_COVERS_LOT",
            Tp1Mark::LineSet => "PM_TP1_LINE_SET",
            Tp1Mark::LineSell => "PM_TP1_LINE_SELL",
            Tp1Mark::LineSellRetry => "PM_TP1_LINE_SELL_RETRY",
            Tp1Mark::PartDue => "PM_TP1_PART_DUE",
        }
    }

    /// The record a code names.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Tp1Mark> {
        Tp1Mark::ALL.into_iter().find(|mark| mark.code() == code)
    }
}

/// The TP1 split line, `tp1 − ⌈0.3·D⌉` ([`SPLIT_CUSHION_PPM`]): the stop of the half the split
/// keeps for TP2. `None` at or under zero or off scale.
#[must_use]
pub fn split_line(tp1: Price, d: Price) -> Option<Price> {
    if tp1.scale() != d.scale() || d.raw() <= 0 {
        return None;
    }
    let cushion = (i128::from(d.raw()) * i128::from(SPLIT_CUSHION_PPM) + 999_999) / 1_000_000;
    let line = i64::try_from(i128::from(tp1.raw()) - cushion).ok()?;
    (line > 0)
        .then(|| Price::new(line, tp1.scale()).ok())
        .flatten()
}

/// The largest tick-grid price strictly under `level` (one tick under it — the grid under a KR
/// band edge can be finer than at it: 50,000 → 49,950).
fn tick_under(market: MarketId, level: Price) -> Result<Price, KernelError> {
    let under = Price::new(level.raw() - 1, level.scale())?;
    let tick = tick_size(market, under)?;
    Ok(under.round_to_tick(tick.raw(), RoundMode::Down)?)
}

fn invalid(name: &'static str, reason: &'static str) -> KernelError {
    KernelError::InvalidParameter {
        name,
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRONG: i64 = 4_159;

    fn kr(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    fn band(lo: i64, hi: i64, strength: Option<i64>) -> ResistanceBand {
        ResistanceBand {
            lo: kr(lo),
            hi: kr(hi),
            strength_milli: strength,
        }
    }

    // E 10,000, D 500: the strong window [10,500, 11,500], the fallback window [10,750, 11,500].
    fn tp1(bands: &[ResistanceBand], highs: &[Price]) -> Located {
        locate(MarketId::Kr, kr(10_000), bands, highs, kr(500), STRONG).expect("located")
    }

    #[test]
    fn tp_lines_are_the_first_strong_band_in_the_window() {
        let located = tp1(
            &[
                band(11_200, 11_300, Some(5_000)),
                band(10_800, 10_900, Some(4_200)),
                band(10_600, 10_700, Some(2_000)),
            ],
            &[],
        );
        assert_eq!(located.basis, Basis::StrongBand);
        assert_eq!(located.line, kr(10_790), "one KR tick (10) under 10,800");
    }

    #[test]
    fn a_strong_band_too_near_gives_way_to_the_next_strong_band_in_the_window() {
        // 10,300 is strong but under base + 1.0·D (10,500); 11,000 is the next strong band.
        let located = tp1(
            &[
                band(10_300, 10_400, Some(9_000)),
                band(11_000, 11_100, Some(4_159)),
                band(10_800, 10_900, None),
            ],
            &[],
        );
        assert_eq!(
            (located.line, located.basis),
            (kr(10_990), Basis::StrongBand)
        );
    }

    #[test]
    fn tp1_far_strong_band_falls_back_to_a_nearer_band() {
        // The only strong band lies past 3·D; the weak band at 10,900 is in the fallback window.
        let located = tp1(
            &[
                band(12_000, 12_100, Some(6_000)),
                band(10_900, 11_000, None),
                band(10_600, 10_700, Some(1_000)),
            ],
            &[],
        );
        assert_eq!(located.basis, Basis::Band);
        assert_eq!(located.line, kr(10_890));
    }

    #[test]
    fn tp1_falls_back_to_the_swing_high_then_the_cap() {
        // No band in either window: the latest swing high in [10,750, 11,500] (11,300, not the
        // older 11,100 and not 12,000 past the window).
        let located = tp1(
            &[band(10_300, 10_400, Some(9_000))],
            &[kr(11_100), kr(11_300), kr(12_000)],
        );
        assert_eq!(located.basis, Basis::SwingHigh);
        assert_eq!(located.line, kr(11_290));
        let cap = tp1(&[], &[kr(10_600)]);
        assert_eq!(cap.basis, Basis::Cap);
        assert_eq!(cap.line, kr(11_500));
    }

    #[test]
    fn tp2_is_located_from_tp1() {
        let bands = [
            band(10_800, 10_900, Some(4_200)),
            band(11_600, 11_700, Some(4_500)),
        ];
        let first = tp1(&bands, &[]);
        let second =
            locate(MarketId::Kr, first.line, &bands, &[], kr(500), STRONG).expect("located");
        assert_eq!(first.line, kr(10_790));
        // From 10,790: the strong window [11,290, 12,290] holds 11,600.
        assert_eq!((second.line, second.basis), (kr(11_590), Basis::StrongBand));
    }

    #[test]
    fn one_tick_under_a_kr_band_edge_reads_the_finer_grid() {
        let located = locate(
            MarketId::Kr,
            kr(48_000),
            &[band(50_000, 50_500, Some(5_000))],
            &[],
            kr(1_000),
            STRONG,
        )
        .expect("located");
        assert_eq!(located.line, kr(49_950), "50 KRW ticks under 50,000");
    }

    #[test]
    fn the_split_line_is_tp1_less_a_rounded_up_cushion() {
        assert_eq!(split_line(kr(10_790), kr(500)), Some(kr(10_640)));
        // ⌈0.3 × 333⌉ = 100.
        assert_eq!(split_line(kr(10_790), kr(333)), Some(kr(10_690)));
        assert_eq!(split_line(kr(100), kr(500)), None);
    }

    #[test]
    fn a_base_or_atr_that_is_not_positive_is_refused() {
        assert!(locate(MarketId::Kr, kr(10_000), &[], &[], kr(0), STRONG).is_err());
        let us = Price::new(1_000_000, 4).expect("price");
        assert!(locate(MarketId::Kr, kr(10_000), &[], &[], us, STRONG).is_err());
    }
}
