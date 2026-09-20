//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): level-map parity with
//! `stockbot/structure/level_map.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **Hand calculation** — the five-level fixture below is traced in the doc
//!    comment on [`fixture_a`]: which levels cluster, the weight sum, the
//!    diversity bonus, the weighted centre and the min-width padding.
//! 2. **Python parity** — the same fixture was run through the original with
//!    `.venv/Scripts/python.exe` on 2026-09-20 and produced exactly these zones,
//!    centres, strengths, sides and touch counts. Each expectation below is the
//!    `repr()` that run printed.
//! 3. **Adversarial** — the merge tolerance boundary, an absent ATR, a
//!    resistance-only straddling zone, mixed scales, non-positive levels, NaN
//!    parameters and rebuild determinism.
//!
//! Prices are scale 2 (cents) so that the half-ATR padding (`±0.50`) lands
//! exactly on the tick grid and the comparison against Python's floats is not
//! blurred by rounding.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::structure::level_map::{
    AuthoritySource, KeyLevels, LevelMapParams, LevelSource, Timeframe, ZoneRole, ZoneSide,
    build_level_map, build_structures_below, nearest_support_zone, nearest_support_zone_below,
    select_pullback_support_zone, zone_entry_price,
};
use stock_domain::numeric::{Fixed, Price, RoundMode};

/// Tolerance for a statistic whose exact value is a repeating fraction.
const EPS: f64 = 1e-12;
/// One day in nanoseconds, so fixtures get strictly ascending timestamps.
const DAY_NS: i64 = 86_400_000_000_000;

/// A price in cents (scale 2).
fn c(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

/// A daily ATR statistic on the scale-2 grid.
fn atr(stat: f64) -> AtrValue {
    AtrValue::new(stat, 2).expect("positive finite atr")
}

/// A scale-2 bar from whole-cent OHLC.
fn bar(i: i64, open: i64, high: i64, low: i64, close: i64) -> Bar {
    Bar::new(i * DAY_NS, c(open), c(high), c(low), c(close), 1_000).expect("valid fixture bar")
}

/// Five confirmed levels across four source families.
///
/// With `price = 100.00` and `daily_atr = 4.00` the parameters resolve to
/// `tol = 0.5 × 4 = 2.00` and `min_width = 0.25 × 4 = 1.00`. Sorted by
/// `(price, source name)` the levels are
/// `support@90, weekly_support@90, vp_val@91, ma_support@95, resistance@110`,
/// and first-value greedy clustering gives:
///
/// | cluster | members | Σ weight | families | diversity | strength |
/// |---|---|---|---|---|---|
/// | 90.00–91.00 | support (2.0), weekly_support (3.0), vp_val (2.0) | 7.0 | daily_struct, weekly, volume = 3 | 0.5 × 2 = 1.0 | **8.0** |
/// | 95.00 | ma_support (1.5) | 1.5 | ma = 1 | 0.0 | **1.5** |
/// | 110.00 | resistance (2.0) | 2.0 | daily_struct = 1 | 0.0 | **2.0** |
///
/// `95.00 - 90.00 = 5.00 > tol`, so the first cluster stops at `vp_val`.
///
/// Centre of the first zone is `(90×2 + 90×3 + 91×2) / 7 = 632/7 =
/// 90.285714285714…`. Its width is `91 - 90 = 1.00`, which is *not* less than
/// `min_width = 1.00`, so it is the boundary case and stays unpadded. The two
/// single-source zones are points and are padded symmetrically outward by
/// `±0.50`: `94.50–95.50` and `109.50–110.50`.
///
/// Sides against `price = 100.00`: the first two zones sit below, the padded
/// resistance zone has `lo = 109.50 > price`, so it is above.
///
/// `limit_up_price` and `prior_close` never enter the merge: they come back as
/// `hard_ceiling = 130.00` and `vi_static_up = 100.00 × 1.10`.
fn fixture_a() -> KeyLevels {
    let mut kl = KeyLevels::new(2).expect("scale 2 is in contract");
    kl.weekly_support = Some(c(9_000));
    kl.support = Some(c(9_000));
    kl.vp_val = Some(c(9_100));
    kl.ma_support = Some(c(9_500));
    kl.resistance = Some(c(11_000));
    kl.limit_up_price = Some(c(13_000));
    kl.prior_close = Some(c(10_000));
    kl
}

#[test]
fn fixture_a_matches_python_zones() {
    let kl = fixture_a();
    let map =
        build_level_map(&kl, c(10_000), Some(atr(4.0)), None, None).expect("valid fixture builds");

    assert_eq!(map.zones.len(), 3, "three clusters");
    assert_eq!(map.hard_ceiling, Some(c(13_000)), "limit-up is not a zone");
    // Python `repr`: 110.00000000000001 — the float product is kept verbatim as
    // the statistic and only the tick coordinate is rounded.
    assert_eq!(map.vi_static_up_stat, Some(100.0 * 1.10));
    assert!((map.vi_static_up_stat.expect("present") - 110.000_000_000_000_01).abs() < EPS);
    assert_eq!(map.vi_static_up, Some(c(11_000)));

    // Ordering is descending strength, ties by ascending centre: 8.0, 2.0, 1.5.
    let z0 = &map.zones[0];
    assert_eq!((z0.lo, z0.hi), (c(9_000), c(9_100)));
    assert_eq!(
        (z0.raw_lo, z0.raw_hi),
        (c(9_000), c(9_100)),
        "unpadded at the boundary"
    );
    assert_eq!((z0.lo_stat, z0.hi_stat), (90.0, 91.0));
    assert!(
        (z0.center_stat - 632.0 / 7.0).abs() < EPS,
        "weighted centre"
    );
    assert!(
        (z0.center_stat - 90.285_714_285_714_29).abs() < EPS,
        "python repr"
    );
    assert_eq!(z0.center, c(9_029), "90.2857… rounds to 90.29");
    assert_eq!(z0.strength, 8.0);
    assert_eq!(
        z0.sources,
        vec![
            LevelSource::Support,
            LevelSource::WeeklySupport,
            LevelSource::VpVal
        ],
        "(price, source name) order"
    );
    assert_eq!(z0.side, ZoneSide::Below);
    assert_eq!(z0.tf, Timeframe::Weekly, "longest member timeframe wins");
    assert_eq!(z0.role, ZoneRole::Auto);
    assert_eq!(z0.zone_id, None);
    assert_eq!(
        (z0.touch_count, z0.age_bars, z0.is_first_touch),
        (None, None, None),
        "no bars supplied = not measured, never zero"
    );

    let z1 = &map.zones[1];
    assert_eq!(
        (z1.lo, z1.hi),
        (c(10_950), c(11_050)),
        "padded outward by half the min width"
    );
    assert_eq!((z1.raw_lo, z1.raw_hi), (c(11_000), c(11_000)));
    assert_eq!((z1.lo_stat, z1.hi_stat), (109.5, 110.5));
    assert_eq!(z1.center, c(11_000));
    assert_eq!(z1.center_stat, 110.0);
    assert_eq!(z1.strength, 2.0);
    assert_eq!(z1.sources, vec![LevelSource::Resistance]);
    assert_eq!(z1.side, ZoneSide::Above);
    assert_eq!(z1.tf, Timeframe::Daily);

    let z2 = &map.zones[2];
    assert_eq!((z2.lo, z2.hi), (c(9_450), c(9_550)));
    assert_eq!((z2.raw_lo, z2.raw_hi), (c(9_500), c(9_500)));
    assert_eq!((z2.lo_stat, z2.hi_stat), (94.5, 95.5));
    assert_eq!(z2.center, c(9_500));
    assert_eq!(z2.strength, 1.5);
    assert_eq!(z2.sources, vec![LevelSource::MaSupport]);
    assert_eq!(z2.side, ZoneSide::Below);
}

#[test]
fn fixture_a_selection_helpers_match_python() {
    let kl = fixture_a();
    let price = c(10_000);
    let a = Some(atr(4.0));

    // Python: (94.5, 95.5) with and without include_at.
    assert_eq!(
        nearest_support_zone_below(&kl, price, a, None, false).expect("builds"),
        Some((c(9_450), c(9_550)))
    );
    assert_eq!(
        nearest_support_zone_below(&kl, price, a, None, true).expect("builds"),
        Some((c(9_450), c(9_550)))
    );

    // Python: [95.0, 91.0, 90.0] — de-duplicated, nearest first.
    assert_eq!(
        build_structures_below(&kl, Some(price), None).expect("builds"),
        vec![c(9_500), c(9_100), c(9_000)]
    );
    assert_eq!(
        build_structures_below(&kl, None, None).expect("builds"),
        Vec::<Price>::new(),
        "absent anchor is an empty list, not a guess"
    );
    assert_eq!(
        build_structures_below(&kl, Some(c(0)), None).expect("builds"),
        Vec::<Price>::new()
    );

    // Python: 95.5 (wait for the retest) and 100.0 (already on the level).
    assert_eq!(
        zone_entry_price(c(9_550), price).expect("same scale"),
        c(9_550)
    );
    assert_eq!(
        zone_entry_price(c(10_100), price).expect("same scale"),
        price
    );
    assert_eq!(
        zone_entry_price(price, price).expect("same scale"),
        price,
        "hi == price"
    );

    // Python: SupportZoneSelection(lo=94.5, hi=95.5, authority='flat')
    let pick = select_pullback_support_zone(&kl, None, price, a)
        .expect("builds")
        .expect("a zone exists");
    assert_eq!((pick.lo, pick.hi), (c(9_450), c(9_550)));
    assert_eq!(pick.authority.source, AuthoritySource::Flat);
    assert!(!pick.authority.explicit);
    assert_eq!(pick.authority.label(), "flat");
}

#[test]
fn empty_levels_give_an_empty_map_and_the_ceiling_still_reports() {
    let empty = KeyLevels::new(2).expect("scale 2 is in contract");
    // Python: LevelMap(zones=(), hard_ceiling=None, vi_static_up=None)
    let map = build_level_map(&empty, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert!(map.zones.is_empty());
    assert_eq!(map.hard_ceiling, None);
    assert_eq!(map.vi_static_up, None);
    assert_eq!(map.vi_static_up_stat, None);
    assert_eq!(
        nearest_support_zone_below(&empty, c(10_000), Some(atr(4.0)), None, true).expect("builds"),
        None,
        "no zone is an honest None"
    );

    // Python: LevelMap(zones=(), hard_ceiling=130.0, vi_static_up=110.00000000000001)
    let mut ceiling_only = KeyLevels::new(2).expect("scale 2 is in contract");
    ceiling_only.limit_up_price = Some(c(13_000));
    ceiling_only.prior_close = Some(c(10_000));
    let map =
        build_level_map(&ceiling_only, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert!(map.zones.is_empty(), "advisory levels are not zones");
    assert_eq!(map.hard_ceiling, Some(c(13_000)));
    assert_eq!(map.vi_static_up, Some(c(11_000)));
}

#[test]
fn absent_atr_collapses_the_tolerance_to_exact_matches() {
    let mut kl = KeyLevels::new(2).expect("scale 2 is in contract");
    kl.weekly_support = Some(c(9_000));
    kl.support = Some(c(9_000));
    kl.vp_val = Some(c(9_100));

    // Python (daily_atr = 0.0): two zones, 5.5 @ 90.0 and 2.0 @ 91.0, unpadded.
    let map = build_level_map(&kl, c(10_000), None, None, None).expect("builds");
    assert_eq!(map.zones.len(), 2, "1.00 apart no longer merges");

    let z0 = &map.zones[0];
    assert_eq!(
        (z0.lo, z0.hi),
        (c(9_000), c(9_000)),
        "no min width without an ATR"
    );
    assert_eq!(z0.strength, 5.5, "2.0 + 3.0 + 0.5 diversity");
    assert_eq!(z0.center_stat, 90.0);
    assert_eq!(z0.tf, Timeframe::Weekly);
    assert_eq!(
        z0.sources,
        vec![LevelSource::Support, LevelSource::WeeklySupport]
    );

    let z1 = &map.zones[1];
    assert_eq!((z1.lo, z1.hi), (c(9_100), c(9_100)));
    assert_eq!(z1.strength, 2.0);
    assert_eq!(z1.tf, Timeframe::Daily);
}

#[test]
fn merge_tolerance_is_inclusive_at_the_boundary() {
    // tol = 0.5 × 4.00 = 2.00. Python: gap 2.00 merges into one zone of
    // strength 4.0 spanning 90.00–92.00; gap 2.01 splits into two padded zones.
    let mut merged = KeyLevels::new(2).expect("scale 2 is in contract");
    merged.support = Some(c(9_000));
    merged.resistance = Some(c(9_200));
    let map = build_level_map(&merged, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert_eq!(map.zones.len(), 1, "a gap of exactly tol merges");
    assert_eq!((map.zones[0].lo, map.zones[0].hi), (c(9_000), c(9_200)));
    assert_eq!(
        map.zones[0].strength, 4.0,
        "one family, so no diversity bonus"
    );
    assert_eq!(
        map.zones[0].sources,
        vec![LevelSource::Support, LevelSource::Resistance],
        "sorted by price, not by name"
    );

    let mut split = KeyLevels::new(2).expect("scale 2 is in contract");
    split.support = Some(c(9_000));
    split.resistance = Some(c(9_201));
    let map = build_level_map(&split, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert_eq!(map.zones.len(), 2, "one cent over tol splits");
    // Python: (89.5, 90.5) and (91.51, 92.51).
    let bounds: Vec<(Price, Price)> = map.zones.iter().map(|z| (z.lo, z.hi)).collect();
    assert!(bounds.contains(&(c(8_950), c(9_050))));
    assert!(bounds.contains(&(c(9_151), c(9_251))));
}

#[test]
fn a_straddling_zone_needs_real_support_evidence() {
    // Python: resistance + prior_high at 100.00 build one "at" zone
    // (99.5–100.5, strength 3.5); include_at still yields None, because a
    // ceiling price has not broken is not support.
    let mut ceiling = KeyLevels::new(2).expect("scale 2 is in contract");
    ceiling.resistance = Some(c(10_000));
    ceiling.prior_high = Some(c(10_000));
    let map = build_level_map(&ceiling, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert_eq!(map.zones.len(), 1);
    assert_eq!(map.zones[0].side, ZoneSide::At);
    assert_eq!(map.zones[0].strength, 3.5, "1.0 + 2.0 + 0.5 diversity");
    assert_eq!(map.zones[0].tf, Timeframe::Daily, "D outranks 1m");
    assert_eq!(
        nearest_support_zone_below(&ceiling, c(10_000), Some(atr(4.0)), None, true)
            .expect("builds"),
        None
    );
    assert_eq!(
        select_pullback_support_zone(&ceiling, None, c(10_000), Some(atr(4.0))).expect("builds"),
        None
    );

    // Swap prior_high for prior_low — now the same geometry is support.
    let mut floor = KeyLevels::new(2).expect("scale 2 is in contract");
    floor.resistance = Some(c(10_000));
    floor.prior_low = Some(c(10_000));
    assert_eq!(
        nearest_support_zone_below(&floor, c(10_000), Some(atr(4.0)), None, true).expect("builds"),
        Some((c(9_950), c(10_050)))
    );
    assert_eq!(
        nearest_support_zone_below(&floor, c(10_000), Some(atr(4.0)), None, false).expect("builds"),
        None,
        "below-only still rejects a straddling zone"
    );
}

#[test]
fn explicit_and_paired_authorities_rank_on_the_unpadded_top() {
    let price = c(10_000);
    let a = Some(atr(4.0));

    // Python: SupportZoneSelection(lo=96.0, hi=98.0, authority='flat.explicit')
    let mut flat = KeyLevels::new(2).expect("scale 2 is in contract");
    flat.support_zone_lo = Some(c(9_600));
    flat.support_zone_hi = Some(c(9_800));
    flat.support = Some(c(9_000));
    let pick = select_pullback_support_zone(&flat, None, price, a)
        .expect("builds")
        .expect("a zone exists");
    assert_eq!((pick.lo, pick.hi), (c(9_600), c(9_800)));
    assert!(pick.authority.explicit, "a declared zone wins an exact tie");
    assert_eq!(pick.authority.label(), "flat.explicit");

    // Python: SupportZoneSelection(lo=98.5, hi=99.5, authority='paired')
    let mut paired = KeyLevels::new(2).expect("scale 2 is in contract");
    paired.ma_support = Some(c(9_900));
    let pick = select_pullback_support_zone(&flat, Some(&paired), price, a)
        .expect("builds")
        .expect("a zone exists");
    assert_eq!((pick.lo, pick.hi), (c(9_850), c(9_950)));
    assert_eq!(pick.authority.source, AuthoritySource::Paired);
    assert!(!pick.authority.explicit);
    assert_eq!(pick.authority.label(), "paired");
}

/// Seven completed bars against the padded `94.50–95.50` zone.
///
/// | i | low | high | in `[94.50, 95.50]`? |
/// |---|---|---|---|
/// | 0 | 99.00 | 102.00 | no — entirely above |
/// | 1 | 95.00 | 103.00 | **yes** — touch event 1 starts |
/// | 2 | 93.00 | 97.00 | yes — same run |
/// | 3 | 93.50 | 99.00 | yes — same run |
/// | 4 | 97.00 | 105.00 | no — the run ends |
/// | 5 | 95.20 | 106.00 | **yes** — touch event 2 |
/// | 6 | 104.00 | 108.00 | no |
///
/// Two events, first touch at index 1. No confirmed swing falls inside the zone
/// in seven bars, so the formation anchor falls back to that first touch and
/// `age_bars = (7 - 1) - 1 = 5`.
fn touch_bars() -> Vec<Bar> {
    vec![
        bar(0, 10_000, 10_200, 9_900, 10_100),
        bar(1, 10_100, 10_300, 9_500, 9_600),
        bar(2, 9_600, 9_700, 9_300, 9_400),
        bar(3, 9_400, 9_900, 9_350, 9_800),
        bar(4, 9_800, 10_500, 9_700, 10_400),
        bar(5, 10_400, 10_600, 9_520, 10_500),
        bar(6, 10_500, 10_800, 10_400, 10_700),
    ]
}

#[test]
fn touch_evidence_counts_events_not_bars() {
    let mut kl = KeyLevels::new(2).expect("scale 2 is in contract");
    kl.ma_support = Some(c(9_500));
    let bars = touch_bars();
    let map = build_level_map(&kl, c(10_000), Some(atr(4.0)), None, Some(&bars)).expect("builds");

    assert_eq!(map.zones.len(), 1);
    let zone = &map.zones[0];
    assert_eq!((zone.lo, zone.hi), (c(9_450), c(9_550)));
    // Python: touch_count=2, age_bars=5, is_first_touch=False
    assert_eq!(
        zone.touch_count,
        Some(2),
        "a run of touching bars is one event"
    );
    assert_eq!(zone.age_bars, Some(5));
    assert_eq!(zone.is_first_touch, Some(false));
    assert_eq!(zone.strength, 1.5, "evidence never moves base strength");

    // An untouched zone is honest about it rather than reporting nothing.
    let mut far = KeyLevels::new(2).expect("scale 2 is in contract");
    far.ma_support = Some(c(5_000));
    let map = build_level_map(&far, c(10_000), Some(atr(4.0)), None, Some(&bars)).expect("builds");
    let zone = &map.zones[0];
    assert_eq!(zone.touch_count, Some(0));
    assert_eq!(zone.is_first_touch, Some(true));
    assert_eq!(zone.age_bars, None, "no anchor at all is None, not 0");

    // An empty history is "not measured", which is a different answer from 0.
    let no_history: [Bar; 0] = [];
    let map =
        build_level_map(&kl, c(10_000), Some(atr(4.0)), None, Some(&no_history)).expect("builds");
    assert_eq!(map.zones[0].touch_count, None);
    assert_eq!(map.zones[0].is_first_touch, None);
}

#[test]
fn rebuilding_is_deterministic_and_ignores_non_level_fields() {
    let kl = fixture_a();
    let first = build_level_map(&kl, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    let second = build_level_map(&kl, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert_eq!(first, second, "a pure rebuild is byte-identical");

    // Counts, strengths and durations are carried, not collected: adding them
    // must not move a single zone.
    let mut noisy = fixture_a();
    noisy.support_zone_count = Some(3);
    noisy.resistance_zone_count = Some(2);
    noisy.supply_zone_strength = Some(0.42);
    noisy.catalyst_age_sec = Some(1_800.0);
    let third = build_level_map(&noisy, c(10_000), Some(atr(4.0)), None, None).expect("builds");
    assert_eq!(first.zones, third.zones);
}

#[test]
fn a_non_positive_price_is_judged_neutrally() {
    // The Python original returns side "at" when price is unusable so that a
    // consumer filtering on side keeps the zone instead of dropping it.
    let kl = fixture_a();
    let map = build_level_map(&kl, c(0), Some(atr(4.0)), None, None).expect("builds");
    assert!(map.zones.iter().all(|z| z.side == ZoneSide::At));
    assert_eq!(
        nearest_support_zone_below(&kl, c(0), Some(atr(4.0)), None, true).expect("builds"),
        None,
        "the caller-side gate refuses an unusable price"
    );
    assert_eq!(
        nearest_support_zone(&kl, c(0), Some(atr(4.0)), None, false).expect("builds"),
        None,
        "with every zone neutral there is no below-price candidate"
    );
}

#[test]
fn malformed_inputs_are_refused_rather_than_skipped() {
    // A present but non-positive level: Option already carries absence, so this
    // is malformed input (the Python original silently skips it).
    let mut zero = KeyLevels::new(2).expect("scale 2 is in contract");
    zero.support = Some(c(0));
    assert!(matches!(
        build_level_map(&zero, c(10_000), Some(atr(4.0)), None, None),
        Err(KernelError::InvalidParameter {
            name: "KeyLevels",
            ..
        })
    ));

    // A level on a different grid than the map.
    let mut mixed = KeyLevels::new(2).expect("scale 2 is in contract");
    mixed.support = Some(Fixed::new(90, 0).expect("scale 0 is in contract"));
    assert_eq!(
        build_level_map(&mixed, c(10_000), Some(atr(4.0)), None, None),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    );

    // A price on a different grid than the levels.
    let kl = fixture_a();
    assert_eq!(
        build_level_map(
            &kl,
            Fixed::new(100, 0).expect("scale 0 is in contract"),
            Some(atr(4.0)),
            None,
            None
        ),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    );

    // An ATR measured on a different grid.
    assert_eq!(
        build_level_map(
            &kl,
            c(10_000),
            Some(AtrValue::new(4.0, 0).expect("positive finite atr")),
            None,
            None
        ),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    );

    // Bars on a different grid, and bars out of order.
    let wrong_scale = vec![
        Bar::new(
            0,
            Fixed::new(100, 0).expect("s0"),
            Fixed::new(102, 0).expect("s0"),
            Fixed::new(99, 0).expect("s0"),
            Fixed::new(101, 0).expect("s0"),
            1,
        )
        .expect("valid bar"),
    ];
    assert_eq!(
        build_level_map(&kl, c(10_000), Some(atr(4.0)), None, Some(&wrong_scale)),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    );
    let unordered = vec![
        bar(5, 10_000, 10_100, 9_900, 10_000),
        bar(1, 10_000, 10_100, 9_900, 10_000),
    ];
    assert_eq!(
        build_level_map(&kl, c(10_000), Some(atr(4.0)), None, Some(&unordered)),
        Err(KernelError::UnorderedBars(1))
    );

    // A NaN weight would poison both strength and the ordering.
    let params = LevelMapParams {
        weight_weekly: f64::NAN,
        ..LevelMapParams::default()
    };
    assert!(matches!(
        build_level_map(&kl, c(10_000), Some(atr(4.0)), Some(&params), None),
        Err(KernelError::InvalidParameter {
            name: "LevelMapParams",
            ..
        })
    ));

    // A scale outside the numeric contract.
    assert!(matches!(
        KeyLevels::new(19),
        Err(KernelError::InvalidParameter { name: "scale", .. })
    ));

    // Entry anchor across two grids.
    assert_eq!(
        zone_entry_price(
            c(9_550),
            Fixed::new(100, 0).expect("scale 0 is in contract")
        ),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
}

#[test]
fn padding_rounds_outward_regardless_of_the_configured_mode() {
    // On a scale-0 grid the half-ATR padding falls between ticks, so the
    // invariant "never raise a stop floor, never lower a resistance ceiling" is
    // what decides the direction — not `price_round`.
    let mut kl = KeyLevels::new(0).expect("scale 0 is in contract");
    kl.ma_support = Some(Fixed::new(100, 0).expect("scale 0 is in contract"));
    let a = AtrValue::new(3.0, 0).expect("positive finite atr"); // min width 0.75
    let params = LevelMapParams {
        price_round: RoundMode::Nearest,
        ..LevelMapParams::default()
    };
    let map = build_level_map(
        &kl,
        Fixed::new(200, 0).expect("scale 0 is in contract"),
        Some(a),
        Some(&params),
        None,
    )
    .expect("builds");

    let zone = &map.zones[0];
    assert_eq!(zone.lo_stat, 99.625, "100 - 0.375");
    assert_eq!(zone.hi_stat, 100.375, "100 + 0.375");
    assert_eq!(
        zone.lo,
        Fixed::new(99, 0).expect("scale 0"),
        "floor, never up"
    );
    assert_eq!(
        zone.hi,
        Fixed::new(101, 0).expect("scale 0"),
        "ceil, never down"
    );
    assert!(zone.lo.raw() <= zone.raw_lo.raw() && zone.hi.raw() >= zone.raw_hi.raw());
}
