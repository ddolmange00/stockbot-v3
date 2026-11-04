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
//!   the completed bars of one timeframe ([`DiscoveryRule::detection_tf`]), and
//!   a setup rule reads the published setup facts ([`SETUPS_CAPABILITY`]) — so
//!   it requires `OHLCV.<that timeframe>` (and `STRUCTURE.SETUPS`), and
//!   `CAPABILITY_CHECK` refuses a package that does not declare them in
//!   `data_contract.required[]` ([`DiscoveryRule::required_capabilities`]).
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
//!
//! # Setup rules (`plan/impl/STR-31-setups.md` §2, §2-1)
//!
//! Two kinds of rule exist ([`DiscoveryKind`]). The breakout rule
//! ([`DiscoveryRule::D1BreakoutDetectorsV1`]) creates one candidate per
//! instrument from the `STRUCTURE.BREAKOUT` detectors under the constant scope
//! [`D1_BREAKOUT_SCOPE`]. A setup rule creates one candidate per instrument and
//! **pair** from the published `STRUCTURE.SETUPS` facts ([`SETUPS_CAPABILITY`]):
//! a pair is a `stock_data::screen::setups::SETUP_TIMINGS` element
//! `(setup code, Timing)`, and its scope is `D1_SETUP_<SETUP>_<Tn>`
//! ([`DiscoveryRule::scope_of`]), so two pairs of one instrument are two
//! identities. The eight setup rules partition the 33 runner pairs — the 32
//! `SETUP_TIMINGS` pairs and `D3_DOWNTREND_SUPPORT_LADDER` on T4, which
//! `stock-data` lists from rule `scan-setups.2026-10-11.3` on — one package
//! each:
//!
//! | rule | pairs | entry archetype |
//! |---|---|---|
//! | `D1_SETUPS_BREAKOUT_V1` | A1, A2, A3 ×4, A4, A5, A6, A7, A9 on T2; A5, A8 on T3 | breakout |
//! | `D1_SETUPS_RETEST_V1` | B1, B2 on T4 | pullback (every pair is T4, whose order never chases) |
//! | `D1_SETUPS_PULLBACK_V1` | C2 ×2, C3, C4, D1, D2 on T4; C5 on T5 | pullback |
//! | `D1_SETUPS_TREND_V1` | C6 on T4; C1 on T5 | pullback |
//! | `D1_SETUPS_VALUE_V1` | E3 on T3 and T6; E4 on T6; D3 on T4 | pullback |
//! | `D1_SETUPS_SPRING_V1` | E1, E2 on T3 | recovery |
//! | `D1_SETUPS_GAP_FILL_V1` | F3 on T6 | recovery |
//! | `D1_SETUPS_EVENT_V1` | F1 on T1; F2 on T4 | breakout |
//! | `D1_SETUPS_STRUCTURE_PULLBACK_V1` | C7, C8, D4 on T4 | pullback |
//! | `D1_SETUPS_EARLY_UPTREND_V1` | E5 on T2 | breakout |
//! | `D1_SETUPS_ADVERSE_ABSORB_V1` | F4 on T3 | recovery |
//!
//! The last three (`plan/impl/FLOW-1018.md` §1-2, 정민님 2026-10-18 #2) own the five pairs
//! `stock-data` appends with rule `scan-setups.2026-10-18.8`, one new package each
//! (`S12_STRUCTURE_PULLBACK`, `S13_EARLY_UPTREND`, `S14_ADVERSE_ABSORB` — new trials, traded in
//! Shadow and paper at once, the 10-11 rule).
//!
//! Decision c (정민님 2026-10-12; S1 selection audit
//! `docs/research/2026-10-12-selection-audit/RESULTS.md`): two V2 rules are
//! their V1 without a pair the audit graded `ADVERSE` and the sensitivities
//! kept there — `D1_SETUPS_BREAKOUT_V2` without A4 on T2, `D1_SETUPS_SPRING_V2`
//! without E2 on T3. The V1 rules stay (a package frozen against V1 keeps it:
//! replays, what it opened); the deployed set — V2 for
//! `S04_SWING_BREAKOUT@1.5.1` and `S10_WYCKOFF_SPRING@1.0.1`, V1 for the other
//! six — partitions 31 of the 33 pairs. D1 on T4, graded `ADVERSE`
//! too, stays: its VAL runs against DEV, and the Shadow forward decides. The
//! scan still states all 33 (facts, the desk).
//!
//! # The intraday momentum rule (`plan/impl/STR-32-playbooks.md` §3, `PB-MOM`)
//!
//! [`DiscoveryRule::IntradayMomentumV1`] ([`DiscoveryKind::IntradayMomentum`]) creates one
//! candidate per instrument and session from the collector's KRX ranking lists (`rank_snap`,
//! `stock_stream::ranks`): a name on a list passes to the runner's universe floors, which decide
//! (정민님 2026-10-13 03:0x — promotion is the list and the floors only; the change, the
//! time-of-day RVOL and the sector are recorded, never gating). Scope [`M1_INTRADAY_MOMENTUM_SCOPE`],
//! horizon `INTRADAY`, detection on M1 (`entry.trigger_tf` `M1`), axis `STRUCTURAL` (the triggers
//! are the session's chart structure: the opening range and the VWAP), the breakout chase cap.
//! Its scenario is the playbook factory's `PB-MOM` variant only
//! ([`SETUP_SCENARIO_FACTORY_V2`]): the candidate's trigger draws the momentum anchor
//! (`stock_data::intraday_momentum`).
//!
//! Every setup rule reads D1 (horizon `DAYS`, axis `STRUCTURAL`), requires
//! `OHLCV.D1` and [`SETUPS_CAPABILITY`], has no `breakout_detector` codes and
//! no constant scope ([`DiscoveryRule::structural_scope`] is `None`), and its
//! candidates' scenario is made by [`SETUP_SCENARIO_FACTORY`]
//! (`lifecycle::factory`, `setup_scenario`). The entry archetype
//! ([`EntryArchetype`]) replaces the Family's chase cap for these packages:
//! Family v0 classifies only the breakout rule's detections.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::feature_registry::SemVer;
use stock_data::screen::setups::Timing;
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
    /// Playbook score tables (`scenario.score_policy_ref`, FIX-1025 C6): which versioned table
    /// set a playbook package's cards are scored on (`crate::playbook::score::ScoreTables`). No
    /// pin is the frozen `V1` set.
    Score,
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
            Self::Score => "SCORE",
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

/// The prefix of a setup candidate's structural scope `D1_SETUP_<SETUP>_<Tn>`
/// (`plan/impl/STR-31-setups.md` §2; [`DiscoveryRule::scope_of`]). Neither `:`
/// nor `@` appears in a setup code, so the scope is a
/// [`stock_domain::candidate::CandidateId`] part.
pub const SETUP_SCOPE_PREFIX: &str = "D1_SETUP_";

/// The prefix of an intraday setup candidate's structural scope `M15_SETUP_<SETUP>_<Tn>` (B v1,
/// lead 46 2026-10-13; [`DiscoveryRule::m15_scope_of`]): the same pair discovered from the
/// session's `STRUCTURE.SETUPS_M15` — its own identity, so the daily judgment's
/// `SETUP_NOT_LIVE` (the day before naming no such pair) does not close it.
pub const M15_SETUP_SCOPE_PREFIX: &str = "M15_SETUP_";

/// The timings judged intraday (`stock-host` `derive.rs` "Intraday setups"): `T2` line cross and
/// `T4` limit at line — `T3`/`T6` are close definitions, `T5` a daily signal bar, `T1` the next
/// open.
pub const M15_SETUP_TIMINGS: [Timing; 2] = [Timing::LineCross, Timing::LimitAtLine];

/// The intraday setups capability (`STRUCTURE.SETUPS_M15`), read by the setup rules'
/// `M15_SETUP_*` scopes (registered in [`crate::registry::capability`]).
pub const SETUPS_M15_CAPABILITY: &str = "STRUCTURE.SETUPS_M15";

/// The structural scope of every intraday momentum candidate
/// ([`DiscoveryRule::IntradayMomentumV1`]): one candidate per instrument at a time, as the
/// breakout rule's [`D1_BREAKOUT_SCOPE`].
pub const M1_INTRADAY_MOMENTUM_SCOPE: &str = "M1_INTRADAY_MOMENTUM";

/// The capability every setup rule reads (`plan/impl/STR-31-setups.md` §1): the
/// instrument's candidate-shaped setup pairs, published per completed D1 bar
/// (registered in [`crate::registry::capability`]).
pub const SETUPS_CAPABILITY: &str = "STRUCTURE.SETUPS";

/// The setup scenario factory (`plan/impl/STR-31-setups.md` §3): `E` and `X`
/// are the candidate's own pair, rounded onto the tick grid by its timing, and
/// `H = X − cushion` as in [`X_MODEL_SCENARIO_FACTORY`]
/// (`stock_strategy::lifecycle::setup_scenario`). A §4-1 invalidation-model
/// factory: pinned only beside `SWING_PM_V3`/`SWING_PM_V4`
/// ([`X_MODEL_SCENARIO_FACTORIES`]), and by every setup rule's package
/// ([`check_discovery_fit`]).
pub const SETUP_SCENARIO_FACTORY: &str = "SETUP_SCENARIO_FACTORY_V1";

/// The playbook scenario factory (`plan/impl/STR-32-playbooks.md` §2,
/// `stock_strategy::lifecycle::factory::v2`): V1's lines by playbook variant,
/// `X` on the nearest structural evidence band (`STRUCTURE.CONFLUENCE`), legs
/// on evidence bands, stale and reach recorded. Pinned by a setup rule's
/// package as V1 is, and by the intraday momentum package (`PB-MOM`).
pub const SETUP_SCENARIO_FACTORY_V2: &str = "SETUP_SCENARIO_FACTORY_V2";

/// The per-setup score tables (FIX-1025 C6(a), 정민님 2026-10-25 "등급은 그 셋업이 중요하게 보는
/// 지표 + 종목 자체 등급"): a playbook package that pins it (`scenario.score_policy_ref`) scores its
/// cards on `crate::playbook::score::ScoreTables::V2` — each setup's key indicators at equal
/// weights, a PB-EVT table, the stock's own grade as `S`. Pinned only beside
/// [`SETUP_SCENARIO_FACTORY_V2`] ([`check_discovery_fit`]); a package without the key scores on
/// the frozen `V1` tables, its fingerprint unchanged.
pub const PLAYBOOK_SCORE_V2: &str = "PLAYBOOK_SCORE_V2";

/// The V3 score tables (2026-10-26, 정민님 "모르는건 중립이 맞고"): a playbook package that pins it
/// scores its cards on `crate::playbook::score::ScoreTables::V3` — an unknown row neutral at 0.5,
/// the 3-month RS of the pullback tables replaced by the SMA200 extension, the large holders' net
/// buying out of `S` and KR's `S` without the EPS surprise (`score.rs` module doc, "The V3 set";
/// S2 `docs/research/2026-10-26-setup-stories/RESULTS.md`). Pinned only beside
/// [`SETUP_SCENARIO_FACTORY_V2`], as [`PLAYBOOK_SCORE_V2`].
pub const PLAYBOOK_SCORE_V3: &str = "PLAYBOOK_SCORE_V3";

/// The V4 score tables (2026-10-29, lead — the grade diagnosis's G2): a playbook package that
/// pins it scores its cards on `crate::playbook::score::ScoreTables::V4` — V3's tables, and the
/// stock's own story `S` without the up/down volume (`score.rs` module doc, "The V4 set").
/// Pinned only beside [`SETUP_SCENARIO_FACTORY_V2`], as [`PLAYBOOK_SCORE_V2`].
pub const PLAYBOOK_SCORE_V4: &str = "PLAYBOOK_SCORE_V4";

/// The risk budget by setup type (FLOW-1018 §1-4): a `SWING_PM_V6` package's profile ladder's
/// planned loss is its T-III base (`policy_params`, "SWING_PM_V6").
pub const SETUP_TYPE_RISK_TIERS: &str = "SETUP_TYPE_RISK_TIERS_V1";

/// What a discovery rule creates its candidates from (module doc, "Setup
/// rules"; `plan/impl/STR-31-setups.md` §2-1). The host branches on this, never
/// on an empty [`DiscoveryRule::detectors`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiscoveryKind {
    /// The live `STRUCTURE.BREAKOUT` detection: one candidate per instrument,
    /// scope [`D1_BREAKOUT_SCOPE`].
    Breakout,
    /// The `STRUCTURE.SETUPS` pairs: one candidate per instrument and pair,
    /// scope `D1_SETUP_<SETUP>_<Tn>`.
    Setups,
    /// The KRX ranking lists (`rank_snap`): one candidate per instrument, scope
    /// [`M1_INTRADAY_MOMENTUM_SCOPE`] (module doc, "The intraday momentum rule").
    IntradayMomentum,
}

impl DiscoveryKind {
    /// Stable spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Breakout => "BREAKOUT",
            Self::Setups => "SETUPS",
            Self::IntradayMomentum => "INTRADAY_MOMENTUM",
        }
    }
}

/// How far above its entry a setup package's order may chase
/// (`plan/impl/STR-31-setups.md` §2 "Chase (not T4)"; `STRATEGY.md` §4 추격
/// 금지 "BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0%"). It takes the place of the
/// Family's chase archetype (`stock-host` `plan.rs` `chase_archetype`) for the
/// setup rules, whose candidates Family v0 does not classify; the three caps
/// are the host's `ChaseArchetype` caps. A T4 order rests at `E` and never
/// chases, whatever the archetype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryArchetype {
    /// A new boundary taken: 300 bp.
    Breakout,
    /// Lost territory recovered: 150 bp.
    Recovery,
    /// A pull back to a line: 100 bp.
    Pullback,
}

impl EntryArchetype {
    /// The chase cap in basis points of the entry.
    pub const fn cap_bp(self) -> u32 {
        match self {
            Self::Breakout => 300,
            Self::Recovery => 150,
            Self::Pullback => 100,
        }
    }

    /// Stable spelling (the host's `ChaseArchetype::code`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::Breakout => "BREAKOUT",
            Self::Recovery => "RECOVERY",
            Self::Pullback => "PULLBACK",
        }
    }
}

/// `D1_SETUPS_BREAKOUT_V1` (`S04_SWING_BREAKOUT@1.5.0`).
const BREAKOUT_PAIRS: [(&str, Timing); 13] = [
    ("A1_52W_HIGH", Timing::LineCross),
    ("A2_BOX_BREAKOUT", Timing::LineCross),
    ("A3_CUP_HANDLE", Timing::LineCross),
    ("A3_VCP", Timing::LineCross),
    ("A3_DOUBLE_BOTTOM", Timing::LineCross),
    ("A3_FLAT_BASE", Timing::LineCross),
    ("A4_TIGHT_AFTER_MOVE", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::LineCross),
    ("A6_DONCHIAN_20", Timing::LineCross),
    ("A7_DONCHIAN_55", Timing::LineCross),
    ("A9_CONVERGING_LINES", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm),
    ("A8_STAGE2_WEEKLY", Timing::CloseConfirm),
];
/// `D1_SETUPS_BREAKOUT_V2` (`S04_SWING_BREAKOUT@1.5.1`): V1 without A4 on T2.
const BREAKOUT_PAIRS_V2: [(&str, Timing); 12] = [
    ("A1_52W_HIGH", Timing::LineCross),
    ("A2_BOX_BREAKOUT", Timing::LineCross),
    ("A3_CUP_HANDLE", Timing::LineCross),
    ("A3_VCP", Timing::LineCross),
    ("A3_DOUBLE_BOTTOM", Timing::LineCross),
    ("A3_FLAT_BASE", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::LineCross),
    ("A6_DONCHIAN_20", Timing::LineCross),
    ("A7_DONCHIAN_55", Timing::LineCross),
    ("A9_CONVERGING_LINES", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm),
    ("A8_STAGE2_WEEKLY", Timing::CloseConfirm),
];
/// `D1_SETUPS_RETEST_V1` (`S04_SWING_RETEST@1.0.0`).
const RETEST_PAIRS: [(&str, Timing); 2] = [
    ("B1_PIVOT_RETEST", Timing::LimitAtLine),
    ("B2_FLIP_RETEST", Timing::LimitAtLine),
];
/// `D1_SETUPS_PULLBACK_V1` (`S03S_SWING_PULLBACK_BUY@1.0.0`).
const PULLBACK_PAIRS: [(&str, Timing); 7] = [
    ("C2_EMA10_PULLBACK", Timing::LimitAtLine),
    ("C2_EMA21_PULLBACK", Timing::LimitAtLine),
    ("C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine),
    ("C4_SUPPORT_ZONE", Timing::LimitAtLine),
    ("D1_BOX_BOTTOM", Timing::LimitAtLine),
    ("D2_CONFLUENCE_ZONE", Timing::LimitAtLine),
    ("C5_H2_PULLBACK", Timing::SignalBar),
];
/// `D1_SETUPS_TREND_V1` (`S06_SWING_TREND_FOLLOW@1.0.0`).
const TREND_PAIRS: [(&str, Timing); 2] = [
    ("C6_SURGE_PULLBACK", Timing::LimitAtLine),
    ("C1_HOLY_GRAIL", Timing::SignalBar),
];
/// `D1_SETUPS_VALUE_V1` (`S09_VALUE_PULLBACK_BUY@1.0.0`). The D3 pair is the
/// one `stock-data` adds with rule `scan-setups.2026-10-11.3`
/// (`plan/impl/STR-31-setups.md` §0).
const VALUE_PAIRS: [(&str, Timing); 4] = [
    ("E3_CRR_RECLAIM", Timing::CloseConfirm),
    ("E3_CRR_RECLAIM", Timing::AtClose),
    ("E4_RSI2_OVERSOLD", Timing::AtClose),
    ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
];
/// `D1_SETUPS_SPRING_V1` (`S10_WYCKOFF_SPRING@1.0.0`).
const SPRING_PAIRS: [(&str, Timing); 2] = [
    ("E1_SPRING", Timing::CloseConfirm),
    ("E2_FAILED_BREAKDOWN", Timing::CloseConfirm),
];
/// `D1_SETUPS_SPRING_V2` (`S10_WYCKOFF_SPRING@1.0.1`): V1 without E2 on T3.
const SPRING_PAIRS_V2: [(&str, Timing); 1] = [("E1_SPRING", Timing::CloseConfirm)];
/// `D1_SETUPS_GAP_FILL_V1` (`S07_EVENT_GAP_FILL@1.0.0`, `@1.1.0`).
const GAP_FILL_PAIRS: [(&str, Timing); 1] = [("F3_GAPDOWN_RECLAIM", Timing::AtClose)];
/// `D1_SETUPS_STRUCTURE_PULLBACK_V1` (`S12_STRUCTURE_PULLBACK@1.0.0`): the Fibonacci 0.618
/// retracement, the fair-value gap fill and the trendline support (FLOW-1018 §1-2).
const STRUCTURE_PULLBACK_PAIRS: [(&str, Timing); 3] = [
    ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
    ("C8_FVG_FILL", Timing::LimitAtLine),
    ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
];
/// `D1_SETUPS_EARLY_UPTREND_V1` (`S13_EARLY_UPTREND@1.0.0`): the break of structure after the
/// change of character and the first higher low.
const EARLY_UPTREND_PAIRS: [(&str, Timing); 1] = [("E5_EARLY_UPTREND_BOS", Timing::LineCross)];
/// `D1_SETUPS_ADVERSE_ABSORB_V1` (`S14_ADVERSE_ABSORB@1.0.0`): the reclaim after an adverse
/// filing was absorbed (FLOW-1018 §1-5).
const ADVERSE_ABSORB_PAIRS: [(&str, Timing); 1] =
    [("F4_ADVERSE_ABSORB_RECLAIM", Timing::CloseConfirm)];
/// `D1_SETUPS_EVENT_V1` (`S08_EVENT_CONTINUATION@1.0.0`, `@1.1.0`).
const EVENT_PAIRS: [(&str, Timing); 2] = [
    ("F1_EPISODIC_PIVOT", Timing::OpenRange),
    ("F2_POST_GAP_PULLBACK", Timing::LimitAtLine),
];

/// The discovery rules this build implements, one per registered
/// `(id, version)` of kind [`PolicyKind::Discovery`] (module doc, "Discovery
/// rules", "Setup rules").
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
    /// `D1_SETUPS_BREAKOUT_V1@1.0.0`: the base breakouts (module doc table).
    D1SetupsBreakoutV1,
    /// `D1_SETUPS_RETEST_V1@1.0.0`: the pivot and flip retests.
    D1SetupsRetestV1,
    /// `D1_SETUPS_PULLBACK_V1@1.0.0`: pullbacks to a moving line or a support
    /// zone, and the H2 pullback.
    D1SetupsPullbackV1,
    /// `D1_SETUPS_TREND_V1@1.0.0`: the surge pullback and the Holy Grail.
    D1SetupsTrendV1,
    /// `D1_SETUPS_VALUE_V1@1.0.0`: the reclaims, the RSI(2) oversold and the
    /// downtrend support ladder.
    D1SetupsValueV1,
    /// `D1_SETUPS_SPRING_V1@1.0.0`: the spring and the failed breakdown.
    D1SetupsSpringV1,
    /// `D1_SETUPS_GAP_FILL_V1@1.0.0`: the gap-down reclaim.
    D1SetupsGapFillV1,
    /// `D1_SETUPS_EVENT_V1@1.0.0`: the episodic pivot and the post-gap
    /// pullback.
    D1SetupsEventV1,
    /// `D1_SETUPS_BREAKOUT_V2@1.0.0`: V1 without A4 on T2 (decision c).
    D1SetupsBreakoutV2,
    /// `D1_SETUPS_SPRING_V2@1.0.0`: V1 without E2 on T3 (decision c).
    D1SetupsSpringV2,
    /// `D1_SETUPS_STRUCTURE_PULLBACK_V1@1.0.0`: C7, C8, D4 (FLOW-1018 §1-2).
    D1SetupsStructurePullbackV1,
    /// `D1_SETUPS_EARLY_UPTREND_V1@1.0.0`: E5 (FLOW-1018 §1-2).
    D1SetupsEarlyUptrendV1,
    /// `D1_SETUPS_ADVERSE_ABSORB_V1@1.0.0`: F4 (FLOW-1018 §1-5).
    D1SetupsAdverseAbsorbV1,
    /// `INTRADAY_MOMENTUM_V1@1.0.0`: a name on the KRX ranking lists, traded by
    /// `PB-MOM` (module doc, "The intraday momentum rule").
    IntradayMomentumV1,
}

impl DiscoveryRule {
    /// Every rule this build implements: the breakout rule, the eight V1
    /// setup rules in `plan/impl/STR-31-setups.md` §2 order, then decision c's
    /// two V2 rules, then the intraday momentum rule, then FLOW-1018's three.
    pub const ALL: [DiscoveryRule; 15] = [
        DiscoveryRule::D1BreakoutDetectorsV1,
        DiscoveryRule::D1SetupsBreakoutV1,
        DiscoveryRule::D1SetupsRetestV1,
        DiscoveryRule::D1SetupsPullbackV1,
        DiscoveryRule::D1SetupsTrendV1,
        DiscoveryRule::D1SetupsValueV1,
        DiscoveryRule::D1SetupsSpringV1,
        DiscoveryRule::D1SetupsGapFillV1,
        DiscoveryRule::D1SetupsEventV1,
        DiscoveryRule::D1SetupsBreakoutV2,
        DiscoveryRule::D1SetupsSpringV2,
        DiscoveryRule::IntradayMomentumV1,
        DiscoveryRule::D1SetupsStructurePullbackV1,
        DiscoveryRule::D1SetupsEarlyUptrendV1,
        DiscoveryRule::D1SetupsAdverseAbsorbV1,
    ];

    /// The policy id a package pins in `discovery.policy_ref`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::D1BreakoutDetectorsV1 => "D1_BREAKOUT_DETECTORS_V1",
            Self::D1SetupsBreakoutV1 => "D1_SETUPS_BREAKOUT_V1",
            Self::D1SetupsRetestV1 => "D1_SETUPS_RETEST_V1",
            Self::D1SetupsPullbackV1 => "D1_SETUPS_PULLBACK_V1",
            Self::D1SetupsTrendV1 => "D1_SETUPS_TREND_V1",
            Self::D1SetupsValueV1 => "D1_SETUPS_VALUE_V1",
            Self::D1SetupsSpringV1 => "D1_SETUPS_SPRING_V1",
            Self::D1SetupsGapFillV1 => "D1_SETUPS_GAP_FILL_V1",
            Self::D1SetupsEventV1 => "D1_SETUPS_EVENT_V1",
            Self::D1SetupsBreakoutV2 => "D1_SETUPS_BREAKOUT_V2",
            Self::D1SetupsSpringV2 => "D1_SETUPS_SPRING_V2",
            Self::D1SetupsStructurePullbackV1 => "D1_SETUPS_STRUCTURE_PULLBACK_V1",
            Self::D1SetupsEarlyUptrendV1 => "D1_SETUPS_EARLY_UPTREND_V1",
            Self::D1SetupsAdverseAbsorbV1 => "D1_SETUPS_ADVERSE_ABSORB_V1",
            Self::IntradayMomentumV1 => "INTRADAY_MOMENTUM_V1",
        }
    }

    /// The one version the rule implements (every rule is `1.0.0`).
    pub const fn version(self) -> &'static str {
        BUILTIN_VERSION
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

    /// What the rule creates its candidates from.
    pub const fn kind(self) -> DiscoveryKind {
        match self {
            Self::D1BreakoutDetectorsV1 => DiscoveryKind::Breakout,
            Self::D1SetupsBreakoutV1
            | Self::D1SetupsRetestV1
            | Self::D1SetupsPullbackV1
            | Self::D1SetupsTrendV1
            | Self::D1SetupsValueV1
            | Self::D1SetupsSpringV1
            | Self::D1SetupsGapFillV1
            | Self::D1SetupsEventV1
            | Self::D1SetupsBreakoutV2
            | Self::D1SetupsSpringV2
            | Self::D1SetupsStructurePullbackV1
            | Self::D1SetupsEarlyUptrendV1
            | Self::D1SetupsAdverseAbsorbV1 => DiscoveryKind::Setups,
            Self::IntradayMomentumV1 => DiscoveryKind::IntradayMomentum,
        }
    }

    /// The `(setup code, timing)` pairs whose `STRUCTURE.SETUPS` facts create
    /// the rule's candidates, in `plan/impl/STR-31-setups.md` §2 order — each a
    /// `stock_data::screen::setups::SETUP_TIMINGS` element. Empty for the
    /// breakout rule.
    pub const fn pairs(self) -> &'static [(&'static str, Timing)] {
        match self {
            Self::D1BreakoutDetectorsV1 | Self::IntradayMomentumV1 => &[],
            Self::D1SetupsBreakoutV1 => &BREAKOUT_PAIRS,
            Self::D1SetupsRetestV1 => &RETEST_PAIRS,
            Self::D1SetupsPullbackV1 => &PULLBACK_PAIRS,
            Self::D1SetupsTrendV1 => &TREND_PAIRS,
            Self::D1SetupsValueV1 => &VALUE_PAIRS,
            Self::D1SetupsSpringV1 => &SPRING_PAIRS,
            Self::D1SetupsGapFillV1 => &GAP_FILL_PAIRS,
            Self::D1SetupsEventV1 => &EVENT_PAIRS,
            Self::D1SetupsBreakoutV2 => &BREAKOUT_PAIRS_V2,
            Self::D1SetupsSpringV2 => &SPRING_PAIRS_V2,
            Self::D1SetupsStructurePullbackV1 => &STRUCTURE_PULLBACK_PAIRS,
            Self::D1SetupsEarlyUptrendV1 => &EARLY_UPTREND_PAIRS,
            Self::D1SetupsAdverseAbsorbV1 => &ADVERSE_ABSORB_PAIRS,
        }
    }

    /// The structural scope of `pair`'s candidates, `D1_SETUP_<SETUP>_<Tn>`
    /// (`D1_SETUP_A5_HIGH_TIGHT_FLAG_T3`), when `pair` is one of
    /// [`Self::pairs`]; `None` for any other pair and for the breakout rule.
    pub fn scope_of(self, pair: (&str, Timing)) -> Option<String> {
        let (setup, timing) = pair;
        self.pairs()
            .iter()
            .any(|&(own, own_timing)| own == setup && own_timing == timing)
            .then(|| format!("{SETUP_SCOPE_PREFIX}{setup}_{}", timing.short()))
    }

    /// The intraday scope of `pair`'s candidates, `M15_SETUP_<SETUP>_<Tn>`, when `pair` is one of
    /// [`Self::pairs`] with a timing of [`M15_SETUP_TIMINGS`]; `None` otherwise.
    pub fn m15_scope_of(self, pair: (&str, Timing)) -> Option<String> {
        let (setup, timing) = pair;
        (M15_SETUP_TIMINGS.contains(&timing)
            && self
                .pairs()
                .iter()
                .any(|&(own, own_timing)| own == setup && own_timing == timing))
        .then(|| format!("{M15_SETUP_SCOPE_PREFIX}{setup}_{}", timing.short()))
    }

    /// Whether `scope` is an intraday setup scope (`M15_SETUP_…`).
    pub fn is_m15_scope(scope: &str) -> bool {
        scope.starts_with(M15_SETUP_SCOPE_PREFIX)
    }

    /// The pair whose scope `scope` is — a daily one ([`Self::scope_of`]) or an intraday one
    /// ([`Self::m15_scope_of`]) — among [`Self::pairs`] only. Matched against each pair's whole
    /// scope, never by splitting the text: a setup code may itself hold `_T`
    /// (`A4_TIGHT_AFTER_MOVE`).
    pub fn pair_of_scope(self, scope: &str) -> Option<(&'static str, Timing)> {
        let (rest, intraday) = match scope.strip_prefix(SETUP_SCOPE_PREFIX) {
            Some(rest) => (rest, false),
            None => (scope.strip_prefix(M15_SETUP_SCOPE_PREFIX)?, true),
        };
        self.pairs().iter().copied().find(|&(setup, timing)| {
            (!intraday || M15_SETUP_TIMINGS.contains(&timing))
                && rest
                    .strip_prefix(setup)
                    .and_then(|tail| tail.strip_prefix('_'))
                    .is_some_and(|tail| tail == timing.short())
        })
    }

    /// Whether candidates of `scope` are this rule's: the breakout rule's one
    /// scope [`D1_BREAKOUT_SCOPE`], or one of a setup rule's pair scopes.
    pub fn owns_scope(self, scope: &str) -> bool {
        match self.kind() {
            DiscoveryKind::Breakout => scope == D1_BREAKOUT_SCOPE,
            DiscoveryKind::Setups => self.pair_of_scope(scope).is_some(),
            DiscoveryKind::IntradayMomentum => scope == M1_INTRADAY_MOMENTUM_SCOPE,
        }
    }

    /// The constant structural scope every candidate of the rule is identified
    /// by — the breakout rule's [`D1_BREAKOUT_SCOPE`]. `None` for a setup
    /// rule, whose scope is per pair ([`Self::scope_of`]).
    pub const fn structural_scope(self) -> Option<&'static str> {
        match self.kind() {
            DiscoveryKind::Breakout => Some(D1_BREAKOUT_SCOPE),
            DiscoveryKind::Setups => None,
            DiscoveryKind::IntradayMomentum => Some(M1_INTRADAY_MOMENTUM_SCOPE),
        }
    }

    /// The horizon of the rule's candidates. A candidate takes its signal's
    /// horizon, so a package pinning the rule must declare the same
    /// `scenario.horizon` ([`check_discovery_fit`]).
    ///
    /// `DAYS` for every D1 rule: a D1 candidate's queue lives five trading days
    /// (`STRATEGY.md` §4 TTL). `INTRADAY` for the intraday momentum rule: an
    /// unfilled scenario expires at its session's close (a filled lot is
    /// managed on, STR-32 PM-MOM).
    pub const fn horizon(self) -> Horizon {
        match self.kind() {
            DiscoveryKind::IntradayMomentum => Horizon::Intraday,
            DiscoveryKind::Breakout | DiscoveryKind::Setups => Horizon::Days,
        }
    }

    /// The discovery axis the rule searches on (`STRATEGY.md:131`): a
    /// breakout detector and a setup both read chart structure.
    pub const fn discovery_axis(self) -> DiscoveryAxis {
        DiscoveryAxis::Structural
    }

    /// The timeframe whose completed bars the detectors read: D1 for every
    /// D1 rule (a setup is judged on a completed D1 bar), M1 for the intraday
    /// momentum rule (its triggers read the session's M1 bars).
    pub const fn detection_tf(self) -> Timeframe {
        match self.kind() {
            DiscoveryKind::IntradayMomentum => Timeframe::M1,
            DiscoveryKind::Breakout | DiscoveryKind::Setups => Timeframe::D1,
        }
    }

    /// The detectors whose detections create candidates, as the
    /// `STRUCTURE.BREAKOUT` `breakout_detector` codes they publish
    /// (`rust/stock-data/src/structure/breakout.rs` `Detector::code`). A
    /// detection by any other detector is not this rule's. Empty for a setup
    /// rule, which reads no breakout detection.
    pub const fn detectors(self) -> &'static [&'static str] {
        match self.kind() {
            DiscoveryKind::Breakout => &["MOMENTUM_52W", "RECTANGLE"],
            DiscoveryKind::Setups | DiscoveryKind::IntradayMomentum => &[],
        }
    }

    /// The capability the rule reads: the bars of [`Self::detection_tf`]. The
    /// registered policy requires it, so `CAPABILITY_CHECK` refuses a package
    /// that does not declare it in `data_contract.required[]`.
    pub fn detection_bars(self) -> CapabilityId {
        CapabilityId(format!("{OHLCV_FAMILY}.{}", self.detection_tf().code()))
    }

    /// Every capability the registered policy requires: the detection bars,
    /// and for a setup rule the setup facts it creates candidates from
    /// ([`SETUPS_CAPABILITY`]).
    pub fn required_capabilities(self) -> Vec<CapabilityId> {
        match self.kind() {
            DiscoveryKind::Breakout | DiscoveryKind::IntradayMomentum => {
                vec![self.detection_bars()]
            }
            DiscoveryKind::Setups => vec![
                self.detection_bars(),
                CapabilityId(SETUPS_CAPABILITY.to_owned()),
            ],
        }
    }

    /// The chase archetype of a setup rule's orders (module doc table).
    /// `None` for the breakout rule, whose cap stays the Family's.
    pub const fn entry_archetype(self) -> Option<EntryArchetype> {
        match self {
            Self::D1BreakoutDetectorsV1 => None,
            Self::D1SetupsBreakoutV1
            | Self::D1SetupsBreakoutV2
            | Self::D1SetupsEventV1
            | Self::D1SetupsEarlyUptrendV1
            | Self::IntradayMomentumV1 => Some(EntryArchetype::Breakout),
            Self::D1SetupsSpringV1
            | Self::D1SetupsSpringV2
            | Self::D1SetupsGapFillV1
            | Self::D1SetupsAdverseAbsorbV1 => Some(EntryArchetype::Recovery),
            Self::D1SetupsRetestV1
            | Self::D1SetupsPullbackV1
            | Self::D1SetupsTrendV1
            | Self::D1SetupsValueV1
            | Self::D1SetupsStructurePullbackV1 => Some(EntryArchetype::Pullback),
        }
    }

    /// The `entry.trigger_tf` the rule's pairs require: `M1` when a pair
    /// enters on T1 — its opening range is the high of the session's first
    /// five M1 bars (`plan/impl/STR-31-setups.md` §4 "T1 requires trigger TF
    /// M1"); `None` otherwise (the package chooses).
    /// The intraday momentum rule requires `M1`: its triggers are M1 closes.
    pub fn required_trigger_tf(self) -> Option<Timeframe> {
        if self.kind() == DiscoveryKind::IntradayMomentum {
            return Some(Timeframe::M1);
        }
        self.pairs()
            .iter()
            .any(|&(_, timing)| timing == Timing::OpenRange)
            .then_some(Timeframe::M1)
    }
}

/// FIX-1025 C6: a score table set (`scenario.score_policy_ref`) is read by the playbook
/// factory's cards alone — a package pinning one pins `SETUP_SCENARIO_FACTORY_V2` as its one
/// scenario factory, whatever its discovery rule (or none).
fn check_score_fit(package: &ResolvedPackage) -> Result<(), CompileError> {
    let Some(score) = package.policies.get(crate::resolve::SCORE_REF_PATH) else {
        return Ok(());
    };
    let factories: Vec<&PolicyRef> = package
        .policies
        .iter()
        .filter(|(path, _)| path.starts_with("scenario.policy_refs["))
        .map(|(_, spec)| &spec.reference)
        .collect();
    if factories.len() == 1 && factories[0].id == SETUP_SCENARIO_FACTORY_V2 {
        return Ok(());
    }
    let pinned: Vec<String> = factories.iter().map(|factory| factory.pin()).collect();
    Err(CompileError::PolicyIncompatible {
        position: score.reference.pin(),
        axis: crate::resolve::SCORE_REF_PATH.to_owned(),
        expected: SETUP_SCENARIO_FACTORY_V2.to_owned(),
        actual: pinned.join(", "),
    })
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
/// | [`CompileError::PolicyIncompatible`], axis `entry.trigger_tf` | a setup rule with a T1 pair, and an `entry.trigger_tf` other than `M1` ([`DiscoveryRule::required_trigger_tf`]): the opening range is read on M1 bars. An undeclared trigger timeframe is `EXPAND_DEFAULTS`'s refusal |
/// | [`CompileError::PolicyIncompatible`], axis `entry.eligible_families` | a setup rule, and a declared Family gate: Family v0 classifies only the breakout rule's detections, so the gate could never pass |
/// | [`CompileError::PolicyIncompatible`], axis `scenario.policy_refs` | a setup rule whose package pins any scenario factory but exactly [`SETUP_SCENARIO_FACTORY`] (no other factory reads a setup pair), or the breakout rule beside [`SETUP_SCENARIO_FACTORY`] (its candidates carry no setup pair) |
/// | [`CompileError::PolicyIncompatible`], axis `scenario.score_policy_ref` | a score table pin ([`PLAYBOOK_SCORE_V2`], [`PLAYBOOK_SCORE_V3`], [`PLAYBOOK_SCORE_V4`]) beside a factory other than [`SETUP_SCENARIO_FACTORY_V2`]: only a playbook package has cards to score |
///
/// The detection bars and, for a setup rule, [`SETUPS_CAPABILITY`] are
/// `required[]` declarations through the registered policy's
/// `required_capabilities`, which `CAPABILITY_CHECK` enforces before this stage
/// runs.
pub fn check_discovery_fit(package: &ResolvedPackage) -> Result<(), CompileError> {
    check_score_fit(package)?;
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
    // OVERHAUL-1103 O-27: the setups a close break's market scope binds are the rule's own.
    for row in &raw.scenario.invalidation {
        for setup in row.markets_setups.iter().flatten() {
            if !rule.pairs().iter().any(|(own, _)| *own == setup.as_str()) {
                return Err(CompileError::PolicyParamInvalid {
                    section: "scenario.invalidation".to_owned(),
                    key: "markets_setups".to_owned(),
                    value: setup.clone(),
                    constraint: format!("not a setup of {}", pin.pin()),
                });
            }
        }
    }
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
    if matches!(
        rule.kind(),
        DiscoveryKind::Setups | DiscoveryKind::IntradayMomentum
    ) {
        if let (Some(required), Some(declared)) = (rule.required_trigger_tf(), raw.entry.trigger_tf)
            && declared != required
        {
            return Err(incompatible(
                "entry.trigger_tf",
                required.code().to_owned(),
                declared.code().to_owned(),
            ));
        }
        if let Some(families) = &raw.entry.eligible_families {
            let named: Vec<&str> = families.iter().map(|family| family.code()).collect();
            return Err(incompatible(
                "entry.eligible_families",
                "NOT_DECLARED".to_owned(),
                format!("[{}]", named.join(", ")),
            ));
        }
    }
    let factories: Vec<&PolicyRef> = package
        .policies
        .iter()
        .filter(|(path, _)| path.starts_with("scenario.policy_refs["))
        .map(|(_, spec)| &spec.reference)
        .collect();
    let setup_factory = factories.iter().any(|factory| {
        factory.id == SETUP_SCENARIO_FACTORY || factory.id == SETUP_SCENARIO_FACTORY_V2
    });
    let fits = match rule.kind() {
        DiscoveryKind::Setups => setup_factory && factories.len() == 1,
        DiscoveryKind::Breakout => !setup_factory,
        // The momentum anchor is read by the playbook factory's `PB-MOM` variant only.
        DiscoveryKind::IntradayMomentum => {
            factories.len() == 1 && factories[0].id == SETUP_SCENARIO_FACTORY_V2
        }
    };
    if !fits {
        let expected = match rule.kind() {
            DiscoveryKind::Setups => {
                format!("{SETUP_SCENARIO_FACTORY} or {SETUP_SCENARIO_FACTORY_V2}")
            }
            DiscoveryKind::Breakout => format!("a factory other than {SETUP_SCENARIO_FACTORY}"),
            DiscoveryKind::IntradayMomentum => SETUP_SCENARIO_FACTORY_V2.to_owned(),
        };
        let pinned: Vec<String> = factories.iter().map(|factory| factory.pin()).collect();
        return Err(incompatible(
            "scenario.policy_refs",
            expected,
            pinned.join(", "),
        ));
    }
    // `plan/impl/STR-31-setups.md` v1.15: a ladder profile governs pairs of the
    // package's own setup rule, each on T4 (leg 1 is the T4 limit at `E`).
    if let Ok(reading) = crate::policy_params::resolved_policy_reading(package)
        && let Some(profile) = reading.position.ladder_profile()
    {
        for (setup, timing) in profile.pairs() {
            let named = format!("{setup}:{}", crate::policy_params::timing_head(timing));
            if rule.kind() != DiscoveryKind::Setups || !rule.pairs().contains(&(setup, timing)) {
                return Err(incompatible(
                    "position_policy.ladder_profile_pairs",
                    format!("pairs of {}", pin.pin()),
                    named,
                ));
            }
            if timing != stock_data::screen::setups::Timing::LimitAtLine {
                return Err(incompatible(
                    "position_policy.ladder_profile_pairs",
                    "T4 pairs (STR-31 v1.15)".to_owned(),
                    named,
                ));
            }
        }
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

/// Every scenario factory that states the §4-1 invalidation model — its stop
/// the hard stop `H`, its structure floor the invalidation line `X`: the
/// breakout's [`X_MODEL_SCENARIO_FACTORY`] and the setups'
/// [`SETUP_SCENARIO_FACTORY`] (`plan/impl/STR-31-setups.md` §3). A
/// `SWING_PM_V3`/`SWING_PM_V4`/`SWING_PM_V5`/`SWING_PM_V6` package pins exactly one of
/// them, and no other package pins either (`policy_params`, "Compatibility").
pub const X_MODEL_SCENARIO_FACTORIES: [&str; 3] = [
    X_MODEL_SCENARIO_FACTORY,
    SETUP_SCENARIO_FACTORY,
    SETUP_SCENARIO_FACTORY_V2,
];

/// The §4-1 ladder (`stock_strategy::swing_ladder::plan_invalidation_ladder`):
/// the starter, the main entry and up to two legs strictly between `X` and the
/// anchor, every tranche sized at the planned average assuming all fill
/// (`Σ qᵢ (pᵢ − H) ≤ 1R`); no placeable leg = one 1R entry.
pub const X_MODEL_TRANCHE: &str = "SWING_INVALIDATION_LADDER_V1";

/// The §4-1 ladder of FIX-1025 H2 (정민님 2026-10-25, lead 10-25): the starter at `E` weighed 2 and
/// up to two legs in `[X, E)` weighed 1 each, every leg at least 0.75 D1 ATR under the tranche
/// above (a support there, else 1.0 and 2.0 ATR under `E`, held at `X`), a leg that does not fit
/// folding its weight into the starter; no main entry above `E`
/// (`stock_strategy::swing_ladder::plan_entry_half`).
pub const X_MODEL_TRANCHE_V2: &str = "SWING_INVALIDATION_LADDER_V2";

/// The §4-1 tranche policies a `SWING_PM_V3`…`V6` package may pin — one of them
/// (`policy_params`, "Compatibility").
pub const X_MODEL_TRANCHES: [&str; 2] = [X_MODEL_TRANCHE, X_MODEL_TRANCHE_V2];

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

/// A discovery policy: its rule's detection bars — and a setup rule's
/// [`SETUPS_CAPABILITY`] — are its required capabilities (module doc,
/// [`DiscoveryRule::required_capabilities`]).
fn discovery(rule: DiscoveryRule, tier: Tier) -> PolicySpec {
    PolicySpec {
        required_capabilities: rule.required_capabilities(),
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

/// `SWING_PM_V5@1.0.0`: every `SWING_PM_V4` default, then the ladder profile
/// 정민님 decided for C3 (2026-10-12 13:2x, `docs/research/2026-10-05-owner-
/// decisions.md` top section; lead 46's decisions on the design 15891514;
/// `plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile'). A package restates
/// them; the defaults exist because every grammar key has one.
fn swing_pm_v5_defaults() -> Vec<(&'static str, toml::Value)> {
    let texts = |items: &[&str]| toml::Value::Array(items.iter().map(|item| text(item)).collect());
    let mut defaults = swing_pm_v4_defaults();
    defaults.extend([
        // 첫 적용 C3 (정민님 "첫 적용은 C3"), 국장만(리드 결정 7).
        ("ladder_profile_pairs", texts(&["C3_SMA50_FIRST_TOUCH:T4"])),
        ("ladder_profile_markets", texts(&["KR"])),
        // 정민님 "-15프로쯤에 물량 두배로 2차매수" → 금액 1:2:2 (the V5 default, frozen: the
        // planner sizes 2:1:1 whatever is declared — host `PROFILE_LADDER_WEIGHTS`, 2026-10-25).
        (
            "ladder_profile_amount_weights",
            toml::Value::Array(vec![integer(1), integer(2), integer(2)]),
        ),
        // 정민님 "계좌의 4%" (AskUserQuestion, 13:2x).
        ("ladder_profile_loss_pct", float(4.0)),
        // 리드 결정 2: 30 % [U → M1], ceiling 50 % (정민님 ④).
        ("ladder_profile_stop_width_cap_pct", float(30.0)),
        // 리드 결정 1: 집중 한도 30 %.
        ("ladder_profile_notional_cap_pct", float(30.0)),
        // Design 15891514 §1: legs nearer than 0.5 ATR fill together.
        ("ladder_profile_min_leg_gap_atr", float(0.5)),
        // 리드 결정 5: 1차 체결 뒤 20거래일 (R3/S1's 20-session window).
        ("ladder_profile_leg_ttl_sessions", integer(20)),
        // v1.15-b (정민님 13:5x "그 시점 판단 정확히"): the T4 entry hold acts on C3.
        ("ladder_profile_entry_hold", text("ON")),
        // v1.15-b: approach zone E + 1 ATR [U].
        ("ladder_profile_hold_zone_atr", float(1.0)),
    ]);
    defaults
}

/// `SWING_PM_V6@1.0.0` (FLOW-1018 §1-9): every `SWING_PM_V5` default but the three keys the
/// profile no longer owns — the planned loss (the setup type table's T-III) and the T4 entry hold
/// (the package's `[entry] t4_hold`) — with US parity (정민님 10-14 'KR/US 같은 깊이', replacing
/// lead decision 7's KR first). A package restates them.
fn swing_pm_v6_defaults() -> Vec<(&'static str, toml::Value)> {
    let texts = |items: &[&str]| toml::Value::Array(items.iter().map(|item| text(item)).collect());
    swing_pm_v5_defaults()
        .into_iter()
        .filter(|(key, _)| {
            !matches!(
                *key,
                "ladder_profile_loss_pct"
                    | "ladder_profile_entry_hold"
                    | "ladder_profile_hold_zone_atr"
            )
        })
        .map(|(key, value)| match key {
            "ladder_profile_markets" => (key, texts(&["KR", "US"])),
            _ => (key, value),
        })
        .collect()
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
        // D1 setup discovery (STR-31, owner decision 2026-10-11): a candidate per
        // live candidate-shaped (setup, timing) pair of the rule, scope
        // D1_SETUP_<SETUP>_<Tn>, horizon DAYS, axis STRUCTURAL, requires OHLCV.D1
        // and STRUCTURE.SETUPS (DiscoveryRule::pairs, module doc "Setup rules").
        //   canon:  STRATEGY.md:139 (탐색 규칙) - §3-2b playbooks S04, S03s, S06, S07, S08, S09, S10
        //   rust:   rust/stock-data/src/screen/setups.rs scan, SETUP_TIMINGS (the pairs);
        //           stock-host composition/derive.rs publishes STRUCTURE.SETUPS
        //   contract: plan/impl/STR-31-setups.md §2, §2-1
        //   tier A, as the breakout rule (S-4b C14): the kernel exists and the host
        //   producer is built in the same program (STR-31 WP-C).
        discovery(DiscoveryRule::D1SetupsBreakoutV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsRetestV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsPullbackV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsTrendV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsValueV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsSpringV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsGapFillV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsEventV1, Tier::A),
        // Decision c (정민님 2026-10-12, S1 selection audit): V1 without the pairs
        // graded ADVERSE and kept out (A4 on T2, E2 on T3); same kernel, tier A.
        //   evidence: docs/research/2026-10-12-selection-audit/RESULTS.md §1, §3 c
        //   contract: plan/impl/STR-31-setups.md v1.14
        discovery(DiscoveryRule::D1SetupsBreakoutV2, Tier::A),
        discovery(DiscoveryRule::D1SetupsSpringV2, Tier::A),
        // Intraday momentum discovery (STR-32 §3 PB-MOM, owner decision 2026-10-13 03:0x):
        // a candidate per instrument and session from the collector's KRX ranking lists,
        // scope M1_INTRADAY_MOMENTUM, horizon INTRADAY, requires OHLCV.M1; the universe
        // floors decide, nothing else filters.
        //   rust:   stock_stream::ranks (rank_snap); stock-host composition/ranks.rs,
        //           discovery.rs; stock_data::intraday_momentum (the triggers)
        //   contract: plan/impl/STR-32-playbooks.md §3
        //   tier A: the source, the reader and the kernel are built in this program (WP5).
        discovery(DiscoveryRule::IntradayMomentumV1, Tier::A),
        // FLOW-1018 §1-2 (정민님 2026-10-18 #2, lead decision 10-18 06:30): the five pairs
        // stock-data appends with rule scan-setups.2026-10-18.8, one package each.
        //   rust:   rust/stock-data/src/screen/setups.rs (C7, C8, D4, E5, F4; F4 reads
        //           ScanContext — the adverse filings and the quality gate)
        //   contract: plan/impl/FLOW-1018.md §1-2, §1-5
        //   tier A: the kernels are built in this program (T1.2).
        discovery(DiscoveryRule::D1SetupsStructurePullbackV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsEarlyUptrendV1, Tier::A),
        discovery(DiscoveryRule::D1SetupsAdverseAbsorbV1, Tier::A),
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
        // Setup scenario factory: X = the candidate's own setup pair's
        // invalidation line, E its entry line, both on the tick grid by timing,
        // H = X − the package's cushion, the STOP_TOO_WIDE cap at the scenario.
        //   canon:  STRATEGY.md §4-1 (무효화선 X · 하드 손절 H · 플레이북별 X 표)
        //   rust:   stock_strategy::lifecycle::setup_scenario
        //   contract: plan/impl/STR-31-setups.md §3
        //   tier A.
        leaf(SETUP_SCENARIO_FACTORY, PolicyKind::Scenario, Tier::A),
        leaf(SETUP_SCENARIO_FACTORY_V2, PolicyKind::Scenario, Tier::A),
        // Per-setup score tables (FIX-1025 C6(a), lead decision D8): each setup's key indicators
        // at equal weights [U], a PB-EVT table, C = w·S + (1 − w)·P with S the stock's own grade.
        //   canon:  plan/FIX-1025.md §2 D8, §3 C6
        //   rust:   stock_strategy::playbook::score (ScoreTables::V2), playbook::story (Stock)
        //   tier A: the tables and the scorer are built in this program.
        leaf(PLAYBOOK_SCORE_V2, PolicyKind::Score, Tier::A),
        // The V3 score tables (2026-10-26): unknown = neutral 0.5, the pullback RS replaced by the
        // SMA200 extension, the net buying out of S, KR's S without the surprise.
        //   canon:  docs/research/2026-10-26-setup-stories/RESULTS.md (S2)
        //   rust:   stock_strategy::playbook::score (ScoreTables::V3), playbook::story (StockKrV3,
        //           StockUsV3)
        //   tier A: the tables and the scorer are built in this program.
        leaf(PLAYBOOK_SCORE_V3, PolicyKind::Score, Tier::A),
        // The V4 score tables (2026-10-29): V3's tables, the stock story without the up/down
        // volume.
        //   canon:  the lead's G2 (scratchpad gradecheck us g23_out.txt)
        //   rust:   stock_strategy::playbook::score (ScoreTables::V4), playbook::story (StockKrV4,
        //           StockUsV4)
        //   tier A: the tables and the scorer are built in this program.
        leaf(PLAYBOOK_SCORE_V4, PolicyKind::Score, Tier::A),
        // Risk budget: 0.5 % of NAV per position before grade multipliers.
        //   canon:  STRATEGY.md:230 (per-name risk 1R = 0.5 % NAV)
        //   python: stockbot/shared/quant/risk_sizer.py:122 risk_per_trade_pct = 0.5
        //   tier A.
        leaf("NAV_RISK_0P5PCT_V1", PolicyKind::RiskBudget, Tier::A),
        // Risk budget by setup type (FLOW-1018 §1-4, 정민님 10-18 4'): the planned loss at H of
        // one entry = the type's base at grade B (T-I immediate reaction 1.5 %, T-II single limit
        // 1.25 %, T-III accumulation ladder 1.0 % with every leg filled) stepped once by the
        // playbook grade, then the sector role (leader x1.0, follower x0.5) [U] — one lookup.
        //   canon:  plan/impl/FLOW-1018.md §1-4 (table and role)
        //   rust:   stock_host::composition::plan (SetupType, RiskBudget::SetupTypeTiers)
        //   tier A.
        leaf("SETUP_TYPE_RISK_TIERS_V1", PolicyKind::RiskBudget, Tier::A),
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
        // §4-1 사다리 V2 (FIX-1025 H2, 정민님 2026-10-25 "분할 개념이 없다"): the starter 2, legs
        // 1 · 1 in [X, E) clear of the tranche above by 0.75 D1 ATR (support, else 1.0 · 2.0 ATR
        // held at X; a leg that does not fit folds into the starter), no main above E.
        //   canon:  STRATEGY.md §4-1 · plan/FIX-1025.md H2
        //   rust:   stock_strategy::swing_ladder (LadderGeometry::V2), stock-host composition/plan.rs
        //   tier A.
        leaf(X_MODEL_TRANCHE_V2, PolicyKind::Tranche, Tier::A),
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
        // SWING_PM_V4 with one ladder profile for some setup pairs: a governed
        // pair enters by a planned rising-quantity ladder sized by a planned
        // loss instead of the 1R (정민님 2026-10-12, first = C3 in KR). A new id
        // for the same reason as SWING_PM_V2: every SWING_PM_V4 package keeps
        // its fingerprint. Grammar PositionGrammar::SwingLadderProfile,
        // defaults swing_pm_v5_defaults.
        //   canon:  STRATEGY.md §4-1 사다리 프로필 · §6 1R row; plan/impl/STR-31-setups.md v1.15
        //   rust:   stock-strategy swing_ladder::plan_profile_ladder, stock-host composition/{plan,manage}.rs
        //   tier A.
        governed(
            "SWING_PM_V5",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::SwingLadderProfile),
            swing_pm_v5_defaults(),
        ),
        // SWING_PM_V5 with the profile reduced to its shape (FLOW-1018 §1-9, the V6 package
        // round): the planned loss is the setup type table's T-III, the T4 entry hold the
        // package's [entry] t4_hold on every T4 pair, KR and US. A new id for the same reason as
        // SWING_PM_V2: every SWING_PM_V5 package keeps its fingerprint. Grammar
        // PositionGrammar::SwingLadderShape, defaults swing_pm_v6_defaults.
        //   canon:  plan/impl/FLOW-1018.md §1-9 · §1-4
        //   rust:   stock-strategy swing_ladder::plan_profile_ladder, stock-host composition/{plan,scan}
        //   tier A.
        governed(
            "SWING_PM_V6",
            Tier::A,
            PolicyGrammar::Position(PositionGrammar::SwingLadderShape),
            swing_pm_v6_defaults(),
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
