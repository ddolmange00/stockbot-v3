//! Golden: the eight STR-31 setup packages as authored under
//! `strategies/packages/` (`plan/impl/STR-31-setups.md` §2, §8 WP-F) compile
//! onto the shared model, each package's `pm` fingerprint axis is the one the
//! capital priority table names (`strategies/capital/setup_priority.v1.json`,
//! §5 — a row whose `pm` differs is `priority_row_missing`), and
//! `S04_SWING_BREAKOUT@1.4.0` compiles to what it compiled to before the setup
//! registrations.
//!
//! The package files and the priority table are read at run time, not
//! embedded: while they are absent the tests that read them are red, and the
//! crate's other test targets still build. Test by test:
//! `the_eight_setup_packages_compile` and `every_package_pm_is_the_priority_table_s`
//! are red until WP-F lands its files; `s04_1_4_0_is_unchanged` is green on
//! this crate alone.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use stock_domain::arrow_schema::Timeframe;
use stock_strategy::compile;
use stock_strategy::ir::{CompileContext, CompiledPackage, FamilyGate, InvalidationGuard};
use stock_strategy::lifecycle::{
    INVALIDATION_HARD_STOP, QUEUE_TTL_5_TRADING_DAYS, SETUP_ENTRY_LINE, ScenarioFactory,
};
use stock_strategy::position_policy_params;
use stock_strategy::registry::capability::{self, CapabilityId};
use stock_strategy::registry::policy::{
    self, D1_BREAKOUT_SCOPE, DiscoveryRule, EntryArchetype, SETUP_SCENARIO_FACTORY,
    SETUPS_CAPABILITY,
};

/// The contract's table (§2, v1.14 — decision c): package, version, rule,
/// trigger TF, wait label — the deployed set (A4 and E2 out).
const PACKAGES: [(&str, &str, DiscoveryRule, Timeframe, &str); 8] = [
    (
        "S04_SWING_BREAKOUT",
        "1.5.1",
        DiscoveryRule::D1SetupsBreakoutV2,
        Timeframe::M15,
        "BREAKOUT_WAIT",
    ),
    (
        "S04_SWING_RETEST",
        "1.0.0",
        DiscoveryRule::D1SetupsRetestV1,
        Timeframe::M15,
        "RETEST_WAIT",
    ),
    (
        "S03S_SWING_PULLBACK_BUY",
        "1.1.0",
        DiscoveryRule::D1SetupsPullbackV1,
        Timeframe::M15,
        "SUPPORT_WAIT",
    ),
    (
        "S06_SWING_TREND_FOLLOW",
        "1.0.0",
        DiscoveryRule::D1SetupsTrendV1,
        Timeframe::M15,
        "SUPPORT_WAIT",
    ),
    (
        "S09_VALUE_PULLBACK_BUY",
        "1.0.0",
        DiscoveryRule::D1SetupsValueV1,
        Timeframe::M15,
        "REVERSAL_CONFIRM_WAIT",
    ),
    (
        "S10_WYCKOFF_SPRING",
        "1.0.1",
        DiscoveryRule::D1SetupsSpringV2,
        Timeframe::M15,
        "REVERSAL_CONFIRM_WAIT",
    ),
    // Lead 46 C3 review 3 (a): 1.1.0 = 1.0.0's source, managed by the playbook PM (PM-BRK).
    (
        "S07_EVENT_GAP_FILL",
        "1.1.0",
        DiscoveryRule::D1SetupsGapFillV1,
        Timeframe::M15,
        "REVERSAL_CONFIRM_WAIT",
    ),
    (
        "S08_EVENT_CONTINUATION",
        "1.1.0",
        DiscoveryRule::D1SetupsEventV1,
        Timeframe::M1,
        "BREAKOUT_WAIT",
    ),
];

/// FLOW-1018 §1-2's discovery rules (C7 · C8 · D4 structure pullbacks, E5 the early uptrend,
/// F4 the adverse-news absorption): no package of [`PACKAGES`] pairs them — their packages
/// S12–S14 came with the V6 package round as playbook versions
/// (`every_playbook_version_pm_is_the_priority_table_s`, `the_v6_round_versions_state_the_round`).
const PACKAGELESS: [DiscoveryRule; 3] = [
    DiscoveryRule::D1SetupsStructurePullbackV1,
    DiscoveryRule::D1SetupsEarlyUptrendV1,
    DiscoveryRule::D1SetupsAdverseAbsorbV1,
];

/// The versions decision c superseded (contract v1.14): still shipped and
/// compiled — replays and what they opened keep them; a deployment hands them
/// over (`stockctl packages handover`).
const SUPERSEDED: [(&str, &str, DiscoveryRule, Timeframe, &str); 5] = [
    (
        "S04_SWING_BREAKOUT",
        "1.5.0",
        DiscoveryRule::D1SetupsBreakoutV1,
        Timeframe::M15,
        "BREAKOUT_WAIT",
    ),
    (
        "S10_WYCKOFF_SPRING",
        "1.0.0",
        DiscoveryRule::D1SetupsSpringV1,
        Timeframe::M15,
        "REVERSAL_CONFIRM_WAIT",
    ),
    // STR-31 v1.15: 1.1.0 adds the C3 ladder profile (SWING_PM_V5).
    (
        "S03S_SWING_PULLBACK_BUY",
        "1.0.0",
        DiscoveryRule::D1SetupsPullbackV1,
        Timeframe::M15,
        "SUPPORT_WAIT",
    ),
    // Lead 46 C3 review 3 (a): the V4-managed PB-EVT versions, kept for their lots.
    (
        "S07_EVENT_GAP_FILL",
        "1.0.0",
        DiscoveryRule::D1SetupsGapFillV1,
        Timeframe::M15,
        "REVERSAL_CONFIRM_WAIT",
    ),
    (
        "S08_EVENT_CONTINUATION",
        "1.0.0",
        DiscoveryRule::D1SetupsEventV1,
        Timeframe::M1,
        "BREAKOUT_WAIT",
    ),
];

/// The package that carries a ladder profile (STR-31 v1.15): its PM policy
/// and its T4 entry hold guard (v1.15-b).
const PROFILE_PACKAGE: (&str, &str) = ("S03S_SWING_PULLBACK_BUY", "1.1.0");

/// `S04_SWING_BREAKOUT@1.5.1`'s (and 1.5.0's) guards (§4); the other seven read
/// the kernel alone.
const S04_CAN_ARM: &str =
    "setup_arm AND (NOT setup_needs_rvol OR rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')";
const S04_CAN_TRIGGER: &str = "setup_fire AND (NOT setup_needs_rvol OR (tick_rvol >= 2.0 AND session_turnover >= turnover_floor))";

static S04_1_4_0: LazyLock<String> = LazyLock::new(|| {
    include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml")
        .replace("\r\n", "\n")
});

/// A repository file, read now; its absence fails the calling test only.
fn read(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error} (STR-31 WP-F writes it)", path.display()))
        .replace("\r\n", "\n")
}

fn package_source(id: &str, version: &str) -> String {
    read(&format!("strategies/packages/{id}/{version}/strategy.toml"))
}

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn compiled_in(source: &str, context: &CompileContext<'_>) -> CompiledPackage {
    compile(source, context)
        .unwrap_or_else(|error| panic!("must compile: {} {error}", error.code()))
}

/// Each package compiles to the contract's row and to the model every setup
/// package shares (§2 "Shared by all 8", §4 guards, v1.2 trigger TFs):
/// `SWING_PM_V4` with 1.4.0's values — on M1 the pre-emptive exit counts 45
/// M1 closes for 1.4.0's 3 M15 closes.
#[test]
fn the_eight_setup_packages_compile() {
    let context = context();
    let pm_1_4_0 = position_policy_params(&compiled_in(&S04_1_4_0, &context).frozen.ir)
        .expect("1.4.0's position policy")
        .canonical_text();
    for (id, version, rule, trigger, wait_label) in PACKAGES.into_iter().chain(SUPERSEDED) {
        let name = format!("{id}@{version}");
        let package = compiled_in(&package_source(id, version), &context);
        let ir = &package.frozen.ir;
        assert_eq!(
            (
                ir.identity.strategy_id.as_str(),
                ir.identity.version.as_str()
            ),
            (id, version)
        );
        assert_eq!(
            ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of),
            Some(rule),
            "{name}"
        );
        assert_eq!(
            ScenarioFactory::of(ir),
            Ok(ScenarioFactory::SetupV1),
            "{name}"
        );
        assert_eq!(ir.entry.trigger_tf, trigger, "{name}");
        let coordinates = &ir.scenario.coordinates;
        assert_eq!(coordinates.entry, SETUP_ENTRY_LINE, "{name}");
        assert_eq!(
            coordinates.stop.as_deref(),
            Some(INVALIDATION_HARD_STOP),
            "{name}"
        );
        assert_eq!(coordinates.target, None, "{name}");
        assert_eq!(coordinates.expiry, QUEUE_TTL_5_TRADING_DAYS, "{name}");
        assert_eq!(coordinates.wait_label, wait_label, "{name}");
        assert_eq!(
            ir.entry.eligible_families,
            FamilyGate::NotDeclared,
            "{name}"
        );
        // `entry_opportunities` = the `Timing::code()` values of the pairs.
        let opportunities: BTreeSet<&str> = ir
            .scenario
            .entry_opportunities
            .iter()
            .map(String::as_str)
            .collect();
        let timings: BTreeSet<&str> = rule
            .pairs()
            .iter()
            .map(|(_, timing)| timing.code())
            .collect();
        assert_eq!(opportunities, timings, "{name}");
        assert_eq!(
            opportunities.len(),
            ir.scenario.entry_opportunities.len(),
            "{name}: an opportunity twice"
        );
        let (can_arm, can_trigger) = if matches!(
            rule,
            DiscoveryRule::D1SetupsBreakoutV1 | DiscoveryRule::D1SetupsBreakoutV2
        ) {
            (S04_CAN_ARM, S04_CAN_TRIGGER)
        } else if (id, version) == PROFILE_PACKAGE {
            ("setup_arm", "setup_fire AND NOT setup_hold")
        } else {
            ("setup_arm", "setup_fire")
        };
        assert_eq!(
            (ir.entry.can_arm.as_str(), ir.entry.can_trigger.as_str()),
            (can_arm, can_trigger),
            "{name}"
        );
        assert_eq!(
            ir.entry.invalidate,
            InvalidationGuard::Expression("setup_x_broken".to_owned()),
            "{name}"
        );
        let pm_policy = if (id, version) == PROFILE_PACKAGE {
            "SWING_PM_V5"
        } else {
            "SWING_PM_V4"
        };
        for policy in [
            rule.id(),
            SETUP_SCENARIO_FACTORY,
            pm_policy,
            "STRUCTURE_LADDER_V1",
            "SWING_INVALIDATION_LADDER_V1",
            "INVALIDATION_HARD_STOP_V1",
        ] {
            assert_eq!(
                ir.policy_refs.get(policy).map(|pin| pin.version.as_str()),
                Some(policy::BUILTIN_VERSION),
                "{name} pins {policy}"
            );
        }
        let required: BTreeSet<&str> = ir
            .data_contract
            .required
            .iter()
            .map(|requirement| requirement.capability.as_str())
            .collect();
        let trigger_bars = format!("OHLCV.{}", trigger.code());
        for capability in [
            SETUPS_CAPABILITY,
            "OHLCV.D1",
            "OHLCV.W1",
            trigger_bars.as_str(),
        ] {
            assert!(
                required.contains(capability),
                "{name} requires {capability}"
            );
        }
        // S04 1.5.0 reads the session activity (its T2 guards) and the zones.
        // Declared, required or optional: a required one that is not fresh
        // holds every candidate at the scan's readiness step, T3 included —
        // the package's choice, not this golden's.
        if matches!(
            rule,
            DiscoveryRule::D1SetupsBreakoutV1 | DiscoveryRule::D1SetupsBreakoutV2
        ) {
            let declared: BTreeSet<&str> = ir
                .data_contract
                .required
                .iter()
                .chain(&ir.data_contract.optional)
                .map(|requirement| requirement.capability.as_str())
                .collect();
            for capability in ["SESSION.ACTIVITY", "STRUCTURE.ZONES"] {
                assert!(
                    declared.contains(capability),
                    "{name} declares {capability}"
                );
            }
        }
        let pm = position_policy_params(ir)
            .expect("the position policy")
            .canonical_text();
        let expected = if trigger == Timeframe::M1 {
            pm_1_4_0
                .replace(
                    ";anticipatory_observation_tf=M15;",
                    ";anticipatory_observation_tf=M1;",
                )
                .replace(
                    ";anticipatory_confirm_bars=3;",
                    ";anticipatory_confirm_bars=45;",
                )
        } else {
            pm_1_4_0.clone()
        };
        if (id, version) == PROFILE_PACKAGE {
            // 1.4.0's values under the V5 name, then the profile's keys
            // (golden_ladder_profile.rs pins them).
            let head = expected.replacen("SWING_PM_V4;", "SWING_PM_V5;", 1);
            assert!(
                pm.starts_with(&format!("{head};ladder_profile_pairs=")),
                "{name}: {pm}"
            );
            continue;
        }
        assert_eq!(pm, expected, "{name}");
    }
}

/// The setup kernel's proximity bound (from rule `scan-setups.2026-10-11.4`,
/// `stock_data::screen::setups::chase_cap_bp`) is each pair's package's chase
/// cap — its discovery rule's entry archetype (§2) — over the 38 pairs the
/// deployed and the superseded packages and FLOW-1018 §1-2's three rules
/// discover, so a candidate is READY exactly up to the cap its order is placed
/// under; the deployed set discovers 31 of them (decision c: A4 and E2 out),
/// the three rules the other 5 ([`PACKAGELESS`]).
#[test]
fn every_setup_pairs_proximity_cap_is_its_package_s() {
    let mut active = 0;
    for (_, _, rule, _, _) in PACKAGES {
        active += rule.pairs().len();
    }
    let packageless: usize = PACKAGELESS.iter().map(|rule| rule.pairs().len()).sum();
    assert_eq!(packageless, 5, "C7 · C8 · D4 · E5 · F4");
    assert_eq!(
        active + packageless,
        stock_data::screen::setups::SETUP_TIMINGS.len() - 2
    );
    let mut seen = std::collections::BTreeSet::new();
    let ruled = PACKAGES
        .into_iter()
        .chain(SUPERSEDED)
        .map(|(id, _, rule, _, _)| (id, rule))
        .chain(PACKAGELESS.map(|rule| (rule.id(), rule)));
    for (id, rule) in ruled {
        let cap = rule.entry_archetype().map(EntryArchetype::cap_bp);
        assert!(cap.is_some(), "{id}: a setup rule names its archetype");
        for &(setup, timing) in rule.pairs() {
            assert_eq!(
                stock_data::screen::setups::chase_cap_bp(setup),
                cap,
                "{id}: {setup} {}",
                timing.code()
            );
            seen.insert((setup, timing));
        }
    }
    assert_eq!(seen.len(), stock_data::screen::setups::SETUP_TIMINGS.len());
}

/// Rule `.5`'s zone `X` (`stock_data::screen::setups`, decision D-2 as amended
/// 2026-10-12) keeps the next support's bottom only while the stop the setup
/// factory plans on it fits the cap: the kernel's cap and cushion
/// (`ZONE_STOP_WIDTH_CAP_PPM`, `ZONE_HARD_STOP_CUSHION_ATR_PPM`) are the
/// `stop_width_cap_pct` and `hard_stop_cushion_atr` of every package that pairs
/// a zone setup, and the kernel's `ZONE_SETUPS` are exactly the zone setups the
/// packages pair — so the kernel falls back exactly where the factory would
/// refuse (`STOP_TOO_WIDE`).
#[test]
fn every_zone_pairs_stop_plan_is_its_package_s() {
    use stock_data::screen::setups::{
        ZONE_HARD_STOP_CUSHION_ATR_PPM, ZONE_SETUPS, ZONE_STOP_WIDTH_CAP_PPM,
    };
    let context = context();
    let mut paired: BTreeSet<&str> = BTreeSet::new();
    for (id, version, rule, _, _) in PACKAGES {
        let zones: Vec<&str> = rule
            .pairs()
            .iter()
            .map(|&(setup, _)| setup)
            .filter(|setup| ZONE_SETUPS.contains(setup))
            .collect();
        if zones.is_empty() {
            continue;
        }
        let compiled = compiled_in(&package_source(id, version), &context);
        let params = position_policy_params(&compiled.frozen.ir).expect("the position policy");
        let model = params
            .invalidation_model()
            .unwrap_or_else(|| panic!("{id}: a zone setup's package states the §4-1 model"));
        assert_eq!(
            (
                model.stop_width_cap_ppm(),
                model.hard_stop_cushion_atr_ppm()
            ),
            (ZONE_STOP_WIDTH_CAP_PPM, ZONE_HARD_STOP_CUSHION_ATR_PPM),
            "{id}@{version}: {zones:?}"
        );
        paired.extend(zones);
    }
    assert_eq!(
        paired,
        ZONE_SETUPS.iter().copied().collect::<BTreeSet<_>>(),
        "the zone setups the packages pair"
    );
}

/// The rows of the priority table: every JSON object that carries both a
/// `package` and a `pm` string, wherever the table's envelope nests it.
fn priority_rows<'a>(value: &'a serde_json::Value, rows: &mut Vec<(&'a str, &'a str)>) {
    match value {
        serde_json::Value::Object(map) => {
            if let (Some(serde_json::Value::String(package)), Some(serde_json::Value::String(pm))) =
                (map.get("package"), map.get("pm"))
            {
                rows.push((package.as_str(), pm.as_str()));
            }
            for child in map.values() {
                priority_rows(child, rows);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                priority_rows(item, rows);
            }
        }
        _ => {}
    }
}

/// The capital priority table keys each row by the package's PM axis
/// (§5 "variant keys … `pm` (PM axis token incl. params digest)"), the
/// fingerprint's `pm_policy_version` (`fingerprint.rs`
/// `pm_policy_version`, "4.0.0+SWING_PM_V4@1.0.0#<sha256>"). A row whose `pm`
/// is not the compiled package's never matches, and its pair ranks as
/// `priority_row_missing`.
#[test]
fn every_package_pm_is_the_priority_table_s() {
    let table: serde_json::Value =
        serde_json::from_str(&read("strategies/capital/setup_priority.v1.json"))
            .expect("the priority table is JSON");
    let mut rows = Vec::new();
    priority_rows(&table, &mut rows);
    assert!(!rows.is_empty(), "no row carries a package and a pm");
    let context = context();
    for (id, version, ..) in PACKAGES {
        let pin = format!("{id}@{version}");
        let axis = compiled_in(&package_source(id, version), &context)
            .abi
            .pm_policy_version;
        let prefix = if (id, version) == PROFILE_PACKAGE {
            "5.0.0+SWING_PM_V5@1.0.0#"
        } else {
            "4.0.0+SWING_PM_V4@1.0.0#"
        };
        assert!(axis.starts_with(prefix), "{pin}: {axis}");
        let own: Vec<&str> = rows
            .iter()
            .filter(|(package, _)| *package == pin || *package == id)
            .map(|(_, pm)| *pm)
            .collect();
        assert!(
            !own.is_empty(),
            "{pin} has no row in the priority table (its pm axis is {axis})"
        );
        for pm in own {
            assert_eq!(pm, axis, "{pin}: a row's pm is not the package's PM axis");
        }
    }
}

/// The STR-32 playbook versions (and PB-EVT's 1.1.0, S04 1.6.1, S06 / S09 1.2.0, the warmup-60
/// versions S04 1.6.2, S04R 1.1.1, S03S 1.2.1, S07 / S08 / S10 1.1.1, the V6 package round's S03S /
/// S06 / S09 1.3.0, S04 1.7.0, S04R / S07 / S08 / S10 1.2.0 and the new S12–S14 1.0.0, FIX-1021's
/// S04 1.8.0, S04R / S10 1.3.0, S03S / S06 / S09 1.4.0 and S12 1.1.0, FIX-1025 C6(d)'s V2-pin round —
/// S03S / S06 / S09 1.5.0, S04 1.9.0, S04R / S10 1.4.0, S07 / S08 1.3.0, S12 1.2.0, S13 / S14 1.1.0, the
/// V3-pin round's S03S / S06 / S09 1.6.0, S04 1.10.0, S04R / S10 1.5.0, S12 1.3.0, S13 / S14 1.2.0): the runner
/// set's check above for the versions it does not list — every row's `pm` is the compiled package's PM axis (its
/// `+playbook-pm.<rule>` suffix the PM rule in force), and the table's `pm_axes` states that
/// axis with the package's canonical PM text. A stale row would rank its pair
/// `priority_row_missing` only at run time.
#[test]
fn every_playbook_version_pm_is_the_priority_table_s() {
    const PLAYBOOK_VERSIONS: [(&str, &str); 93] = [
        ("S03S_SWING_PULLBACK_BUY", "1.2.0"),
        ("S03S_SWING_PULLBACK_BUY", "1.2.1"),
        ("S04_SWING_BREAKOUT", "1.6.0"),
        ("S04_SWING_BREAKOUT", "1.6.1"),
        ("S04_SWING_BREAKOUT", "1.6.2"),
        ("S04_SWING_RETEST", "1.1.0"),
        ("S04_SWING_RETEST", "1.1.1"),
        ("S06_SWING_TREND_FOLLOW", "1.1.0"),
        ("S06_SWING_TREND_FOLLOW", "1.2.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.1.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.2.0"),
        ("S10_WYCKOFF_SPRING", "1.1.0"),
        ("S10_WYCKOFF_SPRING", "1.1.1"),
        ("S07_EVENT_GAP_FILL", "1.1.0"),
        ("S07_EVENT_GAP_FILL", "1.1.1"),
        ("S08_EVENT_CONTINUATION", "1.1.0"),
        ("S08_EVENT_CONTINUATION", "1.1.1"),
        // FLOW-1018 §1-9 · §1-4 · §1-2: the V6 package round.
        ("S03S_SWING_PULLBACK_BUY", "1.3.0"),
        ("S04_SWING_BREAKOUT", "1.7.0"),
        ("S04_SWING_RETEST", "1.2.0"),
        ("S06_SWING_TREND_FOLLOW", "1.3.0"),
        ("S07_EVENT_GAP_FILL", "1.2.0"),
        ("S08_EVENT_CONTINUATION", "1.2.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.3.0"),
        ("S10_WYCKOFF_SPRING", "1.2.0"),
        ("S12_STRUCTURE_PULLBACK", "1.0.0"),
        ("S13_EARLY_UPTREND", "1.0.0"),
        ("S14_ADVERSE_ABSORB", "1.0.0"),
        // FIX-1021 §2-2 · §2-3 · §2-5: the entry round.
        ("S04_SWING_BREAKOUT", "1.8.0"),
        ("S04_SWING_RETEST", "1.3.0"),
        ("S03S_SWING_PULLBACK_BUY", "1.4.0"),
        ("S06_SWING_TREND_FOLLOW", "1.4.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.4.0"),
        ("S10_WYCKOFF_SPRING", "1.3.0"),
        ("S12_STRUCTURE_PULLBACK", "1.1.0"),
        // FIX-1025 C6(d): the V2-pin round (S11 1.2.0 has no pair row, as 1.1.0).
        ("S03S_SWING_PULLBACK_BUY", "1.5.0"),
        ("S04_SWING_BREAKOUT", "1.9.0"),
        ("S04_SWING_RETEST", "1.4.0"),
        ("S06_SWING_TREND_FOLLOW", "1.5.0"),
        ("S07_EVENT_GAP_FILL", "1.3.0"),
        ("S08_EVENT_CONTINUATION", "1.3.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.5.0"),
        ("S10_WYCKOFF_SPRING", "1.4.0"),
        ("S12_STRUCTURE_PULLBACK", "1.2.0"),
        ("S13_EARLY_UPTREND", "1.1.0"),
        ("S14_ADVERSE_ABSORB", "1.1.0"),
        // The V3-pin round (S11 1.3.0 has no pair row, as 1.2.0).
        ("S03S_SWING_PULLBACK_BUY", "1.6.0"),
        ("S04_SWING_BREAKOUT", "1.10.0"),
        ("S04_SWING_RETEST", "1.5.0"),
        ("S06_SWING_TREND_FOLLOW", "1.6.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.6.0"),
        ("S10_WYCKOFF_SPRING", "1.5.0"),
        ("S12_STRUCTURE_PULLBACK", "1.3.0"),
        ("S13_EARLY_UPTREND", "1.2.0"),
        ("S14_ADVERSE_ABSORB", "1.2.0"),
        // The 10-28 round (the stock grade gate declared; S11 1.4.0 has no pair row).
        ("S03S_SWING_PULLBACK_BUY", "1.7.0"),
        ("S04_SWING_BREAKOUT", "1.11.0"),
        ("S04_SWING_RETEST", "1.6.0"),
        ("S06_SWING_TREND_FOLLOW", "1.7.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.7.0"),
        ("S10_WYCKOFF_SPRING", "1.6.0"),
        ("S12_STRUCTURE_PULLBACK", "1.4.0"),
        ("S13_EARLY_UPTREND", "1.3.0"),
        ("S14_ADVERSE_ABSORB", "1.3.0"),
        // The event packages' gate round (2026-10-28).
        ("S07_EVENT_GAP_FILL", "1.4.0"),
        ("S08_EVENT_CONTINUATION", "1.4.0"),
        // The pre-breakout round (2026-10-28).
        ("S04_SWING_BREAKOUT", "1.12.0"),
        ("S13_EARLY_UPTREND", "1.4.0"),
        // The 10-29 cushion round (S11 1.5.0 has no pair row).
        ("S03S_SWING_PULLBACK_BUY", "1.8.0"),
        ("S04_SWING_BREAKOUT", "1.13.0"),
        ("S04_SWING_RETEST", "1.7.0"),
        ("S06_SWING_TREND_FOLLOW", "1.8.0"),
        ("S07_EVENT_GAP_FILL", "1.5.0"),
        ("S08_EVENT_CONTINUATION", "1.5.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.8.0"),
        ("S10_WYCKOFF_SPRING", "1.7.0"),
        ("S12_STRUCTURE_PULLBACK", "1.5.0"),
        ("S13_EARLY_UPTREND", "1.5.0"),
        ("S14_ADVERSE_ABSORB", "1.4.0"),
        // The 10-29 V4-pin round (S11 1.6.0 has no pair row).
        ("S03S_SWING_PULLBACK_BUY", "1.9.0"),
        ("S04_SWING_BREAKOUT", "1.14.0"),
        ("S04_SWING_RETEST", "1.8.0"),
        ("S06_SWING_TREND_FOLLOW", "1.9.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.9.0"),
        ("S10_WYCKOFF_SPRING", "1.8.0"),
        ("S12_STRUCTURE_PULLBACK", "1.6.0"),
        ("S13_EARLY_UPTREND", "1.6.0"),
        ("S14_ADVERSE_ABSORB", "1.5.0"),
        // OVERHAUL-1103 O-18: the D3 filter on S09's KR D3 entries.
        ("S09_VALUE_PULLBACK_BUY", "1.10.0"),
        // OVERHAUL-1103 O-27: the X close break judged in KR only.
        ("S03S_SWING_PULLBACK_BUY", "1.10.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.11.0"),
        ("S12_STRUCTURE_PULLBACK", "1.7.0"),
        ("S04_SWING_RETEST", "1.9.0"),
    ];
    let table: serde_json::Value =
        serde_json::from_str(&read("strategies/capital/setup_priority.v1.json"))
            .expect("the priority table is JSON");
    let mut rows = Vec::new();
    priority_rows(&table, &mut rows);
    let axes: Vec<(&str, &str)> = table["pm_axes"]
        .as_array()
        .expect("pm_axes")
        .iter()
        .map(|axis| {
            (
                axis["pm"].as_str().expect("pm"),
                axis["canonical_text"].as_str().expect("canonical_text"),
            )
        })
        .collect();
    let context = context();
    let suffix = format!("+{}", stock_strategy::playbook::pm::PM_RULE);
    let mut wrong = Vec::new();
    for (id, version) in PLAYBOOK_VERSIONS {
        let pin = format!("{id}@{version}");
        let package = compiled_in(&package_source(id, version), &context);
        let axis = package.abi.pm_policy_version;
        assert!(axis.ends_with(&suffix), "{pin}: {axis}");
        let text = position_policy_params(&package.frozen.ir)
            .expect("the position policy")
            .canonical_text();
        let own: Vec<&str> = rows
            .iter()
            .filter(|(package, _)| *package == pin)
            .map(|(_, pm)| *pm)
            .collect();
        assert!(!own.is_empty(), "{pin} has no row (its pm axis is {axis})");
        for pm in own {
            if pm != axis {
                wrong.push(format!("{pin}: row pm {pm} is not the axis {axis}"));
            }
        }
        match axes.iter().find(|(pm, _)| *pm == axis) {
            Some((_, stated)) if *stated == text => {}
            Some((_, stated)) => wrong.push(format!(
                "{pin}: pm_axes states {axis} as {stated}, the package's text is {text}"
            )),
            None => wrong.push(format!("{pin}: pm_axes has no {axis}; its text is {text}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The V6 package round (FLOW-1018 §1-9 · §1-4 · §1-2), version by version as it states it: every
/// new version sizes by the setup type table; S03S / S06 / S09 1.3.0 and S12 manage by
/// `SWING_PM_V6` — the profile's shape in KR and US — and hold their T4 pairs by the entry's
/// `t4_hold` (`ON`, 1 ATR, read by `NOT setup_hold`); S04R / S08 1.2.0 hold theirs on
/// `SWING_PM_V4`; the packages without a T4 pair declare no hold; S12–S14 discover FLOW-1018 §1-2's
/// rules on their predecessors' pair timings, S11 1.1.0 (no pair row) compiles alike.
#[test]
fn the_v6_round_versions_state_the_round() {
    use stock_domain::market::MarketId;
    use stock_strategy::policy_params::{EntryHold, PositionGrammar};
    const ROUND: [(&str, &str, Option<DiscoveryRule>, bool, bool); 12] = [
        // (id, version, its new rule, SWING_PM_V6, a T4 hold)
        ("S03S_SWING_PULLBACK_BUY", "1.3.0", None, true, true),
        ("S06_SWING_TREND_FOLLOW", "1.3.0", None, true, true),
        ("S09_VALUE_PULLBACK_BUY", "1.3.0", None, true, true),
        ("S04_SWING_RETEST", "1.2.0", None, false, true),
        ("S08_EVENT_CONTINUATION", "1.2.0", None, false, true),
        ("S04_SWING_BREAKOUT", "1.7.0", None, false, false),
        ("S07_EVENT_GAP_FILL", "1.2.0", None, false, false),
        ("S10_WYCKOFF_SPRING", "1.2.0", None, false, false),
        ("S11_INTRADAY_MOMENTUM", "1.1.0", None, false, false),
        (
            "S12_STRUCTURE_PULLBACK",
            "1.0.0",
            Some(DiscoveryRule::D1SetupsStructurePullbackV1),
            true,
            true,
        ),
        (
            "S13_EARLY_UPTREND",
            "1.0.0",
            Some(DiscoveryRule::D1SetupsEarlyUptrendV1),
            false,
            false,
        ),
        (
            "S14_ADVERSE_ABSORB",
            "1.0.0",
            Some(DiscoveryRule::D1SetupsAdverseAbsorbV1),
            false,
            false,
        ),
    ];
    let context = context();
    for (id, version, rule, v6, hold) in ROUND {
        let name = format!("{id}@{version}");
        let package = compiled_in(&package_source(id, version), &context);
        let ir = &package.frozen.ir;
        match &ir.capital_policy {
            stock_domain::capital::CapitalPolicy::RiskBased {
                risk_budget_policy_ref,
                ..
            } => assert_eq!(
                risk_budget_policy_ref,
                policy::SETUP_TYPE_RISK_TIERS,
                "{name}"
            ),
            other => panic!("{name}: a risk-based package, not {other:?}"),
        }
        if let Some(rule) = rule {
            assert_eq!(
                ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of),
                Some(rule),
                "{name}"
            );
            let opportunities: BTreeSet<&str> = ir
                .scenario
                .entry_opportunities
                .iter()
                .map(String::as_str)
                .collect();
            let timings: BTreeSet<&str> = rule
                .pairs()
                .iter()
                .map(|(_, timing)| timing.code())
                .collect();
            assert_eq!(opportunities, timings, "{name}");
        }
        let params = position_policy_params(ir).expect("the position policy");
        if v6 {
            assert_eq!(
                params.grammar(),
                PositionGrammar::SwingLadderShape,
                "{name}"
            );
            let profile = params.ladder_profile().expect("the profile's shape");
            assert!(
                profile.covers(MarketId::Kr) && profile.covers(MarketId::Us),
                "{name}: KR and US"
            );
            assert!(
                profile
                    .pairs()
                    .all(|(_, timing)| timing == stock_data::screen::setups::Timing::LimitAtLine),
                "{name}"
            );
        } else {
            assert_eq!(params.grammar(), PositionGrammar::SwingLadder, "{name}");
        }
        if hold {
            assert_eq!(ir.entry.t4_hold, Some(EntryHold::On), "{name}");
            assert_eq!(ir.entry.t4_hold_zone_atr_ppm, Some(1_000_000), "{name}");
            assert!(
                ir.entry.can_trigger.contains("NOT setup_hold"),
                "{name}: {}",
                ir.entry.can_trigger
            );
        } else {
            assert_eq!(ir.entry.t4_hold, None, "{name}");
        }
    }
}

/// FIX-1021 (정민님 2026-10-21 O3 · O4, §2-2 · §2-3 · §2-5), version by version against its
/// predecessor: the entry fires on the trigger table alone (`can_trigger = "setup_fire"`, no T4
/// hold, no `SESSION.ACTIVITY` the hold read), declares the acceleration re-price (1.0 ATR · 300 s
/// · 3.0×), and requires no intraday lane — `OHLCV.M15` optional, every guard input bound on a lane
/// that is not intraday — while every other section compiles as its predecessor's: the same
/// position policy (the priority table's rows carry over), discovery, scenario and capital.
#[test]
fn the_fix_1021_versions_rest_at_e_and_require_no_intraday_lane() {
    use stock_strategy::ir::EntryAccel;
    use stock_strategy::registry::inputs::{self, Binding};
    const ROUND: [(&str, &str, &str); 7] = [
        ("S04_SWING_BREAKOUT", "1.7.0", "1.8.0"),
        ("S04_SWING_RETEST", "1.2.0", "1.3.0"),
        ("S03S_SWING_PULLBACK_BUY", "1.3.0", "1.4.0"),
        ("S06_SWING_TREND_FOLLOW", "1.3.0", "1.4.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.3.0", "1.4.0"),
        ("S10_WYCKOFF_SPRING", "1.2.0", "1.3.0"),
        ("S12_STRUCTURE_PULLBACK", "1.0.0", "1.1.0"),
    ];
    let context = context();
    let registry = capability::builtin();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert_eq!(ir.entry.can_arm, "setup_arm", "{name}");
        assert_eq!(ir.entry.can_trigger, "setup_fire", "{name}");
        assert_eq!(ir.entry.t4_hold, None, "{name}");
        assert_eq!(ir.entry.t4_hold_zone_atr_ppm, None, "{name}");
        assert_eq!(
            ir.entry.accel,
            Some(EntryAccel {
                drop_atr_ppm: 1_000_000,
                window_s: 300,
                turnover_x_ppm: 3_000_000,
            }),
            "{name}"
        );
        let required: BTreeSet<&str> = ir
            .data_contract
            .required
            .iter()
            .map(|requirement| requirement.capability.0.as_str())
            .collect();
        for intraday in ["OHLCV.M1", "OHLCV.M5", "OHLCV.M15"] {
            assert!(!required.contains(intraday), "{name}: {intraday} required");
        }
        let declared = |ir: &stock_strategy::ir::NormalizedStrategyIr| -> BTreeSet<String> {
            ir.data_contract
                .required
                .iter()
                .chain(&ir.data_contract.optional)
                .map(|requirement| requirement.capability.0.clone())
                .collect()
        };
        let mut lost = declared(was);
        lost.retain(|capability| !declared(ir).contains(capability));
        let held = was.entry.t4_hold.is_some();
        let expected: BTreeSet<String> = if held {
            BTreeSet::from(["SESSION.ACTIVITY".to_owned()])
        } else {
            BTreeSet::new()
        };
        assert_eq!(lost, expected, "{name}: only the hold's session RVOL goes");
        let invalidate = match &ir.entry.invalidate {
            InvalidationGuard::Expression(guard) => guard.as_str(),
            InvalidationGuard::Absent => panic!("{name}: an invalidation guard"),
        };
        let guards = [
            ir.entry.can_arm.as_str(),
            ir.entry.can_trigger.as_str(),
            invalidate,
        ];
        for guard in guards {
            for identifier in inputs::identifiers(guard) {
                let bound = inputs::bind_entry(
                    identifier,
                    Some(ir.entry.trigger_tf),
                    ir.entry.price_tf,
                    &registry,
                );
                assert_eq!(
                    bound,
                    Binding::Capability(CapabilityId("OHLCV.D1".to_owned())),
                    "{name}: {identifier}"
                );
            }
        }
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: the position policy is the predecessor's"
        );
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.scenario, was.scenario, "{name}");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
    }
}

/// FIX-1025 C6(d) (리드 결정 10-25 (1)–(5), 정민님 O3 · O4 · O15 · O16), version by version against
/// its predecessor: the tranche policy is `SWING_INVALIDATION_LADDER_V2` (H2's starter-and-legs
/// plan, H1's weekly stop rule, H4(a)'s B-grade ladder and H6's pullback-low pyramid are pinned on
/// it), the position policy is the predecessor's with `hard_stop_cushion_atr` 0.25 and
/// `stop_width_cap_pct` 20 and — a ladder profile — weights `[2, 1, 1]` and leg gap 0.75
/// (`pyramid_size_ratio` stays 0.5: `SWING_PM_V4`'s ceiling, the reducer's half-leg rule); `OHLCV.W1` warms up 16 weeks (was 12); a package on the V2 factory pins
/// `PLAYBOOK_SCORE_V2`; discovery, entry, exit, execution and validation are the predecessor's.
#[test]
fn the_fix_1025_versions_pin_the_v2_ladder_and_its_stop() {
    use stock_domain::capital::CapitalPolicy;
    use stock_strategy::lifecycle::weekly_stop_rule;
    const ROUND: [(&str, &str, &str); 12] = [
        ("S03S_SWING_PULLBACK_BUY", "1.4.0", "1.5.0"),
        ("S04_SWING_BREAKOUT", "1.8.0", "1.9.0"),
        ("S04_SWING_RETEST", "1.3.0", "1.4.0"),
        ("S06_SWING_TREND_FOLLOW", "1.4.0", "1.5.0"),
        ("S07_EVENT_GAP_FILL", "1.2.0", "1.3.0"),
        ("S08_EVENT_CONTINUATION", "1.2.0", "1.3.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.4.0", "1.5.0"),
        ("S10_WYCKOFF_SPRING", "1.3.0", "1.4.0"),
        ("S11_INTRADAY_MOMENTUM", "1.1.0", "1.2.0"),
        ("S12_STRUCTURE_PULLBACK", "1.1.0", "1.2.0"),
        ("S13_EARLY_UPTREND", "1.0.0", "1.1.0"),
        ("S14_ADVERSE_ABSORB", "1.0.0", "1.1.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert!(!weekly_stop_rule(was), "{id}@{old}: V1");
        assert!(weekly_stop_rule(ir), "{name}: the V2 pin");
        let mut capital = was.capital_policy.clone();
        match &mut capital {
            CapitalPolicy::RiskBased {
                tranche_policy_ref, ..
            } => *tranche_policy_ref = policy::X_MODEL_TRANCHE_V2.to_owned(),
            other => panic!("{name}: a risk-based package, not {other:?}"),
        }
        assert_eq!(
            ir.capital_policy, capital,
            "{name}: only the tranche pin moves"
        );

        let mut text = position_policy_params(was)
            .expect("the predecessor's position policy")
            .canonical_text();
        let mut swaps = vec![
            (
                ";hard_stop_cushion_atr=500000;",
                ";hard_stop_cushion_atr=250000;",
            ),
            (";stop_width_cap_pct=80000;", ";stop_width_cap_pct=200000;"),
        ];
        if text.contains(";ladder_profile_pairs=") {
            swaps.push((
                ";ladder_profile_amount_weights=1,2,2;",
                ";ladder_profile_amount_weights=2,1,1;",
            ));
            swaps.push((
                ";ladder_profile_min_leg_gap_atr=500000;",
                ";ladder_profile_min_leg_gap_atr=750000;",
            ));
        }
        for (from, to) in swaps {
            assert_eq!(
                text.matches(from).count(),
                1,
                "{id}@{old}: {from} in {text}"
            );
            text = text.replace(from, to);
        }
        assert_eq!(
            position_policy_params(ir)
                .expect("the position policy")
                .canonical_text(),
            text,
            "{name}"
        );
        assert_ne!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: its own pm axis"
        );

        let mut contract = was.data_contract.clone();
        for requirement in contract
            .required
            .iter_mut()
            .chain(contract.optional.iter_mut())
        {
            if requirement.capability.0 == "OHLCV.W1" {
                assert_eq!(requirement.warmup_bars, 12, "{id}@{old}: W1 warmup");
                requirement.warmup_bars = 16;
            }
        }
        assert_eq!(
            ir.data_contract, contract,
            "{name}: only the W1 warmup moves"
        );

        let factory_v2 = was
            .scenario
            .policy_refs
            .iter()
            .any(|pin| pin.id == policy::SETUP_SCENARIO_FACTORY_V2);
        assert_eq!(was.scenario.score_policy, None, "{id}@{old}");
        let mut scenario = was.scenario.clone();
        if factory_v2 {
            let score = ir.scenario.score_policy.as_ref().expect("the score pin");
            assert_eq!(score.id, policy::PLAYBOOK_SCORE_V2, "{name}");
            scenario.score_policy = ir.scenario.score_policy.clone();
        }
        assert_eq!(ir.scenario, scenario, "{name}");

        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.entry, was.entry, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// The V3-pin round (2026-10-26, 정민님 10-26 "모르는건 중립", S2 results db0a298b8), version by
/// version against its predecessor: `[scenario] score_policy_ref` moves from `PLAYBOOK_SCORE_V2`
/// to `PLAYBOOK_SCORE_V3` (the cards read `ScoreTables::V3`) and nothing else — capital, position
/// (the same PM axis, so the priority rows carry), data contract, discovery, entry, exit,
/// execution and validation are the predecessor's.
#[test]
fn the_v3_round_moves_only_the_score_pin() {
    use stock_strategy::playbook::score::ScoreTables;
    const ROUND: [(&str, &str, &str); 10] = [
        ("S03S_SWING_PULLBACK_BUY", "1.5.0", "1.6.0"),
        ("S04_SWING_BREAKOUT", "1.9.0", "1.10.0"),
        ("S04_SWING_RETEST", "1.4.0", "1.5.0"),
        ("S06_SWING_TREND_FOLLOW", "1.5.0", "1.6.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.5.0", "1.6.0"),
        ("S10_WYCKOFF_SPRING", "1.4.0", "1.5.0"),
        ("S11_INTRADAY_MOMENTUM", "1.2.0", "1.3.0"),
        ("S12_STRUCTURE_PULLBACK", "1.2.0", "1.3.0"),
        ("S13_EARLY_UPTREND", "1.1.0", "1.2.0"),
        ("S14_ADVERSE_ABSORB", "1.1.0", "1.2.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert_eq!(ScoreTables::of(was), ScoreTables::V2, "{id}@{old}");
        assert_eq!(ScoreTables::of(ir), ScoreTables::V3, "{name}");
        let score = ir.scenario.score_policy.as_ref().expect("the score pin");
        assert_eq!(score.id, policy::PLAYBOOK_SCORE_V3, "{name}");
        let mut scenario = was.scenario.clone();
        scenario.score_policy = ir.scenario.score_policy.clone();
        assert_eq!(ir.scenario, scenario, "{name}: only the score pin moves");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
        assert_eq!(
            position_policy_params(ir)
                .expect("the position policy")
                .canonical_text(),
            position_policy_params(was)
                .expect("the predecessor's position policy")
                .canonical_text(),
            "{name}"
        );
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: the predecessor's pm axis"
        );
        assert_eq!(ir.data_contract, was.data_contract, "{name}");
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.entry, was.entry, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// The 10-29 V4-pin round (lead, the grade diagnosis's G2), version by version against its
/// predecessor: `[scenario] score_policy_ref` PLAYBOOK_SCORE_V3 → PLAYBOOK_SCORE_V4 and nothing
/// else — the scenario but for the pin, capital, position (the same PM axis, so the priority rows
/// carry), data contract, discovery, entry, exit, execution and validation are the predecessor's.
#[test]
fn the_v4_round_moves_only_the_score_pin() {
    use stock_strategy::playbook::score::ScoreTables;
    const ROUND: [(&str, &str, &str); 10] = [
        ("S03S_SWING_PULLBACK_BUY", "1.8.0", "1.9.0"),
        ("S04_SWING_BREAKOUT", "1.13.0", "1.14.0"),
        ("S04_SWING_RETEST", "1.7.0", "1.8.0"),
        ("S06_SWING_TREND_FOLLOW", "1.8.0", "1.9.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.8.0", "1.9.0"),
        ("S10_WYCKOFF_SPRING", "1.7.0", "1.8.0"),
        ("S11_INTRADAY_MOMENTUM", "1.5.0", "1.6.0"),
        ("S12_STRUCTURE_PULLBACK", "1.5.0", "1.6.0"),
        ("S13_EARLY_UPTREND", "1.5.0", "1.6.0"),
        ("S14_ADVERSE_ABSORB", "1.4.0", "1.5.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert_eq!(ScoreTables::of(was), ScoreTables::V3, "{id}@{old}");
        assert_eq!(ScoreTables::of(ir), ScoreTables::V4, "{name}");
        let score = ir.scenario.score_policy.as_ref().expect("the score pin");
        assert_eq!(score.id, policy::PLAYBOOK_SCORE_V4, "{name}");
        let mut scenario = was.scenario.clone();
        scenario.score_policy = ir.scenario.score_policy.clone();
        assert_eq!(ir.scenario, scenario, "{name}: only the score pin moves");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
        assert_eq!(
            position_policy_params(ir)
                .expect("the position policy")
                .canonical_text(),
            position_policy_params(was)
                .expect("the predecessor's position policy")
                .canonical_text(),
            "{name}"
        );
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: the predecessor's pm axis"
        );
        assert_ne!(
            after.abi.scenario_factory_version, before.abi.scenario_factory_version,
            "{name}: the score and story rules are in the fingerprint"
        );
        assert_eq!(ir.data_contract, was.data_contract, "{name}");
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.entry, was.entry, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// The 10-28 round (정민님 2026-10-28 "S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"), version by version
/// against its predecessor: `[entry] stock_grades = ["S", "A"]` is declared and nothing else moves —
/// the scenario, capital, position (the same PM axis, so the priority rows carry), data contract,
/// discovery, exit, execution and validation are the predecessor's, and the entry is the
/// predecessor's but for the declared grades. A package that declares none gates no stock grade.
/// S07 / S08 1.4.0 are the follow-up (their PB-EVT drafts have no card: the planner reads the
/// stock's grade from the sources alone).
#[test]
fn the_10_28_round_declares_only_the_stock_grades() {
    use stock_strategy::playbook::profile::StockGrade;
    const ROUND: [(&str, &str, &str); 12] = [
        ("S07_EVENT_GAP_FILL", "1.3.0", "1.4.0"),
        ("S08_EVENT_CONTINUATION", "1.3.0", "1.4.0"),
        ("S03S_SWING_PULLBACK_BUY", "1.6.0", "1.7.0"),
        ("S04_SWING_BREAKOUT", "1.10.0", "1.11.0"),
        ("S04_SWING_RETEST", "1.5.0", "1.6.0"),
        ("S06_SWING_TREND_FOLLOW", "1.6.0", "1.7.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.6.0", "1.7.0"),
        ("S10_WYCKOFF_SPRING", "1.5.0", "1.6.0"),
        ("S11_INTRADAY_MOMENTUM", "1.3.0", "1.4.0"),
        ("S12_STRUCTURE_PULLBACK", "1.3.0", "1.4.0"),
        ("S13_EARLY_UPTREND", "1.2.0", "1.3.0"),
        ("S14_ADVERSE_ABSORB", "1.2.0", "1.3.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert_eq!(was.entry.stock_grades, None, "{id}@{old}: none declared");
        assert_eq!(
            was.entry.admitted_stock_grades(),
            None,
            "{id}@{old}: no gate"
        );
        assert_eq!(
            ir.entry.stock_grades,
            Some(vec!["S".to_owned(), "A".to_owned()]),
            "{name}"
        );
        assert_eq!(
            ir.entry.admitted_stock_grades(),
            Some(vec![StockGrade::S, StockGrade::A]),
            "{name}"
        );
        let mut entry = was.entry.clone();
        entry.stock_grades = ir.entry.stock_grades.clone();
        assert_eq!(ir.entry, entry, "{name}: only the stock grades move");
        assert_eq!(ir.scenario, was.scenario, "{name}");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: the predecessor's pm axis"
        );
        assert_eq!(ir.data_contract, was.data_contract, "{name}");
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// OVERHAUL-1103 O-18 (정민님 2026-11-03 23:0x "D3 유지 · 3년 고점 대비 −54 % 초과 하락 또는 영업이익 적자면
/// 신규 진입 없음"): S09 1.10.0 against 1.9.0 — `[entry] d3_filter_markets = ["KR"]` is declared and
/// nothing else moves: the scenario, capital, position (the same PM axis, so the priority rows
/// carry, and the same scenario token — `PLAYBOOK_ENTRY_RULE` is not moved, no other package
/// re-versions), data contract, discovery, exit, execution and validation are 1.9.0's. The filter
/// reads in KR only; 1.9.0 reads it nowhere.
#[test]
fn the_o18_round_declares_only_the_d3_filter() {
    let context = context();
    let id = "S09_VALUE_PULLBACK_BUY";
    let before = compiled_in(&package_source(id, "1.9.0"), &context);
    let after = compiled_in(&package_source(id, "1.10.0"), &context);
    let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
    assert_eq!(ir.identity.version, "1.10.0");
    assert_eq!(was.entry.d3_filter_markets, None, "1.9.0: none declared");
    assert!(!was.entry.d3_filter_in("KR") && !was.entry.d3_filter_in("US"));
    assert_eq!(ir.entry.d3_filter_markets, Some(vec!["KR".to_owned()]));
    assert!(ir.entry.d3_filter_in("KR"), "KR reads the filter");
    assert!(!ir.entry.d3_filter_in("US"), "US unchanged");
    let mut entry = was.entry.clone();
    entry.d3_filter_markets = ir.entry.d3_filter_markets.clone();
    assert_eq!(ir.entry, entry, "only the D3 filter moves");
    assert_eq!(ir.scenario, was.scenario);
    assert_eq!(ir.capital_policy, was.capital_policy);
    assert_eq!(
        after.abi.pm_policy_version, before.abi.pm_policy_version,
        "1.9.0's pm axis"
    );
    assert_eq!(
        after.abi.scenario_factory_version, before.abi.scenario_factory_version,
        "the playbook rules are 1.9.0's"
    );
    assert_ne!(after.package_hash, before.package_hash, "a new package");
    assert_eq!(ir.data_contract, was.data_contract);
    assert_eq!(ir.discovery, was.discovery);
    assert_eq!(ir.exit_policy, was.exit_policy);
    assert_eq!(ir.execution_requirements, was.execution_requirements);
    assert_eq!(ir.validation_contract, was.validation_contract);
}

/// OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"; measured 11-04: US
/// H only − current = +0.064R to exit [+0.047, +0.080], KR no arm passed): S03S 1.10.0, S09 1.11.0,
/// S12 1.7.0 and S04R 1.9.0 against their predecessors — `markets = ["KR"]` on the
/// `invalidation_line_close_break` row and nothing else moves: the other rows (the hard stop, the
/// event invalidation), the entry, capital, position (the same PM axis, so the priority rows carry,
/// and the same scenario token — `PLAYBOOK_ENTRY_RULE` is not moved), data contract, discovery,
/// exit, execution and validation are the predecessor's. The close break is judged in KR only for
/// the measured pairs (lead 11-04 11:4x, `inval1104b`): S03S binds its six T4 setups (C5 on T5 has
/// no US event — judged everywhere), S09 binds D3 and E4 (E3 too few plans — judged everywhere),
/// S12 and S04R every setup (all T4). The predecessors judge it everywhere.
#[test]
fn the_o27_round_scopes_only_the_close_break_to_kr() {
    let context = context();
    let s03s: &[&str] = &[
        "C2_EMA10_PULLBACK",
        "C2_EMA21_PULLBACK",
        "C3_SMA50_FIRST_TOUCH",
        "C4_SUPPORT_ZONE",
        "D1_BOX_BOTTOM",
        "D2_CONFLUENCE_ZONE",
    ];
    let s09: &[&str] = &["D3_DOWNTREND_SUPPORT_LADDER", "E4_RSI2_OVERSOLD"];
    for (id, old, new, bound, kept) in [
        (
            "S03S_SWING_PULLBACK_BUY",
            "1.9.0",
            "1.10.0",
            Some(s03s),
            &["C5_H2_PULLBACK"][..],
        ),
        (
            "S09_VALUE_PULLBACK_BUY",
            "1.10.0",
            "1.11.0",
            Some(s09),
            &["E3_CRR_RECLAIM"][..],
        ),
        ("S12_STRUCTURE_PULLBACK", "1.6.0", "1.7.0", None, &[][..]),
        ("S04_SWING_RETEST", "1.8.0", "1.9.0", None, &[][..]),
    ] {
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new);
        assert!(
            was.scenario.judges_close_break_in("KR") && was.scenario.judges_close_break_in("US"),
            "{id} {old}: judged everywhere"
        );
        assert!(
            ir.scenario.judges_close_break_in("KR"),
            "{id} {new}: KR judged"
        );
        let rule = ir
            .discovery
            .policy_ref
            .as_ref()
            .and_then(DiscoveryRule::of)
            .expect("a setup rule");
        for &(setup, timing) in rule.pairs() {
            let off = bound.is_none_or(|bound| bound.contains(&setup));
            assert_eq!(
                !ir.scenario.judges_close_break("US", Some(setup)),
                off,
                "{id} {new} {setup}: US off only for a measured pair"
            );
            assert!(
                ir.scenario.judges_close_break("KR", Some(setup)),
                "{id} {setup}"
            );
            let scope = rule.scope_of((setup, timing)).expect("the pair's scope");
            assert_eq!(
                !ir.judges_close_break_for("US", &scope),
                off,
                "{id} {scope}"
            );
            assert!(
                was.scenario.judges_close_break("US", Some(setup)),
                "{id} {old}"
            );
        }
        for setup in kept {
            assert!(
                ir.scenario.judges_close_break("US", Some(setup)),
                "{id} {setup} keeps X"
            );
        }
        assert_eq!(
            ir.scenario.judges_close_break_in("US"),
            bound.is_some(),
            "{id} {new}: a lot of an unknown setup keeps X only beside a setup scope"
        );
        let scoped: Vec<_> = ir
            .scenario
            .invalidation
            .iter()
            .filter(|row| row.markets.is_some())
            .collect();
        assert_eq!(scoped.len(), 1, "{id}: one scoped row");
        assert_eq!(scoped[0].spec, "invalidation_line_close_break");
        assert_eq!(scoped[0].markets, Some(vec!["KR".to_owned()]));
        let bound_setups = bound.map(|bound| {
            bound
                .iter()
                .map(|setup| (*setup).to_owned())
                .collect::<Vec<_>>()
        });
        assert_eq!(scoped[0].markets_setups, bound_setups, "{id}");
        let mut scenario = was.scenario.clone();
        for row in &mut scenario.invalidation {
            if row.spec == "invalidation_line_close_break" {
                row.markets = Some(vec!["KR".to_owned()]);
                row.markets_setups = bound_setups.clone();
            }
        }
        assert_eq!(
            ir.scenario, scenario,
            "{id}: only the close break's scope moves"
        );
        assert_eq!(ir.entry, was.entry, "{id}");
        assert_eq!(ir.capital_policy, was.capital_policy, "{id}");
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{id}: the predecessor's pm axis"
        );
        assert_eq!(
            after.abi.scenario_factory_version, before.abi.scenario_factory_version,
            "{id}: the playbook rules are the predecessor's"
        );
        assert_ne!(
            after.package_hash, before.package_hash,
            "{id}: a new package"
        );
        assert_eq!(ir.data_contract, was.data_contract, "{id}");
        assert_eq!(ir.discovery, was.discovery, "{id}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{id}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{id}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{id}");
    }
}

/// `[[scenario.invalidation]] markets` is a non-empty array of market codes, each once, on the close
/// break alone: an empty array, an unknown market, a repeated market, a non-string and a scope on
/// the hard stop are refused by name; `["KR", "US"]` judges both.
#[test]
fn invalidation_markets_is_checked_as_declared() {
    let context = context();
    let source = package_source("S12_STRUCTURE_PULLBACK", "1.7.0");
    let line = source
        .lines()
        .find(|line| line.starts_with("markets = [\"KR\"]"))
        .expect("1.7.0 scopes the close break")
        .to_owned();
    for (bad, code) in [
        ("markets = []", "INVALID_VALUE"),
        ("markets = [\"JP\"]", "INVALID_ENUM"),
        ("markets = [\"KR\", \"KR\"]", "INVALID_VALUE"),
        ("markets = [1]", "INVALID_VALUE"),
    ] {
        let error = compile(&source.replace(&line, bad), &context)
            .expect_err(bad)
            .code();
        assert_eq!(error, code, "{bad}");
    }
    let both = compiled_in(
        &source.replace(&line, "markets = [\"KR\", \"US\"]"),
        &context,
    );
    assert!(
        both.frozen.ir.scenario.judges_close_break_in("KR")
            && both.frozen.ir.scenario.judges_close_break_in("US")
    );
    let hard_stop = "spec = \"hard_stop_intraday_touch\"";
    let stop_line = source
        .lines()
        .find(|row| row.starts_with(hard_stop))
        .expect("the hard stop row")
        .to_owned();
    let on_stop = source
        .replace(&line, "")
        .replace(&stop_line, &format!("{stop_line}\nmarkets = [\"KR\"]"));
    let error = compile(&on_stop, &context)
        .expect_err("a scope on the hard stop")
        .code();
    assert_eq!(error, "INVALID_VALUE", "the hard stop is never scoped off");

    // `markets_setups`: beside `markets` only, each once, each a setup of the package's rule.
    let s09 = package_source("S09_VALUE_PULLBACK_BUY", "1.11.0");
    let setups_line = s09
        .lines()
        .find(|line| line.starts_with("markets_setups = "))
        .expect("1.11.0 binds its measured setups")
        .to_owned();
    let markets_line = s09
        .lines()
        .find(|line| line.starts_with("markets = [\"KR\"]"))
        .expect("1.11.0 scopes the close break")
        .to_owned();
    for (bad, code) in [
        (s09.replace(&markets_line, ""), "INVALID_VALUE"),
        (
            s09.replace(&setups_line, "markets_setups = []"),
            "INVALID_VALUE",
        ),
        (
            s09.replace(
                &setups_line,
                "markets_setups = [\"E4_RSI2_OVERSOLD\", \"E4_RSI2_OVERSOLD\"]",
            ),
            "INVALID_VALUE",
        ),
        (
            s09.replace(&setups_line, "markets_setups = [\"C2_EMA10_PULLBACK\"]"),
            "POLICY_PARAM_INVALID",
        ),
    ] {
        let error = compile(&bad, &context).expect_err(code).code();
        assert_eq!(error, code);
    }
}

/// `[entry] d3_filter_markets` is a non-empty array of market codes, each once: an empty array, an
/// unknown market, a repeated market and a non-string are refused by name.
#[test]
fn d3_filter_markets_is_checked_as_declared() {
    let context = context();
    let source = package_source("S09_VALUE_PULLBACK_BUY", "1.10.0");
    let declared = "d3_filter_markets = [\"KR\"]";
    let line = source
        .lines()
        .find(|line| line.starts_with(declared))
        .expect("1.10.0 declares the filter")
        .to_owned();
    for (bad, code) in [
        ("d3_filter_markets = []", "INVALID_VALUE"),
        ("d3_filter_markets = [\"JP\"]", "INVALID_ENUM"),
        ("d3_filter_markets = [\"KR\", \"KR\"]", "INVALID_VALUE"),
        ("d3_filter_markets = [1]", "INVALID_VALUE"),
    ] {
        let error = compile(&source.replace(&line, bad), &context)
            .expect_err(bad)
            .code();
        assert_eq!(error, code, "{bad}");
    }
    let both = compiled_in(
        &source.replace(&line, "d3_filter_markets = [\"KR\", \"US\"]"),
        &context,
    );
    assert!(both.frozen.ir.entry.d3_filter_in("KR") && both.frozen.ir.entry.d3_filter_in("US"));
}

/// The pre-breakout round (2026-10-28 follow-up, coordinator decision on 정민님 16:3x "돌파 직전에 사서
/// 돌파하는 걸 봐야지"): S04 1.12.0 and S13 1.4.0 — the packages whose discovery rules emit PB-BRK
/// pairs — compile to their predecessors' rules: the entry moved in the V2 factory's code (`E` the
/// pivot less 1 D1 ATR, `SCENARIO_PRE_BREAKOUT`). The version boundary leaves the scenarios made
/// before it (`E` at the pivot) to the predecessor, `NO_NEW`, and parts the forward measurement's
/// lots by version.
#[test]
fn the_pre_breakout_round_moves_only_the_version() {
    const ROUND: [(&str, &str, &str); 2] = [
        ("S04_SWING_BREAKOUT", "1.11.0", "1.12.0"),
        ("S13_EARLY_UPTREND", "1.3.0", "1.4.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        assert_eq!(ir.entry, was.entry, "{name}");
        assert_eq!(ir.scenario, was.scenario, "{name}");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
        assert_eq!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: the predecessor's pm axis"
        );
        assert_eq!(ir.data_contract, was.data_contract, "{name}");
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// The 10-29 cushion round (the lead's PM-2 from the YouTube rulebook, inside the position-management
/// audit's #6), version by version against its predecessor: the position policy is the
/// predecessor's with `hard_stop_cushion_atr` 1.0 (it was 0.25 from FIX-1025 C6(d)) — a new
/// scenario's intraday hard stop `H = X − 1.0 × D1 ATR` (X still judged on the D1 close), its size
/// `1R ÷ (E − H)` smaller and the account's 1R the same — so each
/// version has its own pm axis; the entry, scenario, capital, data contract, discovery, exit,
/// execution and validation are the predecessor's.
#[test]
fn the_10_29_round_moves_only_the_hard_stop_cushion() {
    const ROUND: [(&str, &str, &str); 12] = [
        ("S03S_SWING_PULLBACK_BUY", "1.7.0", "1.8.0"),
        ("S04_SWING_BREAKOUT", "1.12.0", "1.13.0"),
        ("S04_SWING_RETEST", "1.6.0", "1.7.0"),
        ("S06_SWING_TREND_FOLLOW", "1.7.0", "1.8.0"),
        ("S07_EVENT_GAP_FILL", "1.4.0", "1.5.0"),
        ("S08_EVENT_CONTINUATION", "1.4.0", "1.5.0"),
        ("S09_VALUE_PULLBACK_BUY", "1.7.0", "1.8.0"),
        ("S10_WYCKOFF_SPRING", "1.6.0", "1.7.0"),
        ("S11_INTRADAY_MOMENTUM", "1.4.0", "1.5.0"),
        ("S12_STRUCTURE_PULLBACK", "1.4.0", "1.5.0"),
        ("S13_EARLY_UPTREND", "1.4.0", "1.5.0"),
        ("S14_ADVERSE_ABSORB", "1.3.0", "1.4.0"),
    ];
    let context = context();
    for (id, old, new) in ROUND {
        let name = format!("{id}@{new}");
        let before = compiled_in(&package_source(id, old), &context);
        let after = compiled_in(&package_source(id, new), &context);
        let (was, ir) = (&before.frozen.ir, &after.frozen.ir);
        assert_eq!(ir.identity.version, new, "{name}");
        let text = position_policy_params(was)
            .expect("the predecessor's position policy")
            .canonical_text();
        let (from, to) = (
            ";hard_stop_cushion_atr=250000;",
            ";hard_stop_cushion_atr=1000000;",
        );
        assert_eq!(
            text.matches(from).count(),
            1,
            "{id}@{old}: {from} in {text}"
        );
        assert_eq!(
            position_policy_params(ir)
                .expect("the position policy")
                .canonical_text(),
            text.replace(from, to),
            "{name}: only the cushion moves"
        );
        assert_ne!(
            after.abi.pm_policy_version, before.abi.pm_policy_version,
            "{name}: its own pm axis"
        );
        assert_eq!(ir.entry, was.entry, "{name}");
        assert_eq!(ir.scenario, was.scenario, "{name}");
        assert_eq!(ir.capital_policy, was.capital_policy, "{name}");
        assert_eq!(ir.data_contract, was.data_contract, "{name}");
        assert_eq!(ir.discovery, was.discovery, "{name}");
        assert_eq!(ir.exit_policy, was.exit_policy, "{name}");
        assert_eq!(
            ir.execution_requirements, was.execution_requirements,
            "{name}"
        );
        assert_eq!(ir.validation_contract, was.validation_contract, "{name}");
    }
}

/// Re-audit 2026-10-14 (CODEMAP §9-2): a ladder profile whose T4 entry hold is `ON` holds a fire
/// only when the entry guard reads it and its session RVOL is declared. S06 / S09 1.2.0 do and
/// compile; the same source firing on `setup_fire` alone, or without `SESSION.ACTIVITY`, is
/// refused on `ladder_profile_entry_hold`; 1.1.0, published before the rule, still compiles for
/// its lots ([`stock_strategy::policy_params::ENTRY_HOLD_UNREAD_PUBLISHED`]).
#[test]
fn an_entry_hold_the_profile_turns_on_must_be_read_by_the_entry_guard() {
    let context = context();
    for id in ["S06_SWING_TREND_FOLLOW", "S09_VALUE_PULLBACK_BUY"] {
        let source = package_source(id, "1.2.0");
        let package = compiled_in(&source, &context);
        assert_eq!(
            package.frozen.ir.entry.can_trigger, "setup_fire AND NOT setup_hold",
            "{id} 1.2.0"
        );
        compiled_in(&package_source(id, "1.1.0"), &context);

        let guard = "can_trigger = \"setup_fire AND NOT setup_hold\"";
        assert_eq!(source.matches(guard).count(), 1, "{id}");
        let unread = source.replace(guard, "can_trigger = \"setup_fire\"");
        // The SESSION.ACTIVITY block left out: everything up to the next optional table.
        let header = "[[data_contract.optional]]";
        let mut tables: Vec<&str> = source.split(header).collect();
        let before = tables.len();
        tables.retain(|table| !table.contains("capability = \"SESSION.ACTIVITY\""));
        assert_eq!(tables.len() + 1, before, "{id}: one SESSION.ACTIVITY table");
        let undeclared = tables.join(header);
        for (what, edited) in [("unread", unread), ("undeclared", undeclared)] {
            match compile(&edited, &context) {
                Err(stock_strategy::CompileError::PolicyIncompatible { axis, .. }) => {
                    assert_eq!(axis, "ladder_profile_entry_hold", "{id} {what}");
                }
                other => panic!(
                    "{id} {what}: refused on the entry hold, got {:?}",
                    other.map(|_| "compiled")
                ),
            }
        }
    }
}

/// S04 1.4.0 is untouched by the setup registrations: compiled against the
/// builtin registries and against the same registries less the thirteen setup
/// rules (eight V1, decision c's two V2, FLOW-1018 §1-2's three), the setup factory and
/// `STRUCTURE.SETUPS` — the registries as they were before them — it is the
/// same package, fingerprint and package hash included; it still pins the
/// breakout rule and V2, under the breakout scope. (The compiler's later stages — expansion, units, freeze,
/// fingerprint, lowering — are not touched by STR-31.)
#[test]
fn s04_1_4_0_is_unchanged() {
    let builtin = context();
    let mut policies = policy::builtin();
    let before = policies.specs.len();
    policies
        .specs
        .retain(|(id, _), _| !id.starts_with("D1_SETUPS_") && id != SETUP_SCENARIO_FACTORY);
    assert_eq!(
        before - policies.specs.len(),
        14,
        "8 V1 rules, 2 V2 rules, FLOW-1018's 3 and the factory"
    );
    let mut capabilities = capability::builtin();
    assert!(
        capabilities
            .specs
            .remove(&CapabilityId(SETUPS_CAPABILITY.to_owned()))
            .is_some()
    );
    let without = CompileContext {
        policies: &policies,
        capabilities: &capabilities,
        ..builtin
    };
    let now = compiled_in(&S04_1_4_0, &builtin);
    assert_eq!(compiled_in(&S04_1_4_0, &without), now);
    let ir = &now.frozen.ir;
    assert_eq!(
        ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of),
        Some(DiscoveryRule::D1BreakoutDetectorsV1)
    );
    assert_eq!(ScenarioFactory::of(ir), Ok(ScenarioFactory::SwingV2));
    assert_eq!(
        DiscoveryRule::D1BreakoutDetectorsV1.structural_scope(),
        Some(D1_BREAKOUT_SCOPE)
    );
}
