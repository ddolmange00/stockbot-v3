//! Builtin policy library and registry for stage 3 (Resolve Policy Refs).
//!
//! Every registered id is a name that an authoring package actually references
//! (the lead code map's two package drafts, and the discovery rule of S-4b lead
//! decision C14) and whose meaning is fixed by a canonical sentence in
//! `STRATEGY.md` plus the current Python baseline. No id is invented here: a
//! policy whose canonical name does not exist is absent, and a package that
//! references it fails with `UnresolvedRef` rather than resolving to a
//! fabricated entry.
//!
//! What the builtin deliberately does NOT carry:
//! - `dependencies` is empty for every builtin policy. The canon declares no
//!   policy-to-policy dependency, so declaring one would be invention. The
//!   cycle checker is exercised by registering synthetic policies in tests.
//! - `defaults` is empty for every policy without a `grammar`. The four
//!   position and exit policies carry their closed grammar
//!   ([`crate::policy_params`]) and a default for every key of it: the
//!   `STRATEGY.md` §7-1 / §7-2 sentence, or the Python baseline where the canon
//!   names no number (each value cites its source below). Stage 7 writes them
//!   into the IR, so no default is hidden from the package
//!   (`plan/impl/IMP-30-STRATEGY.md:72-83`).
//! - `features` is empty, and so is `required_capabilities` for every policy
//!   but a discovery rule: the canon has no policy-to-capability table, so any
//!   other binding written here would be unverified. A discovery rule is the
//!   one exception because its producer fixes the binding — its detectors read
//!   the completed bars of one timeframe ([`DiscoveryRule::detection_tf`]) — so
//!   it requires `OHLCV.<that timeframe>` and `CAPABILITY_CHECK` refuses a
//!   package that does not declare those bars in `data_contract.required[]`.
//!
//! Reference grammar (compiler convention, not a schema change): a
//! `policy_ref` is `ID` or `ID@VERSION`.
//! `strategies/schema/strategy_package.v1.json:37-41` types a `policy_ref` only
//! as a non-empty string, while `error.rs` requires a reachable
//! `PolicyVersionMissing` diagnostic, so an exact pin has to be expressible. A
//! bare `ID` resolves to the highest registered version and is written into the
//! IR with that exact version: the pin is expanded at compile time, never
//! deferred to runtime.
//!
//! # Discovery rules
//!
//! `discovery.policy_ref` names the rule that creates a package's candidates
//! (`STRATEGY.md:139` 탐색 규칙; S-4b lead decision C14, schema-first). The
//! rule is a plug-in: the Scanner Core runs the rule a package pins and never
//! picks one by strategy id (`plan/impl/IMP-30-STRATEGY.md:271`). What a rule
//! fixes — the structural scope its candidates are identified by, their
//! horizon, the discovery axis, the timeframe its detectors read and the
//! detectors themselves — is [`DiscoveryRule`], one variant per registered
//! `(id, version)`; the IR carries only the pin
//! ([`crate::ir::NormalizedDiscovery::policy_ref`]), and [`DiscoveryRule::of`]
//! turns it back into the rule. [`check_discovery_fit`] refuses a package whose
//! own declarations contradict the rule it pins.
//!
//! A registered discovery policy that no [`DiscoveryRule`] implements resolves
//! but never compiles, like a position or exit policy without a grammar.
//!
//! `SemanticAbiV1` has no discovery axis, so a discovery pin moves the package
//! hash (its `policy:<id>` dependency) and the body digest (`ir_hash`) but not
//! the decision fingerprint — as an exit policy version does
//! ([`crate::fingerprint`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::feature_registry::SemVer;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::scenario::Horizon;
use thiserror::Error;

use crate::error::CompileError;
use crate::ir::{FeatureRequirement, ResolvedPackage};
use crate::policy_params::{ExitPriority, PolicyGrammar, PositionGrammar};
use crate::registry::capability::{CapabilityId, OHLCV_FAMILY};
use crate::resolve::DISCOVERY_REF_PATH;

/// Registry discriminator only; the actual capital policy is domain-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapitalPolicyKind {
    RiskBased,
    TargetWeight,
    FixedNotional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PolicyKind {
    Entry,
    Position,
    Exit,
    Capital(CapitalPolicyKind),
    RiskBudget,
    LossDefinition,
    Tranche,
    AccumulationPlan,
    /// Scenario factory. Added by W2 because `ir::NormalizedScenario::policy_refs`
    /// is typed `Vec<PolicyRef>` (`src/ir.rs:234`), so `scenario.policy_refs[]`
    /// must resolve to a typed reference; `ir.rs` may not be edited, and leaving
    /// those entries as strings would keep an unresolved string reference in the
    /// IR (`plan/impl/IMP-30-STRATEGY.md:274`).
    Scenario,
    /// Discovery rule (`discovery.policy_ref`): which structure × event
    /// creates a candidate (`STRATEGY.md:139`). Implemented by a
    /// [`DiscoveryRule`].
    Discovery,
}

impl PolicyKind {
    /// Stable diagnostic spelling used in `UnresolvedRef`/`PolicyKindMismatch`.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Entry => "ENTRY",
            Self::Position => "POSITION",
            Self::Exit => "EXIT",
            Self::Capital(CapitalPolicyKind::RiskBased) => "CAPITAL_RISK_BASED",
            Self::Capital(CapitalPolicyKind::TargetWeight) => "CAPITAL_TARGET_WEIGHT",
            Self::Capital(CapitalPolicyKind::FixedNotional) => "CAPITAL_FIXED_NOTIONAL",
            Self::RiskBudget => "RISK_BUDGET",
            Self::LossDefinition => "LOSS_DEFINITION",
            Self::Tranche => "TRANCHE",
            Self::AccumulationPlan => "ACCUMULATION_PLAN",
            Self::Scenario => "SCENARIO",
            Self::Discovery => "DISCOVERY",
        }
    }
}

impl core::fmt::Display for PolicyKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Whether the policy is expressible with existing primitives (`A`) or still
/// needs an extension producer before a package using it can run (`B`):
/// `plan/impl/IMP-30-STRATEGY.md:186-215`. Tier is registry metadata; it does
/// not gate resolution, it records what a package depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Tier {
    A,
    B,
}

impl Tier {
    pub const fn code(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
        }
    }
}

impl core::fmt::Display for Tier {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Resolved exact identity, never a version range or a runtime string lookup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRef {
    pub id: String,
    pub version: String,
    pub kind: PolicyKind,
}

impl PolicyRef {
    pub fn new(id: impl Into<String>, version: impl Into<String>, kind: PolicyKind) -> Self {
        Self {
            id: id.into(),
            version: version.into(),
            kind,
        }
    }

    /// `ID@VERSION`; the only spelling used in diagnostics and cycle chains.
    pub fn pin(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    fn key(&self) -> (String, String) {
        (self.id.clone(), self.version.clone())
    }
}

/// A policy's compiler inputs; dependencies make cycle checks possible and
/// defaults are expanded before normalized IR leaves the compiler.
///
/// `grammar` and `defaults` go together: a position or exit policy names its
/// closed parameter grammar and gives a default for every key of it;
/// [`PolicyRegistry::register`] refuses a grammar that does not fit the kind
/// and defaults that do not read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolicySpec {
    pub reference: PolicyRef,
    /// Cycle-detection edges (`depends_on`). Each entry must itself be
    /// registered at that exact version or resolution refuses the package.
    pub dependencies: Vec<PolicyRef>,
    pub defaults: toml::Table,
    pub required_capabilities: Vec<CapabilityId>,
    pub features: Vec<FeatureRequirement>,
    pub tier: Tier,
    /// The closed parameter grammar of a position or exit policy; `None` for
    /// every other kind. A position or exit policy without one resolves but
    /// never compiles: its body could not be read.
    pub grammar: Option<PolicyGrammar>,
}

impl PolicySpec {
    pub fn id(&self) -> &str {
        &self.reference.id
    }

    pub fn version(&self) -> &str {
        &self.reference.version
    }

    pub const fn kind(&self) -> PolicyKind {
        self.reference.kind
    }

    pub fn depends_on(&self) -> &[PolicyRef] {
        &self.dependencies
    }

    fn key(&self) -> (String, String) {
        self.reference.key()
    }
}

/// Registry construction refusals. These are not compiler stage diagnostics:
/// they happen while building the registry, before any source is parsed, so
/// they stay out of `CompileError`'s stage-owned vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PolicyRegistryError {
    #[error("policy {id}@{version} already registered with a different body")]
    DuplicateDefinition { id: String, version: String },
    #[error("policy {id}: version {version:?} is not major.minor.patch")]
    InvalidVersion { id: String, version: String },
    /// The grammar does not fit the policy kind, or the defaults do not read
    /// under it.
    #[error("policy {id}@{version}: {reason}")]
    InvalidGrammar {
        id: String,
        version: String,
        reason: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PolicyRegistry {
    /// Keyed by `(id, version)`. `register` is the only path that preserves the
    /// invariants below; writing here directly bypasses them.
    pub specs: BTreeMap<(String, String), PolicySpec>,
}

impl PolicyRegistry {
    /// The verified policy library. See the module docs for what each entry is
    /// allowed to claim.
    pub fn builtin() -> Self {
        let mut specs = BTreeMap::new();
        for spec in builtin_specs() {
            specs.insert(spec.key(), spec);
        }
        Self { specs }
    }

    /// Adds a policy. Re-registering an identical body is a no-op so that
    /// registration order cannot change the registry
    /// (`plan/impl/IMP-30-STRATEGY.md:267`); the same `(id, version)` with a
    /// different body is refused, and so is a grammar that does not fit the
    /// kind or defaults that do not read under it.
    pub fn register(&mut self, spec: PolicySpec) -> Result<(), PolicyRegistryError> {
        let key = spec.key();
        if SemVer::parse(&key.1).is_err() {
            return Err(PolicyRegistryError::InvalidVersion {
                id: key.0,
                version: key.1,
            });
        }
        if let Err(reason) = crate::policy_params::check_spec_grammar(&spec) {
            return Err(PolicyRegistryError::InvalidGrammar {
                id: key.0,
                version: key.1,
                reason,
            });
        }
        match self.specs.get(&key) {
            Some(existing) if *existing != spec => Err(PolicyRegistryError::DuplicateDefinition {
                id: key.0,
                version: key.1,
            }),
            Some(_) => Ok(()),
            None => {
                self.specs.insert(key, spec);
                Ok(())
            }
        }
    }

    /// Exact `(id, version)` lookup.
    pub fn get(&self, id: &str, version: &str) -> Option<&PolicySpec> {
        self.specs.get(&(id.to_owned(), version.to_owned()))
    }

    /// Highest registered version of `id`, compared numerically rather than
    /// lexically (`1.10.0` is newer than `1.9.0`).
    ///
    /// `register` refuses a version that is not `major.minor.patch`, so every
    /// spec reachable through that path parses. A spec inserted into the public
    /// `specs` map directly can break that invariant; such an entry is not a
    /// resolution candidate, and `latest` reports the highest parseable version
    /// instead, or `None` when there is none.
    pub fn latest(&self, id: &str) -> Option<&PolicySpec> {
        let mut best: Option<(SemVer, &PolicySpec)> = None;
        for ((spec_id, version), spec) in &self.specs {
            if spec_id != id {
                continue;
            }
            let Ok(parsed) = SemVer::parse(version) else {
                continue;
            };
            if best.as_ref().is_none_or(|(seen, _)| parsed > *seen) {
                best = Some((parsed, spec));
            }
        }
        best.map(|(_, spec)| spec)
    }

    /// Whether any version of `id` is registered. Separates "unknown policy"
    /// from "known policy, unknown version" in stage 3 diagnostics.
    pub fn contains_id(&self, id: &str) -> bool {
        self.specs.keys().any(|(spec_id, _)| spec_id == id)
    }
}

/// Structural scope of every [`DiscoveryRule::D1BreakoutDetectorsV1`]
/// candidate (S-4b lead decision C15).
///
/// A constant of the rule rather than a value per detection, so the candidate
/// identity `instrument : strategy@version : scope : horizon : epoch` is one
/// per instrument — the grain the Family and the `STRUCTURE.BREAKOUT` facts
/// are kept at. It is a [`stock_domain::candidate::CandidateId`] part, so it
/// holds neither `:` nor `@`.
pub const D1_BREAKOUT_SCOPE: &str = "D1_BREAKOUT";

/// The discovery rules this build implements, one per registered
/// `(id, version)` of kind [`PolicyKind::Discovery`] (module doc, "Discovery
/// rules").
///
/// A rule's facts are constants of its pinned version: a rule that detects
/// differently is a new version, and a package frozen against the old one keeps
/// the old one (`dependency_versions`, `policy:<id>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryRule {
    /// `D1_BREAKOUT_DETECTORS_V1@1.0.0`: a candidate for a completed D1 close
    /// that one of the two v1 detectors fires on — the 52-week momentum
    /// breakout or the rectangle breakout (`rust/stock-data/src/structure/breakout.rs`
    /// `momentum_52w`, `rectangle`; legacy `stockbot/strategies/engine_registry.py:150,205`).
    D1BreakoutDetectorsV1,
}

impl DiscoveryRule {
    /// Every rule this build implements.
    pub const ALL: [DiscoveryRule; 1] = [DiscoveryRule::D1BreakoutDetectorsV1];

    /// The policy id a package pins in `discovery.policy_ref`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::D1BreakoutDetectorsV1 => "D1_BREAKOUT_DETECTORS_V1",
        }
    }

    /// The one version the rule implements.
    pub const fn version(self) -> &'static str {
        match self {
            Self::D1BreakoutDetectorsV1 => BUILTIN_VERSION,
        }
    }

    /// `ID@VERSION`, the spelling of [`PolicyRef::pin`].
    pub fn pin(self) -> String {
        format!("{}@{}", self.id(), self.version())
    }

    /// The rule `reference` pins: an exact `(id, version)` of kind
    /// [`PolicyKind::Discovery`] this build implements. Another id, another
    /// version or another kind is `None` — never the nearest rule.
    pub fn of(reference: &PolicyRef) -> Option<DiscoveryRule> {
        Self::ALL.into_iter().find(|rule| {
            reference.kind == PolicyKind::Discovery
                && reference.id == rule.id()
                && reference.version == rule.version()
        })
    }

    /// The structural scope every candidate of the rule is identified by.
    pub const fn structural_scope(self) -> &'static str {
        match self {
            Self::D1BreakoutDetectorsV1 => D1_BREAKOUT_SCOPE,
        }
    }

    /// The horizon of the rule's candidates. A candidate takes its signal's
    /// horizon, so a package pinning the rule must declare the same
    /// `scenario.horizon` ([`check_discovery_fit`]).
    ///
    /// `DAYS` for the D1 breakout: the swing breakout's queue lives five
    /// trading days (`STRATEGY.md` §4 TTL).
    pub const fn horizon(self) -> Horizon {
        match self {
            Self::D1BreakoutDetectorsV1 => Horizon::Days,
        }
    }

    /// The discovery axis the rule searches on (`STRATEGY.md:131`): a
    /// breakout detector reads chart structure.
    pub const fn discovery_axis(self) -> DiscoveryAxis {
        match self {
            Self::D1BreakoutDetectorsV1 => DiscoveryAxis::Structural,
        }
    }

    /// The timeframe whose completed bars the detectors read.
    pub const fn detection_tf(self) -> Timeframe {
        match self {
            Self::D1BreakoutDetectorsV1 => Timeframe::D1,
        }
    }

    /// The detectors whose detections create candidates, as the
    /// `STRUCTURE.BREAKOUT` `breakout_detector` codes they publish
    /// (`rust/stock-data/src/structure/breakout.rs` `Detector::code`). A
    /// detection by any other detector is not this rule's.
    pub const fn detectors(self) -> &'static [&'static str] {
        match self {
            Self::D1BreakoutDetectorsV1 => &["MOMENTUM_52W", "RECTANGLE"],
        }
    }

    /// The capability the rule reads: the bars of [`Self::detection_tf`]. The
    /// registered policy requires it, so `CAPABILITY_CHECK` refuses a package
    /// that does not declare it in `data_contract.required[]`.
    pub fn detection_bars(self) -> CapabilityId {
        CapabilityId(format!("{OHLCV_FAMILY}.{}", self.detection_tf().code()))
    }
}

/// `SEMANTIC_INVARIANTS` (stage 6): a package's own declarations against the
/// discovery rule its `discovery.policy_ref` pins.
///
/// A package that pins no discovery policy selects no rule, so there is
/// nothing to fit. Otherwise, in this order:
///
/// | refusal | when |
/// |---|---|
/// | [`CompileError::PolicyParamInvalid`] on `discovery.policy_ref` | the site was not resolved by `RESOLVE_REFS` (a direct call only), or the pin names no rule this build implements — as a position or exit pin without a grammar is refused |
/// | [`CompileError::PolicyIncompatible`], axis `discovery.discovery_axis` | the package declares another axis: the rule *is* its discovery |
/// | [`CompileError::PolicyIncompatible`], axis `discovery.primary_tf / discovery.context_tf` | neither names the rule's detection timeframe, the structure the rule reads |
/// | [`CompileError::PolicyIncompatible`], axis `scenario.horizon` | another horizon: a candidate takes its signal's horizon and a scenario of another horizon is refused when it is attached, so the package would compile and never reach `SCENARIO_READY` |
///
/// The detection bars themselves are a `required[]` declaration through the
/// registered policy's `required_capabilities`, which `CAPABILITY_CHECK`
/// enforces before this stage runs.
pub fn check_discovery_fit(package: &ResolvedPackage) -> Result<(), CompileError> {
    let raw = &package.raw;
    let Some(authored) = raw.discovery.policy_ref.as_deref() else {
        return Ok(());
    };
    let invalid = |constraint: String| CompileError::PolicyParamInvalid {
        section: "discovery".to_owned(),
        key: "policy_ref".to_owned(),
        value: authored.to_owned(),
        constraint,
    };
    let spec = package
        .policies
        .get(DISCOVERY_REF_PATH)
        .ok_or_else(|| invalid("not resolved by RESOLVE_REFS".to_owned()))?;
    let pin = &spec.reference;
    let rule = DiscoveryRule::of(pin).ok_or_else(|| {
        invalid(format!(
            "resolves to {}, which no discovery rule of this build implements",
            pin.pin()
        ))
    })?;
    let incompatible =
        |axis: &str, expected: String, actual: String| CompileError::PolicyIncompatible {
            position: pin.pin(),
            axis: axis.to_owned(),
            expected,
            actual,
        };

    let axis = raw.discovery.discovery_axis;
    if axis != rule.discovery_axis() {
        return Err(incompatible(
            "discovery.discovery_axis",
            rule.discovery_axis().code().to_owned(),
            axis.code().to_owned(),
        ));
    }
    let detection = rule.detection_tf();
    let primary = raw.discovery.primary_tf;
    let context = raw.discovery.context_tf.as_deref().unwrap_or_default();
    if primary != detection && !context.contains(&detection) {
        let named: Vec<&str> = context.iter().map(|tf| tf.code()).collect();
        return Err(incompatible(
            "discovery.primary_tf / discovery.context_tf",
            detection.code().to_owned(),
            format!("{} / [{}]", primary.code(), named.join(", ")),
        ));
    }
    let horizon = raw.scenario.horizon;
    if horizon != rule.horizon() {
        return Err(incompatible(
            "scenario.horizon",
            rule.horizon().code().to_owned(),
            horizon.code().to_owned(),
        ));
    }
    Ok(())
}

/// Every builtin policy carries the same version because the canon names one
/// revision of each rule; `_V1` in an id is the authoring spelling, this is the
/// resolved pin.
pub const BUILTIN_VERSION: &str = "1.0.0";

/// The `STRATEGY.md` §4-1 invalidation model's scenario factory: the entry
/// trigger, the invalidation line `X` (the playbook's structure — for a
/// breakout, the base zone's low) and the hard stop `H = X − cushion`
/// (`stock_strategy::lifecycle::swing_v2`). Pinned only beside
/// `SWING_PM_V3` (`policy_params`, "Compatibility").
pub const X_MODEL_SCENARIO_FACTORY: &str = "SWING_SCENARIO_FACTORY_V2";

/// The §4-1 ladder (`stock_strategy::swing_ladder::plan_invalidation_ladder`):
/// the starter, the main entry and up to two legs strictly between `X` and the
/// anchor, every tranche sized at the planned average assuming all fill
/// (`Σ qᵢ (pᵢ − H) ≤ 1R`); no placeable leg = one 1R entry.
pub const X_MODEL_TRANCHE: &str = "SWING_INVALIDATION_LADDER_V1";

/// The §4-1 loss definition: 1R is lost at the hard stop `H`, measured from the
/// planned average of every tranche (`planned avg − H`).
pub const X_MODEL_LOSS_DEFINITION: &str = "INVALIDATION_HARD_STOP_V1";

fn leaf(id: &str, kind: PolicyKind, tier: Tier) -> PolicySpec {
    PolicySpec {
        reference: PolicyRef::new(id, BUILTIN_VERSION, kind),
        dependencies: Vec::new(),
        defaults: toml::Table::new(),
        required_capabilities: Vec::new(),
        features: Vec::new(),
        tier,
        grammar: None,
    }
}

/// A discovery policy: its rule's detection bars are its one required
/// capability (module doc).
fn discovery(rule: DiscoveryRule, tier: Tier) -> PolicySpec {
    PolicySpec {
        required_capabilities: vec![rule.detection_bars()],
        ..leaf(rule.id(), PolicyKind::Discovery, tier)
    }
}

/// A position or exit policy: its grammar and a default for every key.
fn governed(
    id: &str,
    tier: Tier,
    grammar: PolicyGrammar,
    defaults: Vec<(&str, toml::Value)>,
) -> PolicySpec {
    PolicySpec {
        defaults: defaults
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
        grammar: Some(grammar),
        ..leaf(id, grammar.kind(), tier)
    }
}

fn float(value: f64) -> toml::Value {
    toml::Value::Float(value)
}

fn integer(value: i64) -> toml::Value {
    toml::Value::Integer(value)
}

fn text(value: &str) -> toml::Value {
    toml::Value::String(value.to_owned())
}

fn codes(values: &[&str]) -> toml::Value {
    toml::Value::Array(values.iter().map(|value| text(value)).collect())
}

/// `SWING_PM_V1@1.0.0`: the `STRATEGY.md` §7-1 grid, one entry per key of
/// [`PositionGrammar::Swing`]. Where §7-1 names no number the value is the
/// Python baseline that `stock-position` `StrategyParams::canonical()` ports.
fn swing_pm_v1_defaults() -> Vec<(&'static str, toml::Value)> {
    vec![
        // §7-1 TP1 "+1.0R 에서 40% 익절".
        ("tp1_r", float(1.0)),
        ("tp1_fraction", float(0.4)),
        // §7-1 TP2 "+2.0R 에서 잔여 50% 익절".
        ("tp2_r", float(2.0)),
        ("tp2_fraction", float(0.5)),
        // §7-1 트레일 "max(고정 1.0R, 고점 − 3.0 × ATR, …)".
        ("trail_r", float(1.0)),
        ("chandelier_atr", float(3.0)),
        // §7-1 stop 불변식 "올릴 수만 있다".
        ("stop_rule", text("RAISE_ONLY")),
        // §7-1 본절 arm 2순위 "MFE ≥ 0.75R".
        ("breakeven_fallback_mfe_r", float(0.75)),
        // §7-1 time-stop "5봉 정체".
        ("time_stop_stall_bars", integer(5)),
        // §7-1 보유 상한 "SWING 최대 60거래일".
        ("holding_limit_trading_days", integer(60)),
        // §7-1 giveback "MFE ≥ 1.0R 후 40% 반납".
        ("giveback_arm_r", float(1.0)),
        ("giveback_frac", float(0.4)),
        // §7-1 트레일 "MFE ≥ 0.5R arm".
        ("structure_arm_r", float(0.5)),
        // Python conviction_modulate.structure_lo_raise_candidate stop_below_frac.
        ("structure_stop_below", float(0.001)),
        // §7-1 본절 "raise_only(current, entry)": the lock is the entry itself.
        ("breakeven_lock_r", float(0.0)),
        // §7-1 트레일 "확정 스윙 저 − 0.3 ATR".
        ("runner_structure_buffer_atr_mult", float(0.3)),
        // Python dynamic_manage reverse_signal_min_mfe_r and min_axes.
        ("reverse_signal_min_mfe_r", float(0.5)),
        ("reverse_signal_min_axes", integer(2)),
        // §7-1 time-stop "MFE < 0.5R".
        ("time_stop_min_mfe_r", float(0.5)),
        // Python ManageParams.trail_defer_danger_r and tp1_anchor.
        ("trail_defer_danger_r", float(0.35)),
        ("tp1_anchor", text("r_multiple")),
    ]
}

/// `SWING_PM_V2@1.0.0`: every `SWING_PM_V1` default, then the eight keys of
/// `STRATEGY.md` §4-1 J (pyramiding — the §7-1 불타기 literals, so a package
/// that omits them manages exactly as `SWING_PM_V1` did) and K (focus and ①;
/// the §4-1 initial values, each `[U]`).
fn swing_pm_v2_defaults() -> Vec<(&'static str, toml::Value)> {
    let mut defaults = swing_pm_v1_defaults();
    defaults.extend([
        // §4-1 J / §7-1 불타기 "MFE ≥ 1.0R arm".
        ("pyramid_arm_mfe_r", float(1.0)),
        // §4-1 J / §7-1 "최대 3회" — the reducer's ceiling.
        ("pyramid_max_adds", integer(3)),
        // §4-1 J / §7-1 "직전 leg × 0.5 축소".
        ("pyramid_size_ratio", float(0.5)),
        // §4-1 J / §7-1 "conviction ≥ 1.2 게이트".
        ("pyramid_conviction_min", float(1.2)),
        // §4-1 K "근접폭 … 초기값 0.3 ATR [U]".
        ("focus_band_atr", float(0.3)),
        // §4-1 K "① … 현행 M15 종가 3개 ∧ RVOL ≥ 1.5 를 초기값으로 [U]".
        ("anticipatory_observation_tf", text("M15")),
        ("anticipatory_confirm_bars", integer(3)),
        ("anticipatory_rvol_min", float(1.5)),
    ]);
    defaults
}

/// `SWING_PM_V3@1.0.0`: every `SWING_PM_V2` default, then the five keys of the
/// `STRATEGY.md` §4-1 invalidation model, each a pre-registered `[U]` value.
fn swing_pm_v3_defaults() -> Vec<(&'static str, toml::Value)> {
    let mut defaults = swing_pm_v2_defaults();
    defaults.extend([
        // §4-1 H "쿠션 … 초기값 0.5 ATR [U]".
        ("hard_stop_cushion_atr", float(0.5)),
        // §4-1 확인 이탈 "기본 D1 종가 1개 [U]".
        ("invalidation_confirm_tf", text("D1")),
        ("invalidation_confirm_bars", integer(1)),
        // §4-1 "확인 버퍼 bp [U]": the §7-1 ③ 종가확정 buffer the X
        // confirmation replaces, 0.5 % (`CloseConfirmParams.break_buffer_pct`).
        ("invalidation_confirm_buffer_bps", integer(50)),
        // §4-1 STOP_TOO_WIDE "상한은 패키지 선언 … 초기값은 현행 8% 유지".
        ("stop_width_cap_pct", float(8.0)),
    ]);
    defaults
}

/// `SWING_PM_V4@1.0.0`: `STRATEGY.md` §7 (owner 2026-10-06) — the
/// `SWING_PM_V3` keys that still mean something, then the structural ladder's
/// (module doc of `policy_params`, [`PositionGrammar::SwingLadder`]). Every
/// ladder value is a pre-registered `[U]`, measured in the management
/// simulation (`scripts/research/acc_management_sim.py`) and re-measured in
/// Shadow.
fn swing_pm_v4_defaults() -> Vec<(&'static str, toml::Value)> {
    vec![
        ("stop_rule", text("RAISE_ONLY")),
        // §7-1c ③.42 역신호 (kept): Python reverse_signal_min_mfe_r and min_axes.
        ("reverse_signal_min_mfe_r", float(0.5)),
        ("reverse_signal_min_axes", integer(2)),
        // §7-1b "직전 leg × 0.5", "≤ 3회".
        ("pyramid_max_adds", integer(3)),
        ("pyramid_size_ratio", float(0.5)),
        // §4-1 K, as SWING_PM_V2.
        ("focus_band_atr", float(0.3)),
        ("anticipatory_observation_tf", text("M15")),
        ("anticipatory_confirm_bars", integer(3)),
        ("anticipatory_rvol_min", float(1.5)),
        // §4-1 X·H, as SWING_PM_V3.
        ("hard_stop_cushion_atr", float(0.5)),
        ("invalidation_confirm_tf", text("D1")),
        ("invalidation_confirm_bars", integer(1)),
        ("invalidation_confirm_buffer_bps", integer(50)),
        ("stop_width_cap_pct", float(8.0)),
        // §7-1 용어 "확정 저점 = 앞 2봉·뒤 2봉".
        ("ladder_pivot_bars", integer(2)),
        // §7-1 단계 2 "HL − 0.3 × ATR14".
        ("ladder_cushion_atr", float(0.3)),
        // §7-1 단계 1 "H1 확정 저점 … 본절까지만".
        ("ladder_intraday_tf", text("H1")),
        // §7-1 단계 1′ "MFE ≥ 1.5R".
        ("ladder_breakeven_fallback_mfe_r", float(1.5)),
        // §7-1 "평단 + 왕복비용": KR round trip about 0.3 % (§10).
        ("ladder_breakeven_cost_bps", integer(30)),
        // §7-1b ⑤ "종가 ≤ EMA20 + 3 ATR".
        ("pyramid_overheat_atr", float(3.0)),
    ]
}

/// `ACC_PM_V1@1.0.0`: the `STRATEGY.md` §7-2 sentences, one entry per key of
/// [`PositionGrammar::Accumulate`].
fn acc_pm_v1_defaults() -> Vec<(&'static str, toml::Value)> {
    vec![
        // §7-2 "종목별 하드 스탑 없음".
        ("stop_rule", text("NONE")),
        // §7-2 next_review_at "90일" — calendar days.
        ("review_days", integer(90)),
        // §7-2 hard_review_at "12개월".
        ("hard_review_months", integer(12)),
        // §7-2 수익 중 트림 "평가익 성장분 15% 초과 시만 10% 로".
        ("trim_growth_threshold_pct", integer(15)),
        ("trim_to_pct", integer(10)),
        // §7-2 매도 하드 차단 입력 "포폴 내 수익률 순위·평단 대비".
        (
            "forbidden_sell_inputs",
            codes(&["PORTFOLIO_RANK", "AVG_PRICE"]),
        ),
        // §7-2 트랜치 이연 "이연분을 자동 합산 매수하지 않고 … 다시 계산".
        ("deferred_tranche_catchup", text("NONE_REPLAN")),
    ]
}

/// An exit policy's one default: its canonical order.
fn order_default(grammar: ExitPriority) -> Vec<(&'static str, toml::Value)> {
    let order: Vec<&str> = grammar.order().iter().map(|rung| rung.code()).collect();
    vec![("priority_order", codes(&order))]
}

/// The builtin library in declaration order. Each entry names the canonical
/// sentence that defines the rule and the current Python site that implements
/// it; a policy whose implementation is still missing is Tier B.
fn builtin_specs() -> Vec<PolicySpec> {
    vec![
        // D1 breakout discovery: a candidate for a completed D1 close one of the
        // two v1 detectors fires on, the 52-week momentum breakout or the
        // rectangle breakout. Scope D1_BREAKOUT, horizon DAYS, axis STRUCTURAL,
        // requires OHLCV.D1 (DiscoveryRule::D1BreakoutDetectorsV1).
        //   canon:  STRATEGY.md:139 (탐색 규칙) - STRATEGY.md:131 (Discovery 3축)
        //   python: stockbot/strategies/engine_registry.py:150 rectangle_breakout_engine,
        //           :205 momentum_breakout_engine (detect_rectangle_breakout, detect_52w_breakout)
        //   rust:   rust/stock-data/src/structure/breakout.rs rectangle, momentum_52w
        //   tier A (S-4b lead decision C14).
        discovery(DiscoveryRule::D1BreakoutDetectorsV1, Tier::A),
        // SWING scenario factory: a swing setup's six coordinate axes come from
        // the playbook's own structure.
        //   canon:  STRATEGY.md:187 (coordinate axes) - STRATEGY.md:189 (stop ownership)
        //   python: stockbot/scenario/trade_plan.py:378 playbook_coordinate_rules
        //   tier A: declared and implemented today.
        leaf("SWING_SCENARIO_FACTORY_V1", PolicyKind::Scenario, Tier::A),
        // ACCUMULATE scenario factory: ExitThesis with a 90-day review horizon.
        //   canon:  STRATEGY.md:276 (next_review_at 90d / hard_review_at 12m)
        //   python: stockbot/shared/contracts/portfolio_ledger.py:517 class ExitThesis
        //   tier B: STRATEGY.md:276 records that only the fields exist and the
        //   review schedule is unbuilt (STR-10), so a producer is still needed.
        leaf("ACC_SCENARIO_FACTORY_V1", PolicyKind::Scenario, Tier::B),
        // §4-1 invalidation-model scenario factory: X = the playbook's
        // invalidation structure (S04: the base zone's low, no ATR-only X),
        // H = X − the package's cushion.
        //   canon:  STRATEGY.md §4-1 (무효화선 X · 하드 손절 H · 플레이북별 X 표)
        //   rust:   stock_strategy::lifecycle::swing_v2
        //   tier A (PLAN STR-27).
        leaf(X_MODEL_SCENARIO_FACTORY, PolicyKind::Scenario, Tier::A),
        // Risk budget: 0.5 % of NAV per position before grade multipliers.
        //   canon:  STRATEGY.md:230 (per-name risk 1R = 0.5 % NAV)
        //   python: stockbot/shared/quant/risk_sizer.py:122 risk_per_trade_pct = 0.5
        //   tier A.
        leaf("NAV_RISK_0P5PCT_V1", PolicyKind::RiskBudget, Tier::A),
        // Loss definition: structural stop minus a 0.4 ATR buffer.
        //   canon:  STRATEGY.md:236 (structure stop minus 0.4 ATR)
        //   python: stockbot/shared/quant/risk_sizer.py:71 DEFAULT_STOP_BUFFER_ATR = 0.4
        //   tier A. The 0.4 (sizer) vs 0.5 (position manager) divergence is
        //   owned by MEA-12 at STRATEGY.md:236 and is not resolved here.
        leaf(
            "STRUCTURAL_INVALIDATION_V1",
            PolicyKind::LossDefinition,
            Tier::A,
        ),
        // Swing tranche ladder: at most three legs, total risk fixed at 1R.
        //   canon:  STRATEGY.md:216 (MAX_TRANCHES=3, total 1R invariant)
        //   python: stockbot/entry/tranche_plan.py:70 MAX_TRANCHES = 3
        //   tier A.
        leaf("SWING_3_TRANCHE_V1", PolicyKind::Tranche, Tier::A),
        // Swing starter and ladder: a starter of one third of the 1R-sized
        // shares now, the main entry at the trigger on what the starter left
        // of 1R, and at most two planned legs below on support (descending
        // price, non-increasing size, one plan stop, total 1R).
        //   canon:  STRATEGY.md §5-2 (스타터 + 사다리) - §6 (2·3차 예약금 CONDITIONAL_CLAIM)
        //   python: stockbot/entry/loose_entry.py:111 decide_loose_entry, :252
        //           build_loose_tranche_plan; stockbot/scenario/trade_plan.py:1200
        //           place_dynamic_ladder
        //   rust:   stock_strategy::swing_ladder (kernel), stock-host composition/plan.rs (planner)
        //   tier A.
        leaf("SWING_STARTER_LADDER_V1", PolicyKind::Tranche, Tier::A),
        // §4-1 사다리 대역: legs strictly between X and the anchor, the plan
        // sized at the planned average of every tranche, no leg = one 1R entry,
        // unfilled DAY legs re-armed, the legs kept after the main entry.
        //   canon:  STRATEGY.md §4-1 (사다리 대역) - §5-2
        //   rust:   stock_strategy::swing_ladder::plan_invalidation_ladder,
        //           stock-host composition/plan.rs, manage.rs
        //   tier A (PLAN STR-27).
        leaf(X_MODEL_TRANCHE, PolicyKind::Tranche, Tier::A),
        // §4-1 1R = planned average − H.
        //   canon:  STRATEGY.md §4-1 (H "사이징 분모(1R) = 계획 평단 − H")
        //   tier A (PLAN STR-27).
        leaf(X_MODEL_LOSS_DEFINITION, PolicyKind::LossDefinition, Tier::A),
        // Accumulation plan: target amount split into twelve equal tranches.
        //   canon:  STRATEGY.md:280 (12 tranches = target / 12, equal) - STRATEGY.md:279
        //   python: stockbot/portfolio/core_rebalance.py:159 TRANCHE_DAYS = 12
        //   tier B: STRATEGY.md:280 records that core_rebalance is a separate
        //   path that never passes the multiplier chain (STR-14), and the
        //   current split is per remaining proposal, not the canonical equal
        //   split.
        leaf("EQUAL_12_TRANCHE_V1", PolicyKind::AccumulationPlan, Tier::B),
        // Swing position management: raise-only stop, TP1/TP2, trail, holding
        // limit. Grammar PositionGrammar::Swing, defaults swing_pm_v1_defaults.
        //   canon:  STRATEGY.md:253 (stop invariant raise_only) - STRATEGY.md:260 (holding limit)
        //   python: stockbot/position/position_manager.py:128 class PositionManager
        //   tier A.
        governed(
            "SWING_PM_V1",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::Swing),
            swing_pm_v1_defaults(),
        ),
        // Swing position management with the §4-1 package keys: SWING_PM_V1's
        // grid, ⑥.5 pyramiding values and the focus watch / ① unit declared by
        // the package (owner decisions J and K, 2026-10-04). A new id, not a new
        // version of SWING_PM_V1: a bare `SWING_PM_V1` resolves to its highest
        // version, so republishing it would move every package already pinned
        // to it. Grammar PositionGrammar::SwingV2, defaults swing_pm_v2_defaults.
        //   canon:  STRATEGY.md §4-1 (J 피라미딩 파라미터 · K 집중관찰 구간)
        //   rust:   stock-host composition/manage.rs (Grid::Swing + Focus)
        //   tier A.
        governed(
            "SWING_PM_V2",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::SwingV2),
            swing_pm_v2_defaults(),
        ),
        // Swing position management with the §4-1 invalidation model: SWING_PM_V2
        // plus the hard-stop cushion, the X close confirmation and the
        // STOP_TOO_WIDE cap (owner decisions A and N, 2026-10-04). A new id for
        // the same reason as SWING_PM_V2. Grammar PositionGrammar::SwingV3,
        // defaults swing_pm_v3_defaults.
        //   canon:  STRATEGY.md §4-1
        //   rust:   stock-host composition/manage.rs (X confirmation, EXIT_BY_AVG)
        //   tier A (PLAN STR-27).
        governed(
            "SWING_PM_V3",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::SwingV3),
            swing_pm_v3_defaults(),
        ),
        // Swing position management without holding time or take-profit
        // (owner 2026-10-06): the §4-1 model, the structural stop ladder and
        // structural pyramiding. A new id for the same reason as SWING_PM_V2.
        // Grammar PositionGrammar::SwingLadder, defaults swing_pm_v4_defaults.
        //   canon:  STRATEGY.md §7 (7-1 손절선 사다리 · 7-1b 불타기 · 7-1d 폐지)
        //   rust:   stock-position policies::ladder, stock-host composition/manage.rs
        //   tier A (PLAN STR-28).
        governed(
            "SWING_PM_V4",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::SwingLadder),
            swing_pm_v4_defaults(),
        ),
        // ACCUMULATE position management: no per-name hard stop, trim only above
        // the growth threshold, forbidden sell inputs. Grammar
        // PositionGrammar::Accumulate, defaults acc_pm_v1_defaults.
        //   canon:  STRATEGY.md:282 (trim only when unrealised growth > 15 %) - STRATEGY.md:276
        //   python: stockbot/portfolio/core_rebalance.py:1400 TRIM_TO_HALF
        //   tier B: the review schedule this policy depends on is unbuilt
        //   (STRATEGY.md:276, STR-10).
        governed(
            "ACC_PM_V1",
            Tier::B,
            PolicyGrammar::Position(PositionGrammar::Accumulate),
            acc_pm_v1_defaults(),
        ),
        // Swing exit: structure first, then the declared branch priority.
        // Grammar ExitPriority::StructureFirst.
        //   canon:  STRATEGY.md:248 (branch priority (1) EXITED .. (8) time-stop)
        //   python: stockbot/position/position_manager.py:128 class PositionManager
        //   tier A.
        governed(
            "STRUCTURE_FIRST_V1",
            Tier::A,
            PolicyGrammar::Exit(ExitPriority::StructureFirst),
            order_default(ExitPriority::StructureFirst),
        ),
        // Swing exit without holding-time and take-profit rungs (owner
        // 2026-10-06). Grammar ExitPriority::StructureLadder.
        //   canon:  STRATEGY.md §7-1d (분기 우선순위)
        //   tier A (PLAN STR-28).
        governed(
            "STRUCTURE_LADDER_V1",
            Tier::A,
            PolicyGrammar::Exit(ExitPriority::StructureLadder),
            order_default(ExitPriority::StructureLadder),
        ),
        // ACCUMULATE exit: thesis break, planned target, review expiry, hard
        // twelve-month re-examination. Grammar ExitPriority::Accumulate.
        //   canon:  STRATEGY.md:277 (exit reasons (1)-(4))
        //   python: stockbot/portfolio/core_rebalance.py:1564 _execute_exit_theses
        //   tier B: reasons (3) and (4) depend on the unbuilt review schedule
        //   (STRATEGY.md:276, STR-10).
        governed(
            "ACC_EXIT_V1",
            Tier::B,
            PolicyGrammar::Exit(ExitPriority::Accumulate),
            order_default(ExitPriority::Accumulate),
        ),
    ]
}

/// Free-function form kept for the pass interface fixed by W0.
pub fn builtin() -> PolicyRegistry {
    PolicyRegistry::builtin()
}
