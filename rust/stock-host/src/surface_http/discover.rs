//! Stage-4 read models of the 시장 후보 page (`plan/UI.md` §17): the Rust
//! runner's own candidates of one market, the core screen and the screener blocks.
//!
//! | model | route | topic |
//! |---|---|---|
//! | `ui.discover.v1` | `/api/v1/discover?market=KR\|US` | `discover_kr` · `discover_us` |
//! | `ui.screener.v1` | `/api/v1/screener` | `screener` |
//!
//! Every block says which source it came from:
//!
//! * `RUNTIME` — the Rust runner's open candidates (`candidate_record`), read
//!   through the §16 adapter ([`super::runtime`]): the runner's own discovery
//!   list ([`runner_block`]), each row with its `candidate_grade`: the card
//!   in the runner's day record of the market's latest session
//!   (`candidate_day` · `candidate_day_names`, `analysis::bot::card_grade` —
//!   the grade the runner admits entries at, FIX-1025 C2) — projected, never
//!   computed here. A row's detail
//!   is `ui.runtime_candidate.v1`.
//! * the sources the importer does not poll ([`DiscoverFiles`]): the latest
//!   core screen of each market — the analysis lake's `core_screen` +
//!   `core_screen_rows` (`stock_analysis::core_screen`, re-read when the
//!   newest head partition's `CURRENT` changes) — and the latest tag-edge
//!   verdict report of each market (a file read whole and closed at once when
//!   its length or mtime changes).
//!
//! `ui.watchlist.v1` — the retired Python watchlist's heads — went with its sections
//! (FIX-1021 B6): the owner's interest list is `ui.interest_list.v1`.
//!
//! The retired Python display scans (KR: the `candidates` / `intake_funnel`
//! sections, frozen 2026-10-03; US: STR-25 S4) are no source of these models
//! (③, lead 6e 2026-10-14): their rank, scores, grade, funnel and screener
//! receipts were not the runner's.
//!
//! Nothing here scores, ranks, grades or recommends. The runner list keeps the
//! runner's order (newest discovered first), and a value no producer emits is
//! a `gaps[]` entry with its reason.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};
use stock_strategy::accumulate::{Evaluation, Reading, Verdict};

use super::blank;
use super::briefing::{self, Reasons, View, time};
use super::envelope::{PAGE_BUDGET, SourceFile, page_block, page_span};
use super::models::ModelOutput;
use super::runtime::display;
use super::runtime::{self, RuntimeRead};
use crate::legacy_import::rules::text;
use crate::legacy_import::{FileMeta, SourceStatus};

/// `ui.discover.v1`.
pub const DISCOVER: &str = "ui.discover.v1";
/// `ui.screener.v1`.
pub const SCREENER: &str = "ui.screener.v1";
/// `ui.screener_rows.v1` — one page of a market's 종목 발굴 rows ([`ScreenerRows`]).
pub const SCREENER_ROWS: &str = "ui.screener_rows.v1";
/// D4 core rows (the Python reader's `DEFAULT_DISPLAY_ROWS`).
pub const CORE_ROWS: usize = 20;
/// The rank at or under which a factor-screen row is in the 팩터 상위 group
/// of the 종목 발굴 screen (FIX-1021 B5).
pub const FACTOR_TOP: i64 = 50;
/// The producer flag that keeps a row out of 팩터 상위 (a holding company's
/// consolidated profit over the parent's market cap — 33 of the top 50 on
/// 2026-10-20); the row stays visible only through another group.
pub const SCALE_SUSPECT: &str = "consolidated_scale_suspect";
/// Significant tag rows of the screener tab.
pub const TAG_ROWS: usize = 10;
/// Exclusion reasons of the factor screen.
pub const EXCLUSION_ROWS: usize = 5;

/// The analysis lake the core screens live in, repository-relative.
pub const CORE_LAKE: &str = "data/lake/analysis";
/// The tag-edge stats dataset of the analysis lake (`stock-analysis tag-edge`).
pub const TAG_EDGE_DATASET: &str = "tag_edge_stats";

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

    /// Re-reads the newest stored core screen of `market` from the analysis lake under `root`
    /// when the newest head partition's `CURRENT` (its path, length or mtime) changed.
    fn refresh_core(&mut self, root: &Path, market: &str) {
        let lake = root.join(CORE_LAKE);
        let dir = format!("{CORE_LAKE}/core_screen/market={market}");
        let newest = match stock_analysis::core_screen::latest_key(&lake, market) {
            Ok(Some((partition, _generation))) => partition,
            Ok(None) => return self.set_missing(&dir, None),
            Err(error) => {
                self.path = dir;
                self.status = SourceStatus::Unreadable;
                self.reason = Some(format!("lake 읽기 실패 — {error}"));
                self.summary = None;
                self.key = None;
                return;
            }
        };
        let relative = format!("{CORE_LAKE}/core_screen/{newest}");
        let current = lake.join("core_screen").join(&newest).join("CURRENT");
        let meta = match std::fs::metadata(&current) {
            Ok(meta) => FileMeta::of(&meta),
            Err(_) => return self.set_missing(&dir, None),
        };
        if self.key.as_ref() == Some(&(relative.clone(), meta)) {
            return;
        }
        self.path = relative.clone();
        let day = newest
            .rsplit("date=")
            .next()
            .unwrap_or_default()
            .to_string();
        let parsed = stock_analysis::core_screen::get(&lake, market, &day)
            .map_err(|error| format!("lake 읽기 실패 — {error}"))
            .and_then(|doc| doc.ok_or_else(|| "머리 행 없음".to_string()))
            .and_then(|document| core_summary(&document));
        match parsed {
            Ok(summary) => {
                self.status = SourceStatus::Ok;
                self.reason = None;
                self.summary = Some(summary);
                self.key = Some((relative, meta));
            }
            Err(reason) => {
                self.status = SourceStatus::Unreadable;
                self.reason = Some(reason);
                self.summary = None;
                self.key = None;
            }
        }
    }

    /// Re-reads the stored tag edge of `market` from the analysis lake under
    /// `root` when the stats partition's `CURRENT` (its length or mtime)
    /// changed.
    fn refresh_tag_edge(&mut self, root: &Path, market: &str) {
        let lake = root.join(CORE_LAKE);
        let dir = format!("{CORE_LAKE}/{TAG_EDGE_DATASET}/market={market}");
        match stock_analysis::tag_edge::current_generation(&lake, market) {
            Ok(Some(_)) => {}
            Ok(None) => return self.set_missing(&dir, None),
            Err(error) => {
                self.path = dir;
                self.status = SourceStatus::Unreadable;
                self.reason = Some(format!("lake 읽기 실패 — {error}"));
                self.summary = None;
                self.key = None;
                return;
            }
        }
        let current = lake
            .join(TAG_EDGE_DATASET)
            .join(format!("market={market}"))
            .join("CURRENT");
        let meta = match std::fs::metadata(&current) {
            Ok(meta) => FileMeta::of(&meta),
            Err(_) => return self.set_missing(&dir, None),
        };
        if self.key.as_ref() == Some(&(dir.clone(), meta)) {
            return;
        }
        self.path = dir.clone();
        let parsed = stock_analysis::tag_edge::read_run(&lake, market)
            .map_err(|error| format!("lake 읽기 실패 — {error}"))
            .and_then(|run| run.ok_or_else(|| "머리 행 없음".to_string()))
            .map(|run| tag_edge_summary(&run));
        match parsed {
            Ok(summary) => {
                self.status = SourceStatus::Ok;
                self.reason = None;
                self.summary = Some(summary);
                self.key = Some((dir, meta));
            }
            Err(reason) => {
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
    /// KR core screen (analysis lake `core_screen/market=KR`).
    pub kr_core: Latest,
    /// US core screen (analysis lake `core_screen/market=US`).
    pub us_core: Latest,
    /// KR tag edge (analysis lake `tag_edge_stats/market=KR`).
    pub kr_edge: Latest,
    /// US tag edge (analysis lake `tag_edge_stats/market=US`).
    pub us_edge: Latest,
    /// The HIDDEN_GEM input snapshots (`hidden_gem.rs`), opened at the first
    /// refresh.
    pub acc: Option<crate::composition::acc_inputs::AccInputBook>,
    /// ④ of every listed instrument, one batch per daily-bar generation
    /// (`hidden_gem::ChartBook`).
    pub charts: super::hidden_gem::ChartBook,
}

impl Default for DiscoverFiles {
    fn default() -> DiscoverFiles {
        DiscoverFiles {
            kr_core: Latest::new("core_screen_kr", "data/lake/analysis/core_screen/market=KR"),
            us_core: Latest::new("core_screen_us", "data/lake/analysis/core_screen/market=US"),
            kr_edge: Latest::new("tag_edge_kr", "data/lake/analysis/tag_edge_stats/market=KR"),
            us_edge: Latest::new("tag_edge_us", "data/lake/analysis/tag_edge_stats/market=US"),
            acc: None,
            charts: super::hidden_gem::ChartBook::default(),
        }
    }
}

impl DiscoverFiles {
    /// Re-reads what changed under `root` and starts the ④ batch of a market
    /// whose daily bars or listed instruments moved (`hidden_gem::ChartBook`,
    /// under the runtime config `deployment` names, at the tick `now_us`).
    pub fn refresh(&mut self, root: &Path, deployment: &runtime::RuntimeConfig, now_us: i64) {
        self.kr_core.refresh_core(root, "KR");
        self.us_core.refresh_core(root, "US");
        self.kr_edge.refresh_tag_edge(root, "KR");
        self.us_edge.refresh_tag_edge(root, "US");
        let acc = self
            .acc
            .get_or_insert_with(|| super::hidden_gem::book(root));
        // A folder that cannot be listed keeps what was read; the block says
        // "no snapshot" until one is.
        let _unlisted = acc.refresh(wall_ns());
        for market in runtime::MARKETS {
            let wanted = self.listed(market, now_us);
            if !wanted.is_empty() {
                self.charts.refresh(
                    deployment,
                    market_of(market),
                    &wanted,
                    now_us.saturating_mul(1_000),
                );
            }
        }
    }

    /// Every instrument the 종목 발굴 screen of `market` lists: the latest
    /// HIDDEN_GEM snapshot's and the core screen's.
    fn listed(&self, market: &str, now_us: i64) -> BTreeSet<String> {
        let mut out = core_symbols(self.core(market));
        if let Some(snapshot) = self
            .acc
            .as_ref()
            .and_then(|book| super::hidden_gem::latest(book, market, now_us))
        {
            out.extend(snapshot.instruments().map(str::to_string));
        }
        out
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
        // A ④ batch that finished (or started) moves the screener too.
        for market in [
            stock_domain::market::MarketId::Kr,
            stock_domain::market::MarketId::Us,
        ] {
            let (batch, running) = self.charts.batch(market);
            out.push_str(&format!(
                "{}:{running}|",
                batch.map_or_else(String::new, |b| b.key.clone())
            ));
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

const CORE_MISSING: &str =
    "장기 편입(core) 스크린 결과 없음 — 스크린 작업이 이 시장을 아직 계산하지 않음";
const EDGE_MISSING: &str =
    "태그 edge 측정 없음 — tag_edge 작업(stock-analysis tag-edge)이 이 시장을 아직 계산하지 않음";

/// Why a market's tag edge is absent.
fn edge_missing(_market: &str) -> &'static str {
    EDGE_MISSING
}

/// The symbols of a read core screen.
fn core_symbols(latest: &Latest) -> BTreeSet<String> {
    latest
        .summary
        .as_ref()
        .and_then(|summary| summary["rows"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|row| row["symbol"].as_str().map(str::to_string))
        .collect()
}

fn market_of(market: &str) -> stock_domain::market::MarketId {
    if market == "US" {
        stock_domain::market::MarketId::Us
    } else {
        stock_domain::market::MarketId::Kr
    }
}

/// `core_screen.v1` reduced to the head and **every** ranked row in file
/// order (the producer writes them ranked) with the producer's own values —
/// `axis_values` beside the percentiles, the market cap, the median traded
/// value, the close and its date, the fiscal period, the flags (FIX-1021 B5:
/// the 종목 발굴 join reads them all; this reader does not merge the second,
/// DART layer — a declared gap).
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
                "axis_values": row.get("axis_values"),
                "flags": row.get("flags"),
                "blank_reasons": row.get("blank_reasons"),
                "market_cap_100m": row.get("market_cap_100m"),
                "market_cap_usd": row.get("market_cap_usd"),
                "median_turnover_krw": row.get("median_turnover_krw"),
                "median_dollar_volume_usd": row.get("median_dollar_volume_usd"),
                "close": row.get("close"),
                "close_date": row.get("close_date"),
                "fiscal_period_end": row.get("fiscal_period_end"),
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

/// The stored tag edge of one market (`stock_analysis::tag_edge`): the head's
/// counts and the STRATIFIED layer's significant rows, in the producer's rank
/// order (significant first, then the MH risk difference) — the shape the
/// legacy `tag_edges` summary had, plus the run's as-of date.
fn tag_edge_summary(run: &stock_analysis::tag_edge::StoredRun) -> Value {
    let head = &run.head;
    let significant: Vec<Value> = run
        .edges
        .iter()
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
    json!({
        "label": head.get("edge_label"),
        "fdr_method": head.get("fdr_method"),
        "fdr_level": head.get("fdr_level"),
        "n_tags": head.get("n_tags"),
        "n_tags_in_fdr_family": head.get("n_tags_in_fdr_family"),
        "n_significant": head.get("n_significant"),
        "significant": significant,
        "blank_reason": head.get("blank_reason"),
        "report_date": head.get("as_of_date"),
    })
}

// ── shared pieces ───────────────────────────────────────────────────────────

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

// ── ui.discover.v1 ──────────────────────────────────────────────────────────

/// Each market's number of the runner's open candidates, or why the runner cannot be asked.
fn market_counts(read: &RuntimeRead) -> Value {
    let runner_blank = runtime::candidate_blank(read);
    let mut out = Map::new();
    for market in runtime::MARKETS {
        let runner = runner_blank
            .is_none()
            .then(|| runtime::market_candidates(read, market, true).len());
        let mut counts = json!({"runner": runner});
        blank::reason_nulls(&mut counts, |_| {
            blank::unjudgeable(
                runner_blank
                    .clone()
                    .unwrap_or_else(|| "러너 후보 기록을 읽지 못함".to_string()),
                "runtime.sqlite candidate_record",
                "읽지 못함",
            )
        });
        out.insert(market.to_string(), counts);
    }
    Value::Object(out)
}

/// The runner's own discovery list of `market` (its open candidates, the
/// newest discovered first) and its open lanes.
fn runner_block(
    read: &RuntimeRead,
    market: &str,
    names: &briefing::NameIndex,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Value {
    let book = display::Book::new(&read.config, &read.instruments, reads, read.now_ns());
    let (source, status) = read.source_block(Some(market));
    let mut out = Map::new();
    out.insert("runtime_source".into(), source);
    match runtime::candidate_blank(read) {
        Some(reason) => {
            out.insert("lanes".into(), Value::Null);
            out.insert("rows".into(), Value::Null);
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
            let total = open.len();
            // Each row's grade document: its card in the runner's day record (`bot::card_grade`).
            let mut day = crate::surface_http::analysis::bot::DayCards::default();
            for deployment in &read.deployments {
                match read_runtime(&deployment.state_dir) {
                    Ok(conn) => day.read(&conn, market, None),
                    Err(why) => day.unread(why),
                }
            }
            let admitted = crate::surface_http::analysis::bot::entry_grades(&read.config);
            let rows: Vec<Value> = open
                .iter()
                .take(runtime::LIST_CAP)
                .map(|(c, facts)| {
                    let mut row =
                        runtime::candidate_row(c, &read.instruments, Some(&facts.families), names);
                    display::decorate_candidate(&mut row, book.display());
                    if let Value::Object(map) = &mut row {
                        map.insert(
                            "candidate_grade".into(),
                            crate::surface_http::analysis::bot::card_grade(
                                c,
                                &day,
                                (&admitted.0, admitted.1.as_deref()),
                            ),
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

/// A deployment's `runtime.sqlite`, read-only at its generation, or why it did not open.
fn read_runtime(state_dir: &std::path::Path) -> Result<rusqlite::Connection, String> {
    let (file, conn) = runtime::read::open_checked(
        state_dir,
        runtime::read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    conn.ok_or_else(|| {
        file.reason
            .unwrap_or_else(|| "러너 상태 DB 를 열지 못함".to_string())
    })
}

/// The order of a `runner.rows` list: newest discovered first, then candidate
/// id ([`runner_block`]) — the runner's own `created` decision instant, not a
/// rank.
pub const RUNNER_ORDER: &str = "DISCOVERED_DESC";

/// `ui.candidate_row.v1` (briefing H, plan/UI.md §15): each market's `runner`
/// block — the runner's own open candidates ([`runner_block`]: lanes, rows
/// with their day card's `candidate_grade`). `limit` (`view=top5`) keeps the first rows
/// of the runner's order ([`RUNNER_ORDER`]) and says how many there were;
/// nothing is ranked or graded here.
pub fn apply_runner_candidates(
    output: &mut ModelOutput,
    read: &RuntimeRead,
    names: &briefing::NameIndex,
    limit: Option<usize>,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) {
    for market in runtime::MARKETS {
        let mut block = runner_block(read, market, names, reads);
        if let Value::Object(map) = &mut block {
            map.insert("order".into(), json!(RUNNER_ORDER));
            if let (Some(limit), Some(Value::Array(rows))) = (limit, map.get_mut("rows"))
                && rows.len() > limit
            {
                let total = rows.len();
                rows.truncate(limit);
                if !map.contains_key("rows_total_count") {
                    map.insert("rows_total_count".into(), json!(total));
                }
                map.insert("rows_truncated".into(), Value::Bool(true));
            }
        }
        if let Some(Value::Object(row)) = output
            .data
            .get_mut("markets")
            .and_then(|markets| markets.get_mut(market))
        {
            row.insert("runner".into(), block);
        }
    }
    output.files.extend(read.files());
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

/// Why each blank cell of a factor (core) screen row is blank, from the producer's own row
/// reasons (`blank_reasons`, `stockbot/shared/contracts/core_screen.py` `CoreScreenRow`):
/// an axis or family score without a value names the reason code that took it, a US row
/// without its USD cap says whether the sector screener row was missing.
fn reason_factor_row(row: &mut Value, market: &str) {
    let codes: Vec<String> = row["blank_reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let axis_why = |axis: &str| match codes.iter().find(|code| code.starts_with(axis)) {
        Some(code) => blank::unjudgeable(
            format!("core 스크린 생산자 사유 {code} — 이 축 값이 없어 백분위 없음"),
            "core 스크린 axis_values",
            "값 없음",
        ),
        None => blank::unjudgeable(
            format!(
                "core 스크린이 {axis} 를 비워 씀 — 행 사유(blank_reasons {})에 이 축 사유 없음",
                if codes.is_empty() {
                    "없음".to_string()
                } else {
                    codes.join("·")
                }
            ),
            "core 스크린 행",
            "값 없음",
        ),
    };
    for key in ["axis_percentiles", "axis_values", "family_scores"] {
        if let Some(map) = row.get_mut(key).filter(|map| map.is_object()) {
            blank::reason_nulls(map, axis_why);
        }
    }
    let row_missing = codes.iter().any(|code| code == "screener_row_missing");
    blank::reason_nulls(row, |key| match key {
        "market_cap_usd" if market != "US" => {
            blank::not_applicable("국장 행 — 시가총액은 억원 단위(market_cap_100m) 칸")
        }
        "market_cap_usd" if row_missing => blank::unjudgeable(
            "섹터 스크리너 행 없음(screener_row_missing) — 시가총액(USD) 없음",
            "섹터 스크리너 행",
            "행 없음",
        ),
        "market_cap_usd" => blank::unjudgeable(
            "섹터 스크리너 행에 시가총액(USD) 값 없음",
            "섹터 스크리너 행 market_cap_usd",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("core 스크린 행에 {key} 값 없음"),
            "core 스크린 행",
            "값 없음",
        ),
    });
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

fn discover_gaps() -> Vec<Value> {
    vec![gap(
        "core_second_layer",
        "core 스크린 2층(DART 정본 재무 심화) 병합 미구현 — 1층 순서 그대로",
    )]
}

/// `ui.discover.v1` for `market`: the runner's own discovery list (its open
/// candidates and lanes, [`runner_block`]), each market's runner count, the
/// market's core screen and the gaps.
pub fn discover(
    view: &View<'_>,
    read: &RuntimeRead,
    files: &DiscoverFiles,
    market: &str,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> ModelOutput {
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("counts".into(), market_counts(read));
    data.insert(
        "runner".into(),
        runner_block(read, market, view.names(), reads),
    );
    data.insert("core".into(), core_block(view, files, market));
    data.insert("gaps".into(), Value::Array(discover_gaps()));
    let mut out_files = super::models::symbol_files(view.importer());
    out_files.push(files.core(market).file(CORE_MISSING));
    out_files.extend(read.files());
    ModelOutput {
        data: Value::Object(data),
        files: out_files,
        volatile: &[],
    }
}

// ── ui.screener.v1 ──────────────────────────────────────────────────────────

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
            (Value::Object(out), Value::Null)
        }
    }
}

// ── 종목 발굴 (FIX-1021 B5) ─────────────────────────────────────────────────

/// The groups a 종목 발굴 row can stand in (`plan/FIX-1021.md` §3 B5).
pub const GROUPS: [&str; 4] = ["HIDDEN_GEM", "QUALITY", "CATALYST", "FACTOR_TOP"];

/// A catalyst part's kind on the screen.
fn catalyst_kind(part_id: &str) -> Option<&'static str> {
    match part_id {
        "catalyst.buyback" => Some("BUYBACK"),
        "catalyst.insider" => Some("INSIDER"),
        "catalyst.flow_streak" => Some("FLOW_STREAK"),
        "catalyst.earnings_surprise" => Some("EARNINGS_SURPRISE"),
        _ => None,
    }
}

/// The words of a kernel input, for the "가장 많이 빠진 입력" line.
fn input_words(input: &str) -> &str {
    match input {
        "financials" => "재무제표",
        "coverage" => "증권사 투자의견 원장",
        "turnover" => "core 스크린 거래대금",
        "buybacks" => "자사주 취득 공시",
        "insider" => "내부자 소유 보고",
        "flows" => "투자자별 순매수",
        "earnings" => "실적 발표·컨센서스",
        "bars.d1" => "완료 일봉",
        other => other,
    }
}

/// The groups `code` stands in: 꿀종목 (① and ③ met, or two conditions met),
/// 실적·재무 우량 (①), 촉매 발생 (③, with the kinds met), 팩터 상위 (factor
/// rank ≤ [`FACTOR_TOP`] without [`SCALE_SUSPECT`]).
fn groups_of(
    evaluation: Option<&Evaluation>,
    core: Option<&Value>,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let mut groups = Vec::new();
    let mut kinds = Vec::new();
    if let Some(e) = evaluation {
        let quality = e.quality_condition.verdict == Verdict::Met;
        let catalyst = e.catalyst.verdict == Verdict::Met;
        if (quality && catalyst) || e.met >= 2 {
            groups.push("HIDDEN_GEM");
        }
        if quality {
            groups.push("QUALITY");
        }
        if catalyst {
            groups.push("CATALYST");
            kinds = e
                .catalyst
                .parts
                .iter()
                .filter(|p| p.verdict == Verdict::Met)
                .filter_map(|p| catalyst_kind(&p.id))
                .collect();
        }
    }
    if let Some(row) = core {
        let top = row["position"].as_i64().is_some_and(|p| p <= FACTOR_TOP);
        let suspect = row["flags"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|f| f == SCALE_SUSPECT));
        if top && !suspect {
            groups.push("FACTOR_TOP");
        }
    }
    (groups, kinds)
}

/// The inputs an undecided instrument is missing: those of its unknown parts
/// (a part naming none counts under its own words).
fn missing_inputs(e: &Evaluation) -> BTreeSet<String> {
    [&e.quality_condition, &e.neglect, &e.catalyst, &e.chart]
        .into_iter()
        .filter(|r| r.verdict == Verdict::Unknown)
        .flat_map(|r: &Reading| r.parts.iter().filter(|p| p.verdict == Verdict::Unknown))
        .flat_map(|p| {
            if p.inputs.is_empty() {
                vec![p.part.clone()]
            } else {
                p.inputs.clone()
            }
        })
        .collect()
}

/// A condition on a row: a met one with every part that meets it (the
/// evidence), any other with its verdict and its open or failing parts' lines.
fn row_condition(judged: &super::hidden_gem::Judged<'_>, code: &str, reading: &Reading) -> Value {
    let mut out = judged.condition(code, reading);
    if let Some(parts) = out.get_mut("parts").and_then(Value::as_array_mut) {
        if reading.verdict == Verdict::Met {
            parts.retain(|p| p["verdict"] == "MET");
        } else {
            parts.retain(|p| p["verdict"] != "MET");
        }
    }
    out
}

/// The factor screen's cell of a row: rank, score and the producer's raw
/// values (axis values and percentiles in full for a 팩터 상위 row).
fn factor_cell(row: &Value, market: &str, trading_date: &Value, full: bool) -> Value {
    let pick = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
    let mut cell = json!({
        "position": pick("position"),
        "composite_score": number(row.get("composite_score")),
        "trading_date": trading_date,
        "flags": str_list(row.get("flags")),
        "close": number(row.get("close")),
        "close_date": pick("close_date"),
        "fiscal_period_end": pick("fiscal_period_end"),
    });
    if market == "US" {
        cell["market_cap_usd"] = number(row.get("market_cap_usd"));
        cell["median_dollar_volume_usd"] = number(row.get("median_dollar_volume_usd"));
    } else {
        cell["market_cap_100m"] = number(row.get("market_cap_100m"));
        cell["median_turnover_krw"] = number(row.get("median_turnover_krw"));
    }
    if full {
        cell["family_scores"] = pick("family_scores");
        cell["axis_values"] = pick("axis_values");
        cell["axis_percentiles"] = pick("axis_percentiles");
        cell["blank_reasons"] = str_list(row.get("blank_reasons"));
        reason_factor_row(&mut cell, market);
    }
    blank::reason_nulls(&mut cell, |key| {
        blank::unjudgeable(
            format!("core 스크린 행에 {key} 값 없음"),
            "core 스크린 행",
            "값 없음",
        )
    });
    cell
}

/// `ui.screener.v1` `markets.<M>.discover` — the 종목 발굴 table (module doc
/// of `hidden_gem.rs`, FIX-1021 B5): the latest HIDDEN_GEM snapshot as the
/// kernel judges it (④ from the batch) joined with **every** row of the latest
/// core screen. A row = an instrument standing in at least one group
/// ([`GROUPS`]), with its evidence; an instrument in none whose conditions are
/// not all decided is counted, not listed — `undecided` names the input most
/// of them miss. Nothing here scores or grades: the grade is the kernel's.
fn discover_block(view: &View<'_>, files: &DiscoverFiles, market: &str) -> (Value, Value) {
    let now_us = view.context().now_us;
    let latest = files.core(market);
    let core = latest.summary.as_ref();
    let core_rows: BTreeMap<String, &Value> = core
        .and_then(|summary| summary["rows"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|row| row["symbol"].as_str().map(|s| (s.to_string(), row)))
        .collect();
    let extra: BTreeSet<String> = core_rows.keys().cloned().collect();
    let judged = match &files.acc {
        Some(book) => super::hidden_gem::judge(book, &files.charts, market, now_us, &extra),
        None => Err("꿀종목 입력 폴더를 아직 읽지 않음".to_string()),
    };
    let core_reason = latest
        .reason
        .clone()
        .unwrap_or_else(|| CORE_MISSING.to_string());
    if core.is_none()
        && let Err(reason) = &judged
    {
        return (Value::Null, json!(format!("{reason} · {core_reason}")));
    }
    let trading_date = core.map_or(Value::Null, |summary| summary["trading_date"].clone());
    let codes: BTreeSet<String> = match &judged {
        Ok(j) => j.evaluations.keys().cloned().collect(),
        Err(_) => extra.clone(),
    };
    let mut group_counts: BTreeMap<&str, u64> = GROUPS.iter().map(|g| (*g, 0)).collect();
    let mut grades: BTreeMap<&str, u64> = [("A", 0), ("B", 0), ("C", 0)].into_iter().collect();
    let mut undecided = 0_u64;
    let mut decided_none = 0_u64;
    let mut missing: BTreeMap<String, u64> = BTreeMap::new();
    let mut rows: Vec<((usize, u8, i64), String, Value)> = Vec::new();
    for code in &codes {
        let evaluation = judged.as_ref().ok().and_then(|j| j.evaluations.get(code));
        let core_row = core_rows.get(code).copied();
        if let Some(grade) = evaluation.and_then(|e| e.grade) {
            *grades.entry(grade.code()).or_default() += 1;
        }
        let (groups, kinds) = groups_of(evaluation, core_row);
        if groups.is_empty() {
            match evaluation {
                Some(e) if e.unknown > 0 => {
                    undecided += 1;
                    for input in missing_inputs(e) {
                        *missing.entry(input).or_default() += 1;
                    }
                }
                None => undecided += 1,
                Some(_) => decided_none += 1,
            }
            continue;
        }
        for group in &groups {
            *group_counts.entry(*group).or_default() += 1;
        }
        let factor_top = groups.contains(&"FACTOR_TOP");
        let (name, name_why) = view.name(
            Some(market),
            Some(code.as_str()),
            core_row.and_then(|row| row.get("producer_name")),
        );
        let mut row = json!({
            "code": code,
            "name": name,
            "sector": core_row.map_or(Value::Null, |row| row["sector"].clone()),
            "groups": groups,
            "catalyst_kinds": kinds,
            "grade": evaluation.and_then(|e| e.grade).map(|g| g.code()),
            "met": evaluation.map(|e| e.met),
            "unknown": evaluation.map(|e| e.unknown),
            "conditions": Value::Null,
            "factor": core_row.map_or(Value::Null, |row| {
                factor_cell(row, market, &trading_date, factor_top)
            }),
        });
        if let (Ok(j), Some(e)) = (&judged, evaluation) {
            row["conditions"] = json!({
                "quality": row_condition(j, code, &e.quality_condition),
                "neglect": row_condition(j, code, &e.neglect),
                "catalyst": row_condition(j, code, &e.catalyst),
                "chart": row_condition(j, code, &e.chart),
            });
        }
        let unknown = evaluation.map_or(4, |e| e.unknown);
        let judged_reason = judged.as_ref().err().cloned();
        blank::reason_nulls(&mut row, |key| match key {
            // `Evaluation::grade`: set only when no open condition can change it.
            "grade" => blank::unjudgeable(
                format!("등급 미정 — 판정 안 된 조건 {unknown}개가 등급을 바꿀 수 있음"),
                "꿀종목 조건 판정(품질·소외·촉매·차트)",
                "조건 미판정",
            ),
            "met" | "unknown" | "conditions" => blank::unjudgeable(
                judged_reason
                    .clone()
                    .unwrap_or_else(|| "꿀종목 입력 스냅샷 없음".to_string()),
                "꿀종목 입력 스냅샷",
                "스냅샷 없음",
            ),
            "sector" if core_row.is_some() => blank::unjudgeable(
                "core 스크린 행에 업종 없음",
                "core 스크린 행 sector",
                "값 없음",
            ),
            "factor" | "sector" => blank::unjudgeable(
                match core {
                    Some(_) => format!(
                        "core 스크린 {} 순위 행에 없음(스크린 제외 종목)",
                        trading_date.as_str().unwrap_or("?")
                    ),
                    None => core_reason.clone(),
                },
                "core 스크린 행",
                "행 없음",
            ),
            _ => blank::unjudgeable(
                name_why
                    .clone()
                    .unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                "종목 사전",
                "이름 없음",
            ),
        });
        let order = (
            usize::MAX - groups.len(),
            u8::MAX - evaluation.map_or(0, |e| e.met),
            core_row
                .and_then(|row| row["position"].as_i64())
                .unwrap_or(i64::MAX),
        );
        rows.push((order, code.clone(), row));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let top = missing
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(input, count)| (input.clone(), *count));
    let line = match &top {
        Some((input, count)) => format!(
            "판정 불가 {undecided} — 가장 많이 빠진 입력 {}({count})",
            input_words(input)
        ),
        None => format!("판정 불가 {undecided}"),
    };
    let mut reasons = Reasons::default();
    let mut block = json!({
        "hidden_gem": judged.as_ref().map_or(Value::Null, |j| j.head()),
        "core_screen": core.map_or(Value::Null, |summary| json!({
            "trading_date": summary.get("trading_date"),
            "generated_at": time(summary.get("generated_at_utc"), "generated_at_utc", &mut reasons),
            "universe_count": summary.get("universe_count"),
            "ranked_count": summary.get("ranked_count"),
            "weights": summary.get("weights"),
            "design_weight_covered": summary.get("design_weight_covered"),
            "missing_design_axes": summary.get("missing_design_axes"),
            "exclusion_top": summary.get("exclusion_top"),
            "file": latest.path,
        })),
        "chart_batch": super::hidden_gem::chart_head(&files.charts, market_of(market)),
        "factor_top": FACTOR_TOP,
        "sources": judged.as_ref().map_or(Value::Array(Vec::new()), |j| j.sources()),
        "unsupported": judged.as_ref().map_or(json!({}), |j| j.unsupported()),
        "refused_files": files
            .acc
            .as_ref()
            .map_or(Value::Array(Vec::new()), |book| super::hidden_gem::refused(book, market)),
        "counts": {
            "listed": codes.len(),
            "rows": rows.len(),
            "groups": group_counts,
            "grades": grades,
            "decided_none": decided_none,
        },
        "undecided": undecided_block(undecided, top.as_ref(), line),
        "rows": rows.into_iter().map(|(_, _, row)| row).collect::<Vec<_>>(),
    });
    let snapshot_reason = judged.as_ref().err().cloned();
    blank::reason_nulls(&mut block, |key| match key {
        "hidden_gem" => blank::unjudgeable(
            snapshot_reason
                .clone()
                .unwrap_or_else(|| "꿀종목 입력 스냅샷 없음".to_string()),
            "꿀종목 입력 스냅샷",
            "스냅샷 없음",
        ),
        _ => blank::unjudgeable(core_reason.clone(), "core 스크린", "스크린 없음"),
    });
    if let Some(head) = block.get_mut("core_screen").filter(|head| head.is_object()) {
        blank::reason_nulls(head, |key| {
            blank::unjudgeable(
                format!("core 스크린 머리에 {key} 없음"),
                "core 스크린 머리",
                "값 없음",
            )
        });
        head["blank_reason"] = reasons.value();
    }
    (block, Value::Null)
}

/// The undecided instruments' count and the input most of them miss, with
/// the one line the screen shows (computed here — the screen invents none).
fn undecided_block(count: u64, top: Option<&(String, u64)>, line: String) -> Value {
    let mut out = json!({
        "count": count,
        "top_input": top.map(|(input, _)| input.clone()),
        "top_input_words": top.map(|(input, _)| input_words(input).to_string()),
        "top_input_count": top.map_or(0, |(_, n)| *n),
        "line": line,
    });
    blank::reason_nulls(&mut out, |_| {
        blank::not_applicable("판정 불가 종목 없음 — 빠진 입력 없음")
    });
    out
}

/// `ui.screener.v1` — each market's tag-edge summary (significant tags only —
/// the verification body is 복기·검증 R2) and its 종목 발굴 table
/// ([`discover_block`]: 꿀종목 and the factor screen in one, FIX-1021 B5).
pub fn screener(view: &View<'_>, files: &DiscoverFiles) -> ModelOutput {
    let mut markets = Map::new();
    for market in runtime::MARKETS {
        let (edge, edge_reason) = edge_block(files, market);
        let (discover, discover_reason) = discover_block(view, files, market);
        markets.insert(
            market.to_string(),
            json!({
                "tag_edge": edge,
                "tag_edge_blank_reason": edge_reason,
                "discover": discover,
                "discover_blank_reason": discover_reason,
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

/// The 종목 발굴 rows of the last `ui.screener.v1` build, by market (2026-10-26: the topic's 1 MB
/// envelope cut KR to 200 of 1,256 rows and US to 66 of 442). The published model carries none —
/// `discover.rows` is `[]` and `discover.rows_paged` says how many and under which `snapshot` —
/// and `GET /api/v1/screener/rows` serves them in pages ([`rows_page`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenerRows {
    pub snapshot: String,
    pub rows: BTreeMap<String, Vec<Value>>,
}

/// Moves each market's `discover.rows` out of a built `ui.screener.v1` data (a market without a
/// discover block keeps nothing). `snapshot` names this build.
pub fn take_rows(data: &mut Value, snapshot: String) -> ScreenerRows {
    let mut rows = BTreeMap::new();
    if let Some(markets) = data.get_mut("markets").and_then(Value::as_object_mut) {
        for (market, block) in markets.iter_mut() {
            let Some(discover) = block.get_mut("discover").and_then(Value::as_object_mut) else {
                continue;
            };
            let taken = match discover.insert("rows".into(), Value::Array(Vec::new())) {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            discover.insert(
                "rows_paged".into(),
                json!({"total": taken.len(), "snapshot": snapshot}),
            );
            rows.insert(market.clone(), taken);
        }
    }
    ScreenerRows { snapshot, rows }
}

/// `ui.screener_rows.v1` data: the page of `market`'s rows at `offset` (whole rows, under the
/// page budget, the server's order), its repeated reasons said once.
pub fn rows_page(kept: &ScreenerRows, market: &str, offset: usize) -> Value {
    let empty = Vec::new();
    let rows = kept.rows.get(market).unwrap_or(&empty);
    let (start, end) = page_span(rows, offset, PAGE_BUDGET);
    let mut data = json!({
        "market": market,
        "rows": rows[start..end].to_vec(),
        "page": page_block(start, end, rows.len(), &kept.snapshot),
    });
    blank::intern_reasons(&mut data);
    data
}

#[cfg(test)]
mod paged_rows_tests {
    use super::*;

    #[test]
    fn screener_rows_leave_the_topic_and_come_back_in_pages() {
        let row = |i: usize| {
            json!({
                "code": format!("{i:06}"),
                "pad": "x".repeat(2_000),
                "grade": null,
                "grade_blank_reason": {"code": "NOT_APPLICABLE", "text": "등급 없음"},
            })
        };
        let mut data = json!({"markets": {
            "KR": {"discover": {"rows": (0..1_000).map(row).collect::<Vec<_>>()}},
            "US": {"discover": null},
        }});
        let kept = take_rows(&mut data, "s1".into());
        assert_eq!(data["markets"]["KR"]["discover"]["rows"], json!([]));
        assert_eq!(
            data["markets"]["KR"]["discover"]["rows_paged"],
            json!({"total": 1_000, "snapshot": "s1"})
        );
        assert!(!kept.rows.contains_key("US"));
        let (mut offset, mut codes) = (0usize, Vec::new());
        loop {
            let page = rows_page(&kept, "KR", offset);
            assert!(page.to_string().len() < super::super::envelope::MAX_BODY_BYTES);
            assert!(page.get("reason_dict").is_some());
            codes.extend(
                page["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["code"].as_str().unwrap().to_string()),
            );
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert_eq!(
            codes,
            (0..1_000).map(|i| format!("{i:06}")).collect::<Vec<_>>()
        );
        assert_eq!(rows_page(&kept, "US", 0)["page"]["total"], 0);
    }
}
