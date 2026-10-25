//! 지식 · 자료실 (`plan/UI.md` §21): the knowledge items and the broker-report
//! records the analysis worker keeps, read the way the dashboard reads them —
//! `knowledge_base.knowledge_summary` over `data/knowledge/<KIND>/*.json`
//! (`knowledge_item.v1`) and `BrokerReportReader.library` over
//! `data/observe/broker_reports/<code|UNMATCHED>/*.json` (`broker_report.v1`),
//! plus the count of PDFs still waiting in `data/inbox/reports`.
//!
//! Each directory is listed every tick (its listing is its stat); the files
//! are read again only when a name, length or mtime moved. A record that
//! breaks its contract is listed in `broken` and left out; one broken file
//! never hides the others (the Python readers' rule). Nothing here is written,
//! and the derived SQLite search index next to the knowledge is not opened.
//!
//! The report text excerpt is not carried: the records are `LOCAL_ONLY`
//! (`project_research_item` drops the excerpt for that licence) — the summary,
//! key points and metrics the local model wrote are.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::legacy_import::py::{fromisoformat_utc, rfc3339_micros};
use crate::legacy_import::{FileMeta, SourceStatus, read_whole};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// Items / records carried at most (newest first; the rest are counted). 500 since 2026-10-26: at
/// 200 the desk showed 200 of 253 reports, and an item is about 1.5 KB — 500 stays under the 1 MB
/// envelope.
pub const LIST_CAP: usize = 500;
/// `KNOWLEDGE_KINDS`, in the producer's order.
pub const KNOWLEDGE_KINDS: [&str; 3] = ["SYMBOL_THESIS", "SECTOR_VIEW", "STRATEGY_NOTE"];
/// `DOC_KINDS` in display order.
pub const DOC_KINDS: [&str; 3] = ["COMPANY_REPORT", "STRATEGY_MATERIAL", "UNKNOWN"];
/// `data/knowledge`.
pub const KNOWLEDGE_DIR: &str = "data/knowledge";
/// `data/observe/broker_reports`.
pub const REPORTS_DIR: &str = "data/observe/broker_reports";
/// `data/inbox/reports`.
pub const INBOX_DIR: &str = "data/inbox/reports";

/// Every `*.json` below a set of directories, with its length and mtime.
type Listing = BTreeMap<PathBuf, FileMeta>;

/// `*.json` files directly in `dir` (`sorted(directory.glob("*.json"))`).
fn list_json(dir: &Path, out: &mut Listing, errors: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            errors.push(format!("{}: {error}", dir.display()));
            return;
        }
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        if let Ok(metadata) = entry.metadata()
            && metadata.is_file()
        {
            out.insert(path, FileMeta::of(&metadata));
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `str.strip()` of a JSON string, `None` for null/absent, `Err` for another type.
fn opt_text(raw: Option<&Value>, name: &str, limit: usize) -> Result<Option<String>, String> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            Ok((!trimmed.is_empty()).then(|| trimmed.chars().take(limit).collect()))
        }
        Some(_) => Err(format!("{name} must be a string or null")),
    }
}

fn req_text(raw: Option<&Value>, name: &str, limit: usize) -> Result<String, String> {
    match raw {
        Some(Value::String(text)) if !text.trim().is_empty() => {
            Ok(text.trim().chars().take(limit).collect())
        }
        _ => Err(format!("{name} must be a non-empty string")),
    }
}

fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// An ISO instant as RFC3339 UTC, or `None` + why.
fn instant(text: &str) -> (Option<String>, Option<String>) {
    match fromisoformat_utc(text) {
        Some((micros, true)) => (rfc3339_micros(micros), None),
        Some((_, false)) => (None, Some(format!("시간대 없는 시각 — 원문 {text}"))),
        None => (None, Some(format!("시각 형식이 아님 — 원문 {text}"))),
    }
}

fn name_of(names: &NameIndex, symbol: Option<&str>) -> (Value, Value, Option<String>) {
    match symbol {
        None => (Value::Null, Value::Null, None),
        Some(code) => match names.resolve(None, code) {
            Ok((name, market)) => (Value::String(name), Value::String(market.to_string()), None),
            Err(reason) => (Value::Null, Value::Null, Some(reason)),
        },
    }
}

/// Why a cell of a knowledge item (`knowledge_item.v1`, [`parse_knowledge`]) is blank: a symbol
/// only a SYMBOL_THESIS must name and a sector only a SECTOR_VIEW must; the name and market of a
/// symbol the dictionary did not resolve (`unresolved`, its reason) or of none; an optional
/// cell the item left empty.
fn knowledge_blank(kind: &str, unresolved: Option<&str>, key: &str) -> Value {
    match key {
        "name" | "market" => match unresolved {
            Some(why) => blank::unjudgeable(
                format!("종목 사전에서 이 기록의 종목을 찾지 못함 — {why}"),
                "종목 사전(NameIndex)",
                "없음",
            ),
            None => blank::not_applicable("종목을 지정하지 않은 지식 기록 — 종목명·시장 없음"),
        },
        "symbol" => blank::not_applicable(format!(
            "{kind} 기록 — 종목은 종목 논지(SYMBOL_THESIS)에만 필수이고 이 기록은 종목을 지정하지 않음"
        )),
        "sector" => blank::not_applicable(format!(
            "{kind} 기록 — 섹터는 섹터 관점(SECTOR_VIEW)에만 필수이고 이 기록은 섹터를 지정하지 않음"
        )),
        "published_date" => blank::unjudgeable(
            "지식 기록(knowledge_item.v1)에 원문 발행일(published_date)이 비어 있음",
            "knowledge_item.v1 published_date",
            "값 없음",
        ),
        "source_file" => blank::unjudgeable(
            "지식 기록(knowledge_item.v1)에 원본 파일명(source_file)이 비어 있음",
            "knowledge_item.v1 source_file",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("지식 기록 의 {key} 값이 비어 있음"),
            "knowledge_item.v1",
            "값 없음",
        ),
    }
}

/// `broken[]` of a model: each unreadable record by file, and each directory that could not
/// be listed (no file of its own).
fn broken_rows(broken: &[(String, String)], errors: &[String]) -> Vec<Value> {
    broken
        .iter()
        .map(|(file, reason)| json!({"file": file, "reason": reason}))
        .chain(errors.iter().map(|e| {
            json!({
                "file": null,
                "reason": e,
                "file_blank_reason": blank::not_applicable(
                    "폴더 목록을 읽지 못한 오류 — 특정 파일의 오류가 아님",
                ),
            })
        }))
        .collect()
}

/// Why a cell of a broker report record (`broker_report.v1`, [`parse_report`]) is blank,
/// from the producer's own reasons (`stockbot/analysis/broker_report_intake.py`: each
/// extracted cell with its `*_blank_reason`; `source_url` only for an auto-discovered
/// report; `processed_relpath` = where the PDF was moved).
fn report_blank(record: &Map<String, Value>, key: &str) -> Value {
    let said = |name: &str| record.get(name).and_then(Value::as_str).map(str::to_string);
    let strategy_material = said("doc_kind").as_deref() == Some("STRATEGY_MATERIAL");
    let confidence = said("symbol_confidence").unwrap_or_else(|| "—".to_string());
    match key {
        "name" => blank::unjudgeable(
            format!(
                "종목 미확정({confidence}) — 종목명 없음: {}",
                said("symbol_blank_reason").unwrap_or_else(|| "종목 코드 없음".to_string())
            ),
            "broker_report.v1 symbol",
            "미확정",
        ),
        "target_price_krw" => match said("target_price_blank_reason") {
            Some(why) => blank::unjudgeable(why, "broker_report.v1 target_price_krw", "추출 실패"),
            None if strategy_material => {
                blank::not_applicable("전략 자료 — 목표주가는 종목 리포트에만")
            }
            None => blank::unjudgeable(
                "리포트 기록에 목표주가와 그 빈 사유(target_price_blank_reason)가 모두 비어 있음",
                "broker_report.v1 target_price_krw",
                "값 없음",
            ),
        },
        "full_text_chars" | "extractor" => match said("text_blank_reason") {
            Some(why) => blank::unjudgeable(
                format!("본문을 추출하지 못함 — {why}"),
                "broker_report.v1 full_text_chars",
                "추출 실패",
            ),
            None => blank::unjudgeable(
                format!("리포트 기록에 {key} 와 본문 빈 사유(text_blank_reason)가 모두 비어 있음"),
                "broker_report.v1",
                "값 없음",
            ),
        },
        "processed_relpath" => blank::unjudgeable(
            "리포트 기록(broker_report.v1)에 원 PDF 를 옮긴 위치(processed_relpath)가 비어 있음 — 원 PDF 보관 위치를 기록이 말하지 않음",
            "broker_report.v1 processed_relpath",
            "값 없음",
        ),
        "source_url" => match said("discovery_source") {
            Some(source) => blank::unjudgeable(
                format!("자동 발견({source}) 기록인데 원문 주소(source_url)가 비어 있음"),
                "broker_report.v1 source_url",
                "값 없음",
            ),
            None => {
                blank::not_applicable("수동 업로드(인박스) 자료 — 원문 주소는 자동 발견 자료에만")
            }
        },
        "discovery_source" => {
            blank::not_applicable("수동 업로드(인박스) 자료 — 자동 발견 경로 없음")
        }
        "symbol" => blank::not_applicable(format!(
            "종목을 맞추지 못한 자료({confidence}) — 종목 코드 없음"
        )),
        _ => blank::unjudgeable(
            format!("리포트 기록(broker_report.v1)에 {key} 와 그 빈 사유가 모두 비어 있음"),
            "broker_report.v1",
            "값 없음",
        ),
    }
}

/// `data/knowledge` and its items.
#[derive(Debug, Default)]
pub struct Knowledge {
    listing: Listing,
    errors: Vec<String>,
    /// Parsed items and broken files.
    items: Vec<Map<String, Value>>,
    broken: Vec<(String, String)>,
    scanned: bool,
}

/// One parsed item (the `KnowledgeItem` fields the desk shows).
fn parse_knowledge(raw: &Value) -> Result<Map<String, Value>, String> {
    let object = raw
        .as_object()
        .ok_or_else(|| "knowledge item document must be an object".to_string())?;
    if object.get("schema_version").and_then(Value::as_str) != Some("knowledge_item.v1") {
        return Err(format!(
            "unsupported knowledge item schema: {}",
            object
                .get("schema_version")
                .map_or("None".to_string(), Value::to_string)
        ));
    }
    let tags = match object.get("tags") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(tags)) => tags
            .iter()
            .map(|tag| match tag {
                Value::String(text) => text.trim().chars().take(32).collect::<String>(),
                other => other.to_string(),
            })
            .filter(|tag| !tag.is_empty())
            .take(8)
            .collect(),
        Some(_) => return Err("tags must be an array".to_string()),
    };
    let kind = req_text(object.get("kind"), "kind", 32)?;
    if !KNOWLEDGE_KINDS.contains(&kind.as_str()) {
        return Err(format!("kind must be one of {KNOWLEDGE_KINDS:?}: {kind:?}"));
    }
    let symbol = opt_text(object.get("symbol"), "symbol", 32)?;
    if let Some(symbol) = &symbol {
        let ok = symbol.len() <= 16
            && symbol
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && symbol
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !ok {
            return Err(format!("unsafe symbol: {symbol:?}"));
        }
    }
    let published = opt_text(object.get("published_date"), "published_date", 32)?;
    if published.as_deref().is_some_and(|d| !is_date(d)) {
        return Err("published_date must be YYYY-MM-DD".to_string());
    }
    let sector = opt_text(object.get("sector"), "sector", 64)?;
    if kind == "SYMBOL_THESIS" && symbol.is_none() {
        return Err("SYMBOL_THESIS requires symbol".to_string());
    }
    if kind == "SECTOR_VIEW" && sector.is_none() {
        return Err("SECTOR_VIEW requires sector".to_string());
    }
    let mut item = Map::new();
    item.insert(
        "item_id".into(),
        json!(req_text(object.get("item_id"), "item_id", 64)?),
    );
    item.insert("kind".into(), json!(kind));
    item.insert(
        "title".into(),
        json!(req_text(object.get("title"), "title", 200)?),
    );
    item.insert(
        "content".into(),
        json!(req_text(object.get("content"), "content", 2000)?),
    );
    item.insert(
        "source".into(),
        json!(req_text(object.get("source"), "source", 128)?),
    );
    item.insert(
        "registered_at_raw".into(),
        json!(req_text(object.get("registered_at"), "registered_at", 64)?),
    );
    item.insert("symbol".into(), json!(symbol));
    item.insert("sector".into(), json!(sector));
    item.insert("published_date".into(), json!(published));
    item.insert(
        "source_file".into(),
        json!(opt_text(object.get("source_file"), "source_file", 300)?),
    );
    item.insert("tags".into(), json!(tags));
    Ok(item)
}

impl Knowledge {
    /// Lists the kind directories; re-reads every item when the listing moved.
    pub fn refresh(&mut self, root: &Path) -> bool {
        let mut listing = Listing::new();
        let mut errors = Vec::new();
        for kind in KNOWLEDGE_KINDS {
            list_json(
                &root.join(KNOWLEDGE_DIR).join(kind),
                &mut listing,
                &mut errors,
            );
        }
        if self.scanned && listing == self.listing && errors == self.errors {
            return false;
        }
        self.scanned = true;
        self.items.clear();
        self.broken.clear();
        for path in listing.keys() {
            let name = file_name(path);
            let raw = match read_whole(path) {
                Ok((_, bytes)) => serde_json::from_slice::<Value>(&bytes),
                Err(error) => {
                    self.broken.push((name, format!("판독 불가({error})")));
                    continue;
                }
            };
            match raw
                .map_err(|error| format!("판독 불가({error})"))
                .and_then(|raw| parse_knowledge(&raw))
            {
                Ok(item) => self.items.push(item),
                Err(reason) => self.broken.push((name, reason.chars().take(200).collect())),
            }
        }
        self.listing = listing;
        self.errors = errors;
        true
    }

    /// `ui.knowledge.v1` `data` and `source.files`.
    pub fn model(&self, names: &NameIndex) -> (Value, Vec<SourceFile>) {
        let mut by_kind: Map<String, Value> = KNOWLEDGE_KINDS
            .iter()
            .map(|k| (k.to_string(), json!(0)))
            .collect();
        let mut symbols = BTreeSet::new();
        let mut sectors = BTreeSet::new();
        let mut growth: BTreeMap<String, u64> = BTreeMap::new();
        for item in &self.items {
            if let Some(kind) = item["kind"].as_str()
                && let Some(count) = by_kind.get_mut(kind)
            {
                *count = json!(count.as_u64().unwrap_or(0) + 1);
            }
            if let Some(symbol) = item["symbol"].as_str() {
                symbols.insert(symbol.to_string());
            }
            if let Some(sector) = item["sector"].as_str() {
                sectors.insert(sector.to_string());
            }
            let raw = item["registered_at_raw"].as_str().unwrap_or("");
            let day: String = raw.chars().take(10).collect();
            if is_date(&day) {
                *growth.entry(day).or_default() += 1;
            }
        }
        let mut ordered: Vec<&Map<String, Value>> = self.items.iter().collect();
        ordered.sort_by(|a, b| {
            b["registered_at_raw"]
                .as_str()
                .cmp(&a["registered_at_raw"].as_str())
                .then(a["item_id"].as_str().cmp(&b["item_id"].as_str()))
        });
        let total = ordered.len();
        let items: Vec<Value> = ordered
            .iter()
            .take(LIST_CAP)
            .map(|item| {
                let mut row = (*item).clone();
                let raw = row
                    .remove("registered_at_raw")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                let (at, at_reason) = instant(&raw);
                row.insert("registered_at".into(), json!(at));
                row.insert("registered_at_blank_reason".into(), json!(at_reason));
                let (name, market, reason) = name_of(names, item["symbol"].as_str());
                row.insert("name".into(), name);
                row.insert("market".into(), market);
                row.insert("blank_reason".into(), json!(reason));
                let mut out = Value::Object(row);
                let kind = item["kind"].as_str().unwrap_or("—");
                blank::reason_nulls(&mut out, |key: &str| {
                    knowledge_blank(kind, reason.as_deref(), key)
                });
                out
            })
            .collect();
        let mut cumulative = 0u64;
        let growth: Vec<Value> = growth
            .into_iter()
            .map(|(date, added)| {
                cumulative += added;
                json!({"date": date, "added": added, "total": cumulative})
            })
            .collect();
        let first = self
            .items
            .iter()
            .filter_map(|item| item["registered_at_raw"].as_str())
            .min()
            .map(|raw| instant(raw).0);
        let (status, blank_reason) = if total > 0 {
            ("OK", None)
        } else if !self.broken.is_empty() || !self.errors.is_empty() {
            (
                "BROKEN",
                Some("지식 기록을 읽지 못했습니다 — 아래 사유 참조."),
            )
        } else {
            (
                "EMPTY",
                Some(
                    "아직 축적된 지식이 없습니다 — 리포트·전략 자료 PDF 를 등록하면 요약이 지식으로 쌓이고 판단 시점에 참고 자료로 들어갑니다.",
                ),
            )
        };
        let mut data = json!({
            "status": status,
            "blank_reason": blank_reason,
            "total": total,
            "by_kind": by_kind,
            "symbol_count": symbols.len(),
            "sector_count": sectors.len(),
            "items": items,
            "growth": growth,
            "first_registered_at": first.flatten(),
            "broken": broken_rows(&self.broken, &self.errors),
            "learning": null,
            "learning_blank_reason": "학습(사후 판정 — 방향 등급 적중) — 원천은 표면 export 의 방향 등급 구획이고 복기·검증 조회 모델이 읽을 몫이라 여기에는 싣지 않음",
        });
        blank::reason_nulls(&mut data, |key: &str| match key {
            "first_registered_at" if total == 0 => {
                blank::not_applicable("지식 기록이 없음 — 첫 등록 시각 없음")
            }
            "first_registered_at" => blank::unjudgeable(
                "가장 이른 지식 기록의 등록 시각(registered_at)을 RFC 3339 로 읽지 못함(시간대 없음·형식 오류)",
                "knowledge_item.v1 registered_at",
                "형식 오류",
            ),
            _ => blank::unjudgeable(
                format!("지식 모델 의 {key} 값이 비어 있음"),
                KNOWLEDGE_DIR,
                "값 없음",
            ),
        });
        if total > LIST_CAP {
            data["items_total_count"] = json!(total);
            data["items_truncated"] = json!(true);
        }
        let status = if !self.errors.is_empty() {
            SourceStatus::Unreadable
        } else if self.listing.is_empty() {
            SourceStatus::Missing
        } else {
            SourceStatus::Ok
        };
        let files = vec![SourceFile {
            name: "knowledge",
            path: KNOWLEDGE_DIR.to_string(),
            mtime: None,
            status,
            blank_reason: match status {
                SourceStatus::Missing => Some(
                    "지식 기록 파일 없음(분석 워커가 리포트·전략 자료를 처리하면 생김)".to_string(),
                ),
                SourceStatus::Unreadable => Some(self.errors.join("; ")),
                _ => None,
            },
        }];
        (data, files)
    }
}

/// `data/observe/broker_reports` and the inbox.
#[derive(Debug)]
pub struct Library {
    listing: Listing,
    errors: Vec<String>,
    records: Vec<Map<String, Value>>,
    broken: Vec<(String, String)>,
    inbox: Result<u64, String>,
    scanned: bool,
}

impl Default for Library {
    fn default() -> Library {
        Library {
            listing: Listing::new(),
            errors: Vec::new(),
            records: Vec::new(),
            broken: Vec::new(),
            inbox: Ok(0),
            scanned: false,
        }
    }
}

fn text_list(raw: Option<&Value>, name: &str, limit: usize) -> Result<Vec<String>, String> {
    match raw {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .take(limit)
            .collect()),
        Some(_) => Err(format!("{name} must be an array")),
    }
}

/// One `broker_report.v1` record (`parse_broker_report` + `__post_init__`).
fn parse_report(raw: &Value) -> Result<Map<String, Value>, String> {
    let o = raw
        .as_object()
        .ok_or_else(|| "broker report document must be an object".to_string())?;
    if o.get("schema_version").and_then(Value::as_str) != Some("broker_report.v1") {
        return Err(format!(
            "unsupported broker report schema: {}",
            o.get("schema_version")
                .map_or("None".to_string(), Value::to_string)
        ));
    }
    let sha = req_text(o.get("file_sha256"), "file_sha256", 64)?;
    if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("file_sha256 must be a lowercase hex sha256".to_string());
    }
    let confidence = req_text(o.get("symbol_confidence"), "symbol_confidence", 32)?;
    if !["HIGH", "MEDIUM", "UNMATCHED"].contains(&confidence.as_str()) {
        return Err("symbol_confidence must be one of HIGH, MEDIUM, UNMATCHED".to_string());
    }
    let symbol = opt_text(o.get("symbol"), "symbol", 32)?;
    if symbol
        .as_deref()
        .is_some_and(|s| s.len() != 6 || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(format!("symbol must be a 6-digit KR code: {symbol:?}"));
    }
    if symbol.is_none() != (confidence == "UNMATCHED") {
        return Err(
            "symbol must be set exactly when symbol_confidence is not UNMATCHED".to_string(),
        );
    }
    let published = opt_text(o.get("published_date"), "published_date", 32)?;
    if published.as_deref().is_some_and(|d| !is_date(d)) {
        return Err("published_date must be YYYY-MM-DD".to_string());
    }
    let target = match o.get("target_price_krw") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => {
            let value = n.as_f64().unwrap_or(0.0).trunc();
            if value <= 0.0 {
                return Err("target_price_krw must be a positive integer".to_string());
            }
            Some(value as i64)
        }
        Some(_) => return Err("target_price_krw must be a number or null".to_string()),
    };
    let chars = match o.get("full_text_chars") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) if n.is_u64() || n.is_i64() => n.as_i64(),
        Some(_) => return Err("full_text_chars must be an integer or null".to_string()),
    };
    let doc_kind =
        opt_text(o.get("doc_kind"), "doc_kind", 32)?.unwrap_or_else(|| "UNKNOWN".to_string());
    if !DOC_KINDS.contains(&doc_kind.as_str()) {
        return Err(format!(
            "doc_kind must be one of {DOC_KINDS:?}: {doc_kind:?}"
        ));
    }
    let url = opt_text(o.get("source_url"), "source_url", 2000)?;
    if let Some(url) = &url {
        let host_ok = url
            .strip_prefix("https://")
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .is_some_and(|host| !host.is_empty());
        if !host_ok {
            return Err("source_url must be an absolute HTTPS URL".to_string());
        }
    }
    let summary = match o.get("summary") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(s)) => {
            let risks = match s.get("risks") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(_)) => text_list(s.get("risks"), "summary.risks", usize::MAX)?,
                Some(_) => return Err("summary.risks must be an array".to_string()),
            };
            json!({
                "thesis": req_text(s.get("thesis"), "summary.thesis", usize::MAX)?,
                "target_basis": opt_text(s.get("target_basis"), "summary.target_basis", 500)?,
                "risks": risks,
                "key_points": text_list(s.get("key_points"), "summary.key_points", 5)?,
                "keywords": text_list(s.get("keywords"), "summary.keywords", 8)?,
                "key_metrics": text_list(s.get("key_metrics"), "summary.key_metrics", 5)?,
                "model": req_text(s.get("model"), "summary.model", usize::MAX)?,
                "generated_at": instant(&req_text(s.get("generated_at"), "summary.generated_at", 64)?).0,
            })
        }
        Some(_) => return Err("summary must be an object".to_string()),
    };
    let t = |key: &str, limit: usize| opt_text(o.get(key), key, limit);
    let mut row = Map::new();
    row.insert("file_sha256".into(), json!(sha));
    row.insert(
        "source_file".into(),
        json!(req_text(o.get("source_file"), "source_file", usize::MAX)?),
    );
    row.insert(
        "registered_at_raw".into(),
        json!(req_text(o.get("registered_at"), "registered_at", 64)?),
    );
    row.insert("doc_kind".into(), json!(doc_kind));
    row.insert("doc_kind_reason".into(), json!(t("doc_kind_reason", 500)?));
    row.insert("title".into(), json!(t("title", 300)?));
    row.insert(
        "title_blank_reason".into(),
        json!(t("title_blank_reason", 500)?),
    );
    row.insert("symbol".into(), json!(symbol));
    row.insert("symbol_confidence".into(), json!(confidence));
    row.insert(
        "symbol_candidates".into(),
        json!(text_list(
            o.get("symbol_candidates"),
            "symbol_candidates",
            usize::MAX
        )?),
    );
    row.insert(
        "symbol_blank_reason".into(),
        json!(t("symbol_blank_reason", 500)?),
    );
    row.insert("broker".into(), json!(t("broker", 64)?));
    row.insert(
        "broker_blank_reason".into(),
        json!(t("broker_blank_reason", 500)?),
    );
    row.insert("published_date".into(), json!(published));
    row.insert(
        "published_date_blank_reason".into(),
        json!(t("published_date_blank_reason", 500)?),
    );
    row.insert("target_price_krw".into(), json!(target));
    row.insert(
        "target_price_blank_reason".into(),
        json!(t("target_price_blank_reason", 500)?),
    );
    row.insert("opinion".into(), json!(t("opinion", 64)?));
    row.insert(
        "opinion_blank_reason".into(),
        json!(t("opinion_blank_reason", 500)?),
    );
    row.insert("full_text_chars".into(), json!(chars));
    row.insert(
        "text_blank_reason".into(),
        json!(t("text_blank_reason", 500)?),
    );
    row.insert("extractor".into(), json!(t("extractor", 64)?));
    row.insert("summary".into(), summary);
    row.insert(
        "summary_blank_reason".into(),
        json!(t("summary_blank_reason", 500)?),
    );
    row.insert(
        "processed_relpath".into(),
        json!(t("processed_relpath", 500)?),
    );
    row.insert("source_url".into(), json!(url));
    row.insert("discovery_source".into(), json!(t("discovery_source", 64)?));
    row.insert(
        "strategy_proposal_ids".into(),
        json!(text_list(
            o.get("strategy_proposal_ids"),
            "strategy_proposal_ids",
            usize::MAX
        )?),
    );
    row.insert(
        "strategy_blank_reason".into(),
        json!(t("strategy_blank_reason", 500)?),
    );
    Ok(row)
}

/// Files waiting in the inbox (`inbox_pending`: files, not dot-files, not directories).
fn inbox_pending(dir: &Path) -> Result<u64, String> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Ok(entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .count() as u64),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(format!("받은 편지함 폴더를 읽지 못함 — {error}")),
    }
}

impl Library {
    /// Lists the report directories and the inbox; re-reads the records when the listing moved.
    pub fn refresh(&mut self, root: &Path) -> bool {
        let base = root.join(REPORTS_DIR);
        let mut listing = Listing::new();
        let mut errors = Vec::new();
        match std::fs::read_dir(&base) {
            Ok(entries) => {
                let mut dirs: Vec<PathBuf> = entries
                    .filter_map(Result::ok)
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path())
                    .collect();
                dirs.sort();
                for dir in dirs {
                    list_json(&dir, &mut listing, &mut errors);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => errors.push(format!("{REPORTS_DIR}: {error}")),
        }
        let inbox = inbox_pending(&root.join(INBOX_DIR));
        let changed_inbox = !self.scanned || inbox != self.inbox;
        self.inbox = inbox;
        if self.scanned && listing == self.listing && errors == self.errors {
            return changed_inbox;
        }
        self.scanned = true;
        self.records.clear();
        self.broken.clear();
        for path in listing.keys() {
            let name = file_name(path);
            let parsed = match read_whole(path) {
                Ok((_, bytes)) => serde_json::from_slice::<Value>(&bytes)
                    .map_err(|error| format!("판독 불가({error})"))
                    .and_then(|raw| parse_report(&raw)),
                Err(error) => Err(format!("판독 불가({error})")),
            };
            match parsed {
                Ok(row) => self.records.push(row),
                Err(reason) => self.broken.push((name, reason.chars().take(200).collect())),
            }
        }
        self.listing = listing;
        self.errors = errors;
        true
    }

    /// `ui.report_library.v1` `data` and `source.files`.
    pub fn model(&self, names: &NameIndex) -> (Value, Vec<SourceFile>) {
        let mut ordered: Vec<&Map<String, Value>> = self.records.iter().collect();
        ordered.sort_by(|a, b| {
            b["registered_at_raw"]
                .as_str()
                .cmp(&a["registered_at_raw"].as_str())
                .then(a["file_sha256"].as_str().cmp(&b["file_sha256"].as_str()))
        });
        let mut counts: Map<String, Value> = DOC_KINDS
            .iter()
            .map(|k| (k.to_string(), json!(0)))
            .collect();
        for record in &ordered {
            if let Some(kind) = record["doc_kind"].as_str()
                && let Some(count) = counts.get_mut(kind)
            {
                *count = json!(count.as_u64().unwrap_or(0) + 1);
            }
        }
        let total = ordered.len();
        let items: Vec<Value> = ordered
            .iter()
            .take(LIST_CAP)
            .map(|record| {
                let mut row = (*record).clone();
                let raw = row
                    .remove("registered_at_raw")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                let (at, at_reason) = instant(&raw);
                row.insert("registered_at".into(), json!(at));
                row.insert("registered_at_blank_reason".into(), json!(at_reason));
                let (name, _, reason) = name_of(names, record["symbol"].as_str());
                row.insert("name".into(), name);
                row.insert("name_blank_reason".into(), json!(reason));
                // A summary the local model wrote: a target basis it did not give, a time it
                // did not stamp with a zone.
                if let Some(summary) = row.get_mut("summary").filter(|s| s.is_object()) {
                    blank::reason_nulls(summary, |key: &str| match key {
                        "target_basis" => blank::not_applicable(
                            "요약이 목표가 근거(target_basis)를 싣지 않음",
                        ),
                        "generated_at" => blank::unjudgeable(
                            "요약 생성 시각(summary.generated_at)을 RFC 3339 로 읽지 못함(시간대 없음·형식 오류)",
                            "broker_report.v1 summary.generated_at",
                            "형식 오류",
                        ),
                        _ => blank::unjudgeable(
                            format!("리포트 요약 의 {key} 값이 비어 있음"),
                            "broker_report.v1 summary",
                            "값 없음",
                        ),
                    });
                }
                // The producer's reason keys that do not follow `<field>_blank_reason`
                // (`target_price_blank_reason`, `text_blank_reason`) are read by
                // [`report_blank`] for their cells.
                let mut out = Value::Object(row);
                blank::reason_nulls(&mut out, |key: &str| report_blank(record, key));
                out
            })
            .collect();
        let (status, blank_reason) = if total > 0 {
            ("OK", None)
        } else if !self.broken.is_empty() || !self.errors.is_empty() {
            (
                "BROKEN",
                Some(
                    "자료 기록을 읽지 못했습니다 — 업로드는 남아 있을 수 있습니다(아래 사유 참조).",
                ),
            )
        } else {
            (
                "EMPTY",
                Some(
                    "등록된 자료가 없습니다 — data/inbox/reports/ 에 PDF 를 넣으면 워커가 읽고 종류(종목 리포트·전략 자료)를 분류합니다.",
                ),
            )
        };
        let (pending, inbox_reason) = match &self.inbox {
            Ok(n) => (json!(n), Value::Null),
            Err(reason) => (Value::Null, json!(reason)),
        };
        let mut data = json!({
            "status": status,
            "blank_reason": blank_reason,
            "count": total,
            "counts": counts,
            "items": items,
            "broken": broken_rows(&self.broken, &self.errors),
            "inbox": {"pending": pending, "path": INBOX_DIR, "blank_reason": inbox_reason},
        });
        if total > LIST_CAP {
            data["items_total_count"] = json!(total);
            data["items_truncated"] = json!(true);
        }
        let status = if !self.errors.is_empty() {
            SourceStatus::Unreadable
        } else if self.listing.is_empty() {
            SourceStatus::Missing
        } else {
            SourceStatus::Ok
        };
        let files = vec![
            SourceFile {
                name: "broker_reports",
                path: REPORTS_DIR.to_string(),
                mtime: None,
                status,
                blank_reason: match status {
                    SourceStatus::Missing => Some(
                        "리포트 처리 기록 없음(분석 워커가 받은 편지함을 처리하면 생김)"
                            .to_string(),
                    ),
                    SourceStatus::Unreadable => Some(self.errors.join("; ")),
                    _ => None,
                },
            },
            SourceFile {
                name: "report_inbox",
                path: INBOX_DIR.to_string(),
                mtime: None,
                status: if self.inbox.is_ok() {
                    SourceStatus::Ok
                } else {
                    SourceStatus::Unreadable
                },
                blank_reason: self.inbox.as_ref().err().cloned(),
            },
        ];
        (data, files)
    }
}
