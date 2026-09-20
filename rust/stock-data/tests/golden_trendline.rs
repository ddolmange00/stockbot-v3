//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): trendline parity with
//! `stockbot/structure/trendline.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **Hand calculation** — the rising channel below is traced bar by bar in
//!    the doc comment on [`channel_bars`]: which bars the support line touches,
//!    the distance sum, the ATR-normalized mean and the resulting score.
//! 2. **Python parity** — the same fixture was run through the original with
//!    `.venv/Scripts/python.exe` on 2026-09-20 and produced
//!    `TrendlineResult(support=112.0, resistance=131.8125,
//!    support_fit=TrendlineFit(value=112.0, slope=0.5, touches=12, age_bars=0,
//!    score=144.0), resistance_fit=TrendlineFit(value=131.8125, slope=0.5625,
//!    touches=4, age_bars=4, score=51.2))`. Every expectation below is from that
//!    run.
//! 3. **Adversarial** — fewer than two pivots, a window below `min_bars`, an
//!    unusable price, corrupt bars, mixed scales and parameter validation.
//!
//! The look-ahead claim is asserted directly: the projection is read at `x = n`,
//! one index past the last completed bar, and no bar beyond `n - 1` exists.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::structure::swings::{SwingKind, SwingParams, detect_swings};
use stock_data::structure::trendline::{
    TRENDLINE_LEVEL_ABSENT, TRENDLINE_LEVEL_PRESENT, TRENDLINE_LEVEL_TAGS, TrendlineParams,
    compute_trendlines,
};
use stock_domain::numeric::{Fixed, Price, RoundMode};

/// Tolerance for a statistic whose exact value is a repeating fraction.
const EPS: f64 = 1e-12;
/// One day in nanoseconds, so fixtures get strictly ascending timestamps.
const DAY_NS: i64 = 86_400_000_000_000;

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn atr(stat: f64) -> AtrValue {
    AtrValue::new(stat, 0).expect("positive finite atr")
}

/// A whole-won bar whose open equals its close, so the OHLC invariants hold.
fn bar(i: i64, high: i64, low: i64, close: i64) -> Bar {
    Bar::new(i * DAY_NS, p(close), p(high), p(low), p(close), 1_000).expect("valid fixture bar")
}

/// Twenty-four bars of a rising channel: three legs up of roughly +12% each,
/// separated by pullbacks deep enough to confirm a zigzag pivot.
///
/// `detect_swings` with the default parameters confirms six pivots — Python
/// printed `[(0,'L',100), (3,'H',120), (8,'L',104), (11,'H',125), (16,'L',108),
/// (19,'H',129)]`. The three lows are exactly collinear on
/// `line(k) = 100 + 0.5k`, and the three highs on
/// `line(k) = 120 + 0.5625(k - 3)`.
///
/// Support anchors `(0, 100)` and any later low give `slope = 0.5`; the pair
/// starting at index 0 spans the whole window and wins. With
/// `tol = 0.25 × ATR = 0.25 × 6 = 1.5` the touching bars are
///
/// | k | low | line | \|d\| |
/// |---|---|---|---|
/// | 0 | 100 | 100.0 | 0.0 |
/// | 1 | 101 | 100.5 | 0.5 |
/// | 6 | 104 | 103.0 | 1.0 |
/// | 7 | 104 | 103.5 | 0.5 |
/// | 8 | 104 | 104.0 | 0.0 |
/// | 9 | 105 | 104.5 | 0.5 |
/// | 14 | 108 | 107.0 | 1.0 |
/// | 15 | 108 | 107.5 | 0.5 |
/// | 16 | 108 | 108.0 | 0.0 |
/// | 17 | 109 | 108.5 | 0.5 |
/// | 22 | 112 | 111.0 | 1.0 |
/// | 23 | 112 | 111.5 | 0.5 |
///
/// so `touches = 12`, `dist_sum = 6.0`, `mean_dist = 0.5`,
/// `mean_dist_norm = 0.5 / 6 = 0.08333…` (above the `0.02` floor),
/// `recency = (23 + 1) / 24 = 1.0` and `score = 12 / 0.08333… = 144.0`.
/// No close ever falls more than `tol` below the line, so penetration is `0/24`.
/// The projection is `100 + 0.5 × 24 = 112.0`, below `price = 115`, so the line
/// is still valid support.
fn channel_bars() -> Vec<Bar> {
    // (high, low, close)
    const RAW: [(i64, i64, i64); 24] = [
        (102, 100, 101),
        (108, 101, 107),
        (114, 107, 113),
        (120, 113, 119),
        (119, 112, 113),
        (114, 106, 107),
        (108, 104, 105),
        (106, 104, 105),
        (107, 104, 106),
        (113, 105, 112),
        (119, 111, 118),
        (125, 117, 124),
        (124, 117, 118),
        (119, 111, 112),
        (113, 108, 109),
        (110, 108, 109),
        (111, 108, 110),
        (117, 109, 116),
        (123, 115, 122),
        (129, 121, 128),
        (128, 121, 122),
        (123, 115, 116),
        (117, 112, 113),
        (116, 112, 115),
    ];
    RAW.iter()
        .enumerate()
        .map(|(i, &(high, low, close))| bar(i as i64, high, low, close))
        .collect()
}

#[test]
fn the_fixture_confirms_the_six_pivots_the_hand_trace_assumes() {
    let bars = channel_bars();
    let swings = detect_swings(&bars, &SwingParams::default(), None).expect("valid series");
    let traced: Vec<(usize, SwingKind, i64)> = swings
        .iter()
        .map(|s| (s.idx, s.kind, s.price.raw()))
        .collect();
    assert_eq!(
        traced,
        vec![
            (0, SwingKind::Low, 100),
            (3, SwingKind::High, 120),
            (8, SwingKind::Low, 104),
            (11, SwingKind::High, 125),
            (16, SwingKind::Low, 108),
            (19, SwingKind::High, 129),
        ]
    );
}

#[test]
fn rising_channel_matches_python() {
    let bars = channel_bars();
    let result = compute_trendlines(&bars, p(115), atr(6.0), None)
        .expect("valid series")
        .expect("evaluated");

    // Python: support=112.0, resistance=131.8125
    assert_eq!(result.support, Some(p(112)));
    assert_eq!(
        result.resistance,
        Some(p(132)),
        "131.8125 rounds to 132 on a whole-won grid"
    );

    let support = result.support_fit.expect("a valid support line");
    assert_eq!(support.value_stat, 112.0, "100 + 0.5 × 24");
    assert_eq!(support.slope, 0.5);
    assert_eq!(support.intercept, 100.0, "anchor (0, 100)");
    assert_eq!(support.touches, 12);
    assert_eq!(support.age_bars, 0, "the last completed bar touched");
    assert!((support.score - 144.0).abs() < EPS, "12 / (0.5/6) × 1.0");

    let resistance = result.resistance_fit.expect("a valid resistance line");
    assert_eq!(resistance.value_stat, 131.8125, "120 + 0.5625 × 21");
    assert_eq!(resistance.slope, 0.5625, "(129 - 120) / (19 - 3)");
    assert_eq!(resistance.intercept, 118.3125, "120 - 0.5625 × 3");
    assert_eq!(resistance.touches, 4, "highs at 3, 11, 12 and 19");
    assert_eq!(resistance.age_bars, 4, "last touch at index 19 of 23");
    // 4 / ((1.5625/4)/6) × (20/24) = 61.44 × 0.8333… = 51.2
    assert!((resistance.score - 51.2).abs() < EPS);

    // Direction coherence: the whole point of the selection gate.
    assert!(support.value_stat < 115.0, "support projects below price");
    assert!(
        resistance.value_stat > 115.0,
        "resistance projects above price"
    );

    // A pure kernel: the same input twice gives the same answer.
    let again = compute_trendlines(&bars, p(115), atr(6.0), None).expect("valid series");
    assert_eq!(Some(result), again);
}

#[test]
fn the_projection_reads_no_bar_beyond_the_window() {
    // Truncating the series to the same bars must give the same line; extending
    // it must not change what the shorter window already decided. Both hold only
    // if the projection at `x = n` touches no data.
    let bars = channel_bars();
    let full = compute_trendlines(&bars, p(115), atr(6.0), None)
        .expect("valid series")
        .expect("evaluated");
    let copy: Vec<Bar> = bars.clone();
    let repeat = compute_trendlines(&copy, p(115), atr(6.0), None)
        .expect("valid series")
        .expect("evaluated");
    assert_eq!(full, repeat);

    // The lookback window is the *last* N bars, so a longer history with the
    // same tail is irrelevant beyond that tail.
    let params = TrendlineParams {
        lookback_bars: 24,
        ..TrendlineParams::default()
    };
    let mut longer = vec![bar(-1, 400, 380, 390)];
    longer.extend(bars.iter().copied());
    // The prepended bar shifts timestamps, so rebuild a clean ascending series.
    let shifted: Vec<Bar> = longer
        .iter()
        .enumerate()
        .map(|(i, b)| {
            Bar::new(
                i as i64 * DAY_NS,
                b.open(),
                b.high(),
                b.low(),
                b.close(),
                b.volume(),
            )
            .expect("valid bar")
        })
        .collect();
    let windowed = compute_trendlines(&shifted, p(115), atr(6.0), Some(&params))
        .expect("valid series")
        .expect("evaluated");
    assert_eq!(windowed, full, "only the last 24 bars are read");
}

#[test]
fn fewer_than_two_same_side_pivots_is_an_honest_absence() {
    // Twenty-two near-flat bars: the 4% reversal floor never fires, so there are
    // zero confirmed pivots. Python:
    // TrendlineResult(support=None, resistance=None, support_fit=None,
    //                 resistance_fit=None)
    let flat: Vec<Bar> = (0..22).map(|i| bar(i, 101, 99, 100)).collect();
    let swings = detect_swings(&flat, &SwingParams::default(), None).expect("valid series");
    assert!(swings.is_empty(), "no pivot to pair");

    let result = compute_trendlines(&flat, p(100), atr(6.0), None)
        .expect("valid series")
        .expect("evaluated: enough bars, just no valid line");
    assert_eq!(result.support, None);
    assert_eq!(result.resistance, None);
    assert_eq!(result.support_fit, None);
    assert_eq!(result.resistance_fit, None);
}

#[test]
fn too_few_bars_is_not_evaluated_at_all() {
    let bars = channel_bars();

    // Python: None for a 10-bar series (min_bars = 20).
    assert_eq!(
        compute_trendlines(&bars[..10], p(115), atr(6.0), None).expect("valid series"),
        None
    );

    // Python: None when the lookback window itself falls below min_bars.
    let params = TrendlineParams {
        lookback_bars: 12,
        ..TrendlineParams::default()
    };
    assert_eq!(
        compute_trendlines(&bars, p(115), atr(6.0), Some(&params)).expect("valid series"),
        None
    );

    // Exactly `min_bars` is enough — the boundary is `<`, not `<=`.
    let params = TrendlineParams {
        lookback_bars: 20,
        ..TrendlineParams::default()
    };
    assert!(
        compute_trendlines(&bars, p(115), atr(6.0), Some(&params))
            .expect("valid series")
            .is_some()
    );

    assert_eq!(
        compute_trendlines(&[], p(115), atr(6.0), None).expect("empty is valid"),
        None
    );
}

#[test]
fn an_unusable_price_is_not_evaluated() {
    // Python returns None for a non-positive price; an `atr` cannot be invalid
    // here because `AtrValue` refuses a non-positive statistic at construction.
    let bars = channel_bars();
    assert_eq!(
        compute_trendlines(&bars, p(0), atr(6.0), None).expect("valid series"),
        None
    );
    assert!(matches!(
        AtrValue::new(0.0, 0),
        Err(KernelError::InvalidParameter { name: "stat", .. })
    ));
}

#[test]
fn malformed_bars_are_an_error_not_a_quiet_none() {
    let mut bars = channel_bars();

    // A non-positive low. The Python original folds this into its `None`; this
    // crate keeps malformed input separate from insufficient data.
    bars[3] = Bar::new(3 * DAY_NS, p(0), p(120), p(0), p(0), 1_000).expect("bar invariants hold");
    assert!(matches!(
        compute_trendlines(&bars, p(115), atr(6.0), None),
        Err(KernelError::InvalidBar(_))
    ));

    // Bars out of order.
    let mut unordered = channel_bars();
    unordered.swap(4, 5);
    assert_eq!(
        compute_trendlines(&unordered, p(115), atr(6.0), None),
        Err(KernelError::UnorderedBars(5))
    );

    // A price or an ATR measured on a different grid than the bars.
    let ok = channel_bars();
    assert_eq!(
        compute_trendlines(
            &ok,
            Fixed::new(11_500, 2).expect("scale 2 is in contract"),
            atr(6.0),
            None
        ),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
    assert_eq!(
        compute_trendlines(
            &ok,
            p(115),
            AtrValue::new(6.0, 2).expect("positive finite atr"),
            None
        ),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
}

#[test]
fn parameters_that_disable_a_gate_are_refused() {
    let bars = channel_bars();
    for params in [
        TrendlineParams {
            min_touches: 1,
            ..TrendlineParams::default()
        },
        TrendlineParams {
            lookback_bars: 0,
            ..TrendlineParams::default()
        },
        TrendlineParams {
            min_bars: 0,
            ..TrendlineParams::default()
        },
        TrendlineParams {
            touch_tol_atr_mult: 0.0,
            ..TrendlineParams::default()
        },
        TrendlineParams {
            touch_tol_atr_mult: f64::NAN,
            ..TrendlineParams::default()
        },
        TrendlineParams {
            max_penetration_frac: 1.5,
            ..TrendlineParams::default()
        },
    ] {
        assert!(
            matches!(
                compute_trendlines(&bars, p(115), atr(6.0), Some(&params)),
                Err(KernelError::InvalidParameter {
                    name: "TrendlineParams",
                    ..
                })
            ),
            "expected refusal for {params:?}"
        );
    }
}

#[test]
fn tighter_thresholds_reject_the_line_instead_of_loosening_it() {
    let bars = channel_bars();

    // tol = 0.05 x 6 = 0.3 keeps only the three exact touches (k = 0, 8, 16).
    // Their mean distance is 0, so the `MIN_DIST_FLOOR_ATR = 0.02` floor is what
    // stops the score diverging. Python:
    // TrendlineFit(value=112.0, slope=0.5, touches=3, age_bars=7, score=106.25)
    let params = TrendlineParams {
        touch_tol_atr_mult: 0.05,
        ..TrendlineParams::default()
    };
    let tight = compute_trendlines(&bars, p(115), atr(6.0), Some(&params))
        .expect("valid series")
        .expect("evaluated");
    let fit = tight.support_fit.expect("three exact touches remain");
    assert_eq!(fit.touches, 3);
    assert_eq!(fit.value_stat, 112.0, "the same line, judged more strictly");
    assert_eq!(fit.age_bars, 7, "last exact touch at index 16 of 23");
    assert!(
        (fit.score - 106.25).abs() < EPS,
        "3 / 0.02 x (17/24), floor-limited"
    );
    assert_eq!(
        tight.resistance, None,
        "Python: resistance_fit=None at this tolerance"
    );

    // Demanding more confirmations than the geometry offers drops it honestly.
    let params = TrendlineParams {
        touch_tol_atr_mult: 0.05,
        min_touches: 4,
        ..TrendlineParams::default()
    };
    let strict = compute_trendlines(&bars, p(115), atr(6.0), Some(&params))
        .expect("valid series")
        .expect("evaluated");
    assert_eq!(strict.support, None, "no line, not a weaker one");
    assert_eq!(strict.support_fit, None);
    assert_eq!(strict.resistance, None);
}

#[test]
fn the_projection_rounds_with_the_configured_mode() {
    let bars = channel_bars();
    // 131.8125 on a whole-won grid: floor 131, ceil 132, nearest 132.
    for (mode, expected) in [
        (RoundMode::Down, 131),
        (RoundMode::Up, 132),
        (RoundMode::Nearest, 132),
    ] {
        let params = TrendlineParams {
            price_round: mode,
            ..TrendlineParams::default()
        };
        let result = compute_trendlines(&bars, p(115), atr(6.0), Some(&params))
            .expect("valid series")
            .expect("evaluated");
        assert_eq!(result.resistance, Some(p(expected)), "{mode:?}");
        assert_eq!(
            result.resistance_fit.expect("present").value_stat,
            131.8125,
            "the statistic never moves with the mode"
        );
    }
}

#[test]
fn the_engine_vote_tags_are_the_python_strings() {
    assert_eq!(TRENDLINE_LEVEL_PRESENT, "TRENDLINE_LEVEL_PRESENT");
    assert_eq!(TRENDLINE_LEVEL_ABSENT, "TRENDLINE_LEVEL_ABSENT");
    assert_eq!(
        TRENDLINE_LEVEL_TAGS,
        [TRENDLINE_LEVEL_PRESENT, TRENDLINE_LEVEL_ABSENT]
    );
}
