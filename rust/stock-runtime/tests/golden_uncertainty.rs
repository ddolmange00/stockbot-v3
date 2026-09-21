//! Statistical-uncertainty goldens (`plan/impl/IMP-70-VALIDATION.md` §14,
//! `STRATEGY.md` §11, `PLAN.md` S8 §G).
//!
//! The rows worth pinning are the ones a reviewer cannot check by reading:
//! that the normal CDF and its inverse agree with the published quantiles a
//! confidence interval and a Deflated Sharpe Ratio are read against, that four
//! trades held over the same window count as one observation and not four, that
//! twenty trades on one symbol are worth `k`-bounded fraction of twenty, that
//! the whole report is bit-identical however the caller ordered the trades, and
//! that the Deflated Sharpe expression evaluates to a number a reader can
//! reproduce by hand on a cohort whose moments are exact.
//!
//! The DSR fixture is chosen so that every input to the expression is an exact
//! small rational: `R = {2, 0, 2, 0}` gives `mean = 1`, `m₂ = 1`, `m₃ = 0`,
//! `m₄ = 1`, hence `SR = 1`, `γ₃ = 0`, `γ₄ = 1`, and the variance term
//! `1 − γ₃·SR + ((γ₄−1)/4)·SR²` collapses to exactly `1`. What is left is
//! `Φ((SR − SR₀)·√(T−1))`, which the test evaluates two ways: against the
//! module's own `Φ` and against a pinned literal.

use stock_runtime::error::TrialError;
use stock_runtime::uncertainty::{
    CI_Z_95, ClusterProfileWire, DsrInput, EULER_MASCHERONI, Pbo, SHRINKAGE_K, SectorId,
    TradeSample, TradeSampleDraft, UNCERTAINTY_METHOD_VERSION, UncertaintyReport,
    UncertaintyReportWire, standard_normal_cdf, standard_normal_quantile,
};

use stock_domain::instrument::InstrumentId;

// ── fixtures ─────────────────────────────────────────────────────────────────

/// One nanosecond-denominated day, the unit every instant fixture is built in.
const DAY: i64 = 86_400_000_000_000;

/// Epoch nanoseconds of `days` days.
const fn days(days: i64) -> i64 {
    days * DAY
}

/// Tolerance for a statistic compared against an independently computed value.
///
/// Well above the `1.4e-15` the CDF is accurate to and far below anything a
/// promotion gate can distinguish.
const EPS: f64 = 1e-9;

fn sample(
    instrument: &str,
    sector: &str,
    r_multiple: f64,
    open_day: i64,
    close_day: i64,
) -> TradeSample {
    TradeSample::try_from(TradeSampleDraft {
        closed_at_ns: days(close_day),
        instrument_id: InstrumentId::new(instrument).expect("instrument id"),
        sector_id: SectorId::new(sector).expect("sector id"),
        r_multiple,
        open_ns: days(open_day),
        close_ns: days(close_day),
    })
    .expect("trade sample")
}

/// Four independent trades: four instruments, four sectors, no two held at the
/// same time. `R = {2, 0, 2, 0}` — the exact-moment fixture the module doc
/// describes.
fn independent_cohort() -> Vec<TradeSample> {
    vec![
        sample("KR-000000001", "sec-a", 2.0, 10, 11),
        sample("KR-000000002", "sec-b", 0.0, 20, 21),
        sample("KR-000000003", "sec-c", 2.0, 30, 31),
        sample("KR-000000004", "sec-d", 0.0, 40, 41),
    ]
}

/// The same four results, but every trade held over the same window.
fn concurrent_cohort() -> Vec<TradeSample> {
    vec![
        sample("KR-000000001", "sec-a", 2.0, 10, 20),
        sample("KR-000000002", "sec-b", 0.0, 10, 20),
        sample("KR-000000003", "sec-c", 2.0, 10, 20),
        sample("KR-000000004", "sec-d", 0.0, 10, 20),
    ]
}

/// Five results whose order statistics are exact: `R = {−2, −1, 0, 1, 6}`, one
/// instrument and one sector each, held one at a time.
///
/// Odd `n`, so the median lands on an order statistic rather than between two,
/// and the worst decile is `⌊5/10⌋ → 1` trade.
fn odd_cohort() -> Vec<TradeSample> {
    vec![
        sample("KR-000000001", "sec-a", -2.0, 10, 11),
        sample("KR-000000002", "sec-b", -1.0, 20, 21),
        sample("KR-000000003", "sec-c", 0.0, 30, 31),
        sample("KR-000000004", "sec-d", 1.0, 40, 41),
        sample("KR-000000005", "sec-e", 6.0, 50, 51),
    ]
}

/// Twenty results `R = 1 … 20`, one instrument and one sector each, held one at
/// a time — the smallest cohort whose worst decile holds two trades.
fn twenty_cohort() -> Vec<TradeSample> {
    (1..=20_i64)
        .map(|index| {
            sample(
                &format!("KR-{index:09}"),
                &format!("sec-{index:02}"),
                index as f64,
                index * 2,
                index * 2 + 1,
            )
        })
        .collect()
}

/// A document whose every field passes validation, so a test can move exactly
/// one axis and know which one the refusal came from.
///
/// The numbers are [`independent_cohort`]'s: four independent trades,
/// `R = {2, 0, 2, 0}`.
fn valid_wire() -> UncertaintyReportWire {
    UncertaintyReportWire {
        raw_n: 4,
        clusters: ClusterProfileWire {
            max_concurrency: 1,
            max_instrument_repeats: 1,
            max_sector_share: 0.25,
            concurrency_weighted_n: 4.0,
            instrument_shrunk_n: 4.0,
            effective_n: 4.0,
        },
        mean_r: 1.0,
        median_r: 1.0,
        p10_r: 0.0,
        p90_r: 2.0,
        tail_loss: 0.0,
        sharpe: 1.0,
        skewness: 0.0,
        kurtosis: 1.0,
        top_trade_share: 0.5,
        ci_low: -0.1,
        ci_high: 2.1,
        dsr: 0.95,
        pbo: 0.1,
        method_version: UNCERTAINTY_METHOD_VERSION.to_string(),
    }
}

fn dsr(trials: u32, variance: f64) -> DsrInput {
    DsrInput::new(trials, variance).expect("dsr input")
}

fn pbo(value: f64) -> Pbo {
    Pbo::new(value).expect("pbo")
}

fn report(samples: &[TradeSample]) -> UncertaintyReport {
    UncertaintyReport::compute(samples, dsr(1, 0.0), pbo(0.1)).expect("report")
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= EPS
}

// ── normal distribution ──────────────────────────────────────────────────────

/// The CDF against values a reader can look up, not against itself.
#[test]
fn normal_cdf_pins_published_values() {
    for (z, expected) in [
        (0.0_f64, 0.5_f64),
        (1.0, 0.841_344_746_068_543),
        (-1.0, 0.158_655_253_931_457),
        (1.959_963_984_540_054, 0.975),
        (2.5, 0.993_790_334_674_224),
        (-3.0, 0.001_349_898_031_630_1),
    ] {
        let found = standard_normal_cdf(z);
        assert!(
            (found - expected).abs() <= 1e-12,
            "Φ({z}) = {found}, expected {expected}"
        );
    }
}

/// The quantile against the two textbook points, and against the constant the
/// confidence interval is built on.
#[test]
fn normal_quantile_pins_published_values() {
    for (p, expected) in [
        (0.975_f64, 1.959_963_984_540_054_f64),
        (0.95, 1.644_853_626_951_472),
        (0.5, 0.0),
        (0.9, 1.281_551_565_544_6),
    ] {
        let found = standard_normal_quantile(p).expect("quantile");
        assert!(
            (found - expected).abs() <= EPS,
            "Φ⁻¹({p}) = {found}, expected {expected}"
        );
    }
}

/// `CI_Z_95` is the same number the quantile produces — the constant cannot
/// drift away from the function.
#[test]
fn ci_z_95_constant_matches_the_quantile() {
    let computed = standard_normal_quantile(0.975).expect("quantile");
    assert!(close(computed, CI_Z_95), "{computed} vs {CI_Z_95}");
}

/// The quantile refuses the endpoints rather than returning an infinity that
/// would flow into a gate.
#[test]
fn quantile_refuses_anything_that_is_not_an_interior_probability() {
    for p in [0.0, 1.0, -0.1, 1.1, f64::NAN, f64::INFINITY] {
        let refused = standard_normal_quantile(p).expect_err("must refuse");
        assert!(matches!(refused, TrialError::InvalidField { .. }), "{p}");
    }
}

// ── effective n ──────────────────────────────────────────────────────────────

/// Four trades that share nothing count four times.
#[test]
fn independent_trades_each_count_once() {
    let clusters = report(&independent_cohort()).clusters();

    assert_eq!(clusters.max_concurrency(), 1);
    assert_eq!(clusters.max_instrument_repeats(), 1);
    assert!(close(clusters.max_sector_share(), 0.25));
    assert!(close(clusters.concurrency_weighted_n(), 4.0));
    assert!(close(clusters.instrument_shrunk_n(), 4.0));
    assert!(close(clusters.effective_n(), 4.0));
}

/// Four trades held over one window are one observation — §14's *overlapping
/// holding* axis, at its limit.
#[test]
fn fully_overlapping_holdings_are_one_sample() {
    let clusters = report(&concurrent_cohort()).clusters();

    assert_eq!(clusters.max_concurrency(), 4);
    assert!(close(clusters.concurrency_weighted_n(), 1.0));
    assert!(close(clusters.effective_n(), 1.0));
}

/// Trades that merely touch — one closing exactly when the next opens — were
/// never concurrent.
#[test]
fn touching_holdings_do_not_overlap() {
    let cohort = vec![
        sample("KR-000000001", "sec-a", 1.0, 10, 20),
        sample("KR-000000002", "sec-b", -1.0, 20, 30),
    ];

    let clusters = report(&cohort).clusters();
    assert_eq!(clusters.max_concurrency(), 1);
    assert!(close(clusters.effective_n(), 2.0));
}

/// Twenty non-overlapping trades on one symbol shrink twice — once for the
/// repeats, once because one symbol is also one sector. Both stages are pinned,
/// so a change to either is visible.
#[test]
fn same_symbol_repeats_shrink_toward_k() {
    let cohort: Vec<TradeSample> = (0..20)
        .map(|index| {
            let open = 10 + index * 2;
            let r = if index % 2 == 0 { 2.0 } else { -1.0 };
            sample("KR-000000001", "sec-a", r, open, open + 1)
        })
        .collect();

    let clusters = report(&cohort).clusters();

    assert_eq!(clusters.max_instrument_repeats(), 20);
    assert!(close(clusters.max_sector_share(), 1.0));
    assert!(close(clusters.concurrency_weighted_n(), 20.0));
    // 20·k/(k + 19) = 200/29
    let instrument = 20.0 * SHRINKAGE_K / (SHRINKAGE_K + 19.0);
    assert!(close(clusters.instrument_shrunk_n(), instrument));
    assert!(close(clusters.instrument_shrunk_n(), 6.896_551_724_137_931));
    // shrink(200/29) again, because the single sector is the same cluster.
    let sector = instrument * SHRINKAGE_K / (SHRINKAGE_K + instrument - 1.0);
    assert!(close(clusters.effective_n(), sector));
    assert!(close(clusters.effective_n(), 4.338_394_793_926_247_5));
}

/// The three stages never increase, and the effective size stays inside
/// `[1, raw_n]` — the bound the wire validation also enforces.
#[test]
fn shrinkage_stages_never_increase() {
    let mixed = vec![
        sample("KR-000000001", "sec-a", 3.0, 10, 30),
        sample("KR-000000001", "sec-a", -1.0, 20, 40),
        sample("KR-000000002", "sec-a", 1.0, 25, 26),
        sample("KR-000000003", "sec-b", -1.0, 50, 51),
        sample("KR-000000004", "sec-c", 2.0, 60, 90),
        sample("KR-000000005", "sec-c", -1.0, 70, 80),
    ];

    let found = report(&mixed);
    let clusters = found.clusters();
    assert!(clusters.concurrency_weighted_n() <= f64::from(found.raw_n()));
    assert!(clusters.instrument_shrunk_n() <= clusters.concurrency_weighted_n());
    assert!(clusters.effective_n() <= clusters.instrument_shrunk_n());
    assert!(clusters.effective_n() >= 1.0);
    assert_eq!(clusters.max_concurrency(), 3);
    assert_eq!(clusters.max_instrument_repeats(), 2);
    assert!(close(clusters.max_sector_share(), 0.5));
}

// ── determinism ──────────────────────────────────────────────────────────────

/// Two callers holding the same trades in different orders get the *same bits*,
/// not merely close numbers.
#[test]
fn the_report_is_independent_of_input_order() {
    let forward = independent_cohort();
    let mut reversed = forward.clone();
    reversed.reverse();
    let mut rotated = forward.clone();
    rotated.rotate_left(1);

    let baseline = UncertaintyReport::compute(&forward, dsr(7, 0.25), pbo(0.12)).expect("forward");
    for permuted in [reversed, rotated] {
        let other = UncertaintyReport::compute(&permuted, dsr(7, 0.25), pbo(0.12)).expect("other");
        assert_eq!(baseline, other);
    }
}

// ── top trade share ──────────────────────────────────────────────────────────

/// `max|R| / Σ|R|`, on a cohort whose absolute contributions are exact.
#[test]
fn top_trade_share_is_the_largest_absolute_contribution() {
    let cohort = vec![
        sample("KR-000000001", "sec-a", 3.0, 10, 11),
        sample("KR-000000002", "sec-b", -1.0, 20, 21),
        sample("KR-000000003", "sec-c", 1.0, 30, 31),
        sample("KR-000000004", "sec-d", 1.0, 40, 41),
    ];

    // Σ|R| = 6, max = 3.
    assert!(close(report(&cohort).top_trade_share(), 0.5));
    // The exact-moment fixture: Σ|R| = 4, max = 2.
    assert!(close(report(&independent_cohort()).top_trade_share(), 0.5));
}

/// A loss counts toward concentration exactly as a win does — the axis is about
/// how much of the result came from one trade, not about which way it went.
#[test]
fn a_single_large_loss_concentrates_the_cohort() {
    let cohort = vec![
        sample("KR-000000001", "sec-a", -9.0, 10, 11),
        sample("KR-000000002", "sec-b", 0.5, 20, 21),
        sample("KR-000000003", "sec-c", 0.5, 30, 31),
    ];

    assert!(close(report(&cohort).top_trade_share(), 0.9));
}

// ── confidence interval ──────────────────────────────────────────────────────

/// `mean ± Φ⁻¹(0.975)·s/√effective_n`, pinned against the arithmetic a reader
/// can redo: `mean = 1`, `s² = 4/3`, `effective_n = 4`.
#[test]
fn the_confidence_interval_pins_the_normal_approximation() {
    let found = report(&independent_cohort());

    assert!(close(found.mean_r(), 1.0));
    let deviation = (4.0_f64 / 3.0).sqrt();
    let half = CI_Z_95 * deviation / 4.0_f64.sqrt();
    assert!(close(found.ci_low(), 1.0 - half));
    assert!(close(found.ci_high(), 1.0 + half));
    assert!(close(found.ci_low(), -0.131_585_734_076_171_47));
    assert!(close(found.ci_high(), 2.131_585_734_076_171_7));
}

/// The same results held concurrently produce a wider interval, because the
/// standard error divides by the effective sample size and not the raw one.
/// This is the whole reason §14 lists effective n.
#[test]
fn overlapping_holdings_widen_the_interval() {
    let independent = report(&independent_cohort());
    let concurrent = report(&concurrent_cohort());

    assert!(close(independent.mean_r(), concurrent.mean_r()));
    assert_eq!(independent.raw_n(), concurrent.raw_n());
    let independent_width = independent.ci_high() - independent.ci_low();
    let concurrent_width = concurrent.ci_high() - concurrent.ci_low();
    assert!(
        concurrent_width > independent_width * 1.9,
        "{concurrent_width} vs {independent_width}"
    );
}

// ── deflated Sharpe ──────────────────────────────────────────────────────────

/// A family of one has nothing to deflate: the expected maximum of a single
/// draw from a zero-mean null is zero.
#[test]
fn a_single_trial_family_has_no_expected_maximum() {
    let found = dsr(1, 4.0).expected_max_sharpe().expect("sr0");
    assert!(close(found, 0.0), "{found}");
}

/// At `N = 2` the first term vanishes exactly — `Φ⁻¹(1 − 1/2) = Φ⁻¹(0.5) = 0` —
/// so the value isolates the Euler–Mascheroni weight on the second term. Pinned
/// both by composition and by literal.
#[test]
fn expected_max_sharpe_isolates_the_euler_term_at_two_trials() {
    let input = dsr(2, 0.25);
    let found = input.expected_max_sharpe().expect("sr0");

    let tail = standard_normal_quantile(1.0 - 1.0 / (2.0 * core::f64::consts::E)).expect("tail");
    let expected = 0.25_f64.sqrt() * EULER_MASCHERONI * tail;
    assert!(close(found, expected), "{found} vs {expected}");
    assert!(close(found, 0.259_877_672_140_296_94), "{found}");
}

/// More configurations searched, higher the bar a winner must clear.
#[test]
fn expected_max_sharpe_grows_with_the_family() {
    let mut previous = f64::NEG_INFINITY;
    for trials in [2_u32, 10, 100, 1_000] {
        let found = dsr(trials, 0.25).expected_max_sharpe().expect("sr0");
        assert!(found > previous, "{trials}: {found} <= {previous}");
        previous = found;
    }
}

/// A variance of zero across the family means every sibling scored the same, so
/// search bought nothing and there is nothing to deflate.
#[test]
fn a_zero_variance_family_deflates_by_nothing() {
    assert!(close(
        dsr(500, 0.0).expected_max_sharpe().expect("sr0"),
        0.0
    ));
}

/// The Deflated Sharpe expression on the exact-moment cohort:
/// `SR = 1`, `γ₃ = 0`, `γ₄ = 1` ⇒ variance term `= 1`, `T = 4`, `SR₀ = 0` ⇒
/// `DSR = Φ(√3)`.
#[test]
fn dsr_pins_the_bailey_lopez_de_prado_expression() {
    let found =
        UncertaintyReport::compute(&independent_cohort(), dsr(1, 0.0), pbo(0.05)).expect("report");

    assert!(close(found.sharpe(), 1.0), "{}", found.sharpe());
    assert!(close(found.skewness(), 0.0), "{}", found.skewness());
    assert!(close(found.kurtosis(), 1.0), "{}", found.kurtosis());

    let expected = standard_normal_cdf(3.0_f64.sqrt());
    assert!(
        close(found.dsr(), expected),
        "{} vs {expected}",
        found.dsr()
    );
    assert!(
        close(found.dsr(), 0.958_367_741_668_224_9),
        "{}",
        found.dsr()
    );
}

/// The same cohort, deflated by a family of two: `DSR = Φ((1 − SR₀)·√3)` with
/// `SR₀` from the test above.
#[test]
fn dsr_falls_once_the_family_is_counted() {
    let deflated =
        UncertaintyReport::compute(&independent_cohort(), dsr(2, 0.25), pbo(0.05)).expect("report");
    let undeflated =
        UncertaintyReport::compute(&independent_cohort(), dsr(1, 0.0), pbo(0.05)).expect("report");

    let expected_max = dsr(2, 0.25).expected_max_sharpe().expect("sr0");
    let expected = standard_normal_cdf((1.0 - expected_max) * 3.0_f64.sqrt());
    assert!(close(deflated.dsr(), expected));
    assert!(close(deflated.dsr(), 0.900_066_306_537_102_4));
    assert!(deflated.dsr() < undeflated.dsr());
}

/// PBO is carried, not derived: what goes in comes out.
#[test]
fn pbo_is_carried_through_unchanged() {
    let found =
        UncertaintyReport::compute(&independent_cohort(), dsr(1, 0.0), pbo(0.17)).expect("report");
    assert!(close(found.pbo(), 0.17));
}

// ── refusals ─────────────────────────────────────────────────────────────────

/// NaN and infinity never become a trade result.
#[test]
fn a_non_finite_r_multiple_is_refused() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let refused = TradeSample::try_from(TradeSampleDraft {
            closed_at_ns: days(11),
            instrument_id: InstrumentId::new("KR-000000001").expect("instrument id"),
            sector_id: SectorId::new("sec-a").expect("sector id"),
            r_multiple: value,
            open_ns: days(10),
            close_ns: days(11),
        })
        .expect_err("must refuse");
        assert_eq!(
            refused,
            TrialError::InvalidField {
                field: "trade_sample.r_multiple".to_string(),
                reason: "must be finite: NaN and infinity are not results".to_string(),
            }
        );
    }
}

/// A holding period that runs backwards, and a close stamp that precedes the
/// end of the holding, are both refused rather than normalised.
#[test]
fn an_impossible_holding_period_is_refused() {
    let backwards = TradeSample::try_from(TradeSampleDraft {
        closed_at_ns: days(30),
        instrument_id: InstrumentId::new("KR-000000001").expect("instrument id"),
        sector_id: SectorId::new("sec-a").expect("sector id"),
        r_multiple: 1.0,
        open_ns: days(20),
        close_ns: days(10),
    })
    .expect_err("backwards holding");
    assert!(matches!(
        backwards,
        TrialError::InvalidField { ref field, .. } if field == "trade_sample.close_ns"
    ));

    let early_stamp = TradeSample::try_from(TradeSampleDraft {
        closed_at_ns: days(10),
        instrument_id: InstrumentId::new("KR-000000001").expect("instrument id"),
        sector_id: SectorId::new("sec-a").expect("sector id"),
        r_multiple: 1.0,
        open_ns: days(10),
        close_ns: days(20),
    })
    .expect_err("early close stamp");
    assert!(matches!(
        early_stamp,
        TrialError::InvalidField { ref field, .. } if field == "trade_sample.closed_at_ns"
    ));
}

/// A blank sector is not a sector.
#[test]
fn a_blank_sector_is_refused() {
    for value in ["", "   "] {
        assert!(SectorId::new(value).is_err(), "{value:?}");
    }
}

/// PBO is a probability or it is refused; there is no clamping.
#[test]
fn pbo_outside_the_unit_interval_is_refused() {
    for value in [-0.000_1, 1.000_1, f64::NAN, f64::INFINITY] {
        assert!(Pbo::new(value).is_err(), "{value}");
    }
    assert!(Pbo::new(0.0).is_ok());
    assert!(Pbo::new(1.0).is_ok());
}

/// A cohort produced by no registered execution does not exist, and a variance
/// is neither negative nor NaN.
#[test]
fn dsr_input_refuses_an_empty_family_or_an_impossible_variance() {
    assert!(DsrInput::new(0, 1.0).is_err());
    for variance in [-0.000_1, f64::NAN, f64::INFINITY] {
        assert!(DsrInput::new(5, variance).is_err(), "{variance}");
    }
}

/// A cohort with no dispersion has no Sharpe ratio, and saying so is not the
/// same as reporting zero.
#[test]
fn a_cohort_with_no_dispersion_is_refused() {
    let flat = vec![
        sample("KR-000000001", "sec-a", 1.0, 10, 11),
        sample("KR-000000002", "sec-b", 1.0, 20, 21),
    ];
    let refused = UncertaintyReport::compute(&flat, dsr(1, 0.0), pbo(0.1)).expect_err("flat");
    assert!(matches!(
        refused,
        TrialError::InvalidField { ref field, .. } if field == "uncertainty_report.sharpe"
    ));

    let zeros = vec![
        sample("KR-000000001", "sec-a", 0.0, 10, 11),
        sample("KR-000000002", "sec-b", 0.0, 20, 21),
    ];
    assert!(UncertaintyReport::compute(&zeros, dsr(1, 0.0), pbo(0.1)).is_err());
}

/// One trade is not a cohort; neither is none.
#[test]
fn a_cohort_needs_at_least_two_trades() {
    for cohort in [
        Vec::new(),
        vec![sample("KR-000000001", "sec-a", 1.0, 10, 11)],
    ] {
        let refused =
            UncertaintyReport::compute(&cohort, dsr(1, 0.0), pbo(0.1)).expect_err("too small");
        assert!(matches!(
            refused,
            TrialError::InvalidField { ref field, .. } if field == "uncertainty_report.raw_n"
        ));
    }
}

// ── serde ────────────────────────────────────────────────────────────────────

/// A trade survives a JSON round trip unchanged, and an unknown field is
/// refused rather than ignored.
#[test]
fn trade_sample_round_trips() {
    let original = sample("KR-000000001", "sec-a", 1.25, 10, 11);
    let text = serde_json::to_string(&original).expect("serialize");
    let restored: TradeSample = serde_json::from_str(&text).expect("deserialize");
    assert_eq!(original, restored);

    let extra = text.replace('{', "{\"slippage\": 1,");
    assert!(serde_json::from_str::<TradeSample>(&extra).is_err());
}

/// A report survives a JSON round trip unchanged.
#[test]
fn report_round_trips() {
    let original =
        UncertaintyReport::compute(&independent_cohort(), dsr(9, 0.16), pbo(0.08)).expect("report");
    let text = serde_json::to_string(&original).expect("serialize");
    let restored: UncertaintyReport = serde_json::from_str(&text).expect("deserialize");
    assert_eq!(original, restored);
}

/// A hand-written document cannot claim an effective sample size its own stages
/// or its raw count contradict.
#[test]
fn a_report_document_cannot_invent_an_effective_n() {
    // The fixture itself passes, so every refusal below is the axis it moved.
    assert!(UncertaintyReport::try_from(valid_wire()).is_ok());

    let inflated = UncertaintyReportWire {
        clusters: ClusterProfileWire {
            effective_n: 9.0,
            ..valid_wire().clusters
        },
        ..valid_wire()
    };
    assert!(UncertaintyReport::try_from(inflated).is_err());

    let backwards_interval = UncertaintyReportWire {
        ci_low: 2.1,
        ci_high: -0.1,
        ..valid_wire()
    };
    assert!(UncertaintyReport::try_from(backwards_interval).is_err());
}

/// A probability outside `[0, 1]` in a document is refused on the way in, so a
/// gate never compares against one.
#[test]
fn a_report_document_cannot_carry_an_impossible_probability() {
    for (dsr_value, pbo_value) in [(1.5_f64, 0.1_f64), (0.9, -0.2)] {
        let wire = UncertaintyReportWire {
            dsr: dsr_value,
            pbo: pbo_value,
            ..valid_wire()
        };
        assert!(UncertaintyReport::try_from(wire).is_err());
    }
}

// ── IN-0088 distribution summary ─────────────────────────────────────────────

/// The three quantiles, against values computed by hand on cohorts whose order
/// statistics are exact — at even `n` and at odd `n`.
///
/// Even, `R = {2, 0, 2, 0}` → sorted `{0, 0, 2, 2}`, `n − 1 = 3`:
///
/// ```text
/// median  h = 1.5 → 0 + 0.5·(2 − 0) = 1.0
/// p10     h = 0.3 → 0 + 0.3·(0 − 0) = 0.0
/// p90     h = 2.7 → 2 + 0.7·(2 − 2) = 2.0
/// ```
///
/// Odd, `R = {−2, −1, 0, 1, 6}`, `n − 1 = 4`:
///
/// ```text
/// median  h = 2.0 → the order statistic itself      =  0.0
/// p10     h = 0.4 → −2 + 0.4·(−1 − −2)              = −1.6
/// p90     h = 3.6 →  1 + 0.6·( 6 −  1)              =  4.0
/// ```
#[test]
fn the_distribution_summary_pins_hand_computed_quantiles() {
    let even = report(&independent_cohort());
    assert!(close(even.median_r(), 1.0), "{}", even.median_r());
    assert!(close(even.p10_r(), 0.0), "{}", even.p10_r());
    assert!(close(even.p90_r(), 2.0), "{}", even.p90_r());

    let odd = report(&odd_cohort());
    assert!(close(odd.median_r(), 0.0), "{}", odd.median_r());
    assert!(close(odd.p10_r(), -1.6), "{}", odd.p10_r());
    assert!(close(odd.p90_r(), 4.0), "{}", odd.p90_r());

    // `R = 1 … 20`, `n − 1 = 19`: the median falls between the tenth and
    // eleventh results, and both tails land inside a pair.
    let twenty = report(&twenty_cohort());
    assert!(close(twenty.median_r(), 10.5), "{}", twenty.median_r());
    assert!(close(twenty.p10_r(), 2.9), "{}", twenty.p10_r());
    assert!(close(twenty.p90_r(), 18.1), "{}", twenty.p90_r());
}

/// Tail loss is the mean of the worst `⌊n/10⌋` results — one trade below twenty
/// of them, two at twenty — and never above `p10`.
#[test]
fn tail_loss_is_the_worst_decile_mean() {
    // ⌊5/10⌋ → 1: the single worst result.
    let odd = report(&odd_cohort());
    assert!(close(odd.tail_loss(), -2.0), "{}", odd.tail_loss());

    // ⌊20/10⌋ → 2: the mean of `R = 1` and `R = 2`.
    let twenty = report(&twenty_cohort());
    assert!(close(twenty.tail_loss(), 1.5), "{}", twenty.tail_loss());

    // ⌊4/10⌋ → 1 by the floor of one: a cohort under ten trades still reports a
    // tail rather than nothing.
    let even = report(&independent_cohort());
    assert!(close(even.tail_loss(), 0.0), "{}", even.tail_loss());

    for found in [odd, twenty, even] {
        assert!(
            found.tail_loss() <= found.p10_r()
                && found.p10_r() <= found.median_r()
                && found.median_r() <= found.p90_r(),
            "{} {} {} {}",
            found.tail_loss(),
            found.p10_r(),
            found.median_r(),
            found.p90_r()
        );
    }
}

/// Why `STRATEGY.md` §11 forbids the mean as the headline: on a cohort carrying
/// one large winner the mean is positive and the median is a loss.
#[test]
fn the_median_does_not_follow_the_mean() {
    let one_winner = vec![
        sample("KR-000000001", "sec-a", -1.0, 10, 11),
        sample("KR-000000002", "sec-b", -1.0, 20, 21),
        sample("KR-000000003", "sec-c", -1.0, 30, 31),
        sample("KR-000000004", "sec-d", -1.0, 40, 41),
        sample("KR-000000005", "sec-e", 10.0, 50, 51),
    ];

    let found = report(&one_winner);
    assert!(close(found.mean_r(), 1.2), "{}", found.mean_r());
    assert!(close(found.median_r(), -1.0), "{}", found.median_r());
    assert!(close(found.p90_r(), 5.6), "{}", found.p90_r());
    assert!(close(found.tail_loss(), -1.0), "{}", found.tail_loss());
}

// ── IN-0088 method version ───────────────────────────────────────────────────

/// Every report carries the rule-set identity, in the struct and in its
/// document.
#[test]
fn every_report_is_stamped_with_the_method_version() {
    let found = report(&independent_cohort());
    assert_eq!(found.method_version(), UNCERTAINTY_METHOD_VERSION);
    assert_eq!(UNCERTAINTY_METHOD_VERSION, "uncertainty.v1");

    let text = serde_json::to_string(&found).expect("serialize");
    assert!(
        text.contains("\"method_version\":\"uncertainty.v1\""),
        "{text}"
    );

    let restored: UncertaintyReport = serde_json::from_str(&text).expect("deserialize");
    assert_eq!(restored, found);
    assert!(close(restored.median_r(), found.median_r()));
    assert!(close(restored.p10_r(), found.p10_r()));
    assert!(close(restored.p90_r(), found.p90_r()));
    assert!(close(restored.tail_loss(), found.tail_loss()));
}

/// A document produced under another rule set is refused, not re-interpreted —
/// and a document with no `method_version` at all is not a report.
#[test]
fn a_report_document_from_another_method_is_refused() {
    for claimed in [
        "uncertainty.v2",
        "uncertainty.v0",
        "UNCERTAINTY.V1",
        "",
        " ",
    ] {
        let refused = UncertaintyReport::try_from(UncertaintyReportWire {
            method_version: claimed.to_string(),
            ..valid_wire()
        })
        .expect_err("must refuse");
        assert!(
            matches!(
                refused,
                TrialError::InvalidField { ref field, .. }
                    if field == "uncertainty_report.method_version"
            ),
            "{claimed}: {refused}"
        );
    }

    let text = serde_json::to_string(&report(&independent_cohort())).expect("serialize");
    let stripped = text.replace(",\"method_version\":\"uncertainty.v1\"", "");
    assert!(stripped != text, "{text}");
    assert!(serde_json::from_str::<UncertaintyReport>(&stripped).is_err());
}

/// A hand-written document cannot claim a distribution that no series has:
/// `tail_loss ≤ p10 ≤ median ≤ p90` is a fact about order statistics, so each
/// inversion is refused on the way in.
#[test]
fn a_report_document_cannot_break_the_distribution_order() {
    for (expected, wire) in [
        (
            "uncertainty_report.p10_r",
            UncertaintyReportWire {
                tail_loss: 0.5,
                ..valid_wire()
            },
        ),
        (
            "uncertainty_report.median_r",
            UncertaintyReportWire {
                median_r: -0.5,
                ..valid_wire()
            },
        ),
        (
            "uncertainty_report.p90_r",
            UncertaintyReportWire {
                p90_r: 0.5,
                ..valid_wire()
            },
        ),
    ] {
        let refused = UncertaintyReport::try_from(wire).expect_err("must refuse");
        assert!(
            matches!(refused, TrialError::InvalidField { ref field, .. } if field == expected),
            "{expected}: {refused}"
        );
    }

    for value in [f64::NAN, f64::INFINITY] {
        for wire in [
            UncertaintyReportWire {
                median_r: value,
                ..valid_wire()
            },
            UncertaintyReportWire {
                p10_r: value,
                ..valid_wire()
            },
            UncertaintyReportWire {
                p90_r: value,
                ..valid_wire()
            },
            UncertaintyReportWire {
                tail_loss: value,
                ..valid_wire()
            },
        ] {
            assert!(UncertaintyReport::try_from(wire).is_err());
        }
    }
}
