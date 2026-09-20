//! Golden: KR/US transaction cost models (S8 B, `plan/impl/IMP-20-KERNEL.md` §8).
//!
//! Percent statistics are pinned against the Python originals
//! (`stockbot/markets/{kr/cost_model,us/us_cost_model}.py`), run on the same
//! inputs; they come out bit-identical.
//!
//! Realized money deliberately does **not** match Python bit for bit, because
//! Python computes it in binary floating point: `realized_costs_krw(10_000,
//! 11_000, 10, DEFAULT_KR_COST)` returns `(31.499999999999996, 220.0)` where this
//! port returns exactly `31.5` and `220`. The residue is Python's error, and the
//! hand calculation below is the authority:
//!
//! ```text
//! entry 10,000 KRW, exit 11,000 KRW, qty 10          (price scale 0, rate scale 5 -> cost scale 5)
//! commission = 0.00015 * (100,000 + 110,000) =  31.5   -> raw      3_150_000 @5
//! tax        = 0.002   * 110,000            = 220      -> raw     22_000_000 @5
//! gross      = 10 * (11,000 - 10,000)       = 10,000   -> raw  1_000_000_000 @5
//! net        = 10,000 - 31.5 - 220          = 9,748.5  -> raw    974_850_000 @5
//! ```

use stock_data::cost::{
    CostModelVersion, KrCostModel, UsCostModel, buy_cost_us, realized_costs_kr, realized_costs_us,
    realized_net_kr, realized_net_us, sell_cost_us,
};
use stock_data::error::KernelError;
use stock_domain::error::DomainError;
use stock_domain::numeric::{Fixed, Money};

fn fx(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("scale is in contract")
}

fn kr() -> KrCostModel {
    KrCostModel::default_2026().expect("compiled-in defaults are in contract")
}

fn us() -> UsCostModel {
    UsCostModel::default_2026().expect("compiled-in defaults are in contract")
}

fn at(money: Money, scale: u8) -> i64 {
    assert_eq!(money.scale(), scale, "unexpected result scale");
    money.raw()
}

// --- KR: percent statistics ------------------------------------------------

/// Happy path: the default KR round trip is 0.33% — commission 0.015% x 2 +
/// 증권거래세 0.20% + slippage 0.05% x 2. Exact, because the sum is taken in
/// integers before it becomes a float (Python reaches the same double).
#[test]
fn kr_default_round_trip_is_thirty_three_basis_points_of_a_percent() {
    let model = kr();
    assert_eq!(model.round_trip_pct(true, true).expect("finite"), 0.33);
    assert_eq!(model.slippage_pct().expect("finite"), 0.05);
    assert_eq!(model.version().as_str(), "KR-CASH-2026-01");
    assert_eq!(model.effective_from(), "2026-01-01");
    assert_eq!(model.rate_scale(), 5);
}

/// Boundary: a LIMIT leg takes no slippage, so both legs LIMIT drops the two
/// 0.05% charges and leaves 0.23%.
#[test]
fn kr_limit_legs_take_no_slippage() {
    let model = kr();
    assert_eq!(model.round_trip_pct(false, false).expect("finite"), 0.23);
    assert_eq!(model.round_trip_pct(true, false).expect("finite"), 0.28);
    assert_eq!(model.round_trip_pct(false, true).expect("finite"), 0.28);
}

// --- KR: realized money ----------------------------------------------------

/// Happy path: the hand calculation in the module docs, exactly.
#[test]
fn kr_realized_costs_are_exact_integers() {
    let model = kr();
    let costs = realized_costs_kr(fx(10_000, 0), fx(11_000, 0), 10, &model).expect("valid leg");
    assert_eq!(at(costs.commission, 5), 3_150_000); // 31.5 KRW
    assert_eq!(at(costs.tax, 5), 22_000_000); // 220 KRW

    let net = realized_net_kr(fx(10_000, 0), fx(11_000, 0), 10, &model).expect("valid leg");
    assert_eq!(at(net, 5), 974_850_000); // 9,748.5 KRW
}

/// Boundary: a losing leg still pays both fees, so the net is more negative than
/// the gross. -10,000 - 31.5 - 200 = -10,231.5 (tax on the 100,000 exit).
#[test]
fn kr_realized_net_of_a_loss_adds_the_fees() {
    let net = realized_net_kr(fx(11_000, 0), fx(10_000, 0), 10, &kr()).expect("valid leg");
    assert_eq!(at(net, 5), -1_023_150_000); // -10,231.5 KRW
}

/// Restart/duplicate analogue: KR costs are linear in notional, so splitting an
/// exit into two legs and summing equals one call on the whole quantity.
#[test]
fn kr_partial_exits_sum_to_the_whole() {
    let model = kr();
    let whole = realized_costs_kr(fx(10_000, 0), fx(11_000, 0), 10, &model).expect("valid");
    let first = realized_costs_kr(fx(10_000, 0), fx(11_000, 0), 4, &model).expect("valid");
    let second = realized_costs_kr(fx(10_000, 0), fx(11_000, 0), 6, &model).expect("valid");
    assert_eq!(
        whole.commission.raw(),
        first.commission.raw() + second.commission.raw()
    );
    assert_eq!(whole.tax.raw(), first.tax.raw() + second.tax.raw());
}

/// A price at scale 2 pushes the result to scale 7 and stays exact:
/// 0.00015 * (1,000,000 + 1,100,000) / 100 = 3.15 KRW -> raw 31_500_000 @7.
#[test]
fn kr_result_scale_follows_the_price_scale() {
    let costs = realized_costs_kr(fx(1_000_000, 2), fx(1_100_000, 2), 1, &kr()).expect("valid");
    assert_eq!(at(costs.commission, 7), 31_500_000); // 3.15 KRW
    assert_eq!(at(costs.tax, 7), 220_000_000); // 22 KRW
}

// --- US: percent statistics ------------------------------------------------

/// Happy path: at $100 with a LIMIT entry and a MARKET exit,
/// 0.25%x2 + 0.00206% + 0.000195/100x100% + 0.05% = 0.552255%.
/// Python returns 0.5522549999999999 for the same inputs and so does this port —
/// the same double, not a tolerance match.
#[test]
fn us_round_trip_at_one_hundred_dollars_matches_python_bit_for_bit() {
    let model = us();
    let pct = model
        .round_trip_pct(fx(10_000, 2), false, true)
        .expect("finite");
    assert_eq!(pct, 0.5522549999999999);
    assert!((pct - 0.552255).abs() < 1e-12);
    assert_eq!(model.slippage_pct().expect("finite"), 0.05);
    assert_eq!(model.version().as_str(), "US-CASH-2026-04");
    assert_eq!(model.effective_from(), "2026-04-04");
    assert_eq!(model.rate_scale(), 7);
}

/// Boundary: the per-share TAF is the only component that depends on price, and
/// it shrinks as price rises. At $1,000 it is a tenth of its $100 share.
#[test]
fn us_taf_percent_scales_inversely_with_price() {
    let model = us();
    let cheap = model
        .round_trip_pct(fx(10_000, 2), false, false)
        .expect("finite");
    let dear = model
        .round_trip_pct(fx(100_000, 2), false, false)
        .expect("finite");
    // 0.5 + 0.00206 + 0.000195 vs 0.5 + 0.00206 + 0.0000195
    assert!((cheap - 0.502255).abs() < 1e-12);
    assert!((dear - 0.5020795).abs() < 1e-12);
}

/// Malformed: a non-positive price has no TAF percent (Python raises here too).
#[test]
fn us_round_trip_refuses_a_non_positive_price() {
    for raw in [0, -10_000] {
        assert!(matches!(
            us().round_trip_pct(fx(raw, 2), false, true),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
    }
}

// --- US: realized money ----------------------------------------------------

/// Boundary: 60,000 shares would owe 60,000 x $0.000195 = $11.70 of TAF, above
/// the $9.79 per-trade cap, so the cap binds.
///
/// ```text
/// entry $100.00, exit $110.00, qty 60,000   (price scale 2, rate scale 7 -> cost scale 9)
/// commission = 0.0025    * (6,000,000 + 6,600,000) = 31,500.00 -> 31_500_000_000_000 @9
/// sec_fee    = 0.0000206 * 6,600,000               =    135.96 ->    135_960_000_000 @9
/// taf        = min(11.70, 9.79)                    =      9.79 ->      9_790_000_000 @9
/// gross      = 60,000 * 10                         = 600,000   -> 600_000_000_000_000 @9
/// net                                              = 568,354.25 -> 568_354_250_000_000 @9
/// ```
#[test]
fn us_taf_cap_binds_on_a_large_lot() {
    let model = us();
    let costs = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 60_000, &model).expect("valid");
    assert_eq!(at(costs.commission, 9), 31_500_000_000_000); // $31,500.00
    assert_eq!(at(costs.sec_fee, 9), 135_960_000_000); // $135.96
    assert_eq!(at(costs.taf, 9), 9_790_000_000); // $9.79, capped

    let net = realized_net_us(fx(10_000, 2), fx(11_000, 2), 60_000, &model).expect("valid");
    assert_eq!(at(net, 9), 568_354_250_000_000); // $568,354.25
}

/// Happy path: a small lot pays the uncapped per-share TAF.
/// 100 x $0.000195 = $0.0195; commission $52.50; SEC fee $0.2266 (Python:
/// 0.22660000000000002 — the same number, without the binary residue).
#[test]
fn us_small_lot_pays_the_uncapped_taf() {
    let costs = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 100, &us()).expect("valid");
    assert_eq!(at(costs.commission, 9), 52_500_000_000); // $52.50
    assert_eq!(at(costs.sec_fee, 9), 226_600_000); // $0.2266
    assert_eq!(at(costs.taf, 9), 19_500_000); // $0.0195
}

/// Boundary: the cap bites at the first share above $9.79 / $0.000195 =
/// 50,205.13, i.e. 50,206 shares.
#[test]
fn us_taf_cap_boundary_is_one_share_wide() {
    let model = us();
    let under = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 50_205, &model).expect("valid");
    let over = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 50_206, &model).expect("valid");
    assert_eq!(at(under.taf, 9), 9_789_975_000); // $9.789975, still uncapped
    assert_eq!(at(over.taf, 9), 9_790_000_000); // $9.79, capped
}

/// Restart/duplicate analogue: the TAF cap is per trade, so splitting an exit
/// costs strictly more than one block. The linear components still sum exactly —
/// this is the asymmetry the caller must respect by calling once per fill.
#[test]
fn us_split_exits_lose_the_taf_cap_but_keep_linear_fees() {
    let model = us();
    let whole = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 60_000, &model).expect("valid");
    let half = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 30_000, &model).expect("valid");

    assert_eq!(whole.commission.raw(), 2 * half.commission.raw());
    assert_eq!(whole.sec_fee.raw(), 2 * half.sec_fee.raw());
    assert_eq!(half.taf.raw(), 5_850_000_000); // $5.85, under the cap
    assert!(2 * half.taf.raw() > whole.taf.raw());
}

/// The one-sided helpers have to add up to the round trip: buy commission + sell
/// commission = round-trip commission, and the sell side carries the SEC fee and
/// the TAF.
#[test]
fn us_one_sided_costs_reconcile_with_the_round_trip() {
    let model = us();
    let round_trip = realized_costs_us(fx(10_000, 2), fx(11_000, 2), 60_000, &model).expect("ok");
    let buy = buy_cost_us(fx(10_000, 2), 60_000, &model).expect("ok");
    let sell = sell_cost_us(fx(11_000, 2), 60_000, &model).expect("ok");

    assert_eq!(at(buy, 9), 15_000_000_000_000); // $15,000.00
    assert_eq!(at(sell, 9), 16_645_750_000_000); // $16,500 + $135.96 + $9.79
    assert_eq!(
        buy.raw() + sell.raw(),
        round_trip.commission.raw() + round_trip.sec_fee.raw() + round_trip.taf.raw()
    );
}

// --- malformed inputs ------------------------------------------------------

#[test]
fn a_negative_rate_is_refused_at_construction() {
    let version = CostModelVersion::new("KR-TEST").expect("non-blank");
    assert!(matches!(
        KrCostModel::new(version.clone(), "2026-01-01", fx(-1, 5), fx(2, 3), fx(5, 4)),
        Err(KernelError::InvalidParameter {
            name: "commission_rate",
            ..
        })
    ));
    assert!(matches!(
        KrCostModel::new(
            version.clone(),
            "2026-01-01",
            fx(15, 5),
            fx(-2, 3),
            fx(5, 4)
        ),
        Err(KernelError::InvalidParameter {
            name: "tax_rate",
            ..
        })
    ));
    assert!(matches!(
        UsCostModel::new(
            version,
            "2026-04-04",
            fx(25, 4),
            fx(206, 7),
            fx(-195, 6),
            fx(979, 2),
            fx(5, 4),
        ),
        Err(KernelError::InvalidParameter {
            name: "taf_per_share",
            ..
        })
    ));
}

#[test]
fn a_blank_version_or_malformed_effective_date_is_refused() {
    assert!(matches!(
        CostModelVersion::new("   "),
        Err(KernelError::InvalidParameter {
            name: "version",
            ..
        })
    ));
    let version = CostModelVersion::new("KR-TEST").expect("non-blank");
    for bad in ["2026-1-1", "20260101", "2026/01/01", ""] {
        assert!(
            matches!(
                KrCostModel::new(version.clone(), bad, fx(15, 5), fx(2, 3), fx(5, 4)),
                Err(KernelError::Domain(DomainError::InvalidDate))
            ),
            "accepted malformed effective_from {bad:?}"
        );
    }
}

/// Malformed: a zero or negative quantity is not a zero cost, it is a bad call.
#[test]
fn a_non_positive_quantity_is_refused() {
    for qty in [0, -10] {
        assert!(matches!(
            realized_costs_kr(fx(10_000, 0), fx(11_000, 0), qty, &kr()),
            Err(KernelError::InvalidParameter { name: "qty", .. })
        ));
        assert!(matches!(
            realized_costs_us(fx(10_000, 2), fx(11_000, 2), qty, &us()),
            Err(KernelError::InvalidParameter { name: "qty", .. })
        ));
    }
}

#[test]
fn a_non_positive_price_is_refused() {
    assert!(matches!(
        realized_costs_kr(fx(0, 0), fx(11_000, 0), 10, &kr()),
        Err(KernelError::InvalidParameter { name: "entry", .. })
    ));
    assert!(matches!(
        realized_costs_kr(fx(10_000, 0), fx(-1, 0), 10, &kr()),
        Err(KernelError::InvalidParameter { name: "exit", .. })
    ));
    assert!(matches!(
        buy_cost_us(fx(0, 2), 10, &us()),
        Err(KernelError::InvalidParameter { name: "price", .. })
    ));
}

/// Malformed: two prices at different scales are not comparable, and guessing a
/// common scale would silently move one of them.
#[test]
fn mixed_price_scales_are_refused() {
    assert!(matches!(
        realized_costs_kr(fx(10_000, 0), fx(1_100_000, 2), 10, &kr()),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

/// Malformed: an exact result needs `price_scale + rate_scale` digits. Above the
/// `Fixed` contract there is nowhere to put them, and truncating would round a
/// realized fee — so the call is refused instead.
#[test]
fn a_result_scale_beyond_the_contract_is_refused() {
    // price scale 14 + rate scale 5 = 19 > MAX_SCALE.
    assert!(matches!(
        realized_costs_kr(fx(1_000, 14), fx(1_100, 14), 10, &kr()),
        Err(KernelError::Domain(DomainError::InvalidScale))
    ));
    // price scale 12 + rate scale 7 = 19 > MAX_SCALE.
    assert!(matches!(
        realized_costs_us(fx(1_000, 12), fx(1_100, 12), 10, &us()),
        Err(KernelError::Domain(DomainError::InvalidScale))
    ));
}

/// Overflow is an error, never a wrapped number.
#[test]
fn an_overflowing_quantity_is_refused() {
    assert!(matches!(
        realized_costs_kr(fx(i64::MAX, 0), fx(i64::MAX, 0), i64::MAX, &kr()),
        Err(KernelError::Overflow)
    ));
}
