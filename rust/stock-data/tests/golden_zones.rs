//! STR-24 zone list (`stock_data::structure::zones`).
//!
//! 1. **Hand calculation** — [`fixture`] is a piecewise-linear close path whose
//!    zigzag is traced below; pivot bars, confirmation bars, merges, the break,
//!    the retest flip and the reclaim are asserted as computed by hand.
//! 2. **Compatibility** — the chart's old single support/resistance
//!    (`nearest_swing_levels`) is the edge of the first support/resistance zone.
//! 3. **Causality** — the zones of every prefix are the zones of the whole
//!    series confirmed by then, with identical immutable fields; a different
//!    future does not touch them.
//! 4. **Invariants** — over a pseudo-random walk: boxes disjoint, rankings
//!    ordered and role-consistent, strength = families + capped touches.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::indicators::wilder_atr;
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
use stock_data::structure::level_map::{KeyLevels, ZoneRole};
use stock_data::structure::swings::{SwingKind, nearest_swing_levels};
use stock_data::structure::zones::{
    ReactionDirection, ZoneParams, ZoneSet, ZoneSource, ZoneState, build_zones,
};
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).unwrap()
}

/// Bars from closes: open = previous close; a down bar has high = open + 1,
/// low = close − 2; an up bar high = close + 1, low = open; the first bar is
/// `[c − 1, c + 1]`.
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

/// 68 bars (index 0..=67). True ranges are 13 (down) / 11 (up), so
/// `2·ATR/close < 4%` everywhere and the reversal threshold is the 4% floor.
///
/// | bars | closes | zigzag (pivot @ bar, confirmed @ bar) |
/// |---|---|---|
/// | 0..=10 | 1000 → 900 | HIGH 1001 @1 (equal high replaces bar 0), confirmed @4 (960 ≤ 960.96, 3 bars) |
/// | 11..=20 | → 1000 | LOW 898 @10, confirmed @14 (940 ≥ 933.92) |
/// | 21..=30 | → 900 | HIGH 1001 @21, confirmed @24 |
/// | 31..=36 | → 960 | LOW 898 @30, confirmed @34 |
/// | 37..=45 | → 870 | HIGH 961 @37, confirmed @40 (920 ≤ 922.56) |
/// | 46..=48 | 880, 890, 897 | retest: bar 48 high 898 touches the broken 898 zone, closes 897 |
/// | 49..=52 | 880 → 850 | |
/// | 53..=67 | → 1000 | LOW 848 @52, confirmed @56 (890 ≥ 881.92) |
fn fixture() -> Vec<Bar> {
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
    bars_from(&c)
}

fn zones(bars: &[Bar]) -> ZoneSet {
    build_zones(bars, None, None).unwrap()
}

/// `ceil(0.25 ATR)` clamped by `floor(0.5 ATR)` — the box width rule at a
/// confirming bar.
fn width_at(bars: &[Bar], confirm: usize, wick: i64) -> i64 {
    let atr = wilder_atr(&bars[..=confirm], 14).unwrap().unwrap().stat();
    let min = (atr * 0.25).ceil() as i64;
    let max = ((atr * 0.5).floor() as i64).max(min);
    wick.clamp(min, max)
}

#[test]
fn hand_fixture_zones_merges_and_states() {
    let bars = fixture();
    let set = zones(&bars);
    assert_eq!(set.zones.len(), 4, "{:#?}", set.zones);
    let z = &set.zones;

    // Zone 0: HIGH 1001 @1, no ATR at bar 4 → wick 1 → [1000, 1001]; HIGH @21 joins it.
    assert_eq!(z[0].origin, SwingKind::High);
    assert_eq!((z[0].lo, z[0].hi), (px(1000), px(1001)));
    assert_eq!((z[0].created_idx, z[0].confirmed_idx), (1, 4));
    assert_eq!(
        z[0].pivots
            .iter()
            .map(|p| (p.idx, p.confirmed_idx))
            .collect::<Vec<_>>(),
        vec![(1, 4), (21, 24)]
    );
    assert_eq!(z[0].state, ZoneState::Active);
    assert_eq!(z[0].role(), Some(ZoneRole::Resistance));

    // Zone 1: LOW 898 @10 (wick 900 − 898 = 2 → widened to the ATR minimum);
    // LOW 898 @30 joins it.
    let w = width_at(&bars, 14, 2);
    assert_eq!((z[1].lo, z[1].hi), (px(898), px(898 + w)));
    assert_eq!((z[1].created_idx, z[1].confirmed_idx), (10, 14));
    assert_eq!(z[1].pivots.len(), 2);
    assert_eq!(z[1].pivots[1].idx, 30);
    // Broken by the close 890 @43, retested @48 (high 898, close 897) → FLIPPED,
    // reclaimed by the close 910 @58 → ACTIVE.
    assert_eq!(z[1].broken_idx, Some(43));
    assert_eq!(z[1].flips, 1);
    assert_eq!(z[1].state, ZoneState::Active);
    assert_eq!(z[1].state_since_idx, 58);
    // Touch runs: 10–11, 30–31, 42–43, 48–49, 57–58; the last ended @59 upward.
    assert_eq!(z[1].touches, 5);
    let r = z[1].last_reaction.unwrap();
    assert_eq!((r.idx, r.direction), (59, ReactionDirection::Up));
    assert_eq!(z[1].sources, vec![ZoneSource::SwingLow]);
    assert_eq!(z[1].families, 1);
    assert_eq!(z[1].strength, 1 + 5);

    // Zone 2: HIGH 961 @37 → resistance [961 − w, 961], broken by the close 970 @64.
    let w2 = width_at(&bars, 40, 1);
    assert_eq!((z[2].lo, z[2].hi), (px(961 - w2), px(961)));
    assert_eq!((z[2].created_idx, z[2].confirmed_idx), (37, 40));
    assert_eq!(z[2].state, ZoneState::Broken);
    assert_eq!(z[2].broken_idx, Some(64));
    assert_eq!(z[2].role(), None);

    // Zone 3: LOW 848 @52, confirmed @56.
    assert_eq!(
        (z[3].lo, z[3].created_idx, z[3].confirmed_idx),
        (px(848), 52, 56)
    );
    assert_eq!(z[3].state, ZoneState::Active);

    // Rankings as of bar 67 (close 1000).
    let ord = |v: Vec<&stock_data::structure::zones::Zone>| {
        v.iter().map(|z| z.ordinal).collect::<Vec<_>>()
    };
    assert_eq!(ord(set.supports()), vec![1, 3]);
    assert_eq!(ord(set.resistances()), vec![0]);
    assert_eq!(ord(set.broken()), vec![2]);
    // "The next valid support below the entry zone": below zone 1 is zone 3.
    assert_eq!(ord(set.supports_below(z[1].lo)), vec![3]);
}

#[test]
fn a_zone_does_not_exist_before_its_confirming_bar() {
    let bars = fixture();
    // LOW 898 printed @10 but confirmed @14.
    assert!(
        zones(&bars[..=13])
            .zones
            .iter()
            .all(|z| z.created_idx != 10)
    );
    let at14 = zones(&bars[..=14]);
    let z = at14.zones.iter().find(|z| z.created_idx == 10).unwrap();
    assert_eq!(z.confirmed_idx, 14);
    // LOW 848 printed @52, confirmed @56.
    assert!(
        zones(&bars[..=55])
            .zones
            .iter()
            .all(|z| z.created_idx != 52)
    );
    assert!(
        zones(&bars[..=56])
            .zones
            .iter()
            .any(|z| z.created_idx == 52)
    );
}

#[test]
fn break_retest_flip_and_reclaim_as_of_each_bar() {
    let bars = fixture();
    let state = |k: usize| {
        let set = zones(&bars[..=k]);
        let z = set
            .zones
            .iter()
            .find(|z| z.created_idx == 10)
            .unwrap()
            .clone();
        (z.state, z.role())
    };
    assert_eq!(state(42), (ZoneState::Active, Some(ZoneRole::Support)));
    assert_eq!(state(43), (ZoneState::Broken, None));
    // Bars 44–47 never reach the box: no retest yet.
    assert_eq!(state(47), (ZoneState::Broken, None));
    assert_eq!(state(48), (ZoneState::Flipped, Some(ZoneRole::Resistance)));
    assert_eq!(state(57), (ZoneState::Flipped, Some(ZoneRole::Resistance)));
    assert_eq!(state(58), (ZoneState::Active, Some(ZoneRole::Support)));

    // As of bar 50 (close 870) the flipped zone is the nearest resistance —
    // nearer than the swing high the old single line would show (961).
    let set = zones(&bars[..=50]);
    let first = set.resistances()[0];
    assert_eq!(first.created_idx, 10);
    assert_eq!(first.state, ZoneState::Flipped);
    assert!(set.supports().is_empty());
    let (support, resistance) = nearest_swing_levels(&bars[..=50], px(870)).unwrap();
    assert_eq!((support, resistance), (None, Some(px(961))));
}

#[test]
fn the_old_single_lines_are_the_first_zones_edges() {
    let bars = fixture();
    let set = zones(&bars);
    let close = bars.last().unwrap().close();
    let (support, resistance) = nearest_swing_levels(&bars, close).unwrap();
    let s = set.supports()[0];
    let r = set.resistances()[0];
    assert_eq!(
        support,
        Some(s.lo),
        "swing support is the first support zone's floor"
    );
    assert!(s.pivots.iter().any(|p| Some(p.price) == support));
    assert_eq!(
        resistance,
        Some(r.hi),
        "swing resistance is the first resistance zone's ceiling"
    );
    assert!(r.pivots.iter().any(|p| Some(p.price) == resistance));
}

#[test]
fn key_levels_attach_as_sources_without_moving_a_box() {
    let bars = fixture();
    let plain = zones(&bars);
    let mut kl = KeyLevels::new(0).unwrap();
    kl.ma_support = Some(px(899));
    kl.prior_low = Some(px(5_000));
    let with = build_zones(&bars, Some(&kl), None).unwrap();
    for (a, b) in plain.zones.iter().zip(&with.zones) {
        assert_eq!(
            (a.lo, a.hi, a.created_idx, a.state),
            (b.lo, b.hi, b.created_idx, b.state)
        );
    }
    let z = &with.zones[1];
    assert_eq!(
        z.sources.iter().map(|s| s.name()).collect::<Vec<_>>(),
        vec!["ma_support", "swing_low"]
    );
    assert_eq!(z.families, 2);
    assert_eq!(z.strength, 2 + 5);
    // A level far from every box attaches nowhere.
    assert!(
        with.zones
            .iter()
            .all(|z| z.sources.iter().all(|s| s.name() != "prior_low"))
    );

    // The production key levels (prior bar, moving averages, trendlines) of the
    // same bars only add sources.
    let atr = wilder_atr(&bars, 14).unwrap();
    let kl = build_key_levels(
        &KeyLevelInputs {
            d1: &bars,
            w1: &[],
            price: bars.last().unwrap().close(),
            atr,
            detections: &[],
        },
        None,
    )
    .unwrap();
    let real = build_zones(&bars, Some(&kl), None).unwrap();
    for (a, b) in plain.zones.iter().zip(&real.zones) {
        assert_eq!((a.lo, a.hi, a.touches), (b.lo, b.hi, b.touches));
        assert!(b.families >= a.families);
    }
}

#[test]
fn a_later_future_never_changes_an_earlier_zone() {
    let bars = fixture();
    let full = zones(&bars);
    for k in 0..bars.len() {
        let prefix = zones(&bars[..=k]);
        let born: Vec<_> = full.zones.iter().filter(|z| z.confirmed_idx <= k).collect();
        assert_eq!(prefix.zones.len(), born.len(), "prefix {k}");
        for (p, f) in prefix.zones.iter().zip(born) {
            assert_eq!(
                (
                    p.ordinal,
                    p.origin,
                    p.lo,
                    p.hi,
                    p.created_idx,
                    p.confirmed_idx
                ),
                (
                    f.ordinal,
                    f.origin,
                    f.lo,
                    f.hi,
                    f.created_idx,
                    f.confirmed_idx
                ),
                "prefix {k}"
            );
            assert_eq!(p.pivots[..], f.pivots[..p.pivots.len()], "prefix {k}");
            assert!(
                f.pivots[p.pivots.len()..]
                    .iter()
                    .all(|m| m.confirmed_idx > k)
            );
        }
    }
    // A crash instead of the rally after bar 52: everything confirmed by 52 is
    // the same zone with the same box.
    let mut other: Vec<i64> = bars[..=52].iter().map(|b| b.close().raw()).collect();
    ramp(&mut other, 600, -10);
    let crash = zones(&bars_from(&other));
    for z in full.zones.iter().filter(|z| z.confirmed_idx <= 52) {
        let c = &crash.zones[z.ordinal];
        assert_eq!(
            (c.lo, c.hi, c.created_idx, c.confirmed_idx),
            (z.lo, z.hi, z.created_idx, z.confirmed_idx)
        );
    }
}

/// A deterministic pseudo-random walk (LCG), scale 2.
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
fn invariants_over_random_walks() {
    for seed in [1_u64, 7, 42, 2026, 31_337] {
        let bars = walk(seed, 400);
        let set = zones(&bars);
        assert!(!set.zones.is_empty(), "seed {seed}");
        for (i, a) in set.zones.iter().enumerate() {
            assert!(a.lo.raw() <= a.hi.raw());
            assert!(a.confirmed_idx > a.created_idx);
            assert!(a.touches >= 1, "the pivot bar touches its own zone");
            assert_eq!(a.strength, a.families + a.touches.min(set.params.touch_cap));
            for b in &set.zones[i + 1..] {
                assert!(
                    a.hi.raw() < b.lo.raw() || b.hi.raw() < a.lo.raw(),
                    "seed {seed}: overlap {a:?} {b:?}"
                );
            }
        }
        let close = set.as_of_close.unwrap().raw();
        let supports = set.supports();
        for pair in supports.windows(2) {
            assert!(pair[0].hi.raw() > pair[1].hi.raw());
        }
        for z in &supports {
            assert_eq!(z.role(), Some(ZoneRole::Support));
            assert!(
                z.lo.raw() <= close,
                "a valid support is never wholly above the close"
            );
        }
        let resistances = set.resistances();
        for pair in resistances.windows(2) {
            assert!(pair[0].lo.raw() < pair[1].lo.raw());
        }
        for z in &resistances {
            assert!(
                z.hi.raw() >= close,
                "a valid resistance is never wholly below the close"
            );
        }
        // Prefix causality on a few cut points.
        for k in [50, 150, 299] {
            let prefix = zones(&bars[..=k]);
            let born: Vec<_> = set.zones.iter().filter(|z| z.confirmed_idx <= k).collect();
            assert_eq!(prefix.zones.len(), born.len());
            for (p, f) in prefix.zones.iter().zip(born) {
                assert_eq!((p.lo, p.hi, p.created_idx), (f.lo, f.hi, f.created_idx));
            }
        }
    }
}

#[test]
fn refusals_and_empty_input() {
    let empty = build_zones(&[], None, None).unwrap();
    assert!(empty.zones.is_empty() && empty.as_of_idx.is_none());
    let bars = fixture();
    let bad = ZoneParams {
        min_width_atr: 1.0,
        max_width_atr: 0.5,
        ..ZoneParams::default()
    };
    assert!(matches!(
        build_zones(&bars, None, Some(&bad)),
        Err(KernelError::InvalidParameter { .. })
    ));
    let nan = ZoneParams {
        merge_atr: f64::NAN,
        ..ZoneParams::default()
    };
    assert!(build_zones(&bars, None, Some(&nan)).is_err());
    let other_scale = KeyLevels::new(2).unwrap();
    assert!(matches!(
        build_zones(&bars, Some(&other_scale), None),
        Err(KernelError::MixedScale { .. })
    ));
}
