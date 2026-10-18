//! `identity` — the company's name, sector, board, corp code, market cap and OpenDART company
//! profile, from the stage-1 reference rows (`instrument_reference.v1` KR: name and sector by the
//! stage-1 source order — `kis_sector_master` → `kis_value_master` → `krx_openapi_daily`, the corp
//! code `opendart_corp_code`, the cap `krx_openapi_daily` (else `kis_value_master`), the fiscal
//! month `kis_value_master`) and the OpenDART `company.json` the provider cache keeps
//! (`source=dart`, `company_<corp>`: `{"cache_date", "corp_code", "payload"}`) instead of the
//! profile call, the KIS sector file and the KIS daily-chart cap of every analysis
//! (`identity_loader`, KRP:571-628; `build_dart_identity_load`, DAL:84-117).
//!
//! * Rows known by the cutoff (`available_at`, else the receipt, ≤ cutoff; as-of ≤ the cutoff's
//!   Seoul day); the profile only when its cache row was written by the cutoff.
//! * STALE when the sector row's as-of is not the cutoff's Seoul day (the Python's "KIS sector
//!   taxonomy asof ≠ analysis day").
//! * A class share's profile is its issuer's (the filer's): the issuer facts are the company's,
//!   the name stays the share's own.
//! * Neither a reference row nor a profile → the symbol-only identity, UNSUPPORTED.

use crate::compute::resolve_identity;
use crate::py_compat::{PyDict, PyValue};
use crate::staging::ReferenceRow;
use crate::time::date_label;

use super::issuer::Filer;
use super::{Batch, Evidence, Request, kst_day, revision};

/// The evidence source of the reference rows.
pub const REFERENCE_SOURCE: &str = "lake_instrument_reference(kis_sector_master+kis_value_master+krx_openapi_daily+opendart_corp_code)";
/// The evidence source of the profile.
pub const PROFILE_SOURCE: &str = "provider_cache_dart_company";

/// A code's identity as the reference rows state it at a cutoff ([`resolve`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// The name (stripped).
    pub name: Option<String>,
    /// The KIS sector (중분류 name).
    pub sector: Option<String>,
    /// Its code.
    pub sector_code: Option<String>,
    /// `KOSPI` · `KOSDAQ` · …
    pub board: Option<String>,
    /// The OpenDART corp code.
    pub issuer_code: Option<String>,
    /// The fiscal year's last month.
    pub fiscal_month: Option<i32>,
    /// The market cap, KRW, its source and as-of (`Date32`).
    pub market_cap: Option<(f64, String, i32)>,
    /// The sector row's as-of (`Date32`).
    pub sector_as_of: Option<i32>,
    /// The rows used: `(source, as-of, source_revision, revision)`.
    pub used: Vec<(String, i32, String, u32)>,
}

/// `code`'s identity among the KR reference rows `rows` as known at `cutoff_ns` (module doc).
pub fn resolve(rows: &[ReferenceRow], code: &str, cutoff_ns: i64) -> Resolved {
    let day = crate::time::session_date(chrono_tz::Asia::Seoul, cutoff_ns)
        .map_or(i32::MIN, crate::time::date32);
    let mine: Vec<&ReferenceRow> = rows
        .iter()
        .filter(|r| {
            r.instrument_id == code
                && r.as_of_date <= day
                && r.available_at_ns.unwrap_or(r.ingested_at_ns) <= cutoff_ns
        })
        .collect();
    let id = resolve_identity(super::MARKET, &mine);
    let strip = |v: &Option<String>| {
        v.as_deref()
            .map(crate::py_compat::py_strip)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    // The newest row of each source the identity used (its own rule: newest as-of, then revision).
    let mut used: Vec<(String, i32, String, u32)> = Vec::new();
    for source in &id.sources {
        if let Some(row) = mine
            .iter()
            .filter(|r| &r.source_id == source)
            .max_by_key(|r| (r.as_of_date, r.revision))
        {
            used.push((
                source.clone(),
                row.as_of_date,
                row.source_revision.clone(),
                row.revision,
            ));
        }
    }
    let sector_as_of = mine
        .iter()
        .filter(|r| r.source_id == "kis_sector_master")
        .map(|r| r.as_of_date)
        .max();
    if let Some((_, source, as_of)) = &id.market_cap_ref
        && !used.iter().any(|(s, ..)| s == source)
        && let Some(row) = mine
            .iter()
            .filter(|r| &r.source_id == source && r.as_of_date == *as_of)
            .max_by_key(|r| r.revision)
    {
        used.push((
            source.clone(),
            row.as_of_date,
            row.source_revision.clone(),
            row.revision,
        ));
    }
    Resolved {
        name: strip(&id.name),
        sector: strip(&id.sector),
        sector_code: strip(&id.sector_code),
        board: strip(&id.board).map(|b| b.to_uppercase()),
        issuer_code: strip(&id.issuer_code),
        fiscal_month: id.fiscal_month,
        market_cap: id
            .market_cap_ref
            .filter(|(cap, _, _)| cap.is_finite() && *cap > 0.0),
        sector_as_of,
        used,
    }
}

/// The OpenDART profile fields the document states (`parse_company_profile`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    /// `stock_name`.
    pub stock_name: Option<String>,
    /// `ceo_nm`.
    pub ceo_name: Option<String>,
    /// `corp_cls` (Y · K · N · E).
    pub corp_class: Option<String>,
    /// `adres`.
    pub address: Option<String>,
    /// `hm_url`, `https://` added when bare (`_url`).
    pub homepage_url: Option<String>,
    /// `ir_url`, the same.
    pub ir_url: Option<String>,
    /// `induty_code` (KSIC).
    pub industry_code: Option<String>,
    /// `est_dt` as `YYYY-MM-DD`.
    pub established_date: Option<String>,
    /// `acc_mt` (1–12).
    pub fiscal_month: Option<i32>,
    /// The cache row's record digest.
    pub record_sha256: String,
}

fn text(value: &serde_json::Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn url(value: &serde_json::Value) -> Option<String> {
    let t = text(value)?;
    Some(if t.starts_with("https://") || t.starts_with("http://") {
        t
    } else {
        format!("https://{t}")
    })
}

/// The profile of a cached `company.json` record; `None` when the answer is not a status-`000`
/// profile with a known `corp_cls` (the Python parser's refusal).
pub fn profile(record: &str, record_sha256: &str) -> Option<Profile> {
    let doc: serde_json::Value = serde_json::from_str(record).ok()?;
    let payload = &doc["payload"];
    if payload["status"].as_str() != Some("000") {
        return None;
    }
    let corp_class =
        text(&payload["corp_cls"]).filter(|c| matches!(c.as_str(), "Y" | "K" | "N" | "E"))?;
    let established_date = text(&payload["est_dt"]).and_then(|d| {
        chrono::NaiveDate::parse_from_str(&d, "%Y%m%d")
            .ok()
            .map(|d| d.format("%Y-%m-%d").to_string())
    });
    Some(Profile {
        stock_name: text(&payload["stock_name"]),
        ceo_name: text(&payload["ceo_nm"]),
        corp_class: Some(corp_class),
        address: text(&payload["adres"]),
        homepage_url: url(&payload["hm_url"]),
        ir_url: url(&payload["ir_url"]),
        industry_code: text(&payload["induty_code"]),
        established_date,
        fiscal_month: text(&payload["acc_mt"])
            .and_then(|m| m.parse::<i32>().ok())
            .filter(|m| (1..=12).contains(m)),
        record_sha256: record_sha256.to_string(),
    })
}

/// `CompanyIdentity.to_dict()` with only the symbol, the market and `name`.
pub fn fallback(request: &Request) -> PyValue {
    payload(
        request,
        &request.fallback_name,
        None,
        &Resolved::default(),
        None,
    )
}

/// `CompanyIdentity.to_dict()` of the KR fields.
pub fn payload(
    request: &Request,
    name: &str,
    corp_code: Option<&str>,
    id: &Resolved,
    profile: Option<&Profile>,
) -> PyValue {
    let s = |v: Option<&str>| v.map_or(PyValue::Null, PyValue::from);
    let p =
        |f: fn(&Profile) -> Option<&str>| profile.and_then(f).map_or(PyValue::Null, PyValue::from);
    let mut d = PyDict::new();
    d.set("symbol", request.symbol.as_str());
    d.set("market", super::MARKET);
    d.set("name", name);
    d.set("corp_code", s(corp_code));
    d.set("sector", s(id.sector.as_deref()));
    d.set("industry", PyValue::Null);
    d.set(
        "market_cap_krw",
        id.market_cap
            .as_ref()
            .map_or(PyValue::Null, |(c, _, _)| PyValue::Float(*c)),
    );
    d.set("market_cap_usd", PyValue::Null);
    d.set("industry_code", p(|p| p.industry_code.as_deref()));
    d.set("ceo_name", p(|p| p.ceo_name.as_deref()));
    d.set("corp_class", p(|p| p.corp_class.as_deref()));
    d.set("address", p(|p| p.address.as_deref()));
    d.set("established_date", p(|p| p.established_date.as_deref()));
    d.set(
        "fiscal_month",
        profile
            .and_then(|p| p.fiscal_month)
            .or(id.fiscal_month)
            .map_or(PyValue::Null, |m| PyValue::Int(i64::from(m))),
    );
    d.set("homepage_url", p(|p| p.homepage_url.as_deref()));
    d.set("ir_url", p(|p| p.ir_url.as_deref()));
    PyValue::Dict(d)
}

/// The identity section's outcome and what later sections read of it.
#[derive(Clone, Debug)]
pub struct Identified {
    /// Its evidence.
    pub evidence: Evidence,
    /// `CompanyIdentity.to_dict()`.
    pub payload: PyValue,
    /// The reference identity.
    pub resolved: Resolved,
    /// The market cap's revision (`kr_market_cap_<sha>`), when there is a cap.
    pub cap_revision: Option<String>,
}

/// The identity section of `request` (module doc).
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    batch: &Batch,
    filer: &Filer,
) -> Identified {
    let failed = |fail: super::Fail| Identified {
        evidence: fail.evidence("identity", REFERENCE_SOURCE),
        payload: fallback(request),
        resolved: Resolved::default(),
        cap_revision: None,
    };
    if let Err(fail) = &batch.references {
        return failed(fail.clone());
    }
    let id = resolve(
        batch.reference_rows(&request.symbol),
        &request.symbol,
        request.cutoff_ns,
    );
    let key = format!("company_{}", filer.corp_code);
    let cached = crate::provider_cache::get(lakes.analysis, "dart", std::slice::from_ref(&key));
    let mut notes: Vec<String> = Vec::new();
    let profile = match &cached {
        Ok(found) => match found.get(&key) {
            Some(row) if row.written_at_ns <= request.cutoff_ns => {
                let parsed = profile(&row.record, &row.record_sha256);
                if parsed.is_none() {
                    notes.push(format!(
                        "OpenDART 회사 개황({key}) 응답이 정상 개황이 아님(status·corp_cls)"
                    ));
                }
                parsed
            }
            Some(_) => {
                notes.push(format!(
                    "OpenDART 회사 개황({key})이 컷오프 뒤에 기록됨 — 이 시점 문서에 쓰지 않음"
                ));
                None
            }
            None => {
                notes.push(format!(
                    "OpenDART 회사 개황 미수집(provider_cache dart {key} 없음)"
                ));
                None
            }
        },
        Err(_) => {
            notes.push("OpenDART 회사 개황 캐시를 읽지 못함(LakeReadError)".to_string());
            None
        }
    };
    from_parts(request, filer, id, profile, notes)
}

/// The identity section of `request` from the reference identity `id`, the profile (when
/// readable at the cutoff) and the notes on why it is not (module doc) — no I/O.
pub fn from_parts(
    request: &Request,
    filer: &Filer,
    id: Resolved,
    profile: Option<Profile>,
    mut notes: Vec<String>,
) -> Identified {
    if id.used.is_empty() && profile.is_none() {
        return Identified {
            evidence: Evidence::unsupported(
                "identity",
                &format!(
                    "국장 참조 행(instrument_reference.v1)에 {} 이 없고 {} — 심볼과 요청 이름만으로 신원을 구성합니다.",
                    request.symbol,
                    notes.join(" · ")
                ),
            ),
            payload: fallback(request),
            resolved: id,
            cap_revision: None,
        };
    }
    if let Some(issuer) = &filer.issuer_of {
        notes.push(format!(
            "회사 개황·고유번호 = 발행사 보통주 {issuer} 의 것(우선주)"
        ));
    }
    let mut members: Vec<String> = Vec::new();
    let mut sources: Vec<&str> = Vec::new();
    if let Some(p) = &profile {
        members.push(revision(
            "dart_company_",
            &format!("{}|{}", filer.corp_code, p.record_sha256),
        ));
        sources.push(PROFILE_SOURCE);
    }
    for (source, as_of, source_revision, rev) in &id.used {
        members.push(revision(
            "kr_reference_",
            &format!(
                "{}|{source}|{}|{source_revision}|{rev}",
                request.symbol,
                date_label(*as_of)
            ),
        ));
    }
    if !id.used.is_empty() {
        sources.push(REFERENCE_SOURCE);
    }
    let cap_revision = id.market_cap.as_ref().map(|(cap, source, as_of)| {
        revision(
            "kr_market_cap_",
            &format!(
                "{}|{source}|{}|{}",
                request.symbol,
                date_label(*as_of),
                PyValue::Float(*cap).py_str()
            ),
        )
    });
    members.extend(cap_revision.clone());
    let rev = revision("identity_manifest_", &members.join("\u{1f}"));
    let today = kst_day(request);
    let stale = id.sector_as_of.is_some_and(|d| d != today);
    if let Some(as_of) = id.sector_as_of.filter(|_| stale) {
        notes.insert(
            0,
            format!(
                "KIS sector taxonomy asof={}",
                date_label(as_of).replace('-', "")
            ),
        );
    }
    if id.sector.is_none() {
        notes.push("업종(kis_sector_master) 행 없음".to_string());
    }
    let name = profile
        .as_ref()
        .filter(|_| filer.issuer_of.is_none())
        .and_then(|p| p.stock_name.clone())
        .or_else(|| id.name.clone())
        .unwrap_or_else(|| request.fallback_name.clone());
    let evidence = Evidence::usable(
        "identity",
        &sources.join("+"),
        rev,
        members,
        &request.pit_cutoff,
        stale,
        Some(1.0),
        (!notes.is_empty()).then(|| notes.join("; ")),
    );
    Identified {
        evidence,
        payload: payload(
            request,
            &name,
            Some(filer.corp_code.as_str()),
            &id,
            profile.as_ref(),
        ),
        resolved: id,
        cap_revision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_profile_reads_as_the_python_parser_reads_it() {
        let record =
            serde_json::json!({"cache_date": "20261015", "corp_code": "00126380", "payload": {
            "status": "000", "stock_name": "삼성전자", "corp_cls": "Y", "ceo_nm": " 전영현 ",
            "adres": "경기도 수원시", "hm_url": "www.samsung.com/sec", "ir_url": "",
            "induty_code": "264", "est_dt": "19690113", "acc_mt": "12"}})
            .to_string();
        let p = profile(&record, "sha").expect("profile");
        assert_eq!(
            p.homepage_url.as_deref(),
            Some("https://www.samsung.com/sec")
        );
        assert_eq!(p.ir_url, None);
        assert_eq!(p.ceo_name.as_deref(), Some("전영현"));
        assert_eq!(p.established_date.as_deref(), Some("1969-01-13"));
        assert_eq!(p.fiscal_month, Some(12));
        let bad = serde_json::json!({"payload": {"status": "013"}}).to_string();
        assert!(profile(&bad, "sha").is_none());
    }
}
