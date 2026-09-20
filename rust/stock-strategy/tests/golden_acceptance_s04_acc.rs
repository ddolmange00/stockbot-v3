//! S8 C acceptance golden — the whole pipeline, on the canonical pair.
//!
//! `plan/S8.md` §C acceptance sentence: **S04 SWING_BREAKOUT and ACCUMULATE are
//! expressed in one grammar with no special case, and the difference between
//! them is values** — here, `capital_policy` resolving to two different domain
//! variants out of one set of ten sections.
//!
//! # Which document proves which half
//!
//! The canonical packages under `strategies/packages/` declare and read data
//! whose producers do not exist in `rust/stock-data` — S04's `tick_rvol`
//! (`STRATEGY.md` §5-1), ACC's `hidden_gem_grade` (§3-2) and ACC's
//! market-direction gate `BENCHMARK.MA50_MA200` (§7-2 "기준지수 > MA50 AND
//! MA50 > MA200") among them. Since `STRATEGY.md:155` makes 미선언 capability
//! 사용 a compile-time reject, those packages are **deterministic refusals**
//! until the S8 E producers land, and this file asserts the refusal rather than
//! blessing it (`aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0005.md` P0).
//! Compiling them green would be exactly the acceptance leak that audit found,
//! and satisfying ACC's gate with a close-enough producer such as
//! `REGIME.TREND` would be the semantic substitution `GPT-AUTO-CHECK-0010` §3
//! rejects.
//!
//! The grammar half is therefore proved on the two **declared-only variants**
//! in `tests/fixtures/accept/`: byte-for-byte the canonical packages except for
//! the three entry guards (and one extra `FEATURE.sma_20` declaration in ACC),
//! which read only inputs the package declares. What they prove:
//!
//! 1. both variants compile through [`compile`] with the three builtin
//!    registries;
//! 2. the artifact is a pure function of its inputs — same source, same result;
//! 3. reformatting (comments, key order) moves neither the package hash nor the
//!    fingerprint;
//! 4. the two identity axes move for different reasons: a declared version bump
//!    moves the fingerprint, a coordinate edit moves only the content address
//!    (the ABI contract — a coordinate is not a declared meaning axis, so an
//!    ablation across coordinate edits still compares like with like);
//! 5. every static reject fixture is refused by the *whole* pipeline with the
//!    diagnostic it declares, at the stage that owns that diagnostic;
//! 6. an explicit `ID@VERSION` pin survives every stage
//!    (`aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0004.md`).
//!
//! [`Stage::Lower`]'s three diagnostics belong to artifact lowering alone; none
//! of the ten compilation stages may return one, on success or on refusal.
//! Lowering itself is proved in `tests/golden_lower.rs`.

use std::sync::LazyLock;

use stock_data::feature_registry::{FeatureRegistry, builtin_registry};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;
use stock_strategy::compile;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::registry::capability::{self, CapabilityId, CapabilityRegistry};
use stock_strategy::registry::inputs;
use stock_strategy::registry::policy::{self, PolicyRegistry};

#[path = "common/reject_corpus.rs"]
mod reject_corpus;

use reject_corpus::{CAPABILITY_STAGE_REJECTS, REJECTS, expected_code};

/// Normalizes line endings to LF.
///
/// `include_str!` embeds a file's bytes and this repository checks out with
/// `core.autocrlf=true`, so a fixture can arrive CRLF. Every assertion here is
/// about meaning, and the reformatting golden rewrites the source with LF
/// patterns, so normalizing once keeps the goldens independent of how the tree
/// was checked out.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

/// The canonical authoring packages, exactly as owner-facing documents.
static S04_CANONICAL: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml"
    ))
});
static ACC_CANONICAL: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml"
    ))
});

/// The same packages with guards restricted to declared inputs (test-only).
static S04: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
});
static ACC: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    ))
});

/// The three builtin registries plus the version axes the caller supplies.
/// Compilation is pure, so the clock is an input too.
struct Registries {
    policies: PolicyRegistry,
    capabilities: CapabilityRegistry,
    features: FeatureRegistry,
}

impl Registries {
    fn new() -> Registries {
        Registries {
            policies: policy::builtin(),
            capabilities: capability::builtin(),
            features: builtin_registry().expect("the builtin feature registry must build"),
        }
    }

    fn context(&self) -> CompileContext<'_> {
        CompileContext {
            policies: &self.policies,
            capabilities: &self.capabilities,
            features: &self.features,
            compiler_version: "0.1.0",
            engine_version: "0.1.0",
            created_at_ns: 1_758_400_000_000_000_000,
        }
    }
}

fn compile_fixture(source: &str) -> CompiledPackage {
    let registries = Registries::new();
    compile(source, &registries.context())
        .unwrap_or_else(|error| panic!("authoring fixture must compile: {} {error}", error.code()))
}

fn refuse(source: &str) -> CompileError {
    let registries = Registries::new();
    compile(source, &registries.context()).expect_err("fixture must be refused")
}

/// The P0 assertion: the canonical packages do **not** compile, and the reason
/// is the frozen reject rather than an accident of ordering.
///
/// Both refusals are at `CAPABILITY_CHECK`, and each names the *first* thing
/// stage 4 cannot accept, in that stage's fixed order — the declaration list is
/// verified against the registry before any guard is bound
/// (`src/capability.rs` `capability_check`):
///
/// * **S04** declares only registered capabilities, so its first refusal is the
///   guard identifier `level_respect` — `UNDECLARED_INPUT`.
/// * **ACC** declares `BENCHMARK.MA50_MA200`, the §7-2 market-direction gate
///   whose producer does not exist, so it is refused earlier still, as
///   `UNKNOWN_CAPABILITY` naming that id. Its unbound guard identifiers
///   (`hidden_gem_grade`, `market_direction_gate`) are asserted below on
///   isolated guards, so that the acceptance of this pair can never be restored
///   by binding only the name this test happens to report first.
#[test]
fn canonical_packages_are_deterministic_refusals_until_their_producers_exist() {
    assert_eq!(
        refuse(&S04_CANONICAL),
        CompileError::UndeclaredInput {
            field: "entry.can_arm".to_owned(),
            identifier: "level_respect".to_owned(),
        }
    );
    assert_eq!(
        refuse(&ACC_CANONICAL),
        CompileError::UnknownCapability("BENCHMARK.MA50_MA200".to_owned())
    );
    for (source, code) in [
        (&*S04_CANONICAL, "UNDECLARED_INPUT"),
        (&*ACC_CANONICAL, "UNKNOWN_CAPABILITY"),
    ] {
        let error = refuse(source);
        assert_eq!(error.stage(), Stage::CapabilityCheck);
        assert_eq!(error.code(), code);
    }

    // The identifiers the audit named, isolated so that nothing earlier in the
    // same guard — or in the declaration list — can mask them.
    let tick_rvol = S04.replace(
        r#"can_trigger = "close > zone_hi AND volume > 0""#,
        r#"can_trigger = "tick_rvol >= 2.0""#,
    );
    assert_eq!(
        refuse(&tick_rvol),
        CompileError::UndeclaredInput {
            field: "entry.can_trigger".to_owned(),
            identifier: "tick_rvol".to_owned(),
        }
    );
    let hidden_gem = ACC.replace(
        r#"can_trigger = "close > sma_20 AND trading_days""#,
        r#"can_trigger = "hidden_gem_grade""#,
    );
    assert_eq!(
        refuse(&hidden_gem),
        CompileError::UndeclaredInput {
            field: "entry.can_trigger".to_owned(),
            identifier: "hidden_gem_grade".to_owned(),
        }
    );
}

/// `market_direction_gate` is the name ACC's canonical `entry.can_trigger`
/// reads for the §7-2 hard gate "기준지수 > MA50 AND MA50 > MA200, 지수
/// 데이터 UNKNOWN → HOLD_NEW_ENTRY". No binding answers to it, and none may
/// be added that points it at a different meaning — `REGIME.TREND` is the
/// ordinary regime vote over the instrument series, not a benchmark-index
/// predicate (`GPT-AUTO-CHECK-0010` §3 REJECT and its follow-up detail).
///
/// The gate is therefore represented as an explicitly *unmet* requirement: the
/// capability id is declared by the package and deliberately absent from the
/// registry until S8 E produces the benchmark identity, the exact MA50/MA200
/// predicate and a producer-derived warmup.
#[test]
fn the_market_direction_gate_has_no_binding_and_is_never_regime_trend() {
    let registries = Registries::new();

    // Not in the binding table, and unbound at every timeframe.
    assert!(inputs::source("market_direction_gate").is_none());
    assert!(
        !inputs::BINDINGS
            .iter()
            .any(|(name, _)| *name == "market_direction_gate"),
        "the gate identifier must not be bound by registry/inputs.rs"
    );
    for timeframe in [None, Some(Timeframe::D1)] {
        assert_eq!(
            inputs::bind("market_direction_gate", timeframe, &registries.capabilities),
            inputs::Binding::Unbound
        );
    }
    // `REGIME.TREND` keeps its own identifier, and no second name aliases it.
    assert_eq!(
        inputs::source("trend_state"),
        Some(inputs::InputSource::Capability("REGIME.TREND"))
    );
    assert!(
        !inputs::BINDINGS
            .iter()
            .any(|(name, source)| *name != "trend_state"
                && *source == inputs::InputSource::Capability("REGIME.TREND")),
        "no second identifier may alias REGIME.TREND"
    );

    // The gate's capability is deliberately unregistered, which is the refusal
    // the canonical package carries.
    assert!(
        registries
            .capabilities
            .get(&CapabilityId("BENCHMARK.MA50_MA200".to_owned()))
            .is_none()
    );

    // Even with the declaration out of the way, the guard name is unbound: the
    // gate cannot be satisfied by anything the platform produces today.
    let gate_only = ACC.replace(
        r#"can_trigger = "close > sma_20 AND trading_days""#,
        r#"can_trigger = "market_direction_gate == PASS""#,
    );
    assert_ne!(gate_only, *ACC);
    assert_eq!(
        refuse(&gate_only),
        CompileError::UndeclaredInput {
            field: "entry.can_trigger".to_owned(),
            identifier: "market_direction_gate".to_owned(),
        }
    );
}

/// Declaring a timeframe is declaring that its bars are read
/// (`STRATEGY.md:155`). The canonical packages now declare every timeframe they
/// name; removing one declaration is refused.
#[test]
fn every_declared_timeframe_needs_its_bars() {
    for (tf, field) in [
        ("OHLCV.W1", "discovery.context_tf[1]"),
        ("OHLCV.M30", "discovery.trigger_tf[1]"),
    ] {
        let stripped = drop_requirement(&S04, tf);
        assert_ne!(stripped, *S04, "{tf} must really be removed");
        match refuse(&stripped) {
            CompileError::CapabilityMissingRequired { capability } => {
                assert!(capability.starts_with(tf), "{capability}");
                assert!(capability.contains(field), "{capability}");
            }
            other => panic!("unexpected diagnostic for {tf}: {other:?}"),
        }
    }

    // `entry.trigger_tf` is the timeframe the guards are evaluated on, so it is
    // covered by the same rule.
    let m15 = drop_requirement(&S04, "OHLCV.M15");
    match refuse(&m15) {
        CompileError::CapabilityMissingRequired { capability } => {
            assert!(capability.starts_with("OHLCV.M15"), "{capability}");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
}

/// Removes the blank-line-delimited `[[data_contract.required]]` block that
/// declares `capability`, leaving the rest of the document untouched.
fn drop_requirement(source: &str, capability: &str) -> String {
    let marker = format!("capability = \"{capability}\"");
    source
        .split_inclusive("\n\n")
        .filter(|block| !(block.contains("[[data_contract.required]]") && block.contains(&marker)))
        .collect()
}

#[test]
fn both_declared_only_packages_compile_end_to_end() {
    let s04 = compile_fixture(&S04);
    assert_eq!(s04.manifest.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(s04.manifest.version, "1.0.0");
    assert_eq!(s04.manifest.package_id, s04.package_hash);
    assert_eq!(s04.fingerprint.len(), 64);
    // Nothing is left for a runtime to fill in.
    assert!(
        s04.frozen
            .ir
            .data_contract
            .required
            .iter()
            .all(|item| item.max_staleness_ms > 0)
    );
    assert_eq!(
        s04.frozen.ir.scenario.coordinates.stop.as_deref(),
        Some("base_low")
    );

    let acc = compile_fixture(&ACC);
    assert_eq!(acc.manifest.strategy_id, "ACC_HIDDEN_GEM");
    // ACCUMULATE has no price stop; the sentinel became an explicit absence.
    assert_eq!(acc.frozen.ir.scenario.coordinates.stop, None);
    assert_eq!(acc.frozen.ir.scenario.invalidation.len(), 3);
    // The non-bar requirement keeps no timeframe and therefore no bar warmup.
    let calendar = acc
        .frozen
        .ir
        .data_contract
        .required
        .iter()
        .find(|item| item.capability.as_str() == "CALENDAR.TRADING_DAYS")
        .expect("trading-day axis requirement");
    assert_eq!(calendar.timeframe, None);
    assert_eq!(calendar.warmup_bars, 0);

    // Two packages, two content addresses and two meanings.
    assert_ne!(s04.package_hash, acc.package_hash);
    assert_ne!(s04.fingerprint, acc.fingerprint);
}

/// The S8 C acceptance sentence: one grammar, two capital policies.
#[test]
fn one_grammar_expresses_both_capital_policies_without_a_special_case() {
    let s04 = compile_fixture(&S04);
    let acc = compile_fixture(&ACC);

    match (&s04.frozen.ir.capital_policy, &acc.frozen.ir.capital_policy) {
        (
            CapitalPolicy::RiskBased {
                risk_budget_policy_ref,
                tranche_policy_ref,
                loss_definition_ref,
            },
            CapitalPolicy::TargetWeight {
                target_weight_bps,
                accumulation_plan_ref,
            },
        ) => {
            assert_eq!(risk_budget_policy_ref, "NAV_RISK_0P5PCT_V1");
            assert_eq!(tranche_policy_ref, "SWING_3_TRANCHE_V1");
            assert_eq!(loss_definition_ref, "STRUCTURAL_INVALIDATION_V1");
            assert_eq!(*target_weight_bps, 1000);
            assert_eq!(accumulation_plan_ref, "EQUAL_12_TRANCHE_V1");
        }
        (left, right) => panic!("unexpected capital policies: {left:?} / {right:?}"),
    }

    // The difference reaches the ABI as a value, not as a branch in the schema.
    assert!(
        s04.abi
            .capital_policy_compatibility
            .starts_with("RISK_BASED:")
    );
    assert!(
        acc.abi
            .capital_policy_compatibility
            .starts_with("TARGET_WEIGHT:")
    );
    // Same ten sections, same ABI axis set.
    assert_eq!(s04.abi.fields().len(), acc.abi.fields().len());
}

#[test]
fn compilation_is_deterministic_across_runs() {
    for source in [&*S04, &*ACC] {
        let first = compile_fixture(source);
        let second = compile_fixture(source);
        assert_eq!(first.package_hash, second.package_hash);
        assert_eq!(first.fingerprint, second.fingerprint);
        assert_eq!(first, second);
    }
    // A refusal is a pure function of its input too.
    for source in [&*S04_CANONICAL, &*ACC_CANONICAL] {
        assert_eq!(refuse(source), refuse(source));
    }
}

#[test]
fn reordered_keys_and_added_comments_keep_both_identities() {
    let original = compile_fixture(&S04);

    let restyled = S04
        .replace(
            "[identity]\nstrategy_id = \"S04_SWING_BREAKOUT\"",
            "[identity]\n# authored in the other order\nversion = \"1.0.0\"\nstrategy_id = \"S04_SWING_BREAKOUT\"",
        )
        .replacen("version = \"1.0.0\"\n\n[data_contract]", "\n[data_contract]", 1);
    // The rewrite must really be a rewrite, not a no-op.
    assert_ne!(restyled, *S04);
    let rewritten = compile_fixture(&restyled);

    assert_eq!(original.package_hash, rewritten.package_hash);
    assert_eq!(original.fingerprint, rewritten.fingerprint);
    assert_eq!(original.manifest, rewritten.manifest);
    // Authoring provenance still records that different bytes arrived.
    assert_ne!(
        original.frozen.ir.source_hash,
        rewritten.frozen.ir.source_hash
    );
}

/// The ABI contract, stated as a test (W5 residual): the fingerprint is the set
/// of declared meaning axes, the package hash is the content address.
#[test]
fn a_version_bump_moves_the_fingerprint_a_coordinate_moves_only_the_package_hash() {
    let original = compile_fixture(&S04);

    let bumped = compile_fixture(&S04.replacen("version = \"1.0.0\"", "version = \"1.1.0\"", 1));
    assert_ne!(original.fingerprint, bumped.fingerprint);
    assert_ne!(original.package_hash, bumped.package_hash);

    let coordinate = compile_fixture(&S04.replace(
        "target = \"r_multiple_ladder\"",
        "target = \"atr_multiple_ladder\"",
    ));
    assert_ne!(original.package_hash, coordinate.package_hash);
    assert_eq!(original.fingerprint, coordinate.fingerprint);
}

/// Explicit `ID@VERSION` pins must survive `RESOLVE_REFS` *and* every later
/// stage. Before `GPT-AUTO-CHECK-0004` the expansion pass looked the authored
/// string up by bare id and killed a valid pin at `EXPAND_DEFAULTS`.
#[test]
fn explicit_version_pins_survive_the_whole_pipeline() {
    let pinned = S04
        // capital refs
        .replace("\"NAV_RISK_0P5PCT_V1\"", "\"NAV_RISK_0P5PCT_V1@1.0.0\"")
        .replace(
            "\"STRUCTURAL_INVALIDATION_V1\"",
            "\"STRUCTURAL_INVALIDATION_V1@1.0.0\"",
        )
        .replace("\"SWING_3_TRANCHE_V1\"", "\"SWING_3_TRANCHE_V1@1.0.0\"")
        // scenario factory ref
        .replace(
            "\"SWING_SCENARIO_FACTORY_V1\"",
            "\"SWING_SCENARIO_FACTORY_V1@1.0.0\"",
        )
        // position and exit refs
        .replace("\"SWING_PM_V1\"", "\"SWING_PM_V1@1.0.0\"")
        .replace("\"STRUCTURE_FIRST_V1\"", "\"STRUCTURE_FIRST_V1@1.0.0\"");
    assert_ne!(pinned, *S04);

    let compiled = compile_fixture(&pinned);
    assert_eq!(compiled.frozen.ir.policy_refs.len(), 6);
    for (authored, pin) in &compiled.frozen.ir.policy_refs {
        assert_eq!(authored, &pin.pin(), "the authored spelling is the key");
        assert_eq!(pin.version, "1.0.0");
    }
    assert_eq!(
        compiled.frozen.ir.scenario.policy_refs[0].id,
        "SWING_SCENARIO_FACTORY_V1"
    );

    // The pin names the same versions the bare ids resolved to, so the declared
    // meaning is unchanged; only the authored bytes moved.
    let bare = compile_fixture(&S04);
    assert_eq!(bare.fingerprint, compiled.fingerprint);
    assert_ne!(bare.package_hash, compiled.package_hash);
    assert_eq!(
        bare.frozen.dependency_versions,
        compiled.frozen.dependency_versions
    );

    // A version that is not registered stays RESOLVE_REFS's refusal.
    let missing = S04.replace("\"SWING_PM_V1\"", "\"SWING_PM_V1@9.9.9\"");
    let error = refuse(&missing);
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(error.code(), "POLICY_VERSION_MISSING");
}

#[test]
fn the_reject_corpus_is_refused_by_the_whole_pipeline_at_its_owning_stage() {
    let registries = Registries::new();
    for (name, source) in REJECTS {
        let error = compile(source, &registries.context()).expect_err(name);
        let expected = expected_code(source);
        assert_eq!(error.code(), expected, "{name}");
        // The stage the reported diagnostic belongs to is the stage that
        // reported it: no refusal is attributed to a pass that did not make it.
        assert_eq!(error.stage(), owning_stage(expected), "{name}");
    }
}

/// The negative goldens `GPT-AUTO-CHECK-0005` P0 asks for: an undeclared
/// trigger timeframe, an unbound guard identifier and a bound-but-undeclared
/// capability are each refused at `CAPABILITY_CHECK`, so no normalized IR is
/// produced — `compile` returns `Err`, and `NormalizedStrategyIr` only exists
/// inside a `CompiledPackage`.
#[test]
fn an_undeclared_input_never_reaches_normalized_ir() {
    let registries = Registries::new();
    let expected_codes = [
        // `capability_missing_required_guard_feature`
        "CAPABILITY_MISSING_REQUIRED",
        // `capability_missing_required_trigger_timeframe`
        "CAPABILITY_MISSING_REQUIRED",
        // `undeclared_input_guard_identifier`
        "UNDECLARED_INPUT",
    ];
    assert_eq!(CAPABILITY_STAGE_REJECTS.len(), expected_codes.len());
    for (name, expected) in CAPABILITY_STAGE_REJECTS.into_iter().zip(expected_codes) {
        let (_, source) = REJECTS
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .unwrap_or_else(|| panic!("{name} must be in the reject corpus"));
        let error = compile(source, &registries.context()).expect_err(name);
        assert_eq!(error.stage(), Stage::CapabilityCheck, "{name}");
        assert_eq!(error.code(), expected, "{name}");
        assert_eq!(error.code(), expected_code(source), "{name}");
    }
}

/// The stage that owns each diagnostic in the corpus, declared here rather than
/// read back off the error, so that a variant silently changing owner fails.
fn owning_stage(code: &str) -> Stage {
    match code {
        "MISSING_SECTION"
        | "UNKNOWN_KEY"
        | "INVALID_ENUM"
        | "INVALID_VALUE"
        | "CARDINALITY_VIOLATION"
        | "MISSING_REQUIRED_FIELD"
        | "OPEN_SECTION_MISSING_VERSION"
        | "OPEN_SECTION_EMPTY_BODY" => Stage::SchemaValidate,
        "CAPABILITY_MISSING_REQUIRED" | "UNDECLARED_INPUT" => Stage::CapabilityCheck,
        other => panic!("the reject corpus gained a diagnostic with no declared owner: {other}"),
    }
}

/// `LOWER` diagnostics belong to artifact lowering and to nothing else: no
/// stage of `compile` may report one, on success or on refusal.
///
/// This is the boundary that keeps a compilation failure from being blamed on
/// the artifact writer, and an artifact failure from being blamed on the source.
#[test]
fn no_compilation_stage_reports_a_lowering_diagnostic() {
    let registries = Registries::new();
    for source in [&*S04, &*ACC] {
        let compiled = compile(source, &registries.context());
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }
    for source in [&*S04_CANONICAL, &*ACC_CANONICAL] {
        assert_ne!(refuse(source).stage(), Stage::Lower);
    }
    for (name, source) in REJECTS {
        let error = compile(source, &registries.context()).expect_err(name);
        assert_ne!(error.stage(), Stage::Lower, "{name}: {error:?}");
    }
    // The stage exists and owns its own diagnostics.
    assert_eq!(
        CompileError::ArtifactHashMismatch {
            field: "fingerprint".to_owned(),
        }
        .stage(),
        Stage::Lower
    );
}
