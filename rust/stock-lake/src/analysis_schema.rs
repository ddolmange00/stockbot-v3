//! The analysis lake datasets (`rust/stock-analysis`, `plan/UI.md` §19 "1단") — the stage-1 inputs and results,
//! the deep analyses, and the disclosure documents, digests and provider responses the deep producer keeps.
//!
//! They live under their own lake root (`data/lake/analysis`), beside `canonical` and
//! `features`, because their identity column is the **raw venue ticker** of the bars they are
//! computed from (`id-scheme:raw`, the same scheme `bars` carries today) and not the
//! symbol-master id the canonical source datasets require
//! (`stock_domain::canonical::is_canonical_instrument_id`). When a symbol master is minted,
//! these datasets move with `bars`; until then a raw ticker must not be written into
//! `fundamentals.v1`, and these datasets are where the analysis inputs and results live.
//!
//! As with [`crate::schema::quotes_schema_v1`], the field lists live in this crate: the writer
//! and reader are `stock-analysis`, and nothing outside it builds these batches. Every value a
//! source did not give is `NULL` — never `0`, never an empty string.
//!
//! | dataset | version | grain (commit key) | partition |
//! |---|---|---|---|
//! | `instrument_reference` | `instrument_reference.v1` | instrument · as-of date · source · revision | `market=<M>/period=<YYYY-MM>` (as-of month) |
//! | `fundamental_periods` | `fundamental_periods.v1` | instrument · period · source revision · revision | `market=<M>` |
//! | `analysis_universe` | `analysis_universe.v1` | instrument · as-of date | `market=<M>/date=<YYYY-MM-DD>` |
//! | `analysis_evaluations` | `analysis_evaluations.v1` | instrument · as-of date · metric | `market=<M>/date=<YYYY-MM-DD>` |
//! | `analysis_deep` | `analysis_deep.v1` | instrument · analysis id | `market=<M>/bucket=<NN>` (symbol bucket, `stock_analysis::deep::bucket_of`) |
//! | `filing_documents` | `filing_documents.v1` | receipt · parser revision | `market=<M>/bucket=<NNNN>` (receipt hash, 1,024) |
//! | `filing_digests` | `filing_digests.v1` | receipt · record sha256 | `market=<M>/month=<YYYY-MM>` |
//! | `provider_cache` | `provider_cache.v1` | cache key (replaced when written again) | `source=<S>/kind=<K>/bucket=<NNNN>` |
//! | `chart_series` | `chart_series.v1` | bar set id | `bucket=<NNN>` (id hash) |
//! | `chart_latest` | `chart_latest.v1` | market · symbol · interval (replaced when moved) | `scope=all` |
//! | `analysis_scores` | `analysis_scores.v1` | instrument (replaced when written again) | `market=<M>/bucket=<NN>` |
//! | `edge_events` | `edge_events.v1` | instrument · segment · kind · side · condition · anchor · ordinal · event instant (replaced per run) | `market=<M>` |
//! | `edge_stats` | `edge_stats.v1` | scope · kind · side · condition (replaced per run) | `market=<M>` |
//! | `core_screen` | `core_screen.v1` | trading date (replaced when screened again) | `market=<M>/date=<YYYY-MM-DD>` |
//! | `core_screen_rows` | `core_screen_rows.v1` | rank (the partition replaced whole per screen) | `market=<M>/date=<YYYY-MM-DD>` |
//! | `tag_edge_obs` | `tag_edge_obs.v1` | candidate (replaced per run) | `market=<M>` |
//! | `tag_edge_stats` | `tag_edge_stats.v1` | layer · rank (replaced per run; `HEAD` row = the run) | `market=<M>` |
//! | `acc_inputs` | `acc_inputs_rows.v1` | row key (scope · instrument · input; one immutable partition per run) | `market=<M>/snapshot=<as_of_date>.<produced_at_ns>` |
//! | `mover_capture` | `mover_capture.v1` | instrument (the partition replaced whole per run) | `market=<M>/date=<session>` |
//! | `ai_selection_outcome` | `ai_selection_outcome.v1` | row key (session · symbol · setup · horizon · variant; the partition replaced whole per run; `HEAD` row = the run) | `market=<M>` |
//! | `card_day` | `card_day.v1` | candidate · source · computed instant · part · ordinal (rows only added; the runner's merge of the committed partition) | `market=<M>/date=<session>` |
//! | `statements` | `statements.v1` | instrument · period end · quarter · basis · scope · line · source revision (the partition replaced whole per run) | `market=<M>/bucket=<NN>` (symbol hash, `stock_analysis::statements::bucket_of`) |
//! | `sec_facts` | `sec_facts.v1` | instrument · taxonomy · tag · unit · period · accession (a filer's rows replaced whole per fetch) | `market=US/bucket=<NN>` (the statements' bucket of the instrument) |
//! | `consensus` | `consensus.v1` | instrument · kind · period · metric · statistic · firm · observed day · source revision (the partition replaced whole per run) | `market=<M>/bucket=<NN>` (the statements' bucket of the instrument) |
//! | `sec_13f_filings` | `sec_13f_filings.v1` | accession (the window replaced whole per release) | `market=US/window=<start>_<end>` (the data set's filing window) |
//! | `sec_13f_holdings` | `sec_13f_holdings.v1` | CUSIP · accession (as its window) | `market=US/window=<start>_<end>/bucket=<NN>` (CUSIP hash, `stock_analysis::sec_13f::bucket_of`) |
//! | `sec_ftd_balances` | `sec_ftd_balances.v1` | settlement day · CUSIP · symbol (the file replaced whole per release) | `market=US/half=<YYYYMM><a\|b>` |
//! | `us_official_records` | `us_official_records.v1` | ticker · record id (records and reads merged per run; a record keeps its first receipt) | `market=US/source=<ctgov\|openfda\|usaspending>` |
//! | `company_news` | `company_news.v1` | ticker · item key (items and reads merged per pass; an item keeps its first receipt) | `market=<US\|KR>/month=<YYYY-MM>/bucket=<NN>` (the statements' bucket of the ticker) |
//! | `dart_filings` | `dart_filings.v1` | row key (filings and reads merged per run; a filing keeps its first receipt) | `market=KR/month=<YYYY-MM>` (the receipt day's) |
//! | `sec_filings` | `sec_filings.v1` | CIK · accession (listings merged per run; a filing keeps its first sighting) | `market=US/bucket=<NN>` (CIK mod 64) |
//! | `sec_filers` | `sec_filers.v1` | CIK · read instant (one row per submissions read, never replaced) | `market=US/bucket=<NN>` (CIK mod 64, as `sec_filings`) |
//! | `sec_documents` | `sec_documents.v1` | CIK · accession · document (appended once — a filing's files never change) | `market=US/bucket=<NNNN>/year=<YYYY>` (CIK mod 1,024 · the filing year: one filer's documents of a year together) |
//! | `sec_schedule13` | `sec_schedule13.v1` | CIK · accession (one row per structured Schedule 13D/G as parsed; a parser revision replaces it) | `market=US/bucket=<NN>` (CIK mod 64, as `sec_filings`) |

use arrow::datatypes::{DataType, Field, Schema};
use std::sync::Arc;

/// Original disclosure documents (OpenDART `document.xml`, extracted), one row per receipt and
/// parser revision.
pub const FILING_DOCUMENTS_DATASET: &str = "filing_documents";
/// First contract of [`FILING_DOCUMENTS_DATASET`].
pub const FILING_DOCUMENTS_V1: &str = "filing_documents.v1";
/// Local-LLM digests of disclosure documents, one row per receipt and record.
pub const FILING_DIGESTS_DATASET: &str = "filing_digests";
/// First contract of [`FILING_DIGESTS_DATASET`].
pub const FILING_DIGESTS_V1: &str = "filing_digests.v1";
/// Provider response cache (OpenDART list/statement/governance responses), one row per key.
pub const PROVIDER_CACHE_DATASET: &str = "provider_cache";
/// First contract of [`PROVIDER_CACHE_DATASET`].
pub const PROVIDER_CACHE_V1: &str = "provider_cache.v1";
/// Immutable chart bar sets the producers pinned (`chart_series.v1` documents), one row per
/// `bar_set_id`.
pub const CHART_SERIES_DATASET: &str = "chart_series";
/// First contract of [`CHART_SERIES_DATASET`].
pub const CHART_SERIES_V1: &str = "chart_series.v1";
/// The latest chart of each instrument and interval (a pointer to a [`CHART_SERIES_DATASET`] row).
pub const CHART_LATEST_DATASET: &str = "chart_latest";
/// First contract of [`CHART_LATEST_DATASET`].
pub const CHART_LATEST_V1: &str = "chart_latest.v1";
/// Horizon scores, sleeves and metric verdicts stored per instrument (the `analysis_scores`
/// producer's `company_analysis_scores.v1` documents), one row per instrument.
pub const ANALYSIS_SCORES_DATASET: &str = "analysis_scores";
/// First contract of [`ANALYSIS_SCORES_DATASET`].
pub const ANALYSIS_SCORES_V1: &str = "analysis_scores.v1";
/// Immutable previous/current score receipts, keyed by instrument and document digest.
pub const ANALYSIS_SCORES_HISTORY_DATASET: &str = "analysis_scores_history";
/// Same physical columns as scores, with append-only receipt identity.
pub const ANALYSIS_SCORES_HISTORY_V1: &str = "analysis_scores_history.v1";
/// Original research and decision-packet documents, appended before latest-cache publication.
pub const ANALYSIS_ARTIFACTS_DATASET: &str = "analysis_artifacts";
/// First archive contract; capture clock is never backdated to a document's cutoff.
pub const ANALYSIS_ARTIFACTS_V1: &str = "analysis_artifacts.v1";
/// Cooperating knowledge publisher observations, preserving every attempted revision.
pub const KNOWLEDGE_EVENTS_DATASET: &str = "knowledge_events";
/// Original summary bytes and separate preparation/publication observations.
pub const KNOWLEDGE_EVENTS_V1: &str = "knowledge_events.v1";
/// The instrument page's company reports (`plan/impl/COMPANY-REPORT.md`), one row per report.
pub const COMPANY_REPORT_DATASET: &str = "company_report";
/// First contract of [`COMPANY_REPORT_DATASET`].
pub const COMPANY_REPORT_V1: &str = "company_report.v1";
/// The missed-movers producer's rows (`stock-analysis capture`, TRADING-PIPELINE §16 B).
pub const MOVER_CAPTURE_DATASET: &str = "mover_capture";
/// First contract of [`MOVER_CAPTURE_DATASET`].
pub const MOVER_CAPTURE_V1: &str = "mover_capture.v1";
/// What the AI final selection's verdicts were worth (`stock-analysis ai-measure`, DESK-1101 §4-9):
/// one row per verdict × horizon × variant and a `HEAD` row.
pub const AI_SELECTION_OUTCOME_DATASET: &str = "ai_selection_outcome";
/// First contract of [`AI_SELECTION_OUTCOME_DATASET`].
pub const AI_SELECTION_OUTCOME_V1: &str = "ai_selection_outcome.v1";
/// Every card the runner graded, A to D, with its score breakdown (`stock-host`
/// `composition/card_tape.rs`, owner 2026-11-03): one row per card × component.
pub const CARD_DAY_DATASET: &str = "card_day";
/// First contract of [`CARD_DAY_DATASET`].
pub const CARD_DAY_V1: &str = "card_day.v1";
/// The full financial statements (`stock_analysis::statements`, RPT-N1): one row per period ×
/// line × revision.
pub const STATEMENTS_DATASET: &str = "statements";
/// First contract of [`STATEMENTS_DATASET`].
pub const STATEMENTS_V1: &str = "statements.v1";
/// The SEC XBRL company facts the statements read (`stock_analysis::sec_facts`, RPT-N1): one row
/// per instrument × fact × filing.
pub const SEC_FACTS_DATASET: &str = "sec_facts";
/// First contract of [`SEC_FACTS_DATASET`].
pub const SEC_FACTS_V1: &str = "sec_facts.v1";
/// The analysts' consensus the company report reads (`stock_analysis::consensus`, RPT-N3): one
/// row per instrument × observation.
pub const CONSENSUS_DATASET: &str = "consensus";
/// First contract of [`CONSENSUS_DATASET`].
pub const CONSENSUS_V1: &str = "consensus.v1";
/// Who holds and trades an instrument's shares (`stock_analysis::ownership`, RPT-N5): one row per
/// filing line.
pub const OWNERSHIP_DATASET: &str = "ownership";
/// First contract of [`OWNERSHIP_DATASET`].
pub const OWNERSHIP_V1: &str = "ownership.v1";
/// The KR bonds' dilution ledger (`stock_analysis::dilution`, RPT-N4): one row per filing ×
/// series.
pub const DILUTION_DATASET: &str = "dilution";
/// First contract of [`DILUTION_DATASET`].
pub const DILUTION_V1: &str = "dilution.v1";
/// What a company's own filings say could go wrong (`stock_analysis::risk_factors`, RPT-N6): one
/// row per risk a filing names.
pub const RISK_FACTORS_DATASET: &str = "risk_factors";
/// First contract of [`RISK_FACTORS_DATASET`].
pub const RISK_FACTORS_V1: &str = "risk_factors.v1";
/// The registered funds' N-PORT positioning by atlas sector and report quarter
/// (`stock_analysis::nport_sector`, lead 6e 2026-10-15): one computation per partition.
pub const NPORT_SECTOR_FLOW_DATASET: &str = "nport_sector_flow";
/// First contract of [`NPORT_SECTOR_FLOW_DATASET`].
pub const NPORT_SECTOR_FLOW_V1: &str = "nport_sector_flow.v1";
/// Every KR ETF's composition (PDF) as KIS states it on a day (`stock_analysis::kr_etf_holdings`,
/// lead 6e 2026-10-15): the KR side of the fund positioning.
pub const KR_ETF_HOLDINGS_DATASET: &str = "kr_etf_holdings";
/// First contract of [`KR_ETF_HOLDINGS_DATASET`].
pub const KR_ETF_HOLDINGS_V1: &str = "kr_etf_holdings.v1";
/// The SEC Form 13F data sets' holdings reports (`stock_analysis::sec_13f`, lead 6e 2026-10-15):
/// one row per 13F-HR or 13F-HR/A filed in a data set's filing window.
pub const SEC_13F_FILINGS_DATASET: &str = "sec_13f_filings";
/// First contract of [`SEC_13F_FILINGS_DATASET`].
pub const SEC_13F_FILINGS_V1: &str = "sec_13f_filings.v1";
/// The SEC Form 13F data sets' share positions: one row per report × CUSIP.
pub const SEC_13F_HOLDINGS_DATASET: &str = "sec_13f_holdings";
/// First contract of [`SEC_13F_HOLDINGS_DATASET`].
pub const SEC_13F_HOLDINGS_V1: &str = "sec_13f_holdings.v1";
/// The SEC fails-to-deliver files' daily balances (`stock_analysis::sec_ftd`, lead 6e
/// 2026-10-15): one row per settlement day × CUSIP × symbol.
pub const SEC_FTD_BALANCES_DATASET: &str = "sec_ftd_balances";
/// First contract of [`SEC_FTD_BALANCES_DATASET`].
pub const SEC_FTD_BALANCES_V1: &str = "sec_ftd_balances.v1";
/// The company news the company analysis reads (`stock_analysis::company_news`, company_analysis
/// port 2026-10-15): the US Finnhub `/company-news` items, the KR Naver search's raw items, and the
/// reads that listed them.
pub const COMPANY_NEWS_DATASET: &str = "company_news";
/// First contract of [`COMPANY_NEWS_DATASET`].
pub const COMPANY_NEWS_V1: &str = "company_news.v1";
/// The US official-sector records the company analysis reads (`stock_analysis::us_official_records`,
/// company_analysis US port 2026-10-15): ClinicalTrials.gov, openFDA and USAspending.
pub const US_OFFICIAL_RECORDS_DATASET: &str = "us_official_records";
/// First contract of [`US_OFFICIAL_RECORDS_DATASET`].
pub const US_OFFICIAL_RECORDS_V1: &str = "us_official_records.v1";
/// The KR filings list the company analysis reads (`stock_analysis::dart_filings`,
/// company_analysis KR port 2026-10-15): every OpenDART `list.json` filing of the listed companies
/// and the reads that listed them.
pub const DART_FILINGS_DATASET: &str = "dart_filings";
/// First contract of [`DART_FILINGS_DATASET`].
pub const DART_FILINGS_V1: &str = "dart_filings.v1";
/// The SEC filings each US filer's submissions list (`stock_analysis::sec_filings`, company_analysis
/// US port 2026-10-15, FINAL-FORM T4.3): one row per filer × accession — which filings exist,
/// accepted when. The US twin of [`DART_FILINGS_DATASET`].
pub const SEC_FILINGS_DATASET: &str = "sec_filings";
/// First contract of [`SEC_FILINGS_DATASET`].
pub const SEC_FILINGS_V1: &str = "sec_filings.v1";
/// Who each US filer is as its submissions state it at a read (the SEC industry code among it) and
/// how far its filings list in [`SEC_FILINGS_DATASET`] was read (`stock_analysis::sec_filings`,
/// FINAL-FORM T4.10): one row per filer × read.
pub const SEC_FILERS_DATASET: &str = "sec_filers";
/// First contract of [`SEC_FILERS_DATASET`].
pub const SEC_FILERS_V1: &str = "sec_filers.v1";
/// The SEC filings' own files the US company analysis reads (`stock_analysis::sec_documents`,
/// FINAL-FORM T4.1): of each filer in scope, the primary documents of its latest disclosures,
/// offering and proposed-sale notices, periodic reports and Schedule 13D/G, and an 8-K's or 6-K's
/// filing index with its EX-99 exhibits — one row per file, as SEC's archive serves it.
pub const SEC_DOCUMENTS_DATASET: &str = "sec_documents";
/// First contract of [`SEC_DOCUMENTS_DATASET`].
pub const SEC_DOCUMENTS_V1: &str = "sec_documents.v1";
/// The structured Schedule 13D/G filings as their XML states them (`stock_analysis::sec_schedule13`,
/// FINAL-FORM T4.1): one row per filer × accession — the 5 %+ holder, the subject, its CUSIP.
pub const SEC_SCHEDULE13_DATASET: &str = "sec_schedule13";
/// First contract of [`SEC_SCHEDULE13_DATASET`].
pub const SEC_SCHEDULE13_V1: &str = "sec_schedule13.v1";
/// Deep (per-request) analyses, one row per instrument and analysis revision.
pub const ANALYSIS_DEEP_DATASET: &str = "analysis_deep";
/// First contract of [`ANALYSIS_DEEP_DATASET`].
pub const ANALYSIS_DEEP_V1: &str = "analysis_deep.v1";
/// Identity/size/value facts, one row per instrument, source and as-of date.
pub const INSTRUMENT_REFERENCE_DATASET: &str = "instrument_reference";
/// First contract of [`INSTRUMENT_REFERENCE_DATASET`].
pub const INSTRUMENT_REFERENCE_V1: &str = "instrument_reference.v1";
/// Original reported share kind and independent equity/share dates, additive.
pub const INSTRUMENT_REFERENCE_V2: &str = "instrument_reference.v2";
/// The fiscal year's last month the source states (the KIS master's 결산월), additive.
pub const INSTRUMENT_REFERENCE_V3: &str = "instrument_reference.v3";
/// Normalized financial periods, one row per instrument, period and source revision.
pub const FUNDAMENTAL_PERIODS_DATASET: &str = "fundamental_periods";
/// First contract of [`FUNDAMENTAL_PERIODS_DATASET`].
pub const FUNDAMENTAL_PERIODS_V1: &str = "fundamental_periods.v1";
/// Financial periods retaining the selected source receipts (additive).
pub const FUNDAMENTAL_PERIODS_V2: &str = "fundamental_periods.v2";
/// Stage-1 analysis of every instrument of a market, one row per instrument and as-of date.
pub const ANALYSIS_UNIVERSE_DATASET: &str = "analysis_universe";
/// First contract of [`ANALYSIS_UNIVERSE_DATASET`].
pub const ANALYSIS_UNIVERSE_V1: &str = "analysis_universe.v1";
/// Stage-1 rows with the actual valuation input receipt (additive).
pub const ANALYSIS_UNIVERSE_V2: &str = "analysis_universe.v2";
/// Additive original annual-pair pins and component exclusions.
pub const ANALYSIS_UNIVERSE_V3: &str = "analysis_universe.v3";
/// The identity's fiscal year-end month, additive.
pub const ANALYSIS_UNIVERSE_V4: &str = "analysis_universe.v4";
/// Metric verdicts (sector percentile · own history), one row per instrument, date and metric.
pub const ANALYSIS_EVALUATIONS_DATASET: &str = "analysis_evaluations";
/// First contract of [`ANALYSIS_EVALUATIONS_DATASET`].
pub const ANALYSIS_EVALUATIONS_V1: &str = "analysis_evaluations.v1";

/// MEA-16 edge events (`stock_data::edge::events`), one row per labelled event of every
/// instrument of a market — display and research only, never a trading input.
pub const EDGE_EVENTS_DATASET: &str = "edge_events";
/// First contract of [`EDGE_EVENTS_DATASET`].
pub const EDGE_EVENTS_V1: &str = "edge_events.v1";
/// MEA-16 frequency summaries (`stock_data::edge::stats`) of the market cross-section, one row
/// per event group.
pub const EDGE_STATS_DATASET: &str = "edge_stats";
/// First contract of [`EDGE_STATS_DATASET`].
pub const EDGE_STATS_V1: &str = "edge_stats.v1";

/// The cross-sectional core screen of one market and session (`core_screen.v1` documents of
/// `scripts/run_core_screen.py` / `stock-analysis core-screen --market US`): one head row per screen.
pub const CORE_SCREEN_DATASET: &str = "core_screen";
/// First contract of [`CORE_SCREEN_DATASET`].
pub const CORE_SCREEN_V1: &str = "core_screen.v1";
/// The ranked rows of one screen, one row per ranked instrument.
pub const CORE_SCREEN_ROWS_DATASET: &str = "core_screen_rows";
/// First contract of [`CORE_SCREEN_ROWS_DATASET`].
pub const CORE_SCREEN_ROWS_V1: &str = "core_screen_rows.v1";
/// Dataset: one Rust-runner candidate's tags and forward outcome (`stock-analysis` `tag_edge`).
pub const TAG_EDGE_OBS_DATASET: &str = "tag_edge_obs";
/// Version of [`TAG_EDGE_OBS_DATASET`].
pub const TAG_EDGE_OBS_V1: &str = "tag_edge_obs.v1";
/// Dataset: the per-tag edge of one market's run, with the run's head row.
pub const TAG_EDGE_STATS_DATASET: &str = "tag_edge_stats";
/// Version of [`TAG_EDGE_STATS_DATASET`].
pub const TAG_EDGE_STATS_V1: &str = "tag_edge_stats.v1";
/// Dataset: the scan-setup base-rate ledger (`stock-analysis` `setup_events`, owner decision
/// 2026-10-06 ④, `plan/impl/IMP-50-DATA.md` §19 B) — research/edge accumulation, never a runner input.
pub const SETUP_EVENTS_DATASET: &str = "setup_events";
/// Version of [`SETUP_EVENTS_DATASET`].
pub const SETUP_EVENTS_V1: &str = "setup_events.v1";
/// Dataset: the HIDDEN_GEM producer's `acc_inputs.v1` snapshots, one immutable partition per
/// producer run (`stock_analysis::acc_inputs`; until 2026-10-04 one ~22 MB JSON file per KR run).
pub const ACC_INPUTS_DATASET: &str = "acc_inputs";
/// Version of [`ACC_INPUTS_DATASET`].
pub const ACC_INPUTS_ROWS_V1: &str = "acc_inputs_rows.v1";

/// Text columns of a reference row (all nullable).
pub const REFERENCE_TEXT_COLUMNS: [&str; 9] = [
    "name",
    "name_local",
    "sector",
    "sector_code",
    "industry",
    "board",
    "issuer_code",
    "currency",
    "fiscal_period_end",
];

/// Number columns of a reference row (all nullable `Float64`).
pub const REFERENCE_NUMBER_COLUMNS: [&str; 10] = [
    "listed_shares",
    "market_cap",
    "earnings_yield",
    "sales_yield",
    "operating_yield",
    "book_to_price",
    "roe_pct",
    "book_equity",
    "ttm_net_income",
    "ttm_revenue",
];

/// Number columns of a financial period (the `FinancialPeriod` metric and balance fields of
/// `stockbot/shared/contracts/company_analysis.py`, same names, all nullable `Float64`).
pub const PERIOD_NUMBER_COLUMNS: [&str; 25] = [
    "revenue",
    "operating_profit",
    "net_income",
    "total_assets",
    "total_liabilities",
    "total_equity",
    "capital_stock",
    "operating_cash_flow",
    "free_cash_flow",
    "eps",
    "roa_pct",
    "debt_ratio_pct",
    "current_ratio_pct",
    "gross_margin_pct",
    "revenue_yoy_pct",
    "operating_profit_yoy_pct",
    "net_income_yoy_pct",
    "cash_and_equivalents",
    "short_term_financial_assets",
    "short_term_borrowings",
    "bonds_payable",
    "long_term_borrowings",
    "interest_paid",
    "interest_coverage",
    "net_debt",
];

/// The nine Piotroski criteria, in the order of
/// `stockbot/strategies/signals/fundamentals/piotroski.py`.
pub const PIOTROSKI_CRITERIA: [&str; 9] = [
    "ni_positive",
    "cfo_positive",
    "roa_increase",
    "cfo_gt_ni",
    "leverage_decrease",
    "current_ratio_increase",
    "no_new_issuance",
    "gross_margin_increase",
    "asset_turnover_increase",
];

fn utf8(name: &str, nullable: bool) -> Field {
    Field::new(name, DataType::Utf8, nullable)
}

fn f64n(name: &str) -> Field {
    Field::new(name, DataType::Float64, true)
}

fn list(name: &str, item: DataType) -> Field {
    Field::new(
        name,
        DataType::List(Arc::new(Field::new("item", item, true))),
        true,
    )
}

/// `instrument_reference.v1`.
///
/// `as_of_date` is the date the source states its values for (KIS master `asof`, the KRX
/// trading date asked, the NASDAQ file date, …); `available_at_ns` the instant the source
/// published or was received when known; `ingested_at_ns` when this system took the row.
/// A source that restates the same instrument and date with other values is a new
/// `revision` of the same key — the earlier row stays.
pub fn instrument_reference_schema_v1() -> Schema {
    let mut fields = vec![
        utf8("instrument_id", false),
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("source_id", false),
        utf8("source_revision", false),
    ];
    fields.extend(REFERENCE_TEXT_COLUMNS.iter().map(|name| utf8(name, true)));
    fields.extend(REFERENCE_NUMBER_COLUMNS.iter().map(|name| f64n(name)));
    fields.extend([
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("ingested_at_ns", DataType::Int64, false),
        utf8("quality", false),
        Field::new("revision", DataType::UInt32, false),
    ]);
    Schema::new(fields)
}

/// Original valuation metadata; absent historical values stay null.
pub fn instrument_reference_schema_v2() -> Schema {
    let mut fields: Vec<Field> = instrument_reference_schema_v1()
        .fields()
        .iter()
        .map(|f| f.as_ref().clone())
        .collect();
    fields.extend([
        utf8("shares_basis", true),
        Field::new("shares_as_of", DataType::Date32, true),
        Field::new("equity_as_of", DataType::Date32, true),
    ]);
    Schema::new(fields)
}

/// v2 and the fiscal year's last month (1–12) the source states (`fiscal_month`, nullable).
pub fn instrument_reference_schema_v3() -> Schema {
    let mut fields: Vec<Field> = instrument_reference_schema_v2()
        .fields()
        .iter()
        .map(|f| f.as_ref().clone())
        .collect();
    fields.push(Field::new("fiscal_month", DataType::Int32, true));
    Schema::new(fields)
}

/// `fundamental_periods.v1`.
///
/// `available_date` is the filing (receipt) date — a DART receipt date or the SEC first-filed
/// date of every fact of the period — and is `NULL` (row `quality` `DEGRADED`) when the source
/// did not state it: such a period cannot be admitted by a point-in-time reader.
pub fn fundamental_periods_schema_v1() -> Schema {
    let mut fields = vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("period", false),
        utf8("period_type", false),
        Field::new("fiscal_year", DataType::Int32, false),
        Field::new("fiscal_quarter", DataType::Int32, true),
        utf8("statement_scope", false),
        utf8("currency", false),
        Field::new("unit", DataType::Int64, false),
        utf8("income_basis", true),
        utf8("cash_flow_basis", true),
        Field::new("coverage", DataType::Float64, false),
        list("proxy_fields", DataType::Utf8),
    ];
    fields.extend(PERIOD_NUMBER_COLUMNS.iter().map(|name| f64n(name)));
    fields.extend([
        utf8("source_id", false),
        utf8("source_revision", false),
        Field::new("available_date", DataType::Date32, true),
        Field::new("ingested_at_ns", DataType::Int64, false),
        utf8("quality", false),
        Field::new("revision", DataType::UInt32, false),
    ]);
    Schema::new(fields)
}

/// Numeric computation stays columnar. These compressed UTF-8 columns preserve the exact
/// canonical selected-input receipts, including exclusions, without per-instrument files.
/// NULL means no receipt was supplied, including historical v1 rows; it is not verification.
pub fn fundamental_periods_schema_v2() -> Schema {
    let mut fields = fundamental_periods_schema_v1().fields().to_vec();
    for name in [
        "flow_receipt",
        "flow_receipt_sha256",
        "cash_flow_derivation",
        "cash_flow_derivation_sha256",
    ] {
        fields.push(std::sync::Arc::new(utf8(name, true)));
    }
    Schema::new(fields)
}

/// Section health columns of an analysis row: `<section>_health` + `<section>_blank_reason`.
pub const ANALYSIS_SECTIONS: [&str; 5] = [
    "identity",
    "price",
    "fundamentals",
    "valuation",
    "piotroski",
];

/// `analysis_universe.v1` — the stage-1 analysis of one instrument at one completed session.
///
/// Prices and levels are `Float64` **display statistics** derived from the lake's integer
/// ticks (the same `stock_data` kernels the chart route draws with); they are never an order
/// price. Every derived value names its inputs: `bar_revision` (digest of the bars used),
/// `fundamentals_revision`, the reference `*_source` columns.
pub fn analysis_universe_schema_v1() -> Schema {
    let mut fields = vec![
        utf8("instrument_id", false),
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        Field::new("pit_cutoff_ns", DataType::Int64, false),
        Field::new("computed_at_ns", DataType::Int64, false),
        utf8("rule_version", false),
        // identity
        utf8("name", true),
        utf8("name_local", true),
        utf8("sector", true),
        utf8("sector_code", true),
        utf8("industry", true),
        utf8("board", true),
        utf8("issuer_code", true),
        utf8("identity_sources", true),
        f64n("market_cap"),
        utf8("market_cap_currency", true),
        utf8("market_cap_source", true),
        Field::new("market_cap_as_of", DataType::Date32, true),
        f64n("listed_shares"),
        utf8("shares_basis", true),
        Field::new("sector_cap_rank", DataType::Int32, true),
        Field::new("sector_cap_peers", DataType::Int32, true),
        // price
        f64n("close"),
        Field::new("close_date", DataType::Date32, true),
        Field::new("price_available_at_ns", DataType::Int64, true),
        utf8("price_currency", true),
        utf8("bar_revision", true),
        utf8("bar_sources", true),
        Field::new("bar_count", DataType::Int32, false),
        Field::new("bars_first_date", DataType::Date32, true),
        Field::new("series_break_date", DataType::Date32, true),
        f64n("series_break_ratio"),
        // technicals
        f64n("atr14"),
        f64n("rsi14"),
        f64n("sma5"),
        f64n("sma20"),
        f64n("sma60"),
        f64n("sma120"),
        f64n("sma240"),
        f64n("bb_lower"),
        f64n("bb_mid"),
        f64n("bb_upper"),
        f64n("high_252"),
        f64n("low_252"),
        f64n("week52_position_pct"),
        f64n("prior_high"),
        f64n("prior_low"),
        f64n("swing_support"),
        f64n("swing_resistance"),
        f64n("beta"),
        Field::new("beta_window_days", DataType::Int32, true),
        Field::new("beta_sample", DataType::Int32, true),
        utf8("beta_benchmark", true),
        f64n("realized_vol_annual_pct"),
        f64n("residual_vol_annual_pct"),
        // drawdown (window = the bars used)
        f64n("peak_close"),
        Field::new("peak_close_date", DataType::Date32, true),
        f64n("peak_high"),
        Field::new("peak_high_date", DataType::Date32, true),
        f64n("drawdown_from_close_pct"),
        f64n("drawdown_from_high_pct"),
        // valuation
        f64n("per"),
        utf8("per_basis", true),
        f64n("pbr"),
        utf8("pbr_basis", true),
        f64n("eps"),
        f64n("bps"),
        utf8("valuation_fundamentals_revision", true),
        // fundamentals summary
        utf8("fundamentals_revision", true),
        utf8("fundamentals_sources", true),
        Field::new("fundamentals_periods", DataType::Int32, false),
        utf8("latest_annual_period", true),
        utf8("latest_period", true),
        Field::new("fundamentals_available_date", DataType::Date32, true),
        // piotroski
        Field::new("piotroski_f_score", DataType::Int32, true),
        Field::new("piotroski_coverage", DataType::Int32, true),
        utf8("piotroski_current_period", true),
        utf8("piotroski_prior_period", true),
        Field::new("piotroski_cfo_proxy_used", DataType::Boolean, true),
    ];
    fields.extend(
        PIOTROSKI_CRITERIA
            .iter()
            .map(|name| Field::new(format!("piotroski_{name}"), DataType::Boolean, true)),
    );
    for section in ANALYSIS_SECTIONS {
        fields.push(utf8(&format!("{section}_health"), false));
        fields.push(utf8(&format!("{section}_blank_reason"), true));
    }
    Schema::new(fields)
}

/// Additive valuation provenance. Numeric columns remain the computation/read path; the
/// compact source receipt captures the actual period/reference inputs and exclusions.
pub fn analysis_universe_schema_v2() -> Schema {
    let mut fields = analysis_universe_schema_v1().fields().to_vec();
    fields.push(std::sync::Arc::new(utf8("valuation_input_receipt", true)));
    fields.push(std::sync::Arc::new(utf8("valuation_input_sha256", true)));
    fields.push(std::sync::Arc::new(f64n("valuation_bps_shares")));
    fields.push(std::sync::Arc::new(utf8(
        "valuation_bps_shares_basis",
        true,
    )));
    Schema::new(fields)
}

/// Per-component annual account evidence; old v1/v2 generations remain unchanged.
pub fn analysis_universe_schema_v3() -> Schema {
    let mut fields = analysis_universe_schema_v2().fields().to_vec();
    for name in [
        "piotroski_current_fundamentals_revision",
        "piotroski_prior_fundamentals_revision",
        "piotroski_rule_version",
        "piotroski_period_basis",
        "piotroski_component_reasons",
    ] {
        fields.push(std::sync::Arc::new(utf8(name, true)));
    }
    Schema::new(fields)
}

/// v3 and the identity's fiscal year-end month (1–12, nullable): the reference's (KR, the KIS
/// master's 결산월), else the annual periods' receipts (US).
pub fn analysis_universe_schema_v4() -> Schema {
    let mut fields = analysis_universe_schema_v3().fields().to_vec();
    fields.push(std::sync::Arc::new(Field::new(
        "fiscal_month",
        DataType::Int32,
        true,
    )));
    Schema::new(fields)
}

/// `analysis_deep.v1` — a deep `company_analysis.v1` document (disclosure digests, news,
/// flows, consensus, governance, …) as the producer wrote it, one row per instrument and
/// `analysis_id`, partition `market=<M>/bucket=<NN>` (32 symbol buckets, so one save rewrites a
/// bucket, not the market; rows are appended, a re-analysis never replaces the earlier one).
///
/// `document` holds the producer's bytes verbatim (UTF-8 text of the document) so its
/// `analysis_id` — the sha256 of its own content — still verifies after the move; the
/// column is zstd-compressed by the lake writer (about a tenth of the file size). The
/// identity, cutoff and provenance of the source file are columns, so a reader picks the
/// newest revision of an instrument without opening any document.
pub fn analysis_deep_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("analysis_id", false),
        utf8("revision", false),
        utf8("pit_cutoff", false),
        Field::new("pit_cutoff_ns", DataType::Int64, false),
        utf8("source_path", false),
        utf8("source_sha256", false),
        Field::new("source_bytes", DataType::Int64, false),
        Field::new("source_mtime_ns", DataType::Int64, true),
        Field::new("imported_at_ns", DataType::Int64, false),
        utf8("document", false),
    ])
}

/// `company_report.v1` — one stored company report (`stock_analysis::report::contract::Report`,
/// `plan/impl/COMPANY-REPORT.md` §5) per row, partition `market=<M>/bucket=<NN>` (the
/// `analysis_deep` symbol buckets). `document` is the report's JSON text verbatim (its bundle
/// included); the identity, the bundle it was written from, the model and prompt revision, the
/// check status and the creation instant are columns, so a reader picks an instrument's latest
/// report — or the report of one bundle — without opening a document. Rows are appended, never
/// replaced.
pub fn company_report_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("report_id", false),
        utf8("bundle_id", false),
        utf8("as_of", false),
        Field::new("as_of_ns", DataType::Int64, false),
        utf8("model", false),
        utf8("prompt_revision", false),
        utf8("checker_revision", false),
        utf8("check_status", false),
        Field::new("created_at_ns", DataType::Int64, false),
        utf8("document_sha256", false),
        Field::new("document_bytes", DataType::Int64, false),
        utf8("document", false),
    ])
}

/// `mover_capture.v1` — the missed-movers producer (`stock-analysis capture`, TRADING-PIPELINE §16
/// B): one row per instrument whose session close rose at least `threshold_pct` over the previous
/// session's (the back-adjusted view), partition `market=<M>/date=<session>`, replaced per run.
/// `stage` = the deepest the runner got with it that session (`NONE` < `CANDIDATE` < `WATCH` <
/// `ENTRY` < `HELD`); `cause_*` say why it got no further (only below `ENTRY`); the `nearest_*`
/// columns are the setup verdict on the bars before the session (point in time); `runner_seen` =
/// the runner left any trace that session (a `false` row's cause is `RUNNER_NOT_RUNNING`).
pub fn mover_capture_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("session", DataType::Date32, false),
        utf8("instrument_id", false),
        utf8("runner_instrument", true),
        Field::new("prev_close", DataType::Float64, false),
        Field::new("close", DataType::Float64, false),
        Field::new("change_pct", DataType::Float64, false),
        Field::new("threshold_pct", DataType::Float64, false),
        utf8("bar_source", false),
        Field::new("bar_revision", DataType::Int64, false),
        Field::new("first_ranked_at_ns", DataType::Int64, true),
        utf8("first_rank_list", true),
        utf8("stage", false),
        utf8("candidate_id", true),
        Field::new("candidate_at_ns", DataType::Int64, true),
        Field::new("watch_at_ns", DataType::Int64, true),
        Field::new("entry_at_ns", DataType::Int64, true),
        utf8("entry_intent", true),
        utf8("held_lot", true),
        Field::new("held_since_ns", DataType::Int64, true),
        utf8("cause_code", true),
        utf8("cause_detail", true),
        utf8("cause_source", true),
        utf8("setup_verdict", true),
        utf8("nearest_setup", true),
        utf8("nearest_timing", true),
        f64n("nearest_distance_atr"),
        utf8("nearest_missed", true),
        Field::new("runner_seen", DataType::Boolean, false),
        utf8("runtime_status", false),
        utf8("capture_rule", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `ai_selection_outcome.v1` — the AI final selection measured (`stock-analysis ai-measure`,
/// `plan/DESK-1101.md` §4-9; measurement only, never a runner input): partition `market=<M>`, replaced
/// whole per run. `layer` = `HEAD` (one row: `head_json` = what the run read and left out) or `OBS`
/// (one row per verdict in force at a session's open × `horizon` sessions × `variant`: `OPEN` = open →
/// close against the benchmark, %, before costs, `cost_pct` beside it; `SCENARIO_BEFORE` /
/// `SCENARIO_AFTER` = the scenario's own coordinates and the AI's checked picks played on the
/// window, in R of `entry − stop`). `status` = `COMPLETE` or why not (`PENDING` is not a miss);
/// every value the window could not give is `NULL`. `row_key` = `HEAD` or
/// `<session>|<symbol>|<setup>|<horizon>|<variant>`.
pub fn ai_selection_outcome_schema_v1() -> Schema {
    let date = |name: &str| Field::new(name, DataType::Date32, true);
    Schema::new(vec![
        utf8("row_key", false),
        utf8("layer", false),
        utf8("market", false),
        date("session"),
        utf8("symbol", true),
        utf8("instrument_id", true),
        utf8("setup", true),
        utf8("grade", true),
        Field::new("rank", DataType::Int32, true),
        utf8("confidence", true),
        utf8("review_id", true),
        Field::new("decided_at_ns", DataType::Int64, true),
        Field::new("horizon", DataType::Int32, true),
        utf8("variant", true),
        utf8("status", true),
        date("end_session"),
        f64n("open_price"),
        f64n("end_close"),
        f64n("ret_pct"),
        f64n("bench_ret_pct"),
        f64n("excess_pct"),
        utf8("bench_status", true),
        f64n("mfe_pct"),
        f64n("mae_pct"),
        f64n("cost_pct"),
        f64n("entry"),
        f64n("stop"),
        f64n("target"),
        utf8("fill", true),
        date("fill_session"),
        f64n("fill_price"),
        utf8("exit", true),
        date("exit_session"),
        f64n("exit_price"),
        f64n("exit_r"),
        f64n("mfe_r"),
        f64n("mae_r"),
        utf8("head_json", true),
        utf8("measure_rule", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `card_day.v1` — every card the runner graded, A to D, with its breakdown (`stock-host`
/// `composition/card_tape.rs`, owner 2026-11-03; research only, never a runner input). Long: one
/// row per card × component, partition `market=<M>/date=<session>`; a card is written on its
/// first sight per candidate and source of a session and again when its grade, setup or score
/// moved. Rows are only added — each commit is the committed partition plus the new rows.
///
/// * Card columns, repeated on each of its rows: `source` = `PREVIEW` (the list preview, no
///   intraday lane) or `PLANNED` (the card the planner judged a trigger on); `setup` = the
///   playbook; `score_ppm` = `C`, `p_ppm` = `P`, `s_ppm` = `S`, `w_ppm` = the story weight;
///   `regime` = the regime table that scored it, else `regime_cause` (+ number); `stock_grade` =
///   the grade the entry gate judges the stock on (`S` … `C`, `UNGRADED` with
///   `stock_grade_cause`), `stock_grade_record` = `FILL` | `STORY_RUN`.
/// * Component columns: `part` = `P` (playbook row) or `S` (story item), `ordinal` = its place in
///   its table, `raw` and `f_ppm` NULL when not known; `status` and `status_code` as the day
///   records' `indicators_json` (`KNOWN` · `UNKNOWN` · `NOT_SUPPLIED` · `NON_FINITE` ·
///   `DUPLICATE` · `STATED` + state · `COUNTED_IN_STORY` + item); `cause_code` /
///   `cause_number` = why a row without `f` is not known, as the capital link states it
///   (`NULL` for a known row and a row the story counts; a story item's cause has no number).
pub fn card_day_schema_v1() -> Schema {
    let int = |name: &str, nullable: bool| Field::new(name, DataType::Int64, nullable);
    let flag = |name: &str, nullable: bool| Field::new(name, DataType::Boolean, nullable);
    Schema::new(vec![
        utf8("market", false),
        Field::new("session", DataType::Date32, false),
        int("computed_at_ns", false),
        utf8("source", false),
        utf8("candidate_id", false),
        utf8("instrument_id", false),
        utf8("strategy_id", false),
        utf8("strategy_version", false),
        utf8("setup", false),
        utf8("score_rule", false),
        utf8("story_rule", true),
        utf8("story_context", true),
        utf8("regime", true),
        utf8("regime_cause", true),
        int("regime_cause_number", true),
        utf8("card_grade", false),
        int("score_ppm", true),
        int("p_ppm", true),
        int("s_ppm", true),
        int("w_ppm", true),
        int("coverage_ppm", false),
        flag("coverage_low", false),
        int("story_coverage_ppm", true),
        flag("story_in_force", true),
        int("risk_tier_ppm", false),
        utf8("stock_grade", false),
        utf8("stock_grade_cause", true),
        utf8("stock_grade_record", false),
        utf8("part", false),
        Field::new("ordinal", DataType::Int32, false),
        utf8("item_group", false),
        utf8("item_id", false),
        int("weight_ppm", false),
        f64n("raw"),
        int("f_ppm", true),
        utf8("status", false),
        utf8("status_code", true),
        utf8("cause_code", true),
        int("cause_number", true),
    ])
}

/// `statements.v1` — the full financial statements (RPT-N1, `stock_analysis::statements`): one row
/// per instrument × period × line × revision, long, partition `market=<M>/bucket=<NN>`.
///
/// * `fiscal_year` / `fiscal_quarter` are the market's labels (`fundamental_periods`' — DART's
///   business year, SEC's `fy`), `fiscal_quarter` NULL for a fiscal year and a year-end balance;
///   `period_end` the period's last day, `period_start` its first (NULL for a balance).
/// * `basis`: `FILED_ANNUAL` · `FILED_3M` · `FILED_YTD` · `BALANCE` as filed, `DERIVED_3M` a
///   three-month flow of two filed year-to-date values (`derivation` names both receipts).
/// * `scope`: `CFS` · `OFS` (DART consolidated / separate) · `US_GAAP` · `ISSUER` (the issuer's own
///   share data — a share count).
/// * `value` in the currency's base unit (won, dollar; a per-share line per share; a count line in
///   shares, its `currency` `SHARES`), signed as the line's rule states
///   (`stock_analysis::statements::Line`).
/// * `source_account` the account (or tag) read, `source_revision` the receipt it was filed in,
///   `source_period_end` the period end of the report that filed it (the later of two for a
///   derived value), `restated` a later report's comparative figure, `available_date` that
///   receipt's date — a point-in-time reader takes, per period and line, of the revisions
///   available by its date the one of the latest report period, then the latest receipt (a
///   correction of an older report never replaces a newer report's restatement).
/// * `row_key` the row's period, line and receipt — `period_end` · `fiscal_quarter` · `basis` ·
///   `scope` · `line` · `source_revision`, each present part `<length>:<text>`, an absent one `-`,
///   joined by `|` (`stock_analysis::table::row_key`): the commit key with `instrument_id`. A key
///   column may not be NULL (a null key is not a key) and `fiscal_quarter` is NULL for a fiscal
///   year, so the key states it.
pub fn statements_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("issuer_code", false),
        Field::new("fiscal_year", DataType::Int32, false),
        Field::new("fiscal_quarter", DataType::Int32, true),
        Field::new("period_start", DataType::Date32, true),
        Field::new("period_end", DataType::Date32, false),
        utf8("basis", false),
        utf8("scope", false),
        utf8("line", false),
        Field::new("value", DataType::Float64, false),
        utf8("currency", false),
        utf8("source_account", false),
        utf8("source_revision", false),
        Field::new("source_period_end", DataType::Date32, false),
        utf8("derivation", true),
        Field::new("restated", DataType::Boolean, false),
        Field::new("available_date", DataType::Date32, false),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
        utf8("row_key", false),
    ])
}

/// `sec_facts.v1` — the SEC XBRL `companyfacts` facts of the tags the statements map
/// (`stock_analysis::sec_facts`, RPT-N1), one row per instrument × fact × filing, as the API
/// states them; partition `market=US/bucket=<NN>` (`stock_analysis::statements::bucket_of` of
/// the instrument — the statements producer reads one bucket of each at a time; a filer of two
/// share classes is in both instruments' rows).
///
/// * `cik` the filer, `taxonomy` (`us-gaap` · `ifrs-full` · `dei`), `tag`, `unit` (`USD`,
///   `USD/shares`, `shares`, an IFRS filer's currency).
/// * `period_start` NULL for an instant (a balance), `period_end` the fact's last day, `value` as
///   filed.
/// * `fy` / `fp` / `form` / `filed` / `accn` / `frame` the filing's own labels as SEC states them
///   (`fy` / `fp` are the filing's, not the fact period's — a comparative column carries the later
///   report's), `filed` the receipt date.
/// * `fetched_at_ns` when the response was received.
/// * `row_key` the fact's identity in its filing — `taxonomy` · `tag` · `unit` · `period_start` ·
///   `period_end` · `accn`, each present part `<length>:<text>`, an absent one `-`, joined by `|`
///   (`stock_analysis::table::row_key`): the commit key with `instrument_id`. A key column may not
///   be NULL (a null key is not a key) and an instant has no `period_start`, so the key states it.
pub fn sec_facts_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        Field::new("cik", DataType::Int64, false),
        utf8("taxonomy", false),
        utf8("tag", false),
        utf8("unit", false),
        Field::new("period_start", DataType::Date32, true),
        Field::new("period_end", DataType::Date32, false),
        Field::new("value", DataType::Float64, false),
        Field::new("fy", DataType::Int32, true),
        utf8("fp", true),
        utf8("form", false),
        Field::new("filed", DataType::Date32, false),
        utf8("accn", false),
        utf8("frame", true),
        Field::new("fetched_at_ns", DataType::Int64, false),
        utf8("row_key", false),
    ])
}

/// `consensus.v1` — the analysts' consensus (`stock_analysis::consensus`, RPT-N3): one row per
/// instrument × observation, partition `market=<M>/bucket=<NN>`
/// (`stock_analysis::statements::bucket_of` of the instrument).
///
/// * `kind`: `ESTIMATE` (a fiscal period's consensus of a metric), `TARGET` (one firm's target
///   price and opinion), `RECOMMENDATION` (the counts of opinions), `SURPRISE` (a reported
///   quarter against its consensus).
/// * `period_kind` (`FY` · `FQ` · `MONTH`) and `period_end` the period the row is of (NULL for a
///   target); `metric` (`eps`, `revenue`, `target_price`, `buy` …), `stat` (`AVERAGE`, `HIGH`,
///   `LOW`, `COUNT`, `UP_7D` …, `VALUE`), `firm` the firm of a firm's row.
/// * `value` the number, `text` an opinion's words as the source states them; one of the two.
/// * `observed_on` the day the value describes (a source's "30 days ago" value is that day's),
///   `available_at_ns` when this system received it — a reader takes, per row key, the value
///   available by its instant with the latest receipt.
/// * `row_key` the observation's identity — `kind` · `period_kind` · `period_end` · `metric` ·
///   `stat` · `firm` · `observed_on` · `source_revision`, each present part `<length>:<text>`, an
///   absent one `-`, joined by `|` (`stock_analysis::table::row_key`): the commit key with
///   `instrument_id`. A key column may not be NULL (a null key is not a key) and a target has no
///   period and an estimate no firm, so the key states them; `period_kind` is in it because a
///   fiscal year and its last quarter end on one day.
pub fn consensus_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("kind", false),
        utf8("period_kind", true),
        Field::new("period_end", DataType::Date32, true),
        utf8("metric", false),
        utf8("stat", false),
        utf8("firm", true),
        Field::new("value", DataType::Float64, true),
        utf8("text", true),
        Field::new("observed_on", DataType::Date32, false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        utf8("currency", true),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
        utf8("row_key", false),
    ])
}

/// `ownership.v1` — who holds and trades an instrument's shares (`stock_analysis::ownership`,
/// RPT-N5): one row per filing line, partition `market=<M>/bucket=<NN>`
/// (`stock_analysis::statements::bucket_of` of the instrument).
///
/// * `kind`: `INSIDER` (an insider's holding report, KR `elestock`, or trade, US Form 4),
///   `MAJOR_HOLDER` (a 5 %+ holder's report, KR `majorstock`), `LARGEST` (the largest
///   shareholder's or a related party's holding in a periodic report, KR `hyslrSttus`).
/// * `receipt_no` + `line_no` the filing and its line (a Form 4's transaction, a periodic
///   report's holder); `reporter` who reported, `role` the relation to the issuer, `report_type`
///   the filing's own type, `security` and `transaction_code` as filed.
/// * `event_date` the day the line is of (the transaction, 결산기준일), `filed_on` the filing day,
///   `available_at_ns` when this system could know it (US the acceptance instant, KR the filing
///   day's next 00:00 UTC).
/// * `shares_change` (a disposal negative), `shares_after`, `holding_pct`, `holding_pct_change`
///   (percentage points), `price` (Form 4), `text` the filing's words — NULL when not stated.
pub fn ownership_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("kind", false),
        utf8("receipt_no", false),
        Field::new("line_no", DataType::Int32, false),
        utf8("reporter", false),
        utf8("role", true),
        utf8("report_type", true),
        utf8("security", true),
        utf8("transaction_code", true),
        Field::new("event_date", DataType::Date32, true),
        Field::new("filed_on", DataType::Date32, false),
        Field::new("shares_change", DataType::Float64, true),
        Field::new("shares_after", DataType::Float64, true),
        Field::new("holding_pct", DataType::Float64, true),
        Field::new("holding_pct_change", DataType::Float64, true),
        Field::new("price", DataType::Float64, true),
        utf8("text", true),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `dilution.v1` — the KR bonds' dilution ledger (`stock_analysis::dilution`, RPT-N4): one row per
/// filing × series, partition `market=KR/bucket=<NN>` (`stock_analysis::statements::bucket_of` of
/// the instrument).
///
/// * `bond` (`CB` · `BW` · `EB`) and `series` (회차, as filed) name the series; `event` what the
///   filing records: `ISSUE` (the DS005 decision's terms), `REFIX` (a price adjustment),
///   `EXERCISE` (claims and the balance after them), `ACQUIRE` (the issuer's acquisition before
///   maturity and the face left after it).
/// * `face_amount` (at issue), `outstanding` (not yet converted), `price`, `price_before` (a
///   refixing), `refix_floor`, `shares` (claimed; an issue's conversion shares),
///   `convertible_shares` (after the filing), `acquired_face` (an acquisition's), the conversion
///   window, maturity and payment days, `text` the filing's words — NULL when not stated.
/// * `event_date` the day the row is of, `filed_on` the receipt's day, `available_at_ns` the next
///   day's 00:00 UTC.
pub fn dilution_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("bond", false),
        utf8("series", false),
        utf8("event", false),
        utf8("receipt_no", false),
        Field::new("line_no", DataType::Int32, false),
        Field::new("event_date", DataType::Date32, true),
        Field::new("filed_on", DataType::Date32, false),
        Field::new("face_amount", DataType::Float64, true),
        Field::new("outstanding", DataType::Float64, true),
        Field::new("price", DataType::Float64, true),
        Field::new("price_before", DataType::Float64, true),
        Field::new("refix_floor", DataType::Float64, true),
        Field::new("shares", DataType::Float64, true),
        Field::new("convertible_shares", DataType::Float64, true),
        Field::new("acquired_face", DataType::Float64, true),
        Field::new("convertible_from", DataType::Date32, true),
        Field::new("convertible_to", DataType::Date32, true),
        Field::new("matures_on", DataType::Date32, true),
        Field::new("paid_on", DataType::Date32, true),
        utf8("text", true),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `risk_factors.v1` — what a company's own filings say could go wrong
/// (`stock_analysis::risk_factors`, RPT-N6): one row per risk a filing names, partition
/// `market=<M>/bucket=<NN>` (`stock_analysis::statements::bucket_of` of the instrument).
///
/// * `kind`: `INVESTMENT_RISK` (a boxed risk of a 증권신고서's 투자위험요소, KR),
///   `FINANCIAL_RISK_MANAGEMENT` (a headed item of a 사업보고서's 위험관리 및 파생거래 — how the
///   company manages financial risk, not a business risk, KR), `TENK_RISK_FACTOR` (a risk of a
///   10-K's Item 1A, US).
/// * `receipt_no` + `line_no` the filing and the item, from 0; `category` the heading it is under
///   (사업위험 · 회사위험 · 기타위험, the top heading, the 10-K's category), `title` its heading,
///   `excerpt` the start of its text (at most 900 characters, cut at a sentence end). A section
///   that names no item is one row with no `title`, line 0, its words as the `excerpt`.
/// * `document` the filing's name as listed, `filed_on` its day, `available_at_ns` when this
///   system could know it (US the acceptance instant, KR the filing day's next 00:00 UTC).
pub fn risk_factors_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("kind", false),
        utf8("receipt_no", false),
        Field::new("line_no", DataType::Int32, false),
        utf8("category", true),
        utf8("title", true),
        utf8("excerpt", true),
        utf8("document", false),
        Field::new("filed_on", DataType::Date32, false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `nport_sector_flow.v1` — the registered funds' holdings by atlas sector and report quarter, and
/// the flow between quarters (`stock_analysis::nport_sector`): one computation per partition
/// `market=US/computed=<YYYY-MM-DD>` (the UTC day of its knowledge instant).
///
/// * `row_kind`: `QUARTER` (a report quarter: `funds` with a live report, `panel_funds` that also
///   reported the quarter before, `in_progress`, `report_date_max`), `SECTOR` (a sector's or
///   `UNMAPPED`'s quarter: the exact value sum, holders, instruments, the panel's flow, the
///   panel's value the quarter before, positions it could not price), `DRIVER` (an instrument's
///   flow and share change in its sector's quarter), `GAP` (a data set whose parts the lake did
///   not hold: `quarter` = the data set, `report_date_max` = the latest report date it touches).
/// * `row_key` = `<kind>|<quarter>[|<sector>[|<instrument>]]`, the commit key.
/// * `available_at_ns` = the computation's knowledge instant (the latest filing it could read),
///   the same on every row; `taxonomy_version` the atlas taxonomy's; `source_revision` the
///   contribution partitions' generations read.
pub fn nport_sector_flow_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("computed_on", DataType::Date32, false),
        utf8("row_key", false),
        utf8("row_kind", false),
        utf8("quarter", false),
        utf8("sector", true),
        utf8("sector_name", true),
        utf8("instrument_id", true),
        utf8("ticker", true),
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::Int32, true),
        Field::new("value_n", DataType::Int64, true),
        Field::new("funds", DataType::Int64, true),
        Field::new("instruments", DataType::Int64, true),
        Field::new("panel_funds", DataType::Int64, true),
        Field::new("flow_usd", DataType::Float64, true),
        Field::new("panel_value_prev_usd", DataType::Float64, true),
        Field::new("shares_change", DataType::Float64, true),
        Field::new("unpriced", DataType::Int64, true),
        Field::new("in_progress", DataType::Boolean, true),
        Field::new("report_date_max", DataType::Date32, true),
        utf8("taxonomy_version", false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_revision", false),
        utf8("rule_version", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `kr_etf_holdings.v1` — every KR ETF's composition as KIS `FHKST121600C0` (ETF 구성종목시세)
/// states it when read (`stock_analysis::kr_etf_holdings`): partition `market=KR/date=<YYYY-MM-DD>`
/// (the Seoul day it was read).
///
/// * `row_kind`: `FUND` (one per ETF read: its price, NAV, net assets, creation-unit size and the
///   component count it declares beside the rows returned, `status` `OK` · `EMPTY` · `FAILED:<code>`)
///   or `COMPONENT` (one per row of the answer, in its order: the code and name as printed, the
///   symbol-master id of a KR stock, the weight, the valuation in the ETF and the price).
/// * Numbers are exact as printed (`*_raw` / `*_scale`); units are KIS's (no conversion).
/// * `available_at_ns` = the instant the ETF's answer was received (the answer states no date of
///   its own); `row_key` = `FUND|<etf>` · `COMPONENT|<etf>|<line>`, the commit key.
pub fn kr_etf_holdings_schema_v1() -> Schema {
    let exact = |name: &str| {
        [
            Field::new(format!("{name}_raw"), DataType::Int64, true),
            Field::new(format!("{name}_scale"), DataType::Int32, true),
        ]
    };
    let mut fields = vec![
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("row_key", false),
        utf8("row_kind", false),
        utf8("etf_code", false),
        utf8("etf_instrument_id", true),
        Field::new("line_no", DataType::Int32, true),
        utf8("component_code", true),
        utf8("component_name", true),
        utf8("component_instrument_id", true),
    ];
    for name in [
        "weight",
        "valuation",
        "price",
        "nav",
        "net_assets",
        "cu_units",
    ] {
        fields.extend(exact(name));
    }
    fields.extend([
        Field::new("declared_components", DataType::Int64, true),
        Field::new("returned_components", DataType::Int64, true),
        utf8("status", true),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ]);
    Schema::new(fields)
}

/// `sec_13f_filings.v1` — one row per Form 13F holdings report (`13F-HR`, `13F-HR/A`) of an SEC
/// Form 13F data set (`stock_analysis::sec_13f`): partition `market=US/window=<start>_<end>`, the
/// data set's filing window (`01mar2026-31may2026_form13f.zip` → `2026-03-01_2026-05-31`).
///
/// * `accession` is the commit key (a report is in exactly one window); `manager_name` the cover
///   page's `FILINGMANAGER_NAME`, `CIK <n>` when blank; `amendment_type` the cover page's
///   `AMENDMENTTYPE` upper-cased (`RESTATEMENT`, `NEW HOLDINGS`), absent for an original.
/// * `available_at_ns` = 00:00 UTC of the day after `filing_date` — the bulk data states no
///   acceptance time, so a report becomes usable the next UTC day (a same-day amendment never
///   reaches an intraday cutoff).
/// * `source_revision` = `sec_13f:<window>:<zip sha256, 16>`, the same on every row of the window
///   and on its holdings partitions; `collected_at_ns` the zip's receipt.
pub fn sec_13f_filings_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("window", false),
        utf8("accession", false),
        Field::new("manager_cik", DataType::Int64, false),
        utf8("manager_name", false),
        utf8("form_type", false),
        utf8("amendment_type", true),
        Field::new("report_period", DataType::Date32, false),
        Field::new("filing_date", DataType::Date32, false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// The reader (`stock_analysis::sec_13f::ownership`) counts a report period only when the
/// windows it reads cover the period's whole filing deadline (period end + 1 … + 45 days); a
/// period withheld for that reason is named on its answer (`withheld_periods`).
///
/// `sec_13f_holdings.v1` — one row per report × CUSIP of an SEC Form 13F data set's
/// `INFOTABLE` (`stock_analysis::sec_13f`): partition `market=US/window=<start>_<end>/bucket=<NN>`
/// (the CUSIP's bucket, `stock_analysis::sec_13f::bucket_of`), rows ordered by CUSIP so a reader of
/// one security decodes one row group.
///
/// * Only share positions: `SSHPRNAMTTYPE` `SH` and no `PUTCALL`; the lines of a report naming
///   the same CUSIP are summed (`lines` of them). `shares` and `value` (US dollars as filed) are
///   exact as printed (`*_raw` / `*_scale`).
/// * Commit key = (`cusip`, `accession`); `issuer_name` / `title_class` as the first line printed
///   them; `source_revision` the window's (its filings partition's).
pub fn sec_13f_holdings_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("window", false),
        utf8("cusip", false),
        utf8("accession", false),
        utf8("issuer_name", true),
        utf8("title_class", true),
        Field::new("shares_raw", DataType::Int64, false),
        Field::new("shares_scale", DataType::Int32, false),
        Field::new("value_raw", DataType::Int64, false),
        Field::new("value_scale", DataType::Int32, false),
        Field::new("lines", DataType::Int64, false),
        utf8("source_revision", false),
    ])
}

/// `sec_ftd_balances.v1` — one row per settlement day × CUSIP × symbol of an SEC
/// fails-to-deliver file (`cnsfails<YYYYMM><a|b>.zip`, `stock_analysis::sec_ftd`): partition
/// `market=US/half=<YYYYMM><a|b>`, rows ordered by symbol.
///
/// * The balance is NSCC's aggregate fails outstanding that day (`quantity`), not new fails;
///   `price` the previous day's close as printed (exact, absent when blank).
/// * Commit key = (`settlement_date`, `cusip`, `symbol`); a line repeating a key replaces the
///   earlier one (`source_member` the file it came from).
/// * `available_at_ns` = the file's `Last-Modified` when not after its receipt, else the receipt —
///   the half-month file is the balances' first publication; `source_revision` =
///   `sec_ftd:<half>:<zip sha256, 16>`.
pub fn sec_ftd_balances_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("half", false),
        utf8("symbol", false),
        utf8("cusip", false),
        Field::new("settlement_date", DataType::Date32, false),
        Field::new("quantity", DataType::Int64, false),
        utf8("description", true),
        Field::new("price_raw", DataType::Int64, true),
        Field::new("price_scale", DataType::Int32, true),
        utf8("source_member", false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `us_official_records.v1` — the US official-sector records (`stock_analysis::us_official_records`):
/// partition `market=US/source=<ctgov|openfda|usaspending>`, rows ordered by instrument.
///
/// * `row_kind` `RECORD` — one study (`ctgov:<NCT>`), application (`openfda:<number>`) or award
///   (`usaspending:<id>`) whose sponsor or recipient matched the company name: `kind`, `title`,
///   `period`, `source_url` and the per-kind fields. `READ` — one per ticker, source and New York read
///   day (`record_id` = `read|<YYYY-MM-DD>`): `status` `OK` · `EMPTY` · `FAILED:<code>`, `items`,
///   `name_queried`, USAspending's `query_from`/`query_to`.
/// * `instrument_id` = the US symbol master's permanent id at the read (null on an unresolved
///   read); commit key = (`ticker`, `record_id`).
/// * `available_at_ns` = the first receipt that listed the row (kept on merge), `last_seen_ns` the
///   latest; `source_revision` the endpoint; `collected_at_ns` the run.
pub fn us_official_records_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("source", false),
        utf8("row_kind", false),
        utf8("instrument_id", true),
        utf8("ticker", false),
        utf8("name_queried", false),
        utf8("record_id", false),
        utf8("kind", true),
        utf8("title", true),
        Field::new("period", DataType::Date32, true),
        utf8("source_url", true),
        utf8("status", true),
        utf8("phases", true),
        utf8("sponsor", true),
        utf8("application_number", true),
        Field::new("product_count", DataType::Int64, true),
        Field::new("award_amount", DataType::Float64, true),
        utf8("agency", true),
        Field::new("items", DataType::Int64, true),
        Field::new("query_from", DataType::Date32, true),
        Field::new("query_to", DataType::Date32, true),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("last_seen_ns", DataType::Int64, false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `dart_filings.v1` — the KR filings list (`stock_analysis::dart_filings`): partition
/// `market=KR/month=<YYYY-MM of rcept_dt>`, rows ordered by corp code.
///
/// * `row_kind` `FILING` — one OpenDART `list.json` receipt of a listed company (`row_key` =
///   `rcept_no`), the list's fields as DART states them. `READ` — one per receipt day and listed
///   class (`row_key` = `read|<YYYY-MM-DD>|<class>`): `status` `OK` · `EMPTY` · `INCOMPLETE` ·
///   `FAILED:<code>`, `items` the rows listed, `total` DART's `total_count`.
/// * Commit key = `row_key`; `available_at_ns` = the first read that listed the row (a read: its
///   first complete read), `last_seen_ns` the latest; `collected_at_ns` the run.
pub fn dart_filings_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("row_kind", false),
        utf8("row_key", false),
        utf8("rcept_no", true),
        utf8("corp_code", true),
        utf8("corp_name", true),
        utf8("stock_code", true),
        utf8("corp_cls", false),
        utf8("report_nm", true),
        utf8("flr_nm", true),
        Field::new("rcept_dt", DataType::Date32, false),
        utf8("rm", true),
        utf8("status", true),
        Field::new("items", DataType::Int64, true),
        Field::new("total", DataType::Int64, true),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("last_seen_ns", DataType::Int64, false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `sec_filings.v1` — the filings SEC's submissions answer lists for a filer (its `filings.recent`
/// block and the older pages read, `stock-filings sec-filings`, `stock_analysis::sec_filings`):
/// partition `market=US/bucket=<NN>` (CIK mod 64), rows ordered by CIK then acceptance.
///
/// * One row per CIK × accession, every form, as stated: `form` (trimmed, upper case),
///   `filing_date`, `report_date`, `accepted_at_ns` (`acceptanceDateTime` read as UTC, the way the
///   Python readers read it; null when not stated), `primary_document` (as stated, a rendering
///   folder included), its description, the 8-K `items` (as stated), `size`, the XBRL flags.
/// * Commit key = (`cik`, `accession`); a later listing replaces the stated fields and moves
///   `last_seen_ns`, `first_seen_ns` (the first run that listed it) is kept — a filing never
///   leaves (a reader at an instant takes the rows accepted by it).
/// * `source_id` = `sec_submissions`; `collected_at_ns` the run that last wrote the row.
/// * How far a filer's list was read — so "no filing" is told from "not read" — is
///   [`sec_filers_schema_v1`]'s.
pub fn sec_filings_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("cik", DataType::Int64, false),
        utf8("accession", false),
        utf8("form", false),
        Field::new("filing_date", DataType::Date32, false),
        Field::new("report_date", DataType::Date32, true),
        Field::new("accepted_at_ns", DataType::Int64, true),
        utf8("primary_document", true),
        utf8("primary_doc_description", true),
        utf8("items", true),
        Field::new("size", DataType::Int64, true),
        Field::new("is_xbrl", DataType::Boolean, true),
        Field::new("is_inline_xbrl", DataType::Boolean, true),
        Field::new("first_seen_ns", DataType::Int64, false),
        Field::new("last_seen_ns", DataType::Int64, false),
        utf8("source_id", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `sec_filers.v1` — one submissions read of a US filer (`stock-filings sec-filings`,
/// `stock_analysis::sec_filings`): partition `market=US/bucket=<NN>` (CIK mod 64, as
/// [`sec_filings_schema_v1`]), rows ordered by CIK then read.
///
/// * The filer as the answer states it at the read: `name`, `sic` and `sic_description` (the SEC's
///   Standard Industrial Classification — `6770` = blank checks), `entity_type`, `category` (the
///   filer status), `fiscal_year_end` (`MMDD`), `state_of_incorporation`, `tickers` and `exchanges`
///   (as listed, blanks dropped). A field the answer leaves blank is null. Point in time: known
///   from `read_at_ns` — a reader at an instant takes the latest read by then; before the filer's
///   first read nothing is known of it (no value is back-dated to its filings).
/// * Coverage — what `sec_filings` holds of the filer's list after the read: `covered_from` = the
///   earliest filing day from which every filing SEC listed by `read_at_ns` is held (the recent
///   block and the older pages read, joined to the previous read's coverage when they meet; null
///   when none is established — the filer has no filing, or the read met an entry it could not
///   keep); `history_complete` = no older page is left unread (the whole list is held). `recent_count`, `pages` (the older pages the answer names) and `pages_read`
///   say how it was read.
/// * Commit key = (`cik`, `read_at_ns`); a read is never replaced.
/// * `source_id` = `sec_submissions`; `collected_at_ns` the run.
pub fn sec_filers_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("cik", DataType::Int64, false),
        Field::new("read_at_ns", DataType::Int64, false),
        utf8("name", true),
        utf8("sic", true),
        utf8("sic_description", true),
        utf8("entity_type", true),
        utf8("category", true),
        utf8("fiscal_year_end", true),
        utf8("state_of_incorporation", true),
        list("tickers", DataType::Utf8),
        list("exchanges", DataType::Utf8),
        Field::new("recent_count", DataType::Int64, false),
        Field::new("pages", DataType::Int64, false),
        Field::new("pages_read", DataType::Int64, false),
        Field::new("covered_from", DataType::Date32, true),
        Field::new("history_complete", DataType::Boolean, false),
        utf8("source_id", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `sec_documents.v1` — one file of a US filer's SEC filing as the archive
/// (`www.sec.gov/Archives/edgar/data/<cik>/<accession>/<document>`) served it
/// (`stock-filings sec-documents`, `stock_analysis::sec_documents`): partition
/// `market=US/bucket=<NNNN>/year=<YYYY>` (CIK mod 1,024 and the filing day's year — the store only
/// grows, so a write rewrites one year of one filer, and a company analysis reads the few
/// partitions its filer's latest filings span), rows ordered by CIK, accession, document.
///
/// * `cik` the filer whose list (`sec_filings.v1`) names the filing (a Schedule 13D/G is listed
///   under its filer and its subject — kept under each filer in scope), `accession`, `document` the
///   file's name in the filing's folder.
/// * `role`: `PRIMARY` (the filing's primary document, the rendering folder of an XML form dropped),
///   `INDEX` (an 8-K's or 6-K's `<accession>-index.html`, the page that declares its exhibits'
///   types), `EXHIBIT` (an `EX-99` exhibit that page declares); `doc_type` = the form for a primary,
///   the declared type for an exhibit (`EX-99.1`), null for an index.
/// * `form`, `filing_date` the filing's, `available_at_ns` = its SEC acceptance
///   (`acceptanceDateTime`) — a filing without one is not read, so every row is point in time.
/// * `content` = the bytes read as UTF-8, an invalid sequence replaced (the Python readers'
///   `decode("utf-8", "replace")`); an `EXHIBIT`'s first 200,000 characters (`truncated`), a
///   primary and an index whole. `bytes` = the file's size, `chars` = the characters of the whole
///   decoded text, `source_sha256` = sha256 of the file's bytes (the inline-XBRL evidence's
///   document hash).
/// * Commit key = (`cik`, `accession`, `document`); a row is appended once and never replaced (an
///   SEC filing's files never change — a correction is another accession). `fetched_at_ns` the
///   read; `source_id` = `sec_archives`; `rule_version` the selection and storage rule.
/// * What a filer's latest filings lack (not read yet, a read that failed, a file over the size
///   guard) is the fetcher's per-filer record (`provider_cache` `secdoc_<cik>`), never a row.
pub fn sec_documents_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("cik", DataType::Int64, false),
        utf8("accession", false),
        utf8("document", false),
        utf8("role", false),
        utf8("doc_type", true),
        utf8("form", false),
        Field::new("filing_date", DataType::Date32, false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("url", false),
        utf8("content", false),
        Field::new("bytes", DataType::Int64, false),
        Field::new("chars", DataType::Int64, false),
        Field::new("truncated", DataType::Boolean, false),
        utf8("source_sha256", false),
        Field::new("fetched_at_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("rule_version", false),
    ])
}

/// `sec_schedule13.v1` — one structured Schedule 13D/G filing (`SCHEDULE 13D`, `SCHEDULE 13G` and
/// their `/A`, EDGAR's XML forms) as its primary XML states it (`stock-filings sec-documents`,
/// `stock_analysis::sec_schedule13`): partition `market=US/bucket=<NN>` (CIK mod 64, as
/// `sec_filings.v1`), rows ordered by CIK then acceptance.
///
/// * `cik` the filer whose list names the filing (the subject, or the holder when the holder is
///   itself a filer in scope); `issuer_cik` the subject the XML states — a row whose `issuer_cik`
///   is not `cik` is the filer's own holding in another company, kept so a reader of the filer's
///   latest filings counts it as read.
/// * `status`: `PARSED`, else why the XML gives no holding — `XML_UNREADABLE`,
///   `NOT_A_SCHEDULE` (the root is not `edgarSubmission`), `NO_REPORTER`; the fields are null then.
/// * `reporter` the first reporting person (or filing person) as stated, `reporters` every
///   reporting person in order; `cusip` the subject's CUSIP when the XML names exactly one
///   (`cusips` = every distinct one, upper case), `security_title`, `event_date` (the event that
///   requires the filing), `shares` (the aggregate amount beneficially owned), `holding_pct` (the
///   percent of class), `previous_accession` (the amended filing an `/A` names), `rule` (13G's
///   Rule 13d-1 designation), the four voting and dispositive powers — the first value stated,
///   null when not stated, never 0.
/// * `available_at_ns` = the filing's SEC acceptance; `document` / `document_sha256` = the XML's
///   `sec_documents.v1` row (a parser revision re-reads it without a request).
/// * Commit key = (`cik`, `accession`); a row is replaced only by another `parser_revision`.
///   `source_id` = `sec_archives`; `computed_at_ns` the parse.
pub fn sec_schedule13_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("cik", DataType::Int64, false),
        utf8("accession", false),
        utf8("form", false),
        Field::new("filing_date", DataType::Date32, false),
        Field::new("available_at_ns", DataType::Int64, false),
        utf8("document", false),
        utf8("document_sha256", false),
        utf8("status", false),
        utf8("reporter", true),
        list("reporters", DataType::Utf8),
        Field::new("issuer_cik", DataType::Int64, true),
        utf8("issuer_name", true),
        utf8("cusip", true),
        list("cusips", DataType::Utf8),
        utf8("security_title", true),
        Field::new("event_date", DataType::Date32, true),
        f64n("shares"),
        f64n("holding_pct"),
        utf8("previous_accession", true),
        utf8("rule", true),
        f64n("sole_voting_power"),
        f64n("shared_voting_power"),
        f64n("sole_dispositive_power"),
        f64n("shared_dispositive_power"),
        utf8("source_id", false),
        utf8("parser_revision", false),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `company_news.v1` — the company news (`stock_analysis::company_news`): partition
/// `market=<US|KR>/month=<YYYY-MM>/bucket=<NN>` (the statements' bucket of the ticker), rows
/// ordered by instrument.
///
/// * `row_kind` `ITEM` — US: one news item a Finnhub `/company-news` read listed:
///   `published_at_ns`, `headline`, `source`, `url`, `summary`, `category`, `related` as stated;
///   `item_key` = `finnhub_news_<24 hex>` (the retired Python's evidence revision). KR: one raw item
///   of a Naver news search: `headline` = the title as sent, `summary` = the description,
///   `url` = `originallink` else `link`, `published_at_ns` = the `pubDate`; `item_key` =
///   `naver_<24 hex>` (a collection identity). `READ` — one per ticker and read day (New York ·
///   Seoul; `item_key` = `read|<YYYY-MM-DD>`): `status` `OK` · `EMPTY` · `FAILED:<code>`, the
///   window asked (US), the items listed.
/// * `name_queried` = the company name a KR search asked (null on US rows); `instrument_id` = the
///   symbol master's permanent id at the read (null on a `FAILED:UNRESOLVED` read); `ticker` the
///   symbol asked. Commit key = (`ticker`, `item_key`).
/// * `available_at_ns` = the first receipt that listed the row (kept on merge), `last_seen_ns`
///   the latest; `collected_at_ns` the pass that collected it.
pub fn company_news_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("row_kind", false),
        utf8("instrument_id", true),
        utf8("ticker", false),
        utf8("name_queried", true),
        utf8("item_key", false),
        Field::new("provider_id", DataType::Int64, true),
        Field::new("published_at_ns", DataType::Int64, true),
        utf8("headline", true),
        utf8("source", true),
        utf8("url", true),
        utf8("summary", true),
        utf8("category", true),
        utf8("related", true),
        Field::new("window_from", DataType::Date32, true),
        Field::new("window_to", DataType::Date32, true),
        Field::new("items", DataType::Int64, true),
        utf8("status", true),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("last_seen_ns", DataType::Int64, false),
        utf8("source_id", false),
        utf8("source_revision", false),
        Field::new("collected_at_ns", DataType::Int64, false),
    ])
}

/// `filing_documents.v1` — one disclosure's original document as the producer extracted it
/// (`stockbot/markets/kr/sources/dart_document_metrics.py`), partition
/// `market=<M>/bucket=<NNNN>` (receipt-number hash — filing days are too skewed to partition by).
///
/// `document` is the extracted text verbatim, `source_sha256` the sha256 of the provider bytes it
/// was extracted from (`None` when the old cache did not record it), `extra` any other fields of
/// the old cache record as a JSON object. A document extracted by another parser revision is
/// another row of the same receipt.
pub fn filing_documents_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("receipt_no", false),
        utf8("market", false),
        Field::new("receipt_date", DataType::Date32, false),
        utf8("parser_revision", false),
        utf8("source_sha256", true),
        utf8("document", false),
        utf8("extra", true),
        utf8("source_path", false),
        utf8("source_file_sha256", true),
        Field::new("source_mtime_ns", DataType::Int64, true),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `filing_digests.v1` — one local-LLM digest record of a disclosure
/// (`stockbot/analysis/filing_digest.py`, `filing_llm_digest.v1`), partition
/// `market=<M>/month=<YYYY-MM>`.
///
/// `record` is the record verbatim (JSON text); the identity the producer matches on
/// (`source_doc_fingerprint`, `model`, `prompt_revision`), its time and outcome and the digest
/// object are columns so a reader selects without parsing every record.
pub fn filing_digests_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("receipt_no", false),
        utf8("market", false),
        Field::new("receipt_date", DataType::Date32, false),
        utf8("schema_version", true),
        utf8("source_doc_fingerprint", true),
        utf8("model", true),
        utf8("prompt_revision", true),
        utf8("created_at", true),
        utf8("status", true),
        utf8("digest", true),
        utf8("record", false),
        utf8("record_sha256", false),
        utf8("source_path", false),
        Field::new("source_mtime_ns", DataType::Int64, true),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `analysis_scores.v1` — the stored `company_analysis_scores.v1` document of one instrument
/// (the score job `stock-analysis scores`, `stock_analysis::score_formulas::batch`; the Python
/// `analysis_scores.py` it replaced is retired), partition `market=<M>/bucket=<NN>` (the
/// `analysis_deep` symbol bucket). One row per instrument, replaced when the producer writes it
/// again; `analysis_id` and `formula_revision` are what the document rests on.
pub fn analysis_scores_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("analysis_id", true),
        utf8("formula_revision", true),
        utf8("document", false),
        utf8("document_sha256", false),
        utf8("source_path", false),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// Immutable original bytes, partitioned by source-cutoff month and existing symbol bucket.
pub fn analysis_artifacts_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        utf8("kind", false),
        utf8("document_sha256", false),
        utf8("source_analysis_id", false),
        utf8("source_revision", false),
        utf8("source_pit_cutoff", false),
        utf8("capture_mode", false),
        utf8("document", false),
        utf8("writer", false),
        Field::new("archived_at_ns", DataType::Int64, false),
    ])
}

/// Local publisher observations, not upstream publication or commit-visibility receipts.
/// Partitioned by kind and 256 identity buckets; no individual revision JSON sidecars.
pub fn knowledge_events_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("item_id", false),
        utf8("kind", false),
        utf8("event_id", false),
        utf8("phase", false),
        utf8("document_sha256", false),
        utf8("declared_registered_at", false),
        utf8("document", false),
        utf8("writer", false),
        Field::new("observed_at_ns", DataType::Int64, false),
    ])
}

/// `chart_series.v1` — one immutable bar set as the producer stored it
/// (`stockbot/analysis/chart_series_store.py`), partition `bucket=<NNN>` (hash of the id).
///
/// `document` is the `chart_series.v1` JSON verbatim — its `bar_set_id` is what analyses,
/// candidates and evaluations pin, so the set is kept whole and never rewritten; identity,
/// size and provenance are columns.
pub fn chart_series_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("bar_set_id", false),
        utf8("market", false),
        utf8("symbol", false),
        utf8("interval", false),
        utf8("as_of", true),
        utf8("source", true),
        Field::new("bar_count", DataType::Int64, false),
        utf8("document", false),
        utf8("source_path", false),
        utf8("source_file_sha256", true),
        Field::new("source_mtime_ns", DataType::Int64, true),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `chart_latest.v1` — which bar set is the latest chart of an instrument and interval, one row
/// per (market, symbol, interval), partition `scope=all`. Written again when the producer moves
/// the pointer (a partial series never replaces a fuller one — the producer's downgrade guard).
pub fn chart_latest_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        utf8("symbol", false),
        utf8("interval", false),
        utf8("bar_set_id", false),
        Field::new("bar_count", DataType::Int64, false),
        utf8("source", true),
        utf8("as_of", true),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `provider_cache.v1` — one cached provider response (the producer's own request cache: OpenDART
/// statements, disclosure lists, governance and structured-risk responses, corp codes), partition
/// `source=<S>/kind=<K>/bucket=<NNNN>`.
///
/// A cache, not a ledger: a key written again replaces its row (`written_at_ns` says when).
/// `record` is the cached JSON verbatim.
pub fn provider_cache_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("source", false),
        utf8("kind", false),
        utf8("cache_key", false),
        utf8("record", false),
        utf8("record_sha256", false),
        Field::new("record_bytes", DataType::Int64, false),
        utf8("source_path", false),
        Field::new("source_mtime_ns", DataType::Int64, true),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `analysis_evaluations.v1` — one metric of one instrument under
/// `stockbot/analysis/metric_evaluations.py`'s rules (`rule_version` names the version).
///
/// `sector_*` = the same-sector comparison, `self_*` = the instrument's own annual history.
/// A block that could not be judged is `status` `NOT_READY` with its reason — never a 0.
pub fn analysis_evaluations_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("rule_version", false),
        utf8("evaluation_as_of", true),
        Field::new("universe_count", DataType::Int32, false),
        Field::new("metric_order", DataType::Int32, false),
        utf8("metric", false),
        utf8("unit", true),
        utf8("direction", false),
        f64n("value"),
        utf8("period", true),
        utf8("value_as_of", true),
        utf8("status", false),
        utf8("blank_reason", true),
        utf8("sector_status", false),
        utf8("sector_group", true),
        Field::new("sector_sample", DataType::Int32, true),
        Field::new("sector_min_sample", DataType::Int32, false),
        f64n("sector_percentile"),
        Field::new("sector_rank_high", DataType::Int32, true),
        f64n("sector_median"),
        utf8("sector_position", true),
        utf8("sector_verdict", true),
        utf8("sector_peer_as_of_min", true),
        utf8("sector_peer_as_of_max", true),
        utf8("sector_blank_reason", true),
        utf8("self_status", false),
        Field::new("self_sample", DataType::Int32, true),
        Field::new("self_min_sample", DataType::Int32, false),
        list("self_periods", DataType::Utf8),
        list("self_values", DataType::Float64),
        f64n("self_percentile"),
        utf8("self_position", true),
        utf8("self_verdict", true),
        utf8("self_blank_reason", true),
    ])
}

/// `edge_events.v1` — one labelled MEA-16 event (`stock_data::edge::events`).
///
/// Prices are raw ticks at `price_scale`. `segment` is the instrument's continuous stretch
/// (`stock_data::edge::segments`); `anchor` indexes the zone / structure list of that segment.
/// A label that could not be observed to its end is `CENSORED` with `censor_reason` — never a
/// win or a loss; `resolved_date`/`bars_to_outcome` are absent unless the label resolved.
pub fn edge_events_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("event_rule", false),
        utf8("kind", false),
        utf8("side", false),
        utf8("condition", false),
        Field::new("segment", DataType::Int32, false),
        Field::new("anchor", DataType::Int32, false),
        Field::new("anchor_confirmed_date", DataType::Date32, false),
        Field::new("ordinal", DataType::Int32, false),
        Field::new("event_date", DataType::Date32, false),
        Field::new("event_ts_ns", DataType::Int64, false),
        Field::new("window_bars", DataType::Int32, false),
        utf8("outcome", false),
        utf8("censor_reason", true),
        Field::new("resolved_date", DataType::Date32, true),
        Field::new("bars_to_outcome", DataType::Int32, true),
        Field::new("reference", DataType::Int64, false),
        Field::new("target", DataType::Int64, false),
        Field::new("invalidation", DataType::Int64, true),
        Field::new("price_scale", DataType::Int32, false),
        f64n("atr"),
        f64n("mfe_atr"),
        f64n("mae_atr"),
    ])
}

/// The columns of one `stock_data::edge::stats::Estimate`, under `prefix`.
fn estimate_fields(prefix: &str) -> Vec<Field> {
    vec![
        Field::new(format!("{prefix}n"), DataType::Int32, true),
        Field::new(format!("{prefix}hits"), DataType::Int32, true),
        f64n(&format!("{prefix}n_eff")),
        Field::new(format!("{prefix}clusters"), DataType::Int32, true),
        f64n(&format!("{prefix}rate")),
        f64n(&format!("{prefix}ci_lo")),
        f64n(&format!("{prefix}ci_hi")),
        utf8(&format!("{prefix}status"), true),
    ]
}

/// `edge_stats.v1` — the frequency summary of one MEA-16 event group over a market's
/// cross-section (`scope = MARKET`).
///
/// Every estimate block (`""` = the whole sample, `half1_`, `half2_`, `recent_`) carries the
/// resolved count, hits, effective sample, cluster count, rate, Wilson 95 % bounds and the
/// sample-rule status; under `NO_ESTIMATE` the rate and bounds are absent. Per-year blocks are
/// parallel lists (`year_*`). `params` is the event parameter set as JSON (a few hundred bytes).
pub fn edge_stats_schema_v1() -> Schema {
    let mut fields = vec![
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("scope", false),
        utf8("event_rule", false),
        utf8("stats_rule", false),
        utf8("segment_rule", false),
        utf8("params", false),
        utf8("kind", false),
        utf8("side", false),
        utf8("condition", false),
        Field::new("instruments", DataType::Int32, false),
        Field::new("events", DataType::Int32, false),
        Field::new("fails", DataType::Int32, false),
        Field::new("timeouts", DataType::Int32, false),
        Field::new("ambiguous", DataType::Int32, false),
        Field::new("censored", DataType::Int32, false),
        Field::new("censored_series_end", DataType::Int32, false),
        Field::new("censored_price_break", DataType::Int32, false),
        Field::new("censored_calendar_gap", DataType::Int32, false),
        Field::new("censored_zero_volume", DataType::Int32, false),
    ];
    for prefix in ["", "half1_", "half2_"] {
        fields.extend(estimate_fields(prefix));
    }
    fields.push(Field::new("stable", DataType::Boolean, true));
    fields.push(list("year_labels", DataType::Utf8));
    for name in [
        "year_n",
        "year_hits",
        "year_n_eff",
        "year_clusters",
        "year_rate",
        "year_ci_lo",
        "year_ci_hi",
    ] {
        fields.push(list(name, DataType::Float64));
    }
    fields.push(list("year_status", DataType::Utf8));
    fields.push(Field::new("recent_from_date", DataType::Date32, true));
    fields.extend(estimate_fields("recent_"));
    for block in ["bars_to_hit", "bars_to_fail", "mfe_atr", "mae_atr"] {
        for q in ["p25", "p50", "p75"] {
            fields.push(f64n(&format!("{block}_{q}")));
        }
    }
    fields.push(Field::new("first_date", DataType::Date32, true));
    fields.push(Field::new("last_date", DataType::Date32, true));
    fields.push(Field::new("computed_at_ns", DataType::Int64, false));
    Schema::new(fields)
}

/// `core_screen.v1` — the head of one `core_screen.v1` document (one market, one session),
/// partition `market=<M>/date=<YYYY-MM-DD>` (one row), replaced when the session is screened
/// again.
///
/// The scalars a reader selects on are columns; the small maps and lists the document carries
/// (`weights`, exposures, vintage counts, notes, the exclusion counts and the exclusions — symbol,
/// name, reasons) are `head_json` / `exclusions_json` text (a few to tens of KB). The ranked rows
/// are [`core_screen_rows_schema_v1`]; `document_sha256` (of the producer's document bytes) binds
/// the two — a head whose rows partition carries another digest is a half-written screen.
pub fn core_screen_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("trading_date", DataType::Date32, false),
        utf8("generated_at_utc", false),
        utf8("price_asof", false),
        utf8("value_asof", false),
        utf8("sector_asof", false),
        utf8("momentum_start", false),
        utf8("momentum_end", false),
        Field::new("universe_count", DataType::Int32, false),
        Field::new("ranked_count", DataType::Int32, false),
        Field::new("top_n", DataType::Int32, false),
        utf8("head_json", false),
        utf8("exclusions_json", false),
        utf8("document_sha256", false),
        Field::new("written_at_ns", DataType::Int64, false),
    ])
}

/// `core_screen_rows.v1` — the ranked rows of one screen, partition
/// `market=<M>/date=<YYYY-MM-DD>` (replaced whole when the session is screened again).
///
/// Every field of a `core_screen.v1` row is a column: the per-family and per-axis maps are
/// parallel lists (`family_names` / `family_scores`, `axis_names` / `axis_percentiles` /
/// `axis_values`, in the document's key order). A value the producer left blank is `NULL`; the
/// market-axis fields a KR row does not carry (`exchange`, `market_cap_usd`, …) are `NULL` too.
pub fn core_screen_rows_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("trading_date", DataType::Date32, false),
        Field::new("rank", DataType::Int32, false),
        utf8("symbol", false),
        utf8("name", false),
        utf8("board", false),
        utf8("sector", false),
        utf8("sector_code", false),
        utf8("percentile_basis", false),
        Field::new("sector_group_size", DataType::Int32, false),
        Field::new("composite_score", DataType::Float64, false),
        list("family_names", DataType::Utf8),
        list("family_scores", DataType::Float64),
        list("axis_names", DataType::Utf8),
        list("axis_percentiles", DataType::Float64),
        list("axis_values", DataType::Float64),
        Field::new("market_cap_100m", DataType::Int64, true),
        f64n("median_turnover_krw"),
        f64n("close"),
        utf8("close_date", false),
        utf8("fiscal_period_end", false),
        Field::new("months_accumulated", DataType::Int32, true),
        list("flags", DataType::Utf8),
        list("blank_reasons", DataType::Utf8),
        utf8("row_market", true),
        utf8("exchange", true),
        f64n("market_cap_usd"),
        f64n("median_dollar_volume_usd"),
        utf8("total_equity_asof", true),
        utf8("shares_asof", true),
        utf8("document_sha256", false),
    ])
}

/// `tag_edge_obs.v1` — one Rust-runner candidate's `candidate_tag` row (`runtime.sqlite`
/// generation 15) and its forward outcome: the first session opening at or after the screen
/// instant (`anchor_at_ns`), against the close of the session before it. `outcome` is `HIT` /
/// `MISS` (net of the market's round trip), `UNKNOWN` (a bar missing, invalid or across a
/// price break — `reason`), `PENDING` (no such session knowable yet) or `UNTAGGED` (the row has
/// no tags — `tag_status`). Partition `market=<M>`, replaced per run.
pub fn tag_edge_obs_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("rule", false),
        utf8("candidate_id", false),
        utf8("instrument_id", false),
        utf8("strategy_id", false),
        utf8("tag_status", false),
        utf8("tag_rule", false),
        Field::new("decided_at_ns", DataType::Int64, false),
        Field::new("anchor_at_ns", DataType::Int64, false),
        utf8("outcome", false),
        utf8("reason", true),
        Field::new("forward_date", DataType::Date32, true),
        Field::new("reference_date", DataType::Date32, true),
        f64n("reference_close"),
        f64n("forward_high"),
        f64n("upside_pct"),
        f64n("cost_pct"),
        f64n("net_upside_pct"),
        list("tags", DataType::Utf8),
        list("undecided", DataType::Utf8),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `setup_events.v1` — one scan-setup event of a market: the first session a setup (under one
/// timing) fired on an instrument over the floor, followed for `horizon` sessions by the research
/// harness's timing rule (`stock_data::screen::setups::track`). A later firing of the same
/// setup and timing while the event is still open (`continued`) is not a new event. Prices are
/// integers at `price_scale` on the view's back-adjusted basis at `as_of_date`; an event whose
/// window has not run `horizon` sessions yet is `window_complete = false` (its outcome is
/// provisional, never a win or a loss). `id_at_event` = the source code resolved in the symbol
/// master at the event's session (else only at the run's cutoff). The whole ledger of the run's
/// window is one snapshot.
pub fn setup_events_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("instrument_id", false),
        utf8("source_code", false),
        Field::new("id_at_event", DataType::Boolean, false),
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("event_rule", false),
        utf8("ledger_rule", false),
        Field::new("event_date", DataType::Date32, false),
        utf8("setup", false),
        utf8("timing", false),
        utf8("archetype", false),
        utf8("playbook", false),
        utf8("bucket", false),
        Field::new("fired", DataType::Boolean, false),
        Field::new("proximity_ok", DataType::Boolean, false),
        Field::new("observe_only", DataType::Boolean, false),
        f64n("entry_dist_atr"),
        f64n("turnover20"),
        Field::new("price_scale", DataType::Int32, false),
        Field::new("close", DataType::Int64, false),
        Field::new("entry", DataType::Int64, false),
        Field::new("invalidation", DataType::Int64, false),
        Field::new("hard_stop", DataType::Int64, false),
        f64n("atr"),
        Field::new("horizon", DataType::Int32, false),
        Field::new("bars_seen", DataType::Int32, false),
        Field::new("window_complete", DataType::Boolean, false),
        Field::new("continued", DataType::Int32, false),
        utf8("outcome", false),
        Field::new("fill_after", DataType::Int32, true),
        Field::new("end_after", DataType::Int32, false),
        Field::new("fill", DataType::Int64, true),
        Field::new("exit", DataType::Int64, true),
        f64n("gross"),
        f64n("net"),
        f64n("r"),
        f64n("mfe_r"),
        f64n("mae_r"),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}

/// `acc_inputs_rows.v1` — one `acc_inputs.v1` snapshot (the HIDDEN_GEM producer's run), one row
/// per input of an instrument (`scope = INSTRUMENT`), per default input (`DEFAULTS`, no
/// instrument) and one `SNAPSHOT` row (the producer and the source statuses as `document`, the
/// put bytes' sha256 as `source_sha256`). An instrument listed with no input has one
/// `INSTRUMENT` row with a null `input` and `document` `{}`. `document` is the input object
/// verbatim (status, reason, quality, records …); `status`, `quality`, the completeness span and
/// `record_count` are its queryable columns. Commit key `row_key`; partition
/// `market=<M>/snapshot=<as_of_date>.<produced_at_ns>`.
pub fn acc_inputs_rows_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        Field::new("as_of_ns", DataType::Int64, false),
        Field::new("produced_at_ns", DataType::Int64, false),
        utf8("row_key", false),
        utf8("scope", false),
        utf8("instrument_id", true),
        utf8("input", true),
        utf8("status", true),
        utf8("quality", true),
        Field::new("complete_from", DataType::Date32, true),
        Field::new("complete_through", DataType::Date32, true),
        Field::new("record_count", DataType::Int32, true),
        utf8("document", false),
        utf8("source_sha256", true),
    ])
}

/// `tag_edge_stats.v1` — one market's tag-edge run. `layer = HEAD` (one row, `rank` 0) carries
/// the run as `head_json` (sources, counts, rules, caveats, the blank reason); `VERDICT` rows are
/// the per-tag hit-rate lift with a one-sided binomial p (`n`, `hits`, `hit_rate`, `lift`);
/// `STRATIFIED` rows the per-registered-tag day-stratified exact test (`n_days` … `odds_ratio_mh`,
/// `edge` = the Mantel–Haenszel risk difference). `p_value` / `q_value` (BHY across the layer's
/// testable tags) / `significant` belong to both layers; `rank` is the layer's order.
pub fn tag_edge_stats_schema_v1() -> Schema {
    Schema::new(vec![
        utf8("market", false),
        Field::new("as_of_date", DataType::Date32, false),
        utf8("rule", false),
        utf8("layer", false),
        Field::new("rank", DataType::Int32, false),
        utf8("tag", true),
        utf8("family", true),
        Field::new("n", DataType::Int32, true),
        Field::new("hits", DataType::Int32, true),
        f64n("hit_rate"),
        f64n("lift"),
        Field::new("n_days", DataType::Int32, true),
        Field::new("n_informative", DataType::Int32, true),
        Field::new("treat_n", DataType::Int32, true),
        Field::new("treat_hits", DataType::Int32, true),
        Field::new("control_n", DataType::Int32, true),
        Field::new("control_hits", DataType::Int32, true),
        f64n("pooled_treat_rate"),
        f64n("pooled_control_rate"),
        f64n("edge"),
        f64n("odds_ratio_mh"),
        f64n("p_value"),
        f64n("q_value"),
        Field::new("significant", DataType::Boolean, true),
        Field::new("all_days_zero_treatment", DataType::Boolean, true),
        utf8("fdr_method", false),
        f64n("fdr_level"),
        utf8("head_json", true),
        Field::new("computed_at_ns", DataType::Int64, false),
    ])
}
