//! Stage-1 analysis of every listed instrument — `plan/UI.md` §19 "1단".
//!
//! The desk's per-instrument analysis documents (`data/observe/company_analysis/<M>_<S>.json`)
//! are produced one symbol at a time with dozens of provider calls each (KR: OpenDART 30+ and
//! KIS 40+; US: Finnhub 5–6 and SEC several), so fewer than a thousand instruments ever had
//! one. Stage 1 covers **every** instrument of a market from sources whose call count does not
//! grow with the number of instruments, and computes them all at once:
//!
//! 1. the collector (`scripts/ops/data_jobs/analysis_universe.py`) gathers what the old desk
//!    already holds (KIS masters, DART full-statement cache, SEC compact facts, CIK map, NASDAQ
//!    directory/screener) and fills the rest from bulk sources (KRX Open API daily board, OpenDART
//!    multi-company main accounts, SEC companyfacts) into a SQLite staging file;
//! 2. [`ingest`] commits the staged rows to the analysis lake (`instrument_reference.v1`,
//!    `fundamental_periods.v1/v2`, `stock_lake::analysis_schema`) — same generation/manifest rules as
//!    every lake dataset, restatements appended as new revisions;
//! 3. [`compute`] reads the D1 bars of the canonical lake plus those two datasets and writes
//!    `analysis_universe.v3` (one row per instrument) and `analysis_evaluations.v1` (one row per
//!    instrument and metric) for the latest completed session.
//!
//! The indicators are the `stock_data` kernels (the canonical implementations the Python
//! producer mirrors), the verdicts follow `stockbot/analysis/metric_evaluations.py` rule for rule
//! (`evaluate`, pinned by a golden generated from the Python module), and [`read`] serves one
//! instrument's rows to `stock-surface` without re-computing anything.

pub mod acc_inputs;
pub mod adjust_check;
pub mod ai_measure;
pub mod analysis_receipt;
pub mod artifacts;
pub mod bars;
pub mod business_us;
pub mod capture;
pub mod charts;
pub mod company_kr;
pub mod company_news;
pub mod company_us;
pub mod compute;
pub mod consensus;
pub mod core_screen;
pub mod customers_us;
pub mod daily_view;
pub mod dart_filings;
pub mod dart_grid;
pub mod dart_tables;
pub mod deep;
pub mod dilution;
pub mod docstore;
pub mod edge;
pub mod error;
pub mod evaluate;
pub mod feature_commit;
pub mod filing_findings;
pub mod filings;
pub mod fiscal_calendar;
pub mod grade_inputs;
pub mod ingest;
pub mod ixbrl;
pub mod junk;
pub mod knowledge;
pub mod kr_cash_merger;
pub mod kr_daily_match;
pub mod kr_etf_holdings;
pub mod macro_window_feature;
pub mod market_breadth;
pub mod news_activity;
pub mod news_purge;
pub mod news_relevance;
pub mod news_tone;
pub mod nport;
pub mod nport_models;
pub mod nport_sector;
pub mod ownership;
pub mod piotroski;
pub mod price_basis;
pub mod provider_cache;
pub mod py_compat;
pub mod read;
pub mod relations_kr;
pub mod relations_lake;
pub mod report;
pub mod risk_factors;
pub mod scan_setups;
pub mod score_formulas;
pub mod scores;
pub mod screen_inputs;
pub mod screen_sources;
pub mod sec_13f;
pub mod sec_documents;
pub mod sec_facts;
pub mod sec_filings;
pub mod sec_ftd;
pub mod sec_schedule13;
pub mod segments_kr;
pub mod segments_lake;
pub mod segments_us;
pub mod selection;
pub mod setup_events;
pub mod setup_facts;
pub mod staging;
pub mod statements;
pub mod story_inputs;
pub mod table;
pub mod tag_edge;
pub mod theme_baskets;
pub mod time;
pub mod us_core_screen;
pub mod us_core_screen_forward;
pub mod us_official_records;
pub mod valuation;
pub mod valuation_inputs;

pub use error::AnalysisError;

/// Lake root of the analysis datasets, below the data root.
pub const ANALYSIS_LAKE: &str = "lake/analysis";
/// Lake root of the canonical datasets (bars), below the data root.
pub const CANONICAL_LAKE: &str = "lake/canonical";
/// Writer identity of every commit this crate makes.
pub const WRITER_ID: &str = "stock_analysis";
/// Version of the stage-1 computation rules (series break, valuation bases, sources order).
/// `2026-10-19.1`: a KOSDAQ name's beta and volatility read the lake's `KOSDAQ` composite lane as
/// known at the run (`compute::KR_KOSDAQ_LANE`), not the desk's state file (G2-T4 LOW 7) — the same
/// inputs may give other values, so the version moves with it (AGENTS §3).
/// `2026-10-26.1`: `atr14` · `sma*` · `bb_*` are stored in price units — they were divided by the
/// bar scale twice (US 1e4 too small), which the trend and ATR axes of the scores then read.
pub const COMPUTE_RULE_VERSION: &str = "analysis-universe.2026-10-26.1";
