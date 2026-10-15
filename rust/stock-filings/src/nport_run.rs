//! `stock-filings sec-nport` — one run of the N-PORT producer ([`crate::sec_nport`]): which data
//! sets ([`crate::sec_quarters`]), each downloaded, staged, its edges committed onto their
//! filing-quarter partitions, a job manifest written, the quarter marked received.
//!
//! * Refused before any call while a `sec_nport` year partition is not yet moved into quarter
//!   partitions ([`crate::nport_quarters::pending_years`]): a re-offered edge would otherwise be
//!   written again as revision 0 beside the year partition's.
//! * The data set (`…/<YYYY>q<N>_nport.zip`, ~460 MB) streams to `<state>/open_data/sec_nport/`
//!   with its sha256 (the release revision `sec_nport:<q>:<sha 16>`) and its `Last-Modified`
//!   (the availability when not after the receipt). The staging SQLite file sits beside it; both
//!   are removed when the quarter ends (`--keep-cache` keeps the zip; a zip handed with `--zip`
//!   is never removed).
//! * Resolution through the US symbol master (`stock_symbol`, provider `kis`, at the run's
//!   start — the Python's `resolve_many`): the class tickers of `company_tickers_mf.json` once
//!   a run, each quarter's distinct holding tickers once.
//! * After the edges, the filings' parts (`nport_contributions.v1`,
//!   [`crate::nport_contributions`]) onto their filing-quarter partitions — the edges' batches
//!   are released first, so the run holds one dataset's quarter at a time.
//! * Exit: 0 = done (nothing to do included) · 2 = the source refused or did not read (a quarter
//!   that failed is not marked; the next quarter is still read) · 3 = the lake refused (the run
//!   stops) · 1 = usage.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;
use stock_symbol::{ResolveQuery, Resolver, SymbolMaster};

use crate::nport_contributions::{
    ContributionReport, ContributionWrite, commit_contributions, contribution_quarters,
    contributions, holding_tickers, stage_resolution,
};
use crate::nport_quarters::pending_years;
use crate::sec_facts::Throttle;
use crate::sec_nport::{
    DATA_SET_URL_PREFIX, EdgeReport, LISTING_URL, LoadReport, MF_TICKERS_URL, PROVIDER_VERSION,
    Quarter, QuarterWrite, SOURCE_ID, Stamps, class_tickers, commit_quarter, edge_quarters, edges,
    load, quarter_name, release_revision, resolve_funds, series_ticker_map, stage_funds,
};
use crate::sec_quarters::{QuarterLedger, plan_quarters, published_quarters};

/// The whole download's limit (the 2026q3 zip, 462 MB, read in ≈ 35 s on the desk PC).
pub const TIMEOUT: Duration = Duration::from_secs(1_800);
/// The symbol master's provider the tickers resolve as (the Python's `--symbol-provider` default).
pub const SYMBOL_PROVIDER: &str = "kis";
/// Unresolved symbols listed in a manifest (the Python's limit).
const MAX_UNRESOLVED_LINES: usize = 500;

/// What a run is asked.
#[derive(Clone, Debug)]
pub struct RunOptions {
    /// `<data>`: the lake below it (`lake/canonical`, `lake/jobs`) and the state (`state`).
    pub data_root: PathBuf,
    /// One quarter instead of the plan.
    pub period: Option<Quarter>,
    /// Every quarter the ledger lists as received, newest first, at most `max_per_run` (the
    /// parts' backfill; the ledger is not marked again).
    pub received: bool,
    /// Read a release the partitions' lineage already names (with `received`: the edges of funds
    /// the master resolves now).
    pub force_merge: bool,
    /// A local copy of `period`'s zip (a measurement or a re-run of a held file): no download,
    /// availability = the receipt (no `Last-Modified`), the ledger not marked.
    pub zip: Option<PathBuf>,
    /// Quarters before the newest listed one.
    pub backfill: usize,
    /// Quarters a run reads.
    pub max_per_run: usize,
    /// Keep the downloaded zip.
    pub keep_cache: bool,
    /// Read and count; no commit, no ledger.
    pub dry_run: bool,
}

/// One quarter's run.
#[derive(Clone, Debug, Default)]
pub struct QuarterRun {
    /// The data set.
    pub quarter: String,
    /// `sec_nport:<q>:<sha 16>`.
    pub revision: Option<String>,
    /// The availability's basis: `last_modified` or `receipt`.
    pub available_basis: Option<&'static str>,
    /// The staging counts.
    pub load: LoadReport,
    /// Fund series resolved.
    pub funds: usize,
    /// Distinct holding tickers, and how many resolved.
    pub holding_tickers: (usize, usize),
    /// The holding tickers that did not resolve (`<ticker>:<status>`).
    pub unresolved: Vec<String>,
    /// The edges made.
    pub edges: EdgeReport,
    /// Each filing-quarter partition's write.
    pub writes: Vec<QuarterWrite>,
    /// The parts made.
    pub contributions: ContributionReport,
    /// Each filing-quarter partition's write of the parts.
    pub contribution_writes: Vec<ContributionWrite>,
    /// 0 · 2 · 3.
    pub exit: u8,
    /// Why it failed.
    pub error: Option<String>,
    /// The job manifest written.
    pub manifest: Option<String>,
}

/// The run.
#[derive(Clone, Debug, Default)]
pub struct RunReport {
    /// The plan's reasons.
    pub notes: Vec<String>,
    /// Class tickers and fund series they resolve to.
    pub class_tickers: (usize, usize),
    /// Each quarter read.
    pub quarters: Vec<QuarterRun>,
    /// The worst exit.
    pub exit: u8,
    /// A refusal before any quarter.
    pub error: Option<String>,
}

/// `symbols` resolved at `at_ns` through `master`: the exactly-one answers, and the others as
/// `<symbol>:<status>` (`UNKNOWN`, `AMBIGUOUS` — the Python's unresolved lines).
pub fn resolve(
    master: &SymbolMaster,
    symbols: &[String],
    at_ns: i64,
) -> (HashMap<String, String>, Vec<String>) {
    let mut resolved = HashMap::new();
    let mut unresolved = Vec::new();
    for symbol in symbols {
        let verdict = master.resolve(&ResolveQuery::any_venue(SYMBOL_PROVIDER, symbol, at_ns));
        match verdict.instrument() {
            Some(id) => {
                resolved.insert(symbol.clone(), id.as_str().to_string());
            }
            None => unresolved.push(format!("{symbol}:{}", verdict.code())),
        }
    }
    (resolved, unresolved)
}

/// One GET of `url` (the shared SEC pace): its body, or why not.
pub(crate) async fn get(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
) -> Result<Vec<u8>, String> {
    throttle.wait().map_err(|e| format!("throttle: {e}"))?;
    let response = client
        .get(url)
        .header("User-Agent", user_agent)
        .send()
        .await
        .map_err(|e| {
            format!(
                "{url}: {}",
                if e.is_timeout() {
                    "timeout"
                } else {
                    "transport"
                }
            )
        })?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("{url}: HTTP {status}"));
    }
    response
        .bytes()
        .await
        .map(|b| b.to_vec())
        .map_err(|_| format!("{url}: body"))
}

/// A downloaded data set.
pub(crate) struct Fetched {
    /// When the body was received.
    pub(crate) received_ns: i64,
    /// Its sha256 (hex).
    pub(crate) sha256: String,
    /// Its `Last-Modified`.
    pub(crate) last_modified_ns: Option<i64>,
}

/// `url` streamed to `dest` (the shared SEC pace), hashed on the way.
pub(crate) async fn download(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
    dest: &Path,
    now_ns: &impl Fn() -> i64,
) -> Result<Fetched, String> {
    throttle.wait().map_err(|e| format!("throttle: {e}"))?;
    let mut response = client
        .get(url)
        .header("User-Agent", user_agent)
        .send()
        .await
        .map_err(|e| {
            format!(
                "{url}: {}",
                if e.is_timeout() {
                    "timeout"
                } else {
                    "transport"
                }
            )
        })?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("{url}: HTTP {status}"));
    }
    let last_modified_ns = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .and_then(|text| chrono::DateTime::parse_from_rfc2822(text).ok())
        .and_then(|at| at.timestamp_nanos_opt());
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut hash = Sha256::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("{url}: {}", if e.is_timeout() { "timeout" } else { "body" }))?
    {
        hash.update(&chunk);
        file.write_all(&chunk)
            .map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    file.sync_all()
        .map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(Fetched {
        received_ns: now_ns(),
        sha256: hex::encode(hash.finalize()),
        last_modified_ns,
    })
}

/// The sha256 (hex) of a file.
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(hex::encode(hash.finalize()))
}

/// The run (module doc). `master` = the US symbol master; `now_ns` the clock.
pub async fn run(
    options: &RunOptions,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    master: &SymbolMaster,
    now_ns: impl Fn() -> i64,
) -> RunReport {
    let mut report = RunReport::default();
    let lake = options.data_root.join("lake").join("canonical");
    let state = options.data_root.join("state");
    let cache = state.join("open_data").join(SOURCE_ID);
    let started = now_ns();
    match pending_years(&lake) {
        Ok(pending) if pending.is_empty() => {}
        Ok(pending) => {
            report.exit = 3;
            report.error = Some(format!(
                "NPORT_QUARTER_MIGRATION_PENDING: {} — stock-filings nport-quarters migrate first",
                pending.join(", ")
            ));
            return report;
        }
        Err(why) => {
            report.exit = 3;
            report.error = Some(why);
            return report;
        }
    }
    let mut ledger = None;
    let todo: Vec<Quarter> = match options.period {
        Some(quarter) => vec![quarter],
        None if options.received => match QuarterLedger::for_state(&state, SOURCE_ID) {
            Ok(book) => {
                let mut done = book.done();
                done.sort_unstable();
                done.reverse();
                done.truncate(options.max_per_run);
                report.notes.push(format!(
                    "sec_nport: 받은 분기 다시 읽기(기여 백필) {}",
                    done.iter()
                        .map(|q| quarter_name(*q))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                done
            }
            Err(why) => {
                report.exit = 3;
                report.error = Some(why);
                return report;
            }
        },
        None => {
            let page = match get(client, LISTING_URL, user_agent, throttle).await {
                Ok(page) => page,
                Err(why) => {
                    report.exit = 2;
                    report.error = Some(why);
                    return report;
                }
            };
            let html = String::from_utf8_lossy(&page);
            let book = match QuarterLedger::for_state(&state, SOURCE_ID) {
                Ok(book) => book,
                Err(why) => {
                    report.exit = 3;
                    report.error = Some(why);
                    return report;
                }
            };
            let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started)
                .with_timezone(&chrono_tz::America::New_York)
                .date_naive();
            let plan = published_quarters(&html, "/form-n-port-data-sets/", "_nport.zip").and_then(
                |published| {
                    plan_quarters(
                        SOURCE_ID,
                        &published,
                        &book.done(),
                        today,
                        options.backfill,
                        options.max_per_run,
                    )
                },
            );
            let plan = match plan {
                Ok(plan) => plan,
                Err(why) => {
                    report.exit = 2;
                    report.error = Some(why);
                    return report;
                }
            };
            report.notes = plan.notes;
            ledger = Some(book);
            plan.todo
        }
    };
    if todo.is_empty() {
        return report;
    }
    let series = match get(client, MF_TICKERS_URL, user_agent, throttle).await {
        Ok(body) => serde_json::from_slice::<Value>(&body)
            .map_err(|e| format!("company_tickers_mf.json: {e}"))
            .and_then(|value| series_ticker_map(&value)),
        Err(why) => Err(why),
    };
    let series = match series {
        Ok(series) => series,
        Err(why) => {
            report.exit = 2;
            report.error = Some(why);
            return report;
        }
    };
    let candidates = class_tickers(&series);
    let (fund_ids, _) = resolve(master, &candidates, started);
    let funds = resolve_funds(&series, &fund_ids);
    report.class_tickers = (candidates.len(), funds.len());
    for quarter in todo {
        let mut one = QuarterRun {
            quarter: quarter_name(quarter),
            ..QuarterRun::default()
        };
        let outcome = run_quarter(
            options, client, user_agent, throttle, master, &funds, quarter, &lake, &cache, started,
            &now_ns, &mut one,
        )
        .await;
        if let Err((exit, why)) = outcome {
            one.exit = exit;
            one.error = Some(why);
        }
        if !options.dry_run {
            match write_manifest(&options.data_root, &one, &report.notes, started, &now_ns) {
                Ok(path) => one.manifest = Some(path),
                Err(why) => {
                    one.exit = one.exit.max(3);
                    one.error.get_or_insert(why);
                }
            }
        }
        if one.exit == 0
            && one.manifest.is_some()
            && options.zip.is_none()
            && let Some(book) = ledger.as_mut()
            && let Err(why) = book.mark_done(quarter, now_ns())
        {
            one.exit = 3;
            one.error = Some(why);
        }
        report.exit = report.exit.max(one.exit);
        let stop = one.exit == 3;
        report.quarters.push(one);
        if stop {
            break;
        }
    }
    report
}

#[allow(clippy::too_many_arguments)]
async fn run_quarter(
    options: &RunOptions,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    master: &SymbolMaster,
    funds: &[crate::sec_nport::Fund],
    quarter: Quarter,
    lake: &Path,
    cache: &Path,
    started: i64,
    now_ns: &impl Fn() -> i64,
    one: &mut QuarterRun,
) -> Result<(), (u8, String)> {
    let name = quarter_name(quarter);
    let (zip_path, owned, fetched) = match &options.zip {
        Some(path) => {
            let sha256 = sha256_file(path).map_err(|why| (2, why))?;
            (
                path.clone(),
                false,
                Fetched {
                    received_ns: now_ns(),
                    sha256,
                    last_modified_ns: None,
                },
            )
        }
        None => {
            let dest = cache.join(format!("nport_{name}.zip"));
            let url = format!("{DATA_SET_URL_PREFIX}{name}_nport.zip");
            let fetched = download(client, &url, user_agent, throttle, &dest, now_ns)
                .await
                .map_err(|why| {
                    let _ = std::fs::remove_file(&dest);
                    (2, why)
                })?;
            (dest, !options.keep_cache, fetched)
        }
    };
    let revision = release_revision(quarter, &fetched.sha256);
    one.revision = Some(revision.clone());
    let (stamps, from_last_modified) = Stamps::of(fetched.received_ns, fetched.last_modified_ns);
    one.available_basis = Some(if from_last_modified {
        "last_modified"
    } else {
        "receipt"
    });
    let db_path = cache.join(format!("nport_{name}.sqlite"));
    let result = (|| -> Result<(), (u8, String)> {
        std::fs::create_dir_all(cache).map_err(|e| (3, format!("{}: {e}", cache.display())))?;
        let _ = std::fs::remove_file(&db_path);
        let db = rusqlite::Connection::open(&db_path)
            .map_err(|e| (3, format!("{}: {e}", db_path.display())))?;
        let file =
            File::open(&zip_path).map_err(|e| (2, format!("{}: {e}", zip_path.display())))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|_| (2, format!("{name}_nport.zip: zip 이 아니다")))?;
        one.load = load(&mut archive, &db).map_err(|why| (2, why))?;
        drop(archive);
        one.funds = funds.len();
        stage_funds(&db, funds).map_err(|why| (3, why))?;
        // Every holding ticker of the data set, resolved once: the edges' holdings (the funds'
        // subset) and the parts' instruments.
        let tickers = holding_tickers(&db).map_err(|why| (3, why))?;
        let (holdings, unresolved) = resolve(master, &tickers, started);
        one.holding_tickers = (tickers.len(), holdings.len());
        one.unresolved = unresolved;
        stage_resolution(&db, &holdings).map_err(|why| (3, why))?;
        for (target, _) in edge_quarters(&db, quarter).map_err(|why| (3, why))? {
            let mut counted = EdgeReport::default();
            let write = commit_quarter(
                lake,
                target,
                &revision,
                stamps,
                options.force_merge,
                options.dry_run,
                |sink| {
                    counted = edges(&db, target, quarter, &holdings, sink)?;
                    Ok(())
                },
            )
            .map_err(|why| (3, why))?;
            one.edges.edges += counted.edges;
            one.edges.bad_period += counted.bad_period;
            one.edges.series_with_holdings += counted.series_with_holdings;
            one.edges.resolved_holdings += counted.resolved_holdings;
            one.edges.undated_filings += counted.undated_filings;
            one.writes.push(write);
        }
        for (target, _) in contribution_quarters(&db, quarter).map_err(|why| (3, why))? {
            let mut counted = ContributionReport::default();
            let write =
                commit_contributions(lake, target, &revision, stamps, options.dry_run, |sink| {
                    counted = contributions(&db, target, quarter, sink)?;
                    Ok(())
                })
                .map_err(|why| (3, why))?;
            one.contributions.filings += counted.filings;
            one.contributions.issuers += counted.issuers;
            one.contributions.resolved += counted.resolved;
            one.contributions.undated += counted.undated;
            one.contribution_writes.push(write);
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&db_path);
    if owned {
        let _ = std::fs::remove_file(&zip_path);
    }
    result
}

/// The job manifest of one quarter (`ingest_job.v1`, the Python's fields, plus the N-PORT
/// counts) at `<data>/lake/jobs/<job_id>.json`; returns its path.
fn write_manifest(
    data_root: &Path,
    one: &QuarterRun,
    notes: &[String],
    started: i64,
    now_ns: &impl Fn() -> i64,
) -> Result<String, String> {
    let id_seed = Sha256::digest(format!("{started}:{}:{}", std::process::id(), one.quarter));
    let job_id = format!(
        "open-data-{SOURCE_ID}-{started}-{}",
        &hex::encode(id_seed)[..32]
    );
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive()
        .to_string();
    let added: usize = one.writes.iter().map(|w| w.added + w.revised).sum();
    let generations: Vec<Value> = one
        .writes
        .iter()
        .map(|w| {
            json!({
                "partition": w.partition, "offered": w.offered, "added": w.added,
                "revised": w.revised, "held": w.held, "known_release": w.known_release,
                "generation": w.generation,
            })
        })
        .collect();
    let mut unresolved: Vec<String> = one
        .unresolved
        .iter()
        .take(MAX_UNRESOLVED_LINES)
        .cloned()
        .collect();
    if one.unresolved.len() > MAX_UNRESOLVED_LINES {
        unresolved.push(format!(
            "… {} more",
            one.unresolved.len() - MAX_UNRESOLVED_LINES
        ));
    }
    let mut skipped: Vec<String> = notes.to_vec();
    skipped.push(format!(
        "sec_nport: 제출 {} · 승자 {} · 보유 행 {} · 앞선 제출 {} · 날짜 못 읽은 제출 {}",
        one.load.submissions,
        one.load.winners,
        one.load.holding_rows,
        one.load.losers,
        one.load.bad_dates
    ));
    skipped.push(format!(
        "sec_nport: 판정된 펀드 시리즈 {} · 보유를 실은 시리즈 {} · 간선 {} · 보고일 없는 보유 {} · \
         제출일 못 읽어 데이터셋 분기에 둔 간선 {}",
        one.funds,
        one.edges.series_with_holdings,
        one.edges.edges,
        one.edges.bad_period,
        one.edges.undated_filings
    ));
    let manifest = json!({
        "schema": "ingest_job.v1",
        "job_id": job_id,
        "provider": SOURCE_ID,
        "version": PROVIDER_VERSION,
        "market": MarketId::Us.code(),
        "timeframe": "relations",
        "date": date,
        "lake_root": data_root.join("lake").join("canonical").display().to_string(),
        "partition": one.writes.iter().map(|w| w.partition.clone()).collect::<Vec<_>>().join(","),
        "rows": added,
        "generation": one.writes.iter().filter_map(|w| w.generation).max(),
        "committed": one.writes.iter().any(|w| w.generation.is_some()),
        "dry_run": false,
        "started_at_ns": started,
        "finished_at_ns": now_ns(),
        "exit_code": one.exit,
        "source_revisions": one.revision.iter().collect::<Vec<_>>(),
        "id_scheme": "canonical",
        "unresolved_symbols": unresolved,
        "skipped": skipped,
        "error": one.error,
        "nport": {
            "data_set": one.quarter,
            "available_basis": one.available_basis,
            "holding_tickers": one.holding_tickers.0,
            "holding_tickers_resolved": one.holding_tickers.1,
            "edges_with_resolved_holding": one.edges.resolved_holdings,
            "writes": generations,
            "contributions": {
                "filings": one.contributions.filings,
                "issuers": one.contributions.issuers,
                "issuers_resolved": one.contributions.resolved,
                "undated": one.contributions.undated,
                "writes": one.contribution_writes.iter().map(|w| json!({
                    "partition": w.partition, "offered": w.offered, "added": w.added,
                    "held": w.held, "conflicts": w.conflicts, "known_release": w.known_release,
                    "generation": w.generation,
                })).collect::<Vec<_>>(),
            },
        },
    });
    let dir = data_root.join("lake").join("jobs");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{job_id}.json"));
    if path.exists() {
        return Err(format!("job manifest 가 이미 있다: {}", path.display()));
    }
    let staging = dir.join(format!("{job_id}.json.{}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    std::fs::write(&staging, bytes).map_err(|e| format!("{}: {e}", staging.display()))?;
    std::fs::rename(&staging, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.display().to_string())
}
