//! Stage-4 read models of the 시장 후보 page (`plan/UI.md` §17): the scan
//! candidates of one market with the Rust runner's own facts about the same
//! names, the watchlist, and the screener receipts.
//!
//! | model | route | topic |
//! |---|---|---|
//! | `ui.discover.v1` | `/api/v1/discover?market=KR\|US` | `discover_kr` · `discover_us` |
//! | `ui.watchlist.v1` | `/api/v1/watchlist` | `watchlist` |
//! | `ui.screener.v1` | `/api/v1/screener` | `screener` |
//!
//! Two sources meet here, and every block says which it came from:
//!
//! * `LEGACY_IMPORT` — the Python scan export (`candidates`, `intake_funnel`,
//!   `watchlist`, `watchlist_news`, `watchlist_disclosures` sections), the US
//!   candidate file, and three files the importer does not poll, read here
//!   whole and closed at once when their length or mtime changes
//!   ([`DiscoverFiles`]): the latest core screen of each market and the
//!   latest tag-edge verdict report of each market.
//! * `RUNTIME` — the Rust runner's open candidates (`candidate_record`), read
//!   through the §16 adapter ([`super::runtime`]). A scan row names the runner
//!   candidates of the same market and symbol; the runner's own discovery
//!   list is its own block.
//!
//! A runner candidate (a scan row's `runner[]` join and the runner block's
//! rows) carries `candidate_grade`: the §3-3 grade, playbook score, breakdown
//! and §5-2 sources the runner itself decided and restated on the scenario's
//! valuation document (`composition/derive_grade.rs`) — projected, never
//! computed here.
//!
//! Nothing here scores, ranks, grades or recommends. Rows keep the producer's
//! order (KR `display_rank`, US file order), facet counts only count rows,
//! and a value no producer emits is a `gaps[]` entry with its reason.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::briefing::{self, Reasons, View, rows_of, time};
use super::envelope::SourceFile;
use super::models::ModelOutput;
use super::runtime::display::{self, Display};
use super::runtime::read::Candidate;
use super::runtime::{self, RuntimeRead};
use crate::legacy_import::py::{normalized_date, rfc3339_micros};
use crate::legacy_import::rules::text;
use crate::legacy_import::{FileMeta, SourceStatus};

/// `ui.discover.v1`.
pub const DISCOVER: &str = "ui.discover.v1";
/// `ui.watchlist.v1`.
pub const WATCHLIST: &str = "ui.watchlist.v1";
/// `ui.screener.v1`.
pub const SCREENER: &str = "ui.screener.v1";
/// `source.kind` of the two models that join the scan export and the runner.
pub const JOINED_KIND: &str = "LEGACY_IMPORT+RUNTIME";

/// `funnel.rejects_top` / `conversion.skipped_top`: the three largest.
pub const TOP_REASONS: usize = 3;
/// D4 core rows (the Python reader's `DEFAULT_DISPLAY_ROWS`).
pub const CORE_ROWS: usize = 20;
/// Watchlist news and disclosures per row (the detail pane's three).
pub const WATCH_ITEMS: usize = 3;
/// Factor-screen rows of the screener tab (the producer's `top_n` caps it).
pub const FACTOR_ROWS: usize = 50;
/// Significant tag rows of the screener tab.
pub const TAG_ROWS: usize = 10;
/// Exclusion reasons of the factor screen.
pub const EXCLUSION_ROWS: usize = 5;

/// Directories of the files [`DiscoverFiles`] reads, repository-relative.
pub const KR_CORE_DIR: &str = "data/observe/core_screen";
/// US core screen (`/api/us/screen`).
pub const US_CORE_DIR: &str = "data/us/observe/core_screen";
/// Tag-edge verdict reports (`/api/tag_edge`).
pub const VERDICT_DIR: &str = "data/learning/verdict_reports";

// ── files the importer does not poll ────────────────────────────────────────

/// The wall clock in ns — only to refuse a snapshot file stamped later than
/// the instant it was found (`AccInputBook::refresh`).
fn wall_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
        .unwrap_or(0)
}

/// One latest-file source as last read.
#[derive(Debug, Clone)]
pub struct Latest {
    /// Source name (`source.files[].name`).
    pub name: &'static str,
    /// Repository-relative path of the file read (or of the directory).
    pub path: String,
    /// `OK|MISSING|UNREADABLE`.
    pub status: SourceStatus,
    /// Why not `OK`.
    pub reason: Option<String>,
    /// What the model shows of it (`None` unless `OK`).
    pub summary: Option<Value>,
    key: Option<(String, FileMeta)>,
}

impl Latest {
    fn new(name: &'static str, dir: &str) -> Latest {
        Latest {
            name,
            path: dir.to_string(),
            status: SourceStatus::Missing,
            reason: None,
            summary: None,
            key: None,
        }
    }

    fn file(&self, missing: &str) -> SourceFile {
        SourceFile {
            name: self.name,
            path: self.path.clone(),
            mtime: None,
            status: self.status,
            blank_reason: match self.status {
                SourceStatus::Ok => None,
                SourceStatus::Missing => {
                    Some(self.reason.clone().unwrap_or_else(|| missing.to_string()))
                }
                _ => self.reason.clone(),
            },
        }
    }

    /// Re-reads the newest `<prefix>YYYY-MM-DD.json` of `dir` when its name,
    /// length or mtime changed; `summarize` reduces the parsed document.
    fn refresh(
        &mut self,
        root: &Path,
        dir: &str,
        prefix: &str,
        summarize: fn(&Value) -> Result<Value, String>,
    ) {
        let entries = match std::fs::read_dir(root.join(dir)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return self.set_missing(dir, None);
            }
            Err(error) => {
                self.path = dir.to_string();
                self.status = SourceStatus::Unreadable;
                self.reason = Some(format!("디렉터리 읽기 실패 — {error}"));
                self.summary = None;
                self.key = None;
                return;
            }
        };
        // The date in the name orders the files (`KR_2026-09-25.json`).
        let latest = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                name.strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(".json"))
                    .is_some_and(|date| {
                        normalized_date(Some(&json!(date))).as_deref() == Some(date)
                    })
            })
            .max();
        let Some(file) = latest else {
            return self.set_missing(dir, None);
        };
        let relative = format!("{dir}/{file}");
        let full: PathBuf = root.join(dir).join(&file);
        let meta = match std::fs::metadata(&full) {
            Ok(meta) => FileMeta::of(&meta),
            Err(_) => return self.set_missing(dir, None),
        };
        if self.key.as_ref() == Some(&(relative.clone(), meta)) {
            return;
        }
        self.path = relative.clone();
        // Read whole and close before parsing (a held handle blocks the
        // producer's replace on Windows — §15 D11 correction).
        let parsed = std::fs::read(&full)
            .map_err(|error| format!("읽기 실패 — {error}"))
            .and_then(|bytes| {
                serde_json::from_slice::<Value>(&bytes)
                    .map_err(|error| format!("JSON 아님 — {error}"))
            })
            .and_then(|document| summarize(&document));
        match parsed {
            Ok(summary) => {
                self.status = SourceStatus::Ok;
                self.reason = None;
                self.summary = Some(summary);
                self.key = Some((relative, meta));
            }
            Err(reason) => {
                // A failed read is not kept: the next tick tries again.
                self.status = SourceStatus::Unreadable;
                self.reason = Some(reason);
                self.summary = None;
                self.key = None;
            }
        }
    }

    fn set_missing(&mut self, dir: &str, reason: Option<String>) {
        self.path = dir.to_string();
        self.status = SourceStatus::Missing;
        self.reason = reason;
        self.summary = None;
        self.key = None;
    }
}

/// The latest core screen and tag-edge report of each market.
#[derive(Debug, Clone)]
pub struct DiscoverFiles {
    /// KR core screen (`KR_<date>.json`).
    pub kr_core: Latest,
    /// US core screen (`US_<date>.json`).
    pub us_core: Latest,
    /// KR tag-edge report (`KR_edge_<date>.json`).
    pub kr_edge: Latest,
    /// US tag-edge report (`US_edge_<date>.json`).
    pub us_edge: Latest,
    /// The HIDDEN_GEM input snapshots (`hidden_gem.rs`), opened at the first
    /// refresh.
    pub acc: Option<crate::composition::acc_inputs::AccInputBook>,
}

impl Default for DiscoverFiles {
    fn default() -> DiscoverFiles {
        DiscoverFiles {
            kr_core: Latest::new("core_screen_kr", KR_CORE_DIR),
            us_core: Latest::new("core_screen_us", US_CORE_DIR),
            kr_edge: Latest::new("tag_edge_kr", VERDICT_DIR),
            us_edge: Latest::new("tag_edge_us", VERDICT_DIR),
            acc: None,
        }
    }
}

impl DiscoverFiles {
    /// Re-reads what changed under `root`.
    pub fn refresh(&mut self, root: &Path) {
        self.kr_core.refresh(root, KR_CORE_DIR, "KR_", core_summary);
        self.us_core.refresh(root, US_CORE_DIR, "US_", core_summary);
        self.kr_edge
            .refresh(root, VERDICT_DIR, "KR_edge_", edge_summary);
        self.us_edge
            .refresh(root, VERDICT_DIR, "US_edge_", edge_summary);
        let acc = self
            .acc
            .get_or_insert_with(|| super::hidden_gem::book(root));
        // A folder that cannot be listed keeps what was read; the block says
        // "no snapshot" until one is.
        let _unlisted = acc.refresh(wall_ns());
    }

    /// What the last [`DiscoverFiles::refresh`] holds, as a comparable key:
    /// each latest file read (path, length, mtime) and the snapshots the
    /// hidden-gem book holds — a different key = something the screener
    /// reads moved.
    pub fn fingerprint(&self) -> String {
        let mut out = String::new();
        for latest in [&self.kr_core, &self.us_core, &self.kr_edge, &self.us_edge] {
            out.push_str(&format!("{:?}|{}|", latest.key, latest.status.code()));
        }
        if let Some(book) = &self.acc {
            for market in [
                stock_domain::market::MarketId::Kr,
                stock_domain::market::MarketId::Us,
            ] {
                let held = book.held(market);
                out.push_str(&format!(
                    "{}:{:p}|",
                    held.len(),
                    held.last().map_or(std::ptr::null(), std::sync::Arc::as_ptr)
                ));
            }
        }
        out
    }

    fn core(&self, market: &str) -> &Latest {
        if market == "US" {
            &self.us_core
        } else {
            &self.kr_core
        }
    }

    fn edge(&self, market: &str) -> &Latest {
        if market == "US" {
            &self.us_edge
        } else {
            &self.kr_edge
        }
    }
}

const CORE_MISSING: &str = "장기 편입(core) 스크린 결과 없음 — 스크린 작업이 이 시장을 아직 계산하지 않음";
const EDGE_MISSING: &str = "태그 edge 리포트 없음 — tag_edge 작업(scripts/ops/data_jobs/tag_edge.py)이 아직 이 시장 리포트를 쓰지 않음";
const US_EDGE_MISSING: &str = "미장 태그 edge 미생산 — 판정 코드(tag_verdict)가 국장 규칙(마감 15:30 · KR 왕복비용 · 원화 거래대금 · 국장 하위시장 스냅샷)에 묶여 있어 미장 비용·마감 규약이 정해질 때까지 만들지 않음";

/// Why a market's tag-edge report is absent (the US one is refused by design).
fn edge_missing(market: &str) -> &'static str {
    if market == "US" {
        US_EDGE_MISSING
    } else {
        EDGE_MISSING
    }
}

/// `core_screen.v1` reduced to the head and its first [`FACTOR_ROWS`] rows in
/// file order (the producer writes them ranked; this reader does not merge
/// the second, DART layer — a declared gap).
fn core_summary(document: &Value) -> Result<Value, String> {
    let doc = document.as_object().ok_or("JSON 객체가 아님")?;
    if doc.get("schema").and_then(Value::as_str) != Some("core_screen.v1") {
        return Err(format!(
            "schema 가 core_screen.v1 이 아님({})",
            text(doc.get("schema")).unwrap_or_else(|| "없음".into())
        ));
    }
    let rows: Vec<Value> = doc
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .take(FACTOR_ROWS)
        .enumerate()
        .map(|(index, row)| {
            json!({
                "position": index + 1,
                "symbol": row.get("symbol"),
                "producer_name": row.get("name"),
                "sector": row.get("sector"),
                "composite_score": row.get("composite_score"),
                "family_scores": row.get("family_scores"),
                "axis_percentiles": row.get("axis_percentiles"),
                "flags": row.get("flags"),
                "blank_reasons": row.get("blank_reasons"),
                "market_cap_usd": row.get("market_cap_usd"),
                "close": row.get("close"),
                "close_date": row.get("close_date"),
            })
        })
        .collect();
    let mut exclusions: Vec<(String, i64)> = doc
        .get("exclusion_reason_counts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(reason, count)| count.as_i64().map(|count| (reason.clone(), count)))
        .collect();
    exclusions.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let exclusion_total = exclusions.len();
    Ok(json!({
        "market": doc.get("market"),
        "trading_date": doc.get("trading_date"),
        "generated_at_utc": doc.get("generated_at_utc"),
        "universe_count": doc.get("universe_count"),
        "ranked_count": doc.get("ranked_count"),
        "top_n": doc.get("top_n"),
        "weights": doc.get("weights"),
        "design_weight_covered": doc.get("design_weight_covered"),
        "missing_design_axes": doc.get("missing_design_axes"),
        "realized_axis_exposure": doc.get("realized_axis_exposure"),
        "exclusion_top": exclusions.iter().take(EXCLUSION_ROWS).map(|(reason, count)| json!({"reason": reason, "count": count})).collect::<Vec<_>>(),
        "exclusion_reason_count": exclusion_total,
        "rows": rows,
    }))
}

/// A tag-edge report's `tag_edges` head and its significant rows.
fn edge_summary(document: &Value) -> Result<Value, String> {
    let edges = document
        .get("tag_edges")
        .and_then(Value::as_object)
        .ok_or("tag_edges 구획 없음")?;
    let significant: Vec<Value> = edges
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|row| row.get("significant").and_then(Value::as_bool) == Some(true))
        .take(TAG_ROWS)
        .map(|row| {
            json!({
                "tag": row.get("tag"),
                "family": row.get("family"),
                "n_days": row.get("n_days"),
                "treat_n": row.get("treat_n"),
                "pooled_treat_rate": row.get("pooled_treat_rate"),
                "pooled_control_rate": row.get("pooled_control_rate"),
                "edge": row.get("edge"),
                "q_value": row.get("q_value"),
            })
        })
        .collect();
    Ok(json!({
        "label": edges.get("label"),
        "fdr_method": edges.get("fdr_method"),
        "fdr_level": edges.get("fdr_level"),
        "n_tags": edges.get("n_tags"),
        "n_tags_in_fdr_family": edges.get("n_tags_in_fdr_family"),
        "n_significant": edges.get("n_significant"),
        "significant": significant,
        "blank_reason": edges.get("blank_reason"),
    }))
}

/// The date in a `<prefix>YYYY-MM-DD.json` path.
fn file_date(path: &str) -> Value {
    path.rsplit('/')
        .next()
        .and_then(|name| name.strip_suffix(".json"))
        .and_then(|stem| stem.rsplit('_').next())
        .and_then(|date| normalized_date(Some(&json!(date))))
        .map_or(Value::Null, Value::String)
}

// ── shared pieces ───────────────────────────────────────────────────────────

fn market_word(market: &str) -> &'static str {
    if market == "US" { "미장" } else { "국장" }
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

fn str_list(value: Option<&Value>) -> Value {
    Value::Array(
        value
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|item| item.is_string())
            .cloned()
            .collect(),
    )
}

fn number(value: Option<&Value>) -> Value {
    value
        .filter(|value| value.as_f64().is_some_and(f64::is_finite))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The runner's open candidates of `market` by venue symbol, or why the
/// runner cannot be asked (`None` when it cannot).
/// Open runner candidates of one market by venue symbol, each with the
/// display facts (generation 10) of the deployment holding it.
type RunnerIndex<'r> = BTreeMap<String, Vec<(&'r Candidate, Display<'r>)>>;

fn runner_index<'r>(read: &'r RuntimeRead, market: &str) -> Option<RunnerIndex<'r>> {
    if runtime::candidate_blank(read).is_some() {
        return None;
    }
    let mut index: RunnerIndex<'r> = BTreeMap::new();
    for (candidate, facts) in runtime::market_candidates(read, market, true) {
        if let Some(symbol) = read.instruments.symbol(&candidate.instrument_id) {
            index
                .entry(symbol.to_string())
                .or_default()
                .push((candidate, Display::of(Some(facts), read.now_ns())));
        }
    }
    Some(index)
}

/// A runner candidate as a scan row or a watchlist row names it, with the
/// runner's current mark of the instrument and the scenario's distances.
fn runner_join(candidate: &Candidate, display: Display<'_>) -> Value {
    let record = &candidate.record;
    let scenario = record.scenario.as_ref();
    json!({
        "candidate_id": record.id.as_str(),
        "state": record.state.code(),
        "entry_state": record.entry.map(|e| e.code()),
        "strategy_id": record.id.strategy_id(),
        "discovery_axis": record.discovery_axis.code(),
        "last_why_not": record.last_why_not,
        "wait_label": scenario.map(|s| s.coordinates().wait_label()),
        "expiry_at": scenario.and_then(|s| rfc3339_micros(s.coordinates().expiry_at_ns().div_euclid(1_000))),
        "current": display.mark(&candidate.instrument_id),
        "distance": display.distance(record.id.as_str()),
        "candidate_grade": display.candidate_grade(record.id.as_str()),
    })
}

fn runner_for(index: Option<&RunnerIndex<'_>>, symbol: Option<&str>) -> Value {
    match (index, symbol) {
        (None, _) => Value::Null,
        (Some(_), None) => Value::Array(Vec::new()),
        (Some(index), Some(symbol)) => Value::Array(
            index
                .get(symbol)
                .into_iter()
                .flatten()
                .map(|(candidate, display)| runner_join(candidate, *display))
                .collect(),
        ),
    }
}

/// `{code, count}` of the values at `key` (a list value counts each item),
/// most frequent first; a missing or `null` value counts under `null`.
fn facet(rows: &[Value], key: &str, inner: Option<&str>) -> Value {
    let mut counts: BTreeMap<Option<String>, usize> = BTreeMap::new();
    for row in rows {
        let mut value = row.get(key);
        if let (Some(inner), Some(object)) = (inner, value) {
            value = object.get(inner);
        }
        match value {
            Some(Value::Array(items)) => {
                for item in items {
                    *counts.entry(item.as_str().map(str::to_string)).or_default() += 1;
                }
            }
            Some(Value::String(code)) => *counts.entry(Some(code.clone())).or_default() += 1,
            _ => *counts.entry(None).or_default() += 1,
        }
    }
    let mut list: Vec<(Option<String>, usize)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Value::Array(
        list.into_iter()
            .map(|(code, count)| json!({"code": code, "count": count}))
            .collect(),
    )
}

// ── ui.discover.v1 ──────────────────────────────────────────────────────────

/// The scan's `scan_run_evidence` head and its rejects.
fn scan_run(evidence: Option<&Value>) -> (Value, Value, usize) {
    let Some(evidence) = evidence.and_then(Value::as_object) else {
        return (Value::Null, Value::Array(Vec::new()), 0);
    };
    let mut reasons = Reasons::default();
    let run = json!({
        "scan_run_id": evidence.get("scan_run_id"),
        "scan_profile": evidence.get("scan_profile"),
        "generator_revision": evidence.get("generator_revision"),
        "pit_cutoff": time(evidence.get("pit_cutoff"), "pit_cutoff", &mut reasons),
        "started_at": time(evidence.get("started_at"), "started_at", &mut reasons),
        "completed_at": time(evidence.get("completed_at"), "completed_at", &mut reasons),
        "blank_reason": reasons.value(),
    });
    let mut rejects: Vec<&Map<String, Value>> = evidence
        .get("rejects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    rejects.sort_by(|a, b| {
        let count =
            |row: &Map<String, Value>| row.get("count").and_then(Value::as_i64).unwrap_or(0);
        count(b).cmp(&count(a))
    });
    let total = rejects.len();
    let top = rejects
        .into_iter()
        .take(TOP_REASONS)
        .map(|row| json!({"stage": row.get("stage"), "reason_code": row.get("reason_code"), "count": row.get("count")}))
        .collect();
    (run, Value::Array(top), total)
}

fn funnel_stages(funnel: &Value) -> Value {
    Value::Array(
        [
            ("UNIVERSE", "universe_count"),
            ("FILTERED", "filtered_count"),
            ("SCOUT", "scout_count"),
            ("CANDIDATE", "candidate_count"),
        ]
        .into_iter()
        .map(|(stage, key)| json!({"stage": stage, "count": funnel.get(key).cloned().unwrap_or(Value::Null)}))
        .collect(),
    )
}

/// KR `intake_funnel` → the scenario conversion of the scan (KR only).
fn conversion(view: &View<'_>) -> (Value, Value) {
    let (section, state) = view.state("intake_funnel");
    let Some(section) = section else {
        return (
            Value::Null,
            state.get("blank_reason").cloned().unwrap_or(Value::Null),
        );
    };
    let mut skipped: Vec<(String, i64)> = section
        .get("skipped_by_reason")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(reason, count)| count.as_i64().map(|count| (reason.clone(), count)))
        .collect();
    skipped.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let by_playbook: Vec<Value> = section
        .get("intake_by_playbook")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(playbook, counts)| {
            json!({
                "playbook": playbook,
                "converted": counts.get("converted"),
                "skipped": counts.get("skipped"),
            })
        })
        .collect();
    (
        json!({
            "trading_date": section.get("trading_date"),
            "scenario_attempts": section.get("scenario_attempts"),
            "converted": section.get("converted"),
            "skipped_total": section.get("skipped_total"),
            "intake_rate": number(section.get("intake_rate")),
            "skipped_top": skipped.iter().take(TOP_REASONS).map(|(reason, count)| json!({"reason": reason, "count": count})).collect::<Vec<_>>(),
            "skipped_reason_count": skipped.len(),
            "by_playbook": by_playbook,
        }),
        Value::Null,
    )
}

/// The symbols the watchlist holds (active rows), by market when known.
fn watched(view: &View<'_>) -> Option<BTreeMap<String, bool>> {
    let section = view.section("watchlist")?;
    let mut out = BTreeMap::new();
    for row in rows_of(Some(section), "rows") {
        if let Some(symbol) = row.get("symbol").and_then(Value::as_str) {
            let active = row.get("active").and_then(Value::as_bool).unwrap_or(false);
            let entry = out.entry(symbol.to_string()).or_insert(false);
            *entry = *entry || active;
        }
    }
    Some(out)
}

/// The row's change against its reference price (`plan/UI.md` §17.1, the
/// list's 변화율): `(current − reference) / reference` in percent, rounded to
/// two decimals — both are producer prices; a missing one is `null` with the
/// reason, never 0.
fn change(current: Value, reference: Value) -> Value {
    let (current, reference) = (current.as_f64(), reference.as_f64());
    let pct = match (current, reference) {
        (Some(current), Some(reference)) if reference > 0.0 => {
            let pct = (current / reference - 1.0) * 100.0;
            // `+ 0.0`: a change that rounds to zero is 0, never a signed -0.
            pct.is_finite().then(|| (pct * 100.0).round() / 100.0 + 0.0)
        }
        _ => None,
    };
    let blank_reason = match (pct, current, reference) {
        (Some(_), _, _) => Value::Null,
        (None, None, _) => json!("현재가 없음 — 변화율을 잴 수 없음"),
        (None, _, _) => json!("기준가(스캔 때 가격) 없음 — 변화율을 잴 수 없음"),
    };
    json!({
        "pct": pct,
        "basis": "CURRENT_VS_REFERENCE",
        "blank_reason": blank_reason,
    })
}

fn kr_row(
    view: &View<'_>,
    row: &Map<String, Value>,
    runner: Option<&RunnerIndex<'_>>,
    watch: Option<&BTreeMap<String, bool>>,
) -> Value {
    let mut reasons = Reasons::default();
    let symbol = row.get("symbol").and_then(Value::as_str);
    let (name, name_reason) = view.name(Some("KR"), symbol, None);
    reasons.extend(name_reason);
    let grade = match row.get("candidate_grade") {
        Some(Value::Object(grade)) => json!({
            "grade": grade.get("grade"),
            "axes_hit": str_list(grade.get("axes_hit")),
            "axes_missing": str_list(grade.get("axes_missing")),
            "basis": grade.get("basis"),
        }),
        Some(Value::String(reason)) => {
            reasons.push(format!("등급 없음 — {reason}"));
            Value::Null
        }
        _ => Value::Null,
    };
    let levels = row
        .get("key_levels")
        .and_then(Value::as_object)
        .map(|levels| {
            json!({
                "support": number(levels.get("support")),
                "resistance": number(levels.get("resistance")),
                "prior_close": number(levels.get("prior_close")),
            })
        });
    let outcomes: Vec<Value> = row
        .get("scenario_match_set")
        .and_then(|set| set.get("outcomes"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|outcome| {
            let mut when = Reasons::default();
            json!({
                "playbook": outcome.get("playbook"),
                "strategy_id": outcome.get("strategy_id"),
                "status": outcome.get("status"),
                "rejection_reason": outcome.get("rejection_reason"),
                "entry": number(outcome.get("entry")),
                "stop": number(outcome.get("stop")),
                "target": number(outcome.get("target")),
                "valid_until": time(outcome.get("valid_until"), "valid_until", &mut when),
            })
        })
        .collect();
    let current_price_asof = time(
        row.get("current_price_asof"),
        "current_price_asof",
        &mut reasons,
    );
    if row.get("current_price").is_none_or(Value::is_null) {
        reasons.push("현재가 마크 없음");
    }
    let thesis = row
        .get("thesis_state")
        .filter(|state| !state.is_null())
        .map(|state| json!({"state": state, "days_tracked": row.get("thesis_days_tracked")}));
    json!({
        "display_rank": row.get("display_rank"),
        "rank": row.get("rank"),
        "symbol": symbol,
        "name": name,
        "market": "KR",
        "sector": null,
        "board": row.get("board"),
        "grade": grade,
        "scores": {
            "context": number(row.get("context_score")),
            "swing": number(row.get("swing_context_score")),
            "intraday": number(row.get("intraday_potential_score")),
        },
        "scan_strategy": row.get("scan_strategy"),
        "scan_strategies": str_list(row.get("scan_strategies")),
        "entry_strategy": row.get("entry_strategy"),
        "playbook": null,
        "candidate_types": str_list(row.get("candidate_types")),
        "candidate_origin": row.get("candidate_origin"),
        "style": row.get("style"),
        "sector_rs_flag": row.get("sector_rs_flag"),
        "key_levels": levels,
        "do_not_chase_above": number(row.get("do_not_chase_above")),
        "current_price": number(row.get("current_price")),
        "current_price_asof": current_price_asof,
        "current_price_stale": row.get("current_price_stale").filter(|v| v.is_boolean()),
        // The scan export's own mark of the name (KR).
        "current_price_basis": if row.get("current_price").is_none_or(Value::is_null) { Value::Null } else { json!("EXPORT_MARK") },
        "current_price_date": null,
        "industry": null,
        "reference_price": {
            "value": number(row.get("scan_price")),
            "basis": "SCAN_PRICE",
            "as_of": time(row.get("scan_price_as_of"), "scan_price_as_of", &mut reasons),
        },
        "change": change(number(row.get("current_price")), number(row.get("scan_price"))),
        "level_distance_atr": number(row.get("approach_facts").and_then(|facts| facts.get("nearest_level_dist_atr"))),
        "thesis": thesis,
        "invalidation": str_list(row.get("invalidation")),
        "match": {
            "status": row.get("scenario_match_status"),
            "outcomes": outcomes,
        },
        "missing_capabilities": str_list(row.get("missing_capabilities")),
        "risk_flags": [],
        "candidate_id": row.get("candidate_id"),
        "scan_run_id": row.get("scan_run_id"),
        "watchlisted": watch.map(|watch| symbol.is_some_and(|s| watch.get(s).copied().unwrap_or(false))),
        "runner": runner_for(runner, symbol),
        "blank_reason": reasons.value(),
    })
}

/// Facts about the US scan names that the candidate file does not carry,
/// gathered by the importer from sources the desk already reads (plan/UI.md
/// §17, 2026-09-29): the last completed daily close in the lake and the
/// atlas sector/industry of the ticker.
#[derive(Clone, Debug, Default)]
pub struct ScanExtras {
    /// `symbol → (close decimal, trade date)` — the lake's last completed daily bar.
    pub us_close: BTreeMap<String, (String, String)>,
    /// Why `us_close` holds nothing for a symbol (one reason for all).
    pub us_close_blank: Option<String>,
    /// `symbol → (sector, industry)` names from the atlas (the US member graph).
    pub us_groups: BTreeMap<String, (Option<String>, Option<String>)>,
}

/// The runner's published mark of a US ticker (any deployment naming it),
/// when it has one: `(price, as_of, stale)`.
fn us_runner_mark(read: &RuntimeRead, symbol: &str) -> Option<(f64, Value, bool)> {
    for id in read.instruments.ids_of("US", symbol) {
        for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
            let mark = Display::of(Some(facts), read.now_ns()).mark(&id);
            let price = mark
                .get("price")
                .and_then(Value::as_str)
                .and_then(|p| p.parse::<f64>().ok());
            if let Some(price) = price {
                let stale = mark.get("stale").and_then(Value::as_bool).unwrap_or(true);
                return Some((
                    price,
                    mark.get("as_of").cloned().unwrap_or(Value::Null),
                    stale,
                ));
            }
        }
    }
    None
}

fn us_row(
    view: &View<'_>,
    row: &Map<String, Value>,
    runner: Option<&RunnerIndex<'_>>,
    watch: Option<&BTreeMap<String, bool>>,
    read: &RuntimeRead,
    extras: &ScanExtras,
) -> Value {
    let mut reasons = Reasons::default();
    let symbol = row.get("symbol").and_then(Value::as_str);
    let (name, name_reason) = view.name(Some("US"), symbol, None);
    reasons.extend(name_reason);
    // The current price: the runner's mark when it tracks the ticker, else the
    // lake's last completed daily close — each labelled by its basis.
    let (current, current_asof, current_stale, current_basis, current_date) = match symbol {
        Some(s) => match us_runner_mark(read, s) {
            Some((price, as_of, stale)) => (
                json!(price),
                as_of,
                json!(stale),
                json!("RUNNER_MARK"),
                Value::Null,
            ),
            None => match extras.us_close.get(s) {
                Some((close, day)) => (
                    close.parse::<f64>().map_or(Value::Null, |c| json!(c)),
                    Value::Null,
                    Value::Null,
                    json!("LAST_DAILY_CLOSE"),
                    json!(day),
                ),
                None => {
                    reasons.push(extras.us_close_blank.clone().unwrap_or_else(|| {
                        "러너 기준가 없음 · lake 에 이 종목의 완료 일봉 없음".to_string()
                    }));
                    (
                        Value::Null,
                        Value::Null,
                        Value::Null,
                        Value::Null,
                        Value::Null,
                    )
                }
            },
        },
        None => (
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ),
    };
    reasons.push("미장 후보 파일에 시나리오 정합 결과·논지 상태 없음");
    let groups = symbol.and_then(|s| extras.us_groups.get(s));
    let sector = row
        .get("sector")
        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        .cloned()
        .or_else(|| {
            groups
                .and_then(|(sector, _)| sector.clone())
                .map(Value::String)
        })
        .unwrap_or(Value::Null);
    let industry = groups
        .and_then(|(_, industry)| industry.clone())
        .map_or(Value::Null, Value::String);
    let grade = row
        .get("candidate_grade")
        .and_then(Value::as_object)
        .map(|grade| {
            json!({
                "grade": grade.get("grade"),
                "axes_hit": str_list(grade.get("axes_hit")),
                "axes_missing": str_list(grade.get("axes_missing")),
                "basis": grade.get("basis"),
            })
        });
    let levels = row
        .get("key_levels")
        .and_then(Value::as_object)
        .map(|levels| {
            json!({
                "support": number(levels.get("support")),
                "resistance": number(levels.get("resistance")),
                "prior_close": number(levels.get("prior_close")),
            })
        });
    let evidence = row.get("candidate_evidence").and_then(Value::as_object);
    let capture = number(row.get("capture_price"));
    json!({
        "display_rank": evidence.and_then(|e| e.get("display_rank")),
        "rank": row.get("rank"),
        "symbol": symbol,
        "name": name,
        "market": "US",
        "sector": sector,
        "industry": industry,
        "board": null,
        "grade": grade,
        "scores": {
            "context": number(row.get("context_score")),
            "swing": number(row.get("swing_context_score")),
            "intraday": number(row.get("intraday_potential_score")),
        },
        "scan_strategy": null,
        "scan_strategies": str_list(row.get("allowed_playbooks")),
        "entry_strategy": null,
        "playbook": row.get("score_breakdown").and_then(|b| b.get("playbook")),
        "candidate_types": str_list(row.get("candidate_types")),
        "candidate_origin": evidence.and_then(|e| e.get("origin")),
        "style": null,
        "sector_rs_flag": null,
        "key_levels": levels,
        "do_not_chase_above": null,
        "current_price": current,
        "current_price_asof": current_asof,
        "current_price_stale": current_stale,
        "current_price_basis": current_basis,
        "current_price_date": current_date,
        "reference_price": {
            "value": capture,
            "basis": "CAPTURE_PRICE",
            "as_of": null,
        },
        "change": change(current.clone(), capture),
        "level_distance_atr": null,
        "thesis": null,
        "invalidation": [],
        "match": null,
        "missing_capabilities": str_list(evidence.and_then(|e| e.get("missing_capabilities"))),
        "risk_flags": str_list(row.get("risk_flags")),
        "candidate_id": evidence.and_then(|e| e.get("candidate_id")),
        "scan_run_id": evidence.and_then(|e| e.get("scan_run_id")),
        "watchlisted": watch.map(|watch| symbol.is_some_and(|s| watch.get(s).copied().unwrap_or(false))),
        "runner": runner_for(runner, symbol),
        "blank_reason": reasons.value(),
    })
}

/// The scan rows of `market` in the producer's order (KR `display_rank`
/// ascending, a row without one last; US file order).
fn scan_rows(
    view: &View<'_>,
    market: &str,
    runner: Option<&RunnerIndex<'_>>,
    read: &RuntimeRead,
    extras: &ScanExtras,
) -> Option<Vec<Value>> {
    let watch = watched(view);
    if market == "KR" {
        let section = view.section("candidates")?;
        let mut items = rows_of(Some(section), "items");
        items.sort_by_key(|row| {
            let rank = row.get("display_rank").and_then(Value::as_i64);
            (rank.is_none(), rank.unwrap_or(0))
        });
        Some(
            items
                .into_iter()
                .map(|row| kr_row(view, row, runner, watch.as_ref()))
                .collect(),
        )
    } else {
        let parsed = view.importer().sources.us_candidates.outcome.loaded()?;
        Some(
            parsed
                .rows
                .iter()
                .map(|row| us_row(view, row, runner, watch.as_ref(), read, extras))
                .collect(),
        )
    }
}

/// The [국장 · 미장] toggle counts: scan rows and open runner candidates of
/// each market (`null` when that source cannot be read).
fn market_counts(full: &ModelOutput, read: &RuntimeRead) -> Value {
    let mut out = Map::new();
    for market in runtime::MARKETS {
        let rows = &full.data["markets"][market];
        let scan = if rows.get("scan").is_some_and(|scan| !scan.is_null()) {
            rows.get("rows")
                .and_then(Value::as_array)
                .map_or(Value::Null, |rows| json!(rows.len()))
        } else {
            Value::Null
        };
        let runner = runtime::candidate_blank(read)
            .is_none()
            .then(|| runtime::market_candidates(read, market, true).len());
        out.insert(market.to_string(), json!({"scan": scan, "runner": runner}));
    }
    Value::Object(out)
}

/// The runner's own discovery list of `market` (its open candidates, the
/// newest discovered first) and its open lanes.
fn runner_block(
    read: &RuntimeRead,
    market: &str,
    scan_symbols: &[String],
    names: &briefing::NameIndex,
) -> Value {
    let (source, status) = read.source_block(Some(market));
    let mut out = Map::new();
    out.insert("runtime_source".into(), source);
    match runtime::candidate_blank(read) {
        Some(reason) => {
            out.insert("lanes".into(), Value::Null);
            out.insert("rows".into(), Value::Null);
            out.insert("not_in_scan".into(), Value::Null);
            out.insert("blank_reason".into(), Value::String(reason));
        }
        None => {
            let lanes = runtime::lanes_json(read, market);
            out.insert(
                "lanes".into(),
                lanes.get("open").cloned().unwrap_or(Value::Null),
            );
            let mut open = runtime::market_candidates(read, market, true);
            open.sort_by(|(a, _), (b, _)| {
                b.record
                    .created
                    .decision_at_ns()
                    .cmp(&a.record.created.decision_at_ns())
                    .then_with(|| a.record.id.as_str().cmp(b.record.id.as_str()))
            });
            let not_in_scan = open
                .iter()
                .filter(|(c, _)| {
                    read.instruments
                        .symbol(&c.instrument_id)
                        .is_none_or(|symbol| !scan_symbols.iter().any(|s| s == symbol))
                })
                .count();
            let total = open.len();
            let rows: Vec<Value> = open
                .iter()
                .take(runtime::LIST_CAP)
                .map(|(c, facts)| {
                    let mut row =
                        runtime::candidate_row(c, &read.instruments, Some(&facts.families), names);
                    let shown = Display::of(Some(facts), read.now_ns());
                    display::decorate_candidate(&mut row, shown);
                    if let Value::Object(map) = &mut row {
                        map.insert(
                            "candidate_grade".into(),
                            shown.candidate_grade(c.record.id.as_str()),
                        );
                    }
                    row
                })
                .collect();
            out.insert("rows".into(), Value::Array(rows));
            if total > runtime::LIST_CAP {
                out.insert("rows_total_count".into(), json!(total));
                out.insert("rows_truncated".into(), Value::Bool(true));
            }
            out.insert("not_in_scan".into(), json!(not_in_scan));
            out.insert(
                "blank_reason".into(),
                (status != "READY")
                    .then(|| "러너 원천이 준비되지 않음 — 원천 머리의 사유".to_string())
                    .map_or(Value::Null, Value::String),
            );
        }
    }
    Value::Object(out)
}

/// D4 — the market's core screen, its first [`CORE_ROWS`] rows.
fn core_block(view: &View<'_>, files: &DiscoverFiles, market: &str) -> Value {
    let latest = files.core(market);
    let Some(summary) = &latest.summary else {
        return json!({
            "status": latest.status.code(),
            "file": latest.path,
            "trading_date": null,
            "generated_at": null,
            "rows": null,
            "blank_reason": latest.reason.clone().unwrap_or_else(|| CORE_MISSING.to_string()),
        });
    };
    let mut reasons = Reasons::default();
    let rows: Vec<Value> = summary["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .take(CORE_ROWS)
        .map(|row| core_row(view, market, row))
        .collect();
    json!({
        "status": "PRESENT",
        "file": latest.path,
        "trading_date": summary.get("trading_date"),
        "generated_at": time(summary.get("generated_at_utc"), "generated_at_utc", &mut reasons),
        "ranked_count": summary.get("ranked_count"),
        "top_n": summary.get("top_n"),
        "rows": rows,
        "blank_reason": reasons.value(),
    })
}

fn core_row(view: &View<'_>, market: &str, row: &Value) -> Value {
    let symbol = row.get("symbol").and_then(Value::as_str);
    let (name, reason) = view.name(Some(market), symbol, row.get("producer_name"));
    json!({
        "position": row.get("position"),
        "symbol": symbol,
        "name": name,
        "sector": row.get("sector"),
        "composite_score": number(row.get("composite_score")),
        "family_scores": row.get("family_scores"),
        "flags": str_list(row.get("flags")),
        "blank_reasons": str_list(row.get("blank_reasons")),
        "blank_reason": reason,
    })
}

fn discover_gaps(market: &str) -> Vec<Value> {
    let mut gaps = vec![
        gap(
            "current_price_distance",
            "스캔 레벨까지의 현재가 거리 생산자 없음 — 스캔 시점 가까운 레벨까지 ATR 거리만(국장). 러너 후보는 runner[].distance 에 러너 기준가로 진입·손절·목표까지 거리",
        ),
        gap(
            "tags",
            "후보 행에 탐지 태그 목록 없음 — 등급 근거 축·후보 유형으로만 거른다",
        ),
        gap(
            "core_second_layer",
            "core 스크린 2층(DART 정본 재무 심화) 병합 미구현 — 1층 순서 그대로",
        ),
    ];
    if market == "KR" {
        gaps.push(gap(
            "sector",
            "국장 후보 행에 섹터 이름 없음 — 생산자는 섹터 선도·부진 표시만 싣는다",
        ));
    } else {
        gaps.push(gap(
            "live_quote",
            "미장 후보 파일에 실시간 시세 없음 — 현재가는 러너가 추적하는 종목이면 러너 기준가, 아니면 lake 의 직전 완료 일봉 종가(current_price_basis·current_price_date)",
        ));
        gaps.push(gap(
            "scenario_match",
            "미장 후보에는 시나리오 정합 결과 없음 — 스캔 전략 → 유력 진입 전략 2단 라벨은 플레이북 점수의 플레이북만",
        ));
        gaps.push(gap(
            "funnel_conversion",
            "시나리오 전환(적재·건너뜀)은 국장 전용 — 미장 깔때기는 스캔 근거만",
        ));
    }
    gaps
}

/// `ui.discover.v1` for `market` — `full` is this tick's
/// `ui.candidate_row.v1` `view=full` (its scan head and funnel are reused,
/// not recomputed).
pub fn discover(
    view: &View<'_>,
    full: &ModelOutput,
    read: &RuntimeRead,
    files: &DiscoverFiles,
    market: &str,
) -> ModelOutput {
    discover_with(view, full, read, files, market, &ScanExtras::default())
}

/// The US scan symbols of this tick's candidate file (what [`ScanExtras`]
/// is gathered for).
pub fn us_scan_symbols(view: &View<'_>) -> Vec<String> {
    view.importer()
        .sources
        .us_candidates
        .outcome
        .loaded()
        .map(|parsed| {
            parsed
                .rows
                .iter()
                .filter_map(|row| {
                    row.get("symbol")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// [`discover`] with the facts the importer gathered about the US scan names.
pub fn discover_with(
    view: &View<'_>,
    full: &ModelOutput,
    read: &RuntimeRead,
    files: &DiscoverFiles,
    market: &str,
    extras: &ScanExtras,
) -> ModelOutput {
    let names = view.names();
    let base = &full.data["markets"][market];
    let runner = runner_index(read, market);
    // No scan head = the §15 model refused the source (no export section, a
    // US file failing its identity check): no rows either.
    let rows = if base.get("scan").is_none_or(Value::is_null) {
        None
    } else {
        scan_rows(view, market, runner.as_ref(), read, extras)
    };
    let scan_symbols: Vec<String> = rows
        .iter()
        .flatten()
        .filter_map(|row| {
            row.get("symbol")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();

    // The scan head: the §15 block plus the run it came from.
    let evidence: Option<Value> = if market == "KR" {
        view.section("candidates")
            .and_then(|section| section.get("scan_run_evidence"))
            .cloned()
    } else {
        view.importer()
            .sources
            .us_candidates
            .outcome
            .loaded()
            .filter(|parsed| matches!(parsed.funnel, Ok(Some(_))))
            .and_then(|parsed| parsed.scan_run_evidence.clone())
    };
    let (run, rejects_top, rejects_total) = scan_run(evidence.as_ref());
    let scan = match base.get("scan") {
        Some(Value::Object(scan)) => {
            let mut scan = scan.clone();
            scan.insert("run".into(), run);
            if market == "KR" {
                scan.insert(
                    "grade_note".into(),
                    view.section("candidates")
                        .and_then(|s| s.get("grade_note"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            } else {
                scan.insert("grade_note".into(), Value::Null);
            }
            Value::Object(scan)
        }
        _ => Value::Null,
    };
    let funnel = match base.get("funnel") {
        Some(funnel @ Value::Object(_)) => {
            let (conversion, conversion_reason) = if market == "KR" {
                conversion(view)
            } else {
                (
                    Value::Null,
                    json!("시나리오 전환(적재·건너뜀)은 국장 전용 — 미장 깔때기는 스캔 근거만"),
                )
            };
            json!({
                "stages": funnel_stages(funnel),
                "rejects_top": rejects_top,
                "rejects_total_count": rejects_total,
                "conversion": conversion,
                "conversion_blank_reason": conversion_reason,
                "blank_reason": funnel.get("blank_reason"),
            })
        }
        _ => Value::Null,
    };
    let rows_value = rows.clone().map_or(Value::Null, Value::Array);
    let facets = rows.as_ref().map_or(Value::Null, |rows| {
        json!({
            "grade": facet(rows, "grade", Some("grade")),
            "entry_strategy": facet(rows, if market == "KR" { "entry_strategy" } else { "playbook" }, None),
            "candidate_type": facet(rows, "candidate_types", None),
            "axis_hit": facet(rows, "grade", Some("axes_hit")),
            "sector_flag": facet(rows, "sector_rs_flag", None),
            "origin": facet(rows, "candidate_origin", None),
            // 2026-09-27 (§17.1): the list filters are dropdowns over every
            // producer label a row carries — the scan strategy and the
            // scenario match status (KR; a US row carries neither, so every
            // US row counts as "값 없음").
            "scan_strategy": facet(rows, "scan_strategy", None),
            "match_status": facet(rows, "match", Some("status")),
        })
    });
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("counts".into(), market_counts(full, read));
    data.insert("scan".into(), scan);
    data.insert("funnel".into(), funnel);
    data.insert("rows".into(), rows_value);
    data.insert(
        "rows_blank_reason".into(),
        match &rows {
            None => base
                .get("blank_reason")
                .cloned()
                .filter(|reason| !reason.is_null())
                .unwrap_or_else(|| json!(format!("{} 스캔 후보 원천 없음", market_word(market)))),
            Some(_) => base.get("blank_reason").cloned().unwrap_or(Value::Null),
        },
    );
    data.insert(
        "runner_join_blank_reason".into(),
        runtime::candidate_blank(read).map_or(Value::Null, Value::String),
    );
    data.insert("facets".into(), facets);
    data.insert(
        "runner".into(),
        runner_block(read, market, &scan_symbols, names),
    );
    data.insert("core".into(), core_block(view, files, market));
    data.insert("gaps".into(), Value::Array(discover_gaps(market)));

    let mut out_files = full.files.clone();
    out_files.retain(|file| market == "US" || file.name != "us_candidates");
    out_files.push(files.core(market).file(CORE_MISSING));
    out_files.extend(read.files());
    ModelOutput {
        data: Value::Object(data),
        files: out_files,
        volatile: &[],
    }
}

// ── ui.watchlist.v1 ─────────────────────────────────────────────────────────

/// `"screener:A,B"` → `("screener", ["A", "B"])`; anything else → no split.
fn registration(reason: Option<&Value>) -> Value {
    let Some(reason) = reason.and_then(Value::as_str) else {
        return json!({"kind": null, "codes": [], "text": null});
    };
    match reason.split_once(':') {
        Some((kind, codes))
            if !kind.is_empty()
                && kind.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && !codes.is_empty() =>
        {
            json!({
                "kind": kind,
                "codes": codes.split(',').map(str::trim).filter(|c| !c.is_empty()).collect::<Vec<_>>(),
                "text": reason,
            })
        }
        _ => json!({"kind": null, "codes": [], "text": reason}),
    }
}

/// The row's market: the registration provenance, else the dictionary (KR
/// first, as the dictionary lookup orders it) — never guessed from the code.
fn watch_market(
    view: &View<'_>,
    row: &Map<String, Value>,
    symbol: Option<&str>,
) -> (Option<String>, Option<String>) {
    if let Some(market @ ("KR" | "US")) = row
        .get("registration_provenance")
        .and_then(|p| p.get("market"))
        .and_then(Value::as_str)
    {
        return (Some(market.to_string()), None);
    }
    let Some(symbol) = symbol else {
        return (None, Some("종목 코드 없음".to_string()));
    };
    match view.names().resolve(None, symbol) {
        Ok((_, market)) => (Some(market.to_string()), None),
        Err(reason) => (
            None,
            Some(format!("시장 미상 — 등록 출처에 시장 없음 · {reason}")),
        ),
    }
}

/// `ui.watchlist.v1` — both markets, rows in the producer's order.
pub fn watchlist(view: &View<'_>, read: &RuntimeRead) -> ModelOutput {
    let ctx = view.context();
    let (section, state) = view.state("watchlist");
    let (news_section, news_state) = view.state("watchlist_news");
    let (disclosure_section, disclosure_state) = view.state("watchlist_disclosures");
    let kr_runner = runner_index(read, "KR");
    let us_runner = runner_index(read, "US");

    // News and disclosures by symbol, newest first.
    let mut news: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for row in rows_of(news_section, "rows") {
        let Some(symbol) = row.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        for item in row
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
        {
            let mut reasons = Reasons::default();
            let url = item
                .get("url")
                .and_then(Value::as_str)
                .filter(|url| url.starts_with("https://"));
            news.entry(symbol.to_string()).or_default().push(json!({
                "title": item.get("title"),
                "url": url,
                "published_at": time(item.get("published_at"), "published_at", &mut reasons),
                "source": item.get("source"),
                "blank_reason": reasons.value(),
            }));
        }
    }
    let mut disclosures: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for row in rows_of(disclosure_section, "rows") {
        let Some(symbol) = row.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let mut reasons = Reasons::default();
        let url = row
            .get("source_url")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"));
        disclosures
            .entry(symbol.to_string())
            .or_default()
            .push(json!({
                "event_id": row.get("event_id"),
                "title": row.get("title"),
                "filed_date": normalized_date(row.get("filed_date")),
                "accepted_at": time(row.get("accepted_at"), "accepted_at", &mut reasons),
                "category_label": row.get("category_label"),
                "importance": row.get("importance"),
                "risk_level": row.get("risk_level"),
                "document_status": row.get("document_status"),
                "url": url,
                "blank_reason": reasons.value(),
            }));
    }
    let newest = |items: &mut Vec<Value>, key: &str| {
        items.sort_by(|a, b| {
            b[key]
                .as_str()
                .unwrap_or("")
                .cmp(a[key].as_str().unwrap_or(""))
        });
    };
    for items in news.values_mut() {
        newest(items, "published_at");
    }
    for items in disclosures.values_mut() {
        newest(items, "accepted_at");
    }

    // Today's scan rank of a watched name.
    let kr_scan: BTreeMap<String, (Value, Value)> = view
        .section("candidates")
        .map(|section| rows_of(Some(section), "items"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| {
            let symbol = row.get("symbol")?.as_str()?.to_string();
            let grade = row
                .get("candidate_grade")
                .and_then(|g| g.get("grade"))
                .cloned()
                .unwrap_or(Value::Null);
            Some((
                symbol,
                (
                    row.get("display_rank").cloned().unwrap_or(Value::Null),
                    grade,
                ),
            ))
        })
        .collect();
    let us_scan: BTreeMap<String, (Value, Value)> = view
        .importer()
        .sources
        .us_candidates
        .outcome
        .loaded()
        .map(|parsed| {
            parsed
                .rows
                .iter()
                .filter_map(|row| {
                    let symbol = row.get("symbol")?.as_str()?.to_string();
                    let grade = row
                        .get("candidate_grade")
                        .and_then(|g| g.get("grade"))
                        .cloned()
                        .unwrap_or(Value::Null);
                    Some((
                        symbol,
                        (row.get("rank").cloned().unwrap_or(Value::Null), grade),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    let rows: Option<Vec<Value>> = section.map(|section| {
        rows_of(Some(section), "rows")
            .into_iter()
            .map(|row| {
                let mut reasons = Reasons::default();
                let symbol = row.get("symbol").and_then(Value::as_str);
                let (market, market_reason) = watch_market(view, row, symbol);
                reasons.extend(market_reason);
                let (name, name_reason) = view.name(market.as_deref(), symbol, None);
                reasons.extend(name_reason);
                let price_asof = time(row.get("current_price_asof"), "current_price_asof", &mut reasons);
                let (runner, scan) = match market.as_deref() {
                    Some("KR") => (runner_for(kr_runner.as_ref(), symbol), symbol.and_then(|s| kr_scan.get(s))),
                    Some("US") => (runner_for(us_runner.as_ref(), symbol), symbol.and_then(|s| us_scan.get(s))),
                    _ => (Value::Null, None),
                };
                let symbol_news = symbol.and_then(|s| news.get(s));
                let symbol_disclosures = symbol.and_then(|s| disclosures.get(s));
                json!({
                    "symbol": symbol,
                    "name": name,
                    "market": market,
                    "active": row.get("active").filter(|v| v.is_boolean()),
                    "registered_at": normalized_date(row.get("registered_at")),
                    "last_seen": normalized_date(row.get("last_seen")),
                    "registration_source": row.get("registration_source"),
                    "registration": registration(row.get("registration_reason")),
                    "classification": row.get("classification"),
                    "action_state": row.get("action_state"),
                    "scan_strategy": row.get("scan_strategy"),
                    "price": {
                        "current": number(row.get("current_price")),
                        "change_pct": number(row.get("change_pct")),
                        "as_of": price_asof,
                        "stale": row.get("current_price_stale").filter(|v| v.is_boolean()),
                        "basis": row.get("price_basis"),
                    },
                    "news": symbol_news.map_or_else(Vec::new, |items| items.iter().take(WATCH_ITEMS).cloned().collect()),
                    "news_count": symbol_news.map_or(0, Vec::len),
                    "disclosures": symbol_disclosures.map_or_else(Vec::new, |items| items.iter().take(WATCH_ITEMS).cloned().collect()),
                    "disclosure_count": symbol_disclosures.map_or(0, Vec::len),
                    "scan": scan.map(|(rank, grade)| json!({"rank": rank, "grade": grade})),
                    "runner": runner,
                    "blank_reason": reasons.value(),
                })
            })
            .collect()
    });
    let counts = rows.as_ref().map(|rows| {
        let count = |market: Option<&str>| {
            rows.iter()
                .filter(|row| row["market"].as_str() == market)
                .count()
        };
        json!({"KR": count(Some("KR")), "US": count(Some("US")), "unknown": count(None)})
    });
    let mut news_reasons = Reasons::default();
    let news_head = json!({
        "state": news_state,
        "generated_at": time(news_section.and_then(|s| s.get("generated_at_utc")), "generated_at_utc", &mut news_reasons),
        "source": news_section.and_then(|s| s.get("source")),
        "failed_symbols": news_section.and_then(|s| s.counts.get("failed_symbols").copied()),
        "blank_reason": news_reasons.value(),
    });
    let mut data = Map::new();
    data.insert("state".into(), state);
    data.insert("news".into(), news_head);
    data.insert("disclosures".into(), json!({"state": disclosure_state}));
    data.insert("counts".into(), counts.unwrap_or(Value::Null));
    data.insert("rows".into(), rows.map_or(Value::Null, Value::Array));
    data.insert(
        "runner_join_blank_reason".into(),
        runtime::candidate_blank(read).map_or(Value::Null, Value::String),
    );
    data.insert(
        "gaps".into(),
        json!([
            gap(
                "classification_change",
                "분류 변경·삭제 — Rust 쓰기 경로 없음: §22 운영 명령은 제동·해제뿐이고, 관심종목 쓰기(set_classification·remove_registration)는 legacy Python(구 대시보드·러너 intake)에만 있음",
            ),
        ]),
    );
    let mut files = vec![super::models::surface_file(ctx)];
    files.extend(super::models::symbol_files(view.importer()));
    files.extend(read.files());
    ModelOutput {
        data: Value::Object(data),
        files,
        volatile: &[],
    }
}

// ── ui.screener.v1 ──────────────────────────────────────────────────────────

fn receipts(view: &View<'_>) -> (Value, Value) {
    let Some(section) = view.section("candidates") else {
        let (_, state) = view.state("candidates");
        return (
            Value::Null,
            state.get("blank_reason").cloned().unwrap_or(Value::Null),
        );
    };
    let Some(receipts) = section.get("screener_receipts").and_then(Value::as_object) else {
        return (
            Value::Null,
            json!("스캔 export 에 검색식 영수증(screener_receipts) 없음"),
        );
    };
    let mut reasons = Reasons::default();
    let rows: Vec<Value> = receipts
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|row| {
            json!({
                "screener": row.get("screener"),
                "hit_count": row.get("hit_count"),
                "died_count": row.get("died_count"),
                "top_death_gate": row.get("top_death_gate"),
                "top_death_count": row.get("top_death_count"),
                "death_gates": row.get("death_gates").and_then(Value::as_array).map(|gates| {
                    gates.iter().filter_map(Value::as_object).map(|g| json!({"gate": g.get("gate"), "count": g.get("count")})).collect::<Vec<_>>()
                }),
            })
        })
        .collect();
    (
        json!({
            "status": receipts.get("status"),
            "scanned_count": receipts.get("scanned_count"),
            "death_tag_count": receipts.get("death_tag_count"),
            "unknown_tags": str_list(receipts.get("unknown_tags")),
            "scan_file": section.get("latest_file"),
            "trading_date": section.get("trading_date"),
            "created_at": time(section.get("created_at_utc"), "created_at_utc", &mut reasons),
            "rows": rows,
            "blank_reason": receipts.get("blank_reason").cloned().filter(|r| !r.is_null()).or_else(|| match reasons.value() { Value::Null => None, other => Some(other) }),
        }),
        Value::Null,
    )
}

fn edge_block(files: &DiscoverFiles, market: &str) -> (Value, Value) {
    let latest = files.edge(market);
    match &latest.summary {
        None => (
            Value::Null,
            json!(
                latest
                    .reason
                    .clone()
                    .unwrap_or_else(|| edge_missing(market).to_string())
            ),
        ),
        Some(summary) => {
            let mut out = summary.as_object().cloned().unwrap_or_default();
            out.insert("file".into(), json!(latest.path));
            out.insert("report_date".into(), file_date(&latest.path));
            (Value::Object(out), Value::Null)
        }
    }
}

fn factor_block(view: &View<'_>, files: &DiscoverFiles, market: &str) -> (Value, Value) {
    let latest = files.core(market);
    let Some(summary) = &latest.summary else {
        return (
            Value::Null,
            json!(
                latest
                    .reason
                    .clone()
                    .unwrap_or_else(|| CORE_MISSING.to_string())
            ),
        );
    };
    let mut reasons = Reasons::default();
    let mut out = summary.as_object().cloned().unwrap_or_default();
    out.remove("generated_at_utc");
    out.insert(
        "generated_at".into(),
        time(
            summary.get("generated_at_utc"),
            "generated_at_utc",
            &mut reasons,
        ),
    );
    out.insert(
        "rows".into(),
        Value::Array(
            summary["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| {
                    let mut row_out = core_row(view, market, row)
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    row_out.insert(
                        "axis_percentiles".into(),
                        row.get("axis_percentiles").cloned().unwrap_or(Value::Null),
                    );
                    row_out.insert("market_cap_usd".into(), number(row.get("market_cap_usd")));
                    Value::Object(row_out)
                })
                .collect(),
        ),
    );
    out.insert("file".into(), json!(latest.path));
    out.insert("blank_reason".into(), reasons.value());
    (Value::Object(out), Value::Null)
}

/// `ui.screener.v1` — the KR screener receipts, each market's tag-edge
/// summary (significant tags only — the verification body is 복기·검증 R2)
/// and each market's factor (core) screen.
pub fn screener(view: &View<'_>, files: &DiscoverFiles) -> ModelOutput {
    let mut markets = Map::new();
    for market in runtime::MARKETS {
        let (receipts, receipts_reason) = if market == "KR" {
            receipts(view)
        } else {
            (
                Value::Null,
                json!("미장 스캔에는 검색식 영수증 생산자 없음 — 미장은 팩터 스크린 절"),
            )
        };
        let (edge, edge_reason) = edge_block(files, market);
        let (factor, factor_reason) = factor_block(view, files, market);
        let (hidden_gem, hidden_gem_reason) = match &files.acc {
            Some(book) => super::hidden_gem::block(view, book, market),
            None => (Value::Null, json!("꿀종목 입력 폴더를 아직 읽지 않음")),
        };
        markets.insert(
            market.to_string(),
            json!({
                "receipts": receipts,
                "receipts_blank_reason": receipts_reason,
                "tag_edge": edge,
                "tag_edge_blank_reason": edge_reason,
                "factor_screen": factor,
                "factor_screen_blank_reason": factor_reason,
                "hidden_gem": hidden_gem,
                "hidden_gem_blank_reason": hidden_gem_reason,
            }),
        );
    }
    let mut out_files = vec![super::models::surface_file(view.context())];
    out_files.extend(super::models::symbol_files(view.importer()));
    for (latest, market) in [(&files.kr_edge, "KR"), (&files.us_edge, "US")] {
        out_files.push(latest.file(edge_missing(market)));
    }
    for latest in [&files.kr_core, &files.us_core] {
        out_files.push(latest.file(CORE_MISSING));
    }
    if let Some(book) = &files.acc {
        for market in runtime::MARKETS {
            out_files.push(super::hidden_gem::file(book, market, view.context().now_us));
        }
    }
    ModelOutput {
        data: json!({"markets": markets}),
        files: out_files,
        volatile: &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_splits_only_a_kind_and_codes() {
        assert_eq!(
            registration(Some(&json!("screener:A_B,C"))),
            json!({"kind": "screener", "codes": ["A_B", "C"], "text": "screener:A_B,C"})
        );
        assert_eq!(
            registration(Some(&json!("수동 등록: 메모"))),
            json!({"kind": null, "codes": [], "text": "수동 등록: 메모"})
        );
        assert_eq!(registration(None)["text"], Value::Null);
    }

    #[test]
    fn facets_count_rows_and_list_items_most_frequent_first() {
        let rows = vec![
            json!({"grade": {"grade": "C", "axes_hit": ["X", "Y"]}, "t": ["P"]}),
            json!({"grade": {"grade": "B", "axes_hit": ["X"]}, "t": []}),
            json!({"grade": null, "t": ["P", "Q"]}),
            json!({"grade": {"grade": "C", "axes_hit": []}}),
        ];
        assert_eq!(
            facet(&rows, "grade", Some("grade")),
            json!([{"code": "C", "count": 2}, {"code": null, "count": 1}, {"code": "B", "count": 1}])
        );
        assert_eq!(
            facet(&rows, "grade", Some("axes_hit")),
            json!([{"code": "X", "count": 2}, {"code": null, "count": 1}, {"code": "Y", "count": 1}])
        );
        assert_eq!(
            facet(&rows, "t", None),
            json!([{"code": "P", "count": 2}, {"code": null, "count": 1}, {"code": "Q", "count": 1}])
        );
    }
}
