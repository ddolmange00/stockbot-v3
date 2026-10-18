//! `consensus` — Finnhub's opinion counts from `consensus.v1` `RECOMMENDATION` rows (84,
//! 2026-10-15: `stock-filings finnhub-pass` keeps the `/stock/recommendation` reads, `stock-analysis
//! consensus --market US` maps them) instead of the call of every analysis (`consensus_loader` →
//! `parse_recommendation_trends` → `build_finnhub_consensus_load`).
//!
//! * The rows as known at the cutoff ([`crate::consensus::as_of`]); of them the newest read (its
//!   `observed_on`), its months newest first, at most [`MONTHS`] — `parse_recommendation_trends`'s
//!   limit. A count the read did not state is `0`, as the Python parse wrote it (said in the
//!   evidence).
//! * The `ConsensusSnapshot` and its revision (`finnhub_rec_` + sha256 of `symbol ␟ latest period ␟
//!   months`[:24]) are the Python's; the window is the cutoff's New York day and the
//!   [`WINDOW_DAYS`] before it.
//! * STALE when the newest read is more than [`FRESH_DAYS`] before the cutoff's day (the reads are
//!   a week apart).

use std::collections::BTreeMap;

use crate::consensus::{Kind, as_of, finnhub_recommendation, read};
use crate::py_compat::{PyDict, PyValue};
use crate::time::date_label;

use super::news::digest;
use super::{Evidence, Fail, Loaded, Outcome, Request};

/// The evidence source and the snapshot's `sources`.
pub const SOURCE: &str = "finnhub_recommendation_trends";
/// Months kept (`parse_recommendation_trends(limit=6)`).
pub const MONTHS: usize = 6;
/// The window's days (`_FINNHUB_CONSENSUS_LOOKBACK_DAYS`).
pub const WINDOW_DAYS: i32 = 200;
/// A read older than this many days before the cutoff's day is STALE.
pub const FRESH_DAYS: i32 = 8;
/// The Python's note.
const NOTE: &str = "Finnhub 애널리스트 의견 집계(매수/보유/매도 카운트) · 증권사별 목표가는 무료 티어 부재 — 국장 컨센서스보다 밀도 낮음";
const COUNTS: [&str; 5] = ["strong_buy", "buy", "hold", "sell", "strong_sell"];

/// The `blank_reason` of a month whose `absent` counts Finnhub's answer did not state.
fn absent_reason(absent: &[&str]) -> String {
    format!(
        "Finnhub recommendation 원문에 {} 카운트가 없음 — 0 으로 채우지 않음",
        absent.join("·")
    )
}

/// The consensus section from `rows` (the ticker's `consensus.v1` rows; module doc).
pub fn from_rows(request: &Request, rows: &[crate::consensus::ConsensusRow]) -> Outcome {
    let known: Vec<_> = as_of(rows, request.cutoff_ns)
        .into_iter()
        .filter(|r| r.kind == Kind::Recommendation && r.source_id == finnhub_recommendation::SOURCE)
        // The monthly trend rows `parse_recommendation_trends` reads (`period_kind` is part of a
        // row's identity since f09cb557e; Finnhub's are all `MONTH`).
        .filter(|r| r.period_kind.as_deref() == Some("MONTH"))
        .collect();
    let Some(observed) = known.iter().map(|r| r.observed_on).max() else {
        return Err(Fail::Unavailable(
            "Finnhub recommendation 집계가 없음 (목표가 API 는 무료 부재)".to_string(),
        ));
    };
    let read: Vec<_> = known.iter().filter(|r| r.observed_on == observed).collect();
    // period → metric → count (`int(v)`: a stored count is a whole number).
    let mut months: BTreeMap<i32, BTreeMap<&str, i64>> = BTreeMap::new();
    for row in &read {
        let (Some(period), Some(value)) = (row.period_end, row.value) else {
            continue;
        };
        months
            .entry(period)
            .or_default()
            .insert(row.metric.as_str(), value.trunc() as i64);
    }
    let ordered: Vec<(i32, BTreeMap<&str, i64>)> = months.into_iter().rev().take(MONTHS).collect();
    let Some((latest, _)) = ordered.first() else {
        return Err(Fail::Unavailable(
            "Finnhub recommendation 집계가 없음 (목표가 API 는 무료 부재)".to_string(),
        ));
    };
    let latest = date_label(*latest);
    let mut blank = false;
    let trends: Vec<PyValue> = ordered
        .iter()
        .map(|(period, counts)| {
            let mut d = PyDict::new();
            d.set("period", date_label(*period));
            let mut absent = Vec::new();
            for metric in COUNTS {
                match counts.get(metric) {
                    Some(count) => d.set(metric, PyValue::Int((*count).max(0))),
                    None => {
                        absent.push(metric);
                        d.set(metric, PyValue::Null);
                    }
                }
            }
            blank |= !absent.is_empty();
            d.set(
                "blank_reason",
                if absent.is_empty() {
                    PyValue::Null
                } else {
                    PyValue::from(absent_reason(&absent).as_str())
                },
            );
            PyValue::Dict(d)
        })
        .collect();
    let revision = format!(
        "finnhub_rec_{}",
        digest(&[
            request.symbol.as_str(),
            latest.as_str(),
            ordered.len().to_string().as_str()
        ])
    );
    let end = request.et_day();
    let mut notes = vec![NOTE.to_string()];
    if blank {
        notes.push(
            "일부 월의 카운트가 Finnhub 원문에 없음 — 0 으로 채우지 않고 비움(그 달의 blank_reason)"
                .to_string(),
        );
    }
    let stale = observed < end - FRESH_DAYS;
    if stale {
        notes.push(format!(
            "마지막 수집 {} (분석일 {})",
            date_label(observed),
            date_label(end)
        ));
    }
    let mut members = vec![revision.clone()];
    members.extend(read.first().map(|r| r.source_revision.clone()));
    let mut snap = PyDict::new();
    snap.set("as_of", request.pit_cutoff.as_str());
    snap.set("source_revision", revision.as_str());
    snap.set("window_start", date_label(end - WINDOW_DAYS));
    snap.set("window_end", date_label(end));
    snap.set("opinions", PyValue::List(Vec::new()));
    snap.set("sources", PyValue::str_list(&[SOURCE]));
    snap.set("latest_date", latest.as_str());
    for name in [
        "firm_count",
        "target_price_sample",
        "target_price_avg",
        "target_price_median",
        "target_price_high",
        "target_price_low",
    ] {
        snap.set(name, PyValue::Null);
    }
    snap.set("changed_count", PyValue::Int(0));
    snap.set("row_cap_reached", false);
    for name in [
        "target_firm_count",
        "target_latest_date",
        "target_oldest_date",
        "targets_stale",
        "recency_window_days",
    ] {
        snap.set(name, PyValue::Null);
    }
    snap.set("recommendations", PyValue::List(trends));
    snap.set("aggregate_opinion_score", PyValue::Null);
    Ok(Loaded {
        evidence: Evidence::usable(
            "consensus",
            SOURCE,
            revision,
            members,
            &request.pit_cutoff,
            stale,
            Some(1.0),
            Some(notes.join(" · ")),
        ),
        payload: PyValue::Dict(snap),
    })
}

/// The consensus section of `request` from the analysis lake (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request) -> Outcome {
    match read(lakes.analysis, super::MARKET, &request.symbol)? {
        Some(rows) => from_rows(request, &rows),
        None => Err(Fail::Unavailable(
            "Finnhub recommendation 집계가 없음 (목표가 API 는 무료 부재)".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consensus::ConsensusRow;

    fn row(period: &str, metric: &str, value: f64, observed: &str, at: i64) -> ConsensusRow {
        ConsensusRow {
            instrument_id: "AAPL".into(),
            market: "US".into(),
            kind: Kind::Recommendation,
            period_kind: Some("MONTH".into()),
            period_end: Some(crate::time::parse_date(period).expect("period")),
            metric: metric.into(),
            stat: "COUNT".into(),
            firm: None,
            value: Some(value),
            text: None,
            observed_on: crate::time::parse_date(observed).expect("day"),
            available_at_ns: at,
            source_id: finnhub_recommendation::SOURCE.into(),
            source_revision: format!("provider_cache:recommendation_AAPL_{observed}"),
            currency: None,
            rule_version: "r".into(),
            computed_at_ns: at,
        }
    }

    #[test]
    fn the_newest_read_by_the_cutoff_newest_month_first() {
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let mut rows = Vec::new();
        for metric in COUNTS {
            rows.push(row(
                "2026-09-01",
                metric,
                3.0,
                "2026-10-10",
                1_791_700_000_000_000_000,
            ));
            rows.push(row(
                "2026-10-01",
                metric,
                4.0,
                "2026-10-10",
                1_791_700_000_000_000_000,
            ));
            // a later read, received after the cutoff
            rows.push(row(
                "2026-10-01",
                metric,
                9.0,
                "2026-10-16",
                1_792_200_000_000_000_000,
            ));
        }
        let loaded = from_rows(&request, &rows).expect("consensus");
        let snap = loaded.payload.as_dict().expect("dict");
        assert_eq!(
            snap.get("latest_date").and_then(PyValue::as_str),
            Some("2026-10-01")
        );
        let trends = snap
            .get("recommendations")
            .and_then(PyValue::as_list)
            .expect("list");
        assert_eq!(trends.len(), 2);
        assert_eq!(
            trends[0].as_dict().and_then(|t| t.get("buy")).cloned(),
            Some(PyValue::Int(4))
        );
        assert_eq!(loaded.evidence.health, super::super::Health::Live);
        assert_eq!(
            trends[0]
                .as_dict()
                .and_then(|t| t.get("blank_reason"))
                .cloned(),
            Some(PyValue::Null)
        );
    }

    /// A count Finnhub's answer did not state is null with the month's `blank_reason`, never 0
    /// (G2-T4 LOW 10); the snapshot's note says so.
    #[test]
    fn a_count_not_stated_is_null_with_its_reason() {
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let rows: Vec<_> = ["strong_buy", "buy", "hold"]
            .iter()
            .map(|metric| {
                row(
                    "2026-10-01",
                    metric,
                    4.0,
                    "2026-10-10",
                    1_791_700_000_000_000_000,
                )
            })
            .collect();
        let loaded = from_rows(&request, &rows).expect("consensus");
        let snap = loaded.payload.as_dict().expect("dict");
        let trend = snap
            .get("recommendations")
            .and_then(PyValue::as_list)
            .and_then(|t| t[0].as_dict())
            .expect("a month");
        assert_eq!(trend.get("sell").cloned(), Some(PyValue::Null));
        assert_eq!(trend.get("strong_sell").cloned(), Some(PyValue::Null));
        assert_eq!(trend.get("hold").cloned(), Some(PyValue::Int(4)));
        assert_eq!(
            trend.get("blank_reason").and_then(PyValue::as_str),
            Some(absent_reason(&["sell", "strong_sell"]).as_str())
        );
        let notes = loaded.evidence.blank_reason.clone().unwrap_or_default();
        assert!(notes.contains("0 으로 채우지 않고"), "{notes}");
    }
}
