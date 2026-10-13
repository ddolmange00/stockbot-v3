//! Original research by capture hash. No current analysis/quote join or reconstruction.
use std::path::Path;

use serde_json::{Value, json};
use stock_analysis::artifacts::{self, ArtifactRow};

use super::overview::{self, Stored};
use super::{Instrument, company_macro, last};
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::runtime::{Answer, Refused};

/// Explicitly narrower than historical publication/commit visibility.
pub const CAPTURE_SCOPE: &str = "ARCHIVER_CAPTURE_CLOCK_NOT_COMMIT_OR_PUBLICATION_AVAILABILITY";

/// Page/selection coordinates checked before any disk reads.
#[derive(Debug)]
pub struct Query {
    revision: Option<String>,
    as_of_ns: Option<i64>,
    offset: usize,
    limit: usize,
}

impl Query {
    /// No malformed coordinate becomes a default or a latest-cache selection.
    pub fn parse(pairs: &[(String, String)]) -> Result<Self, Refused> {
        let invalid = || {
            Refused::Invalid(
                "INVALID_RESEARCH_HISTORY_QUERY",
                "원 판본 조회 좌표가 잘못됐습니다".into(),
            )
        };
        let unsigned = |key, default: usize| -> Result<usize, Refused> {
            match last(pairs, key) {
                None => Ok(default),
                Some(text) if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) => {
                    text.parse().map_err(|_| invalid())
                }
                _ => Err(invalid()),
            }
        };
        let limit = unsigned("limit", 100)?;
        if !(1..=100).contains(&limit) {
            return Err(invalid());
        }
        let offset = unsigned("offset", 0)?;
        // UI page coordinates are JSON numbers; do not emit an imprecise address.
        if offset as u128 > 9_007_199_254_740_991 {
            return Err(invalid());
        }
        let revision = last(pairs, "revision").map(str::to_string);
        if revision.as_ref().is_some_and(|text| {
            text.len() != 64
                || !text
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err(invalid());
        }
        let as_of_ns = match last(pairs, "as_of_ns") {
            None => None,
            Some(text)
                if !text.is_empty()
                    && (text == "0" || !text.starts_with('0'))
                    && text.bytes().all(|b| b.is_ascii_digit()) =>
            {
                Some(text.parse::<i64>().map_err(|_| invalid())?)
            }
            _ => return Err(invalid()),
        };
        Ok(Self {
            revision,
            as_of_ns,
            offset,
            limit,
        })
    }
}

fn metadata(row: &ArtifactRow) -> Value {
    json!({"document_sha256": row.document_sha256, "source_analysis_id": row.source_analysis_id,
        "source_revision": row.source_revision, "source_pit_cutoff": row.source_pit_cutoff,
        "capture_mode": row.capture_mode, "archived_at_ns": row.archived_at_ns.to_string()})
}

/// Reads the committed artifact dataset; private model inputs never leave this surface.
pub fn read(root: &Path, inst: &Instrument, query: &Query) -> Answer {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let rows = artifacts::history(
        &lake,
        inst.market,
        &inst.symbol,
        Some("COMPANY_RESEARCH"),
        query.as_of_ns,
    )
    .map_err(|error| {
        Refused::Unavailable(format!("연구 원문 이력을 읽을 수 없습니다 — {error}"))
    })?;
    let selected = if let Some(revision) = &query.revision {
        let row = rows
            .iter()
            .find(|row| &row.document_sha256 == revision)
            .ok_or_else(|| {
                Refused::NotFound(
                    "지정한 캡처 시각 범위에 이 연구 원문이 보존되지 않았습니다".into(),
                )
            })?;
        let mut original: Value = serde_json::from_str(&row.document)
            .map_err(|_| Refused::Unavailable("보존 원문 JSON이 손상됐습니다".into()))?;
        let mut review = company_macro::project(&original, inst, &Stored::Missing);
        // The history view never compares with today's analysis (`current_comparison_status`).
        if let Some(map) = review.as_object_mut()
            && map.contains_key("matches_current_deep_analysis_blank_reason")
        {
            map.insert(
                "matches_current_deep_analysis_blank_reason".into(),
                blank::not_applicable(
                    "보존 원문 조회 — 현재 심층 분석과 대조하지 않음(NOT_REQUESTED_FOR_HISTORY_VIEW)",
                ),
            );
        }
        let object = original
            .as_object_mut()
            .ok_or_else(|| Refused::Unavailable("보존 연구가 객체가 아닙니다".into()))?;
        for key in [
            "fact_sheet",
            "macro_review",
            "macro_input_receipt",
            "knowledge_input_receipt",
            "source_fingerprint",
        ] {
            object.remove(key);
        }
        // `public_document` is the captured bytes' public fields as written; the structured
        // `advice` beside it gains the blank reasons of the scores it carries.
        let public_document = serde_json::to_string(&original).map_err(|_| {
            Refused::Unavailable("보존 설명의 공개 필드를 전송할 수 없습니다".into())
        })?;
        if let Some(scores) = original.get_mut("horizon_decision_scores") {
            overview::reason_horizon(scores);
        }
        Some(
            json!({"record": metadata(row), "advice": original, "macro_review": review,
            "public_document": public_document,
            "current_comparison_status": "NOT_REQUESTED_FOR_HISTORY_VIEW",
            "content_status": "CAPTURED_ORIGINAL_NOT_REVALIDATED_WITH_CURRENT_INPUTS"}),
        )
    } else {
        None
    };
    let records: Vec<_> = rows
        .iter()
        .rev()
        .skip(query.offset)
        .take(query.limit)
        .map(metadata)
        .collect();
    let skipped = query.offset.min(rows.len());
    let remaining = rows.len() - skipped - records.len();
    let relative = format!(
        "data/{}/{}/market={}",
        stock_analysis::ANALYSIS_LAKE,
        artifacts::SPEC.dataset,
        inst.market
    );
    let exists = root.join(&relative).is_dir();
    let source = SourceFile {
        name: "company_research_history",
        path: relative,
        mtime: None,
        status: if exists {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: (!exists).then(|| {
            "보존된 연구 이력이 아직 없습니다; 최신 캐시에서 소급 생성하지 않습니다".into()
        }),
    };
    let mut data = json!({"market": inst.market, "symbol": inst.symbol, "records": records,
        "total": rows.len(), "shown": records.len(), "offset": query.offset, "skipped": skipped,
        "remaining": remaining, "next_offset": (remaining > 0).then_some(skipped + records.len()),
        "requested_revision": query.revision, "as_of_ns": query.as_of_ns.map(|n| n.to_string()),
        "historical_coverage": "CAPTURED_RECORDS_ONLY_NOT_RECONSTRUCTED", "as_of_scope": CAPTURE_SCOPE,
        "publication_status": "NOT_ESTABLISHED_BY_ARCHIVE_CAPTURE", "execution_authority": "RESEARCH_ONLY",
        "selected": selected});
    // The page and selection coordinates of the request (`Query`).
    blank::reason_nulls(&mut data, |key| match key {
        "next_offset" => blank::not_applicable("남은 기록 없음 — 마지막 쪽"),
        "requested_revision" => blank::not_applicable("요청에 revision 없음 — 기록 목록만 보임"),
        "selected" => blank::not_applicable("요청에 revision 없음 — 원문을 고르지 않음"),
        "as_of_ns" => {
            blank::not_applicable("요청에 as_of_ns 없음 — 캡처 시각 상한 없이 보존된 전체 이력")
        }
        _ => overview::unexplained("연구 원문 이력", key),
    });
    if crate::surface_http::envelope::canonical_json(&data).len()
        > crate::surface_http::envelope::MAX_BODY_BYTES - 4096
    {
        return Err(Refused::Unavailable(
            "원 판본 공개 응답이 상한을 넘습니다; 설명/조건을 잘라서 전송하지 않습니다".into(),
        ));
    }
    Ok((data, vec![source]))
}
