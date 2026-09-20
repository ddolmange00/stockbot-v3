//! Builtin policy library and registry for stage 3 (Resolve Policy Refs).
//!
//! Every registered id is a name that an authoring package actually references
//! (the lead code map's two package drafts) and whose meaning is fixed by a
//! canonical sentence in `STRATEGY.md` plus the current Python baseline. No id
//! is invented here: a policy whose canonical name does not exist is absent,
//! and a package that references it fails with `UnresolvedRef` rather than
//! resolving to a fabricated entry.
//!
//! What the builtin deliberately does NOT carry:
//! - `dependencies` is empty for every builtin policy. The canon declares no
//!   policy-to-policy dependency, so declaring one would be invention. The
//!   cycle checker is exercised by registering synthetic policies in tests.
//! - `defaults` is empty. Authoring defaults belong to the expand pass and
//!   hidden defaults are forbidden (`plan/impl/IMP-30-STRATEGY.md:72-83`).
//! - `required_capabilities` and `features` are empty: the capability registry
//!   is W3/S8 E work and the canon has no policy-to-capability table, so any
//!   binding written here would be unverified.
//!
//! Reference grammar (compiler convention, not a schema change): a
//! `policy_ref` is `ID` or `ID@VERSION`.
//! `strategies/schema/strategy_package.v1.json:37-41` types a `policy_ref` only
//! as a non-empty string, while `error.rs` requires a reachable
//! `PolicyVersionMissing` diagnostic, so an exact pin has to be expressible. A
//! bare `ID` resolves to the highest registered version and is written into the
//! IR with that exact version: the pin is expanded at compile time, never
//! deferred to runtime.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::feature_registry::SemVer;
use thiserror::Error;

use crate::ir::FeatureRequirement;
use crate::registry::capability::CapabilityId;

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
    /// different body is refused.
    pub fn register(&mut self, spec: PolicySpec) -> Result<(), PolicyRegistryError> {
        let key = spec.key();
        if SemVer::parse(&key.1).is_err() {
            return Err(PolicyRegistryError::InvalidVersion {
                id: key.0,
                version: key.1,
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

/// Every builtin policy carries the same version because the canon names one
/// revision of each rule; `_V1` in an id is the authoring spelling, this is the
/// resolved pin.
pub const BUILTIN_VERSION: &str = "1.0.0";

fn leaf(id: &str, kind: PolicyKind, tier: Tier) -> PolicySpec {
    PolicySpec {
        reference: PolicyRef::new(id, BUILTIN_VERSION, kind),
        dependencies: Vec::new(),
        defaults: toml::Table::new(),
        required_capabilities: Vec::new(),
        features: Vec::new(),
        tier,
    }
}

/// The builtin library in declaration order. Each entry names the canonical
/// sentence that defines the rule and the current Python site that implements
/// it; a policy whose implementation is still missing is Tier B.
fn builtin_specs() -> Vec<PolicySpec> {
    vec![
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
        // Accumulation plan: target amount split into twelve equal tranches.
        //   canon:  STRATEGY.md:280 (12 tranches = target / 12, equal) - STRATEGY.md:279
        //   python: stockbot/portfolio/core_rebalance.py:159 TRANCHE_DAYS = 12
        //   tier B: STRATEGY.md:280 records that core_rebalance is a separate
        //   path that never passes the multiplier chain (STR-14), and the
        //   current split is per remaining proposal, not the canonical equal
        //   split.
        leaf("EQUAL_12_TRANCHE_V1", PolicyKind::AccumulationPlan, Tier::B),
        // Swing position management: raise-only stop, TP1/TP2, trail, holding
        // limit.
        //   canon:  STRATEGY.md:253 (stop invariant raise_only) - STRATEGY.md:260 (holding limit)
        //   python: stockbot/position/position_manager.py:128 class PositionManager
        //   tier A.
        leaf("SWING_PM_V1", PolicyKind::Position, Tier::A),
        // ACCUMULATE position management: no per-name hard stop, trim only above
        // the growth threshold, forbidden sell inputs.
        //   canon:  STRATEGY.md:282 (trim only when unrealised growth > 15 %) - STRATEGY.md:276
        //   python: stockbot/portfolio/core_rebalance.py:1400 TRIM_TO_HALF
        //   tier B: the review schedule this policy depends on is unbuilt
        //   (STRATEGY.md:276, STR-10).
        leaf("ACC_PM_V1", PolicyKind::Position, Tier::B),
        // Swing exit: structure first, then the declared branch priority.
        //   canon:  STRATEGY.md:248 (branch priority (1) EXITED .. (8) time-stop)
        //   python: stockbot/position/position_manager.py:128 class PositionManager
        //   tier A.
        leaf("STRUCTURE_FIRST_V1", PolicyKind::Exit, Tier::A),
        // ACCUMULATE exit: thesis break, planned target, review expiry, hard
        // twelve-month re-examination.
        //   canon:  STRATEGY.md:277 (exit reasons (1)-(4))
        //   python: stockbot/portfolio/core_rebalance.py:1564 _execute_exit_theses
        //   tier B: reasons (3) and (4) depend on the unbuilt review schedule
        //   (STRATEGY.md:276, STR-10).
        leaf("ACC_EXIT_V1", PolicyKind::Exit, Tier::B),
    ]
}

/// Free-function form kept for the pass interface fixed by W0.
pub fn builtin() -> PolicyRegistry {
    PolicyRegistry::builtin()
}
