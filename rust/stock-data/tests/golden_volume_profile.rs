//! Goldens for `structure::volume_profile` (STR-32 §1-1 E2): the integer
//! distribution, merge/rebin/rescale and the levels, every expected value
//! worked by hand in the comment beside it.

use stock_data::adjust::Ratio;
use stock_data::bar::Bar;
use stock_data::indicators::AtrValue;
use stock_data::structure::volume_profile::{
    MAX_BINS, Profile, ProfileGrid, VP_FROM_D1, VpParams, VpSource, profile_levels, session_profile,
};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("price")
}

fn bar(ts: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    Bar::new(ts, px(close), px(high), px(low), px(close), volume).expect("bar")
}

/// A one-price bar: all of its volume in one bin.
fn dot(ts: i64, price: i64, volume: i64) -> Bar {
    bar(ts, price, price, price, volume)
}

fn grid(bin: i64) -> ProfileGrid {
    ProfileGrid::new(px(bin)).expect("grid")
}

fn raw_nodes() -> VpParams {
    VpParams {
        smooth_bins: 0,
        ..VpParams::default()
    }
}

#[test]
fn a_bar_spreads_evenly_and_its_remainder_goes_nearest_the_close() {
    // [100, 139] on bin 10 touches bins 10..=13 (n = 4): 10 / 4 = 2 each,
    // remainder 2 → the close's bin 12, then distance 1 lower first: 11.
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&bar(1, 139, 100, 125, 10)).expect("add");
    assert_eq!(p.first_bin(), Some(10));
    assert_eq!(p.volumes(), &[2, 3, 3, 2]);
    assert_eq!(p.total_volume(), 10);
}

#[test]
fn a_volume_smaller_than_the_bins_touched_lands_nearest_the_close() {
    // [100, 149] → bins 10..=14 (n = 5), volume 3: 0 each, 3 left over → 10
    // (the close), 11 (distance 1; 9 is outside), 12 (distance 2).
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&bar(1, 149, 100, 100, 3)).expect("add");
    assert_eq!(p.first_bin(), Some(10));
    assert_eq!(p.volumes(), &[1, 1, 1, 0, 0]);
}

#[test]
fn a_bar_with_high_equal_low_lands_entirely_in_one_bin() {
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&dot(1, 105, 7)).expect("add");
    assert_eq!(p.first_bin(), Some(10));
    assert_eq!(p.volumes(), &[7]);
}

#[test]
fn a_zero_volume_bar_moves_the_clock_but_not_the_range() {
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&bar(5, 300, 200, 250, 0)).expect("add");
    assert_eq!(p.first_bin(), None);
    assert_eq!(p.bars(), 1);
    assert_eq!((p.first_ns(), p.last_ns()), (Some(5), Some(5)));
    assert_eq!(
        profile_levels(&p, &VpParams::default()).expect("levels"),
        None
    );
}

#[test]
fn bars_out_of_time_or_scale_are_refused_and_leave_the_profile_unchanged() {
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&dot(10, 105, 7)).expect("add");
    let before = p.clone();
    assert!(p.add_bar(&dot(10, 115, 1)).is_err(), "same timestamp");
    assert!(p.add_bar(&dot(9, 115, 1)).is_err(), "earlier timestamp");
    let other_scale = Bar::new(
        11,
        Fixed::new(1050, 1).expect("p"),
        Fixed::new(1050, 1).expect("p"),
        Fixed::new(1050, 1).expect("p"),
        Fixed::new(1050, 1).expect("p"),
        1,
    )
    .expect("bar");
    assert!(p.add_bar(&other_scale).is_err(), "other scale");
    assert_eq!(p, before);
    // accumulate is all or nothing: the unordered second batch changes nothing.
    assert!(p.accumulate(&[dot(20, 125, 1), dot(19, 135, 1)]).is_err());
    assert_eq!(p, before);
}

#[test]
fn a_bin_far_too_narrow_for_the_prices_is_refused() {
    let mut p = Profile::new(grid(1), VpSource::M1);
    assert!(p.add_bar(&bar(1, 1 + MAX_BINS, 1, 1, 5)).is_err());
    assert_eq!(p.first_bin(), None);
}

#[test]
fn merging_session_profiles_equals_accumulating_their_bars_at_once() {
    let day1 = [bar(1, 139, 100, 125, 10), dot(2, 105, 7)];
    let day2 = [bar(3, 149, 100, 100, 3), bar(4, 171, 152, 160, 11)];
    let mut once = Profile::new(grid(10), VpSource::M1);
    once.accumulate(&day1).expect("day1");
    once.accumulate(&day2).expect("day2");
    let mut a = Profile::new(grid(10), VpSource::M1);
    a.accumulate(&day1).expect("a");
    let mut b = Profile::new(grid(10), VpSource::M1);
    b.accumulate(&day2).expect("b");
    a.merge(&b).expect("merge");
    assert_eq!(a, once);
    assert_eq!(a.total_volume(), 31);
    assert_eq!(a.bars(), 4);
}

#[test]
fn a_merge_refuses_another_grid_and_an_overlapping_clock() {
    let mut a = Profile::new(grid(10), VpSource::M1);
    a.add_bar(&dot(5, 105, 1)).expect("a");
    let mut other_grid = Profile::new(grid(20), VpSource::M1);
    other_grid.add_bar(&dot(6, 105, 1)).expect("b");
    assert!(a.merge(&other_grid).is_err());
    let mut overlapping = Profile::new(grid(10), VpSource::M1);
    overlapping.add_bar(&dot(5, 115, 1)).expect("c");
    assert!(a.merge(&overlapping).is_err());
    assert_eq!(a.total_volume(), 1);
}

#[test]
fn a_merge_keeps_the_coarsest_source_and_its_levels_carry_vp_from_d1() {
    let mut minutes = Profile::new(grid(10), VpSource::M1);
    minutes.add_bar(&dot(1, 105, 4)).expect("m1");
    assert!(
        profile_levels(&minutes, &VpParams::default())
            .expect("levels")
            .expect("some")
            .flags()
            .is_empty()
    );
    let mut daily = Profile::new(grid(10), VpSource::D1Proxy);
    daily.add_bar(&bar(2, 139, 100, 120, 8)).expect("d1");
    minutes.merge(&daily).expect("merge");
    assert_eq!(minutes.source(), VpSource::D1Proxy);
    let levels = profile_levels(&minutes, &VpParams::default())
        .expect("levels")
        .expect("some");
    assert_eq!(levels.flags(), &[VP_FROM_D1]);
}

#[test]
fn rebin_sums_whole_bins_and_refuses_a_width_that_would_split_them() {
    // bins 10..=13 = [2, 3, 3, 2] on 10 → on 20: bin 5 = 2 + 3, bin 6 = 3 + 2.
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&bar(1, 139, 100, 125, 10)).expect("add");
    let wide = p.rebin(px(20)).expect("rebin");
    assert_eq!(wide.first_bin(), Some(5));
    assert_eq!(wide.volumes(), &[5, 5]);
    assert_eq!(wide.total_volume(), 10);
    assert!(p.rebin(px(15)).is_err());
}

#[test]
fn rescale_carries_prices_and_volume_across_a_split() {
    // 2:1 split, prices × 1/2, volume × 2. Bin 10 = [100, 109] carries to
    // [50, 54.5 → 54 half-even]; on bin 5 that is bin 10 alone, volume 14.
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.add_bar(&dot(1, 105, 7)).expect("add");
    let half = Ratio::new(1, 2).expect("ratio");
    let carried = p.rescale(half, grid(5)).expect("rescale");
    assert_eq!(carried.first_bin(), Some(10));
    assert_eq!(carried.volumes(), &[14]);
    assert_eq!((carried.first_ns(), carried.last_ns()), (Some(1), Some(1)));
}

#[test]
fn the_window_grid_is_the_smallest_tick_multiple_at_least_a_twentieth_of_the_atr() {
    // KR 71,500: tick 100. ATR 3,000 → 150 → 200. ATR 1,000 → 50 → 100.
    let high = px(71_500);
    let g = ProfileGrid::for_window(MarketId::Kr, high, AtrValue::new(3_000.0, 0).expect("atr"))
        .expect("grid");
    assert_eq!(g.bin(), 200);
    let g = ProfileGrid::for_window(MarketId::Kr, high, AtrValue::new(1_000.0, 0).expect("atr"))
        .expect("grid");
    assert_eq!(g.bin(), 100);
    assert!(ProfileGrid::new(px(0)).is_err());
}

/// bins 10..=16 = [1, 2, 8, 3, 1, 5, 1], total 21.
fn seven_bins() -> Profile {
    let mut p = Profile::new(grid(10), VpSource::M1);
    // u64: a profile's bins (`Profile::volumes`); the stored row carries them as Int64.
    let volumes: [u64; 7] = [1, 2, 8, 3, 1, 5, 1];
    let bars: Vec<Bar> = volumes
        .iter()
        .enumerate()
        .map(|(k, &v)| dot(k as i64 + 1, 105 + 10 * k as i64, v as i64))
        .collect();
    p.accumulate(&bars).expect("bars");
    assert_eq!(p.volumes(), &volumes);
    p
}

#[test]
fn poc_value_area_and_nodes_of_a_hand_worked_profile() {
    // POC bin 12 (8). Value area target 21 × 0.7 = 14.7:
    //   8 → above 13 (3 > 2) 11 → below 11 (2 > 1) 13 → 10 vs 14 tie at
    //   volume 1 and distance 2 → below 14 → only above left: 14, 15 ≥ 14.7.
    //   VA = bins 10..=14 → VAL 100, VAH 150.
    // Raw nodes: maxima 12 (8) and 15 (5 = 625,000 ppm of 8); between them
    // the lowest is bin 14 (1 ≤ 0.5 × 5) → LVN, 125,000 ppm.
    let levels = profile_levels(&seven_bins(), &raw_nodes())
        .expect("levels")
        .expect("some");
    assert_eq!(levels.total_volume, 21);
    assert_eq!(levels.poc.bin, 12);
    assert_eq!((levels.poc.low, levels.poc.high), (px(120), px(130)));
    assert_eq!(levels.poc.volume, 8);
    assert_eq!((levels.val, levels.vah), (px(100), px(150)));
    assert_eq!(levels.value_area_volume, 15);
    let hvn: Vec<(i64, u32)> = levels.hvn.iter().map(|n| (n.bin, n.strength_ppm)).collect();
    assert_eq!(hvn, vec![(12, 1_000_000), (15, 625_000)]);
    let lvn: Vec<(i64, u32)> = levels.lvn.iter().map(|n| (n.bin, n.strength_ppm)).collect();
    assert_eq!(lvn, vec![(14, 125_000)]);
}

#[test]
fn a_node_below_the_height_floor_is_not_an_hvn_and_leaves_no_lvn() {
    // hvn_min 700,000: bin 15 (625,000 of the peak) drops, so only one HVN
    // remains and nothing lies between two.
    let params = VpParams {
        hvn_min_ppm: 700_000,
        ..raw_nodes()
    };
    let levels = profile_levels(&seven_bins(), &params)
        .expect("levels")
        .expect("some");
    assert_eq!(
        levels.hvn.iter().map(|n| n.bin).collect::<Vec<_>>(),
        vec![12]
    );
    assert!(levels.lvn.is_empty());
}

#[test]
fn a_poc_tie_goes_to_the_bin_nearest_the_middle_then_the_lower() {
    // bins 10..=13 = [5, 1, 5, 1]: middle (doubled) 3; bin 10 is 3 away,
    // bin 12 is 1 away → 12.
    let mut p = Profile::new(grid(10), VpSource::M1);
    p.accumulate(&[
        dot(1, 105, 5),
        dot(2, 115, 1),
        dot(3, 125, 5),
        dot(4, 135, 1),
    ])
    .expect("bars");
    let levels = profile_levels(&p, &raw_nodes())
        .expect("levels")
        .expect("some");
    assert_eq!(levels.poc.bin, 12);
    // bins 10..=12 = [5, 1, 5]: both 2 away from the middle → the lower, 10.
    let mut q = Profile::new(grid(10), VpSource::M1);
    q.accumulate(&[dot(1, 105, 5), dot(2, 115, 1), dot(3, 125, 5)])
        .expect("bars");
    let levels = profile_levels(&q, &raw_nodes())
        .expect("levels")
        .expect("some");
    assert_eq!(levels.poc.bin, 10);
}

#[test]
fn a_full_value_area_covers_the_whole_range() {
    let params = VpParams {
        value_area_ppm: 1_000_000,
        ..raw_nodes()
    };
    let levels = profile_levels(&seven_bins(), &params)
        .expect("levels")
        .expect("some");
    assert_eq!((levels.val, levels.vah), (px(100), px(170)));
    assert_eq!(levels.value_area_volume, 21);
}

#[test]
fn out_of_range_thresholds_are_refused() {
    for params in [
        VpParams {
            value_area_ppm: 0,
            ..VpParams::default()
        },
        VpParams {
            value_area_ppm: 1_000_001,
            ..VpParams::default()
        },
        VpParams {
            hvn_min_ppm: 1_000_001,
            ..VpParams::default()
        },
    ] {
        assert!(profile_levels(&seven_bins(), &params).is_err());
    }
}

#[test]
fn appending_bars_never_changes_a_past_verdict() {
    // The developing profile fed bar by bar reads, after each bar, exactly
    // the levels of a profile accumulated from that prefix alone.
    let bars = [
        bar(1, 139, 100, 125, 10),
        dot(2, 105, 7),
        bar(3, 149, 100, 100, 3),
        bar(4, 171, 152, 160, 11),
        dot(5, 125, 9),
        bar(6, 129, 111, 111, 4),
    ];
    let params = VpParams::default();
    let mut developing = Profile::new(grid(10), VpSource::M1);
    for (k, next) in bars.iter().enumerate() {
        developing.add_bar(next).expect("add");
        let mut prefix = Profile::new(grid(10), VpSource::M1);
        prefix.accumulate(&bars[..=k]).expect("prefix");
        assert_eq!(developing, prefix);
        assert_eq!(
            profile_levels(&developing, &params).expect("levels"),
            profile_levels(&prefix, &params).expect("levels"),
        );
    }
}

#[test]
fn a_session_profile_sits_on_the_tick_at_its_high_and_rebins_to_any_window_grid() {
    // KR 71,000..71,500: tick 100 at the high → bins 710..=715.
    let bars = [
        bar(1, 71_200, 71_000, 71_100, 30),
        bar(2, 71_500, 71_300, 71_500, 20),
    ];
    let p = session_profile(MarketId::Kr, VpSource::M1, &bars)
        .expect("profile")
        .expect("some");
    assert_eq!(p.grid().bin(), 100);
    assert_eq!(p.first_bin(), Some(710));
    assert_eq!(p.total_volume(), 50);
    // the window grid for a high of 71,500 and an ATR of 3,000 is 200: a whole multiple
    let window = ProfileGrid::for_window(
        MarketId::Kr,
        px(71_500),
        AtrValue::new(3_000.0, 0).expect("atr"),
    )
    .expect("grid");
    let wide = p.rebin(px(window.bin())).expect("rebin");
    assert_eq!(wide.total_volume(), 50);
    assert_eq!(
        session_profile(MarketId::Kr, VpSource::M1, &[]).expect("empty"),
        None
    );
}
