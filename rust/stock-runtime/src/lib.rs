//! `stock-runtime` — runtime kernel library (S8 D ④, ladder 40).
//!
//! The pure half of `stock-runtime.exe`: the engine event envelope
//! (`plan/impl/IMP-40-LIFECYCLE.md` §2), the bounded priority queues with their
//! overload policy (§3, `plan/OPS.md` OPS-15 bounded backpressure IN-0014 P0-4),
//! the deterministic scheduling order (IN-0021) and the resource-pressure
//! ladder (IN-0042). No I/O, no clock, no async runtime here; the executable
//! that owns tokio, SQLite and IPC composes these types in a later slice.
//!
//! Vocabulary is not redeclared: `Pit4`, `OrderingKey`, `RevisionId`-like ids
//! and `Quality` come from `stock-domain`. Domain payloads (`stock-position`,
//! `stock-execution`) are not imported — the envelope carries an opaque
//! payload kind so this crate stays at the bottom of the runtime stack.
//!
//! Module map:
//! - [`event`]    — `EngineEvent` envelope, `EngineEventKind`, `EventPayloadKind`
//! - [`queue`]    — `BoundedQueue`, `PriorityClass` P0..P5, overload policy, coalesce
//! - [`schedule`] — deterministic drain order across classes, starvation budget
//! - [`pressure`] — NORMAL → PRESSURE → CRITICAL ladder and what each level permits
//! - [`tape`]     — Golden Decision Tape: a link log in strict OrderingKey order (`push_link`), root-to-leaf paths as a derived view, chained hash, five-axis compare
//! - [`replay`]   — replay modes, the §11 replay hash, `ReproCapsule`, determinism verdict
//! - [`trial`]    — `TrialSpec`/registry, purge/embargo, target-before-stop labelling
//! - [`lake_pins`] — deterministic, evidence-bound GC pins from trial/repro references
//! - [`holdout`]  — the `FINAL_UNTOUCHED` open ledger and what still counts as untouched
//! - [`availability`] — §3 row availability: what was knowable by the training cutoff
//! - [`lifecycle`] — service states, evidence-backed readiness, §10 graceful shutdown
//! - [`reaper`]   — the orphan reaper's three-condition rule, by ownership not by name
//! - [`uncertainty`] — §14 effective n, clustering, CI, DSR, PBO over one cohort
//! - [`promotion`] — §16 evidence bundle, §11 tier/cohort/MinBTL gates, §17 champion slot
//! - [`no_trade`]  — §15 no-trade memory: the nine refusal codes, `STRATEGY.md`
//!   §11's three counterfactual classes, the evidence a refusal preserves and
//!   the one-shot forward outcome
//! - [`alert`]    — durable alert rows with fingerprint dedup, and the incident review gate
//! - [`soak`]     — IMP-90 five-day window reduction, memory regression, incident reset rule
//! - [`sla`]      — OPS-15 runtime SLA budgets and per-axis verdicts over those samples
//! - [`release`]  — §1 release bundle identity, §3 rollback, §6~§9 traceability
//!   and platform-100 acceptance, §10/§11/§14 gates
//! - [`error`]    — the refusal types: `RuntimeError` for the live kernel,
//!   `TapeError` for tape/replay, `TrialError` for trial registration, purge
//!   and labelling
//!
//! Queue admission failures are not in [`error`]: they carry the refused
//! envelope with them ([`queue::Overload`]), because the one thing this crate
//! must never do is lose a P0/P1/P2 event.
//!
//! [`tape`] and [`replay`] are the offline half of the same determinism
//! contract the scheduler implements (`IN-0021`): the scheduler makes one run
//! reproducible, and these two make "did two runs decide the same thing?" a
//! question with a checkable answer (`plan/impl/IMP-70-VALIDATION.md` §9~§12,
//! `PLAN.md` S8 §G). They are equally pure — no clock, no I/O.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod alert;
pub mod availability;
pub mod config;
pub mod error;
pub mod event;
pub mod fault;
pub mod holdout;
pub mod lake_pins;
pub use stock_ipc as ipc;
pub mod lifecycle;
pub mod no_trade;
pub mod pressure;
pub mod promotion;
pub mod queue;
pub mod reaper;
pub mod release;
pub mod replay;
pub mod restore;
pub mod schedule;
pub mod sla;
pub mod soak;
pub mod supply_chain;
pub mod tape;
pub mod trial;
pub mod uncertainty;

pub use availability::{
    AvailabilityBreach, AvailabilityViolation, RowAvailability, RowAvailabilityDraft, Selection,
    select_trainable,
};
pub use error::IpcError;
pub use error::{ReleaseError, RuntimeError, TapeError, TrialError};
pub use holdout::{
    AccessPurpose, Actor, HoldoutAccess, HoldoutLedger, HoldoutStatus, OpenBudget, ResultRef,
    VERSION_AXES, VersionTuple,
};
pub use no_trade::{
    CapitalDenial, Counterfactual, ForwardOutcome, NoTradeKey, NoTradeMemory, NoTradeReason,
    NoTradeRecord, NoTradeRecordDraft, R_MULTIPLE_BP_PER_R,
};
pub use promotion::{
    COHORT_MAX_TOP_TRADE_SHARE, COHORT_MIN_CLOSED, COHORT_MIN_DISJOINT, CalibrationRef,
    ChampionSlot, ChampionState, CohortGate, DataCoverage, FillModelCalibration, GateAxis,
    MINBTL_FIVE_YEAR_MAX_CONFIGS, MINBTL_TWO_YEAR_MAX_CONFIGS, MinBtl, PassSet, PromotionEvidence,
    PromotionEvidenceParts, ReleaseBundleId, RiskMetrics, ShadowArm, ShadowSummary,
    TIER1_MAX_MDD_K, TIER1_MIN_CLOSED, TIER2_MAX_PBO, TIER2_MIN_DSR, TIER2_MIN_SHARPE, TierGate,
    TierVerdict, UntouchedResult, Withheld,
};
pub use release::{
    AcceptanceCheck, AcceptanceStatus, ArtifactEvidence, ArtifactName, ChangeKind, CheckId,
    CheckOutcome, CheckOwner, CheckRecord, CheckRecordDraft, CheckRegistry, CheckStatus,
    DeploymentRevision, EvidenceRef, GateItem, GateReport, ImpactAxis, ImpactGraph, ImpactSet,
    ImplementationPath, LadderStage, LiveReadyDryFailure, LiveReadyDryItem,
    PLATFORM_ACCEPTANCE_SCHEMA_ID, Platform100Item, PlatformAcceptance, PlatformAcceptanceWire,
    ROLLBACK_STEPS, ReleaseBundle, ReleaseBundleDraft, RequirementRef, RollbackAction,
    RollbackPlan, RollbackProgress, RollbackStep, ShadowCompleteItem, TestId,
};
pub use replay::{
    DatasetRestore, DatasetRestoreDraft, DeterminismFailure, DeterminismVerdict, InputSnapshot,
    NotComparableReason, ReplayHash, ReplayHashDraft, ReplayHashInput, ReplayMode, ReproCapsule,
    ReproCapsuleDraft,
};
pub use tape::{
    CapitalOpening, DecisionStep, DecisionTape, NumericObservation, NumericTolerance, StepItem,
    StepKind, TapeDiff, TapeLink, TerminalAccounting, assemble_paths,
};
pub use trial::{
    BarStatus, CensorReason, DataRole, ExecutionSpecHash, IntervalMeta, LABEL_GENERATOR_VERSION,
    LabelBar, LabelGeneratorVersion, LabelOutcome, LabelPriceBasis, LabelSide, LabelSpec, Labelled,
    PackagePin, PurgeEmbargoSpec, PurgeReason, PurgeResult, Registered, RngAlgorithmVersion,
    StreamPartitionVersion, TimeRange, TrialId, TrialRegistry, TrialSpec, TrialSpecDraft,
    TrialSpecHash, label, purge,
};
pub use uncertainty::{
    CI_Z_95, ClusterProfile, DsrInput, EULER_MASCHERONI, MethodVersion, Pbo, SHRINKAGE_K, SectorId,
    TradeSample, TradeSampleDraft, UNCERTAINTY_METHOD_VERSION, UncertaintyReport,
    standard_normal_cdf, standard_normal_quantile,
};
pub mod human;
