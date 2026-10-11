//! `ui.instrument_overview.v1` — the stored company analysis of one
//! instrument, one tab at a time (`plan/UI.md` §19).
//!
//! Source: the instrument's current deep analysis in the analysis lake
//! (`data/lake/analysis/analysis_deep/market=<M>/bucket=<NN>`, `analysis_deep.v1` — the
//! store the Python producer writes, `stock_analysis::deep`), laid over its stage-1 row.
//! A lake that cannot be read right now is `503` with `Retry-After`; no stored
//! analysis is `MISSING`; one that is not `company_analysis.v1` of this
//! instrument is `UNREADABLE` — both `200` with `analysis: null` and why.
//!
//! What is carried is the stored facts only. The legacy view adds two blocks
//! it computes when asked (`investment_sleeves`, `horizon_decision_scores`,
//! `analyze_symbol.py`); this surface does not compute them — the
//! `analysis_scores` producer stores them per analysis revision
//! (`company_analysis_scores.v1`, [`refdata`]) and they are carried only when
//! they rest on the analysis this request read, else `gaps[]` — and with
//! them the producer's `metric_evaluations.v1` block (each key metric's
//! sector-percentile / own-history position and verdict under its declared
//! direction rule; the desk renders it, never judges). The overview tab also
//! carries the stored `consensus` and `upcoming_earnings` blocks (the summary's
//! schedule row). The overview and flow tabs also carry the KR investor-flow
//! file (`investor_flow.v1`).
//! Rule sentences are not carried:
//! a disclosure's `summary_line` (a template, or the findings joined),
//! `analysis_lenses` and the `filing_items` tags. A disclosure is shaped like
//! a `ui.event_radar.v1` item (§15, four-step interpretation from the
//! document only), so P-06 reads both the same way.
//!
//! Each block names the evidence section it rests on (`evidence_section`)
//! and carries that section's `health` / `as_of`, and — when it is empty —
//! the producer's own reason (`evidence.sections[].blank_reason`), or says
//! the producer left none.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::Instrument;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{fromisoformat_utc, kst_date, normalized_date, rfc3339_micros};
use crate::surface_http::briefing::{NameIndex, passthrough, utc_time};
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::refdata::{self, InstrumentExtras};
use crate::surface_http::runtime::{Answer, Refused};
use crate::surface_http::semantic::{self, SemanticOverlay};

/// The schema the file must declare.
const ANALYSIS_SCHEMA: &str = "company_analysis.v1";

/// `block` with the decision authority it carries (desk <-> runner parity 2,
/// `docs/research/2026-10-11-desk-runner-parity.md` B): the runner reads none
/// of the research blocks this marks — the S04 data contract
/// (`strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml`) declares no
/// capability for analyst consensus, research coverage, investor flows, short
/// interest, credit balances, ownership or the metric evaluations — so they
/// say `CONTEXT_ONLY` ([`stock_domain::data_role::DataAuthority`], "explanation
/// / display only, zero decision authority") and the desk puts its one
/// observation mark on them. A null block stays null; blocks the runner has a
/// counterpart for (disclosures, the earnings schedule, prices) say nothing.
fn context_only(mut block: Value) -> Value {
    if let Value::Object(map) = &mut block {
        map.insert(
            "authority".into(),
            json!(stock_domain::data_role::DataAuthority::ContextOnly.code()),
        );
    }
    block
}
/// Disclosures on the overview tab (A3 "최신 핵심 공시").
const LATEST_DISCLOSURES: usize = 4;

/// The tab a request reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// 종합 (A3 · A4) + chart marks.
    Overview,
    /// 재무.
    Financials,
    /// 공시·뉴스.
    News,
    /// 수급·가격.
    Flow,
    /// 컨센서스.
    Consensus,
    /// 관계·섹터.
    Relations,
    /// 근거·품질.
    Evidence,
}

impl Section {
    /// `section` of a request (default `overview`), or `422`.
    pub fn parse(raw: Option<&str>) -> Result<Section, Refused> {
        Ok(match raw {
            None | Some("overview") => Section::Overview,
            Some("financials") => Section::Financials,
            Some("news") => Section::News,
            Some("flow") => Section::Flow,
            Some("consensus") => Section::Consensus,
            Some("relations") => Section::Relations,
            Some("evidence") => Section::Evidence,
            Some(other) => {
                return Err(Refused::Invalid(
                    "INVALID_SECTION",
                    format!(
                        "section {other} 은 overview·financials·news·flow·consensus·relations·evidence 가 아님"
                    ),
                ));
            }
        })
    }

    /// The wire name.
    pub const fn code(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Financials => "financials",
            Section::News => "news",
            Section::Flow => "flow",
            Section::Consensus => "consensus",
            Section::Relations => "relations",
            Section::Evidence => "evidence",
        }
    }
}

/// The stored analysis as one request read it.
pub enum Stored {
    /// None stored.
    Missing,
    /// Present, not this instrument's `company_analysis.v1`.
    Unreadable(String),
    /// The parsed document.
    Loaded(Map<String, Value>),
}

/// Repository-relative path of the lake partition holding an instrument's analyses
/// (`analysis_deep.v1`, `market=<M>/bucket=<NN>`).
pub fn relative_path(inst: &Instrument) -> String {
    format!(
        "data/{}/{}/{}",
        stock_analysis::ANALYSIS_LAKE,
        stock_lake::analysis_schema::ANALYSIS_DEEP_DATASET,
        stock_analysis::deep::deep_partition(
            inst.market,
            stock_analysis::deep::bucket_of(&inst.symbol)
        )
    )
}

/// Reads the instrument's current analysis from the lake (`analysis_deep.v1`, the store the
/// producers write) and checks its contract. `Err` is a read that failed this time — `503`,
/// nothing kept.
pub fn load(root: &Path, inst: &Instrument) -> Result<(Stored, SourceFile), Refused> {
    let relative = relative_path(inst);
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let found = stock_analysis::deep::DeepCache::global()
        .get(&lake, inst.market, &inst.symbol)
        .map_err(|error| {
            Refused::Unavailable(format!("종목분석 정본을 지금 읽을 수 없음 — {error}"))
        })?;
    let Some(deep) = found else {
        return Ok((
            Stored::Missing,
            SourceFile {
                name: "company_analysis",
                path: relative,
                mtime: None,
                status: SourceStatus::Missing,
                blank_reason: Some(missing_reason().to_string()),
            },
        ));
    };
    let mtime = rfc3339_micros(deep.imported_at_ns / 1_000);
    let stored = match stock_analysis::deep::parse(&deep.text) {
        Ok(mut doc) => {
            // Overwrite any same-named producer field: this receipt is the bytes actually read.
            doc.insert(
                "_source_document_sha256".into(),
                json!(hex::encode(Sha256::digest(deep.text.as_bytes()))),
            );
            check(doc, inst)
        }
        Err(reason) => Stored::Unreadable(reason),
    };
    let (status, reason) = match &stored {
        Stored::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
        _ => (SourceStatus::Ok, None),
    };
    Ok((
        stored,
        SourceFile {
            name: "company_analysis",
            path: relative,
            mtime,
            status,
            blank_reason: reason,
        },
    ))
}

fn missing_reason() -> &'static str {
    "아직 만들어진 종목분석 없음"
}

fn check(doc: Map<String, Value>, inst: &Instrument) -> Stored {
    let schema = doc.get("schema_version").and_then(Value::as_str);
    if schema != Some(ANALYSIS_SCHEMA) {
        return Stored::Unreadable(format!(
            "schema_version {} — 이 표면은 {ANALYSIS_SCHEMA} 만 읽음",
            schema.unwrap_or("없음")
        ));
    }
    let identity = doc.get("identity").and_then(Value::as_object);
    let market = identity
        .and_then(|i| i.get("market"))
        .and_then(Value::as_str);
    let symbol = identity
        .and_then(|i| i.get("symbol"))
        .and_then(Value::as_str);
    if market != Some(inst.market) || !symbol.is_some_and(|s| s.eq_ignore_ascii_case(&inst.symbol))
    {
        return Stored::Unreadable(format!(
            "정본 신원 {}:{} 가 요청 {}:{} 와 다름",
            market.unwrap_or("?"),
            symbol.unwrap_or("?"),
            inst.market,
            inst.symbol
        ));
    }
    Stored::Loaded(doc)
}

/// The analysis with its evidence sections indexed by name.
pub struct Doc<'a> {
    doc: &'a Map<String, Value>,
    evidence: BTreeMap<&'a str, &'a Map<String, Value>>,
    missing: Vec<&'a str>,
}

impl<'a> Doc<'a> {
    /// Indexes `doc`.
    pub fn new(doc: &'a Map<String, Value>) -> Doc<'a> {
        let evidence = doc
            .get("evidence")
            .and_then(|e| e.get("sections"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter_map(|section| {
                section
                    .get("section")
                    .or_else(|| section.get("source"))
                    .and_then(Value::as_str)
                    .map(|name| (name, section))
            })
            .collect();
        let missing = doc
            .get("missing_capabilities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        Doc {
            doc,
            evidence,
            missing,
        }
    }

    /// A top-level key.
    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.doc.get(key).filter(|v| !v.is_null())
    }

    fn text(&self, key: &str) -> Value {
        self.doc.get(key).cloned().unwrap_or(Value::Null)
    }

    /// `{value, evidence_section, health, as_of, note, blank_reason}` — the
    /// value as stored (times normalized), and why it is empty when it is.
    pub fn block(&self, key: &str, evidence: &str) -> Value {
        let value = self.get(key).cloned();
        let empty = match &value {
            None => true,
            Some(Value::Array(list)) => list.is_empty(),
            Some(Value::Object(map)) => map.is_empty(),
            Some(_) => false,
        };
        let section = self.evidence.get(evidence);
        let producer_reason = section
            .and_then(|s| s.get("blank_reason"))
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty());
        let blank = empty.then(|| self.empty_reason(evidence, producer_reason));
        json!({
            "value": value.map(carried),
            "evidence_section": evidence,
            "health": section.and_then(|s| s.get("health")).cloned(),
            "as_of": section.map_or(Value::Null, |s| time_value(s.get("as_of"))),
            "note": if empty { Value::Null } else { producer_reason.map_or(Value::Null, |r| json!(r)) },
            "blank_reason": blank,
        })
    }

    fn empty_reason(&self, evidence: &str, producer: Option<&str>) -> String {
        match (producer, self.missing.contains(&evidence)) {
            (Some(reason), _) => reason.to_string(),
            (None, true) => {
                format!("생산자가 이 축({evidence})을 빠진 능력으로 적음 — 사유 문장 없음")
            }
            (None, false) if self.evidence.contains_key(evidence) => {
                "분석 정본에 값 없음 — 근거 구획은 있으나 사유를 남기지 않음".to_string()
            }
            (None, false) => "분석 정본에 값 없음 — 이 축의 근거 구획도 없음".to_string(),
        }
    }
}

/// [`passthrough`] and the analysis' own `*_as_of` keys (`price_as_of`),
/// which the shared time rule does not name: RFC 3339 UTC, or `null` and the
/// object's `blank_reason` says why. A date-only value stays as written.
fn carried(value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(walk),
            Value::Object(map) => {
                let mut reasons: Vec<String> = Vec::new();
                for (key, item) in map.iter_mut() {
                    match item {
                        Value::String(text) if key.ends_with("_as_of") && text.len() > 10 => {
                            match utc_time(text) {
                                Ok(stamp) => *item = Value::String(stamp),
                                Err(why) => {
                                    reasons.push(format!("{key} {why}"));
                                    *item = Value::Null;
                                }
                            }
                        }
                        Value::Array(_) | Value::Object(_) => walk(item),
                        _ => {}
                    }
                }
                if !reasons.is_empty() {
                    let joined = match map.get("blank_reason").and_then(Value::as_str) {
                        Some(existing) if !existing.is_empty() => {
                            format!("{existing} · {}", reasons.join(" · "))
                        }
                        _ => reasons.join(" · "),
                    };
                    map.insert("blank_reason".into(), Value::String(joined));
                }
            }
            _ => {}
        }
    }
    let mut value = passthrough(value);
    walk(&mut value);
    value
}

/// An RFC 3339 UTC time, or `null` (an unparseable one too — the block's
/// health still says what the producer judged).
fn time_value(value: Option<&Value>) -> Value {
    value
        .and_then(Value::as_str)
        .and_then(|text| utc_time(text).ok())
        .map_or(Value::Null, Value::String)
}

fn https(value: Option<&Value>) -> Value {
    match value.and_then(Value::as_str) {
        Some(url) if url.starts_with("https://") => json!(url),
        _ => Value::Null,
    }
}

/// `(sort key µs, row)` rows, newest first, ties by id descending.
fn newest_first(mut rows: Vec<(i64, String, Value)>) -> Vec<Value> {
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    rows.into_iter().map(|(_, _, row)| row).collect()
}

/// The instant a date-only row sorts at: that KST day's 00:00.
fn date_key(date: Option<&str>) -> i64 {
    date.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(i64::MIN, |d| {
            d.and_utc().timestamp_micros() - 9 * 3_600_000_000
        })
}

/// The instrument's disclosures as `ui.event_radar.v1` items, newest first.
///
/// A DART row (`source_revision` `dart:…`) carries only its receipt date —
/// the producer writes `rcept_dt` as `T00:00:00+09:00`
/// (`dart_analysis_loaders.py`) — so its `at` is `null` and the day is
/// `filed_date`; a SEC row carries its acceptance instant.
pub fn disclosure_items(doc: &Doc<'_>, inst: &Instrument, name: &Value) -> Vec<Value> {
    disclosure_items_joined(doc, inst, name, None)
}

/// [`disclosure_items`] with the semantic overlay joined (plan/UI.md §24):
/// original-document facts, the AI summary and the labelled direction/risk
/// explanation, and the declared importance of `<market>:<receipt_no>`.
pub fn disclosure_items_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    semantic: Option<&SemanticOverlay>,
) -> Vec<Value> {
    let rows = doc
        .get("disclosures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|row| {
            let (key, receipt, mut item) = disclosure_item(row, inst, name);
            if let Some(overlay) = semantic {
                semantic::apply_disclosure(&mut item, overlay.disclosure(inst.market, &receipt));
            }
            (key, receipt, item)
        })
        .collect();
    newest_first(rows)
}

/// Carry the pinned producer assessment after joining explanations. The surface does not
/// classify evidence, and an older explanation cannot override a corrected assessment.
pub fn disclosure_items_assessed(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    semantic: Option<&SemanticOverlay>,
    horizon: &Value,
) -> Vec<Value> {
    let mut items = disclosure_items_joined(doc, inst, name, semantic);
    let projection = &horizon["filing_surface"];
    if projection["schema_version"] != "filing_surface.v1" {
        return items;
    }
    let basis = horizon
        .get("analysis_id")
        .or_else(|| doc.get("analysis_id"));
    if projection.get("analysis_id").is_none() || projection.get("analysis_id") != basis {
        return items;
    }
    let Some(assessments) = projection["items"].as_array() else {
        return items;
    };
    for item in &mut items {
        let original = doc
            .get("disclosures")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row["receipt_no"].as_str().is_some_and(|receipt| {
                        item["id"] == format!("DISC:{}:{receipt}", inst.market)
                    })
                })
            });
        let Some(original) = original else { continue };
        let matches: Vec<&Value> = assessments
            .iter()
            .filter(|row| {
                row["receipt_no"] == original["receipt_no"]
                    && row["source_revision"].is_string()
                    && row["source_revision"] == original["source_revision"]
            })
            .collect();
        let [assessment] = matches.as_slice() else {
            continue;
        };
        fn roster(value: &Value) -> Option<Vec<&str>> {
            value
                .as_array()?
                .iter()
                .map(|row| row["finding_id"].as_str())
                .collect()
        }
        // A score over another evidence roster must not annotate this document.
        if roster(&assessment["findings"]).is_none()
            || roster(&assessment["findings"]) != roster(&original["findings"])
        {
            continue;
        }
        item["classification"]["risk_level"] = assessment["risk_level"].clone();
        item["classification"]["original_risk_level"] = assessment["original_risk_level"].clone();
        let interp = &mut item["interpretation"];
        interp["key_changes"] = assessment["findings"].clone();
        interp["assessment_revision"] = projection["assessment_revision"].clone();
        interp["summary_status"] = assessment["summary_status"].clone();
        // Separate semantic summaries lack a matching evidence/policy receipt. Preserve their
        // source files, but do not present their prior risk explanation as the revised one.
        interp["direction_risk"] = Value::Null;
        interp["meaning"] = match assessment["summary"].as_object() {
            Some(digest) if assessment["summary_status"] == "CURRENT" => json!({
                "text": digest.get("summary"), "keywords": digest.get("keywords"),
                "cited_finding_ids": digest.get("cited_finding_ids"), "model": digest.get("model"),
                "generated_at": time_value(digest.get("created_at")),
                "prompt_revision": digest.get("prompt_revision"), "basis": "DOCUMENT",
            }),
            _ => Value::Null,
        };
        interp["blank_reason"] = json!(if interp["meaning"].is_null() {
            "공시 사실 재판정 반영 · 현재 사실·해석 기준에 맞는 설명 재생성 대기"
        } else {
            "공시 사실 재판정 반영 · 방향 설명의 원문·판본 연결 미확인"
        });
    }
    items
}

fn disclosure_item(
    row: &Map<String, Value>,
    inst: &Instrument,
    name: &Value,
) -> (i64, String, Value) {
    let mut reasons: Vec<String> = Vec::new();
    let revision = row
        .get("source_revision")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let date_only = revision.starts_with("dart:");
    let filed_raw = row.get("filed_at").and_then(Value::as_str);
    let parsed = filed_raw.and_then(fromisoformat_utc);
    let filed_date =
        filed_raw.and_then(|t| normalized_date(Some(&json!(t.get(..10).unwrap_or_default()))));
    let at = match (date_only, parsed) {
        (true, _) => {
            reasons.push("접수 시각 없음(DART 접수일만)".to_string());
            Value::Null
        }
        (false, Some((micros, true))) => rfc3339_micros(micros).map_or(Value::Null, Value::String),
        (false, Some((_, false))) => {
            reasons.push("접수 시각에 시간대 없음".to_string());
            Value::Null
        }
        (false, None) => {
            if filed_raw.is_some() {
                reasons.push("접수 시각 해석 불가".to_string());
            }
            Value::Null
        }
    };
    let micros = at.as_str().and_then(fromisoformat_utc).map(|(m, _)| m);
    let date = micros.and_then(kst_date).or_else(|| filed_date.clone());
    let receipt = row
        .get("receipt_no")
        .and_then(Value::as_str)
        .unwrap_or(revision);
    let id = format!("DISC:{}:{receipt}", inst.market);
    let source_name = revision
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);
    let url = https(row.get("source_url"));
    if url.is_null() && row.get("source_url").is_some_and(|u| !u.is_null()) {
        reasons.push("https 아닌 원문 URL 은 싣지 않음".to_string());
    }
    let findings: Vec<Value> = row
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.is_object())
        .map(|f| carried(f.clone()))
        .collect();
    let mut interpretation_reasons: Vec<&str> = Vec::new();
    let key_changes = if findings.is_empty() {
        interpretation_reasons.push("원문 추출 사실 없음");
        Value::Null
    } else {
        Value::Array(findings)
    };
    let meaning = match row.get("llm_digest").and_then(Value::as_object) {
        Some(digest) => json!({
            "text": digest.get("summary"),
            "keywords": digest.get("keywords"),
            "cited_finding_ids": digest.get("cited_finding_ids"),
            "model": digest.get("model"),
            "generated_at": time_value(digest.get("created_at")),
            "basis": "DOCUMENT",
        }),
        None => {
            interpretation_reasons.push("원문 AI 요약 없음");
            Value::Null
        }
    };
    interpretation_reasons.push("방향·리스크 판단 없음 — 생산자 미제공");
    let title = row.get("title").cloned().unwrap_or(Value::Null);
    let key = micros.unwrap_or_else(|| date_key(date.as_deref()));
    let item = json!({
        "id": id,
        "type": "DISCLOSURE",
        "market": inst.market,
        "at": at,
        "seen_at": null,
        "date": date,
        "filed_date": filed_date,
        "title": title,
        "source": {"name": source_name, "url": url},
        "importance": null,
        "classification": {
            "category_label": null,
            "form_label": row.get("form_type"),
            "risk_level": row.get("risk_level"),
        },
        "symbols": [{"code": inst.symbol, "name": name, "market": inst.market}],
        "interpretation": {
            "what": title,
            "key_changes": key_changes,
            "meaning": meaning,
            "direction_risk": null,
            "status": null,
            "document_status": row.get("document_status"),
            "blank_reason": interpretation_reasons.join(" · "),
        },
        "ai_note": null,
        "provider_text": null,
        "reaction": null,
        "blank_reason": if reasons.is_empty() { Value::Null } else { json!(reasons.join(" · ")) },
    });
    (key, receipt.to_string(), item)
}

/// The instrument's news as `ui.event_radar.v1` items (title and link only —
/// no article body is collected), newest first.
pub fn news_items(doc: &Doc<'_>, inst: &Instrument, name: &Value) -> Vec<Value> {
    news_items_joined(doc, inst, name, None)
}

/// [`news_items`] with the semantic overlay joined (plan/UI.md §24): the
/// collected body's facts and AI memo, the declared importance and the first
/// time the producer saw the article (keyed by the URL the analysis wrote).
pub fn news_items_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    semantic: Option<&SemanticOverlay>,
) -> Vec<Value> {
    let rows = doc
        .get("news")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|row| {
            let mut reasons = vec!["기사 본문 미수집 — 제목·링크만".to_string()];
            let published = row.get("published_at").and_then(Value::as_str);
            let micros = match published.map(fromisoformat_utc) {
                Some(Some((micros, true))) => Some(micros),
                Some(Some((_, false))) => {
                    reasons.push("게시 시각에 시간대 없음".to_string());
                    None
                }
                Some(None) => {
                    reasons.push("게시 시각 해석 불가".to_string());
                    None
                }
                None => None,
            };
            let url = https(row.get("url"));
            if url.is_null() && row.get("url").is_some_and(|u| !u.is_null()) {
                reasons.push("https 아닌 원문 URL 은 싣지 않음".to_string());
            }
            let revision = row
                .get("source_revision")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let item = json!({
                "id": format!("NEWS:{}:{revision}", inst.market),
                "type": "NEWS",
                "market": inst.market,
                "at": micros.and_then(rfc3339_micros),
                "seen_at": null,
                "date": micros.and_then(kst_date),
                "title": row.get("title"),
                "source": {"name": row.get("source"), "url": url},
                "importance": null,
                "classification": null,
                "symbols": [{"code": inst.symbol, "name": name, "market": inst.market}],
                "interpretation": null,
                "ai_note": null,
                "provider_text": null,
                "reaction": null,
                "blank_reason": reasons.join(" · "),
            });
            let mut item = item;
            if let Some(overlay) = semantic {
                let lookup = match row
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|u| !u.is_empty())
                {
                    Some(url) => overlay.news(url),
                    None => semantic::Lookup::NotProcessed,
                };
                semantic::apply_news(
                    &mut item,
                    lookup,
                    |market, code| json!({"code": code, "name": null, "market": market}),
                );
            }
            (micros.unwrap_or(i64::MIN), revision, item)
        })
        .collect();
    newest_first(rows)
}

fn identity_json(doc: &Doc<'_>) -> Value {
    let Some(identity) = doc.get("identity").and_then(Value::as_object) else {
        return Value::Null;
    };
    let pick = |key: &str| identity.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "name": pick("name"),
        "sector": pick("sector"),
        "industry": pick("industry"),
        "industry_code": pick("industry_code"),
        "corp_class": pick("corp_class"),
        "corp_code": pick("corp_code"),
        "market_cap_krw": pick("market_cap_krw"),
        "market_cap_usd": pick("market_cap_usd"),
        "ceo_name": pick("ceo_name"),
        "address": pick("address"),
        "established_date": pick("established_date"),
        "fiscal_month": pick("fiscal_month"),
        "homepage_url": https(identity.get("homepage_url")),
        "ir_url": https(identity.get("ir_url")),
    })
}

fn meta_json(doc: &Doc<'_>) -> Value {
    json!({
        "analysis_id": doc.text("analysis_id"),
        "revision": doc.text("revision"),
        "evidence_set_id": doc.get("evidence").and_then(|e| e.get("evidence_set_id")).cloned(),
        "pit_cutoff": time_value(doc.get("pit_cutoff")),
        "schema_version": doc.text("schema_version"),
        // Which layer each group came from (plan/UI.md §19 "1단"): null = the stored deep
        // analysis alone.
        "stage1": doc.get("stage1").cloned().unwrap_or(Value::Null),
    })
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

/// The two legacy view blocks this surface does not compute: carried from
/// the stored `company_analysis_scores.v1` (same Python functions, stored by
/// `analysis_scores.py`), or a gap each when that file is absent or rests on
/// another analysis revision.
fn computed_gaps(extras: &InstrumentExtras) -> Vec<Value> {
    match &extras.scores_reason {
        None => Vec::new(),
        Some((horizon, sleeves)) => vec![
            gap("horizon_decision_scores", horizon),
            gap("investment_sleeves", sleeves),
        ],
    }
}

/// One projection of the pinned analysis flow for both summary and flow tabs. A newer
/// side-file is a separate observation and cannot replace the facts of this analysis.
fn analysis_flow(
    doc: &Doc<'_>,
    inst: &Instrument,
    extras: &InstrumentExtras,
) -> (Value, Value, Option<String>) {
    let Some(series) = doc.get("investor_flow").filter(|_| inst.market == "KR") else {
        return (
            extras.investor_latest.clone(),
            extras.investor_daily.clone(),
            extras.investor_reason.clone(),
        );
    };
    let refused = |reason: &str| (Value::Null, Value::Null, Some(reason.to_owned()));
    let Some(source) = series.as_object() else {
        return refused("분석 정본의 일별 수급 형식 오류");
    };
    let revision = source.get("source_revision").and_then(Value::as_str);
    let pinned = doc.evidence.get("investor_flow").is_some_and(|e| {
        matches!(
            e.get("health").and_then(Value::as_str),
            Some("LIVE" | "STALE")
        ) && revision.is_some_and(|revision| {
            e.get("revision").and_then(Value::as_str) == Some(revision)
                || e.get("member_revisions")
                    .and_then(Value::as_array)
                    .is_some_and(|members| members.iter().any(|r| r.as_str() == Some(revision)))
        })
    });
    if !pinned {
        return refused("분석 수급의 원천 판본이 사용 가능한 근거에 연결되지 않음");
    }
    let time = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .and_then(fromisoformat_utc)
            .filter(|(_, aware)| *aware)
            .map(|(time, _)| time)
    };
    let (Some(as_of), Some(cutoff)) = (time(source.get("as_of")), time(doc.get("pit_cutoff")))
    else {
        return refused("분석 수급의 기준 시각을 확인할 수 없음");
    };
    if as_of > cutoff {
        return refused("수급 가용 시각이 분석 기준 이후임");
    }
    let Some(local_day) = kst_date(as_of) else {
        return refused("분석 수급의 거래일 기준을 확인할 수 없음");
    };
    let Some(rows) = source.get("rows").and_then(Value::as_array) else {
        return refused("분석 정본의 일별 수급 행 없음");
    };
    let mut selected = Vec::new();
    let mut previous: Option<&str> = None;
    for row in rows {
        let Some(date) = row.get("date").and_then(Value::as_str) else {
            return refused("분석 수급 행의 날짜 미확인");
        };
        if normalized_date(row.get("date")).as_deref() != Some(date)
            || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
            || previous.is_some_and(|prev| date <= prev)
        {
            return refused("분석 수급 행의 날짜·순서·중복 오류");
        }
        previous = Some(date);
        // Legacy series have no same-day settlement/finality receipt. Do not promote the
        // current civil day's estimate to settled flow just because it appears in the array.
        if date < local_day.as_str() {
            selected.push(refdata::flow_row(
                row.as_object().expect("date belongs to an object"),
            ));
        }
    }
    let Some(last) = selected.last() else {
        return refused("분석 기준에 완료된 일별 수급 없음 — 당일 정산 확인 자료 필요");
    };
    let mut head = source.clone();
    head.remove("rows");
    head.insert("analysis_id".into(), doc.text("analysis_id"));
    head.insert("analysis_basis".into(), json!("DEEP_ANALYSIS"));
    head.insert(
        "projection_revision".into(),
        json!("analysis_settled_flow.v1"),
    );
    head.insert("through_session".into(), last["date"].clone());
    let mut latest = head.clone();
    latest.extend(last.as_object().expect("validated flow row").clone());
    let count = selected.len();
    let start = count.saturating_sub(30);
    head.insert(
        "rows".into(),
        Value::Array(selected.into_iter().skip(start).collect()),
    );
    head.insert("rows_total_count".into(), json!(count));
    // The streak / sums / position facts are the canonical dataset's (`refdata` investor_daily
    // .stats, LIVE), computed over the same window cut at these rows' last session — the facts
    // as of that session, never another day's (after the close the dataset is a session ahead).
    let (stats, why) = match head
        .get("through_session")
        .and_then(Value::as_str)
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    {
        Some(day) => match extras.investor_stats_through(day) {
            Ok(stats) => (stats, None),
            Err(why) => (Value::Null, Some(why)),
        },
        None => (
            Value::Null,
            Some("분석 수급의 마지막 세션을 읽을 수 없음".to_string()),
        ),
    };
    head.insert("stats".into(), stats);
    head.insert("stats_blank_reason".into(), json!(why));
    (Value::Object(latest), Value::Object(head), None)
}

fn overview_body(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    extras: &InstrumentExtras,
    semantic: Option<&SemanticOverlay>,
) -> Value {
    let (investor_latest, _, investor_reason) = analysis_flow(doc, inst, extras);
    let disclosures = disclosure_items_assessed(doc, inst, name, semantic, &extras.horizon);
    let marks: Vec<Value> = disclosures
        .iter()
        .map(|item| {
            json!({
                "id": item["id"],
                "date": item["date"],
                "title": item["title"],
                "risk_level": item["classification"]["risk_level"],
            })
        })
        .collect();
    let technicals = doc.get("technicals").and_then(Value::as_object);
    let week52 = match technicals {
        Some(t) => json!({
            "high": t.get("high_252"),
            "low": t.get("low_252"),
            "price": t.get("price"),
            "as_of": time_value(t.get("as_of")),
            "blank_reason": null,
        }),
        None => json!({
            "high": null, "low": null, "price": null, "as_of": null,
            "blank_reason": "52주 고저 — 분석 정본에 기술지표(technicals) 없음",
        }),
    };
    let piotroski = doc.get("piotroski").and_then(Value::as_object).map_or_else(
        || {
            json!({"f_score": null, "coverage": null, "current_period": null, "prior_period": null,
                  "blank_reason": doc.block("piotroski", "fundamentals")["blank_reason"]})
        },
        |p| {
            json!({
                "f_score": p.get("f_score"),
                "coverage": p.get("coverage"),
                "current_period": p.get("current_period"),
                "prior_period": p.get("prior_period"),
                "blank_reason": null,
            })
        },
    );
    let business = doc
        .get("business_facts")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .and_then(Value::as_object)
        .map_or_else(
            || json!({"text": null, "source_url": null, "blank_reason": doc.block("business_facts", "business")["blank_reason"]}),
            |fact| json!({"text": fact.get("text"), "source_url": https(fact.get("source_url")), "blank_reason": null}),
        );
    let mut gaps = computed_gaps(extras);
    if let Some(reason) = &extras.metric_reason {
        gaps.push(gap("metric_evaluations", reason));
    }
    gaps.push(gap(
        "week52_position",
        "52주 위치(%) — 생산자 미제공 · 화면·표면은 계산하지 않음(고저 원값만)",
    ));
    let snapshot = doc.get("market_snapshot").and_then(Value::as_object);
    let flow_null = snapshot.is_none_or(|s| {
        s.get("foreign_net_buy_krw").is_none_or(Value::is_null)
            && s.get("institution_net_buy_krw").is_none_or(Value::is_null)
    });
    if flow_null && investor_latest.is_null() {
        gaps.push(gap(
            "investor_today",
            investor_reason
                .as_deref()
                .unwrap_or("외국인·기관 — 종목 수급 값 없음"),
        ));
    }
    json!({
        "horizon_scores": extras.horizon,
        "sleeves": extras.sleeves,
        "metric_evaluations": context_only(extras.metric_evaluations.clone()),
        "consensus": context_only(doc.block("consensus", "consensus")),
        "upcoming_earnings": doc.block("upcoming_earnings", "earnings_event"),
        "investor_latest": investor_latest,
        "investor_estimate": extras.investor_estimate,
        "snapshot": doc.block("market_snapshot", "price_bars"),
        "valuation": doc.block("valuation", "fundamentals"),
        "derived": doc.block("derived_metrics", "derived_metrics"),
        "technicals": doc.block("technicals", "price_bars"),
        "week52": week52,
        "piotroski": piotroski,
        "business_summary": business,
        "latest_disclosures": disclosures.iter().take(LATEST_DISCLOSURES).cloned().collect::<Vec<_>>(),
        "disclosure_total": disclosures.len(),
        "disclosure_marks": marks,
        "gaps": gaps,
    })
}

fn relations_body(doc: &Doc<'_>) -> Value {
    let identity = doc.get("identity").and_then(Value::as_object);
    let cap = doc
        .get("derived_metrics")
        .and_then(|d| d.get("market_cap"))
        .and_then(Value::as_object);
    let from = |map: Option<&Map<String, Value>>, key: &str| {
        map.and_then(|m| m.get(key)).cloned().unwrap_or(Value::Null)
    };
    let governance = doc.get("governance").and_then(Value::as_object);
    let holders = governance.and_then(|g| g.get("major_holders")).cloned();
    json!({
        "sector": {
            "sector": from(identity, "sector"),
            "industry": from(identity, "industry"),
            "industry_code": from(identity, "industry_code"),
            "sector_rank": from(cap, "sector_rank"),
            "sector_peer_count": from(cap, "sector_peer_count"),
            "rank_asof": from(cap, "rank_asof"),
            "rank_blank_reason": if cap.is_none() {
                json!("섹터 시총 순위 — 분석 정본에 없음(미장 시총은 USD 로 identity 에만)")
            } else {
                from(cap, "rank_blank_reason")
            },
        },
        "major_holders": {
            "value": holders.map(carried),
            "evidence_section": "governance",
            "blank_reason": if governance.is_none() {
                json!(doc.block("governance", "governance")["blank_reason"])
            } else {
                Value::Null
            },
        },
        "graph": null,
        "graph_blank_reason": "분석 정본에는 관계망이 없음 — 관계망(소속 묶음·연계 자산)은 ui.relationship_graph.v1(/api/v1/atlas/relations, §21)이 생산",
        "peers": null,
        "peers_blank_reason": "분석 정본에는 섹터 동료 표가 없음 — 동료는 ui.relationship_graph.v1 2단계 묶음 멤버(시총 큰 순 20, §21)가 생산",
    })
}

fn evidence_body(doc: &Doc<'_>) -> Value {
    let sections: Vec<Value> = doc
        .get("evidence")
        .and_then(|e| e.get("sections"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|s| carried(s.clone()))
        .collect();
    let detail = |key: &str| {
        doc.get(key)
            .and_then(|v| v.get("blank_reasons"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    json!({
        "pit_cutoff": time_value(doc.get("pit_cutoff")),
        "sections": sections,
        "missing_capabilities": doc.missing,
        "detail_blank_reasons": {
            "derived_metrics": detail("derived_metrics"),
            "governance": detail("governance"),
        },
    })
}

/// The body of one tab; `extras` = the side files the overview and flow tabs
/// add (`refdata::instrument_extras`, empty for the other tabs).
pub fn body(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    section: Section,
    extras: &InstrumentExtras,
) -> Value {
    body_joined(doc, inst, name, section, extras, None)
}

/// [`body`] with the semantic overlay joined onto the disclosure and news items.
pub fn body_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    section: Section,
    extras: &InstrumentExtras,
    semantic: Option<&SemanticOverlay>,
) -> Value {
    match section {
        Section::Overview => overview_body(doc, inst, name, extras, semantic),
        Section::Financials => json!({
            "comparison": super::financials::comparison_block(doc, extras),
            "periods": doc.block("financial_periods", "fundamentals"),
            "valuation": doc.block("valuation", "fundamentals"),
            "piotroski": doc.block("piotroski", "fundamentals"),
            "business_facts": doc.block("business_facts", "business"),
        }),
        Section::News => {
            let disclosures = disclosure_items_assessed(doc, inst, name, semantic, &extras.horizon);
            let news = news_items_joined(doc, inst, name, semantic);
            let mut d = doc.block("disclosures", "disclosures");
            let mut n = doc.block("news", "news");
            for (block, items) in [(&mut d, disclosures), (&mut n, news)] {
                if let Value::Object(map) = block {
                    map.remove("value");
                    map.insert("total".into(), json!(items.len()));
                    map.insert("items".into(), Value::Array(items));
                }
            }
            json!({"disclosures": d, "news": n})
        }
        Section::Flow => {
            let (_, daily, reason) = analysis_flow(doc, inst, extras);
            let mut flow = doc.block("investor_flow", "investor_flow");
            if inst.market == "KR" && doc.get("investor_flow").is_some() {
                if let Some(through) = daily.get("through_session").and_then(Value::as_str) {
                    if let Some(rows) = flow["value"]["rows"].as_array_mut() {
                        rows.retain(|row| {
                            row.get("date")
                                .and_then(Value::as_str)
                                .is_some_and(|date| date <= through)
                        });
                    }
                    flow["note"] = json!(
                        "이 분석의 기준 이전 거래일 자료 — 당일 정산 확인이 없는 행은 별도 관찰"
                    );
                } else {
                    flow["value"] = Value::Null;
                    flow["blank_reason"] = json!(reason);
                }
            }
            json!({
                "supply_snapshot": context_only(doc.block("supply_snapshot", "ownership")),
                "investor_flow": context_only(flow),
                "short_interest": context_only(doc.block("short_interest", "short")),
                "short_flow": context_only(doc.block("short_flow", "short_flow")),
                "credit_balance": context_only(doc.block("credit_balance", "credit_balance")),
                "institutional_ownership": context_only(doc.block("institutional_ownership", "institutional_ownership")),
                "governance": doc.block("governance", "governance"),
                "investor_daily": daily,
                "investor_estimate": extras.investor_estimate,
                "investor_blank_reason": if daily.is_null() {
                    json!(reason)
                } else {
                    Value::Null
                },
            })
        }
        Section::Consensus => json!({
            "consensus": context_only(doc.block("consensus", "consensus")),
            "upcoming_earnings": doc.block("upcoming_earnings", "earnings_event"),
            "us_research": context_only(doc.block("us_research", "us_research")),
        }),
        Section::Relations => relations_body(doc),
        Section::Evidence => evidence_body(doc),
    }
}

/// The dictionary name of the instrument (`null` + why when it has none).
pub fn dictionary_name(names: &NameIndex, inst: &Instrument) -> (Value, Value) {
    match names.resolve(Some(inst.market), &inst.symbol) {
        Ok((name, _)) => (json!(name), Value::Null),
        Err(reason) => (Value::Null, json!(reason)),
    }
}

/// `ui.instrument_overview.v1`.
pub fn read(root: &Path, names: &NameIndex, inst: &Instrument, section: Section) -> Answer {
    read_with(root, names, None, inst, section)
}

/// [`read`] joining the semantic overlays (plan/UI.md §24) — the route's read.
/// The overlay files are named in `source.files` beside the analysis file.
pub fn read_joined(
    root: &Path,
    names: &NameIndex,
    semantic: &SemanticOverlay,
    inst: &Instrument,
    section: Section,
) -> Answer {
    let (data, mut files) = read_with(root, names, Some(semantic), inst, section)?;
    if matches!(section, Section::Overview | Section::News) {
        files.extend(semantic.files(&[&semantic.disclosures, &semantic.news]));
    }
    Ok((data, files))
}

/// The stage-1 layer of one instrument (`plan/UI.md` §19 "1단"): its document and verdicts
/// from the analysis lake, plus the source entry naming the partition read. `None` when stage 1
/// never ran for the market or does not hold the instrument; a lake that cannot be read now is
/// named as an `UNREADABLE` source and the stored deep analysis alone is served.
pub struct Stage1 {
    /// `company_analysis.v1`-shaped document (built in memory, never stored).
    pub doc: Map<String, Value>,
    /// `metric_evaluations.v1` block over the whole market.
    pub evaluations: Option<Value>,
}

fn stage1_layer(root: &Path, inst: &Instrument) -> (Option<Stage1>, Option<SourceFile>) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    match stock_analysis::read::UniverseCache::global().snapshot(&lake, inst.market) {
        Ok(Some(snapshot)) => {
            let path = format!(
                "data/{}/analysis_universe/market={}/date={}",
                stock_analysis::ANALYSIS_LAKE,
                inst.market,
                snapshot.date
            );
            let doc = match snapshot.document(&inst.symbol) {
                Ok(doc) => doc,
                Err(error) => {
                    return (
                        None,
                        Some(SourceFile {
                            name: "analysis_universe",
                            path,
                            mtime: None,
                            status: SourceStatus::Unreadable,
                            blank_reason: Some(format!(
                                "이 종목의 1단 분석 근거를 지금 읽을 수 없음 — {error}"
                            )),
                        }),
                    );
                }
            };
            let file = SourceFile {
                name: "analysis_universe",
                path,
                mtime: None,
                status: if doc.is_some() { SourceStatus::Ok } else { SourceStatus::Missing },
                blank_reason: doc.is_none().then(|| {
                    format!(
                        "1단 전 종목 분석({})에 이 종목 없음 — 참조 원천·lake D1 어디에도 없는 종목",
                        snapshot.date
                    )
                }),
            };
            let layer = doc.map(|doc| Stage1 {
                evaluations: snapshot.metric_evaluations(&inst.symbol),
                doc,
            });
            (layer, Some(file))
        }
        Ok(None) => (None, None),
        Err(error) => (
            None,
            Some(SourceFile {
                name: "analysis_universe",
                path: format!(
                    "data/{}/analysis_universe/market={}",
                    stock_analysis::ANALYSIS_LAKE,
                    inst.market
                ),
                mtime: None,
                status: SourceStatus::Unreadable,
                blank_reason: Some(format!("1단 전 종목 분석을 지금 읽을 수 없음 — {error}")),
            }),
        ),
    }
}

fn read_with(
    root: &Path,
    names: &NameIndex,
    semantic: Option<&SemanticOverlay>,
    inst: &Instrument,
    section: Section,
) -> Answer {
    let (stored, file) = load(root, inst)?;
    let (name, name_reason) = dictionary_name(names, inst);
    let mut files = vec![file];
    // Capture the unlayered deep document before merging newer stage-1 observations.
    let macro_review = if section == Section::Consensus {
        let (value, source) = super::company_macro::read(root, inst, &stored);
        files.push(source);
        Some(value)
    } else {
        None
    };
    let (stage1, stage1_file) = stage1_layer(root, inst);
    let stage1_error = stage1_file
        .as_ref()
        .filter(|f| matches!(f.status, SourceStatus::Unreadable))
        .and_then(|f| f.blank_reason.clone());
    files.extend(stage1_file);
    let stored = match (stored, stage1_error) {
        (Stored::Missing, Some(error)) => Stored::Unreadable(error),
        (stored, _) => stored,
    };
    // The deep analysis over stage 1 (price/financial groups from the newer layer, deep sections
    // from the deep document), stage 1 alone, or the deep document alone.
    let layered: Option<Map<String, Value>> = match (&stored, &stage1) {
        (Stored::Loaded(map), Some(layer)) => {
            Some(stock_analysis::read::merge_deep(map, &layer.doc).0)
        }
        (Stored::Missing | Stored::Unreadable(_), Some(layer)) => Some(layer.doc.clone()),
        _ => None,
    };
    let stored = match layered {
        Some(doc) => Stored::Loaded(doc),
        None => stored,
    };
    let (analysis, identity, mut body_value, blank) = match &stored {
        Stored::Loaded(map) => {
            let doc = Doc::new(map);
            let extras = match section {
                Section::Overview | Section::News | Section::Flow | Section::Financials => {
                    // `revision` names the producer version; the analysis itself is `analysis_id`.
                    let analysis_id = map.get("analysis_id").and_then(Value::as_str);
                    let mut extras = refdata::instrument_extras(
                        root,
                        inst,
                        analysis_id,
                        matches!(
                            section,
                            Section::Overview | Section::News | Section::Financials
                        ),
                    );
                    // The stage-1 layer renames the analysis `<deep>+universe:…`; the scores
                    // producer computes from the deep analysis alone and never writes that id,
                    // so the gate above hides the scores of nearly every layered instrument.
                    // The scores are the deep analysis' own: read them on its id and say so
                    // (`analysis_basis`), with their own as-of (`pit_cutoff`).
                    if matches!(section, Section::Overview | Section::News)
                        && extras.horizon.is_null()
                        && let Some(deep) = map
                            .get("stage1")
                            .and_then(|s| s.get("deep_analysis_id"))
                            .and_then(Value::as_str)
                        && Some(deep) != analysis_id
                    {
                        let own = refdata::instrument_extras(root, inst, Some(deep), true);
                        if let Value::Object(mut horizon) = own.horizon {
                            horizon.insert("analysis_basis".into(), json!("DEEP_ANALYSIS"));
                            horizon.insert("analysis_id".into(), json!(deep));
                            extras.horizon = Value::Object(horizon);
                            extras.sleeves = own.sleeves;
                            extras.scores_reason = None;
                            if extras.metric_evaluations.is_null() {
                                extras.metric_evaluations = own.metric_evaluations;
                                extras.metric_reason = own.metric_reason;
                            }
                        }
                    }
                    // Stage 1 judges every instrument against its whole market's sector: its
                    // verdicts replace the stored per-analysis ones (a deep analysis' scores
                    // compared it with the few hundred other deep analyses only).
                    if section == Section::Overview
                        && let Some(evaluations) =
                            stage1.as_ref().and_then(|l| l.evaluations.clone())
                    {
                        extras.metric_evaluations = evaluations;
                        extras.metric_reason = None;
                    }
                    extras
                }
                _ => InstrumentExtras::default(),
            };
            if section != Section::News || extras.horizon["filing_surface"].is_object() {
                files.extend(extras.files.iter().cloned());
            }
            (
                meta_json(&doc),
                identity_json(&doc),
                body_joined(&doc, inst, &name, section, &extras, semantic),
                Value::Null,
            )
        }
        Stored::Missing => (
            Value::Null,
            Value::Null,
            Value::Null,
            json!(missing_reason()),
        ),
        Stored::Unreadable(reason) => (
            Value::Null,
            Value::Null,
            Value::Null,
            json!(format!("종목분석 정본을 읽을 수 없음 — {reason}")),
        ),
    };
    if let (Some(review), Some(body)) = (macro_review, body_value.as_object_mut()) {
        body.insert("macro_review".into(), review);
    }
    // §3-2a selection-quality facts (weight 0) beside the financial filings: the producer's
    // `scrin_select` run as written (`selection.rs`).
    if section == Section::Financials
        && let Some(body) = body_value.as_object_mut()
    {
        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
        let (value, source) = super::selection::read(root, inst, now_ns);
        body.insert("selection_quality".into(), value);
        files.push(source);
    }
    Ok((
        json!({
            "market": inst.market,
            "symbol": inst.symbol,
            "section": section.code(),
            "name": name,
            "name_blank_reason": name_reason,
            "analysis": analysis,
            "identity": identity,
            "body": body_value,
            "blank_reason": blank,
        }),
        files,
    ))
}
