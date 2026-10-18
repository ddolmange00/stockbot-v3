//! Golden: per-trade attribution, limit reaping and candidate grading
//! (S8 B, `plan/impl/IMP-20-KERNEL.md` §11).
//!
//! Every expected number below is pinned twice: by a hand calculation in the
//! test's doc comment, and against the Python originals
//! (`stockbot/shared/quant/{trade_attribution,limit_reaper,candidate_grade}.py`)
//! run on the same inputs with `.venv/Scripts/python.exe`. The `f64` statistics
//! come out bit-identical, because the port keeps Python's operation order.
//!
//! The realized-money fields are the one deliberate divergence: Python computes
//! them in binary floating point and this port in exact `i128`, at one scale
//! shared by every field of a `PnlAttribution`, so Perold's identity can be
//! checked by adding raw integers:
//!
//! ```text
//! target 100 @ arrival 9,950 -> 11,050, filled 100 @ 10,000 -> 11,000 (scale 0)
//! commission 315.00, 증권거래세 220.00, 농특세 0.00                     (scale 2 -> money scale 2)
//! realized_gross = 100 * (11,000 - 10,000) = 100,000.00 -> raw 10_000_000 @2
//! realized_net   = 100,000 - 535           =  99,465.00 -> raw  9_946_500 @2
//! paper_gross    = 100 * (11,050 -  9,950) = 110,000.00 -> raw 11_000_000 @2
//! shortfall      = 110,000 - 99,465        =  10,535.00 -> raw  1_053_500 @2
//! ```

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::error::KernelError;
use stock_data::quant::candidate_grade::{
    CandidateGrade, Grade, GradeAxis, GradeBasis, GradeCuts, GradeInputs, compute_candidate_grade,
    grade_rule_version,
};
use stock_data::quant::limit_reaper::{
    ReapDecision, ReapParams, ReapTrigger, decide_plan_invalidation, decide_stale_timeout,
    decide_support_lost, decide_volume_gone,
};
use stock_data::quant::trade_attribution::{
    ExcursionClamps, Excursions, PnlAttribution, PnlInputs, TradeAttribution, compute_mfe_mae,
    compute_pnl_attribution, compute_trade_efficiency,
};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Fixed, Money, Price};

fn fx(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("scale is in contract")
}

fn prices(raws: &[i64], scale: u8) -> Vec<Price> {
    raws.iter().map(|raw| fx(*raw, scale)).collect()
}

fn at(money: Option<Money>, scale: u8) -> i64 {
    let money = money.expect("field was expected to be computable");
    assert_eq!(money.scale(), scale, "unexpected result scale");
    money.raw()
}

// ===========================================================================
// trade_attribution — MFE/MAE excursions
// ===========================================================================

/// Happy path, hand-calculated over five forward bars (entry 100, stop 95):
///
/// ```text
/// bar        0      1      2      3      4
/// high     101    103    102    104    103    -> highest 104 at bar 3
/// low       99     98     97    100    101    -> lowest   97 at bar 2
/// favorable = 104 - 100 =  4 ->   4 / 100 * 100 =   4.0 %  ->  4 / 5 =  0.8 R
/// adverse   =  97 - 100 = -3 ->  -3 / 100 * 100 =  -3.0 %  -> -3 / 5 = -0.6 R
/// ```
///
/// Python returns the same six values.
#[test]
fn mfe_mae_over_a_five_bar_long_path() {
    let excursions = compute_mfe_mae(
        fx(100, 0),
        &prices(&[101, 103, 102, 104, 103], 0),
        &prices(&[99, 98, 97, 100, 101], 0),
        Some(fx(95, 0)),
        &ExcursionClamps::default_prior(),
    )
    .expect("valid path")
    .expect("non-empty path");

    assert_eq!(excursions.mfe_pct(), 4.0);
    assert_eq!(excursions.mae_pct(), -3.0);
    assert_eq!(excursions.mfe_r(), Some(0.8));
    assert_eq!(excursions.mae_r(), Some(-0.6));
    assert_eq!(excursions.mfe_bar(), Some(3));
    assert_eq!(excursions.mae_bar(), Some(2));
}

/// Boundary: a path that never beats entry on one side has a zero excursion on
/// that side and no bar for it — Python's `-1` sentinel, spelled `None` here.
#[test]
fn an_excursion_that_never_left_entry_has_no_bar() {
    let fell = compute_mfe_mae(
        fx(100, 0),
        &prices(&[100, 99], 0),
        &prices(&[98, 97], 0),
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(fell.mfe_pct(), 0.0);
    assert_eq!(fell.mfe_bar(), None);
    assert_eq!(fell.mae_pct(), -3.0);
    assert_eq!(fell.mae_bar(), Some(1));

    // Scale 1, so the 100.5 low is an exact integer tick (1005 @1).
    let rose = compute_mfe_mae(
        fx(1_000, 1),
        &prices(&[1_010, 1_020], 1),
        &prices(&[1_000, 1_005], 1),
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(rose.mfe_pct(), 2.0);
    assert_eq!(rose.mfe_bar(), Some(1));
    assert_eq!(rose.mae_pct(), 0.0);
    assert_eq!(rose.mae_bar(), None);
}

/// Boundary: ties go to the first occurrence, as Python's `max`/`min` over an
/// index range do.
#[test]
fn a_tied_extreme_reports_the_first_bar() {
    let excursions = compute_mfe_mae(
        fx(100, 0),
        &prices(&[104, 104], 0),
        &prices(&[97, 97], 0),
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(excursions.mfe_bar(), Some(0));
    assert_eq!(excursions.mae_bar(), Some(0));
}

/// Boundary: the R clamps bind at exactly Python's defaults — a 30-point move
/// against a 1-point stop is 30 R, capped to 10, and -20 R floored to -2.
#[test]
fn the_r_clamps_bind_at_minus_two_and_plus_ten() {
    let clamped = compute_mfe_mae(
        fx(100, 0),
        &prices(&[130], 0),
        &prices(&[80], 0),
        Some(fx(99, 0)),
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(clamped.mfe_r(), Some(10.0));
    assert_eq!(clamped.mae_r(), Some(-2.0));
    assert_eq!(clamped.mfe_pct(), 30.0);
    assert_eq!(clamped.mae_pct(), -20.0);

    let raw = compute_mfe_mae(
        fx(100, 0),
        &prices(&[130], 0),
        &prices(&[80], 0),
        Some(fx(99, 0)),
        &ExcursionClamps::unclamped(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(raw.mfe_r(), Some(30.0));
    assert_eq!(raw.mae_r(), Some(-20.0));
}

/// Boundary: a stop at the entry leaves no risk to normalize by, so the R
/// fields stay `None` rather than dividing by ~0.
#[test]
fn a_stop_at_the_entry_leaves_the_r_fields_absent() {
    let excursions = compute_mfe_mae(
        fx(100, 0),
        &prices(&[130], 0),
        &prices(&[80], 0),
        Some(fx(100, 0)),
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");
    assert_eq!(excursions.mfe_r(), None);
    assert_eq!(excursions.mae_r(), None);
}

/// Missing: no forward bar is `Ok(None)` — "not evaluable", not a zero
/// excursion.
#[test]
fn an_empty_forward_path_is_not_a_zero_excursion() {
    let excursions = compute_mfe_mae(
        fx(100, 0),
        &[],
        &[],
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid");
    assert_eq!(excursions, None);
}

/// Malformed: a non-positive entry, a length mismatch and a stray price scale
/// are caller bugs, not results.
#[test]
fn mfe_mae_refuses_malformed_input() {
    assert!(matches!(
        compute_mfe_mae(
            fx(0, 0),
            &prices(&[101], 0),
            &prices(&[99], 0),
            None,
            &ExcursionClamps::default_prior()
        ),
        Err(KernelError::InvalidParameter {
            name: "entry_price",
            ..
        })
    ));
    assert!(matches!(
        compute_mfe_mae(
            fx(100, 0),
            &prices(&[101, 102], 0),
            &prices(&[99], 0),
            None,
            &ExcursionClamps::default_prior()
        ),
        Err(KernelError::InvalidParameter { name: "highs", .. })
    ));
    assert!(matches!(
        compute_mfe_mae(
            fx(100, 0),
            &prices(&[10_100], 2),
            &prices(&[99], 0),
            None,
            &ExcursionClamps::default_prior()
        ),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
    assert!(matches!(
        compute_mfe_mae(
            fx(100, 0),
            &prices(&[101], 0),
            &prices(&[99], 0),
            Some(fx(9_500, 2)),
            &ExcursionClamps::default_prior()
        ),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

/// Malformed: a clamp with the wrong sign could never bind the way its name
/// says. Python accepts it and fails later, inside `compute_trade_efficiency`;
/// this port refuses it at the parameter.
#[test]
fn a_wrong_signed_clamp_is_refused_at_construction() {
    assert!(matches!(
        ExcursionClamps::new(Some(2.0), Some(10.0)),
        Err(KernelError::InvalidParameter {
            name: "mae_r_floor",
            ..
        })
    ));
    assert!(matches!(
        ExcursionClamps::new(Some(-2.0), Some(-10.0)),
        Err(KernelError::InvalidParameter {
            name: "mfe_r_cap",
            ..
        })
    ));
    assert!(matches!(
        ExcursionClamps::new(Some(f64::NAN), None),
        Err(KernelError::NonFinite("mae_r_floor"))
    ));
}

/// Malformed: the sign invariants Python re-checks inside the efficiency call
/// are enforced where the value is built, so a bogus record cannot exist.
#[test]
fn excursions_refuse_a_wrong_signed_field() {
    assert!(matches!(
        Excursions::new(-1.0, 0.0, None, None, None, None),
        Err(KernelError::InvalidParameter {
            name: "mfe_pct",
            ..
        })
    ));
    assert!(matches!(
        Excursions::new(0.0, 1.0, None, None, None, None),
        Err(KernelError::InvalidParameter {
            name: "mae_pct",
            ..
        })
    ));
    assert!(matches!(
        Excursions::new(0.0, 0.0, Some(-1.0), None, None, None),
        Err(KernelError::InvalidParameter { name: "mfe_r", .. })
    ));
    assert!(matches!(
        Excursions::new(0.0, 0.0, None, Some(1.0), None, None),
        Err(KernelError::InvalidParameter { name: "mae_r", .. })
    ));
    assert!(matches!(
        Excursions::new(f64::INFINITY, 0.0, None, None, None, None),
        Err(KernelError::NonFinite("mfe_pct"))
    ));
}

// ===========================================================================
// trade_attribution — Chande efficiency
// ===========================================================================

fn five_bar_excursions() -> Excursions {
    compute_mfe_mae(
        fx(100, 0),
        &prices(&[101, 103, 102, 104, 103], 0),
        &prices(&[99, 98, 97, 100, 101], 0),
        Some(fx(95, 0)),
        &ExcursionClamps::default_prior(),
    )
    .expect("valid path")
    .expect("non-empty path")
}

/// Happy path, hand-calculated from the five-bar excursions above with an exit
/// at 102 and a realized 0.4 R:
///
/// ```text
/// favorable = 4, adverse = -3, range = 7, realized_move = 2
/// entry_efficiency =        4 / 7 = 0.571428...
/// exit_efficiency  =  (2 + 3) / 7 = 0.714285...
/// total_efficiency =        2 / 7 = 0.285714...
/// etd_pct          = (4 - 2) / 100 * 100 = 2.0
/// capture_ratio    =        2 / 4 = 0.5
/// edge_ratio       =        4 / 3 = 1.333333...
/// giveback_r       =  0.8 - 0.4   = 0.4
/// ```
///
/// The doubles are Python's, bit for bit.
#[test]
fn trade_efficiency_of_a_mid_range_exit() {
    let efficiency =
        compute_trade_efficiency(&five_bar_excursions(), fx(100, 0), fx(102, 0), Some(0.4))
            .expect("valid");

    assert_eq!(efficiency.entry_efficiency, Some(0.5714285714285714));
    assert_eq!(efficiency.exit_efficiency, Some(0.7142857142857143));
    assert_eq!(efficiency.total_efficiency, Some(0.2857142857142857));
    assert_eq!(efficiency.etd_pct, 2.0);
    assert_eq!(efficiency.capture_ratio, Some(0.5));
    assert_eq!(efficiency.edge_ratio, Some(1.3333333333333333));
    assert_eq!(efficiency.giveback_r, Some(0.4));
}

/// Boundary: exiting at the path high is exit efficiency 1.0 with zero
/// giveback; exiting at the path low is 0.0. Python returns the same doubles,
/// including the `7.000000000000001` binary residue on the low-exit giveback.
#[test]
fn exit_efficiency_spans_zero_to_one_across_the_path() {
    let excursions = five_bar_excursions();

    let high = compute_trade_efficiency(&excursions, fx(100, 0), fx(104, 0), None).expect("valid");
    assert_eq!(high.exit_efficiency, Some(1.0));
    assert_eq!(high.capture_ratio, Some(1.0));
    assert_eq!(high.etd_pct, 0.0);

    let low = compute_trade_efficiency(&excursions, fx(100, 0), fx(97, 0), None).expect("valid");
    assert_eq!(low.exit_efficiency, Some(0.0));
    assert_eq!(low.total_efficiency, Some(-0.42857142857142855));
    assert_eq!(low.etd_pct, 7.000000000000001);
    assert_eq!(low.capture_ratio, Some(-0.75));
    assert_eq!(low.giveback_r, None); // no realized R was supplied
}

/// Missing: a flat path has no excursion range, so the three range-normalized
/// efficiencies, the capture ratio and the edge ratio are all `None` — never 0.
#[test]
fn a_flat_path_has_no_computable_efficiency() {
    let flat = compute_mfe_mae(
        fx(100, 0),
        &prices(&[100], 0),
        &prices(&[100], 0),
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");

    let efficiency = compute_trade_efficiency(&flat, fx(100, 0), fx(100, 0), None).expect("valid");
    assert_eq!(efficiency.entry_efficiency, None);
    assert_eq!(efficiency.exit_efficiency, None);
    assert_eq!(efficiency.total_efficiency, None);
    assert_eq!(efficiency.capture_ratio, None);
    assert_eq!(efficiency.edge_ratio, None);
    assert_eq!(efficiency.etd_pct, 0.0);
}

/// Boundary: a path that only fell still has a range, so the efficiencies exist
/// and the entry efficiency is exactly 0.0 — but the capture ratio has a zero
/// favorable denominator and stays `None`.
#[test]
fn a_path_that_only_fell_has_no_capture_ratio() {
    let fell = compute_mfe_mae(
        fx(100, 0),
        &prices(&[100, 99], 0),
        &prices(&[98, 97], 0),
        None,
        &ExcursionClamps::default_prior(),
    )
    .expect("valid")
    .expect("non-empty");

    let efficiency = compute_trade_efficiency(&fell, fx(100, 0), fx(99, 0), None).expect("valid");
    assert_eq!(efficiency.entry_efficiency, Some(0.0));
    assert_eq!(efficiency.exit_efficiency, Some(0.6666666666666666));
    assert_eq!(efficiency.total_efficiency, Some(-0.3333333333333333));
    assert_eq!(efficiency.etd_pct, 1.0);
    assert_eq!(efficiency.capture_ratio, None);
    assert_eq!(efficiency.edge_ratio, Some(0.0));
}

/// Malformed: a non-positive entry, a stray exit scale and a non-finite R are
/// refused.
#[test]
fn trade_efficiency_refuses_malformed_input() {
    let excursions = five_bar_excursions();
    assert!(matches!(
        compute_trade_efficiency(&excursions, fx(0, 0), fx(102, 0), None),
        Err(KernelError::InvalidParameter {
            name: "entry_price",
            ..
        })
    ));
    assert!(matches!(
        compute_trade_efficiency(&excursions, fx(100, 0), fx(10_200, 2), None),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
    assert!(matches!(
        compute_trade_efficiency(&excursions, fx(100, 0), fx(102, 0), Some(f64::NAN)),
        Err(KernelError::NonFinite("realized_r"))
    ));
}

// ===========================================================================
// trade_attribution — implementation shortfall
// ===========================================================================

fn pnl_inputs(closed_qty: i64) -> PnlInputs {
    PnlInputs {
        target_qty: 100,
        closed_qty,
        entry_avg_fill_price: fx(10_000, 0),
        exit_avg_fill_price: fx(11_000, 0),
        entry_arrival_price: Some(fx(9_950, 0)),
        exit_arrival_price: Some(fx(11_050, 0)),
        commission: Some(fx(31_500, 2)),                 // 315.00
        securities_transaction_tax: Some(fx(22_000, 2)), // 220.00
        agriculture_surtax: Some(fx(0, 2)),
        initial_risk_per_share: Some(fx(50_000, 2)), // 500.00
    }
}

/// Asserts Perold's identity on raw integers at the shared money scale.
fn assert_shortfall_identity(attribution: &PnlAttribution, scale: u8) {
    let children = at(attribution.entry_slippage, scale)
        + at(attribution.exit_slippage, scale)
        + at(attribution.missed_opportunity_cost, scale)
        + at(attribution.commission, scale)
        + at(attribution.securities_transaction_tax, scale)
        + at(attribution.agriculture_surtax, scale);
    assert_eq!(at(attribution.implementation_shortfall, scale), children);
}

/// Happy path: the hand calculation in the module docs, exactly. Python's
/// doubles are 110000.0 / 100000.0 / 99465.0 / 10535.0 / 5000.0 — the same
/// numbers, without the binary residue.
#[test]
fn pnl_attribution_of_a_fully_closed_trade() {
    let attribution = compute_pnl_attribution(&pnl_inputs(100)).expect("valid inputs");

    assert_eq!(at(attribution.paper_gross_pnl, 2), 11_000_000); // 110,000.00
    assert_eq!(at(attribution.realized_gross_pnl, 2), 10_000_000); // 100,000.00
    assert_eq!(at(attribution.realized_net_pnl, 2), 9_946_500); // 99,465.00
    assert_eq!(at(attribution.implementation_shortfall, 2), 1_053_500); // 10,535.00
    assert_eq!(at(attribution.missed_opportunity_cost, 2), 0); // nothing missed
    assert_eq!(at(attribution.entry_slippage, 2), 500_000); // 5,000.00
    assert_eq!(at(attribution.exit_slippage, 2), 500_000); // 5,000.00
    assert_eq!(attribution.realized_r_multiple, Some(1.9893));
    assert_shortfall_identity(&attribution, 2);

    // Mode (a): the impact split needs a calibrated unimpacted mid, so the four
    // split children stay absent and the raw slippage carries that bundle.
    assert_eq!(attribution.arrival_drift_slippage, None);
    assert_eq!(attribution.fill_quality_residual, None);
    assert_eq!(attribution.temporary_market_impact, None);
    assert_eq!(attribution.permanent_market_impact, None);
}

/// Boundary: a partial close prices the unfilled 40 shares as missed
/// opportunity — 40 x (11,050 - 9,950) = 44,000 — and the identity still holds.
#[test]
fn a_partial_close_prices_the_missed_opportunity() {
    let attribution = compute_pnl_attribution(&pnl_inputs(60)).expect("valid inputs");

    assert_eq!(at(attribution.realized_gross_pnl, 2), 6_000_000); // 60,000.00
    assert_eq!(at(attribution.realized_net_pnl, 2), 5_946_500); // 59,465.00
    assert_eq!(at(attribution.missed_opportunity_cost, 2), 4_400_000); // 44,000.00
    assert_eq!(at(attribution.entry_slippage, 2), 300_000); // 3,000.00
    assert_eq!(at(attribution.implementation_shortfall, 2), 5_053_500); // 50,535.00
    assert_eq!(attribution.realized_r_multiple, Some(1.9821666666666666));
    assert_shortfall_identity(&attribution, 2);
}

/// Boundary: nothing closed at all. The gross and net are a real 0, every share
/// is missed, and the R multiple is `None` because there is no closed quantity
/// to divide by — not a zero R.
#[test]
fn a_trade_that_never_closed_has_no_r_multiple() {
    let attribution = compute_pnl_attribution(&PnlInputs {
        commission: Some(fx(0, 2)),
        securities_transaction_tax: Some(fx(0, 2)),
        ..pnl_inputs(0)
    })
    .expect("valid inputs");

    assert_eq!(at(attribution.realized_gross_pnl, 2), 0);
    assert_eq!(at(attribution.realized_net_pnl, 2), 0);
    assert_eq!(at(attribution.missed_opportunity_cost, 2), 11_000_000);
    assert_eq!(at(attribution.implementation_shortfall, 2), 11_000_000);
    assert_eq!(attribution.realized_r_multiple, None);
    assert_shortfall_identity(&attribution, 2);
}

/// Missing: one absent cost makes the net un-knowable, and the shortfall and R
/// multiple go with it. An incomplete net is not a net.
#[test]
fn one_absent_cost_propagates_to_the_net_and_the_shortfall() {
    let attribution = compute_pnl_attribution(&PnlInputs {
        securities_transaction_tax: None,
        ..pnl_inputs(100)
    })
    .expect("valid inputs");

    assert_eq!(at(attribution.realized_gross_pnl, 2), 10_000_000);
    assert_eq!(attribution.realized_net_pnl, None);
    assert_eq!(attribution.implementation_shortfall, None);
    assert_eq!(attribution.realized_r_multiple, None);
    assert_eq!(attribution.securities_transaction_tax, None);
    // What is still knowable stays knowable.
    assert_eq!(at(attribution.entry_slippage, 2), 500_000);
}

/// Missing: without an entry arrival price there is no paper trade to compare
/// against, so the paper gross, the missed opportunity, that leg's slippage and
/// the shortfall are all absent — while the other leg's slippage survives.
#[test]
fn an_absent_arrival_price_erases_only_what_it_priced() {
    let attribution = compute_pnl_attribution(&PnlInputs {
        entry_arrival_price: None,
        ..pnl_inputs(100)
    })
    .expect("valid inputs");

    assert_eq!(attribution.paper_gross_pnl, None);
    assert_eq!(attribution.missed_opportunity_cost, None);
    assert_eq!(attribution.entry_slippage, None);
    assert_eq!(attribution.implementation_shortfall, None);
    assert_eq!(at(attribution.exit_slippage, 2), 500_000);
    assert_eq!(at(attribution.realized_net_pnl, 2), 9_946_500);
    assert_eq!(attribution.realized_r_multiple, Some(1.9893));
}

/// Malformed: quantities and prices that cannot describe a trade are refused,
/// not coerced.
#[test]
fn pnl_attribution_refuses_malformed_input() {
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            closed_qty: 101,
            ..pnl_inputs(100)
        }),
        Err(KernelError::InvalidParameter {
            name: "closed_qty",
            ..
        })
    ));
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            target_qty: -1,
            closed_qty: 0,
            ..pnl_inputs(0)
        }),
        Err(KernelError::InvalidParameter {
            name: "target_qty",
            ..
        })
    ));
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            entry_avg_fill_price: fx(0, 0),
            ..pnl_inputs(100)
        }),
        Err(KernelError::InvalidParameter {
            name: "entry_avg_fill_price",
            ..
        })
    ));
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            commission: Some(fx(-1, 2)),
            ..pnl_inputs(100)
        }),
        Err(KernelError::InvalidParameter {
            name: "commission",
            ..
        })
    ));
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            initial_risk_per_share: Some(fx(0, 2)),
            ..pnl_inputs(100)
        }),
        Err(KernelError::InvalidParameter {
            name: "initial_risk_per_share",
            ..
        })
    ));
    assert!(matches!(
        compute_pnl_attribution(&PnlInputs {
            exit_arrival_price: Some(fx(1_105_000, 2)),
            ..pnl_inputs(100)
        }),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

/// The money scale follows the widest input, so an exit at a finer price scale
/// still lands on one comparable scale for every field.
#[test]
fn the_money_scale_follows_the_widest_input() {
    let attribution = compute_pnl_attribution(&PnlInputs {
        entry_avg_fill_price: fx(1_000_000, 2),
        exit_avg_fill_price: fx(1_100_000, 2),
        entry_arrival_price: Some(fx(995_000, 2)),
        exit_arrival_price: Some(fx(1_105_000, 2)),
        ..pnl_inputs(100)
    })
    .expect("valid inputs");

    // price scale 2 == cost scale 2, so everything sits at 2.
    assert_eq!(at(attribution.realized_gross_pnl, 2), 10_000_000);
    assert_eq!(at(attribution.realized_net_pnl, 2), 9_946_500);
    assert_shortfall_identity(&attribution, 2);
}

/// The per-trade row is a container: it holds the entry context, the path and
/// whatever feature snapshot the caller attributes against.
#[test]
fn a_trade_attribution_row_carries_its_feature_snapshot() {
    let mut features = BTreeMap::new();
    features.insert("playbook".to_string(), "ORB".to_string());
    let row = TradeAttribution {
        symbol: InstrumentId::new("005930").expect("non-blank"),
        entry_date: NaiveDate::from_ymd_opt(2026, 9, 18).expect("real date"),
        entry_price: fx(100, 0),
        excursions: Some(five_bar_excursions()),
        realized_return_pct: Some(2.0),
        features,
    };

    assert_eq!(row.symbol.as_str(), "005930");
    assert_eq!(row.features["playbook"], "ORB");
    assert_eq!(
        row.excursions.expect("present").mfe_bar(),
        Some(3),
        "the row keeps the path it was built from"
    );
}

// ===========================================================================
// limit_reaper
// ===========================================================================

/// 2026-09-20T00:00:00Z in nanoseconds — `20_716 days * 86_400 s`.
const T0_NS: i64 = 1_789_862_400_000_000_000;
const SECOND_NS: i64 = 1_000_000_000;

fn after(seconds_ns: i64) -> i64 {
    T0_NS + seconds_ns
}

fn assert_reaped(decision: &ReapDecision, trigger: ReapTrigger, detail: &str) {
    assert!(decision.should_reap(), "expected a reap");
    assert_eq!(decision.trigger(), Some(trigger));
    assert_eq!(decision.detail(), detail);
}

fn assert_left_resting(decision: &ReapDecision) {
    assert!(!decision.should_reap(), "expected no reap");
    assert_eq!(decision.trigger(), None);
    assert_eq!(decision.detail(), "");
}

/// Happy path: two minutes of rest against a one-minute timeout reaps, with
/// Python's detail string byte for byte.
#[test]
fn a_limit_past_its_timeout_is_reaped() {
    let decision = decide_stale_timeout(T0_NS, after(120 * SECOND_NS), 60.0, None, 0.0)
        .expect("valid thresholds");
    assert_reaped(
        &decision,
        ReapTrigger::StaleTimeout,
        "rested 120s >= timeout 60s",
    );
}

/// Boundary: the reap fires at the timeout, not after it — `elapsed < timeout`
/// is the only thing that leaves the order resting.
#[test]
fn the_stale_boundary_is_the_timeout_itself() {
    let exactly = decide_stale_timeout(T0_NS, after(60 * SECOND_NS), 60.0, None, 0.0)
        .expect("valid thresholds");
    assert_reaped(
        &exactly,
        ReapTrigger::StaleTimeout,
        "rested 60s >= timeout 60s",
    );

    let a_microsecond_short =
        decide_stale_timeout(T0_NS, after(59_999_999_000), 60.0, None, 0.0).expect("valid");
    assert_left_resting(&a_microsecond_short);
}

/// The elapsed/timeout rendering is Python's `:.0f`, which rounds half to even:
/// 2.5 prints as `2` and 3.5 as `4`. Both sides agree.
#[test]
fn the_detail_rounds_half_to_even_like_python() {
    let two_and_a_half =
        decide_stale_timeout(T0_NS, after(2_500_000_000), 2.5, None, 0.0).expect("valid");
    assert_reaped(
        &two_and_a_half,
        ReapTrigger::StaleTimeout,
        "rested 2s >= timeout 2s",
    );

    let three_and_a_half =
        decide_stale_timeout(T0_NS, after(3_500_000_000), 3.5, None, 0.0).expect("valid");
    assert_reaped(
        &three_and_a_half,
        ReapTrigger::StaleTimeout,
        "rested 4s >= timeout 4s",
    );
}

/// Duplicate/race: a cancel already attempted 10s ago is inside a 30s cooldown,
/// so the stale reap does not re-fire; at a 10s cooldown it may, because the
/// suppression is `since_reap < cooldown`.
#[test]
fn a_reap_inside_the_cooldown_does_not_re_fire() {
    let suppressed = decide_stale_timeout(
        T0_NS,
        after(120 * SECOND_NS),
        60.0,
        Some(after(110 * SECOND_NS)),
        30.0,
    )
    .expect("valid");
    assert_left_resting(&suppressed);

    let elapsed = decide_stale_timeout(
        T0_NS,
        after(120 * SECOND_NS),
        60.0,
        Some(after(110 * SECOND_NS)),
        10.0,
    )
    .expect("valid");
    assert_reaped(
        &elapsed,
        ReapTrigger::StaleTimeout,
        "rested 120s >= timeout 60s",
    );
}

/// Malformed: a submission in the future is clock skew. Left unhandled it reads
/// as "not stale yet" forever and silently parks a resting limit, so it fails
/// loud — as in Python.
#[test]
fn clock_skew_is_refused_rather_than_read_as_fresh() {
    assert!(matches!(
        decide_stale_timeout(after(10 * SECOND_NS), T0_NS, 60.0, None, 0.0),
        Err(KernelError::InvalidParameter {
            name: "submitted_at_ns",
            ..
        })
    ));
}

/// Malformed: a negative or non-finite threshold would disable the reap.
#[test]
fn stale_timeout_refuses_a_malformed_threshold() {
    assert!(matches!(
        decide_stale_timeout(T0_NS, after(120 * SECOND_NS), -1.0, None, 0.0),
        Err(KernelError::InvalidParameter {
            name: "timeout_sec",
            ..
        })
    ));
    assert!(matches!(
        decide_stale_timeout(T0_NS, after(120 * SECOND_NS), f64::NAN, None, 0.0),
        Err(KernelError::NonFinite("timeout_sec"))
    ));
    assert!(matches!(
        decide_stale_timeout(T0_NS, after(120 * SECOND_NS), 60.0, None, -1.0),
        Err(KernelError::InvalidParameter {
            name: "cooldown_sec",
            ..
        })
    ));
}

/// Happy path + boundary: the plan stop invalidates at or below itself, and one
/// tick above leaves the ladder alone.
#[test]
fn the_plan_stop_invalidates_at_or_below_itself() {
    let below = decide_plan_invalidation(fx(10_000, 0), fx(9_900, 0)).expect("comparable");
    assert_reaped(
        &below,
        ReapTrigger::PlanInvalidated,
        "price 9900.00 <= plan_stop 10000.00",
    );

    let exactly = decide_plan_invalidation(fx(10_000, 0), fx(10_000, 0)).expect("comparable");
    assert_reaped(
        &exactly,
        ReapTrigger::PlanInvalidated,
        "price 10000.00 <= plan_stop 10000.00",
    );

    // One hundredth above the stop, compared exactly across two scales.
    let above = decide_plan_invalidation(fx(10_000, 0), fx(1_000_001, 2)).expect("comparable");
    assert_left_resting(&above);
}

/// The detail rounds the prices to two places, as Python's `:.2f` does.
#[test]
fn plan_invalidation_detail_rounds_to_two_places() {
    let decision = decide_plan_invalidation(fx(1_234_567, 3), fx(1_200_000, 3)).expect("valid");
    assert_reaped(
        &decision,
        ReapTrigger::PlanInvalidated,
        "price 1200.00 <= plan_stop 1234.57",
    );
}

/// Malformed: an unusable price is fail-open. A feed gap must never fabricate an
/// invalidation and cancel a live ladder.
#[test]
fn an_unusable_price_never_invalidates_a_plan() {
    assert_left_resting(&decide_plan_invalidation(fx(0, 0), fx(9_900, 0)).expect("valid"));
    assert_left_resting(&decide_plan_invalidation(fx(10_000, 0), fx(-1, 0)).expect("valid"));
}

/// Happy path + boundary: with a 0.5% buffer the threshold under a 10,000
/// support is 9,950. Below it reaps, at it does not.
#[test]
fn support_is_lost_strictly_below_the_buffered_level() {
    let broken =
        decide_support_lost(Some(fx(10_000, 0)), Some(fx(9_949, 0)), 0.5).expect("valid buffer");
    assert_reaped(
        &broken,
        ReapTrigger::SupportLost,
        "price 9949.00 < 9950.00 (support 10000.00, buffer 0.5%) (intraday_approx)",
    );

    let holding =
        decide_support_lost(Some(fx(10_000, 0)), Some(fx(9_950, 0)), 0.5).expect("valid buffer");
    assert_left_resting(&holding);

    // A thousandth below the threshold: the detail rounds both to 9950.00 while
    // the comparison still sees the break. Python prints the same string.
    let hair = decide_support_lost(Some(fx(10_000_000, 3)), Some(fx(9_949_999, 3)), 0.5)
        .expect("valid buffer");
    assert_reaped(
        &hair,
        ReapTrigger::SupportLost,
        "price 9950.00 < 9950.00 (support 10000.00, buffer 0.5%) (intraday_approx)",
    );
}

/// A zero buffer prints as Python's `repr(0.0)` — `0.0`, not `0`.
#[test]
fn a_zero_buffer_renders_as_python_repr() {
    let decision =
        decide_support_lost(Some(fx(10_000, 0)), Some(fx(9_900, 0)), 0.0).expect("valid buffer");
    assert_reaped(
        &decision,
        ReapTrigger::SupportLost,
        "price 9900.00 < 10000.00 (support 10000.00, buffer 0.0%) (intraday_approx)",
    );

    let fractional =
        decide_support_lost(Some(fx(12_345, 1)), Some(fx(12_000, 1)), 1.25).expect("valid buffer");
    assert_reaped(
        &fractional,
        ReapTrigger::SupportLost,
        "price 1200.00 < 1219.07 (support 1234.50, buffer 1.25%) (intraday_approx)",
    );

    // `64.000030517578125` lies exactly between two shortest candidates; Python's
    // `repr` keeps the even one (the detail Python 3.12 wrote for these inputs).
    let tie = decide_support_lost(
        Some(fx(10_000, 0)),
        Some(fx(3_000, 0)),
        64.0 + 0.000_030_517_578_125,
    )
    .expect("valid buffer");
    assert_reaped(
        &tie,
        ReapTrigger::SupportLost,
        "price 3000.00 < 3600.00 (support 10000.00, buffer 64.00003051757812%) (intraday_approx)",
    );
}

/// Missing: an absent or unusable level or price is fail-open — a garbage feed
/// must not fabricate a support loss.
#[test]
fn an_absent_support_level_never_reaps() {
    assert_left_resting(&decide_support_lost(None, Some(fx(9_000, 0)), 0.5).expect("valid"));
    assert_left_resting(&decide_support_lost(Some(fx(10_000, 0)), None, 0.5).expect("valid"));
    assert_left_resting(
        &decide_support_lost(Some(fx(-1, 0)), Some(fx(9_000, 0)), 0.5).expect("ok"),
    );
}

/// Malformed: a buffer at or above 100 makes the threshold non-positive, so the
/// reap could never fire — a silent disable, refused.
#[test]
fn support_lost_refuses_a_meaningless_buffer() {
    for buffer in [100.0, -0.1] {
        assert!(matches!(
            decide_support_lost(Some(fx(10_000, 0)), Some(fx(1, 0)), buffer),
            Err(KernelError::InvalidParameter {
                name: "buffer_pct",
                ..
            })
        ));
    }
    assert!(matches!(
        decide_support_lost(Some(fx(10_000, 0)), Some(fx(1, 0)), f64::INFINITY),
        Err(KernelError::NonFinite("buffer_pct"))
    ));
}

/// Happy path + boundary: RVOL strictly below the floor reaps; at the floor it
/// does not. The detail is Python's `%.4g`, so `1.0` prints as `1`.
#[test]
fn volume_is_gone_strictly_below_the_floor() {
    let dry = decide_volume_gone(Some(0.9), 1.0).expect("valid floor");
    assert_reaped(&dry, ReapTrigger::VolumeGone, "rvol 0.9 < floor 1");

    assert_left_resting(&decide_volume_gone(Some(1.0), 1.0).expect("valid floor"));

    let none_at_all = decide_volume_gone(Some(0.0), 1.0).expect("valid floor");
    assert_reaped(&none_at_all, ReapTrigger::VolumeGone, "rvol 0 < floor 1");
}

/// The `%.4g` rendering keeps four significant digits, switches to scientific
/// below 1e-4 and rounds half to even — all byte-identical to Python.
#[test]
fn the_volume_detail_matches_python_percent_g() {
    let large = decide_volume_gone(Some(1234.5678), 2000.0).expect("valid");
    assert_reaped(&large, ReapTrigger::VolumeGone, "rvol 1235 < floor 2000");

    let tiny = decide_volume_gone(Some(0.000_012_345), 1.0).expect("valid");
    assert_reaped(&tiny, ReapTrigger::VolumeGone, "rvol 1.234e-05 < floor 1");

    let nearly_one = decide_volume_gone(Some(0.999_999_99), 1.0).expect("valid");
    assert_reaped(&nearly_one, ReapTrigger::VolumeGone, "rvol 1 < floor 1");
}

/// Missing: an absent, non-finite or negative RVOL is not "volume gone" — a
/// missing producer must not cancel a live order.
#[test]
fn an_absent_rvol_never_reaps() {
    assert_left_resting(&decide_volume_gone(None, 1.0).expect("valid"));
    assert_left_resting(&decide_volume_gone(Some(f64::NAN), 1.0).expect("valid"));
    assert_left_resting(&decide_volume_gone(Some(-0.5), 1.0).expect("valid"));
}

/// Malformed: a floor at or below zero could never fire.
#[test]
fn volume_gone_refuses_a_floor_that_could_never_fire() {
    for floor in [0.0, -1.0] {
        assert!(matches!(
            decide_volume_gone(Some(1.0), floor),
            Err(KernelError::InvalidParameter {
                name: "rvol_floor",
                ..
            })
        ));
    }
    assert!(matches!(
        decide_volume_gone(Some(1.0), f64::NAN),
        Err(KernelError::NonFinite("rvol_floor"))
    ));
}

/// The params carry Python's priors and refuse the same malformed thresholds.
#[test]
fn reap_params_hold_the_python_priors() {
    let params = ReapParams::default_prior();
    assert_eq!(params.support_lost_buffer_pct(), 0.5);
    assert_eq!(params.rvol_floor(), 1.0);
    assert!(params.forecast_gated());

    assert!(matches!(
        ReapParams::new(100.0, 1.0, true),
        Err(KernelError::InvalidParameter {
            name: "buffer_pct",
            ..
        })
    ));
    assert!(matches!(
        ReapParams::new(0.5, 0.0, true),
        Err(KernelError::InvalidParameter {
            name: "rvol_floor",
            ..
        })
    ));
}

// ===========================================================================
// candidate_grade
// ===========================================================================

fn tags(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_string()).collect()
}

fn screeners() -> Vec<String> {
    tags(&["GOLDEN_CROSS", "NEW_HIGH_52W"])
}

fn leaders() -> Vec<String> {
    tags(&["RS_LEADER", "COUNTER_TREND_LEADER"])
}

fn codes(axes: &[GradeAxis]) -> Vec<&'static str> {
    axes.iter().map(|axis| axis.code()).collect()
}

fn grade_of(inputs: &GradeInputs) -> CandidateGrade {
    compute_candidate_grade(inputs, &GradeCuts::default_prior())
}

/// Happy path: all five axes hit, so the grade is A and nothing is missing.
#[test]
fn five_hits_is_an_a() {
    let votes = tags(&["GOLDEN_CROSS", "RS_LEADER"]);
    let candidate_types = tags(&["ORB", "VWAP", "SWING"]);
    let screeners = screeners();
    let leaders = leaders();
    let graded = grade_of(&GradeInputs {
        votes: &votes,
        candidate_types: &candidate_types,
        support_zone_count: Some(2),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: Some(60.0),
    });

    assert_eq!(graded.grade, Grade::A);
    assert_eq!(
        codes(&graded.axes_hit),
        [
            "SCREENER_HIT",
            "CANDIDATE_TYPES",
            "SUPPORT_CONFLUENCE",
            "LEADERSHIP",
            "PLAYBOOK_SCORE"
        ]
    );
    assert!(graded.axes_missing.is_empty());
    assert_eq!(graded.basis, GradeBasis::UnmeasuredPrior);
    assert_eq!(graded.measurement_contract.rule_version, "axes5:a3:b2:pb50");
    assert_eq!(graded.measurement_contract.metric, "rank_ic_spearman");
    assert_eq!(graded.measurement_contract.horizon_days, 21);
    assert_eq!(graded.measurement_contract.min_observations, 12);
}

/// Boundary: exactly two hits is a B and exactly one is a C, and the playbook
/// axis hits at the cut but not a thousandth below it.
#[test]
fn the_grade_cuts_are_absolute_hit_counts() {
    let votes = tags(&["GOLDEN_CROSS"]);
    let two_types = tags(&["ORB", "VWAP"]);
    let screeners = screeners();
    let leaders = leaders();

    let b = grade_of(&GradeInputs {
        votes: &votes,
        candidate_types: &two_types,
        support_zone_count: Some(2),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: Some(49.999),
    });
    assert_eq!(b.grade, Grade::B);
    assert_eq!(codes(&b.axes_hit), ["SCREENER_HIT", "SUPPORT_CONFLUENCE"]);
    assert!(b.axes_missing.is_empty(), "49.999 is a miss, not a gap");

    let c = grade_of(&GradeInputs {
        votes: &[],
        candidate_types: &two_types,
        support_zone_count: Some(2),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: Some(10.0),
    });
    assert_eq!(c.grade, Grade::C);
    assert_eq!(codes(&c.axes_hit), ["SUPPORT_CONFLUENCE"]);

    let at_the_cut = grade_of(&GradeInputs {
        votes: &[],
        candidate_types: &[],
        support_zone_count: None,
        leadership_measured: false,
        screener_tags: None,
        leader_tags: &leaders,
        playbook_score: Some(50.0),
    });
    assert_eq!(codes(&at_the_cut.axes_hit), ["PLAYBOOK_SCORE"]);
}

/// Boundary: the two count axes hit at their minimum and miss one below it.
#[test]
fn the_count_axes_hit_at_their_minimum() {
    let three_types = tags(&["A", "B", "C"]);
    let two_types = tags(&["A", "B"]);
    let leaders = leaders();
    let screeners = screeners();

    let one_zone = grade_of(&GradeInputs {
        votes: &[],
        candidate_types: &three_types,
        support_zone_count: Some(1),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: None,
    });
    assert_eq!(codes(&one_zone.axes_hit), ["CANDIDATE_TYPES"]);
    assert_eq!(codes(&one_zone.axes_missing), ["PLAYBOOK_SCORE"]);

    let two_of_each = grade_of(&GradeInputs {
        votes: &[],
        candidate_types: &two_types,
        support_zone_count: Some(2),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: None,
    });
    assert_eq!(codes(&two_of_each.axes_hit), ["SUPPORT_CONFLUENCE"]);
}

/// Missing is not zero: four unmeasurable axes land in `axes_missing`, and the
/// C that follows is a coverage fact the record explains.
#[test]
fn an_unmeasurable_axis_is_missing_not_zero() {
    let leaders = leaders();
    let graded = grade_of(&GradeInputs {
        votes: &[],
        candidate_types: &[],
        support_zone_count: None,
        leadership_measured: false,
        screener_tags: None,
        leader_tags: &leaders,
        playbook_score: None,
    });

    assert_eq!(graded.grade, Grade::C);
    assert!(graded.axes_hit.is_empty());
    assert_eq!(
        codes(&graded.axes_missing),
        [
            "SCREENER_HIT",
            "SUPPORT_CONFLUENCE",
            "LEADERSHIP",
            "PLAYBOOK_SCORE"
        ]
    );
}

/// An empty screener layer is a different fact from an absent one: the layer
/// exists and matched nothing, which is a miss, not a gap.
#[test]
fn an_empty_screener_layer_is_a_miss_not_a_gap() {
    let votes = tags(&["GOLDEN_CROSS"]);
    let leaders = leaders();
    let graded = grade_of(&GradeInputs {
        votes: &votes,
        candidate_types: &[],
        support_zone_count: Some(1),
        leadership_measured: true,
        screener_tags: Some(&[]),
        leader_tags: &leaders,
        playbook_score: None,
    });

    assert!(graded.axes_hit.is_empty());
    assert_eq!(codes(&graded.axes_missing), ["PLAYBOOK_SCORE"]);
}

/// Malformed: a non-finite playbook score is a measurement failure, so the axis
/// is missing — it does not raise and it does not score 0. Python agrees.
#[test]
fn a_non_finite_playbook_score_is_a_missing_axis() {
    let leaders = leaders();
    for score in [f64::NAN, f64::INFINITY] {
        let graded = grade_of(&GradeInputs {
            votes: &[],
            candidate_types: &[],
            support_zone_count: None,
            leadership_measured: false,
            screener_tags: None,
            leader_tags: &leaders,
            playbook_score: Some(score),
        });
        assert!(graded.axes_hit.is_empty());
        assert_eq!(
            codes(&graded.axes_missing),
            [
                "SCREENER_HIT",
                "SUPPORT_CONFLUENCE",
                "LEADERSHIP",
                "PLAYBOOK_SCORE"
            ]
        );
    }
}

/// The rule version is byte-identical to Python's, `%g` rendering included.
#[test]
fn the_rule_version_matches_python_byte_for_byte() {
    let cases = [
        (3, 2, 50.0, "axes5:a3:b2:pb50"),
        (4, 4, 62.5, "axes5:a4:b4:pb62.5"),
        (1, 1, 0.0, "axes5:a1:b1:pb0"),
        (9, 9, 1e-05, "axes5:a9:b9:pb1e-05"),
        (2, 2, 33.333333, "axes5:a2:b2:pb33.3333"),
        (2, 2, 100.0, "axes5:a2:b2:pb100"),
    ];
    for (a_cut, b_cut, playbook_cut, expected) in cases {
        let cuts = GradeCuts::new(a_cut, b_cut, playbook_cut).expect("valid cuts");
        assert_eq!(grade_rule_version(&cuts), expected);
    }
    assert_eq!(
        grade_rule_version(&GradeCuts::default_prior()),
        "axes5:a3:b2:pb50"
    );
}

/// Boundary: a B cut above the A cut would invert the grades, so it is clamped
/// at construction — and the clamped value is what the rule version records.
#[test]
fn a_b_cut_above_the_a_cut_is_clamped() {
    let cuts = GradeCuts::new(2, 5, 50.0).expect("valid cuts");
    assert_eq!(cuts.a_cut(), 2);
    assert_eq!(cuts.b_cut(), 2);
    assert_eq!(grade_rule_version(&cuts), "axes5:a2:b2:pb50");
}

/// Malformed: a zero cut or an out-of-range score is refused. Python performs
/// the same validation while parsing its `CANDIDATE_GRADE_*` env variables; the
/// kernel takes the resolved values instead of reading the environment.
#[test]
fn grade_cuts_refuse_malformed_values() {
    assert!(matches!(
        GradeCuts::new(0, 2, 50.0),
        Err(KernelError::InvalidParameter { name: "a_cut", .. })
    ));
    assert!(matches!(
        GradeCuts::new(3, 0, 50.0),
        Err(KernelError::InvalidParameter { name: "b_cut", .. })
    ));
    assert!(matches!(
        GradeCuts::new(3, 2, 100.5),
        Err(KernelError::InvalidParameter {
            name: "playbook_cut",
            ..
        })
    ));
    assert!(matches!(
        GradeCuts::new(3, 2, f64::NAN),
        Err(KernelError::NonFinite("playbook_cut"))
    ));
}

/// A recalibrated cut changes both the grade and the rule version it is settled
/// under, which is the whole point of freezing the version next to the grade.
#[test]
fn a_recalibrated_cut_travels_with_the_grade() {
    let votes = tags(&["GOLDEN_CROSS"]);
    let types = tags(&["ORB", "VWAP"]);
    let screeners = screeners();
    let leaders = leaders();
    let inputs = GradeInputs {
        votes: &votes,
        candidate_types: &types,
        support_zone_count: Some(2),
        leadership_measured: true,
        screener_tags: Some(&screeners),
        leader_tags: &leaders,
        playbook_score: Some(60.0),
    };

    let prior = compute_candidate_grade(&inputs, &GradeCuts::default_prior());
    assert_eq!(prior.grade, Grade::A); // 3 hits at the prior cut

    let strict = compute_candidate_grade(
        &inputs,
        &GradeCuts::new(4, 3, 70.0).expect("valid recalibration"),
    );
    assert_eq!(strict.grade, Grade::C); // the 60.0 playbook score no longer hits
    assert_eq!(
        codes(&strict.axes_hit),
        ["SCREENER_HIT", "SUPPORT_CONFLUENCE"]
    );
    assert_eq!(strict.measurement_contract.rule_version, "axes5:a4:b3:pb70");
}
