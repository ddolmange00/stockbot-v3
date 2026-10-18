//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): parity for the four pure-math
//! modules of `stockbot/shared/quant/` — `_numeric.py`, `risk_metrics.py`,
//! `slippage.py`, `setup_geometry.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — the expected numbers are derived in a comment from
//!    the formula, not copied from an implementation;
//! 2. **Python parity** — the same fixtures were run through the Python
//!    originals (`.venv/Scripts/python.exe` 3.12.10, 2026-09-20) and the
//!    measured values appear beside the hand calculation;
//! 3. **adversarial** — warmup, degenerate samples, mixed scales, non-finite
//!    inputs and parameter refusals, each asserting `Ok(None)` (honest-None) or
//!    `Err`, never a substituted `0`.
//!
//! Exact `assert_eq!` is used wherever the arithmetic is exactly reproducible
//! (integer-tick ratios, the fingerprint hex, the percentile interpolation,
//! which runs the same operations in the same order). An explicit tolerance is
//! used only for `norm_ppf` and whatever depends on it: this port uses CPython's
//! own series/continued-fraction `erf` rather than the platform libm `erf` that
//! `math.erf` calls on Windows, and the Halley refinement amplifies that ~1 ulp
//! into at most `8.3e-14` relative (measured over a 10^6-point sweep of `(0,1)`;
//! worst case sits at `p ≈ 0.5`, where the absolute difference is `~3e-16`).

use stock_data::error::KernelError;
use stock_data::quant::numeric::{check_returns, fmean, fsum, norm_ppf, stdev};
use stock_data::quant::risk_metrics::{
    MIN_TAIL_OBS, ThrottleRegime, VarMethod, conditional_value_at_risk, drawdown_throttle,
    max_drawdown, norm_pdf, percentile_linear, returns_to_equity, unrealized_r_multiple,
    value_at_risk,
};
use stock_data::quant::setup_geometry::{
    PLAN_FINGERPRINT_SCHEMA, apply_stop_atr_floor, fp_num, plan_coordinate_fingerprint,
    stop_atr_floor_distance,
};
use stock_data::quant::slippage::{
    DEFAULT_MAX_PARTICIPATION_PCT, LiquidityCapReason, SizeAwareSlippageModel,
    compute_liquidity_cap, size_aware_slippage_bps, square_root_impact_bps,
};
use stock_domain::numeric::{Fixed, Price, RoundMode};

/// Tolerance for a statistic that rides on [`norm_ppf`]; see the module header.
const PPF_EPS: f64 = 1e-12;
/// Tolerance for a statistic whose exact value is a repeating fraction.
const EPS: f64 = 1e-12;

fn p2(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

fn p0(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

/// `|a - b|` against a combined absolute/relative tolerance, so a value near
/// zero is not judged by a relative yardstick it cannot meet.
fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(1.0)
}

/// A 30-point arithmetic ramp `-0.15, -0.14, …, 0.14` (step `0.01`).
///
/// Chosen because every tail statistic over it is hand-checkable:
/// mean `= (-0.15 + 0.14)/2 = -0.005`; sample variance of an arithmetic
/// progression with step `h` and `n` terms is `h²·n(n+1)/12`
/// `= 0.0001 · 30·31/12 = 0.00775`, so `sd = sqrt(0.00775) = 0.08803408…`.
/// It is also exactly [`MIN_TAIL_OBS`] long, so dropping one element exercises
/// the warmup floor.
fn ramp_30() -> Vec<f64> {
    // `(i - 15) / 100` is the nearest double to each decimal, which is exactly
    // what the Python fixture's `round(-0.15 + 0.01 * i, 2)` produced (verified
    // element-wise against the interpreter).
    (0..30).map(|i| (f64::from(i) - 15.0) / 100.0).collect()
}

// =============================================================== numeric

/// Hand: `Φ⁻¹(0.5) = 0` exactly (the central branch's `q = 0` kills the
/// numerator, and the Halley step leaves `0` alone). Python: `0.0`.
///
/// The others are the published quantiles: `Φ⁻¹(0.975) = 1.959963985…`,
/// `Φ⁻¹(0.95) = 1.644853627…`, `Φ⁻¹(0.99) = 2.326347874…`, and by symmetry
/// `Φ⁻¹(0.01) = -Φ⁻¹(0.99)`. Python-measured values are on the right.
#[test]
fn norm_ppf_matches_the_published_quantiles_and_python() {
    assert_eq!(norm_ppf(0.5).expect("p in (0,1)"), 0.0);

    for (p, python) in [
        (0.975, 1.9599639845400538_f64),
        (0.95, 1.6448536269514715),
        (0.99, 2.326347874040841),
        (0.999, 3.0902323061678225),
        (0.9999999, 5.199337582140049),
    ] {
        let got = norm_ppf(p).expect("p in (0,1)");
        assert!(close(got, python, PPF_EPS), "ppf({p}) = {got}, py {python}");
    }
}

/// Acklam splits `(0, 1)` at `0.02425` and `0.97575`. Every `p` below is inside
/// the **low tail** branch (`p < 0.02425`), including the two that sit just
/// under the split, so the branch that the central-region test never reaches is
/// covered here. Python-measured values on the right.
#[test]
fn norm_ppf_covers_both_tail_branches() {
    for (p, python) in [
        (0.02, -2.0537489106318216_f64),
        (0.024, -1.9773684281819457),
        (0.01, -2.3263478740408416),
        (0.001, -3.0902323061678065),
        (1e-12, -7.034480733258007),
    ] {
        let got = norm_ppf(p).expect("p in (0,1)");
        assert!(close(got, python, PPF_EPS), "ppf({p}) = {got}, py {python}");
    }
}

/// `Φ⁻¹` is odd: `Φ⁻¹(p) = -Φ⁻¹(1-p)`. The two sides run different branches, so
/// this is a real cross-check of the port, not a tautology.
#[test]
fn norm_ppf_is_antisymmetric_about_one_half() {
    for p in [0.001_f64, 0.02, 0.1, 0.25, 0.4] {
        let lo = norm_ppf(p).expect("p in (0,1)");
        let hi = norm_ppf(1.0 - p).expect("p in (0,1)");
        assert!(
            close(lo, -hi, PPF_EPS),
            "ppf({p}) = {lo}, -ppf(1-p) = {}",
            -hi
        );
    }
}

/// The inverse CDF diverges at the ends, so `p <= 0` and `p >= 1` are caller
/// bugs — refused, never returned as `±inf`.
#[test]
fn norm_ppf_refuses_probabilities_outside_the_open_unit_interval() {
    for bad in [0.0_f64, 1.0, -0.5, 1.5] {
        assert!(
            matches!(
                norm_ppf(bad),
                Err(KernelError::InvalidParameter { name: "p", .. })
            ),
            "p {bad} should be refused"
        );
    }
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(norm_ppf(bad), Err(KernelError::NonFinite("p"))));
    }
}

/// Exact summation is the point of [`fsum`]: adding `[1.0, 1e100, 1.0, -1e100]`
/// left to right absorbs both ones into the `1e100` term and yields `0.0`.
/// Hand: the exact sum is `2.0`.
#[test]
fn fsum_is_exact_where_naive_addition_is_not() {
    let values = [1.0, 1e100, 1.0, -1e100];
    let naive: f64 = values.iter().sum();
    assert_eq!(naive, 0.0, "naive addition is expected to lose the ones");
    assert_eq!(fsum(&values), 2.0);

    // Ten tenths are exactly 1.0 only if the partials are kept.
    assert_eq!(fsum(&[0.1; 10]), 1.0);
    assert_eq!(fsum(&[]), 0.0);
}

/// Hand: the ramp's mean is `-0.005` and its sample deviation
/// `sqrt(0.0001 · 30·31/12) = sqrt(0.00775)`. Python measured `-0.005` and
/// `0.08803408430829504` — both reproduce bit-for-bit here.
#[test]
fn fmean_and_stdev_match_the_hand_calculated_ramp_and_python() {
    let ramp = ramp_30();
    assert_eq!(fmean(&ramp).expect("non-empty"), -0.005);
    assert_eq!(stdev(&ramp).expect("n >= 2"), 0.088_034_084_308_295_04);
    assert!(close(
        stdev(&ramp).expect("n >= 2"),
        0.00775_f64.sqrt(),
        EPS
    ));
}

/// Both aggregates refuse a sample too small to define them, rather than
/// returning `0`.
#[test]
fn fmean_and_stdev_refuse_an_undersized_sample() {
    assert!(matches!(
        fmean(&[]),
        Err(KernelError::InvalidParameter { name: "values", .. })
    ));
    assert!(matches!(
        stdev(&[1.0]),
        Err(KernelError::InvalidParameter { name: "values", .. })
    ));
}

/// `_check_returns`: the length floor and the finiteness sweep, in that order.
#[test]
fn check_returns_enforces_the_floor_then_finiteness() {
    assert!(check_returns(&[0.1, 0.2, 0.3], 3).is_ok());
    assert!(matches!(
        check_returns(&[0.1, 0.2], 3),
        Err(KernelError::InvalidParameter {
            name: "returns",
            ..
        })
    ));
    assert!(matches!(
        check_returns(&[0.1, f64::NAN, 0.3], 3),
        Err(KernelError::NonFinite("returns"))
    ));
    // Too short AND non-finite: the length is reported first, as in Python.
    assert!(matches!(
        check_returns(&[f64::NAN], 3),
        Err(KernelError::InvalidParameter {
            name: "returns",
            ..
        })
    ));
}

/// Hand: `φ(0) = 1/sqrt(2π) = 0.3989422804014327`;
/// `φ(1) = e^{-0.5}/sqrt(2π) = 0.24197072451914337`. Python measured the same.
#[test]
fn norm_pdf_matches_the_hand_calculated_density() {
    assert_eq!(norm_pdf(0.0), 1.0 / (2.0 * std::f64::consts::PI).sqrt());
    assert_eq!(norm_pdf(0.0), 0.398_942_280_401_432_7);
    assert_eq!(norm_pdf(1.0), 0.241_970_724_519_143_37);
    // Symmetric.
    assert_eq!(norm_pdf(-1.6), norm_pdf(1.6));
}

// ========================================================== risk metrics

/// Hand over the ramp (`n = 30`, so `pos = q·29`):
///
/// * `q = 0` → `pos = 0` → `-0.15` (the minimum);
/// * `q = 0.05` → `pos = 1.45` → `s[1]·0.55 + s[2]·0.45`
///   `= -0.14·0.55 + -0.13·0.45 = -0.077 - 0.0585 = -0.1355`;
/// * `q = 0.1` → `pos = 2.9` → `s[2]·0.1 + s[3]·0.9`
///   `= -0.013 - 0.108 = -0.121`;
/// * `q = 0.5` → `pos = 14.5` → midpoint of `-0.01` and `0.0` … the ramp's
///   median, `-0.005`;
/// * `q = 1` → `pos = 29` → `0.14` (the maximum).
///
/// Python measured `-0.15, -0.1355, -0.121, -0.005, 0.14`.
#[test]
fn percentile_linear_matches_the_hand_calculated_ramp_and_numpy_type_7() {
    let ramp = ramp_30();
    for (q, expected) in [
        (0.0, -0.15_f64),
        (0.05, -0.1355),
        (0.1, -0.121),
        (0.5, -0.005),
        (1.0, 0.14),
    ] {
        let got = percentile_linear(&ramp, q).expect("valid sample and q");
        assert!(
            close(got, expected, EPS),
            "q {q}: got {got}, want {expected}"
        );
    }
    // A single point is its own percentile at every q.
    assert_eq!(percentile_linear(&[7.5], 0.0).expect("n = 1"), 7.5);
    assert_eq!(percentile_linear(&[7.5], 0.93).expect("n = 1"), 7.5);
}

/// Empty sample and out-of-range `q` are refused — Rust cannot take Python's
/// negative-index route, so the refusal is explicit.
#[test]
fn percentile_linear_refuses_an_empty_sample_or_an_out_of_range_q() {
    assert!(matches!(
        percentile_linear(&[], 0.5),
        Err(KernelError::InvalidParameter {
            name: "sorted_vals",
            ..
        })
    ));
    for bad in [-0.01_f64, 1.01, f64::NAN] {
        assert!(matches!(
            percentile_linear(&[1.0, 2.0], bad),
            Err(KernelError::InvalidParameter { name: "q", .. })
        ));
    }
}

/// Hand: historical VaR(0.05) `= -(-0.1355) = 0.1355`; VaR(0.1) `= 0.121`.
///
/// CVaR(0.05): the tail is every return `<= -0.1355`, i.e. `[-0.15, -0.14]`,
/// mean `-0.145` → `0.145`. CVaR(0.1): tail `<= -0.121` is
/// `[-0.15, -0.14, -0.13]`, mean `-0.14` → `0.14`.
///
/// Python measured `0.1355`, `0.121`, `0.14500000000000002`, `0.14`.
#[test]
fn historical_var_and_cvar_match_the_hand_calculated_ramp_and_python() {
    let ramp = ramp_30();

    let var5 = value_at_risk(&ramp, 0.05, VarMethod::Historical)
        .expect("well formed")
        .expect("n >= 30");
    assert!(close(var5, 0.1355, EPS), "got {var5}");

    let var10 = value_at_risk(&ramp, 0.1, VarMethod::Historical)
        .expect("well formed")
        .expect("n >= 30");
    assert!(close(var10, 0.121, EPS), "got {var10}");

    let cvar5 = conditional_value_at_risk(&ramp, 0.05, VarMethod::Historical)
        .expect("well formed")
        .expect("n >= 30");
    assert_eq!(cvar5, 0.145_000_000_000_000_02, "python-measured value");
    assert!(cvar5 >= var5, "CVaR must dominate VaR");

    let cvar10 = conditional_value_at_risk(&ramp, 0.1, VarMethod::Historical)
        .expect("well formed")
        .expect("n >= 30");
    assert!(close(cvar10, 0.14, EPS), "got {cvar10}");
    assert!(cvar10 >= var10);
}

/// Hand: parametric VaR `= -μ + z_{0.95}·σ = 0.005 + 1.6448536…·0.08803408…`
/// `= 0.14980318…`; parametric CVaR
/// `= -μ + σ·φ(z)/α = 0.005 + 0.08803408…·0.10313564…/0.05 = 0.18658903…`.
/// Python measured `0.14980318286985073` and `0.18658903319990908`.
#[test]
fn parametric_var_and_cvar_match_the_hand_calculated_ramp_and_python() {
    let ramp = ramp_30();

    let var = value_at_risk(&ramp, 0.05, VarMethod::Parametric)
        .expect("well formed")
        .expect("n >= 30");
    assert!(
        close(var, 0.149_803_182_869_850_73, PPF_EPS),
        "parametric VaR {var}"
    );

    let cvar = conditional_value_at_risk(&ramp, 0.05, VarMethod::Parametric)
        .expect("well formed")
        .expect("n >= 30");
    assert!(
        close(cvar, 0.186_589_033_199_909_08, PPF_EPS),
        "parametric CVaR {cvar}"
    );
    assert!(cvar >= var, "CVaR must dominate VaR");

    let var10 = value_at_risk(&ramp, 0.1, VarMethod::Parametric)
        .expect("well formed")
        .expect("n >= 30");
    assert!(close(var10, 0.117_820_218_566_580_86, PPF_EPS), "{var10}");
}

/// Under the 30-observation floor both estimators are `Ok(None)` — the tail has
/// too few points to mean, and a fabricated tail would be worse than a blank.
#[test]
fn var_and_cvar_are_none_below_the_sample_floor() {
    let ramp = ramp_30();
    let short = &ramp[..MIN_TAIL_OBS - 1];
    for method in VarMethod::ALL {
        assert_eq!(
            value_at_risk(short, 0.05, method).expect("well formed"),
            None
        );
        assert_eq!(
            conditional_value_at_risk(short, 0.05, method).expect("well formed"),
            None
        );
        assert_eq!(value_at_risk(&[], 0.05, method).expect("well formed"), None);
    }
}

/// A sample with no dispersion has no Gaussian tail to scale, so the parametric
/// branch is `Ok(None)`. The historical branch still answers — and answers with
/// a *negative* VaR, because the 5% quantile of a constant `+1%` series is a
/// gain. Python measured `-0.01` for both historical figures.
#[test]
fn degenerate_flat_sample_is_none_parametric_and_honestly_negative_historical() {
    let flat = [0.01_f64; 30];
    assert_eq!(
        value_at_risk(&flat, 0.05, VarMethod::Parametric).expect("well formed"),
        None
    );
    assert_eq!(
        conditional_value_at_risk(&flat, 0.05, VarMethod::Parametric).expect("well formed"),
        None
    );
    assert_eq!(
        value_at_risk(&flat, 0.05, VarMethod::Historical)
            .expect("well formed")
            .expect("n >= 30"),
        -0.01
    );
    assert_eq!(
        conditional_value_at_risk(&flat, 0.05, VarMethod::Historical)
            .expect("well formed")
            .expect("n >= 30"),
        -0.01
    );
}

/// `alpha` outside `(0, 1)` is a caller bug; a non-finite return is malformed
/// data. Note the order: `alpha` is judged before the sample, so a bad `alpha`
/// is reported even on a short sample.
#[test]
fn var_refuses_a_bad_alpha_and_a_non_finite_return() {
    let ramp = ramp_30();
    for bad in [0.0_f64, 1.0, -0.1, 1.1, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                value_at_risk(&ramp, bad, VarMethod::Historical),
                Err(KernelError::InvalidParameter { name: "alpha", .. })
            ),
            "alpha {bad} should be refused"
        );
        assert!(matches!(
            conditional_value_at_risk(&[], bad, VarMethod::Historical),
            Err(KernelError::InvalidParameter { name: "alpha", .. })
        ));
    }

    let mut poisoned = ramp_30();
    poisoned[7] = f64::NAN;
    assert!(matches!(
        value_at_risk(&poisoned, 0.05, VarMethod::Historical),
        Err(KernelError::NonFinite("returns"))
    ));
    poisoned[7] = f64::INFINITY;
    assert!(matches!(
        conditional_value_at_risk(&poisoned, 0.05, VarMethod::Parametric),
        Err(KernelError::NonFinite("returns"))
    ));
}

/// Hand: `1 · 1.1 = 1.1`; `· 0.8 = 0.88`; `· 1.05 = 0.924`; `· 0.5 = 0.462`;
/// `· 1.25 = 0.5775`. Python measured exactly those doubles.
#[test]
fn returns_to_equity_compounds_and_can_prepend_the_origin() {
    let returns = [0.10_f64, -0.20, 0.05, -0.50, 0.25];

    let curve = returns_to_equity(&returns, 1.0, false).expect("well formed");
    assert_eq!(curve.len(), returns.len());
    assert_eq!(
        curve,
        vec![
            1.1,
            0.880_000_000_000_000_1,
            0.924_000_000_000_000_2,
            0.462_000_000_000_000_1,
            0.577_500_000_000_000_1,
        ]
    );

    let with_start = returns_to_equity(&returns, 1.0, true).expect("well formed");
    assert_eq!(with_start.len(), returns.len() + 1);
    assert_eq!(with_start[0], 1.0);
    assert_eq!(with_start[1..], curve[..]);

    assert_eq!(
        returns_to_equity(&[], 7.0, false).expect("empty"),
        Vec::<f64>::new()
    );
    assert_eq!(
        returns_to_equity(&[], 7.0, true).expect("empty"),
        vec![7.0_f64]
    );
}

/// A `-100%` period zeroes or flips the curve, and a NaN return or origin would
/// poison every drawdown computed from it.
#[test]
fn returns_to_equity_refuses_a_wipeout_or_a_non_finite_input() {
    for bad in [-1.0_f64, -1.5] {
        assert!(matches!(
            returns_to_equity(&[0.1, bad], 1.0, false),
            Err(KernelError::InvalidParameter {
                name: "returns",
                ..
            })
        ));
    }
    assert!(matches!(
        returns_to_equity(&[0.1, f64::NAN], 1.0, false),
        Err(KernelError::NonFinite("returns"))
    ));
    // The `start` guard is this port's addition; Python lets the NaN through.
    assert!(matches!(
        returns_to_equity(&[0.1], f64::NAN, false),
        Err(KernelError::NonFinite("start"))
    ));
}

/// Hand on `[100, 50, 75, 200, 100]`: peaks `100 → 200`; the deepest trough is
/// `50` against a peak of `100` → `-0.5`, and `100` against `200` is also
/// `-0.5`, so the max drawdown is `0.5`. Python measured `0.5`.
///
/// On the compounded curve above, the trough is `0.462` against the peak `1.1`:
/// `1 - 0.462/1.1 = 0.58`. Python measured `0.58`.
#[test]
fn max_drawdown_matches_the_hand_calculated_curves_and_python() {
    assert_eq!(
        max_drawdown(&[100.0, 50.0, 75.0, 200.0, 100.0]).expect("positive levels"),
        0.5
    );

    let returns = [0.10_f64, -0.20, 0.05, -0.50, 0.25];
    let curve = returns_to_equity(&returns, 1.0, false).expect("well formed");
    let mdd = max_drawdown(&curve).expect("positive levels");
    assert!(close(mdd, 0.58, EPS), "got {mdd}");
    // Prepending the origin cannot hide a first-period loss; here the first
    // period is a gain, so the two agree.
    let with_start = returns_to_equity(&returns, 1.0, true).expect("well formed");
    assert_eq!(max_drawdown(&with_start).expect("positive levels"), mdd);
}

/// Boundary: an empty curve has nothing to measure, and a single point or a
/// monotonically rising curve has no decline. Python returns `0.0` for the empty
/// curve and `-0.0` for the other two (it negates a zero accumulator); the port
/// carries that literally, so the sign bit is asserted too.
#[test]
fn max_drawdown_is_zero_on_empty_single_and_rising_curves() {
    assert_eq!(max_drawdown(&[]).expect("empty"), 0.0);
    assert!(max_drawdown(&[]).expect("empty").is_sign_positive());

    let single = max_drawdown(&[7.0]).expect("positive level");
    assert_eq!(single, 0.0);
    assert!(single.is_sign_negative(), "python returns -0.0 here");

    let rising = max_drawdown(&[1.0, 2.0, 3.0]).expect("positive levels");
    assert_eq!(rising, 0.0);
    assert!(rising.is_sign_negative(), "python returns -0.0 here");
}

/// A level of `0` has no defined percentage decline, and a negative or NaN level
/// is not an equity curve at all.
#[test]
fn max_drawdown_refuses_a_non_positive_or_non_finite_level() {
    for bad in [0.0_f64, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                max_drawdown(&[100.0, bad, 90.0]),
                Err(KernelError::InvalidParameter {
                    name: "equity_curve",
                    ..
                })
            ),
            "level {bad} should be refused"
        );
    }
}

/// The floor comparison is `>=`, so each threshold belongs to the *shallower*
/// bucket: `-0.05` is still `normal`, `-0.10` still `caution`, `-0.20` still
/// `quarter`. Python measured exactly this table, including `nan → 1.0 normal`.
#[test]
fn drawdown_throttle_matches_the_v2_table_at_and_between_every_floor() {
    for (dd, mult, regime) in [
        (0.5_f64, 1.0_f64, ThrottleRegime::Normal),
        (0.0, 1.0, ThrottleRegime::Normal),
        (-0.05, 1.0, ThrottleRegime::Normal),
        (-0.0500001, 0.7, ThrottleRegime::Caution),
        (-0.07, 0.7, ThrottleRegime::Caution),
        (-0.10, 0.7, ThrottleRegime::Caution),
        (-0.1000001, 0.5, ThrottleRegime::Half),
        (-0.15, 0.5, ThrottleRegime::Half),
        (-0.20, 0.25, ThrottleRegime::Quarter),
        (-0.2000001, 0.0, ThrottleRegime::Stop),
        (-0.9, 0.0, ThrottleRegime::Stop),
    ] {
        let state = drawdown_throttle(dd);
        assert_eq!(state.multiplier(), mult, "multiplier at dd {dd}");
        assert_eq!(state.regime(), regime, "regime at dd {dd}");
    }

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let state = drawdown_throttle(bad);
        assert_eq!(state.multiplier(), 1.0);
        assert_eq!(state.regime(), ThrottleRegime::Normal);
        assert_eq!(state.regime().code(), "normal");
    }
}

/// The multiplier must never rise as the drawdown deepens.
#[test]
fn drawdown_throttle_is_monotonic_non_increasing_in_depth() {
    let mut previous = f64::INFINITY;
    for step in 0..400 {
        let dd = -0.001 * f64::from(step);
        let m = drawdown_throttle(dd).multiplier();
        assert!(m <= previous, "multiplier rose at dd {dd}");
        previous = m;
    }
}

/// Hand, scale 2: entry `120.00`, initial stop `117.50` → risk `2.50`.
/// `current = 123.45` → `3.45 / 2.50 = 1.38` exactly (integer ticks:
/// `345 / 250`). Python's float path gives `1.3800000000000012`; the residue is
/// the error, not this result.
///
/// `current = 117.50` (at the stop) → `-2.50 / 2.50 = -1.0`.
/// `current = entry` → `0.0`.
#[test]
fn unrealized_r_multiple_is_exact_on_the_tick_grid() {
    let entry = p2(12_000);
    let stop = p2(11_750);

    assert_eq!(
        unrealized_r_multiple(entry, stop, p2(12_345)).expect("one grid"),
        Some(1.38)
    );
    assert_eq!(
        unrealized_r_multiple(entry, stop, p2(11_750)).expect("one grid"),
        Some(-1.0)
    );
    assert_eq!(
        unrealized_r_multiple(entry, stop, entry).expect("one grid"),
        Some(0.0)
    );
    // Python parity on the same coordinates, to a statistic's tolerance.
    let python = 1.380_000_000_000_001_2;
    let got = unrealized_r_multiple(entry, stop, p2(12_345))
        .expect("one grid")
        .expect("positive risk");
    assert!(close(got, python, EPS), "got {got}, py {python}");
}

/// A stop at or above the entry is zero/negative risk — `Ok(None)`, the honest
/// blank Python returns, never a division by zero and never a `0` R.
#[test]
fn unrealized_r_multiple_is_none_when_the_risk_is_not_positive() {
    let entry = p2(12_000);
    assert_eq!(
        unrealized_r_multiple(entry, entry, p2(12_500)).expect("one grid"),
        None
    );
    assert_eq!(
        unrealized_r_multiple(entry, p2(12_500), p2(13_000)).expect("one grid"),
        None
    );
}

/// Three prices from two tick grids cannot be compared, so they are refused
/// rather than normalized behind the caller's back.
#[test]
fn unrealized_r_multiple_refuses_mixed_scales() {
    assert!(matches!(
        unrealized_r_multiple(p2(12_000), p0(117), p2(12_345)),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    ));
    assert!(matches!(
        unrealized_r_multiple(p2(12_000), p2(11_750), p0(123)),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    ));
}

// ============================================================== slippage

/// Hand: `Y · σ · sqrt(notional/ADV)`.
///
/// * `1e7 / 1e9 = 0.01`, `sqrt = 0.1`, `0.5 · 200 · 0.1 = 10.0`;
/// * `4e7 / 1e9 = 0.04`, `sqrt = 0.2`, `0.5 · 150 · 0.2 = 15.0`;
/// * full participation `1.0` → `0.5 · 200 · 1 = 100.0`;
/// * zero notional → `0.0`, not a floor.
///
/// Python measured `10.0, 15.0, 100.0, 0.0` and `31.622776601683793` for
/// `coefficient = 1.0` at `2.5e7` (`= 200·sqrt(0.025)`).
#[test]
fn square_root_impact_matches_the_hand_calculated_bps_and_python() {
    assert_eq!(
        square_root_impact_bps(1e7, 1e9, 200.0, 0.5).expect("valid inputs"),
        10.0
    );
    assert_eq!(
        square_root_impact_bps(4e7, 1e9, 150.0, 0.5).expect("valid inputs"),
        15.0
    );
    assert_eq!(
        square_root_impact_bps(1e9, 1e9, 200.0, 0.5).expect("valid inputs"),
        100.0
    );
    assert_eq!(
        square_root_impact_bps(0.0, 1e9, 200.0, 0.5).expect("valid inputs"),
        0.0
    );
    assert_eq!(
        square_root_impact_bps(2.5e7, 1e9, 200.0, 1.0).expect("valid inputs"),
        31.622_776_601_683_793
    );
}

/// Impact is monotone non-decreasing in size — the property the model exists
/// for.
#[test]
fn square_root_impact_is_monotone_in_order_size() {
    let mut previous = -1.0_f64;
    for step in 0..50 {
        let notional = 1e6 * f64::from(step);
        let impact = square_root_impact_bps(notional, 1e9, 200.0, 0.5).expect("valid inputs");
        assert!(impact >= previous, "impact fell at notional {notional}");
        previous = impact;
    }
}

/// A non-positive ADV is undefined liquidity, so it fails loud instead of
/// dividing by zero; the remaining parameters must be finite and non-negative.
#[test]
fn square_root_impact_refuses_malformed_liquidity_inputs() {
    for bad in [0.0_f64, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                square_root_impact_bps(1e7, bad, 200.0, 0.5),
                Err(KernelError::InvalidParameter { name: "adv", .. })
            ),
            "adv {bad} should be refused"
        );
    }
    assert!(matches!(
        square_root_impact_bps(-1.0, 1e9, 200.0, 0.5),
        Err(KernelError::InvalidParameter {
            name: "notional",
            ..
        })
    ));
    assert!(matches!(
        square_root_impact_bps(1e7, 1e9, f64::NAN, 0.5),
        Err(KernelError::InvalidParameter {
            name: "sigma_daily_bps",
            ..
        })
    ));
    assert!(matches!(
        square_root_impact_bps(1e7, 1e9, 200.0, -0.5),
        Err(KernelError::InvalidParameter {
            name: "coefficient",
            ..
        })
    ));
}

/// Hand: market order = `spread/2 + taker + sqrt-impact`.
///
/// * `10/2 + 1 + 10 = 16.0`;
/// * `12.5/2 + 1 + 15 = 6.25 + 16 = 22.25`;
/// * zero notional still pays `7/2 + 1 = 4.5` (the size-independent terms);
/// * limit order pays only `10/2 = 5.0`.
///
/// Python measured `16.0, 5.0, 4.5, 22.25`.
#[test]
fn size_aware_slippage_matches_the_hand_calculated_components_and_python() {
    let model = SizeAwareSlippageModel::default();
    assert_eq!(model.bouchaud_y(), 0.5);
    assert_eq!(model.taker_impact_bps(), 1.0);

    assert_eq!(
        size_aware_slippage_bps(1e7, 1e9, 200.0, 10.0, true, &model).expect("valid inputs"),
        16.0
    );
    assert_eq!(
        size_aware_slippage_bps(4e7, 1e9, 150.0, 12.5, true, &model).expect("valid inputs"),
        22.25
    );
    assert_eq!(
        size_aware_slippage_bps(0.0, 1e9, 200.0, 7.0, true, &model).expect("valid inputs"),
        4.5
    );
    assert_eq!(
        size_aware_slippage_bps(1e7, 1e9, 200.0, 10.0, false, &model).expect("valid inputs"),
        5.0
    );
}

/// A limit order's slippage does not depend on the liquidity inputs, so that
/// branch answers before validating them — Python's order, preserved. A bad
/// spread is still refused on both branches.
#[test]
fn limit_orders_skip_the_liquidity_validation_but_not_the_spread_check() {
    let model = SizeAwareSlippageModel::default();
    assert_eq!(
        size_aware_slippage_bps(f64::NAN, 0.0, f64::NAN, 9.0, false, &model).expect("limit branch"),
        4.5
    );
    for bad in [-1.0_f64, f64::NAN, f64::INFINITY] {
        for is_market in [true, false] {
            assert!(
                matches!(
                    size_aware_slippage_bps(1e7, 1e9, 200.0, bad, is_market, &model),
                    Err(KernelError::InvalidParameter {
                        name: "spread_bps",
                        ..
                    })
                ),
                "spread {bad} (market = {is_market}) should be refused"
            );
        }
    }
    // A market order with the same malformed liquidity IS refused.
    assert!(
        size_aware_slippage_bps(f64::NAN, 0.0, f64::NAN, 9.0, true, &model).is_err(),
        "market branch must validate the liquidity inputs"
    );
}

/// Model coefficients carry the same non-negative finite contract as the rates.
#[test]
fn slippage_model_refuses_a_malformed_coefficient() {
    assert!(matches!(
        SizeAwareSlippageModel::new(-0.1, 1.0),
        Err(KernelError::InvalidParameter {
            name: "bouchaud_y",
            ..
        })
    ));
    assert!(matches!(
        SizeAwareSlippageModel::new(0.5, f64::NAN),
        Err(KernelError::InvalidParameter {
            name: "taker_impact_bps",
            ..
        })
    ));
    assert!(SizeAwareSlippageModel::new(0.0, 0.0).is_ok());
}

/// Hand at the 1% default ceiling against `ADV = 1e9` → cap `1e7`.
///
/// * request `5e6` → under the ceiling, kept, participation `0.005`, reason
///   `liquidity_ok`;
/// * request `5e7` → capped to `1e7`, participation reported as the **requested**
///   `0.05`, impact of the capped notional `= 0.5·200·sqrt(0.01) = 10.0`,
///   reason `participation_capped`;
/// * request exactly `1e7` → not capped (strict `<`), reason `liquidity_ok`.
///
/// Python measured exactly these dictionaries.
#[test]
fn liquidity_cap_matches_the_hand_calculated_ceiling_and_python() {
    assert_eq!(DEFAULT_MAX_PARTICIPATION_PCT, 1.0);

    let under =
        compute_liquidity_cap(5e6, 1e9, DEFAULT_MAX_PARTICIPATION_PCT, None).expect("valid inputs");
    assert_eq!(under.capped_notional(), 5e6);
    assert_eq!(under.participation_ratio(), 0.005);
    assert_eq!(under.impact_bps_estimate(), None);
    assert_eq!(under.reason(), LiquidityCapReason::LiquidityOk);
    assert_eq!(under.reason().code(), "liquidity_ok");

    let over = compute_liquidity_cap(5e7, 1e9, DEFAULT_MAX_PARTICIPATION_PCT, Some(200.0))
        .expect("valid inputs");
    assert_eq!(over.capped_notional(), 1e7);
    assert_eq!(over.participation_ratio(), 0.05);
    assert_eq!(over.impact_bps_estimate(), Some(10.0));
    assert_eq!(over.reason(), LiquidityCapReason::ParticipationCapped);
    assert_eq!(over.reason().code(), "participation_capped");

    let exact = compute_liquidity_cap(1e7, 1e9, DEFAULT_MAX_PARTICIPATION_PCT, Some(200.0))
        .expect("valid inputs");
    assert_eq!(exact.capped_notional(), 1e7);
    assert_eq!(exact.participation_ratio(), 0.01);
    assert_eq!(exact.impact_bps_estimate(), Some(10.0));
    assert_eq!(exact.reason(), LiquidityCapReason::LiquidityOk);

    // A wider ceiling leaves the same request untouched.
    let wide = compute_liquidity_cap(1e7, 1e9, 2.5, None).expect("valid inputs");
    assert_eq!(wide.capped_notional(), 1e7);
    assert_eq!(wide.reason(), LiquidityCapReason::LiquidityOk);
}

/// Every malformed input is named, and an overflowing ceiling is refused rather
/// than becoming an unbounded one.
#[test]
fn liquidity_cap_refuses_malformed_inputs_and_an_overflowing_ceiling() {
    assert!(matches!(
        compute_liquidity_cap(-1.0, 1e9, 1.0, None),
        Err(KernelError::InvalidParameter {
            name: "base_notional",
            ..
        })
    ));
    for bad in [0.0_f64, -1.0, f64::NAN] {
        assert!(matches!(
            compute_liquidity_cap(1e7, bad, 1.0, None),
            Err(KernelError::InvalidParameter { name: "adv", .. })
        ));
        assert!(matches!(
            compute_liquidity_cap(1e7, 1e9, bad, None),
            Err(KernelError::InvalidParameter {
                name: "max_participation_pct",
                ..
            })
        ));
    }
    assert!(matches!(
        compute_liquidity_cap(1e7, f64::MAX, f64::MAX, None),
        Err(KernelError::InvalidParameter {
            name: "max_participation_pct",
            ..
        })
    ));
    assert!(matches!(
        compute_liquidity_cap(1e7, 1e9, 1.0, Some(-1.0)),
        Err(KernelError::InvalidParameter {
            name: "sigma_daily_bps",
            ..
        })
    ));
}

// ======================================================== setup geometry

/// Hand: `k · atr`. `1.5 · 2.0 = 3.0`; `0.8 · 1.3 = 1.04`. Absent, non-finite or
/// non-positive inputs give `0.0` — "no floor", not "a floor of zero width".
/// Python measured `3.0`, `1.04` and `0.0` for every degenerate case.
#[test]
fn stop_atr_floor_distance_matches_the_hand_calculation_and_python() {
    assert_eq!(stop_atr_floor_distance(Some(2.0), 1.5), 3.0);
    assert_eq!(stop_atr_floor_distance(Some(1.3), 0.8), 1.04);

    for (atr, k) in [
        (None, 1.5_f64),
        (Some(0.0), 1.5),
        (Some(-2.0), 1.5),
        (Some(f64::NAN), 1.5),
        (Some(f64::INFINITY), 1.5),
        (Some(2.0), 0.0),
        (Some(2.0), -1.0),
        (Some(2.0), f64::NAN),
    ] {
        assert_eq!(
            stop_atr_floor_distance(atr, k),
            0.0,
            "atr {atr:?}, k {k} must disable the floor"
        );
    }
}

/// Hand at scale 2, `entry = 100.00`, `atr = 2.00`, `k = 1.5` → floor distance
/// `3.0`, floor stop `97.00`.
///
/// * `stop = 98.00` is tighter than the floor → widened to `97.00`, `floored`;
/// * `stop = 90.00` is already wider → untouched, `floor_distance` still `3.0`;
/// * `stop = 97.00` sits exactly on the floor → untouched (the comparison is
///   strict `<`, so the floor never re-rounds a stop it did not move);
/// * `atr = None` → untouched, `floor_distance = 0.0`.
///
/// Python measured `97.0/True`, `90.0/False`, `97.0/False`, `98.0/False`.
#[test]
fn apply_stop_atr_floor_widens_only_and_matches_python() {
    let entry = p2(10_000);

    let widened =
        apply_stop_atr_floor(entry, p2(9_800), Some(2.0), 1.5, RoundMode::Down).expect("one grid");
    assert!(widened.floored());
    assert_eq!(widened.stop_stat(), 97.0);
    assert_eq!(widened.stop_price(), p2(9_700));
    assert_eq!(widened.floor_distance(), 3.0);

    let already_wider =
        apply_stop_atr_floor(entry, p2(9_000), Some(2.0), 1.5, RoundMode::Down).expect("one grid");
    assert!(!already_wider.floored());
    assert_eq!(already_wider.stop_stat(), 90.0);
    assert_eq!(already_wider.stop_price(), p2(9_000));
    assert_eq!(already_wider.floor_distance(), 3.0);

    let on_the_floor =
        apply_stop_atr_floor(entry, p2(9_700), Some(2.0), 1.5, RoundMode::Down).expect("one grid");
    assert!(!on_the_floor.floored());
    assert_eq!(on_the_floor.stop_price(), p2(9_700));
    assert_eq!(on_the_floor.floor_distance(), 3.0);

    let no_atr =
        apply_stop_atr_floor(entry, p2(9_800), None, 1.5, RoundMode::Down).expect("one grid");
    assert!(!no_atr.floored());
    assert_eq!(no_atr.stop_stat(), 98.0);
    assert_eq!(no_atr.stop_price(), p2(9_800));
    assert_eq!(no_atr.floor_distance(), 0.0);
}

/// The rounding mode is the caller's risk decision, so an off-grid floored stop
/// must land differently under `Down` and `Up`.
///
/// Hand at scale 2: `entry = 123.45`, `atr = 1.3`, `k = 0.8` → distance `1.04`,
/// floor stop `122.41`. Against `stop = 122.50` the floor widens to `122.41`,
/// which is exactly on the 0.01 grid — so a *finer* case is used for the mode:
/// `k = 0.75`, distance `0.975`, floor stop `122.475` → `122.47` down,
/// `122.48` up, `122.48` nearest (an exact half goes away from zero).
#[test]
fn apply_stop_atr_floor_honours_the_rounding_mode() {
    let entry = p2(12_345);
    let stop = p2(12_300);

    let down =
        apply_stop_atr_floor(entry, stop, Some(1.3), 0.75, RoundMode::Down).expect("one grid");
    assert!(down.floored());
    assert!(
        close(down.stop_stat(), 122.475, EPS),
        "{}",
        down.stop_stat()
    );
    assert_eq!(down.stop_price(), p2(12_247));

    let up = apply_stop_atr_floor(entry, stop, Some(1.3), 0.75, RoundMode::Up).expect("one grid");
    assert_eq!(up.stop_price(), p2(12_248));

    let nearest =
        apply_stop_atr_floor(entry, stop, Some(1.3), 0.75, RoundMode::Nearest).expect("one grid");
    assert_eq!(nearest.stop_price(), p2(12_248));

    // Python parity on the module's own fixture: entry 123.45, stop 121.00,
    // atr 1.3, k 0.8 -> distance 1.04, floor stop 122.41 > 121.00, so the stop
    // is NOT widened (Python: stop=121.0 widened=False dist=1.04).
    let untouched =
        apply_stop_atr_floor(entry, p2(12_100), Some(1.3), 0.8, RoundMode::Down).expect("one grid");
    assert!(!untouched.floored());
    assert_eq!(untouched.stop_price(), p2(12_100));
    assert!(close(untouched.floor_distance(), 1.04, EPS));
}

/// Entry and stop from two tick grids cannot be subtracted.
#[test]
fn apply_stop_atr_floor_refuses_mixed_scales() {
    assert!(matches!(
        apply_stop_atr_floor(p2(10_000), p0(98), Some(2.0), 1.5, RoundMode::Down),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    ));
}

/// Every token below was measured from Python `repr(float)` on 3.12.10. The
/// cases cover both format switches (`decpt <= -4`, `decpt > 16`), the forced
/// two-digit exponent, the `.0` suffix, negative zero, and the subnormal /
/// maximum extremes.
#[test]
fn fp_num_reproduces_cpython_float_repr_byte_for_byte() {
    for (value, token) in [
        (1.0_f64, "1.0"),
        (3.0, "3.0"),
        (0.5, "0.5"),
        (123.45, "123.45"),
        (-123.456, "-123.456"),
        (-0.0, "-0.0"),
        (0.0, "0.0"),
        (100.0, "100.0"),
        (1234567.0, "1234567.0"),
        (0.0001, "0.0001"),
        (1e-5, "1e-05"),
        (2.5e-5, "2.5e-05"),
        (1e-300, "1e-300"),
        (5e-324, "5e-324"),
        (1e15, "1000000000000000.0"),
        (9999999999999998.0, "9999999999999998.0"),
        (1e16, "1e+16"),
        (12345678901234567.0, "1.2345678901234568e+16"),
        (1e17, "1e+17"),
        (1e100, "1e+100"),
        (1.7976931348623157e308, "1.7976931348623157e+308"),
        (0.1 + 0.2, "0.30000000000000004"),
        // An exact tie between two shortest candidates goes to the even digit,
        // as CPython's `repr` breaks it (Rust's `{:e}` rounded it up). The values
        // are sums of exact literals: a literal with its exact tail would trip
        // clippy's excessive_precision.
        (64.0 + 0.000_030_517_578_125, "64.00003051757812"),
        (-(64.0 + 0.000_030_517_578_125), "-64.00003051757812"),
        (1_778_145_600_000_000.0 + 0.25, "1778145600000000.2"),
        (-(1_125_899_906_842_625.0 + 0.25), "-1125899906842625.2"),
        (4_503_599_627_370_495.0 + 0.5, "4503599627370495.5"),
    ] {
        assert_eq!(fp_num(Some(value)), token, "repr of {value:e}");
    }

    // Absent and non-finite coordinates are both "no coordinate".
    assert_eq!(fp_num(None), "~");
    assert_eq!(fp_num(Some(f64::NAN)), "~");
    assert_eq!(fp_num(Some(f64::INFINITY)), "~");
    assert_eq!(fp_num(Some(f64::NEG_INFINITY)), "~");
}

/// The five fingerprints below were produced by the Python original
/// (`plan_coordinate_fingerprint`, 2026-09-20). They pin the schema marker, the
/// `\x1f` field framing, the `\x1e` token framing, the empty-string-as-absent
/// rule and the 16-character truncation all at once — a change to any of them
/// moves the hex.
#[test]
fn plan_coordinate_fingerprint_matches_python_hex() {
    assert_eq!(PLAN_FINGERPRINT_SCHEMA, "plan_coords.v1");

    assert_eq!(
        plan_coordinate_fingerprint(
            Some("ORB"),
            Some(100.0),
            None,
            Some(98.0),
            Some(110.0),
            &["close_below_stop", "vwap_lost"],
        ),
        "7aab01a080e94b11"
    );
    assert_eq!(
        plan_coordinate_fingerprint(None, None, None, None, None, &[]),
        "2a38cba4ac27801e"
    );
    // An empty setup string is absent, exactly like `None` (Python `setup or "~"`).
    assert_eq!(
        plan_coordinate_fingerprint(Some(""), Some(1.0), Some(2.0), Some(0.5), None, &["x"]),
        "d44a475521503598"
    );
    // A NaN target is not a coordinate.
    assert_eq!(
        plan_coordinate_fingerprint(
            Some("VWAP_RECLAIM"),
            Some(123.45),
            Some(120.0),
            Some(118.75),
            Some(f64::NAN),
            &[],
        ),
        "38b01397f819452b"
    );
    // Both repr format switches inside one payload.
    assert_eq!(
        plan_coordinate_fingerprint(
            Some("SWING"),
            Some(1e16),
            Some(1e-5),
            Some(0.0001),
            Some(-0.0),
            &["a", "b", "c"],
        ),
        "c465ba936c0d3371"
    );
}

/// Identity, not summary: the same coordinates fingerprint identically, and any
/// single change — including the *order* of the invalidation tokens, and a
/// sub-tick price move — moves the hex.
#[test]
fn plan_coordinate_fingerprint_separates_every_axis() {
    let base = plan_coordinate_fingerprint(
        Some("ORB"),
        Some(100.0),
        None,
        Some(98.0),
        Some(110.0),
        &["a", "b"],
    );
    assert_eq!(base.len(), 16);
    assert_eq!(
        base,
        plan_coordinate_fingerprint(
            Some("ORB"),
            Some(100.0),
            None,
            Some(98.0),
            Some(110.0),
            &["a", "b"],
        ),
        "same input must give the same fingerprint"
    );

    let reordered = plan_coordinate_fingerprint(
        Some("ORB"),
        Some(100.0),
        None,
        Some(98.0),
        Some(110.0),
        &["b", "a"],
    );
    assert_ne!(
        base, reordered,
        "token order is itself evidence of a re-key"
    );

    let sub_tick = plan_coordinate_fingerprint(
        Some("ORB"),
        Some(100.000_000_000_000_01),
        None,
        Some(98.0),
        Some(110.0),
        &["a", "b"],
    );
    assert_ne!(base, sub_tick, "a sub-tick move must not hide in the hash");

    // "no entry2" and "entry2 == 0" are different plans.
    let zero_entry2 = plan_coordinate_fingerprint(
        Some("ORB"),
        Some(100.0),
        Some(0.0),
        Some(98.0),
        Some(110.0),
        &["a", "b"],
    );
    assert_ne!(base, zero_entry2);
}
