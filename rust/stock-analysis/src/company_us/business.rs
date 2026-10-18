//! `business_facts` (section `business`) — the 10-K Item 1 excerpts `stock-filings sec-10k` cuts
//! and keeps (`tenk_<cik>_<accession>` → `business`, [`crate::business_us`]), else the Finnhub
//! profile `stock-filings finnhub-pass` keeps (`profile_<ticker>_<YYYYMMDD>`), instead of the 10-K
//! document and the `/stock/profile2` call of every analysis (`business_loader`, PUB:1200-1228).
//!
//! * The 10-K: of the filer's kept 10-Ks (its ask's `kept` list, else its latest accession —
//!   `tenkcik_<cik>`), the newest accepted by the cutoff that has Item 1 excerpts. The Python took
//!   the newest 10-K or 10-K/A and fell back to the profile when that one (a Part III 10-K/A) had
//!   no Item 1; this takes the newest that has one. STALE when it was accepted more than
//!   [`STALE_DAYS`] before the cutoff (a 10-K is yearly: a newer one should be kept).
//! * The facts, their revisions (`sec_business_` + sha256 of `accession|index|excerpt`[:24]) and the
//!   evidence are `build_sec_business_facts`' and the loader's.
//! * The profile (`build_finnhub_business_load`): the newest read by the cutoff of the
//!   [`PROFILE_DAYS`] before it, its industry, exchange, country, IPO day and site in one fact.

use std::collections::HashMap;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::provider_cache;
use crate::py_compat::{PyDict, PyValue, isoformat_utc, py_strip};
use crate::time::date_label;

use super::news::digest;
use super::{Evidence, Fail, Loaded, Outcome, Request};

/// The 10-K evidence source.
pub const SOURCE: &str = "sec_10k_item1";
/// The profile evidence source.
pub const PROFILE_SOURCE: &str = "finnhub_company_profile";
/// A 10-K accepted this many days before the cutoff or more is STALE.
pub const STALE_DAYS: i64 = 400;
/// Days back a profile read is looked for (the pass reads every 30).
pub const PROFILE_DAYS: i32 = 45;
const NS_PER_DAY: i64 = 86_400 * 1_000_000_000;
const NOTE: &str = "SEC 10-K Item 1 원문 발췌 — 자동 요약·번역 없음";
const PROFILE_NOTE: &str = "Finnhub 프로필 메타 요약 · 10-K Item 1 사업 본문은 SEC(SU-3b) 예정";
const NONE: &str = "PIT-valid SEC 10-K Item 1을 찾지 못했고 Finnhub 프로필 폴백도 없음.";

/// `acceptanceDateTime` (`2025-10-31T06:01:26.000Z`) as UTC ns.
fn accepted_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .and_then(|t| t.timestamp_nanos_opt())
}

/// `AnalysisFact.to_dict()`.
fn fact(
    text: &str,
    revision: &str,
    accession: Option<&str>,
    form: Option<&str>,
    filed_at: Option<&str>,
    url: Option<&str>,
) -> PyValue {
    let mut d = PyDict::new();
    d.set("text", text);
    d.set("source_revision", revision);
    for (name, value) in [
        ("accession_number", accession),
        ("form_type", form),
        ("filed_at", filed_at),
        ("source_url", url),
    ] {
        if let Some(value) = value {
            d.set(name, value);
        }
    }
    PyValue::Dict(d)
}

/// The business section of a kept 10-K `record` (`tenk_…`) of `cik` (module doc); `None` when it
/// has no Item 1 excerpts.
pub fn from_tenk(request: &Request, cik: i64, record: &Value) -> Option<Loaded> {
    let excerpts: Vec<&str> = record["business"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if excerpts.is_empty() {
        return None;
    }
    let accession = record["accession"].as_str()?;
    let form = record["form"].as_str().unwrap_or("10-K");
    let accepted_ns = record["accepted"].as_str().and_then(accepted_ns)?;
    let filed_at = isoformat_utc(accepted_ns);
    let document = record["primary_document"].as_str().unwrap_or_default();
    let url = format!(
        "https://www.sec.gov/Archives/edgar/data/{cik}/{}/{}",
        accession.replace('-', ""),
        document.rsplit('/').next().unwrap_or(document)
    );
    let mut facts = Vec::new();
    let mut members = Vec::new();
    for (i, excerpt) in excerpts.iter().enumerate() {
        let index = i + 1;
        let revision = format!(
            "sec_business_{}",
            &hex::encode(Sha256::digest(
                format!("{accession}|{index}|{excerpt}").as_bytes()
            ))[..24]
        );
        facts.push(fact(
            &format!("SEC 10-K Item 1 원문 발췌 {index}: {excerpt}"),
            &revision,
            Some(accession),
            Some(form),
            Some(&filed_at),
            Some(&url),
        ));
        members.push(revision);
    }
    let manifest = format!(
        "sec_business_manifest_{}",
        &hex::encode(Sha256::digest(
            format!("{}|{}", request.symbol, members.join("|")).as_bytes()
        ))[..24]
    );
    let age_days = (request.cutoff_ns - accepted_ns) / NS_PER_DAY;
    let stale = age_days >= STALE_DAYS;
    let note = if stale {
        format!(
            "{NOTE} · 최신 보관 10-K 접수 {} ({age_days}일 전)",
            &filed_at[..10]
        )
    } else {
        NOTE.to_string()
    };
    Some(Loaded {
        evidence: Evidence::usable(
            "business",
            SOURCE,
            manifest,
            members,
            &request.pit_cutoff,
            stale,
            Some(1.0),
            Some(note),
        ),
        payload: PyValue::List(facts),
    })
}

/// Python `str(x or "").strip()` of a JSON field.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => py_strip(s).to_string(),
        Value::Null | Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        other => other.to_string(),
    }
}

/// `build_finnhub_business_load` of a profile `payload` (module doc).
pub fn from_profile(request: &Request, payload: &Value) -> Outcome {
    let name = text_of(&payload["name"]);
    if name.is_empty() {
        return Err(Fail::Unavailable(NONE.to_string()));
    }
    let mut bits = Vec::new();
    for (field, label) in [
        ("finnhubIndustry", "산업 "),
        ("exchange", "거래소 "),
        ("country", "국가 "),
        ("ipo", "상장 "),
        ("weburl", ""),
    ] {
        let value = text_of(&payload[field]);
        if !value.is_empty() {
            bits.push(format!("{label}{value}"));
        }
    }
    if bits.is_empty() {
        return Err(Fail::Unavailable(
            "Finnhub 회사 프로필에 사업 메타가 없음".to_string(),
        ));
    }
    let text = format!("{name} — {}", bits.join(" · "));
    let revision = format!(
        "finnhub_profile_{}",
        digest(&[request.symbol.as_str(), text.as_str()])
    );
    Ok(Loaded {
        evidence: Evidence::usable(
            "business",
            PROFILE_SOURCE,
            revision.clone(),
            vec![revision.clone()],
            &request.pit_cutoff,
            false,
            Some(1.0),
            Some(PROFILE_NOTE.to_string()),
        ),
        payload: PyValue::List(vec![fact(&text, &revision, None, None, None, None)]),
    })
}

/// The filer's kept 10-K records accepted by the cutoff, newest first.
fn tenk_records(
    analysis: &std::path::Path,
    request: &Request,
    cik: i64,
) -> crate::error::Result<Vec<Value>> {
    let asked_key = crate::customers_us::asked_key(cik);
    let asked = provider_cache::get(analysis, "sec", std::slice::from_ref(&asked_key))?;
    let Some(asked) = asked
        .get(&asked_key)
        .and_then(|row| serde_json::from_str::<Value>(&row.record).ok())
    else {
        return Ok(Vec::new());
    };
    // The kept list, else the latest accession the ask names.
    let mut listed: Vec<(String, i64)> = asked["kept"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(std::iter::once(&asked))
        .filter_map(|item| {
            Some((
                item["accession"].as_str()?.to_string(),
                item["accepted"].as_str().and_then(accepted_ns)?,
            ))
        })
        .filter(|(_, at)| *at <= request.cutoff_ns)
        .collect();
    listed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    listed.dedup_by(|a, b| a.0 == b.0);
    let keys: Vec<String> = listed
        .iter()
        .map(|(accession, _)| format!("tenk_{cik}_{accession}"))
        .collect();
    let rows = provider_cache::get(analysis, "sec", &keys)?;
    Ok(keys
        .iter()
        .filter_map(|key| rows.get(key))
        .filter_map(|row| serde_json::from_str::<Value>(&row.record).ok())
        .collect())
}

/// The newest profile read of the ticker by the cutoff (module doc).
fn profile(analysis: &std::path::Path, request: &Request) -> crate::error::Result<Option<Value>> {
    let today = request.et_day();
    let keys: Vec<String> = (0..=PROFILE_DAYS)
        .map(|back| {
            format!(
                "profile_{}_{}",
                request.symbol,
                date_label(today - back).replace('-', "")
            )
        })
        .filter(|key| {
            key.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
        .collect();
    if keys.is_empty() {
        return Ok(None);
    }
    let rows: HashMap<String, provider_cache::CacheRow> =
        provider_cache::get(analysis, "finnhub", &keys)?;
    Ok(keys
        .iter()
        .filter_map(|key| rows.get(key))
        .find(|row| row.written_at_ns <= request.cutoff_ns)
        .and_then(|row| serde_json::from_str::<Value>(&row.record).ok())
        .map(|record| record["payload"].clone()))
}

/// The business section of `request` (module doc); `cik` from the reference (`None` = no filer).
pub fn load(lakes: super::Lakes<'_>, request: &Request, cik: Option<i64>) -> Outcome {
    if let Some(cik) = cik {
        for record in tenk_records(lakes.analysis, request, cik)? {
            if let Some(loaded) = from_tenk(request, cik, &record) {
                return Ok(loaded);
            }
        }
    }
    match profile(lakes.analysis, request)? {
        Some(payload) => from_profile(request, &payload),
        None => Err(Fail::Unavailable(NONE.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_item_1_facts_and_the_profile_fallback() {
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let record = json!({"cik": 320193, "accession": "0000320193-25-000079", "form": "10-K",
            "accepted": "2025-10-31T06:01:26.000Z", "primary_document": "aapl-20250927.htm",
            "business": ["The Company designs smartphones.", "It sells them worldwide."]});
        let loaded = from_tenk(&request, 320_193, &record).expect("item 1");
        let facts = loaded.payload.as_list().expect("list");
        assert_eq!(facts.len(), 2);
        let first = facts[0].as_dict().expect("dict");
        assert_eq!(
            first.get("text").and_then(PyValue::as_str),
            Some("SEC 10-K Item 1 원문 발췌 1: The Company designs smartphones.")
        );
        assert_eq!(
            first.get("filed_at").and_then(PyValue::as_str),
            Some("2025-10-31T06:01:26+00:00")
        );
        assert_eq!(
            first.get("source_url").and_then(PyValue::as_str),
            Some(
                "https://www.sec.gov/Archives/edgar/data/320193/000032019325000079/aapl-20250927.htm"
            )
        );
        assert_eq!(loaded.evidence.health, super::super::Health::Live);
        let profile = from_profile(
            &request,
            &json!({"name": "Apple Inc", "finnhubIndustry": "Technology", "exchange": "NASDAQ NMS",
                    "country": "US", "ipo": "1980-12-12", "weburl": "https://www.apple.com/"}),
        )
        .expect("profile");
        let text = profile.payload.as_list().expect("list")[0]
            .as_dict()
            .and_then(|d| d.get("text"))
            .and_then(PyValue::as_str)
            .map(str::to_string);
        assert_eq!(
            text.as_deref(),
            Some(
                "Apple Inc — 산업 Technology · 거래소 NASDAQ NMS · 국가 US · 상장 1980-12-12 · https://www.apple.com/"
            )
        );
        assert!(from_profile(&request, &json!({})).is_err());
    }
}
