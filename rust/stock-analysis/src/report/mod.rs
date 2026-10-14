//! The instrument page's company report (`plan/impl/COMPANY-REPORT.md`): the contract types of the
//! public-data bundle the code builds and of the stored report document, the layout every bundle
//! takes (its sections' tables, rows, columns and cell kinds — the desk's contract), and the
//! deterministic checker that holds every sentence the LLM wrote against that bundle.
//!
//! Nothing here calls a network or reads a clock: the report worker (`stock-host`
//! `report::worker`) builds the bundle, calls the engine and stores the document; this module
//! decides only what a sentence may say. The report is the owner's LLM opinion and never an input
//! of the runner (AGENTS §3).

pub mod checker;
pub mod contract;
pub mod layout;
pub mod numbers;
pub mod store;
