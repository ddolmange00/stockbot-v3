//! `stockbot/analysis/metric_evaluations.py` (retired with the Python batch) over a stored
//! `company_analysis.v1` JSON document: [`summarize`] (the peer summary) and [`evaluate`] (the
//! `metric_evaluations.v1` block, `digest` included).
//!
//! The rules themselves live once, in [`crate::evaluate`] (percentile, position, verdict, sample
//! limits — pinned by `tests/parity_golden.rs`); this module is the reading side the Python module
//! also had: which field of the stored document each metric comes from, the annual-period
//! selection, the timestamp normaliser, and the document the Python `evaluate` returned, with its
//! `json.dumps(sort_keys=True, ensure_ascii=False)` digest ([`crate::py_compat::Dumps`]).
//! `tests/scores_metric_evaluations.rs` replays the Python module's own outputs (a frozen fixture:
//! the module is deleted).

use chrono::{DateTime, Datelike, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{format_g, utc_micros_text};
use crate::evaluate::{
    self, Evaluation, METRICS, MIN_SECTOR_SAMPLE, MIN_SELF_SAMPLE, Observation, Peer, SectorIndex,
};
use crate::py_compat::{Dumps, Layout, PyValue};

/// `metric_evaluations.SCHEMA`.
pub const SCHEMA: &str = "metric_evaluations.v1";

/// One instrument's comparison-peer summary (`metric_evaluations.Peer`).
pub type PeerSummary = Peer;

/// `json.dumps(body, sort_keys=True, ensure_ascii=False)` — the text the digest hashes.
const DIGEST_DUMPS: Dumps = Dumps {
    layout: Layout::Default,
    sort_keys: true,
    non_finite_null: false,
};

/// `metric_evaluations._finite`: a JSON number (a bool is none) as a finite `f64`.
fn finite(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }
}

/// `metric_evaluations._utc`: an ISO instant with an offset → RFC 3339 UTC (`…Z`, microseconds
/// only when non-zero); none for a non-string, a text of 10 characters or fewer, a naive
/// instant or an unreadable one (`datetime.fromisoformat`, [`super::utc_micros_text`]).
pub fn utc(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    if text.chars().count() <= 10 {
        return None;
    }
    let micros = utc_micros_text(text)?;
    let moment = DateTime::<Utc>::from_timestamp_micros(micros)?;
    // `astimezone(UTC)` overflows outside years 1..=9999: no stamp.
    if !(1..=9999).contains(&moment.year()) {
        return None;
    }
    let base = moment.format("%Y-%m-%dT%H:%M:%S").to_string();
    let fraction = micros.rem_euclid(1_000_000);
    Some(if fraction == 0 {
        format!("{base}Z")
    } else {
        format!("{base}.{fraction:06}Z")
    })
}

/// `metric_evaluations._annual_periods`: the document's ANNUAL periods with an integer
/// `fiscal_year`, ordered by year, the first of a repeated year only.
fn annual_periods(doc: &Value) -> Vec<(i64, &Map<String, Value>)> {
    let mut rows: Vec<(i64, &Map<String, Value>)> = doc
        .get("financial_periods")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_object)
                .filter(|p| p.get("period_type").and_then(Value::as_str) == Some("ANNUAL"))
                .filter_map(|p| {
                    let year = p.get("fiscal_year")?;
                    let year = if year.is_i64() || year.is_u64() {
                        year.as_i64()?
                    } else {
                        return None;
                    };
                    Some((year, p))
                })
                .collect()
        })
        .unwrap_or_default();
    rows.sort_by_key(|(year, _)| *year); // stable: equal years keep the document order
    rows.dedup_by_key(|(year, _)| *year); // keeps the first of a run
    rows
}

fn period_label(year: i64, period: &Map<String, Value>) -> String {
    match period.get("period") {
        Some(Value::String(label)) => label.clone(),
        _ => year.to_string(),
    }
}

/// The annual value a history metric reads from one period.
fn period_value(key: &str, period: &Map<String, Value>) -> Option<f64> {
    if key == "operating_margin_pct" {
        let revenue = finite(period.get("revenue"))?;
        let profit = finite(period.get("operating_profit"))?;
        if revenue <= 0.0 {
            return None;
        }
        return Some(profit / revenue * 100.0);
    }
    finite(period.get(key))
}

fn missing(reason: &str) -> Observation {
    Observation::missing(reason, None, None)
}

fn valuation(doc: &Value, key: &str) -> Observation {
    let Some(valuation) = doc.get("valuation").filter(|v| v.is_object()) else {
        return missing("분석 정본에 밸류에이션 없음");
    };
    let as_of = utc(valuation.get("as_of"));
    match finite(valuation.get(key)) {
        Some(value) => Observation::value(value, as_of, None),
        None => Observation::missing(
            format!("분석 정본 밸류에이션에 {} 값 없음", key.to_uppercase()),
            as_of,
            None,
        ),
    }
}

fn latest_annual(doc: &Value, key: &str, label: &str) -> Observation {
    let periods = annual_periods(doc);
    let Some((year, latest)) = periods.last() else {
        return missing("연간 재무 기간 없음");
    };
    let period = period_label(*year, latest);
    let as_of = utc(doc.get("pit_cutoff"));
    match period_value(key, latest) {
        Some(value) => Observation::value(value, as_of, Some(period)),
        None => Observation::missing(
            format!("최근 연간({period})에 {label} 값 없음"),
            as_of,
            Some(period),
        ),
    }
}

fn piotroski(doc: &Value) -> Observation {
    let Some(p) = doc.get("piotroski").filter(|v| v.is_object()) else {
        return missing("분석 정본에 피오트로스키 없음");
    };
    let score = finite(p.get("f_score"));
    let coverage = finite(p.get("coverage"));
    let period = p
        .get("current_period")
        .and_then(Value::as_str)
        .map(str::to_string);
    let as_of = utc(doc.get("pit_cutoff"));
    let Some(score) = score else {
        return Observation::missing("피오트로스키 점수 없음", as_of, period);
    };
    if coverage != Some(9.0) {
        let shown = coverage.map_or_else(|| "?".to_string(), format_g);
        return Observation::missing(
            format!("9항목 중 {shown}항목만 관측 — 전 항목 관측 종목끼리만 비교"),
            as_of,
            period,
        );
    }
    Observation::value(score, as_of, period)
}

fn drawdown(doc: &Value) -> Observation {
    let derived = doc.get("derived_metrics").filter(|v| v.is_object());
    let Some(dd) = derived
        .and_then(|d| d.get("drawdown"))
        .filter(|v| v.is_object())
    else {
        return missing("분석 정본에 고점 대비 낙폭 없음");
    };
    let as_of = utc(derived.and_then(|d| d.get("as_of")));
    match finite(dd.get("drawdown_from_close_pct")) {
        Some(value) => Observation::value(value, as_of, None),
        None => Observation::missing("고점 대비 낙폭 값 없음", as_of, None),
    }
}

fn market_cap(doc: &Value) -> Observation {
    let identity = doc.get("identity");
    for (key, unit) in [("market_cap_krw", "KRW"), ("market_cap_usd", "USD")] {
        if let Some(value) = finite(identity.and_then(|i| i.get(key))).filter(|v| *v > 0.0) {
            return Observation {
                value: Some(value),
                as_of: utc(doc.get("pit_cutoff")),
                unit: Some(unit.to_string()),
                ..Observation::default()
            };
        }
    }
    missing("기업 정보에 시가총액 없음")
}

fn technical(doc: &Value, key: &str) -> Observation {
    let Some(t) = doc.get("technicals").filter(|v| v.is_object()) else {
        return missing("분석 정본에 기술지표 없음");
    };
    let as_of = utc(t.get("as_of"));
    match finite(t.get(key)) {
        Some(value) => Observation::value(value, as_of, None),
        None => Observation::missing("기술지표에 값 없음", as_of, None),
    }
}

/// `metric_evaluations.summarize` for one stored analysis document.
pub fn summarize(doc: &Value) -> PeerSummary {
    let identity = doc.get("identity").filter(|v| v.is_object());
    let sector = identity
        .and_then(|i| i.get("sector"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let observations = METRICS
        .iter()
        .map(|spec| match spec.key {
            "per" | "pbr" => valuation(doc, spec.key),
            "roa_pct" => latest_annual(doc, "roa_pct", "ROA"),
            "operating_margin_pct" => latest_annual(doc, "operating_margin_pct", "영업이익률"),
            "gross_margin_pct" => latest_annual(doc, "gross_margin_pct", "매출총이익률"),
            "revenue_yoy_pct" => latest_annual(doc, "revenue_yoy_pct", "매출 증가율"),
            "debt_ratio_pct" => latest_annual(doc, "debt_ratio_pct", "부채비율"),
            "current_ratio_pct" => latest_annual(doc, "current_ratio_pct", "유동비율"),
            "interest_coverage" => latest_annual(doc, "interest_coverage", "이자보상배율"),
            "piotroski_f_score" => piotroski(doc),
            "drawdown_from_close_pct" => drawdown(doc),
            "market_cap" => market_cap(doc),
            "realized_vol_annual_pct" => technical(doc, "realized_vol_annual_pct"),
            other => missing(&format!("지표 {other} 읽기 규칙 없음")),
        })
        .collect();
    PeerSummary {
        symbol: symbol_of(identity),
        sector,
        pit_cutoff: utc(doc.get("pit_cutoff")),
        observations,
    }
}

/// `str(identity.get("symbol") or "")`.
fn symbol_of(identity: Option<&Value>) -> String {
    match identity.and_then(|i| i.get("symbol")) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if n.as_f64() != Some(0.0) => n.to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        _ => String::new(),
    }
}

/// The annual `(label, value)` series of every metric (empty for a metric without history).
fn histories(doc: &Value) -> Vec<Vec<(String, f64)>> {
    let periods = annual_periods(doc);
    METRICS
        .iter()
        .map(|spec| {
            if !spec.has_history {
                return Vec::new();
            }
            periods
                .iter()
                .filter_map(|(year, p)| Some((period_label(*year, p), period_value(spec.key, p)?)))
                .collect()
        })
        .collect()
}

/// The `rules` block (`metric_evaluations.RULES`, text of the Python module).
fn rules() -> Value {
    json!({
        "group": "같은 시장 · 같은 identity.sector 의 저장 분석 정본(표본 = 그 지표가 유한수인 종목, 자기 포함)",
        "percentile": "자기를 뺀 동료 중 (작은 값 수 + 같은 값 수 ÷ 2) ÷ (표본 - 1) × 100 — 중간순위 0~100",
        "rank_high": "값이 큰 순서의 순위(1 = 최대)",
        "position": format!("백분위 ≥ {} → HIGH · ≤ {} → LOW · 그 사이 MIDDLE", evaluate::HIGH_AT, evaluate::LOW_AT),
        "verdict": "HIGHER_IS_FAVORABLE: HIGH=FAVORABLE·LOW=UNFAVORABLE · LOWER_IS_FAVORABLE: 반대 · NONE: null · MIDDLE=NEUTRAL",
        "self_history": "연간(ANNUAL) 재무 기간 값의 같은 백분위(회계연도 순)",
        "min_sector_sample": MIN_SECTOR_SAMPLE,
        "min_self_sample": MIN_SELF_SAMPLE,
        "as_of": "판정에 쓴 입력(자기 + 동료 정본 pit_cutoff) 중 가장 늦은 시각",
        "positive_only": "PER·PBR 은 0 이하 값을 비교에서 뺀다",
    })
}

fn float(value: Option<f64>) -> Value {
    value.map_or(Value::Null, |v| json!(v))
}

fn text(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |v| json!(v))
}

fn metric_value(metric: &evaluate::MetricEvaluation) -> Value {
    let s = &metric.sector;
    let h = &metric.self_history;
    json!({
        "metric": metric.metric,
        "unit": text(metric.unit.as_deref()),
        "direction": metric.direction.code(),
        "value": float(metric.value),
        "period": text(metric.period.as_deref()),
        "as_of": text(metric.as_of.as_deref()),
        "status": metric.status,
        "blank_reason": text(metric.blank_reason.as_deref()),
        "sector": {
            "status": s.status,
            "group_basis": "SECTOR",
            "group": text(s.group.as_deref()),
            "sample": s.sample,
            "min_sample": MIN_SECTOR_SAMPLE,
            "percentile": float(s.percentile),
            "rank_high": s.rank_high,
            "median": float(s.median),
            "position": s.position,
            "verdict": s.verdict,
            "peer_as_of_min": text(s.peer_as_of_min.as_deref()),
            "peer_as_of_max": text(s.peer_as_of_max.as_deref()),
            "blank_reason": text(s.blank_reason.as_deref()),
        },
        "self_history": {
            "status": h.status,
            "sample": h.sample,
            "min_sample": MIN_SELF_SAMPLE,
            "periods": h.periods,
            "values": h.values,
            "percentile": float(h.percentile),
            "position": h.position,
            "verdict": h.verdict,
            "blank_reason": text(h.blank_reason.as_deref()),
        },
    })
}

/// The digest of a `metric_evaluations.v1` body without its `digest`: the first 16 hex digits of
/// the sha256 of `json.dumps(body, sort_keys=True, ensure_ascii=False)`.
pub fn digest_of(body: &Value) -> String {
    let text = DIGEST_DUMPS.text(&PyValue::from(body));
    let digest = hex::encode(Sha256::digest(text.as_bytes()));
    digest[..16].to_string()
}

fn body_value(doc: &Value, evaluation: &Evaluation) -> Value {
    let market = doc
        .get("identity")
        .filter(|v| v.is_object())
        .and_then(|i| i.get("market"))
        .cloned()
        .unwrap_or(Value::Null);
    let mut body = json!({
        "schema": SCHEMA,
        "rule_version": evaluate::RULE_VERSION,
        "as_of": text(evaluation.as_of.as_deref()),
        "universe": {
            "market": market,
            "source": "company_analysis 저장 정본",
            "count": evaluation.universe_count,
        },
        "rules": rules(),
        "metrics": evaluation.metrics.iter().map(metric_value).collect::<Vec<_>>(),
    });
    let digest = digest_of(&body);
    if let Value::Object(map) = &mut body {
        map.insert("digest".to_string(), Value::String(digest));
    }
    body
}

/// `metric_evaluations.evaluate(doc, peers)` — `peers` = every stored analysis of the market
/// ([`summarize`]d; the document itself may be among them, it is told apart by symbol).
///
/// Builds the sector index per call; a batch over a market uses [`evaluate_indexed`].
pub fn evaluate(doc: &Value, peers: &[PeerSummary]) -> Value {
    evaluate_indexed(doc, peers, &SectorIndex::new(peers))
}

/// [`evaluate`] with the sector index of `peers` built once by the caller.
pub fn evaluate_indexed(doc: &Value, peers: &[PeerSummary], index: &SectorIndex) -> Value {
    let me = summarize(doc);
    let evaluation = evaluate::evaluate(&me, &histories(doc), peers, index);
    body_value(doc, &evaluation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_text_is_python_json_dumps_sorted() {
        // `json.dumps(v, sort_keys=True, ensure_ascii=False)` of the same value.
        let value = json!({"b": [1, 2.0, null], "a": {"z": true, "y": "한글\n\"q\""}, "c": 1e-5, "d": 1e16});
        assert_eq!(
            DIGEST_DUMPS.text(&PyValue::from(&value)),
            "{\"a\": {\"y\": \"한글\\n\\\"q\\\"\", \"z\": true}, \"b\": [1, 2.0, null], \"c\": 1e-05, \"d\": 1e+16}"
        );
        assert_eq!(DIGEST_DUMPS.text(&PyValue::from(&json!({}))), "{}");
        assert_eq!(DIGEST_DUMPS.text(&PyValue::from(&json!([]))), "[]");
    }
}
