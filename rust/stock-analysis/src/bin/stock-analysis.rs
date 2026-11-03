//! `stock-analysis` — stage-1 analysis of every instrument of a market (`plan/UI.md` §19).
//!
//! ```text
//! stock-analysis ingest  --market KR|US --data-root <data> [--staging <file>]
//! stock-analysis compute --market KR|US --data-root <data> [--months 26]
//! stock-analysis run     --market KR|US --data-root <data>      (ingest, then compute)
//! stock-analysis show    --market KR|US --data-root <data> --symbol <ticker>
//! stock-analysis stats   --market KR|US --data-root <data>
//! stock-analysis edge    --market KR|US --data-root <data> [--months N] [--threads N]
//!                        [--lake-root <analysis>] [--ledger-root <canonical>]
//!                        (MEA-16 edge events + market summaries → edge_events / edge_stats; every
//!                        month of D1 unless --months; display/research only)
//! stock-analysis tag-edge --market KR|US --data-root <data> --runtime-state <dir> [--runtime-state <dir>]
//!                        [--as-of-ns N] [--json <file>]
//!                        (MEA-5: the Rust runner's candidate tags (runtime.sqlite generation 15, read
//!                        only) against the forward session on the canonical D1 bars → tag_edge_obs /
//!                        tag_edge_stats; measurement only)
//! stock-analysis adjust-breaks --market KR|US --data-root <data> [--months N] [--as-of YYYY-MM-DD]
//!                        [--symbol-provider kis] [--list N] [--json <file>] [--ledger-root <canonical>]
//!                        (DAT-13, read only: of the stored D1 breaks, how many the corporate_actions
//!                        ledger explains on the back-adjusted basis; every month unless --months)
//! stock-analysis pending-breaks --market US --data-root <data> --out <file.parquet> [--months N]
//!                        [--as-of YYYY-MM-DD] [--since YYYY-MM-DD] [--allow-file <master.json>]
//!                        (owner 2026-10-10, read only: the US breaks no factor explains and no
//!                        fact-checked verdict covers - the verification queue, ordered by the
//!                        traded-value multiple as priority only; <file>.count.json beside it)
//! stock-analysis convert-deep --market KR|US --data-root <data>   (observe/company_analysis JSON + the per-market layout → analysis_deep buckets)
//! stock-analysis verify-deep  --market KR|US --data-root <data>   (old JSON files / per-market rows all in the buckets byte for byte; exit 2 if not)
//! stock-analysis convert-filings --market KR --data-root <data>   (dart_analysis_cache doc_html_* / llm_digest_* → filing_documents / filing_digests)
//! stock-analysis verify-filings  --market KR --data-root <data>   (every old document / digest file in the lake; exit 2 if not)
//! stock-analysis convert-cache   --data-root <data>               (the other dart_analysis_cache responses → provider_cache)
//! stock-analysis verify-cache    --data-root <data>               (every old response file in the lake byte for byte; exit 2 if not)
//! stock-analysis convert-charts  --data-root <data>               (observe/chart_series by_id revisions + latest pointers → chart_series / chart_latest)
//! stock-analysis verify-charts   --data-root <data>               (every old chart file in the lake byte for byte, pointers named; exit 2 if not)
//! stock-analysis convert-scores --market KR|US --data-root <data> (observe/company_analysis_scores → analysis_scores)
//! stock-analysis scores --markets KR,US --data-root <data> [--mode dry-run|commit] [--force]
//!                        [--symbols A,B,...] [--lake-root <analysis>] [--as-of-ns N]
//!                        (the company_analysis_scores.v1 documents - horizon scores, sleeves, metric
//!                        verdicts, financial comparison - of every stored analysis laid over stage 1,
//!                        score_formulas::batch, the retired analysis_scores.py; --symbols = only those
//!                        instruments, the request path's call, one `outcome <M>:<S> <written|skipped|
//!                        failed|write_error>` line each, scored against the market's peers kept at
//!                        state/analysis_scores/<M>.peers.parquet - score_formulas::peers, refreshed
//!                        by the buckets that moved, read whole when stage 1 moved; commit writes
//!                        analysis_scores (+ history), the kept peers and (batch) the batch key
//!                        state/analysis_scores/<M>.batch_key.json, the batch logs to
//!                        state/logs/analysis_scores/; exit 0 done, 3 a document, bucket or stage-1
//!                        read failed, 4 a lake write failed - the data jobs' codes; --as-of-ns =
//!                        the run's clock, each document's generated_at_utc - the fixture generator
//!                        rust/stock-host/tests/fixtures/refdata/gen_refdata.py pins it)
//! stock-analysis verify-scores  --market KR|US --data-root <data> (every old score file in the lake; exit 2 if not)
//!
//! stock-analysis screen-inputs --market KR|US --data-root <data> [--as-of YYYY-MM-DD]
//!                        [--families fund,flow,short,select,junk,story] [--mode dry-run|commit] [--json <file>]
//!                        (the screener input tags the runner had no producer for -> features
//!                        sets scrin_fund / scrin_flow / scrin_short, the KR selection-quality
//!                        axis scrin_select, STR-30; the junk hard filter's verdicts scrin_junk and
//!                        the story score's measured inputs scrin_story, KR and US, FLOW-1018 §1-1 /
//!                        §1-3 - the theme table is <data-root>/../config/theme_etfs.v1.json)
//! stock-analysis grade-inputs --market KR|US --data-root <data>
//!                        (--runtime-state <dir> [--runtime-state <dir>] | --symbols-file <file> |
//!                        --before <plan.json> [--outcomes <file>] [--trigger batch|request])
//!                        [--json <file>] [--out <dir>] [--as-of-ns N]
//!                        (the stock grade's input fill, 정민님 2026-10-28 - grade_inputs: the names that
//!                        need a grade - the market's newest candidate_day A/B rows and its held names
//!                        (runtime.sqlite read only), or the file's - each grade item known now or its
//!                        cause and the existing producer that reads it for that name; --json the
//!                        plan document grade_inputs.v1, --out one <FETCH>.txt symbols file per
//!                        producer (FINNHUB_EARNINGS, FINNHUB_NEWS, NAVER_NEWS, DART_STATEMENTS, empty
//!                        when none). --before: the plan's names judged again after the fetch and
//!                        their grade records (grade_records.v1: grade, coverage, each item PRESENT /
//!                        FETCHED_NOW / MISSING with its cause and the producer's outcome) put into
//!                        <data>/state/grade_inputs/<M>-<market date>.records.json - the planner's and
//!                        the desk's one read; nothing in the lakes is written. Exit 0 done, 1 usage,
//!                        2 names or an input unreadable, 3 the lake)
//! stock-analysis macro-window --market KR|US --data-root <data> [--as-of-ns N] [--mode dry-run|commit]
//!                        (STRATEGY section 9 macro event window -> MKT:<M> <m>_mkt_macro_event_window)
//! stock-analysis purge-naver --market KR|US --data-root <data> --stored-before <RFC3339|now-21d>
//!                        [--ahead <N>h, at most 24h] [--mode dry-run|commit|gc] [--json <receipt>]
//!                        [--prior <receipt>]...
//!                        (terms K1 §2.4, owner 2026-10-18: naver_news_search items out of the
//!                        Python-era analyses stored before the cut-off, the score pins re-pointed,
//!                        `gc` collects the superseded generations after the reader window —
//!                        `news_purge`, retired once no Python-era row holds an item)
//! stock-analysis core-screen --market US --data-root <data> [--top-n 50] [--print-top 20]
//!                        [--skip-forward] [--lake-root <analysis>]
//!                        (the US cross-sectional core screen of the latest completed session:
//!                        core_screen.v1 into the analysis lake, then the forward ledger
//!                        <data>/us/learning/us_core_screen_forward.json registered and settled;
//!                        KR stays scripts/run_core_screen.py)
//! stock-analysis statements --market KR|US --data-root <data> [--as-of-ns N] [--mode dry-run|commit]
//!                        [--json <file>] [--lake-root <analysis>]
//!                        (RPT-N1: the full statements of the cached DART responses (KR) or of the
//!                        SEC facts the lake keeps, sec_facts.v1 (US) -> statements.v1, one partition
//!                        per instrument bucket, replaced whole; no network)
//!
//! stock-analysis company-us --market US --data-root <data> (--symbol <ticker> | --symbols-file <file>)
//!                        [--as-of-ns N] [--mode dry-run|commit] [--out <dir>] [--json <file>]
//!                        [--allow-partial] [--deadline-ns N]
//!                        (the US company analysis document, company_analysis.v1, assembled from the
//!                        lakes as of the cutoff — the contract map 2026-10-15; commit stores it with
//!                        deep::put only when every section is assembled (--allow-partial: tests);
//!                        --out writes each document's text to <dir>/<TICKER>.json; --json is the
//!                        receipt written as the batch goes (company_us::receipt, JSON lines): a start
//!                        line, one row per ticker appended after its store answered — symbol,
//!                        analysis_id, analysis_revision, evidence_set_id, pit_cutoff, written (added ·
//!                        unchanged · dry-run · "not stored: not assembled …" · "refused: …") or error,
//!                        health, not_assembled, missing_capabilities — and a done line last; without
//!                        it the batch was cut off. --deadline-ns: no ticker started past that instant
//!                        (UTC ns) — the batch ends with a "stopped" line naming the tickers not started
//!                        instead of "done", before its caller's kill (10-20..10-24 the 1,800 s kill cut
//!                        13 batches with no closing line). scripts/ops/data_jobs/company_analysis.py
//!                        closes its analysis jobs from it)
//!
//! stock-analysis company-kr --market KR --data-root <data> (--symbol <code> | --symbols-file <file>)
//!                        [--as-of-ns N] [--mode dry-run|commit] [--out <dir>] [--json <file>]
//!                        [--allow-partial] [--deadline-ns N]
//!                        (the KR company analysis document, company_analysis.v1, assembled from the
//!                        lakes and <data>/state, <data>/observe as of the cutoff — the KR contract map
//!                        2026-10-15; the same commit rule, --out, --json receipt and --deadline-ns as
//!                        company-us —
//!                        analysis_receipt, schema company_kr_receipt.v2, rows add the company name; a
//!                        class share without its issuer's filings is a not_analyzed row, as the Python
//!                        producer refused it)
//!
//! stock-analysis prune-news --market KR --data-root <data> [--mode dry-run|commit] [--json <file>]
//!                        (Naver terms K1: the company_news.v1 KR partitions rewritten without the items
//!                        past 21 days from their publication by the next daily run — the clock a day
//!                        ahead, company_news::KR_PRUNE_INTERVAL_NS — whenever they were stored; read
//!                        rows kept; a partition every row of which is past the window is
//!                        retired under the terms; then, the lake's 60 s reader grace after the last
//!                        write, every older generation collected in the same run; dry-run counts only)
//! stock-analysis consensus --market KR|US --data-root <data> [--as-of-ns N] [--mode dry-run|commit]
//!                        [--json <file>] [--lake-root <analysis>]
//!                        (RPT-N3: the analysts' consensus of the kept responses -> consensus.v1, one
//!                        partition per instrument bucket, replaced whole; no network — US reads the
//!                        Alpha Vantage estimates the open-data job keeps in events.v1 and the
//!                        Finnhub earnings reads, KR the KIS opinions kis-consensus keeps and the
//!                        KIS estimate snapshots of the features set kr_est)
//!
//! stock-analysis dilution --market KR --data-root <data> [--as-of-ns N] [--mode dry-run|commit]
//!                        [--json <file>] [--lake-root <analysis>]
//!                        (RPT-N4: the KR bonds' dilution ledger of the kept DS005 decisions and
//!                        exchange filings stock-filings dart-dilution keeps -> dilution.v1, one
//!                        partition per instrument bucket, replaced whole; no network)
//!
//! stock-analysis ownership --market KR|US --data-root <data> [--as-of-ns N] [--mode dry-run|commit]
//!                        [--json <file>] [--lake-root <analysis>]
//!                        (RPT-N5: who holds and trades the shares, of the filings stock-filings
//!                        dart-ownership (KR elestock, majorstock, hyslrSttus) and sec-form4 (US)
//!                        keep -> ownership.v1, one partition per instrument bucket, replaced whole;
//!                        no network)
//!
//! stock-analysis relations --market KR|US --data-root <data> [--as-of-ns N]
//!                        [--mode dry-run|commit] [--json <file>] [--lake-root <analysis>]
//!                        [--ledger-root <canonical>]
//!                        (RPT-N8: the customers and suppliers the companies' own filings name ->
//!                        canonical relations.v1, one partition per source and period year; an
//!                        unchanged edge is not written again, a changed one is its next revision;
//!                        no network. KR: the 사업보고서's tables, of the sections stock-filings
//!                        dart-business keeps (source=dart_business_table). US: the 10-K's tagged
//!                        customer and supplier concentration stock-filings sec-10k keeps
//!                        (source=sec_xbrl_concentration))
//!
//! stock-analysis segments --market KR|US --data-root <data> [--as-of-ns N]
//!                        [--mode dry-run|commit] [--json <file>] [--lake-root <analysis>]
//!                        [--ledger-root <canonical>]
//!                        (RPT-N8: each segment's figures as the filing tags them -> canonical
//!                        segments.v1, one partition per source and fiscal-end year; an unchanged
//!                        figure is not written again; no network. KR: the 사업보고서's XBRL-tagged
//!                        영업부문 note, of the table groups stock-filings dart-business keeps
//!                        (source=dart_note_xbrl). US: the 10-K's inline XBRL segment, product and
//!                        geography facts stock-filings sec-10k keeps (source=sec_xbrl_segments))
//!
//! stock-analysis risk-factors --market KR|US --data-root <data> [--as-of-ns N]
//!                        [--mode dry-run|commit] [--json <file>] [--lake-root <analysis>]
//!                        (RPT-N6: what the company's own filings say could go wrong, of the
//!                        sections stock-filings dart-risk (KR 투자위험요소, 위험관리 및 파생거래)
//!                        and sec-10k (US Item 1A) keep -> risk_factors.v1, one partition per
//!                        instrument bucket, replaced whole; no network)
//!
//! `--lake-root <dir>` writes/reads another analysis lake than `<data>/lake/analysis` (a conversion
//! rehearsal reads the real old files and writes an isolated lake).
//! ```
//!
//! Reads `<data>/lake/canonical` (bars) and `<data>/state/analysis_universe/<M>.sqlite` (the
//! collector's staging), writes only `<data>/lake/analysis`. Exit 0 = done (nothing to write
//! is done), 1 = usage, 2 = an input could not be read, 3 = a lake commit failed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use stock_analysis::bars::{apply_regular_volume, load_d1};
use stock_analysis::compute::{
    self, Inputs, commit_outputs, context_lanes, lake_benchmark, lake_closes, read_periods,
    read_references, reference_months,
};
use stock_analysis::ingest::{ingest_periods, ingest_reference};
use stock_analysis::read::{Snapshot, merge_deep};
use stock_analysis::staging::read_staging;
use stock_analysis::time::{date_label, market_tz};
use stock_analysis::{ANALYSIS_LAKE, CANONICAL_LAKE};

struct Args {
    command: String,
    market: String,
    data_root: PathBuf,
    staging: Option<PathBuf>,
    months: usize,
    symbol: Option<String>,
    lake_root: Option<PathBuf>,
    /// `--months` as given (the `edge` command reads every month without it).
    months_given: Option<usize>,
    threads: usize,
    /// `adjust-breaks`: the view's market date (default: today in the market).
    as_of: Option<String>,
    /// `adjust-breaks`: samples per kind.
    list: usize,
    /// `adjust-breaks`: write the whole measurement as JSON here.
    json_out: Option<PathBuf>,
    /// `adjust-breaks`: symbol-master naming of the D1 symbols.
    symbol_provider: String,
    /// `adjust-breaks` / `edge`: read the `corporate_actions` ledger (and, for `edge`, the symbol
    /// master its ticker windows come from) from this canonical lake instead of
    /// `<data-root>/lake/canonical` — an isolated re-commit of a normalizer change, measured
    /// against the real bars without writing the real lake.
    ledger_root: Option<PathBuf>,
    /// `tag-edge`: the runner state directories whose `runtime.sqlite` is read (read-only).
    runtime_states: Vec<PathBuf>,
    /// `tag-edge`: the run's as-of instant (UTC ns; default now).
    as_of_ns: Option<i64>,
    /// `screen-inputs`: `fund,flow,short,select,junk,story` (default all).
    families: Option<String>,
    /// `screen-inputs` / `macro-window`: `commit` writes, `dry-run` (default) only counts.
    mode: String,
    /// `scan-setups`: sessions before the latest to judge at.
    offsets: Vec<usize>,
    /// `scan-setups`: sessions followed after each judged one.
    horizon: usize,
    /// `setup-events`: sessions back from the latest judged into the ledger.
    sessions: Option<usize>,
    /// `scan-setups`: the primary 20-session mean close × volume floor (market currency).
    min_turnover: Option<f64>,
    /// `scan-setups`: the sensitivity floors stated beside it (design §4).
    floors: Option<Vec<f64>>,
    /// `scan-setups`: minimum close.
    min_price: f64,
    /// `scan-setups`: a universe master (`symbols[].symbol`) limiting the lanes.
    allow_file: Option<PathBuf>,
    /// `scan-setups`: the Parquet file the rows go to.
    out: Option<PathBuf>,
    /// `pending-breaks`: keep the sessions from this date (`YYYY-MM-DD`).
    since: Option<String>,
    /// `core-screen`: length of the listed top prefix.
    top_n: usize,
    /// `core-screen`: rows printed after the summary (0 = none).
    print_top: usize,
    /// `core-screen`: store the screen only, leave the forward ledger alone.
    skip_forward: bool,
    /// `company-us` / `company-kr`: one ticker a line (`#` comments), beside or instead of
    /// `--symbol`.
    symbols_file: Option<PathBuf>,
    /// `company-us` / `company-kr`: store a document whose sections are not all assembled (tests
    /// only).
    allow_partial: bool,
    /// `company-us` / `company-kr`: start no ticker past this instant (UTC ns) — the caller's kill
    /// less its margin; the receipt then ends with its `stopped` line.
    deadline_ns: Option<i64>,
    /// `scores`: `--markets KR,US` (default both; `--market M` also names one).
    markets: Option<Vec<String>>,
    /// `scores`: `--symbols A,B` - only those instruments (on request).
    symbols: Option<Vec<String>>,
    /// `scores`: ignore the batch key and the per-document skip.
    force: bool,
    /// `grade-inputs`: the plan document written before the fetch — judge its names again and write
    /// their grade records.
    before: Option<PathBuf>,
    /// `grade-inputs`: each producer's outcome (`{"<FETCH>": "<word>"}`), the job's.
    outcomes: Option<PathBuf>,
    /// `grade-inputs`: `batch` or `request` (the record's trigger).
    trigger: Option<String>,
}

impl Args {
    /// The analysis lake: `--lake-root`, else `<data-root>/lake/analysis`.
    fn lake(&self) -> PathBuf {
        self.lake_root
            .clone()
            .unwrap_or_else(|| self.data_root.join(ANALYSIS_LAKE))
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: stock-analysis <ingest|compute|run|show|stats|edge|tag-edge|adjust-breaks|convert-deep|verify-deep|\
         convert-filings|verify-filings|convert-scores|verify-scores> --market KR|US --data-root <dir> \
         [--staging <file>] [--months N] [--threads N] [--symbol S] [--lake-root <dir>]\n       \
         stock-analysis adjust-breaks --market KR|US --data-root <dir> [--months N] [--as-of YYYY-MM-DD] \
         [--symbol-provider kis] [--list N] [--json <file>] [--ledger-root <canonical>]\n       \
         stock-analysis tag-edge --market KR|US --data-root <dir> --runtime-state <dir> \
         [--as-of-ns N] [--json <file>] [--lake-root <dir>]\n       \
         stock-analysis scan-setups --market KR|US --data-root <dir> --out <file.parquet> \
         [--offsets 20,25,30] [--horizon 20] [--min-turnover N] [--floors a,b] [--min-price P] [--allow-file <master.json>] \
         [--months N] [--threads N]\n       \
         stock-analysis setup-facts --market KR|US --data-root <dir> [--mode dry-run|commit] \
         [--min-turnover N] [--min-price P] [--symbol-provider kis] [--json <file>] [--threads N]\n       \
         stock-analysis setup-events --market KR|US --data-root <dir> [--mode dry-run|commit] [--sessions 250] \
         [--horizon 20] [--min-turnover N] [--json <file>] [--lake-root <dir>] [--threads N]\n       \
         stock-analysis <convert-cache|verify-cache|convert-charts|verify-charts> --data-root <dir> \
         [--lake-root <dir>]\n       \
         stock-analysis capture --market KR|US --data-root <dir> --as-of YYYY-MM-DD (the session) \
         [--runtime-state <dir>]... [--mode dry-run|commit] [--json <file>] [--lake-root <dir>]\n       \
         stock-analysis ai-measure --market KR|US --data-root <dir> [--as-of-ns N] [--mode dry-run|commit] \
         [--json <file>] [--lake-root <dir>]\n       \
         stock-analysis kr-daily-match --data-root <dir> [--as-of-ns N] [--mode dry-run|commit]\n       \
         stock-analysis core-screen --market US --data-root <dir> [--top-n 50] [--print-top 20] \
         [--skip-forward] [--lake-root <dir>]\n       \
         stock-analysis scores --markets KR,US --data-root <dir> [--mode dry-run|commit] [--force] \
         [--symbols A,B,...] [--lake-root <dir>] [--as-of-ns N]\n       \
         stock-analysis purge-naver --market KR|US --data-root <dir> --stored-before <RFC3339|now-21d> \
         [--ahead <N>h] [--mode dry-run|commit|gc] [--json <receipt>] [--prior <receipt>] [--lake-root <dir>]"
    );
    ExitCode::from(1)
}

fn parse() -> Option<Args> {
    let mut it = std::env::args().skip(1);
    let command = it.next()?;
    let mut args = Args {
        command,
        market: String::new(),
        data_root: PathBuf::from("data"),
        staging: None,
        months: 26,
        symbol: None,
        lake_root: None,
        months_given: None,
        threads: 2,
        as_of: None,
        list: 20,
        json_out: None,
        symbol_provider: "kis".to_string(),
        ledger_root: None,
        runtime_states: Vec::new(),
        as_of_ns: None,
        families: None,
        mode: "dry-run".to_string(),
        offsets: vec![20, 25, 30],
        horizon: 20,
        sessions: None,
        min_turnover: None,
        floors: None,
        min_price: 0.0,
        allow_file: None,
        out: None,
        since: None,
        top_n: 50,
        print_top: 20,
        skip_forward: false,
        symbols_file: None,
        allow_partial: false,
        deadline_ns: None,
        markets: None,
        symbols: None,
        force: false,
        before: None,
        outcomes: None,
        trigger: None,
    };
    while let Some(flag) = it.next() {
        if flag == "--skip-forward" {
            args.skip_forward = true;
            continue;
        }
        if flag == "--allow-partial" {
            args.allow_partial = true;
            continue;
        }
        if flag == "--force" {
            args.force = true;
            continue;
        }
        let value = it.next()?;
        match flag.as_str() {
            "--market" => args.market = value.to_ascii_uppercase(),
            "--data-root" => args.data_root = PathBuf::from(value),
            "--staging" => args.staging = Some(PathBuf::from(value)),
            "--months" => {
                args.months = value.parse().ok()?;
                args.months_given = Some(args.months);
            }
            "--threads" => args.threads = value.parse().ok().filter(|n: &usize| *n >= 1)?,
            "--symbol" => args.symbol = Some(value),
            "--lake-root" => args.lake_root = Some(PathBuf::from(value)),
            "--as-of" => args.as_of = Some(value),
            "--list" => args.list = value.parse().ok()?,
            "--json" => args.json_out = Some(PathBuf::from(value)),
            "--symbol-provider" => args.symbol_provider = value,
            "--ledger-root" => args.ledger_root = Some(PathBuf::from(value)),
            "--runtime-state" => args.runtime_states.push(PathBuf::from(value)),
            "--as-of-ns" => args.as_of_ns = Some(value.parse().ok()?),
            "--deadline-ns" => args.deadline_ns = Some(value.parse().ok()?),
            "--families" => args.families = Some(value),
            "--mode" => {
                args.mode = matches!(value.as_str(), "commit" | "dry-run").then_some(value)?;
            }
            "--offsets" => {
                args.offsets = value
                    .split(',')
                    .map(|v| v.trim().parse().ok())
                    .collect::<Option<Vec<usize>>>()?
            }
            "--horizon" => args.horizon = value.parse().ok()?,
            "--sessions" => args.sessions = Some(value.parse().ok()?),
            "--min-turnover" => args.min_turnover = Some(value.parse().ok()?),
            "--floors" => {
                args.floors = Some(
                    value
                        .split(',')
                        .map(|v| v.trim().parse().ok())
                        .collect::<Option<Vec<f64>>>()?,
                )
            }
            "--min-price" => args.min_price = value.parse().ok()?,
            "--allow-file" => args.allow_file = Some(PathBuf::from(value)),
            "--out" => args.out = Some(PathBuf::from(value)),
            "--since" => args.since = Some(value),
            "--top-n" => args.top_n = value.parse().ok().filter(|n: &usize| *n >= 1)?,
            "--print-top" => args.print_top = value.parse().ok()?,
            "--symbols-file" => args.symbols_file = Some(PathBuf::from(value)),
            "--before" => args.before = Some(PathBuf::from(value)),
            "--outcomes" => args.outcomes = Some(PathBuf::from(value)),
            "--trigger" => {
                args.trigger =
                    Some(matches!(value.as_str(), "batch" | "request").then_some(value)?);
            }
            "--markets" => args.markets = Some(list(&value, true)).filter(|m| !m.is_empty()),
            "--symbols" => args.symbols = Some(list(&value, false)).filter(|s| !s.is_empty()),
            _ => return None,
        }
    }
    // The provider cache and the chart sets are not per market.
    let market_free = matches!(
        args.command.as_str(),
        "convert-cache" | "verify-cache" | "convert-charts" | "verify-charts" | "scores"
    );
    (market_free || matches!(args.market.as_str(), "KR" | "US")).then_some(args)
}

/// A comma-separated list, each item trimmed (upper-cased for markets), empty items dropped.
fn list(value: &str, upper: bool) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            if upper {
                item.to_ascii_uppercase()
            } else {
                item.to_string()
            }
        })
        .collect()
}

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

fn log(message: &str) {
    println!("[stock-analysis] {message}");
}

/// `symbols[index..]` once `deadline_ns` has passed (the batch starts no further ticker), else
/// `None`.
fn past_deadline(
    deadline_ns: Option<i64>,
    symbols: &[String],
    index: usize,
) -> Option<Vec<String>> {
    deadline_ns
        .filter(|deadline| now_ns() >= *deadline)
        .map(|_| symbols[index..].to_vec())
}

/// A company batch's closing receipt line and log: `done` when every ticker was started, else the
/// `stopped` line with the tickers not started.
fn close_batch(
    command: &str,
    receipt: Option<stock_analysis::analysis_receipt::Receipt>,
    total: usize,
    failed: usize,
    unreached: &[String],
) -> std::io::Result<()> {
    if !unreached.is_empty() {
        log(&format!(
            "{command} stopped at the deadline: {} of {total} started, {} left for the next run",
            total - unreached.len(),
            unreached.len()
        ));
    }
    match receipt {
        Some(receipt) if unreached.is_empty() => receipt.finish(failed),
        Some(receipt) => receipt.stop(failed, unreached),
        None => Ok(()),
    }
}

/// What the one-bar-per-session rule dropped from the D1 read (nothing logged when it dropped
/// nothing); every unknown session is named.
fn log_sessions(report: &stock_lake::d1_session::SessionReport) {
    if report.is_clean() {
        return;
    }
    log(&format!("  D1 sessions: {}", report.summary()));
    for unknown in &report.unknown {
        log(&format!(
            "  D1 session unknown: {} {} — {}",
            unknown.instrument_id,
            stock_lake::d1_session::day_label(unknown.day),
            unknown.reason
        ));
    }
}

/// Peak working set of this process in MiB (Windows; `None` elsewhere).
#[cfg(windows)]
fn peak_memory_mib() -> Option<f64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    // SAFETY: the pseudo handle of the current process needs no closing, and `counters` is a
    // correctly sized, writable PROCESS_MEMORY_COUNTERS.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, counters.cb) };
    (ok != 0).then(|| counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0))
}

#[cfg(not(windows))]
fn peak_memory_mib() -> Option<f64> {
    None
}

fn ingest(args: &Args) -> Result<(), (u8, String)> {
    let staging = args.staging.clone().unwrap_or_else(|| {
        args.data_root
            .join("state")
            .join("analysis_universe")
            .join(format!("{}.sqlite", args.market))
    });
    let started = Instant::now();
    let (references, periods) = read_staging(&staging, &args.market)
        .map_err(|e| (2, format!("staging {}: {e}", staging.display())))?;
    log(&format!(
        "ingest {} staging rows: reference={} periods={} ({:.2}s)",
        args.market,
        references.len(),
        periods.len(),
        started.elapsed().as_secs_f64()
    ));
    let lake = args.lake();
    for report in
        ingest_reference(&lake, &args.market, &references).map_err(|e| (3, e.to_string()))?
    {
        log(&format!(
            "  {}/{} staged={} unchanged={} added={} restated={} rows={} generation={:?}",
            report.dataset,
            report.partition,
            report.staged,
            report.unchanged,
            report.added,
            report.restated,
            report.rows,
            report.generation
        ));
    }
    let report = ingest_periods(&lake, &args.market, &periods).map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "  {}/{} staged={} unchanged={} added={} restated={} rows={} generation={:?} ({:.2}s)",
        report.dataset,
        report.partition,
        report.staged,
        report.unchanged,
        report.added,
        report.restated,
        report.rows,
        report.generation,
        started.elapsed().as_secs_f64()
    ));
    Ok(())
}

fn compute_market(args: &Args) -> Result<(), (u8, String)> {
    let market = args.market.as_str();
    let tz = market_tz(market).map_err(|e| (1, e.to_string()))?;
    let started = Instant::now();
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let bars = load_d1(&canonical, market, args.months).map_err(|e| (2, format!("bars: {e}")))?;
    let bar_count: usize = bars.series.values().map(Vec::len).sum();
    log(&format!(
        "compute {market} bars: months={} rows={} instruments={} kept_bars={} skipped={:?} ({:.2}s)",
        bars.months.len(),
        bars.rows,
        bars.series.len(),
        bar_count,
        bars.skipped_months,
        started.elapsed().as_secs_f64()
    ));
    log_sessions(&bars.sessions);
    let lake = args.lake();
    let benchmark = lake_closes(&bars, tz, lake_benchmark(market));
    // A KOSDAQ name's benchmark: the lake's KOSDAQ composite lane, read with the bars.
    let benchmark_kosdaq = if market == "KR" {
        lake_closes(&bars, tz, compute::KR_KOSDAQ_LANE)
    } else {
        BTreeMap::new()
    };
    // The reference months are those of the newest bar; compute re-derives the exact date.
    let newest = bars
        .series
        .values()
        .filter_map(|s| s.last())
        .filter_map(|b| stock_analysis::time::session_date(tz, b.ts_ns))
        .map(stock_analysis::time::date32)
        .max()
        .unwrap_or(0);
    let computed_at_ns = now_ns();
    let known = compute::known_day(tz, newest, computed_at_ns);
    let references = read_references(&lake, market, &reference_months(newest, known))
        .map_err(|e| (2, format!("instrument_reference: {e}")))?;
    let periods =
        read_periods(&lake, market).map_err(|e| (2, format!("fundamental_periods: {e}")))?;
    // RPT-N1 / G4: the full statements' TTM EPS, controlling equity and treasury count as of the
    // run's known day (an empty map before the statements producer ran).
    let statements = stock_analysis::valuation::market_figures(&lake, market, known)
        .map_err(|e| (2, format!("statements: {e}")))?;
    log(&format!(
        "  inputs: reference_rows={} period_rows={} benchmark={} kosdaq_index={} statements={} ({:.2}s)",
        references.len(),
        periods.len(),
        benchmark.len(),
        benchmark_kosdaq.len(),
        statements.len(),
        started.elapsed().as_secs_f64()
    ));
    // DAT-13: every lane on its price basis as of the run (module doc of `compute`, "Series
    // break"); no ledger row reaching a lane leaves it as it always was.
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let basis =
        stock_analysis::edge::MarketBasis::load(&canonical, market_id, &bars, computed_at_ns)
            .map_err(|e| (2, format!("price basis: {e}")))?;
    log(&format!(
        "  price basis: ledger rows={} tickers={} unmapped ids={}",
        basis.ledger.row_count(),
        basis.ledger.tickers().len(),
        basis.ledger.unmapped.len()
    ));
    let inputs = Inputs {
        market,
        bars: &bars,
        references,
        periods,
        benchmark,
        benchmark_kosdaq,
        computed_at_ns,
        statements,
    };
    let t = Instant::now();
    let output = compute::compute_with(&inputs, &basis).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "  computed as_of={} {:?} ({:.2}s compute, {:.2}s total)",
        date_label(output.as_of_date),
        output.stats,
        t.elapsed().as_secs_f64(),
        started.elapsed().as_secs_f64()
    ));
    drop(inputs);
    drop(bars);
    let reports = commit_outputs(&lake, market, output, &[]).map_err(|e| (3, e.to_string()))?;
    for report in reports {
        log(&format!(
            "  {}/{} generation={} written={} ({:.2}s total)",
            report.dataset,
            report.partition,
            report.generation,
            report.written,
            started.elapsed().as_secs_f64()
        ));
    }
    Ok(())
}

/// DAT-13: of the stored D1 breaks, how many the corporate-action ledger explains (read only).
fn adjust_breaks(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = measure_breaks(args, stock_data::adjust::ReplayMode::IdealPit)?;
    log_breaks(args, &report, started)
}

/// The owner-2026-10-10 verification queue: every US break the view flags pending (no factor,
/// no knowable verdict), as of now on the `DELIVERY` clock (or the end of `--as-of`), to
/// `--out <file.parquet>` with `<file>.count.json` beside it (read only; nothing is written to
/// a lake). `--since YYYY-MM-DD` keeps the sessions from that date; `--allow-file` a universe.
fn pending_breaks(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::adjust_check::{ADJUST_CHECK_RULE, write_pending_parquet};
    if args.market != "US" {
        return Err((
            1,
            "pending-breaks is US only: a KR break outside the price limit stays a cut \
             (owner 2026-10-10)"
                .to_string(),
        ));
    }
    let out = args
        .out
        .clone()
        .ok_or_else(|| (1, "pending-breaks needs --out <file.parquet>".to_string()))?;
    let since = match &args.since {
        Some(day) => Some(stock_analysis::time::parse_date(day).map_err(|e| (1, e.to_string()))?),
        None => None,
    };
    let started = Instant::now();
    let report = measure_breaks(args, stock_data::adjust::ReplayMode::Delivery)?;
    let allow: Option<std::collections::HashSet<String>> = match &args.allow_file {
        None => None,
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| (2, format!("{}: {e}", path.display())))?;
            let doc: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| (2, format!("{}: {e}", path.display())))?;
            // A universe master (`symbols[]`) or a runner universe (`members[]`, e.g.
            // `US_LIQUIDITY_FLOOR@<date>.json`); anything else is refused, never read as empty.
            let list = doc["symbols"]
                .as_array()
                .or_else(|| doc["members"].as_array())
                .ok_or_else(|| (2, format!("{}: no symbols[] or members[]", path.display())))?;
            Some(
                list.iter()
                    .filter_map(|s| s["symbol"].as_str().map(str::to_string))
                    .collect(),
            )
        }
    };
    let queue: Vec<_> = report
        .pending
        .iter()
        .filter(|p| since.is_none_or(|day| p.session >= day))
        .filter(|p| allow.as_ref().is_none_or(|set| set.contains(&p.symbol)))
        .cloned()
        .collect();
    write_pending_parquet(&queue, &args.market, &report.as_of_date, &out)
        .map_err(|e| (3, e.to_string()))?;
    let count = serde_json::json!({
        "market": args.market,
        "as_of": report.as_of_date,
        "rule": ADJUST_CHECK_RULE,
        "price_policy_rule": report.price_policy_rule,
        "pending": queue.len(),
        "pending_all_sessions": report.pending.len(),
        "since": args.since,
        "allow_file": args.allow_file.as_ref().map(|p| p.display().to_string()),
        "flagged_by_reason": report.flagged_by_reason,
        "verdict_rows": report.verdict_rows,
        "verdicts_applied": report.verdicts_applied,
        "series": report.series,
        "queue": out.display().to_string(),
    });
    let count_path = out.with_extension("count.json");
    let tmp = out.with_extension("count.json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(&count).map_err(|e| (2, e.to_string()))? + "\n",
    )
    .map_err(|e| (3, format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &count_path)
        .map_err(|e| (3, format!("{}: {e}", count_path.display())))?;
    log(&format!(
        "pending-breaks {} as_of={} pending={} (all sessions {}) flagged={:?} verdicts={} \
         applied={:?} -> {} + {} ({:.2}s)",
        args.market,
        report.as_of_date,
        queue.len(),
        report.pending.len(),
        report.flagged_by_reason,
        report.verdict_rows,
        report.verdicts_applied,
        out.display(),
        count_path.display(),
        started.elapsed().as_secs_f64()
    ));
    Ok(())
}

/// The break measurement of `args.market` ([`stock_analysis::adjust_check::measure`]) on the
/// `mode` clock: as of the end of `--as-of`, else now.
fn measure_breaks(
    args: &Args,
    mode: stock_data::adjust::ReplayMode,
) -> Result<stock_analysis::adjust_check::BreakMeasure, (u8, String)> {
    use stock_analysis::adjust_check::{
        MeasureInputs, load_actions, master_lookup, measure, migrated_sources,
    };
    use stock_data::adjust::{AsOf, ResolveConfig};
    use stock_domain::market::MarketId;

    let market = MarketId::from_code(&args.market).map_err(|e| (1, e.to_string()))?;
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let started = Instant::now();
    let months = args.months_given.unwrap_or(usize::MAX);
    let bars = load_d1(&canonical, &args.market, months).map_err(|e| (2, format!("bars: {e}")))?;
    let (migrated, unreadable) = migrated_sources(&canonical, market, &bars.months)
        .map_err(|e| (2, format!("lineage: {e}")))?;
    let ledger_root = args
        .ledger_root
        .clone()
        .unwrap_or_else(|| canonical.clone());
    let actions = load_actions(&ledger_root, market).map_err(|e| (2, format!("ledger: {e}")))?;
    let verdicts = stock_analysis::price_basis::read_break_verdicts(&ledger_root, market)
        .map_err(|e| (2, format!("break verdicts: {e}")))?;
    let lookup =
        master_lookup(&canonical, market, &args.symbol_provider).map_err(|e| (2, e.to_string()))?;
    let tz = market_tz(&args.market).map_err(|e| (1, e.to_string()))?;
    let (at_ns, market_date) = match &args.as_of {
        Some(day) => {
            let date = stock_analysis::time::parse_date(day).map_err(|e| (1, e.to_string()))?;
            // The end of that market day: everything published that day, NEXT_SESSION rows of it not yet.
            let end = stock_analysis::time::day_start_ns(tz, date + 1)
                .ok_or((1, format!("--as-of {day}: no instant")))?
                - 1;
            (end, date)
        }
        None => {
            let now = now_ns();
            let today = stock_analysis::time::session_date(tz, now)
                .map(stock_analysis::time::date32)
                .ok_or((2, "clock: no market date".to_string()))?;
            (now, today)
        }
    };
    log(&format!(
        "adjust-breaks {} bars: months={} rows={} instruments={} skipped={:?} · ledger rows={} · \
         verdicts={} · migrated sources={} unreadable lineage={} ({:.2}s)",
        args.market,
        bars.months.len(),
        bars.rows,
        bars.series.len(),
        bars.skipped_months,
        actions.len(),
        verdicts.len(),
        migrated.len(),
        unreadable.len(),
        started.elapsed().as_secs_f64()
    ));
    log_sessions(&bars.sessions);
    for line in &unreadable {
        log(&format!("  unreadable migration lineage: {line}"));
    }
    let migrated_of = |source: &str| -> Option<bool> {
        if migrated.contains(source) {
            Some(true)
        } else if unreadable.is_empty() {
            Some(false)
        } else {
            None
        }
    };
    let t = Instant::now();
    let report = measure(
        &bars,
        &MeasureInputs {
            market,
            migrated: &migrated_of,
            instrument_of: &lookup,
            actions: &actions,
            verdicts: &verdicts,
            as_of: AsOf {
                at_ns,
                market_date,
                mode,
            },
            config: ResolveConfig::default(),
            sample_limit: args.list,
        },
    )
    .map_err(|e| (2, e.to_string()))?;
    log(&format!("  measured ({:.2}s)", t.elapsed().as_secs_f64()));
    Ok(report)
}

/// The `adjust-breaks` report of `report`.
fn log_breaks(
    args: &Args,
    report: &stock_analysis::adjust_check::BreakMeasure,
    started: Instant,
) -> Result<(), (u8, String)> {
    let s = &report.stored_breaks;
    let x = &report.explained;
    log(&format!(
        "  as_of={} series={} mapped={} unmapped={} bars={} (not yet available {} · same session {}) sessions={} ({:.2}s total)",
        report.as_of_date,
        report.series,
        report.mapped_series,
        report.unmapped_series,
        report.bars,
        report.bars_not_yet_available,
        report.bars_same_session,
        report.sessions,
        started.elapsed().as_secs_f64()
    ));
    log(&format!(
        "  stored breaks {} (raw {} · migrated {} · seam {} · unknown {}) — explained {} ({:.1}%) \
         (raw {} · migrated {} · seam {} · unknown {})",
        s.total,
        s.raw,
        s.migrated,
        s.seam,
        s.unknown,
        x.total,
        report.explained_ratio * 100.0,
        x.raw,
        x.migrated,
        x.seam,
        x.unknown
    ));
    log(&format!(
        "  stored by year {:?} · explained by year {:?}",
        report.stored_by_year, report.explained_by_year
    ));
    log(&format!(
        "  remaining by reason {:?}",
        report.remaining_by_reason
    ));
    log(&format!(
        "  introduced cuts {:?}",
        report.introduced_by_reason
    ));
    log(&format!(
        "  ledger rows={} on mapped series={} · actions {:?} · applied={} unplaced={} lookahead_risk_series={}",
        report.ledger_rows,
        report.ledger_rows_on_series,
        report.actions_by_kind_status,
        report.applied_actions,
        report.unplaced_actions,
        report.lookahead_risk_series
    ));
    for (reason, count) in &report.actions_without_factor_by_reason {
        log(&format!("  without factor {count:>5} {reason}"));
    }
    log(&format!(
        "  unexplained by context {:?}",
        report.unexplained_by_context
    ));
    log(&format!(
        "  flagged (not cut) {:?} · verdicts read={} applied {:?}",
        report.flagged_by_reason, report.verdict_rows, report.verdicts_applied
    ));
    log(&format!(
        "  series whose view failed: {}",
        report.failed_series.len()
    ));
    for (symbol, why) in report.failed_series.iter().take(args.list) {
        log(&format!("    {symbol}: {why}"));
    }
    if let Some(path) = &args.json_out {
        let text = serde_json::to_string_pretty(report).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, text).map_err(|e| (3, format!("{}: {e}", path.display())))?;
        log(&format!("  wrote {}", path.display()));
    }
    Ok(())
}

/// MEA-5: the tag edge of the Rust runner's candidates (measurement only).
/// `capture`: the missed movers of one session (`stock_analysis::capture`, TRADING-PIPELINE §16 B)
/// — logged, and committed to the analysis lake with `--mode commit`.
fn capture_market(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::capture;
    let started = Instant::now();
    let market = stock_domain::market::MarketId::from_code(&args.market)
        .map_err(|e| (2, format!("capture: market {}: {e}", args.market)))?;
    let session = args
        .as_of
        .as_deref()
        .ok_or_else(|| {
            (
                2,
                "capture: --as-of YYYY-MM-DD (the session) is required".to_owned(),
            )
        })
        .and_then(|day| {
            stock_analysis::time::parse_date(day).map_err(|e| (2, format!("capture: {e}")))
        })?;
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let now = now_ns();
    let run = capture::run(
        &canonical,
        market,
        session,
        &args.runtime_states,
        args.as_of_ns.unwrap_or(now),
    )
    .map_err(|e| (2, format!("capture: {e}")))?;
    let market = market.code();
    for status in &run.runtime_status {
        log(&format!("capture {market} runtime {status}"));
    }
    let mut stages: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut causes: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for row in &run.rows {
        *stages.entry(row.stage.code()).or_default() += 1;
        if let Some(cause) = &row.cause_code {
            *causes.entry(cause.as_str()).or_default() += 1;
        }
    }
    log(&format!(
        "capture {market} {} lanes={} movers={} excluded={} stages={stages:?} causes={causes:?} ({:.2}s)",
        date_label(session),
        run.lanes,
        run.rows.len(),
        run.excluded.len(),
        started.elapsed().as_secs_f64()
    ));
    for (id, why) in &run.excluded {
        log(&format!("  excluded {id}: {why}"));
    }
    if let Some(path) = &args.json_out {
        let rows: Vec<serde_json::Value> = run
            .rows
            .iter()
            .map(|row| {
                serde_json::json!({
                    "instrument_id": row.instrument_id, "change_pct": row.change_pct,
                    "stage": row.stage.code(), "candidate_id": row.candidate_id,
                    "cause_code": row.cause_code, "cause_detail": row.cause_detail,
                    "cause_source": row.cause_source, "setup_verdict": row.setup_verdict,
                    "nearest_setup": row.nearest_setup, "nearest_distance_atr": row.nearest_distance_atr,
                    "first_ranked_at_ns": row.first_ranked_at_ns, "runner_seen": row.runner_seen,
                })
            })
            .collect();
        let doc = serde_json::json!({
            "market": market, "session": date_label(session), "rule": capture::CAPTURE_RULE,
            "lanes": run.lanes, "excluded": run.excluded, "runtime": run.runtime_status,
            "rows": rows,
        });
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&doc).map_err(|e| (3, e.to_string()))?,
        )
        .map_err(|e| (3, format!("{}: {e}", path.display())))?;
        log(&format!("capture {market} json → {}", path.display()));
    }
    if args.mode != "commit" {
        log(&format!(
            "capture {market} dry-run — nothing written (--mode commit writes)"
        ));
        return Ok(());
    }
    let report = capture::commit(&args.lake(), market, session, &run)
        .map_err(|e| (3, format!("capture commit: {e}")))?;
    log(&format!(
        "  {} {} generation {} {}",
        report.dataset,
        report.partition,
        report.generation,
        if report.written {
            "written"
        } else {
            "unchanged"
        }
    ));
    Ok(())
}

/// `kr-daily-match` (`stock_analysis::kr_daily_match`, DESK-1101-RUN P1-6(a)): the evening KIS
/// KRX-only daily bars against the next morning's KRX official bars, one line a session; `--mode
/// commit` writes `<state>/kr_daily_match/report.json`. Exit 0 whatever the verdicts (they are the
/// report's), 2 a read that fails, 3 the report not written.
fn kr_daily_match(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::kr_daily_match as m;
    let started = Instant::now();
    let state = args.data_root.join("state");
    let report = m::run(
        &state,
        &args.data_root.join(CANONICAL_LAKE),
        args.as_of_ns.unwrap_or_else(now_ns),
    )
    .map_err(|e| (2, format!("kr-daily-match: {e}")))?;
    log(&format!(
        "kr-daily-match snapshots={} unreadable={} official_unreadable={} sessions={} consecutive_match={}/{} pass={} ({:.2}s)",
        report.snapshots.len(),
        report.snapshots_unreadable.len(),
        report.official_unreadable.len(),
        report.sessions.len(),
        report.consecutive_match,
        report.pass_sessions,
        report.pass,
        started.elapsed().as_secs_f64()
    ));
    for why in report
        .snapshots_unreadable
        .iter()
        .chain(&report.official_unreadable)
    {
        log(&format!("  unreadable {why}"));
    }
    let tally = |t: Option<&m::Tally>| {
        t.map_or_else(
            || "-".to_owned(),
            |t| {
                format!(
                    "compared={} matched={} mismatched={} {:?} official_only={} kis_only={} cover={}",
                    t.compared,
                    t.matched,
                    t.mismatched,
                    t.by_field,
                    t.official_only,
                    t.kis_only,
                    t.cover_ppm
                        .map_or_else(|| "-".to_owned(), |c| format!("{:.1}%", c as f64 / 1e4))
                )
            },
        )
    };
    for s in &report.sessions {
        log(&format!(
            "  {} {:<10} official={} | evening {} | basis {}",
            s.session,
            s.verdict,
            s.official,
            tally(s.evening.as_ref()),
            tally(s.basis.as_ref())
        ));
    }
    if args.mode != "commit" {
        log("kr-daily-match dry-run — nothing written (--mode commit writes)");
        return Ok(());
    }
    let path = m::write_report(&state, &report).map_err(|e| (3, format!("kr-daily-match: {e}")))?;
    log(&format!("kr-daily-match report → {}", path.display()));
    Ok(())
}

/// `ai-measure`: what the AI final selection's verdicts were worth (`stock_analysis::ai_measure`,
/// DESK-1101 §4-9, measurement only) — logged, and committed to the analysis lake with
/// `--mode commit`.
fn ai_measure_market(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::ai_measure;
    let started = Instant::now();
    let market = args.market.as_str();
    if market != "KR" && market != "US" {
        return Err((2, format!("ai-measure: --market KR|US, not {market:?}")));
    }
    let now = now_ns();
    let run = ai_measure::run(
        &args.data_root.join("state"),
        &args.data_root.join(CANONICAL_LAKE),
        market,
        args.as_of_ns.unwrap_or(now),
    )
    .map_err(|e| (2, format!("ai-measure: {e}")))?;
    let head = &run.head;
    log(&format!(
        "ai-measure {market} files={} unreadable={} store={} verdicts={} decided_after_open={} not_reviewed={:?} reviews_unread={} demoted={:?} last_session={} rows={} ({:.2}s)",
        head.sessions.len(),
        head.files_unreadable.len(),
        head.store,
        head.verdicts,
        head.decided_after_open,
        head.not_reviewed,
        head.reviews_unread,
        head.demoted,
        head.last_session.as_deref().unwrap_or("-"),
        run.rows.len(),
        started.elapsed().as_secs_f64()
    ));
    for why in &head.files_unreadable {
        log(&format!("  unreadable {why}"));
    }
    for (month, why) in &head.d1_months_short {
        log(&format!("  d1 month {month} read short — {why}"));
    }
    let summary = ai_measure::summarize(&run.rows);
    let pct = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:+.2}"));
    let rate = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{:.0}%", v * 100.0));
    for h in &summary.horizons {
        let cells: Vec<String> = h
            .groups
            .iter()
            .map(|c| {
                format!(
                    "{} n={} ({}) excess={} stop={}",
                    c.group,
                    c.n,
                    c.sample,
                    pct(c.excess_mean),
                    rate(c.scenario.stop_rate)
                )
            })
            .collect();
        log(&format!(
            "  {}d: {} | FINAL-rest {} | counterfactual n={} stop {} -> {}",
            h.horizon,
            cells.join(" · "),
            pct(h.final_minus_rest),
            h.counterfactual.n,
            rate(h.counterfactual.before.stop_rate),
            rate(h.counterfactual.after.stop_rate)
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({"head": head, "summary": summary});
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&doc).map_err(|e| (3, e.to_string()))?,
        )
        .map_err(|e| (3, format!("{}: {e}", path.display())))?;
        log(&format!("ai-measure {market} json → {}", path.display()));
    }
    if args.mode != "commit" {
        log(&format!(
            "ai-measure {market} dry-run — nothing written (--mode commit writes)"
        ));
        return Ok(());
    }
    let report = ai_measure::commit(&args.lake(), &run, now)
        .map_err(|e| (3, format!("ai-measure commit: {e}")))?;
    log(&format!(
        "  {} {} generation {} {}",
        report.dataset,
        report.partition,
        report.generation,
        if report.written {
            "written"
        } else {
            "unchanged"
        }
    ));
    Ok(())
}

fn tag_edge_market(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::tag_edge;
    let market = args.market.as_str();
    let started = Instant::now();
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let computed_at_ns = now_ns();
    let as_of_ns = args.as_of_ns.unwrap_or(computed_at_ns);
    let run = tag_edge::run_market(
        &canonical,
        &args.runtime_states,
        market,
        as_of_ns,
        computed_at_ns,
    )
    .map_err(|e| (2, format!("tag edge: {e}")))?;
    for source in &run.sources {
        log(&format!(
            "tag-edge {market} runtime {} status={} generation={:?} rows={}{}",
            source.path,
            source.status,
            source.generation,
            source.rows,
            source
                .reason
                .as_ref()
                .map(|r| format!(" — {r}"))
                .unwrap_or_default()
        ));
    }
    let head = run.head();
    log(&format!(
        "tag-edge {market} as-of {} lake last session {} sessions={} tag rows={} outcomes={} unknown={} ({:.2}s)",
        head["as_of_date"].as_str().unwrap_or("?"),
        head["lake_last_session"].as_str().unwrap_or("-"),
        run.sessions,
        head["tag_rows"],
        head["outcomes"],
        head["unknown_reasons"],
        started.elapsed().as_secs_f64()
    ));
    log_sessions(&run.d1_sessions);
    if let Some(reason) = &run.blank_reason {
        log(&format!("tag-edge {market} blank: {reason}"));
    }
    if let Some(edges) = &run.edges {
        log(&format!(
            "tag-edge {market} STRATIFIED: tags={} in FDR family={} significant={}",
            edges.n_tags, edges.n_tags_in_fdr_family, edges.n_significant
        ));
        for row in edges.rows.iter().filter(|r| r.treat_n > 0) {
            log(&format!(
                "  {:<40} {:<16} treat_n={:>4} days={:>3} informative={:>3} edge={} q={} {}",
                row.tag,
                row.family,
                row.treat_n,
                row.n_days,
                row.n_informative,
                row.edge
                    .map_or_else(|| "-".to_string(), |v| format!("{v:.4}")),
                row.q_value
                    .map_or_else(|| "-".to_string(), |v| format!("{v:.4}")),
                if row.significant { "SIGNIFICANT" } else { "" }
            ));
        }
    }
    if let Some(verdict) = &run.verdict {
        log(&format!(
            "tag-edge {market} VERDICT: known={} unknown={} hits={} rate={:?} tags={}",
            verdict.known,
            verdict.unknown,
            verdict.overall_hits,
            verdict.overall_hit_rate,
            verdict.per_tag.len()
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "head": head,
            "verdict": run.verdict,
            "stratified": run.edges,
        });
        std::fs::write(
            path,
            serde_json::to_vec_pretty(&doc).map_err(|e| (3, e.to_string()))?,
        )
        .map_err(|e| (3, format!("{}: {e}", path.display())))?;
        log(&format!("tag-edge {market} json → {}", path.display()));
    }
    let lake = args.lake();
    let reports = tag_edge::commit_run(&lake, &run).map_err(|e| (3, format!("commit: {e}")))?;
    for report in reports {
        log(&format!(
            "  {} {} generation {} {}",
            report.dataset,
            report.partition,
            report.generation,
            if report.written {
                "written"
            } else {
                "unchanged"
            }
        ));
    }
    Ok(())
}

/// MEA-16: every instrument's edge events and the market summaries (display/research only).
fn edge_market(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::edge;
    let market = args.market.as_str();
    let started = Instant::now();
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let months = args.months_given.unwrap_or(usize::MAX);
    let bars = load_d1(&canonical, market, months).map_err(|e| (2, format!("bars: {e}")))?;
    let bar_count: usize = bars.series.values().map(Vec::len).sum();
    let load_s = started.elapsed().as_secs_f64();
    log(&format!(
        "edge {market} bars: months={} rows={} instruments={} kept_bars={} skipped={:?} ({load_s:.2}s)",
        bars.months.len(),
        bars.rows,
        bars.series.len(),
        bar_count,
        bars.skipped_months,
    ));
    log_sessions(&bars.sessions);
    let exclude: std::collections::HashSet<&str> = context_lanes(market, &bars);
    let params = stock_data::edge::events::EdgeParams::default();
    // DAT-13: the back-adjusted view as of now (stock_analysis::price_basis).
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let mut basis = edge::MarketBasis::load(&canonical, market_id, &bars, now_ns())
        .map_err(|e| (2, format!("price basis: {e}")))?;
    if let Some(root) = &args.ledger_root {
        // An isolated ledger (and its symbol master) — the lanes' lineage stays the real lake's.
        basis.ledger = stock_analysis::price_basis::load_ledger(root, market_id)
            .map_err(|e| (2, format!("ledger {}: {e}", root.display())))?;
        log(&format!(
            "  price basis: ledger read from {}",
            root.display()
        ));
    }
    log(&format!(
        "  price basis: ledger rows={} tickers={} unmapped ids={}",
        basis.ledger.row_count(),
        basis.ledger.tickers().len(),
        basis.ledger.unmapped.len()
    ));
    let t = Instant::now();
    let run = edge::run_market_with(market, &bars, &exclude, args.threads, Some(&params), &basis)
        .map_err(|e| (2, e.to_string()))?;
    let events: usize = run.instruments.iter().map(|(_, e)| e.events.len()).sum();
    let mut micros = run.instrument_micros.clone();
    micros.sort_unstable();
    let pct = |p: f64| {
        micros
            .get(((micros.len().saturating_sub(1)) as f64 * p) as usize)
            .copied()
            .unwrap_or(0)
    };
    log(&format!(
        "  events={events} instruments={} skipped={} threads={} ({:.2}s) per-instrument µs p50={} p95={} max={}",
        run.instruments.len(),
        run.skipped.len(),
        args.threads,
        t.elapsed().as_secs_f64(),
        pct(0.5),
        pct(0.95),
        micros.last().copied().unwrap_or(0),
    ));
    for (id, why) in run.skipped.iter().take(5) {
        log(&format!("  skipped {id}: {why}"));
    }
    let t = Instant::now();
    let groups = edge::market_summaries(&run);
    log(&format!(
        "  groups={} ({:.2}s)",
        groups.len(),
        t.elapsed().as_secs_f64()
    ));
    for g in &groups {
        let o = &g.summary.overall;
        log(&format!(
            "    {:<14} {:<4} {:<8} instruments={:>5} events={:>7} n={:>7} hits={:>7} n_eff={:>9.1} rate={} ci=[{}, {}] {} stable={:?}",
            g.kind.code(),
            g.side.code(),
            g.condition.code(),
            g.instruments,
            g.summary.events,
            o.n,
            o.hits,
            o.n_eff.unwrap_or(0.0),
            o.rate.map_or("—".to_string(), |r| format!("{:.3}", r)),
            o.ci_lo.map_or("—".to_string(), |r| format!("{:.3}", r)),
            o.ci_hi.map_or("—".to_string(), |r| format!("{:.3}", r)),
            o.status.code(),
            g.summary.stable,
        ));
    }
    let Some(as_of) = run.as_of_day else {
        return Err((2, "no session in the bars".into()));
    };
    let t = Instant::now();
    let events_batch = edge::events_batch(market, &run).map_err(|e| (2, e.to_string()))?;
    let stats_batch = edge::stats_batch(market, as_of, &groups, &params, now_ns())
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "  batches: events={} stats={} ({:.2}s)",
        events_batch.num_rows(),
        stats_batch.num_rows(),
        t.elapsed().as_secs_f64()
    ));
    let adjusted = stock_analysis::price_basis::lineage_line(&run.price_basis);
    // Only when a split session was resolved: a clean read keeps its lineage.
    let sessions = (!bars.sessions.is_clean()).then(|| {
        format!(
            "edge-input:{}:split={}:migrated_dropped={}:agreeing_dropped={}:later_dropped={}:unknown={}",
            stock_lake::d1_session::D1_SESSION_RULE,
            bars.sessions.split_sessions,
            bars.sessions.migrated_dropped,
            bars.sessions.agreeing_dropped,
            bars.sessions.later_dropped,
            bars.sessions.unknown.len()
        )
    });
    drop(run);
    drop(bars);
    let mut lineage = vec![format!(
        "edge-input:bars:market={market}/tf=D1:months={}",
        if months == usize::MAX {
            "all".to_string()
        } else {
            months.to_string()
        }
    )];
    // Only when a factor moved a bar: a run on an empty ledger keeps its lineage.
    lineage.extend(adjusted);
    lineage.extend(sessions);
    let t = Instant::now();
    let reports = edge::commit_market(&args.lake(), market, events_batch, stats_batch, &lineage)
        .map_err(|e| (3, e.to_string()))?;
    for report in reports {
        log(&format!(
            "  {}/{} generation={} written={} ({:.2}s commit, {:.2}s total)",
            report.dataset,
            report.partition,
            report.generation,
            report.written,
            t.elapsed().as_secs_f64(),
            started.elapsed().as_secs_f64()
        ));
    }
    Ok(())
}

fn show(args: &Args) -> Result<(), (u8, String)> {
    let Some(symbol) = &args.symbol else {
        return Err((1, "--symbol is required".into()));
    };
    let lake = args.lake();
    let snapshot = Snapshot::load(&lake, &args.market)
        .map_err(|e| (2, e.to_string()))?
        .ok_or((2, "no analysis_universe partition".to_string()))?;
    let Some(doc) = snapshot
        .document(symbol)
        .map_err(|e| (2, format!("analysis_universe: {e}")))?
    else {
        return Err((
            2,
            format!("{symbol} not in {} {}", args.market, snapshot.date),
        ));
    };
    let lake_deep = stock_analysis::deep::get(&lake, &args.market, symbol, None)
        .map_err(|e| (2, format!("analysis_deep: {e}")))?;
    let shown = match lake_deep
        .as_ref()
        .map(|row| stock_analysis::deep::parse(&row.document))
    {
        Some(Ok(deep)) => {
            let (merged, report) = merge_deep(&deep, &doc);
            log(&format!(
                "merged with analysis_deep {}: {report:?}",
                lake_deep.as_ref().map_or("", |r| r.analysis_id.as_str())
            ));
            merged
        }
        Some(Err(why)) => return Err((2, format!("analysis_deep document: {why}"))),
        None => doc,
    };
    let out = serde_json::json!({
        "document": shown,
        "metric_evaluations": snapshot.metric_evaluations(symbol),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    Ok(())
}

fn convert_deep(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let lake = args.lake();
    let report = stock_analysis::deep::convert(&args.data_root, &lake, &args.market, now_ns())
        .map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "convert-deep {} files={} bytes={} legacy_rows={} added={} unchanged={} refused={} rows={} ({:.2}s)",
        args.market,
        report.files,
        report.file_bytes,
        report.legacy_rows,
        report.added,
        report.unchanged,
        report.refused.len(),
        report.rows,
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  refused {name}: {why}"));
    }
    Ok(())
}

fn verify_deep(args: &Args) -> Result<(), (u8, String)> {
    let lake = args.lake();
    let report = stock_analysis::deep::verify(&args.data_root, &lake, &args.market)
        .map_err(|e| (2, e.to_string()))?;
    let bytes: u64 = report.files_in_lake.iter().map(|(_, n)| n).sum();
    log(&format!(
        "verify-deep {} rows={} corrupt_rows={} json_in_lake={} ({} bytes) json_not_in_lake={} legacy_rows={} legacy_missing={}",
        args.market,
        report.rows,
        report.corrupt_rows.len(),
        report.files_in_lake.len(),
        bytes,
        report.files_not_in_lake.len(),
        report.legacy_rows,
        report.legacy_missing.len()
    ));
    for path in report.files_not_in_lake.iter().take(20) {
        log(&format!("  not in lake: {}", path.display()));
    }
    for key in report
        .legacy_missing
        .iter()
        .chain(&report.corrupt_rows)
        .take(20)
    {
        log(&format!("  row: {key}"));
    }
    if report.corrupt_rows.is_empty()
        && report.files_not_in_lake.is_empty()
        && report.legacy_missing.is_empty()
    {
        Ok(())
    } else {
        Err((2, "old store not fully in the lake (see above)".into()))
    }
}

fn convert_filings(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::filings::convert(&args.data_root, &args.lake(), &args.market)
        .map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "convert-filings {} documents={} ({} bytes) digests={} ({} bytes) added={} unchanged={} refused={} partitions={} ({:.2}s)",
        args.market,
        report.document_files,
        report.document_bytes,
        report.digest_files,
        report.digest_bytes,
        report.added,
        report.unchanged,
        report.refused.len(),
        report.partitions,
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  refused {name}: {why}"));
    }
    Ok(())
}

fn verify_filings(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::filings::verify(&args.data_root, &args.lake(), &args.market)
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "verify-filings {} documents={} ({} bytes) digests={} ({} bytes) not_in_lake={} partitions={} ({:.2}s)",
        args.market,
        report.document_files,
        report.document_bytes,
        report.digest_files,
        report.digest_bytes,
        report.refused.len(),
        report.partitions,
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  not in lake {name}: {why}"));
    }
    if report.refused.is_empty() {
        Ok(())
    } else {
        Err((2, "old filing files not all in the lake (see above)".into()))
    }
}

fn log_kinds(kinds: &BTreeMap<String, (usize, u64)>) {
    for (kind, (files, bytes)) in kinds {
        log(&format!("  kind={kind} files={files} bytes={bytes}"));
    }
}

fn convert_cache(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::provider_cache::convert(&args.data_root, &args.lake())
        .map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "convert-cache files={} bytes={} added={} replaced={} unchanged={} refused={} partitions={} ({:.2}s)",
        report.files,
        report.bytes,
        report.added,
        report.replaced,
        report.unchanged,
        report.refused.len(),
        report.partitions,
        started.elapsed().as_secs_f64()
    ));
    log_kinds(&report.kinds);
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  refused {name}: {why}"));
    }
    Ok(())
}

fn verify_cache(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::provider_cache::verify(&args.data_root, &args.lake())
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "verify-cache files={} bytes={} not_in_lake={} partitions={} ({:.2}s)",
        report.files,
        report.bytes,
        report.refused.len(),
        report.partitions,
        started.elapsed().as_secs_f64()
    ));
    log_kinds(&report.kinds);
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  not in lake {name}: {why}"));
    }
    if report.refused.is_empty() {
        Ok(())
    } else {
        Err((2, "old cache files not all in the lake (see above)".into()))
    }
}

fn convert_charts(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::charts::convert(&args.data_root, &args.lake())
        .map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "convert-charts revisions={} ({} bytes) latest={} ({} bytes) added={} unchanged={} pointers={} refused={} ({:.2}s)",
        report.revision_files,
        report.revision_bytes,
        report.latest_files,
        report.latest_bytes,
        report.added,
        report.unchanged,
        report.pointers,
        report.refused.len(),
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  refused {name}: {why}"));
    }
    Ok(())
}

fn verify_charts(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report = stock_analysis::charts::verify(&args.data_root, &args.lake())
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "verify-charts revisions={} ({} bytes) latest={} ({} bytes) not_in_lake={} ({:.2}s)",
        report.revision_files,
        report.revision_bytes,
        report.latest_files,
        report.latest_bytes,
        report.refused.len(),
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  not in lake {name}: {why}"));
    }
    if report.refused.is_empty() {
        Ok(())
    } else {
        Err((2, "old chart files not all in the lake (see above)".into()))
    }
}

fn convert_scores(args: &Args) -> Result<(), (u8, String)> {
    let started = Instant::now();
    let report =
        stock_analysis::scores::convert(&args.data_root, &args.lake(), &args.market, now_ns())
            .map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "convert-scores {} files={} bytes={} added={} replaced={} unchanged={} refused={} ({:.2}s)",
        args.market,
        report.files,
        report.bytes,
        report.added,
        report.replaced,
        report.unchanged,
        report.refused.len(),
        started.elapsed().as_secs_f64()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  refused {name}: {why}"));
    }
    Ok(())
}

fn verify_scores(args: &Args) -> Result<(), (u8, String)> {
    let report = stock_analysis::scores::verify(&args.data_root, &args.lake(), &args.market)
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "verify-scores {} files={} bytes={} not_in_lake={}",
        args.market,
        report.files,
        report.bytes,
        report.refused.len()
    ));
    for (name, why) in report.refused.iter().take(20) {
        log(&format!("  not in lake {name}: {why}"));
    }
    if report.refused.is_empty() {
        Ok(())
    } else {
        Err((2, "old score files not all in the lake (see above)".into()))
    }
}

fn stats(args: &Args) -> Result<(), (u8, String)> {
    use arrow::array::Array;
    let lake = args.lake();
    let partition = stock_analysis::read::latest_date(
        &lake,
        stock_lake::analysis_schema::ANALYSIS_UNIVERSE_DATASET,
        &args.market,
    )
    .map_err(|e| (2, e.to_string()))?
    .ok_or((2, "no analysis_universe partition".to_string()))?;
    let (_, batches) = stock_analysis::ingest::read_committed(
        &lake,
        stock_lake::analysis_schema::ANALYSIS_UNIVERSE_DATASET,
        &format!("market={}/date={}", args.market, partition.0),
    )
    .map_err(|e| (2, e.to_string()))?
    .ok_or((2, "not committed".to_string()))?;
    let rows: usize = batches
        .iter()
        .map(arrow::array::RecordBatch::num_rows)
        .sum();
    println!("date={} rows={rows}", partition.0);
    if let Some(first) = batches.first() {
        for (i, field) in first.schema().fields().iter().enumerate() {
            let filled: usize = batches
                .iter()
                .map(|b| b.column(i).len() - b.column(i).null_count())
                .sum();
            println!(
                "{:<32} {:>6} / {rows} ({:.1}%)",
                field.name(),
                filled,
                filled as f64 * 100.0 / rows.max(1) as f64
            );
        }
    }
    Ok(())
}

fn families_of(
    text: Option<&str>,
) -> Result<stock_analysis::screen_inputs::Families, (u8, String)> {
    use stock_analysis::screen_inputs::Families;
    let Some(text) = text else {
        return Ok(Families {
            fund: true,
            flow: true,
            short: true,
            select: true,
            junk: true,
            story: true,
        });
    };
    let mut f = Families {
        fund: false,
        flow: false,
        short: false,
        select: false,
        junk: false,
        story: false,
    };
    for part in text.split(',') {
        match part.trim() {
            "fund" => f.fund = true,
            "flow" => f.flow = true,
            "short" => f.short = true,
            "select" => f.select = true,
            "junk" => f.junk = true,
            "story" => f.story = true,
            other => {
                return Err((
                    1,
                    format!(
                        "--families: unknown family {other:?} (fund, flow, short, select, junk, story)"
                    ),
                ));
            }
        }
    }
    Ok(f)
}

fn screen_inputs(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::screen_inputs::{self as si, Clock, Roots};
    let started = Instant::now();
    let market = args.market.as_str();
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let as_of = match &args.as_of {
        Some(text) => Some(stock_analysis::time::parse_date(text).map_err(|e| (1, e.to_string()))?),
        None => None,
    };
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let clock = Clock::new(market, as_of, now).map_err(|e| (1, e.to_string()))?;
    let families = families_of(args.families.as_deref())?;
    let roots = Roots {
        analysis: args.lake(),
        canonical: args.data_root.join(CANONICAL_LAKE),
        features: args.data_root.join("lake").join("features"),
        state: args.data_root.join("state"),
        theme_table: args
            .data_root
            .join("..")
            .join(stock_analysis::theme_baskets::THEME_CONFIG),
    };
    let resolve = stock_analysis::adjust_check::master_lookup(
        &roots.canonical,
        market_id,
        &args.symbol_provider,
    )
    .map_err(|e| (2, e.to_string()))?;
    let dry_run = args.mode != "commit";
    let report = si::run(market, &roots, clock, families, &resolve, dry_run).map_err(|e| {
        let code = if matches!(e, stock_analysis::AnalysisError::Lake(_)) {
            3
        } else {
            2
        };
        (code, e.to_string())
    })?;
    log(&format!(
        "screen-inputs {market} as_of={} cutoff_ns={} mode={} rule={}",
        date_label(clock.as_of),
        clock.cutoff_ns,
        args.mode,
        si::SCREEN_INPUTS_RULE
    ));
    for note in &report.notes {
        log(&format!("  {note}"));
    }
    for (feature, (present, absent)) in &report.decided {
        log(&format!(
            "  {feature:<36} present={present} absent={absent}"
        ));
    }
    for (feature, reasons) in &report.unknown {
        log(&format!("  {feature:<36} unknown={reasons:?}"));
    }
    log(&format!(
        "  unresolved source tickers={}",
        report.unresolved.len()
    ));
    for w in &report.writes {
        log(&format!(
            "  {} offered={} added={} reobserved={} conflicts={} generation={:?}",
            w.partition, w.offered, w.added, w.reobserved, w.conflicts, w.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let decided: serde_json::Map<String, serde_json::Value> = report
            .decided
            .iter()
            .map(|(k, (p, a))| (k.clone(), serde_json::json!({"present": p, "absent": a})))
            .collect();
        let writes: Vec<serde_json::Value> = report
            .writes
            .iter()
            .map(|w| {
                serde_json::json!({
                    "partition": w.partition, "offered": w.offered, "added": w.added,
                    "reobserved": w.reobserved, "conflicts": w.conflicts,
                    "generation": w.generation,
                })
            })
            .collect();
        let doc = serde_json::json!({
            "schema": "screen_inputs_report.v1",
            "rule": si::SCREEN_INPUTS_RULE,
            "market": market,
            "as_of": date_label(clock.as_of),
            "cutoff_ns": clock.cutoff_ns,
            "mode": args.mode,
            "decided": decided,
            "unknown": report.unknown,
            "unresolved": report.unresolved,
            "notes": report.notes,
            "writes": writes,
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `grade-inputs` (module doc; `stock_analysis::grade_inputs`): the names that need a stock grade,
/// each grade item known or why not and the producer that reads it for that name — the plan
/// document (`--json`), one symbols file per producer (`--out`); with `--before`, the plan's names
/// judged again after the fetch and their grade records put into the market-day record file. One
/// JSON summary line on stdout. Nothing in the lakes is written.
fn grade_inputs(args: &Args) -> Result<(), (u8, String)> {
    use std::collections::{BTreeMap, BTreeSet};
    use stock_analysis::grade_inputs::{self as gi, Fetch};
    use stock_analysis::screen_inputs::{Clock, Roots};
    let started = Instant::now();
    let market = args.market.as_str();
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let clock = Clock::new(market, None, now).map_err(|e| (1, e.to_string()))?;
    let mut header = serde_json::Map::new();
    let read_json = |path: &PathBuf| -> Result<serde_json::Value, (u8, String)> {
        let bytes = std::fs::read(path).map_err(|e| (1, format!("{}: {e}", path.display())))?;
        serde_json::from_slice(&bytes).map_err(|e| (1, format!("{}: {e}", path.display())))
    };
    let source_of = |text: &str| -> Option<&'static str> {
        [gi::CANDIDATE_DAY, gi::HELD, gi::REQUESTED]
            .into_iter()
            .find(|known| *known == text)
    };
    let mut before = None;
    let names: BTreeMap<String, BTreeSet<&'static str>> = match (
        &args.before,
        &args.symbols_file,
        args.runtime_states.is_empty(),
    ) {
        (Some(path), None, true) => {
            let doc = read_json(path)?;
            header.insert("names_from".into(), "BEFORE".into());
            let names = doc["names"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|name| {
                    let symbol = name["symbol"].as_str()?.to_owned();
                    let sources = name["sources"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.as_str().and_then(source_of))
                        .collect();
                    Some((symbol, sources))
                })
                .collect();
            before = Some(gi::asked_of(&doc));
            names
        }
        (None, Some(path), true) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| (1, format!("{}: {e}", path.display())))?;
            header.insert("names_from".into(), "SYMBOLS_FILE".into());
            text.lines()
                .map(|line| line.trim().trim_start_matches('\u{feff}'))
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(|line| {
                    (
                        stock_analysis::capture::ticker_of(line),
                        BTreeSet::from([gi::REQUESTED]),
                    )
                })
                .collect()
        }
        (None, None, false) => {
            let read = gi::runtime_names(&args.runtime_states, market).map_err(|e| (2, e))?;
            header.insert("names_from".into(), "RUNTIME".into());
            header.insert("candidate_session".into(), serde_json::json!(read.session));
            header.insert("runtime_status".into(), serde_json::json!(read.status));
            read.names
        }
        _ => {
            return Err((
                1,
                "grade-inputs: one of --before, --symbols-file or --runtime-state".to_owned(),
            ));
        }
    };
    let roots = Roots {
        analysis: args.lake(),
        canonical: args.data_root.join(CANONICAL_LAKE),
        features: args.data_root.join("lake").join("features"),
        state: args.data_root.join("state"),
        theme_table: args
            .data_root
            .join("..")
            .join(stock_analysis::theme_baskets::THEME_CONFIG),
    };
    let resolve = stock_analysis::adjust_check::master_lookup(
        &roots.canonical,
        market_id,
        &args.symbol_provider,
    )
    .map_err(|e| (2, e.to_string()))?;
    let lake_code = |e: stock_analysis::AnalysisError| {
        let code = if matches!(e, stock_analysis::AnalysisError::Lake(_)) {
            3
        } else {
            2
        };
        (code, e.to_string())
    };
    let plan = gi::plan(market, &roots, clock, &names, &resolve).map_err(lake_code)?;
    let lists = plan.fetch_lists();
    if let Some(dir) = &args.out {
        std::fs::create_dir_all(dir).map_err(|e| (2, format!("{}: {e}", dir.display())))?;
        for fetch in Fetch::ALL {
            let path = dir.join(format!("{}.txt", fetch.code()));
            let mut text = String::new();
            for symbol in lists.get(&fetch).into_iter().flatten() {
                text.push_str(symbol);
                text.push('\n');
            }
            std::fs::write(&path, text).map_err(|e| (2, format!("{}: {e}", path.display())))?;
        }
    }
    let mut written = None;
    if let Some(asked) = &before {
        let outcomes: BTreeMap<String, String> = match &args.outcomes {
            Some(path) => read_json(path)?
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(code, word)| Some((code.clone(), word.as_str()?.to_owned())))
                .collect(),
            None => BTreeMap::new(),
        };
        let trigger = args.trigger.as_deref().unwrap_or("batch");
        let records = plan.records(Some(asked), &outcomes, trigger);
        let day = gi::market_day(market_id, clock.cutoff_ns).map_err(lake_code)?;
        let path = gi::records_path(&roots.state, market_id, &day);
        let bytes = gi::write_records(&path, market_id, &day, records).map_err(lake_code)?;
        header.insert("records_file".into(), path.display().to_string().into());
        header.insert("records_bytes".into(), bytes.into());
        written = Some((path, bytes));
    }
    let doc = plan.to_json(&serde_json::Value::Object(header));
    if let Some(path) = &args.json_out {
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    let counts: serde_json::Map<String, serde_json::Value> = lists
        .iter()
        .map(|(fetch, symbols)| (fetch.code().to_owned(), symbols.len().into()))
        .collect();
    let graded = plan.names.iter().filter(|n| n.grade.is_ok()).count();
    println!(
        "{}",
        serde_json::json!({
            "producer": "grade-inputs", "market": market, "names": plan.names.len(),
            "graded": graded, "fetch": counts,
            "records_file": written.as_ref().map(|(path, _)| path.display().to_string()),
            "records_bytes": written.as_ref().map(|(_, bytes)| *bytes),
        })
    );
    log(&format!(
        "grade-inputs {market} names={} graded={graded} fetch={counts:?} records={:?} ({:.2}s)",
        plan.names.len(),
        written.as_ref().map(|(_, bytes)| *bytes),
        started.elapsed().as_secs_f64()
    ));
    Ok(())
}

/// The US core screen (`stock_analysis::us_core_screen`): the latest completed session's
/// `core_screen.v1` into the analysis lake, then the forward ledger registered and settled.
fn core_screen_us(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::us_core_screen::{ScreenOptions, ScreenPaths, run};
    if args.market != "US" {
        return Err((
            1,
            "core-screen is US only: the KR screen is scripts/run_core_screen.py".to_string(),
        ));
    }
    let mut paths = ScreenPaths::under(&args.data_root);
    paths.analysis_lake = args.lake();
    let options = ScreenOptions {
        top_n: args.top_n,
        print_top: args.print_top,
        skip_forward: args.skip_forward,
    };
    let started = Instant::now();
    let outcome = run(&paths, &options, now_ns(), &mut log)
        .map_err(|e| (e.exit_code(), e.message().to_string()))?;
    log(&format!(
        "  core_screen {} {} rows={} sha256={} unchanged={} ({:.2}s)",
        outcome.put.market,
        outcome.put.trading_date,
        outcome.put.rows,
        outcome.put.document_sha256,
        outcome.put.unchanged,
        started.elapsed().as_secs_f64()
    ));
    Ok(())
}

fn macro_window(args: &Args) -> Result<(), (u8, String)> {
    use stock_data::macro_window::MacroWindow;
    let market = stock_domain::market::MarketId::from_code(&args.market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    // The UTC year of `now`, ±1 (a schedule row is filed by its receipt year).
    let year = chrono::DateTime::from_timestamp(now.div_euclid(1_000_000_000), 0)
        .map_or(1970, |t| chrono::Datelike::year(&t));
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let features = args.data_root.join("lake").join("features");
    let (state, rows, writes) = stock_analysis::macro_window_feature::run(
        market,
        &canonical,
        &features,
        now,
        &[year - 1, year, year + 1],
        args.mode != "commit",
    )
    .map_err(|e| (2, e.to_string()))?;
    let detail = match &state {
        MacroWindow::Active { windows } => windows
            .iter()
            .map(|w| format!("{}:{}", w.event_kind.code(), w.window_kind.code()))
            .collect::<Vec<_>>()
            .join(","),
        MacroWindow::Inactive => String::new(),
        MacroWindow::NotReady { uncovered, stale } => format!(
            "stale={stale} uncovered={}",
            uncovered
                .iter()
                .map(|k| k.code())
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    log(&format!(
        "macro-window {} now_ns={now} schedule_rows={rows} state={} {detail} mode={}",
        market.code(),
        state.code(),
        args.mode
    ));
    for w in &writes {
        log(&format!(
            "  {} added={} generation={:?}",
            w.partition, w.added, w.generation
        ));
    }
    Ok(())
}

/// `consensus` (module doc): the analysts' consensus of the kept responses (`consensus.v1`).
fn consensus(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::consensus;
    if args.market != "US" && args.market != "KR" {
        return Err((1, format!("consensus --market {}: KR or US", args.market)));
    }
    let started = Instant::now();
    let lake = args.lake();
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run = if args.market == "US" {
        consensus::produce_us(&canonical, &lake, now, commit)
    } else {
        let features = args.data_root.join("lake").join("features");
        consensus::produce_kr(&canonical, &features, &lake, now, commit)
    }
    .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "consensus {} as_of_ns={now} mode={} rule={}",
        args.market,
        args.mode,
        consensus::RULE_VERSION
    ));
    log(&format!(
        "  responses={} unresolved={} unreadable={} refused_periods={} instruments={} rows={}",
        run.responses,
        run.unresolved,
        run.unreadable,
        run.refused_periods,
        run.instruments,
        run.rows
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": args.market,
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": consensus::RULE_VERSION,
            "responses": run.responses,
            "unresolved": run.unresolved,
            "unreadable": run.unreadable,
            "refused_periods": run.refused_periods,
            "instruments": run.instruments,
            "rows": run.rows,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `dilution` (module doc): the kept decisions and exchange filings -> `dilution.v1`.
fn dilution(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::dilution;
    if args.market != "KR" {
        return Err((1, format!("dilution --market {}: KR", args.market)));
    }
    let started = Instant::now();
    let lake = args.lake();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run = dilution::produce(&lake, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "dilution KR as_of_ns={now} mode={} rule={}",
        args.mode,
        dilution::RULE_VERSION
    ));
    log(&format!(
        "  decisions={} documents={} unmapped={} not_read={:?} instruments={} rows={}",
        run.decisions, run.documents, run.unmapped, run.not_read, run.instruments, run.rows
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "KR",
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": dilution::RULE_VERSION,
            "decisions": run.decisions,
            "documents": run.documents,
            "unmapped": run.unmapped,
            "not_read": run.not_read,
            "instruments": run.instruments,
            "rows": run.rows,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `ownership` (module doc): the kept ownership filings -> `ownership.v1`.
fn ownership(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::ownership;
    if args.market != "US" && args.market != "KR" {
        return Err((1, format!("ownership --market {}: KR or US", args.market)));
    }
    let started = Instant::now();
    let lake = args.lake();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run =
        ownership::produce(&args.market, &lake, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "ownership {} as_of_ns={now} mode={} rule={}",
        args.market,
        args.mode,
        ownership::RULE_VERSION
    ));
    log(&format!(
        "  entries={} unmapped={} unreadable={:?} derivative_only={} instruments={} rows={}",
        run.entries, run.unmapped, run.unreadable, run.derivative_only, run.instruments, run.rows
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": args.market,
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": ownership::RULE_VERSION,
            "entries": run.entries,
            "unmapped": run.unmapped,
            "unreadable": run.unreadable,
            "derivative_only": run.derivative_only,
            "instruments": run.instruments,
            "rows": run.rows,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `relations --market KR` (module doc): the kept 사업보고서 sections -> canonical `relations.v1`.
/// `relations --market US` (module doc): the kept 10-K concentration facts -> canonical
/// `relations.v1`.
fn relations_us(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::customers_us;
    let started = Instant::now();
    let lake = args.lake();
    let canonical = args
        .ledger_root
        .clone()
        .unwrap_or_else(|| args.data_root.join(CANONICAL_LAKE));
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run =
        customers_us::produce(&lake, &canonical, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "relations US as_of_ns={now} mode={} rule={}",
        args.mode,
        customers_us::PARSER_REVISION
    ));
    log(&format!(
        "  documents={} without_facts={} unmapped={} edges={} skipped={:?}",
        run.documents, run.without_facts, run.unmapped, run.edges, run.skipped
    ));
    for write in &run.writes {
        log(&format!(
            "  {} offered={} added={} revised={} held={} generation={}",
            write.partition,
            write.offered,
            write.added,
            write.revised,
            write.held,
            write.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "US",
            "as_of_ns": now,
            "mode": args.mode,
            "parser_revision": customers_us::PARSER_REVISION,
            "documents": run.documents,
            "without_facts": run.without_facts,
            "unmapped": run.unmapped,
            "edges": run.edges,
            "skipped": run.skipped,
            "writes": run.writes.iter().map(|w| serde_json::json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "revised": w.revised, "held": w.held, "generation": w.generation,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `relations` (module doc): the kept business tables (KR) or 10-K concentration facts (US) ->
/// canonical `relations.v1`.
fn relations(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::relations_kr;
    match args.market.as_str() {
        "KR" => {}
        "US" => return relations_us(args),
        other => return Err((1, format!("relations --market {other}: KR or US"))),
    }
    let started = Instant::now();
    let lake = args.lake();
    let canonical = args
        .ledger_root
        .clone()
        .unwrap_or_else(|| args.data_root.join(CANONICAL_LAKE));
    let commit = args.mode == "commit";
    let run = relations_kr::produce(&lake, &canonical, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "relations KR mode={} rule={}",
        args.mode,
        relations_kr::PARSER_REVISION
    ));
    log(&format!(
        "  documents={} unreadable={:?} filers_unresolved={} unrecognized={} skipped_columns={} \
         own={} statuses={:?}",
        run.documents,
        run.unreadable,
        run.filers_unresolved,
        run.unrecognized,
        run.skipped_columns,
        run.own,
        run.statuses
    ));
    for write in &run.writes {
        log(&format!(
            "  {} offered={} added={} revised={} held={} generation={}",
            write.partition,
            write.offered,
            write.added,
            write.revised,
            write.held,
            write.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "KR",
            "mode": args.mode,
            "parser_revision": relations_kr::PARSER_REVISION,
            "documents": run.documents,
            "unreadable": run.unreadable,
            "filers_unresolved": run.filers_unresolved,
            "unrecognized": run.unrecognized,
            "skipped_columns": run.skipped_columns,
            "own": run.own,
            "statuses": run.statuses,
            "writes": run.writes.iter().map(|w| serde_json::json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "revised": w.revised, "held": w.held, "generation": w.generation,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `segments --market US` (module doc): the kept 10-K segment facts -> canonical `segments.v1`.
fn segments_us(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::segments_us;
    let started = Instant::now();
    let lake = args.lake();
    let canonical = args
        .ledger_root
        .clone()
        .unwrap_or_else(|| args.data_root.join(CANONICAL_LAKE));
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run =
        segments_us::produce(&lake, &canonical, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "segments US as_of_ns={now} mode={} rule={}",
        args.mode,
        segments_us::PARSER_REVISION
    ));
    log(&format!(
        "  documents={} without_facts={} unmapped={} figures={} skipped={:?}",
        run.documents, run.without_facts, run.unmapped, run.figures, run.skipped
    ));
    for write in &run.writes {
        log(&format!(
            "  {} offered={} added={} revised={} held={} older={} generation={}",
            write.partition,
            write.offered,
            write.added,
            write.revised,
            write.held,
            write.older,
            write.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "US",
            "as_of_ns": now,
            "mode": args.mode,
            "parser_revision": segments_us::PARSER_REVISION,
            "documents": run.documents,
            "without_facts": run.without_facts,
            "unmapped": run.unmapped,
            "figures": run.figures,
            "skipped": run.skipped,
            "writes": run.writes.iter().map(|w| serde_json::json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "revised": w.revised, "held": w.held, "older": w.older, "generation": w.generation,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `segments` (module doc): the kept tagged segment tables (KR) or 10-K facts (US) -> canonical
/// `segments.v1`.
fn segments(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::segments_kr;
    match args.market.as_str() {
        "KR" => {}
        "US" => return segments_us(args),
        other => return Err((1, format!("segments --market {other}: KR or US"))),
    }
    let started = Instant::now();
    let lake = args.lake();
    let canonical = args
        .ledger_root
        .clone()
        .unwrap_or_else(|| args.data_root.join(CANONICAL_LAKE));
    let commit = args.mode == "commit";
    let run = segments_kr::produce(&lake, &canonical, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "segments KR mode={} rule={}",
        args.mode,
        segments_kr::PARSER_REVISION
    ));
    log(&format!(
        "  documents={} unreadable={:?} untagged={} filers_unresolved={} figures={} skipped={:?}",
        run.documents,
        run.unreadable,
        run.untagged,
        run.filers_unresolved,
        run.figures,
        run.skipped
    ));
    for write in &run.writes {
        log(&format!(
            "  {} offered={} added={} revised={} held={} older={} generation={}",
            write.partition,
            write.offered,
            write.added,
            write.revised,
            write.held,
            write.older,
            write.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "KR",
            "mode": args.mode,
            "parser_revision": segments_kr::PARSER_REVISION,
            "documents": run.documents,
            "unreadable": run.unreadable,
            "untagged": run.untagged,
            "filers_unresolved": run.filers_unresolved,
            "figures": run.figures,
            "skipped": run.skipped,
            "writes": run.writes.iter().map(|w| serde_json::json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "revised": w.revised, "held": w.held, "older": w.older, "generation": w.generation,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `risk-factors` (module doc): the kept filing sections -> `risk_factors.v1`.
fn risk_factors(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::risk_factors;
    if args.market != "US" && args.market != "KR" {
        return Err((
            1,
            format!("risk-factors --market {}: KR or US", args.market),
        ));
    }
    let started = Instant::now();
    let lake = args.lake();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run =
        risk_factors::produce(&args.market, &lake, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "risk-factors {} as_of_ns={now} mode={} rule={}",
        args.market,
        args.mode,
        risk_factors::RULE_VERSION
    ));
    log(&format!(
        "  entries={} unmapped={} unreadable={:?} statements={} instruments={} rows={}",
        run.entries, run.unmapped, run.unreadable, run.statements, run.instruments, run.rows
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": args.market,
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": risk_factors::RULE_VERSION,
            "entries": run.entries,
            "unmapped": run.unmapped,
            "unreadable": run.unreadable,
            "statements": run.statements,
            "instruments": run.instruments,
            "rows": run.rows,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `statements --market US`: the SEC facts the lake keeps (`sec_facts.v1`), one bucket at a time.
fn statements_us(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::statements::us;
    let started = Instant::now();
    let lake = args.lake();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run = us::produce(&lake, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "statements US as_of_ns={now} mode={} rule={}",
        args.mode,
        us::RULE_VERSION
    ));
    log(&format!(
        "  buckets={} instruments={} without_year_end={} skipped={:?}",
        run.buckets, run.instruments, run.without_year_end, run.skipped
    ));
    log(&format!(
        "  rows={} derived={} equal_revisions={} receipt_conflicts={} unpaired={:?}",
        run.rows,
        run.series.derived,
        run.series.equal_revisions,
        run.series.receipt_conflicts,
        run.series.unpaired
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "US",
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": us::RULE_VERSION,
            "buckets": run.buckets,
            "instruments": run.instruments,
            "without_year_end": run.without_year_end,
            "skipped": run.skipped,
            "rows": run.rows,
            "rows_by_line": run.rows_by_line,
            "derived": run.series.derived,
            "equal_revisions": run.series.equal_revisions,
            "receipt_conflicts": run.series.receipt_conflicts,
            "unpaired": run.series.unpaired,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// RPT-N1: the full statements (`stock_analysis::statements`) of the market as of `--as-of-ns`
/// (KR: the instruments' corp codes and fiscal months of that day; US: [`statements_us`]), committed with `--mode commit`.
fn statements(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::statements::kr;
    if args.market == "US" {
        return statements_us(args);
    }
    if args.market != "KR" {
        return Err((1, format!("statements --market {}: KR or US", args.market)));
    }
    let started = Instant::now();
    let lake = args.lake();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let commit = args.mode == "commit";
    let run = kr::produce(&lake, now, commit).map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "statements KR as_of_ns={now} mode={} rule={}",
        args.mode,
        kr::RULE_VERSION
    ));
    log(&format!(
        "  reports read={} no_data={} unreadable={:?}",
        run.reports, run.no_data, run.unreadable
    ));
    log(&format!(
        "  filers={} without_instrument={} mixed_currency={} instruments={} without_fiscal_month={}",
        run.filers,
        run.filers_without_instrument,
        run.filers_mixed_currency,
        run.instruments,
        run.instruments_without_fiscal_month
    ));
    log(&format!(
        "  rows={} derived={} equal_revisions={} receipt_conflicts={} unpaired={:?} ambiguous={:?}",
        run.rows,
        run.series.derived,
        run.series.equal_revisions,
        run.series.receipt_conflicts,
        run.series.unpaired,
        run.ambiguous
    ));
    log(&format!(
        "  commits={} written={}",
        run.commits.len(),
        run.commits.iter().filter(|c| c.written).count()
    ));
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "market": "KR",
            "as_of_ns": now,
            "mode": args.mode,
            "rule_version": kr::RULE_VERSION,
            "reports": run.reports,
            "no_data": run.no_data,
            "unreadable": run.unreadable,
            "filers": run.filers,
            "filers_without_instrument": run.filers_without_instrument,
            "filers_mixed_currency": run.filers_mixed_currency,
            "instruments": run.instruments,
            "instruments_without_fiscal_month": run.instruments_without_fiscal_month,
            "rows": run.rows,
            "rows_by_line": run.rows_by_line,
            "derived": run.series.derived,
            "equal_revisions": run.series.equal_revisions,
            "receipt_conflicts": run.series.receipt_conflicts,
            "unpaired": run.series.unpaired,
            "ambiguous": run.ambiguous,
            "commits": run.commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// [R] measurement of the expanded discovery screens (`stock_analysis::scan_setups`): read-only,
/// rows to the `--out` Parquet file, counts to the log.
fn scan_setups_market(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::{edge, scan_setups};
    let market = args.market.as_str();
    let out = args
        .out
        .clone()
        .ok_or_else(|| (1, "scan-setups needs --out <file.parquet>".to_string()))?;
    let started = Instant::now();
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let months = args.months_given.unwrap_or(18);
    let mut bars = load_d1(&canonical, market, months).map_err(|e| (2, format!("bars: {e}")))?;
    // The kernels' daily volume = the regular session (owner decision 2026-10-12): KR bars from
    // 2026-09-14 on take their regular_session_values day; a day without one is not judged.
    let regular = apply_regular_volume(&mut bars, &canonical, market)
        .map_err(|e| (2, format!("regular volume: {e}")))?;
    log(&format!("regular volume: {regular:?}"));
    log(&format!(
        "scan-setups {market} bars: months={} rows={} instruments={} skipped={:?} ({:.2}s)",
        bars.months.len(),
        bars.rows,
        bars.series.len(),
        bars.skipped_months,
        started.elapsed().as_secs_f64()
    ));
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let basis = edge::MarketBasis::load(&canonical, market_id, &bars, now_ns())
        .map_err(|e| (2, format!("price basis: {e}")))?;
    let allow = match &args.allow_file {
        None => None,
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| (2, format!("{}: {e}", path.display())))?;
            let doc: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| (2, format!("{}: {e}", path.display())))?;
            let set: std::collections::HashSet<String> = doc["symbols"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s["symbol"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            log(&format!(
                "  allow list: {} symbols from {}",
                set.len(),
                path.display()
            ));
            Some(set)
        }
    };
    // Design §4: KR 50억 (sensitivity 10억 · 20억), US $10M (sensitivity $1M · $5M).
    let primary_floor = args.min_turnover.unwrap_or(if market == "KR" {
        5_000_000_000.0
    } else {
        10_000_000.0
    });
    let mut floors = args.floors.clone().unwrap_or_else(|| {
        if market == "KR" {
            vec![1_000_000_000.0, 2_000_000_000.0]
        } else {
            vec![1_000_000.0, 5_000_000.0]
        }
    });
    if !floors.contains(&primary_floor) {
        floors.push(primary_floor);
    }
    floors.sort_by(f64::total_cmp);
    let params = scan_setups::ScanParams {
        offsets: args.offsets.clone(),
        horizon: args.horizon,
        floors,
        primary_floor,
        min_price: args.min_price,
        allow,
        exclude: context_lanes(market, &bars)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        floor_basis: scan_setups::FloorBasis::Proxy,
        feeds: None,
    };
    let t = Instant::now();
    let run = scan_setups::run(market, &bars, &basis, &params, args.threads)
        .map_err(|e| (2, e.to_string()))?;
    log(&format!(
        "  rows={} members={} floors={:?} primary={} min_price={} threads={} ({:.2}s)",
        run.rows.len(),
        run.members.len(),
        run.floors,
        run.primary_floor,
        params.min_price,
        args.threads,
        t.elapsed().as_secs_f64()
    ));
    for line in scan_setups::summary(&run) {
        log(&line);
    }
    scan_setups::write_parquet(&run, &out).map_err(|e| (3, e.to_string()))?;
    let members_out = out.with_extension("members.parquet");
    scan_setups::write_members_parquet(&run, &members_out).map_err(|e| (3, e.to_string()))?;
    log(&format!(
        "  rows → {} · members → {}",
        out.display(),
        members_out.display()
    ));
    Ok(())
}

/// `setup-facts`: today's `scan-setups` judgement published as features set `scan_setup`
/// (`plan/impl/IMP-50-DATA.md` §19). The latest session only, the design's primary floor only.
fn setup_facts(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::{edge, scan_setups, setup_facts as sf};
    let market = args.market.as_str();
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let started = Instant::now();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let canonical = args.data_root.join(CANONICAL_LAKE);
    let mut bars = load_d1(&canonical, market, args.months_given.unwrap_or(18))
        .map_err(|e| (2, format!("bars: {e}")))?;
    // The kernels' daily volume = the regular session (owner decision 2026-10-12): KR bars from
    // 2026-09-14 on take their regular_session_values day; a day without one is not judged.
    let regular = apply_regular_volume(&mut bars, &canonical, market)
        .map_err(|e| (2, format!("regular volume: {e}")))?;
    log(&format!("regular volume: {regular:?}"));
    let basis = edge::MarketBasis::load(&canonical, market_id, &bars, now)
        .map_err(|e| (2, format!("price basis: {e}")))?;
    // The floor compares the mean official traded value (SB-70, the runner's §2 rule): the bars'
    // own statements, else the values observed beside them (`daily_values.v1`) knowable at `now`.
    let mut values = stock_lake::daily_values::DailyValueBook::from_lake(Some(canonical.clone()));
    let value_partitions = values
        .refresh(&[market_id])
        .map_err(|e| (2, format!("daily values: {e}")))?;
    log(&format!("daily values: {value_partitions:?}"));
    // Owner decision ③ (2026-10-06): KR ₩1bn · US $10m (`setup_facts::facts_floor`).
    let floor = args.min_turnover.unwrap_or(sf::facts_floor(market_id));
    // FLOW-1018 §1-5: F4's adverse filings as of the run (KR the DART list, US the SEC filings
    // list); the quality gate is the first filter's (T1.1), not stated yet.
    let clock = stock_analysis::screen_inputs::Clock::new(market, None, now)
        .map_err(|e| (2, format!("clock: {e}")))?;
    let feeds = scan_setups::adverse_feeds(
        &args.data_root.join("lake").join("analysis"),
        market_id,
        bars.series.keys().map(String::as_str),
        clock,
    )
    .map_err(|e| (2, format!("adverse feeds: {e}")))?;
    log(&format!(
        "adverse feeds: instruments {} · covered {} · with a reduce filing {}",
        feeds.adverse.len(),
        feeds.adverse_since.len(),
        feeds
            .adverse
            .values()
            .filter(|days| !days.is_empty())
            .count()
    ));
    let params = scan_setups::ScanParams {
        offsets: vec![0],
        horizon: 0,
        floors: vec![floor],
        primary_floor: floor,
        min_price: args.min_price,
        allow: None,
        exclude: context_lanes(market, &bars)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        floor_basis: scan_setups::FloorBasis::Official {
            values: std::sync::Arc::new(values),
            cutoff_ns: now,
        },
        feeds: Some(std::sync::Arc::new(feeds)),
    };
    let run = scan_setups::run(market, &bars, &basis, &params, args.threads)
        .map_err(|e| (2, e.to_string()))?;
    let resolve =
        stock_analysis::adjust_check::master_lookup(&canonical, market_id, &args.symbol_provider)
            .map_err(|e| (2, e.to_string()))?;
    let (rows, mut report) =
        sf::facts_rows(&run, floor, &resolve, now, now).map_err(|e| (2, e.to_string()))?;
    let lineage = vec![
        format!("rule:{}", stock_data::screen::setups::SETUP_RULE),
        format!("input:lake/canonical/bars/market={market}/tf=D1"),
        format!("input:lake/canonical/daily_values/market={market}"),
        format!("floor_basis:{}", sf::TURNOVER_BASIS),
        match market_id {
            stock_domain::market::MarketId::Kr => "input:analysis/dart_filings/market=KR",
            stock_domain::market::MarketId::Us => "input:analysis/sec_filings+sec_filers/market=US",
        }
        .to_owned(),
    ];
    let dry_run = args.mode != "commit";
    report.writes = sf::publish(
        &args.data_root.join("lake").join("features"),
        market_id,
        rows,
        &lineage,
        dry_run,
    )
    .map_err(|e| {
        let code = if matches!(e, stock_analysis::AnalysisError::Lake(_)) {
            3
        } else {
            2
        };
        (code, e.to_string())
    })?;
    log(&format!(
        "setup-facts {market} as_of={} mode={} rule={} floor={floor} basis={} scanned={} with_setups={} \
         hits={} missing={} rows={} unresolved={} turnover_not_ready={:?} (proxy over the floor {}) \
         skips={:?}",
        date_label(report.as_of),
        args.mode,
        stock_data::screen::setups::SETUP_RULE,
        report.basis,
        report.scanned,
        report.with_setups,
        report.hits,
        report.missing,
        report.rows,
        report.unresolved.len(),
        report.not_ready_by_code(),
        report.not_ready_proxy_over_floor,
        run.skips.by_reason,
    ));
    for w in &report.writes {
        log(&format!(
            "  {} offered={} added={} reobserved={} conflicts={} generation={:?}",
            w.partition, w.offered, w.added, w.reobserved, w.conflicts, w.generation
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "schema": "setup_facts_report.v1",
            "rule": stock_data::screen::setups::SETUP_RULE,
            "market": market,
            "as_of": date_label(report.as_of),
            "mode": args.mode,
            "floor": floor,
            "turnover_basis": report.basis,
            "turnover_not_ready": report.not_ready,
            "turnover_not_ready_by_code": report.not_ready_by_code(),
            "turnover_not_ready_proxy_over_floor": report.not_ready_proxy_over_floor,
            "scanned": report.scanned,
            "with_setups": report.with_setups,
            "hits": report.hits,
            "missing": report.missing,
            "rows": report.rows,
            "unresolved": report.unresolved,
            "skips": run.skips.by_reason,
            "writes": report.writes.iter().map(|w| serde_json::json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "reobserved": w.reobserved, "conflicts": w.conflicts, "generation": w.generation,
            })).collect::<Vec<_>>(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

/// `setup-events`: the scan-setup base-rate ledger (`plan/impl/IMP-50-DATA.md` §19 B) — the last
/// `--sessions` sessions judged at the decision floor, events followed `--horizon` sessions, the
/// whole window committed as one `setup_events.v1` snapshot (`--mode commit`; dry-run by default).
fn setup_events(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::{edge, scan_setups, setup_events as se};
    let market = args.market.as_str();
    let market_id = stock_domain::market::MarketId::from_code(market)
        .map_err(|e| (1, format!("market: {e}")))?;
    let started = Instant::now();
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let sessions = args.sessions.unwrap_or(250);
    let horizon = args.horizon;
    let canonical = args.data_root.join(CANONICAL_LAKE);
    // The window, the scan's 310-bar reach and the horizon, in months with slack.
    let months = args
        .months_given
        .unwrap_or((sessions + scan_setups::SCAN_WINDOW + horizon) / 20 + 2);
    let mut bars = load_d1(&canonical, market, months).map_err(|e| (2, format!("bars: {e}")))?;
    // The kernels' daily volume = the regular session (owner decision 2026-10-12): KR bars from
    // 2026-09-14 on take their regular_session_values day; a day without one is not judged.
    let regular = apply_regular_volume(&mut bars, &canonical, market)
        .map_err(|e| (2, format!("regular volume: {e}")))?;
    log(&format!("regular volume: {regular:?}"));
    let basis = edge::MarketBasis::load(&canonical, market_id, &bars, now)
        .map_err(|e| (2, format!("price basis: {e}")))?;
    let floor = args.min_turnover.unwrap_or(if market == "KR" {
        5_000_000_000.0
    } else {
        10_000_000.0
    });
    let params = scan_setups::ScanParams {
        offsets: (0..sessions).collect(),
        horizon,
        floors: vec![floor],
        primary_floor: floor,
        min_price: args.min_price,
        allow: None,
        exclude: context_lanes(market, &bars)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        floor_basis: scan_setups::FloorBasis::Proxy,
        feeds: None,
    };
    let run = scan_setups::run(market, &bars, &basis, &params, args.threads)
        .map_err(|e| (2, e.to_string()))?;
    let resolve =
        stock_analysis::adjust_check::master_lookup(&canonical, market_id, &args.symbol_provider)
            .map_err(|e| (2, e.to_string()))?;
    // A lane label resolves at the lane's last bar (`se::LEDGER_RULE`).
    let last_bar = |code: &str| {
        bars.series
            .get(code)
            .and_then(|s| s.last())
            .map(|b| b.ts_ns)
    };
    let (events, report) = se::events(&run, horizon, &resolve, &last_bar, now);
    let as_of = run.latest_session;
    let batch = se::batch(market, as_of, horizon, &events, now).map_err(|e| (2, e.to_string()))?;
    let rates = se::base_rates(&events);
    let commit = if args.mode == "commit" {
        let inputs = vec![
            format!("rule:{}", stock_data::screen::setups::SETUP_RULE),
            format!("ledger:{}", se::LEDGER_RULE),
            format!("window:sessions={sessions},horizon={horizon},floor={floor}"),
        ];
        Some(se::commit(&args.lake(), market, batch, &inputs).map_err(|e| (3, e.to_string()))?)
    } else {
        None
    };
    log(&format!(
        "setup-events {market} as_of={} mode={} rule={} ledger={} sessions={sessions} horizon={horizon} \
         floor={floor} hits={} events={} continued={} unresolved={} resolved_at_cutoff={} skips={:?}",
        date_label(as_of),
        args.mode,
        stock_data::screen::setups::SETUP_RULE,
        se::LEDGER_RULE,
        report.hits,
        report.events,
        report.continued,
        report.unresolved.len(),
        report.resolved_at_cutoff,
        run.skips.by_reason,
    ));
    for r in &rates {
        log(&format!(
            "  {:<28} {:<17} {:<5} n={:<6} filled={:<6} target={:<5} stop={:<5} invalidated={:<5} timeout={:<5} \
             mean_r={} mean_net={} provisional={}",
            r.setup,
            r.timing,
            r.bucket,
            r.n,
            r.filled,
            r.target,
            r.stop,
            r.invalidated,
            r.timeout,
            r.mean_r.map_or("-".to_string(), |v| format!("{v:+.3}")),
            r.mean_net.map_or("-".to_string(), |v| format!("{v:+.4}")),
            r.provisional,
        ));
    }
    if let Some(c) = &commit {
        log(&format!(
            "  {} {} generation={} written={}",
            c.dataset, c.partition, c.generation, c.written
        ));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "schema": "setup_events_report.v1",
            "rule": stock_data::screen::setups::SETUP_RULE,
            "ledger_rule": se::LEDGER_RULE,
            "lane_cuts": bars.lane_cuts,
            "lane_cut_bars": bars.lane_cut_bars,
            "market": market,
            "as_of": date_label(as_of),
            "mode": args.mode,
            "sessions": sessions,
            "horizon": horizon,
            "floor": floor,
            "hits": report.hits,
            "events": report.events,
            "continued": report.continued,
            "unresolved": report.unresolved,
            "resolved_at_cutoff": report.resolved_at_cutoff,
            "skips": run.skips.by_reason,
            "base_rates": rates.iter().map(|r| serde_json::json!({
                "setup": r.setup, "timing": r.timing, "bucket": r.bucket, "n": r.n, "filled": r.filled,
                "target": r.target, "stop": r.stop, "invalidated": r.invalidated, "timeout": r.timeout,
                "mean_r": r.mean_r, "mean_net": r.mean_net, "provisional": r.provisional,
            })).collect::<Vec<_>>(),
            "commit": commit.as_ref().map(|c| serde_json::json!({
                "dataset": c.dataset, "partition": c.partition, "generation": c.generation, "written": c.written,
            })),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    log(&format!("  done ({:.2}s)", started.elapsed().as_secs_f64()));
    Ok(())
}

fn main() -> ExitCode {
    // Own flags (`--stored-before`, `--ahead`, `--prior`, `--mode gc`): parsed by the module.
    if std::env::args().nth(1).as_deref() == Some(stock_analysis::news_purge::COMMAND) {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        let code = stock_analysis::news_purge::cli(&rest, now_ns());
        if let Some(peak) = peak_memory_mib() {
            log(&format!("peak working set {peak:.1} MiB"));
        }
        return ExitCode::from(code);
    }
    let Some(args) = parse() else {
        return usage();
    };
    let result = match args.command.as_str() {
        "ingest" => ingest(&args),
        "compute" => compute_market(&args),
        "run" => ingest(&args).and_then(|()| compute_market(&args)),
        "show" => show(&args),
        "stats" => stats(&args),
        "edge" => edge_market(&args),
        "tag-edge" => tag_edge_market(&args),
        "capture" => capture_market(&args),
        "ai-measure" => ai_measure_market(&args),
        "kr-daily-match" => kr_daily_match(&args),
        "scan-setups" => scan_setups_market(&args),
        "setup-facts" => setup_facts(&args),
        "setup-events" => setup_events(&args),
        "adjust-breaks" => adjust_breaks(&args),
        "pending-breaks" => pending_breaks(&args),
        "convert-deep" => convert_deep(&args),
        "verify-deep" => verify_deep(&args),
        "convert-filings" => convert_filings(&args),
        "verify-filings" => verify_filings(&args),
        "convert-cache" => convert_cache(&args),
        "convert-charts" => convert_charts(&args),
        "convert-scores" => convert_scores(&args),
        "verify-scores" => verify_scores(&args),
        "verify-charts" => verify_charts(&args),
        "verify-cache" => verify_cache(&args),
        "screen-inputs" => screen_inputs(&args),
        "grade-inputs" => grade_inputs(&args),
        "macro-window" => macro_window(&args),
        "core-screen" => core_screen_us(&args),
        "statements" => statements(&args),
        "consensus" => consensus(&args),
        "ownership" => ownership(&args),
        "dilution" => dilution(&args),
        "risk-factors" => risk_factors(&args),
        "relations" => relations(&args),
        "segments" => segments(&args),
        "company-us" => company_us(&args),
        "company-kr" => company_kr(&args),
        "prune-news" => prune_news(&args),
        "scores" => scores(&args),
        _ => return usage(),
    };
    if let Some(peak) = peak_memory_mib() {
        log(&format!("peak working set {peak:.1} MiB"));
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, message)) => {
            eprintln!("[stock-analysis] FAILED — {message}");
            ExitCode::from(code)
        }
    }
}

/// `company-us` (module doc): each ticker's document assembled from the lakes as of the cutoff,
/// written to `--out` and, `--mode commit`, stored when complete.
fn company_us(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::company_us::receipt::{Receipt, SCHEMA};
    use stock_analysis::company_us::{Lakes, Request, Written, assemble_with, daily_book, write};
    if args.market != "US" {
        return Err((1, format!("company-us --market {}: US", args.market)));
    }
    let started = Instant::now();
    let mut symbols: Vec<String> = args.symbol.iter().cloned().collect();
    if let Some(path) = &args.symbols_file {
        let text =
            std::fs::read_to_string(path).map_err(|e| (1, format!("{}: {e}", path.display())))?;
        symbols.extend(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string),
        );
    }
    if symbols.is_empty() {
        return Err((1, "company-us: --symbol or --symbols-file".to_string()));
    }
    let analysis = args.lake();
    let canonical = args.data_root.join("lake").join("canonical");
    let features = args.data_root.join("lake").join("features");
    let lakes = Lakes {
        canonical: &canonical,
        analysis: &analysis,
        features: &features,
    };
    let cutoff = args.as_of_ns.unwrap_or_else(now_ns);
    if let Some(dir) = &args.out {
        std::fs::create_dir_all(dir).map_err(|e| (2, format!("{}: {e}", dir.display())))?;
    }
    // The D1 view of every ticker and the benchmark: one decode of each month partition.
    let book = daily_book(lakes, &symbols, cutoff);
    if let Err(fail) = &book {
        log(&format!(
            "company-us: the D1 view could not be read ({fail:?})"
        ));
    }
    // The receipt is written as the batch goes (`company_us::receipt`): created before the first
    // document, one row a ticker after its store answered, the `done` line once every ticker has
    // its row — a batch cut off by its caller's time limit still names what it stored.
    let receipt_error = |e: std::io::Error| {
        let path = args
            .json_out
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        (2_u8, format!("{path}: {e}"))
    };
    let mut receipt = match &args.json_out {
        Some(path) => {
            Some(Receipt::create(path, SCHEMA, cutoff, &args.mode).map_err(receipt_error)?)
        }
        None => None,
    };
    let mut failed = 0_usize;
    let mut unreached: Vec<String> = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if let Some(rest) = past_deadline(args.deadline_ns, &symbols, index) {
            unreached = rest;
            break;
        }
        let request = Request::new(symbol, cutoff);
        let assembled = match assemble_with(lakes, &request, &book) {
            Ok(assembled) => assembled,
            Err(e) => {
                failed += 1;
                log(&format!("company-us {symbol}: {e}"));
                if let Some(receipt) = receipt.as_mut() {
                    receipt
                        .document(
                            serde_json::json!({"symbol": request.symbol, "error": e.to_string()}),
                        )
                        .map_err(receipt_error)?;
                }
                continue;
            }
        };
        if let Some(dir) = &args.out {
            let path = dir.join(format!("{}.json", assembled.symbol));
            std::fs::write(&path, &assembled.text)
                .map_err(|e| (2, format!("{}: {e}", path.display())))?;
        }
        let written = if args.mode == "commit" {
            match write(&analysis, &assembled, args.allow_partial, now_ns()) {
                Ok(Written::Added) => "added".to_string(),
                Ok(Written::Unchanged) => "unchanged".to_string(),
                Ok(Written::Partial(missing)) => {
                    format!("not stored: not assembled {}", missing.join(", "))
                }
                Err(e) => {
                    failed += 1;
                    format!("refused: {e}")
                }
            }
        } else {
            "dry-run".to_string()
        };
        let health: Vec<serde_json::Value> = assembled
            .health
            .iter()
            .map(|(section, health)| serde_json::json!([section, health.as_str()]))
            .collect();
        log(&format!(
            "company-us {} {} — {} · not assembled {} · missing {}",
            assembled.symbol,
            assembled.analysis_id,
            written,
            assembled.not_assembled.len(),
            assembled.missing_capabilities.len()
        ));
        // The row the analysis job closes with (`AnalyzeSymbolJobStore.succeed`): the document's
        // `revision` and `evidence.evidence_set_id`, read back from its text.
        if let Some(receipt) = receipt.as_mut() {
            let stored: serde_json::Value =
                serde_json::from_str(&assembled.text).unwrap_or_default();
            receipt
                .document(serde_json::json!({
                    "symbol": assembled.symbol, "analysis_id": assembled.analysis_id,
                    "analysis_revision": stored["revision"],
                    "evidence_set_id": stored["evidence"]["evidence_set_id"],
                    "pit_cutoff": stored["pit_cutoff"],
                    "written": written, "health": health, "not_assembled": assembled.not_assembled,
                    "missing_capabilities": assembled.missing_capabilities,
                    "bytes": assembled.text.len(),
                }))
                .map_err(receipt_error)?;
        }
    }
    close_batch("company-us", receipt, symbols.len(), failed, &unreached).map_err(receipt_error)?;
    log(&format!(
        "company-us {} documents, {failed} failed ({:.2}s)",
        symbols.len(),
        started.elapsed().as_secs_f64()
    ));
    if failed > 0 {
        return Err((3, format!("company-us: {failed} documents failed")));
    }
    Ok(())
}

/// `company-kr` (module doc): each code's document assembled from the lakes and the state roots as
/// of the cutoff, the batch's shared inputs read once, written to `--out` and, `--mode commit`,
/// stored when complete; the `--json` receipt written as the batch goes (`analysis_receipt`, the
/// US format under `company_kr_receipt.v2`).
fn company_kr(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::analysis_receipt::Receipt;
    use stock_analysis::company_kr::{
        Lakes, RECEIPT_SCHEMA, Request, Written, assemble_with, prepare, write,
    };
    if args.market != "KR" {
        return Err((1, format!("company-kr --market {}: KR", args.market)));
    }
    let started = Instant::now();
    let mut symbols: Vec<String> = args.symbol.iter().cloned().collect();
    if let Some(path) = &args.symbols_file {
        let text =
            std::fs::read_to_string(path).map_err(|e| (1, format!("{}: {e}", path.display())))?;
        symbols.extend(
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string),
        );
    }
    if symbols.is_empty() {
        return Err((1, "company-kr: --symbol or --symbols-file".to_string()));
    }
    let analysis = args.lake();
    let canonical = args.data_root.join("lake").join("canonical");
    let features = args.data_root.join("lake").join("features");
    let state = args.data_root.join("state");
    let observe = args.data_root.join("observe");
    let lakes = Lakes {
        canonical: &canonical,
        analysis: &analysis,
        features: &features,
        state: &state,
        observe: &observe,
    };
    let cutoff = args.as_of_ns.unwrap_or_else(now_ns);
    if let Some(dir) = &args.out {
        std::fs::create_dir_all(dir).map_err(|e| (2, format!("{}: {e}", dir.display())))?;
    }
    // The batch's shared reads: the D1 view (the codes, their class shares, KOSPI), the
    // reference and period rows, the listing history, the calendar, investor_flows.
    let batch = prepare(lakes, &symbols, cutoff);
    if let Err(fail) = &batch.book {
        log(&format!(
            "company-kr: the D1 view could not be read ({fail:?})"
        ));
    }
    if let Err(why) = &batch.flows {
        log(&format!(
            "company-kr: investor_flows could not be read ({why})"
        ));
    }
    // The receipt is written as the batch goes (`analysis_receipt`): created before the first
    // document, one row a code after its store answered, the `done` line once every code has its
    // row — a batch cut off by its caller's time limit still names what it stored.
    let receipt_error = |e: std::io::Error| {
        let path = args
            .json_out
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        (2_u8, format!("{path}: {e}"))
    };
    let mut receipt = match &args.json_out {
        Some(path) => {
            Some(Receipt::create(path, RECEIPT_SCHEMA, cutoff, &args.mode).map_err(receipt_error)?)
        }
        None => None,
    };
    let mut failed = 0_usize;
    let mut not_analyzed = 0_usize;
    let mut unreached: Vec<String> = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if let Some(rest) = past_deadline(args.deadline_ns, &symbols, index) {
            unreached = rest;
            break;
        }
        let request = Request::new(symbol, cutoff);
        // A code with no filings to read (a class share without its issuer's link or corp code):
        // not analyzed, with why — the Python producer's PreferredShareNotAnalyzed, not a failure.
        if let Err(why) = batch.filer(&request.symbol) {
            not_analyzed += 1;
            log(&format!(
                "company-kr {}: not analyzed — {why}",
                request.symbol
            ));
            if let Some(receipt) = receipt.as_mut() {
                receipt
                    .document(serde_json::json!({"symbol": request.symbol, "not_analyzed": why}))
                    .map_err(receipt_error)?;
            }
            continue;
        }
        let assembled = match assemble_with(lakes, &request, &batch) {
            Ok(assembled) => assembled,
            Err(e) => {
                failed += 1;
                log(&format!("company-kr {symbol}: {e}"));
                if let Some(receipt) = receipt.as_mut() {
                    receipt
                        .document(
                            serde_json::json!({"symbol": request.symbol, "error": e.to_string()}),
                        )
                        .map_err(receipt_error)?;
                }
                continue;
            }
        };
        if let Some(dir) = &args.out {
            let path = dir.join(format!("{}.json", assembled.symbol));
            std::fs::write(&path, &assembled.text)
                .map_err(|e| (2, format!("{}: {e}", path.display())))?;
        }
        let written = if args.mode == "commit" {
            match write(&analysis, &assembled, args.allow_partial, now_ns()) {
                Ok(Written::Added) => "added".to_string(),
                Ok(Written::Unchanged) => "unchanged".to_string(),
                Ok(Written::Partial(missing)) => {
                    format!("not stored: not assembled {}", missing.join(", "))
                }
                Err(e) => {
                    failed += 1;
                    format!("refused: {e}")
                }
            }
        } else {
            "dry-run".to_string()
        };
        let health: Vec<serde_json::Value> = assembled
            .health
            .iter()
            .map(|(section, health)| serde_json::json!([section, health.as_str()]))
            .collect();
        log(&format!(
            "company-kr {} {} — {} · not assembled {} · missing {}",
            assembled.symbol,
            assembled.analysis_id,
            written,
            assembled.not_assembled.len(),
            assembled.missing_capabilities.len()
        ));
        // The row the analysis job closes with (`AnalyzeSymbolJobStore.succeed`): the document's
        // `revision` and `evidence.evidence_set_id`, read back from its text, and its name (the
        // job's broker-report discovery asks with it).
        if let Some(receipt) = receipt.as_mut() {
            let stored: serde_json::Value =
                serde_json::from_str(&assembled.text).unwrap_or_default();
            receipt
                .document(serde_json::json!({
                    "symbol": assembled.symbol, "analysis_id": assembled.analysis_id,
                    "analysis_revision": stored["revision"],
                    "evidence_set_id": stored["evidence"]["evidence_set_id"],
                    "pit_cutoff": stored["pit_cutoff"], "name": stored["identity"]["name"],
                    "written": written, "health": health, "not_assembled": assembled.not_assembled,
                    "missing_capabilities": assembled.missing_capabilities,
                    "bytes": assembled.text.len(),
                }))
                .map_err(receipt_error)?;
        }
    }
    close_batch("company-kr", receipt, symbols.len(), failed, &unreached).map_err(receipt_error)?;
    log(&format!(
        "company-kr {} documents, {failed} failed, {not_analyzed} not analyzed ({:.2}s)",
        symbols.len(),
        started.elapsed().as_secs_f64()
    ));
    if failed > 0 {
        return Err((3, format!("company-kr: {failed} documents failed")));
    }
    Ok(())
}

/// `prune-news` (module doc): the KR company news past the Naver terms' 21 days.
fn prune_news(args: &Args) -> Result<(), (u8, String)> {
    if args.market != "KR" {
        return Err((1, format!("prune-news --market {}: KR", args.market)));
    }
    let lake = args.lake();
    let write = args.mode == "commit";
    // The wait before the collection (the lake's reader grace after the last write): the wall
    // clock, slept on.
    let mut settle = |until: i64| loop {
        let now = now_ns();
        if now >= until {
            break now;
        }
        let left = u64::try_from(until - now).unwrap_or(0).min(1_000_000_000);
        std::thread::sleep(std::time::Duration::from_nanos(left));
    };
    let report = stock_analysis::company_news::prune(&lake, now_ns(), write, &mut settle)
        .map_err(|e| (2, format!("prune-news: {e}")))?;
    let written = report.commits.iter().filter(|c| c.written).count();
    let collected: usize = report.collected.iter().map(|(_, g)| g.len()).sum();
    let kept: usize = report.kept_for_readers.iter().map(|(_, g)| g.len()).sum();
    log(&format!(
        "prune-news KR: {} partitions, {} items past {} days, {} reads blanked, {} to rewrite \
         ({written} written), {} retired under the terms, {collected} generations collected, \
         {kept} left in the reader grace (a commit during the wait), {} gc errors",
        report.partitions,
        report.expired,
        stock_analysis::company_news::KR_KEEP_DAYS,
        report.reads_blanked,
        report.rewritten.len(),
        report.retired.len(),
        report.gc_errors.len(),
    ));
    if !report.retired.is_empty() {
        log(&format!(
            "prune-news KR: {} partitions held only items past {} days — {} under the terms \
             (no successor): {}",
            report.retired.len(),
            stock_analysis::company_news::KR_KEEP_DAYS,
            if write { "retired" } else { "to retire" },
            report.retired.join(", ")
        ));
    }
    for (name, error) in &report.gc_errors {
        log(&format!("prune-news KR: gc {name}: {error}"));
    }
    if let Some(path) = &args.json_out {
        let doc = serde_json::json!({
            "mode": args.mode, "partitions": report.partitions, "expired": report.expired,
            "reads_blanked": report.reads_blanked,
            "rewritten": report.rewritten, "retired": report.retired, "written": written,
            "collected_at_ns": report.collected_at_ns, "collected": report.collected,
            "kept_for_readers": report.kept_for_readers, "gc_errors": report.gc_errors,
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| (2, e.to_string()))?;
        std::fs::write(path, bytes).map_err(|e| (2, format!("{}: {e}", path.display())))?;
    }
    Ok(())
}

/// `scores` (module doc): the score documents of every stored analysis of the markets, or of
/// `--symbols` (`score_formulas::batch`). The batch run with `--mode commit` keeps its job log
/// (`state/logs/analysis_scores/<KR|US|ALL>-<date>.log`); a dry run and an on-request run print.
fn scores(args: &Args) -> Result<(), (u8, String)> {
    use stock_analysis::score_formulas::batch::{self, JobLog, Layer, Options};
    let markets: Vec<String> = match &args.markets {
        Some(markets) => markets.clone(),
        None if !args.market.is_empty() => vec![args.market.clone()],
        None => vec!["KR".to_string(), "US".to_string()],
    };
    if markets.iter().any(|m| !matches!(m.as_str(), "KR" | "US")) {
        return Err((1, format!("scores --markets {}: KR, US", markets.join(","))));
    }
    let commit = args.mode == "commit";
    let now = args.as_of_ns.unwrap_or_else(now_ns);
    let started = Instant::now();
    let job_log = if commit && args.symbols.is_none() {
        let label = if markets.len() > 1 {
            "ALL"
        } else {
            markets[0].as_str()
        };
        JobLog::open(&args.data_root, label, now)
    } else {
        JobLog::print_only()
    };
    let options = Options {
        data_root: args.data_root.clone(),
        lake: args.lake(),
        markets,
        symbols: args.symbols.clone(),
        commit,
        force: args.force,
        now_ns: now,
    };
    let report = batch::run(&options, &Layer::load, &mut |line: &str| job_log.line(line));
    for (market, symbol, outcome) in &report.outcomes {
        println!("outcome {market}:{symbol} {}", outcome.as_str());
    }
    log(&format!(
        "scores {} mode={} written={} skipped={} failed={} write_failed={} ({:.2}s)",
        options.markets.join(","),
        args.mode,
        report.written,
        report.skipped,
        report.failed,
        report.write_failed,
        started.elapsed().as_secs_f64()
    ));
    match report.exit_code() {
        0 => Ok(()),
        code => Err((
            code,
            format!(
                "scores: {} failed{}",
                report.failed,
                if report.write_failed {
                    ", a lake write failed"
                } else {
                    ""
                }
            ),
        )),
    }
}
