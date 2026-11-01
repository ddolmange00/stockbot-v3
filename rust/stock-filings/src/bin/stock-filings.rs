//! `stock-filings` — public-source producers of the company report (`plan/impl/COMPANY-REPORT.md` §4).
//!
//! ```text
//! stock-filings treasury-yields --data-root <data> [--years 2026,2025] [--dry-run]
//!     (U.S. Treasury daily par yield curve, 13 tenors 1 Mo–30 Yr -> features.v1 MKT:US
//!      us_rate_ust_<tenor>; default the current UTC year; one keyless call per year)
//! stock-filings public-macro --data-root <data> [--dry-run]
//!     (public-domain macro series of the desk's macro panel — Fed H.10 dollar indices and
//!      EUR/JPY/CNY/KRW, EIA WTI and Brent spot — -> features.v1 MKT:US us_macro_*; one call per
//!      source, a source that fails is reported and the others still commit)
//! stock-filings finra-shint --data-root <data> [--days 45] [--dry-run]
//!     (FINRA Equity Short Interest: the settlement dates of the public list within --days, each
//!      date's public file -> features.v1 market=US/scope=INSTRUMENT/set=us_shint, the symbols
//!      resolved through the US symbol master at the run's start; keyless; a job manifest per
//!      partition in <data>/lake/jobs; --dry-run reads and counts, prints the manifests, no
//!      commit — the open_data job's us_shint phase)
//! stock-filings finra-regsho --data-root <data> [--days 14] [--dry-run]
//!     (FINRA Reg SHO daily short-sale volume: the consolidated NMS file of each weekday of the
//!      last --days New York days -> features.v1 market=US/scope=INSTRUMENT/set=us_regsho, the
//!      symbols resolved through the US symbol master at the run's start; keyless; a job manifest
//!      per partition; --dry-run reads and counts, prints the manifests, no commit — the
//!      open_data job's us_regsho phase)
//! stock-filings official-records --data-root <data> [--env-file <env>] [--symbols-file <file>]
//!     [--max-calls 900] [--deadline-ns N] [--dry-run]
//!     (the US company-analysis coverage's official-sector records, a week apart per ticker and
//!      source: ClinicalTrials.gov + openFDA when the sector/industry is health (USAspending not
//!      asked — terms B7 unclear) -> analysis us_official_records.v1; the sponsor matched to the
//!      reference name as the Python did; SEC_USER_AGENT as the User-Agent, from the env file
//!      else this process's environment, never printed; --dry-run plans, no call — the open_data
//!      job's us_official phase)
//! stock-filings ir-notices --data-root <data> --env-file <env> [--days 7] [--max-calls 200]
//!     [--dry-run]
//!     (the DART poll's 기업설명회(IR)개최 filings of the last days not yet read -> their
//!      OpenDART document.xml -> events.v1 market=KR/source=dart_ir IR_SCHEDULED; DART_API_KEY
//!      alone from the env file, never printed; --dry-run counts the filings to read, no call)
//! stock-filings dart-statements --data-root <data> --env-file <env> [--grade-fill <file>]
//!     [--max-calls 2000] [--deadline-ns N] [--dry-run]
//!     (RPT-N1: the OpenDART full statements and treasury-stock reports the analysis lake's
//!      provider cache lacks, newest deadline first -> provider_cache source=dart; at most
//!      --max-calls requests (capped at the daily limit); DART_API_KEY alone from the env file,
//!      never printed; --dry-run plans, no call; --grade-fill: the file's names' filers alone, the
//!      stock grade's input fill (stock_analysis::grade_inputs) - a name without a corp code
//!      counted as grade_fill_no_corp)
//! stock-filings finnhub-earnings --data-root <data> --env-file <env> [--grade-fill <file>]
//!     [--priority-file <file>] [--max-calls 600] [--deadline-ns N] [--dry-run]
//!     (RPT-N3: Finnhub /stock/earnings of the US instruments never read, or read before an
//!      earnings date the stored calendar states (no calendar stored: a week ago) - the
//!      --priority-file names first (held, scenario-stage candidates), then the oldest read ->
//!      provider_cache source=finnhub earnings_<ticker>_<day>; a request a 1.25 s (the shared
//!      pace); no request started past --deadline-ns; FINNHUB_API_KEY alone from the env file,
//!      never printed; --dry-run plans, no call; --grade-fill: the file's names alone, the stock
//!      grade's input fill (stock_analysis::grade_inputs) - the same plan rule, a name without a
//!      CIK counted as grade_fill_no_cik)
//! stock-filings finnhub-pass --data-root <data> --env-file <env> [--symbols-file <file>]
//!     [--max-calls 3000] [--deadline-ns N] [--dry-run]
//!     (the company_analysis US coverage — the stored US analyses and the file's interest
//!      symbols — Finnhub /company-news daily (the last 30 days -> company_news.v1, the ticker
//!      resolved through the US symbol master at the read, an unresolved one not asked),
//!      /calendar/earnings (read day -550/+120 days; daily within 14 days of
//!      the next event, else weekly), /stock/recommendation every 7 days and /stock/profile2
//!      every 30 days, a never-read ticker's recommendation and profile on the day its hash
//!      falls -> provider_cache source=finnhub calendar_<ticker>_<day> /
//!      recommendation_<ticker>_<day> / profile_<ticker>_<day>; the oldest due first, a request a
//!      1.25 s, none started past --deadline-ns (the rest = the next pass); FINNHUB_API_KEY alone
//!      from the env file, never printed; --dry-run plans, no call; --grade-fill <file> instead of
//!      --symbols-file: the stock grade's input fill (stock_analysis::grade_inputs) - the file's
//!      names alone, their company news alone, no stored analysis)
//! stock-filings dart-ownership --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 500] [--dry-run]
//!     (RPT-N5: OpenDART elestock + majorstock of each KR instrument in the file not read today,
//!      hyslrSttus of its periodic reports of the last two years not held; the file = one symbol
//!      a line, `stock-surface interest-symbols --market KR` or one requested symbol)
//! stock-filings dart-company --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 500] [--dry-run]
//!     (company_analysis KR port: OpenDART company.json of each KR instrument's company in the
//!      file whose provider_cache company_<corp> is absent or older than 30 days, never asked
//!      first -> {"cache_date", "corp_code", "payload"}; DART_API_KEY alone, never printed)
//! stock-filings dart-dilution --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 500] [--dry-run]
//!     (RPT-N4: OpenDART DS005 bond decisions of each KR instrument in the file (from 2015, once a
//!      day) and the price-adjustment / claims filings of its live series not held)
//! stock-filings sec-form4 --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 2000] [--dry-run]
//!     (RPT-N5: SEC Form 4 / 4/A of each US instrument in the file, the last two years, the
//!      filings not held; the shared SEC pace)
//! stock-filings dart-business --data-root <data> --env-file <env> [--max-calls 600]
//!     [--max-mb 600] [--refetch-overview] [--dry-run]
//!     (RPT-N8: every KR company's latest 사업보고서 not held, market-wide, newest first — the
//!      business sections, the II-1 overview, the tagged segment tables, the cover and the 위험관리
//!      section kept; the quarter lists kept once settled; the DART corp registry weekly; at most
//!      --max-calls requests and --max-mb megabytes received a run; --refetch-overview = the
//!      kept reports cut before the overview are fetched again, once)
//! stock-filings dart-filings --data-root <data> [--env-file <env>] [--days 450]
//!     [--max-calls 3000] [--deadline-ns N] [--dry-run]
//!     (company_analysis KR port: the KR filings list — OpenDART list.json of every listed company,
//!      all filing types, originals and corrections, a receipt day and class at a time — of the
//!      last --days Seoul days not yet read whole and settled, newest first -> analysis
//!      dart_filings.v1 market=KR/month=<YYYY-MM>, filings and per-day reads; so the first run is
//!      the backfill and a stopped run resumes; DART_API_KEY from the env file, else this
//!      process's environment, never printed; --dry-run plans from what the lake holds, no call —
//!      the open_data job's kr_filings phase)
//! stock-filings dart-documents --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 300] [--dry-run]
//!     (T4.1-KR: what company-kr reads of each KR company in scope beside its DART list — the
//!      originals of the disclosures section's riskiest filings of 90 days (filing_documents.v1 KR)
//!      and the audit opinion of its latest annual report (provider cache, the Python's key), the
//!      ones not held; --dry-run plans from the lakes, no call)
//! stock-filings dart-risk --data-root <data> --env-file <env> --symbols-file <file>
//!     [--max-calls 500] [--dry-run]
//!     (RPT-N6: each KR instrument's latest 증권신고서 of a year (투자위험요소), else its latest
//!      사업보고서 (위험관리 및 파생거래), the section alone when not held)
//! stock-filings sec-10k --data-root <data> --env-file <env> (--all | --symbols-file <file>)
//!     [--max-calls 4000 (all) | 1000 (scope)] [--max-mb 3000] [--dry-run]
//!     (RPT-N6, RPT-N8: the latest 10-K of every US filer (--all: those with a new 10-K in the
//!      daily form index, never asked, or stale) or of the scope, when not held — its Item 1A and
//!      its segment and customer XBRL facts (the annual-report exhibit's too when the statements
//!      are there), cut; a tenkcik_<cik> ask record each; the shared SEC pace; at most
//!      --max-calls requests and --max-mb megabytes a run, a cap reached = a normal exit)
//! stock-filings kis-consensus --data-root <data> --env-file <env> --token-cache-dir <dir>
//!     [--rest-rate N] [--max-calls 6000] [--dry-run]
//!     (RPT-N3: KIS FHKST663300C0 and FHKST663400C0 (two calls an instrument) of every KR
//!      instrument not read today, a year back, their union merged into provider_cache source=kis
//!      opinions_<code>; the collector's quote client and token cache, the second quote key when
//!      configured; after the close; --dry-run plans, no call)
//! stock-filings sec-facts --data-root <data> --env-file <env> [--max-calls 6000] [--dry-run]
//!     (RPT-N1: the SEC XBRL companyfacts of the US filers with a periodic report in the last
//!      days' form index, never read, read under another kept tag set (the company analysis's
//!      research tags — the first runs after a set changes re-read every filer), or stale ->
//!      analysis sec_facts.v1, one bucket commit at a
//!      time; at most --max-calls requests (the index days' too), paced with the Python SEC
//!      client's shared lock; SEC_USER_AGENT from the env file, else this process's
//!      environment, never printed; --dry-run plans from what the lake holds, no call — the index
//!      is not read)
//! stock-filings sec-filings --data-root <data> [--env-file <env>] [--days 731]
//!     [--max-calls 15000] [--max-mb 4000] [--deadline-ns N] [--dry-run]
//!     (FINAL-FORM T4.3 / T4.10: every US filer's SEC submissions -> analysis sec_filings.v1
//!      (every filing listed, all forms) and sec_filers.v1 (one row a read: the identity as stated
//!      — SIC among it — and how far the list is held); the filers with a filing in the last ten
//!      days' daily form index since their last read (the insiders' 3/4/5/144 aside), never read,
//!      not yet held back to --days, or read a week ago; the older pages only until the window is
//!      held; so the first run is the backfill and a stopped run resumes; at most --max-calls
//!      requests and --max-mb megabytes, none started past --deadline-ns (a cap = a normal exit);
//!      the shared SEC pace; SEC_USER_AGENT from the env file, else this process's environment,
//!      never printed; --dry-run plans from what the lake holds, no call — the index is not read)
//! stock-filings sec-documents --data-root <data> [--env-file <env>] --symbols-file <file>
//!     [--max-calls 6000] [--max-mb 3000] [--deadline-ns N] [--dry-run]
//!     (FINAL-FORM T4.1: the company analysis's SEC files of each US instrument in the file — the
//!      12 latest disclosures' primary documents with an 8-K's / 6-K's index page and its <= 2
//!      EX-99 exhibits (200,000 characters each), the 18 latest S-1/S-3/424B3/424B5/144, the 4
//!      latest 10-K/10-Q, the 40 latest SCHEDULE 13D/G (their XML parsed) — from the lake's
//!      sec_filings.v1 list (no submissions request; sec-filings keeps it), each file once ->
//!      analysis sec_documents.v1 + sec_schedule13.v1, a secdoc_<cik> record a filer (what is
//!      kept, what failed and why); at most --max-calls requests and --max-mb megabytes, none
//!      started past --deadline-ns (a cap = a normal exit, the next run resumes); the shared SEC
//!      pace; SEC_USER_AGENT from the env file, else this process's environment, never printed;
//!      --dry-run counts from the lake, no call)
//! stock-filings sec-nport --data-root <data> --env-file <env> [--period 2026q3 [--zip <file>]
//!     | --received] [--force-merge] [--backfill-quarters 4] [--max-quarters 5] [--keep-cache]
//!     [--taxonomy <file>] [--dry-run]
//!     (SEC N-PORT data sets -> relations.v1 source=sec_nport/period=<filing quarter>: the newest
//!      listed quarter and the ones before it within --backfill-quarters the received-quarter
//!      ledger lacks, at most --max-quarters a run, or --period; refused while a sec_nport year
//!      partition is not moved (nport-quarters migrate); SEC_USER_AGENT from the env file, else
//!      this process's environment, never printed; --zip = a held copy of --period's zip, no
//!      download, the ledger not marked; --received = every quarter the ledger lists, again
//!      (the nport_contributions backfill); --force-merge reads a release the lineage already
//!      names (funds the master resolves now get their edges); --dry-run reads and counts, no
//!      commit, no ledger)
//! stock-filings kis-etf-holdings --data-root <data> --env-file <env> --token-cache-dir <dir>
//!     [--rest-rate N] [--max-calls 1500] [--dry-run]
//!     (every KR ETF's composition, KIS FHKST121600C0 ETF 구성종목시세, after the close ->
//!      analysis kr_etf_holdings.v1 market=KR/date=<Seoul day>: the ETFs the KR master states,
//!      those not read today first; the collector's quote client and token cache, the second
//!      quote key when configured; a re-run the same day reads what is left; --dry-run plans,
//!      no call)
//! stock-filings nport-sector --data-root <data> [--taxonomy <file>] [--as-of-ns N] [--dry-run]
//!     (the N-PORT positioning by atlas sector and report quarter -> analysis
//!      nport_sector_flow.v1 market=US/computed=<day>, as of the latest filing in the lake or
//!      --as-of-ns: the live parts staged in SQLite under <data>/state/open_data/sec_nport, the
//!      US symbol master's tickers and the analysis lake's sectors at that instant, the taxonomy
//!      <data>/../config/atlas_taxonomy.v1.json unless --taxonomy; sec-nport runs it after a run
//!      that committed parts)
//! stock-filings nport-quarters (migrate [--dry-run] | retire) --data-root <data>
//!     (the one-time move of the sec_nport year partitions into filing-quarter partitions with
//!      per-year parity — the source_edge_id set and the content digest before and after —
//!      recorded in relations/source=sec_nport/_quarter_migration.v1.json; retire = the RETIRED
//!      marker on each year partition only when every year's parity holds — exit 2 otherwise,
//!      nothing marked; stock-stream --lake-gc --retired collects them after the grace)
//! stock-filings sec-13f --data-root <data> [--env-file <env>] [--windows 4] [--zip <file>]
//!     [--refresh] [--keep-cache] [--dry-run]
//!     (SEC Form 13F data sets -> analysis sec_13f_holdings.v1 (window x CUSIP bucket) and
//!      sec_13f_filings.v1 (window, last): the --windows newest filing windows the SEC lists,
//!      a committed window skipped unless --refresh; the zip under <data>/state/open_data/sec_13f,
//!      removed after (--keep-cache keeps it); --zip = a held copy, its window from its name;
//!      SEC_USER_AGENT from the env file, else this process's environment, never printed;
//!      --dry-run reads and counts, no commit)
//! stock-filings sec-ftd --data-root <data> [--env-file <env>] [--halves 24] [--zip <file>]
//!     [--refresh] [--dry-run]
//!     (SEC fails-to-deliver files -> analysis sec_ftd_balances.v1 market=US/half=<YYYYMM><a|b>:
//!      the --halves newest half months the SEC lists, a committed half skipped unless --refresh,
//!      available from the file's Last-Modified (else the receipt); --zip = a held copy, its half
//!      from its name, available from the receipt; SEC_USER_AGENT as sec-13f; --dry-run reads
//!      and counts, no commit)
//! ```
//!
//! One JSON line on stdout per run: the dates read, the rows added, re-observed and in conflict
//! per partition. Exit 0 = done · 2 = the source refused or did not read (a part of it, for the
//! IR notices: what was read is committed) · 3 = the lake refused · 1 = usage. DART's "no
//! document" answer to a listed filing's document.xml (013 · 014) is an answer, not a refusal:
//! dart-business, dart-risk and dart-dilution count it (no_document, and no_document_held for a
//! receipt marked within the week, stock_filings::dart_no_document) and exit 0 for it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "stock-filings treasury-yields --data-root <data> [--years 2026,2025] \
                     [--dry-run] | stock-filings public-macro --data-root <data> [--dry-run] | stock-filings finra-shint --data-root <data> [--days 45] \
                     [--dry-run] | stock-filings finra-regsho --data-root <data> [--days 14] \
                     [--dry-run] | stock-filings official-records --data-root <data> \
                     [--env-file <env>] [--symbols-file <file>] [--max-calls 900] \
                     [--deadline-ns N] [--dry-run] | stock-filings ir-notices --data-root <data> --env-file <env> \
                     [--days 7] [--max-calls 200] [--dry-run] | stock-filings dart-statements \
                     --data-root <data> --env-file <env> [--grade-fill <file>] \
                     [--max-calls 2000] [--deadline-ns N] [--dry-run] | \
                     stock-filings sec-facts --data-root <data> --env-file <env> \
                     [--max-calls 6000] [--dry-run] | stock-filings sec-filings \
                     --data-root <data> [--env-file <env>] [--days 731] [--max-calls 15000] \
                     [--max-mb 4000] [--deadline-ns N] [--dry-run] | stock-filings sec-documents \
                     --data-root <data> [--env-file <env>] --symbols-file <file> \
                     [--max-calls 6000] [--max-mb 3000] [--deadline-ns N] [--dry-run] | \
                     stock-filings finnhub-earnings \
                     --data-root <data> --env-file <env> [--grade-fill <file>] \
                     [--priority-file <file>] [--max-calls 600] [--deadline-ns N] \
                     [--dry-run] | stock-filings finnhub-pass --data-root <data> \
                     --env-file <env> [--symbols-file <file> | --grade-fill <file>] \
                     [--max-calls 3000] [--deadline-ns N] [--dry-run] | \
                     stock-filings kis-consensus --data-root <data> --env-file <env> \
                     --token-cache-dir <dir> [--rest-rate N] [--max-calls 3000] [--dry-run] | \
                     stock-filings dart-ownership --data-root <data> --env-file <env> \
                     --symbols-file <file> [--max-calls 500] [--dry-run] | \
                     stock-filings dart-company --data-root <data> --env-file <env> \
                     --symbols-file <file> [--max-calls 500] [--dry-run] | stock-filings \
                     dart-dilution --data-root <data> --env-file <env> --symbols-file <file> \
                     [--max-calls 500] [--dry-run] | stock-filings sec-form4 \
                     --data-root <data> --env-file <env> --symbols-file <file> \
                     [--max-calls 2000] [--dry-run] | stock-filings dart-business \
                     --data-root <data> --env-file <env> [--max-calls 600] [--max-mb 600] \
                     [--refetch-overview] [--dry-run] | stock-filings dart-filings --data-root <data> \
                     [--env-file <env>] [--days 450] [--max-calls 3000] [--deadline-ns N] \
                     [--dry-run] | stock-filings dart-documents --data-root <data> \
                     --env-file <env> --symbols-file <file> [--max-calls 300] [--dry-run] | \
                     stock-filings dart-risk \
                     --data-root <data> --env-file <env> --symbols-file <file> \
                     [--max-calls 500] [--dry-run] | stock-filings sec-10k \
                     --data-root <data> --env-file <env> (--all | --symbols-file <file>) \
                     [--max-calls N] [--max-mb 3000] [--dry-run] | stock-filings sec-nport \
                     --data-root <data> --env-file <env> [--period 2026q3 [--zip <file>] | \
                     --received] [--force-merge] \
                     [--backfill-quarters 4] [--max-quarters 5] [--keep-cache] \
                     [--taxonomy <file>] [--dry-run] | stock-filings nport-sector \
                     --data-root <data> [--taxonomy <file>] [--as-of-ns N] [--dry-run] | \
                     stock-filings kis-etf-holdings --data-root <data> --env-file <env> \
                     --token-cache-dir <dir> [--rest-rate N] [--max-calls 1500] [--dry-run] | \
                     stock-filings nport-quarters (migrate [--dry-run] | retire) --data-root <data> | \
                     stock-filings sec-13f --data-root <data> [--env-file <env>] [--windows 4] \
                     [--zip <file>] [--refresh] [--keep-cache] [--dry-run] | stock-filings sec-ftd \
                     --data-root <data> [--env-file <env>] [--halves 24] [--zip <file>] \
                     [--refresh] [--dry-run]";

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("treasury-yields") => treasury_yields(args),
        Some("public-macro") => public_macro(args),
        Some("finra-shint") => finra(args, false),
        Some("official-records") => official_records(args),
        Some("finra-regsho") => finra(args, true),
        Some("ir-notices") => ir_notices(args),
        Some("dart-statements") => dart_statements(args),
        Some("sec-facts") => sec_facts(args),
        Some("sec-filings") => sec_filings(args),
        Some("sec-documents") => sec_documents(args),
        Some("finnhub-earnings") => finnhub_earnings(args),
        Some("finnhub-pass") => finnhub_pass(args),
        Some("kis-consensus") => kis_consensus(args),
        Some("dart-ownership") => dart_ownership(args),
        Some("dart-company") => dart_company(args),
        Some("dart-dilution") => dart_dilution(args),
        Some("sec-form4") => sec_form4(args),
        Some("dart-risk") => dart_risk(args),
        Some("dart-documents") => dart_documents(args),
        Some("dart-business") => dart_business(args),
        Some("dart-filings") => dart_filings(args),
        Some("sec-10k") => sec_10k(args),
        Some("sec-nport") => sec_nport(args),
        Some("nport-sector") => nport_sector(args),
        Some("kis-etf-holdings") => kis_etf_holdings(args),
        Some("nport-quarters") => nport_quarters(args),
        Some("sec-13f") => sec_13f(args),
        Some("sec-ftd") => sec_ftd(args),
        Some(other) => {
            eprintln!("unknown command {other}; {USAGE}");
            ExitCode::from(1)
        }
        None => {
            eprintln!("{USAGE}");
            ExitCode::from(1)
        }
    }
}

/// A one-thread runtime, or the usage exit with why.
fn runtime() -> Result<tokio::runtime::Runtime, ExitCode> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| {
            eprintln!("tokio runtime: {e}");
            ExitCode::from(1)
        })
}

/// `finra-shint` / `finra-regsho` (module docs, `stock_filings::finra_shint` and
/// `stock_filings::finra_regsho`): exit 0 = done (nothing new
/// included) · 2 = the source did not read, or nothing to write while symbols were unresolved ·
/// 3 = the lake (the symbol master, a commit, a manifest) · 1 = usage.
fn finra(mut args: impl Iterator<Item = String>, regsho: bool) -> ExitCode {
    use stock_filings::finra_shint::{Delivery, SHINT};

    let (collector, default_days) = if regsho {
        (
            stock_filings::finra_regsho::REGSHO,
            stock_filings::finra_regsho::DEFAULT_DAYS,
        )
    } else {
        (SHINT, stock_filings::finra_shint::DEFAULT_DAYS)
    };
    let (mut data_root, mut days, mut dry_run) = (None::<PathBuf>, default_days, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--days" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if (1..=400).contains(&value) => days = value,
                _ => {
                    eprintln!("--days needs 1..=400 (FINRA keeps a year of dates); {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let delivery = Delivery {
        collector,
        data_root: &data_root,
        started_ns: now_ns(),
        dry_run,
    };
    let mut out = Vec::new();
    let code = finra_run(&delivery, days, regsho, &mut out);
    for line in out {
        println!("{line}");
    }
    ExitCode::from(code)
}

/// `finra-shint` / `finra-regsho` after their flags: the read, the symbols,
/// [`Delivery::deliver`](stock_filings::finra_shint::Delivery::deliver).
fn finra_run(
    delivery: &stock_filings::finra_shint::Delivery<'_>,
    days: i64,
    regsho: bool,
    out: &mut Vec<String>,
) -> u8 {
    use stock_filings::finra_shint::{SYMBOL_PROVIDER, TIMEOUT, USER_AGENT};
    use stock_filings::{finra_regsho, finra_shint};
    use stock_symbol::{Resolution, ResolveQuery, Resolver};

    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(_) => return delivery.fail(1, "tokio runtime", &[], &[], now_ns(), out),
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .build()
    else {
        return delivery.fail(2, "FINRA_HTTP_CLIENT", &[], &[], now_ns(), out);
    };
    let read = if regsho {
        runtime.block_on(finra_regsho::receive(&client, days, &now_ns))
    } else {
        runtime.block_on(finra_shint::receive(&client, days, &now_ns))
    };
    let received = match read {
        Ok(received) => received,
        Err(why) => return delivery.fail(2, &why, &[], &[], now_ns(), out),
    };
    let canonical = delivery.data_root.join("lake").join("canonical");
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Us,
    ) {
        Ok(master) => master,
        Err(e) => {
            let why = format!("US symbol master: {e}");
            return delivery.fail(3, &why, &received.notes, &[], now_ns(), out);
        }
    };
    let at_ns = delivery.started_ns;
    let resolve = |symbol: &str| match master.resolve(&ResolveQuery::any_venue(
        SYMBOL_PROVIDER,
        symbol,
        at_ns,
    )) {
        Resolution::Resolved { instrument, .. } => Ok(instrument.as_str().to_owned()),
        other => Err(other.code().to_owned()),
    };
    let built = if regsho {
        finra_regsho::build(&received, resolve)
    } else {
        finra_shint::build(&received, resolve)
    };
    let built = match built {
        Ok(built) => built,
        Err(why) => return delivery.fail(2, &why, &received.notes, &[], now_ns(), out),
    };
    let read = serde_json::json!({
        "listed": received.listed, "files": received.files.len(), "calls": received.calls,
    });
    delivery.deliver(built, read, &now_ns, out)
}

/// `official-records` (module doc, `stock_filings::official_records`): exit 0 = done (a deadline
/// stop included) · 2 = a read failed (an unresolved ticker is a stated read, not a failure) or no
/// User-Agent · 3 = the lake · 1 = usage.
#[allow(clippy::too_many_lines)]
fn official_records(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::official_records::{TIMEOUT, identities, plan, run};

    let (mut data_root, mut env_file, mut symbols_file) =
        (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let (mut max_calls, mut deadline_ns, mut dry_run) = (900_usize, None::<i64>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) => deadline_ns = Some(value),
                None => {
                    eprintln!("--deadline-ns needs an instant (UTC ns); {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "official-records", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let analysed: Vec<String> = match stock_analysis::deep::index(&lake, "US") {
        Ok(index) => index.into_iter().map(|identity| identity.symbol).collect(),
        Err(e) => return lake_error(format!("analysis_deep US: {e}")),
    };
    let interest = match &symbols_file {
        Some(path) => match stock_filings::scope::read_symbols(path) {
            Ok(symbols) => symbols,
            Err(why) => {
                eprintln!("--symbols-file unreadable: {why}");
                return ExitCode::from(1);
            }
        },
        None => Vec::new(),
    };
    let tickers = stock_filings::finnhub_pass::coverage(analysed, interest);
    let started = now_ns();
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    // The document's identity rows: the reference months of the run's New York day.
    let months = stock_analysis::company_us::identity::reference_rows_months(
        stock_analysis::time::date32(today),
    );
    let references = match stock_analysis::compute::read_references(&lake, "US", &months) {
        Ok(rows) => rows,
        Err(e) => return lake_error(format!("instrument_reference US: {e}")),
    };
    let names = identities(&references, &tickers, started);
    drop(references);
    let held = match stock_analysis::us_official_records::read_days(&lake) {
        Ok(held) => held,
        Err(e) => return lake_error(format!("us_official_records: {e}")),
    };
    let planned = plan(&tickers, &names, &held, today);
    let reads: usize = planned.iter().map(|(_, sources)| sources.len()).sum();
    if dry_run || planned.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "official-records", "coverage": tickers.len(),
                "identified": names.len(), "planned": planned.len(), "reads": reads,
                "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "official-records", "error": why})
        );
        ExitCode::from(2)
    };
    // The User-Agent (an operator contact) is read by name — the env file's, else this process's —
    // and goes into the header only.
    let from_file = env_file
        .as_ref()
        .and_then(|path| stock_stream::config::EnvFile::read(path).ok())
        .and_then(|file| file.get("SEC_USER_AGENT").map(str::trim).map(str::to_owned));
    let Some(user_agent) = from_file
        .or_else(|| {
            std::env::var("SEC_USER_AGENT")
                .ok()
                .map(|v| v.trim().to_owned())
        })
        .filter(|agent| !agent.is_empty())
    else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(user_agent)
        .build()
    else {
        return source_error("OFFICIAL_HTTP_CLIENT");
    };
    let canonical = data_root.join("lake").join("canonical");
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Us,
    ) {
        Ok(master) => master,
        Err(e) => return lake_error(format!("US symbol master: {e}")),
    };
    let resolve = |ticker: &str, at_ns: i64| {
        use stock_symbol::{Resolution, ResolveQuery, Resolver};
        match master.resolve(&ResolveQuery::any_venue("kis", ticker, at_ns)) {
            Resolution::Resolved { instrument, .. } => Ok(instrument.as_str().to_owned()),
            other => Err(other.code().to_owned()),
        }
    };
    let mut done = runtime.block_on(run(
        &client,
        &planned,
        &names,
        max_calls,
        deadline_ns,
        today,
        started,
        resolve,
        now_ns,
    ));
    let rows = std::mem::take(&mut done.rows);
    let row_count = rows.len();
    let commits = match stock_analysis::us_official_records::commit(&lake, rows) {
        Ok(commits) => commits,
        Err(e) => return lake_error(format!("us_official_records: {e}")),
    };
    println!(
        "{}",
        serde_json::json!({
            "producer": "official-records", "coverage": tickers.len(),
            "identified": names.len(), "planned": done.planned, "reads": done.reads,
            "calls": done.calls, "records": done.records, "failed": done.failed,
            "stopped": done.stopped, "left": done.left, "rows": row_count,
            "commits": commits.iter().map(|c| serde_json::json!({
                "partition": c.partition, "generation": c.generation, "written": c.written,
            })).collect::<Vec<_>>(),
        })
    );
    let failed = done
        .failed
        .keys()
        .any(|why| why != stock_analysis::us_official_records::UNRESOLVED);
    if !failed && matches!(done.stopped, None | Some("DEADLINE")) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

/// `treasury-yields` (module doc).
fn treasury_yields(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (mut data_root, mut years, mut dry_run) = (None::<PathBuf>, Vec::<i32>::new(), false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--years" => {
                let Some(list) = args.next() else {
                    eprintln!("--years needs a value; {USAGE}");
                    return ExitCode::from(1);
                };
                for year in list.split(',') {
                    match year.trim().parse() {
                        Ok(year) => years.push(year),
                        Err(_) => {
                            eprintln!("--years {list}: not a year list; {USAGE}");
                            return ExitCode::from(1);
                        }
                    }
                }
            }
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    if years.is_empty() {
        let year = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns())
            .format("%Y")
            .to_string()
            .parse()
            .unwrap_or(2026);
        years.push(year);
    }
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let values = match runtime.block_on(stock_filings::treasury::fetch(&years)) {
        Ok(values) => values,
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "treasury-yields", "error": why})
            );
            return ExitCode::from(2);
        }
    };
    let received = now_ns();
    let features_root = data_root.join("lake").join("features");
    match stock_filings::treasury::commit(&features_root, &values, received, dry_run) {
        Ok(writes) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "treasury-yields", "years": years, "cells": values.len(),
                    "first": values.first().map(|(d, _, _)| d.to_string()),
                    "last": values.last().map(|(d, _, _)| d.to_string()),
                    "ten_year_last": values.iter().rev()
                        .find(|(_, f, _)| *f == stock_filings::treasury::FEATURE_ID)
                        .map(|(d, _, v)| format!("{d} {v}")),
                    "dry_run": dry_run,
                    "partitions": writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "added": w.added, "reobserved": w.reobserved,
                        "conflicts": w.conflicts, "generation": w.generation,
                    })).collect::<Vec<_>>(),
                })
            );
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "treasury-yields", "lake_error": why})
            );
            ExitCode::from(3)
        }
    }
}

/// `public-macro` (module doc): every source of `stock_filings::public_macro`; exit 0 when all
/// read and committed, 2 when a source failed (the others committed), 3 on a lake error.
fn public_macro(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (mut data_root, mut dry_run) = (None::<PathBuf>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let results = match runtime.block_on(stock_filings::public_macro::fetch()) {
        Ok(results) => results,
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "public-macro", "error": why})
            );
            return ExitCode::from(2);
        }
    };
    let received = now_ns();
    let mut observations = Vec::new();
    let mut failed = false;
    let mut series_json = Vec::new();
    for (series, result) in results {
        match result {
            Ok(values) => {
                series_json.push(serde_json::json!({
                    "source": series, "values": values.len(),
                    "last": values.last().map(|(d, _, v)| format!("{d} {v}")),
                }));
                observations.extend(values);
            }
            Err(why) => {
                failed = true;
                series_json.push(serde_json::json!({"source": series, "error": why}));
            }
        }
    }
    let features_root = data_root.join("lake").join("features");
    match stock_filings::public_macro::commit(&features_root, &observations, received, dry_run) {
        Ok(writes) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "public-macro", "sources": series_json, "dry_run": dry_run,
                    "partitions": writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "added": w.added, "reobserved": w.reobserved,
                        "conflicts": w.conflicts, "generation": w.generation,
                    })).collect::<Vec<_>>(),
                })
            );
            if failed {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(why) => {
            println!(
                "{}",
                serde_json::json!({"producer": "public-macro", "sources": series_json, "lake_error": why})
            );
            ExitCode::from(3)
        }
    }
}

/// The flags of a scoped fetcher: data root, env file, symbols file, call budget, dry run.
struct Scoped {
    data_root: PathBuf,
    env_file: Option<PathBuf>,
    symbols: Vec<String>,
    max_calls: usize,
    dry_run: bool,
}

/// Reads a scoped fetcher's flags (`--max-calls` within `1..=limit`, `default` when absent).
fn scoped_flags(
    mut args: impl Iterator<Item = String>,
    default: usize,
    limit: usize,
) -> Result<Scoped, ExitCode> {
    let (mut data_root, mut env_file, mut symbols_file, mut max_calls, mut dry_run) = (
        None::<PathBuf>,
        None::<PathBuf>,
        None::<PathBuf>,
        default,
        false,
    );
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 && value <= limit => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs 1..={limit}; {USAGE}");
                    return Err(ExitCode::from(1));
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return Err(ExitCode::from(1));
            }
        }
    }
    let (Some(data_root), Some(symbols_file)) = (data_root, symbols_file) else {
        eprintln!("--data-root and --symbols-file required; {USAGE}");
        return Err(ExitCode::from(1));
    };
    let symbols = match stock_filings::scope::read_symbols(&symbols_file) {
        Ok(symbols) => symbols,
        Err(why) => {
            eprintln!("--symbols-file unreadable: {why}");
            return Err(ExitCode::from(1));
        }
    };
    Ok(Scoped {
        data_root,
        env_file,
        symbols,
        max_calls,
        dry_run,
    })
}

/// The HTTP client of every OpenDART call — the library's ([`stock_filings::transport::dart_client`]:
/// the OS TLS, the named `User-Agent`, the redirect rule), so the crate's tests run the same client.
fn dart_client(timeout: Duration) -> reqwest::Result<reqwest::Client> {
    stock_filings::transport::dart_client(timeout)
}

/// `dart-ownership` (module doc, `stock_filings::dart_ownership`).
fn dart_ownership(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_ownership::{held, plan, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let flags = match scoped_flags(args, 500, DAILY_LIMIT) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-ownership", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    let months = match stock_analysis::read::fiscal_months_for(&lake, "KR", now, None) {
        Ok(months) => months,
        Err(e) => return lake_error(e.to_string()),
    };
    // The companies in scope, each with its fiscal month (December when the reference states
    // none — a non-December filer's report then asks early and is asked again).
    let mut corps: BTreeMap<String, u32> = BTreeMap::new();
    let mut without_corp = 0_usize;
    for symbol in &flags.symbols {
        match instruments.get(symbol) {
            Some(corp) => {
                let month = months.get(symbol).copied().unwrap_or(12);
                corps.entry(corp.clone()).or_insert(month);
            }
            None => without_corp += 1,
        }
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    let asks = plan(&corps, &held, today);
    if flags.dry_run || asks.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-ownership", "symbols": flags.symbols.len(),
                "symbols_without_corp": without_corp, "companies": corps.len(),
                "planned": asks.len(), "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-ownership", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    match runtime.block_on(run(&lake, &client, key, &asks, flags.max_calls, now_ns)) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-ownership", "symbols": flags.symbols.len(),
                    "symbols_without_corp": without_corp, "companies": corps.len(),
                    "planned": done.planned, "calls": done.calls, "history": done.history,
                    "largest": done.largest, "asked_without_answer": done.asked,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written,
                })
            );
            if done.failed.is_empty() && done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-company` (module doc, `stock_filings::dart_company`).
fn dart_company(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_company::{held, plan, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let flags = match scoped_flags(args, 500, DAILY_LIMIT) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-company", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    // A class share's company is its issuer's: the reference states the corp code of the common
    // share, so a class share without one is counted, not asked (company-kr reads the issuer's).
    let mut corps: BTreeSet<String> = BTreeSet::new();
    let mut without_corp = 0_usize;
    for symbol in &flags.symbols {
        match instruments.get(symbol) {
            Some(corp) => {
                corps.insert(corp.clone());
            }
            None => without_corp += 1,
        }
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let asks = plan(&corps, &held, now);
    if flags.dry_run || asks.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-company", "symbols": flags.symbols.len(),
                "symbols_without_corp": without_corp, "companies": corps.len(),
                "planned": asks.len(), "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-company", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    match runtime.block_on(run(&lake, &client, key, &asks, flags.max_calls, now_ns)) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-company", "symbols": flags.symbols.len(),
                    "symbols_without_corp": without_corp, "companies": corps.len(),
                    "planned": done.planned, "calls": done.calls, "profiles": done.profiles,
                    "no_data": done.no_data, "failed": done.failed, "stopped": done.stopped,
                    "left": done.left, "written": done.written,
                })
            );
            if done.failed.is_empty() && done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-dilution` (module doc, `stock_filings::dart_dilution`).
fn dart_dilution(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_dilution::{held, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let flags = match scoped_flags(args, 500, DAILY_LIMIT) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-dilution", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut corps: Vec<String> = Vec::new();
    let mut without_corp = 0_usize;
    for symbol in &flags.symbols {
        match instruments.get(symbol) {
            Some(corp) if !corps.contains(corp) => corps.push(corp.clone()),
            Some(_) => {}
            None => without_corp += 1,
        }
    }
    let held = match held(&lake, &corps) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    if flags.dry_run || corps.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-dilution", "symbols": flags.symbols.len(),
                "symbols_without_corp": without_corp, "companies": corps.len(),
                "held_decisions": held.decisions.len(), "held_documents": held.documents.len(),
                "no_document_marked": held.no_document.len(), "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-dilution", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    match runtime.block_on(run(
        &lake,
        &client,
        key,
        &corps,
        &held,
        flags.max_calls,
        today,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-dilution", "symbols": flags.symbols.len(),
                    "symbols_without_corp": without_corp, "companies": done.companies,
                    "calls": done.calls, "decisions": done.decisions, "live": done.live,
                    "listed": done.listed, "documents": done.documents,
                    "no_document": done.no_document, "no_document_held": done.no_document_held,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written,
                })
            );
            if done.succeeded() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `sec-form4` (module doc, `stock_filings::sec_form4`).
fn sec_form4(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::sec_facts::{TIMEOUT, Throttle};
    use stock_filings::sec_form4::{held, run};

    let flags = match scoped_flags(args, 2_000, 100_000) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-form4", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let ciks = match stock_analysis::statements::us::ciks(&lake, now) {
        Ok(ciks) => ciks,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut filers: Vec<i64> = Vec::new();
    let mut without_cik = 0_usize;
    for symbol in &flags.symbols {
        match ciks.get(symbol) {
            Some(cik) if !filers.contains(cik) => filers.push(*cik),
            Some(_) => {}
            None => without_cik += 1,
        }
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    if flags.dry_run || filers.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "sec-form4", "symbols": flags.symbols.len(),
                "symbols_without_cik": without_cik, "filers": filers.len(),
                "held": held.len(), "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-form4", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The User-Agent is read by name — the env file's, else this process's, as every other SEC
    // reader ([`sec_user_agent`]) — and goes into the requests only: no line carries it.
    let Some(user_agent) = sec_user_agent(Some(&env_file)) else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let throttle = Throttle::shared();
    match runtime.block_on(run(
        &lake,
        &client,
        &user_agent,
        &throttle,
        &filers,
        &held,
        flags.max_calls,
        today,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "sec-form4", "symbols": flags.symbols.len(),
                    "symbols_without_cik": without_cik, "filers": done.filers,
                    "calls": done.calls, "listed": done.listed, "kept": done.kept,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written,
                })
            );
            if done.failed.is_empty() && done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-filings` (module doc, `stock_filings::dart_filings`): exit 0 = done (a `--max-calls` or
/// deadline stop included — the rest is the next run's) · 2 = DART stopped the run or a read
/// failed, or no key · 3 = the lake · 1 = usage.
#[allow(clippy::too_many_lines)]
fn dart_filings(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_filings::{DAYS, due, held, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let (mut data_root, mut env_file, mut days, mut max_calls, mut deadline_ns, mut dry_run) = (
        None::<PathBuf>,
        None::<PathBuf>,
        DAYS,
        3_000_usize,
        None::<i64>,
        false,
    );
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--days" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if (1..=3_660).contains(&value) => days = value,
                _ => {
                    eprintln!("--days needs 1..=3660; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 && value <= DAILY_LIMIT => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs 1..={DAILY_LIMIT}; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => deadline_ns = Some(value),
                _ => {
                    eprintln!("--deadline-ns needs a positive instant; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let started = now_ns();
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    let from = today - chrono::Duration::days(days - 1);
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-filings", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let reads = match held(&lake, from, today) {
        Ok(reads) => reads,
        Err(why) => return lake_error(why),
    };
    let plan = due(&reads, from, today);
    drop(reads);
    let planned_days = plan
        .iter()
        .map(|(day, _)| *day)
        .collect::<std::collections::BTreeSet<_>>();
    if dry_run || plan.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-filings", "from": from.to_string(), "to": today.to_string(),
                "planned": plan.len(), "planned_days": planned_days.len(),
                "newest": planned_days.last().map(ToString::to_string),
                "oldest": planned_days.first().map(ToString::to_string),
                "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-filings", "error": why})
        );
        ExitCode::from(2)
    };
    // The key is read by name — the env file's, else this process's (the open_data job passes it
    // in the environment) — and goes into the request only; no line carries it.
    let from_file = env_file
        .as_ref()
        .and_then(|path| stock_stream::config::EnvFile::read(path).ok())
        .and_then(|file| file.get("DART_API_KEY").map(str::trim).map(str::to_owned));
    let Some(key) = from_file
        .or_else(|| {
            std::env::var("DART_API_KEY")
                .ok()
                .map(|v| v.trim().to_owned())
        })
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    match runtime.block_on(run(
        &lake,
        &client,
        &key,
        &plan,
        max_calls,
        deadline_ns,
        started,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-filings", "from": from.to_string(), "to": today.to_string(),
                    "planned": done.planned, "calls": done.calls, "pages": done.pages,
                    "complete": done.complete, "incomplete": done.incomplete,
                    "filings": done.filings, "refused": done.refused, "failed": done.failed,
                    "stopped": done.stopped, "left": done.left,
                    "commits": done.commits.iter().map(|c| serde_json::json!({
                        "partition": c.partition, "generation": c.generation, "written": c.written,
                    })).collect::<Vec<_>>(),
                })
            );
            let dart_stop = done
                .stopped
                .as_deref()
                .is_some_and(|why| why != "MAX_CALLS" && why != "DEADLINE");
            if dart_stop || !done.failed.is_empty() {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-business` (module doc, `stock_filings::dart_business`).
fn dart_business(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_business::{held_with, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let (mut data_root, mut env_file, mut max_calls, mut max_mb, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 600_usize, 600_u64, false);
    let mut refetch_overview = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--refetch-overview" => refetch_overview = true,
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 && value <= DAILY_LIMIT => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs 1..={DAILY_LIMIT}; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-mb" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if value > 0 => max_mb = value,
                _ => {
                    eprintln!("--max-mb needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-business", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let corps: std::collections::HashSet<String> =
        match stock_analysis::statements::kr::corp_codes(&lake, now) {
            Ok(instruments) => instruments.into_values().collect(),
            Err(e) => return lake_error(e.to_string()),
        };
    let held = match held_with(&lake, refetch_overview) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    if dry_run || corps.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-business", "companies": corps.len(),
                "held": held.keys.len(), "settled_lists": held.lists.len(),
                "without_overview": held.without_overview.len(),
                "no_document_marked": held.no_document.len(),
                "registry": held.registry_written_ns.is_some(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-business", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    match runtime.block_on(run(
        &lake,
        &client,
        key,
        &corps,
        &held,
        max_calls,
        max_mb.saturating_mul(1_000_000),
        today,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-business", "companies": done.companies,
                    "calls": done.calls, "bytes": done.bytes, "registry": done.registry,
                    "pages": done.pages, "listed": done.listed, "held": done.held,
                    "kept": done.kept, "no_business": done.no_business, "tagged": done.tagged,
                    "no_document": done.no_document, "no_document_held": done.no_document_held,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written,
                })
            );
            // A cap reached is a planned stop, DART's "no document" a counted answer — neither
            // fails the run (`Run::succeeded`).
            if done.succeeded() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-documents` (module doc, `stock_filings::dart_documents`).
fn dart_documents(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_documents::{held, run, seoul_day, wants};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let flags = match scoped_flags(args, 300, DAILY_LIMIT) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-documents", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut corps: Vec<String> = Vec::new();
    let mut without_corp = 0_usize;
    for symbol in &flags.symbols {
        match instruments.get(symbol) {
            Some(corp) if !corps.contains(corp) => corps.push(corp.clone()),
            Some(_) => {}
            None => without_corp += 1,
        }
    }
    let day = seoul_day(now);
    let set: std::collections::BTreeSet<String> = corps.iter().cloned().collect();
    let lists = match stock_analysis::company_kr::disclosures::read_lists(&lake, &set, day, now) {
        Ok(lists) => lists,
        Err(e) => return lake_error(format!("dart_filings: {e}")),
    };
    let wanted = wants(&lists, &corps, day);
    let held = match held(&lake, &wanted) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let documents = wanted
        .iter()
        .flat_map(|w| w.receipts.iter())
        .filter(|r| !held.0.contains(*r))
        .count();
    let audits = wanted
        .iter()
        .filter_map(|w| w.audit.as_ref())
        .filter(|(key, _, _)| !held.1.contains(key))
        .count();
    if flags.dry_run || (documents == 0 && audits == 0) {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-documents", "symbols": flags.symbols.len(),
                "symbols_without_corp": without_corp, "companies": corps.len(),
                "list_days_complete": lists.complete_days.len(),
                "documents_wanted": documents, "audits_wanted": audits,
                "documents_held": held.0.len(), "audits_held": held.1.len(),
                "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-documents", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    match runtime.block_on(run(
        &lake,
        &client,
        key,
        &wanted,
        &held,
        flags.max_calls,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-documents", "symbols": flags.symbols.len(),
                    "symbols_without_corp": without_corp, "companies": done.companies,
                    "documents_wanted": done.documents_wanted, "audits_wanted": done.audits_wanted,
                    "calls": done.calls, "documents": done.documents, "empty": done.empty,
                    "audits": done.audits, "audit_no_data": done.audit_no_data,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                })
            );
            if done.failed.is_empty() && done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-risk` (module doc, `stock_filings::dart_risk`).
fn dart_risk(args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_risk::{held, run};
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT};

    let flags = match scoped_flags(args, 500, DAILY_LIMIT) {
        Ok(flags) => flags,
        Err(code) => return code,
    };
    let lake = flags.data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-risk", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut corps: Vec<String> = Vec::new();
    let mut without_corp = 0_usize;
    for symbol in &flags.symbols {
        match instruments.get(symbol) {
            Some(corp) if !corps.contains(corp) => corps.push(corp.clone()),
            Some(_) => {}
            None => without_corp += 1,
        }
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    if flags.dry_run || corps.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-risk", "symbols": flags.symbols.len(),
                "symbols_without_corp": without_corp, "companies": corps.len(),
                "held": held.sections.len(), "no_document_marked": held.no_document.len(),
                "dry_run": flags.dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-risk", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = flags.env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    match runtime.block_on(run(
        &lake,
        &client,
        key,
        &corps,
        &held,
        flags.max_calls,
        today,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-risk", "symbols": flags.symbols.len(),
                    "symbols_without_corp": without_corp, "companies": done.companies,
                    "calls": done.calls, "held": done.held, "kept": done.kept,
                    "no_section": done.no_section, "no_document": done.no_document,
                    "no_document_held": done.no_document_held, "none": done.none,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written,
                })
            );
            if done.succeeded() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `sec-10k` (module doc, `stock_filings::sec_tenk`).
#[allow(clippy::too_many_lines)]
fn sec_10k(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::sec_facts::{TIMEOUT, Throttle};
    use stock_filings::sec_tenk::{held, run};

    let (mut data_root, mut env_file, mut symbols_file, mut all) =
        (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>, false);
    let (mut max_calls, mut max_mb, mut dry_run) = (None::<usize>, 3_000_u64, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--all" => all = true,
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 && value <= 100_000 => max_calls = Some(value),
                _ => {
                    eprintln!("--max-calls needs 1..=100000; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-mb" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if value > 0 => max_mb = value,
                _ => {
                    eprintln!("--max-mb needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    if all == symbols_file.is_some() {
        eprintln!("one of --all or --symbols-file; {USAGE}");
        return ExitCode::from(1);
    }
    let max_calls = max_calls.unwrap_or(if all { 4_000 } else { 1_000 });
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-10k", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let ciks = match stock_analysis::statements::us::ciks(&lake, now) {
        Ok(ciks) => ciks,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut filers: Vec<i64> = Vec::new();
    let mut symbols = 0_usize;
    let mut without_cik = 0_usize;
    if let Some(path) = &symbols_file {
        let scope = match stock_filings::scope::read_symbols(path) {
            Ok(symbols) => symbols,
            Err(why) => {
                eprintln!("--symbols-file unreadable: {why}");
                return ExitCode::from(1);
            }
        };
        symbols = scope.len();
        for symbol in &scope {
            match ciks.get(symbol) {
                Some(cik) if !filers.contains(cik) => filers.push(*cik),
                Some(_) => {}
                None => without_cik += 1,
            }
        }
    } else {
        let distinct: std::collections::BTreeSet<i64> = ciks.values().copied().collect();
        filers = distinct.into_iter().collect();
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let mode = if all { "all" } else { "scope" };
    if dry_run || filers.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "sec-10k", "mode": mode, "symbols": symbols,
                "symbols_without_cik": without_cik, "filers": filers.len(),
                "held": held.keys.len(), "asked": held.asked.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-10k", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The User-Agent is read by name — the env file's, else this process's, as every other SEC
    // reader ([`sec_user_agent`]) — and goes into the requests only: no line carries it.
    let Some(user_agent) = sec_user_agent(Some(&env_file)) else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let throttle = Throttle::shared();
    match runtime.block_on(run(
        &lake,
        &client,
        &user_agent,
        &throttle,
        &filers,
        !all,
        &held,
        max_calls,
        max_mb.saturating_mul(1_000_000),
        today,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "sec-10k", "mode": mode, "symbols": symbols,
                    "symbols_without_cik": without_cik, "filers": filers.len(),
                    "planned": done.planned, "calls": done.calls, "bytes": done.bytes,
                    "index_days": done.index_days, "none": done.none, "held": done.held,
                    "kept": done.kept, "exhibits": done.exhibits,
                    "no_content": done.no_content, "no_item_1a": done.no_item_1a,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "written": done.written, "refusal": done.refusal,
                })
            );
            let capped = matches!(done.stopped, Some("MAX_CALLS" | "MAX_BYTES"));
            if done.failed.is_empty() && (done.stopped.is_none() || capped) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `kis-consensus` (module doc, `stock_filings::kis_consensus`).
fn kis_consensus(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::kis_consensus::{held, plan, run};
    use stock_stream::rest::{KisRest, RestConfig};

    let mut rest = RestConfig::default();
    let (mut data_root, mut env_file, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 6_000_usize, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--token-cache-dir" => rest.token_cache_dir = args.next().map(PathBuf::from),
            "--rest-rate" => match args.next().and_then(|v| v.parse::<u32>().ok()) {
                Some(rate) if rate > 0 => rest.rate_per_sec = rate,
                _ => {
                    eprintln!("--rest-rate needs a positive rate; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "kis-consensus", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let codes: Vec<String> = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(codes) => codes.into_keys().collect(),
        Err(e) => return lake_error(e.to_string()),
    };
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    let planned = plan(&codes, &held, today);
    if dry_run || planned.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "kis-consensus", "instruments": codes.len(), "held": held.len(),
                "planned": planned.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "kis-consensus", "error": why})
        );
        ExitCode::from(2)
    };
    if rest.token_cache_dir.is_none() {
        eprintln!("--token-cache-dir required (the collector's shared token cache); {USAGE}");
        return ExitCode::from(1);
    }
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The keys are read by name and go into the client only — no line carries them. The second
    // quote key (SB-42) when configured, else the first: the data reads stay off the collector's.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("KIS_ENV_FILE_UNREADABLE");
    };
    let credentials = match stock_stream::config::StreamCredentials::all_from_env_file(&file) {
        Ok(mut all) => match all.pop() {
            Some(last) => last,
            None => return source_error("KIS_QUOTE_KEY_MISSING"),
        },
        Err(e) => return source_error(e.code()),
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let mut api = match KisRest::new(&credentials, &rest) {
        Ok(api) => api,
        Err(e) => return source_error(e.code()),
    };
    let outcome = runtime.block_on(run(&mut api, &lake, &held, &planned, max_calls, today));
    match outcome {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "kis-consensus", "instruments": codes.len(),
                    "key": credentials.namespace().code(),
                    "planned": done.planned, "calls": done.calls, "kept": done.kept,
                    "added": done.added, "empty": done.empty, "failed": done.failed,
                    "bysec_failed": done.bysec_failed, "stopped": done.stopped, "left": done.left,
                })
            );
            if done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `finnhub-earnings` (module doc, `stock_filings::finnhub_earnings`).
fn finnhub_earnings(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::finnhub_earnings::{TIMEOUT, held, plan, run};

    let (mut data_root, mut env_file, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 600_usize, false);
    let mut deadline_ns = None::<i64>;
    let mut grade_fill = None::<PathBuf>;
    let mut priority_file = None::<PathBuf>;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--grade-fill" => grade_fill = args.next().map(PathBuf::from),
            "--priority-file" => priority_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) => deadline_ns = Some(value),
                None => {
                    eprintln!("--deadline-ns needs an instant (UTC ns); {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "finnhub-earnings", "lake_error": why})
        );
        ExitCode::from(3)
    };
    // The grade fill (stock_analysis::grade_inputs): the file's names alone, on the same plan rule
    // (a name read within the week is not read again — its read says what it says).
    let only = match &grade_fill {
        Some(path) => match stock_filings::scope::read_symbols(path) {
            Ok(symbols) => Some(
                symbols
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>(),
            ),
            Err(why) => {
                eprintln!("--grade-fill unreadable: {why}");
                return ExitCode::from(1);
            }
        },
        None => None,
    };
    let instruments: Vec<String> = match stock_analysis::statements::us::ciks(&lake, now) {
        Ok(ciks) => ciks
            .into_keys()
            .filter(|ticker| only.as_ref().is_none_or(|names| names.contains(ticker)))
            .collect(),
        Err(e) => return lake_error(e.to_string()),
    };
    // A grade-fill name without a CIK has no earnings read: counted, never silently dropped.
    let no_cik: Option<usize> = only
        .as_ref()
        .map(|names| names.len().saturating_sub(instruments.len()));
    // The priority names (the runner's held and scenario-stage names, `stock-surface
    // interest-symbols --priority-out`): read first when due; one without a CIK counted.
    let priority: Vec<String> = match &priority_file {
        Some(path) => match stock_filings::scope::read_symbols(path) {
            Ok(symbols) => symbols,
            Err(why) => {
                eprintln!("--priority-file unreadable: {why}");
                return ExitCode::from(1);
            }
        },
        None => Vec::new(),
    };
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    // The earnings schedule `finnhub-pass` stores: each ticker's latest calendar read's dates.
    let schedules: std::collections::HashMap<String, Vec<chrono::NaiveDate>> =
        match stock_filings::finnhub_pass::calendars(&lake) {
            Ok(calendars) => calendars
                .into_iter()
                .map(|(ticker, (_, dates))| (ticker, dates))
                .collect(),
            Err(why) => return lake_error(why),
        };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let tickers = plan(&instruments, &held, &schedules, &priority, today);
    let universe: std::collections::HashSet<&String> = instruments.iter().collect();
    let priority_no_cik = priority.iter().filter(|t| !universe.contains(t)).count();
    let priority_planned = tickers
        .iter()
        .take_while(|ticker| priority.contains(ticker))
        .count();
    let scheduled = instruments
        .iter()
        .filter(|ticker| schedules.contains_key(*ticker))
        .count();
    if dry_run || tickers.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "finnhub-earnings", "instruments": instruments.len(),
                "grade_fill_no_cik": no_cik, "held": held.len(), "scheduled": scheduled,
                "priority": priority.len(), "priority_planned": priority_planned,
                "priority_no_cik": priority_no_cik, "planned": tickers.len(),
                "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "finnhub-earnings", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the query only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("FINNHUB_ENV_FILE_UNREADABLE");
    };
    let Some(token) = file
        .get("FINNHUB_API_KEY")
        .map(str::trim)
        .filter(|token| !token.is_empty())
    else {
        return source_error("FINNHUB_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("FINNHUB_HTTP_CLIENT");
    };
    let outcome = runtime.block_on(run(
        &lake,
        &client,
        token,
        &tickers,
        max_calls,
        deadline_ns,
        today,
        now_ns,
    ));
    match outcome {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "finnhub-earnings", "instruments": instruments.len(),
                    "grade_fill_no_cik": no_cik, "scheduled": scheduled,
                    "priority": priority.len(), "priority_planned": priority_planned,
                    "priority_no_cik": priority_no_cik,
                    "planned": done.planned, "calls": done.calls, "kept": done.kept,
                    "empty": done.empty, "failed": done.failed, "stopped": done.stopped,
                    "left": done.left,
                })
            );
            if done.failed.is_empty() && matches!(done.stopped, None | Some("DEADLINE")) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `finnhub-pass` (module doc, `stock_filings::finnhub_pass`): exit 0 = done (a deadline stop
/// included — the next pass reads the rest) · 2 = the key refused, the rate limit, a read failed ·
/// 3 = the lake · 1 = usage.
#[allow(clippy::too_many_lines)]
fn finnhub_pass(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::finnhub_pass::{
        Read, TIMEOUT, coverage, held, news_only, next_events, plan, run,
    };

    let (mut data_root, mut env_file, mut symbols_file) =
        (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let mut grade_fill = None::<PathBuf>;
    let (mut max_calls, mut deadline_ns, mut dry_run) = (3_000_usize, None::<i64>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--grade-fill" => grade_fill = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) => deadline_ns = Some(value),
                None => {
                    eprintln!("--deadline-ns needs an instant (UTC ns); {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "finnhub-pass", "lake_error": why})
        );
        ExitCode::from(3)
    };
    if grade_fill.is_some() && symbols_file.is_some() {
        eprintln!("--grade-fill reads its file's names alone, not beside --symbols-file; {USAGE}");
        return ExitCode::from(1);
    }
    // The grade fill (stock_analysis::grade_inputs): the file's names alone, their news alone —
    // never the stored analyses' coverage.
    let analysed: Vec<String> = if grade_fill.is_some() {
        Vec::new()
    } else {
        match stock_analysis::deep::index(&lake, "US") {
            Ok(index) => index.into_iter().map(|identity| identity.symbol).collect(),
            Err(e) => return lake_error(format!("analysis_deep US: {e}")),
        }
    };
    let interest = match grade_fill.as_ref().or(symbols_file.as_ref()) {
        Some(path) => match stock_filings::scope::read_symbols(path) {
            Ok(symbols) => symbols,
            Err(why) => {
                eprintln!("--symbols-file / --grade-fill unreadable: {why}");
                return ExitCode::from(1);
            }
        },
        None => Vec::new(),
    };
    let (analysed_n, interest_n) = (analysed.len(), interest.len());
    let tickers = coverage(analysed, interest);
    // The news' last read days come from company_news.v1's read rows (this and the last UTC month);
    // the other kinds' from the provider cache.
    let started = now_ns();
    let this_month = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started).date_naive();
    let last_month = chrono::Datelike::with_day(&this_month, 1)
        .and_then(|first| first.pred_opt())
        .unwrap_or(this_month);
    let months = [
        this_month.format("%Y-%m").to_string(),
        last_month.format("%Y-%m").to_string(),
    ];
    let mut held_by = std::collections::BTreeMap::new();
    for read in Read::ALL {
        let days = if read == Read::News {
            stock_analysis::company_news::read_days(
                &lake,
                stock_analysis::company_news::US,
                &months,
            )
            .map_err(|e| e.to_string())
        } else {
            held(&lake, read)
        };
        match days {
            Ok(days) => {
                held_by.insert(read, days);
            }
            Err(why) => return lake_error(why),
        }
    }
    let next = match next_events(&lake) {
        Ok(next) => next,
        Err(why) => return lake_error(why),
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns())
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let planned = plan(&tickers, &held_by, &next, today);
    let planned = if grade_fill.is_some() {
        news_only(planned)
    } else {
        planned
    };
    let reads: usize = planned.iter().map(|(_, reads)| reads.len()).sum();
    if dry_run || planned.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "finnhub-pass", "coverage": tickers.len(), "analysed": analysed_n,
                "interest": interest_n, "grade_fill": grade_fill.is_some(),
                "planned": planned.len(), "reads": reads, "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "finnhub-pass", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the query only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("FINNHUB_ENV_FILE_UNREADABLE");
    };
    let Some(token) = file
        .get("FINNHUB_API_KEY")
        .map(str::trim)
        .filter(|token| !token.is_empty())
    else {
        return source_error("FINNHUB_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("FINNHUB_HTTP_CLIENT");
    };
    // The news' tickers resolve through the US symbol master at each read (provider kis).
    let canonical = data_root.join("lake").join("canonical");
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Us,
    ) {
        Ok(master) => master,
        Err(e) => return lake_error(format!("US symbol master: {e}")),
    };
    let resolve = |ticker: &str, at_ns: i64| {
        use stock_symbol::{Resolution, ResolveQuery, Resolver};
        match master.resolve(&ResolveQuery::any_venue("kis", ticker, at_ns)) {
            Resolution::Resolved { instrument, .. } => Ok(instrument.as_str().to_owned()),
            other => Err(other.code().to_owned()),
        }
    };
    let outcome = runtime.block_on(run(
        &lake,
        &client,
        token,
        &planned,
        max_calls,
        deadline_ns,
        today,
        started,
        resolve,
        now_ns,
    ));
    match outcome {
        Ok(mut done) => {
            let news = std::mem::take(&mut done.news);
            let news_rows = news.len();
            let commits = match stock_analysis::company_news::commit(&lake, news) {
                Ok(commits) => commits,
                Err(e) => return lake_error(format!("company_news: {e}")),
            };
            println!(
                "{}",
                serde_json::json!({
                    "producer": "finnhub-pass", "coverage": tickers.len(),
                    "analysed": analysed_n, "interest": interest_n,
                    "grade_fill": grade_fill.is_some(),
                    "planned": done.planned, "reads": done.reads, "calls": done.calls,
                    "kept": done.kept, "empty": done.empty, "failed": done.failed,
                    "stopped": done.stopped, "left": done.left,
                    "news_rows": news_rows, "news_dropped": done.news_dropped,
                    "news_commits": commits.iter().map(|c| serde_json::json!({
                        "partition": c.partition, "generation": c.generation, "written": c.written,
                    })).collect::<Vec<_>>(),
                })
            );
            // A ticker the master does not resolve is a stated read, not a failed pass.
            let failed = done.failed.keys().any(|why| *why != "unresolved");
            if !failed && matches!(done.stopped, None | Some("DEADLINE")) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `sec-facts` (module doc, `stock_filings::sec_facts`).
fn sec_facts(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::sec_facts::{TIMEOUT, Throttle, filers, held, plan, recent_reports, run};

    let (mut data_root, mut env_file, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 6_000_usize, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-facts", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let ciks = match stock_analysis::statements::us::ciks(&lake, now) {
        Ok(ciks) => ciks,
        Err(e) => return lake_error(e.to_string()),
    };
    let filers = filers(&ciks);
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    // The filers whose last answer was not their own (`cik_mismatch`, recorded, asked again after
    // the retry days): the standing gap, in every run's summary.
    let held_mismatch = filers
        .keys()
        .filter(|cik| held.get(*cik).is_some_and(|read| read.answer == "cik_mismatch"))
        .count();
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    if dry_run {
        let asks = plan(&filers, &held, &[], today);
        let mut by_why: BTreeMap<&str, usize> = BTreeMap::new();
        for ask in &asks {
            *by_why.entry(ask.why.code()).or_default() += 1;
        }
        println!(
            "{}",
            serde_json::json!({
                "producer": "sec-facts", "instruments": ciks.len(), "filers": filers.len(),
                "held": held.len(), "planned": asks.len(), "by_why": by_why,
                "index_read": false, "dry_run": true,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-facts", "error": why})
        );
        ExitCode::from(2)
    };
    // The User-Agent is read by name — the env file's, else this process's (a user environment
    // variable on the desk PC, as the other SEC producers read it) — and goes into the requests
    // only; no line carries it.
    let Some(user_agent) = sec_user_agent(env_file.as_ref()) else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let throttle = Throttle::shared();
    let outcome = runtime.block_on(async {
        let (filings, index_calls, index_failed) =
            recent_reports(&client, &user_agent, &throttle, today).await;
        let asks = plan(&filers, &held, &filings, today);
        let budget = max_calls.saturating_sub(index_calls);
        let done = run(
            &lake,
            &client,
            &user_agent,
            &throttle,
            &asks,
            budget,
            now_ns,
        )
        .await;
        (filings.len(), index_calls, index_failed, asks, done)
    });
    let (reports, index_calls, index_failed, asks, done) = outcome;
    let mut by_why: BTreeMap<&str, usize> = BTreeMap::new();
    for ask in &asks {
        *by_why.entry(ask.why.code()).or_default() += 1;
    }
    match done {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "sec-facts", "instruments": ciks.len(), "filers": filers.len(),
                    "index_reports": reports, "index_calls": index_calls,
                    "index_failed": index_failed, "planned": done.planned, "by_why": by_why,
                    "calls": index_calls + done.calls, "facts": done.facts,
                    "no_data": done.no_data, "cik_mismatch": done.cik_mismatch,
                    "held_cik_mismatch": held_mismatch,
                    "ifrs_only": done.ifrs_only, "rows": done.rows,
                    "malformed": done.malformed, "conflicts": done.conflicts,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "commits": done.commits.len(),
                    "written": done.commits.iter().filter(|(_, w)| *w).count(),
                    "recorded": done.recorded,
                })
            );
            if done.failed.is_empty() && done.stopped.is_none() && index_failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `sec-filings` (module doc, `stock_filings::sec_filings`): exit 0 = done (a `--max-calls`,
/// `--max-mb` or deadline stop included — the rest is the next run's) · 2 = SEC refused the pace,
/// a read failed, or no User-Agent · 3 = the lake · 1 = usage.
#[allow(clippy::too_many_lines)]
fn sec_filings(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::sec_facts::{TIMEOUT, Throttle, filers};
    use stock_filings::sec_filings::{
        Ask, DAYS, Limits, Run, Why, ny_day, plan, recent_index, run,
    };

    let (mut data_root, mut env_file, mut days) = (None::<PathBuf>, None::<PathBuf>, DAYS);
    let (mut max_calls, mut max_mb, mut deadline_ns, mut dry_run) =
        (15_000_usize, 4_000_u64, None::<i64>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--days" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if (1..=3_660).contains(&value) => days = value,
                _ => {
                    eprintln!("--days needs 1..=3660; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-mb" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if value > 0 => max_mb = value,
                _ => {
                    eprintln!("--max-mb needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => deadline_ns = Some(value),
                _ => {
                    eprintln!("--deadline-ns needs a positive instant; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let started = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-filings", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let ciks = match stock_analysis::statements::us::ciks(&lake, started) {
        Ok(ciks) => ciks,
        Err(e) => return lake_error(e.to_string()),
    };
    let filers = filers(&ciks);
    let held = match stock_analysis::sec_filings::latest_reads(&lake) {
        Ok(held) => held,
        Err(e) => return lake_error(e.to_string()),
    };
    let today = ny_day(started);
    let floor = today - chrono::Duration::days(days - 1);
    let by_why = |asks: &[Ask]| {
        let mut out: BTreeMap<&str, usize> = BTreeMap::new();
        for ask in asks {
            *out.entry(ask.why.code()).or_default() += 1;
        }
        out
    };
    if dry_run {
        let asks = plan(&filers, &held, &[], today, floor);
        println!(
            "{}",
            serde_json::json!({
                "producer": "sec-filings", "instruments": ciks.len(), "filers": filers.len(),
                "held": held.len(), "floor": floor.to_string(), "planned": asks.len(),
                "by_why": by_why(&asks), "index_read": false, "dry_run": true,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-filings", "error": why})
        );
        ExitCode::from(2)
    };
    // The User-Agent is read by name — the env file's, else this process's (the open_data job
    // passes it in the environment) — and goes into the requests only; no line carries it.
    let Some(user_agent) = sec_user_agent(env_file.as_ref()) else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let throttle = Throttle::shared();
    let limits = Limits {
        max_calls,
        max_bytes: max_mb.saturating_mul(1_000_000),
        deadline_ns,
    };
    let (asks, done) = runtime.block_on(async {
        let mut counts = Run::default();
        let index = recent_index(
            &client,
            &user_agent,
            &throttle,
            today,
            &limits,
            &mut counts,
            &now_ns,
        )
        .await;
        let asks = plan(&filers, &held, &index, today, floor);
        let done = run(
            &lake,
            &client,
            &user_agent,
            &throttle,
            &asks,
            &held,
            floor,
            &limits,
            counts,
            now_ns,
            started,
        )
        .await;
        (asks, done)
    });
    match done {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "sec-filings", "instruments": ciks.len(), "filers": filers.len(),
                    "held": held.len(), "floor": floor.to_string(),
                    "index_filings": done.index_filings, "planned": done.planned,
                    "by_why": by_why(&asks),
                    "new_filing": asks.iter().filter(|a| a.why == Why::NewFiling).count(),
                    "calls": done.calls, "bytes": done.bytes, "read": done.read,
                    "pages_read": done.pages_read, "filings": done.filings,
                    "malformed": done.malformed, "not_found": done.not_found,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "commits": done.commits.len(),
                    "filings_written": done.commits.iter().filter(|c| c.1).count(),
                    "filers_written": done.commits.iter().filter(|c| c.2).count(),
                })
            );
            let capped = matches!(done.stopped, Some("MAX_CALLS" | "MAX_BYTES" | "DEADLINE"));
            if done.failed.is_empty() && (done.stopped.is_none() || capped) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `dart-statements` (module doc, `stock_filings::dart_statements`).
fn dart_statements(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::dart_statements::{DAILY_LIMIT, TIMEOUT, held, plan, run};

    let (mut data_root, mut env_file, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 2_000_usize, false);
    let mut grade_fill = None::<PathBuf>;
    let mut deadline_ns = None::<i64>;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--grade-fill" => grade_fill = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 && value <= DAILY_LIMIT => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs 1..={DAILY_LIMIT}; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) => deadline_ns = Some(value),
                None => {
                    eprintln!("--deadline-ns needs an instant (UTC ns); {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-statements", "lake_error": why})
        );
        ExitCode::from(3)
    };
    // The filers: each instrument's corp code, its fiscal month (December when the reference
    // states none — a non-December filer's quarter then asks early and is asked again).
    let mut instruments = match stock_analysis::statements::kr::corp_codes(&lake, now) {
        Ok(instruments) => instruments,
        Err(e) => return lake_error(e.to_string()),
    };
    // The grade fill (stock_analysis::grade_inputs): the file's names' filers alone, on the same plan
    // rule (their missing reports, newest deadline first); a name without a corp code counted.
    let mut grade_fill_no_corp = None::<usize>;
    if let Some(path) = &grade_fill {
        let names = match stock_filings::scope::read_symbols(path) {
            Ok(names) => names,
            Err(why) => {
                eprintln!("--grade-fill unreadable: {why}");
                return ExitCode::from(1);
            }
        };
        let wanted: std::collections::BTreeSet<&str> = names.iter().map(String::as_str).collect();
        instruments.retain(|ticker, _| wanted.contains(ticker.as_str()));
        grade_fill_no_corp = Some(wanted.len().saturating_sub(instruments.len()));
    }
    let months = match stock_analysis::read::fiscal_months_for(&lake, "KR", now, None) {
        Ok(months) => months,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut filers: BTreeMap<String, u32> = BTreeMap::new();
    let mut without_month = 0_usize;
    for (instrument, corp) in &instruments {
        match months.get(instrument) {
            Some(month) => {
                filers.insert(corp.clone(), *month);
            }
            None => {
                without_month += 1;
                filers.entry(corp.clone()).or_insert(12);
            }
        }
    }
    let held = match held(&lake) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    let asks = plan(&filers, &held, today);
    let statements = asks.iter().filter(|a| a.statements).count();
    let treasury = asks.iter().filter(|a| a.treasury).count();
    if dry_run || asks.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "dart-statements", "filers": filers.len(),
                "instruments_without_fiscal_month": without_month,
                "grade_fill_no_corp": grade_fill_no_corp,
                "held_financial": held.financial.len(), "held_treasury": held.treasury.len(),
                "held_asked": held.asked.len(), "planned": asks.len(),
                "statements_to_ask": statements, "treasury_to_ask": treasury,
                "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "dart-statements", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(TIMEOUT) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let outcome = runtime.block_on(run(
        &lake,
        &client,
        key,
        &asks,
        max_calls,
        deadline_ns,
        now_ns,
    ));
    match outcome {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "dart-statements", "filers": filers.len(),
                    "instruments_without_fiscal_month": without_month,
                    "grade_fill_no_corp": grade_fill_no_corp,
                    "planned": done.planned, "calls": done.calls,
                    "financial": done.financial, "treasury": done.treasury,
                    "asked_without_answer": done.asked, "failed": done.failed,
                    "stopped": done.stopped, "left": done.left, "written": done.written,
                })
            );
            // A deadline stop is a whole run: what was read is kept, the rest is the next run's.
            if done.failed.is_empty() && matches!(done.stopped.as_deref(), None | Some("DEADLINE"))
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `ir-notices` (module doc, `stock_filings::ir_notices`).
fn ir_notices(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::ir_notices::{
        commit, document_sha256, event, fetch_document, held, notice_of, polled, read_archive,
    };

    const DAY_NS: i64 = 86_400_000_000_000;
    let (mut data_root, mut env_file, mut days, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, 7_i64, 200_usize, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--days" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => days = value,
                _ => {
                    eprintln!("--days needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let root = data_root.join("lake").join("canonical");
    let now = now_ns();
    let from = now.saturating_sub(days.saturating_mul(DAY_NS));
    let kst_year = |at: i64| {
        use chrono::Datelike;
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at)
            .with_timezone(&chrono_tz::Asia::Seoul)
            .year()
    };
    let years: Vec<i32> = (kst_year(from)..=kst_year(now)).collect();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "ir-notices", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let polled = match polled(&root, &years) {
        Ok(polled) => polled,
        Err(why) => return lake_error(why),
    };
    let held = match held(&root, &years) {
        Ok(held) => held,
        Err(why) => return lake_error(why),
    };
    let todo: Vec<_> = polled
        .iter()
        .filter(|notice| notice.seen_ns >= from && !held.contains(&notice.rcept_no))
        .collect();
    if dry_run || todo.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "ir-notices", "days": days, "polled": polled.len(),
                "held": held.len(), "to_read": todo.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "ir-notices", "error": why})
        );
        ExitCode::from(2)
    };
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The key is read by name and goes into the request only — no line carries it.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("DISCLOSURE_ENV_FILE_UNREADABLE");
    };
    let Some(key) = file
        .get("DART_API_KEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return source_error("DISCLOSURE_DART_API_KEY_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = dart_client(Duration::from_secs(60)) else {
        return source_error("DISCLOSURE_HTTP_CLIENT");
    };
    let mut events = Vec::new();
    let mut failed: BTreeMap<String, usize> = BTreeMap::new();
    let mut calls = 0_usize;
    runtime.block_on(async {
        for notice in &todo {
            if calls >= max_calls {
                break;
            }
            if calls > 0 {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            calls += 1;
            let read = match fetch_document(&client, key, &notice.rcept_no).await {
                Ok(bytes) => {
                    read_archive(&bytes).map(|files| (files, document_sha256(&bytes), now_ns()))
                }
                Err(why) => Err(why),
            };
            match read {
                Ok((files, digest, received)) => {
                    events.push(event(notice, &notice_of(&files), &digest, received))
                }
                Err(why) => *failed.entry(why).or_default() += 1,
            }
        }
    });
    let unread = events
        .iter()
        .filter(|event| event.quality != "HEALTHY")
        .count();
    match commit(&root, &events, false) {
        Ok(writes) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "ir-notices", "days": days, "polled": polled.len(),
                    "held": held.len(), "to_read": todo.len(), "calls": calls,
                    "read": events.len() - unread, "unread": unread, "failed": failed,
                    "left": todo.len() - calls,
                    "partitions": writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "offered": w.offered, "added": w.added,
                        "held": w.held, "generation": w.generation,
                    })).collect::<Vec<_>>(),
                })
            );
            if failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `sec-nport` (module doc, `stock_filings::nport_run`).
fn sec_nport(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::nport_run::{RunOptions, TIMEOUT, run};
    use stock_filings::sec_facts::Throttle;
    use stock_filings::sec_nport::parse_quarter;
    use stock_filings::sec_quarters::{NPORT_BACKFILL, NPORT_MAX_PER_RUN};

    let mut options = RunOptions {
        data_root: PathBuf::new(),
        period: None,
        received: false,
        force_merge: false,
        zip: None,
        backfill: NPORT_BACKFILL,
        max_per_run: NPORT_MAX_PER_RUN,
        keep_cache: false,
        dry_run: false,
    };
    let (mut data_root, mut env_file) = (None::<PathBuf>, None::<PathBuf>);
    let mut taxonomy = None::<PathBuf>;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--taxonomy" => taxonomy = args.next().map(PathBuf::from),
            "--period" => match args.next().as_deref().and_then(parse_quarter) {
                Some(quarter) => options.period = Some(quarter),
                None => {
                    eprintln!("--period needs a quarter like 2026q3; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--zip" => options.zip = args.next().map(PathBuf::from),
            "--backfill-quarters" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) => options.backfill = value,
                None => {
                    eprintln!("--backfill-quarters needs a number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-quarters" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => options.max_per_run = value,
                _ => {
                    eprintln!("--max-quarters needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--keep-cache" => options.keep_cache = true,
            "--received" => options.received = true,
            "--force-merge" => options.force_merge = true,
            "--dry-run" => options.dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    if options.received && options.period.is_some() {
        eprintln!("--received and --period name different quarters; {USAGE}");
        return ExitCode::from(1);
    }
    if options.zip.is_some() && options.period.is_none() {
        eprintln!("--zip needs --period; {USAGE}");
        return ExitCode::from(1);
    }
    options.data_root = data_root;
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-nport", "error": why})
        );
        ExitCode::from(2)
    };
    // The User-Agent is read by name and goes into the requests only — no line carries it. The
    // env file's when it has one, else this process's (a user environment variable on the desk
    // PC, as the Python open_data wrapper reads it).
    let from_file = env_file
        .as_ref()
        .and_then(|path| stock_stream::config::EnvFile::read(path).ok())
        .and_then(|file| file.get("SEC_USER_AGENT").map(str::to_string));
    let Some(user_agent) = from_file
        .or_else(|| std::env::var("SEC_USER_AGENT").ok())
        .map(|ua| ua.trim().to_string())
        .filter(|ua| !ua.is_empty() && !ua.contains(['\r', '\n']))
    else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let canonical = options.data_root.join("lake").join("canonical");
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Us,
    ) {
        Ok(master) if !master.events().is_empty() => master,
        Ok(_) => {
            println!(
                "{}",
                serde_json::json!({"producer": "sec-nport", "lake_error": "US symbol master not committed"})
            );
            return ExitCode::from(3);
        }
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({"producer": "sec-nport", "lake_error": e.to_string()})
            );
            return ExitCode::from(3);
        }
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let throttle = Throttle::shared();
    let report = runtime.block_on(run(
        &options,
        &client,
        &user_agent,
        &throttle,
        &master,
        now_ns,
    ));
    let quarters: Vec<serde_json::Value> = report
        .quarters
        .iter()
        .map(|one| {
            serde_json::json!({
                "data_set": one.quarter, "revision": one.revision,
                "available_basis": one.available_basis,
                "submissions": one.load.submissions, "winners": one.load.winners,
                "replaced": one.load.losers, "holding_rows": one.load.holding_rows,
                "funds": one.funds, "holding_tickers": one.holding_tickers.0,
                "holding_tickers_resolved": one.holding_tickers.1, "edges": one.edges.edges,
                "writes": one.writes.iter().map(|w| serde_json::json!({
                    "partition": w.partition, "offered": w.offered, "added": w.added,
                    "revised": w.revised, "held": w.held, "known_release": w.known_release,
                    "generation": w.generation,
                })).collect::<Vec<_>>(),
                "contributions": serde_json::json!({
                    "filings": one.contributions.filings, "issuers": one.contributions.issuers,
                    "issuers_resolved": one.contributions.resolved,
                    "writes": one.contribution_writes.iter().map(|w| serde_json::json!({
                        "partition": w.partition, "added": w.added, "held": w.held,
                        "conflicts": w.conflicts, "known_release": w.known_release,
                        "generation": w.generation,
                    })).collect::<Vec<_>>(),
                }),
                "exit": one.exit, "error": one.error, "manifest": one.manifest,
            })
        })
        .collect();
    // The sector positioning follows a run that committed parts (its own exit beside the run's).
    let committed = report.quarters.iter().any(|one| {
        one.contribution_writes
            .iter()
            .any(|w| w.generation.is_some())
    });
    let (sector_flow, sector_exit) = if committed && !options.dry_run {
        sector_run(&options.data_root, taxonomy, None, false)
    } else {
        (serde_json::Value::Null, 0)
    };
    let exit = report.exit.max(sector_exit);
    println!(
        "{}",
        serde_json::json!({
            "producer": "sec-nport", "dry_run": options.dry_run, "notes": report.notes,
            "class_tickers": report.class_tickers.0, "fund_series": report.class_tickers.1,
            "quarters": quarters, "sector_flow": sector_flow, "exit": exit,
            "error": report.error,
        })
    );
    ExitCode::from(exit)
}

/// The sector positioning of `data_root`'s lakes (`stock_analysis::nport_sector::run`): its
/// outcome as JSON and an exit (0, or 3 when it did not complete).
fn sector_run(
    data_root: &std::path::Path,
    taxonomy: Option<PathBuf>,
    as_of_ns: Option<i64>,
    dry_run: bool,
) -> (serde_json::Value, u8) {
    use stock_analysis::nport_sector::{SectorRun, TAXONOMY_FILE, run};

    let taxonomy = taxonomy.unwrap_or_else(|| {
        data_root
            .parent()
            .unwrap_or_else(|| std::path::Path::new(""))
            .join(TAXONOMY_FILE)
    });
    let canonical = data_root.join("lake").join("canonical");
    let analysis = data_root.join("lake").join("analysis");
    let scratch = data_root.join("state").join("open_data").join("sec_nport");
    let job = SectorRun {
        canonical: &canonical,
        analysis: &analysis,
        taxonomy: &taxonomy,
        scratch: &scratch,
        as_of_ns,
        dry_run,
        computed_at_ns: now_ns(),
    };
    match run(&job) {
        Ok(outcome) => (
            serde_json::to_value(&outcome).unwrap_or(serde_json::Value::Null),
            0,
        ),
        Err(e) => (
            serde_json::json!({"error": e.to_string(), "taxonomy": taxonomy.display().to_string()}),
            3,
        ),
    }
}

/// `kis-etf-holdings` (module doc, `stock_filings::kis_etf_holdings`).
fn kis_etf_holdings(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::kis_etf_holdings::{MAX_CALLS, plan, read_today, run, universe};
    use stock_stream::rest::{KisRest, RestConfig};

    let mut rest = RestConfig::default();
    let (mut data_root, mut env_file, mut max_calls, mut dry_run) =
        (None::<PathBuf>, None::<PathBuf>, MAX_CALLS, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--token-cache-dir" => rest.token_cache_dir = args.next().map(PathBuf::from),
            "--rest-rate" => match args.next().and_then(|v| v.parse::<u32>().ok()) {
                Some(rate) if rate > 0 => rest.rate_per_sec = rate,
                _ => {
                    eprintln!("--rest-rate needs a positive rate; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let canonical = data_root.join("lake").join("canonical");
    let analysis = data_root.join("lake").join("analysis");
    let now = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "kis-etf-holdings", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Kr,
    ) {
        Ok(master) if !master.events().is_empty() => master,
        Ok(_) => return lake_error("KR symbol master not committed".to_string()),
        Err(e) => return lake_error(e.to_string()),
    };
    let found = universe(&master, now);
    drop(master);
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    let day = stock_analysis::time::date32(today);
    let read = match read_today(&analysis, day) {
        Ok(read) => read,
        Err(why) => return lake_error(why),
    };
    let planned = plan(&found, &read, max_calls);
    if dry_run || planned.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "kis-etf-holdings", "day": today.to_string(),
                "etfs": found.etfs.len(), "listings": found.listings.len(),
                "read_today": read.len(), "planned": planned.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "kis-etf-holdings", "error": why})
        );
        ExitCode::from(2)
    };
    if rest.token_cache_dir.is_none() {
        eprintln!("--token-cache-dir required (the collector's shared token cache); {USAGE}");
        return ExitCode::from(1);
    }
    let Some(env_file) = env_file else {
        eprintln!("--env-file required; {USAGE}");
        return ExitCode::from(1);
    };
    // The keys are read by name and go into the client only — no line carries them. The second
    // quote key (SB-42) when configured, else the first: the data reads stay off the collector's.
    let Ok(file) = stock_stream::config::EnvFile::read(&env_file) else {
        return source_error("KIS_ENV_FILE_UNREADABLE");
    };
    let credentials = match stock_stream::config::StreamCredentials::all_from_env_file(&file) {
        Ok(mut all) => match all.pop() {
            Some(last) => last,
            None => return source_error("KIS_QUOTE_KEY_MISSING"),
        },
        Err(e) => return source_error(e.code()),
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let mut api = match KisRest::new(&credentials, &rest) {
        Ok(api) => api,
        Err(e) => return source_error(e.code()),
    };
    let outcome = runtime.block_on(run(&mut api, &analysis, &found, &planned, day, now));
    match outcome {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "kis-etf-holdings", "day": today.to_string(),
                    "key": credentials.namespace().code(), "etfs": found.etfs.len(),
                    "planned": done.planned, "calls": done.calls, "read": done.read,
                    "empty": done.empty, "short": done.short, "components": done.components,
                    "resolved": done.resolved, "failed": done.failed, "stopped": done.stopped,
                    "generations": done.generations, "sample": done.sample,
                })
            );
            if done.stopped.is_none() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// `nport-sector` (module doc, `stock_analysis::nport_sector`).
fn nport_sector(mut args: impl Iterator<Item = String>) -> ExitCode {
    let (mut data_root, mut taxonomy) = (None::<PathBuf>, None::<PathBuf>);
    let (mut as_of_ns, mut dry_run) = (None::<i64>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--taxonomy" => taxonomy = args.next().map(PathBuf::from),
            "--as-of-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) => as_of_ns = Some(value),
                None => {
                    eprintln!("--as-of-ns needs a number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let (outcome, exit) = sector_run(&data_root, taxonomy, as_of_ns, dry_run);
    println!(
        "{}",
        serde_json::json!({
            "producer": "nport-sector", "dry_run": dry_run, "outcome": outcome, "exit": exit,
        })
    );
    ExitCode::from(exit)
}

/// `nport-quarters migrate|retire` (module doc, `stock_filings::nport_quarters`).
fn nport_quarters(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::nport_quarters::{migrate, read_record, retire};

    let Some(action) = args.next() else {
        eprintln!("nport-quarters needs migrate or retire; {USAGE}");
        return ExitCode::from(1);
    };
    let (mut data_root, mut dry_run) = (None::<PathBuf>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--dry-run" if action == "migrate" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("canonical");
    let now = now_ns();
    match action.as_str() {
        "migrate" => match migrate(&lake, now, dry_run) {
            Ok(report) => {
                let proven = report.parity.values().all(|ok| *ok);
                println!(
                    "{}",
                    serde_json::json!({
                        "producer": "nport-quarters", "action": "migrate", "dry_run": dry_run,
                        "years": report.years, "rows": report.rows, "undated": report.undated,
                        "quarters": report.quarters.iter().map(|(partition, (added, already, generation))| {
                            serde_json::json!({"partition": partition, "added": added,
                                "already": already, "generation": generation})
                        }).collect::<Vec<_>>(),
                        "amendments_across_quarters": report.amendments.iter().map(|(series, period, filings)| {
                            serde_json::json!({"series": series, "report_date": period, "filings": filings})
                        }).collect::<Vec<_>>(),
                        "parity": report.parity,
                        "record": read_record(&lake).ok().map(|r| r.years),
                    })
                );
                if report.undated > 0 || !proven {
                    ExitCode::from(2)
                } else {
                    ExitCode::SUCCESS
                }
            }
            Err(why) => {
                println!(
                    "{}",
                    serde_json::json!({"producer": "nport-quarters", "action": "migrate", "lake_error": why})
                );
                ExitCode::from(3)
            }
        },
        "retire" => match retire(&lake, now) {
            Ok(done) => {
                println!(
                    "{}",
                    serde_json::json!({
                        "producer": "nport-quarters", "action": "retire",
                        "retired": done.iter().map(|(year, outcome)| match outcome {
                            Ok(r) => serde_json::json!({"partition": year, "generation": r.generation,
                                "retired_at_ns": r.retired_at_ns}),
                            Err(why) => serde_json::json!({"partition": year, "error": why}),
                        }).collect::<Vec<_>>(),
                        "record": read_record(&lake).ok().map(|r| r.years),
                    })
                );
                ExitCode::SUCCESS
            }
            Err(why) => {
                println!(
                    "{}",
                    serde_json::json!({"producer": "nport-quarters", "action": "retire", "error": why})
                );
                if why.starts_with("parity not proven") {
                    ExitCode::from(2)
                } else {
                    ExitCode::from(3)
                }
            }
        },
        other => {
            eprintln!("nport-quarters {other}: migrate or retire; {USAGE}");
            ExitCode::from(1)
        }
    }
}

/// `sec-documents` (module doc, `stock_filings::sec_documents`): exit 0 = done (a `--max-calls`,
/// `--max-mb` or deadline stop included — the rest is the next run's; a file SEC does not have or
/// one over the size guard is recorded, not a failure) · 2 = SEC refused the pace, a request failed
/// otherwise, or no User-Agent · 3 = the lake · 1 = usage.
#[allow(clippy::too_many_lines)]
fn sec_documents(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::sec_documents::{plan, run};
    use stock_filings::sec_facts::{TIMEOUT, Throttle};
    use stock_filings::sec_filings::Limits;

    let (mut data_root, mut env_file, mut symbols_file) =
        (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let (mut max_calls, mut max_mb, mut deadline_ns, mut dry_run) =
        (6_000_usize, 3_000_u64, None::<i64>, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--max-mb" => match args.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(value) if value > 0 => max_mb = value,
                _ => {
                    eprintln!("--max-mb needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => deadline_ns = Some(value),
                _ => {
                    eprintln!("--deadline-ns needs a positive instant; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let (Some(data_root), Some(symbols_file)) = (data_root, symbols_file) else {
        eprintln!("--data-root and --symbols-file required; {USAGE}");
        return ExitCode::from(1);
    };
    let symbols = match stock_filings::scope::read_symbols(&symbols_file) {
        Ok(symbols) => symbols,
        Err(why) => {
            eprintln!("--symbols-file unreadable: {why}");
            return ExitCode::from(1);
        }
    };
    let lake = data_root.join("lake").join("analysis");
    let started = now_ns();
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-documents", "lake_error": why})
        );
        ExitCode::from(3)
    };
    let ciks = match stock_analysis::statements::us::ciks(&lake, started) {
        Ok(ciks) => ciks,
        Err(e) => return lake_error(e.to_string()),
    };
    let mut filers: Vec<i64> = Vec::new();
    let mut without_cik = 0_usize;
    for symbol in &symbols {
        match ciks.get(symbol) {
            Some(cik) if !filers.contains(cik) => filers.push(*cik),
            Some(_) => {}
            None => without_cik += 1,
        }
    }
    let records = match stock_analysis::sec_documents::read_records(&lake, &filers) {
        Ok(records) => records,
        Err(e) => return lake_error(e.to_string()),
    };
    if dry_run || filers.is_empty() {
        let planned = match plan(&lake, &filers, &records, started) {
            Ok(planned) => planned,
            Err(why) => return lake_error(why),
        };
        println!(
            "{}",
            serde_json::json!({
                "producer": "sec-documents", "symbols": symbols.len(),
                "symbols_without_cik": without_cik, "filers": planned.filers,
                "never_read": planned.never, "list_not_read": planned.list_not_read,
                "filings": planned.filings, "incomplete": planned.incomplete,
                "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-documents", "error": why})
        );
        ExitCode::from(2)
    };
    // The User-Agent is read by name — the env file's, else this process's — and goes into the
    // requests only; no line carries it.
    let Some(user_agent) = sec_user_agent(env_file.as_ref()) else {
        return source_error("SEC_USER_AGENT_MISSING");
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        return source_error("SEC_HTTP_CLIENT");
    };
    let throttle = Throttle::shared();
    let limits = Limits {
        max_calls,
        max_bytes: max_mb.saturating_mul(1_000_000),
        deadline_ns,
    };
    match runtime.block_on(run(
        &lake,
        &client,
        &user_agent,
        &throttle,
        &filers,
        &records,
        &limits,
        now_ns,
    )) {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "sec-documents", "symbols": symbols.len(),
                    "symbols_without_cik": without_cik, "filers": done.filers,
                    "reached": done.reached, "list_not_read": done.list_not_read,
                    "filings": done.filings, "complete_before": done.complete,
                    "calls": done.calls, "bytes": done.bytes, "kept": done.kept,
                    "added": done.added, "parsed_13dg": done.parsed,
                    "not_found": done.not_found, "too_large": done.too_large,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "records": done.records,
                })
            );
            let capped = matches!(done.stopped, Some("MAX_CALLS" | "MAX_BYTES" | "DEADLINE"));
            if done.failed.is_empty() && (done.stopped.is_none() || capped) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

/// The name the SEC User-Agent is read by.
const SEC_AGENT_NAME: &str = "SEC_USER_AGENT";

/// The SEC User-Agent: the env file's when it has one, else this process's (a user environment
/// variable on the desk PC, as the Python open_data wrapper reads it) — never printed. Every SEC
/// reader takes it here (`sec-form4` and `sec-10k` read the env file alone until 2026-10-19, so a
/// User-Agent kept in the user environment stopped them with `SEC_USER_AGENT_MISSING`).
fn sec_user_agent(env_file: Option<&PathBuf>) -> Option<String> {
    sec_user_agent_from(env_file, |name| std::env::var(name).ok())
}

/// [`sec_user_agent`] over a given process-environment lookup (the tests' seam). The env file is
/// read for this one name alone ([`stock_stream::config::EnvFile::read_only`]): no other value of
/// the file — the data jobs pass `env\trade.env` — is parsed into this process.
fn sec_user_agent_from(
    env_file: Option<&PathBuf>,
    process: impl FnOnce(&str) -> Option<String>,
) -> Option<String> {
    let from_file = env_file
        .and_then(|path| stock_stream::config::EnvFile::read_only(path, &[SEC_AGENT_NAME]).ok())
        .and_then(|file| file.get(SEC_AGENT_NAME).map(str::to_string));
    from_file
        .or_else(|| process(SEC_AGENT_NAME))
        .map(|ua| ua.trim().to_string())
        .filter(|ua| !ua.is_empty() && !ua.contains(['\r', '\n']))
}

/// `sec-13f` (module doc, `stock_filings::sec_13f`).
fn sec_13f(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::nport_run::TIMEOUT;
    use stock_filings::sec_13f::{RunOptions, WINDOWS, run};
    use stock_filings::sec_facts::Throttle;

    let mut options = RunOptions {
        data_root: PathBuf::new(),
        zip: None,
        windows: WINDOWS,
        refresh: false,
        keep_cache: false,
        dry_run: false,
    };
    let (mut data_root, mut env_file) = (None::<PathBuf>, None::<PathBuf>);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--zip" => options.zip = args.next().map(PathBuf::from),
            "--windows" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => options.windows = value,
                _ => {
                    eprintln!("--windows needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--refresh" => options.refresh = true,
            "--keep-cache" => options.keep_cache = true,
            "--dry-run" => options.dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    options.data_root = data_root;
    let Some(user_agent) = sec_user_agent(env_file.as_ref()) else {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-13f", "error": "SEC_USER_AGENT_MISSING"})
        );
        return ExitCode::from(2);
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-13f", "error": "SEC_HTTP_CLIENT"})
        );
        return ExitCode::from(2);
    };
    let throttle = Throttle::shared();
    let report = runtime.block_on(run(&options, &client, &user_agent, &throttle, now_ns));
    let windows: Vec<serde_json::Value> = report
        .windows
        .iter()
        .map(|one| {
            let r = &one.rejected;
            serde_json::json!({
                "window": one.window, "url": one.url, "revision": one.revision,
                "known_release": one.known_release, "filings": one.filings,
                "info_lines": one.lines, "staged_lines": one.staged,
                "holdings": one.write.holdings, "buckets": one.write.buckets,
                "buckets_written": one.write.written, "buckets_held": one.write.held,
                "filings_generation": one.write.filings_generation,
                "rejected": {
                    "invalid_cik": r.invalid_cik, "unknown_accession": r.unknown_accession,
                    "invalid_cusip": r.invalid_cusip, "non_share": r.non_share,
                    "put_call": r.put_call, "invalid_amount": r.invalid_amount,
                    "sum_out_of_range": r.sum_out_of_range,
                },
                "exit": one.exit, "error": one.error,
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({
            "producer": "sec-13f", "dry_run": options.dry_run, "notes": report.notes,
            "windows": windows, "exit": report.exit, "error": report.error,
        })
    );
    ExitCode::from(report.exit)
}

/// `sec-ftd` (module doc, `stock_filings::sec_ftd`).
fn sec_ftd(mut args: impl Iterator<Item = String>) -> ExitCode {
    use stock_filings::nport_run::TIMEOUT;
    use stock_filings::sec_facts::Throttle;
    use stock_filings::sec_ftd::{HALVES, RunOptions, run};

    let mut options = RunOptions {
        data_root: PathBuf::new(),
        zip: None,
        halves: HALVES,
        refresh: false,
        dry_run: false,
    };
    let (mut data_root, mut env_file) = (None::<PathBuf>, None::<PathBuf>);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--env-file" => env_file = args.next().map(PathBuf::from),
            "--zip" => options.zip = args.next().map(PathBuf::from),
            "--halves" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => options.halves = value,
                _ => {
                    eprintln!("--halves needs a positive number; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--refresh" => options.refresh = true,
            "--dry-run" => options.dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    options.data_root = data_root;
    let Some(user_agent) = sec_user_agent(env_file.as_ref()) else {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-ftd", "error": "SEC_USER_AGENT_MISSING"})
        );
        return ExitCode::from(2);
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let Ok(client) = reqwest::Client::builder().timeout(TIMEOUT).build() else {
        println!(
            "{}",
            serde_json::json!({"producer": "sec-ftd", "error": "SEC_HTTP_CLIENT"})
        );
        return ExitCode::from(2);
    };
    let throttle = Throttle::shared();
    let report = runtime.block_on(run(&options, &client, &user_agent, &throttle, now_ns));
    let halves: Vec<serde_json::Value> = report
        .halves
        .iter()
        .map(|one| {
            serde_json::json!({
                "half": one.half, "revision": one.revision,
                "available_basis": one.available_basis, "known_release": one.known_release,
                "members": one.members, "lines": one.lines, "rows": one.rows,
                "skipped": one.skipped, "generation": one.generation, "written": one.written,
                "exit": one.exit, "error": one.error,
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({
            "producer": "sec-ftd", "dry_run": options.dry_run, "notes": report.notes,
            "halves": halves, "exit": report.exit, "error": report.error,
        })
    );
    ExitCode::from(report.exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An env file under the temporary directory, removed when dropped.
    struct EnvFixture(PathBuf);

    impl EnvFixture {
        fn new(name: &str, text: &str) -> EnvFixture {
            let path = std::env::temp_dir().join(format!(
                "stock-filings-{name}-{}-{}.env",
                std::process::id(),
                now_ns()
            ));
            std::fs::write(&path, text).expect("write the fixture env file");
            EnvFixture(path)
        }
    }

    impl Drop for EnvFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn the_user_agent_falls_back_to_the_process_environment() {
        // The data jobs' env file without the name (the desk PC keeps it in the user environment):
        // sec-form4 / sec-10k read it from the process, as the other SEC readers do.
        let env = EnvFixture::new("ua-absent", "DART_API_KEY=k\nKIS_QUOTE_APP_KEY=q\n");
        let asked = std::cell::RefCell::new(Vec::new());
        let agent = sec_user_agent_from(Some(&env.0), |name| {
            asked.borrow_mut().push(name.to_owned());
            Some("  Stockbot ops ops@example.com ".to_owned())
        });
        assert_eq!(agent.as_deref(), Some("Stockbot ops ops@example.com"));
        assert_eq!(asked.into_inner(), vec![SEC_AGENT_NAME.to_owned()]);
        // No env file at all, and an env file that cannot be read: the process's too.
        assert_eq!(
            sec_user_agent_from(None, |_| Some("A a@example.com".to_owned())).as_deref(),
            Some("A a@example.com")
        );
        let missing = std::env::temp_dir().join("stock-filings-no-such-file.env");
        assert_eq!(
            sec_user_agent_from(Some(&missing), |_| Some("B b@example.com".to_owned())).as_deref(),
            Some("B b@example.com")
        );
    }

    #[test]
    fn the_env_file_user_agent_comes_first_and_a_bad_one_is_refused() {
        let env = EnvFixture::new("ua-present", "SEC_USER_AGENT=File f@example.com\n");
        assert_eq!(
            sec_user_agent_from(Some(&env.0), |_| Some("Process p@example.com".to_owned()))
                .as_deref(),
            Some("File f@example.com")
        );
        // Neither place has it; a blank value is none.
        let empty = EnvFixture::new("ua-empty", "DART_API_KEY=k\n");
        assert_eq!(sec_user_agent_from(Some(&empty.0), |_| None), None);
        assert_eq!(sec_user_agent_from(None, |_| Some("   ".to_owned())), None);
        // A line break would split the request header: refused.
        assert_eq!(
            sec_user_agent_from(None, |_| Some("A\r\nX: y".to_owned())),
            None
        );
    }

    /// The OpenDART handshake over [`dart_client`] (network, no key). Without a key the server
    /// answers with redirects to its error page — an HTTP answer, so the TLS handshake completed.
    /// Before the OS TLS every call failed in the handshake (rustls has no RSA key exchange, the only
    /// kind the server takes). `cargo test -p stock-filings --bin stock-filings -- --ignored dart_client`.
    #[test]
    #[ignore = "network: opendart.fss.or.kr"]
    fn dart_client_completes_the_opendart_handshake() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = super::dart_client(std::time::Duration::from_secs(30)).expect("client");
        let answer = runtime.block_on(async {
            client
                .get("https://opendart.fss.or.kr/api/list.json")
                .send()
                .await
        });
        match answer {
            Ok(response) => assert!(response.status().is_success(), "HTTP {}", response.status()),
            Err(error) => assert!(
                error.is_redirect(),
                "not an HTTP answer (connect/TLS failure): {error:?}"
            ),
        }
    }
}
