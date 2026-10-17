//! The `analysis_scores` job in Rust (`scripts/ops/data_jobs/analysis_scores.py`, retired — memory
//! inventory #7 stage 2): every stored analysis of a market, laid over stage 1 as the desk shows it
//! ([`crate::read::lay_over`]), scored against the market's other stored analyses
//! ([`super::document::score_document`]) and kept in the analysis lake `analysis_scores`
//! ([`crate::scores::put`]: the old and new documents go to `analysis_scores_history` first).
//!
//! **Batch** ([`run`] without symbols), per market:
//!
//! 1. The input key — every `analysis_deep` bucket's committed generation, the stage-1 snapshot
//!    key and the two formula revisions — is read **before** the documents and compared with the
//!    one the last batch left at `<data-root>/state/analysis_scores/<M>.batch_key.json`; the same
//!    key skips the market (same inputs, same documents) and keeps the failures it had. `force`
//!    does not look at it.
//! 2. Stage 1 is taken once ([`Layer::load`], one snapshot for both passes): a snapshot whose key
//!    is not the input key's (stage 1 committed between the two reads) fails the market for this
//!    batch and leaves the key unwritten — the next batch scores it on the new stage 1. (The Python
//!    job laid each bucket over whatever stage 1 was current and checked the key per bucket; one
//!    snapshot makes a move inside the run impossible.)
//! 3. Pass 1 walks the 32 buckets one at a time and keeps only the comparison summary of each laid
//!    document (the peers, [`super::peers::build`]) — with `commit`, kept for the request path at
//!    `<data-root>/state/analysis_scores/<M>.peers.parquet` ([`super::peers`]); pass 2 walks them
//!    again, scores each document of the bucket against all the market's peers and commits that
//!    bucket once. The memory held is one bucket's documents plus the summaries.
//! 4. A document is skipped when its stored score has both revisions, a financial comparison, the
//!    same two fingerprints (`file_sha256` = the stored deep text, `document_sha256` = the laid
//!    text) and the same verdict digest (`metric_evaluations.digest` — it moves when a peer's value
//!    does). Otherwise it is scored; one that cannot be laid over stage 1, parsed, passed through
//!    the contract ([`super::contract`]) or scored is a failure with its reason in the log.
//! 5. The key is written after the market's last bucket, with the market's failure count.
//!
//! **On request** ([`run`] with symbols — `analysis_requests.py` after it stores an analysis): the
//! same peers as a full read of the whole market — taken from the kept peers when they rest on the
//! current stage-1 key and formula revision, only the buckets that moved since read again (the
//! staleness rule is [`super::peers`]'s), else read whole and kept again — only those instruments'
//! documents and stored scores read, the same per-document rule, one commit; the batch key is
//! neither read nor written.
//!
//! Exit (the data jobs' `_refdata` codes): 0 done · 3 something failed (a document, a bucket read, a
//! moved stage 1 — also the failures a skipped market kept) · 4 a lake write failed (the run stops
//! there; the buckets committed before it stay — each commit is atomic, the next run is idempotent).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};
use stock_lake::analysis_schema::ANALYSIS_DEEP_DATASET;
use stock_lake::layout;

use super::document::{self, Fingerprints, financial_comparison_revision, formula_revision};
use super::iso_date;
use super::metric_evaluations::PeerSummary;
use super::peers::{self, Artifact, Refresh};
use crate::deep::{self, DEEP_BUCKETS};
use crate::docstore::sha256_hex;
use crate::error::Result;
use crate::evaluate::SectorIndex;
use crate::read::{self, Snapshot, UniverseCache};
use crate::scores::{self, ScoreRow};
use crate::time::{iso_utc, market_tz};

/// The job name: the writer label of the stored rows (`producer:analysis_scores`), the state and
/// log folders.
pub const JOB: &str = "analysis_scores";

/// Days of dated job logs kept (`_logkeep.KEEP_DAYS`).
pub const KEEP_LOG_DAYS: i64 = 90;

/// The stage-1 layer of one market for one run: the snapshot every document of the run is laid
/// over, and its key (`read::stage1_key_text`; `None` before stage 1 ever committed).
pub struct Layer {
    key: Option<String>,
    snapshot: Option<Arc<Snapshot>>,
}

impl Layer {
    /// The newest committed stage-1 snapshot of `market`: whole ([`UniverseCache`]) for `scope`
    /// `None`, only the rows of the instruments `scope` names otherwise
    /// ([`Snapshot::load_for`] — the request path's, over peers a whole snapshot at the same key
    /// built).
    ///
    /// # Errors
    ///
    /// Stage 1 could not be read.
    pub fn load(lake: &Path, market: &str, scope: Option<&[String]>) -> Result<Layer> {
        let snapshot = match scope {
            None => UniverseCache::global().snapshot(lake, market)?,
            Some(ids) => Snapshot::load_for(lake, market, ids)?.map(Arc::new),
        };
        Ok(Layer {
            key: snapshot.as_ref().map(|s| s.key_text()),
            snapshot,
        })
    }

    /// A layer with key `key` and no rows: every document is laid alone ([`read::deep_alone`]) —
    /// a market stage 1 has nothing for, and a test's stand-in for a snapshot that moved.
    pub fn without_rows(key: Option<String>) -> Layer {
        Layer {
            key,
            snapshot: None,
        }
    }

    /// The snapshot's key.
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// `text` (the stored deep document of `symbol`) laid over this layer, or why not.
    ///
    /// # Errors
    ///
    /// Why there is no laid document ([`read::lay_over`]).
    pub fn lay(&self, symbol: &str, text: String) -> std::result::Result<String, String> {
        read::lay_over(self.snapshot.as_deref(), symbol, text)
    }
}

/// Where a run takes each market's stage-1 layer from — [`Layer::load`] in the job: the market and
/// the instruments the layer must hold (`None` = the whole snapshot).
pub type Stage1<'a> = &'a dyn Fn(&Path, &str, Option<&[String]>) -> Result<Layer>;

/// What one run is asked to do.
#[derive(Clone, Debug)]
pub struct Options {
    /// The data root: `state/analysis_scores/<M>.batch_key.json`.
    pub data_root: PathBuf,
    /// The analysis lake (`<data-root>/lake/analysis`).
    pub lake: PathBuf,
    /// `KR` · `US`, in order.
    pub markets: Vec<String>,
    /// Score only these instruments (on request), else every stored analysis (the batch).
    pub symbols: Option<Vec<String>>,
    /// Write the score documents and the batch key; without it the run only counts.
    pub commit: bool,
    /// Ignore the batch key and the per-document skip.
    pub force: bool,
    /// The run's clock (each document's `generated_at_utc`, the key's `written_at_utc`), UTC ns.
    pub now_ns: i64,
}

/// How one requested document ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A new score document (stored, or with `commit` off would have been).
    Written,
    /// The stored score already rests on the same inputs.
    Skipped,
    /// It could not be scored (the reason is in the log).
    Failed,
    /// Scored, but the lake write failed.
    WriteError,
}

impl Outcome {
    /// `written` · `skipped` · `failed` · `write_error` (`analysis_scores.score_symbols`).
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Written => "written",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
            Outcome::WriteError => "write_error",
        }
    }
}

/// What one run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Documents written (or, without `commit`, that would be).
    pub written: usize,
    /// Documents unchanged.
    pub skipped: usize,
    /// Failures: documents, bucket reads, moved stage-1 snapshots, and the failures a skipped
    /// market's last batch had.
    pub failed: usize,
    /// A lake write failed (the run stopped there).
    pub write_failed: bool,
    /// On request: each requested instrument's outcome, as asked — `(market, symbol, outcome)`.
    pub outcomes: Vec<(String, String, Outcome)>,
}

impl Report {
    /// The job's exit code: 4 a write failed · 3 something failed · 0 done.
    pub fn exit_code(&self) -> u8 {
        if self.write_failed {
            4
        } else if self.failed > 0 {
            3
        } else {
            0
        }
    }
}

/// The first `limit` characters of `text` (`str(exc)[:limit]`).
fn clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

// ── the input key ──────────────────────────────────────────────────────────────────────────

/// Where the market's batch key is kept.
pub fn batch_key_path(data_root: &Path, market: &str) -> PathBuf {
    data_root
        .join("state")
        .join(JOB)
        .join(format!("{market}.batch_key.json"))
}

/// The market's input key: `{"deep_generations": [[bucket, generation]], "stage1": key, the two
/// revisions}` (`analysis_scores.batch_key`).
///
/// # Errors
///
/// A bucket's or stage 1's committed generation could not be read.
pub fn batch_key(lake: &Path, market: &str) -> Result<Value> {
    let root = lake
        .join(ANALYSIS_DEEP_DATASET)
        .join(format!("market={market}"));
    let mut names: Vec<String> = match std::fs::read_dir(root) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("bucket="))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    names.sort();
    let mut generations = Vec::with_capacity(names.len());
    for name in names {
        let dir = layout::partition_dir(
            lake,
            ANALYSIS_DEEP_DATASET,
            &format!("market={market}/{name}"),
        )?;
        let generation = layout::read_current(&dir)?;
        generations.push(json!([name, generation]));
    }
    let stage1 = read::stage1_key(lake, market)?
        .map(|(date, generations)| read::stage1_key_text(&date, generations));
    Ok(json!({
        "deep_generations": generations,
        "stage1": stage1,
        "formula_revision": formula_revision(),
        "financial_comparison_revision": financial_comparison_revision(),
    }))
}

/// A JSON file, or `None` when it is missing or unreadable (`rd.read_json`).
fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes `value` beside `path` and renames it over (a reader sees the old file or the new one).
fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, document::document_text(value))?;
    std::fs::rename(tmp, path)
}

// ── one document ───────────────────────────────────────────────────────────────────────────

/// How [`score_one`] ended.
enum Scored {
    Written(Value),
    Skipped,
    Failed,
}

/// A stored field's text.
fn text_of(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// The stored score rests on these inputs (`score_one`'s skip rule).
fn unchanged(old: &Value, fingerprints: Fingerprints<'_>, digest: &Value) -> bool {
    let analysis = old.get("analysis");
    text_of(old.get("formula_revision")) == Some(formula_revision())
        && text_of(old.get("financial_comparison_revision"))
            == Some(financial_comparison_revision())
        && old
            .get("financial_comparison")
            .is_some_and(Value::is_object)
        && text_of(analysis.and_then(|a| a.get("file_sha256"))) == Some(fingerprints.file_sha256)
        && text_of(analysis.and_then(|a| a.get("document_sha256")))
            == Some(fingerprints.document_sha256)
        && old.get("metric_evaluations").and_then(|m| m.get("digest")) == Some(digest)
}

/// The inputs of one document's scoring.
struct Item<'a> {
    /// `<M>_<S>.json`.
    name: &'a str,
    /// The laid text, or why there is none.
    laid: &'a std::result::Result<String, String>,
    /// sha256 of the stored deep text.
    file_sha256: &'a str,
    /// The stored score document, when it is a JSON object.
    old: Option<&'a Value>,
}

/// The market's comparison peers.
struct Peers {
    summaries: Vec<PeerSummary>,
    index: SectorIndex,
}

impl Peers {
    /// The peers `artifact` holds, in the full read's order, with their sector index.
    fn of(artifact: &Artifact) -> Peers {
        let summaries = artifact.summaries();
        let index = SectorIndex::new(&summaries);
        Peers { summaries, index }
    }
}

/// Keeps `artifact` for the request path (with `commit` only); a failure is logged — the next
/// request reads the market whole — never counted against the documents.
fn keep_peers(options: &Options, market: &str, artifact: &Artifact, log: &mut dyn FnMut(&str)) {
    if !options.commit {
        return;
    }
    let path = peers::path(&options.data_root, market);
    if let Err(error) = peers::write(&path, artifact) {
        log(&format!(
            "{market} 비교 동료 보관본 쓰기 실패 — {}",
            clip(&error.to_string(), 200)
        ));
    }
}

/// `score_one`: one laid document → its score document, `Skipped`, or `Failed` (reason logged).
fn score_one(
    item: &Item<'_>,
    peers: &Peers,
    generated_at: &str,
    force: bool,
    log: &mut dyn FnMut(&str),
) -> Scored {
    let name = item.name;
    let text = match item.laid {
        Ok(text) => text,
        Err(why) => {
            log(&format!("{name} 1단 위에 겹치지 못함 — {why}"));
            return Scored::Failed;
        }
    };
    let doc: Value = match serde_json::from_str(text) {
        Ok(doc) => doc,
        Err(error) => {
            log(&format!(
                "{name} 판정 불가 — JSON 아님: {}",
                clip(&error.to_string(), 160)
            ));
            return Scored::Failed;
        }
    };
    let evaluations = match document::evaluate_metrics(&doc, &peers.summaries, &peers.index) {
        Ok(evaluations) => evaluations,
        Err(error) => {
            log(&format!(
                "{name} 판정 불가 — {}",
                clip(&error.to_string(), 160)
            ));
            return Scored::Failed;
        }
    };
    let document_sha256 = sha256_hex(text.as_bytes());
    let fingerprints = Fingerprints {
        file_sha256: item.file_sha256,
        document_sha256: &document_sha256,
    };
    if !force
        && item
            .old
            .is_some_and(|old| unchanged(old, fingerprints, &evaluations["digest"]))
    {
        return Scored::Skipped;
    }
    let scored = match document::score_document(&doc, fingerprints, generated_at, evaluations) {
        Ok(scored) => scored,
        Err(error) => {
            log(&format!(
                "{name} 계산 불가 — {}",
                clip(&error.to_string(), 160)
            ));
            return Scored::Failed;
        }
    };
    let (market, symbol) = (
        scored["market"].as_str().unwrap_or("None"),
        scored["symbol"].as_str().unwrap_or("None"),
    );
    if format!("{market}_{symbol}.json") != name {
        log(&format!(
            "{name} 정본 신원({market}/{symbol})이 저장 종목과 다름 — 건너뜀"
        ));
        return Scored::Failed;
    }
    Scored::Written(scored)
}

/// The stored score document of `symbol` among `stored`, when it is a JSON object.
fn old_document(stored: &BTreeMap<String, ScoreRow>, symbol: &str) -> Option<Value> {
    stored
        .get(symbol)
        .and_then(|row| serde_json::from_str::<Value>(&row.document).ok())
        .filter(Value::is_object)
}

/// Stores the documents scored in one bucket (or one request): one commit per touched bucket,
/// history first ([`scores::put`]). Nothing is written without `commit`.
fn flush(
    options: &Options,
    market: &str,
    pending: Vec<(String, Value)>,
) -> std::result::Result<(), String> {
    if !options.commit || pending.is_empty() {
        return Ok(());
    }
    let now = layout::now_ns().map_err(|error| error.to_string())?;
    let mut rows = Vec::with_capacity(pending.len());
    for (name, scored) in pending {
        let row = scores::score_row(
            document::document_text(&scored),
            market,
            format!("producer:{JOB}"),
            now,
        )
        .map_err(|why| format!("analysis lake refused {name}: {why}"))?;
        rows.push(row);
    }
    scores::put(&options.lake, market, rows, now)
        .map(|_| ())
        .map_err(|error| clip(&error.to_string(), 200))
}

// ── the market ─────────────────────────────────────────────────────────────────────────────

/// The batch of one market (module documentation).
fn score_market(
    options: &Options,
    market: &str,
    stage1: Stage1<'_>,
    generated_at: &str,
    report: &mut Report,
    log: &mut dyn FnMut(&str),
) {
    // The key is read before the documents: a write during the run changes it for the next batch.
    let key = match batch_key(&options.lake, market) {
        Ok(key) => Some(key),
        Err(error) => {
            log(&format!(
                "{market} 입력 열쇠를 읽지 못함 — 전체 계산 ({})",
                clip(&error.to_string(), 120)
            ));
            None
        }
    };
    let key_path = batch_key_path(&options.data_root, market);
    if let Some(key) = &key
        && !options.force
        && let Some(held) = read_json(&key_path)
        && held.get("key") == Some(key)
    {
        let kept = held.get("failed").and_then(Value::as_u64).unwrap_or(0);
        log(&format!(
            "{market} 입력 변화 없음 — 건너뜀 (직전 배치 {}, 그때 실패 {kept})",
            held.get("written_at_utc")
                .and_then(Value::as_str)
                .unwrap_or("None")
        ));
        report.failed += usize::try_from(kept).unwrap_or(usize::MAX);
        return;
    }
    let layer = match stage1(options.lake.as_path(), market, None) {
        Ok(layer) => layer,
        Err(error) => {
            log(&format!(
                "{market} 분석 lake 읽기 실패 — {}",
                clip(&error.to_string(), 200)
            ));
            report.failed += 1;
            return;
        }
    };
    if let Some(key) = &key {
        let expected = key.get("stage1").and_then(Value::as_str);
        if expected != layer.key() {
            log(&format!(
                "{market} 1단 스냅숏이 읽는 동안 바뀜({} → {}) — 다음 배치에서 다시 계산",
                expected.unwrap_or("None"),
                layer.key().unwrap_or("None")
            ));
            report.failed += 1;
            return;
        }
    }
    // Pass 1: the market's peers, one bucket's documents at a time (a document that cannot be laid
    // or is not a JSON object is not a peer; its own failure is logged in pass 2), kept for the
    // request path.
    let peers = match peers::build(&options.lake, market, &layer, &[]) {
        Ok((artifact, _)) => {
            keep_peers(options, market, &artifact, log);
            Peers::of(&artifact)
        }
        Err(error) => {
            log(&format!(
                "{market} 분석 lake 읽기 실패 — {}",
                clip(&error.to_string(), 200)
            ));
            report.failed += 1;
            return;
        }
    };
    // Pass 2: each bucket again, scored against the whole market's peers and committed.
    let mut market_failed = 0usize;
    let mut broken: Option<String> = None;
    for bucket in 0..DEEP_BUCKETS {
        let (rows, stored) = match (
            deep::latest_in_bucket(&options.lake, market, bucket),
            scores::in_bucket(&options.lake, market, bucket),
        ) {
            (Ok(rows), Ok(stored)) => (rows, stored),
            (Err(error), _) | (_, Err(error)) => {
                broken = Some(format!(
                    "분석 lake 읽기 실패 — {}",
                    clip(&error.to_string(), 200)
                ));
                break;
            }
        };
        let mut pending: Vec<(String, Value)> = Vec::new();
        for (symbol, row) in rows {
            let name = format!("{market}_{symbol}.json");
            let file_sha256 = sha256_hex(row.document.as_bytes());
            let laid = layer.lay(&symbol, row.document);
            let old = old_document(&stored, &symbol);
            let item = Item {
                name: &name,
                laid: &laid,
                file_sha256: &file_sha256,
                old: old.as_ref(),
            };
            match score_one(&item, &peers, generated_at, options.force, log) {
                Scored::Written(scored) => {
                    report.written += 1;
                    pending.push((name, scored));
                }
                Scored::Skipped => report.skipped += 1,
                Scored::Failed => market_failed += 1,
            }
        }
        if let Err(why) = flush(options, market, pending) {
            log(&format!("{market} 점수 쓰기 실패 — {why}"));
            report.failed += market_failed;
            report.write_failed = true;
            return;
        }
    }
    report.failed += market_failed;
    if let Some(broken) = broken {
        // The key stays unwritten: the next batch recomputes the market.
        log(&format!("{market} {broken}"));
        report.failed += 1;
        return;
    }
    if options.commit
        && let Some(key) = key
    {
        let held = json!({"key": key, "written_at_utc": generated_at, "failed": market_failed});
        if let Err(error) = write_json(&key_path, &held) {
            log(&format!(
                "{market} 입력 열쇠 쓰기 실패 — {}: {error}",
                key_path.display()
            ));
            report.write_failed = true;
        }
    }
}

/// On request: `symbols` of `market` (module documentation).
fn score_symbols(
    options: &Options,
    market: &str,
    symbols: &[String],
    stage1: Stage1<'_>,
    generated_at: &str,
    report: &mut Report,
    log: &mut dyn FnMut(&str),
) {
    let mut outcomes: Vec<(String, Outcome)> = Vec::with_capacity(symbols.len());
    let held = peers::read(&peers::path(&options.data_root, market))
        .map_err(|error| clip(&error.to_string(), 200));
    let read = peers::for_request(&options.lake, market, symbols, held, options.force, stage1)
        .and_then(|found| {
            let stored = scores::of(&options.lake, market, symbols)?;
            Ok((found, stored))
        });
    match read {
        Err(error) => {
            log(&format!(
                "{market} 분석 lake 읽기 실패 — {}",
                clip(&error.to_string(), 200)
            ));
            outcomes.extend(symbols.iter().map(|s| (s.clone(), Outcome::Failed)));
        }
        Ok((found, stored)) => {
            log(&format!(
                "{market} 비교 동료 — {}",
                found.refresh.describe()
            ));
            if found.refresh != Refresh::Kept {
                keep_peers(options, market, &found.artifact, log);
            }
            let peers = Peers::of(&found.artifact);
            let (layer, rows) = (found.layer, found.rows);
            let mut pending: Vec<(String, Value)> = Vec::new();
            for symbol in symbols {
                let name = format!("{market}_{symbol}.json");
                let Some(row) = rows.get(symbol) else {
                    log(&format!("{name} 정본 없음 — 점수 계산 건너뜀"));
                    outcomes.push((symbol.clone(), Outcome::Failed));
                    continue;
                };
                let file_sha256 = sha256_hex(row.document.as_bytes());
                let laid = layer.lay(symbol, row.document.clone());
                let old = old_document(&stored, symbol);
                let item = Item {
                    name: &name,
                    laid: &laid,
                    file_sha256: &file_sha256,
                    old: old.as_ref(),
                };
                let outcome = match score_one(&item, &peers, generated_at, options.force, log) {
                    Scored::Written(scored) => {
                        pending.push((name, scored));
                        Outcome::Written
                    }
                    Scored::Skipped => Outcome::Skipped,
                    Scored::Failed => Outcome::Failed,
                };
                outcomes.push((symbol.clone(), outcome));
            }
            if let Err(why) = flush(options, market, pending) {
                log(&format!("{market} 점수 쓰기 실패 — {why}"));
                report.write_failed = true;
                for (_, outcome) in &mut outcomes {
                    if *outcome == Outcome::Written {
                        *outcome = Outcome::WriteError;
                    }
                }
            }
        }
    }
    for (symbol, outcome) in outcomes {
        match outcome {
            Outcome::Written => report.written += 1,
            Outcome::Skipped => report.skipped += 1,
            Outcome::Failed => report.failed += 1,
            Outcome::WriteError => {}
        }
        report.outcomes.push((market.to_string(), symbol, outcome));
    }
}

/// Runs the batch (no `symbols`) or the on-request scoring of `options`, a market at a time;
/// `stage1` gives each market's layer ([`Layer::load`]), `log` receives the job log's lines.
pub fn run(options: &Options, stage1: Stage1<'_>, log: &mut dyn FnMut(&str)) -> Report {
    let mut report = Report::default();
    let generated_at = iso_utc(options.now_ns);
    for market in &options.markets {
        if let Err(error) = deep::check_market(market) {
            log(&format!("{market} {error}"));
            report.failed += 1;
            continue;
        }
        match &options.symbols {
            Some(symbols) => score_symbols(
                options,
                market,
                symbols,
                stage1,
                &generated_at,
                &mut report,
                log,
            ),
            None => score_market(options, market, stage1, &generated_at, &mut report, log),
        }
        if report.write_failed {
            // `return rd.EXIT_WRITE`: the run stops at the failed write.
            return report;
        }
    }
    log(&format!(
        "done 새로 씀 {} · 그대로 {} · 실패 {} · 공식 판본 {}{}",
        report.written,
        report.skipped,
        report.failed,
        formula_revision(),
        if options.commit {
            ""
        } else {
            " (dry-run — 쓰지 않음)"
        }
    ));
    report
}

// ── the job log ────────────────────────────────────────────────────────────────────────────

/// The job log (`_refdata.JobLog`): every line stamped with the UTC clock and the job, printed,
/// and — for a log opened on a file — appended to
/// `<data-root>/state/logs/analysis_scores/<label>-<date>.log` (`label` = the market, dated in its
/// time zone, or `ALL`, dated in UTC). Opening prunes that folder's dated logs older than
/// [`KEEP_LOG_DAYS`] (`_logkeep.prune_dated_logs`: by the date in the name, only names of that
/// shape).
pub struct JobLog {
    path: Option<PathBuf>,
}

impl JobLog {
    /// A log that only prints (a dry run, an on-request run whose caller keeps the lines).
    pub fn print_only() -> JobLog {
        JobLog { path: None }
    }

    /// The day's log file of `label` under `data_root`.
    pub fn open(data_root: &Path, label: &str, now_ns: i64) -> JobLog {
        let now = DateTime::<Utc>::from_timestamp_nanos(now_ns);
        let day = match market_tz(label) {
            Ok(tz) if matches!(label, "KR" | "US") => now.with_timezone(&tz).date_naive(),
            _ => now.date_naive(),
        };
        let dir = data_root.join("state").join("logs").join(JOB);
        if let Err(error) = std::fs::create_dir_all(&dir) {
            eprintln!("[{JOB}] log folder {}: {error}", dir.display());
        }
        prune_dated_logs(&dir, now.date_naive(), KEEP_LOG_DAYS);
        JobLog {
            path: Some(dir.join(format!("{label}-{}.log", day.format("%Y-%m-%d")))),
        }
    }

    /// One message (each of its lines stamped).
    pub fn line(&self, message: &str) {
        let stamp = Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
        let trimmed = message.trim_end_matches('\n');
        let mut lines: Vec<String> = trimmed
            .lines()
            .map(|part| format!("{stamp} [{JOB}] {part}"))
            .collect();
        if lines.is_empty() {
            lines.push(format!("{stamp} [{JOB}] "));
        }
        let text = lines.join("\n");
        if let Some(path) = &self.path {
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| writeln!(file, "{text}"));
            if let Err(error) = written {
                eprintln!("[{JOB}] log {}: {error}", path.display());
            }
        }
        println!("{text}");
    }
}

/// The date of a dated log name (`[<prefix>-]<YYYY-MM-DD>.log`).
fn log_date(name: &str) -> Option<NaiveDate> {
    let stem = name.strip_suffix(".log")?;
    let split = stem.len().checked_sub(10)?;
    let (prefix, date) = (stem.get(..split)?, stem.get(split..)?);
    if !(prefix.is_empty() || (prefix.len() >= 2 && prefix.ends_with('-'))) {
        return None;
    }
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    iso_date(date)
}

/// Removes `dir`'s dated logs older than `keep_days` before `today` (failures ignored).
fn prune_dated_logs(dir: &Path, today: NaiveDate, keep_days: i64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = today - chrono::Duration::days(keep_days);
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        let dated = entry
            .file_name()
            .to_str()
            .and_then(log_date)
            .is_some_and(|day| day < cutoff);
        if dated && path.is_file() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dated_log_names_are_read_like_logkeep() {
        assert_eq!(
            log_date("KR-2026-01-02.log"),
            NaiveDate::from_ymd_opt(2026, 1, 2)
        );
        assert_eq!(
            log_date("2026-01-02.log"),
            NaiveDate::from_ymd_opt(2026, 1, 2)
        );
        assert_eq!(log_date("-2026-01-02.log"), None);
        assert_eq!(log_date("KR-2026-01-02.txt"), None);
        assert_eq!(log_date("KR-20260102.log"), None);
    }

    #[test]
    fn exit_codes_are_the_data_jobs() {
        let mut report = Report::default();
        assert_eq!(report.exit_code(), 0);
        report.failed = 1;
        assert_eq!(report.exit_code(), 3);
        report.write_failed = true;
        assert_eq!(report.exit_code(), 4);
    }
}
