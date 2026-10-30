//! `stock-features` — the feature layer: the values the judgment layer's predicates read, one
//! column per feature over all subjects of a tick (`docs/research/2026-10-14-feature-layer-design.md`,
//! 8f 2026-10-14; the predicate table `docs/research/2026-10-14-feature-predicates.md`; contract
//! `plan/impl/STAGE-BOUNDARIES.md` §1, §3).
//!
//! # One tick
//!
//! ```text
//! the host's subjects (a held lot, a candidate; KR/US) with their anchors (SubjectAnchors —
//! copies of judgment-layer state the windows start from)
//!   → FeatureLayer::subject_columns(names, subjects, as_of)
//!     → one Column per name (stock_strategy::eval): Number (Fixed, the subject's price scale or
//!       the feature's own), Bool (Kleene, the kernel columns — order patterns the guard
//!       language cannot write), Code (the closed state sets)
//!     → the cause of every undecidable cell, by (name, subject): an INPUT_* or FEATURE_* family
//!       code of the reason registry
//!   → the host's MatrixInput → stock_judge AtomMatrix::build (every comparison is a predicate
//!     definition there, never here)
//! ```
//!
//! Every value is as known at [`AsOf`]: a bar once completed and available, a fact once
//! available, its latest revision; a value the layer cannot vouch for is undecidable with its
//! cause, never zero or false.
//!
//! # Families
//!
//! The catalogue names every column the predicate table supplies, with its kind and its U
//! meaning's cause; a family fills a column's cells from the [`Sources`] (`families`), and a
//! column whose family is not built yet answers undecidable with
//! `FEATURE_NOT_BUILT{feature=<name>}` — a gap that says what it is, never a value. Which columns
//! are built is the families' dispatch (`families::make`).
//!
//! # Lanes
//!
//! The completed-bar history the kernels read ([`lanes`]: the bar store, the derived and weekly
//! lanes) takes its facts through [`lanes::BarFact`] — what the lanes read of a fact, which the
//! host implements over its stream facts — so the layer never names the stream's types. The
//! regular-volume lane ([`regular_sessions`]: past sessions' regular totals, the RVOL baselines
//! and the X-1 floors) reads past sessions through [`regular_sessions::RegularSessionSource`],
//! which the host implements over its lake.
//!
//! # What is not here
//!
//! No comparison of a predicate (the judgment layer's definitions), no judgment-layer state (its
//! copies arrive as [`SubjectAnchors`]), no import of stock-judge, stock-host or stock-stream.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod anchors;
pub mod catalogue;
pub mod disclosure_readings;
mod families;
pub mod kr_flow;
pub mod lanes;
pub mod plan;
pub mod regime_window;
pub mod regular_sessions;
pub mod score_geometry;
pub mod score_inputs;
pub mod score_supply;
pub mod sector_context;
pub mod sources;
pub mod supply;

pub use anchors::{
    BreakoutBar, BrokenBand, DecisionPrice, ScoreInputs, SetupContext, Subject, SubjectAnchors,
    params,
};
pub use catalogue::{CATALOGUE, ColumnKind, ColumnSpec, NumberScale, Provision, spec};
pub use families::invalid::PULLBACK_WINDOW;
pub use families::volume;
pub use families::{
    TRUTH_AHEAD_NS, TRUTH_MAX_AGE_NS, VI_MAX_AGE_NS, VI_MEASURED_WINDOW_KST_S, VI_RESUME_NS,
    VI_RUN_GAP_MEASURED_NS, VI_RUN_GAP_NS, truth_admits_new_risk, vi_run_continues,
};
pub use plan::plan;
pub use score_supply::{ScoreSupply, score_supply};
pub use sources::{
    BookDepth, BookFlow, DesignationSource, DisclosureFeed, DisclosureSource, ExtendedMinute,
    ExtendedTape, FactSnapshot, FeatureAnswer, FlowMinute, HeldBar, IndexLane, InvestorCell,
    InvestorFlow, KrFlows, ListReceipt, MarginBalances, MarginPoint, MinuteFlow, OpenEstimate,
    OpenEstimateGap, OpenEstimateSource, QuoteObservation, RankLine, RankState, RankUnknown,
    RankView, RsInputs, SecReceipt, SectorIndexBook, SectorIndexRow, SectorIndexState,
    SectorIndexes, SectorPeers, SectorPick, SessionActivity, SessionFlow, Sources, TodBaseline,
    TodProfiles, TruthStamp, ViObservation, ViObserved, ViSource, knowable_minutes,
};
pub use supply::{
    AsOf, DesignationExplanation, DisclosureExplanation, FeatureError, FeatureLayer,
    MarketEventExplanation, QuoteExplanation, SubjectExplanation, Supplied, Supply,
    TruthExplanation, ViExplanation,
};
