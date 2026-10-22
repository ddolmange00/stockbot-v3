//! The ladder profile (`plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile',
//! v1.15-b; 정민님 2026-10-12): the `SWING_PM_V5` grammar as
//! `S03S_SWING_PULLBACK_BUY@1.1.0` declares it, the refusals stage 6 gives a
//! profile that does not fit, the pair's stop-width cap the factory and plan
//! gate 4 read, and the profile ladder's arithmetic
//! (`swing_ladder::plan_profile_ladder`).

use std::fs;
use std::path::PathBuf;

use stock_data::screen::setups::Timing;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_strategy::compile;
use stock_strategy::error::CompileError;
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::policy_params::{EntryHold, PositionGrammar};
use stock_strategy::position_policy_params;
use stock_strategy::swing_ladder::{
    LadderRefusal, PlannedTranche, ProfileLadderInput, plan_profile_ladder,
};

const C3: &str = "C3_SMA50_FIRST_TOUCH";

fn read(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn s03s(version: &str) -> String {
    read(&format!(
        "strategies/packages/S03S_SWING_PULLBACK_BUY/{version}/strategy.toml"
    ))
}

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn compiled(source: &str) -> CompiledPackage {
    compile(source, &context())
        .unwrap_or_else(|error| panic!("must compile: {} {error}", error.code()))
}

fn refused(source: &str) -> CompileError {
    match compile(source, &context()) {
        Ok(_) => panic!("must not compile"),
        Err(error) => error,
    }
}

/// `source` with one line of the 1.1.0 profile replaced.
fn with_line(source: &str, key: &str, line: &str) -> String {
    let mut out = String::new();
    let mut hit = false;
    for current in source.lines() {
        if current.starts_with(&format!("{key} =")) {
            out.push_str(line);
            hit = true;
        } else {
            out.push_str(current);
        }
        out.push('\n');
    }
    assert!(hit, "{key} is a line of the source");
    out
}

/// 1.1.0 = 1.0.0 with `SWING_PM_V5` and the profile: the canonical PM text is
/// 1.0.0's under the V5 name, followed by the profile's ten keys, exactly.
#[test]
fn s03s_1_1_0_declares_the_c3_profile() {
    let old = position_policy_params(&compiled(&s03s("1.0.0")).frozen.ir).expect("1.0.0");
    let new = position_policy_params(&compiled(&s03s("1.1.0")).frozen.ir).expect("1.1.0");
    assert_eq!(old.grammar(), PositionGrammar::SwingLadder);
    assert_eq!(new.grammar(), PositionGrammar::SwingLadderProfile);
    assert!(old.ladder_profile().is_none());
    let profile = new.ladder_profile().expect("the profile");
    assert_eq!(profile.amount_weights(), &[1, 2, 2]);
    assert_eq!(profile.loss_ppm(), Some(40_000), "4 % of the base");
    assert_eq!(profile.stop_width_cap_ppm(), 300_000, "30 % of E");
    assert_eq!(profile.notional_cap_ppm(), 300_000, "30 % of the base");
    assert_eq!(profile.min_leg_gap_atr_ppm(), 500_000);
    assert_eq!(profile.leg_ttl_sessions(), 20);
    assert_eq!(profile.entry_hold(), Some(EntryHold::On));
    assert_eq!(profile.hold_zone_atr_ppm(), Some(1_000_000));
    assert_eq!(
        profile.pairs().collect::<Vec<_>>(),
        vec![(C3, Timing::LimitAtLine)]
    );
    let expected = format!(
        "{};ladder_profile_pairs=C3_SMA50_FIRST_TOUCH:T4;ladder_profile_markets=KR;\
         ladder_profile_amount_weights=1,2,2;ladder_profile_loss_pct=40000;\
         ladder_profile_stop_width_cap_pct=300000;ladder_profile_notional_cap_pct=300000;\
         ladder_profile_min_leg_gap_atr=500000;ladder_profile_leg_ttl_sessions=20;\
         ladder_profile_entry_hold=ON;ladder_profile_hold_zone_atr=1000000",
        old.canonical_text()
            .replacen("SWING_PM_V4;", "SWING_PM_V5;", 1)
    );
    assert_eq!(new.canonical_text(), expected);
}

/// The pair's cap (§3 step 5, plan gate 4): the profile's for C3 on T4 in KR,
/// the package's 8 % for C3 in the US and for every other pair.
#[test]
fn the_profile_governs_c3_on_t4_in_kr_only() {
    let params = position_policy_params(&compiled(&s03s("1.1.0")).frozen.ir).expect("1.1.0");
    let cap = |setup, timing, market| params.stop_width_cap_ppm_for(setup, timing, market);
    assert_eq!(cap(C3, Timing::LimitAtLine, MarketId::Kr), Some(300_000));
    assert_eq!(cap(C3, Timing::LimitAtLine, MarketId::Us), Some(80_000));
    assert_eq!(
        cap("C2_EMA10_PULLBACK", Timing::LimitAtLine, MarketId::Kr),
        Some(80_000)
    );
    assert_eq!(
        cap("C5_H2_PULLBACK", Timing::SignalBar, MarketId::Kr),
        Some(80_000)
    );
    assert!(
        params
            .profile_for(C3, Timing::LimitAtLine, MarketId::Kr)
            .is_some()
    );
    assert!(
        params
            .profile_for(C3, Timing::LimitAtLine, MarketId::Us)
            .is_none()
    );
    let old = position_policy_params(&compiled(&s03s("1.0.0")).frozen.ir).expect("1.0.0");
    assert_eq!(
        old.stop_width_cap_ppm_for(C3, Timing::LimitAtLine, MarketId::Kr),
        Some(80_000)
    );
}

/// Stage 6 refuses a profile that does not fit its package or its grammar.
#[test]
fn a_profile_that_does_not_fit_is_refused() {
    let source = s03s("1.1.0");
    let cases = [
        // A pair of another rule.
        (
            "ladder_profile_pairs",
            r#"ladder_profile_pairs = ["A1_52W_HIGH:T2"]"#,
            "POLICY_INCOMPATIBLE",
        ),
        // The package's own pair, but not T4.
        (
            "ladder_profile_pairs",
            r#"ladder_profile_pairs = ["C5_H2_PULLBACK:T5"]"#,
            "POLICY_INCOMPATIBLE",
        ),
        // No catalog pair by that spelling.
        (
            "ladder_profile_pairs",
            r#"ladder_profile_pairs = ["C3_SMA50_FIRST_TOUCH:T5"]"#,
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_pairs",
            r#"ladder_profile_pairs = ["C3_SMA50_FIRST_TOUCH:T4", "C3_SMA50_FIRST_TOUCH:T4"]"#,
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_pairs",
            r#"ladder_profile_pairs = []"#,
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_markets",
            r#"ladder_profile_markets = ["JP"]"#,
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_amount_weights",
            "ladder_profile_amount_weights = [1, 0, 2]",
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_amount_weights",
            "ladder_profile_amount_weights = [1, 2, 2, 2]",
            "POLICY_PARAM_INVALID",
        ),
        // 정민님 ④: no planned stop beyond half the entry.
        (
            "ladder_profile_stop_width_cap_pct",
            "ladder_profile_stop_width_cap_pct = 60.0",
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_loss_pct",
            "ladder_profile_loss_pct = 0.0",
            "POLICY_PARAM_INVALID",
        ),
        (
            "ladder_profile_entry_hold",
            r#"ladder_profile_entry_hold = "MAYBE""#,
            "POLICY_PARAM_INVALID",
        ),
    ];
    for (key, line, code) in cases {
        let error = refused(&with_line(&source, key, line));
        assert_eq!(error.code(), code, "{line}: {error}");
    }
    // A V4 body does not take the profile's keys.
    let v4 = source.replacen(
        r#"policy_ref = "SWING_PM_V5""#,
        r#"policy_ref = "SWING_PM_V4""#,
        1,
    );
    assert_ne!(v4, source, "1.1.0 pins SWING_PM_V5");
    let error = refused(&v4);
    assert_eq!(error.code(), "POLICY_PARAM_UNKNOWN", "{error}");
}

fn px(raw: i64) -> Price {
    Price::new(raw, 0).expect("a won price")
}

fn input(atr: i128, cash: Option<i128>, order_cap: Option<i128>) -> ProfileLadderInput<'static> {
    ProfileLadderInput {
        market: MarketId::Kr,
        entry: px(10_000),
        invalidation: px(7_100),
        hard_stop: px(6_900),
        atr,
        weights: &[1, 2, 2],
        min_leg_gap_atr_ppm: 500_000,
        loss_budget: 800_000,
        notional_cap: 6_000_000,
        order_cap,
        cash,
    }
}

fn tranches(plan: &[(i64, i64)]) -> Vec<PlannedTranche> {
    plan.iter()
        .map(|&(price, qty)| PlannedTranche {
            price: px(price),
            qty,
        })
        .collect()
}

/// NAV 20 M: L = 800 000, cap 6 000 000. Legs 10 000 · 8 550 · 7 820 (the
/// setup ladder's prices), money 1:2:2, the loss at H ≤ L after the floors.
#[test]
fn the_profile_ladder_weights_money_and_keeps_the_loss_under_l() {
    let plan = plan_profile_ladder(&input(400, None, None)).expect("a plan");
    assert_eq!(
        plan.ladder.tranches,
        tranches(&[(10_000, 85), (8_550, 200), (7_820, 219)])
    );
    assert_eq!(plan.unit, 859_052);
    assert_eq!(plan.ladder.planned_risk, 794_980);
    assert!(plan.ladder.planned_risk <= 800_000);
    assert_eq!(plan.ladder.planned_notional, 4_272_580);
    assert_eq!(plan.ladder.planned_qty, 504);
    assert_eq!(plan.ladder.sized_budget, 800_000);
    assert!(!plan.notional_capped && !plan.cash_clipped && !plan.order_capped);
}

/// Legs nearer than 0.5 ATR (1 500) to the leg above are re-placed, not dropped (정민님
/// 2026-10-22): 8 550 is 1 450 under E, so leg 2 moves to the quarter leg 7 820 (2 180 under E).
/// Each leg keeps its share of the notional cap over the declared weights (6 000 000 / 5 per
/// weight, lead 2026-10-22). Before, every leg went and E stood alone (120 shares, risk 372 000).
#[test]
fn legs_nearer_than_the_gap_are_re_placed_deeper() {
    let plan = plan_profile_ladder(&input(3_000, None, None)).expect("a plan");
    assert_eq!(plan.ladder.tranches, tranches(&[(10_000, 120), (7_820, 306)]));
    assert_eq!(plan.ladder.planned_risk, 653_520);
    assert!(plan.ladder.planned_risk <= 800_000);
    assert!(plan.notional_capped);
}

/// 067310 at 2026-10-22 09:03 (S12 D4 T4): E 38 600, X 36 650, H 35 000, ATR 3 300 (gap 1 650).
/// The half-way (37 600) and quarter (37 100) legs are nearer than the gap; leg 2 goes to the
/// first tick above X, 36 700 — the add at the support's whipsaw zone. A band narrower than the
/// gap even there keeps E alone (018880: E 3 890, X 3 820, gap 105 — 3 825 is 65 under E).
#[test]
fn a_narrow_band_puts_leg_two_just_above_the_support() {
    let wide = plan_profile_ladder(&ProfileLadderInput {
        entry: px(38_600),
        invalidation: px(36_650),
        hard_stop: px(35_000),
        atr: 3_300,
        weights: &[2, 1, 1],
        loss_budget: 4_000_000,
        notional_cap: 30_000_000,
        ..input(3_300, None, None)
    })
    .expect("a plan");
    let prices: Vec<i64> = wide.ladder.tranches.iter().map(|t| t.price.raw()).collect();
    assert_eq!(prices, [38_600, 36_700]);
    assert!(wide.ladder.planned_risk <= 4_000_000);
    let narrow = plan_profile_ladder(&ProfileLadderInput {
        entry: px(3_890),
        invalidation: px(3_820),
        hard_stop: px(3_715),
        atr: 210,
        weights: &[2, 1, 1],
        loss_budget: 4_000_000,
        notional_cap: 30_000_000,
        ..input(210, None, None)
    })
    .expect("a plan");
    let prices: Vec<i64> = narrow.ladder.tranches.iter().map(|t| t.price.raw()).collect();
    assert_eq!(prices, [3_890]);
}

/// A narrow stop: the notional cap binds and the loss stays under L.
#[test]
fn the_notional_cap_scales_the_whole_ladder() {
    let plan = plan_profile_ladder(&ProfileLadderInput {
        invalidation: px(9_300),
        hard_stop: px(9_100),
        atr: 200,
        ..input(200, None, None)
    })
    .expect("a plan");
    assert_eq!(
        plan.ladder.tranches,
        tranches(&[(10_000, 120), (9_650, 248), (9_470, 253)])
    );
    assert!(plan.notional_capped);
    assert_eq!(plan.ladder.planned_notional, 5_989_110);
    assert_eq!(plan.ladder.planned_risk, 338_010);
}

/// Cash scales the whole ladder, never one leg; the ADV cap cuts the leg it
/// binds.
#[test]
fn cash_scales_the_ladder_and_the_order_cap_cuts_legs() {
    let cash = plan_profile_ladder(&input(400, Some(2_000_000), None)).expect("a plan");
    assert_eq!(
        cash.ladder.tranches,
        tranches(&[(10_000, 40), (8_550, 93), (7_820, 102)])
    );
    assert!(cash.cash_clipped);
    let order = plan_profile_ladder(&input(400, None, Some(1_000_000))).expect("a plan");
    assert_eq!(
        order.ladder.tranches,
        tranches(&[(10_000, 85), (8_550, 116), (7_820, 127)])
    );
    assert!(order.order_capped);
    assert_eq!(order.ladder.planned_risk, 571_740);
}

/// No share at the top leg = no plan; a broken geometry = no plan.
#[test]
fn no_share_or_no_geometry_is_no_plan() {
    let poor = ProfileLadderInput {
        loss_budget: 100,
        ..input(400, None, None)
    };
    assert_eq!(plan_profile_ladder(&poor), Err(LadderRefusal::NoShares));
    let upside_down = ProfileLadderInput {
        hard_stop: px(7_200),
        ..input(400, None, None)
    };
    assert_eq!(
        plan_profile_ladder(&upside_down),
        Err(LadderRefusal::Geometry)
    );
}

/// Over a grid of geometries and budgets the plan never loses more than L at
/// H nor passes either cap, and the top leg is at E.
#[test]
fn the_plan_never_passes_l_or_the_caps() {
    for x in (5_000..9_900).step_by(370) {
        for cushion in [10, 120, 400] {
            let h = x - cushion;
            if h <= 0 {
                continue;
            }
            for budget in [50_000_i128, 800_000, 3_000_000] {
                for cap in [500_000_i128, 6_000_000] {
                    let entry = ProfileLadderInput {
                        invalidation: px(x),
                        hard_stop: px(h),
                        loss_budget: budget,
                        notional_cap: cap,
                        ..input(300, Some(5_000_000), Some(2_000_000))
                    };
                    let Ok(plan) = plan_profile_ladder(&entry) else {
                        continue;
                    };
                    let ladder = &plan.ladder;
                    assert!(ladder.planned_risk <= budget, "x {x} h {h} {budget}");
                    assert!(ladder.planned_notional <= cap, "x {x} h {h} {cap}");
                    assert!(ladder.planned_notional <= 5_000_000);
                    assert_eq!(ladder.tranches[0].price, px(10_000));
                    for tranche in &ladder.tranches {
                        assert!(
                            i128::from(tranche.qty) * i128::from(tranche.price.raw()) <= 2_000_000
                        );
                        assert!(tranche.price.raw() > x);
                    }
                }
            }
        }
    }
}
