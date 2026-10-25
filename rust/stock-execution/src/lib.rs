//! `stock-execution` — pure execution kernel (S8 D ③, ladder 40).
//!
//! What lives here is the part of `STRATEGY.md` §14 that can be stated without
//! a broker on the other end: the order state machine over
//! [`stock_domain::execution::OrderState`], execution preflight, the
//! idempotency key, broker error classification, intent netting, fill
//! attribution and the reconciliation FSM. Everything is a pure transition:
//! no network, no filesystem, no clock (`plan/impl/IMP-CODE-RULES.md` §4).
//! Broker submit/cancel/reconcile I/O belongs to `stock-execd` (later slice).
//!
//! Vocabulary is not redeclared here. `OrderState` and its transition table
//! come from `stock-domain`; `Side`, `Qty`, `Price` and the position intent come
//! from `stock-position`/`stock-domain`. Transport types (`ipc_domain::*V1`,
//! prost `ipc::*`) are never used as execution-domain types
//! (`IMP-CODE-RULES` §1).
//!
//! Module map (`plan/impl/IMP-40-LIFECYCLE.md` §9–§18):
//! - [`order`]        — `OrderRecord` + `reduce_order` (§11, §13; conservation)
//! - [`fill`]         — one fill-identity definition, shared by both dedup
//!   ledgers (IN-0053)
//! - [`idempotency`]  — stable `IdempotencyKey` (§9, CODE-RULES §7)
//! - [`broker_error`] — `BrokerErrorClass` and the next-action policy (§12)
//! - [`mod@preflight`] — `preflight()` permit/deny (§10)
//! - [`netting`]      — intent netting, attribution layers (§15, STRATEGY §14)
//! - [`attribution`]  — fill attribution ledger (STRATEGY §14)
//! - [`lot`]          — `PositionLot` vs broker net position (§14)
//! - [`reconcile`]    — reconciliation FSM + orphan broker state (§18, STRATEGY §14)
//! - [`bridge`]       — the adapters that join those modules' local input views
//!
//! One module answers a different question (`IMP-80-SHADOW.md` §3–§7, ladder
//! 80): [`fill_model`] is the `EXECUTION_SHADOW` counterfactual — given an
//! intent and a tape of market evidence, what would have filled, in three arms
//! (ideal / realistic / stressed). It has no broker either; it stands beside
//! the chain above rather than inside it, because in Shadow it *replaces* the
//! broker adapter and in live it does not run at all (`IMP-80` §2).
//! [`shadow`] is that module's consumer: the `IMP-80` §13 result schema a
//! [`fill_model::FillOutcome`] becomes, and the §12 old-Python-vs-Rust
//! divergence ledger whose acceptance is "사유 없는 divergence 0".
//! [`performance`] reads the ledger after the fact — closed-lot aggregates and
//! the drawdown of a sealed equity curve — and decides nothing.
//!
//! # How the modules join up
//!
//! Each module above was written against the narrowest input it needs, so none
//! of them names another's type. [`bridge`] is the only place that knows the
//! whole chain, and it holds nothing but total field mappings:
//!
//! ```text
//! StrategyIntent ──net_intents──▶ BrokerOrder
//!                                      │ OrderIntent::from_broker_order
//!                                      ▼
//!                                 OrderIntent ──PreflightIntent::from_order_intent──▶ preflight()
//!                                      │ OrderRecord::new + reduce_order
//!                                      ▼
//!                   OrderEvent::Fill ──BrokerFill::from_fill_event──▶ allocate_fill ──▶ LotLedger
//!                                      │ ExpectedOrder::from_record
//!                                      ▼
//!                                 ExpectedOrder ──classify(·, BrokerOrderView)──▶ ReconcileFinding
//!
//! LocalLot + BrokerHolding ──classify_holdings──▶ OwnershipReport
//!                                      │ PositionTruth::from_ownership
//!                                      ▼
//!                                 PositionTruth ─────────────────────────────▶ preflight()
//! ```
//!
//! The second line closes the loop: what reconciliation concluded about a
//! holding is what the gate refuses to trade over (`STRATEGY.md` §14
//! `UNKNOWN_RECONCILED`, IMP-40 §18).
//!
//! There is deliberately no function here that *runs* that chain: sequencing,
//! persistence and broker I/O belong to `stock-runtime`/`stock-execd`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod attribution;
pub mod bridge;
pub mod broker_error;
pub mod corporate;
pub mod error;
pub mod fill;
pub mod fill_model;
pub mod idempotency;
pub mod lot;
pub mod netting;
pub mod order;
pub mod performance;
pub mod preflight;
pub mod reconcile;
pub mod shadow;

pub use attribution::{
    AllocationRule, AttributionError, BrokerFill, FillAllocator, UNNAMED_FILL_PREFIX,
    VirtualFillAllocation, allocate_fill, is_unnamed_fill_id, unnamed_fill_id,
};
pub use broker_error::{
    BROKER_ERROR_TAXONOMY_VERSION, BrokerAction, BrokerErrorClass, BrokerErrorTaxonomyIdentity,
    RetryPolicy, current_broker_error_taxonomy_identity, next_action,
};
pub use error::ExecutionError;
pub use fill::{
    FILL_FACT_FIELDS, FillFacts, FillFactsError, FillLedger, FillLedgerError, FillVerdict,
};
pub use fill_model::{
    Arm, CancelCause, FeeSchedule, FillContext, FillIntent, FillKind, FillModel, FillModelError,
    FillOutcome, IdealFillModel, MarketPath, MarketPoint, PPM, Ppm, PrecisionTier, QuoteSnapshot,
    REALISTIC_FILL_RULE_ID, RealisticFillModel, Reason, Remainder, SessionPhase, SimFill,
    StressProfile, StressedFillModel, Trade, TradeOrigin, impact_ppm,
};
pub use idempotency::{IDEMPOTENCY_RULE_ID, IdempotencyDisposition, IdempotencyKey};
pub use lot::{
    CorporateActionApplied, LotApplied, LotError, LotId, LotLedger, LotRebase, LotReconcile,
    LotRestated, PIN_FIELDS, PositionLot,
};
pub use netting::{
    AccountKey, BrokerOrder, CancelIntent, ExecutedAllocation, IntentAttribution, IntentId,
    InternalNetted, NettingError, NettingResult, NettingWarning, StrategyId, StrategyIntent,
    dedup_cancels, net_intents,
};
pub use order::{
    ExecutionEffect, ExecutionReason, OrderEvent, OrderIntent, OrderKind, OrderRecord,
    OrderSession, PackagePin, ScenarioPin, TimeInForce, Transition, reduce_order,
};
pub use preflight::{
    ApprovalEvidence, BrokerSnapshot, BrokerVenue, CHECK_COUNT, CapitalAccountSnapshot, CheckId,
    DenyReason, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, InstrumentStatus, MarketState, PaperVenue,
    PaperVenueAuthority, PositionTruth, PreflightClock, PreflightDeny, PreflightIntent,
    PreflightOrderKind, PreflightPermit, PreflightQuote, PriceBand, Route, StaleThresholds,
    WARN_TIER_NS, Warn, preflight, preflight_with_paper,
};
pub use reconcile::{
    BrokerHolding, BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress,
    HoldingOwnership, LagBudget, LocalLot, MismatchCause, OrderKey, OwnershipReport,
    OwnershipStatus, ReconcileAction, ReconcileActionKind, ReconcileError, ReconcileEvidence,
    ReconcileFinding, classify, classify_holdings,
};
pub use shadow::{
    AxisDetail, DIVERGENCE_LEDGER_RULE_ID, DecisionSide, DivergenceAxis, DivergenceExplanation,
    DivergenceLedger, DivergenceLedgerRecord, DivergenceReason, DivergenceVerdict, Engine,
    ExplanationRow, ModelVersions, ShadowDivergence, ShadowError, ShadowTradeResult,
    classify_divergence, shadow_acceptance,
};
