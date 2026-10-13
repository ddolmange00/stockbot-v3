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

use super::blank;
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
        let mut state = json!({
            "status": source.status.code(),
            "health": health,
            "error_code": null,
            "as_of": generated,
            "as_of_date": null,
            "as_of_basis": if generated.is_some() { json!("SECTION") } else { Value::Null },
            "blank_reason": reason,
        });
        let mut detail = json!({
            "generated_at": generated,
            "llm": head.and_then(|head| head.get("llm")).cloned(),
            "counts": head.and_then(|head| head.get("counts")).cloned(),
            "rule_version": head.and_then(|head| head.get("rule_version")).cloned(),
        });
        // SB-52: an absent file is not produced yet, an unreadable one is an error; a read file
        // states its own time, LLM, counts and rule (the figure producer declares no rule).
        let unread = match &file.outcome {
            Outcome::Loaded(_) => None,
            Outcome::Missing => Some(blank::not_ready(missing, None, None, "")),
            Outcome::Unreadable(why) => Some(blank::error(
                "해석 생산자 파일을 읽지 못함",
                &source.path,
                why,
                None,
            )),
        };
        let stamp = head.and_then(|head| head.get("generated_at_utc"));
        let no_time = || match stamp {
            Some(Value::String(raw)) if !raw.trim().is_empty() => blank::unjudgeable(
                format!("해석 파일의 생성 시각을 시각으로 읽지 못함({raw})"),
                &format!("{} generated_at_utc", source.path),
                "시각 형식 오류",
            ),
            _ => blank::unjudgeable(
                "해석 파일 머리에 생성 시각(generated_at_utc) 없음",
                &format!("{} generated_at_utc", source.path),
                "시각 없음",
            ),
        };
        blank::reason_nulls(&mut state, |key| match (key, &unread) {
            ("as_of_date", _) => blank::not_applicable(
                "해석 파일의 시각은 일시(as_of)로 실림 — 날짜 칸은 날짜만 쓰는 구획용",
            ),
            ("error_code", None) => {
                blank::not_applicable("해석 파일을 읽음 — 오류 없음, 오류 코드 없음")
            }
            (_, Some(why)) => why.clone(),
            ("as_of" | "as_of_basis", None) => no_time(),
            (_, None) => column_blank(key, &source.path),
        });
        if let Some(llm) = detail.get_mut("llm").filter(|value| value.is_object()) {
            let status = llm
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("상태 칸 없음")
                .to_string();
            blank::reason_nulls(llm, |key| match (key, status.as_str()) {
                ("reason", "AVAILABLE") => {
                    blank::not_applicable("LLM 사용 가능(AVAILABLE) — 불가 사유 없음")
                }
                ("reason", other) => blank::unjudgeable(
                    format!("LLM {other} 인데 사유 칸 없음"),
                    &format!("{} llm.reason", source.path),
                    "사유 칸 없음",
                ),
                _ => column_blank(key, &format!("{} llm", source.path)),
            });
        }
        blank::reason_nulls(&mut detail, |key| match (key, &unread) {
            (_, Some(why)) => why.clone(),
            ("generated_at", None) => no_time(),
            ("rule_version", None) if name == "figure_semantic" => blank::not_applicable(
                "인물 원문 생산자는 중요도 선언 규칙을 쓰지 않음 — 규칙 판본 없음(관련도는 원문 해석)",
            ),
            (_, None) => blank::unjudgeable(
                format!("해석 파일 머리에 {key} 없음"),
                &format!("{} {key}", source.path),
                "값 없음",
            ),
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
        // Before the first poll every cell is blank for the file's absence (not produced yet).
        let why = blank::not_ready(missing, None, None, "");
        let mut state = json!({
            "status": SourceStatus::Missing.code(), "health": "PENDING", "error_code": null,
            "as_of": null, "as_of_date": null, "as_of_basis": null, "blank_reason": missing,
        });
        blank::reason_nulls(&mut state, |_| why.clone());
        let mut detail =
            json!({"generated_at": null, "llm": null, "counts": null, "rule_version": null});
        blank::reason_nulls(&mut detail, |_| why.clone());
        Part {
            layer: None,
            file: SourceFile {
                name,
                path: rel.to_string(),
                mtime: None,
                status: SourceStatus::Missing,
                blank_reason: Some(missing.to_string()),
            },
            state,
            detail,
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
    let mut rule = json!({
        "rule_version": block.get("rule_version"),
        "rule": block.get("rule"),
        "basis": block.get("basis"),
    });
    reason_rule(&mut rule, "semantic importance");
    Some((level, rule))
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

// ── SB-52: why a joined cell is blank ────────────────────────────────────────
//
// The join puts the reason beside every blank cell it writes, read from the producer's item
// (`stockbot.analysis.semantic.*`): a fact without a row label or a unit, a document receipt of
// an original not read, a digest not produced (and why), a direction not decided. A cell the join
// fills loses the reason the builder left beside its blank; a cell the join leaves blank with a
// cause of its own takes that cause.

/// A cell of `source` the producer's item left blank with no cause defined here — names the
/// field.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// Drops the reason a builder left beside `key` of `row` once the join filled the cell.
fn filled(row: &mut Value, key: &str) {
    if row.get(key).is_some_and(|value| !value.is_null())
        && let Some(map) = row.as_object_mut()
    {
        map.remove(&format!("{key}_blank_reason"));
    }
}

/// Sets the reason beside `key` of `row` — the join's own cause for a cell it leaves blank,
/// replacing the builder's.
fn because(row: &mut Value, key: &str, reason: Value) {
    if row.get(key).is_some_and(Value::is_null)
        && let Some(map) = row.as_object_mut()
    {
        map.insert(format!("{key}_blank_reason"), reason);
    }
}

/// Why a generated slot is blank, as the producer said it ([`digest_reason`]): a pending digest
/// is not produced yet; an unavailable (no LLM), rejected (output refused) or not attempted (no
/// original, below the importance floor) one stays blank with its reason.
fn digest_blank(item: &Map<String, Value>, what: &str) -> Value {
    let sentence = digest_reason(item, what);
    match object(item, "digest").and_then(|digest| text(digest, "status")) {
        Some("PENDING") => blank::not_ready(sentence, None, None, ""),
        Some(code) => blank::unjudgeable(sentence, "semantic 다이제스트 status", code),
        None => blank::unjudgeable(sentence, "semantic 다이제스트", "다이제스트 없음"),
    }
}

/// Why a cell of a producer fact (`semantic/facts.py` `extract_facts`, `semantic/calendar.py`
/// `release_facts`) is blank: a fact read from a sentence has no row label; a date, a party, a
/// code or a statement has no unit; a labelled number whose row states no unit is not given one
/// (never guessed).
fn reason_facts(facts: &mut Value, source: &str) {
    let Some(rows) = facts.as_array_mut() else {
        return;
    };
    for fact in rows {
        let kind = fact
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("종류 칸 없음")
            .to_string();
        blank::reason_nulls(fact, |key| match (key, kind.as_str()) {
            ("label", _) => blank::not_applicable("문장에서 뽑은 사실 — 표 행 이름표 없음"),
            ("unit", "NUMBER") => blank::unjudgeable(
                "표 행 이름표가 단위를 밝히지 않은 숫자 — 단위를 짐작하지 않음",
                &format!("{source}.unit"),
                "단위 없음",
            ),
            ("unit", "ACTUAL" | "CONSENSUS" | "NOWCAST" | "PREVIOUS" | "SURPRISE" | "REACTION") => {
                blank::unjudgeable(
                    "발표 원장에 단위 없음 — 수치 사실에 단위를 붙이지 못함",
                    &format!("{source}.unit"),
                    "단위 없음",
                )
            }
            ("unit", other) => {
                blank::not_applicable(format!("{other} 사실(날짜·이름·코드·근거) — 단위 없음"))
            }
            _ => column_blank(key, source),
        });
    }
}

/// Why a cell of a producer's original-document receipt is blank (`semantic/disclosures.py`
/// `document`, `semantic/news.py` `body`): an original not read (no credential, not fetched,
/// refused, failed) has no size, fingerprint, address or time — its reason says why; one read
/// has no failure reason; a cached original whose record kept no fetch time has none.
fn reason_document(document: &mut Value, source: &str) {
    let status = document
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("상태 칸 없음")
        .to_string();
    let read = matches!(status.as_str(), "FETCHED" | "CACHED" | "COLLECTED");
    let why = document
        .get("reason")
        .and_then(Value::as_str)
        .filter(|why| !why.trim().is_empty())
        .map(str::to_string);
    blank::reason_nulls(document, |key| match key {
        "reason" if read => {
            blank::not_applicable(format!("원문을 읽음({status}) — 실패 사유 없음"))
        }
        "reason" => blank::unjudgeable(
            format!("원문 {status} — 생산자가 사유를 싣지 않음"),
            &format!("{source}.reason"),
            "사유 칸 없음",
        ),
        "fetched_at_utc" if read => blank::unjudgeable(
            format!("원문 {status} — 캐시 기록에 수집 시각(fetched_at_utc) 없음"),
            &format!("{source}.fetched_at_utc"),
            "시각 없음",
        ),
        _ if !read => blank::unjudgeable(
            format!(
                "원문을 읽지 않음({status}) — {}",
                why.as_deref().unwrap_or("생산자 사유 칸 비어 있음")
            ),
            source,
            &status,
        ),
        _ => column_blank(key, source),
    });
}

/// Why a cell of a declared importance rule's `basis` is blank (`semantic/importance.py`): the row
/// had no such input — a news feed without a topic, a disclosure without its form or risk
/// level, a calendar row without its code or the foreign source's own tier.
fn reason_rule(rule: &mut Value, source: &str) {
    if let Some(basis) = rule.get_mut("basis").filter(|value| value.is_object()) {
        blank::reason_nulls(basis, |key| match key {
            "producer_topic" => blank::not_applicable(
                "뉴스 피드가 이 기사에 주제(topic)를 싣지 않음 — 주제 규칙 대상 아님",
            ),
            "importance_raw" => blank::unjudgeable(
                "해외 일정 원천이 등급을 주지 않음",
                &format!("{source} basis.importance_raw"),
                "등급 없음",
            ),
            "form_type" => blank::unjudgeable(
                "공시 행에 서식(form_type) 없음",
                &format!("{source} basis.form_type"),
                "값 없음",
            ),
            "risk_level" => blank::unjudgeable(
                "공시 행에 위험 등급(risk_level) 없음",
                &format!("{source} basis.risk_level"),
                "값 없음",
            ),
            "code" => blank::unjudgeable(
                "일정 행에 지표·종목 코드 없음",
                &format!("{source} basis.code"),
                "값 없음",
            ),
            _ => column_blank(key, &format!("{source} basis")),
        });
    }
    blank::reason_nulls(rule, |key| column_blank(key, source));
}

/// Why a cell of `meaning` ([`meaning`], a produced digest's summary) is blank: the digest record
/// states no such field.
fn reason_meaning(block: &mut Value, item: &Map<String, Value>) {
    let digest = object(item, "digest");
    blank::reason_nulls(block, |key| match key {
        "generated_at" => match digest.and_then(|digest| digest.get("created_at_utc")) {
            Some(Value::String(raw)) if !raw.trim().is_empty() => blank::unjudgeable(
                format!("다이제스트 생성 시각을 시각으로 읽지 못함({raw})"),
                "semantic 다이제스트 created_at_utc",
                "시각 형식 오류",
            ),
            _ => column_blank("created_at_utc", "semantic 다이제스트"),
        },
        "source_truncated" => blank::unjudgeable(
            "다이제스트가 원문 잘림 여부(source_truncated)를 싣지 않음",
            "semantic 다이제스트 source_truncated",
            "값 없음",
        ),
        _ => column_blank(key, "semantic 다이제스트"),
    });
}

/// Why a cell of `direction_risk` ([`explanation`]) is blank: the generated explanation (label,
/// risks, model, time) exists only for a produced digest; the direction is the calibrated
/// classifier's label — none when it did not decide, no evidence sentence ever (the classifier
/// gives a label, not a sentence).
fn reason_explanation(block: &mut Value, item: &Map<String, Value>, what: &str) {
    let made = produced(item).is_some();
    let direction = object(item, "direction");
    let status = direction
        .and_then(|direction| text(direction, "status"))
        .unwrap_or("상태 칸 없음")
        .to_string();
    blank::reason_nulls(block, |key| match key {
        "stance_evidence" => {
            blank::not_applicable("어조는 분류기 라벨 — 근거 문장(stance_evidence)은 내지 않음")
        }
        "label" | "risks" | "model" | "generated_at" if !made => digest_blank(item, what),
        "label" | "risks" => blank::unjudgeable(
            format!("AI 설명(explanation)에 {key} 없음"),
            "semantic 다이제스트 explanation",
            "값 없음",
        ),
        "generated_at" => column_blank("created_at_utc", "semantic 다이제스트"),
        key if key.starts_with("stance") && direction.is_none() => blank::unjudgeable(
            "의미 생산자 항목에 어조 분류(direction) 없음",
            "semantic direction",
            "블록 없음",
        ),
        "stance" => blank::unjudgeable(
            format!("어조 분류 {status} — 라벨 없음"),
            "semantic direction status",
            &status,
        ),
        key if key.starts_with("stance_") => blank::unjudgeable(
            format!(
                "어조 분류({status}) 블록에 {} 없음",
                key.trim_start_matches("stance_")
            ),
            "semantic direction",
            "값 없음",
        ),
        _ => column_blank(key, "semantic direction_risk"),
    });
}

/// Why a cell of a calendar row's `expectation_source` is blank (`semantic/calendar.py`
/// `expectation`): a KR release has no consensus source (`NO_SOURCE`), a foreign schedule
/// carries no numeric expectation, a US release's survey source is the consensus' own — absent
/// when there is none — and its model source the nowcast's.
fn reason_expectation(block: &mut Value) {
    let status = block
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("상태 칸 없음")
        .to_string();
    let why = block
        .get("reason")
        .and_then(Value::as_str)
        .filter(|why| !why.trim().is_empty())
        .map(str::to_string);
    let note = block
        .get("note")
        .and_then(Value::as_str)
        .map(str::to_string);
    let model_why = block
        .get("model_unavailable_reason")
        .and_then(Value::as_str)
        .map(str::to_string);
    let survey = block
        .get("survey_source")
        .is_some_and(|value| !value.is_null());
    blank::reason_nulls(block, |key| match (key, status.as_str()) {
        (_, "NO_SOURCE") => blank::not_applicable(format!(
            "예상치 원천 없음(NO_SOURCE) — {}",
            why.as_deref().unwrap_or("생산자 사유 칸 비어 있음")
        )),
        ("reason", "SURVEY") => {
            blank::not_applicable("설문 예상치 있음(SURVEY) — 없을 때만 쓰는 사유 칸")
        }
        ("reason", _) if note.is_some() => blank::not_applicable(format!(
            "숫자 예상치를 싣지 않는 일정 — {}",
            note.as_deref().unwrap_or_default()
        )),
        ("survey_source" | "model_source" | "survey_source_label", _) if note.is_some() => {
            blank::not_applicable(format!(
                "숫자 예상치를 싣지 않는 일정 — {}",
                note.as_deref().unwrap_or_default()
            ))
        }
        ("survey_source", _) => blank::unjudgeable(
            why.clone()
                .unwrap_or_else(|| "발표 원장에 설문 예상치 출처 없음".to_string()),
            "macro_releases consensus_source",
            "출처 없음",
        ),
        ("survey_source_label", _) if !survey => {
            blank::not_applicable("설문 예상치 출처 없음 — 출처 이름표 없음")
        }
        ("survey_source_label", _) => blank::unjudgeable(
            "설문 출처가 출처 이름표 표(US_CONSENSUS_SOURCES)에 없음",
            "calendar_semantic US_CONSENSUS_SOURCES",
            "표에 없음",
        ),
        ("model_source", _) => blank::unjudgeable(
            model_why.clone().unwrap_or_else(|| {
                "발표 원장에 모델 예측 출처(model_nowcast_source) 없음".to_string()
            }),
            "macro_releases model_nowcast_source",
            "출처 없음",
        ),
        _ => column_blank(key, "calendar_semantic expectation"),
    });
}

/// Why a cell of a release reading's `reactions[]` row is blank (`semantic/calendar.py`
/// `reaction_rows`): an axis without a verified measurement has no basis or proof (its `gap` says
/// why); a verified axis has no gap; a window without a change says why itself.
fn reason_reactions(reactions: &mut Value) {
    const ROWS: &str = "calendar_semantic release_reading reactions[]";
    let Some(rows) = reactions.as_array_mut() else {
        return;
    };
    for row in rows {
        let gap = row.get("gap").and_then(Value::as_str).map(str::to_string);
        let axis = row
            .get("axis")
            .and_then(Value::as_str)
            .unwrap_or("축")
            .to_string();
        let measured = row.get("basis").is_some_and(|value| !value.is_null())
            || row
                .get("windows")
                .and_then(Value::as_array)
                .is_some_and(|windows| !windows.is_empty());
        if let Some(windows) = row.get_mut("windows").and_then(Value::as_array_mut) {
            for window in windows {
                let why = window
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                blank::reason_nulls(window, |key| match &why {
                    Some(why) => blank::unjudgeable(
                        format!("{axis} 창 값 없음 — {why}"),
                        &format!("{ROWS}.windows"),
                        "측정 불가",
                    ),
                    None => column_blank(key, &format!("{ROWS}.windows")),
                });
            }
        }
        blank::reason_nulls(row, |key| match key {
            "gap" if measured => {
                blank::not_applicable(format!("{axis} 축은 검증된 측정 — 결손 없음"))
            }
            "gap" => blank::unjudgeable(
                format!("{axis} 축에 측정도 결손 사유도 없음"),
                &format!("{ROWS}.gap"),
                "사유 칸 없음",
            ),
            "raw_basis" => blank::unjudgeable(
                format!("반응 원장에 {axis} 축의 원 측정 기준(raw_basis) 없음"),
                &format!("{ROWS}.raw_basis"),
                "값 없음",
            ),
            _ if !measured => blank::unjudgeable(
                format!(
                    "{axis} 축은 검증된 측정 근거 없음 — {}",
                    gap.as_deref().unwrap_or("결손 사유 칸 비어 있음")
                ),
                &format!("{ROWS}.{key}"),
                "측정 근거 없음",
            ),
            _ => column_blank(key, ROWS),
        });
    }
}

/// Why a cell of a calendar row's `release_reading` is blank (`semantic/calendar.py`): a reading
/// that is not `OBSERVED` (before the release, out of its window, no source for the market) has
/// only its status and reason; an observed one has its codes, numbers, reactions and facts, and
/// its AI summary, key points and explanation once the digest is produced.
fn reason_reading(block: &mut Value, reading: &Map<String, Value>, wrapper: &Map<String, Value>) {
    const READING: &str = "calendar_semantic release_reading";
    let status = text(reading, "status")
        .unwrap_or("상태 칸 없음")
        .to_string();
    let why = text(reading, "reason")
        .unwrap_or("생산자 사유 칸 비어 있음")
        .to_string();
    if let Some(facts) = block.get_mut("facts") {
        reason_facts(facts, &format!("{READING}.facts"));
    }
    for key in ["reactions", "raw_reactions"] {
        if let Some(reactions) = block.get_mut(key) {
            reason_reactions(reactions);
        }
    }
    if let Some(explanation) = block
        .get_mut("explanation")
        .filter(|value| value.is_object())
    {
        reason_explanation(explanation, wrapper, "발표 AI 해석");
    }
    if let Some(summary) = block.get_mut("summary").filter(|value| value.is_object()) {
        reason_meaning(summary, wrapper);
    }
    if let Some(points) = block.get_mut("key_points").and_then(Value::as_array_mut) {
        for point in points {
            blank::reason_nulls(point, |key| {
                column_blank(key, "semantic 다이제스트 key_points")
            });
        }
    }
    if let Some(codes) = block.get_mut("codes").filter(|value| value.is_object()) {
        blank::reason_nulls(codes, |key| column_blank(key, &format!("{READING}.codes")));
    }
    // `numbers`: the release store's values as the producer read them; a nowcast it could not
    // use says why, a surprise needs a usable consensus.
    if let Some(numbers) = block.get_mut("numbers").filter(|value| value.is_object()) {
        let nowcast_why = numbers
            .get("model_nowcast_unavailable_reason")
            .and_then(Value::as_str)
            .map(str::to_string);
        let consensus_missing = numbers.get("consensus").is_some_and(Value::is_null);
        blank::reason_nulls(numbers, |key| match key {
            "model_nowcast" if nowcast_why.is_some() => blank::unjudgeable(
                nowcast_why.clone().unwrap_or_default(),
                &format!("{READING}.numbers.model_nowcast_unavailable_reason"),
                "예측치 없음",
            ),
            "surprise" if consensus_missing => blank::unjudgeable(
                "쓸 수 있는 설문 예상치가 없어 서프라이즈를 계산하지 않음",
                &format!("{READING}.numbers.consensus"),
                "예상치 없음",
            ),
            _ => blank::unjudgeable(
                format!("발표 원장에 {key} 없음"),
                &format!("{READING}.numbers.{key}"),
                "값 없음",
            ),
        });
    }
    let made = produced(wrapper).is_some();
    blank::reason_nulls(block, |key| match (status.as_str(), key) {
        ("OBSERVED", "key_points") if made => {
            blank::not_applicable("AI 해석이 핵심 판단(key_points)을 내지 않음")
        }
        ("OBSERVED", "summary" | "key_points" | "explanation") => {
            digest_blank(wrapper, "발표 AI 해석")
        }
        ("OBSERVED", "released_at" | "actual_first_captured_at" | "reaction_captured_at") => {
            time_blank(reading, &format!("{key}_utc"), READING)
        }
        ("OBSERVED", _) => column_blank(key, READING),
        ("BEFORE_RELEASE", _) => blank::not_ready(why.clone(), None, None, ""),
        (other, _) => blank::not_applicable(format!("발표 해석 {other} — {why}")),
    });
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
    filled(row, "importance");
    let interp = &mut row["interpretation"];
    let mut drop: Vec<&str> = Vec::new();
    let mut add: Vec<String> = Vec::new();
    let mut facts = array_or_empty(item, "facts");
    reason_facts(&mut facts, "disclosure_semantic facts[]");
    let has_facts = facts.as_array().is_some_and(|facts| !facts.is_empty());
    interp["facts"] = facts;
    let document = object(item, "document");
    interp["document"] = document.map_or(Value::Null, |document| {
        let mut receipt = passthrough(Value::Object(document.clone()));
        reason_document(&mut receipt, "disclosure_semantic document");
        receipt
    });
    filled(interp, "document");
    because(
        interp,
        "document",
        blank::unjudgeable(
            "공시 원문 해석 생산자 항목에 원문 문서 블록 없음",
            "disclosure_semantic document",
            "블록 없음",
        ),
    );
    // The producer read the original: its status is the document's status now
    // (a feed status such as "not fetched" would contradict the facts beside it).
    if let Some(status @ ("FETCHED" | "CACHED")) =
        document.and_then(|document| text(document, "status"))
    {
        interp["document_status"] = json!(status);
        filled(interp, "document_status");
    }
    if interp["key_changes"].is_null() {
        let findings = array_or_empty(item, "findings");
        if findings
            .as_array()
            .is_some_and(|findings| !findings.is_empty())
        {
            interp["key_changes"] = findings;
            filled(interp, "key_changes");
        }
    }
    if !interp["key_changes"].is_null() || has_facts {
        drop.push(NO_FINDINGS);
    }
    let legacy_meaning = !interp["meaning"].is_null();
    if !legacy_meaning {
        if let Some(mut meaning) = meaning(item) {
            reason_meaning(&mut meaning, item);
            interp["meaning"] = meaning;
            filled(interp, "meaning");
        }
        if let Some(status) = object(item, "digest").and_then(|digest| text(digest, "status")) {
            interp["status"] = json!(status);
            filled(interp, "status");
        }
    } else {
        // The company analysis' own reading of the filing stays (`meaning`); the semantic
        // digest's status is not stamped over it.
        because(
            interp,
            "status",
            blank::not_applicable(
                "회사 분석이 읽은 공시 해석(meaning)을 유지 — 의미 생산자 다이제스트 상태를 덮어쓰지 않음",
            ),
        );
    }
    drop.push(NO_DIGEST);
    drop.push(NO_DIRECTION);
    if let Some(mut explanation) = explanation(item) {
        reason_explanation(&mut explanation, item, "원문 AI 요약·해석");
        interp["direction_risk"] = explanation;
        filled(interp, "direction_risk");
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
    filled(row, "importance");
    if row["seen_at"].is_null() {
        let seen = time_of(item, "first_seen_at_utc");
        if !seen.is_null() {
            row["seen_at"] = seen;
            row["seen_at_basis"] = json!("SEMANTIC_PRODUCER_FIRST_SEEN");
            drop.push(NEWS_NO_SEEN);
            filled(row, "seen_at");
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
        let mut meaning = meaning(item);
        if meaning.is_none() {
            reasons.push(digest_reason(item, "기사 본문 AI 메모"));
        }
        if let Some(block) = meaning.as_mut() {
            reason_meaning(block, item);
        }
        let mut direction = explanation(item);
        if let Some(block) = direction.as_mut() {
            reason_explanation(block, item, "기사 본문 AI 메모");
        }
        let status = object(item, "digest")
            .and_then(|digest| text(digest, "status"))
            .map_or(Value::Null, |status| json!(status));
        let mut facts = array_or_empty(item, "facts");
        reason_facts(&mut facts, "news_semantic facts[]");
        let mut document =
            body.map_or(Value::Null, |body| passthrough(Value::Object(body.clone())));
        reason_document(&mut document, "news_semantic body");
        let mut interpretation = json!({
            "what": row["title"].clone(),
            "key_changes": key_points(item),
            "facts": facts,
            "meaning": meaning,
            "direction_risk": direction,
            "status": status,
            "document_status": body_status,
            "document": document,
            "blank_reason": if reasons.is_empty() { Value::Null } else { json!(reasons.join(" · ")) },
        });
        if let Some(points) = interpretation
            .get_mut("key_changes")
            .and_then(Value::as_array_mut)
        {
            for point in points {
                blank::reason_nulls(point, |key| {
                    column_blank(key, "news_semantic 다이제스트 key_points")
                });
            }
        }
        let has_digest = object(item, "digest").is_some();
        let made = produced(item).is_some();
        blank::reason_nulls(&mut interpretation, |key| match key {
            "key_changes" if made => {
                blank::not_applicable("AI 메모가 핵심 판단(key_points)을 내지 않음")
            }
            "key_changes" | "meaning" => digest_blank(item, "기사 본문 AI 메모"),
            "direction_risk" => blank::unjudgeable(
                format!(
                    "어조 분류(direction)·AI 설명 모두 없음 — {}",
                    digest_reason(item, "기사 본문 AI 메모")
                ),
                "news_semantic direction·digest",
                "블록 없음",
            ),
            "status" if !has_digest => blank::unjudgeable(
                "기사 본문 해석 생산자 항목에 다이제스트 블록 없음",
                "news_semantic digest",
                "블록 없음",
            ),
            "what" => blank::unjudgeable("기사 행에 제목 없음", "뉴스 피드 title", "값 없음"),
            _ => column_blank(key, "news_semantic"),
        });
        row["interpretation"] = interpretation;
        filled(row, "interpretation");
    } else {
        let why = body
            .and_then(|body| text(body, "reason"))
            .unwrap_or("수집 전");
        add.push(format!("{NEWS_NO_BODY} — {why}"));
        because(
            row,
            "interpretation",
            blank::unjudgeable(
                format!("{NEWS_NO_BODY} — {why}"),
                "news_semantic body",
                body_status.unwrap_or("본문 블록 없음"),
            ),
        );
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
            filled(row, "market");
            // A source the registry files under several markets has no single market.
            because(
                row,
                "market",
                blank::not_applicable(format!(
                    "발신처 등록부가 여러 시장({})을 선언 — 단일 시장 칸 대신 markets",
                    markets.join("·")
                )),
            );
            row["markets"] = json!(markets);
            row["market_basis"] = json!("SOURCE_REGISTRY");
            row["blank_reason"] = rewrite(&reason, &[FIGURE_NO_MARKET], &[]);
        }
        Err(why) => {
            row["markets"] = json!([]);
            because(
                row,
                "market",
                blank::unjudgeable(
                    format!("인물 원문은 시장 귀속 없음 — {why}"),
                    "figure_semantic registry",
                    "시장 없음",
                ),
            );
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
    // What the item's kind and market leave out: an earnings date has no expectation or
    // release reading, a foreign schedule no release reading; a US/KR release the producer did
    // not find in the release store has neither.
    let kind = row["kind"].as_str().unwrap_or_default().to_string();
    let market = row["market"].as_str().unwrap_or_default().to_string();
    let not_in_store = |what: &str| -> Value {
        if kind == "EARNINGS" {
            blank::not_applicable(format!("실적 일정 — {what} 칸 없음(경제지표 전용)"))
        } else if !matches!(market.as_str(), "KR" | "US") {
            blank::not_applicable(format!("해외 보조 일정 — {what} 없음(일정만)"))
        } else {
            blank::unjudgeable(
                format!(
                    "일정 해석 생산자가 발표 원장(macro_releases)에서 이 일정을 찾지 못함 — {what} 없음"
                ),
                "calendar_semantic",
                "원장에 없음",
            )
        }
    };
    match object(item, "importance") {
        Some(block) => {
            match text(block, "level") {
                Some(level) => {
                    row["importance"] = json!(level);
                    drop.push(NO_IMPORTANCE);
                    filled(row, "importance");
                }
                None => {
                    if let Some(why) = text(block, "blank_reason") {
                        drop.push(NO_IMPORTANCE);
                        add.push(format!("중요도 없음 — {why}"));
                        because(
                            row,
                            "importance",
                            blank::unjudgeable(
                                format!("중요도 없음 — {why}"),
                                "calendar_semantic importance",
                                "등급 없음",
                            ),
                        );
                    }
                }
            }
            let mut rule = json!({
                "rule_version": block.get("rule_version"),
                "rule": block.get("rule"),
                "basis": block.get("basis"),
            });
            reason_rule(&mut rule, "calendar_semantic importance");
            row["importance_rule"] = rule;
        }
        None => {
            row["importance_rule"] = Value::Null;
            because(
                row,
                "importance_rule",
                blank::unjudgeable(
                    "일정 해석 생산자 항목에 중요도 블록 없음",
                    "calendar_semantic importance",
                    "블록 없음",
                ),
            );
        }
    }
    let expectation = object(item, "expectation");
    row["expectation_source"] = expectation.map_or(Value::Null, |block| {
        let mut source = passthrough(Value::Object(block.clone()));
        reason_expectation(&mut source);
        source
    });
    because(row, "expectation_source", not_in_store("예상치 출처"));
    if let Some(why) = expectation.and_then(|block| text(block, "reason"))
        && row["expected"].is_null()
    {
        drop.push(CAL_NO_EXPECTATION);
        add.push(format!("예상치 없음 — {why}"));
        because(
            row,
            "expected",
            blank::not_applicable(format!("예상치 없음 — {why}")),
        );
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
                    let mut interpretation = Value::Object(interpretation);
                    reason_validated(&mut interpretation, numbers);
                    row["interpretation"] = interpretation;
                    filled(row, "interpretation");
                    for key in ["actual", "unit"] {
                        row[key] = numbers
                            .and_then(|n| n.get(key))
                            .cloned()
                            .unwrap_or(Value::Null);
                        filled(row, key);
                        because(row, key, numbers_blank(numbers, key));
                    }
                    row["released_at"] = block["released_at"].clone();
                    filled(row, "released_at");
                    because(
                        row,
                        "released_at",
                        time_blank(
                            reading,
                            "released_at_utc",
                            "calendar_semantic release_reading",
                        ),
                    );
                    let mut previous = json!({
                        "value": numbers.and_then(|n| n.get("previous")),
                        "initial": numbers.and_then(|n| n.get("previous_initial")),
                        "revised": numbers.and_then(|n| n.get("previous_revised")),
                    });
                    blank::reason_nulls(&mut previous, |key| {
                        numbers_blank(
                            numbers,
                            match key {
                                "value" => "previous",
                                "initial" => "previous_initial",
                                "revised" => "previous_revised",
                                other => other,
                            },
                        )
                    });
                    row["previous"] = previous;
                    filled(row, "previous");
                    let mut expected = json!({
                        "survey_consensus": numbers.and_then(|n| n.get("consensus")),
                        "consensus_source": numbers.and_then(|n| n.get("consensus_source")),
                        "consensus_captured_at": numbers.map_or(Value::Null, |n| time_of(n, "consensus_captured_at_utc")),
                        "model_nowcast": numbers.and_then(|n| n.get("model_nowcast")),
                        "model_nowcast_source": numbers.and_then(|n| n.get("model_nowcast_source")),
                        "model_nowcast_as_of": numbers.map_or(Value::Null, |n| time_of(n, "model_nowcast_as_of")),
                    });
                    let nowcast_why = numbers
                        .and_then(|n| text(n, "model_nowcast_unavailable_reason"))
                        .map(str::to_string);
                    blank::reason_nulls(&mut expected, |key| match (key, numbers) {
                        ("model_nowcast", Some(_)) if nowcast_why.is_some() => blank::unjudgeable(
                            nowcast_why.clone().unwrap_or_default(),
                            "calendar_semantic numbers.model_nowcast_unavailable_reason",
                            "예측치 없음",
                        ),
                        ("survey_consensus", _) => numbers_blank(numbers, "consensus"),
                        ("consensus_captured_at" | "model_nowcast_as_of", Some(n)) => {
                            let field = if key == "model_nowcast_as_of" {
                                "model_nowcast_as_of"
                            } else {
                                "consensus_captured_at_utc"
                            };
                            time_blank(n, field, "calendar_semantic release_reading.numbers")
                        }
                        _ => numbers_blank(numbers, key),
                    });
                    row["expected"] = expected;
                    filled(row, "expected");
                    if let Some(reason) =
                        numbers.and_then(|n| text(n, "model_nowcast_unavailable_reason"))
                    {
                        append(&mut block, "blank_reason", reason.to_string());
                    }
                } else {
                    row["interpretation"] = Value::Null;
                    because(
                        row,
                        "interpretation",
                        blank::unjudgeable(
                            "반응 측정 판본 미확인 — 이전 판정으로 채우지 않음",
                            "calendar_semantic reaction_validation",
                            "판본 미확인",
                        ),
                    );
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
            // The legacy analysis cells (`interpretation`, `reaction`) left blank: the release
            // has not come, or the reading below carries it.
            for key in ["interpretation", "reaction"] {
                match status {
                    Some("BEFORE_RELEASE") => because(
                        row,
                        key,
                        blank::not_ready("발표 전 — 해석은 발표 뒤", None, None, ""),
                    ),
                    Some("OBSERVED") => because(
                        row,
                        key,
                        blank::not_applicable(
                            "구 발표 해석(macro_release_analysis) 행 없음 — 발표 해석은 release_reading 에 실림",
                        ),
                    ),
                    _ => {}
                }
            }
            reason_reading(&mut block, reading, &wrapper);
            row["release_reading"] = block;
        }
        None => {
            row["release_reading"] = Value::Null;
            because(row, "release_reading", not_in_store("발표 해석"));
        }
    }
    let reason = row["blank_reason"].clone();
    row["blank_reason"] = rewrite(&reason, &drop, &add);
}

/// Why a cell the join copies from a release reading's `numbers` is blank: the reading has no
/// numbers block, or it states no such value.
fn numbers_blank(numbers: Option<&Map<String, Value>>, key: &str) -> Value {
    const NUMBERS: &str = "calendar_semantic release_reading.numbers";
    match numbers {
        None => blank::unjudgeable("발표 해석에 numbers 블록 없음", NUMBERS, "블록 없음"),
        Some(_) => blank::unjudgeable(
            format!("발표 해석 numbers 에 {key} 없음"),
            &format!("{NUMBERS}.{key}"),
            "값 없음",
        ),
    }
}

/// Why a time the join reads with [`time_of`] is blank: the item has none at `key`, or one that is
/// not an RFC 3339 instant.
fn time_blank(item: &Map<String, Value>, key: &str, source: &str) -> Value {
    match item.get(key) {
        Some(Value::String(raw)) if !raw.trim().is_empty() => blank::unjudgeable(
            format!("{key} 를 시각으로 읽지 못함({raw})"),
            &format!("{source}.{key}"),
            "시각 형식 오류",
        ),
        _ => blank::unjudgeable(
            format!("{source} 에 {key} 없음"),
            &format!("{source}.{key}"),
            "값 없음",
        ),
    }
}

/// Why a code of a validated release interpretation (the reading's `codes` with its `numbers`'
/// surprise and revision) is blank: the surprise needs a usable consensus, the revision both
/// previous values.
fn reason_validated(interpretation: &mut Value, numbers: Option<&Map<String, Value>>) {
    let consensus = numbers
        .and_then(|n| n.get("consensus"))
        .is_some_and(|value| !value.is_null());
    blank::reason_nulls(interpretation, |key| match key {
        "surprise" if !consensus => blank::unjudgeable(
            "쓸 수 있는 설문 예상치가 없어 서프라이즈(실제값 − 예상치)를 계산하지 않음",
            "calendar_semantic release_reading.numbers.consensus",
            "예상치 없음",
        ),
        "revision" => blank::unjudgeable(
            "최초·수정 이전값이 함께 있어야 수정폭을 계산함 — 이 발표는 그 쌍이 없음",
            "calendar_semantic release_reading.numbers.previous_initial·previous_revised",
            "이전값 쌍 없음",
        ),
        _ => numbers_blank(numbers, key),
    });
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
