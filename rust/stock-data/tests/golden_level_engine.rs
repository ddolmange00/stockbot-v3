//! Goldens for `structure::level_engine` (STR-32 §1-1, WP4a): band folding in
//! both width modes, preregistered strength, band state, and the evidence
//! producers (anchored VWAP, prior periods and gaps, moving averages, profile,
//! zones). Every expected value is worked by hand beside it.

use chrono::TimeZone;
use stock_data::bar::Bar;
use stock_data::calendar::session::market_tz;
use stock_data::indicators::AtrValue;
use stock_data::structure::level_engine::{
    BandSide, BandState, BandWidth, Evidence, EvidenceKind, anchored_vwap, build_bands,
    evidence_strength, ma_evidence, period_evidence, profile_evidence, zone_evidence,
};
use stock_data::structure::swings::{PivotTimeframe, detect_confirmed_swings, pivot_params};
use stock_data::structure::volume_profile::{
    Profile, ProfileGrid, VpParams, VpSource, profile_levels,
};
use stock_data::structure::zones::{ZoneParams, ZoneState, build_zones};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("price")
}

fn atr(stat: f64) -> AtrValue {
    AtrValue::new(stat, 0).expect("atr")
}

fn zone(
    tf: PivotTimeframe,
    lo: i64,
    hi: i64,
    touches: u32,
    state: ZoneState,
    tf_atr: f64,
) -> Evidence {
    Evidence {
        tf,
        kind: EvidenceKind::Zone,
        lo: px(lo),
        hi: px(hi),
        tf_atr: Some(atr(tf_atr)),
        touches,
        reaction_atr: None,
        state: Some(state),
        age_bars: None,
        slope_ppm: None,
        label: format!("{}:{lo}-{hi}", tf.code()),
    }
}

fn point(tf: PivotTimeframe, kind: EvidenceKind, price: i64, tf_atr: f64) -> Evidence {
    Evidence::point(
        tf,
        kind,
        px(price),
        Some(atr(tf_atr)),
        None,
        format!("{}@{price}", kind.code()),
    )
}

/// The strongest band is not always the nearest: the walk a stop or a
/// target takes lists each side from the price outward.
#[test]
fn nearest_first_walks_each_side_away_from_the_price() {
    // Price 1000, D1-ATR 40 → tolerance 20; five isolated items, each its own band.
    // Below: W1 zone [800,820] (strong), PRIOR_LOW 950 (weak), MA 900.
    // Above: MA 1100, W1 zone [1300,1320] (strong).
    let evidence = [
        zone(PivotTimeframe::W1, 800, 820, 4, ZoneState::Active, 90.0),
        point(PivotTimeframe::D1, EvidenceKind::PriorLow, 950, 40.0),
        point(PivotTimeframe::D1, EvidenceKind::MovingAverage, 900, 40.0),
        point(PivotTimeframe::D1, EvidenceKind::MovingAverage, 1100, 40.0),
        zone(PivotTimeframe::W1, 1300, 1320, 4, ZoneState::Active, 90.0),
    ];
    let set = build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("bands");
    assert_eq!(set.below[0].lo, px(800), "strongest first");
    let below: Vec<i64> = set.supports_nearest().iter().map(|b| b.hi.raw()).collect();
    assert_eq!(below, [950, 900, 820]);
    let above: Vec<i64> = set
        .resistances_nearest()
        .iter()
        .map(|b| b.lo.raw())
        .collect();
    assert_eq!(above, [1100, 1300]);
}

#[test]
fn single_width_folds_within_half_a_daily_atr_of_the_first_member() {
    // Price 1000, D1-ATR 40 → tolerance max(20, 3 ticks) = 20.
    // Sorted by lo: zone [950,960], SMA 975, VAL 985, POC(H1) [1100,1104].
    //   975 − 960 = 15 ≤ 20 → joins; 985 − 960 = 25 > 20 → new band;
    //   1100 − 985 > 20 → new band.
    let evidence = [
        point(PivotTimeframe::H1, EvidenceKind::Poc, 1100, 8.0),
        zone(PivotTimeframe::D1, 950, 960, 3, ZoneState::Active, 40.0),
        point(PivotTimeframe::D1, EvidenceKind::Val, 985, 40.0),
        point(PivotTimeframe::D1, EvidenceKind::MovingAverage, 975, 40.0),
    ];
    let mut poc = evidence[0].clone();
    poc.hi = px(1104);
    let evidence = [vec![poc], evidence[1..].to_vec()].concat();
    let set = build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("bands");
    // strengths: zone 1.0 × 3 × (1 + 0.25 × 2) = 4.5, SMA 0.5 × 3 = 1.5 → 6.0;
    // VAL 0.6 × 3 = 1.8; POC(H1) 1.0 × 2 = 2.0.
    let edges = |bands: &[stock_data::structure::level_engine::Band]| -> Vec<(i64, i64)> {
        bands.iter().map(|b| (b.lo.raw(), b.hi.raw())).collect()
    };
    assert_eq!(edges(&set.below), vec![(950, 975), (985, 985)]);
    assert_eq!(edges(&set.above), vec![(1100, 1104)]);
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(close(set.below[0].strength, 6.0) && close(set.below[1].strength, 1.8));
    assert!(close(set.above[0].strength, 2.0));
    assert!(set.inside.is_empty());
    assert_eq!(set.below[0].state, BandState::Tested(2));
    assert_eq!(set.below[1].state, BandState::Untested);
    assert_eq!(set.below[0].tfs, vec![PivotTimeframe::D1]);
    assert_eq!(set.below[0].side, BandSide::Below);
}

#[test]
fn per_tf_width_keeps_an_hourly_swing_apart_from_the_daily_level_beside_it() {
    // D1 zone [950,960] (D1-ATR 40 → own tolerance 20), H1 zone [975,978]
    // (H1-ATR 8 → own tolerance 4). Single: 975 − 960 = 15 ≤ 20 → one band.
    // Per-TF: the smaller tolerance, 4 → two bands.
    let evidence = [
        zone(PivotTimeframe::D1, 950, 960, 1, ZoneState::Active, 40.0),
        zone(PivotTimeframe::H1, 975, 978, 1, ZoneState::Active, 8.0),
    ];
    let single =
        build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("single");
    assert_eq!(single.below.len(), 1);
    assert_eq!(
        single.below[0].tfs,
        vec![PivotTimeframe::D1, PivotTimeframe::H1]
    );
    let per_tf =
        build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::PER_TF).expect("per tf");
    let bands: Vec<(i64, i64)> = per_tf
        .below
        .iter()
        .map(|b| (b.lo.raw(), b.hi.raw()))
        .collect();
    // strengths 3.0 (D1) and 2.0 (H1): the D1 band first
    assert_eq!(bands, vec![(950, 960), (975, 978)]);
}

#[test]
fn folding_anchors_on_the_first_member_so_a_chain_does_not_drift() {
    // Points 100, 115, 130 with tolerance 20: 115 joins 100; 130 − 100 = 30 > 20,
    // so it opens its own band although it is within 20 of 115.
    let evidence: Vec<Evidence> = [100, 115, 130]
        .iter()
        .map(|&p| point(PivotTimeframe::D1, EvidenceKind::GapEdge, p, 40.0))
        .collect();
    let set = build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("bands");
    let mut bands: Vec<(i64, i64)> = set.below.iter().map(|b| (b.lo.raw(), b.hi.raw())).collect();
    bands.sort_unstable();
    assert_eq!(bands, vec![(100, 115), (130, 130)]);
}

/// A box reaching into the open band is the same place (lead 6e 2026-10-14): a narrow first
/// member, a wide box beside it stretching the band, a box inside that stretch and one starting
/// inside it and ending beyond all join — the band never nests or overlaps another — while a
/// point past the band's edge is still judged against the first member (no drift across gaps).
#[test]
fn a_box_reaching_into_the_open_band_joins_it_so_bands_never_overlap() {
    // Tolerance 20 (SINGLE, D1-ATR 40). Sorted by lo:
    //   point 900 opens the band; [905,1000]: 905 − 900 = 5 ≤ 20 → joins, the band reaches 1000;
    //   [960,970]: inside the band (960 ≤ 1000) → joins — before, 960 − 900 = 60 > 20 opened a
    //   band nested in [900,1000];
    //   [990,1040]: 990 ≤ 1000 → joins, the band reaches 1040 — before, it opened [960,1040]
    //   overlapping [900,1000];
    //   point 1050: past 1040, and 1050 − 900 = 150 > 20 from the first member → its own band.
    let evidence = [
        point(PivotTimeframe::D1, EvidenceKind::PriorLow, 900, 40.0),
        zone(PivotTimeframe::W1, 905, 1000, 1, ZoneState::Active, 90.0),
        zone(PivotTimeframe::D1, 960, 970, 1, ZoneState::Active, 40.0),
        zone(PivotTimeframe::D1, 990, 1040, 1, ZoneState::Active, 40.0),
        point(PivotTimeframe::D1, EvidenceKind::GapEdge, 1050, 40.0),
    ];
    for width in [BandWidth::SINGLE, BandWidth::PER_TF] {
        let set = build_bands(px(1100), atr(40.0), px(1), &evidence, width).expect("bands");
        let mut bands: Vec<(i64, i64, usize)> = set
            .below
            .iter()
            .map(|b| (b.lo.raw(), b.hi.raw(), b.evidence.len()))
            .collect();
        bands.sort_unstable();
        assert_eq!(
            bands,
            vec![(900, 1040, 4), (1050, 1050, 1)],
            "{}",
            width.code()
        );
        assert!(set.above.is_empty() && set.inside.is_empty());
    }
}

#[test]
fn the_tick_floor_holds_when_the_atr_is_tiny() {
    // D1-ATR 2 → 0.5 × 2 = 1 < 3 ticks of 5 = 15: points 100 and 114 join.
    let evidence = [
        point(PivotTimeframe::D1, EvidenceKind::PriorHigh, 100, 2.0),
        point(PivotTimeframe::D1, EvidenceKind::PriorLow, 114, 2.0),
    ];
    let set = build_bands(px(1000), atr(2.0), px(5), &evidence, BandWidth::SINGLE).expect("bands");
    assert_eq!(set.below.len(), 1);
}

#[test]
fn band_state_comes_from_its_zones() {
    let cases = [
        (
            vec![ZoneState::Active, ZoneState::Flipped],
            BandState::Flipped,
        ),
        (
            vec![ZoneState::Broken, ZoneState::Broken],
            BandState::Broken,
        ),
        (
            vec![ZoneState::Broken, ZoneState::Active],
            BandState::Tested(3),
        ),
    ];
    for (states, expected) in cases {
        let evidence: Vec<Evidence> = states
            .iter()
            .enumerate()
            .map(|(i, s)| {
                zone(
                    PivotTimeframe::D1,
                    900 + i as i64,
                    905 + i as i64,
                    4,
                    *s,
                    40.0,
                )
            })
            .collect();
        let set =
            build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("bands");
        assert_eq!(set.below.len(), 1);
        assert_eq!(set.below[0].state, expected);
    }
    // a price inside a band
    let evidence = [zone(
        PivotTimeframe::D1,
        990,
        1010,
        1,
        ZoneState::Active,
        40.0,
    )];
    let set = build_bands(px(1000), atr(40.0), px(1), &evidence, BandWidth::SINGLE).expect("bands");
    assert_eq!(set.inside.len(), 1);
    assert_eq!(set.inside[0].state, BandState::Untested);
}

#[test]
fn strength_factors_are_the_preregistered_table() {
    // W1 zone, 5 touches (4 tests → ×2.0), reaction 2 ATR (×1.5), age = one
    // half-life (52 weekly bars → ×0.5): 1.0 × 4 × 2.0 × 1.5 × 0.5 = 6.0.
    let mut e = zone(PivotTimeframe::W1, 100, 110, 5, ZoneState::Active, 40.0);
    e.reaction_atr = Some(2.0);
    e.age_bars = Some(52);
    assert!((evidence_strength(&e) - 6.0).abs() < 1e-12);
    // LVN on M15: 0.3 × 1 = 0.3
    let lvn = point(PivotTimeframe::M15, EvidenceKind::Lvn, 100, 1.0);
    assert!((evidence_strength(&lvn) - 0.3).abs() < 1e-12);
}

#[test]
fn inputs_on_another_scale_or_inverted_are_refused() {
    let bad = [point(PivotTimeframe::D1, EvidenceKind::Poc, 100, 40.0)];
    assert!(
        build_bands(
            Fixed::new(1000, 2).expect("p"),
            atr(40.0),
            px(1),
            &bad,
            BandWidth::SINGLE
        )
        .is_err()
    );
    let mut inverted = zone(PivotTimeframe::D1, 950, 960, 1, ZoneState::Active, 40.0);
    inverted.lo = px(970);
    assert!(build_bands(px(1000), atr(40.0), px(1), &[inverted], BandWidth::SINGLE).is_err());
    assert!(build_bands(px(1000), atr(40.0), px(0), &[], BandWidth::SINGLE).is_err());
    assert!(
        build_bands(px(1000), atr(40.0), px(1), &[], BandWidth::SINGLE)
            .expect("empty")
            .below
            .is_empty()
    );
}

fn bar(ts: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    Bar::new(ts, px(close), px(high), px(low), px(close), volume).expect("bar")
}

#[test]
fn anchored_vwap_weights_the_typical_price_by_volume_from_the_anchor() {
    // (11+9+10)·10 + (13+11+12)·30 = 300 + 1080 = 1380 over 3·40 = 120 → 11.5 → 12 (half to even)
    let bars = [bar(1, 11, 9, 10, 10), bar(2, 13, 11, 12, 30)];
    assert_eq!(anchored_vwap(&bars, 1).expect("vwap"), Some(px(12)));
    // from the second bar: 1080 / 90 = 12
    assert_eq!(anchored_vwap(&bars, 2).expect("vwap"), Some(px(12)));
    assert_eq!(anchored_vwap(&bars, 3).expect("vwap"), None);
    let rounding = [bar(1, 10, 10, 10, 1), bar(2, 11, 11, 11, 1)];
    // (30 + 33) / 6 = 10.5 → 10 (half to even)
    assert_eq!(anchored_vwap(&rounding, 0).expect("vwap"), Some(px(10)));
}

fn kr_day(y: i32, m: u32, d: u32) -> i64 {
    market_tz(MarketId::Kr)
        .with_ymd_and_hms(y, m, d, 9, 0, 0)
        .single()
        .and_then(|t| t.timestamp_nanos_opt())
        .expect("ts")
}

#[test]
fn prior_periods_gaps_and_highs_from_daily_bars() {
    // Thu 08-27, Fri 08-28 (ISO week 35), Mon 08-31 (week 36, August),
    // Tue 09-01, Wed 09-02 (the last bar: week 36, September).
    let d1 = [
        bar(kr_day(2026, 8, 27), 110, 100, 105, 1),
        bar(kr_day(2026, 8, 28), 112, 104, 111, 1),
        bar(kr_day(2026, 8, 31), 120, 113, 118, 1), // gap up over 112, never filled
        bar(kr_day(2026, 9, 1), 119, 114, 115, 1),
        bar(kr_day(2026, 9, 2), 121, 115, 120, 1),
    ];
    let got = period_evidence(MarketId::Kr, &d1, Some(atr(5.0))).expect("periods");
    let by_label: std::collections::BTreeMap<&str, (i64, Option<u32>)> = got
        .iter()
        .map(|e| (e.label.as_str(), (e.lo.raw(), e.age_bars)))
        .collect();
    let want = [
        ("prior_day_high", (121, Some(0))),
        ("prior_day_low", (115, Some(0))),
        ("prior_day_close", (120, Some(0))),
        // week 35 = 08-27..08-28, ending at index 1 → age 3
        ("prior_week_high", (112, Some(3))),
        ("prior_week_low", (100, Some(3))),
        ("prior_week_close", (111, Some(3))),
        // August = 08-27..08-31, ending at index 2 → age 2
        ("prior_month_high", (120, Some(2))),
        ("prior_month_low", (100, Some(2))),
        ("prior_month_close", (118, Some(2))),
        ("gap_up_2026-08-31_lower", (112, Some(2))),
        ("gap_up_2026-08-31_upper", (113, Some(2))),
        ("high_all_time", (121, Some(0))),
    ];
    for (label, value) in want {
        assert_eq!(by_label.get(label), Some(&value), "{label}");
    }
    // fewer than 252 bars: no 52-week high; nothing else
    assert_eq!(got.len(), want.len());
}

#[test]
fn a_filled_gap_is_no_level() {
    let d1 = [
        bar(kr_day(2026, 9, 1), 110, 100, 105, 1),
        bar(kr_day(2026, 9, 2), 120, 115, 118, 1), // gap up over 110
        bar(kr_day(2026, 9, 3), 118, 109, 112, 1), // low 109 ≤ 110: filled
    ];
    let got = period_evidence(MarketId::Kr, &d1, None).expect("periods");
    assert!(got.iter().all(|e| e.kind != EvidenceKind::GapEdge));
}

#[test]
fn moving_averages_need_their_bars_and_report_a_slope() {
    // 12 flat daily closes of 100: EMA10 = 100; its value 5 bars back needs 10
    // bars of 7 → no slope. SMA50/150/200 and the weekly ones: too short.
    let d1: Vec<Bar> = (0..12).map(|i| bar(i + 1, 100, 100, 100, 1)).collect();
    let got = ma_evidence(&d1, &[], Some(atr(2.0)), None).expect("ma");
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].label.as_str(), got[0].lo.raw(), got[0].slope_ppm),
        ("D1:EMA10", 100, None)
    );
    // 15 closes rising 100 → 114: EMA21 absent, EMA10 present with a positive slope
    let rising: Vec<Bar> = (0..15)
        .map(|i| bar(i + 1, 100 + i, 100 + i, 100 + i, 1))
        .collect();
    let got = ma_evidence(&rising, &[], None, None).expect("ma");
    assert_eq!(got.len(), 1);
    assert!(got[0].slope_ppm.is_some_and(|s| s > 0));
}

#[test]
fn profile_levels_become_evidence() {
    // bins 10..=16 of 10 = [1, 2, 8, 3, 1, 5, 1] (the volume_profile golden):
    // POC bin 12 → [120, 129], VAH 150, VAL 100, HVN bin 15 → [150, 159], LVN bin 14 → [140, 149].
    let mut p = Profile::new(ProfileGrid::new(px(10)).expect("grid"), VpSource::M1);
    let volumes = [1, 2, 8, 3, 1, 5, 1];
    let bars: Vec<Bar> = volumes
        .iter()
        .enumerate()
        .map(|(k, &v)| {
            bar(
                k as i64 + 1,
                105 + 10 * k as i64,
                105 + 10 * k as i64,
                105 + 10 * k as i64,
                v,
            )
        })
        .collect();
    p.accumulate(&bars).expect("bars");
    let params = VpParams {
        smooth_bins: 0,
        ..VpParams::default()
    };
    let levels = profile_levels(&p, &params).expect("levels").expect("some");
    let got = profile_evidence(PivotTimeframe::D1, &levels, "60s", None, Some(60));
    let view: Vec<(&str, i64, i64)> = got
        .iter()
        .map(|e| (e.label.as_str(), e.lo.raw(), e.hi.raw()))
        .collect();
    assert_eq!(
        view,
        vec![
            ("POC:60s", 120, 129),
            ("VAH:60s", 150, 150),
            ("VAL:60s", 100, 100),
            ("HVN:60s", 150, 159),
            ("LVN:60s", 140, 149),
        ]
    );
}

#[test]
fn zone_evidence_carries_each_zone_and_its_founding_pivots_reaction() {
    // A daily zigzag wide enough for the 4 % floor: 100 → 130 → 105 → 140 → 110.
    let path = [
        100, 104, 108, 112, 116, 120, 125, 130, 124, 118, 112, 105, 112, 120, 128, 135, 140, 133,
        125, 118, 110, 111, 112,
    ];
    let d1: Vec<Bar> = path
        .iter()
        .enumerate()
        .map(|(i, &c)| bar(i as i64 + 1, c + 1, c - 1, c, 100))
        .collect();
    let params = ZoneParams {
        swing: pivot_params(PivotTimeframe::D1),
        ..ZoneParams::default()
    };
    let zones = build_zones(&d1, None, Some(&params)).expect("zones");
    let got = zone_evidence(PivotTimeframe::D1, &zones, &d1).expect("evidence");
    assert_eq!(got.len(), zones.zones.len());
    assert!(!got.is_empty());
    let swings = detect_confirmed_swings(&d1, &params.swing, None).expect("swings");
    let atr_stat = zones.atr.expect("atr").stat();
    for (e, z) in got.iter().zip(&zones.zones) {
        assert_eq!(
            (e.lo, e.hi, e.touches, e.state),
            (z.lo, z.hi, z.touches, Some(z.state))
        );
        assert_eq!(e.age_bars, Some((d1.len() - 1 - z.created_idx) as u32));
        // the reaction: to the next opposite pivot, in ATRs as of the last bar
        let k = swings
            .iter()
            .position(|s| s.swing.idx == z.created_idx)
            .expect("pivot");
        if let Some(next) = swings[k + 1..]
            .iter()
            .find(|s| s.swing.kind != swings[k].swing.kind)
        {
            let want =
                (next.swing.price.raw() - swings[k].swing.price.raw()).abs() as f64 / atr_stat;
            assert!((e.reaction_atr.expect("reaction") - want).abs() < 1e-9);
        }
    }
    // built over other bars: refused
    assert!(zone_evidence(PivotTimeframe::D1, &zones, &d1[..d1.len() - 1]).is_err());
}
