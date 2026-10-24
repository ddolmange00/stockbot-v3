//! The instrument page's company report (`plan/impl/COMPANY-REPORT.md`): the queue between the
//! keyless desk and the report worker, the worker (`stock-surface report-worker`), its engine
//! (Claude Messages API), prompt, configuration and the public-data bundle it writes from.
//!
//! The report is the owner's LLM opinion. Nothing in `composition/` or `stock-runtime` reads it
//! (AGENTS §3; `tests/report_isolation.rs` keeps it so), and only public company data leaves the
//! process (AGENTS §4).

pub mod bundle;
pub mod config;
pub mod engine;
pub mod opinion;
pub mod prompt;
pub mod queue;
pub mod worker;
