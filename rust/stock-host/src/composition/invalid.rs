//! The core invalidation of a held playbook lot (정민님 §19 ⑨, lead 46 approved 2026-10-13
//! 17:3x; the table, its codes and its `[U]` numbers are `stock_strategy::playbook::pm`'s,
//! rule `.4`): which of its playbook's conditions hold on the completed bars a decision may read
//! — pure, the manage pass acts on them (`manage.rs`: a raise is offered as the PM variant's
//! proposal, a withdrawal discards and cancels the legs not yet filled, a record is kept on the
//! lot's sidecar).
//!
//! Every reading is a completed bar's close (no wick fires anything); a condition whose input
//! the lot does not hold — no breakout bar, no ATR, no session VWAP — does not hold.

use stock_data::bar::{Bar, to_f64};
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use stock_domain::numeric::Price;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::pm::{
    B2_FOLLOW_THROUGH_ATR_PPM, B2_WINDOW_SESSIONS, E2_GAP_LOOKBACK, E2_GAP_OPEN_PPM,
    Invalidation, L1_TREND_SMA, L2_DEPTH_ATR_PPM, M2_RVOL_MIN_PPM, P2_PULLBACK_VOLUME_RATIO_PPM,
    P3_CLOSES, R2_WINDOW_SESSIONS,
};

use super::score_geometry::PULLBACK_WINDOW;
use super::score_inputs::pullback_volume_ratio;

const PPM: i128 = 1_000_000;
const BP: i128 = 10_000;

/// What the conditions read of a held lot and its instrument (prices on the lot's scale).
#[derive(Clone, Copy, Debug)]
pub(crate) struct InvalidRead<'a> {
    /// The lot's playbook (a PB-BRK pair entered after its D1 confirmation is PB-BRK-PB).
    pub playbook: Playbook,
    /// The lot's first fill.
    pub first: i64,
    /// The scenario's `E` at the entry (PB-RET's level, PB-REV's range low).
    pub level: Option<Price>,
    /// The lot's `X` now.
    pub x: Option<Price>,
    /// `X − H` of the entry (the cushion every `H` keeps under its `X`).
    pub cushion: Option<i64>,
    /// PB-BRK: the pivot and the end of the breakout bar (`BreakoutBar::Found`).
    pub breakout: Option<(Price, i64)>,
    /// The completed D1 bars a decision may read, `(bar, end)`, oldest first.
    pub d1: &'a [(Bar, i64)],
    /// The completed M15 bars a decision may read, `(bar, end)`, oldest first.
    pub m15: &'a [(Bar, i64)],
    /// The D1 ATR14.
    pub daily_atr: Option<Price>,
    /// The package's `X` buffer.
    pub buffer_bps: u32,
    /// The session VWAP from totals that miss no bar.
    pub vwap: Option<f64>,
    /// The session RVOL a decision may read.
    pub rvol: Option<f64>,
    /// A ladder leg is still planned or resting.
    pub legs_open: bool,
    /// PB-MOM: the low of the bar the entry filled in (frozen, [`entry_bar_low`]).
    pub entry_bar_low: Option<Price>,
    /// PB-EVT: the gap's midpoint (frozen, [`gap_midpoint`]).
    pub gap_mid: Option<Price>,
}

/// One condition that holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verdict {
    /// The condition.
    pub it: Invalidation,
    /// A raise's level; `None` for a withdrawal or a record.
    pub raise_to: Option<Price>,
    /// The reading and its threshold, for the decision record.
    pub detail: String,
}

/// Every condition of the lot's playbook that holds now (`pm::Invalidation::of`'s order).
pub(crate) fn judge(read: &InvalidRead<'_>) -> Vec<Verdict> {
    Invalidation::of(read.playbook)
        .iter()
        .filter_map(|it| match it {
            Invalidation::BrkB2 => brk_b2(read),
            Invalidation::BrkPbP2 | Invalidation::RetP2 => pullback_heavy(*it, read),
            Invalidation::RetP3 => ret_p3(read),
            Invalidation::PullL1 => pull_l1(read),
            Invalidation::PullL2 => pull_l2(read),
            Invalidation::RevR2 => rev_r2(read),
            Invalidation::MomM2 => mom_m2(read),
            Invalidation::EvtE2 => evt_e2(read),
        })
        .collect()
}

fn price(raw: i128, scale: u8) -> Option<Price> {
    i64::try_from(raw)
        .ok()
        .filter(|raw| *raw > 0)
        .and_then(|raw| Price::new(raw, scale).ok())
}

/// `⌈atr × ppm / 10⁶⌉`.
fn atr_part(atr: Price, ppm: i64) -> i128 {
    let num = i128::from(atr.raw()) * i128::from(ppm);
    (num + PPM - 1).div_euclid(PPM)
}

/// The D1 bars that ended after `after`.
fn d1_after(read: &InvalidRead<'_>, after: i64) -> Vec<Bar> {
    read.d1
        .iter()
        .filter(|(_, end)| *end > after)
        .map(|(bar, _)| *bar)
        .collect()
}

/// PB-BRK B2: the first [`B2_WINDOW_SESSIONS`] D1 bars that ended after the breakout bar; the
/// first of them to close under the pivot with none before it closed over `pivot + 1 ATR` —
/// raise to the breakout band's floor `pivot − ⌈0.5 ATR⌉ − (X − H)`.
fn brk_b2(read: &InvalidRead<'_>) -> Option<Verdict> {
    let (pivot, end) = read.breakout?;
    let atr = read.daily_atr?;
    let cushion = read.cushion?;
    let follow = i128::from(pivot.raw()) + atr_part(atr, B2_FOLLOW_THROUGH_ATR_PPM);
    let window = d1_after(read, end);
    for (i, bar) in window.iter().take(B2_WINDOW_SESSIONS).enumerate() {
        let close = i128::from(bar.close().raw());
        if close > follow {
            return None;
        }
        if close < i128::from(pivot.raw()) {
            let floor = i128::from(pivot.raw())
                - atr_part(atr, i64::from(stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM))
                - i128::from(cushion);
            return Some(Verdict {
                it: Invalidation::BrkB2,
                raise_to: Some(price(floor, pivot.scale())?),
                detail: format!(
                    "session {} after the breakout closed {} under the pivot {} with no close over {} (pivot + 1 ATR); floor {floor}",
                    i + 1,
                    bar.close().raw(),
                    pivot.raw(),
                    follow
                ),
            });
        }
    }
    None
}

/// PB-BRK-PB / PB-RET P2: the score row's `pullback_volume_ratio` over the D1 bars a decision
/// may read, over [`P2_PULLBACK_VOLUME_RATIO_PPM`].
fn pullback_heavy(it: Invalidation, read: &InvalidRead<'_>) -> Option<Verdict> {
    let d1: Vec<Bar> = read.d1.iter().map(|(bar, _)| *bar).collect();
    let ratio = pullback_volume_ratio(&d1).ok()?;
    let limit = P2_PULLBACK_VOLUME_RATIO_PPM as f64 / PPM as f64;
    (ratio.is_finite() && ratio > limit).then(|| Verdict {
        it,
        raise_to: None,
        detail: format!("pullback_volume_ratio {ratio:.4} over {limit}"),
    })
}

/// PB-RET P3: the last [`P3_CLOSES`] completed M15 closes since the fill all under
/// `level × (1 − b)`, the last over `X`.
fn ret_p3(read: &InvalidRead<'_>) -> Option<Verdict> {
    let level = read.level?;
    let x = read.x?;
    let under = i128::from(level.raw()) * (BP - i128::from(read.buffer_bps)) / BP;
    let since: Vec<&Bar> = read
        .m15
        .iter()
        .filter(|(bar, _)| bar.ts_ns() >= read.first)
        .map(|(bar, _)| bar)
        .collect();
    let last = since.get(since.len().checked_sub(P3_CLOSES)?..)?;
    let all_under = last
        .iter()
        .all(|bar| i128::from(bar.close().raw()) < under);
    let over_x = last
        .last()
        .is_some_and(|bar| bar.close().raw() > x.raw());
    (all_under && over_x).then(|| Verdict {
        it: Invalidation::RetP3,
        raise_to: None,
        detail: format!(
            "{P3_CLOSES} M15 closes under {under} (level {} less {} bp), X {} unbroken",
            level.raw(),
            read.buffer_bps,
            x.raw()
        ),
    })
}

/// PB-PULL L1: the latest two confirmed D1 swing lows, the later one lower and confirmed after
/// the fill; confirmed by the latest D1 close under the D1 SMA [`L1_TREND_SMA`].
fn pull_l1(read: &InvalidRead<'_>) -> Option<Verdict> {
    let d1: Vec<Bar> = read.d1.iter().map(|(bar, _)| *bar).collect();
    let swings = detect_confirmed_swings(&d1, &pivot_params(PivotTimeframe::D1), None).ok()?;
    let lows: Vec<_> = swings
        .iter()
        .filter(|confirmed| confirmed.swing.kind == SwingKind::Low)
        .collect();
    let [.., previous, last] = lows.as_slice() else {
        return None;
    };
    if last.swing.price.raw() >= previous.swing.price.raw() {
        return None;
    }
    let (_, confirmed_end) = read.d1.get(last.confirmed_idx)?;
    if *confirmed_end <= read.first {
        return None;
    }
    let closes: Vec<Price> = d1.iter().map(Bar::close).collect();
    let sma = stock_data::indicators::sma(&closes, L1_TREND_SMA).ok()??;
    let close = d1.last()?.close();
    (to_f64(close) < sma).then(|| Verdict {
        it: Invalidation::PullL1,
        raise_to: None,
        detail: format!(
            "D1 lower low {} under {} confirmed after the fill; close {} under SMA{L1_TREND_SMA} {sma:.4}",
            last.swing.price.raw(),
            previous.swing.price.raw(),
            close.raw()
        ),
    })
}

/// PB-PULL L2 (recorded only): with a leg still open, the highest D1 high of the last
/// [`PULLBACK_WINDOW`] bars less the latest D1 close (`score_geometry`'s `pullback_depth_atr`)
/// over [`L2_DEPTH_ATR_PPM`] D1 ATR.
fn pull_l2(read: &InvalidRead<'_>) -> Option<Verdict> {
    if !read.legs_open {
        return None;
    }
    let atr = read.daily_atr.filter(|atr| atr.raw() > 0)?;
    let tail = &read.d1[read.d1.len().checked_sub(PULLBACK_WINDOW)?..];
    let high = tail.iter().map(|(bar, _)| bar.high().raw()).max()?;
    let close = tail.last()?.0.close().raw();
    let depth = i128::from(high) - i128::from(close);
    (depth * PPM > i128::from(atr.raw()) * i128::from(L2_DEPTH_ATR_PPM)).then(|| Verdict {
        it: Invalidation::PullL2,
        raise_to: None,
        detail: format!(
            "pullback {depth} under the high {high} over {} ATR ({})",
            L2_DEPTH_ATR_PPM as f64 / PPM as f64,
            atr.raw()
        ),
    })
}

/// PB-REV R2: [`R2_WINDOW_SESSIONS`] D1 bars ended after the fill and none closed over the
/// range's low (`E`) — raise to the spring's low (`X`).
fn rev_r2(read: &InvalidRead<'_>) -> Option<Verdict> {
    let level = read.level?;
    let x = read.x?;
    let window = d1_after(read, read.first);
    if window.len() < R2_WINDOW_SESSIONS {
        return None;
    }
    let held = window[..R2_WINDOW_SESSIONS]
        .iter()
        .any(|bar| bar.close().raw() > level.raw());
    (!held).then(|| Verdict {
        it: Invalidation::RevR2,
        raise_to: Some(x),
        detail: format!(
            "no close over the range low {} in {R2_WINDOW_SESSIONS} sessions after the fill; spring low {}",
            level.raw(),
            x.raw()
        ),
    })
}

/// PB-MOM M2: the latest completed M15 bar since the fill closed under the session VWAP, the
/// session RVOL under [`M2_RVOL_MIN_PPM`] — raise to the entry bar's low.
fn mom_m2(read: &InvalidRead<'_>) -> Option<Verdict> {
    let low = read.entry_bar_low?;
    let vwap = read.vwap.filter(|vwap| vwap.is_finite())?;
    let rvol = read.rvol.filter(|rvol| rvol.is_finite())?;
    let (bar, _) = read.m15.iter().rfind(|(bar, _)| bar.ts_ns() >= read.first)?;
    let rvol_min = M2_RVOL_MIN_PPM as f64 / PPM as f64;
    (to_f64(bar.close()) < vwap && rvol < rvol_min).then(|| Verdict {
        it: Invalidation::MomM2,
        raise_to: Some(low),
        detail: format!(
            "M15 close {} under the session VWAP {vwap:.4}, RVOL {rvol:.4} under {rvol_min}; entry bar low {}",
            bar.close().raw(),
            low.raw()
        ),
    })
}

/// PB-EVT E2: the latest D1 bar ended after the fill closed under the gap's midpoint.
fn evt_e2(read: &InvalidRead<'_>) -> Option<Verdict> {
    let mid = read.gap_mid?;
    let bar = *d1_after(read, read.first).last()?;
    (bar.close().raw() < mid.raw()).then(|| Verdict {
        it: Invalidation::EvtE2,
        raise_to: None,
        detail: format!(
            "D1 close {} under the gap midpoint {}",
            bar.close().raw(),
            mid.raw()
        ),
    })
}

/// PB-MOM's entry bar: the low of the completed M1 bar the first fill fell in (`ts ≤ first <
/// end`), frozen at the first decision that holds it.
pub(crate) fn entry_bar_low(first: i64, m1: &[(Bar, i64)]) -> Option<Price> {
    m1.iter()
        .find(|(bar, end)| bar.ts_ns() <= first && first < *end)
        .map(|(bar, _)| bar.low())
}

/// PB-EVT's gap: of the last [`E2_GAP_LOOKBACK`] D1 bars ended at or before the fill, the
/// latest whose open is at least [`E2_GAP_OPEN_PPM`] of the prior close; its midpoint
/// `⌊(prior close + open) / 2⌋`.
pub(crate) fn gap_midpoint(first: i64, d1: &[(Bar, i64)]) -> Option<Price> {
    let before: Vec<&Bar> = d1
        .iter()
        .filter(|(_, end)| *end <= first)
        .map(|(bar, _)| bar)
        .collect();
    let from = before.len().saturating_sub(E2_GAP_LOOKBACK + 1);
    let window = &before[from..];
    window.windows(2).rev().find_map(|pair| {
        let (prior, day) = (pair[0], pair[1]);
        let prior_close = i128::from(prior.close().raw());
        let open = i128::from(day.open().raw());
        (prior_close > 0 && open * PPM >= prior_close * i128::from(E2_GAP_OPEN_PPM))
            .then(|| price((prior_close + open).div_euclid(2), day.close().scale()))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000_000_000;
    const M15: i64 = 900_000_000_000;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    fn bar(ts: i64, o: i64, h: i64, l: i64, c: i64, v: i64) -> Bar {
        Bar::new(ts, p(o), p(h), p(l), p(c), v).expect("bar")
    }

    /// `n` flat D1 bars from day `0`, `(bar, end)`.
    fn flat_days(n: usize, close: i64) -> Vec<(Bar, i64)> {
        (0..n)
            .map(|i| {
                let ts = i64::try_from(i).expect("i") * DAY;
                (bar(ts, close, close + 10, close - 10, close, 1_000), ts + DAY)
            })
            .collect()
    }

    fn read<'a>(playbook: Playbook, d1: &'a [(Bar, i64)], m15: &'a [(Bar, i64)]) -> InvalidRead<'a> {
        InvalidRead {
            playbook,
            first: 0,
            level: None,
            x: None,
            cushion: None,
            breakout: None,
            d1,
            m15,
            daily_atr: Some(p(100)),
            buffer_bps: 30,
            vwap: None,
            rvol: None,
            legs_open: false,
            entry_bar_low: None,
            gap_mid: None,
        }
    }

    /// PB-BRK B2 RAISE: the breakout day (session 1) closes under the pivot with no close over
    /// pivot + 1 ATR — the floor 10,000 − 50 − 120 = 9,830. A follow-through close first: none.
    #[test]
    fn brk_b2_raises_to_the_band_floor_without_follow_through() {
        let mut d1 = flat_days(60, 10_000);
        let ts = 60 * DAY;
        d1.push((bar(ts, 10_050, 10_080, 9_950, 9_990, 1_000), ts + DAY));
        let mut r = read(Playbook::Brk, &d1, &[]);
        r.breakout = Some((p(10_000), ts + 3_600_000_000_000));
        r.cushion = Some(120);
        let verdicts = judge(&r);
        assert_eq!(verdicts.len(), 1, "{verdicts:?}");
        assert_eq!(verdicts[0].it, Invalidation::BrkB2);
        assert_eq!(verdicts[0].raise_to, Some(p(9_830)));

        let mut d1 = flat_days(60, 10_000);
        d1.push((bar(ts, 10_050, 10_200, 10_040, 10_150, 1_000), ts + DAY));
        d1.push((bar(ts + DAY, 10_100, 10_100, 9_900, 9_950, 1_000), ts + 2 * DAY));
        let mut r = read(Playbook::Brk, &d1, &[]);
        r.breakout = Some((p(10_000), ts + 3_600_000_000_000));
        r.cushion = Some(120);
        assert!(judge(&r).is_empty(), "a follow-through close came first");
    }

    /// PB-RET P3 WAIT: two M15 closes under 10,000 × (1 − 30 bp) = 9,970, X 9,800 unbroken.
    /// The wick test: two bars whose lows pierce it but close over it fire nothing.
    #[test]
    fn ret_p3_waits_on_closes_and_never_on_a_wick() {
        let m15 = vec![
            (bar(0, 10_000, 10_010, 9_950, 9_960, 10), M15),
            (bar(M15, 9_960, 9_980, 9_940, 9_965, 10), 2 * M15),
        ];
        let mut r = read(Playbook::Ret, &[], &m15);
        r.level = Some(p(10_000));
        r.x = Some(p(9_800));
        let verdicts = judge(&r);
        assert_eq!(verdicts.len(), 1);
        assert_eq!(verdicts[0].it, Invalidation::RetP3);
        assert_eq!(verdicts[0].raise_to, None);

        let wicks = vec![
            (bar(0, 10_000, 10_010, 9_900, 9_990, 10), M15),
            (bar(M15, 9_990, 10_000, 9_850, 9_995, 10), 2 * M15),
        ];
        let mut r = read(Playbook::Ret, &[], &wicks);
        r.level = Some(p(10_000));
        r.x = Some(p(9_800));
        assert!(judge(&r).is_empty(), "a wick under the level is no close under it");
    }

    /// PB-REV R2 RAISE: three sessions after the fill, none closed over the range low 10,000 —
    /// raise to the spring low 9,700; one close over it holds.
    #[test]
    fn rev_r2_raises_to_the_spring_low() {
        let d1: Vec<(Bar, i64)> = (1..=3)
            .map(|i| (bar(i * DAY, 9_950, 10_000, 9_900, 9_960, 10), (i + 1) * DAY))
            .collect();
        let mut r = read(Playbook::Rev, &d1, &[]);
        r.first = DAY;
        r.level = Some(p(10_000));
        r.x = Some(p(9_700));
        let verdicts = judge(&r);
        assert_eq!(verdicts[0].it, Invalidation::RevR2);
        assert_eq!(verdicts[0].raise_to, Some(p(9_700)));

        let mut held = d1.clone();
        held[1].0 = bar(2 * DAY, 9_950, 10_100, 9_900, 10_050, 10);
        let mut r = read(Playbook::Rev, &held, &[]);
        r.first = DAY;
        r.level = Some(p(10_000));
        r.x = Some(p(9_700));
        assert!(judge(&r).is_empty());
    }

    /// PB-MOM M2 RAISE: the M15 close 10,040 under the VWAP 10,050 with RVOL 0.8 — raise to the
    /// entry bar's low 10,010; RVOL 1.2 holds.
    #[test]
    fn mom_m2_raises_to_the_entry_bar_low() {
        let m15 = vec![(bar(0, 10_060, 10_070, 10_030, 10_040, 10), M15)];
        let mut r = read(Playbook::Mom, &[], &m15);
        r.entry_bar_low = Some(p(10_010));
        r.vwap = Some(10_050.0);
        r.rvol = Some(0.8);
        let verdicts = judge(&r);
        assert_eq!(verdicts[0].it, Invalidation::MomM2);
        assert_eq!(verdicts[0].raise_to, Some(p(10_010)));
        r.rvol = Some(1.2);
        assert!(judge(&r).is_empty());
    }

    /// PB-EVT E2 WAIT: the gap day opened 11,000 over the prior close 10,000 (≥ 1.10): midpoint
    /// 10,500; a D1 close 10,400 after the fill withdraws the legs.
    #[test]
    fn evt_e2_waits_under_the_gap_midpoint() {
        let mut d1 = flat_days(5, 10_000);
        d1.push((bar(5 * DAY, 11_000, 11_500, 10_900, 11_400, 10), 6 * DAY));
        let mid = gap_midpoint(6 * DAY, &d1).expect("the gap");
        assert_eq!(mid, p(10_500));
        d1.push((bar(6 * DAY, 11_000, 11_000, 10_300, 10_400, 10), 7 * DAY));
        let mut r = read(Playbook::Evt, &d1, &[]);
        r.first = 6 * DAY;
        r.gap_mid = Some(mid);
        let verdicts = judge(&r);
        assert_eq!(verdicts[0].it, Invalidation::EvtE2);
    }

    /// PB-PULL L2 is recorded only while a leg is open; L1 needs a lower low confirmed after the
    /// fill (flat days have none).
    #[test]
    fn pull_l2_records_a_deep_pullback_with_legs_open() {
        let mut d1 = flat_days(20, 10_000);
        let ts = 20 * DAY;
        d1.push((bar(ts, 10_000, 10_000, 9_600, 9_650, 10), ts + DAY));
        let mut r = read(Playbook::Pull, &d1, &[]);
        r.legs_open = true;
        let verdicts = judge(&r);
        assert_eq!(
            verdicts.iter().map(|v| v.it).collect::<Vec<_>>(),
            vec![Invalidation::PullL2],
            "10,010 − 9,650 = 360 over 3 ATR (300)"
        );
        r.legs_open = false;
        assert!(judge(&r).is_empty());
    }

    /// D1 bars along `legs` from `start` (each leg `(to, bars)`, a straight walk of closes), each
    /// opening at the previous close with a 25 wick each side, volume `volume(i)`.
    fn walk(start: i64, legs: &[(i64, i64)], volume: impl Fn(usize) -> i64) -> Vec<(Bar, i64)> {
        let mut closes = vec![start];
        for &(to, n) in legs {
            let from = *closes.last().expect("a close");
            for i in 1..=n {
                closes.push(from + (to - from) * i / n);
            }
        }
        closes
            .windows(2)
            .enumerate()
            .map(|(i, pair)| {
                let (open, close) = (pair[0], pair[1]);
                let ts = i64::try_from(i).expect("i") * DAY;
                (
                    bar(
                        ts,
                        open,
                        open.max(close) + 25,
                        open.min(close) - 25,
                        close,
                        volume(i),
                    ),
                    ts + DAY,
                )
            })
            .collect()
    }

    /// PB-PULL L1 WAIT: lows 8,975 then 8,475 (a lower low, its reversal over 4 %) confirmed
    /// after the fill (the fill at the 8,500 close's bar), the last close 9,300 under the SMA50
    /// (9,767): the legs are withdrawn. Filled after the confirmation: nothing.
    #[test]
    fn pull_l1_waits_on_a_confirmed_lower_low_under_the_average() {
        let d1 = walk(
            10_000,
            &[
                (10_000, 29),
                (11_000, 10),
                (9_000, 10),
                (10_500, 10),
                (8_500, 10),
                (9_300, 8),
            ],
            |_| 1_000,
        );
        let low_bar = d1
            .iter()
            .position(|(bar, _)| bar.close().raw() == 8_500)
            .expect("the 8,500 close");
        let mut r = read(Playbook::Pull, &d1, &[]);
        r.first = d1[low_bar].1;
        let verdicts = judge(&r);
        assert_eq!(
            verdicts.iter().map(|v| v.it).collect::<Vec<_>>(),
            vec![Invalidation::PullL1],
            "{verdicts:?}"
        );
        r.first = d1.last().expect("a bar").1;
        assert!(judge(&r).is_empty(), "the lower low was confirmed before the fill");
    }

    /// PB-BRK-PB P2 WAIT: a confirmed D1 high at 11,000 after 55 sessions of 1,000 shares, the
    /// pullback after it on 3,000 — the ratio 3.0 over 1.5 withdraws the legs; on 1,200 (1.2)
    /// nothing.
    #[test]
    fn brkpb_p2_waits_on_a_heavy_pullback() {
        let heavy = walk(10_000, &[(10_000, 55), (11_000, 10), (10_400, 5)], |i| {
            if i >= 65 { 3_000 } else { 1_000 }
        });
        let r = read(Playbook::BrkPb, &heavy, &[]);
        let verdicts = judge(&r);
        assert_eq!(verdicts.len(), 1, "{verdicts:?}");
        assert_eq!(verdicts[0].it, Invalidation::BrkPbP2);
        let light = walk(10_000, &[(10_000, 55), (11_000, 10), (10_400, 5)], |i| {
            if i >= 65 { 1_200 } else { 1_000 }
        });
        assert!(judge(&read(Playbook::BrkPb, &light, &[])).is_empty());
    }

    /// PB-MOM's entry bar is the M1 bar the fill fell in.
    #[test]
    fn the_entry_bar_holds_the_fill() {
        let minute = 60_000_000_000;
        let m1 = vec![
            (bar(0, 100, 105, 99, 104, 1), minute),
            (bar(minute, 104, 110, 103, 109, 1), 2 * minute),
        ];
        assert_eq!(entry_bar_low(minute + 5, &m1), Some(p(103)));
        assert_eq!(entry_bar_low(3 * minute, &m1), None);
    }
}
