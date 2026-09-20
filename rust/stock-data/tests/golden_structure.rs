//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): swing/cluster parity with
//! `stockbot/structure/swings.py` and `stockbot/structure/cluster.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11: the zigzag below is traced
//! by hand bar by bar in the doc comment on [`zigzag_series`], the same fixture
//! was run through the Python original (`.venv/Scripts/python.exe`, 2026-09-20)
//! and produced these exact pivots, and the remaining tests are adversarial —
//! warmup, degenerate series, out-of-range indices and short volume slices.
//!
//! The causality claim is asserted directly: the trailing (unconfirmed) leg at
//! the end of the series never appears in the output.

use stock_data::bar::{Bar, to_f64};
use stock_data::error::KernelError;
use stock_data::structure::cluster::cluster_levels;
use stock_data::structure::swings::{
    Swing, SwingKind, SwingParams, contraction_depths, detect_swings, nearest_swing_levels,
    reversal_threshold,
};
use stock_domain::numeric::{Fixed, Price};

/// Tolerance for a statistic whose exact value is a repeating fraction.
const EPS: f64 = 1e-12;
/// One day in nanoseconds, so fixtures get strictly ascending timestamps.
const DAY_NS: i64 = 86_400_000_000_000;

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn p2(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

fn bar(i: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    Bar::new(i * DAY_NS, p(open), p(high), p(low), p(close), volume).expect("valid fixture bar")
}

/// Twelve daily bars: a rally, a >4% break, a wash-out low, then a recovery.
///
/// The series is deliberately shorter than `atr_period + 1 = 15`, so the Wilder
/// ATR is in warmup at every index and the reversal threshold is the floor,
/// `reversal_min_pct = 0.04`. Hand trace with `min_leg_bars = 3`
/// (`eh`/`el` = running extreme high/low and its index):
///
/// | i | H | L | C | action |
/// |---|---|---|---|---|
/// | 0 | 100 | 98 | 99 | seed `eh = 100@0`, `el = 98@0` |
/// | 1 | 104 | 99 | 103 | `eh = 104@1`; up-check `103 >= 98*1.04 = 101.92` but leg `1 < 3` |
/// | 2 | 108 | 103 | 107 | `eh = 108@2`; up-check passes, leg `2 < 3` |
/// | 3 | 112 | 107 | 111 | `eh = 112@3`; up-check passes, leg `3 >= 3` → **LOW @0 = 98**, dir = up, `eh = 112@3` |
/// | 4 | 111 | 105 | 106 | down-check `106 <= 112*0.96 = 107.52` but leg `4-3 = 1 < 3` |
/// | 5 | 107 | 100 | 101 | down-check passes, leg `2 < 3` |
/// | 6 | 103 | 98 | 99 | down-check passes, leg `3 >= 3` → **HIGH @3 = 112**, dir = down, `el = 98@6` |
/// | 7 | 101 | 95 | 96 | `el = 95@7`; up-check `96 >= 95*1.04 = 98.8` fails |
/// | 8 | 99 | 94 | 98 | `el = 94@8`; up-check `98 >= 94*1.04 = 97.76` passes, leg `0 < 3` |
/// | 9 | 103 | 97 | 102 | up-check passes, leg `1 < 3` |
/// | 10 | 107 | 101 | 106 | up-check passes, leg `2 < 3` |
/// | 11 | 110 | 105 | 109 | up-check passes, leg `3 >= 3` → **LOW @8 = 94**, dir = up, `eh = 110@11` |
///
/// The `eh = 110@11` leg is still open when the series ends, so bar 11 is **not**
/// a pivot.
fn zigzag_series() -> Vec<Bar> {
    vec![
        bar(0, 99, 100, 98, 99, 100),
        bar(1, 100, 104, 99, 103, 200),
        bar(2, 104, 108, 103, 107, 300),
        bar(3, 107, 112, 107, 111, 1_000),
        bar(4, 111, 111, 105, 106, 500),
        bar(5, 106, 107, 100, 101, 600),
        bar(6, 101, 103, 98, 99, 700),
        bar(7, 99, 101, 95, 96, 800),
        bar(8, 96, 99, 94, 98, 900),
        bar(9, 98, 103, 97, 102, 1_000),
        bar(10, 102, 107, 101, 106, 1_100),
        bar(11, 106, 110, 105, 109, 1_200),
    ]
}

/// Volumes parallel to [`zigzag_series`].
fn zigzag_volumes() -> Vec<i64> {
    vec![
        100, 200, 300, 1_000, 500, 600, 700, 800, 900, 1_000, 1_100, 1_200,
    ]
}

/// Five bars with integer true ranges `[6, 4, 7, 5]`, reused from the indicator
/// golden so the ATR branch of the threshold is hand-checkable.
fn five_bars() -> Vec<Bar> {
    vec![
        bar(0, 99, 102, 98, 100, 10),
        bar(1, 100, 105, 99, 104, 20),
        bar(2, 104, 107, 103, 106, 30),
        bar(3, 106, 108, 101, 102, 40),
        bar(4, 102, 104, 99, 103, 50),
    ]
}

// ------------------------------------------------------- reversal threshold

/// `params.atr_period = 2` over [`five_bars`] (TRs `[6, 4, 7, 5]`):
///
/// * `i = 0`: 1 bar, no true range at all → warmup → floor `0.04`.
/// * `i = 1`: 2 bars < `period + 1 = 3` → warmup → floor `0.04`.
/// * `i = 2`: ATR = `(6 + 4) / 2 = 5`, close 106 → `2 * 5 / 106 = 0.09433…`.
/// * `i = 3`: ATR = `(5 * 1 + 7) / 2 = 6`, close 102 → `2 * 6 / 102 = 0.11764…`.
/// * `i = 4`: ATR = `(6 * 1 + 5) / 2 = 5.5`, close 103 → `2 * 5.5 / 103 = 0.10679…`.
#[test]
fn reversal_threshold_falls_back_to_the_floor_only_during_atr_warmup() {
    let bars = five_bars();
    let params = SwingParams {
        atr_period: 2,
        ..SwingParams::default()
    };
    let at = |i: usize| reversal_threshold(&bars, i, &params).expect("in range");

    assert_eq!(at(0), 0.04);
    assert_eq!(at(1), 0.04);
    assert!((at(2) - 10.0 / 106.0).abs() < EPS, "got {}", at(2));
    assert!((at(3) - 12.0 / 102.0).abs() < EPS, "got {}", at(3));
    assert!((at(4) - 11.0 / 103.0).abs() < EPS, "got {}", at(4));
}

/// With the default 14-period ATR the 12-bar fixture never leaves warmup, so the
/// threshold is the floor at every index — the premise of the hand trace.
#[test]
fn reversal_threshold_is_the_floor_across_the_whole_zigzag_fixture() {
    let bars = zigzag_series();
    let params = SwingParams::default();
    for i in 0..bars.len() {
        assert_eq!(
            reversal_threshold(&bars, i, &params).expect("in range"),
            0.04,
            "index {i}"
        );
    }
}

#[test]
fn reversal_threshold_refuses_an_index_past_the_series_and_a_nan_parameter() {
    let bars = five_bars();
    assert!(matches!(
        reversal_threshold(&bars, 5, &SwingParams::default()),
        Err(KernelError::InvalidParameter { name: "index", .. })
    ));
    assert!(matches!(
        reversal_threshold(&[], 0, &SwingParams::default()),
        Err(KernelError::InvalidParameter { name: "index", .. })
    ));
    let nan = SwingParams {
        reversal_min_pct: f64::NAN,
        ..SwingParams::default()
    };
    assert!(matches!(
        reversal_threshold(&bars, 0, &nan),
        Err(KernelError::InvalidParameter {
            name: "reversal_min_pct",
            ..
        })
    ));
    let bad_mult = SwingParams {
        reversal_atr_mult: f64::INFINITY,
        ..SwingParams::default()
    };
    assert!(matches!(
        reversal_threshold(&bars, 0, &bad_mult),
        Err(KernelError::InvalidParameter {
            name: "reversal_atr_mult",
            ..
        })
    ));
}

#[test]
fn reversal_threshold_refuses_a_zero_atr_period() {
    let zero = SwingParams {
        atr_period: 0,
        ..SwingParams::default()
    };
    assert!(matches!(
        reversal_threshold(&five_bars(), 4, &zero),
        Err(KernelError::InvalidWindow)
    ));
}

// ------------------------------------------------------------ detect swings

#[test]
fn detect_swings_matches_the_hand_traced_zigzag() {
    let bars = zigzag_series();
    let swings = detect_swings(&bars, &SwingParams::default(), None).expect("well formed");

    let shape: Vec<(usize, SwingKind, i64)> = swings
        .iter()
        .map(|s| (s.idx, s.kind, s.price.raw()))
        .collect();
    assert_eq!(
        shape,
        vec![
            (0, SwingKind::Low, 98),
            (3, SwingKind::High, 112),
            (8, SwingKind::Low, 94),
        ]
    );
    assert!(swings.iter().all(|s| s.vol_strength.is_none()));
    assert_eq!(swings[0].price.scale(), 0);
}

/// Causality: the leg that is still open when the series ends is not a pivot,
/// and nothing beyond the last confirmed pivot leaks into the output.
#[test]
fn detect_swings_never_exposes_the_trailing_active_leg() {
    let bars = zigzag_series();
    let swings = detect_swings(&bars, &SwingParams::default(), None).expect("well formed");
    let last = bars.len() - 1;
    assert!(
        swings.iter().all(|s| s.idx < last),
        "the open leg at bar {last} must not be reported"
    );

    // A prefix ending before a confirmation produces strictly fewer pivots: the
    // detector cannot borrow the bar that confirms it.
    let before_confirmation =
        detect_swings(&bars[..3], &SwingParams::default(), None).expect("well formed");
    assert!(before_confirmation.is_empty());
    let at_confirmation =
        detect_swings(&bars[..4], &SwingParams::default(), None).expect("well formed");
    assert_eq!(at_confirmation.len(), 1);
    assert_eq!(at_confirmation[0].idx, 0);
}

/// `min_leg_bars` is a hard boundary, not a preference: raising it to 4 delays
/// the first confirmation to bar 4 and therefore picks a *different* swing high
/// (bar 4 at 111 instead of bar 3 at 112).
#[test]
fn detect_swings_min_leg_bars_boundary_changes_which_pivot_is_confirmed() {
    let bars = zigzag_series();
    let longer = SwingParams {
        min_leg_bars: 4,
        ..SwingParams::default()
    };
    let swings = detect_swings(&bars, &longer, None).expect("well formed");
    let shape: Vec<(usize, SwingKind, i64)> = swings
        .iter()
        .map(|s| (s.idx, s.kind, s.price.raw()))
        .collect();
    assert_eq!(
        shape,
        vec![(0, SwingKind::Low, 98), (4, SwingKind::High, 111)]
    );
}

/// Pivot volume over the mean of the trailing 20, exclusive of the pivot:
///
/// * pivot @0 — no trailing window at all → `None` (never `0.0`);
/// * pivot @3 — `mean(100, 200, 300) = 200`, `1000 / 200 = 5.0`;
/// * pivot @8 — `mean(100, 200, 300, 1000, 500, 600, 700, 800) = 4200 / 8 = 525`,
///   `900 / 525 = 12/7 = 1.714…`.
#[test]
fn detect_swings_reports_pivot_volume_strength_when_volumes_are_supplied() {
    let bars = zigzag_series();
    let volumes = zigzag_volumes();
    let swings =
        detect_swings(&bars, &SwingParams::default(), Some(&volumes)).expect("well formed");

    assert_eq!(swings[0].vol_strength, None);
    assert_eq!(swings[1].vol_strength, Some(5.0));
    let third = swings[2].vol_strength.expect("trailing window exists");
    assert!((third - 12.0 / 7.0).abs() < EPS, "got {third}");
}

/// A volume slice shorter than the bar series yields `None` strengths, not a
/// panic and not a fabricated `0.0`.
#[test]
fn detect_swings_tolerates_a_short_volume_slice_without_inventing_strength() {
    let bars = zigzag_series();
    let short = [100_i64, 200];
    let swings = detect_swings(&bars, &SwingParams::default(), Some(&short)).expect("well formed");
    assert_eq!(swings.len(), 3);
    assert!(swings.iter().all(|s| s.vol_strength.is_none()));
}

#[test]
fn detect_swings_returns_nothing_for_a_degenerate_series() {
    let params = SwingParams::default();
    assert!(
        detect_swings(&[], &params, None)
            .expect("well formed")
            .is_empty()
    );
    assert!(
        detect_swings(&zigzag_series()[..1], &params, None)
            .expect("well formed")
            .is_empty()
    );
    // A perfectly flat series never crosses a 4% reversal.
    let flat: Vec<Bar> = (0..12).map(|i| bar(i, 100, 100, 100, 100, 7)).collect();
    assert!(
        detect_swings(&flat, &params, None)
            .expect("well formed")
            .is_empty()
    );
}

#[test]
fn detect_swings_refuses_a_mixed_scale_or_unordered_series() {
    let params = SwingParams::default();
    let mut mixed = zigzag_series();
    mixed[5] = Bar::new(
        5 * DAY_NS,
        p2(10_600),
        p2(10_700),
        p2(10_000),
        p2(10_100),
        600,
    )
    .expect("valid bar at scale 2");
    assert!(matches!(
        detect_swings(&mixed, &params, None),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));

    let mut duplicated = zigzag_series();
    duplicated[4] = bar(3, 111, 111, 105, 106, 500); // duplicate timestamp
    assert!(matches!(
        detect_swings(&duplicated, &params, None),
        Err(KernelError::UnorderedBars(4))
    ));
}

/// Repeat calls are pure: same input, same output, input untouched.
#[test]
fn detect_swings_is_deterministic_across_repeated_calls() {
    let bars = zigzag_series();
    let params = SwingParams::default();
    let first = detect_swings(&bars, &params, None).expect("well formed");
    let second = detect_swings(&bars, &params, None).expect("well formed");
    assert_eq!(first, second);
    assert_eq!(bars, zigzag_series());
}

// ------------------------------------------------------ nearest swing levels

/// Confirmed pivots are LOW 98 @0, HIGH 112 @3, LOW 94 @8. The comparison is
/// strict on both sides, so a price sitting exactly on a pivot skips it.
#[test]
fn nearest_swing_levels_brackets_the_price_strictly() {
    let bars = zigzag_series();
    assert_eq!(
        nearest_swing_levels(&bars, p(100)).expect("well formed"),
        (Some(p(98)), Some(p(112)))
    );
    // 98 is a pivot itself: the strict `<` skips it and falls through to 94.
    assert_eq!(
        nearest_swing_levels(&bars, p(98)).expect("well formed"),
        (Some(p(94)), Some(p(112)))
    );
    // Above every high / below every low, the missing side stays `None`.
    assert_eq!(
        nearest_swing_levels(&bars, p(200)).expect("well formed"),
        (Some(p(98)), None)
    );
    assert_eq!(
        nearest_swing_levels(&bars, p(50)).expect("well formed"),
        (None, Some(p(112)))
    );
    assert_eq!(
        nearest_swing_levels(&[], p(100)).expect("well formed"),
        (None, None)
    );
}

#[test]
fn nearest_swing_levels_refuses_a_price_from_another_grid() {
    assert!(matches!(
        nearest_swing_levels(&zigzag_series(), p2(10_000)),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// ------------------------------------------------------- contraction depths

/// HIGH 112 → following LOW 94: `(112 - 94) / 112 = 18/112 = 0.16071…`.
/// The leading LOW→HIGH pair is not a contraction and contributes nothing.
#[test]
fn contraction_depths_measure_high_to_following_low_only() {
    let swings =
        detect_swings(&zigzag_series(), &SwingParams::default(), None).expect("well formed");
    let depths = contraction_depths(&swings);
    assert_eq!(depths.len(), 1);
    assert!((depths[0] - 18.0 / 112.0).abs() < EPS, "got {}", depths[0]);
}

#[test]
fn contraction_depths_skip_pairs_that_are_not_a_pullback() {
    let high = |idx, raw| Swing {
        idx,
        kind: SwingKind::High,
        price: p(raw),
        vol_strength: None,
    };
    let low = |idx, raw| Swing {
        idx,
        kind: SwingKind::Low,
        price: p(raw),
        vol_strength: None,
    };

    assert!(contraction_depths(&[]).is_empty());
    assert!(contraction_depths(&[high(0, 110)]).is_empty());
    // HIGH → HIGH and LOW → HIGH are not pullbacks.
    assert!(contraction_depths(&[high(0, 110), high(1, 120)]).is_empty());
    assert!(contraction_depths(&[low(0, 90), high(1, 120)]).is_empty());
    // A non-positive high has no depth to express, so it is skipped, not `0.0`.
    assert!(contraction_depths(&[high(0, 0), low(1, -1)]).is_empty());
    // Two consecutive contractions are both reported, in chronological order.
    let depths = contraction_depths(&[high(0, 100), low(1, 90), high(2, 100), low(3, 95)]);
    assert_eq!(depths.len(), 2);
    assert!((depths[0] - 0.1).abs() < EPS);
    assert!((depths[1] - 0.05).abs() < EPS);
}

// --------------------------------------------------------------- clustering

/// First-value anchoring blocks transitive drift: `A~B` and `B~C` are both within
/// `tol`, but `A~C` is not, so `C` starts a new zone instead of chaining into one
/// band wider than `tol`.
#[test]
fn cluster_levels_anchor_on_the_first_value_not_the_running_maximum() {
    let drifting = [100.0, 100.4, 100.8];
    assert_eq!(
        cluster_levels(&drifting, 0.5, |v| *v),
        vec![vec![100.0, 100.4], vec![100.8]]
    );
    // Every emitted zone spans at most `tol`.
    for zone in cluster_levels(&drifting, 0.5, |v| *v) {
        let (lo, hi) = (zone[0], zone[zone.len() - 1]);
        assert!(hi - lo <= 0.5);
    }
}

#[test]
fn cluster_levels_group_adjacent_levels_and_keep_input_order() {
    let values = [10.0, 10.2, 12.0, 12.1, 12.2];
    assert_eq!(
        cluster_levels(&values, 0.5, |v| *v),
        vec![vec![10.0, 10.2], vec![12.0, 12.1, 12.2]]
    );
    assert_eq!(cluster_levels(&[7.0], 0.5, |v| *v), vec![vec![7.0]]);
    assert!(cluster_levels::<f64, _>(&[], 0.5, |v| *v).is_empty());
}

/// `tol = 0` keeps only exact duplicates together — the tolerance is used as
/// given, never widened.
#[test]
fn cluster_levels_with_zero_tolerance_group_only_exact_duplicates() {
    let values = [1.0, 1.0, 2.0];
    assert_eq!(
        cluster_levels(&values, 0.0, |v| *v),
        vec![vec![1.0, 1.0], vec![2.0]]
    );
}

/// The key extractor carries the consumer's own payload through untouched, so
/// tied prices from different sources stay in one zone.
#[test]
fn cluster_levels_cluster_by_key_and_preserve_the_payload() {
    let levels = [(10.0, "swing"), (10.0, "vwap"), (12.0, "pivot")];
    assert_eq!(
        cluster_levels(&levels, 0.5, |l| l.0),
        vec![vec![(10.0, "swing"), (10.0, "vwap")], vec![(12.0, "pivot")]]
    );
}

/// A NaN tolerance makes every comparison false, so each level becomes its own
/// cluster. That is visible in the output rather than silently merged.
#[test]
fn cluster_levels_with_a_nan_tolerance_merge_nothing() {
    let values = [1.0, 1.1, 1.2];
    assert_eq!(
        cluster_levels(&values, f64::NAN, |v| *v),
        vec![vec![1.0], vec![1.1], vec![1.2]]
    );
}

// --------------------------------------- incremental ATR equivalence (S8 B)

/// Fixed-seed LCG + SplitMix64 finalizer — the same deterministic fixture family
/// as `examples/kernel_bench.rs`. A reproducible generator, not a source of
/// statistical randomness.
struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 29;
        x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        x ^ (x >> 32)
    }

    fn below(&mut self, n: u64) -> i64 {
        (self.next_u64() % n) as i64
    }
}

/// `n` daily bars from a +-2%/bar integer random walk at scale 0, long enough to
/// leave the 14-period ATR warmup and volatile enough to confirm many pivots.
fn walk_bars(n: usize) -> Vec<Bar> {
    let mut rng = Lcg(20_260_921);
    let mut prev_close: i64 = 50_000;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let close = (prev_close + prev_close * (rng.below(401) - 200) / 10_000).max(100);
        let open = (prev_close + prev_close * (rng.below(101) - 50) / 10_000).max(100);
        let high = open.max(close) + (prev_close * rng.below(101) / 10_000).max(1);
        let low = (open.min(close) - (prev_close * rng.below(101) / 10_000).max(1)).max(1);
        let volume = 10_000 + rng.below(1_000_000);
        out.push(bar(i as i64, open, high, low, close, volume));
        prev_close = close;
    }
    out
}

/// Leg direction, local to the reference implementation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    Up,
    Down,
}

/// **The reference detector**: the pre-incremental algorithm, kept here verbatim.
///
/// Its threshold at every bar comes from a fresh [`reversal_threshold`] call,
/// which re-runs `wilder_atr(&bars[..=index], ...)` from scratch — the quadratic
/// path the shipped [`detect_swings`] replaced with one forward pass. Everything
/// else (extreme tracking, confirmation order, the `continue` after a HIGH, the
/// trailing-20 volume strength) is a transcription of that original.
///
/// Keeping it in the test, rather than trusting a recorded output, is what makes
/// the equivalence assertion re-derivable: it compares two independent
/// computations of the same contract over the same bars.
fn reference_swings(bars: &[Bar], params: &SwingParams, volumes: Option<&[i64]>) -> Vec<Swing> {
    if bars.len() < 2 {
        return Vec::new();
    }
    let mut swings: Vec<Swing> = Vec::new();
    let mut direction: Option<Dir> = None;
    let (mut extreme_high, mut extreme_high_index) = (bars[0].high(), 0usize);
    let (mut extreme_low, mut extreme_low_index) = (bars[0].low(), 0usize);

    for (index, b) in bars.iter().enumerate().skip(1) {
        let threshold = reversal_threshold(bars, index, params).expect("index is in range");

        if direction != Some(Dir::Down) && b.high().raw() >= extreme_high.raw() {
            extreme_high = b.high();
            extreme_high_index = index;
        }
        if direction != Some(Dir::Up) && b.low().raw() <= extreme_low.raw() {
            extreme_low = b.low();
            extreme_low_index = index;
        }

        let close = to_f64(b.close());
        if direction != Some(Dir::Down)
            && close <= to_f64(extreme_high) * (1.0 - threshold)
            && index.saturating_sub(extreme_high_index) >= params.min_leg_bars
        {
            swings.push(Swing {
                idx: extreme_high_index,
                kind: SwingKind::High,
                price: extreme_high,
                vol_strength: volumes.and_then(|v| reference_vol_strength(v, extreme_high_index)),
            });
            direction = Some(Dir::Down);
            extreme_low = b.low();
            extreme_low_index = index;
            continue;
        }
        if direction != Some(Dir::Up)
            && close >= to_f64(extreme_low) * (1.0 + threshold)
            && index.saturating_sub(extreme_low_index) >= params.min_leg_bars
        {
            swings.push(Swing {
                idx: extreme_low_index,
                kind: SwingKind::Low,
                price: extreme_low,
                vol_strength: volumes.and_then(|v| reference_vol_strength(v, extreme_low_index)),
            });
            direction = Some(Dir::Up);
            extreme_high = b.high();
            extreme_high_index = index;
        }
    }
    swings
}

/// Pivot volume over the trailing-20 mean, exclusive of the pivot — the
/// reference transcription of the detector's own helper.
fn reference_vol_strength(volumes: &[i64], index: usize) -> Option<f64> {
    let pivot = *volumes.get(index)?;
    let window = volumes.get(index.saturating_sub(20)..index)?;
    if window.is_empty() {
        return None;
    }
    let mut total: i64 = 0;
    for v in window {
        total = total.checked_add(*v)?;
    }
    let mean = total as f64 / window.len() as f64;
    if mean <= 0.0 {
        return None;
    }
    Some(pivot as f64 / mean)
}

/// Asserts pivot-for-pivot identity, with `vol_strength` compared on its raw bit
/// pattern: a one-ULP drift in the threshold would be a parity failure, so the
/// comparison must not tolerate one.
fn assert_same_swings(got: &[Swing], want: &[Swing], label: &str) {
    assert_eq!(got.len(), want.len(), "{label}: pivot count");
    for (i, (g, w)) in got.iter().zip(want.iter()).enumerate() {
        assert_eq!(g.idx, w.idx, "{label}: pivot {i} index");
        assert_eq!(g.kind, w.kind, "{label}: pivot {i} kind");
        assert_eq!(g.price, w.price, "{label}: pivot {i} price");
        assert_eq!(
            g.vol_strength.map(f64::to_bits),
            w.vol_strength.map(f64::to_bits),
            "{label}: pivot {i} vol_strength"
        );
    }
}

/// The incremental-ATR detector and the per-bar-ATR reference must agree exactly
/// on a 500-bar walk, across parameter sets that exercise a short, the default
/// and a long ATR period, a raised `min_leg_bars`, and a zero floor that leaves
/// the threshold entirely ATR-driven.
#[test]
fn detect_swings_equals_the_per_bar_atr_reference_on_a_500_bar_walk() {
    let bars = walk_bars(500);
    let volumes: Vec<i64> = bars.iter().map(Bar::volume).collect();
    let cases = [
        SwingParams::default(),
        SwingParams {
            atr_period: 2,
            ..SwingParams::default()
        },
        SwingParams {
            atr_period: 20,
            reversal_min_pct: 0.01,
            ..SwingParams::default()
        },
        SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.0,
            reversal_atr_mult: 3.0,
            min_leg_bars: 5,
        },
    ];

    for params in cases {
        let label = format!("{params:?}");
        let got = detect_swings(&bars, &params, Some(&volumes)).expect("well formed");
        let want = reference_swings(&bars, &params, Some(&volumes));
        assert_same_swings(&got, &want, &label);
        // The fixture must actually confirm pivots, or the comparison above would
        // be two empty lists agreeing with each other.
        assert!(got.len() >= 5, "{label}: only {} pivots", got.len());
        assert!(
            got.iter().any(|s| s.vol_strength.is_some()),
            "{label}: no pivot carried a volume strength"
        );
    }

    // The same equivalence without volumes, so the `None` strength path is covered.
    let params = SwingParams::default();
    assert_same_swings(
        &detect_swings(&bars, &params, None).expect("well formed"),
        &reference_swings(&bars, &params, None),
        "default/no-volumes",
    );
}

/// The walk is long enough that the ATR branch of the threshold is live: with a
/// zero floor the post-warmup threshold is purely `mult * ATR / close`, so a
/// strictly positive value proves the incremental ATR fed it.
#[test]
fn the_500_bar_walk_leaves_atr_warmup() {
    let bars = walk_bars(500);
    let atr_only = SwingParams {
        reversal_min_pct: 0.0,
        ..SwingParams::default()
    };
    assert_eq!(
        reversal_threshold(&bars, 13, &atr_only).expect("in range"),
        0.0
    );
    assert!(reversal_threshold(&bars, 14, &atr_only).expect("in range") > 0.0);
    assert!(reversal_threshold(&bars, 499, &atr_only).expect("in range") > 0.0);
}

/// The hand-traced 12-bar fixture must also come out of both paths identically —
/// the small case where every threshold is the warmup floor.
#[test]
fn detect_swings_equals_the_reference_on_the_hand_traced_fixture() {
    let bars = zigzag_series();
    let volumes = zigzag_volumes();
    for params in [
        SwingParams::default(),
        SwingParams {
            min_leg_bars: 4,
            ..SwingParams::default()
        },
        SwingParams {
            atr_period: 2,
            ..SwingParams::default()
        },
    ] {
        let label = format!("{params:?}");
        assert_same_swings(
            &detect_swings(&bars, &params, Some(&volumes)).expect("well formed"),
            &reference_swings(&bars, &params, Some(&volumes)),
            &label,
        );
    }
}

/// A zero `atr_period` still returns an empty result for a degenerate series
/// (the length gate comes first) and still refuses a real one.
#[test]
fn detect_swings_zero_atr_period_keeps_the_length_gate_first() {
    let zero = SwingParams {
        atr_period: 0,
        ..SwingParams::default()
    };
    assert!(
        detect_swings(&[], &zero, None)
            .expect("well formed")
            .is_empty()
    );
    assert!(
        detect_swings(&zigzag_series()[..1], &zero, None)
            .expect("well formed")
            .is_empty()
    );
    assert!(matches!(
        detect_swings(&zigzag_series(), &zero, None),
        Err(KernelError::InvalidWindow)
    ));
}
