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
//!   newest head partition's `CURRENT` changes) —, the latest tag-edge
//!   verdict report of each market (re-read when its partition's `CURRENT`
//!   changes) and each market's stock grade record files (`data/state/grade_inputs`,
//!   each re-read when its modified time moves — [`super::honey`]).
//!
//! `ui.screener.v1` is each market's tag edge and its 꿀종목 list
//! (`markets.<M>.discover`, `super::honey::block`, 정민님 2026-11-03: every name
//! the day's stock grade graded S, accumulated, with its grade now and the
//! runner's own status, card and distance to the entry of each);
//! the four-group 종목 발굴 table it replaces (HIDDEN_GEM · QUALITY ·
//! CATALYST · FACTOR_TOP with the 회사순위 factor cell and the ④ chart batch
//! over the `acc_inputs` snapshots) is retired. The rows leave the published
//! model for `/api/v1/screener/rows` ([`take_rows`]).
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
//! runner's order (newest discovered first), the 꿀종목 list the producer's
//! grade, and a value no producer emits is a `gaps[]` entry with its reason.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};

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
/// `ui.screener_rows.v1` — one page of a market's 꿀종목 rows ([`ScreenerRows`]).
pub const SCREENER_ROWS: &str = "ui.screener_rows.v1";
/// D4 core rows (the Python reader's `DEFAULT_DISPLAY_ROWS`).
pub const CORE_ROWS: usize = 20;
/// Significant tag rows of the screener tab.
pub const TAG_ROWS: usize = 10;
/// Exclusion reasons of the factor screen.
pub const EXCLUSION_ROWS: usize = 5;

/// The analysis lake the core screens live in, repository-relative.
pub const CORE_LAKE: &str = "data/lake/analysis";
/// The tag-edge stats dataset of the analysis lake (`stock-analysis tag-edge`).
pub const TAG_EDGE_DATASET: &str = "tag_edge_stats";

// ── files the importer does not poll ────────────────────────────────────────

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

/// The latest core screen, tag-edge report and 꿀종목 records of each market.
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
    /// The KR stock grade record files (`data/state/grade_inputs`, [`super::honey`]).
    pub kr_honey: super::honey::HoneyRead,
    /// The US stock grade record files.
    pub us_honey: super::honey::HoneyRead,
}

impl Default for DiscoverFiles {
    fn default() -> DiscoverFiles {
        use stock_domain::market::MarketId;
        DiscoverFiles {
            kr_core: Latest::new("core_screen_kr", "data/lake/analysis/core_screen/market=KR"),
            us_core: Latest::new("core_screen_us", "data/lake/analysis/core_screen/market=US"),
            kr_edge: Latest::new("tag_edge_kr", "data/lake/analysis/tag_edge_stats/market=KR"),
            us_edge: Latest::new("tag_edge_us", "data/lake/analysis/tag_edge_stats/market=US"),
            kr_honey: super::honey::HoneyRead::new(MarketId::Kr),
            us_honey: super::honey::HoneyRead::new(MarketId::Us),
        }
    }
}

impl DiscoverFiles {
    /// Re-reads what changed under `root`.
    pub fn refresh(&mut self, root: &Path) {
        self.kr_core.refresh_core(root, "KR");
        self.us_core.refresh_core(root, "US");
        self.kr_edge.refresh_tag_edge(root, "KR");
        self.us_edge.refresh_tag_edge(root, "US");
        self.kr_honey.refresh(root);
        self.us_honey.refresh(root);
    }

    /// What the last [`DiscoverFiles::refresh`] holds, as a comparable key:
    /// each latest file read (path, length, mtime) and each 꿀종목 record
    /// file read (path, mtime) — a different key = something the screener
    /// reads moved.
    pub fn fingerprint(&self) -> String {
        let mut out = String::new();
        for latest in [&self.kr_core, &self.us_core, &self.kr_edge, &self.us_edge] {
            out.push_str(&format!("{:?}|{}|", latest.key, latest.status.code()));
        }
        for honey in [&self.kr_honey, &self.us_honey] {
            out.push_str(&honey.fingerprint());
        }
        out
    }

    /// The 꿀종목 records of `market`.
    pub fn honey(&self, market: &str) -> &super::honey::HoneyRead {
        if market == "US" {
            &self.us_honey
        } else {
            &self.kr_honey
        }
    }

    pub(super) fn core(&self, market: &str) -> &Latest {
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

/// Why a market's core screen is absent.
pub(super) const CORE_MISSING: &str =
    "장기 편입(core) 스크린 결과 없음 — 스크린 작업이 이 시장을 아직 계산하지 않음";
const EDGE_MISSING: &str =
    "태그 edge 측정 없음 — tag_edge 작업(stock-analysis tag-edge)이 이 시장을 아직 계산하지 않음";

/// Why a market's tag edge is absent.
fn edge_missing(_market: &str) -> &'static str {
    EDGE_MISSING
}

/// `core_screen.v1` reduced to the head and **every** ranked row in file
/// order (the producer writes them ranked) with the producer's own values —
/// `axis_values` beside the percentiles, the market cap, the median traded
/// value, the close and its date, the fiscal period, the flags (the D4 core
/// block shows the first [`CORE_ROWS`], the 꿀종목 list reads every row's
/// sector; this reader does not merge the second, DART layer — a declared
/// gap).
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
/// newest discovered first, the first `cap` of them) and its open lanes.
fn runner_block(
    read: &RuntimeRead,
    market: &str,
    names: &briefing::NameIndex,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
    cap: usize,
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
                .take(cap)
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
            if total > cap {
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
pub(super) fn read_runtime(state_dir: &std::path::Path) -> Result<rusqlite::Connection, String> {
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
        let mut block = runner_block(read, market, names, reads, runtime::LIST_CAP);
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
        runner_block(read, market, view.names(), reads, runtime::LIST_CAP),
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

// ── the 꿀종목 list ─────────────────────────────────────────────────────────

/// `ui.screener.v1` — each market's tag-edge summary (significant tags only —
/// the verification body is 복기·검증 R2) and its 꿀종목 list
/// (`super::honey::block`: the names the stock grade's batch records graded S
/// on some day, with the runner's own status of each, the core screen giving
/// the sector).
pub fn screener(view: &View<'_>, read: &RuntimeRead, files: &DiscoverFiles) -> ModelOutput {
    let mut markets = Map::new();
    for market in runtime::MARKETS {
        let (edge, edge_reason) = edge_block(files, market);
        let (discover, discover_reason) =
            super::honey::block(view, read, files.honey(market), files.core(market));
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
    for honey in [&files.kr_honey, &files.us_honey] {
        out_files.push(honey.file());
    }
    for latest in [&files.kr_core, &files.us_core] {
        out_files.push(latest.file(CORE_MISSING));
    }
    out_files.extend(read.files());
    ModelOutput {
        data: json!({"markets": markets}),
        files: out_files,
        volatile: &[],
    }
}

/// The 꿀종목 rows of the last `ui.screener.v1` build, by market (2026-10-26: the topic's 1 MB
/// envelope cut the retired 종목 발굴 table's KR to 200 of 1,256 rows and US to 66 of 442; the
/// 꿀종목 rows, each with its items and reasons, are paged the same way). The published model carries none —
/// `discover.rows` is `[]` and `discover.rows_paged` says how many and under which `snapshot` —
/// and `GET /api/v1/screener/rows` serves them in pages ([`rows_page`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenerRows {
    pub snapshot: String,
    pub rows: BTreeMap<String, Vec<Value>>,
}

/// Moves each market's `discover.rows` out of a built `ui.screener.v1` data (a market without a
/// discover block keeps nothing). The build is named by its rows ([`snapshot_of`]): a rebuild with
/// the same rows keeps the name, so the topic and the rows route agree and the desk does not page
/// again (2026-11-03, DESK-1101-RUN L-3 — named by the build's instant, every runner tick's
/// rebuild renamed the same rows).
pub fn take_rows(data: &mut Value) -> ScreenerRows {
    let mut rows = BTreeMap::new();
    let Some(markets) = data.get_mut("markets").and_then(Value::as_object_mut) else {
        return ScreenerRows {
            snapshot: snapshot_of(&rows),
            rows,
        };
    };
    for (market, block) in markets.iter_mut() {
        let Some(discover) = block.get_mut("discover").and_then(Value::as_object_mut) else {
            continue;
        };
        let taken = match discover.insert("rows".into(), Value::Array(Vec::new())) {
            Some(Value::Array(list)) => list,
            _ => Vec::new(),
        };
        rows.insert(market.clone(), taken);
    }
    let snapshot = snapshot_of(&rows);
    for (market, taken) in &rows {
        if let Some(discover) = markets
            .get_mut(market)
            .and_then(|block| block.get_mut("discover"))
            .and_then(Value::as_object_mut)
        {
            discover.insert(
                "rows_paged".into(),
                json!({"total": taken.len(), "snapshot": snapshot}),
            );
        }
    }
    ScreenerRows { snapshot, rows }
}

/// A build's name: `screener-` and the first 8 bytes of the SHA-256 of its rows, hex.
fn snapshot_of(rows: &BTreeMap<String, Vec<Value>>) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(serde_json::to_vec(rows).unwrap_or_default());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("screener-{hex}")
}

/// Screener builds the rows route keeps ([`KeptScreener`]).
pub const SCREENER_KEPT: usize = 3;

/// The last [`SCREENER_KEPT`] screener builds' rows, oldest first (2026-11-03, DESK-1101-RUN L-3):
/// a tick keeps its build's rows when it builds the screener and publishes the topic only at its
/// end, while the next tick may already have kept a newer build — 3 of 20 topic moves measured on
/// 11-03 then asked the rows of a build the route no longer held, and the desk drew a skeleton
/// until the next one. A request naming a kept build is served it; one naming none, or a build
/// no longer kept, the newest (a walk sees the name moved and starts over).
#[derive(Clone, Debug, Default)]
pub struct KeptScreener {
    builds: Vec<std::sync::Arc<ScreenerRows>>,
}

impl KeptScreener {
    /// These builds with `rows` the newest — a build of the newest's rows (its name) moves nothing.
    #[must_use]
    pub fn with(&self, rows: ScreenerRows) -> KeptScreener {
        if self
            .builds
            .last()
            .is_some_and(|newest| newest.snapshot == rows.snapshot)
        {
            return self.clone();
        }
        let mut builds: Vec<_> = self
            .builds
            .iter()
            .filter(|kept| kept.snapshot != rows.snapshot)
            .cloned()
            .collect();
        builds.push(std::sync::Arc::new(rows));
        while builds.len() > SCREENER_KEPT {
            builds.remove(0);
        }
        KeptScreener { builds }
    }

    /// The build `wanted` names while it is kept, else the newest (none before the first build).
    pub fn pick(&self, wanted: Option<&str>) -> std::sync::Arc<ScreenerRows> {
        wanted
            .and_then(|name| self.builds.iter().rev().find(|kept| kept.snapshot == name))
            .or_else(|| self.builds.last())
            .cloned()
            .unwrap_or_default()
    }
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

/// `ui.runner_rows.v1` — one page of a market's open runner candidates, every one of them
/// ([`runner_rows`]).
pub const RUNNER_ROWS: &str = "ui.runner_rows.v1";
/// How long a computed runner list answers a first page before a request recomputes it.
const RUNNER_KEPT_US: i64 = 30_000_000;
/// Computed lists kept per market: the newest answers a new walk, the one before finishes a walk
/// that started on it.
const RUNNER_KEPT_PER_MARKET: usize = 2;

/// One computed runner list of a market, whole (reasons interned).
struct KeptRunner {
    at_us: i64,
    snapshot: String,
    data: std::sync::Arc<Value>,
    files: Vec<SourceFile>,
}

static RUNNER_KEPT: std::sync::LazyLock<std::sync::Mutex<BTreeMap<&'static str, Vec<KeptRunner>>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(BTreeMap::new()));

/// `ui.runner_rows.v1` for a request (`market=KR|US`, `offset=` the first row, `snapshot=` the
/// list a walk pages; 2026-10-26 — `ui.discover.v1` carries the newest [`runtime::LIST_CAP`] of
/// them, US 200 of 4,658 and KR 200 of 717, and the setups page counted only those). The list is
/// the runner block's, uncapped and in the runner's order ([`RUNNER_ORDER`]), computed from a fresh
/// runtime read when none of the market is kept, the newest is older than [`RUNNER_KEPT_US`] and
/// the request names no kept `snapshot`; served in pages of whole rows under [`PAGE_BUDGET`].
/// A runner that cannot be read is no rows with the block's `blank_reason`.
pub fn runner_rows(
    store: &super::materializer::Store,
    pairs: &[(String, String)],
    now_us: i64,
) -> runtime::Answer {
    let market = match super::analysis::last(pairs, "market") {
        Some("KR") => "KR",
        Some("US") => "US",
        other => {
            return Err(runtime::Refused::Invalid(
                "INVALID_MARKET",
                format!("market 은 KR 또는 US — 받은 값 {other:?}"),
            ));
        }
    };
    let offset = match super::analysis::last(pairs, "offset").filter(|v| !v.is_empty()) {
        None => 0,
        Some(text) => text.parse::<usize>().map_err(|_| {
            runtime::Refused::Invalid(
                "INVALID_OFFSET",
                format!("offset 는 0 이상의 정수 — 받은 값 {text:?}"),
            )
        })?,
    };
    let wanted = super::analysis::last(pairs, "snapshot").filter(|v| !v.is_empty());
    let kept = {
        let guard = RUNNER_KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(market).and_then(|list| {
            list.iter()
                .find(|k| wanted == Some(k.snapshot.as_str()))
                .or_else(|| list.last().filter(|k| now_us - k.at_us < RUNNER_KEPT_US))
                .map(|k| {
                    (
                        std::sync::Arc::clone(&k.data),
                        k.files.clone(),
                        k.snapshot.clone(),
                    )
                })
        })
    };
    let (data, files, snapshot) = match kept {
        Some(kept) => kept,
        None => {
            let read = RuntimeRead::poll(store.runtime_config(), now_us);
            let block = runner_block(
                &read,
                market,
                &store.names(),
                Some(store.instrument()),
                usize::MAX,
            );
            let mut data = Map::new();
            data.insert("market".into(), json!(market));
            data.insert("order".into(), json!(RUNNER_ORDER));
            if let Value::Object(block) = block {
                for (key, value) in block {
                    match key.as_str() {
                        "lanes" => {}
                        "rows" if value.is_null() => {
                            data.insert(key, Value::Array(Vec::new()));
                        }
                        _ => {
                            data.insert(key, value);
                        }
                    }
                }
            }
            let mut data = Value::Object(data);
            blank::intern_reasons(&mut data);
            let snapshot = format!("runner-{market}-{now_us}");
            let data = std::sync::Arc::new(data);
            let files = read.files();
            let mut guard = RUNNER_KEPT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let list = guard.entry(market).or_default();
            list.push(KeptRunner {
                at_us: now_us,
                snapshot: snapshot.clone(),
                data: std::sync::Arc::clone(&data),
                files: files.clone(),
            });
            if list.len() > RUNNER_KEPT_PER_MARKET {
                list.remove(0);
            }
            (data, files, snapshot)
        }
    };
    Ok((runner_page(&data, offset, &snapshot), files))
}

/// The page of a whole runner list that starts at `offset` (every other key as computed).
fn runner_page(full: &Value, offset: usize, snapshot: &str) -> Value {
    let empty = Vec::new();
    let rows = full.get("rows").and_then(Value::as_array).unwrap_or(&empty);
    let (start, end) = page_span(rows, offset, PAGE_BUDGET);
    let mut data = Map::new();
    if let Some(map) = full.as_object() {
        for (key, value) in map {
            if key != "rows" {
                data.insert(key.clone(), value.clone());
            }
        }
    }
    data.insert("rows".into(), Value::Array(rows[start..end].to_vec()));
    data.insert("page".into(), page_block(start, end, rows.len(), snapshot));
    Value::Object(data)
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
        let mut again = data.clone();
        let kept = take_rows(&mut data);
        assert_eq!(data["markets"]["KR"]["discover"]["rows"], json!([]));
        assert!(kept.snapshot.starts_with("screener-"), "{}", kept.snapshot);
        assert_eq!(
            data["markets"]["KR"]["discover"]["rows_paged"],
            json!({"total": 1_000, "snapshot": kept.snapshot})
        );
        assert!(!kept.rows.contains_key("US"));
        // The same rows again: the same name (L-3).
        assert_eq!(take_rows(&mut again).snapshot, kept.snapshot);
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

    /// L-3: a topic names the build it was cut from; the route serves that build while kept, even
    /// after a newer one, and the newest to a request naming none or one no longer kept.
    #[test]
    fn the_rows_route_serves_the_build_a_topic_names() {
        let build = |code: &str| {
            let mut data = json!({"markets": {"KR": {"discover": {"rows": [{"code": code}]}}}});
            take_rows(&mut data)
        };
        let first = build("000001");
        let named = first.snapshot.clone();
        let kept = KeptScreener::default().with(first);
        // The same rows built again keep one build.
        let kept = kept.with(build("000001"));
        assert_eq!(kept.builds.len(), 1);
        let kept = kept.with(build("000002"));
        assert_eq!(kept.pick(Some(&named)).snapshot, named);
        assert_eq!(kept.pick(Some(&named)).rows["KR"][0]["code"], "000001");
        assert_eq!(kept.pick(None).rows["KR"][0]["code"], "000002");
        assert_eq!(
            kept.pick(Some("screener-gone")).rows["KR"][0]["code"],
            "000002"
        );
        // Three builds kept: the fourth drops the oldest.
        let kept = kept.with(build("000003")).with(build("000004"));
        assert_eq!(kept.builds.len(), SCREENER_KEPT);
        assert_eq!(kept.pick(Some(&named)).rows["KR"][0]["code"], "000004");
        assert!(KeptScreener::default().pick(None).rows.is_empty());
    }

    #[test]
    fn runner_pages_carry_every_open_candidate_once() {
        let full = json!({
            "market": "US",
            "order": RUNNER_ORDER,
            "blank_reason": null,
            "rows": (0..4_658)
                .map(|i| json!({"candidate_id": format!("c{i}"), "pad": "x".repeat(2_700)}))
                .collect::<Vec<_>>(),
        });
        let (mut offset, mut ids, mut pages) = (0usize, Vec::new(), 0);
        loop {
            let page = runner_page(&full, offset, "runner-US-1");
            pages += 1;
            assert!(page.to_string().len() < super::super::envelope::MAX_BODY_BYTES);
            assert_eq!(page["order"], RUNNER_ORDER);
            assert_eq!(page["page"]["total"], 4_658);
            assert_eq!(page["page"]["snapshot"], "runner-US-1");
            ids.extend(
                page["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["candidate_id"].as_str().unwrap().to_string()),
            );
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert!(pages > 1);
        assert_eq!(ids, (0..4_658).map(|i| format!("c{i}")).collect::<Vec<_>>());
        let none = runner_page(&json!({"market": "KR", "rows": []}), 0, "runner-KR-1");
        assert_eq!(none["page"]["total"], 0);
        assert!(none["page"]["next_offset"].is_null());
    }
}
