//! Schema-version registry and the reader compatibility rule (IN-0014 P0-5:
//! *"manifest 에 dataset/schema_version · additive/breaking evolution 규칙 +
//! reader compatibility matrix · migration 중 mixed read 는 명시 허용/거부"*).
//!
//! A `schema_version` string is not a label a writer chooses; it **resolves to
//! an Arrow schema** from `stock_domain::arrow_schema`, and both the writer and
//! the reader compare the data against it. Without that binding, `bars.v1` means
//! whatever the writer happened to hand in, and a column dropped upstream would
//! travel all the way to a scanner before anyone noticed.
//!
//! | dataset | version | Arrow contract |
//! |---|---|---|
//! | `bars` | `bars.v1` | [`bars_schema`] (`Timeframe::D1`) |
//! | `bars` | `bars.v2` | [`bars_schema_v2`] (`Timeframe::D1`) |
//! | `bars_rest` | `bars.v2` | [`bars_schema_v2`] — the collector's REST minute tape (`stock_stream::tape`), `bars` columns in a dataset of one writer |
//! | `features` | `features.v1` | [`features_schema`] |
//! | `candidates` | `candidates.v1` | [`candidates_schema`] |
//! | `decisions` | `decisions.v1` | [`decisions_schema`] |
//! | `symbol_master` | `symbol_master.v1` | [`symbol_master_schema`] |
//! | `fundamentals` | `fundamentals.v1` | [`fundamentals_schema`] |
//! | `events` | `events.v1` | [`events_schema`] |
//! | `corporate_actions` | `corporate_actions.v1` | [`corporate_actions_schema`] |
//! | `relations` | `relations.v1` | [`relations_schema`] |
//! | `segments` | `segments.v1` | [`segments_schema`] — one filing's segment/product breakdown of a metric for a fiscal period |
//! | `daily_values` | `daily_values.v1` | [`daily_values_schema`] — per-session values beside the bars, keyed by ticker |
//! | `investor_flows` | `investor_flows.v1` | [`investor_flows_schema`] — KR sessions by investor type, keyed by ticker (DAT-29) |
//! | `break_verdicts` | `break_verdicts.v1` | [`break_verdicts_schema`] — fact-checked verdicts on close-ratio breaks, keyed by permanent id (owner 2026-10-10) |
//! | `volume_profiles` | `volume_profiles.v1` | [`volume_profiles_schema`] — one ticker's regular-session volume at price per session, one `List<Int64>` column (STR-32 §1-1 E2) |
//! | `session_deltas` | `session_deltas.v1` | [`session_deltas_schema`] — one ticker's regular-session volume delta per session and method, approximate (bars) or measured (`trade_flow`), year × bucket partitions (owner 2026-10-18, the desk CVD pane) |
//! | `options_chain` | `options_chain.v1` | [`options_chain_schema`] — one KOSPI200 option series' observation per source (the exchange's daily rows, the broker's intraday board), underlying × source × period partitions (DESK-1018 §5.6, the desk macro panel and index popover) |
//! | `regular_session_values` | `regular_session_values.v1` | [`regular_session_values_schema`] — the KR kernels' regular-session day, keyed by ticker (owner 2026-10-12) |
//! | `quotes` | `quotes.v1` | [`quotes_schema_v1`] (this module) |
//! | `quotes` | `quotes.v2` | [`quotes_schema_v2`] — additive top-five depth sums |
//! | `quotes` | `quotes.v3` | [`quotes_schema_v3`] — additive ten-level ladder (SB-64) |
//! | `trade_flow` | `trade_flow.v1` | [`trade_flow_schema_v1`] — per-second buy/sell-initiated volume and 체결강도 (`stock_stream::flow`, SB-64) |
//! | `vi_state` | `vi_state.v1` | [`vi_state_schema_v1`] — the collector's polled KRX VI state (`stock_stream::vi`) |
//! | `vi_state` | `vi_state.v2` | [`vi_state_schema_v2`] — additive 기준가·상한가·하한가 of the same answer (D-5-BAND-VI) |
//! | `open_auction` | `open_auction.v1` | [`open_auction_schema_v1`] — the collector's polled KRX opening-call expected price of the lots and working orders before the open (`stock_stream::open_auction`, FIX-1025 D4) |
//! | `rank_snap` | `rank_snap.v1` | [`rank_snap_schema_v1`] — the collector's polled KRX ranking lists (`stock_stream::ranks`, STR-32 §3 PB-MOM) |
//! | `sector_index_snap` | `sector_index_snap.v1` | [`sector_index_snap_schema_v1`] — the collector's polled KIS industry indexes (`stock_stream::sector_index`, SB-64) |
//! | `trade_prints_large` | `trade_prints_large.v1` | [`trade_prints_large_schema_v1`] — the socket's large prints, kept one by one (`stock_stream::large_prints`, DESK-1018 §5.2) |
//! | `investor_intraday` | `investor_intraday.v1` | [`investor_intraday_schema_v1`] — the collector's polled KR intraday investor flow of the tape's targets (`stock_stream::investor_intraday`, DESK-1018 §5.1) |
//! | `credit_balance` | `credit_balance.v1` | [`credit_balance_schema_v1`] — the daily per-stock margin (신용) balances, KIS `FHPST04760000` (`stock_stream::credit_balance`, SB-64) |
//! | `stream_coverage` | `stream_coverage.v1` | [`stream_coverage_schema_v1`] — what the collector's realtime socket covered, per instrument and TR (`stock_stream::coverage`, SB-47) |
//! | `bars_rest_coverage` | `bars_rest_coverage.v1` | [`bars_rest_coverage_schema_v1`] — what the collector's REST minute tape received, per instrument (`stock_stream::rest_coverage`, lead 6e 2026-10-14) |
//! | `instrument_reference` | `instrument_reference.v1` | [`crate::analysis_schema`] |
//! | `instrument_reference` | `instrument_reference.v2` | additive original share kind and separate equity/share dates |
//! | `fundamental_periods` | `fundamental_periods.v1` | [`crate::analysis_schema`] |
//! | `fundamental_periods` | `fundamental_periods.v2` | additive original receipt columns |
//! | `analysis_universe` | `analysis_universe.v1` | [`crate::analysis_schema`] |
//! | `analysis_universe` | `analysis_universe.v2` | additive per-metric valuation inputs and actual BPS shares |
//! | `analysis_universe` | `analysis_universe.v3` | additive original annual pair pins and component exclusions |
//! | `analysis_evaluations` | `analysis_evaluations.v1` | [`crate::analysis_schema`] |
//! | `analysis_deep` | `analysis_deep.v1` | [`crate::analysis_schema`] |
//! | `company_report` | `company_report.v1` | [`crate::analysis_schema`] — the instrument page's company reports |
//! | `mover_capture` | `mover_capture.v1` | [`crate::analysis_schema`] — the missed-movers producer (§16 B) |
//! | `ai_selection_outcome` | `ai_selection_outcome.v1` | [`crate::analysis_schema`] — the AI final selection measured (DESK-1101 §4-9) |
//! | `card_day` | `card_day.v1` | [`crate::analysis_schema`] — every card the runner graded, A to D, with its breakdown (owner 2026-11-03) |
//! | `statements` | `statements.v1` | [`crate::analysis_schema`] — the full financial statements (RPT-N1) |
//! | `sec_facts` | `sec_facts.v1` | [`crate::analysis_schema`] — the SEC XBRL facts the statements read (RPT-N1) |
//! | `consensus` | `consensus.v1` | [`crate::analysis_schema`] — the analysts' consensus (RPT-N3) |
//! | `ownership` | `ownership.v1` | [`crate::analysis_schema`] — who holds and trades the shares (RPT-N5) |
//! | `dilution` | `dilution.v1` | [`crate::analysis_schema`] — the KR bonds' dilution ledger (RPT-N4) |
//! | `risk_factors` | `risk_factors.v1` | [`crate::analysis_schema`] — what the company's own filings say could go wrong (RPT-N6) |
//! | `filing_documents` | `filing_documents.v1` | [`crate::analysis_schema`] |
//! | `filing_digests` | `filing_digests.v1` | [`crate::analysis_schema`] |
//! | `provider_cache` | `provider_cache.v1` | [`crate::analysis_schema`] |
//! | `chart_series` | `chart_series.v1` | [`crate::analysis_schema`] |
//! | `chart_latest` | `chart_latest.v1` | [`crate::analysis_schema`] |
//! | `analysis_scores` | `analysis_scores.v1` | [`crate::analysis_schema`] |
//! | `analysis_artifacts` | `analysis_artifacts.v1` | [`crate::analysis_schema`] |
//! | `core_screen` | `core_screen.v1` | [`crate::analysis_schema`] — one head row per screen |
//! | `core_screen_rows` | `core_screen_rows.v1` | [`crate::analysis_schema`] — the ranked rows |
//! | `sec_documents` | `sec_documents.v1` | [`crate::analysis_schema`] — the US filings' own files (primary, index, EX-99) the company analysis reads |
//! | `sec_schedule13` | `sec_schedule13.v1` | [`crate::analysis_schema`] — the structured Schedule 13D/G filings as their XML states them |
//!
//! Adding a version here is the deliberate act that makes a migration readable;
//! it is not something a writer can do by writing a new string into a manifest.
//!
//! A schema is a shape, and the three canonical **source** datasets have rules a
//! shape cannot state — an adjustment factor without the action it came from, a
//! date-only filing stamped as midnight, a revision that supersedes nothing.
//! Those rules live in `stock_domain::canonical`; the `features` rules (value
//! column per kind, writer-side quality, market-scope placement) live in
//! `stock_domain::feature_rows`. [`validate_rows`] is the single place this crate
//! binds a dataset to them, exactly as [`expected_schema`] binds it to a field
//! list.

use arrow::array::{RecordBatch, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, bars_schema_v2, break_verdicts_schema, candidates_schema,
    corporate_actions_schema, daily_values_schema, dart_list_receipts_schema, decisions_schema,
    events_schema, features_schema, fundamentals_schema, investor_flows_schema,
    nport_contributions_schema, options_chain_schema, regular_session_values_schema,
    relations_schema, sec_fetch_receipts_schema, segments_schema, session_deltas_schema,
    symbol_master_schema, volume_profiles_schema,
};
use stock_domain::canonical;
use stock_domain::feature_rows;
use stock_domain::lake::FEATURES_DATASET;

use crate::analysis_schema::{
    ACC_INPUTS_DATASET, ACC_INPUTS_ROWS_V1, AI_SELECTION_OUTCOME_DATASET, AI_SELECTION_OUTCOME_V1,
    ANALYSIS_ARTIFACTS_DATASET, ANALYSIS_ARTIFACTS_V1, ANALYSIS_DEEP_DATASET, ANALYSIS_DEEP_V1,
    ANALYSIS_EVALUATIONS_DATASET, ANALYSIS_EVALUATIONS_V1, ANALYSIS_SCORES_DATASET,
    ANALYSIS_SCORES_HISTORY_DATASET, ANALYSIS_SCORES_HISTORY_V1, ANALYSIS_SCORES_V1,
    ANALYSIS_UNIVERSE_DATASET, ANALYSIS_UNIVERSE_V1, ANALYSIS_UNIVERSE_V2, ANALYSIS_UNIVERSE_V3,
    ANALYSIS_UNIVERSE_V4, CARD_DAY_DATASET, CARD_DAY_V1, CHART_LATEST_DATASET, CHART_LATEST_V1,
    CHART_SERIES_DATASET, CHART_SERIES_V1, COMPANY_NEWS_DATASET, COMPANY_NEWS_V1,
    COMPANY_REPORT_DATASET, COMPANY_REPORT_V1, CONSENSUS_DATASET, CONSENSUS_V1,
    CORE_SCREEN_DATASET, CORE_SCREEN_ROWS_DATASET, CORE_SCREEN_ROWS_V1, CORE_SCREEN_V1,
    DART_FILINGS_DATASET, DART_FILINGS_V1, DILUTION_DATASET, DILUTION_V1, EDGE_EVENTS_DATASET,
    EDGE_EVENTS_V1, EDGE_STATS_DATASET, EDGE_STATS_V1, FILING_DIGESTS_DATASET, FILING_DIGESTS_V1,
    FILING_DOCUMENTS_DATASET, FILING_DOCUMENTS_V1, FUNDAMENTAL_PERIODS_DATASET,
    FUNDAMENTAL_PERIODS_V1, FUNDAMENTAL_PERIODS_V2, INSTRUMENT_REFERENCE_DATASET,
    INSTRUMENT_REFERENCE_V1, INSTRUMENT_REFERENCE_V2, INSTRUMENT_REFERENCE_V3,
    KNOWLEDGE_EVENTS_DATASET, KNOWLEDGE_EVENTS_V1, KR_ETF_HOLDINGS_DATASET, KR_ETF_HOLDINGS_V1,
    MOVER_CAPTURE_DATASET, MOVER_CAPTURE_V1, NPORT_SECTOR_FLOW_DATASET, NPORT_SECTOR_FLOW_V1,
    OWNERSHIP_DATASET, OWNERSHIP_V1, PROVIDER_CACHE_DATASET, PROVIDER_CACHE_V1,
    RISK_FACTORS_DATASET, RISK_FACTORS_V1, SEC_13F_FILINGS_DATASET, SEC_13F_FILINGS_V1,
    SEC_13F_HOLDINGS_DATASET, SEC_13F_HOLDINGS_V1, SEC_DOCUMENTS_DATASET, SEC_DOCUMENTS_V1,
    SEC_FACTS_DATASET, SEC_FACTS_V1, SEC_FILERS_DATASET, SEC_FILERS_V1, SEC_FILINGS_DATASET,
    SEC_FILINGS_V1, SEC_FTD_BALANCES_DATASET, SEC_FTD_BALANCES_V1, SEC_SCHEDULE13_DATASET,
    SEC_SCHEDULE13_V1, SETUP_EVENTS_DATASET, SETUP_EVENTS_V1, STATEMENTS_DATASET, STATEMENTS_V1,
    TAG_EDGE_OBS_DATASET, TAG_EDGE_OBS_V1, TAG_EDGE_STATS_DATASET, TAG_EDGE_STATS_V1,
    US_OFFICIAL_RECORDS_DATASET, US_OFFICIAL_RECORDS_V1, acc_inputs_rows_schema_v1,
    ai_selection_outcome_schema_v1, analysis_artifacts_schema_v1, analysis_deep_schema_v1,
    analysis_evaluations_schema_v1, analysis_scores_schema_v1, analysis_universe_schema_v1,
    analysis_universe_schema_v2, analysis_universe_schema_v3, analysis_universe_schema_v4,
    card_day_schema_v1, chart_latest_schema_v1, chart_series_schema_v1, company_news_schema_v1,
    company_report_schema_v1, consensus_schema_v1, core_screen_rows_schema_v1,
    core_screen_schema_v1, dart_filings_schema_v1, dilution_schema_v1, edge_events_schema_v1,
    edge_stats_schema_v1, filing_digests_schema_v1, filing_documents_schema_v1,
    fundamental_periods_schema_v1, fundamental_periods_schema_v2, instrument_reference_schema_v1,
    instrument_reference_schema_v2, instrument_reference_schema_v3, knowledge_events_schema_v1,
    kr_etf_holdings_schema_v1, mover_capture_schema_v1, nport_sector_flow_schema_v1,
    ownership_schema_v1, provider_cache_schema_v1, risk_factors_schema_v1,
    sec_13f_filings_schema_v1, sec_13f_holdings_schema_v1, sec_documents_schema_v1,
    sec_facts_schema_v1, sec_filers_schema_v1, sec_filings_schema_v1, sec_ftd_balances_schema_v1,
    sec_schedule13_schema_v1, setup_events_schema_v1, statements_schema_v1, tag_edge_obs_schema_v1,
    tag_edge_stats_schema_v1, us_official_records_schema_v1,
};
use crate::error::LakeError;

/// OHLCV bars, first contract.
pub const BARS_V1: &str = "bars.v1";
/// OHLCV bars with the row's own ingest clock (`ingested_at_ns`), additive.
///
/// Both versions are readable and neither is rewritten into the other: a
/// partition keeps the version its committed generation names, so a `bars.v1`
/// partition still merges as `bars.v1` and only a partition first written under
/// this version carries the per-row delivery clock
/// (`STRATEGY.md` §3-6 `DELIVERY_REPLAY`).
pub const BARS_V2: &str = "bars.v2";
/// Long-format features, first contract.
pub const FEATURES_V1: &str = "features.v1";
/// Candidate registry history, first contract.
pub const CANDIDATES_V1: &str = "candidates.v1";
/// Decision transitions, first contract.
pub const DECISIONS_V1: &str = "decisions.v1";
/// Symbol-master ledger, first contract (S8 E-5b, `stock-symbol`).
pub const SYMBOL_MASTER_V1: &str = "symbol_master.v1";
/// Long-format fundamentals facts, first contract (S8 E-5c).
pub const FUNDAMENTALS_V1: &str = "fundamentals.v1";
/// Canonical public events, first contract (S8 E-5c).
pub const EVENTS_V1: &str = "events.v1";
/// Corporate actions (layers 1 and 2), first contract (S8 E-5c).
pub const CORPORATE_ACTIONS_V1: &str = "corporate_actions.v1";
/// Company relationship edges, first contract (DAT-24).
pub const RELATIONS_V1: &str = "relations.v1";
/// One filing's segment/product breakdown of a metric for a fiscal period,
/// first contract (`stock_domain::canonical::SEGMENTS_DATASET`).
pub const SEGMENTS_V1: &str = "segments.v1";
/// Per-session values beside the bars, keyed by ticker, first contract
/// (`stock_domain::canonical::DAILY_VALUES_DATASET`).
pub const DAILY_VALUES_V1: &str = "daily_values.v1";
/// KR sessions by investor type, keyed by ticker, first contract
/// (`stock_domain::canonical::INVESTOR_FLOWS_DATASET`, DAT-29).
pub const INVESTOR_FLOWS_V1: &str = "investor_flows.v1";
/// Fact-checked verdicts on close-ratio breaks, first contract
/// (`stock_domain::canonical::BREAK_VERDICTS_DATASET`, owner decision 2026-10-10).
pub const BREAK_VERDICTS_V1: &str = "break_verdicts.v1";
/// Regular-session volume at price per ticker and session, first contract
/// (`stock_domain::canonical::VOLUME_PROFILES_DATASET`, STR-32 §1-1 E2).
pub const VOLUME_PROFILES_V1: &str = "volume_profiles.v1";
/// Regular-session volume delta per ticker, session and method, first contract
/// (`stock_domain::canonical::SESSION_DELTAS_DATASET`, owner decision 2026-10-18).
pub const SESSION_DELTAS_V1: &str = "session_deltas.v1";
/// One KOSPI200 option series' observation per source, first contract
/// (`stock_domain::canonical::OPTIONS_CHAIN_DATASET`, DESK-1018 §5.6).
pub const OPTIONS_CHAIN_V1: &str = "options_chain.v1";
/// SEC `submissions` read receipts, per instrument
/// (`stock_domain::canonical::SEC_FETCH_RECEIPTS_DATASET`, SB-54).
pub const SEC_FETCH_RECEIPTS_V1: &str = "sec_fetch_receipts.v1";
/// SEC N-PORT filings' parts per issuer ticker and per filing
/// (`stock_domain::canonical::NPORT_CONTRIBUTIONS_DATASET`, lead 6e 2026-10-15).
pub const NPORT_CONTRIBUTIONS_V1: &str = "nport_contributions.v1";
/// Complete reads of a KST day's DART filing list
/// (`stock_domain::canonical::DART_LIST_RECEIPTS_DATASET`, lead 6e 2026-10-14).
pub const DART_LIST_RECEIPTS_V1: &str = "dart_list_receipts.v1";
/// The KR kernels' regular-session day, keyed by ticker, first contract
/// (`stock_domain::canonical::REGULAR_SESSION_VALUES_DATASET`, owner decision 2026-10-12).
pub const REGULAR_SESSION_VALUES_V1: &str = "regular_session_values.v1";
/// End-of-second top of book of the HOT stream, first contract
/// (`stock_stream::quotes`).
pub const QUOTES_V1: &str = "quotes.v1";
/// `quotes.v1` plus the top-five depth sums of each book (STR-25 (C),
/// 2026-10-03): what the order-book imbalance reads.
pub const QUOTES_V2: &str = "quotes.v2";
/// `quotes.v2` plus the book's ladder, up to ten levels a side (SB-64, af
/// 2026-10-13): what the book-depth reading (`BOOK.DEPTH`) reads.
pub const QUOTES_V3: &str = "quotes.v3";
/// Dataset of the collector's per-second trade flow (`stock_stream::flow`, SB-64).
pub const TRADE_FLOW_DATASET: &str = "trade_flow";
/// One row per instrument per second with a print: volume by aggressor side, prints, 체결강도.
pub const TRADE_FLOW_V1: &str = "trade_flow.v1";
/// Dataset of the collector's polled KRX volatility-interruption state
/// (`stock_stream::vi`).
pub const VI_STATE_DATASET: &str = "vi_state";
/// One row per poll of one instrument's VI state (`inquire-price`
/// `vi_cls_code`/`ovtm_vi_cls_code`), first contract.
pub const VI_STATE_V1: &str = "vi_state.v1";
/// `vi_state.v1` plus the answer's 기준가 `stck_sdpr`, 상한가 `stck_mxpr` and
/// 하한가 `stck_llam` (D-5-BAND-VI, lead 46 2026-10-13): the broker's own
/// daily limits, which the runner sets beside the limits it computes —
/// evidence only.
pub const VI_STATE_V2: &str = "vi_state.v2";
/// Dataset of the collector's polled KRX opening-call expected price
/// (`stock_stream::open_auction`, FIX-1025 D4).
pub const OPEN_AUCTION_DATASET: &str = "open_auction";
/// One row per `FHKST01010200` answer of one KR instrument before the open: its
/// 예상체결 (`output2`), first contract.
pub const OPEN_AUCTION_V1: &str = "open_auction.v1";
/// Dataset of the collector's polled KRX ranking lists (`stock_stream::ranks`).
pub const RANK_SNAP_DATASET: &str = "rank_snap";
/// One row per ranked line of one list answer, first contract.
pub const RANK_SNAP_V1: &str = "rank_snap.v1";
/// Dataset of the collector's polled KIS industry indexes (`stock_stream::sector_index`, SB-64).
pub const SECTOR_INDEX_SNAP_DATASET: &str = "sector_index_snap";
/// One row per answered industry index of one poll, first contract.
pub const SECTOR_INDEX_SNAP_V1: &str = "sector_index_snap.v1";
/// Dataset of the socket's large prints (`stock_stream::large_prints`, DESK-1018 §5.2, f1
/// 2026-10-18).
pub const TRADE_PRINTS_LARGE_DATASET: &str = "trade_prints_large";
/// One row per large print, first contract.
pub const TRADE_PRINTS_LARGE_V1: &str = "trade_prints_large.v1";
/// Dataset of the collector's polled KR intraday investor flow (`stock_stream::investor_intraday`,
/// DESK-1018 §5.1, f1 2026-10-18).
pub const INVESTOR_INTRADAY_DATASET: &str = "investor_intraday";
/// One row per slot, investor and revision of one instrument's answer, first contract.
pub const INVESTOR_INTRADAY_V1: &str = "investor_intraday.v1";
/// Dataset of the daily per-stock margin balances (`stock_stream::credit_balance`, SB-64).
pub const CREDIT_BALANCE_DATASET: &str = "credit_balance";
/// One row per ticker, trade date and revision, first contract.
pub const CREDIT_BALANCE_V1: &str = "credit_balance.v1";

/// Dataset of what the collector's realtime socket covered (SB-47,
/// `stock_stream::coverage`): per instrument and trade TR, the intervals it was
/// subscribed and how far the TR was proven alive.
pub const STREAM_COVERAGE_DATASET: &str = "stream_coverage";
/// One row per subscription interval of one instrument on one TR, first contract.
pub const STREAM_COVERAGE_V1: &str = "stream_coverage.v1";

/// Datasets this build can read or write, with every version it understands.
pub const KNOWN: [(&str, &[&str]); 79] = [
    ("bars", &[BARS_V1, BARS_V2]),
    // Extended-session (pre-/after-market) minutes: the `bars` columns, kept
    // out of `bars` whose minutes every reader takes as the regular session
    // (`stock_domain::lake::bars_ext_partition`). Written by the provider
    // minute backfill, which commits `bars.v1` like its `bars` partitions.
    (BARS_EXT_DATASET, &[BARS_V1, BARS_V2]),
    // The REST minute tape: the `bars` columns, one writer (the collector),
    // kept apart from `bars/…/tf=M1` whose writer is the provider backfill.
    // Born with the receipt clock, so `bars.v2` only.
    (BARS_REST_DATASET, &[BARS_V2]),
    // The REST minute tape's extended-session minutes (pre-/after-market):
    // the `bars` columns, one writer (the collector), kept apart from
    // `bars_ext` whose writer is the provider backfill (its resume rule takes
    // a symbol-day already present as received) and from `bars_rest` whose
    // minutes every reader takes as the regular session. `bars.v2` only.
    (BARS_REST_EXT_DATASET, &[BARS_V2]),
    // The REST minute tape's NXT minutes (KR pre- and after-market, KIS division `NX`): the
    // `bars` columns and the `bars_rest_ext` layout, one writer (the collector), never merged
    // with KRX's bars (the extended-session NXT stop reads them, lead 6e ↔ de 2026-10-14).
    (BARS_NXT_DATASET, &[BARS_V2]),
    // What the REST minute tape received, per instrument (one writer, the collector, committed
    // beside the bars of the page that proved it): `bars_rest` writes no zero-volume minute, so
    // only this tells "nobody traded" from "not received yet" (lead 6e 2026-10-14).
    (BARS_REST_COVERAGE_DATASET, &[BARS_REST_COVERAGE_V1]),
    ("features", &[FEATURES_V1]),
    ("candidates", &[CANDIDATES_V1]),
    ("decisions", &[DECISIONS_V1]),
    ("symbol_master", &[SYMBOL_MASTER_V1]),
    (canonical::FUNDAMENTALS_DATASET, &[FUNDAMENTALS_V1]),
    (canonical::EVENTS_DATASET, &[EVENTS_V1]),
    (
        canonical::CORPORATE_ACTIONS_DATASET,
        &[CORPORATE_ACTIONS_V1],
    ),
    (canonical::RELATIONS_DATASET, &[RELATIONS_V1]),
    (canonical::SEGMENTS_DATASET, &[SEGMENTS_V1]),
    (canonical::DAILY_VALUES_DATASET, &[DAILY_VALUES_V1]),
    (canonical::INVESTOR_FLOWS_DATASET, &[INVESTOR_FLOWS_V1]),
    (canonical::BREAK_VERDICTS_DATASET, &[BREAK_VERDICTS_V1]),
    (canonical::VOLUME_PROFILES_DATASET, &[VOLUME_PROFILES_V1]),
    // The desk chart's CVD pane: one ticker's session volume delta, approximate and measured.
    (canonical::SESSION_DELTAS_DATASET, &[SESSION_DELTAS_V1]),
    // The desk's KOSPI200 option chain: the exchange's daily rows and the broker's board snapshots.
    (canonical::OPTIONS_CHAIN_DATASET, &[OPTIONS_CHAIN_V1]),
    (
        canonical::SEC_FETCH_RECEIPTS_DATASET,
        &[SEC_FETCH_RECEIPTS_V1],
    ),
    (
        canonical::NPORT_CONTRIBUTIONS_DATASET,
        &[NPORT_CONTRIBUTIONS_V1],
    ),
    (
        canonical::DART_LIST_RECEIPTS_DATASET,
        &[DART_LIST_RECEIPTS_V1],
    ),
    (
        canonical::REGULAR_SESSION_VALUES_DATASET,
        &[REGULAR_SESSION_VALUES_V1],
    ),
    ("quotes", &[QUOTES_V1, QUOTES_V2, QUOTES_V3]),
    // The collector's per-second trade flow: what the runner's SESSION.FLOW reads (SB-64).
    (TRADE_FLOW_DATASET, &[TRADE_FLOW_V1]),
    // The socket's large prints, one by one: the desk's 대량체결 tape (DESK-1018 §5.2).
    (TRADE_PRINTS_LARGE_DATASET, &[TRADE_PRINTS_LARGE_V1]),
    // The collector's polled KRX VI state: what the runner's §5-1 X-3 hold reads.
    (VI_STATE_DATASET, &[VI_STATE_V1, VI_STATE_V2]),
    // The collector's polled KRX opening-call expected price: the runner's gap-down check of the
    // resting entries before the open (FIX-1025 D4).
    (OPEN_AUCTION_DATASET, &[OPEN_AUCTION_V1]),
    // The collector's polled KRX ranking lists: what the runner's intraday momentum discovery reads.
    (RANK_SNAP_DATASET, &[RANK_SNAP_V1]),
    // The collector's polled KIS industry indexes: the runner's intraday sector record rows (SB-64).
    (SECTOR_INDEX_SNAP_DATASET, &[SECTOR_INDEX_SNAP_V1]),
    // The collector's polled KR intraday investor flow: the desk's flow panel (DESK-1018 §5.1).
    (INVESTOR_INTRADAY_DATASET, &[INVESTOR_INTRADAY_V1]),
    // The daily per-stock margin balances (SB-64): the runner's margin record row, the company
    // report's 수급 section.
    (CREDIT_BALANCE_DATASET, &[CREDIT_BALANCE_V1]),
    // What the collector's socket covered: why an S1 second has no row
    // (no trade, not subscribed, feed not proven alive) — SB-47.
    (STREAM_COVERAGE_DATASET, &[STREAM_COVERAGE_V1]),
    (
        INSTRUMENT_REFERENCE_DATASET,
        &[
            INSTRUMENT_REFERENCE_V1,
            INSTRUMENT_REFERENCE_V2,
            INSTRUMENT_REFERENCE_V3,
        ],
    ),
    (
        FUNDAMENTAL_PERIODS_DATASET,
        &[FUNDAMENTAL_PERIODS_V1, FUNDAMENTAL_PERIODS_V2],
    ),
    (
        ANALYSIS_UNIVERSE_DATASET,
        &[
            ANALYSIS_UNIVERSE_V1,
            ANALYSIS_UNIVERSE_V2,
            ANALYSIS_UNIVERSE_V3,
            ANALYSIS_UNIVERSE_V4,
        ],
    ),
    (ANALYSIS_EVALUATIONS_DATASET, &[ANALYSIS_EVALUATIONS_V1]),
    (ANALYSIS_DEEP_DATASET, &[ANALYSIS_DEEP_V1]),
    (FILING_DOCUMENTS_DATASET, &[FILING_DOCUMENTS_V1]),
    (FILING_DIGESTS_DATASET, &[FILING_DIGESTS_V1]),
    (PROVIDER_CACHE_DATASET, &[PROVIDER_CACHE_V1]),
    (CHART_SERIES_DATASET, &[CHART_SERIES_V1]),
    (CHART_LATEST_DATASET, &[CHART_LATEST_V1]),
    (ANALYSIS_SCORES_DATASET, &[ANALYSIS_SCORES_V1]),
    (
        ANALYSIS_SCORES_HISTORY_DATASET,
        &[ANALYSIS_SCORES_HISTORY_V1],
    ),
    (ANALYSIS_ARTIFACTS_DATASET, &[ANALYSIS_ARTIFACTS_V1]),
    (KNOWLEDGE_EVENTS_DATASET, &[KNOWLEDGE_EVENTS_V1]),
    // MEA-16 (`rust/stock-analysis` `edge`): display/research-only event labels and summaries.
    (EDGE_EVENTS_DATASET, &[EDGE_EVENTS_V1]),
    (EDGE_STATS_DATASET, &[EDGE_STATS_V1]),
    // STR-29 / IMP-50 §19 B: the scan-setup base-rate ledger (research, weight 0).
    (SETUP_EVENTS_DATASET, &[SETUP_EVENTS_V1]),
    // CLEAN-5: the core screen documents (per-date JSON files until 2026-10-04).
    (CORE_SCREEN_DATASET, &[CORE_SCREEN_V1]),
    (CORE_SCREEN_ROWS_DATASET, &[CORE_SCREEN_ROWS_V1]),
    // MEA-5 / STR-25: the Rust-runner tag edge (`stock-analysis` `tag_edge`), which replaced the
    // legacy `KR_tag_verdict_<date>.json` / `KR_edge_<date>.json` reports.
    (TAG_EDGE_OBS_DATASET, &[TAG_EDGE_OBS_V1]),
    (TAG_EDGE_STATS_DATASET, &[TAG_EDGE_STATS_V1]),
    // The HIDDEN_GEM producer's acc_inputs.v1 snapshots (per-run JSON files until 2026-10-04).
    (ACC_INPUTS_DATASET, &[ACC_INPUTS_ROWS_V1]),
    // plan/impl/COMPANY-REPORT.md: the instrument page's company reports (LLM opinion, never a
    // runner input).
    (COMPANY_REPORT_DATASET, &[COMPANY_REPORT_V1]),
    // TRADING-PIPELINE §16 B: the missed-movers producer (measurement, never a runner input).
    (MOVER_CAPTURE_DATASET, &[MOVER_CAPTURE_V1]),
    // DESK-1101 §4-9: the AI final selection measured (measurement, never a runner input).
    (AI_SELECTION_OUTCOME_DATASET, &[AI_SELECTION_OUTCOME_V1]),
    // Owner 2026-11-03: every card the runner graded, A to D, with its breakdown (research,
    // never a runner input).
    (CARD_DAY_DATASET, &[CARD_DAY_V1]),
    // RPT-N1: the full financial statements (the company report's statements and valuation).
    (STATEMENTS_DATASET, &[STATEMENTS_V1]),
    // RPT-N1: the SEC XBRL facts the US statements are made from.
    (SEC_FACTS_DATASET, &[SEC_FACTS_V1]),
    // RPT-N3: the analysts' consensus (estimates, targets, opinions, surprises).
    (CONSENSUS_DATASET, &[CONSENSUS_V1]),
    // RPT-N5: who holds and trades the shares (insiders, 5 % holders, the largest shareholder).
    (OWNERSHIP_DATASET, &[OWNERSHIP_V1]),
    // RPT-N4: the KR bonds' dilution ledger (issue terms, refixings, conversions).
    (DILUTION_DATASET, &[DILUTION_V1]),
    // RPT-N6: what the company's own filings say could go wrong.
    (RISK_FACTORS_DATASET, &[RISK_FACTORS_V1]),
    // N-PORT positioning by atlas sector and report quarter (the desk's rotation map).
    (NPORT_SECTOR_FLOW_DATASET, &[NPORT_SECTOR_FLOW_V1]),
    // Every KR ETF's composition (KIS PDF), the KR side of the fund positioning.
    (KR_ETF_HOLDINGS_DATASET, &[KR_ETF_HOLDINGS_V1]),
    // SEC Form 13F data sets: the holdings reports and their share positions.
    (SEC_13F_FILINGS_DATASET, &[SEC_13F_FILINGS_V1]),
    (SEC_13F_HOLDINGS_DATASET, &[SEC_13F_HOLDINGS_V1]),
    // SEC fails-to-deliver daily balances.
    (SEC_FTD_BALANCES_DATASET, &[SEC_FTD_BALANCES_V1]),
    // The US company news: Finnhub /company-news items and the reads that listed them.
    (COMPANY_NEWS_DATASET, &[COMPANY_NEWS_V1]),
    // The US official-sector records: ClinicalTrials.gov, openFDA, USAspending.
    (US_OFFICIAL_RECORDS_DATASET, &[US_OFFICIAL_RECORDS_V1]),
    // The KR filings list: every OpenDART list.json filing of the listed companies and its reads.
    (DART_FILINGS_DATASET, &[DART_FILINGS_V1]),
    // The US filings list: every filing each US filer's SEC submissions list (FINAL-FORM T4.3).
    (SEC_FILINGS_DATASET, &[SEC_FILINGS_V1]),
    // Who each US filer is at a read (the SEC industry code) and how far its list was read.
    (SEC_FILERS_DATASET, &[SEC_FILERS_V1]),
    // The US filings' own files the company analysis reads (primary, 8-K/6-K index, EX-99).
    (SEC_DOCUMENTS_DATASET, &[SEC_DOCUMENTS_V1]),
    // The structured Schedule 13D/G filings as their XML states them (holders, subject, CUSIP).
    (SEC_SCHEDULE13_DATASET, &[SEC_SCHEDULE13_V1]),
];

/// Dataset of the collector's REST minute tape (`stock_stream::tape`).
pub const BARS_REST_DATASET: &str = "bars_rest";
/// Dataset of the REST minute tape's extended-session minutes
/// (`stock_stream::tape`, module doc "Extended sessions").
pub const BARS_REST_EXT_DATASET: &str = "bars_rest_ext";
/// Dataset of the REST minute tape's NXT minutes (`stock_stream::tape`, module doc "NXT minutes").
pub const BARS_NXT_DATASET: &str = "bars_nxt";
/// Dataset of what the REST minute tape received past its bars (`stock_stream::rest_coverage`):
/// per instrument, a zero-volume tail's end — with the instrument's newest bar end, how far every
/// minute from the open was received (a minute with no row at or before it: nobody traded; after
/// it: not received yet).
pub const BARS_REST_COVERAGE_DATASET: &str = "bars_rest_coverage";
/// One row per statement of one instrument's REST tape lane, first contract.
pub const BARS_REST_COVERAGE_V1: &str = "bars_rest_coverage.v1";
/// Dataset of the extended-session minutes (`stock_domain::lake::BARS_EXT_DATASET`).
pub const BARS_EXT_DATASET: &str = stock_domain::lake::BARS_EXT_DATASET;

/// `quotes.v1` — one row per instrument per second in which its book was
/// published: the top of the **last** book received for that second.
///
/// The field list lives in this module, not in `stock_domain::arrow_schema`;
/// its writer and decoder are `stock_stream::quotes`, and it follows that
/// module's two rules.
///
/// * Prices are `Int64` raw ticks with a companion `price_scale`; sizes are
///   integer counts (scale 0).
/// * A side the venue did not quote is `NULL` in both its columns, and
///   `price_scale` is `NULL` exactly when neither side has a price. An empty
///   or one-sided book is a published state, labelled in `quality`, never a
///   `0` level.
///
/// `quality` is the book condition of `stock_provider::quote::QuoteQualityKind`
/// (`NORMAL` `LOCKED` `CROSSED` `ONE_SIDED` `EMPTY` `STALE`), not the six-term
/// datum vocabulary: the consumer folds it (a crossed, one-sided or empty book
/// is no usable quote). `ts_ns` is the second the row closes (event time, the
/// commit key with `instrument_id` and `revision`), `occurred_at_ns` the book's
/// own event time, and the two delivery clocks are the receipt of that book —
/// the same pair `bars.v2` carries.
pub fn quotes_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("venue", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("occurred_at_ns", DataType::Int64, false),
        Field::new("bid_price", DataType::Int64, true),
        Field::new("bid_size", DataType::Int64, true),
        Field::new("ask_price", DataType::Int64, true),
        Field::new("ask_size", DataType::Int64, true),
        Field::new("price_scale", DataType::UInt8, true),
        Field::new("quality", DataType::Utf8, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `quotes.v2` — [`quotes_schema_v1`] plus two nullable `Int64` columns,
/// `bid_depth` and `ask_depth`: the sum of the resting sizes of the first five
/// published levels of each side (a padded slot counts 0), integer counts.
/// `NULL` in both exactly when the book does not publish five levels (a US
/// level-one book, the REST top-of-book tape of a market without depth) — an
/// absent depth is never a 0. The order-book imbalance of a row is
/// `stock_data::order_book::obi_from_depth` of the two. A `quotes.v1`
/// generation reads as `NULL` depths.
pub fn quotes_schema_v2() -> Schema {
    let mut fields: Vec<Field> = quotes_schema_v1()
        .fields()
        .iter()
        .map(|field| field.as_ref().clone())
        .collect();
    fields.push(Field::new("bid_depth", DataType::Int64, true));
    fields.push(Field::new("ask_depth", DataType::Int64, true));
    Schema::new(fields)
}

/// `quotes.v3` — [`quotes_schema_v2`] plus four nullable `List<Int64>` columns,
/// `bid_ladder_price`, `bid_ladder_size`, `ask_ladder_price`, `ask_ladder_size`:
/// the book's published levels, best first, up to ten (index `k` = level `k + 1`),
/// prices in raw ticks at `price_scale`, sizes integer counts; a level a side left
/// empty is a `NULL` item in both its lists. `NULL` lists exactly when the book
/// publishes no depth (a US level-one book). An older generation reads as `NULL`
/// lists.
pub fn quotes_schema_v3() -> Schema {
    let mut fields: Vec<Field> = quotes_schema_v2()
        .fields()
        .iter()
        .map(|field| field.as_ref().clone())
        .collect();
    for name in [
        "bid_ladder_price",
        "bid_ladder_size",
        "ask_ladder_price",
        "ask_ladder_size",
    ] {
        fields.push(Field::new(
            name,
            DataType::List(std::sync::Arc::new(Field::new(
                "item",
                DataType::Int64,
                true,
            ))),
            true,
        ));
    }
    Schema::new(fields)
}

/// `trade_flow.v1` — one row per instrument per second with a print (`stock_stream::flow`):
/// `buy_volume`, `sell_volume`, `other_volume` (no side) integer counts, `trades` the prints,
/// `cttr` the last print's 체결강도 at scale 2 (`NULL` when the feed stated none), `side_source`
/// how the side was read, the receipt and ingest clocks of the second's last print, the source
/// and the revision. Commit key `(instrument_id, ts_ns, revision)`.
pub fn trade_flow_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("buy_volume", DataType::Int64, false),
        Field::new("sell_volume", DataType::Int64, false),
        Field::new("other_volume", DataType::Int64, false),
        Field::new("trades", DataType::UInt32, false),
        Field::new("cttr", DataType::Int64, true),
        Field::new("side_source", DataType::Utf8, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `vi_state.v1` — one row per poll of one KR instrument's volatility
/// interruption (VI) state, from the KIS `inquire-price` answer
/// (`FHKST01010100` `output.vi_cls_code` / `output.ovtm_vi_cls_code`).
///
/// The field list lives in this module, as `quotes`' does; its writer and
/// decoder are `stock_stream::vi`. The answer carries no event time of its
/// own, so `ts_ns` (the commit key with `instrument_id` and `revision`),
/// `pit_available_at_ns` and `ingested_at_ns` are all the answer's receipt.
/// `session_phase` (`REGULAR` / `OUTSIDE_REGULAR`) says where the receipt
/// falls in the KRX day and so which codes count: the regular session reads
/// `vi_cls_code` alone, outside it both codes count. The two codes and
/// `stck_prpr` (the price the answer stated) are kept verbatim (trimmed;
/// `NULL` when the answer had no such non-blank field) in every phase, and
/// `state` is what the counted codes say — `ACTIVE` (a code is not `N`),
/// `CLEAR` (every counted code is `N`) or `UNREADABLE` (no counted code
/// present): a poll that failed writes no row, so the reader judges a silent
/// instrument by the age of its last row. (`session_phase` and `stck_prpr`
/// joined the contract on 2026-10-04, before any `vi_state` generation was
/// committed — the dataset was born that day and not yet deployed.)
pub fn vi_state_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("session_phase", DataType::Utf8, false),
        Field::new("vi_cls_code", DataType::Utf8, true),
        Field::new("ovtm_vi_cls_code", DataType::Utf8, true),
        Field::new("stck_prpr", DataType::Utf8, true),
        Field::new("state", DataType::Utf8, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `vi_state.v2` — [`vi_state_schema_v1`] plus three nullable columns of the
/// same `inquire-price` answer, kept verbatim (trimmed; `NULL` when the
/// answer had no such non-blank field), as `stck_prpr` is: `stck_sdpr`
/// (기준가), `stck_mxpr` (상한가), `stck_llam` (하한가) — the broker's own
/// daily limits (D-5-BAND-VI). A reader of both versions reads `NULL` for
/// a `v1` row.
pub fn vi_state_schema_v2() -> Schema {
    let mut fields: Vec<Field> = vi_state_schema_v1()
        .fields()
        .iter()
        .map(|field| field.as_ref().clone())
        .collect();
    for name in ["stck_sdpr", "stck_mxpr", "stck_llam"] {
        fields.push(Field::new(name, DataType::Utf8, true));
    }
    Schema::new(fields)
}

/// `open_auction.v1` — one row per `FHKST01010200` (주식현재가 호가/예상체결,
/// division `J`) answer of one KR instrument polled before the open (FIX-1025
/// D4): the KRX opening call's expected price (`output2.antc_cnpr`).
///
/// The field list lives here; its writer and decoder are
/// `stock_stream::open_auction`. `ts_ns` (the commit key with `instrument_id`
/// and `revision`), `pit_available_at_ns` and `ingested_at_ns` are the answer's
/// receipt — the instant the expected price is as of. `book_at_ns` is the
/// book's own last change (`output1.aspr_acpt_hour` on the session date), `NULL`
/// when the answer states none or one after its receipt. `expected_price` is
/// `antc_cnpr` in whole won (scale 0) and `NULL` unless it is a positive
/// integer; `state` says why: `ESTIMATE` (a price), `ZERO` (the call stated `0`
/// — no price formed), `ABSENT` (no `output2` or no `antc_cnpr`), `NOT_NUMERIC`.
/// A zero is never a price. `expected_volume` is `antc_vol` (`NULL` unless a
/// non-negative integer). The answer's own strings are kept verbatim (trimmed;
/// `NULL` when absent or blank): `antc_cnpr`, `antc_vol`, `antc_cntg_vrss`,
/// `antc_cntg_vrss_sign`, `antc_mkop_cls_code`, `stck_sdpr`, `aspr_acpt_hour` —
/// what the call holds at 08:55 is verified against them on the first live
/// mornings. A poll that failed writes no row.
pub fn open_auction_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("state", DataType::Utf8, false),
        Field::new("expected_price", DataType::Int64, true),
        Field::new("expected_volume", DataType::Int64, true),
        Field::new("book_at_ns", DataType::Int64, true),
        Field::new("antc_cnpr", DataType::Utf8, true),
        Field::new("antc_vol", DataType::Utf8, true),
        Field::new("antc_cntg_vrss", DataType::Utf8, true),
        Field::new("antc_cntg_vrss_sign", DataType::Utf8, true),
        Field::new("antc_mkop_cls_code", DataType::Utf8, true),
        Field::new("stck_sdpr", DataType::Utf8, true),
        Field::new("aspr_acpt_hour", DataType::Utf8, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `rank_snap.v1` — one row per ranked line of one KRX ranking answer the collector polled
/// (`stock_stream::ranks`: the volume rank `FHPST01710000`, the change-rate rank `FHPST01700000`,
/// the execution-strength rank `FHPST01680000`), for one board (`board`: the `FID_INPUT_ISCD` asked —
/// `0000` all, `0001` KOSPI, `1001` KOSDAQ).
///
/// The field list lives here, its writer and decoder are `stock_stream::ranks`. The answer
/// carries no event time, so `ts_ns` (the commit key with `list`, `board`, `rank` and `revision`),
/// `pit_available_at_ns` and `ingested_at_ns` are the answer's receipt. `rank` = the line's
/// position in the answer (1 = first; the lists are rank-ordered by definition). The answer's
/// values are kept **verbatim** (trimmed, `NULL` when the answer had no such non-blank field):
/// `name`, `price`, `change_rate`, `cum_volume`, `cum_turnover`, `strength` — the field names
/// of each list are `stock_stream::ranks::LIST_FIELDS`, and a reader parses the text it needs;
/// nothing is turned into `0`. `state` = `OK` (the line names an instrument) or `UNREADABLE`
/// (the answer's line had no instrument code: written so a reader sees the answer was there).
/// `raw_ref` = where the collector kept the whole answer of an `UNREADABLE` line
/// (`logs/rank_raw/<date>/<HHMMSS>-<board>-<list>.json` below its state directory), `NULL`
/// otherwise. A failed call writes no row.
pub fn rank_snap_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("list", DataType::Utf8, false),
        Field::new("board", DataType::Utf8, false),
        Field::new("rank", DataType::UInt32, false),
        Field::new("instrument_id", DataType::Utf8, true),
        Field::new("name", DataType::Utf8, true),
        Field::new("price", DataType::Utf8, true),
        Field::new("change_rate", DataType::Utf8, true),
        Field::new("cum_volume", DataType::Utf8, true),
        Field::new("cum_turnover", DataType::Utf8, true),
        Field::new("strength", DataType::Utf8, true),
        Field::new("state", DataType::Utf8, false),
        Field::new("raw_ref", DataType::Utf8, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `sector_index_snap.v1` — one row per KIS industry index the collector's poll asked and KIS
/// answered (`stock_stream::sector_index`: `FHPUP02100000` inquire-index-price, one code a call —
/// the 46 industry indexes of the atlas KR sectors and the two board composites `0001` / `1001`).
///
/// The field list lives here, its writer and decoder are `stock_stream::sector_index`. The answer
/// carries no event time, so `ts_ns` (the commit key with `index_id` and `revision`),
/// `pit_available_at_ns` and `ingested_at_ns` are the answer's receipt. `index_id` =
/// `KRIDX<kis_code>` (`python/stockbot_io/universe/kr_sector_indexes.v1.json`); `board` = `KOSPI`
/// or `KOSDAQ` (the code's first digit). The answer's values are kept **verbatim** (trimmed,
/// `NULL` when the answer had no such non-blank field): `index_value` = `bstp_nmix_prpr`,
/// `day_change_pct` = `bstp_nmix_prdy_ctrt` (signed percent from the previous close), and the
/// index's members today — `advancers` `ascn_issu_cnt`, `decliners` `down_issu_cnt`,
/// `unchanged` `stnr_issu_cnt`, `limit_up` `uplm_issu_cnt`, `limit_down` `lslm_issu_cnt` (the
/// 2026-10-13 probe: every code answered all seven). A failed call writes no row.
pub fn sector_index_snap_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("index_id", DataType::Utf8, false),
        Field::new("kis_code", DataType::Utf8, false),
        Field::new("board", DataType::Utf8, false),
        Field::new("index_value", DataType::Utf8, true),
        Field::new("day_change_pct", DataType::Utf8, true),
        Field::new("advancers", DataType::Utf8, true),
        Field::new("decliners", DataType::Utf8, true),
        Field::new("unchanged", DataType::Utf8, true),
        Field::new("limit_up", DataType::Utf8, true),
        Field::new("limit_down", DataType::Utf8, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `trade_prints_large.v1` — one row per large print of the realtime socket
/// (`stock_stream::large_prints`, DESK-1018 §5.2): KRX `H0STCNT0` / US `HDFSCNT0` prints whose
/// price × size is at least the market's floor (KR ₩100,000,000, US $200,000) or, after 200
/// prints of the session, ten times their mean so far (`rule` `FLOOR` / `RELATIVE`, `[U]`).
///
/// The field list lives here, its writer and decoder are `stock_stream::large_prints`. The commit
/// key is (`instrument_id`, `ts_ns`, `price`, `qty`, `revision`); `ts_ns` = the print's event
/// time; `price`, `amount` and `session_mean_amount` are exact decimal strings at the frame's
/// price scale; `side` `BUY` · `SELL` · `NONE` read as `side_source` says (`CCLD_DVSN` /
/// `BIVL_ASVL_DELTA`, `trade_flow.v1`'s rule); `session_prints` = the instrument's prints this
/// session in the writing process. Only socket-carried instruments have rows.
pub fn trade_prints_large_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("price", DataType::Utf8, false),
        Field::new("qty", DataType::Int64, false),
        Field::new("amount", DataType::Utf8, false),
        Field::new("side", DataType::Utf8, false),
        Field::new("side_source", DataType::Utf8, false),
        Field::new("rule", DataType::Utf8, false),
        Field::new("session_prints", DataType::Int64, false),
        Field::new("session_mean_amount", DataType::Utf8, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `investor_intraday.v1` — the KR intraday investor flow the collector polls for the REST tape's
/// targets (`stock_stream::investor_intraday`, DESK-1018 §5.1): KIS `HHPTJ04160200` (the brokers'
/// provisional foreign / institution input, `source` `ESTIMATE`, investors `FOREIGN` ·
/// `INSTITUTION` · `SUM`), `FHKST644400C0` (shares through foreign brokers, `FOREIGN_MEMBER`) and
/// `FHPPG04650101` (program trading, `PROGRAM`).
///
/// The field list lives here, its writer and decoder are `stock_stream::investor_intraday`. The
/// commit key is (`instrument_id`, `source`, `slot`, `investor`, `revision`); `slot` = the
/// answer's `bsop_hour` (`HHMMSS`) or the estimate's input code `bsop_hour_gb`; `ts_ns` = the
/// session's exchange-local midnight + `bsop_hour` (never after the receipt), the estimate's the
/// receipt; `pit_available_at_ns` = `ingested_at_ns` = the receipt. A changed answer of the same
/// slot is the next revision. The values are kept **verbatim** (trimmed, `NULL` when the answer
/// had no such non-blank field); the amounts' unit is not stated by KIS's examples. A failed call
/// writes no row; a row carries `net_qty` or `net_amount`.
pub fn investor_intraday_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("slot", DataType::Utf8, false),
        Field::new("investor", DataType::Utf8, false),
        Field::new("price", DataType::Utf8, true),
        Field::new("cumulative_volume", DataType::Utf8, true),
        Field::new("sell_qty", DataType::Utf8, true),
        Field::new("buy_qty", DataType::Utf8, true),
        Field::new("net_qty", DataType::Utf8, true),
        Field::new("net_qty_change", DataType::Utf8, true),
        Field::new("sell_amount", DataType::Utf8, true),
        Field::new("buy_amount", DataType::Utf8, true),
        Field::new("net_amount", DataType::Utf8, true),
        Field::new("net_amount_change", DataType::Utf8, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `credit_balance.v1` — one row per ticker and trade date (`deal_date`) of KIS
/// `FHPST04760000` daily-credit-balance (`stock_stream::credit_balance`, SB-64): the margin loan
/// (`loan_*`, 융자) and the stock loan for short sales (`short_loan_*`, 대주) — new, redeemed and
/// outstanding shares and amounts, the outstanding rate and the offer rate.
///
/// * **The lag** (`basis` = `SETTLEMENT_T2`): the call is asked by settlement date and its newest
///   row is the trade date two sessions before (measured 2026-08-02, 005930); every row carries
///   its own `deal_date` and `settlement_date`, so a reader states the session it read.
/// * **Values** as answered: shares and amounts as integers (the amounts' unit multiple is not
///   established — kept raw, never rescaled), the two rates verbatim text; a blank field is
///   `NULL`, never 0.
/// * **Point in time**: `pit_available_at_ns` and `ingested_at_ns` are the answer's receipt;
///   `request_date` the settlement date asked. A day's re-fetch of an unchanged row writes
///   nothing; a changed one is the next `revision` (commit key `instrument_id`, `deal_date`,
///   `revision`).
pub fn credit_balance_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("deal_date", DataType::Date32, false),
        Field::new("settlement_date", DataType::Date32, true),
        Field::new("basis", DataType::Utf8, false),
        Field::new("close", DataType::Int64, true),
        Field::new("loan_new_qty", DataType::Int64, true),
        Field::new("loan_redeem_qty", DataType::Int64, true),
        Field::new("loan_balance_qty", DataType::Int64, true),
        Field::new("loan_new_amount", DataType::Int64, true),
        Field::new("loan_redeem_amount", DataType::Int64, true),
        Field::new("loan_balance_amount", DataType::Int64, true),
        Field::new("loan_balance_rate", DataType::Utf8, true),
        Field::new("loan_offer_rate", DataType::Utf8, true),
        Field::new("short_loan_new_qty", DataType::Int64, true),
        Field::new("short_loan_redeem_qty", DataType::Int64, true),
        Field::new("short_loan_balance_qty", DataType::Int64, true),
        Field::new("short_loan_balance_rate", DataType::Utf8, true),
        Field::new("short_loan_offer_rate", DataType::Utf8, true),
        Field::new("request_date", DataType::Date32, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `stream_coverage.v1` — one row per interval during which one instrument was
/// subscribed on one realtime trade TR of the collector's socket (SB-47, owner
/// principle "모르는 값이 없게"): an S1 second with no `bars` row is then
/// `NO_TRADE` (subscribed and the TR proven alive through the second),
/// `NOT_WS_SUBSCRIBED` (no interval covers it) or `FEED_MISSING` (covered,
/// but the TR not proven alive through it) — `stock_stream::coverage::classify_empty_second`.
///
/// * `subscribed_from_ns` — the subscription's acceptance; `subscribed_to_ns`
///   its end (an unsubscribe or the socket's end), `NULL` while open. An
///   interval that ends and opens again is **two rows**, never merged.
/// * `feed_alive_through_ns` — the latest market event time of **the same TR**
///   (any instrument's print on it) received while the interval was open,
///   capped at its end: "a print of this instrument on this TR up to here would
///   have been received". Only the same TR proves it; another TR, a quote, a
///   keepalive or the market's clock never do. `NULL` = nothing proven yet.
///   `[U]`: KIS dropping one instrument's subscription while the socket and the
///   TR keep flowing is not observable here (never seen).
/// * `pit_available_at_ns` / `ingested_at_ns` — the generation's commit, the
///   same instant as the `bars` generation it was committed beside: a reader
///   at decision time `t` reads the generation committed at or before `t`.
///
/// Key: (`instrument_id`, `tr`, `subscribed_from_ns`, `revision`). A
/// generation is a snapshot of the session's rows.
pub fn stream_coverage_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("tr", DataType::Utf8, false),
        Field::new("subscribed_from_ns", DataType::Int64, false),
        Field::new("subscribed_to_ns", DataType::Int64, true),
        Field::new("feed_alive_through_ns", DataType::Int64, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// `bars_rest_coverage.v1` — one row per statement of one instrument's REST
/// minute tape lane (`stock_stream::rest_coverage`, lead 6e 2026-10-14):
/// `bars_rest` holds traded minutes only, so a minute with no row is either a
/// minute nobody traded or one the tape has not received yet; this says which.
///
/// * `through_end_ns` — the end of the newest complete minute the lane has
///   received, every minute from the session's regular open through it
///   received (a live lane pages back to the newest minute it holds), stated
///   only when it passes the instrument's newest bar end (a zero-volume tail):
///   a bar already says its minute and everything before it were received.
///   Received through = max(the instrument's newest `bars_rest` /
///   `bars_rest_ext` bar end, its newest `through_end_ns`), both received by
///   the decision; a minute ending at or before that with no bar was received
///   with no trade, one after it not yet. Only a lane held from the open
///   states one.
/// * `pit_available_at_ns` / `ingested_at_ns` — the receipt of the page that
///   proved it, the clock of the `bars.v2` rows of the same page.
/// * `revision` — each later `through_end_ns` of the instrument is the next;
///   a reader at decision time `t` takes, per instrument, the highest revision
///   with `pit_available_at_ns <= t`.
///
/// Key: (`instrument_id`, `revision`). Partitions = the `bars_rest` ones
/// (`market=<M>/tf=M1/date=<D>/bucket=<NN>`); a generation is a snapshot of
/// the session's statements, committed after the bars of the same tape batch.
pub fn bars_rest_coverage_schema_v1() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("through_end_ns", DataType::Int64, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
    ])
}

/// Versions this build understands for `dataset`, or `None` for an unknown
/// dataset.
pub fn known_versions(dataset: &str) -> Option<&'static [&'static str]> {
    KNOWN
        .iter()
        .find(|(name, _)| *name == dataset)
        .map(|(_, versions)| *versions)
}

/// The Arrow schema a `dataset`/`schema_version` pair is contracted to hold.
///
/// The bar timeframe is **not** part of the returned schema's identity: the
/// field layout is identical for every timeframe and the timeframe itself lives
/// in the partition path (`tf=D1`), so only `bars_schema`'s field list is the
/// contract here.
pub fn expected_schema(dataset: &str, schema_version: &str) -> Result<Schema, LakeError> {
    let Some(versions) = known_versions(dataset) else {
        return Err(LakeError::UnknownSchemaVersion {
            dataset: dataset.to_string(),
            schema_version: schema_version.to_string(),
            known: format!(
                "dataset is not in the registry (known: {})",
                KNOWN
                    .iter()
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    };
    match (dataset, schema_version) {
        ("bars", BARS_V1) => Ok(bars_schema(Timeframe::D1)),
        ("bars", BARS_V2) => Ok(bars_schema_v2(Timeframe::D1)),
        (BARS_REST_DATASET, BARS_V2) => Ok(bars_schema_v2(Timeframe::D1)),
        (BARS_REST_EXT_DATASET, BARS_V2) => Ok(bars_schema_v2(Timeframe::D1)),
        (BARS_NXT_DATASET, BARS_V2) => Ok(bars_schema_v2(Timeframe::D1)),
        (BARS_EXT_DATASET, BARS_V1) => Ok(bars_schema(Timeframe::D1)),
        (BARS_EXT_DATASET, BARS_V2) => Ok(bars_schema_v2(Timeframe::D1)),
        ("features", FEATURES_V1) => Ok(features_schema()),
        ("candidates", CANDIDATES_V1) => Ok(candidates_schema()),
        ("decisions", DECISIONS_V1) => Ok(decisions_schema()),
        ("symbol_master", SYMBOL_MASTER_V1) => Ok(symbol_master_schema()),
        (canonical::FUNDAMENTALS_DATASET, FUNDAMENTALS_V1) => Ok(fundamentals_schema()),
        (canonical::EVENTS_DATASET, EVENTS_V1) => Ok(events_schema()),
        (canonical::CORPORATE_ACTIONS_DATASET, CORPORATE_ACTIONS_V1) => {
            Ok(corporate_actions_schema())
        }
        (canonical::RELATIONS_DATASET, RELATIONS_V1) => Ok(relations_schema()),
        (canonical::SEGMENTS_DATASET, SEGMENTS_V1) => Ok(segments_schema()),
        (canonical::DAILY_VALUES_DATASET, DAILY_VALUES_V1) => Ok(daily_values_schema()),
        (canonical::INVESTOR_FLOWS_DATASET, INVESTOR_FLOWS_V1) => Ok(investor_flows_schema()),
        (canonical::BREAK_VERDICTS_DATASET, BREAK_VERDICTS_V1) => Ok(break_verdicts_schema()),
        (canonical::VOLUME_PROFILES_DATASET, VOLUME_PROFILES_V1) => Ok(volume_profiles_schema()),
        (canonical::SESSION_DELTAS_DATASET, SESSION_DELTAS_V1) => Ok(session_deltas_schema()),
        (canonical::OPTIONS_CHAIN_DATASET, OPTIONS_CHAIN_V1) => Ok(options_chain_schema()),
        (canonical::SEC_FETCH_RECEIPTS_DATASET, SEC_FETCH_RECEIPTS_V1) => {
            Ok(sec_fetch_receipts_schema())
        }
        (canonical::NPORT_CONTRIBUTIONS_DATASET, NPORT_CONTRIBUTIONS_V1) => {
            Ok(nport_contributions_schema())
        }
        (canonical::DART_LIST_RECEIPTS_DATASET, DART_LIST_RECEIPTS_V1) => {
            Ok(dart_list_receipts_schema())
        }
        (canonical::REGULAR_SESSION_VALUES_DATASET, REGULAR_SESSION_VALUES_V1) => {
            Ok(regular_session_values_schema())
        }
        ("quotes", QUOTES_V1) => Ok(quotes_schema_v1()),
        ("quotes", QUOTES_V2) => Ok(quotes_schema_v2()),
        ("quotes", QUOTES_V3) => Ok(quotes_schema_v3()),
        (TRADE_FLOW_DATASET, TRADE_FLOW_V1) => Ok(trade_flow_schema_v1()),
        (TRADE_PRINTS_LARGE_DATASET, TRADE_PRINTS_LARGE_V1) => Ok(trade_prints_large_schema_v1()),
        (VI_STATE_DATASET, VI_STATE_V1) => Ok(vi_state_schema_v1()),
        (VI_STATE_DATASET, VI_STATE_V2) => Ok(vi_state_schema_v2()),
        (OPEN_AUCTION_DATASET, OPEN_AUCTION_V1) => Ok(open_auction_schema_v1()),
        (RANK_SNAP_DATASET, RANK_SNAP_V1) => Ok(rank_snap_schema_v1()),
        (SECTOR_INDEX_SNAP_DATASET, SECTOR_INDEX_SNAP_V1) => Ok(sector_index_snap_schema_v1()),
        (INVESTOR_INTRADAY_DATASET, INVESTOR_INTRADAY_V1) => Ok(investor_intraday_schema_v1()),
        (CREDIT_BALANCE_DATASET, CREDIT_BALANCE_V1) => Ok(credit_balance_schema_v1()),
        (STREAM_COVERAGE_DATASET, STREAM_COVERAGE_V1) => Ok(stream_coverage_schema_v1()),
        (BARS_REST_COVERAGE_DATASET, BARS_REST_COVERAGE_V1) => Ok(bars_rest_coverage_schema_v1()),
        (INSTRUMENT_REFERENCE_DATASET, INSTRUMENT_REFERENCE_V1) => {
            Ok(instrument_reference_schema_v1())
        }
        (INSTRUMENT_REFERENCE_DATASET, INSTRUMENT_REFERENCE_V2) => {
            Ok(instrument_reference_schema_v2())
        }
        (INSTRUMENT_REFERENCE_DATASET, INSTRUMENT_REFERENCE_V3) => {
            Ok(instrument_reference_schema_v3())
        }
        (FUNDAMENTAL_PERIODS_DATASET, FUNDAMENTAL_PERIODS_V1) => {
            Ok(fundamental_periods_schema_v1())
        }
        (FUNDAMENTAL_PERIODS_DATASET, FUNDAMENTAL_PERIODS_V2) => {
            Ok(fundamental_periods_schema_v2())
        }
        (ANALYSIS_UNIVERSE_DATASET, ANALYSIS_UNIVERSE_V1) => Ok(analysis_universe_schema_v1()),
        (ANALYSIS_UNIVERSE_DATASET, ANALYSIS_UNIVERSE_V2) => Ok(analysis_universe_schema_v2()),
        (ANALYSIS_UNIVERSE_DATASET, ANALYSIS_UNIVERSE_V3) => Ok(analysis_universe_schema_v3()),
        (ANALYSIS_UNIVERSE_DATASET, ANALYSIS_UNIVERSE_V4) => Ok(analysis_universe_schema_v4()),
        (ANALYSIS_DEEP_DATASET, ANALYSIS_DEEP_V1) => Ok(analysis_deep_schema_v1()),
        (FILING_DOCUMENTS_DATASET, FILING_DOCUMENTS_V1) => Ok(filing_documents_schema_v1()),
        (FILING_DIGESTS_DATASET, FILING_DIGESTS_V1) => Ok(filing_digests_schema_v1()),
        (PROVIDER_CACHE_DATASET, PROVIDER_CACHE_V1) => Ok(provider_cache_schema_v1()),
        (CHART_SERIES_DATASET, CHART_SERIES_V1) => Ok(chart_series_schema_v1()),
        (CHART_LATEST_DATASET, CHART_LATEST_V1) => Ok(chart_latest_schema_v1()),
        (ANALYSIS_SCORES_DATASET, ANALYSIS_SCORES_V1) => Ok(analysis_scores_schema_v1()),
        (ANALYSIS_ARTIFACTS_DATASET, ANALYSIS_ARTIFACTS_V1) => Ok(analysis_artifacts_schema_v1()),
        (KNOWLEDGE_EVENTS_DATASET, KNOWLEDGE_EVENTS_V1) => Ok(knowledge_events_schema_v1()),
        (ANALYSIS_SCORES_HISTORY_DATASET, ANALYSIS_SCORES_HISTORY_V1) => {
            Ok(analysis_scores_schema_v1())
        }
        (ANALYSIS_EVALUATIONS_DATASET, ANALYSIS_EVALUATIONS_V1) => {
            Ok(analysis_evaluations_schema_v1())
        }
        (EDGE_EVENTS_DATASET, EDGE_EVENTS_V1) => Ok(edge_events_schema_v1()),
        (EDGE_STATS_DATASET, EDGE_STATS_V1) => Ok(edge_stats_schema_v1()),
        (SETUP_EVENTS_DATASET, SETUP_EVENTS_V1) => Ok(setup_events_schema_v1()),
        (CORE_SCREEN_DATASET, CORE_SCREEN_V1) => Ok(core_screen_schema_v1()),
        (CORE_SCREEN_ROWS_DATASET, CORE_SCREEN_ROWS_V1) => Ok(core_screen_rows_schema_v1()),
        (TAG_EDGE_OBS_DATASET, TAG_EDGE_OBS_V1) => Ok(tag_edge_obs_schema_v1()),
        (TAG_EDGE_STATS_DATASET, TAG_EDGE_STATS_V1) => Ok(tag_edge_stats_schema_v1()),
        (ACC_INPUTS_DATASET, ACC_INPUTS_ROWS_V1) => Ok(acc_inputs_rows_schema_v1()),
        (COMPANY_REPORT_DATASET, COMPANY_REPORT_V1) => Ok(company_report_schema_v1()),
        (MOVER_CAPTURE_DATASET, MOVER_CAPTURE_V1) => Ok(mover_capture_schema_v1()),
        (AI_SELECTION_OUTCOME_DATASET, AI_SELECTION_OUTCOME_V1) => {
            Ok(ai_selection_outcome_schema_v1())
        }
        (CARD_DAY_DATASET, CARD_DAY_V1) => Ok(card_day_schema_v1()),
        (STATEMENTS_DATASET, STATEMENTS_V1) => Ok(statements_schema_v1()),
        (SEC_FACTS_DATASET, SEC_FACTS_V1) => Ok(sec_facts_schema_v1()),
        (CONSENSUS_DATASET, CONSENSUS_V1) => Ok(consensus_schema_v1()),
        (OWNERSHIP_DATASET, OWNERSHIP_V1) => Ok(ownership_schema_v1()),
        (DILUTION_DATASET, DILUTION_V1) => Ok(dilution_schema_v1()),
        (RISK_FACTORS_DATASET, RISK_FACTORS_V1) => Ok(risk_factors_schema_v1()),
        (NPORT_SECTOR_FLOW_DATASET, NPORT_SECTOR_FLOW_V1) => Ok(nport_sector_flow_schema_v1()),
        (KR_ETF_HOLDINGS_DATASET, KR_ETF_HOLDINGS_V1) => Ok(kr_etf_holdings_schema_v1()),
        (SEC_13F_FILINGS_DATASET, SEC_13F_FILINGS_V1) => Ok(sec_13f_filings_schema_v1()),
        (SEC_13F_HOLDINGS_DATASET, SEC_13F_HOLDINGS_V1) => Ok(sec_13f_holdings_schema_v1()),
        (SEC_FTD_BALANCES_DATASET, SEC_FTD_BALANCES_V1) => Ok(sec_ftd_balances_schema_v1()),
        (COMPANY_NEWS_DATASET, COMPANY_NEWS_V1) => Ok(company_news_schema_v1()),
        (US_OFFICIAL_RECORDS_DATASET, US_OFFICIAL_RECORDS_V1) => {
            Ok(us_official_records_schema_v1())
        }
        (DART_FILINGS_DATASET, DART_FILINGS_V1) => Ok(dart_filings_schema_v1()),
        (SEC_FILINGS_DATASET, SEC_FILINGS_V1) => Ok(sec_filings_schema_v1()),
        (SEC_FILERS_DATASET, SEC_FILERS_V1) => Ok(sec_filers_schema_v1()),
        (SEC_DOCUMENTS_DATASET, SEC_DOCUMENTS_V1) => Ok(sec_documents_schema_v1()),
        (SEC_SCHEDULE13_DATASET, SEC_SCHEDULE13_V1) => Ok(sec_schedule13_schema_v1()),
        _ => Err(LakeError::UnknownSchemaVersion {
            dataset: dataset.to_string(),
            schema_version: schema_version.to_string(),
            known: versions.join(", "),
        }),
    }
}

/// Datasets whose rows carry **no rules beyond their field list**, by design:
/// `bars` geometry is owned by `stock_data::bar::Bar` at the producer,
/// `candidates`/`decisions` are engine output whose invariants the producing
/// types enforced, and the collector and analysis datasets are written by one
/// producer each against its own types. Every other dataset in [`KNOWN`] has
/// an arm in [`dataset_rules`]; a dataset in neither is refused at commit
/// (`every_known_dataset_declares_its_row_rules` keeps the two in step, so a
/// new dataset cannot slip through with no validation at all).
pub const NO_ROW_RULES: [&str; 63] = [
    "bars",
    BARS_EXT_DATASET,
    BARS_REST_DATASET,
    BARS_REST_EXT_DATASET,
    BARS_NXT_DATASET,
    BARS_REST_COVERAGE_DATASET,
    "candidates",
    "decisions",
    "symbol_master",
    "quotes",
    TRADE_FLOW_DATASET,
    TRADE_PRINTS_LARGE_DATASET,
    VI_STATE_DATASET,
    OPEN_AUCTION_DATASET,
    RANK_SNAP_DATASET,
    SECTOR_INDEX_SNAP_DATASET,
    INVESTOR_INTRADAY_DATASET,
    CREDIT_BALANCE_DATASET,
    STREAM_COVERAGE_DATASET,
    INSTRUMENT_REFERENCE_DATASET,
    FUNDAMENTAL_PERIODS_DATASET,
    ANALYSIS_UNIVERSE_DATASET,
    ANALYSIS_EVALUATIONS_DATASET,
    ANALYSIS_DEEP_DATASET,
    FILING_DOCUMENTS_DATASET,
    FILING_DIGESTS_DATASET,
    PROVIDER_CACHE_DATASET,
    CHART_SERIES_DATASET,
    CHART_LATEST_DATASET,
    ANALYSIS_SCORES_DATASET,
    ANALYSIS_SCORES_HISTORY_DATASET,
    ANALYSIS_ARTIFACTS_DATASET,
    KNOWLEDGE_EVENTS_DATASET,
    EDGE_EVENTS_DATASET,
    EDGE_STATS_DATASET,
    SETUP_EVENTS_DATASET,
    CORE_SCREEN_DATASET,
    CORE_SCREEN_ROWS_DATASET,
    TAG_EDGE_OBS_DATASET,
    TAG_EDGE_STATS_DATASET,
    ACC_INPUTS_DATASET,
    COMPANY_REPORT_DATASET,
    MOVER_CAPTURE_DATASET,
    AI_SELECTION_OUTCOME_DATASET,
    CARD_DAY_DATASET,
    STATEMENTS_DATASET,
    SEC_FACTS_DATASET,
    CONSENSUS_DATASET,
    OWNERSHIP_DATASET,
    DILUTION_DATASET,
    RISK_FACTORS_DATASET,
    NPORT_SECTOR_FLOW_DATASET,
    KR_ETF_HOLDINGS_DATASET,
    SEC_13F_FILINGS_DATASET,
    SEC_13F_HOLDINGS_DATASET,
    SEC_FTD_BALANCES_DATASET,
    COMPANY_NEWS_DATASET,
    US_OFFICIAL_RECORDS_DATASET,
    DART_FILINGS_DATASET,
    SEC_FILINGS_DATASET,
    SEC_FILERS_DATASET,
    SEC_DOCUMENTS_DATASET,
    SEC_SCHEDULE13_DATASET,
];

/// The row rules of a `dataset` that declares some — `None` when it declares
/// none (a dataset of [`NO_ROW_RULES`], or one this build does not know).
/// The one place the datasets with rules are named.
pub(crate) fn dataset_rules(
    dataset: &str,
    partition: &str,
    batches: &[RecordBatch],
) -> Option<Result<(), stock_domain::error::DomainError>> {
    Some(match dataset {
        canonical::FUNDAMENTALS_DATASET => canonical::validate_fundamentals_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::EVENTS_DATASET => canonical::validate_events_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::CORPORATE_ACTIONS_DATASET => {
            canonical::validate_corporate_actions_batches(batches)
                .and_then(|()| canonical::validate_partition(dataset, partition, batches))
        }
        canonical::RELATIONS_DATASET => canonical::validate_relations_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::SEGMENTS_DATASET => canonical::validate_segments_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::DAILY_VALUES_DATASET => canonical::validate_daily_values_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::REGULAR_SESSION_VALUES_DATASET => {
            canonical::validate_regular_session_values_batches(batches)
                .and_then(|()| canonical::validate_partition(dataset, partition, batches))
        }
        canonical::INVESTOR_FLOWS_DATASET => canonical::validate_investor_flows_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::BREAK_VERDICTS_DATASET => canonical::validate_break_verdicts_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::VOLUME_PROFILES_DATASET => canonical::validate_volume_profiles_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::SESSION_DELTAS_DATASET => canonical::validate_session_deltas_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::OPTIONS_CHAIN_DATASET => canonical::validate_options_chain_batches(batches)
            .and_then(|()| canonical::validate_partition(dataset, partition, batches)),
        canonical::DART_LIST_RECEIPTS_DATASET => {
            canonical::validate_dart_list_receipts_batches(batches)
                .and_then(|()| canonical::validate_partition(dataset, partition, batches))
        }
        canonical::SEC_FETCH_RECEIPTS_DATASET => {
            canonical::validate_sec_fetch_receipts_batches(batches)
                .and_then(|()| canonical::validate_partition(dataset, partition, batches))
        }
        canonical::NPORT_CONTRIBUTIONS_DATASET => {
            canonical::validate_nport_contributions_batches(batches)
                .and_then(|()| canonical::validate_partition(dataset, partition, batches))
        }
        FEATURES_DATASET => feature_rows::validate_features_batches(batches)
            .and_then(|()| feature_rows::validate_features_partition(partition, batches)),
        _ => return None,
    })
}

/// Row rules a `dataset` declares beyond its field list, over **all batches of
/// one commit** and against the partition they are addressed to
/// ([`dataset_rules`]).
///
/// A dataset of [`NO_ROW_RULES`] has none and passes. The canonical **source**
/// datasets, `volume_profiles`, `session_deltas`, `options_chain` and `features` are
/// different: their rows come from outside or from a job (a collector job writes market-scope
/// features),
/// so the boundary that writes them is where a violation has to stop. A
/// dataset with neither rules nor a place in [`NO_ROW_RULES`] is refused — the
/// silent "no rules" of a forgotten arm was a hole (lead 46 2026-10-13).
///
/// The whole request is checked at once, not batch by batch: a commit writes
/// every batch into one partition, so a duplicate-identity rule applied per
/// batch would be satisfied by splitting the two offending rows across two
/// batches. Row positions in the message are counted across the request.
///
/// A violation is an [`LakeError::InvalidArgument`] naming the row and the
/// column (`events.rows[7].available_at_ns`), never a dropped row.
pub fn validate_rows(
    dataset: &str,
    partition: &str,
    batches: &[RecordBatch],
) -> Result<(), LakeError> {
    let Some(checked) = dataset_rules(dataset, partition, batches) else {
        if NO_ROW_RULES.contains(&dataset) {
            return Ok(());
        }
        return Err(LakeError::InvalidArgument {
            field: dataset.to_string(),
            reason: "the dataset declares no row rules and is not listed in NO_ROW_RULES — \
                     add its arm to dataset_rules (or, if it truly has none, list it)"
                .to_string(),
        });
    };
    checked.map_err(|err| domain_err(dataset, err))?;
    if dataset == canonical::EVENTS_DATASET {
        validate_canonical_json(batches, "events", "payload_json")?;
    }
    if dataset == canonical::RELATIONS_DATASET {
        validate_canonical_json(batches, "relations", "attrs_json")?;
    }
    if dataset == canonical::SEGMENTS_DATASET {
        validate_canonical_json(batches, "segments", "attrs_json")?;
    }
    Ok(())
}

pub(crate) fn domain_err(dataset: &str, err: stock_domain::error::DomainError) -> LakeError {
    match err {
        stock_domain::error::DomainError::InvalidField { field, reason } => {
            LakeError::InvalidArgument {
                field: format!("{dataset}.{field}"),
                reason,
            }
        }
        other => LakeError::InvalidArgument {
            field: dataset.to_string(),
            reason: other.to_string(),
        },
    }
}

/// An events `payload_json` (and a relations `attrs_json`) must be a JSON
/// **object** in canonical compact form.
///
/// `stock_domain` proves the digest matches the bytes; that makes the payload
/// tamper-evident but says nothing about what the bytes *are*. A payload that is
/// not JSON, or that is the same JSON with different whitespace or key order,
/// hashes differently — so two adapters emitting the same event would produce
/// two "different" events and the IN-0053 dedup rule would never fire. The
/// canonical form is `serde_json`'s compact serialization of the parsed value,
/// and the check is here because `serde_json` is this crate's dependency, not
/// the contract crate's.
fn validate_canonical_json(
    batches: &[RecordBatch],
    dataset: &str,
    name: &str,
) -> Result<(), LakeError> {
    let mut index = 0;
    for batch in batches {
        let column = batch
            .column_by_name(name)
            .ok_or_else(|| LakeError::InvalidArgument {
                field: format!("{dataset}.{name}"),
                reason: "column is missing".to_string(),
            })?;
        let payloads = column
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or_else(|| LakeError::InvalidArgument {
                field: format!("{dataset}.{name}"),
                reason: "column is not Utf8".to_string(),
            })?;
        for row in 0..batch.num_rows() {
            let payload = payloads.value(row);
            let parsed: serde_json::Value =
                serde_json::from_str(payload).map_err(|err| LakeError::InvalidArgument {
                    field: format!("{dataset}.rows[{index}].{name}"),
                    reason: format!("is not JSON: {err}"),
                })?;
            if !parsed.is_object() {
                return Err(LakeError::InvalidArgument {
                    field: format!("{dataset}.rows[{index}].{name}"),
                    reason: "canonical payload projection must be a JSON object".to_string(),
                });
            }
            let canonical =
                serde_json::to_string(&parsed).map_err(|err| LakeError::InvalidArgument {
                    field: format!("{dataset}.rows[{index}].{name}"),
                    reason: format!("cannot be re-serialized: {err}"),
                })?;
            if canonical != payload {
                return Err(LakeError::InvalidArgument {
                    field: format!("{dataset}.rows[{index}].{name}"),
                    reason: format!(
                        "is not the canonical compact serialization of its own content \
                         (expected {canonical:?}) — whitespace or key order that only this \
                         adapter produces makes the same event hash two ways"
                    ),
                });
            }
            index += 1;
        }
    }
    Ok(())
}

/// Fail-closed compatibility check used wherever the data itself is not at hand.
pub fn check_schema_version(dataset: &str, schema_version: &str) -> Result<(), LakeError> {
    expected_schema(dataset, schema_version).map(|_| ())
}

/// Field-by-field comparison (name, type, nullability).
///
/// Schema *metadata* is deliberately excluded. `bars_schema` carries the
/// timeframe there, and the timeframe is already decided by the partition path
/// (`tf=D1`); binding a commit to the `ARROW:schema` key-value encoding on top
/// of that would make an arrow upgrade look like data corruption.
pub fn compare_fields(expected: &Schema, found: &Schema, context: &str) -> Result<(), LakeError> {
    if expected.fields().len() != found.fields().len() {
        return Err(LakeError::SchemaMismatch {
            reason: format!(
                "{context}: expected {} columns {:?}, found {} columns {:?}",
                expected.fields().len(),
                expected
                    .fields()
                    .iter()
                    .map(|f| f.name().as_str())
                    .collect::<Vec<_>>(),
                found.fields().len(),
                found
                    .fields()
                    .iter()
                    .map(|f| f.name().as_str())
                    .collect::<Vec<_>>()
            ),
        });
    }
    for (want, got) in expected.fields().iter().zip(found.fields().iter()) {
        if want.name() != got.name()
            || want.data_type() != got.data_type()
            || want.is_nullable() != got.is_nullable()
        {
            return Err(LakeError::SchemaMismatch {
                reason: format!(
                    "{context}: expected {} {:?} nullable={}, found {} {:?} nullable={}",
                    want.name(),
                    want.data_type(),
                    want.is_nullable(),
                    got.name(),
                    got.data_type(),
                    got.is_nullable()
                ),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every dataset this build knows either has row rules ([`dataset_rules`])
    /// or is listed in [`NO_ROW_RULES`] — exactly one of the two. A dataset
    /// added to [`KNOWN`] without either fails here, and would be refused at
    /// commit, instead of committing with no validation at all (lead 46
    /// 2026-10-13: the silent `_ => Ok(())` this replaced).
    #[test]
    fn every_known_dataset_declares_its_row_rules() {
        for (dataset, _) in KNOWN {
            let rules = dataset_rules(dataset, "market=KR/period=2026-09", &[]).is_some();
            let listed = NO_ROW_RULES.contains(&dataset);
            assert!(
                rules != listed,
                "{dataset}: has rules = {rules}, listed without rules = {listed} — exactly one"
            );
        }
        for dataset in NO_ROW_RULES {
            assert!(
                known_versions(dataset).is_some(),
                "{dataset} is listed in NO_ROW_RULES but not in KNOWN"
            );
        }
    }

    #[test]
    fn a_dataset_with_neither_rules_nor_a_listing_is_refused() {
        assert!(validate_rows("not_a_dataset", "market=KR/period=2026", &[]).is_err());
        assert!(validate_rows("bars", "market=KR/tf=D1/period=2026-09", &[]).is_ok());
    }
}
