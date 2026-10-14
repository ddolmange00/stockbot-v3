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
//! # Skeleton (the S6 compile contract)
//!
//! The catalogue names every column the predicate table supplies, with its kind and its U
//! meaning's cause; the families fill their values before the S7 replay. Until then a column
//! answers undecidable with `FEATURE_NOT_BUILT{feature=<name>}` — a gap that says what it is,
//! never a value.
//!
//! # What is not here
//!
//! No comparison of a predicate (the judgment layer's definitions), no judgment-layer state (its
//! copies arrive as [`SubjectAnchors`]), no import of stock-judge, stock-host or stock-stream.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod anchors;
pub mod catalogue;
pub mod plan;
pub mod supply;

pub use anchors::{BreakoutBar, BrokenBand, Subject, SubjectAnchors};
pub use catalogue::{CATALOGUE, ColumnKind, ColumnSpec, NumberScale, Provision, spec};
pub use plan::plan;
pub use supply::{AsOf, FeatureError, FeatureLayer, Sources, Supplied};
