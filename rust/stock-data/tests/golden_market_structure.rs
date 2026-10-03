//! DAT-25 market structure (`stock_data::structure::market_structure`, `fvg`).
//!
//! 1. **Hand calculation** — the zone engine's 68-bar fixture (its zigzag is
//!    traced in `golden_zones.rs`) plus one sweep bar: the BOS/CHoCH of both
//!    depths, the order blocks with mitigation/invalidation, one gap's fill,
//!    the equal lows and the sweep are asserted as computed by hand.
//! 2. **Causality** — the structure of every prefix is the whole series'
//!    items known by then (immutable fields equal, lifecycle indices after
//!    the cut absent); a different future does not touch them.
//! 3. **Higher timeframe** — a gap of completed periods only: the forming
//!    period (the `lookahead_on` + `high[0]` trap) never makes a gap.
//! 4. **Zone evidence** — structure attaches beside the zones, which stay as
//!    `build_zones` made them.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::structure::fvg::{Bias, FairValueGap, GapFrame, GapState, higher_tf_gaps};
use stock_data::structure::market_structure::{
    BlockState, BreakKind, Depth, MarketStructure, StructureParams, build_market_structure,
    structure_zone_evidence,
};
use stock_data::structure::swings::SwingKind;
use stock_data::structure::zones::{ZoneSource, build_zones};
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).unwrap()
}

/// Bars from closes — the `golden_zones.rs` rule: open = previous close; a
/// down bar has high = open + 1, low = close − 2; an up bar high = close + 1,
/// low = open; the first bar is `[c − 1, c + 1]`.
fn bars_from(closes: &[i64]) -> Vec<Bar> {
    let mut out = Vec::with_capacity(closes.len());
    for (i, &c) in closes.iter().enumerate() {
        let o = if i == 0 { c } else { closes[i - 1] };
        let (h, l) = if i == 0 {
            (c + 1, c - 1)
        } else if c < o {
            (o + 1, c - 2)
        } else {
            (c + 1, o)
        };
        out.push(Bar::new(i as i64 * DAY_NS, px(o), px(h), px(l), px(c), 1_000).unwrap());
    }
    out
}

fn ramp(out: &mut Vec<i64>, to: i64, step: i64) {
    let mut c = *out.last().unwrap();
    assert!(
        step != 0 && (to - c) % step == 0 && (to - c) / step >= 0,
        "ramp {c} → {to} by {step} never lands"
    );
    while c != to {
        c += step;
        out.push(c);
    }
}

fn zone_closes() -> Vec<i64> {
    let mut c = vec![1000];
    ramp(&mut c, 900, -10);
    ramp(&mut c, 1000, 10);
    ramp(&mut c, 900, -10);
    ramp(&mut c, 960, 10);
    ramp(&mut c, 870, -10);
    c.extend([880, 890, 897, 880]);
    ramp(&mut c, 850, -10);
    ramp(&mut c, 1000, 10);
    assert_eq!(c.len(), 68);
    c
}

/// The 68-bar zone fixture and bar 68: open 1000, high 1005, low 995, close
/// 998 — a wick above both swing highs at 1001 that closes back below.
fn fixture() -> Vec<Bar> {
    let mut bars = bars_from(&zone_closes());
    bars.push(Bar::new(68 * DAY_NS, px(1000), px(1005), px(995), px(998), 1_000).unwrap());
    bars
}

fn structure(bars: &[Bar]) -> MarketStructure {
    build_market_structure(bars, None, 0, None).unwrap()
}

#[test]
fn hand_fixture_breaks_blocks_gap_equal_lows_and_sweep() {
    let bars = fixture();
    let ms = structure(&bars);

    // Swing zigzag (golden_zones): HIGH 1001 @1/@21, LOW 898 @10/@30, HIGH 961
    // @37 (confirmed @40), LOW 848 @52. Internal fractal (5 bars): HIGH 1001
    // @21, 961 @37, 898 @49 (confirmed @54); LOW 898 @10, 898 @30, 848 @52.
    let swing: Vec<_> = ms
        .swing_pivots
        .iter()
        .map(|p| (p.idx, p.confirmed_idx))
        .collect();
    assert_eq!(
        swing,
        vec![(1, 4), (10, 14), (21, 24), (30, 34), (37, 40), (52, 56)]
    );
    let internal: Vec<_> = ms
        .internal_pivots
        .iter()
        .map(|p| (p.idx, p.kind, p.price))
        .collect();
    assert_eq!(
        internal,
        vec![
            (10, SwingKind::Low, px(898)),
            (21, SwingKind::High, px(1001)),
            (30, SwingKind::Low, px(898)),
            (37, SwingKind::High, px(961)),
            (49, SwingKind::High, px(898)),
            (52, SwingKind::Low, px(848)),
        ]
    );

    // Close 890 @43 < swing low 898 (pivot @30): first break, no trend → BOS.
    // The internal low 898 @30 breaks on the same bar at the same level and is
    // not repeated. Close 900 @57 > internal high 898 @49 against the internal
    // down trend → CHoCH; close 970 @64 > swing high 961 → swing CHoCH.
    let breaks: Vec<_> = ms
        .breaks
        .iter()
        .map(|b| {
            (
                b.idx,
                b.depth,
                b.kind,
                b.direction,
                b.level,
                b.pivot_idx,
                b.pivot_confirmed_idx,
            )
        })
        .collect();
    assert_eq!(
        breaks,
        vec![
            (
                43,
                Depth::Swing,
                BreakKind::Bos,
                Bias::Bear,
                px(898),
                30,
                34
            ),
            (
                57,
                Depth::Internal,
                BreakKind::Choch,
                Bias::Bull,
                px(898),
                49,
                54
            ),
            (
                64,
                Depth::Swing,
                BreakKind::Choch,
                Bias::Bull,
                px(961),
                37,
                40
            ),
        ]
    );

    // Bear break @43: the highest high in (30, 43) is 961 @37 (latest tie); the
    // last up-closing bar back from it is @36 (open 950, close 960) → [950, 961].
    // Reached by the high 951 @62, closed through by 970 @64.
    // Bull break @57: the lowest low in (49, 57) is 848 @52, itself a down bar
    // (open 860) → [848, 861]; the swing CHoCH @64 finds the same bar → once.
    assert_eq!(ms.order_blocks.len(), 2, "{:#?}", ms.order_blocks);
    let b0 = &ms.order_blocks[0];
    assert_eq!(
        (
            b0.direction,
            b0.depth,
            b0.cause,
            b0.lo,
            b0.hi,
            b0.idx,
            b0.confirmed_idx
        ),
        (
            Bias::Bear,
            Depth::Swing,
            BreakKind::Bos,
            px(950),
            px(961),
            36,
            43
        )
    );
    assert_eq!((b0.mitigated_idx, b0.invalidated_idx), (Some(62), Some(64)));
    assert_eq!(b0.state(), BlockState::Invalidated);
    let b1 = &ms.order_blocks[1];
    assert_eq!(
        (
            b1.direction,
            b1.depth,
            b1.cause,
            b1.lo,
            b1.hi,
            b1.idx,
            b1.confirmed_idx
        ),
        (
            Bias::Bull,
            Depth::Internal,
            BreakKind::Choch,
            px(848),
            px(861),
            52,
            57
        )
    );
    assert_eq!(b1.state(), BlockState::Active);

    // Bars 11–13: low 920 @13 > high 911 @11 → bullish gap [911, 920] known @13.
    // Re-entered by the low 918 @28; bar 29 (low 908, close 910) both trades
    // through it and closes below its floor 911.
    let gap = ms
        .fair_value_gaps
        .iter()
        .find(|g| g.confirmed_idx == 13)
        .unwrap();
    assert_eq!(
        (gap.direction, gap.frame, gap.lo, gap.hi, gap.created_idx),
        (Bias::Bull, GapFrame::Chart, px(911), px(920), 12)
    );
    assert_eq!(
        (gap.touched_idx, gap.filled_idx, gap.invalidated_idx),
        (Some(28), Some(29), Some(29))
    );
    assert_eq!(gap.state(), GapState::Invalidated);
    assert!(
        ms.fair_value_gaps
            .iter()
            .all(|g| g.frame == GapFrame::Chart)
    );

    // Fractal (3) lows 898 @10 and 898 @30, nothing lower between → EQL known
    // @33; the low 888 @43 takes it. No other pivot pair is within 0.1 ATR.
    assert_eq!(ms.equal_levels.len(), 1, "{:#?}", ms.equal_levels);
    let eq = &ms.equal_levels[0];
    assert_eq!(
        (
            eq.kind,
            eq.lo,
            eq.hi,
            eq.first_idx,
            eq.second_idx,
            eq.confirmed_idx,
            eq.taken_idx
        ),
        (SwingKind::Low, px(898), px(898), 10, 30, 33, Some(43))
    );

    // Swing lows 898 were closed through @43 (a break, not a sweep) and 961 by
    // the close 970 @64. Bar 68 wicks to 1005 over both live highs 1001 and
    // closes 998 → one bearish sweep, the latest pivot of the furthest level.
    assert_eq!(ms.sweeps.len(), 1, "{:#?}", ms.sweeps);
    let s = &ms.sweeps[0];
    assert_eq!(
        (
            s.direction,
            s.level,
            s.pivot_idx,
            s.pivot_confirmed_idx,
            s.idx,
            s.extreme,
            s.levels_swept
        ),
        (Bias::Bear, px(1001), 21, 24, 68, px(1005), 2)
    );
}

/// Lifecycle indices after `k` are not known as of `k`.
fn clip(v: Option<usize>, k: usize) -> Option<usize> {
    v.filter(|&i| i <= k)
}

/// The whole series' structure as it must look from bar `k`.
fn known_by(full: &MarketStructure, k: usize) -> MarketStructure {
    let mut out = full.clone();
    out.as_of_idx = Some(k);
    out.internal_pivots.retain(|p| p.confirmed_idx <= k);
    out.swing_pivots.retain(|p| p.confirmed_idx <= k);
    out.breaks.retain(|b| b.idx <= k);
    out.order_blocks.retain(|b| b.confirmed_idx <= k);
    for b in &mut out.order_blocks {
        b.mitigated_idx = clip(b.mitigated_idx, k);
        b.invalidated_idx = clip(b.invalidated_idx, k);
    }
    out.fair_value_gaps.retain(|g| g.confirmed_idx <= k);
    for g in &mut out.fair_value_gaps {
        g.touched_idx = clip(g.touched_idx, k);
        g.filled_idx = clip(g.filled_idx, k);
        g.invalidated_idx = clip(g.invalidated_idx, k);
    }
    out.equal_levels.retain(|e| e.confirmed_idx <= k);
    for e in &mut out.equal_levels {
        e.taken_idx = clip(e.taken_idx, k);
    }
    out.sweeps.retain(|s| s.idx <= k);
    out.trendline_breaks.retain(|t| t.idx <= k);
    out
}

#[test]
fn every_prefix_is_the_series_known_by_then() {
    let bars = fixture();
    let full = structure(&bars);
    for k in 0..bars.len() {
        assert_eq!(structure(&bars[..=k]), known_by(&full, k), "prefix {k}");
    }
    // An item exists only from its confirming bar: the internal high 898 @49
    // is unknown until @54, the CHoCH it feeds until @57.
    assert!(
        structure(&bars[..=53])
            .internal_pivots
            .iter()
            .all(|p| p.idx != 49)
    );
    assert!(
        structure(&bars[..=56])
            .order_blocks
            .iter()
            .all(|b| b.idx != 52)
    );
    assert!(
        structure(&bars[..=57])
            .order_blocks
            .iter()
            .any(|b| b.idx == 52)
    );

    // A crash instead of the rally after bar 52: everything known by 52 is
    // the same.
    let mut other: Vec<i64> = zone_closes()[..=52].to_vec();
    ramp(&mut other, 600, -10);
    let crash = structure(&bars_from(&other));
    assert_eq!(known_by(&crash, 52), known_by(&full, 52));
}

/// A deterministic pseudo-random walk (LCG), scale 2 (as `golden_zones.rs`).
fn walk(seed: u64, n: usize) -> Vec<Bar> {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as i64
    };
    let mut close: i64 = 50_000;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let open = close;
        close = (open + next() % 1_201 - 600).max(1_000);
        let high = open.max(close) + next() % 300;
        let low = (open.min(close) - next() % 300).max(1);
        let p = |raw: i64| Fixed::new(raw, 2).unwrap();
        out.push(Bar::new(i as i64 * DAY_NS, p(open), p(high), p(low), p(close), 1_000).unwrap());
    }
    out
}

#[test]
fn random_walks_are_causal_including_weekly_gaps_and_trendline_breaks() {
    let mut seen = [0usize; 6];
    for seed in [1_u64, 7, 42, 2026] {
        let bars = walk(seed, 260);
        let weeks: Vec<i64> = (0..bars.len() as i64).map(|i| i / 5).collect();
        let full = build_market_structure(&bars, Some(&weeks), 0, None).unwrap();
        for k in [40, 121, 199, 259] {
            let prefix = build_market_structure(&bars[..=k], Some(&weeks[..=k]), 0, None).unwrap();
            assert_eq!(prefix, known_by(&full, k), "seed {seed} prefix {k}");
        }
        for b in &full.breaks {
            assert!(
                b.pivot_confirmed_idx < b.idx,
                "a break follows its pivot's confirmation"
            );
        }
        for o in &full.order_blocks {
            assert!(o.idx < o.confirmed_idx && o.lo.raw() <= o.hi.raw());
        }
        for g in &full.fair_value_gaps {
            assert!(g.created_idx < g.confirmed_idx && g.lo.raw() < g.hi.raw());
        }
        seen[0] += full.breaks.len();
        seen[1] += full.order_blocks.len();
        seen[2] += full
            .fair_value_gaps
            .iter()
            .filter(|g| g.frame == GapFrame::Higher)
            .count();
        seen[3] += full.equal_levels.len();
        seen[4] += full.sweeps.len();
        seen[5] += full.trendline_breaks.len();
    }
    assert!(
        seen.iter().all(|n| *n > 0),
        "every item kind occurs: {seen:?}"
    );
}

/// Weekly keys over daily bars: w0 = bars 0–4 (high 1005), w1 = 5–9, w2 =
/// 10–14 (low 1250), w3 = 15–17 still forming.
fn weekly_case() -> (Vec<Bar>, Vec<i64>) {
    let closes = [
        1000, 1001, 1002, 1003, 1004, 1050, 1100, 1150, 1200, 1250, 1260, 1270, 1280, 1290, 1300,
        1290, 1280, 1270,
    ];
    let keys = (0..closes.len() as i64).map(|i| i / 5).collect();
    (bars_from(&closes), keys)
}

fn higher(gaps: &[FairValueGap]) -> Vec<FairValueGap> {
    gaps.iter()
        .copied()
        .filter(|g| g.frame == GapFrame::Higher)
        .collect()
}

#[test]
fn a_higher_timeframe_gap_needs_its_third_period_completed() {
    let (bars, keys) = weekly_case();
    // As of bar 14 week 2 is the last (forming) period: its low 1250 above
    // week 0's high 1005 would be a gap only by reading an unfinished bar.
    let at14 = higher_tf_gaps(&bars[..=14], &keys[..=14], 14, 0.1).unwrap();
    assert!(at14.is_empty(), "{at14:#?}");
    // Bar 15 opens week 3, so week 2 is complete: [1005, 1250] known @15.
    let at15 = higher_tf_gaps(&bars[..=15], &keys[..=15], 14, 0.1).unwrap();
    assert_eq!(at15.len(), 1);
    let g = at15[0];
    assert_eq!(
        (g.direction, g.lo, g.hi, g.created_idx, g.confirmed_idx),
        (Bias::Bull, px(1005), px(1250), 5, 15)
    );
    // Through the builder too, and the forming week 3 adds nothing.
    let ms = build_market_structure(&bars, Some(&keys), 0, None).unwrap();
    assert_eq!(higher(&ms.fair_value_gaps), vec![g]);
    let without = build_market_structure(&bars, None, 0, None).unwrap();
    assert!(higher(&without.fair_value_gaps).is_empty());

    // Keys must be one per bar and never decrease.
    let mut bad = keys.clone();
    bad[7] = 0;
    assert!(matches!(
        higher_tf_gaps(&bars, &bad, 14, 0.1),
        Err(KernelError::InvalidParameter { .. })
    ));
    assert!(higher_tf_gaps(&bars, &keys[1..], 14, 0.1).is_err());
}

#[test]
fn structure_evidence_sits_beside_the_zones() {
    let bars = fixture();
    let zones = build_zones(&bars, None, None).unwrap();
    let ms = structure(&bars);
    let evidence = structure_zone_evidence(&zones, &ms).unwrap();
    let of = |ordinal: usize| {
        evidence
            .iter()
            .find(|e| e.ordinal == ordinal)
            .map(|e| e.sources.clone())
            .unwrap_or_default()
    };
    // Zone 1 = the 898 lows: broken @43 (BOS), the internal CHoCH through 898
    // @57, the equal lows 898/898.
    let z1 = of(1);
    for s in [ZoneSource::Bos, ZoneSource::Choch, ZoneSource::EqualLows] {
        assert!(z1.contains(&s), "{z1:?}");
    }
    // Zone 0 = the 1001 highs: swept by bar 68.
    assert!(of(0).contains(&ZoneSource::LiquiditySweep), "{:?}", of(0));
    // The zones' own evidence is the swing pivots only, as build_zones made it.
    assert_eq!(zones.zones[1].sources, vec![ZoneSource::SwingLow]);
    // Mismatched as-of is refused.
    let short = structure(&bars[..60]);
    assert!(structure_zone_evidence(&zones, &short).is_err());
}

#[test]
fn refusals_and_empty_input() {
    let empty = build_market_structure(&[], None, 0, None).unwrap();
    assert!(empty.breaks.is_empty() && empty.as_of_idx.is_none());
    let bars = fixture();
    let bad = StructureParams {
        internal_len: 0,
        ..StructureParams::default()
    };
    assert!(build_market_structure(&bars, None, 0, Some(&bad)).is_err());
    let nan = StructureParams {
        equal_atr: f64::NAN,
        ..StructureParams::default()
    };
    assert!(build_market_structure(&bars, None, 0, Some(&nan)).is_err());
}
