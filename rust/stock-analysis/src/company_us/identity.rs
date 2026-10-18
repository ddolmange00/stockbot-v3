//! `identity` — the company's name, sector, industry, market cap and listing exchange, from the
//! stage-1 reference rows (`instrument_reference.v1`: the listing master's and the US sector and cap
//! sources' rows — [`source`], following `crate::compute`'s switch constants, T4.12; before the
//! switch the NASDAQ symbol directory and screener the Python producer read from its disk caches —
//! `identity_loader`, PUB:406-447).
//!
//! * The rows known by the cutoff (`available_at`, else the receipt, ≤ cutoff; the as-of day ≤ the
//!   cutoff's New York day), resolved per column by the stage-1 source order
//!   ([`crate::compute::resolve_identity`]).
//! * STALE when the newest reference as-of is not the cutoff's New York day (the Python's "profile
//!   cache date ≠ analysis day").
//! * No name, sector or cap → the symbol-only identity and an UNSUPPORTED section, as the Python.

use crate::compute::{read_references, reference_months, resolve_identity};
use crate::py_compat::{PyDict, PyValue};
use crate::staging::ReferenceRow;
use crate::time::date_label;

use super::{Evidence, Request, revision};

/// The evidence source: the reference rows it reads — the listing master's and the US sector and
/// cap sources' ([`crate::compute::US_MASTER_SOURCES`], [`crate::compute::US_SECTOR_SOURCES`],
/// [`crate::compute::US_CAP_SOURCE`]; T4.12).
pub fn source() -> &'static str {
    if crate::compute::us_reference_is_screener() {
        "lake_instrument_reference(nasdaq_symbol_directory+nasdaq_screener)"
    } else {
        "lake_instrument_reference(kis_overseas_master+sec_sic_sector+sec_shares_kis_close)"
    }
}

/// `CompanyIdentity.to_dict()` with only the symbol, the market and `name`.
pub fn fallback(request: &Request) -> PyValue {
    payload(request, &request.fallback_name, None, None, None, None)
}

/// `CompanyIdentity.to_dict()` of the US fields the producer fills.
pub fn payload(
    request: &Request,
    name: &str,
    sector: Option<&str>,
    industry: Option<&str>,
    cap: Option<f64>,
    exchange: Option<&str>,
) -> PyValue {
    let text = |v: Option<&str>| v.map_or(PyValue::Null, PyValue::from);
    let mut d = PyDict::new();
    d.set("symbol", request.symbol.as_str());
    d.set("market", super::MARKET);
    d.set("name", name);
    d.set("corp_code", PyValue::Null);
    d.set("sector", text(sector));
    d.set("industry", text(industry));
    d.set("market_cap_krw", PyValue::Null);
    d.set("market_cap_usd", cap.map_or(PyValue::Null, PyValue::Float));
    d.set("industry_code", PyValue::Null);
    d.set("ceo_name", PyValue::Null);
    d.set("corp_class", text(exchange));
    d.set("address", PyValue::Null);
    d.set("established_date", PyValue::Null);
    d.set("fiscal_month", PyValue::Null);
    d.set("homepage_url", PyValue::Null);
    d.set("ir_url", PyValue::Null);
    PyValue::Dict(d)
}

/// A ticker's identity as the document states it ([`resolve`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// The company name (stripped; `None` when no reference row states one).
    pub name: Option<String>,
    /// The sector.
    pub sector: Option<String>,
    /// The industry.
    pub industry: Option<String>,
    /// The listing exchange (the reference `board`).
    pub exchange: Option<String>,
    /// The market cap, USD, finite and positive.
    pub market_cap_usd: Option<f64>,
    /// The newest reference as-of among the rows used (`Date32`).
    pub newest_as_of: Option<i32>,
}

/// The rows to read for a cutoff whose New York day is `day` (`Date32`):
/// [`read_references`]`(analysis_lake, "US", &reference_rows_months(day))`, read once for a batch.
pub fn reference_rows_months(day: i32) -> Vec<String> {
    reference_months(day, day)
}

/// `ticker`'s identity among the US reference rows `rows` as known at `cutoff_ns` — the one rule
/// the document and the collectors share (84's `official_records`, 2026-10-15): the rows of the
/// ticker with an as-of day ≤ the cutoff's New York day and an availability (else the receipt)
/// ≤ the cutoff, each column by the stage-1 source order (each source's newest as-of, then its
/// highest revision — [`resolve_identity`]), stripped, empty = `None`.
pub fn resolve(rows: &[ReferenceRow], ticker: &str, cutoff_ns: i64) -> Resolved {
    let day = crate::time::session_date(chrono_tz::America::New_York, cutoff_ns)
        .map_or(i32::MIN, crate::time::date32);
    let ticker = crate::py_compat::py_strip(ticker).to_uppercase();
    let mine: Vec<&ReferenceRow> = rows
        .iter()
        .filter(|r| {
            r.instrument_id == ticker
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
    Resolved {
        name: strip(&id.name),
        sector: strip(&id.sector),
        industry: strip(&id.industry),
        exchange: strip(&id.board),
        market_cap_usd: id
            .market_cap_ref
            .as_ref()
            .map(|(cap, _, _)| *cap)
            .filter(|cap| cap.is_finite() && *cap > 0.0),
        newest_as_of: id.newest_as_of,
    }
}

/// The identity section of `request` (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request) -> (Evidence, PyValue) {
    let day = request.et_day();
    let rows = match read_references(lakes.analysis, super::MARKET, &reference_rows_months(day)) {
        Ok(rows) => rows,
        Err(error) => {
            let fail: super::Fail = error.into();
            return (fail.evidence("identity", source()), fallback(request));
        }
    };
    let id = resolve(&rows, &request.symbol, request.cutoff_ns);
    let name = id.name.clone().unwrap_or_default();
    let (sector, industry, exchange, cap) =
        (id.sector, id.industry, id.exchange, id.market_cap_usd);
    if name.is_empty() && sector.is_none() && cap.is_none() {
        return (
            Evidence::unsupported(
                "identity",
                if crate::compute::us_reference_is_screener() {
                    "미장 참조 행(instrument_reference.v1 — NASDAQ 디렉터리·스크리너)에 이 종목이 없음 — \
                     심볼과 요청 이름만으로 신원을 구성합니다."
                } else {
                    "미장 참조 행(instrument_reference.v1 — KIS 해외 마스터·SEC SIC·SEC 주식 수 × KIS 종가)에 \
                     이 종목이 없음 — 심볼과 요청 이름만으로 신원을 구성합니다."
                },
            ),
            fallback(request),
        );
    }
    let profile_asof = id
        .newest_as_of
        .map(|d| date_label(d).replace('-', ""))
        .unwrap_or_default();
    let cap_text = cap.map(|c| PyValue::Float(c).py_str()).unwrap_or_default();
    let rev = revision(
        "us_profile_",
        &format!(
            "{}|{name}|{}|{}|{}|{cap_text}|{profile_asof}",
            request.symbol,
            exchange.as_deref().unwrap_or_default(),
            sector.as_deref().unwrap_or_default(),
            industry.as_deref().unwrap_or_default(),
        ),
    );
    let today = date_label(day).replace('-', "");
    let stale = !profile_asof.is_empty() && profile_asof != today;
    let evidence = Evidence::usable(
        "identity",
        source(),
        rev.clone(),
        vec![rev],
        &request.pit_cutoff,
        stale,
        Some(1.0),
        stale.then(|| format!("미장 프로필 기준일 {profile_asof} (분석일 {today})")),
    );
    let name = if name.is_empty() {
        request.fallback_name.clone()
    } else {
        name
    };
    (
        evidence,
        payload(
            request,
            &name,
            sector.as_deref(),
            industry.as_deref(),
            cap,
            exchange.as_deref(),
        ),
    )
}
