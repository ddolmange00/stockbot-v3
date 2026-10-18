//! The V6 package round (`plan/impl/FLOW-1018.md` §1-9): the `SWING_PM_V6` grammar — a ladder
//! profile reduced to its shape, the planned loss the setup type table's (T-III, FLOW-1018 §1-4)
//! — and the package's `[entry] t4_hold` on every T4 pair in both markets, as a V6 body derived
//! from `S03S_SWING_PULLBACK_BUY@1.2.1` states them; the refusals the compiler gives a declaration
//! that does not fit; the US ladder's legs on the US tick grid.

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
use stock_strategy::swing_ladder::{ProfileLadderInput, plan_profile_ladder};

const C3: &str = "C3_SMA50_FIRST_TOUCH";

fn read(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn package(id: &str, version: &str) -> String {
    read(&format!("strategies/packages/{id}/{version}/strategy.toml"))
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

/// `source` with every line starting `<key> =` replaced by `line` (`None` = dropped).
fn with_line(source: &str, key: &str, line: Option<&str>) -> String {
    let mut out = String::new();
    let mut hit = false;
    for current in source.lines() {
        if current.starts_with(&format!("{key} =")) {
            hit = true;
            if let Some(line) = line {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(current);
            out.push('\n');
        }
    }
    assert!(hit, "{key} is a line of the source");
    out
}

/// `source` with `lines` after the one line that starts with `anchor`.
fn after(source: &str, anchor: &str, lines: &[&str]) -> String {
    let mut out = String::new();
    let mut hits = 0;
    for current in source.lines() {
        out.push_str(current);
        out.push('\n');
        if current.starts_with(anchor) {
            hits += 1;
            for line in lines {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    assert_eq!(hits, 1, "{anchor} is one line of the source");
    out
}

const HOLD: [&str; 2] = [r#"t4_hold = "ON""#, "t4_hold_zone_atr = 1.0"];

/// 1.2.1's body as a `SWING_PM_V6` package: the profile's shape in both markets, the setup type
/// table, the T4 hold on the entry.
fn v6() -> String {
    let source = package("S03S_SWING_PULLBACK_BUY", "1.2.1");
    let source = source.replacen(
        r#"policy_ref = "SWING_PM_V5""#,
        r#"policy_ref = "SWING_PM_V6""#,
        1,
    );
    let source = source.replacen(r#"version = "5.0.0""#, r#"version = "6.0.0""#, 1);
    let source = with_line(&source, "ladder_profile_loss_pct", None);
    let source = with_line(&source, "ladder_profile_entry_hold", None);
    let source = with_line(&source, "ladder_profile_hold_zone_atr", None);
    let source = with_line(
        &source,
        "ladder_profile_markets",
        Some(r#"ladder_profile_markets = ["KR", "US"]"#),
    );
    let source = with_line(
        &source,
        "risk_budget_policy_ref",
        Some(r#"risk_budget_policy_ref = "SETUP_TYPE_RISK_TIERS_V1""#),
    );
    after(&source, r#"confirm_tf = "M5""#, &HOLD)
}

/// The V6 body reads as the shape: V5's canonical text under the V6 name with the profile's own
/// loss and hold gone and US among its markets; the hold is the entry's, `ON`, 1 ATR.
#[test]
fn a_v6_profile_is_the_shape_and_its_hold_the_entry_s() {
    let v5 = position_policy_params(
        &compiled(&package("S03S_SWING_PULLBACK_BUY", "1.2.1"))
            .frozen
            .ir,
    )
    .expect("1.2.1");
    let package = compiled(&v6());
    let ir = &package.frozen.ir;
    let params = position_policy_params(ir).expect("the V6 body");
    assert_eq!(params.grammar(), PositionGrammar::SwingLadderShape);
    let profile = params.ladder_profile().expect("the shape");
    assert!(profile.is_shape());
    assert_eq!(profile.loss_ppm(), None, "the setup type table's");
    assert_eq!(profile.entry_hold(), None, "the entry's");
    assert_eq!(profile.hold_zone_atr_ppm(), None);
    assert!(profile.covers(MarketId::Kr) && profile.covers(MarketId::Us));
    assert_eq!(profile.amount_weights(), &[1, 2, 2]);
    assert_eq!(ir.entry.t4_hold, Some(EntryHold::On));
    assert_eq!(ir.entry.t4_hold_zone_atr_ppm, Some(1_000_000));
    let expected = v5
        .canonical_text()
        .replacen("SWING_PM_V5;", "SWING_PM_V6;", 1)
        .replacen(
            ";ladder_profile_markets=KR;",
            ";ladder_profile_markets=KR,US;",
            1,
        )
        .replacen(";ladder_profile_loss_pct=40000", "", 1)
        .replacen(";ladder_profile_entry_hold=ON", "", 1)
        .replacen(";ladder_profile_hold_zone_atr=1000000", "", 1);
    assert_eq!(params.canonical_text(), expected);
}

/// FLOW-1018 §1-9 rule 1: the profile governs every one of its T4 pairs in both markets.
#[test]
fn the_profile_governs_ladder_pairs_in_kr_and_us() {
    let params = position_policy_params(&compiled(&v6()).frozen.ir).expect("the V6 body");
    for pair in [
        "C2_EMA10_PULLBACK",
        "C2_EMA21_PULLBACK",
        C3,
        "C4_SUPPORT_ZONE",
        "D1_BOX_BOTTOM",
        "D2_CONFLUENCE_ZONE",
    ] {
        for market in [MarketId::Kr, MarketId::Us] {
            assert!(
                params
                    .profile_for(pair, Timing::LimitAtLine, market)
                    .is_some(),
                "{pair} {market:?}"
            );
        }
    }
    assert!(
        params
            .profile_for("C5_H2_PULLBACK", Timing::SignalBar, MarketId::Us)
            .is_none()
    );
}

/// The US pair's `STOP_TOO_WIDE` cap is the profile's 30 %, not the package's 8 % (§3 step 5,
/// plan gate 4 read the same value); a pair it does not govern keeps 8 %.
#[test]
fn us_profile_stop_cap_is_the_profiles() {
    let params = position_policy_params(&compiled(&v6()).frozen.ir).expect("the V6 body");
    let cap = |setup, timing, market| params.stop_width_cap_ppm_for(setup, timing, market);
    assert_eq!(cap(C3, Timing::LimitAtLine, MarketId::Us), Some(300_000));
    assert_eq!(cap(C3, Timing::LimitAtLine, MarketId::Kr), Some(300_000));
    assert_eq!(
        cap("C5_H2_PULLBACK", Timing::SignalBar, MarketId::Us),
        Some(80_000)
    );
}

/// The compiler refuses a declaration that does not fit: a V6 profile without the setup type
/// table, V5 keys under the V6 name, a T4 hold beside a V5 profile (which owns its own) or on a
/// package with no T4 entry, an `ON` hold the entry guard does not read, the hold without its
/// zone (or the zone alone), a zone out of range, a value no spelling names. `OBSERVE` is
/// recorded only, so the guard need not read it.
#[test]
fn a_t4_hold_or_a_v6_profile_that_does_not_fit_is_refused() {
    let source = v6();
    let flat = with_line(
        &source,
        "risk_budget_policy_ref",
        Some(r#"risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1""#),
    );
    let error = refused(&flat);
    assert_eq!(error.code(), "POLICY_INCOMPATIBLE", "{error}");
    assert!(
        error.to_string().contains("SETUP_TYPE_RISK_TIERS_V1"),
        "{error}"
    );

    let v5_keys = package("S03S_SWING_PULLBACK_BUY", "1.2.1").replacen(
        r#"policy_ref = "SWING_PM_V5""#,
        r#"policy_ref = "SWING_PM_V6""#,
        1,
    );
    assert_eq!(refused(&v5_keys).code(), "POLICY_PARAM_UNKNOWN");

    let beside_v5 = after(
        &package("S03S_SWING_PULLBACK_BUY", "1.2.1"),
        r#"confirm_tf = "M5""#,
        &HOLD,
    );
    let error = refused(&beside_v5);
    assert_eq!(error.code(), "POLICY_INCOMPATIBLE", "{error}");
    assert!(error.to_string().contains("SWING_PM_V5"), "{error}");

    let no_t4 = after(
        &package("S04_SWING_BREAKOUT", "1.6.2"),
        r#"confirm_tf = "M5""#,
        &HOLD,
    );
    let error = refused(&no_t4);
    assert_eq!(error.code(), "POLICY_INCOMPATIBLE", "{error}");
    assert!(error.to_string().contains("T4_LIMIT_AT_LINE"), "{error}");

    let unread = with_line(
        &source,
        "can_trigger",
        Some(r#"can_trigger = "setup_fire""#),
    );
    let error = refused(&unread);
    assert_eq!(error.code(), "POLICY_INCOMPATIBLE", "{error}");
    assert!(error.to_string().contains("NOT setup_hold"), "{error}");
    let observed = with_line(&unread, "t4_hold", Some(r#"t4_hold = "OBSERVE""#));
    let ir = compiled(&observed).frozen.ir;
    assert_eq!(ir.entry.t4_hold, Some(EntryHold::Observe));

    let no_zone = with_line(&source, "t4_hold_zone_atr", None);
    assert_eq!(refused(&no_zone).code(), "DEFAULT_EXPANSION_AMBIGUOUS");
    let zone_alone = with_line(&source, "t4_hold", None);
    assert_eq!(refused(&zone_alone).code(), "DEFAULT_EXPANSION_AMBIGUOUS");
    for zone in ["t4_hold_zone_atr = 0.0", "t4_hold_zone_atr = 10.5"] {
        let error = refused(&with_line(&source, "t4_hold_zone_atr", Some(zone)));
        assert_eq!(error.code(), "INVALID_VALUE", "{zone}: {error}");
    }
    let error = refused(&with_line(&source, "t4_hold", Some(r#"t4_hold = "MAYBE""#)));
    assert_eq!(error.code(), "INVALID_ENUM", "{error}");
}

/// FLOW-1018 §1-9: a US profile ladder's legs fall on the US tick grid — `E` $100.00, `X` $71.00:
/// legs at $100.00 · ⌊(E + X)/2⌋ = $85.50 · ⌊X + (E − X)/4⌋ = $78.25 (a cent is the tick; the KR
/// grid floors the same arithmetic to 7,820), and the plan's loss at `H` stays under `L`.
#[test]
fn us_ladder_legs_round_to_the_us_tick_grid() {
    let cents = |raw: i64| Price::new(raw, 2).expect("a dollar price");
    let plan = plan_profile_ladder(&ProfileLadderInput {
        market: MarketId::Us,
        entry: cents(10_000),
        invalidation: cents(7_100),
        hard_stop: cents(6_900),
        atr: 400,
        weights: &[1, 2, 2],
        min_leg_gap_atr_ppm: 500_000,
        loss_budget: 800_000,
        notional_cap: 6_000_000,
        order_cap: None,
        cash: None,
    })
    .expect("a plan");
    let prices: Vec<i64> = plan
        .ladder
        .tranches
        .iter()
        .map(|tranche| tranche.price.raw())
        .collect();
    assert_eq!(prices, vec![10_000, 8_550, 7_825]);
    assert!(plan.ladder.planned_risk <= 800_000);
}
