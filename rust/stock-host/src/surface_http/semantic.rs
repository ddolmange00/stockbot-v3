//! The semantic overlays (`plan/UI.md` §24): the explanation files the Python
//! semantic producers write (`stockbot.analysis.semantic`, one-shot jobs
//! `scripts/ops/data_jobs/semantic_{disclosures,news,calendar}.py`), joined
//! onto the rows the briefing (`ui.event_radar.v1`, `ui.calendar.v1`) and the
//! instrument page (`ui.instrument_overview.v1` news tab) already build.
//!
//! | file | schema | key |
//! |---|---|---|
//! | `data/observe/semantic/disclosure_semantic.json` | `disclosure_semantic.v1` | `<market>:<receipt_no>` |
//! | `data/observe/semantic/news_semantic.json` | `news_semantic.v1` | the article URL as the feed wrote it |
//! | `data/observe/semantic/calendar_semantic.json` | `calendar_semantic.v1` | the calendar row `id` |
//! | `data/observe/semantic/figure_semantic.json` | `figure_semantic.v1` | `post_id` (rows in the export's `public_figure_posts` shape + `markets`) |
//!
//! `LEGACY_IMPORT` rules: each file is read whole and closed, re-read only
//! when its length/mtime changed ([`CachedFile`]), never written. What is
//! carried is the producer's own facts: original-document facts with their
//! locator/span, the declared importance rule that fired, and the local-LLM
//! digest — its direction/risk as an *explanation* with the producer's label
//! (`AI 해석 — 매매 판단 아님`). Nothing is computed here: a slot the producer
//! did not fill keeps its reason, and an absent or unreadable file, or a row
//! the producer has not processed, is said so in the row's reason.
//!
//! The join is applied only when the builder was given the overlay
//! ([`crate::surface_http::briefing::View::with_semantic`]); without it the
//! builders' output is exactly the pre-overlay contract (the stage-1 goldens).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::briefing::{passthrough, utc_time};
use super::envelope::SourceFile;
use super::filecache::CachedFile;
use crate::legacy_import::{Outcome, SourceStatus};

/// `disclosure_semantic.v1`.
pub const DISCLOSURES_REL: &str = "data/observe/semantic/disclosure_semantic.json";
/// `news_semantic.v1`.
pub const NEWS_REL: &str = "data/observe/semantic/news_semantic.json";
/// `calendar_semantic.v1`.
pub const CALENDAR_REL: &str = "data/observe/semantic/calendar_semantic.json";
/// `figure_semantic.v1`.
pub const FIGURES_REL: &str = "data/observe/semantic/figure_semantic.json";

const DISCLOSURES_SCHEMA: &str = "disclosure_semantic.v1";
const NEWS_SCHEMA: &str = "news_semantic.v1";
const CALENDAR_SCHEMA: &str = "calendar_semantic.v1";
const FIGURES_SCHEMA: &str = "figure_semantic.v1";

/// The legacy reason sentences the join replaces when it fills the slot.
const NO_FINDINGS: &str = "원문 추출 사실 없음";
const NO_DIGEST: &str = "원문 AI 요약 없음";
const NO_DIRECTION: &str = "방향·리스크 판단 없음 — 생산자 미제공";
const NO_IMPORTANCE: &str = "생산자 중요도 미제공";
const NEWS_NO_IMPORTANCE: &str = "생산자 중요도 없음";
const NEWS_NO_SEEN: &str = "처음 본 시각 없음";
const NEWS_NO_BODY: &str = "기사 본문 미수집";
const FIGURE_NO_MARKET: &str = "인물 원문은 시장 귀속 없음(생산자 필드 없음)";
const CAL_NO_EXPECTATION: &str = "예상치 없음(공식 일정만)";
const CAL_NO_ANALYSIS: &str = "발표 해석 없음(macro_release_analysis 에 이 일정의 해석 행 없음)";

/// One parsed overlay file: its header and its items by key.
#[derive(Debug, Default)]
pub struct Layer {
    /// Everything but `items` (and the producer's `first_seen` memory).
    pub head: Map<String, Value>,
    /// `items` by key.
    pub items: HashMap<String, Map<String, Value>>,
}

fn parse_layer(schema: &'static str) -> impl Fn(&[u8]) -> Result<Arc<Layer>, String> {
    move |bytes| {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|error| format!("JSON 해석 불가: {error}"))?;
        let Value::Object(mut map) = value else {
            return Err("최상위가 객체가 아님".to_string());
        };
        if map.get("schema").and_then(Value::as_str) != Some(schema) {
            return Err(format!("schema 가 {schema} 이 아님"));
        }
        let items = match map.remove("items") {
            Some(Value::Object(items)) => items
                .into_iter()
                .filter_map(|(key, item)| match item {
                    Value::Object(item) => Some((key, item)),
                    _ => None,
                })
                .collect(),
            _ => return Err("items 객체 없음".to_string()),
        };
        map.remove("first_seen");
        Ok(Arc::new(Layer { head: map, items }))
    }
}

/// One overlay file as a tick saw it.
#[derive(Clone, Debug)]
pub struct Part {
    /// The parsed file, when it was read.
    pub layer: Option<Arc<Layer>>,
    /// Its `source.files[]` entry.
    pub file: SourceFile,
    /// A §15 section `state` block: `status` = the file's import status,
    /// `health` = `LIVE` (read, LLM available) · `PARTIAL` (read, the
    /// producer's LLM was unavailable) · `PENDING` (not written yet) ·
    /// `BROKEN` (unreadable), `as_of` = the producer's `generated_at_utc`.
    pub state: Value,
    /// `{generated_at, llm, counts, rule_version}` — the producer's header facts.
    pub detail: Value,
    /// Why there is nothing to join (`None` when read).
    pub absent: Option<String>,
}

impl Part {
    fn of(file: &CachedFile<Arc<Layer>>, name: &'static str, missing: &str) -> Part {
        let source = file.source_file(name, missing);
        let layer = file.outcome.loaded().cloned();
        let absent = match &file.outcome {
            Outcome::Loaded(_) => None,
            Outcome::Missing => Some(missing.to_string()),
            Outcome::Unreadable(reason) => Some(format!("해석 생산자 파일을 읽지 못함 — {reason}")),
        };
        let head = layer.as_ref().map(|layer| &layer.head);
        let generated = head
            .and_then(|head| head.get("generated_at_utc"))
            .and_then(Value::as_str)
            .and_then(|text| utc_time(text).ok());
        let llm = head
            .and_then(|head| head.get("llm"))
            .and_then(Value::as_object);
        let llm_down = llm
            .and_then(|llm| llm.get("status"))
            .and_then(Value::as_str)
            != Some("AVAILABLE");
        let (health, reason) = match &file.outcome {
            Outcome::Loaded(_) if llm_down => (
                "PARTIAL",
                Some(format!(
                    "AI 해석 없이 생산 — {}",
                    llm.and_then(|llm| llm.get("reason"))
                        .and_then(Value::as_str)
                        .unwrap_or("REASON_NOT_RECORDED: LLM 상태 블록에 reason 없음")
                )),
            ),
            Outcome::Loaded(_) => ("LIVE", None),
            Outcome::Missing => ("PENDING", absent.clone()),
            Outcome::Unreadable(_) => ("BROKEN", absent.clone()),
        };
        let state = json!({
            "status": source.status.code(),
            "health": health,
            "error_code": null,
            "as_of": generated,
            "as_of_date": null,
            "as_of_basis": if generated.is_some() { json!("SECTION") } else { Value::Null },
            "blank_reason": reason,
        });
        let detail = json!({
            "generated_at": generated,
            "llm": head.and_then(|head| head.get("llm")).cloned(),
            "counts": head.and_then(|head| head.get("counts")).cloned(),
            "rule_version": head.and_then(|head| head.get("rule_version")).cloned(),
        });
        Part {
            layer,
            file: source,
            state,
            detail,
            absent,
        }
    }

    fn missing(name: &'static str, rel: &str, missing: &str) -> Part {
        Part {
            layer: None,
            file: SourceFile {
                name,
                path: rel.to_string(),
                mtime: None,
                status: SourceStatus::Missing,
                blank_reason: Some(missing.to_string()),
            },
            state: json!({
                "status": SourceStatus::Missing.code(), "health": "PENDING", "error_code": null,
                "as_of": null, "as_of_date": null, "as_of_basis": null, "blank_reason": missing,
            }),
            detail: json!({"generated_at": null, "llm": null, "counts": null, "rule_version": null}),
            absent: Some(missing.to_string()),
        }
    }

    fn lookup(&self, key: &str) -> Lookup<'_> {
        match &self.layer {
            None => Lookup::NoProducer(self.absent.clone().unwrap_or_default()),
            Some(layer) => match layer.items.get(key) {
                Some(item) => Lookup::Found(item),
                None => Lookup::NotProcessed,
            },
        }
    }
}

const DISCLOSURES_MISSING: &str = "공시 원문 해석 생산자가 아직 결과를 쓰지 않음";
const NEWS_MISSING: &str = "기사 본문 해석 생산자가 아직 결과를 쓰지 않음";
const CALENDAR_MISSING: &str = "일정 해석 생산자가 아직 결과를 쓰지 않음";
const FIGURES_MISSING: &str = "인물 원문 생산자가 아직 결과를 쓰지 않음";

/// The three overlays of one tick.
#[derive(Clone, Debug)]
pub struct SemanticOverlay {
    /// `disclosure_semantic.v1`.
    pub disclosures: Part,
    /// `news_semantic.v1`.
    pub news: Part,
    /// `calendar_semantic.v1`.
    pub calendar: Part,
    /// `figure_semantic.v1`.
    pub figures: Part,
}

impl Default for SemanticOverlay {
    fn default() -> SemanticOverlay {
        SemanticOverlay {
            disclosures: Part::missing("disclosure_semantic", DISCLOSURES_REL, DISCLOSURES_MISSING),
            news: Part::missing("news_semantic", NEWS_REL, NEWS_MISSING),
            calendar: Part::missing("calendar_semantic", CALENDAR_REL, CALENDAR_MISSING),
            figures: Part::missing("figure_semantic", FIGURES_REL, FIGURES_MISSING),
        }
    }
}

/// What a join found for one row.
#[derive(Debug)]
pub enum Lookup<'a> {
    /// The producer's item.
    Found(&'a Map<String, Value>),
    /// The file was read, but the producer has not processed this row.
    NotProcessed,
    /// No file to read (the reason).
    NoProducer(String),
}

impl SemanticOverlay {
    /// The disclosure `market:receipt_no`.
    pub fn disclosure(&self, market: &str, receipt: &str) -> Lookup<'_> {
        self.disclosures.lookup(&format!("{market}:{receipt}"))
    }

    /// The article at `url` (exactly as the feed wrote it).
    pub fn news(&self, url: &str) -> Lookup<'_> {
        self.news.lookup(url)
    }

    /// The calendar row `id`.
    pub fn calendar(&self, id: &str) -> Lookup<'_> {
        self.calendar.lookup(id)
    }

    /// The markets the source registry declares for `person_id` (the figure
    /// producer publishes the registry it read) — `Err` = why none.
    pub fn figure_markets(&self, person_id: &str) -> Result<Vec<String>, String> {
        let Some(layer) = &self.figures.layer else {
            return Err(self.figures.absent.clone().unwrap_or_default());
        };
        let persons = layer
            .head
            .get("registry")
            .and_then(|block| block.get("persons"))
            .and_then(Value::as_object);
        let Some(persons) = persons else {
            return Err("발신처 등록부 없음".to_string());
        };
        match persons
            .get(person_id)
            .and_then(|person| person.get("markets"))
        {
            Some(Value::Array(markets)) if !markets.is_empty() => Ok(markets
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()),
            Some(_) => Err("발신처 등록부가 이 발신처에 시장을 선언하지 않음".to_string()),
            None => Err("발신처 등록부에 없는 발신처".to_string()),
        }
    }

    /// `source.files[]` entries of the named parts.
    pub fn files(&self, parts: &[&Part]) -> Vec<SourceFile> {
        parts.iter().map(|part| part.file.clone()).collect()
    }
}

/// The importer's side: the four files, re-read when they change.
#[derive(Debug)]
pub struct SemanticReader {
    disclosures: CachedFile<Arc<Layer>>,
    news: CachedFile<Arc<Layer>>,
    calendar: CachedFile<Arc<Layer>>,
    figures: CachedFile<Arc<Layer>>,
    overlay: Arc<SemanticOverlay>,
    polled: bool,
}

impl SemanticReader {
    /// The files below `root`. Nothing is read until [`SemanticReader::poll`].
    pub fn new(root: &Path) -> SemanticReader {
        SemanticReader {
            disclosures: CachedFile::new(root, DISCLOSURES_REL),
            news: CachedFile::new(root, NEWS_REL),
            calendar: CachedFile::new(root, CALENDAR_REL),
            figures: CachedFile::new(root, FIGURES_REL),
            overlay: Arc::new(SemanticOverlay::default()),
            polled: false,
        }
    }

    /// Re-reads what changed; returns whether the overlay changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = !self.polled;
        changed |= self.disclosures.poll(parse_layer(DISCLOSURES_SCHEMA));
        changed |= self.news.poll(parse_layer(NEWS_SCHEMA));
        changed |= self.calendar.poll(parse_layer(CALENDAR_SCHEMA));
        changed |= self.figures.poll(parse_layer(FIGURES_SCHEMA));
        self.polled = true;
        if changed {
            self.overlay = Arc::new(SemanticOverlay {
                disclosures: Part::of(
                    &self.disclosures,
                    "disclosure_semantic",
                    DISCLOSURES_MISSING,
                ),
                news: Part::of(&self.news, "news_semantic", NEWS_MISSING),
                calendar: Part::of(&self.calendar, "calendar_semantic", CALENDAR_MISSING),
                figures: Part::of(&self.figures, "figure_semantic", FIGURES_MISSING),
            });
        }
        changed
    }

    /// The overlay of the last poll.
    pub fn overlay(&self) -> Arc<SemanticOverlay> {
        Arc::clone(&self.overlay)
    }
}

// ------------------------------------------------------------------ blocks

fn object<'a>(item: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    item.get(key).and_then(Value::as_object)
}

fn text<'a>(item: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    item.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
}

fn time_of(item: &Map<String, Value>, key: &str) -> Value {
    text(item, key)
        .and_then(|text| utc_time(text).ok())
        .map_or(Value::Null, Value::String)
}

fn produced(item: &Map<String, Value>) -> Option<&Map<String, Value>> {
    object(item, "digest").filter(|digest| text(digest, "status") == Some("PRODUCED"))
}

/// `(level, importance_rule)` — the declared rule that fired.
fn importance(item: &Map<String, Value>) -> Option<(String, Value)> {
    let block = object(item, "importance")?;
    let level = text(block, "level")?.to_string();
    Some((
        level,
        json!({
            "rule_version": block.get("rule_version"),
            "rule": block.get("rule"),
            "basis": block.get("basis"),
        }),
    ))
}

/// `meaning` from a produced digest: the summary read from the document.
fn meaning(item: &Map<String, Value>) -> Option<Value> {
    let digest = produced(item)?;
    Some(json!({
        "text": digest.get("summary"),
        "model": digest.get("model"),
        "generated_at": time_of(digest, "created_at_utc"),
        "prompt_revision": digest.get("prompt_revision"),
        "source_truncated": digest.get("source_truncated"),
        "basis": "DOCUMENT",
    }))
}

/// `direction_risk` — the producer's labelled explanation (risks) with its
/// classified direction, when either exists.
///
/// The direction/tone itself is the producer's calibrated classification
/// (`direction`, [`classified_stance`]) — the generated digest carries only
/// the summary, key points and risks (owner 2026-09-27).
fn explanation(item: &Map<String, Value>) -> Option<Value> {
    let digest = produced(item);
    let direction = object(item, "direction");
    if digest.is_none() && direction.is_none() {
        return None;
    }
    let explanation = digest.and_then(|digest| object(digest, "explanation"));
    let pick = |key: &str| {
        explanation
            .and_then(|explanation| explanation.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut out = Map::new();
    out.insert("label".into(), pick("label"));
    out.insert("risks".into(), pick("risks"));
    out.insert("stance_evidence".into(), Value::Null);
    out.insert(
        "model".into(),
        digest
            .and_then(|digest| digest.get("model"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "generated_at".into(),
        digest.map_or(Value::Null, |digest| time_of(digest, "created_at_utc")),
    );
    out.insert("basis".into(), json!("AI_EXPLANATION"));
    out.extend(classified_stance(direction));
    Some(Value::Object(out))
}

/// The producer's calibrated direction/tone label as stance fields: the
/// Korean label when `DECIDED`, "판단 보류" when `UNDECIDED` (confidence
/// under the stated threshold), none when the classifier was unavailable —
/// always with its status, confidence, threshold, label and reason.
pub fn classified_stance(block: Option<&Map<String, Value>>) -> Map<String, Value> {
    let get = |key: &str| {
        block
            .and_then(|block| block.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let status = block.and_then(|block| text(block, "status"));
    let stance = match status {
        Some("DECIDED" | "UNDECIDED") => get("label_ko"),
        _ => Value::Null,
    };
    [
        ("stance", stance),
        ("stance_status", get("status")),
        ("stance_confidence", get("confidence")),
        ("stance_threshold", get("threshold")),
        ("stance_label", get("basis_label")),
        ("stance_model", get("model")),
        ("stance_input_basis", get("input_basis")),
        ("stance_reason", get("reason")),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect()
}

/// The digest's key points as key changes (`text` + cited `fact_ids`).
fn key_points(item: &Map<String, Value>) -> Option<Value> {
    let points = produced(item)?.get("key_points")?.as_array()?;
    let changes: Vec<Value> = points
        .iter()
        .filter_map(Value::as_object)
        .map(|point| json!({"text": point.get("point"), "fact_ids": point.get("fact_ids")}))
        .collect();
    (!changes.is_empty()).then_some(Value::Array(changes))
}

/// Why the AI slots are empty, as the producer said it.
fn digest_reason(item: &Map<String, Value>, what: &str) -> String {
    let Some(digest) = object(item, "digest") else {
        return format!("{what} 없음");
    };
    let why = text(digest, "reason").unwrap_or("REASON_NOT_RECORDED: 다이제스트에 reason 없음");
    match text(digest, "status") {
        Some("UNAVAILABLE") => format!("{what} 없음 — {why}"),
        Some("REJECTED") => format!("{what} 폐기 — {why}"),
        Some("PENDING") => format!("{what} 대기 — {why}"),
        Some("NOT_ATTEMPTED") => format!("{what} 없음 — {why}"),
        _ => format!("{what} 없음"),
    }
}

fn array_or_empty(item: &Map<String, Value>, key: &str) -> Value {
    match item.get(key) {
        Some(Value::Array(items)) => passthrough(Value::Array(items.clone())),
        _ => Value::Array(Vec::new()),
    }
}

/// `" · "`-joined reason with `drop` pieces removed and `add` appended.
fn rewrite(reason: &Value, drop: &[&str], add: &[String]) -> Value {
    let mut pieces: Vec<String> = reason
        .as_str()
        .map(|text| {
            text.split(" · ")
                .filter(|piece| {
                    !drop
                        .iter()
                        .any(|gone| *piece == *gone || piece.starts_with(&format!("{gone} ")))
                })
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    for piece in add {
        if !piece.is_empty() && !pieces.contains(piece) {
            pieces.push(piece.clone());
        }
    }
    if pieces.is_empty() {
        Value::Null
    } else {
        Value::String(pieces.join(" · "))
    }
}

fn append(target: &mut Value, key: &str, reason: String) {
    let current = target.get(key).cloned().unwrap_or(Value::Null);
    target[key] = rewrite(&current, &[], &[reason]);
}

// ------------------------------------------------------------------- joins

/// Joins a disclosure row (`ui.event_radar.v1` item shape). Returns the
/// importance level the join set (for the D2 top-5 rank).
pub fn apply_disclosure(row: &mut Value, lookup: Lookup<'_>) -> Option<String> {
    let item = match lookup {
        Lookup::Found(item) => item,
        Lookup::NotProcessed => {
            append(
                &mut row["interpretation"],
                "blank_reason",
                "공시 원문 해석 생산자가 아직 이 공시를 처리하지 않음".to_string(),
            );
            return None;
        }
        Lookup::NoProducer(reason) => {
            append(&mut row["interpretation"], "blank_reason", reason);
            return None;
        }
    };
    let level = importance(item).map(|(level, rule)| {
        row["importance"] = json!(level);
        row["importance_rule"] = rule;
        level
    });
    let interp = &mut row["interpretation"];
    let mut drop: Vec<&str> = Vec::new();
    let mut add: Vec<String> = Vec::new();
    let facts = array_or_empty(item, "facts");
    let has_facts = facts.as_array().is_some_and(|facts| !facts.is_empty());
    interp["facts"] = facts;
    let document = object(item, "document");
    interp["document"] = document.map_or(Value::Null, |document| {
        passthrough(Value::Object(document.clone()))
    });
    // The producer read the original: its status is the document's status now
    // (a feed status such as "not fetched" would contradict the facts beside it).
    if let Some(status @ ("FETCHED" | "CACHED")) =
        document.and_then(|document| text(document, "status"))
    {
        interp["document_status"] = json!(status);
    }
    if interp["key_changes"].is_null() {
        let findings = array_or_empty(item, "findings");
        if findings
            .as_array()
            .is_some_and(|findings| !findings.is_empty())
        {
            interp["key_changes"] = findings;
        }
    }
    if !interp["key_changes"].is_null() || has_facts {
        drop.push(NO_FINDINGS);
    }
    let legacy_meaning = !interp["meaning"].is_null();
    if !legacy_meaning {
        if let Some(meaning) = meaning(item) {
            interp["meaning"] = meaning;
        }
        if let Some(status) = object(item, "digest").and_then(|digest| text(digest, "status")) {
            interp["status"] = json!(status);
        }
    }
    drop.push(NO_DIGEST);
    drop.push(NO_DIRECTION);
    if let Some(explanation) = explanation(item) {
        interp["direction_risk"] = explanation;
    }
    // One sentence for the generated slots, as the producer gave it (a summary
    // already read by the legacy digest keeps its place).
    if produced(item).is_none() {
        add.push(if legacy_meaning {
            digest_reason(item, "AI 위험 요인")
        } else {
            digest_reason(item, "원문 AI 요약·해석")
        });
    }
    let reason = interp["blank_reason"].clone();
    interp["blank_reason"] = rewrite(&reason, &drop, &add);
    level
}

/// Joins a news row. `symbol` names a mentioned instrument (`symbols[]`
/// entry) the way the builder names its own. Returns the importance level.
pub fn apply_news(
    row: &mut Value,
    lookup: Lookup<'_>,
    mut symbol: impl FnMut(&str, &str) -> Value,
) -> Option<String> {
    let item = match lookup {
        Lookup::Found(item) => item,
        Lookup::NotProcessed => {
            append(
                row,
                "blank_reason",
                "기사 본문 해석 생산자가 아직 이 기사를 처리하지 않음".to_string(),
            );
            return None;
        }
        Lookup::NoProducer(reason) => {
            append(row, "blank_reason", reason);
            return None;
        }
    };
    let mut drop: Vec<&str> = vec![NEWS_NO_BODY];
    let mut add: Vec<String> = Vec::new();
    let level = match importance(item) {
        Some((level, rule)) => {
            row["importance"] = json!(level);
            row["importance_rule"] = rule;
            drop.push(NEWS_NO_IMPORTANCE);
            Some(level)
        }
        None => None,
    };
    if row["seen_at"].is_null() {
        let seen = time_of(item, "first_seen_at_utc");
        if !seen.is_null() {
            row["seen_at"] = seen;
            row["seen_at_basis"] = json!("SEMANTIC_PRODUCER_FIRST_SEEN");
            drop.push(NEWS_NO_SEEN);
        }
    }
    let empty = row["symbols"].as_array().is_none_or(Vec::is_empty);
    if empty {
        let mentioned: Vec<Value> = item
            .get("symbols")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter_map(|entry| Some(symbol(text(entry, "market")?, text(entry, "code")?)))
            .collect();
        if !mentioned.is_empty() {
            row["symbols"] = Value::Array(mentioned);
        }
    }
    let body = object(item, "body");
    let body_status = body.and_then(|body| text(body, "status"));
    if matches!(body_status, Some("COLLECTED" | "CACHED")) {
        let mut reasons: Vec<String> = Vec::new();
        let meaning = meaning(item);
        if meaning.is_none() {
            reasons.push(digest_reason(item, "기사 본문 AI 메모"));
        }
        let direction = explanation(item);
        let status = object(item, "digest")
            .and_then(|digest| text(digest, "status"))
            .map_or(Value::Null, |status| json!(status));
        row["interpretation"] = json!({
            "what": row["title"].clone(),
            "key_changes": key_points(item),
            "facts": array_or_empty(item, "facts"),
            "meaning": meaning,
            "direction_risk": direction,
            "status": status,
            "document_status": body_status,
            "document": body.map_or(Value::Null, |body| passthrough(Value::Object(body.clone()))),
            "blank_reason": if reasons.is_empty() { Value::Null } else { json!(reasons.join(" · ")) },
        });
    } else {
        let why = body
            .and_then(|body| text(body, "reason"))
            .unwrap_or("수집 전");
        add.push(format!("{NEWS_NO_BODY} — {why}"));
    }
    let reason = row["blank_reason"].clone();
    row["blank_reason"] = rewrite(&reason, &drop, &add);
    level
}

/// Facts carried per item on a list model (the event radar): the first
/// `limit` in the producer's order (labelled table facts first), with
/// `facts_total` beside them when cut — the instrument page carries all.
pub const LIST_FACTS: usize = 6;

/// Cuts `interpretation.facts` of a joined row to `limit`, saying how many there were.
pub fn cap_facts(row: &mut Value, limit: usize) {
    let interp = &mut row["interpretation"];
    let Some(facts) = interp.get_mut("facts").and_then(Value::as_array_mut) else {
        return;
    };
    let total = facts.len();
    if total > limit {
        facts.truncate(limit);
        interp["facts_total"] = json!(total);
        interp["facts_truncated"] = json!(true);
    }
}

/// Joins a public-figure row: the markets the source registry declares.
pub fn apply_figure(row: &mut Value, markets: Result<Vec<String>, String>) {
    let reason = row["blank_reason"].clone();
    match markets {
        Ok(markets) => {
            if markets.len() == 1 {
                row["market"] = json!(markets[0]);
            }
            row["markets"] = json!(markets);
            row["market_basis"] = json!("SOURCE_REGISTRY");
            row["blank_reason"] = rewrite(&reason, &[FIGURE_NO_MARKET], &[]);
        }
        Err(why) => {
            row["markets"] = json!([]);
            row["blank_reason"] = rewrite(
                &reason,
                &[FIGURE_NO_MARKET],
                &[format!("인물 원문은 시장 귀속 없음 — {why}")],
            );
        }
    }
}

/// Joins a calendar row (`ui.calendar.v1`).
pub fn apply_calendar(row: &mut Value, lookup: Lookup<'_>) {
    let item = match lookup {
        Lookup::Found(item) => item,
        Lookup::NotProcessed => {
            append(
                row,
                "blank_reason",
                "일정 해석 생산자가 아직 이 일정을 처리하지 않음".to_string(),
            );
            return;
        }
        Lookup::NoProducer(reason) => {
            append(row, "blank_reason", reason);
            return;
        }
    };
    let mut drop: Vec<&str> = Vec::new();
    let mut add: Vec<String> = Vec::new();
    match object(item, "importance") {
        Some(block) => {
            match text(block, "level") {
                Some(level) => {
                    row["importance"] = json!(level);
                    drop.push(NO_IMPORTANCE);
                }
                None => {
                    if let Some(why) = text(block, "blank_reason") {
                        drop.push(NO_IMPORTANCE);
                        add.push(format!("중요도 없음 — {why}"));
                    }
                }
            }
            row["importance_rule"] = json!({
                "rule_version": block.get("rule_version"),
                "rule": block.get("rule"),
                "basis": block.get("basis"),
            });
        }
        None => row["importance_rule"] = Value::Null,
    }
    let expectation = object(item, "expectation");
    row["expectation_source"] = expectation.map_or(Value::Null, |block| {
        passthrough(Value::Object(block.clone()))
    });
    if let Some(why) = expectation.and_then(|block| text(block, "reason"))
        && row["expected"].is_null()
    {
        drop.push(CAL_NO_EXPECTATION);
        add.push(format!("예상치 없음 — {why}"));
    }
    let reading = object(item, "release_reading");
    match reading {
        Some(reading) => {
            let status = text(reading, "status");
            let mut block = json!({
                "status": status,
                "released_at": time_of(reading, "released_at_utc"),
                "actual_first_captured_at": time_of(reading, "actual_first_captured_at_utc"),
                "reaction_captured_at": time_of(reading, "reaction_captured_at_utc"),
                "codes": reading.get("codes").cloned().unwrap_or(Value::Null),
                "numbers": reading.get("numbers").cloned().unwrap_or(Value::Null),
                "reactions": array_or_empty(reading, "reactions"),
                "facts": array_or_empty(reading, "facts"),
                "summary": null,
                "key_points": null,
                "explanation": null,
                "blank_reason": reading.get("reason"),
            });
            if let Some(economic) = reading.get("economic_reading") {
                let supported = economic["schema"] == "macro_economic_reading.v1"
                    && economic["rule_version"] == "macro-economic.v1.official_current_series"
                    && economic["authority"] == "EXPLANATION_ONLY"
                    && economic["trade_weight"].as_u64() == Some(0)
                    && economic["event_id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty())
                    && economic.get("event_id") == row.get("id")
                    && (economic["status"] == "NOT_READY"
                        || (economic["status"] == "OBSERVED_FACTOR"
                            && economic["observation"]["value"].as_f64().is_some()
                            && economic["observation"].get("unit")
                                == reading.get("numbers").and_then(|n| n.get("unit"))
                            && economic["observation"].get("value")
                                == reading.get("numbers").and_then(|n| n.get("actual"))));
                block["economic_reading"] = if supported {
                    let mut view = economic.clone();
                    if let Some(labor) = economic.get("labor_context") {
                        let valid = labor["schema"] == "macro_labor_context.v1"
                            && labor["rule_version"] == "macro-labor.v1.current_series"
                            && labor["authority"] == "EXPLANATION_ONLY"
                            && labor["trade_weight"].as_u64() == Some(0)
                            && labor["regime_status"] == "NOT_DETERMINED"
                            && labor["company_effect_status"] == "NOT_EVALUATED"
                            && matches!(
                                labor["status"].as_str(),
                                Some("COMPLETE_LEVELS" | "PARTIAL" | "NOT_READY")
                            )
                            && labor["hash_basis"] == "STORED_CAPTURE_RECEIPT"
                            && labor["raw_sha256"].as_str().is_some()
                            && labor.get("raw_sha256")
                                == economic["source_receipt"].get("raw_sha256")
                            && labor["captured_at_utc"].as_str().is_some()
                            && labor.get("captured_at_utc")
                                == economic["source_receipt"].get("captured_at_utc")
                            && labor["data_period"].as_str().is_some()
                            && labor.get("data_period")
                                == economic["observation"].get("data_period");
                        if !valid {
                            view["labor_context"] = Value::Null;
                            view["raw_labor_context"] = labor.clone();
                            view["labor_context_blank_reason"] = json!(
                                "고용 구성의 판본·권한·기간·수집 근거가 일치하지 않아 표시를 보류합니다"
                            );
                        }
                    }
                    view
                } else {
                    Value::Null
                };
                if !supported {
                    block["raw_economic_reading"] = economic.clone();
                    block["economic_reading_blank_reason"] = json!(
                        "경제 해석의 판본·권한·일정·실제값 근거가 일치하지 않아 표시를 보류합니다"
                    );
                }
            }
            if let Some(validation) = reading.get("reaction_validation") {
                block["reaction_validation"] = validation.clone();
                let codes = object(reading, "codes");
                let numbers = object(reading, "numbers");
                if validation.get("schema").and_then(Value::as_str)
                    == Some("macro_reaction_validation.v1")
                    && codes.and_then(|codes| text(codes, "policy_version"))
                        == Some("macro-interpretation.v3.reaction_receipt")
                {
                    let mut interpretation = codes.cloned().unwrap_or_default();
                    for key in ["surprise", "revision"] {
                        interpretation.insert(
                            key.to_string(),
                            numbers
                                .and_then(|n| n.get(key))
                                .cloned()
                                .unwrap_or(Value::Null),
                        );
                    }
                    row["interpretation"] = Value::Object(interpretation);
                    for key in ["actual", "unit"] {
                        row[key] = numbers
                            .and_then(|n| n.get(key))
                            .cloned()
                            .unwrap_or(Value::Null);
                    }
                    row["released_at"] = block["released_at"].clone();
                    row["previous"] = json!({
                        "value": numbers.and_then(|n| n.get("previous")),
                        "initial": numbers.and_then(|n| n.get("previous_initial")),
                        "revised": numbers.and_then(|n| n.get("previous_revised")),
                    });
                    row["expected"] = json!({
                        "survey_consensus": numbers.and_then(|n| n.get("consensus")),
                        "consensus_source": numbers.and_then(|n| n.get("consensus_source")),
                        "consensus_captured_at": numbers.map_or(Value::Null, |n| time_of(n, "consensus_captured_at_utc")),
                        "model_nowcast": numbers.and_then(|n| n.get("model_nowcast")),
                        "model_nowcast_source": numbers.and_then(|n| n.get("model_nowcast_source")),
                        "model_nowcast_as_of": numbers.map_or(Value::Null, |n| time_of(n, "model_nowcast_as_of")),
                    });
                    if let Some(reason) =
                        numbers.and_then(|n| text(n, "model_nowcast_unavailable_reason"))
                    {
                        append(&mut block, "blank_reason", reason.to_string());
                    }
                } else {
                    row["interpretation"] = Value::Null;
                    block["raw_reactions"] = block["reactions"].clone();
                    block["raw_reaction_validation"] = validation.clone();
                    block["reactions"] = json!([]);
                    block["reaction_validation"] = json!({
                        "status": "UNVERIFIED", "status_label": "측정 판본 미확인",
                        "verification_limit": "지원되지 않는 측정 근거는 이전 반응값으로 채우지 않음"
                    });
                    add.push("반응 측정 판본 미확인 — 이전 판정으로 채우지 않음".to_string());
                }
            }
            let wrapper: Map<String, Value> = ["digest", "direction"]
                .into_iter()
                .filter_map(|key| Some((key.to_string(), reading.get(key)?.clone())))
                .collect();
            block["explanation"] = explanation(&wrapper).unwrap_or(Value::Null);
            if object(reading, "digest").is_some() {
                match meaning(&wrapper) {
                    Some(meaning) => {
                        block["summary"] = meaning;
                        block["key_points"] = key_points(&wrapper).unwrap_or(Value::Null);
                    }
                    None => append(
                        &mut block,
                        "blank_reason",
                        digest_reason(&wrapper, "발표 AI 해석"),
                    ),
                }
            }
            if status == Some("BEFORE_RELEASE") || status == Some("OBSERVED") {
                drop.push(CAL_NO_ANALYSIS);
            }
            if status == Some("BEFORE_RELEASE") {
                add.push("발표 전 — 해석은 발표 뒤".to_string());
            }
            row["release_reading"] = block;
        }
        None => row["release_reading"] = Value::Null,
    }
    let reason = row["blank_reason"].clone();
    row["blank_reason"] = rewrite(&reason, &drop, &add);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_drops_whole_pieces_and_prefixed_pieces_only() {
        let reason = json!(
            "생산자 중요도 미제공 · 예상치 없음(공식 일정만) · 기사 본문 미수집 — 제목·링크만"
        );
        assert_eq!(
            rewrite(
                &reason,
                &[NO_IMPORTANCE, NEWS_NO_BODY],
                &["새 사유".to_string()]
            ),
            json!("예상치 없음(공식 일정만) · 새 사유")
        );
        assert_eq!(
            rewrite(&json!("생산자 중요도 미제공"), &[NO_IMPORTANCE], &[]),
            Value::Null
        );
    }
}
