//! Goldens for `structure::intraday_bands` (the level engine's intraday evidence and anchored
//! VWAPs, lead 46 2026-10-13): the VWAP sums' arithmetic and rounding, the gap anchor, the
//! intraday evidence with its stated resolution and named gaps, and the M15 break read only from
//! the bar that makes it (no look-ahead). Every expected value is worked beside it.

use stock_data::bar::Bar;
use stock_data::structure::intraday_bands::{
    IntradayInput, VwapSums, intraday_evidence, structure_breaks, vwap_anchors,
};
use stock_data::structure::level_engine::EvidenceKind;
use stock_data::structure::volume_profile::{Profile, ProfileGrid, VpSource};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

const MIN: i64 = 60_000_000_000;
const OPEN: i64 = 1_789_344_000_000_000_000; // 2026-09-14 09:00 KST

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("price")
}

fn bar(ts: i64, o: i64, h: i64, l: i64, c: i64, v: i64) -> Bar {
    Bar::new(ts, px(o), px(h), px(l), px(c), v).expect("bar")
}

#[test]
fn vwap_sums_spread_a_bar_over_its_range_and_round_half_to_even() {
    let mut sums = VwapSums::default();
    // (110 + 100) × 10 = 2100; (120 + 120) × 30 = 7200
    sums.add_bar(&bar(OPEN, 100, 110, 100, 105, 10))
        .expect("bar");
    sums.add_bar(&bar(OPEN + MIN, 120, 120, 120, 120, 30))
        .expect("bar");
    assert_eq!((sums.num2, sums.volume), (9_300, 40));
    // 9300 / 80 = 116.25 → 116
    assert_eq!(sums.price(0).expect("price"), Some(px(116)));
    // a stored profile: bins 10, 11 of width 10 holding 1 and 3 → 2 × (100 × 1 + 110 × 3) = 860
    let profile = Profile::from_stored(
        ProfileGrid::new(px(10)).expect("grid"),
        VpSource::M1,
        10,
        vec![1, 3],
        2,
        OPEN,
        OPEN + MIN,
    )
    .expect("profile");
    let mut stored = VwapSums::default();
    stored.add_profile(&profile).expect("profile");
    assert_eq!((stored.num2, stored.volume), (860, 4));
    // 860 / 8 = 107.5 → half to even 108
    assert_eq!(stored.price(0).expect("price"), Some(px(108)));
    assert_eq!(VwapSums::default().price(0).expect("price"), None);
}

#[test]
fn the_gap_anchor_is_the_latest_gap_no_bar_since_filled() {
    let day = 86_400_000_000_000;
    let d1 = [
        bar(OPEN, 100, 105, 98, 104, 10),
        // gap up over 105, filled the next day (low 104)
        bar(OPEN + day, 108, 112, 107, 111, 10),
        bar(OPEN + 2 * day, 110, 111, 104, 106, 10),
        // gap up over 111, never filled since (lows 115, 116)
        bar(OPEN + 3 * day, 116, 120, 115, 119, 10),
        bar(OPEN + 4 * day, 119, 122, 116, 121, 10),
    ];
    let (anchors, missing) = vwap_anchors(&d1, &[]).expect("anchors");
    let gap = anchors
        .iter()
        .find(|a| a.label == "gap_day")
        .expect("a gap");
    assert_eq!(gap.idx, 3);
    // five bars hold no confirmed pivot and no week
    assert!(missing.iter().any(|(code, _)| *code == "AVWAP_NO_PIVOT"));
}

/// 40 one-minute bars from the open: the first five between 100 and 104, then 105.
fn minutes() -> Vec<Bar> {
    (0..40)
        .map(|k| {
            let (h, l) = if k < 5 { (104, 100) } else { (105, 105) };
            bar(OPEN + k * MIN, l, h, l, h, 100)
        })
        .collect()
}

#[test]
fn intraday_evidence_states_its_lane_and_names_what_it_cannot_read() {
    let session = minutes();
    let input = IntradayInput {
        market: MarketId::Kr,
        src: VpSource::M1,
        bar_ns: MIN,
        session: &session,
        session_start_ns: OPEN,
        through_ns: OPEN + 40 * MIN,
        m15: &[],
        premarket: None,
        premarket_expected: false,
        tf_atr: None,
    };
    let levels = intraday_evidence(&input).expect("levels");
    assert_eq!(levels.resolution, None);
    let labels: Vec<&str> = levels.evidence.iter().map(|e| e.label.as_str()).collect();
    for want in ["VWAP@M1", "OR5H@M1", "OR5L@M1", "OR15H@M1", "OR30L@M1"] {
        assert!(labels.contains(&want), "{want} in {labels:?}");
    }
    let or5 = levels
        .evidence
        .iter()
        .find(|e| e.label == "OR5L@M1")
        .expect("OR5 low");
    assert_eq!((or5.kind, or5.lo), (EvidenceKind::OpeningRange, px(100)));
    assert!(
        levels
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::Poc && e.label.starts_with("POC:dev@M1"))
    );
    // no M15 bar: the break is named, not made up
    assert!(
        levels
            .missing
            .iter()
            .any(|(c, _)| *c == "M15_NO_LIVE_BREAK")
    );

    // 20 minutes in: OR30 still forming; a premarket the market should have had is named
    let early = IntradayInput {
        through_ns: OPEN + 20 * MIN,
        session: &session[..20],
        premarket_expected: true,
        ..input
    };
    let levels = intraday_evidence(&early).expect("levels");
    assert!(
        levels
            .missing
            .iter()
            .any(|(c, d)| *c == "OR_FORMING" && d.contains("OR30"))
    );
    assert!(
        levels
            .missing
            .iter()
            .any(|(c, _)| *c == "PREMARKET_NO_PRINTS")
    );

    // the M5 lane: stated, and OR5 is one bar wide, so it reads
    let fives: Vec<Bar> = (0..8)
        .map(|k| bar(OPEN + k * 5 * MIN, 100, 105, 100, 105, 500))
        .collect();
    let m5 = IntradayInput {
        src: VpSource::M5,
        bar_ns: 5 * MIN,
        session: &fives,
        ..input
    };
    let levels = intraday_evidence(&m5).expect("levels");
    assert_eq!(levels.resolution, Some("INTRA_FROM_M5"));
    assert!(levels.evidence.iter().any(|e| e.label == "OR5H@M5"));
    // the M15 lane cannot read the 5-minute range
    let fifteens: Vec<Bar> = (0..3)
        .map(|k| bar(OPEN + k * 15 * MIN, 100, 105, 100, 105, 1500))
        .collect();
    let m15 = IntradayInput {
        src: VpSource::M15,
        bar_ns: 15 * MIN,
        session: &fifteens,
        ..input
    };
    let levels = intraday_evidence(&m15).expect("levels");
    assert_eq!(levels.resolution, Some("INTRA_FROM_M15"));
    assert!(
        levels
            .missing
            .iter()
            .any(|(c, d)| *c == "OR_FINER_THAN_LANE" && d.contains("OR5"))
    );
}

/// 20 flat M15 bars at 1000, a leg up to a 1060 high, a leg down to 1020, then up through 1060.
fn structure_series() -> Vec<Bar> {
    let mut closes: Vec<i64> = vec![1000; 20];
    closes.extend([1010, 1020, 1030, 1040, 1050, 1060]);
    closes.extend([1050, 1040, 1030, 1020, 1020, 1025]);
    closes.extend([1035, 1045, 1055, 1065, 1070, 1075]);
    closes
        .iter()
        .enumerate()
        .map(|(k, &c)| bar(OPEN + k as i64 * 15 * MIN, c, c + 2, c - 2, c, 1000))
        .collect()
}

#[test]
fn an_m15_break_is_read_only_from_the_bar_that_makes_it() {
    let bars = structure_series();
    // the first close above the pivot high (1060 + 2 = its bar's high)
    let pivot_high = 1062;
    let k = bars
        .iter()
        .position(|b| b.close().raw() > pivot_high)
        .expect("a break");
    let before = structure_breaks(&bars[..k]).expect("structure");
    assert!(
        before.iter().all(|(_, label)| !label.ends_with("_UP@M15")),
        "no upside break before bar {k}: {before:?}"
    );
    let at = structure_breaks(&bars[..=k]).expect("structure");
    let up = at
        .iter()
        .find(|(_, label)| label.ends_with("_UP@M15"))
        .expect("the break at its own bar");
    assert_eq!(up.0, px(pivot_high));
    // later bars that stay above keep it, unchanged
    let later = structure_breaks(&bars).expect("structure");
    assert!(later.contains(up));
}
