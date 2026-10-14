//! Single non-UI data/strategy/execution composition. Inject adapters at the
//! boundary; health and decisions are always derived from common truth.
pub mod acc_inputs;
mod bars;
mod boot;
pub mod candidate_tags;
pub mod counterfactual;
pub mod daily_values;
pub mod derive;
pub mod derive_acc;
pub mod derive_basis;
pub mod derive_grade;
pub mod derive_reference;
pub mod derive_regime;
pub mod derive_sector;
pub mod derive_tiers;
pub mod disclosure;
pub mod discovery;
mod dispatch;
pub mod extended_tape;
pub mod forecast_inputs;
pub mod gate_preview;
pub mod hot_set;
pub mod human;
mod identity;
mod input;
pub mod kr_flow;
pub mod lake_daily;
pub mod lake_intraday;
pub mod lake_tail;
pub mod lane_cause;
pub mod latency;
pub mod liquidity_floor;
pub mod manage;
pub mod nav_history;
pub mod plan;
pub mod quotes;
pub mod ranks;
pub mod regime_basis;
pub mod regular_sessions;
pub mod rest_coverage;
pub mod runner;
pub mod runner_facts;
pub mod runner_inputs;
pub mod scan;
pub mod score_geometry;
pub mod score_inputs;
pub mod sector_index;
pub mod setup_priority;
mod source;
mod truth;
pub mod universe_gate;
pub mod us_universe_gate;
pub mod valuation;
pub mod vi;
pub use bars::{
    Admitted, BarInputWindow, BarProvenance, BarRejected, BarStore, BarsUnavailable, CompletedBar,
    RevisionRecord, WarmupState, bar_timeframe, interval_ns,
};
pub use boot::{
    BootDocument, BootInputs, CalendarInput, KrCalendarInput, UsCalendarInput, session_revision,
};
pub use dispatch::{
    DecisionEvidence, DryExecution, ExecutionEvidence, ExecutionInputs, ExecutionReadAdapter,
    PlannedOrder, RunEvidence, StrategyDispatch, StrategyKernel, verify_parity,
};
pub use input::{RecordedInput, RuntimeInput};
pub(crate) use source::at_market_scale;
pub use source::{
    IngestClock, LakeReplaySource, MarketSource, REPLAY_MAX_ROWS, SourceDrain, SourceError,
    SourceProvenance, UniverseScope, drain_source,
};
pub use truth::DerivedRoute;
pub use truth::{
    Admission, CommonTruth, CoveredSession, RollupCheckpoint, RuntimeComposition,
    StoredTruthCheckpoint, StreamCheckpoint, TruthCheckpointDelta, TruthLaneCheckpoint, TruthView,
};

#[derive(Debug, thiserror::Error)]
pub enum CompositionError {
    #[error("composition: {0}")]
    Contract(String),
    #[error(transparent)]
    Provider(#[from] stock_provider::error::ProviderError),
    #[error(transparent)]
    Runtime(#[from] stock_runtime::RuntimeError),
    #[error(transparent)]
    Calendar(#[from] stock_data::error::KernelError),
    #[error(transparent)]
    Stream(#[from] stock_stream::error::StreamError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, CompositionError>;
