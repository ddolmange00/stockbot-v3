//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): residual / dynamic momentum and
//! market-risk parity with `stockbot/market_data/factor_momentum.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — the 5-point OLS, the micro residual-momentum
//!    fixture, the market-risk regression and the annualised standard deviation
//!    are each worked out in a comment from the inputs, not copied from an
//!    implementation;
//! 2. **Python parity** — every fixture here was run through the Python original
//!    with `.venv/Scripts/python.exe` (2026-09-20) and produced these exact
//!    floats, ratings and flags. The float literals are Python `repr` output,
//!    which round-trips, so the assertions are exact `assert_eq!` rather than
//!    tolerance comparisons: both sides run the same operations in the same
//!    order over the same doubles;
//! 3. **adversarial** — non-positive closes (a `NaN` return in place), a
//!    degenerate regressor, a flat cross-section, sample floors at ±1 on either
//!    side, mixed price scales, duplicate symbols, and the banker's-rounding
//!    percentile boundary where Python's `round` differs from `f64::round`.
//!
//! The shared fixture is a linear congruential generator reproduced identically
//! on both sides (`x = (x·1103515245 + 12345) mod 2^31`, close raw
//! `30000 + x mod 20000` at scale 2), so the Python floats and the Rust
//! [`Price`]s are the same numbers rather than a transcription of a chart.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::error::KernelError;
use stock_data::factor::{
    DOWN_DAYS_MIN_PRIOR, DatedCloses, DynamicMomentumParams, MARKET_RISK_MIN_OBS,
    MARKET_RISK_WINDOW_DAYS, ResidualMomentumParams, SymbolCloses, TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER, TAG_DYNAMIC_MOMENTUM_LAGGARD, TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD, TAG_RESIDUAL_MOMENTUM_LEADER, annualized_std,
    compute_dynamic_momentum_map, compute_dynamic_momentum_value, compute_market_risk,
    compute_residual_momentum_map, compute_residual_momentum_value, date_align, ols_alpha_beta,
    pct_changes, percentile_rank, rolling_beta,
};
use stock_domain::numeric::Price;

// ───────────────────────────────── fixtures ──────────────────────────────────

/// A close at scale 2 (`raw / 100`), the scale the Python fixture divides by.
fn p(raw: i64) -> Price {
    Price::new(raw, 2).expect("scale 2 is inside MAX_SCALE")
}

/// Whole-currency closes as scale-2 prices: `100.0` → raw `10_000`.
fn whole(units: &[i64]) -> Vec<Price> {
    units.iter().map(|u| p(u * 100)).collect()
}

/// The shared LCG close series — identical to the Python probe's `closes(seed, n)`.
///
/// `x_{k+1} = (x_k · 1103515245 + 12345) mod 2^31`, close raw
/// `30000 + x mod 20000`, i.e. prices in `[300.00, 499.99]`. `wrapping_mul`
/// never actually wraps here (`x < 2^31` ⇒ the product is below `2^61`); it only
/// spells out that the arithmetic is the `u64` one Python's big integers reduce
/// to under the modulus.
fn lcg_closes(seed: u64, n: usize) -> Vec<Price> {
    let mut x = seed;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345) % 2_147_483_648;
        out.push(p(30_000 + (x % 20_000) as i64));
    }
    out
}

/// The small-window residual params the Python probe used (`SMALL`).
fn small_residual_params() -> ResidualMomentumParams {
    ResidualMomentumParams::default()
        .with_windows(30, 5, 10, 5)
        .expect("small windows are valid")
        .with_sample_floors(10, 3, 5)
        .expect("small floors are valid")
}

/// The 7-close hand fixture: stock `100 400 100 400 200 400 100`, market
/// `100 200 100 200 100 200 100`.
///
/// Returns are exact binary fractions by construction:
///
/// * `r_s = [3.0, -0.75, 3.0, -0.5, 1.0, -0.75]`
/// * `r_m = [1.0, -0.5, 1.0, -0.5, 1.0, -0.5]`
fn micro_stock() -> Vec<Price> {
    whole(&[100, 400, 100, 400, 200, 400, 100])
}

fn micro_market() -> Vec<Price> {
    whole(&[100, 200, 100, 200, 100, 200, 100])
}

/// `lookback 2 / skip 1 / beta_window 2 / min_beta_obs 2`, floors
/// `min_residual_days 1 / min_down_days 1 / min_symbols 1`.
///
/// `need = 2 + 1 + 2 + 2 = 7` closes, exactly what [`micro_stock`] supplies.
fn micro_params() -> ResidualMomentumParams {
    ResidualMomentumParams::default()
        .with_windows(2, 1, 2, 2)
        .expect("micro windows are valid")
        .with_sample_floors(1, 1, 1)
        .expect("micro floors are valid")
}

// ─────────────────────────────── tag vocabulary ──────────────────────────────

/// The tag strings are the join key between two producers (KR `enrich.momentum`,
/// US `us_factor_provider`) and three consumers (the measurement registry, the
/// evidence lens, the grade axis). One changed byte splits the vocabulary, so
/// they are pinned literally.
#[test]
fn tag_vocabulary_is_byte_identical_to_python() {
    assert_eq!(TAG_RESIDUAL_MOMENTUM_LEADER, "RESIDUAL_MOMENTUM_LEADER");
    assert_eq!(TAG_RESIDUAL_MOMENTUM_LAGGARD, "RESIDUAL_MOMENTUM_LAGGARD");
    assert_eq!(TAG_DYNAMIC_MOMENTUM_LEADER, "DYNAMIC_MOMENTUM_LEADER");
    assert_eq!(TAG_DYNAMIC_MOMENTUM_LAGGARD, "DYNAMIC_MOMENTUM_LAGGARD");
    assert_eq!(TAG_COUNTER_TREND_LEADER, "COUNTER_TREND_LEADER");
    assert_eq!(TAG_COUNTER_TREND_LAGGARD, "COUNTER_TREND_LAGGARD");
}

/// Python resolved this through `os.getenv("FACTOR_DOWN_DAYS_MIN")` with a
/// prior of 20; the kernel reads no environment, so the prior is the default
/// field value and the caller injects any override.
#[test]
fn down_days_floor_defaults_to_the_python_prior() {
    assert_eq!(DOWN_DAYS_MIN_PRIOR, 20);
    assert_eq!(ResidualMomentumParams::default().min_down_days(), 20);
    assert_eq!(MARKET_RISK_WINDOW_DAYS, 60);
    assert_eq!(MARKET_RISK_MIN_OBS, 30);
}

// ───────────────────────────────── params ────────────────────────────────────

/// The Python `__post_init__` defaults, field for field.
#[test]
fn default_params_match_the_python_dataclasses() {
    let r = ResidualMomentumParams::default();
    assert_eq!(
        (
            r.lookback_days(),
            r.skip_days(),
            r.beta_window(),
            r.min_beta_obs(),
            r.min_residual_days(),
            r.min_symbols()
        ),
        (252, 21, 126, 20, 60, 20)
    );
    assert_eq!((r.laggard_pct(), r.leader_pct()), (20, 80));

    let d = DynamicMomentumParams::default();
    assert_eq!(
        (d.lookback_days(), d.skip_days(), d.vol_window()),
        (252, 21, 126)
    );
    assert_eq!(d.vol_target(), 0.12);
    assert_eq!((d.vol_scale_min(), d.vol_scale_max()), (0.25, 4.0));
    assert_eq!((d.min_window_returns(), d.min_symbols()), (60, 20));
}

/// Every `__post_init__` refusal, including the `window == 0` case that
/// `IMP-CODE-RULES.md` §12 lists as a forbidden silent default.
#[test]
fn params_refuse_every_invariant_violation() {
    let base = ResidualMomentumParams::default();
    // lookback_days == 0 and skip_days == 0
    assert!(matches!(
        base.with_windows(0, 21, 126, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "lookback_days"
    ));
    assert!(matches!(
        base.with_windows(252, 0, 126, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "lookback_days"
    ));
    // beta_window < min_beta_obs
    assert!(matches!(
        base.with_windows(252, 21, 10, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "beta_window"
    ));
    // sample floors below 1
    assert!(matches!(
        base.with_sample_floors(0, 20, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_residual_days"
    ));
    assert!(matches!(
        base.with_sample_floors(60, 0, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_down_days"
    ));
    assert!(matches!(
        base.with_sample_floors(60, 20, 0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_symbols"
    ));
    // percentile cuts: laggard >= leader, laggard < 1, leader > 99
    for (lag, lead) in [(80u32, 80u32), (0, 80), (20, 100)] {
        assert!(matches!(
            base.with_percentile_cuts(lag, lead),
            Err(KernelError::InvalidParameter { name, .. }) if name == "laggard_pct"
        ));
    }

    let d = DynamicMomentumParams::default();
    assert!(matches!(
        d.with_windows(252, 21, 0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "lookback_days"
    ));
    assert!(matches!(
        d.with_vol_scaling(0.0, 0.25, 4.0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "vol_target"
    ));
    assert!(matches!(
        d.with_vol_scaling(f64::NAN, 0.25, 4.0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "vol_target"
    ));
    assert!(matches!(
        d.with_vol_scaling(0.12, 4.0, 0.25),
        Err(KernelError::InvalidParameter { name, .. }) if name == "vol_scale_min"
    ));
    assert!(matches!(
        d.with_vol_scaling(0.12, 0.0, 4.0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "vol_scale_min"
    ));
    assert!(matches!(
        d.with_sample_floors(0, 20),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_window_returns"
    ));
}

// ─────────────────────────────── pct_changes ─────────────────────────────────

/// Hand calculation: `400/100-1 = 3`, `100/400-1 = -0.75`, `200/400-1 = -0.5`,
/// `400/200-1 = 1`. Every value is an exact binary fraction.
///
/// Python parity: `_pct_changes` on the same closes printed exactly this list.
#[test]
fn pct_changes_are_the_simple_daily_returns() {
    assert_eq!(
        pct_changes(&micro_stock()).expect("single scale"),
        vec![3.0, -0.75, 3.0, -0.5, 1.0, -0.75]
    );
    assert_eq!(
        pct_changes(&micro_market()).expect("single scale"),
        vec![1.0, -0.5, 1.0, -0.5, 1.0, -0.5]
    );
}

/// A non-positive base yields `NaN` **in place** — the element is not dropped,
/// because every downstream window is positional and a dropped day would shift
/// the market pairing by one slot.
#[test]
fn pct_changes_put_nan_in_place_for_a_non_positive_base() {
    let closes = vec![p(10_000), p(0), p(20_000), p(40_000)];
    let out = pct_changes(&closes).expect("single scale");
    assert_eq!(out.len(), 3);
    // 0/100 - 1 = -1.0: the base was still positive on this step.
    assert_eq!(out[0], -1.0);
    // base == 0 → not a ratio at all.
    assert!(out[1].is_nan());
    assert_eq!(out[2], 1.0);
}

/// Two price scales in one series means two grids were merged upstream; the
/// kernel refuses rather than normalizing silently.
#[test]
fn pct_changes_refuse_a_mixed_scale_series() {
    let mixed = vec![
        Price::new(10_000, 2).expect("valid"),
        Price::new(10_000, 3).expect("valid"),
    ];
    assert!(matches!(
        pct_changes(&mixed),
        Err(KernelError::MixedScale { left: 2, right: 3 })
    ));
}

// ───────────────────────────── annualized_std ────────────────────────────────

/// Hand calculation on `[0.01, -0.01, 0.02, -0.02]`:
///
/// * mean `= 0.0`;
/// * `Σ(r-mean)² = 1e-4 + 1e-4 + 4e-4 + 4e-4 = 1e-3`;
/// * sample variance `= 1e-3 / 3`;
/// * `sqrt(1e-3/3) · sqrt(252) ≈ 0.2898…`.
///
/// Python parity: `_annualized_std([...], 2)` → `0.28982753492378877`.
#[test]
fn annualized_std_is_the_sample_std_times_sqrt_252() {
    assert_eq!(
        annualized_std(&[0.01, -0.01, 0.02, -0.02], 2),
        Some(0.28982753492378877)
    );
}

/// Non-finite returns are dropped (this statistic has no positional meaning),
/// so the same four finite values give the same answer.
#[test]
fn annualized_std_drops_non_finite_returns() {
    assert_eq!(
        annualized_std(&[0.01, f64::NAN, -0.01, 0.02, -0.02], 4),
        Some(0.28982753492378877)
    );
}

/// Below `min_obs`, and below the two points the `n-1` denominator needs, the
/// answer is `None` — never `0.0`.
#[test]
fn annualized_std_refuses_a_short_sample() {
    assert_eq!(annualized_std(&[0.01, -0.01], 3), None);
    assert_eq!(annualized_std(&[0.01], 1), None);
    assert_eq!(annualized_std(&[], 0), None);
}

// ─────────────────────────────── regression ──────────────────────────────────

/// Hand calculation on `x = [1,2,3,4,5]` and `y = 2x + 1`:
///
/// * `mean_x = 3`, `mean_y = 7`;
/// * `Σ(x-x̄)² = 4+1+0+1+4 = 10`;
/// * `Σ(x-x̄)(y-ȳ) = 8+2+0+2+8 = 20`;
/// * `beta = 20/10 = 2`, `alpha = 7 - 2·3 = 1`.
///
/// Python parity: `_ols_alpha_beta` → `(1.0, 2.0, 5)`.
#[test]
fn ols_on_an_exact_line_recovers_the_line() {
    let fit = ols_alpha_beta(&[3.0, 5.0, 7.0, 9.0, 11.0], &[1.0, 2.0, 3.0, 4.0, 5.0], 5)
        .expect("equal lengths")
        .expect("5 points, non-degenerate x");
    assert_eq!((fit.alpha, fit.beta, fit.sample), (1.0, 2.0, 5));
}

/// Off-line points: `Σ(x-x̄)(y-ȳ) = 8+2+0+2+6 = 18`, so `beta = 1.8` and
/// `alpha = 7 - 1.8·3`, which is `1.5999999999999996` in binary floating point —
/// the exact value Python prints, asserted rather than rounded away.
#[test]
fn ols_on_noisy_points_matches_python_bit_for_bit() {
    let fit = ols_alpha_beta(&[3.0, 5.0, 8.0, 9.0, 10.0], &[1.0, 2.0, 3.0, 4.0, 5.0], 5)
        .expect("equal lengths")
        .expect("5 points, non-degenerate x");
    assert_eq!(
        (fit.alpha, fit.beta, fit.sample),
        (1.5999999999999996, 1.8, 5)
    );
}

/// A `NaN` pair is dropped before the fit, and the remaining four points are
/// still exactly on the line. Python parity: `(1.0, 2.0, 4)`.
#[test]
fn ols_drops_non_finite_pairs_before_fitting() {
    let fit = ols_alpha_beta(
        &[3.0, f64::NAN, 7.0, 9.0, 11.0],
        &[1.0, 2.0, 3.0, 4.0, 5.0],
        4,
    )
    .expect("equal lengths")
    .expect("4 finite pairs");
    assert_eq!((fit.alpha, fit.beta, fit.sample), (1.0, 2.0, 4));
}

/// Below `min_obs`, and with a constant regressor (`Σ(x-x̄)² = 0 <= 1e-12`), the
/// fit is `None` rather than a fabricated slope.
#[test]
fn ols_refuses_a_short_sample_and_a_degenerate_regressor() {
    assert_eq!(
        ols_alpha_beta(&[1.0, 2.0], &[1.0, 2.0], 3).expect("equal lengths"),
        None
    );
    assert_eq!(
        ols_alpha_beta(&[1.0, 2.0, 3.0], &[7.0, 7.0, 7.0], 3).expect("equal lengths"),
        None
    );
}

/// Python's `zip(..., strict=True)` raises on unequal windows; so does this.
#[test]
fn ols_refuses_unequal_windows() {
    assert!(matches!(
        ols_alpha_beta(&[1.0, 2.0, 3.0], &[1.0, 2.0], 2),
        Err(KernelError::InvalidParameter { name, .. }) if name == "y_window"
    ));
}

/// With `min_obs == 0` and no finite pair, Python divides by `m == 0` and raises
/// `ZeroDivisionError`. The port refuses explicitly instead of producing a
/// `NaN` slope — the one place this file's behaviour is a named refusal where
/// Python raised.
#[test]
fn ols_refuses_an_empty_sample_instead_of_dividing_by_zero() {
    assert!(matches!(
        ols_alpha_beta(&[f64::NAN], &[f64::NAN], 0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_obs"
    ));
    assert!(matches!(
        ols_alpha_beta(&[], &[], 0),
        Err(KernelError::InvalidParameter { name, .. }) if name == "min_obs"
    ));
}

// ────────────────────────────── percentile_rank ──────────────────────────────

/// Self-inclusive share × 99, clamped into `[1, 99]`; an empty distribution
/// scores the neutral 50.
///
/// Hand calculation: a value at or above every one of 7 identical entries is
/// `7/7·99 = 99`; the lowest of 100 distinct values is `1/100·99 = 0.99 → 1`
/// (the clamp, not the rounding); `2/6·99 = 33`.
#[test]
fn percentile_rank_boundaries_match_python() {
    assert_eq!(percentile_rank(1.0, &[]), 50);
    assert_eq!(percentile_rank(5.0, &[5.0; 7]), 99);
    let hundred: Vec<f64> = (0..100).map(f64::from).collect();
    assert_eq!(percentile_rank(0.0, &hundred), 1);
    assert_eq!(percentile_rank(-1.0, &hundred), 1);
    assert_eq!(percentile_rank(1e9, &hundred), 99);
    assert_eq!(percentile_rank(2.0, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 33);
}

/// Python's `round` is **banker's rounding**, so a share landing exactly on
/// `x.5` goes to the even neighbour. `f64::round` (half away from zero) would
/// return 49 for the first case and silently widen every band by one rank.
///
/// Hand calculation over a 198-point ramp: 97 entries at or below `96.0` gives
/// `97/198·99 = 48.5 → 48` (48 is even); 99 entries at or below `98.0` gives
/// `99/198·99 = 49.5 → 50` (50 is even). Python parity: 48 and 50.
#[test]
fn percentile_rank_uses_bankers_rounding_like_python() {
    let ramp: Vec<f64> = (0..198).map(f64::from).collect();
    assert_eq!(percentile_rank(96.0, &ramp), 48);
    assert_eq!(percentile_rank(98.0, &ramp), 50);
    // The discriminator: half-away-from-zero would have produced 49 here.
    assert_ne!(percentile_rank(96.0, &ramp), 49);
}

// ─────────────────────────────── rolling_beta ────────────────────────────────

/// The window boundary: with `window = 3` over 6 returns, indices 0-2 are
/// `None` and the first fit lands at index 3, regressing `[0, 3)` — strictly
/// **before** `t`, which is the no-look-ahead guarantee.
///
/// Hand calculation at `t = 3`: `y = x = [1, 2, 3]` → `beta = 1`, `alpha = 0`.
/// Python parity: `[None, None, None, (0.0, 1.0), (0.0, 1.0),
/// (1.2142857142857144, 0.6428571428571429)]`.
#[test]
fn rolling_beta_starts_at_the_window_index_and_looks_only_backwards() {
    let y = [1.0, 2.0, 3.0, 4.0, 5.0, 7.0];
    let x = [1.0, 2.0, 3.0, 4.0, 6.0, 5.0];
    let out = rolling_beta(&y, &x, 3, 3).expect("equal lengths");
    assert_eq!(out.len(), 6);
    assert!(out[0].is_none() && out[1].is_none() && out[2].is_none());
    let f3 = out[3].expect("first estimable index");
    assert_eq!((f3.alpha, f3.beta, f3.sample), (0.0, 1.0, 3));
    let f4 = out[4].expect("estimable");
    assert_eq!((f4.alpha, f4.beta), (0.0, 1.0));
    let f5 = out[5].expect("estimable");
    assert_eq!(
        (f5.alpha, f5.beta),
        (1.2142857142857144, 0.6428571428571429)
    );
}

/// `n <= window` → every entry `None`, never a shortened vector: the output is
/// index-aligned to the input.
#[test]
fn rolling_beta_on_a_too_short_series_is_all_none() {
    let out = rolling_beta(&[1.0, 2.0], &[1.0, 2.0], 3, 2).expect("equal lengths");
    assert_eq!(out, vec![None, None]);
}

// ──────────────────────────────── date_align ─────────────────────────────────

fn d(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).expect("January 2026 date")
}

fn dated(symbol: &str, pairs: &[(u32, i64)]) -> DatedCloses {
    DatedCloses {
        symbol: symbol.to_string(),
        closes: pairs.iter().map(|(day, raw)| (d(*day), p(*raw))).collect(),
    }
}

/// The benchmark's own trading dates are the spine. A symbol that traded every
/// spine date is copied through; a halted date carries the last close forward (a
/// zero return paired with the market's real return); a symbol whose history
/// starts *after* the spine does is dropped rather than given a fabricated
/// opening price; and a date the symbol has but the spine does not is ignored,
/// so it cannot shift later values by a slot.
///
/// Python parity: `date_align` returned exactly
/// `({'FULL': [10, 11, 12, 13], 'HALTED': [20, 20, 20, 23],
///    'EXTRA_DATES': [40, 41, 42, 43]}, [100, 101, 102, 103])`
/// with `LEADING_GAP` absent and the insertion order preserved.
#[test]
fn date_align_projects_onto_the_benchmark_spine() {
    let bench: BTreeMap<NaiveDate, Price> = [
        (d(2), p(10_000)),
        (d(5), p(10_100)),
        (d(6), p(10_200)),
        (d(7), p(10_300)),
    ]
    .into_iter()
    .collect();
    let symbols = vec![
        dated("FULL", &[(2, 1_000), (5, 1_100), (6, 1_200), (7, 1_300)]),
        dated("HALTED", &[(2, 2_000), (7, 2_300)]),
        dated("LEADING_GAP", &[(5, 3_000), (6, 3_100), (7, 3_200)]),
        dated(
            "EXTRA_DATES",
            &[(2, 4_000), (3, 9_900), (5, 4_100), (6, 4_200), (7, 4_300)],
        ),
    ];
    let aligned = date_align(&symbols, &bench).expect("well-formed input");

    assert_eq!(aligned.market(), whole(&[100, 101, 102, 103]).as_slice());
    let names: Vec<&str> = aligned
        .symbols()
        .iter()
        .map(|s| s.symbol.as_str())
        .collect();
    assert_eq!(names, vec!["FULL", "HALTED", "EXTRA_DATES"]);
    assert_eq!(aligned.symbols()[0].closes, whole(&[10, 11, 12, 13]));
    assert_eq!(aligned.symbols()[1].closes, whole(&[20, 20, 20, 23]));
    assert_eq!(aligned.symbols()[2].closes, whole(&[40, 41, 42, 43]));
}

/// An empty benchmark has no spine, so every symbol aligns to an empty series —
/// the sample floors downstream refuse it, not this function.
#[test]
fn date_align_with_an_empty_spine_yields_empty_series() {
    let bench: BTreeMap<NaiveDate, Price> = BTreeMap::new();
    let aligned = date_align(&[dated("A", &[(2, 1_000)])], &bench).expect("well-formed input");
    assert!(aligned.market().is_empty());
    assert_eq!(aligned.symbols().len(), 1);
    assert!(aligned.symbols()[0].closes.is_empty());
}

/// A repeated symbol would double-count one instrument in the cross-section.
/// The Python `Mapping` made that impossible by construction; the slice form
/// has to say so.
#[test]
fn date_align_refuses_a_duplicate_symbol() {
    let bench: BTreeMap<NaiveDate, Price> = [(d(2), p(10_000))].into_iter().collect();
    assert!(matches!(
        date_align(&[dated("A", &[(2, 1_000)]), dated("A", &[(2, 1_100)])], &bench),
        Err(KernelError::InvalidParameter { name, .. }) if name == "symbol_to_dated"
    ));
}

/// Mixed price scales are refused on the benchmark and on a member alike.
#[test]
fn date_align_refuses_mixed_scales() {
    let bench: BTreeMap<NaiveDate, Price> = [
        (d(2), Price::new(10_000, 2).expect("valid")),
        (d(5), Price::new(10_000, 3).expect("valid")),
    ]
    .into_iter()
    .collect();
    assert!(matches!(
        date_align(&[], &bench),
        Err(KernelError::MixedScale { left: 2, right: 3 })
    ));
}

// ─────────────────────── residual momentum (per symbol) ──────────────────────

/// The fully hand-worked residual momentum.
///
/// With `lookback 2 / skip 1 / beta_window 2`, `nr = 6` returns, `end_idx = 5`
/// and `start_idx = 3`, so the residuals are days 3 and 4.
///
/// * `t = 3` regresses `[1, 3)`: `y = [-0.75, 3.0]`, `x = [-0.5, 1.0]`.
///   `x̄ = 0.25`, `ȳ = 1.125`, `Σ(x-x̄)² = 1.125`, `Σ(x-x̄)(y-ȳ) = 2.8125`
///   → `beta = 2.5`, `alpha = 1.125 - 2.5·0.25 = 0.5`.
///   Residual `= r_s[3] - (0.5 + 2.5·r_m[3]) = -0.5 - (-0.75) = 0.25`, and
///   `r_m[3] = -0.5 < 0`, so this is the one **down-day** residual.
/// * `t = 4` regresses `[2, 4)`: `y = [3.0, -0.5]`, `x = [1.0, -0.5]`.
///   `x̄ = 0.25`, `ȳ = 1.25`, `Σ(x-x̄)² = 1.125`, `Σ(x-x̄)(y-ȳ) = 2.625`
///   → `beta = 7/3`, `alpha = 1.25 - (7/3)·0.25 = 2/3`.
///   Residual `= 1.0 - (2/3 + 7/3) = -2.0`.
///
/// So `residual_mom = 0.25 - 2.0 = -1.75`, `avg_beta = (2.5 + 7/3)/2`,
/// `n_days = 2`, `down_residual_mom = 0.25`, `down_days_n = 1`.
///
/// Python parity: `ResidualMomentumValue(residual_mom=-1.75,
/// avg_beta=2.416666666666667, n_days=2, down_residual_mom=0.25,
/// down_days_n=1)`.
#[test]
fn residual_momentum_value_hand_calculation() {
    let v = compute_residual_momentum_value(&micro_stock(), &micro_market(), micro_params())
        .expect("well-formed input")
        .expect("7 closes is exactly `need`");
    assert_eq!(v.residual_mom, -1.75);
    assert_eq!(v.avg_beta, 2.416666666666667);
    assert_eq!(v.n_days, 2);
    assert_eq!(v.down_residual_mom, Some(0.25));
    assert_eq!(v.down_days_n, 1);
}

/// One close short of `need = lookback + skip + beta_window + 2` is `None`, not
/// a partial answer.
#[test]
fn residual_momentum_value_refuses_one_close_below_need() {
    let short_stock = micro_stock()[1..].to_vec();
    let short_market = micro_market()[1..].to_vec();
    assert_eq!(
        compute_residual_momentum_value(&short_stock, &short_market, micro_params())
            .expect("well-formed input"),
        None
    );
}

/// The down-day partition is gated **only** by its own floor: raising
/// `min_down_days` above the observed count blanks `down_residual_mom` to
/// `None` while leaving every full-window number identical, and `down_days_n`
/// still reports the real count so "too few down days" stays readable.
///
/// Python parity: the same call with `min_down_days=2` returned
/// `down_residual_mom=None, down_days_n=1` and an unchanged `residual_mom`.
#[test]
fn down_day_floor_blanks_only_the_partition() {
    let floored = micro_params()
        .with_sample_floors(1, 2, 1)
        .expect("valid floors");
    let v = compute_residual_momentum_value(&micro_stock(), &micro_market(), floored)
        .expect("well-formed input")
        .expect("full window is unaffected");
    assert_eq!(v.residual_mom, -1.75);
    assert_eq!(v.avg_beta, 2.416666666666667);
    assert_eq!(v.n_days, 2);
    assert_eq!(v.down_residual_mom, None);
    assert_eq!(v.down_days_n, 1);
}

/// The default-parameter path over 420 LCG closes.
///
/// Python parity: `ResidualMomentumValue(residual_mom=-0.08409365093018555,
/// avg_beta=0.07433243682387998, n_days=252, down_residual_mom=1.368222999645377,
/// down_days_n=125)`.
#[test]
fn residual_momentum_value_default_params_python_parity() {
    let stock = lcg_closes(11, 420);
    let market = lcg_closes(77, 420);
    let v = compute_residual_momentum_value(&stock, &market, ResidualMomentumParams::default())
        .expect("well-formed input")
        .expect("420 closes clears need = 401");
    assert_eq!(v.residual_mom, -0.08409365093018555);
    assert_eq!(v.avg_beta, 0.07433243682387998);
    assert_eq!(v.n_days, 252);
    assert_eq!(v.down_residual_mom, Some(1.368222999645377));
    assert_eq!(v.down_days_n, 125);
}

/// The `need` boundary at default parameters: `252 + 21 + 126 + 2 = 401`, so
/// 400 closes is `None`.
#[test]
fn residual_momentum_value_default_params_need_boundary() {
    let stock = lcg_closes(11, 420);
    let market = lcg_closes(77, 420);
    assert_eq!(
        compute_residual_momentum_value(
            &stock[20..],
            &market[20..],
            ResidualMomentumParams::default()
        )
        .expect("well-formed input"),
        None
    );
}

/// Small-window parity plus the `need = 47` boundary at ±1 close.
///
/// Python parity: 47 closes →
/// `ResidualMomentumValue(residual_mom=-0.09764066223065997,
/// avg_beta=-0.12629006452755787, n_days=30,
/// down_residual_mom=-0.5228809866408355, down_days_n=15)`; 46 closes → `None`.
#[test]
fn residual_momentum_value_small_params_need_boundary() {
    let stock = lcg_closes(11, 60);
    let market = lcg_closes(77, 60);
    let params = small_residual_params();

    let full = compute_residual_momentum_value(&stock, &market, params)
        .expect("well-formed input")
        .expect("60 closes clears need = 47");
    assert_eq!(full.residual_mom, -0.09764066223065997);
    assert_eq!(full.avg_beta, -0.12629006452755787);
    assert_eq!(full.n_days, 30);
    assert_eq!(full.down_residual_mom, Some(-0.5228809866408355));
    assert_eq!(full.down_days_n, 15);

    // Exactly `need`: the same trailing window, so the same numbers.
    let at_need = compute_residual_momentum_value(&stock[13..], &market[13..], params)
        .expect("well-formed input")
        .expect("47 closes is exactly `need`");
    assert_eq!(at_need, full);

    // One short.
    assert_eq!(
        compute_residual_momentum_value(&stock[14..], &market[14..], params)
            .expect("well-formed input"),
        None
    );
}

/// A zero close inside the series makes the *next* return a `NaN` (division by
/// a non-positive base), and that day's residual is skipped — `n_days` drops
/// from 30 to 29 while everything else recomputes around the gap. Nothing is
/// coerced to `0`.
///
/// Python parity (stock hole): `residual_mom=-0.0677975310026612,
/// avg_beta=-0.10426742845489524, n_days=29,
/// down_residual_mom=-0.6239349828559525, down_days_n=15`.
/// Python parity (market hole): `residual_mom=-0.5130986041826002,
/// avg_beta=-0.0889917683928464, n_days=29,
/// down_residual_mom=-0.5239536663045192, down_days_n=15`.
#[test]
fn residual_momentum_value_skips_days_around_a_zero_close() {
    let market = lcg_closes(77, 60);
    let params = small_residual_params();

    let mut holed = lcg_closes(11, 60);
    holed[40] = p(0);
    let v = compute_residual_momentum_value(&holed, &market, params)
        .expect("well-formed input")
        .expect("29 residual days still clears the floor of 10");
    assert_eq!(v.residual_mom, -0.0677975310026612);
    assert_eq!(v.avg_beta, -0.10426742845489524);
    assert_eq!(v.n_days, 29);
    assert_eq!(v.down_residual_mom, Some(-0.6239349828559525));
    assert_eq!(v.down_days_n, 15);

    let mut holed_market = lcg_closes(77, 60);
    holed_market[40] = p(0);
    let w = compute_residual_momentum_value(&lcg_closes(11, 60), &holed_market, params)
        .expect("well-formed input")
        .expect("29 residual days still clears the floor of 10");
    assert_eq!(w.residual_mom, -0.5130986041826002);
    assert_eq!(w.avg_beta, -0.0889917683928464);
    assert_eq!(w.n_days, 29);
    assert_eq!(w.down_residual_mom, Some(-0.5239536663045192));
    assert_eq!(w.down_days_n, 15);
}

/// A mixed-scale series is malformed input, not missing data.
#[test]
fn residual_momentum_value_refuses_mixed_scales() {
    let mut stock = lcg_closes(11, 60);
    stock[0] = Price::new(30_000, 3).expect("valid");
    assert!(matches!(
        compute_residual_momentum_value(&stock, &lcg_closes(77, 60), small_residual_params()),
        Err(KernelError::MixedScale { .. })
    ));
}

// ─────────────────── residual momentum (cross-section) ───────────────────────

/// The two-symbol hand cross-section.
///
/// `A` is [`micro_stock`] (`residual_mom = -1.75`, down `0.25`); `B` is the
/// market doubled in amplitude (`100 400 100 400 100 400 100`), whose returns
/// are an exact affine function of the market, so every residual is `0.0`.
///
/// Ratings: the distribution is `[-1.75, 0.0]`. `A` has 1 of 2 entries at or
/// below it → `1/2·99 = 49.5 → 50` (banker's); `B` has 2 of 2 → `99`. The
/// down-day distribution is `[0.25, 0.0]`: `A` → `99` (COUNTER_TREND leader),
/// `B` → `50`.
///
/// Python parity: exactly these ratings and flags, in input order.
#[test]
fn residual_momentum_map_hand_cross_section() {
    let a = SymbolCloses::new("A", micro_stock());
    let b = SymbolCloses::new("B", whole(&[100, 400, 100, 400, 100, 400, 100]));
    let map = compute_residual_momentum_map(&[a, b], &micro_market(), micro_params())
        .expect("well-formed input");

    assert_eq!(map.len(), 2);
    let names: Vec<&str> = map.signals().iter().map(|s| s.symbol.as_str()).collect();
    assert_eq!(names, vec!["A", "B"]);

    let ra = map.get("A").expect("A is ranked");
    assert_eq!(ra.residual_mom, -1.75);
    assert_eq!(ra.avg_beta, 2.416666666666667);
    assert_eq!(ra.rating, 50);
    assert!(!ra.is_leader && !ra.is_laggard);
    assert_eq!(ra.down_residual_mom, Some(0.25));
    assert_eq!(ra.down_rating, Some(99));
    assert!(ra.is_counter_trend_leader && !ra.is_counter_trend_laggard);

    let rb = map.get("B").expect("B is ranked");
    assert_eq!(rb.residual_mom, 0.0);
    assert_eq!(rb.avg_beta, 2.5);
    assert_eq!(rb.rating, 99);
    assert!(rb.is_leader && !rb.is_laggard);
    assert_eq!(rb.down_residual_mom, Some(0.0));
    assert_eq!(rb.down_rating, Some(50));
    assert!(!rb.is_counter_trend_leader && !rb.is_counter_trend_laggard);
}

/// An 8-symbol cross-section at small windows — the full ranking, the leader /
/// laggard cuts and the COUNTER_TREND axis, all as the Python original produced
/// them.
#[test]
fn residual_momentum_map_python_parity_eight_symbols() {
    let market = lcg_closes(77, 60);
    let universe: Vec<SymbolCloses> = (0..8)
        .map(|k| SymbolCloses::new(&format!("S{k}"), lcg_closes(11 + 13 * k, 60)))
        .collect();
    let map = compute_residual_momentum_map(&universe, &market, small_residual_params())
        .expect("well-formed input");
    assert_eq!(map.len(), 8);

    // (symbol, residual_mom, avg_beta, rating, down_residual_mom, down_rating)
    let expected: [(&str, f64, f64, u32, f64, u32); 8] = [
        (
            "S0",
            -0.09764066223065997,
            -0.12629006452755787,
            25,
            -0.5228809866408355,
            12,
        ),
        (
            "S1",
            0.3168133061538748,
            0.24602307157539025,
            87,
            -0.32551417598439375,
            37,
        ),
        (
            "S2",
            0.1457824382890383,
            -0.1910961389536122,
            62,
            1.2819533249024806,
            99,
        ),
        (
            "S3",
            -0.054755968164414213,
            -0.2709832918892489,
            37,
            0.0166168509603314,
            62,
        ),
        (
            "S4",
            0.11603381436535,
            -0.16046921292100394,
            50,
            0.3200446792091436,
            74,
        ),
        (
            "S5",
            0.3368339197392547,
            -0.00843046043719538,
            99,
            0.505739129708346,
            87,
        ),
        (
            "S6",
            -0.11974228740695414,
            0.07314177895938626,
            12,
            -0.0686206935455814,
            50,
        ),
        (
            "S7",
            0.17051105005158249,
            -0.18480647641678294,
            74,
            -0.45559388099474024,
            25,
        ),
    ];
    for (sym, residual, beta, rating, down, down_rating) in expected {
        let row = map.get(sym).unwrap_or_else(|| panic!("{sym} is ranked"));
        assert_eq!(row.residual_mom, residual, "{sym} residual_mom");
        assert_eq!(row.avg_beta, beta, "{sym} avg_beta");
        assert_eq!(row.rating, rating, "{sym} rating");
        assert_eq!(row.n_days, 30, "{sym} n_days");
        assert_eq!(row.down_residual_mom, Some(down), "{sym} down_residual_mom");
        assert_eq!(row.down_days_n, 15, "{sym} down_days_n");
        assert_eq!(row.down_rating, Some(down_rating), "{sym} down_rating");
        assert_eq!(row.is_leader, rating >= 80, "{sym} is_leader");
        assert_eq!(row.is_laggard, rating <= 20, "{sym} is_laggard");
        assert_eq!(
            row.is_counter_trend_leader,
            down_rating >= 80,
            "{sym} counter-trend leader"
        );
        assert_eq!(
            row.is_counter_trend_laggard,
            down_rating <= 20,
            "{sym} counter-trend laggard"
        );
    }
    // The two axes are independent: S2 leads the down-day axis without leading
    // the full window, and S5 leads both.
    assert!(map.get("S2").expect("ranked").is_counter_trend_leader);
    assert!(!map.get("S2").expect("ranked").is_leader);
    assert!(map.get("S5").expect("ranked").is_leader);
    assert!(map.get("S5").expect("ranked").is_counter_trend_leader);
}

/// Zero cross-sectional dispersion (every symbol on a flat 100.00 series, and a
/// single-symbol cross-section) produces an empty table — no fabricated
/// leadership. Python parity: `{}` for both.
#[test]
fn residual_momentum_map_refuses_a_degenerate_cross_section() {
    let market = lcg_closes(77, 60);
    let flat: Vec<SymbolCloses> = (0..8)
        .map(|k| SymbolCloses::new(&format!("F{k}"), vec![p(10_000); 60]))
        .collect();
    assert!(
        compute_residual_momentum_map(&flat, &market, small_residual_params())
            .expect("well-formed input")
            .is_empty()
    );

    // One symbol: `min_symbols = 1` is met, but max == min, so still empty.
    let single = vec![SymbolCloses::new("A", micro_stock())];
    assert!(
        compute_residual_momentum_map(&single, &micro_market(), micro_params())
            .expect("well-formed input")
            .is_empty()
    );
}

/// Below `min_symbols` the table is empty even when every member computed fine.
#[test]
fn residual_momentum_map_refuses_a_thin_cross_section() {
    let market = lcg_closes(77, 60);
    let two: Vec<SymbolCloses> = (0..2)
        .map(|k| SymbolCloses::new(&format!("S{k}"), lcg_closes(11 + 13 * k, 60)))
        .collect();
    assert!(
        compute_residual_momentum_map(&two, &market, small_residual_params())
            .expect("well-formed input")
            .is_empty()
    );
}

/// A repeated symbol is refused rather than silently double-counted — it would
/// shift every other symbol's percentile.
#[test]
fn residual_momentum_map_refuses_a_duplicate_symbol() {
    let market = lcg_closes(77, 60);
    let dup = vec![
        SymbolCloses::new("S0", lcg_closes(11, 60)),
        SymbolCloses::new("S0", lcg_closes(24, 60)),
    ];
    assert!(matches!(
        compute_residual_momentum_map(&dup, &market, small_residual_params()),
        Err(KernelError::InvalidParameter { name, .. }) if name == "stock_closes"
    ));
}

// ────────────────────────── dynamic momentum ─────────────────────────────────

/// The small-window dynamic-momentum params the Python probe used (`DSMALL`).
fn small_dynamic_params() -> DynamicMomentumParams {
    DynamicMomentumParams::default()
        .with_windows(30, 5, 20)
        .expect("small windows are valid")
        .with_sample_floors(10, 5)
        .expect("small floors are valid")
}

/// Default-parameter parity over 420 LCG closes.
///
/// Python parity: `(5.43402374894143, 3.527596340789513, 0.25,
/// 1.3585059372353574)`. The realized vol is far above the 12% target, so the
/// scale sits on its lower clamp — the crash-regime deleverage the factor is
/// for.
#[test]
fn dynamic_momentum_value_default_params_python_parity() {
    let v = compute_dynamic_momentum_value(&lcg_closes(11, 420), DynamicMomentumParams::default())
        .expect("well-formed input")
        .expect("420 closes clears the guard");
    assert_eq!(v.raw_mom, 5.43402374894143);
    assert_eq!(v.realized_vol, 3.527596340789513);
    assert_eq!(v.vol_scale, 0.25);
    assert_eq!(v.dynamic_mom, 1.3585059372353574);
    // `dynamic_mom` really is the product, not an independently rounded number.
    assert_eq!(v.dynamic_mom, v.raw_mom * v.vol_scale);
}

/// The close-count boundary: the guard is on *returns*
/// (`n_returns >= skip + vol_window + 2 = 27`), so 27 closes (26 returns) is
/// `None` and 28 closes is the first `Some`.
///
/// Python parity: 26 → `None`, 27 → `None`, 28 →
/// `(0.3871502224671811, 3.838652491655698, 0.25, 0.09678755561679528)`.
#[test]
fn dynamic_momentum_value_close_count_boundary() {
    let closes = lcg_closes(11, 60);
    let params = small_dynamic_params();
    for k in [26usize, 27] {
        assert_eq!(
            compute_dynamic_momentum_value(&closes[60 - k..], params).expect("well-formed input"),
            None,
            "{k} closes must be refused"
        );
    }
    let v = compute_dynamic_momentum_value(&closes[32..], params)
        .expect("well-formed input")
        .expect("28 closes is the first sufficient length");
    assert_eq!(v.raw_mom, 0.3871502224671811);
    assert_eq!(v.realized_vol, 3.838652491655698);
    assert_eq!(v.vol_scale, 0.25);
    assert_eq!(v.dynamic_mom, 0.09678755561679528);
}

/// The clamp boundary swept at ±ε around both cuts, on a series whose realized
/// vol is `3.838652491655698`:
///
/// | `vol_target` | `vol_target / vol` | reported scale |
/// |---|---|---|
/// | `0.9` | `0.2344…` | `0.25` (lower clamp) |
/// | `0.9596631229139245` | exactly `0.25` | `0.25` |
/// | `0.96` | `0.250087…` | `0.250087759203733` (interior) |
/// | `2.0` | `0.5210…` | `0.5210161650077771` |
/// | `15.0` | `3.9076…` | `3.9076212375583284` |
/// | `15.354609966622792` | exactly `4.0` | `4.0` |
/// | `15.4` | `4.0116…` | `4.0` (upper clamp) |
///
/// Python parity: every row above is the exact tuple the original returned.
#[test]
fn dynamic_momentum_vol_scale_clamp_boundaries() {
    let closes = lcg_closes(11, 60);
    let base = small_dynamic_params();
    let cases: [(f64, f64, f64); 7] = [
        (0.9, 0.25, 0.1529153922414844),
        (0.9596631229139245, 0.25, 0.1529153922414844),
        (0.96, 0.250087759203733, 0.15296907117373093),
        (2.0, 0.5210161650077771, 0.3186855649452728),
        (15.0, 3.9076212375583284, 2.3901417370895457),
        (15.354609966622792, 4.0, 2.4466462758637504),
        (15.4, 4.0, 2.4466462758637504),
    ];
    for (target, scale, dynamic) in cases {
        let params = base
            .with_vol_scaling(target, 0.25, 4.0)
            .expect("finite positive target inside an ordered clamp");
        let v = compute_dynamic_momentum_value(&closes, params)
            .expect("well-formed input")
            .expect("60 closes clears the guard");
        assert_eq!(v.raw_mom, 0.6116615689659376, "target {target}");
        assert_eq!(v.realized_vol, 3.838652491655698, "target {target}");
        assert_eq!(v.vol_scale, scale, "target {target}");
        assert_eq!(v.dynamic_mom, dynamic, "target {target}");
    }
}

/// A zero close puts a `-1.0` return and then a `NaN` into the series; the
/// `NaN` is filtered out of the 12-1 window and out of the vol sample, and the
/// `-1.0` is kept because it is a real (if brutal) return.
///
/// Python parity: `(-0.33635450623419005, 5.179083345636424, 0.25,
/// -0.08408862655854751)`.
#[test]
fn dynamic_momentum_value_handles_a_zero_close() {
    let mut closes = lcg_closes(11, 60);
    closes[40] = p(0);
    let v = compute_dynamic_momentum_value(&closes, small_dynamic_params())
        .expect("well-formed input")
        .expect("enough finite returns survive");
    assert_eq!(v.raw_mom, -0.33635450623419005);
    assert_eq!(v.realized_vol, 5.179083345636424);
    assert_eq!(v.vol_scale, 0.25);
    assert_eq!(v.dynamic_mom, -0.08408862655854751);
}

/// The dynamic cross-section, ranked on `dynamic_mom`, as Python produced it.
#[test]
fn dynamic_momentum_map_python_parity_eight_symbols() {
    let universe: Vec<SymbolCloses> = (0..8)
        .map(|k| SymbolCloses::new(&format!("S{k}"), lcg_closes(11 + 13 * k, 60)))
        .collect();
    let map =
        compute_dynamic_momentum_map(&universe, small_dynamic_params()).expect("well-formed input");
    assert_eq!(map.len(), 8);

    // (symbol, raw_mom, realized_vol, dynamic_mom, rating)
    let expected: [(&str, f64, f64, f64, u32); 8] = [
        (
            "S0",
            0.6116615689659376,
            3.838652491655698,
            0.1529153922414844,
            62,
        ),
        (
            "S1",
            0.8169648880813517,
            3.3994215135573977,
            0.20424122202033793,
            74,
        ),
        (
            "S2",
            1.028214966016121,
            2.944109232217893,
            0.25705374150403026,
            87,
        ),
        (
            "S3",
            0.5897054836670789,
            2.4872468911191707,
            0.14742637091676972,
            50,
        ),
        (
            "S4",
            0.47433942919347405,
            3.1593346395730206,
            0.11858485729836851,
            37,
        ),
        (
            "S5",
            1.132453205145317,
            4.421814791665008,
            0.2831133012863293,
            99,
        ),
        (
            "S6",
            0.06976407484940039,
            2.413569364338615,
            0.017441018712350098,
            12,
        ),
        (
            "S7",
            0.4190557774106627,
            2.372529238926819,
            0.10476394435266567,
            25,
        ),
    ];
    for (sym, raw_mom, vol, dynamic, rating) in expected {
        let row = map.get(sym).unwrap_or_else(|| panic!("{sym} is ranked"));
        assert_eq!(row.raw_mom, raw_mom, "{sym} raw_mom");
        assert_eq!(row.realized_vol, vol, "{sym} realized_vol");
        assert_eq!(row.vol_scale, 0.25, "{sym} vol_scale");
        assert_eq!(row.dynamic_mom, dynamic, "{sym} dynamic_mom");
        assert_eq!(row.rating, rating, "{sym} rating");
        assert_eq!(row.is_leader, rating >= 80, "{sym} is_leader");
        assert_eq!(row.is_laggard, rating <= 20, "{sym} is_laggard");
    }
}

/// A flat universe has no realized vol at all, so every member is refused and
/// the table is empty. Python parity: `{}`.
#[test]
fn dynamic_momentum_map_refuses_a_degenerate_cross_section() {
    let flat: Vec<SymbolCloses> = (0..8)
        .map(|k| SymbolCloses::new(&format!("F{k}"), vec![p(10_000); 60]))
        .collect();
    assert!(
        compute_dynamic_momentum_map(&flat, small_dynamic_params())
            .expect("well-formed input")
            .is_empty()
    );
}

/// A repeated symbol is refused, as in the residual cross-section.
#[test]
fn dynamic_momentum_map_refuses_a_duplicate_symbol() {
    let dup = vec![
        SymbolCloses::new("S0", lcg_closes(11, 60)),
        SymbolCloses::new("S0", lcg_closes(24, 60)),
    ];
    assert!(matches!(
        compute_dynamic_momentum_map(&dup, small_dynamic_params()),
        Err(KernelError::InvalidParameter { name, .. }) if name == "stock_closes"
    ));
}

// ──────────────────────────────── market risk ────────────────────────────────

/// The fully hand-worked market-risk regression.
///
/// Stock `100 200 100 400 100` → `r_s = [1.0, -0.5, 3.0, -0.75]`;
/// market `100 200 100 200 100` → `r_m = [1.0, -0.5, 1.0, -0.5]`.
///
/// * `x̄ = 0.25`, `ȳ = 2.75/4 = 0.6875`;
/// * `Σ(x-x̄)² = 4 · 0.5625 = 2.25`;
/// * `Σ(x-x̄)(y-ȳ) = 0.234375 + 0.890625 + 1.734375 + 1.078125 = 3.9375`;
/// * `beta = 3.9375 / 2.25 = 1.75`, `alpha = 0.6875 - 1.75·0.25 = 0.25`.
///
/// Python parity: `MarketRiskSignal(beta=1.75, alpha=0.25, sample=4,
/// window_days=4, realized_vol_annual=27.37585615099554,
/// residual_vol_annual=13.062350477613133)`.
#[test]
fn market_risk_hand_calculation() {
    let stock = whole(&[100, 200, 100, 400, 100]);
    let market = whole(&[100, 200, 100, 200, 100]);
    let sig = compute_market_risk(&stock, &market, 4, 2)
        .expect("valid window/min_obs")
        .expect("5 closes clears min_obs + 1");
    assert_eq!(sig.beta, 1.75);
    assert_eq!(sig.alpha, 0.25);
    assert_eq!(sig.sample, 4);
    assert_eq!(sig.window_days, 4);
    assert_eq!(sig.realized_vol_annual, Some(27.37585615099554));
    assert_eq!(sig.residual_vol_annual, Some(13.062350477613133));
}

/// The `min_obs + 1` close boundary at ±1: two closes give one return and
/// `None`; three give two returns, an exact two-point fit (so the residual vol
/// is exactly `0.0`, which is *measured*, not a missing-data stand-in).
///
/// Python parity: 2 closes → `None`; 3 closes → `beta=2.5, alpha=0.5,
/// sample=2, window_days=2, realized_vol_annual=42.093645601206845,
/// residual_vol_annual=0.0`.
#[test]
fn market_risk_close_count_boundary() {
    let stock = whole(&[100, 200, 100, 400, 100]);
    let market = whole(&[100, 200, 100, 200, 100]);
    assert_eq!(
        compute_market_risk(&stock[3..], &market[3..], 4, 2).expect("valid window/min_obs"),
        None
    );
    let sig = compute_market_risk(&stock[2..], &market[2..], 4, 2)
        .expect("valid window/min_obs")
        .expect("3 closes is exactly min_obs + 1");
    assert_eq!(
        (sig.beta, sig.alpha, sig.sample, sig.window_days),
        (2.5, 0.5, 2, 2)
    );
    assert_eq!(sig.realized_vol_annual, Some(42.093645601206845));
    assert_eq!(sig.residual_vol_annual, Some(0.0));
}

/// The default `window`/`min_obs` path over 420 LCG closes.
///
/// Python parity: `MarketRiskSignal(beta=-0.017881023762856704,
/// alpha=0.017261443881146116, sample=60, window_days=60,
/// realized_vol_annual=3.520878467769295,
/// residual_vol_annual=3.520438508119828)`.
#[test]
fn market_risk_default_window_python_parity() {
    let sig = compute_market_risk(
        &lcg_closes(11, 420),
        &lcg_closes(77, 420),
        MARKET_RISK_WINDOW_DAYS,
        MARKET_RISK_MIN_OBS,
    )
    .expect("valid window/min_obs")
    .expect("420 closes clears min_obs + 1");
    assert_eq!(sig.beta, -0.017881023762856704);
    assert_eq!(sig.alpha, 0.017261443881146116);
    assert_eq!(sig.sample, 60);
    assert_eq!(sig.window_days, 60);
    assert_eq!(sig.realized_vol_annual, Some(3.520878467769295));
    assert_eq!(sig.residual_vol_annual, Some(3.520438508119828));
}

/// A shorter explicit window. Python parity: `beta=-0.630513879232258,
/// alpha=0.02291506689346297, sample=10, window_days=10,
/// realized_vol_annual=3.338046863506375,
/// residual_vol_annual=3.004983430385467`.
#[test]
fn market_risk_short_window_python_parity() {
    let sig = compute_market_risk(&lcg_closes(11, 60), &lcg_closes(77, 60), 10, 5)
        .expect("valid window/min_obs")
        .expect("60 closes clears min_obs + 1");
    assert_eq!(sig.beta, -0.630513879232258);
    assert_eq!(sig.alpha, 0.02291506689346297);
    assert_eq!(sig.sample, 10);
    assert_eq!(sig.window_days, 10);
    assert_eq!(sig.realized_vol_annual, Some(3.338046863506375));
    assert_eq!(sig.residual_vol_annual, Some(3.004983430385467));
}

/// `window < min_obs` and `min_obs < 2` are Python `ValueError`s, i.e. refusals
/// here — not a clamped window.
#[test]
fn market_risk_refuses_an_impossible_window_contract() {
    let stock = lcg_closes(11, 60);
    let market = lcg_closes(77, 60);
    assert!(matches!(
        compute_market_risk(&stock, &market, 4, 5),
        Err(KernelError::InvalidParameter { name, .. }) if name == "window"
    ));
    assert!(matches!(
        compute_market_risk(&stock, &market, 10, 1),
        Err(KernelError::InvalidParameter { name, .. }) if name == "window"
    ));
    // `window == min_obs` is the legal edge.
    assert!(
        compute_market_risk(&stock, &market, 5, 5)
            .expect("window == min_obs is allowed")
            .is_some()
    );
}

/// A flat market is a degenerate regressor: no beta, rather than a beta of 0.
/// Python parity: `None`.
#[test]
fn market_risk_refuses_a_flat_market() {
    let flat_market = vec![p(10_000); 60];
    let sig = compute_market_risk(&lcg_closes(11, 60), &flat_market, 10, 5)
        .expect("valid window/min_obs");
    assert_eq!(sig, None);
}
