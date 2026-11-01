//! The instrument page's company report (`plan/impl/COMPANY-REPORT.md`): the queue between the
//! keyless desk and the report worker, the worker (`stock-surface report-worker`), its engine
//! (Claude Messages API), prompt, configuration and the public-data bundle it writes from.
//!
//! The report is the owner's LLM opinion. Nothing in `composition/` or `stock-runtime` reads it
//! (AGENTS §3; `tests/report_isolation.rs` keeps it so), and only public company data leaves the
//! process (AGENTS §4).
//!
//! [`select`] is the one LLM output the runner reads (정민님 2026-11-01, the candidate pipeline's
//! ④ AI final selection): its own store and the `ai_selection.v1` file of a market-session
//! (`stock_strategy::playbook::ai_selection`), never this module's queue or reports. It only
//! narrows the stock-grade S/A candidates; the runner trades the rule when it gives no verdict.

pub mod bundle;
pub mod config;
pub mod engine;
pub mod insight;
pub mod prompt;
pub mod queue;
pub mod select;
pub mod worker;
