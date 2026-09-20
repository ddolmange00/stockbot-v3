//! Compiler pass boundaries. Raw fields mirror `strategy_package.v1.json`;
//! normalized fields have explicit values, never deferred runtime defaults.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::feature_registry::{FeatureId, FeatureRegistry, SemVer, Unit};
use stock_domain::abi::SemanticAbiV1;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::family::Family;
use stock_domain::feature::FeatureValueKind;
use stock_domain::package::PackageManifest;
use stock_domain::scenario::{Horizon, InvalidationKind};

use crate::registry::capability::{CapabilityId, CapabilityRegistry};
use crate::registry::policy::{PolicyRef, PolicyRegistry, PolicySpec};

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedSource {
    pub raw: String,
    pub canonical: String,
    /// SHA-256 of the raw UTF-8 source bytes, not the semantic package hash.
    pub source_hash: String,
    pub table: toml::Table,
}

/// Schema-shaped authoring data; optional values remain unexpanded here.
/// Serde shape checking alone does not enforce every schema constraint. W1's
/// schema pass owns non-empty strings, bounds, uniqueness and minimum lengths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPackage {
    pub identity: RawIdentity,
    pub data_contract: RawDataContract,
    pub discovery: RawDiscovery,
    pub scenario: RawScenario,
    pub entry: RawEntry,
    pub capital_policy: RawCapitalPolicy,
    pub position_policy: OpenSection,
    pub exit_policy: OpenSection,
    pub execution_requirements: OpenSection,
    pub validation_contract: OpenSection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawIdentity {
    pub strategy_id: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawDataContract {
    pub required: Vec<RawCapabilityRequirement>,
    pub optional: Option<Vec<RawCapabilityRequirement>>,
    pub forbidden: Option<Vec<String>>,
    pub unknown_policy: RawUnknownPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawUnknownPolicy {
    pub on_required_missing: String,
    pub on_optional_missing: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawCapabilityRequirement {
    pub capability: String,
    pub timeframe: Option<Timeframe>,
    pub warmup_bars: Option<u32>,
    pub max_staleness_ms: Option<u64>,
    pub authority: Option<DataAuthority>,
    pub trigger: Option<DataTrigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawDiscovery {
    pub discovery_axis: DiscoveryAxis,
    pub primary_tf: Timeframe,
    pub context_tf: Option<Vec<Timeframe>>,
    pub trigger_tf: Option<Vec<Timeframe>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawScenario {
    pub horizon: Horizon,
    pub coordinates: RawCoordinates,
    pub entry_opportunities: Option<Vec<String>>,
    pub invalidation: Vec<RawInvalidation>,
    pub policy_refs: Option<Vec<String>>,
    pub policy_version: String,
}

/// Coordinate expressions, not runtime prices. Required strings preserve the
/// explicit TOML NONE sentinel until expansion maps it to JSON null.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawCoordinates {
    pub entry: String,
    pub stop: String,
    pub target: String,
    pub wait_label: String,
    pub expiry: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawInvalidation {
    pub kind: InvalidationKind,
    pub spec: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawEntry {
    pub can_arm: String,
    pub can_trigger: String,
    pub invalidate: Option<String>,
    pub trigger_tf: Option<Timeframe>,
    pub eligible_families: Option<Vec<Family>>,
}

/// Schema wire shape only. This is not a second domain capital policy:
/// optional authoring refs must be resolved before constructing CapitalPolicy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum RawCapitalPolicy {
    #[serde(rename = "RISK_BASED")]
    RiskBased {
        risk_budget_policy_ref: String,
        tranche_policy_ref: Option<String>,
        loss_definition_ref: String,
    },
    #[serde(rename = "TARGET_WEIGHT")]
    TargetWeight {
        target_weight_bps: u32,
        accumulation_plan_ref: Option<String>,
    },
    #[serde(rename = "FIXED_NOTIONAL")]
    FixedNotional { notional_policy_ref: String },
}

/// Opaque passthrough for the four open sections (lead map §2-d).
/// Schema validation requires a non-empty version plus at least one body key.
/// Preserve all body keys in canonical source/hash; only declared policy-ref
/// keys may be resolved. Runtime interpretation is forbidden until S8 D closes
/// the grammar. Flatten keeps the TOML/JSON section shape unchanged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenSection {
    pub version: String,
    #[serde(flatten)]
    pub body: toml::Table,
}

/// Registry-resolved policies keyed by source field path (including array
/// indices). The raw package remains available for capability/type/invariant
/// diagnostics; expansion removes unresolved refs from the executable fields.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPackage {
    pub raw: RawPackage,
    pub policies: BTreeMap<String, PolicySpec>,
}

/// A policy-declared feature input; the stock-data registry owns its definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureRequirement {
    pub id: FeatureId,
    pub version: SemVer,
    pub kind: FeatureValueKind,
    pub unit: Unit,
    pub timeframe: Timeframe,
    pub available_bars: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedCapabilityRequirement {
    pub capability: CapabilityId,
    /// None explicitly means non-bar data, never "infer a timeframe later".
    pub timeframe: Option<Timeframe>,
    pub warmup_bars: u32,
    pub max_staleness_ms: u64,
    pub authority: DataAuthority,
    pub trigger: DataTrigger,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedDataContract {
    pub required: Vec<NormalizedCapabilityRequirement>,
    pub optional: Vec<NormalizedCapabilityRequirement>,
    pub forbidden: Vec<CapabilityId>,
    pub unknown_policy: NormalizedUnknownPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedUnknownPolicy {
    pub on_required_missing: String,
    /// Expansion must select an explicit action or reject ambiguity.
    pub on_optional_missing: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedDiscovery {
    pub discovery_axis: DiscoveryAxis,
    pub primary_tf: Timeframe,
    pub context_tf: Vec<Timeframe>,
    pub trigger_tf: Vec<Timeframe>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedCoordinates {
    pub entry: String,
    /// None is an explicitly absent price stop (JSON null), never a default.
    pub stop: Option<String>,
    /// None is an explicitly absent target (JSON null), never a default.
    pub target: Option<String>,
    pub wait_label: String,
    pub expiry: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedScenario {
    pub horizon: Horizon,
    pub coordinates: NormalizedCoordinates,
    pub entry_opportunities: Vec<String>,
    pub invalidation: Vec<RawInvalidation>,
    pub policy_refs: Vec<PolicyRef>,
    pub policy_version: String,
}

/// Explicit absence of a guard, not an unevaluated authoring default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvalidationGuard {
    Absent,
    Expression(String),
}

/// Distinguishes an undeclared family gate from a declared empty set (invalid).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FamilyGate {
    NotDeclared,
    Allow(Vec<Family>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedEntry {
    /// Guard expressions are not implicit policy-library identifiers.
    pub can_arm: String,
    pub can_trigger: String,
    pub invalidate: InvalidationGuard,
    pub trigger_tf: Timeframe,
    pub eligible_families: FamilyGate,
}

/// Fully expanded compiler output. PolicyRef always carries id + exact version.
/// The domain CapitalPolicy's string slots identify entries in policy_refs;
/// every such entry must exist and carry an exact pin before freeze succeeds.
/// Opaque open bodies and canonical_source are audit data, never runtime lookup
/// sources. Their declared policy references are pinned in policy_refs too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedStrategyIr {
    pub identity: RawIdentity,
    pub data_contract: NormalizedDataContract,
    pub discovery: NormalizedDiscovery,
    pub scenario: NormalizedScenario,
    pub entry: NormalizedEntry,
    pub capital_policy: CapitalPolicy,
    pub position_policy: OpenSection,
    pub exit_policy: OpenSection,
    pub execution_requirements: OpenSection,
    pub validation_contract: OpenSection,
    pub policy_refs: BTreeMap<String, PolicyRef>,
    pub features: Vec<FeatureRequirement>,
    pub canonical_source: String,
    /// Raw-byte provenance; kept distinct from canonical package identity.
    pub source_hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrozenPackage {
    pub ir: NormalizedStrategyIr,
    pub dependency_versions: BTreeMap<String, String>,
    pub feature_revision: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledPackage {
    pub frozen: FrozenPackage,
    pub fingerprint: String,
    pub abi: SemanticAbiV1,
    pub package_hash: String,
    pub manifest: PackageManifest,
}

/// All external inputs are borrowed. Time is supplied by the caller.
#[derive(Clone, Copy, Debug)]
pub struct CompileContext<'a> {
    pub policies: &'a PolicyRegistry,
    pub capabilities: &'a CapabilityRegistry,
    pub features: &'a FeatureRegistry,
    pub compiler_version: &'a str,
    pub engine_version: &'a str,
    pub created_at_ns: i64,
}

/// Research evidence status does not grant runtime activation authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResearchState {
    Compiled,
    Validated,
    ShadowActive,
    Promotable,
}

/// Runtime activation status, separate from research evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuntimeState {
    Active,
    NoNew,
    Retired,
}
