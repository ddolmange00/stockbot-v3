//! `identity` — the company's name, sector, industry, market cap and listing exchange, from the
//! stage-1 reference rows (`instrument_reference.v1`: the NASDAQ symbol directory and screener the
//! Python producer read from its disk caches — `identity_loader`, PUB:406-447).
//!
//! * The rows known by the cutoff (`available_at`, else the receipt, ≤ cutoff; the as-of day ≤ the
//!   cutoff's New York day), resolved per column by the stage-1 source order
//!   ([`crate::compute::resolve_identity`]).
//! * STALE when the newest reference as-of is not the cutoff's New York day (the Python's "profile
//!   cache date ≠ analysis day").
//! * No name, sector or cap → the symbol-only identity and an UNSUPPORTED section, as the Python.

use crate::compute::{read_references, reference_months, resolve_identity};
use crate::py_compat::{PyDict, PyValue};
use crate::time::date_label;

use super::{Evidence, Request, revision};

/// The evidence source.
pub const SOURCE: &str = "lake_instrument_reference(nasdaq_symbol_directory+nasdaq_screener)";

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

/// The identity section of `request` (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request) -> (Evidence, PyValue) {
    let day = request.et_day();
    let rows = match read_references(lakes.analysis, super::MARKET, &reference_months(day, day)) {
        Ok(rows) => rows,
        Err(error) => {
            let fail: super::Fail = error.into();
            return (fail.evidence("identity", SOURCE), fallback(request));
        }
    };
    let mine: Vec<_> = rows
        .iter()
        .filter(|r| {
            r.instrument_id == request.symbol
                && r.as_of_date <= day
                && r.available_at_ns.unwrap_or(r.ingested_at_ns) <= request.cutoff_ns
        })
        .collect();
    let id = resolve_identity(super::MARKET, &mine);
    let strip = |v: &Option<String>| {
        v.as_deref()
            .map(crate::py_compat::py_strip)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let name = strip(&id.name).unwrap_or_default();
    let sector = strip(&id.sector);
    let industry = strip(&id.industry);
    let exchange = strip(&id.board);
    let cap = id
        .market_cap_ref
        .as_ref()
        .map(|(cap, _, _)| *cap)
        .filter(|cap| cap.is_finite() && *cap > 0.0);
    if name.is_empty() && sector.is_none() && cap.is_none() {
        return (
            Evidence::unsupported(
                "identity",
                "미장 참조 행(instrument_reference.v1 — NASDAQ 디렉터리·스크리너)에 이 종목이 없음 — \
                 심볼과 요청 이름만으로 신원을 구성합니다.",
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
        SOURCE,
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
