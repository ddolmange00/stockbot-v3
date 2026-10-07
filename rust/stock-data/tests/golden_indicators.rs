//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): daily indicator parity with
//! `stockbot/market_data/indicators/daily_indicators.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — every expected number below is derived in a comment
//!    from the formula, not copied from an implementation;
//! 2. **Python parity** — the same fixtures were run through the Python original
//!    (`.venv/Scripts/python.exe`, 2026-09-20) and produced these exact values;
//! 3. **adversarial** — warmup, degenerate series, mixed scales, overflow and
//!    parameter refusals, each asserting `Ok(None)` (honest-None) or `Err`, never
//!    a substituted `0`.
//!
//! Exact `assert_eq!` is used wherever the arithmetic is exactly representable in
//! binary floating point; an explicit tolerance is used only where the Wilder RMA
//! produces a repeating fraction.

use stock_data::bar::{Bar, to_f64};
use stock_data::error::KernelError;
use stock_data::indicators::{
    AtrValue, avg_volume, bollinger_bands, ema_series, ema_series_values, sma, true_range,
    wilder_atr, wilder_atr_prefixes, wilder_rsi, wilder_rsi_series,
};
use stock_domain::numeric::{Fixed, Price, RoundMode};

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

/// Five daily bars whose true ranges are integers, so the ATR is hand-checkable.
///
/// | i | O | H | L | C | prior close | TR = max(H-L, |H-PC|, |L-PC|) |
/// |---|---|---|---|---|---|---|
/// | 0 | 99 | 102 | 98 | 100 | — | — |
/// | 1 | 100 | 105 | 99 | 104 | 100 | max(6, 5, 1) = **6** |
/// | 2 | 104 | 107 | 103 | 106 | 104 | max(4, 3, 1) = **4** |
/// | 3 | 106 | 108 | 101 | 102 | 106 | max(7, 2, 5) = **7** |
/// | 4 | 102 | 104 | 99 | 103 | 102 | max(5, 2, 3) = **5** |
fn five_bars() -> Vec<Bar> {
    vec![
        bar(0, 99, 102, 98, 100, 10),
        bar(1, 100, 105, 99, 104, 20),
        bar(2, 104, 107, 103, 106, 30),
        bar(3, 106, 108, 101, 102, 40),
        bar(4, 102, 104, 99, 103, 50),
    ]
}

// ---------------------------------------------------------------- true range

/// Exact integer ticks: the true range is arithmetic on the grid, never a float.
#[test]
fn true_range_is_exact_integer_tick_arithmetic() {
    // H-L dominates: max(105-98, |105-100|, |98-100|) = max(7, 5, 2) = 7.
    let inside = bar(0, 100, 105, 98, 104, 1);
    assert_eq!(true_range(p(100), &inside).expect("same scale"), p(7));

    // Gap up — |H - PC| dominates: max(105-104, |105-90|, |104-90|) = 15.
    let gap_up = bar(0, 104, 105, 104, 105, 1);
    assert_eq!(true_range(p(90), &gap_up).expect("same scale"), p(15));

    // Gap down — |L - PC| dominates: max(96-95, |96-120|, |95-120|) = 25.
    let gap_down = bar(0, 95, 96, 95, 96, 1);
    assert_eq!(true_range(p(120), &gap_down).expect("same scale"), p(25));

    // Doji: every leg is zero, so the true range is exactly zero — not "missing".
    let doji = bar(0, 100, 100, 100, 100, 1);
    assert_eq!(true_range(p(100), &doji).expect("same scale"), p(0));
}

#[test]
fn true_range_refuses_a_prior_close_from_another_price_grid() {
    let b = bar(0, 100, 105, 98, 104, 1);
    assert!(matches!(
        true_range(p2(10_000), &b),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// ----------------------------------------------------------------- Wilder ATR

/// Hand calculation over [`five_bars`], TRs = `[6, 4, 7, 5]`.
///
/// * `period = 2`: seed `(6 + 4) / 2 = 5.0`;
///   then `(5.0 * 1 + 7) / 2 = 6.0`; then `(6.0 * 1 + 5) / 2 = **5.5**`.
/// * `period = 3`: seed `(6 + 4 + 7) / 3 = 17/3`;
///   then `(17/3 * 2 + 5) / 3 = (34/3 + 15/3) / 3 = 49/9 = **5.444…**`.
/// * `period = 4`: seed only, `(6 + 4 + 7 + 5) / 4 = 22/4 = **5.5**`.
#[test]
fn wilder_atr_matches_the_hand_calculated_five_bar_fixture() {
    let bars = five_bars();

    let two = wilder_atr(&bars, 2).expect("well formed").expect("warm");
    assert_eq!(two.stat(), 5.5);
    assert_eq!(two.price_scale(), 0);

    let three = wilder_atr(&bars, 3).expect("well formed").expect("warm");
    assert!(
        (three.stat() - 49.0 / 9.0).abs() < EPS,
        "got {}",
        three.stat()
    );

    let four = wilder_atr(&bars, 4).expect("well formed").expect("warm");
    assert_eq!(four.stat(), 5.5);
}

/// Warmup is `Ok(None)` — `MISSING_WARMUP` at the caller, never `0`.
#[test]
fn wilder_atr_is_none_until_period_plus_one_bars_exist() {
    let bars = five_bars();
    // `period` true ranges need `period + 1` bars; 5 bars cannot seed a 5-period ATR.
    assert_eq!(wilder_atr(&bars, 5).expect("well formed"), None);
    assert_eq!(wilder_atr(&bars, 6).expect("well formed"), None);
    // Exactly at the boundary the value exists.
    assert!(wilder_atr(&bars, 4).expect("well formed").is_some());
    assert_eq!(wilder_atr(&bars[..2], 2).expect("well formed"), None);
    assert_eq!(wilder_atr(&[], 1).expect("well formed"), None);
}

/// A flat series has true range 0 throughout. A zero ATR cannot place a stop, so
/// it is `None` rather than a number that would divide by zero at sizing time.
#[test]
fn wilder_atr_refuses_a_degenerate_zero_range_series() {
    let flat: Vec<Bar> = (0..5).map(|i| bar(i, 100, 100, 100, 100, 5)).collect();
    assert_eq!(wilder_atr(&flat, 2).expect("well formed"), None);
}

#[test]
fn wilder_atr_refuses_a_zero_period_and_a_mixed_scale_series() {
    let bars = five_bars();
    assert!(matches!(
        wilder_atr(&bars, 0),
        Err(KernelError::InvalidWindow)
    ));

    let mut mixed = five_bars();
    mixed[2] = Bar::new(
        2 * DAY_NS,
        p2(10_400),
        p2(10_700),
        p2(10_300),
        p2(10_600),
        30,
    )
    .expect("valid bar at scale 2");
    assert!(matches!(
        wilder_atr(&mixed, 2),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

#[test]
fn wilder_atr_refuses_an_unordered_series() {
    let mut backwards = five_bars();
    backwards.swap(1, 2);
    assert!(matches!(
        wilder_atr(&backwards, 2),
        Err(KernelError::UnorderedBars(2))
    ));
}

/// Repeat calls are pure: the same slice yields the same value and the input is
/// untouched (the "duplicate call" case for a stateless kernel).
#[test]
fn wilder_atr_is_deterministic_across_repeated_calls() {
    let bars = five_bars();
    let first = wilder_atr(&bars, 2).expect("well formed");
    let second = wilder_atr(&bars, 2).expect("well formed");
    assert_eq!(first, second);
    assert_eq!(bars, five_bars());
}

// ------------------------------------------------------- ATR -> price delta

/// The statistic becomes a tick delta only on request, with a stated direction.
#[test]
fn atr_becomes_a_price_only_through_an_explicit_rounding_mode() {
    let atr = wilder_atr(&five_bars(), 2)
        .expect("well formed")
        .expect("warm");
    assert_eq!(atr.stat(), 5.5);

    // scale 0: 5.5 ticks -> floor 5, ceil 6, nearest-away-from-zero 6.
    assert_eq!(atr.to_price_delta(RoundMode::Down).expect("in range"), p(5));
    assert_eq!(atr.to_price_delta(RoundMode::Up).expect("in range"), p(6));
    assert_eq!(
        atr.to_price_delta(RoundMode::Nearest).expect("in range"),
        p(6)
    );

    // scale 2: 5.5 * 10^2 = 550 exactly, so every mode agrees.
    let scaled = AtrValue::new(5.5, 2).expect("positive finite");
    for mode in [RoundMode::Down, RoundMode::Up, RoundMode::Nearest] {
        assert_eq!(scaled.to_price_delta(mode).expect("in range"), p2(550));
    }
}

#[test]
fn atr_value_refuses_a_non_finite_or_non_positive_statistic() {
    assert!(matches!(
        AtrValue::new(f64::NAN, 0),
        Err(KernelError::NonFinite("atr"))
    ));
    assert!(matches!(
        AtrValue::new(f64::INFINITY, 0),
        Err(KernelError::NonFinite("atr"))
    ));
    assert!(matches!(
        AtrValue::new(0.0, 0),
        Err(KernelError::InvalidParameter { name: "stat", .. })
    ));
    assert!(matches!(
        AtrValue::new(1.0, 19),
        Err(KernelError::InvalidParameter {
            name: "price_scale",
            ..
        })
    ));
}

#[test]
fn atr_price_delta_refuses_to_saturate_on_overflow() {
    let huge = AtrValue::new(1e30, 0).expect("positive finite");
    assert!(matches!(
        huge.to_price_delta(RoundMode::Nearest),
        Err(KernelError::Overflow)
    ));
    // The scale, not just the statistic, can push it out of range: 1e17 * 10^3.
    let scaled = AtrValue::new(1e17, 3).expect("positive finite");
    assert!(matches!(
        scaled.to_price_delta(RoundMode::Down),
        Err(KernelError::Overflow)
    ));
}

// ---------------------------------------------------------------- avg volume

/// Volumes in [`five_bars`] are `10, 20, 30, 40, 50`.
/// `window = 5` -> `150 / 5 = 30`; `window = 3` -> `(30 + 40 + 50) / 3 = 40`.
#[test]
fn avg_volume_is_the_trailing_window_mean() {
    let bars = five_bars();
    assert_eq!(avg_volume(&bars, 5).expect("well formed"), Some(30.0));
    assert_eq!(avg_volume(&bars, 3).expect("well formed"), Some(40.0));
    assert_eq!(avg_volume(&bars, 1).expect("well formed"), Some(50.0));
}

#[test]
fn avg_volume_is_none_on_warmup_and_on_a_zero_baseline() {
    let bars = five_bars();
    assert_eq!(avg_volume(&bars, 6).expect("well formed"), None);

    // A zero mean is not a denominator; it is `None`, never `0.0`.
    let silent: Vec<Bar> = (0..3).map(|i| bar(i, 100, 101, 99, 100, 0)).collect();
    assert_eq!(avg_volume(&silent, 3).expect("well formed"), None);
}

#[test]
fn avg_volume_refuses_a_zero_window_and_a_mixed_scale_series() {
    let bars = five_bars();
    assert!(matches!(
        avg_volume(&bars, 0),
        Err(KernelError::InvalidWindow)
    ));

    let mut mixed = five_bars();
    mixed[4] = Bar::new(
        4 * DAY_NS,
        p2(10_200),
        p2(10_400),
        p2(9_900),
        p2(10_300),
        50,
    )
    .expect("valid bar at scale 2");
    assert!(matches!(
        avg_volume(&mixed, 2),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// --------------------------------------------------------------- Wilder RSI

/// Hand calculation, `closes = [100, 102, 101, 103]`, `period = 2`:
///
/// deltas `+2, -1, +2` -> gains `[2, 0, 2]`, losses `[0, 1, 0]`.
/// Seed: `avg_gain = (2 + 0) / 2 = 1.0`, `avg_loss = (0 + 1) / 2 = 0.5`.
/// Step (g = 2, l = 0): `avg_gain = (1.0 * 1 + 2) / 2 = 1.5`,
/// `avg_loss = (0.5 * 1 + 0) / 2 = 0.25`.
/// `RS = 1.5 / 0.25 = 6` -> `RSI = 100 - 100 / 7 = 85.714…`.
#[test]
fn wilder_rsi_matches_the_hand_calculated_fixture() {
    let closes = [p(100), p(102), p(101), p(103)];
    let rsi = wilder_rsi(&closes, 2).expect("well formed").expect("warm");
    assert!((rsi - (100.0 - 100.0 / 7.0)).abs() < EPS, "got {rsi}");
}

/// The bounds are real, not fabricated: an unbroken up-run has no average loss
/// (100), a flat run has neither gain nor loss (50), a pure down-run is 0.
#[test]
fn wilder_rsi_hits_its_real_bounds() {
    assert_eq!(
        wilder_rsi(&[p(100), p(101), p(102)], 2).expect("well formed"),
        Some(100.0)
    );
    assert_eq!(
        wilder_rsi(&[p(100), p(100), p(100)], 2).expect("well formed"),
        Some(50.0)
    );
    assert_eq!(
        wilder_rsi(&[p(100), p(99), p(98)], 2).expect("well formed"),
        Some(0.0)
    );
}

#[test]
fn wilder_rsi_is_none_until_period_plus_one_closes_exist() {
    assert_eq!(wilder_rsi(&[p(100), p(101)], 2).expect("well formed"), None);
    assert_eq!(wilder_rsi(&[], 1).expect("well formed"), None);
    assert!(
        wilder_rsi(&[p(100), p(101), p(102)], 2)
            .expect("well formed")
            .is_some()
    );
}

#[test]
fn wilder_rsi_refuses_a_zero_period_and_mixed_scale_closes() {
    assert!(matches!(
        wilder_rsi(&[p(100), p(101), p(102)], 0),
        Err(KernelError::InvalidWindow)
    ));
    assert!(matches!(
        wilder_rsi(&[p(100), p2(10_100), p(102)], 2),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// ---------------------------------------------------------------------- SMA

/// `[100, 101, 102, 103, 104]`: `window = 5` -> `510 / 5 = 102`;
/// `window = 2` -> `(103 + 104) / 2 = 103.5`.
#[test]
fn sma_is_the_trailing_window_mean() {
    let closes = [p(100), p(101), p(102), p(103), p(104)];
    assert_eq!(sma(&closes, 5).expect("well formed"), Some(102.0));
    assert_eq!(sma(&closes, 2).expect("well formed"), Some(103.5));

    // Scale 2: 100.50 and 101.50 average to exactly 101.00.
    assert_eq!(
        sma(&[p2(10_050), p2(10_150)], 2).expect("well formed"),
        Some(101.0)
    );
}

#[test]
fn sma_is_none_on_warmup_and_on_a_non_positive_mean() {
    let closes = [p(100), p(101)];
    assert_eq!(sma(&closes, 5).expect("well formed"), None);
    assert_eq!(sma(&[], 1).expect("well formed"), None);
    // A price average must be a real positive price.
    assert_eq!(sma(&[p(0), p(0)], 2).expect("well formed"), None);
}

#[test]
fn sma_refuses_a_zero_window_and_mixed_scale_closes() {
    assert!(matches!(
        sma(&[p(100), p(101)], 0),
        Err(KernelError::InvalidWindow)
    ));
    assert!(matches!(
        sma(&[p(100), p2(10_100)], 2),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// --------------------------------------------------------- Bollinger Bands

/// Hand calculation, `closes = [2, 4, 4, 4, 5, 5, 7, 9]`, `window = 8`:
///
/// `mid = 40 / 8 = 5`. Population variance (n divisor):
/// `(9 + 1 + 1 + 1 + 0 + 0 + 4 + 16) / 8 = 32 / 8 = 4`, so `std = 2`.
/// `num_std = 2` -> `(5 - 4, 5, 5 + 4) = (1, 5, 9)`.
#[test]
fn bollinger_bands_match_the_hand_calculated_fixture() {
    let closes = [p(2), p(4), p(4), p(4), p(5), p(5), p(7), p(9)];
    assert_eq!(
        bollinger_bands(&closes, 8, 2.0).expect("well formed"),
        Some((1.0, 5.0, 9.0))
    );
    // Zero width is a legitimate request: all three bands collapse onto the SMA.
    assert_eq!(
        bollinger_bands(&closes, 8, 0.0).expect("well formed"),
        Some((5.0, 5.0, 5.0))
    );
    // A flat window has zero variance, so the bands sit exactly on the mid.
    assert_eq!(
        bollinger_bands(&[p(7), p(7), p(7)], 3, 2.0).expect("well formed"),
        Some((7.0, 7.0, 7.0))
    );
}

#[test]
fn bollinger_bands_are_none_on_warmup() {
    let closes = [p(2), p(4), p(4), p(4), p(5), p(5), p(7), p(9)];
    assert_eq!(bollinger_bands(&closes, 9, 2.0).expect("well formed"), None);
    assert_eq!(bollinger_bands(&[], 1, 2.0).expect("well formed"), None);
}

#[test]
fn bollinger_bands_refuse_a_bad_window_or_width() {
    let closes = [p(2), p(4), p(4), p(4)];
    assert!(matches!(
        bollinger_bands(&closes, 0, 2.0),
        Err(KernelError::InvalidWindow)
    ));
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                bollinger_bands(&closes, 4, bad),
                Err(KernelError::InvalidParameter {
                    name: "num_std",
                    ..
                })
            ),
            "num_std {bad} should be refused"
        );
    }
    assert!(matches!(
        bollinger_bands(&[p(2), p2(400)], 2, 2.0),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// ------------------------------------------------------------- prefix ATR

/// Fixed-seed LCG + SplitMix64 finalizer — the same deterministic fixture family
/// as `examples/kernel_bench.rs`. It is a reproducible generator, not a source of
/// statistical randomness: same seed, same bars, every run and every machine.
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

    /// Value in `0..n`; the modulo bias is irrelevant for a fixture.
    fn below(&mut self, n: u64) -> i64 {
        (self.next_u64() % n) as i64
    }
}

/// `n` daily bars from a +-2%/bar integer random walk at scale 0, strictly
/// ascending in time and satisfying the [`Bar`] invariants by construction.
///
/// Every bar has `high > low` by at least one tick, so no true range is zero and
/// the Wilder ATR stays strictly positive past warmup — the equivalence below
/// therefore compares real values, not a run of honest-`None`.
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

/// Raw bit pattern of the statistic plus its scale — equality here is
/// bit-identity, not "close enough": a one-ULP drift would change a threshold
/// comparison downstream and is a parity failure, not a rounding detail.
fn bits(v: Option<AtrValue>) -> Option<(u64, u8)> {
    v.map(|a| (a.stat().to_bits(), a.price_scale()))
}

/// The forward pass must reproduce `wilder_atr(&bars[..=i])` at every index, to
/// the bit, for a short, a default and a long period.
#[test]
fn wilder_atr_prefixes_are_bit_identical_to_the_per_prefix_calls() {
    let bars = walk_bars(500);
    for period in [2usize, 14, 20] {
        let prefixes = wilder_atr_prefixes(&bars, period).expect("valid fixture series");
        assert_eq!(prefixes.len(), bars.len(), "period {period}");

        let mut computed = 0usize;
        for (i, prefix) in prefixes.iter().enumerate() {
            let reference = wilder_atr(&bars[..=i], period).expect("valid fixture prefix");
            assert_eq!(bits(*prefix), bits(reference), "period {period}, index {i}");
            if reference.is_some() {
                computed += 1;
            }
        }
        // Warmup is exactly `period` indices and every later bar yields a real
        // ATR, so the comparison above was not a run of `None == None`.
        assert!(
            prefixes[..period].iter().all(Option::is_none),
            "period {period}: indices below the warmup gate must be None"
        );
        assert_eq!(computed, bars.len() - period, "period {period}");
    }
}

/// The recurrence is carried, not restarted: each step is the previous *reported*
/// value fed through `(atr * (period - 1) + tr) / period`, bit for bit.
#[test]
fn wilder_atr_prefixes_advance_by_exactly_one_wilder_step() {
    let bars = walk_bars(120);
    let period = 14usize;
    let prefixes = wilder_atr_prefixes(&bars, period).expect("valid fixture series");
    let divisor = period as f64;

    for i in period + 1..bars.len() {
        let prev = prefixes[i - 1].expect("past warmup").stat();
        let tr = to_f64(true_range(bars[i - 1].close(), &bars[i]).expect("same scale"));
        let expected = (prev * (divisor - 1.0) + tr) / divisor;
        assert_eq!(
            prefixes[i].expect("past warmup").stat().to_bits(),
            expected.to_bits(),
            "index {i}"
        );
    }
}

/// The prefix pass refuses exactly what [`wilder_atr`] refuses, and answers
/// honest-`None` — never `0` — wherever the single-shot call does.
#[test]
fn wilder_atr_prefixes_refuse_and_warm_up_like_wilder_atr() {
    let bars = five_bars();

    assert!(matches!(
        wilder_atr_prefixes(&bars, 0),
        Err(KernelError::InvalidWindow)
    ));
    assert_eq!(wilder_atr(&bars, 0), Err(KernelError::InvalidWindow));

    // Empty series: an empty answer, matching `wilder_atr`'s `Ok(None)` for every
    // (non-existent) index.
    assert_eq!(
        wilder_atr_prefixes(&[], 14).expect("empty is well formed"),
        vec![]
    );

    // Shorter than `period + 1` everywhere: all None, no fabricated value.
    let short = wilder_atr_prefixes(&bars, 14).expect("valid series");
    assert_eq!(short, vec![None; 5]);
    assert_eq!(wilder_atr(&bars, 14).expect("valid series"), None);

    // Mixed scale is refused at the series boundary, same variant.
    let mixed = vec![
        bar(0, 99, 102, 98, 100, 10),
        Bar::new(DAY_NS, p2(10_000), p2(10_500), p2(9_900), p2(10_400), 20).expect("valid bar"),
    ];
    assert!(matches!(
        wilder_atr_prefixes(&mixed, 1),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
    assert!(matches!(
        wilder_atr(&mixed, 1),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));

    // Unordered timestamps likewise.
    let unordered = vec![bar(1, 99, 102, 98, 100, 10), bar(1, 100, 105, 99, 104, 20)];
    assert!(matches!(
        wilder_atr_prefixes(&unordered, 1),
        Err(KernelError::UnorderedBars(1))
    ));
}

/// Hand check on [`five_bars`] (true ranges `[6, 4, 7, 5]`, `period = 2`):
/// index 0/1 are warmup, index 2 is the seed `(6 + 4) / 2 = 5`, index 3 is
/// `(5 * 1 + 7) / 2 = 6` and index 4 is `(6 * 1 + 5) / 2 = 5.5`.
#[test]
fn wilder_atr_prefixes_match_the_hand_calculation() {
    let prefixes = wilder_atr_prefixes(&five_bars(), 2).expect("valid series");
    let stats: Vec<Option<f64>> = prefixes.iter().map(|v| v.map(|a| a.stat())).collect();
    assert_eq!(stats, vec![None, None, Some(5.0), Some(6.0), Some(5.5)]);
    assert!(prefixes.iter().flatten().all(|a| a.price_scale() == 0));
}

// ── ema_series ──────────────────────────────────────────────────────────────

#[test]
fn ema_seeds_with_the_first_window_mean_then_smooths() {
    // window 3: seed = (10 + 11 + 12) / 3 = 11 at bar 2, alpha = 2 / 4 = 0.5;
    // bar 3 = 11 + 0.5 * (13 - 11) = 12; bar 4 = 12 + 0.5 * (14 - 12) = 13.
    let closes: Vec<Price> = [10, 11, 12, 13, 14].into_iter().map(p).collect();
    assert_eq!(
        ema_series(&closes, 3).expect("well formed"),
        vec![None, None, Some(11.0), Some(12.0), Some(13.0)]
    );
}

#[test]
fn ema_points_read_only_their_own_prefix() {
    let closes: Vec<Price> = [100, 97, 104, 101, 99, 108, 103, 110]
        .into_iter()
        .map(p)
        .collect();
    let full = ema_series(&closes, 4).expect("well formed");
    for end in 1..=closes.len() {
        assert_eq!(
            ema_series(&closes[..end], 4).expect("well formed"),
            full[..end]
        );
    }
}

#[test]
fn rsi_series_equals_the_single_value_rsi_at_every_bar() {
    // One pass must give exactly what the screens' single-value call gives on each prefix.
    let raw = [
        100, 102, 101, 105, 107, 106, 108, 111, 109, 112, 115, 113, 116, 118, 117, 121, 119, 122,
        125, 124, 120, 118, 121, 126, 130, 129, 127, 131, 135, 133,
    ];
    let closes: Vec<Price> = raw.into_iter().map(p).collect();
    for period in [2, 5, 14] {
        let series = wilder_rsi_series(&closes, period).expect("well formed");
        assert_eq!(series.len(), closes.len());
        for (i, got) in series.iter().enumerate() {
            assert_eq!(
                *got,
                wilder_rsi(&closes[..=i], period).expect("well formed"),
                "period {period} bar {i}"
            );
        }
        assert!(series[..period].iter().all(Option::is_none));
    }
    // Flat and up-only runs hit the same bounds as the single-value function.
    let flat: Vec<Price> = [50; 20].into_iter().map(p).collect();
    assert_eq!(wilder_rsi_series(&flat, 14).expect("flat")[14], Some(50.0));
    assert!(matches!(
        wilder_rsi_series(&flat, 0),
        Err(KernelError::InvalidWindow)
    ));
    assert_eq!(
        wilder_rsi_series(&[], 14).expect("empty"),
        Vec::<Option<f64>>::new()
    );
}

#[test]
fn ema_over_values_equals_ema_over_prices_on_positive_input() {
    // The MACD signal line uses `ema_series_values`; on a price series it must be
    // the very same numbers as `ema_series` (one definition, two input types).
    let closes: Vec<Price> = [100, 97, 104, 101, 99, 108, 103, 110, 107, 112, 115, 111]
        .into_iter()
        .map(p)
        .collect();
    let values: Vec<Option<f64>> = closes.iter().map(|c| Some(to_f64(*c))).collect();
    for window in [1, 3, 4, 9] {
        assert_eq!(
            ema_series_values(&values, window).expect("well formed"),
            ema_series(&closes, window).expect("well formed"),
            "window {window}"
        );
    }
}

#[test]
fn ema_over_values_skips_warmup_and_keeps_negative_values() {
    let values = [None, None, Some(-1.0), Some(1.0), Some(3.0), Some(-3.0)];
    // seed = mean(-1, 1) = 0 at index 3; alpha = 2/3: 0 + 2/3*(3-0) = 2; 2 + 2/3*(-3-2) = -4/3.
    let out = ema_series_values(&values, 2).expect("well formed");
    assert_eq!(out[..3], [None, None, None]);
    assert_eq!(out[3], Some(0.0));
    assert!((out[4].unwrap() - 2.0).abs() < EPS);
    assert!((out[5].unwrap() + 4.0 / 3.0).abs() < EPS);
    assert_eq!(
        ema_series_values(&[Some(1.0)], 2).expect("short"),
        vec![None]
    );
    assert!(matches!(
        ema_series_values(&values, 0),
        Err(KernelError::InvalidWindow)
    ));
}

#[test]
fn ema_is_all_none_on_warmup_and_refuses_bad_input() {
    let closes: Vec<Price> = [10, 11].into_iter().map(p).collect();
    assert_eq!(
        ema_series(&closes, 3).expect("well formed"),
        vec![None, None]
    );
    assert_eq!(
        ema_series(&[], 3).expect("well formed"),
        Vec::<Option<f64>>::new()
    );
    assert!(matches!(
        ema_series(&closes, 0),
        Err(KernelError::InvalidWindow)
    ));
    assert!(matches!(
        ema_series(&[p(100), p2(10_100)], 2),
        Err(KernelError::MixedScale { .. })
    ));
}
