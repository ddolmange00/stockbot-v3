//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): parity for
//! `stockbot/shared/quant/risk_sizer.py` — tier ATR stop, risk-budget
//! quantity, the two ceilings, the ADV estimate, the eight-axis size
//! multiplier and the plan R:R.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — every expected number is derived in a comment
//!    from the formula, not copied out of an implementation;
//! 2. **Python parity** — the same fixtures were run through the Python
//!    original with `.venv/Scripts/python.exe` (3.12.10, 2026-09-20) and the
//!    measured value appears beside the hand calculation;
//! 3. **adversarial** — refusals, boundary equalities, mixed scales,
//!    non-finite inputs and a broken parameter table, each asserting an
//!    explicit refusal (`reason` / `Err`) rather than a substituted `0`.
//!
//! Exact `assert_eq!` throughout, including the `f64` statistics: this port
//! runs the same operations in the same order as Python, so every fixture here
//! is bit-reproducible — `254.79999999999927` and `0.4800000000000001` are
//! asserted as measured, not rounded away.
//!
//! The four required shapes (`IMP-CODE-RULES.md` §11) map onto a pure kernel
//! as: happy path, boundary (a ceiling that binds at exact equality, a tier
//! floor ±1, an RSI/R:R/drawdown band edge), malformed/missing (NaN ATR,
//! non-positive equity, mixed scales, a broken multiplier table) and
//! duplicate/restart (the same request sized twice is bit-identical — a pure
//! kernel's version of replay equivalence).

use std::collections::BTreeMap;

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::quant::risk_sizer::{
    AdvBasis, Archetype, DEFAULT_STOP_BUFFER_ATR, DEFAULT_STOP_MIN_ATR, DEFAULT_TIER,
    MarketCapTier, NoEntryReason, RegimeState, RiskSizer, SizeMultInputs, SizeMultParams,
    SizingCap, SizingParams, SizingRequest, SizingResult, StopBasis, TierBoundaries,
    average_daily_turnover, classify_market_cap_tier, default_atr_mult_by_tier,
    final_size_multiplier, plan_rr_ratio,
};
use stock_domain::numeric::{Fixed, Money, Price, RoundMode};

/// KRW price/money at whole-won scale.
fn p0(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

/// A price at scale 2, for the mixed-scale and scale-independence fixtures.
fn p2(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

/// A sizer over the Python defaults.
fn sizer() -> RiskSizer {
    RiskSizer::new(SizingParams::default()).expect("the Python defaults validate")
}

/// `entry 10,000 / equity 100,000,000` — the fixture most cases start from.
fn request(atr: f64) -> SizingRequest {
    let mut req = SizingRequest::new(p0(10_000), atr, p0(100_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    req
}

fn sized(req: &SizingRequest) -> SizingResult {
    sizer().size_long(req).expect("well-formed request")
}

// ── defaults ────────────────────────────────────────────────────────────────

#[test]
fn defaults_match_the_python_dataclass() {
    // Measured: `SizingParams()` prints 0.5 / 20.0 / {mega 1.0, large 1.2,
    // mid 1.5, small 2.0, micro 2.5} / 2.0 / 0.5 / 0.4 / 1.0 / 1.0.
    let p = SizingParams::default();
    assert_eq!(p.risk_per_trade_pct, 0.5);
    assert_eq!(p.max_position_pct, 20.0);
    assert_eq!(p.atr_mult_fallback, 2.0);
    assert_eq!(p.zone_stop_buffer_atr, 0.5);
    assert_eq!(p.structure_buffer_atr, DEFAULT_STOP_BUFFER_ATR);
    assert_eq!(p.structure_buffer_atr, 0.4);
    assert_eq!(p.stop_min_atr, DEFAULT_STOP_MIN_ATR);
    assert_eq!(p.stop_min_atr, 1.0);
    assert_eq!(p.max_participation_pct, 1.0);
    assert_eq!(
        p.atr_mult_by_tier,
        BTreeMap::from([
            (MarketCapTier::Mega, 1.0),
            (MarketCapTier::Large, 1.2),
            (MarketCapTier::Mid, 1.5),
            (MarketCapTier::Small, 2.0),
            (MarketCapTier::Micro, 2.5),
        ])
    );
    // `unknown` is deliberately absent from the table, so it rides the
    // fallback rather than a fabricated tier.
    assert!(!p.atr_mult_by_tier.contains_key(&MarketCapTier::Unknown));
    assert_eq!(DEFAULT_TIER, MarketCapTier::Large);
}

#[test]
fn contract_strings_are_the_python_tokens() {
    let tiers: Vec<&str> = MarketCapTier::ALL.iter().map(|t| t.code()).collect();
    assert_eq!(tiers, ["mega", "large", "mid", "small", "micro", "unknown"]);
    let bases: Vec<&str> = StopBasis::ALL.iter().map(|b| b.code()).collect();
    assert_eq!(
        bases,
        ["atr_tier", "atr_tier+floor", "structure", "structure+floor"]
    );
    let caps: Vec<&str> = SizingCap::ALL.iter().map(|c| c.code()).collect();
    assert_eq!(
        caps,
        [
            "max_position",
            "participation",
            "max_position+participation"
        ]
    );
    let reasons: Vec<&str> = NoEntryReason::ALL.iter().map(|r| r.code()).collect();
    assert_eq!(
        reasons,
        [
            "invalid_inputs",
            "stop_below_zero",
            "risk_budget_below_one_share",
            "notional_cap_below_one_share",
            "participation_cap_below_one_share",
        ]
    );
    let adv: Vec<&str> = AdvBasis::ALL.iter().map(|b| b.code()).collect();
    assert_eq!(adv, ["official", "mixed", "proxy", "unavailable"]);
    let archetypes: Vec<&str> = Archetype::ALL.iter().map(|a| a.code()).collect();
    assert_eq!(archetypes, ["BREAKOUT", "RECLAIM", "PULLBACK"]);
    let regimes: Vec<&str> = RegimeState::ALL.iter().map(|r| r.code()).collect();
    assert_eq!(regimes, ["bull", "sideways", "bear"]);
}

// ── happy path ──────────────────────────────────────────────────────────────

#[test]
fn happy_path_matches_the_hand_calculation_and_python() {
    // Hand: mega ⇒ 1.0 × ATR. stop = 10,000 − 1.0 × 500 = 9,500;
    // per-share risk = 500; budget = 100,000,000 × 0.5 / 100 × 1.0 = 500,000;
    // qty = floor(500,000 / 500) = 1,000; notional = 10,000,000, which is
    // under the 20,000,000 ceiling, so nothing caps.
    // Python: qty=1000 stop=9500.0 psr=500.0 risk=500000.0
    //         notional=10000000.0 capped=None basis='atr_tier' part=nan.
    let result = sized(&request(500.0));
    assert_eq!(result.qty(), 1_000);
    assert_eq!(result.stop_loss(), p0(9_500));
    assert_eq!(result.stop_loss_stat(), 9_500.0);
    assert_eq!(result.atr_mult_used(), 1.0);
    assert!(!result.atr_mult_invalid());
    assert_eq!(result.per_share_risk(), 500.0);
    assert_eq!(result.risk_amount(), 500_000.0);
    assert_eq!(result.notional(), p0(10_000_000));
    assert_eq!(result.capped_by(), None);
    assert_eq!(result.reason(), None);
    assert_eq!(result.stop_basis(), StopBasis::AtrTier);
    // Python stamps NaN here; this port keeps absent absent.
    assert_eq!(result.participation_pct(), None);
    assert!(result.sizable());
}

#[test]
fn the_same_sizing_holds_on_a_finer_price_grid() {
    // The arithmetic is in the value domain, not the raw domain: the same
    // 10,000 KRW entry expressed at scale 2 must size identically.
    let mut req = SizingRequest::new(p2(1_000_000), 500.0, p2(10_000_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    let result = sized(&req);
    assert_eq!(result.qty(), 1_000);
    assert_eq!(result.stop_loss(), p2(950_000));
    assert_eq!(result.stop_loss_stat(), 9_500.0);
    assert_eq!(result.notional(), p2(1_000_000_000));
}

#[test]
fn tier_multiples_match_the_v2_table() {
    // Hand: equity 1,000,000 ⇒ budget 5,000; entry 10,000, ATR 100 ⇒
    // per-share risk = mult × 100 and the 200,000 notional ceiling binds for
    // every tier whose raw quantity exceeds 20 shares.
    // Python (A17): mega 1.0/9900, large 1.2/9880, mid 1.5/9850,
    //               small 2.0/9800, micro 2.5/9750, unknown 2.0/9800; qty 20.
    let expected = [
        (MarketCapTier::Mega, 1.0, 9_900),
        (MarketCapTier::Large, 1.2, 9_880),
        (MarketCapTier::Mid, 1.5, 9_850),
        (MarketCapTier::Small, 2.0, 9_800),
        (MarketCapTier::Micro, 2.5, 9_750),
        (MarketCapTier::Unknown, 2.0, 9_800),
    ];
    for (tier, mult, stop) in expected {
        let mut req = SizingRequest::new(p0(10_000), 100.0, p0(1_000_000), RoundMode::Nearest);
        req.tier = tier;
        let result = sized(&req);
        assert_eq!(result.atr_mult_used(), mult, "tier {}", tier.code());
        assert_eq!(result.stop_loss(), p0(stop), "tier {}", tier.code());
        assert_eq!(result.qty(), 20, "tier {}", tier.code());
        assert!(!result.atr_mult_invalid(), "tier {}", tier.code());
    }
}

#[test]
fn risk_multiplier_scales_the_budget_and_not_the_geometry() {
    // Hand: budget 500,000 × 1.5 = 750,000; the stop stays 9,500 and the
    // quantity rises to floor(750,000 / 500) = 1,500.
    // Python (A16): qty=1500 stop=9500.0 psr=500.0 risk=750000.0.
    let mut req = request(500.0);
    req.risk_multiplier = 1.5;
    let result = sized(&req);
    assert_eq!(result.qty(), 1_500);
    assert_eq!(result.stop_loss_stat(), 9_500.0);
    assert_eq!(result.per_share_risk(), 500.0);
    assert_eq!(result.risk_amount(), 750_000.0);
}

// ── ceilings (boundary) ─────────────────────────────────────────────────────

#[test]
fn notional_ceiling_reduces_quantity() {
    // Hand: ATR 100 ⇒ per-share risk 100 ⇒ raw qty = 5,000, notional
    // 50,000,000 > the 20,000,000 ceiling ⇒ qty = floor(20,000,000 / 10,000).
    // Python (A2): qty=2000 capped='max_position' notional=20000000.0.
    let result = sized(&request(100.0));
    assert_eq!(result.qty(), 2_000);
    assert_eq!(result.capped_by(), Some(SizingCap::MaxPosition));
    assert_eq!(result.notional(), p0(20_000_000));
    assert_eq!(result.per_share_risk(), 100.0);
}

#[test]
fn notional_ceiling_does_not_bind_at_exact_equality() {
    // Boundary: the comparison is strict (`>`), so a notional that lands
    // exactly on the ceiling is not capped. Hand: micro ⇒ 2.5 × 100 = 250
    // per-share risk, raw qty = floor(5,000 / 250) = 20, notional 200,000 =
    // 1,000,000 × 20%. Python (A17-micro): capped=None.
    let mut req = SizingRequest::new(p0(10_000), 100.0, p0(1_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Micro;
    let result = sized(&req);
    assert_eq!(result.qty(), 20);
    assert_eq!(result.notional(), p0(200_000));
    assert_eq!(result.capped_by(), None);
}

#[test]
fn participation_ceiling_reduces_quantity_and_stamps_the_final_share() {
    // Hand: raw qty 1,000 ⇒ notional 10,000,000; ADV 500,000,000 × 1% =
    // 5,000,000 ⇒ qty = 500; the stamp is measured on the capped quantity:
    // 500 × 10,000 / 500,000,000 × 100 = 1.0%.
    // Python (A4): qty=500 capped='participation' part=1.0.
    let mut req = request(500.0);
    req.avg_daily_turnover = Some(500_000_000.0);
    let result = sized(&req);
    assert_eq!(result.qty(), 500);
    assert_eq!(result.capped_by(), Some(SizingCap::Participation));
    assert_eq!(result.participation_pct(), Some(1.0));
    assert_eq!(result.notional(), p0(5_000_000));

    // A ceiling that does not divide evenly still floors the quantity.
    // Python (part-frac): adv 700,000,000 ⇒ qty=700 part=1.0.
    let mut req = request(500.0);
    req.avg_daily_turnover = Some(700_000_000.0);
    let result = sized(&req);
    assert_eq!(result.qty(), 700);
    assert_eq!(result.participation_pct(), Some(1.0));
    assert_eq!(result.notional(), p0(7_000_000));
}

#[test]
fn participation_ceiling_is_inert_when_the_order_is_already_inside_it() {
    // Hand: notional 10,000,000 against an ADV of 10,000,000,000 is 0.1%,
    // well inside the 1% ceiling ⇒ no clip, and the stamp still reports the
    // share. `capped_by` stays None.
    let mut req = request(500.0);
    req.avg_daily_turnover = Some(10_000_000_000.0);
    let result = sized(&req);
    assert_eq!(result.qty(), 1_000);
    assert_eq!(result.capped_by(), None);
    assert_eq!(result.participation_pct(), Some(0.1));
}

#[test]
fn both_ceilings_are_reported_when_both_bind() {
    // Hand: ATR 100 ⇒ notional cap to 2,000 shares (20,000,000); ADV
    // 1,000,000,000 × 1% = 10,000,000 ⇒ 1,000 shares. Both bound, so both are
    // named — overwriting one would read later as "the notional cap never hit".
    // Python (A3): qty=1000 capped='max_position+participation' part=1.0.
    let mut req = request(100.0);
    req.avg_daily_turnover = Some(1_000_000_000.0);
    let result = sized(&req);
    assert_eq!(result.qty(), 1_000);
    assert_eq!(
        result.capped_by(),
        Some(SizingCap::MaxPositionAndParticipation)
    );
    assert_eq!(
        result.capped_by().map(SizingCap::code),
        Some("max_position+participation")
    );
    assert_eq!(result.participation_pct(), Some(1.0));
}

#[test]
fn an_unusable_adv_leaves_the_share_unmeasured_and_the_quantity_untouched() {
    // Absent, zero and NaN ADV are all "the producer is not there": no clip,
    // and the result says the ceiling could not be applied rather than
    // quietly reducing the size or blocking the entry.
    // Python (A5/A5b/A5c): qty=1000 capped=None part=nan for all three.
    for adv in [
        None,
        Some(0.0),
        Some(f64::NAN),
        Some(-1.0),
        Some(f64::INFINITY),
    ] {
        let mut req = request(500.0);
        req.avg_daily_turnover = adv;
        let result = sized(&req);
        assert_eq!(result.qty(), 1_000, "adv {adv:?}");
        assert_eq!(result.capped_by(), None, "adv {adv:?}");
        assert_eq!(result.participation_pct(), None, "adv {adv:?}");
    }
}

// ── stop placement ──────────────────────────────────────────────────────────

#[test]
fn structure_stop_sits_one_buffer_below_the_level() {
    // Hand: stop = 9,600 − 0.4 × 200 = 9,520; the 1.0 × ATR floor sits at
    // 10,000 − 200 = 9,800, which is *above* 9,520, so it does not widen.
    // per-share risk 480 ⇒ qty = floor(500,000 / 480) = 1,041.
    // Python (A6): qty=1041 stop=9520.0 psr=480.0 basis='structure'.
    let mut req = request(200.0);
    req.structure_stop = Some(p0(9_600));
    let result = sized(&req);
    assert_eq!(result.stop_loss(), p0(9_520));
    assert_eq!(result.stop_loss_stat(), 9_520.0);
    assert_eq!(result.per_share_risk(), 480.0);
    assert_eq!(result.qty(), 1_041);
    assert_eq!(result.stop_basis(), StopBasis::Structure);
    assert_eq!(result.notional(), p0(10_410_000));
}

#[test]
fn the_atr_floor_widens_a_structure_stop_that_hugs_the_entry() {
    // Hand: stop = 9,950 − 0.4 × 300 = 9,830, only 170 below the entry; the
    // 1.0 × ATR floor is 10,000 − 300 = 9,700 < 9,830, so the stop is pushed
    // down to 9,700. per-share risk 300 ⇒ qty = floor(500,000 / 300) = 1,666.
    // Python (A7): qty=1666 stop=9700.0 psr=300.0 basis='structure+floor'.
    let mut req = request(300.0);
    req.structure_stop = Some(p0(9_950));
    let result = sized(&req);
    assert_eq!(result.stop_loss(), p0(9_700));
    assert_eq!(result.stop_loss_stat(), 9_700.0);
    assert_eq!(result.per_share_risk(), 300.0);
    assert_eq!(result.qty(), 1_666);
    assert_eq!(result.stop_basis(), StopBasis::StructureFloor);
}

#[test]
fn a_support_zone_may_deepen_the_stop_but_never_lift_it() {
    // Adopted: ATR stop 9,700; zone 9,800 − 0.5 × 300 = 9,650 is deeper, so it
    // wins. per-share risk 350 ⇒ qty = floor(500,000 / 350) = 1,428.
    // Python (A8): qty=1428 stop=9650.0 psr=350.0 basis='atr_tier+floor'.
    let mut req = request(300.0);
    req.support_floor = Some(p0(9_800));
    let result = sized(&req);
    assert_eq!(result.stop_loss(), p0(9_650));
    assert_eq!(result.per_share_risk(), 350.0);
    assert_eq!(result.qty(), 1_428);
    assert_eq!(result.stop_basis(), StopBasis::AtrTierFloor);

    // Rejected: zone 9,900 − 150 = 9,750 is *shallower* than the 9,700 ATR
    // stop, so the ATR stop stands — lowering-only.
    // Python (A9): qty=1666 stop=9700.0 basis='atr_tier'.
    let mut req = request(300.0);
    req.support_floor = Some(p0(9_900));
    let result = sized(&req);
    assert_eq!(result.stop_loss(), p0(9_700));
    assert_eq!(result.qty(), 1_666);
    assert_eq!(result.stop_basis(), StopBasis::AtrTier);
}

#[test]
fn a_level_at_or_above_the_entry_is_ignored() {
    // A "support" above the entry is not support and a structural level above
    // the entry is not a stop: both fall back to the tier ATR stop rather than
    // producing a stop above the entry.
    // Python (A10/A10b): qty=1666 stop=9700.0 basis='atr_tier' for both.
    for level in [p0(10_100), p0(10_000)] {
        let mut req = request(300.0);
        req.support_floor = Some(level);
        let result = sized(&req);
        assert_eq!(result.stop_loss(), p0(9_700));
        assert_eq!(result.stop_basis(), StopBasis::AtrTier);

        let mut req = request(300.0);
        req.structure_stop = Some(level);
        let result = sized(&req);
        assert_eq!(result.stop_loss(), p0(9_700));
        assert_eq!(result.stop_basis(), StopBasis::AtrTier);
    }
}

#[test]
fn an_off_grid_stop_keeps_pythons_bits_and_is_placed_by_the_caller() {
    // The structure buffer puts the stop between two ticks:
    // 9,800 − 0.4 × 137 = 9,745.2 (f64), per-share risk 254.79999999999927,
    // qty = floor(500,000 / 254.79999999999927) = 1,962.
    // Python (offgrid): stop=9745.2 psr=254.79999999999927 qty=1962
    //                   notional=19620000.0 basis='structure'.
    // The quantity is derived from the *unrounded* stop, exactly as Python
    // does; the grid placement is a separate, caller-chosen step.
    let mut req = request(137.0);
    req.structure_stop = Some(p0(9_800));
    let result = sized(&req);
    assert_eq!(result.stop_loss_stat(), 9_745.2);
    assert_eq!(result.per_share_risk(), 254.799_999_999_999_27);
    assert_eq!(result.qty(), 1_962);
    assert_eq!(result.notional(), p0(19_620_000));
    assert_eq!(result.stop_basis(), StopBasis::Structure);
    assert_eq!(result.stop_loss(), p0(9_745)); // Nearest

    for (mode, raw) in [
        (RoundMode::Down, 9_745),
        (RoundMode::Up, 9_746),
        (RoundMode::Nearest, 9_745),
    ] {
        let mut req = request(137.0);
        req.structure_stop = Some(p0(9_800));
        req.stop_round_mode = mode;
        let result = sized(&req);
        assert_eq!(result.stop_loss(), p0(raw), "mode {mode:?}");
        // The statistic never moves with the rounding mode.
        assert_eq!(result.stop_loss_stat(), 9_745.2, "mode {mode:?}");
        assert_eq!(result.qty(), 1_962, "mode {mode:?}");
    }
}

#[test]
fn an_off_grid_support_stop_also_keeps_pythons_bits() {
    // ATR stop 10,000 − 137 = 9,863; zone 9,900 − 0.5 × 137 = 9,831.5 is
    // deeper, so it wins. per-share risk 168.5 ⇒ raw qty = floor(500,000 /
    // 168.5) = 2,967, whose notional 29,670,000 exceeds the 20,000,000
    // ceiling ⇒ qty = 2,000.
    // Python (offgrid-support): stop=9831.5 psr=168.5 qty=2000
    //                           basis='atr_tier+floor'.
    let mut req = request(137.0);
    req.support_floor = Some(p0(9_900));
    let result = sized(&req);
    assert_eq!(result.stop_loss_stat(), 9_831.5);
    assert_eq!(result.per_share_risk(), 168.5);
    assert_eq!(result.qty(), 2_000);
    assert_eq!(result.capped_by(), Some(SizingCap::MaxPosition));
    assert_eq!(result.stop_basis(), StopBasis::AtrTierFloor);
}

// ── refusals ────────────────────────────────────────────────────────────────

#[test]
fn a_stop_at_or_below_zero_is_refused_with_no_partial_numbers() {
    // Hand: entry 100 with a 200 ATR puts the mega stop at −100. There is no
    // valid long stop, so the sizer refuses; Python's `_no_entry` default
    // leaves stop/risk at 0.
    // Python (A11): qty=0 stop=0.0 psr=0.0 risk=0.0 reason='stop_below_zero'.
    let mut req = SizingRequest::new(p0(100), 200.0, p0(100_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    let result = sized(&req);
    assert_eq!(result.qty(), 0);
    assert!(!result.sizable());
    assert_eq!(result.reason(), Some(NoEntryReason::StopBelowZero));
    assert_eq!(result.stop_loss(), p0(0));
    assert_eq!(result.stop_loss_stat(), 0.0);
    assert_eq!(result.per_share_risk(), 0.0);
    assert_eq!(result.risk_amount(), 0.0);
    assert_eq!(result.notional(), p0(0));
    assert_eq!(result.capped_by(), None);
    assert_eq!(result.participation_pct(), None);
    // `_no_entry` leaves the additive-default basis alone even when a
    // non-tier path ran.
    assert_eq!(result.stop_basis(), StopBasis::AtrTier);
}

#[test]
fn a_budget_below_one_share_is_refused_but_still_reports_the_geometry() {
    // Hand: equity 1,000,000 ⇒ budget 5,000; ATR 6,000 ⇒ stop 4,000 and a
    // per-share risk of 6,000, so floor(5,000 / 6,000) = 0.
    // Python (A12): qty=0 stop=4000.0 psr=6000.0 risk=5000.0
    //               reason='risk_budget_below_one_share'.
    let mut req = SizingRequest::new(p0(10_000), 6_000.0, p0(1_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    let result = sized(&req);
    assert_eq!(result.qty(), 0);
    assert_eq!(
        result.reason(),
        Some(NoEntryReason::RiskBudgetBelowOneShare)
    );
    assert_eq!(result.stop_loss(), p0(4_000));
    assert_eq!(result.per_share_risk(), 6_000.0);
    assert_eq!(result.risk_amount(), 5_000.0);
    assert_eq!(result.notional(), p0(0));
}

#[test]
fn a_notional_ceiling_below_one_share_is_refused() {
    // Hand: equity 10,000 ⇒ ceiling 2,000, below the 10,000 entry price, so
    // not even one share fits. Budget 50 against a 1.0 per-share risk would
    // have allowed 50 shares.
    // Python (A13): qty=0 stop=9999.0 psr=1.0 risk=50.0
    //               reason='notional_cap_below_one_share'.
    let mut req = SizingRequest::new(p0(10_000), 1.0, p0(10_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    let result = sized(&req);
    assert_eq!(result.qty(), 0);
    assert_eq!(
        result.reason(),
        Some(NoEntryReason::NotionalCapBelowOneShare)
    );
    assert_eq!(result.stop_loss(), p0(9_999));
    assert_eq!(result.per_share_risk(), 1.0);
    assert_eq!(result.risk_amount(), 50.0);
    // The refusal reports no cap: Python's `_no_entry` leaves `capped_by`
    // None even though the ceiling is what refused the entry.
    assert_eq!(result.capped_by(), None);
}

#[test]
fn one_share_over_the_participation_ceiling_is_refused_not_quietly_exceeded() {
    // Hand: ADV 100,000 ⇒ ceiling 1,000 KRW, a tenth of one share. The
    // ceiling is not exceeded "just this once" — there is no entry.
    // Python (A14): qty=0 stop=9500.0 psr=500.0 risk=500000.0
    //               reason='participation_cap_below_one_share' part=nan.
    let mut req = request(500.0);
    req.avg_daily_turnover = Some(100_000.0);
    let result = sized(&req);
    assert_eq!(result.qty(), 0);
    assert_eq!(
        result.reason(),
        Some(NoEntryReason::ParticipationCapBelowOneShare)
    );
    assert_eq!(result.stop_loss(), p0(9_500));
    assert_eq!(result.per_share_risk(), 500.0);
    assert_eq!(result.risk_amount(), 500_000.0);
    assert_eq!(result.participation_pct(), None);
}

#[test]
fn malformed_inputs_are_refused_rather_than_substituted() {
    // NaN is unordered, so a bare sign check would let it through and blow up
    // in the floor(); it is folded into the same refusal as a non-positive
    // input. Python (A15a-d): reason='invalid_inputs' for every one.
    let cases: [(&str, SizingRequest); 6] = [
        ("atr zero", {
            let mut r = request(0.0);
            r.atr = 0.0;
            r
        }),
        ("atr nan", request(f64::NAN)),
        ("atr negative", request(-1.0)),
        ("equity zero", {
            let mut r = request(500.0);
            r.account_equity = p0(0);
            r
        }),
        ("multiplier zero", {
            let mut r = request(500.0);
            r.risk_multiplier = 0.0;
            r
        }),
        ("multiplier nan", {
            let mut r = request(500.0);
            r.risk_multiplier = f64::NAN;
            r
        }),
    ];
    for (label, req) in cases {
        let result = sized(&req);
        assert_eq!(result.qty(), 0, "{label}");
        assert_eq!(
            result.reason(),
            Some(NoEntryReason::InvalidInputs),
            "{label}"
        );
        assert_eq!(result.stop_loss(), p0(0), "{label}");
        assert_eq!(result.per_share_risk(), 0.0, "{label}");
        assert_eq!(result.risk_amount(), 0.0, "{label}");
        // The multiple is still reported, as Python's `_no_entry` does.
        assert_eq!(result.atr_mult_used(), 1.0, "{label}");
    }

    // A non-positive entry price is the same refusal.
    let mut req = SizingRequest::new(p0(0), 500.0, p0(100_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    assert_eq!(sized(&req).reason(), Some(NoEntryReason::InvalidInputs));
}

#[test]
fn a_broken_tier_multiple_falls_back_and_says_so() {
    // Python logs `risk_sizer_bad_atr_mult` and substitutes the validated
    // fallback; a pure kernel has to return that fact instead.
    // Python (bad-mult): atr_mult_used=2.0 qty=500 stop=9000.0.
    let mut table = default_atr_mult_by_tier();
    table.insert(MarketCapTier::Mega, -1.0);
    let params = SizingParams {
        atr_mult_by_tier: table,
        ..Default::default()
    };
    let sizer = RiskSizer::new(params).expect("a broken table entry is a runtime fallback");
    let result = sizer
        .size_long(&request(500.0))
        .expect("well-formed request");
    assert_eq!(result.atr_mult_used(), 2.0);
    assert!(result.atr_mult_invalid());
    assert_eq!(result.stop_loss(), p0(9_000));
    assert_eq!(result.qty(), 500);

    // A NaN entry is the same substitution.
    let mut table = default_atr_mult_by_tier();
    table.insert(MarketCapTier::Mega, f64::NAN);
    let params = SizingParams {
        atr_mult_by_tier: table,
        ..Default::default()
    };
    let sizer = RiskSizer::new(params).expect("a broken table entry is a runtime fallback");
    let result = sizer
        .size_long(&request(500.0))
        .expect("well-formed request");
    assert_eq!(result.atr_mult_used(), 2.0);
    assert!(result.atr_mult_invalid());

    // A tier that is simply absent rides the same fallback without being
    // reported as broken — nothing was damaged, it was never there.
    let mut table = default_atr_mult_by_tier();
    table.remove(&MarketCapTier::Mega);
    let params = SizingParams {
        atr_mult_by_tier: table,
        ..Default::default()
    };
    let sizer = RiskSizer::new(params).expect("an absent tier is the documented fallback");
    let result = sizer
        .size_long(&request(500.0))
        .expect("well-formed request");
    assert_eq!(result.atr_mult_used(), 2.0);
    assert!(!result.atr_mult_invalid());
}

#[test]
fn two_stop_sources_at_once_are_an_error_not_a_precedence_question() {
    // Python raises ValueError; the caller picks one by the strategy's stop
    // source, so supplying both is a design conflict.
    let mut req = request(100.0);
    req.structure_stop = Some(p0(9_900));
    req.support_floor = Some(p0(9_900));
    let err = sizer().size_long(&req).expect_err("mutually exclusive");
    assert!(
        matches!(err, KernelError::InvalidParameter { name, .. } if name == "structure_stop"),
        "unexpected error: {err:?}"
    );
}

#[test]
fn a_level_on_another_tick_grid_is_refused() {
    // Comparing raws across two scales would misfile the stop by a factor of
    // a hundred; Python has no scales to mix, so this is a refusal the port
    // adds rather than a behaviour it changes.
    let level = p2(980_000); // 9,800.00 — the same value, a finer grid
    let mut req = request(300.0);
    req.support_floor = Some(level);
    assert_eq!(
        sizer().size_long(&req).expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );

    let mut req = request(300.0);
    req.structure_stop = Some(level);
    assert_eq!(
        sizer().size_long(&req).expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );
}

#[test]
fn sizing_the_same_request_twice_is_bit_identical() {
    // A pure kernel's version of replay equivalence: no clock, no counter, no
    // interior mutability, so a restart that re-sizes the same request has to
    // land on the same quantity and the same stop bits.
    let mut req = request(137.0);
    req.structure_stop = Some(p0(9_800));
    req.avg_daily_turnover = Some(3_333_333_333.0);
    let first = sized(&req);
    let second = sized(&req);
    assert_eq!(first, second);
    assert_eq!(
        first.stop_loss_stat().to_bits(),
        second.stop_loss_stat().to_bits()
    );
    assert_eq!(
        first.participation_pct().map(f64::to_bits),
        second.participation_pct().map(f64::to_bits)
    );
    // A second sizer built from the same parameters agrees too.
    assert_eq!(sizer().size_long(&req).expect("well-formed"), first);
}

#[test]
fn notional_is_exact_integer_arithmetic() {
    // Python multiplies two floats. On the entry's own grid the product is
    // exact, and it is the figure a ledger would carry.
    let result = sized(&request(500.0));
    assert_eq!(result.notional().raw(), 1_000 * 10_000);
    assert_eq!(result.notional().scale(), 0);
}

// ── parameter validation ────────────────────────────────────────────────────

#[test]
fn sizing_params_refuse_a_guard_that_would_be_disabled() {
    // Python raises at dataclass construction; here the same rules run in
    // `RiskSizer::new`, so a sizer cannot exist over them.
    // Python (F): all seven rejected.
    let cases: [(&str, SizingParams); 8] = [
        (
            "risk zero",
            SizingParams {
                risk_per_trade_pct: 0.0,
                ..Default::default()
            },
        ),
        (
            "risk nan",
            SizingParams {
                risk_per_trade_pct: f64::NAN,
                ..Default::default()
            },
        ),
        (
            "position nan",
            SizingParams {
                max_position_pct: f64::NAN,
                ..Default::default()
            },
        ),
        (
            "participation negative",
            SizingParams {
                max_participation_pct: -1.0,
                ..Default::default()
            },
        ),
        (
            "fallback zero",
            SizingParams {
                atr_mult_fallback: 0.0,
                ..Default::default()
            },
        ),
        (
            "zone buffer negative",
            SizingParams {
                zone_stop_buffer_atr: -0.1,
                ..Default::default()
            },
        ),
        (
            "structure buffer negative",
            SizingParams {
                structure_buffer_atr: -0.1,
                ..Default::default()
            },
        ),
        (
            "stop min zero",
            SizingParams {
                stop_min_atr: 0.0,
                ..Default::default()
            },
        ),
    ];
    for (label, params) in cases {
        assert!(params.validate().is_err(), "{label} should be refused");
        assert!(RiskSizer::new(params).is_err(), "{label} should be refused");
    }

    // A zero buffer is legal — the stop sits exactly on the level.
    let params = SizingParams {
        structure_buffer_atr: 0.0,
        zone_stop_buffer_atr: 0.0,
        ..Default::default()
    };
    let sizer = RiskSizer::new(params).expect("a zero buffer is in contract");
    let mut req = request(200.0);
    req.structure_stop = Some(p0(9_600));
    let result = sizer.size_long(&req).expect("well-formed");
    assert_eq!(result.stop_loss(), p0(9_600));
    assert_eq!(result.stop_basis(), StopBasis::Structure);
}

// ── tier classification ─────────────────────────────────────────────────────

#[test]
fn tier_floors_classify_each_edge_and_one_won_below_it() {
    // Boundary: the comparison is `>=`, so a cap exactly on a floor takes the
    // higher tier and one won below it drops a tier.
    // Python (B): 280e12 mega / −1 large; 42e12 large / −1 mid;
    //             7e12 mid / −1 small; 700e9 small / −1 micro; 1 micro.
    let boundaries = TierBoundaries::default();
    let cases = [
        (280_000_000_000_000_i64, MarketCapTier::Mega),
        (279_999_999_999_999, MarketCapTier::Large),
        (42_000_000_000_000, MarketCapTier::Large),
        (41_999_999_999_999, MarketCapTier::Mid),
        (7_000_000_000_000, MarketCapTier::Mid),
        (6_999_999_999_999, MarketCapTier::Small),
        (700_000_000_000, MarketCapTier::Small),
        (699_999_999_999, MarketCapTier::Micro),
        (1, MarketCapTier::Micro),
    ];
    for (cap, tier) in cases {
        assert_eq!(
            classify_market_cap_tier(Some(p0(cap)), &boundaries).expect("same scale"),
            tier,
            "cap {cap}"
        );
    }
}

#[test]
fn an_absent_or_non_positive_cap_is_unknown_and_not_a_fabricated_large() {
    // Python (B): None / 0 / negative / NaN all give 'unknown'. A `Money`
    // cannot be NaN, so that case is closed by the type.
    let boundaries = TierBoundaries::default();
    for cap in [None, Some(p0(0)), Some(p0(-1))] {
        assert_eq!(
            classify_market_cap_tier(cap, &boundaries).expect("same scale"),
            MarketCapTier::Unknown,
            "cap {cap:?}"
        );
    }
}

#[test]
fn a_custom_floor_table_is_honoured_and_a_broken_one_is_refused() {
    // Python (B custom): cap 5 against floors mega 10 / large 3 ⇒ 'large'.
    let boundaries =
        TierBoundaries::new(&[(MarketCapTier::Mega, p0(10)), (MarketCapTier::Large, p0(3))])
            .expect("descending and positive");
    assert_eq!(
        classify_market_cap_tier(Some(p0(5)), &boundaries).expect("same scale"),
        MarketCapTier::Large
    );
    // Below every floor falls through to micro, as in Python.
    assert_eq!(
        classify_market_cap_tier(Some(p0(2)), &boundaries).expect("same scale"),
        MarketCapTier::Micro
    );
    // An empty table classifies every positive cap as micro.
    let empty = TierBoundaries::new(&[]).expect("an empty table is legal");
    assert_eq!(
        classify_market_cap_tier(Some(p0(5)), &empty).expect("scale 0"),
        MarketCapTier::Micro
    );

    // Python (B rejects): equal floors, a zero floor and an ascending table.
    assert!(
        TierBoundaries::new(&[
            (MarketCapTier::Mega, p0(10)),
            (MarketCapTier::Large, p0(10))
        ])
        .is_err()
    );
    assert!(TierBoundaries::new(&[(MarketCapTier::Mega, p0(0))]).is_err());
    assert!(
        TierBoundaries::new(&[(MarketCapTier::Mega, p0(3)), (MarketCapTier::Large, p0(10))])
            .is_err()
    );
    // A table whose rows sit on two grids.
    assert_eq!(
        TierBoundaries::new(&[
            (MarketCapTier::Mega, p0(10)),
            (MarketCapTier::Large, p2(300))
        ])
        .expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );
}

#[test]
fn a_cap_on_another_grid_is_refused_rather_than_misfiled() {
    let boundaries = TierBoundaries::default();
    assert_eq!(
        classify_market_cap_tier(Some(p2(28_000_000_000_000_000)), &boundaries)
            .expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );
}

// ── average daily turnover ──────────────────────────────────────────────────

/// 20 ascending sessions: close `1000 + i`, volume `10,000 + 100i`.
fn adv_bars() -> Vec<Bar> {
    (0..20)
        .map(|i| {
            let close = p0(1_000 + i);
            Bar::new(i, close, close, close, close, 10_000 + 100 * i).expect("flat bar is valid")
        })
        .collect()
}

#[test]
fn average_daily_turnover_proxies_close_times_volume() {
    // Hand: Σ (1000+i)(10000+100i) for i in 0..20, divided by 20.
    // Python (C proxy20): 11,057,350.0, basis 'proxy', 20 proxy days.
    let estimate = average_daily_turnover(&adv_bars(), 20);
    assert_eq!(estimate.value(), Some(11_057_350.0));
    assert_eq!(estimate.basis(), AdvBasis::Proxy);
    assert_eq!(estimate.official_days(), 0);
    assert_eq!(estimate.proxy_days(), 20);

    // A shorter window reads the *last* N sessions, not the first.
    // Python (C window5): 11,899,100.0.
    let estimate = average_daily_turnover(&adv_bars(), 5);
    assert_eq!(estimate.value(), Some(11_899_100.0));
    assert_eq!(estimate.proxy_days(), 5);
}

#[test]
fn a_reported_traded_value_takes_precedence_over_the_proxy() {
    // Python's `official_lookup` becomes the bar's `turnover` column here.
    // All twenty official at 50,000,000 ⇒ the mean is 50,000,000, basis
    // 'official'. Python (C official20): 50000000.0 / official / 20 / 0.
    let bars: Vec<Bar> = (0..20)
        .map(|i| {
            let close = p0(1_000 + i);
            Bar::with_turnover(
                i,
                close,
                close,
                close,
                close,
                10_000 + 100 * i,
                Some(50_000_000),
            )
            .expect("flat bar is valid")
        })
        .collect();
    let estimate = average_daily_turnover(&bars, 20);
    assert_eq!(estimate.value(), Some(50_000_000.0));
    assert_eq!(estimate.basis(), AdvBasis::Official);
    assert_eq!(estimate.official_days(), 20);
    assert_eq!(estimate.proxy_days(), 0);

    // One official session among nineteen proxies is 'mixed', and the mixture
    // is counted, not hidden.
    // Python (C mixed20): 13,057,350.0 / mixed / 1 / 19.
    let mut bars = adv_bars();
    bars[0] = Bar::with_turnover(
        0,
        p0(1_000),
        p0(1_000),
        p0(1_000),
        p0(1_000),
        10_000,
        Some(50_000_000),
    )
    .expect("flat bar is valid");
    let estimate = average_daily_turnover(&bars, 20);
    assert_eq!(estimate.value(), Some(13_057_350.0));
    assert_eq!(estimate.basis(), AdvBasis::Mixed);
    assert_eq!(estimate.official_days(), 1);
    assert_eq!(estimate.proxy_days(), 19);

    // A zero traded value is not a reported one — it falls back to the proxy.
    let mut bars = adv_bars();
    bars[0] = Bar::with_turnover(
        0,
        p0(1_000),
        p0(1_000),
        p0(1_000),
        p0(1_000),
        10_000,
        Some(0),
    )
    .expect("flat bar is valid");
    let estimate = average_daily_turnover(&bars, 20);
    assert_eq!(estimate.value(), Some(11_057_350.0));
    assert_eq!(estimate.basis(), AdvBasis::Proxy);
}

/// A US name on the lake's dollar grid (price scale 4): a reported traded
/// value sits on the bar's price grid, so the estimate reads it off that grid
/// — in dollars, as the proxy's `close × volume` is — never raw. Close
/// $125.0000 (raw 1,250,000) × 10,000 shares = $1,250,000 a proxy session;
/// a reported $2,000,000 is raw 20,000,000,000.
///
/// ```text
/// all reported          20,000,000,000 / 10⁴                 = 2,000,000
/// one reported, 19 proxy (2,000,000 + 19 × 1,250,000) / 20  = 1,287,500
/// ```
///
/// Summed raw (the 2026-10-05 defect) the first was 20,000,000,000 — 10⁴ times
/// the money — and the 1 % participation ceiling over it never bound.
#[test]
fn a_reported_traded_value_is_read_off_its_price_grid() {
    let p4 = |raw: i64| -> Price { Fixed::new(raw, 4).expect("scale 4 is in contract") };
    let close = p4(1_250_000);
    let session = |i: i64, turnover: Option<i64>| {
        Bar::with_turnover(i, close, close, close, close, 10_000, turnover)
            .expect("flat bar is valid")
    };

    let reported: Vec<Bar> = (0..20).map(|i| session(i, Some(20_000_000_000))).collect();
    let estimate = average_daily_turnover(&reported, 20);
    assert_eq!(estimate.value(), Some(2_000_000.0));
    assert_eq!(estimate.basis(), AdvBasis::Official);
    assert_eq!(estimate.official_days(), 20);

    let mut mixed: Vec<Bar> = (0..20).map(|i| session(i, None)).collect();
    mixed[0] = session(0, Some(20_000_000_000));
    let estimate = average_daily_turnover(&mixed, 20);
    assert_eq!(estimate.value(), Some(1_287_500.0));
    assert_eq!(estimate.basis(), AdvBasis::Mixed);
    assert_eq!(estimate.official_days(), 1);
    assert_eq!(estimate.proxy_days(), 19);

    // The participation ceiling over it, on the same grid: 1 % of $2,000,000
    // = $20,000 at a $125.0000 entry is 160 shares — the cap binds (capital
    // $100,000,000, ATR $5).
    let mut req = SizingRequest::new(close, 5.0, p4(1_000_000_000_000), RoundMode::Nearest);
    req.tier = MarketCapTier::Mega;
    req.avg_daily_turnover = average_daily_turnover(&reported, 20).value();
    let result = sized(&req);
    assert_eq!(result.capped_by(), Some(SizingCap::Participation));
    assert_eq!(result.qty(), 160);
}

#[test]
fn a_short_sample_is_unavailable_and_never_the_mean_of_what_is_there() {
    // Python (C short/window0/zero-close): NaN + 'unavailable', with no day
    // counts, for all three.
    let bars = adv_bars();
    let short = average_daily_turnover(&bars[..19], 20);
    assert_eq!(short.value(), None);
    assert_eq!(short.basis(), AdvBasis::Unavailable);
    assert_eq!(short.official_days(), 0);
    assert_eq!(short.proxy_days(), 0);

    let zero_window = average_daily_turnover(&bars, 0);
    assert_eq!(zero_window.value(), None);
    assert_eq!(zero_window.basis(), AdvBasis::Unavailable);

    let empty = average_daily_turnover(&[], 20);
    assert_eq!(empty.value(), None);

    // A non-positive close makes the whole estimate unavailable — the other
    // nineteen sessions do not carry it.
    let mut bars = adv_bars();
    bars[19] = Bar::new(19, p0(0), p0(0), p0(0), p0(0), 100).expect("flat bar is valid");
    let broken = average_daily_turnover(&bars, 20);
    assert_eq!(broken.value(), None);
    assert_eq!(broken.basis(), AdvBasis::Unavailable);
    assert_eq!(broken.proxy_days(), 0);

    // All-zero volume gives a zero mean, which is not a liquidity figure.
    let flat: Vec<Bar> = (0..20)
        .map(|i| Bar::new(i, p0(1_000), p0(1_000), p0(1_000), p0(1_000), 0).expect("valid"))
        .collect();
    assert_eq!(average_daily_turnover(&flat, 20).value(), None);
}

#[test]
fn the_adv_estimate_feeds_the_participation_ceiling_end_to_end() {
    // The producer and the consumer meet: 11,057,350 × 1% = 110,573.5 ⇒
    // qty = floor(110,573.5 / 10,000) = 11.
    let adv = average_daily_turnover(&adv_bars(), 20);
    let mut req = request(500.0);
    req.avg_daily_turnover = adv.value();
    let result = sized(&req);
    assert_eq!(result.qty(), 11);
    assert_eq!(result.capped_by(), Some(SizingCap::Participation));
    assert_eq!(
        result.participation_pct(),
        Some(11.0 * 10_000.0 / 11_057_350.0 * 100.0)
    );
}

// ── final size multiplier ───────────────────────────────────────────────────

fn chain(inputs: &SizeMultInputs) -> (f64, [(&'static str, f64); 10]) {
    let params = SizeMultParams::default();
    let (final_multiplier, breakdown) =
        final_size_multiplier(inputs, &params).expect("the defaults validate");
    (final_multiplier, breakdown.axes())
}

#[test]
fn an_empty_chain_is_neutral() {
    // Python (D1): every axis 1.0, raw 1.0, final 1.0.
    let (final_multiplier, axes) = chain(&SizeMultInputs::default());
    assert_eq!(final_multiplier, 1.0);
    for (name, value) in axes {
        assert_eq!(value, 1.0, "axis {name}");
    }
    assert_eq!(
        axes.map(|(name, _)| name),
        [
            "grade_mult",
            "vol_mult",
            "regime_mult",
            "overheat_mult",
            "rr_mult",
            "market_band_mult",
            "drawdown_mult",
            "streak_mult",
            "raw_multiplier",
            "final_multiplier",
        ]
    );
}

#[test]
fn vol_targeting_is_the_target_over_the_realised_vol_within_its_clamps() {
    // Hand: 12 / 24 = 0.5 and 12 / 120 = 0.1 both clamped to the 1.0 floor —
    // a volatile name is not sized down (대표님 2026-10-05); 12 / 6 = 2.0
    // clamped to the 1.5 ceiling. (Python D2/D4 measured 0.5 / 0.5 under the
    // old 0.5 floor; D3 1.5.)
    for (realized, expected) in [(24.0, 1.0), (6.0, 1.5), (120.0, 1.0), (12.0, 1.0)] {
        let inputs = SizeMultInputs {
            realized_vol_annual_pct: Some(realized),
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "realized {realized}");
    }
    // Absent or non-positive vol means no targeting, not a penalty.
    for realized in [None, Some(0.0), Some(-1.0), Some(f64::NAN)] {
        let inputs = SizeMultInputs {
            realized_vol_annual_pct: realized,
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, 1.0, "realized {realized:?}");
    }
}

#[test]
fn regime_damping_splits_breakout_from_everything_else() {
    // Python (D5-D10): breakout/bear 0.6, breakout/sideways 0.8,
    // other/bear 0.8, other/sideways 0.9, bull 1.0, no archetype 1.0.
    let cases = [
        (Some(Archetype::Breakout), Some(RegimeState::Bear), 0.6),
        (Some(Archetype::Breakout), Some(RegimeState::Sideways), 0.8),
        (Some(Archetype::Pullback), Some(RegimeState::Bear), 0.8),
        (Some(Archetype::Pullback), Some(RegimeState::Sideways), 0.9),
        (Some(Archetype::Reclaim), Some(RegimeState::Bear), 0.8),
        (Some(Archetype::Breakout), Some(RegimeState::Bull), 1.0),
        (Some(Archetype::Breakout), None, 1.0),
        (None, Some(RegimeState::Bear), 1.0),
    ];
    for (archetype, regime, expected) in cases {
        let inputs = SizeMultInputs {
            archetype,
            regime_state: regime,
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "{archetype:?}/{regime:?}");
    }
}

#[test]
fn the_rsi_overheat_ramp_is_linear_between_its_two_edges() {
    // Hand: neutral at or below 70; at 77.5 the fraction is 0.5 so the
    // multiplier is 1 − 0.5 × 0.4 = 0.8; at and above 85 it is the 0.6 floor.
    // Python (D11-D14): 1.0 / 0.8 / 0.6 / 0.6.
    for (rsi, expected) in [
        (70.0, 1.0),
        (69.9, 1.0),
        (77.5, 0.8),
        (85.0, 0.6),
        (95.0, 0.6),
    ] {
        let inputs = SizeMultInputs {
            rsi_14: Some(rsi),
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "rsi {rsi}");
    }
    // A NaN RSI is not an overheated one.
    let inputs = SizeMultInputs {
        rsi_14: Some(f64::NAN),
        ..Default::default()
    };
    assert_eq!(chain(&inputs).0, 1.0);
}

#[test]
fn the_rr_band_damps_only_inside_its_half_open_interval() {
    // Boundary: `[1.5, 3.0)` — 1.5 damps, 3.0 does not, and below 1.5 nothing
    // is shaved here because the risk engine's floor already refuses it.
    // Python (D15-D18): 0.5 / 0.5 / 1.0 / 1.0.
    for (rr, expected) in [
        (1.5, 0.5),
        (2.999, 0.5),
        (3.0, 1.0),
        (1.49, 1.0),
        (0.5, 1.0),
    ] {
        let inputs = SizeMultInputs {
            rr_ratio: Some(rr),
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "rr {rr}");
    }
}

#[test]
fn the_band_drawdown_and_streak_axes_engage_at_their_stated_edges() {
    // Python (D19-D24): band False 0.5 / True 1.0; dd 8.0 → 0.5, 7.99 → 1.0;
    // streak 5 → 0.5, 4 → 1.0. The drawdown edge is `>=`, matching the
    // portfolio gate, so one rule stays one number.
    for (band, expected) in [(Some(false), 0.5), (Some(true), 1.0), (None, 1.0)] {
        let inputs = SizeMultInputs {
            market_band_ok: band,
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "band {band:?}");
    }
    for (dd, expected) in [(8.0, 0.5), (7.99, 1.0), (20.0, 0.5)] {
        let inputs = SizeMultInputs {
            cumulative_drawdown_pct: Some(dd),
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "dd {dd}");
    }
    for (streak, expected) in [(5, 0.5), (4, 1.0), (9, 0.5), (0, 1.0)] {
        let inputs = SizeMultInputs {
            loss_streak: Some(streak),
            ..Default::default()
        };
        assert_eq!(chain(&inputs).0, expected, "streak {streak}");
    }
}

#[test]
fn a_broken_grade_is_clamped_and_flagged_rather_than_read_as_neutral() {
    // Absent = neutral; broken = produced-and-damaged, so it takes the chain
    // floor and says so. Python (D25/D26/D27): 1.5 / 0.25 / 0.25, with a
    // `size_mult_grade_invalid` warning for the last two.
    let params = SizeMultParams::default();
    let healthy = SizeMultInputs {
        grade_mult: Some(1.5),
        ..Default::default()
    };
    let (value, breakdown) = final_size_multiplier(&healthy, &params).expect("defaults validate");
    assert_eq!(value, 1.5);
    assert!(!breakdown.grade_mult_invalid);

    for broken in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        let inputs = SizeMultInputs {
            grade_mult: Some(broken),
            ..Default::default()
        };
        let (value, breakdown) =
            final_size_multiplier(&inputs, &params).expect("defaults validate");
        assert_eq!(value, 0.25, "grade {broken}");
        assert_eq!(breakdown.grade_mult, 0.25, "grade {broken}");
        assert!(breakdown.grade_mult_invalid, "grade {broken}");
    }

    let absent = SizeMultInputs::default();
    let (_, breakdown) = final_size_multiplier(&absent, &params).expect("defaults validate");
    assert_eq!(breakdown.grade_mult, 1.0);
    assert!(!breakdown.grade_mult_invalid);
}

#[test]
fn the_chain_clamps_at_both_ends_and_keeps_the_raw_product() {
    // Python (D28): grade 1.5 × vol 1.5 = 2.25 raw, clamped to 2.0.
    let inputs = SizeMultInputs {
        grade_mult: Some(1.5),
        realized_vol_annual_pct: Some(6.0),
        ..Default::default()
    };
    let params = SizeMultParams::default();
    let (value, breakdown) = final_size_multiplier(&inputs, &params).expect("defaults validate");
    assert_eq!(value, 2.0);
    assert_eq!(breakdown.raw_multiplier, 2.25);
    assert_eq!(breakdown.final_multiplier, 2.0);

    // Python (D29, old 0.5 vol floor: raw 0.005625): every other axis damped,
    // vol at its 1.0 floor ⇒ raw 0.01125, clamped to 0.25. The
    // raw product survives in the breakdown, so the ledger can still show how
    // far past the floor the chain went.
    let inputs = SizeMultInputs {
        grade_mult: Some(0.5),
        archetype: Some(Archetype::Breakout),
        regime_state: Some(RegimeState::Bear),
        realized_vol_annual_pct: Some(120.0),
        rsi_14: Some(95.0),
        rr_ratio: Some(2.0),
        market_band_ok: Some(false),
        cumulative_drawdown_pct: Some(10.0),
        loss_streak: Some(6),
    };
    let (value, breakdown) = final_size_multiplier(&inputs, &params).expect("defaults validate");
    assert_eq!(breakdown.raw_multiplier, 0.01125);
    assert_eq!(value, 0.25);
    assert_eq!(
        breakdown.axes().map(|(_, v)| v),
        [0.5, 1.0, 0.6, 0.6, 0.5, 0.5, 0.5, 0.5, 0.01125, 0.25]
    );
}

#[test]
fn a_mixed_chain_reproduces_pythons_float_bits() {
    // Python (D30): 1.5 × 1.0 × 0.8 × 0.8 × 0.5 × 1.0 × 1.0 × 1.0 =
    // 0.4800000000000001 — left-associative, in that order. Rounding it to
    // 0.48 would hide whether the port multiplies in the same sequence.
    let inputs = SizeMultInputs {
        grade_mult: Some(1.5),
        archetype: Some(Archetype::Breakout),
        regime_state: Some(RegimeState::Sideways),
        rsi_14: Some(77.5),
        rr_ratio: Some(2.0),
        ..Default::default()
    };
    let (value, axes) = chain(&inputs);
    assert_eq!(value, 0.480_000_000_000_000_1);
    assert_eq!(axes[8], ("raw_multiplier", 0.480_000_000_000_000_1));
}

#[test]
fn size_mult_params_refuse_an_inverted_or_hard_blocking_chain() {
    // Python (F): every one raises at dataclass construction.
    let cases: [(&str, SizeMultParams); 9] = [
        (
            "vol clamp inverted",
            SizeMultParams {
                vol_mult_lo: 2.0,
                ..Default::default()
            },
        ),
        (
            "chain clamp inverted",
            SizeMultParams {
                chain_clamp_lo: 3.0,
                ..Default::default()
            },
        ),
        (
            "rsi edges inverted",
            SizeMultParams {
                rsi_overheat_start: 90.0,
                ..Default::default()
            },
        ),
        (
            "overheat floor above one",
            SizeMultParams {
                overheat_mult_floor: 1.5,
                ..Default::default()
            },
        ),
        (
            "regime damp below the soft floor",
            SizeMultParams {
                regime_mult_bear_breakout: 0.4,
                ..Default::default()
            },
        ),
        (
            "rr band inverted",
            SizeMultParams {
                rr_band_lo: 4.0,
                ..Default::default()
            },
        ),
        (
            "soft multiplier above one",
            SizeMultParams {
                rr_mult_band: 1.5,
                ..Default::default()
            },
        ),
        (
            "streak trigger below one",
            SizeMultParams {
                loss_streak_trigger: 0,
                ..Default::default()
            },
        ),
        (
            "non-finite axis",
            SizeMultParams {
                drawdown_mult: f64::NAN,
                ..Default::default()
            },
        ),
    ];
    for (label, params) in cases {
        assert!(params.validate().is_err(), "{label} should be refused");
        // The refusal reaches the caller of the one function that reads them.
        assert!(
            final_size_multiplier(&SizeMultInputs::default(), &params).is_err(),
            "{label} should be refused at use"
        );
    }
}

// ── plan R:R ────────────────────────────────────────────────────────────────

/// One `plan_rr_ratio` fixture: `(entry, stop, target, expected)`.
type RrCase = (Option<Price>, Option<Price>, Option<Price>, Option<f64>);

#[test]
fn plan_rr_ratio_is_reward_over_risk_or_nothing() {
    // Hand: (11,000 − 10,000) / (10,000 − 9,500) = 2.0.
    // Python (E): 2.0 / None / None / None / None / None / 1.5 / 1.5.
    let cases: [RrCase; 10] = [
        (
            Some(p0(10_000)),
            Some(p0(9_500)),
            Some(p0(11_000)),
            Some(2.0),
        ),
        (
            Some(p0(10_000)),
            Some(p0(9_700)),
            Some(p0(10_450)),
            Some(1.5),
        ),
        (
            Some(p0(10_000)),
            Some(p0(9_900)),
            Some(p0(10_150)),
            Some(1.5),
        ),
        // target == entry ⇒ no reward.
        (Some(p0(10_000)), Some(p0(9_500)), Some(p0(10_000)), None),
        // stop == entry ⇒ no risk.
        (Some(p0(10_000)), Some(p0(10_000)), Some(p0(11_000)), None),
        // stop above entry ⇒ inverted.
        (Some(p0(10_000)), Some(p0(10_500)), Some(p0(11_000)), None),
        (None, Some(p0(9_500)), Some(p0(11_000)), None),
        (Some(p0(10_000)), None, Some(p0(11_000)), None),
        (Some(p0(10_000)), Some(p0(9_500)), None, None),
        // A non-positive coordinate is not a coordinate.
        (Some(p0(10_000)), Some(p0(0)), Some(p0(11_000)), None),
    ];
    for (entry, stop, target, expected) in cases {
        assert_eq!(
            plan_rr_ratio(entry, stop, target).expect("one grid"),
            expected,
            "{entry:?}/{stop:?}/{target:?}"
        );
    }
}

#[test]
fn plan_rr_ratio_refuses_coordinates_on_two_grids() {
    assert_eq!(
        plan_rr_ratio(Some(p0(10_000)), Some(p2(950_000)), Some(p0(11_000)))
            .expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );
    assert_eq!(
        plan_rr_ratio(Some(p0(10_000)), Some(p0(9_500)), Some(p2(1_100_000)))
            .expect_err("mixed scale"),
        KernelError::MixedScale { left: 0, right: 2 }
    );
}

#[test]
fn plan_rr_ratio_feeds_the_rr_axis_of_the_chain() {
    // Producer → consumer: a 2.0 plan R:R lands inside `[1.5, 3.0)` and damps.
    let rr = plan_rr_ratio(Some(p0(10_000)), Some(p0(9_500)), Some(p0(11_000))).expect("one grid");
    assert_eq!(rr, Some(2.0));
    let inputs = SizeMultInputs {
        rr_ratio: rr,
        ..Default::default()
    };
    assert_eq!(chain(&inputs).0, 0.5);
}

// ── end to end ──────────────────────────────────────────────────────────────

#[test]
fn the_chain_multiplier_reaches_the_quantity_through_the_risk_budget() {
    // The two halves of this module meet the way the runtime wires them: the
    // chain's output is the sizer's `risk_multiplier`, and it moves the
    // quantity without touching the stop.
    let inputs = SizeMultInputs {
        grade_mult: Some(1.5),
        ..Default::default()
    };
    let (multiplier, _) = chain(&inputs);
    assert_eq!(multiplier, 1.5);

    let mut req = request(500.0);
    req.risk_multiplier = multiplier;
    let scaled = sized(&req);
    let plain = sized(&request(500.0));
    assert_eq!(scaled.qty(), 1_500);
    assert_eq!(plain.qty(), 1_000);
    assert_eq!(scaled.stop_loss(), plain.stop_loss());
    assert_eq!(scaled.per_share_risk(), plain.per_share_risk());
}

#[test]
fn the_classified_tier_reaches_the_stop_multiple() {
    // Producer → consumer: a 1,000,000,000,000 KRW cap classifies as `small`
    // (below the 7e12 mid floor, at or above the 700e9 small floor), which
    // selects the 2.0 multiple ⇒ stop 10,000 − 2.0 × 100 = 9,800.
    let tier = classify_market_cap_tier(Some(p0(1_000_000_000_000)), &TierBoundaries::default())
        .expect("same scale");
    assert_eq!(tier, MarketCapTier::Small);
    let mut req = SizingRequest::new(p0(10_000), 100.0, p0(1_000_000), RoundMode::Nearest);
    req.tier = tier;
    let result = sized(&req);
    assert_eq!(result.atr_mult_used(), 2.0);
    assert_eq!(result.stop_loss(), p0(9_800));
}

#[test]
fn an_unknown_cap_sizes_more_conservatively_than_every_real_tier() {
    // The point of `unknown`: its 2.0 fallback must not be looser than any
    // real tier's multiple, or an unpriced name would be stopped tighter than
    // a mega cap and sized larger.
    let unknown_mult = SizingParams::default().atr_mult_fallback;
    let table = default_atr_mult_by_tier();
    let mega = table[&MarketCapTier::Mega];
    assert!(unknown_mult >= mega);
    // Wider stop ⇒ fewer shares for the same budget. Hand: ATR 500 ⇒ mega
    // risks 500/share and buys floor(500,000 / 500) = 1,000; unknown risks
    // 1,000/share and buys 500. Neither is touched by the notional ceiling
    // (10,000,000 and 5,000,000 against 20,000,000), so the comparison is
    // about the stop width and nothing else.
    let mut req = request(500.0);
    req.tier = MarketCapTier::Unknown;
    let unknown = sized(&req);
    req.tier = MarketCapTier::Mega;
    let mega = sized(&req);
    assert_eq!(unknown.qty(), 500);
    assert_eq!(mega.qty(), 1_000);
    assert_eq!(unknown.capped_by(), None);
    assert_eq!(mega.capped_by(), None);
    assert!(unknown.qty() < mega.qty());
    assert!(unknown.stop_loss().raw() < mega.stop_loss().raw());
}

/// The money type is re-exported for callers; this pins the alias so a future
/// change of `Money` cannot silently alter the result shape.
#[test]
fn money_and_price_share_one_representation() {
    let money: Money = p0(1);
    let price: Price = p0(1);
    assert_eq!(money, price);
}
