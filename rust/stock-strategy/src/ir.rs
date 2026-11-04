//! Compiler pass boundaries. Raw fields mirror `strategy_package.v1.json`;
//! normalized fields have explicit values, never deferred runtime defaults.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use stock_data::error::KernelError;
use stock_data::feature_registry::{FeatureId, FeatureRegistry, SemVer, Unit, builtin_registry};
use stock_domain::abi::SemanticAbiV1;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::family::Family;
use stock_domain::feature::FeatureValueKind;
use stock_domain::package::PackageManifest;
use stock_domain::scenario::{Horizon, InvalidationKind};

use crate::policy_params::EntryHold;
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
    /// The discovery policy (`ID` or `ID@VERSION`) whose rule creates the
    /// package's candidates, as authored; stage 3 pins it
    /// ([`crate::registry::policy::DiscoveryRule`]).
    pub policy_ref: Option<String>,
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
    /// The playbook score tables (`ID` or `ID@VERSION`, FIX-1025 C6), as authored; stage 3 pins
    /// it. Absent = the frozen `V1` tables (`crate::playbook::score::ScoreTables`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score_policy_ref: Option<String>,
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
    /// OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"; measured
    /// 11-04): the markets (`KR` `US`) a held lot's close-confirmed `X` break is judged in — on the
    /// `invalidation_line_close_break` row alone. Absent = every market (the versions published
    /// before the rule keep their hash: omitted from the projection, no bytes on the wire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markets: Option<Vec<String>>,
    /// OVERHAUL-1103 O-27 (lead 11-04 11:4x — measured pairs only, `inval1104b`): the setups the
    /// `markets` scope binds; a lot of any other setup of the package is judged in every market.
    /// Absent = the scope binds every setup. Only beside `markets`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markets_setups: Option<Vec<String>>,
}

impl RawInvalidation {
    /// Whether this row is judged on a lot of `market` (its code) whose setup is `setup` (`None` =
    /// not known): no market scope = every market; a market outside the scope is judged unless the
    /// scope binds the lot's setup (`markets_setups` absent = every setup; a lot whose setup is not
    /// known is then judged — it keeps the close break).
    pub fn applies_to(&self, market: &str, setup: Option<&str>) -> bool {
        let Some(markets) = self.markets.as_ref() else {
            return true;
        };
        if markets.iter().any(|held| held == market) {
            return true;
        }
        match (self.markets_setups.as_ref(), setup) {
            (None, _) => false,
            (Some(setups), Some(setup)) => !setups.iter().any(|held| held == setup),
            (Some(_), None) => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawEntry {
    pub can_arm: String,
    pub can_trigger: String,
    pub invalidate: Option<String>,
    pub trigger_tf: Option<Timeframe>,
    pub eligible_families: Option<Vec<Family>>,
    /// STR-32 WP2: the price conditions' timeframe (absent = `trigger_tf`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_tf: Option<Timeframe>,
    /// STR-32 WP2: the confirmation kernels' timeframe (absent = none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_tf: Option<Timeframe>,
    /// FLOW-1018 §1-9: the T4 entry hold on every T4 pair of the package (absent = none; a
    /// `SWING_PM_V5` profile may hold its own pairs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t4_hold: Option<EntryHold>,
    /// FLOW-1018 §1-9: the hold's approach zone above `E`, in D1 ATR, as ppm (declared with
    /// `t4_hold`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t4_hold_zone_atr_ppm: Option<u32>,
    /// FIX-1021 §2-3: the acceleration re-price of leg 1 (`accel_*`, declared together).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accel: Option<EntryAccel>,
    /// 정민님 2026-10-28: the stock grades a new entry is admitted at (`S` `A` `B` `C`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_grades: Option<Vec<String>>,
    /// OVERHAUL-1103 O-18 (정민님 2026-11-03): the markets whose new D3 entries read the D3 filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d3_filter_markets: Option<Vec<String>>,
}

/// FIX-1021 §2-3 (정민님 2026-10-21 "하락 가속화 되는 중인 거 같다 싶으면 좀 더 좋은 자리로"): a
/// fall over `drop_atr` ATR within the last `window_s` seconds, on turnover at least `turnover_x`
/// times the same time of day's average, re-prices the unfilled leg 1 to the next structure under
/// `E` (`stock-host` `composition/entry_accel.rs`). Every value `[U]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryAccel {
    /// `accel_drop_atr`: the fall, in D1 ATR, as ppm (`0 < v <= 10`).
    pub drop_atr_ppm: u32,
    /// `accel_window_s`: the window, seconds (`1..=3600`).
    pub window_s: u32,
    /// `accel_turnover_x`: the window's turnover over the same time of day's average, as ppm
    /// (`0 < v <= 100`).
    pub turnover_x_ppm: u32,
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

/// One of the four sections the schema leaves open (lead map §2-d). Schema
/// validation requires a non-empty version plus at least one body key; every
/// authored key is kept verbatim.
///
/// Two of the four are closed: `position_policy` and `exit_policy` bodies obey
/// the grammar their pinned policy definition carries, checked at
/// `SEMANTIC_INVARIANTS`; in the normalized IR they hold every key of it
/// (`EXPAND_DEFAULTS`) and are read only through
/// [`crate::policy_params::position_policy_params`] and
/// [`crate::policy_params::exit_policy_priority`] — never by looking keys up
/// here. `execution_requirements` and `validation_contract` are still opaque:
/// no runtime interpretation. Flatten keeps the TOML/JSON section shape
/// unchanged.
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
    /// The exact discovery policy pin, the rule the runtime runs for this
    /// package ([`crate::registry::policy::DiscoveryRule::of`]). `None` is a
    /// fact, not a default: the package selects no discovery rule, so no
    /// runtime rule creates its candidates.
    ///
    /// Omitted from the JSON projection when absent rather than written as
    /// `null`: a package without the key keeps the normalized IR, and with it
    /// the `config_hash` and `normalized_hash`, it had before the slot existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_ref: Option<PolicyRef>,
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
    /// The exact score table pin (FIX-1025 C6, `crate::playbook::score::ScoreTables::of`):
    /// `None` = the frozen `V1` tables. Omitted from the JSON projection when absent, so a package
    /// without the key keeps the normalized IR — its `config_hash` and fingerprint — it had
    /// before the slot existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score_policy: Option<PolicyRef>,
}

impl NormalizedScenario {
    /// Whether a held lot of `market` (its code, `KR` `US`) and setup `setup` (`None` = not known)
    /// is judged on the close-confirmed break of `X` (OVERHAUL-1103 O-27): `false` only when the
    /// package's `invalidation_line_close_break` row declares `markets` without it and its scope
    /// binds the setup ([`RawInvalidation::applies_to`]). A package without the row, or the row
    /// without a scope, keeps the judgement it had (the host's model decides).
    pub fn judges_close_break(&self, market: &str, setup: Option<&str>) -> bool {
        judges_close_break(&self.invalidation, market, setup)
    }

    /// [`Self::judges_close_break`] of a lot whose setup is not known — `false` only when the
    /// market scope binds every setup.
    pub fn judges_close_break_in(&self, market: &str) -> bool {
        self.judges_close_break(market, None)
    }

    /// The setups the close break's market scope binds — `Some(empty)` never; `None` = every setup
    /// (or no scope).
    pub fn close_break_setups(&self) -> Option<&[String]> {
        self.invalidation
            .iter()
            .find(|row| row.spec == crate::schema::CLOSE_BREAK_SPEC)
            .and_then(|row| row.markets_setups.as_deref())
    }
}

impl NormalizedStrategyIr {
    /// [`NormalizedScenario::judges_close_break`] of a lot or candidate of `market` whose
    /// candidate scope is `scope` (`CandidateId::structural_scope`): its setup is the pair the
    /// package's discovery rule names for the scope (none named = not known — judged).
    pub fn judges_close_break_for(&self, market: &str, scope: &str) -> bool {
        let setup = self
            .discovery
            .policy_ref
            .as_ref()
            .and_then(crate::registry::policy::DiscoveryRule::of)
            .and_then(|rule| rule.pair_of_scope(scope))
            .map(|(setup, _)| setup);
        self.scenario.judges_close_break(market, setup)
    }
}

/// [`NormalizedScenario::judges_close_break`] over the invalidation rows `rows` (the host keeps
/// the close-break rows of a loaded package).
pub fn judges_close_break(rows: &[RawInvalidation], market: &str, setup: Option<&str>) -> bool {
    rows.iter()
        .filter(|row| row.spec == crate::schema::CLOSE_BREAK_SPEC)
        .all(|row| row.applies_to(market, setup))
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
    /// The management lattice's timeframe — and the price conditions' when
    /// `price_tf` is absent.
    pub trigger_tf: Timeframe,
    pub eligible_families: FamilyGate,
    /// STR-32 WP2: `setup_arm` and `setup_fire` read this timeframe's
    /// completed bars (the HOT candidate's `M1`); absent = `trigger_tf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_tf: Option<Timeframe>,
    /// STR-32 WP2: the confirmation kernels' timeframe (`stock_data::confirm`,
    /// WP3); absent = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_tf: Option<Timeframe>,
    /// FLOW-1018 §1-9 ('좋은 자리 대기'): the T4 entry hold (`setup_hold`, STR-31 v1.15-b) on
    /// every T4 pair of the package, both markets — `ON` keeps a pressed fire back, `OBSERVE`
    /// records it; absent = none (a `SWING_PM_V5` profile may hold its own pairs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t4_hold: Option<EntryHold>,
    /// FLOW-1018 §1-9: the hold's approach zone above `E`, in D1 ATR, as ppm — present exactly
    /// when `t4_hold` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t4_hold_zone_atr_ppm: Option<u32>,
    /// FIX-1021 §2-3: the acceleration re-price of leg 1 ([`EntryAccel`]); absent = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accel: Option<EntryAccel>,
    /// 정민님 2026-10-28 ("S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"): the stock grades
    /// (`playbook::profile::StockGrade`) a new entry is admitted at, as declared
    /// ([`NormalizedEntry::admitted_stock_grades`]); absent = no stock grade gate (the versions
    /// published before the rule — every version the 10-28 round activates declares `S` · `A`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_grades: Option<Vec<String>>,
    /// OVERHAUL-1103 O-18 (정민님 2026-11-03 23:0x "D3 유지 · 3년 고점 대비 −54 % 초과 하락 또는
    /// 영업이익 적자면 신규 진입 없음"): the markets (`KR` `US`) in which a new entry on the package's
    /// `D3_DOWNTREND_SUPPORT_LADDER` pair reads the D3 filter (`candidate_tags::D3Filter` — the
    /// selection run's `d3f_hit`, SB-16) and does not enter on a hit; an undecided filter never
    /// refuses. Absent = no D3 filter (the versions published before the rule).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d3_filter_markets: Option<Vec<String>>,
}

impl NormalizedEntry {
    /// Whether a new D3 entry in `market` (its code, `KR` `US`) reads the D3 filter
    /// (`d3_filter_markets`).
    pub fn d3_filter_in(&self, market: &str) -> bool {
        self.d3_filter_markets
            .as_ref()
            .is_some_and(|markets| markets.iter().any(|held| held == market))
    }

    /// The timeframe the price conditions read: `price_tf`, else `trigger_tf`.
    pub fn price_timeframe(&self) -> Timeframe {
        self.price_tf.unwrap_or(self.trigger_tf)
    }

    /// The stock grades a new entry is admitted at: the declared `stock_grades`; `None` = the
    /// package declares none and gates no stock grade.
    pub fn admitted_stock_grades(&self) -> Option<Vec<crate::playbook::profile::StockGrade>> {
        self.stock_grades.as_ref().map(|codes| {
            codes
                .iter()
                .filter_map(|code| crate::playbook::profile::StockGrade::from_code(code))
                .collect()
        })
    }
}

/// Fully expanded compiler output. PolicyRef always carries id + exact version.
/// The domain CapitalPolicy's string slots identify entries in policy_refs;
/// every such entry must exist and carry an exact pin before freeze succeeds.
/// The open bodies' declared policy references are pinned in policy_refs too.
/// The position and exit bodies hold every key of their closed grammar — the
/// declared value or the pinned definition's default — and are read through
/// [`crate::policy_params`]; the other two open bodies and canonical_source are
/// audit data, never runtime lookup sources.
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

/// The three builtin registries, built once per process: they are constants
/// of this build, so every context that borrows them agrees on them.
struct Builtin {
    policies: PolicyRegistry,
    capabilities: CapabilityRegistry,
    features: FeatureRegistry,
}

static BUILTIN: LazyLock<Result<Builtin, KernelError>> = LazyLock::new(|| {
    Ok(Builtin {
        policies: crate::registry::policy::builtin(),
        capabilities: crate::registry::capability::builtin(),
        features: builtin_registry()?,
    })
});

impl<'a> CompileContext<'a> {
    /// The context of a production compilation or verification: the builtin
    /// policy, capability and feature registries, with the version axes and
    /// the creation instant the caller supplies.
    ///
    /// The registries are what [`crate::registry::store::load_active`] and
    /// [`crate::load_spkg`] re-verify stored artifacts against, so a runtime
    /// that builds its context here verifies under the registries every package
    /// was compiled with. The two versions stay arguments so a verifier names
    /// the pair a stored package was compiled under; production passes
    /// [`crate::COMPILER_VERSION`] and [`crate::ENGINE_VERSION`]
    /// (`stock_host::packages::context`). Both are frozen into
    /// `dependency_versions`, so another pair is `NOT_READY`, never a quiet
    /// match.
    /// `created_at_ns` reaches only the manifest and no verified field.
    ///
    /// The one refusal is the feature registry failing to build, which is a
    /// defect of this build rather than of any package.
    pub fn builtin(
        compiler_version: &'a str,
        engine_version: &'a str,
        created_at_ns: i64,
    ) -> Result<CompileContext<'a>, KernelError> {
        let builtin = BUILTIN.as_ref().map_err(Clone::clone)?;
        Ok(CompileContext {
            policies: &builtin.policies,
            capabilities: &builtin.capabilities,
            features: &builtin.features,
            compiler_version,
            engine_version,
            created_at_ns,
        })
    }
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
