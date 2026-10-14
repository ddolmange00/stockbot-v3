//! Semantic ABI v1 (`STRATEGY.md` §3-5).
//!
//! The ABI is a *meaning* version, not a code hash: `family_classifier_version`
//! and `transition_commit_policy_version` are independent axes so a surgical
//! ablation of the classifier alone is identifiable.

use crate::schema_status::{ContractItem, SchemaStatus};

/// Pinned ABI schema version string.
pub const ABI_VERSION: &str = "semantic_abi.v1";

/// Every version axis a decision's meaning depends on.
///
/// Field declaration order is part of the contract: [`crate::fingerprint::compute`]
/// hashes the fields in exactly this order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct SemanticAbiV1 {
    /// Always [`ABI_VERSION`].
    pub schema_version: String,
    /// Strategy package identity.
    pub strategy_id: String,
    /// Strategy package version.
    pub strategy_version: String,
    /// Market-sentence grammar version.
    pub grammar_version: String,
    /// Feature contract version.
    pub feature_contract_version: String,
    /// Scenario factory version.
    pub scenario_factory_version: String,
    /// Position-management policy version.
    pub pm_policy_version: String,
    /// Capital policy compatibility token.
    pub capital_policy_compatibility: String,
    /// Execution semantics version.
    pub execution_semantics_version: String,
    /// Declared behaviour when a required input is unknown.
    pub unknown_policy: String,
    /// Numeric semantics (tick / fixed point / rounding).
    pub numeric_semantics: String,
    /// Time semantics (occurred / available / ingested / decision).
    pub time_semantics: String,
    /// Ordering key specification.
    pub ordering_key_spec: String,
    /// Family classifier version — an independent ablation axis.
    pub family_classifier_version: String,
    /// Transition commit policy version — an independent ablation axis.
    pub transition_commit_policy_version: String,
}

impl SemanticAbiV1 {
    /// `(key, value)` pairs in declaration order, as hashed by the fingerprint.
    pub fn fields(&self) -> [(&'static str, &str); 15] {
        [
            ("schema_version", self.schema_version.as_str()),
            ("strategy_id", self.strategy_id.as_str()),
            ("strategy_version", self.strategy_version.as_str()),
            ("grammar_version", self.grammar_version.as_str()),
            (
                "feature_contract_version",
                self.feature_contract_version.as_str(),
            ),
            (
                "scenario_factory_version",
                self.scenario_factory_version.as_str(),
            ),
            ("pm_policy_version", self.pm_policy_version.as_str()),
            (
                "capital_policy_compatibility",
                self.capital_policy_compatibility.as_str(),
            ),
            (
                "execution_semantics_version",
                self.execution_semantics_version.as_str(),
            ),
            ("unknown_policy", self.unknown_policy.as_str()),
            ("numeric_semantics", self.numeric_semantics.as_str()),
            ("time_semantics", self.time_semantics.as_str()),
            ("ordering_key_spec", self.ordering_key_spec.as_str()),
            (
                "family_classifier_version",
                self.family_classifier_version.as_str(),
            ),
            (
                "transition_commit_policy_version",
                self.transition_commit_policy_version.as_str(),
            ),
        ]
    }
}

/// Contract items this crate implements, all at [`SchemaStatus::Implemented`].
///
/// Ids correspond 1:1 to the `IMPLEMENTED` entries of
/// `strategies/schema/semantic_abi.v1.json`; the two lists are compared by the
/// `stockcore` conformance test in both directions. Target-only contracts
/// (`runtime_profile`, `capability_manifest`, `intent_netting`,
/// `fill_attribution`, `calibration_registry`, `replay_hash`, ...) live in the
/// schema alone until code exists, per the schema-first three-layer rule — so
/// this list is the implemented subset, not the whole contract surface.
pub fn contract_items() -> Vec<ContractItem> {
    const IDS: [&str; 48] = [
        "abi.v1",
        "arrow.bars",
        "arrow.candidates",
        "arrow.corporate_actions",
        "arrow.decisions",
        "arrow.events",
        "arrow.features",
        "arrow.fundamentals",
        "arrow.relations",
        "arrow.segments",
        "arrow.symbol_master",
        "candidate.fsm",
        "candidate.identity",
        "candidate.terminal_reason.enum",
        "capital.reservation_class",
        "capital.reservation_saga",
        "capital_policy",
        "capital_request",
        "clock.enum",
        "data_authority.enum",
        "data_trigger.enum",
        "deadline",
        "discovery_axis.enum",
        "entry.fsm",
        "exec_mode",
        "execution.fsm",
        "family.enum",
        "feature.value_kind.enum",
        "fingerprint.v1",
        "human_command.fsm",
        "instrument.id",
        "ipc.domain.v1",
        "ipc.v1",
        "lake.layout",
        "market.enum",
        "numeric.fixed",
        "ordering_key",
        "package.v1",
        "pit4",
        "quality.enum",
        "reconcile.fsm",
        "scenario.envelope",
        "scenario.revision_kind.enum",
        "sqlite.execution",
        "sqlite.human",
        "sqlite.runtime",
        "sqlite.writer_lease",
        "timeframe.enum",
    ];
    IDS.iter()
        .map(|id| ContractItem {
            id,
            status: SchemaStatus::Implemented,
        })
        .collect()
}
