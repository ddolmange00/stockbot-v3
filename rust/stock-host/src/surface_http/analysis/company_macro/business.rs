//! Independent replay of retained business inputs, never an upstream availability attestation.
use super::{clock, digest, hash, nonblank};
use crate::surface_http::analysis::overview::{
    identity_reason, reason_each, reason_row, unexplained,
};
use crate::surface_http::blank;
use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Domain = (
    String,
    String,
    String,
    Vec<(String, String)>,
    Vec<String>,
    String,
    Vec<String>,
);
type Interval = (Option<String>, String);
const LIMITS: [&str; 4] = [
    "자료는 원 분석에 보존된 사업 구성 값입니다. 전체/최신 기업 노출 커버리지가 아닙니다.",
    "지역 매출·보고 통화는 원가/결제 통화·환헤지·최종 고객 수요·기업 순효과의 증명이 아닙니다.",
    "SEC 접수 시각은 원자료의 시스템 수신/당시 가용 시각 영수증이 아닙니다.",
    "다른 사업/기간/단위/차원을 합산해 비중·사업모델 비교군·전략 자격을 만들지 않습니다.",
];
fn date(v: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(v.as_str()?, "%Y-%m-%d").ok()
}
fn prior(v: &Option<String>) -> Option<String> {
    let d = NaiveDate::parse_from_str(v.as_ref()?, "%Y-%m-%d").ok()?;
    (1..=d.day())
        .rev()
        .find_map(|day| NaiveDate::from_ymd_opt(d.year() - 1, d.month(), day))
        .map(|d| d.to_string())
}
fn qname(v: &Value, bindings: &Value) -> Option<String> {
    let (prefix, local) = v.as_str()?.split_once(':')?;
    let valid = |s: &str| {
        let mut b = s.bytes();
        b.next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && b.all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if !valid(prefix) || !valid(local) {
        return None;
    }
    let uri = bindings[prefix].as_str()?;
    if uri.is_empty() || uri.chars().any(|c| c.is_whitespace() || "{}".contains(c)) {
        return None;
    }
    Some(format!("{{{uri}}}{local}"))
}
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|v| Some(v.as_str()?.into()))
        .collect()
}
fn numeric(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}
fn shape(v: &Value, required: &[&str], optional: &[&str]) -> bool {
    v.as_object().is_some_and(|o| {
        required.iter().all(|k| o.contains_key(*k))
            && o.keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    })
}

fn record_valid(row: &Value) -> bool {
    if !shape(
        row,
        &[
            "record_id",
            "kind",
            "title",
            "period",
            "source_url",
            "metrics",
        ],
        &["note", "xbrl_evidence"],
    ) || row.get("note").is_some_and(|v| !nonblank(v))
        || !row["source_url"]
            .as_str()
            .is_some_and(|s| s.starts_with("https://"))
        || !["record_id", "kind", "title", "source_url"]
            .iter()
            .all(|k| nonblank(&row[k]))
        || date(&row["period"]).is_none()
    {
        return false;
    }
    let Some(metrics) = row["metrics"].as_array() else {
        return false;
    };
    let mut keys = BTreeSet::new();
    for m in metrics {
        if !shape(m, &["key", "label", "value"], &["unit"])
            || m.get("unit").is_some_and(|v| !nonblank(v))
            || !nonblank(&m["key"])
            || !nonblank(&m["label"])
            || !keys.insert(m["key"].as_str().unwrap())
            || !(nonblank(&m["value"]) || numeric(&m["value"]).is_some())
        {
            return false;
        }
    }
    let Some(p) = row.get("xbrl_evidence") else {
        return true;
    };
    if !shape(
        p,
        &[
            "schema",
            "extractor_revision",
            "publication_clock_basis",
            "document_capture_status",
            "document_sha256",
            "accession_number",
            "accepted_at",
            "context_id",
            "period_start",
            "period_end",
            "period_kind",
            "entity_identifier",
            "entity_scheme",
            "fact_id",
            "locator",
            "concept",
            "dimensions",
            "unit_ref",
            "unit_measures",
            "raw_text",
            "scale",
            "sign",
            "format",
            "decimals",
            "value_status",
            "exclusion_reason",
            "decoded_value",
        ],
        &["qname_resolution"],
    ) || ["raw_text", "scale", "sign"]
        .iter()
        .any(|k| !p[k].is_string())
        || [
            "entity_identifier",
            "entity_scheme",
            "fact_id",
            "unit_ref",
            "format",
            "decimals",
            "exclusion_reason",
        ]
        .iter()
        .any(|k| !p[k].is_null() && !p[k].is_string())
        || p["schema"] != "xbrl_dimension_evidence.v1"
        || p["extractor_revision"] != "sec-dimension.v2.units_and_context"
        || p["publication_clock_basis"] != "SEC_ACCEPTANCE_METADATA_ONLY"
        || p["document_capture_status"] != "NOT_PROVIDED_BY_BYTES_LOADER"
        || !digest(&p["document_sha256"])
        || !["accession_number", "context_id", "locator", "concept"]
            .iter()
            .all(|k| nonblank(&p[k]))
    {
        return false;
    }
    let Some(end) = date(&p["period_end"]) else {
        return false;
    };
    let Some(accepted) = p["accepted_at"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
    else {
        return false;
    };
    let start = if p["period_start"].is_null() {
        None
    } else {
        let Some(d) = date(&p["period_start"]) else {
            return false;
        };
        Some(d)
    };
    if end > accepted.date_naive()
        || start.is_some_and(|s| s > end)
        || row["period"] != p["period_end"]
        || !(p["period_kind"] == "DURATION" && start.is_some()
            || p["period_kind"] == "INSTANT" && start.is_none())
    {
        return false;
    }
    let starts: Vec<_> = metrics
        .iter()
        .filter(|m| m["key"] == "period_start")
        .collect();
    if start.is_some() {
        if starts.len() != 1 || starts[0]["value"] != p["period_start"] {
            return false;
        }
    } else if !starts.is_empty() {
        return false;
    }
    let Some(dims) = p["dimensions"].as_array().filter(|a| !a.is_empty()) else {
        return false;
    };
    if dims.iter().any(|d| {
        !shape(d, &["axis", "member"], &[]) || !nonblank(&d["axis"]) || !nonblank(&d["member"])
    }) {
        return false;
    }
    let Some(units) = strings(&p["unit_measures"]) else {
        return false;
    };
    let values: Vec<_> = metrics.iter().filter(|m| m["key"] == "value").collect();
    match p["value_status"].as_str() {
        Some("OBSERVED") => {
            let unit = units.first().map(String::as_str).unwrap_or("");
            let supported = unit
                .strip_prefix("{http://www.xbrl.org/2003/iso4217}")
                .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()))
                || matches!(
                    unit,
                    "{http://www.xbrl.org/2003/instance}shares"
                        | "{http://www.xbrl.org/2003/instance}pure"
                );
            if !p["exclusion_reason"].is_null()
                || numeric(&p["decoded_value"]).is_none()
                || units.len() != 1
                || !supported
                || !nonblank(&p["unit_ref"])
                || !nonblank(&p["entity_identifier"])
                || p["entity_scheme"] != "http://www.sec.gov/CIK"
                || values.len() != 1
                || numeric(&values[0]["value"]) != numeric(&p["decoded_value"])
                || values[0]["unit"].as_str() != unit.rsplit('}').next()
            {
                return false;
            }
        }
        Some("NOT_READY") => {
            if !nonblank(&p["exclusion_reason"])
                || !values.is_empty()
                || !p["decoded_value"].is_null() && numeric(&p["decoded_value"]).is_none()
            {
                return false;
            }
        }
        _ => return false,
    }
    if let Some(q) = p.get("qname_resolution") {
        if q.as_object().is_none_or(|o| o.len() != 5)
            || q["schema"] != "xbrl_source_qnames.v1"
            || q["basis"] != "ELEMENT_NAMESPACE_DECLARATIONS"
            || !q["bindings"].is_object()
            || qname(&p["concept"], &q["bindings"]).as_deref() != q["concept"].as_str()
        {
            return false;
        }
        let Some(resolved) = q["dimensions"].as_array() else {
            return false;
        };
        if resolved.len() != dims.len()
            || dims.iter().zip(resolved).any(|(lex, d)| {
                !shape(d, &["axis", "member"], &[])
                    || qname(&lex["axis"], &q["bindings"]).as_deref() != d["axis"].as_str()
                    || qname(&lex["member"], &q["bindings"]).as_deref() != d["member"].as_str()
            })
        {
            return false;
        }
    }
    true
}
fn value(rows: &[&Value]) -> (Value, Option<&'static str>) {
    if rows.is_empty() {
        return (Value::Null, Some("EXACT_PRIOR_INTERVAL_MISSING"));
    }
    if rows
        .iter()
        .any(|r| r["xbrl_evidence"]["value_status"] != "OBSERVED")
    {
        return (
            Value::Null,
            Some("RETAINED_INTERVAL_HAS_UNUSABLE_OBSERVATION"),
        );
    }
    let first = &rows[0]["xbrl_evidence"]["decoded_value"];
    if rows
        .iter()
        .any(|r| numeric(&r["xbrl_evidence"]["decoded_value"]) != numeric(first))
    {
        return (
            Value::Null,
            Some("CONFLICTING_REPORTS_REQUIRE_REVISION_POLICY"),
        );
    }
    (first.clone(), None)
}
fn difference(a: &Value, b: &Value) -> Option<Value> {
    let int = |v: &Value| {
        v.as_i64()
            .map(i128::from)
            .or_else(|| v.as_u64().map(i128::from))
    };
    if let (Some(a), Some(b)) = (int(a), int(b)) {
        let n = a - b;
        return i64::try_from(n)
            .map(|n| json!(n))
            .ok()
            .or_else(|| u64::try_from(n).map(|n| json!(n)).ok());
    }
    let n = numeric(a)? - numeric(b)?;
    n.is_finite().then(|| json!(n))
}
fn replay(source: &Value) -> Option<Value> {
    let mut out = json!({"schema":"company_business_comparison.v1","rule_version":"business-dimensions.v1.exact_yoy",
        "authority":"EXPLANATION_ONLY","trade_weight":0,"source_inputs":source,"source_input_sha256":hash(source),
        "status":"NOT_READY","reason":null,"rows":[],"dispositions":[],"limits":LIMITS});
    if source["snapshot"].is_null() || source["component"].is_null() {
        out["reason"] = json!("BUSINESS_DIMENSION_SOURCE_MISSING");
        return Some(out);
    }
    let component = &source["component"];
    if !shape(
        component,
        &[
            "key",
            "label",
            "source",
            "cadence",
            "health",
            "as_of",
            "revision",
            "records",
            "blank_reason",
            "coverage",
        ],
        &[],
    ) || ["label", "source", "cadence"]
        .iter()
        .any(|k| !nonblank(&component[k]))
        || ["revision", "blank_reason"]
            .iter()
            .any(|k| !component[k].is_null() && !nonblank(&component[k]))
        || !component["as_of"].is_null() && clock(&component["as_of"]).is_none()
        || !component["coverage"].is_null()
            && numeric(&component["coverage"]).is_none_or(|n| !(0. ..=1.).contains(&n))
        || component["key"] != "segment_facts"
        || !matches!(
            component["health"].as_str(),
            Some("LIVE" | "STALE" | "BROKEN" | "OFFLINE" | "UNSUPPORTED")
        )
    {
        return None;
    }
    let rows = component["records"].as_array()?;
    if matches!(component["health"].as_str(), Some("LIVE" | "STALE")) {
        if component["as_of"].is_null() || component["revision"].is_null() {
            return None;
        }
    } else if !rows.is_empty() || component["blank_reason"].is_null() {
        return None;
    }
    let cutoff = clock(&source["pit_cutoff"])?;
    let owner = if [&source["snapshot"]["observed_at"], &component["as_of"]]
        .iter()
        .any(|c| clock(c).is_none_or(|t| t > cutoff))
    {
        Some("BUSINESS_SOURCE_CLOCK_UNKNOWN_OR_FUTURE")
    } else if component["health"] != "LIVE" {
        Some("BUSINESS_COMPONENT_NOT_LIVE")
    } else {
        None
    };
    let mut ids = BTreeSet::new();
    let mut domains = BTreeMap::<Domain, BTreeMap<Interval, Vec<&Value>>>::new();
    let mut dispositions = Vec::new();
    for row in rows {
        if !record_valid(row) || !ids.insert(row["record_id"].as_str()?) {
            return None;
        }
        let p = &row["xbrl_evidence"];
        let q = &p["qname_resolution"];
        let mut reason = owner.or_else(|| {
            if p.is_null() {
                Some("XBRL_EVIDENCE_MISSING")
            } else if q.is_null() {
                Some("QNAME_SOURCE_DECLARATIONS_NOT_CAPTURED")
            } else if clock(&p["accepted_at"]).is_none_or(|t| t > cutoff) {
                Some("FILING_CLOCK_AFTER_COMPANY_CUTOFF")
            } else {
                None
            }
        });
        let mut dimensions = Vec::new();
        let mut entity = None;
        if reason.is_none() {
            let uri = row["source_url"]
                .as_str()?
                .parse::<axum::http::Uri>()
                .ok()?;
            let e = p["entity_identifier"]
                .as_str()
                .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
                .and_then(|s| s.parse::<u64>().ok());
            let cik = uri
                .path()
                .strip_prefix("/Archives/edgar/data/")
                .and_then(|s| s.split_once('/').map(|(cik, _)| cik))
                .and_then(|s| s.parse::<u64>().ok());
            if uri.scheme_str() != Some("https")
                || !uri.host().is_some_and(|h| {
                    matches!(h.to_ascii_lowercase().as_str(), "www.sec.gov" | "sec.gov")
                })
                || e.is_none()
                || e != cik
                || p["entity_scheme"] != "http://www.sec.gov/CIK"
            {
                reason = Some("SOURCE_ENTITY_OR_ARCHIVE_URL_MISMATCH");
            }
            entity = e;
            let mut axes = BTreeSet::new();
            for d in q["dimensions"].as_array()? {
                let a = d["axis"].as_str()?;
                let m = d["member"].as_str()?;
                if !axes.insert(a) && reason.is_none() {
                    reason = Some("AMBIGUOUS_DIMENSION_AXES");
                }
                dimensions.push((a.into(), m.into()));
            }
            dimensions.sort();
        }
        dispositions.push(
            json!({"record_id":row["record_id"],"record_sha256":hash(row),"reason":reason,
            "status":if reason.is_some(){"EXCLUDED"}else{"RETAINED_COMPARISON_DOMAIN"}}),
        );
        if reason.is_some() {
            continue;
        }
        let interval: Interval = (
            p["period_start"].as_str().map(String::from),
            p["period_end"].as_str()?.into(),
        );
        let boundary = |s: Option<&str>| {
            s.map(|s| s.get(5..).unwrap_or("").replace("02-29", "02-28"))
                .unwrap_or_default()
        };
        let domain = (
            p["entity_scheme"].as_str()?.into(),
            entity?.to_string(),
            q["concept"].as_str()?.into(),
            dimensions,
            strings(&p["unit_measures"])?,
            p["period_kind"].as_str()?.into(),
            vec![boundary(interval.0.as_deref()), boundary(Some(&interval.1))],
        );
        domains
            .entry(domain)
            .or_default()
            .entry(interval)
            .or_default()
            .push(row);
    }
    let mut computed = Vec::new();
    for (d, intervals) in domains {
        let (interval, current) = intervals
            .iter()
            .max_by_key(|(i, _)| (&i.1, i.0.as_deref().unwrap_or("")))?;
        let previous_interval = (prior(&interval.0), prior(&Some(interval.1.clone()))?);
        let previous = intervals
            .get(&previous_interval)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let (a, a_reason) = value(current);
        let (b, b_reason) = value(previous);
        let mut row = json!({"domain":{"entity_scheme":d.0,"entity_identifier":d.1,"concept":d.2,
            "dimensions":d.3.into_iter().map(|(a,m)|json!({"axis":a,"member":m})).collect::<Vec<_>>(),"unit_measures":d.4,"period_kind":d.5,"calendar_boundaries":d.6},
            "current_interval":[interval.0,interval.1],"prior_interval":[previous_interval.0,previous_interval.1],
            "current_record_ids":current.iter().map(|r|r["record_id"].clone()).collect::<Vec<_>>(),"prior_record_ids":previous.iter().map(|r|r["record_id"].clone()).collect::<Vec<_>>(),
            "selection":"LATEST_RETAINED_PERIOD_PER_EXACT_DOMAIN_NOT_COMPANY_LATEST","comparison":"YOY_SAME_CALENDAR_BOUNDARIES_LEAP_DAY_CLAMP",
            "status":"NOT_READY","reason":a_reason.or(b_reason),"current_value":a,"prior_value":b,"change":null,"yoy_pct":null,"yoy_blank_reason":null});
        if a_reason.or(b_reason).is_none() {
            if let Some(delta) = difference(&a, &b) {
                row["change"] = delta.clone();
                row["status"] = json!("COMPARABLE_REPORTED_VALUES");
                if numeric(&b)? <= 0. {
                    row["yoy_blank_reason"] = json!("NONPOSITIVE_PRIOR_DENOMINATOR");
                } else {
                    let pct = numeric(&delta)? / numeric(&b)? * 100.;
                    if pct.is_finite() {
                        row["yoy_pct"] = json!(pct);
                    } else {
                        row["yoy_blank_reason"] = json!("NONFINITE_PERCENT_CHANGE");
                    }
                }
            } else {
                row["reason"] = json!("NONFINITE_DIFFERENCE");
            }
        }
        computed.push(row);
    }
    let comparable = computed
        .iter()
        .filter(|r| r["status"] == "COMPARABLE_REPORTED_VALUES")
        .count();
    let excluded = dispositions
        .iter()
        .filter(|r| r["status"] == "EXCLUDED")
        .count();
    out["coverage"] = json!({"source_records":rows.len(),"excluded_records":excluded,"comparison_domains":computed.len(),
        "comparable_domains":comparable,"component_document_processing_coverage":component["coverage"]});
    out["rows"] = json!(computed);
    out["dispositions"] = json!(dispositions);
    out["status"] = json!(if comparable > 0 {
        "PARTIAL_REPORTED_COMPARISONS"
    } else {
        "NOT_READY"
    });
    out["reason"] = json!(owner.or(if comparable > 0 {
        None
    } else {
        Some("NO_COMPARABLE_RETAINED_BUSINESS_DOMAIN")
    }));
    Some(out)
}

pub(super) fn valid(doc: &Value, receipt: &Value, market: &str, symbol: &str) -> bool {
    let s = &doc["source_inputs"];
    for (a, b) in [
        ("analysis_id", "source_analysis_id"),
        ("analysis_revision", "source_analysis_revision"),
        ("analysis_document_sha256", "analysis_document_sha256"),
        ("evidence_set_id", "evidence_set_id"),
        ("pit_cutoff", "source_pit_cutoff"),
    ] {
        if s[a] != receipt[b] {
            return false;
        }
    }
    s["subject"]["market"] == market
        && s["subject"]["symbol"] == symbol
        && replay(s).as_ref() == Some(doc)
}

pub(super) fn projection(doc: &Value) -> Value {
    let rows = doc["rows"].as_array().unwrap();
    let source_rows: BTreeMap<_, _> = doc["source_inputs"]["component"]["records"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| (r["record_id"].as_str().unwrap(), r))
        .collect();
    let records = |ids: &Value| -> Vec<Value> {
        ids.as_array().unwrap().iter().map(|id| {
            let r=source_rows[id.as_str().unwrap()];let p=&r["xbrl_evidence"];
            json!({"record_id":id,"title":r["title"],"source_url":r["source_url"],"record_sha256":hash(r),
                "document_sha256":p["document_sha256"],"accepted_at":p["accepted_at"],
                "accepted_at_utc":chrono::DateTime::parse_from_rfc3339(p["accepted_at"].as_str().unwrap()).unwrap().with_timezone(&chrono::Utc).to_rfc3339(),"context_id":p["context_id"],"locator":p["locator"],
                "publication_clock_basis":p["publication_clock_basis"],"document_capture_status":p["document_capture_status"]})
        }).collect()
    };
    let shown = rows
        .iter()
        .map(|r| {
            let mut v = r.clone();
            v["id"] = json!(hash(&r["domain"]));
            v["current_records"] = json!(records(&r["current_record_ids"]));
            v["prior_records"] = json!(records(&r["prior_record_ids"]));
            v
        })
        .collect::<Vec<_>>();
    let mut out = json!({"schema":"ui.company_business_comparison.v1","authority":"EXPLANATION_ONLY","trade_weight":0,
        "validation_scope":"RETAINED_TYPED_SOURCE_QNAMES_AND_ARITHMETIC_NOT_UPSTREAM_OR_AVAILABILITY",
        "source_analysis_id":doc["source_inputs"]["analysis_id"],"pit_cutoff":doc["source_inputs"]["pit_cutoff"],"source_input_sha256":doc["source_input_sha256"],
        "status":doc["status"],"reason":doc["reason"],"coverage":doc.get("coverage").unwrap_or(&Value::Null),
        "rows":shown,"limits":doc["limits"],"dispositions":doc["dispositions"]});
    reason_document(&mut out);
    out
}

/// Why a business comparison cell is blank (`company_business_comparison.v1`,
/// `business_comparison.py` `compare_business_inputs`): a reason slot is empty for a comparable
/// row, a retained record and a comparison with comparable domains; a row without a value says
/// why (`reason`, `yoy_blank_reason`); the retained source keeps the analysis' identity and the
/// SEC XBRL facts as captured. Both the retained document and its desk projection.
pub(super) fn reason_document(doc: &mut Value) {
    let market = doc["source_inputs"]["subject"]["market"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let stop = doc["reason"].as_str().map(str::to_string);
    if let Some(rows) = doc.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows {
            for side in ["current_records", "prior_records"] {
                if let Some(records) = row.get_mut(side) {
                    reason_each(records, |_, _| {
                        blank::unjudgeable(
                            "SEC XBRL 기록에 이 칸 없음",
                            "SEC inline XBRL 기록",
                            "칸 없음",
                        )
                    });
                }
            }
            reason_row(row, row_reason);
        }
    }
    if let Some(rows) = doc.get_mut("dispositions") {
        reason_each(rows, |row, key| {
            match (key, row.get("status").and_then(Value::as_str)) {
                ("reason", Some("RETAINED_COMPARISON_DOMAIN")) => blank::not_applicable(
                    "비교 영역에 남은 기록(RETAINED_COMPARISON_DOMAIN) — 제외 사유 없음",
                ),
                _ => unexplained("사업 구성 기록 처리", key),
            }
        });
    }
    if let Some(coverage) = doc.get_mut("coverage") {
        reason_row(coverage, |_, key| match key {
            "component_document_processing_coverage" => blank::unjudgeable(
                "us_research 사업 구성 요소에 문서 처리 커버리지 없음",
                "us_research segment_facts coverage",
                "값 없음",
            ),
            _ => unexplained("사업 구성 비교 커버리지", key),
        });
    }
    if let Some(source) = doc.get_mut("source_inputs") {
        if let Some(subject) = source.get_mut("subject") {
            reason_row(subject, |view, key| {
                identity_reason(Some(view), &market, key)
            });
        }
        if let Some(component) = source.get_mut("component") {
            if let Some(records) = component.get_mut("records").and_then(Value::as_array_mut) {
                for record in records {
                    if let Some(proof) = record.get_mut("xbrl_evidence") {
                        reason_row(proof, |_, key| match key {
                            "decimals" | "format" => blank::unjudgeable(
                                "XBRL 사실에 이 속성 없음",
                                "SEC inline XBRL",
                                "속성 없음",
                            ),
                            _ => unexplained("SEC XBRL 증거", key),
                        });
                    }
                    reason_row(record, |_, key| unexplained("SEC 사업 구성 기록", key));
                }
            }
            reason_row(component, |_, key| match key {
                "coverage" => blank::unjudgeable(
                    "us_research 사업 구성 요소에 문서 처리 커버리지 없음",
                    "us_research segment_facts coverage",
                    "값 없음",
                ),
                _ => unexplained("us_research 사업 구성 요소", key),
            });
        }
        reason_row(source, |_, key| match key {
            "snapshot" | "component" => blank::unjudgeable(
                "원 분석에 us_research 사업 구성 요소 없음(BUSINESS_DIMENSION_SOURCE_MISSING)",
                "분석 정본 us_research",
                "요소 없음",
            ),
            _ => unexplained("사업 구성 원입력", key),
        });
    }
    reason_row(doc, |row, key| {
        let status = row
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match key {
            "reason" => blank::not_applicable(format!(
                "비교 가능한 영역 있음({status}) — 미비교 사유 없음"
            )),
            "coverage" => blank::unjudgeable(
                match &stop {
                    Some(why) => format!("비교 전에 멈춤({why}) — 커버리지 없음"),
                    None => "사업 구성 비교에 커버리지 없음".to_string(),
                },
                "사업 구성 비교",
                "커버리지 없음",
            ),
            _ => unexplained("사업 구성 비교", key),
        }
    });
}

/// Why a business comparison row cell is blank: a comparable row has no reason; a row without
/// values says which side (`reason`) or why the percent change is missing (`yoy_blank_reason`).
fn row_reason(row: &Map<String, Value>, key: &str) -> Value {
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let why = row.get("reason").and_then(Value::as_str);
    let yoy_why = row.get("yoy_blank_reason").and_then(Value::as_str);
    match (key, why) {
        ("reason", _) if status == "COMPARABLE_REPORTED_VALUES" => blank::not_applicable(
            "비교 가능한 보고값(COMPARABLE_REPORTED_VALUES) — 미비교 사유 없음",
        ),
        ("yoy_pct", _) if yoy_why.is_some() => blank::unjudgeable(
            format!("증감률 없음 — {}", yoy_why.unwrap_or_default()),
            "사업 구성 보고값",
            yoy_why.unwrap_or_default(),
        ),
        ("current_value" | "prior_value" | "change" | "yoy_pct", Some(why)) => {
            blank::unjudgeable(format!("비교 행 값 없음 — {why}"), "사업 구성 보고값", why)
        }
        _ => unexplained("사업 구성 비교 행", key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../tests/fixtures/analysis/sources/company_business_surface_case.json"
        ))
        .unwrap()
    }
    #[test]
    fn independently_replays_actual_python_typed_sources_and_edge_cases() {
        let fixture = fixture();
        for case in fixture["cases"].as_array().unwrap() {
            assert_eq!(
                replay(&case["comparison"]["source_inputs"]).as_ref(),
                Some(&case["comparison"]),
                "{}",
                case["name"]
            );
            let view = projection(&case["comparison"]);
            assert!(view.get("source_inputs").is_none());
            // The projection adds `*_blank_reason` beside the blanks (SB-52), values unchanged.
            let bare = crate::surface_http::analysis::overview::bare;
            assert_eq!(
                bare(&view["coverage"]),
                bare(&case["comparison"]["coverage"])
            );
            assert_eq!(view["authority"], "EXPLANATION_ONLY");
            assert_eq!(view["trade_weight"], 0);
            if std::env::var_os("STOCKBOT_BUSINESS_SURFACE_STDOUT").is_some() {
                println!(
                    "SB6_BUSINESS_CASE={}",
                    json!({"name":case["name"],"surface_document":view})
                );
            }
        }
    }
    #[test]
    fn altered_source_recipe_and_arithmetic_fail_even_after_rehash() {
        let fixture = fixture();
        let original = &fixture["cases"][0]["comparison"];
        let s = &original["source_inputs"];
        let receipt = json!({"source_analysis_id":s["analysis_id"],"source_analysis_revision":s["analysis_revision"],
            "analysis_document_sha256":s["analysis_document_sha256"],"evidence_set_id":s["evidence_set_id"],"source_pit_cutoff":s["pit_cutoff"]});
        assert!(valid(original, &receipt, "US", "FIX"));
        for (pointer, replacement) in [
            ("/rows/0/yoy_pct", json!(900)),
            (
                "/source_inputs/component/records/0/xbrl_evidence/qname_resolution/concept",
                json!("{urn:forged}Revenue"),
            ),
            (
                "/source_inputs/component/records/0/xbrl_evidence/decoded_value",
                json!(false),
            ),
            (
                "/source_inputs/component/records/0/xbrl_evidence/entity_scheme",
                json!("urn:wrong"),
            ),
            ("/source_inputs/component/coverage", json!(2)),
        ] {
            let mut invalid = original.clone();
            *invalid.pointer_mut(pointer).unwrap() = replacement;
            invalid["source_input_sha256"] = json!(hash(&invalid["source_inputs"]));
            assert!(!valid(&invalid, &receipt, "US", "FIX"), "{pointer}");
        }
        let mut incomplete = original.clone();
        incomplete["source_inputs"]["component"]["records"][0]["xbrl_evidence"]
            .as_object_mut()
            .unwrap()
            .remove("raw_text");
        incomplete["source_input_sha256"] = json!(hash(&incomplete["source_inputs"]));
        assert!(!valid(&incomplete, &receipt, "US", "FIX"));
        let mut foreign = receipt.clone();
        foreign["source_analysis_id"] = json!("other");
        assert!(!valid(original, &foreign, "US", "FIX"));
    }
}
