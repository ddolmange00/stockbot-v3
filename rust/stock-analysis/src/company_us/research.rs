//! `us_research` — the seven US research components (`us_research_loader`, PUB:1330-1461;
//! `stockbot/analysis/us_research_bundle.py`), in the contract's order, each from the analysis lake:
//!
//! * `fails_to_deliver` — [`crate::sec_ftd::symbol_balances`] (the Python
//!   `SecFtdCacheClient.fetch_component`);
//! * `fund_holdings` — [`crate::nport_models::load_stock_holders_by_ticker`] (the Python
//!   `sec_nport.component_of`);
//! * `sector_official` — [`super::sector_official`] (`us_official_records.v1`);
//! * `capital_quality` — [`super::capital_quality`] (`sec_facts.v1` + the document's periods);
//! * `equity_supply` — [`super::equity_supply`] (`sec_filings.v1` + the filing documents);
//! * `segment_facts` — [`super::segment_facts`] (the filer's latest 10-K / 10-Q primary documents
//!   of `sec_documents.v1`, read through [`crate::sec_documents`]' primary reader);
//! * `earnings_history` — [`super::earnings`] (the caller's).
//!
//! Every component is assembled. A source a component no longer reads under its terms is named
//! in its `stopped_sources` ([`Stopped`]) beside the `blank_reason` sentence that states it.
//!
//! The section is LIVE when one component is usable; its revision = `us_research_` + sha256 of the
//! components' keys, health, revisions, as-ofs and record ids (`build_us_research_snapshot`).

use serde_json::Value;

use crate::nport_models::{Lakes as NportLakes, load_stock_holders_by_ticker};
use crate::py_compat::{PyDict, PyValue, isoformat_utc};
use crate::sec_ftd::symbol_balances;

use super::{Evidence, Fail, Loaded, NOT_ASSEMBLED, Outcome, Request, compact_sorted, revision};

/// The components, in the contract's order.
pub const KEYS: [&str; 7] = [
    "capital_quality",
    "equity_supply",
    "segment_facts",
    "earnings_history",
    "fails_to_deliver",
    "sector_official",
    "fund_holdings",
];

/// The evidence source.
pub const SOURCE: &str = "sec+finnhub+us_official_research_bundle";

/// `(label, source, cadence)` of a component (`us_research_bundle._LABELS`).
pub fn labels(key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "capital_quality" => (
            "자본배분·이익의 질",
            "SEC EDGAR companyfacts",
            "10-Q / 10-K",
        ),
        "equity_supply" => ("희석·주식 공급 파이프라인", "SEC filings", "event-driven"),
        "segment_facts" => ("사업부·지역·제품 공시", "SEC inline XBRL", "10-Q / 10-K"),
        "earnings_history" => (
            "실적 surprise·가격 반응",
            "Finnhub + pinned daily bars",
            "quarterly",
        ),
        "fails_to_deliver" => (
            "인도 실패 잔고",
            "SEC Fails-to-Deliver",
            "semi-monthly publication",
        ),
        "sector_official" => (
            "섹터 공식 데이터",
            "US official sector APIs",
            "source-specific",
        ),
        _ => ("등록펀드 공개 보유", "SEC Form N-PORT", "quarterly bulk"),
    }
}

/// A source a component no longer reads under its terms (`UsResearchStoppedSource`): one entry
/// of the component's `stopped_sources`, the structure of the `"<code>: <text>"` part of its
/// `blank_reason` ([`Stopped::part`] — the sentence keeps the part, the desk reads the entry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    /// `source`: the source's id in its dataset (`us_official_records.v1` `source`).
    pub source: &'static str,
    /// `code`: the cause code.
    pub code: &'static str,
    /// `text`: the sentence after the code.
    pub text: &'static str,
}

impl Stopped {
    /// The `blank_reason` part it states: `"<code>: <text>"`.
    pub fn part(&self) -> String {
        format!("{}: {}", self.code, self.text)
    }

    /// `UsResearchStoppedSource.to_dict()`.
    pub fn to_py(&self) -> PyValue {
        let mut d = PyDict::new();
        d.set("source", self.source);
        d.set("code", self.code);
        d.set("text", self.text);
        PyValue::Dict(d)
    }
}

/// One `UsResearchComponent`.
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    /// `key`.
    pub key: &'static str,
    /// `label`.
    pub label: String,
    /// `source`.
    pub source: String,
    /// `cadence`.
    pub cadence: String,
    /// `health`.
    pub health: &'static str,
    /// `as_of`.
    pub as_of: Option<String>,
    /// `revision`.
    pub revision: Option<String>,
    /// `records` (`UsResearchRecord.to_dict()`).
    pub records: Vec<PyValue>,
    /// Their ids.
    pub record_ids: Vec<String>,
    /// `blank_reason`.
    pub blank_reason: Option<String>,
    /// `coverage`.
    pub coverage: Option<f64>,
    /// `stopped_sources` (written only when there is one).
    pub stopped_sources: Vec<Stopped>,
}

impl Component {
    /// `unavailable_component`: UNSUPPORTED (or BROKEN) with why.
    pub fn unavailable(key: &'static str, reason: &str, broken: bool) -> Component {
        let (label, source, cadence) = labels(key);
        Component {
            key,
            label: label.to_string(),
            source: source.to_string(),
            cadence: cadence.to_string(),
            health: if broken { "BROKEN" } else { "UNSUPPORTED" },
            as_of: None,
            revision: None,
            records: Vec::new(),
            record_ids: Vec::new(),
            blank_reason: Some(reason.to_string()),
            coverage: None,
            stopped_sources: Vec::new(),
        }
    }

    /// LIVE or STALE.
    pub fn usable(&self) -> bool {
        matches!(self.health, "LIVE" | "STALE")
    }

    /// `UsResearchComponent.to_dict()`.
    pub fn to_py(&self) -> PyValue {
        let text = |v: &Option<String>| v.as_deref().map_or(PyValue::Null, PyValue::from);
        let mut d = PyDict::new();
        d.set("key", self.key);
        d.set("label", self.label.as_str());
        d.set("source", self.source.as_str());
        d.set("cadence", self.cadence.as_str());
        d.set("health", self.health);
        d.set("as_of", text(&self.as_of));
        d.set("revision", text(&self.revision));
        d.set("records", PyValue::List(self.records.clone()));
        d.set("blank_reason", text(&self.blank_reason));
        d.set(
            "coverage",
            self.coverage.map_or(PyValue::Null, PyValue::Float),
        );
        if !self.stopped_sources.is_empty() {
            d.set(
                "stopped_sources",
                PyValue::List(self.stopped_sources.iter().map(Stopped::to_py).collect()),
            );
        }
        PyValue::Dict(d)
    }
}

/// `UsResearchMetric.to_dict()`.
pub fn metric(key: &str, label: &str, value: PyValue, unit: Option<&str>) -> PyValue {
    let mut d = PyDict::new();
    d.set("key", key);
    d.set("label", label);
    d.set("value", value);
    if let Some(unit) = unit {
        d.set("unit", unit);
    }
    PyValue::Dict(d)
}

/// `UsResearchRecord.to_dict()` (no XBRL evidence).
pub fn record(
    record_id: &str,
    kind: &str,
    title: &str,
    period: &str,
    source_url: &str,
    metrics: Vec<PyValue>,
    note: Option<&str>,
) -> PyValue {
    let mut d = PyDict::new();
    d.set("record_id", record_id);
    d.set("kind", kind);
    d.set("title", title);
    d.set("period", period);
    d.set("source_url", source_url);
    d.set("metrics", PyValue::List(metrics));
    if let Some(note) = note {
        d.set("note", note);
    }
    PyValue::Dict(d)
}

// ── fails to deliver ────────────────────────────────────────────────────────────────────────

/// The SEC page of the files.
pub const FTD_PAGE: &str = "https://www.sec.gov/data-research/sec-markets-data/fails-deliver-data";
/// Balances a component lists.
pub const FTD_LIMIT: usize = 24;

/// `fails_to_deliver` (module doc).
pub fn fails_to_deliver(lakes: super::Lakes<'_>, request: &Request) -> Component {
    let read = match symbol_balances(
        lakes.analysis,
        &request.symbol,
        request.cutoff_ns,
        365,
        FTD_LIMIT,
    ) {
        Ok(Some(read)) => read,
        Ok(None) => {
            return Component::unavailable(
                "fails_to_deliver",
                "SEC FTD: 이 시점까지 공개된 반월 파일이 lake 에 없음 (sec_ftd_balances.v1 — stock-filings sec-ftd)",
                false,
            );
        }
        Err(_) => {
            return Component::unavailable(
                "fails_to_deliver",
                "fails_to_deliver provider failed (LakeReadError)",
                true,
            );
        }
    };
    let ticker = &request.symbol;
    let mut records = Vec::new();
    let mut ids = Vec::new();
    for row in &read.rows {
        let id = format!("ftd:{ticker}:{}:{}", row.settlement_date, row.cusip);
        let mut metrics = vec![metric(
            "quantity",
            "미결제 수량",
            PyValue::Int(row.quantity),
            Some("shares"),
        )];
        if let Some(price) = row.price {
            let value = price.raw as f64 / 10_f64.powi(i32::from(price.scale));
            metrics.push(metric(
                "price",
                "전일 종가",
                PyValue::Float(value),
                Some("USD"),
            ));
        }
        metrics.push(metric(
            "cusip",
            "CUSIP",
            PyValue::from(row.cusip.as_str()),
            None,
        ));
        records.push(record(
            &id,
            "FTD_BALANCE",
            &format!("{ticker} 미결제 인도 잔고"),
            &row.settlement_date,
            FTD_PAGE,
            metrics,
            Some("SEC/NSCC 일별 누적 잔고이며 신규 실패량·공매도 원인·불법 공매 증거가 아닙니다."),
        ));
        ids.push(id);
    }
    let any = !records.is_empty();
    Component {
        key: "fails_to_deliver",
        label: "인도 실패 잔고".to_string(),
        source: "SEC Fails-to-Deliver".to_string(),
        cadence: "semi-monthly publication / daily balances".to_string(),
        health: "LIVE",
        as_of: Some(isoformat_utc(read.as_of_ns)),
        revision: Some(read.revision),
        records,
        record_ids: ids,
        blank_reason: (!any).then(|| {
            format!(
                "해당 심볼의 최근 FTD 행이 없습니다(최신 반월 {}).",
                read.latest_half
            )
        }),
        coverage: Some(if any { 1.0 } else { 0.0 }),
        stopped_sources: Vec::new(),
    }
}

// ── registered funds (N-PORT) ───────────────────────────────────────────────────────────────

/// The SEC page of the data sets.
pub const NPORT_PAGE: &str =
    "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets";
/// Funds read (the summary counts all).
pub const NPORT_READ_FUNDS: usize = 100;
/// Positions a component lists.
pub const NPORT_LIMIT: usize = 20;
const NPORT_NOTE: &str = concat!(
    "SEC N-PORT 등록 펀드·ETF 의 분기 셋째 달 공개 보유(펀드마다 자기 직전 보고 대비)이며 기관 순매수·매도 ",
    "유량이나 전체 기관 보유 원장이 아닙니다."
);

fn exact(value: &Value) -> Option<f64> {
    let raw = value.get("raw")?;
    let raw: i64 = match raw {
        Value::Number(n) => n.as_i64()?,
        Value::String(s) => s.parse().ok()?,
        _ => return None,
    };
    let scale = value.get("scale").and_then(Value::as_i64).unwrap_or(0);
    Some(raw as f64 / 10_f64.powi(i32::try_from(scale).ok()?))
}

fn measured(value: &Value) -> Option<f64> {
    value.get("value").and_then(Value::as_f64)
}

fn status_word(status: &str) -> &str {
    match status {
        "NEW" => "신규",
        "ADDED" => "증가",
        "CUT" => "감소",
        "UNCHANGED" => "유지",
        "FIRST_SEEN" => "첫 보고",
        other => other,
    }
}

fn nport_component(health: &'static str, blank_reason: Option<String>) -> Component {
    Component {
        key: "fund_holdings",
        label: "등록펀드 공개 보유".to_string(),
        source: "SEC Form N-PORT".to_string(),
        cadence: "monthly holdings / quarterly bulk publication".to_string(),
        health,
        as_of: None,
        revision: None,
        records: Vec::new(),
        record_ids: Vec::new(),
        blank_reason,
        coverage: None,
        stopped_sources: Vec::new(),
    }
}

/// The component of a `ui.nport_stock_holders.v1` answer (the Python `component_of`).
pub fn nport_component_of(holders: &Value, limit: usize, as_of_fallback: &str) -> Component {
    let lag = holders
        .get("lag")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let gaps: Vec<&str> = holders
        .get("coverage_gaps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| g.get("data_set").and_then(Value::as_str))
        .collect();
    let gap_note = if gaps.is_empty() {
        String::new()
    } else {
        format!(
            " 기여 원장에 아직 없는 데이터셋 {} — 그 분기 끝 이전 보고일은 그 펀드들이 빠질 수 있음.",
            gaps.join(", ")
        )
    };
    let summary = holders.get("summary").cloned().unwrap_or(Value::Null);
    let latest_ns = summary
        .get("latest_available_at_ns")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let report_dates = summary.get("report_dates").filter(|v| !v.is_null());
    let mut held: Vec<&Value> = holders
        .get("funds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.get("current").is_some_and(|c| !c.is_null()))
        .collect();
    let by_month = holders
        .get("by_report_month")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    if held.is_empty() && report_dates.is_none() && !by_month {
        return nport_component(
            "OFFLINE",
            Some(format!(
                "{lag}{gap_note} (nport_contributions.v1 — stock-filings sec-nport)"
            )),
        );
    }
    // Stable: equal values keep the answer's order (Python's sort).
    held.sort_by(|a, b| {
        let value = |f: &Value| -exact(&f["current"]["value_usd"]).unwrap_or(0.0);
        value(a)
            .partial_cmp(&value(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut records = Vec::new();
    let mut ids = Vec::new();
    for fund in held.into_iter().take(limit) {
        let now = &fund["current"];
        let status = fund
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut metrics = Vec::new();
        if let Some(v) = exact(&now["shares"]) {
            metrics.push(metric(
                "balance",
                "보고 수량",
                PyValue::Float(v),
                Some("shares"),
            ));
        }
        if let Some(v) = exact(&now["value_usd"]) {
            metrics.push(metric(
                "value_usd",
                "보고 가치",
                PyValue::Float(v),
                Some("USD"),
            ));
        }
        if let Some(v) = measured(&fund["weight_in_fund"]) {
            metrics.push(metric(
                "portfolio_pct",
                "펀드 내 비중",
                PyValue::Float(v * 100.0),
                Some("%"),
            ));
        }
        if let Some(v) = measured(&fund["pct_of_outstanding"]) {
            metrics.push(metric(
                "stake_pct",
                "발행주식 대비",
                PyValue::Float(v * 100.0),
                Some("%"),
            ));
        }
        if let Some(v) = exact(&fund["shares_change"]) {
            metrics.push(metric(
                "shares_change",
                "직전 보고 대비 수량",
                PyValue::Float(v),
                Some("shares"),
            ));
        }
        metrics.push(metric(
            "change",
            "직전 보고 대비",
            PyValue::from(status_word(status)),
            None,
        ));
        metrics.push(metric(
            "match_basis",
            "연결 기준",
            PyValue::from("INSTRUMENT_ID"),
            None,
        ));
        if let Some(filed) = now
            .get("filing_date")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            metrics.push(metric("filed_date", "제출일", PyValue::from(filed), None));
        }
        if let Some(ticker) = fund
            .get("ticker")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            metrics.push(metric(
                "fund_ticker",
                "펀드 티커",
                PyValue::from(ticker),
                None,
            ));
        }
        let holder_key = fund
            .get("holder_key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let accession = now
            .get("accession")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let title = fund
            .get("holder_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(holder_key);
        let id = format!("nport:{accession}:{holder_key}");
        let note = format!("{NPORT_NOTE} {lag}{gap_note}");
        records.push(record(
            &id,
            "REGISTERED_FUND_HOLDING",
            title,
            now.get("report_date")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            NPORT_PAGE,
            metrics,
            Some(crate::py_compat::py_strip(&note)),
        ));
        ids.push(id);
    }
    let latest_report = report_dates
        .and_then(|d| d.get("to"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let as_of = if latest_ns != 0 {
        isoformat_utc(latest_ns)
    } else {
        as_of_fallback.to_string()
    };
    let any = !records.is_empty();
    Component {
        health: "LIVE",
        as_of: Some(as_of),
        revision: Some(format!("nport_contributions:{latest_report}@{latest_ns}")),
        records,
        record_ids: ids,
        blank_reason: (!any)
            .then(|| format!("공개된 N-PORT 보고에 이 종목 보유 없음 — {lag}{gap_note}")),
        coverage: gaps.is_empty().then_some(1.0),
        ..nport_component("LIVE", None)
    }
}

/// `fund_holdings` (module doc).
pub fn fund_holdings(lakes: super::Lakes<'_>, request: &Request) -> Component {
    let answer = load_stock_holders_by_ticker(
        NportLakes {
            canonical: lakes.canonical,
            analysis: lakes.analysis,
        },
        &request.symbol,
        request.cutoff_ns,
        NPORT_READ_FUNDS,
    );
    match answer {
        Ok(Some(holders)) => match serde_json::to_value(&holders) {
            Ok(value) => nport_component_of(&value, NPORT_LIMIT, &request.pit_cutoff),
            Err(_) => Component::unavailable(
                "fund_holdings",
                "fund_holdings provider failed (AnswerEncoding)",
                true,
            ),
        },
        Ok(None) => nport_component(
            "UNSUPPORTED",
            Some(format!(
                "미장 심볼 마스터에 {} 시점의 {} 행 없음 — N-PORT 보유를 연결할 수 없음",
                request.pit_cutoff, request.symbol
            )),
        ),
        Err(_) => Component::unavailable(
            "fund_holdings",
            "fund_holdings provider failed (LakeReadError)",
            true,
        ),
    }
}

// ── the section ─────────────────────────────────────────────────────────────────────────────

/// What the components read of the document's other sections (the Python loaders shared them
/// through the producer's caches).
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    /// `identity` (`CompanyIdentity.to_dict()`): the sector and industry the official-sector gate
    /// reads.
    pub identity: &'a PyValue,
    /// The filer (the reference's SEC CIK as of the cutoff); `None` = no filer.
    pub cik: Option<i64>,
    /// `financial_periods` (the fundamentals section's selection, annual then quarterly).
    pub periods: &'a [PyValue],
    /// The filer's SEC record read once ([`super::sec_list::read`]), or why there is none.
    pub sec: &'a std::result::Result<super::sec_list::FilerView, Fail>,
}

/// The section of `request` (module doc).
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    inputs: &Inputs<'_>,
    earnings_history: Component,
) -> Outcome {
    let mut earnings_history = Some(earnings_history);
    let components: Vec<Component> = KEYS
        .iter()
        .map(|key| match *key {
            "fails_to_deliver" => fails_to_deliver(lakes, request),
            "fund_holdings" => fund_holdings(lakes, request),
            "sector_official" => super::sector_official::component(lakes, request, inputs.identity),
            "capital_quality" => super::capital_quality::component(lakes, request, inputs),
            "equity_supply" => super::equity_supply::component_of(request, inputs.sec),
            "segment_facts" => super::segment_facts::load(lakes, request),
            "earnings_history" => earnings_history.take().unwrap_or_else(|| {
                Component::unavailable("earnings_history", NOT_ASSEMBLED, false)
            }),
            other => Component::unavailable(other, NOT_ASSEMBLED, false),
        })
        .collect();
    section(request, components)
}

/// The section of seven `components` in [`KEYS`] order (`build_us_research_snapshot` and the
/// evidence of PUB:1448-1458).
///
/// # Errors
///
/// No usable component (UNSUPPORTED); components not in [`KEYS`] order (BROKEN).
pub fn section(request: &Request, components: Vec<Component>) -> Outcome {
    if components.iter().map(|c| c.key).collect::<Vec<_>>() != KEYS {
        return Err(Fail::Broken("ComponentOrder".to_string()));
    }
    let usable: Vec<&Component> = components.iter().filter(|c| c.usable()).collect();
    if usable.is_empty() {
        return Err(Fail::Unavailable(
            "7개 미국 심층 데이터 component가 모두 사용 불가합니다.".to_string(),
        ));
    }
    let content: Vec<PyValue> = components
        .iter()
        .map(|c| {
            let text = |v: &Option<String>| v.as_deref().map_or(PyValue::Null, PyValue::from);
            let mut d = PyDict::new();
            d.set("key", c.key);
            d.set("health", c.health);
            d.set("revision", text(&c.revision));
            d.set("as_of", text(&c.as_of));
            d.set("record_ids", PyValue::str_list(&c.record_ids));
            PyValue::Dict(d)
        })
        .collect();
    // `json.dumps(content, sort_keys=True, separators=(",", ":"))`: the default `ensure_ascii`.
    let snapshot_revision = revision(
        "us_research_",
        &crate::py_compat::ascii_escaped(&compact_sorted(&PyValue::List(content))),
    );
    let mut members: Vec<String> = Vec::new();
    for c in &usable {
        if let Some(r) = &c.revision
            && !members.contains(r)
        {
            members.push(r.clone());
        }
    }
    let missing: Vec<&str> = components
        .iter()
        .filter(|c| !c.usable())
        .map(|c| c.label.as_str())
        .collect();
    let evidence = Evidence::usable(
        "us_research",
        SOURCE,
        snapshot_revision.clone(),
        members,
        &request.pit_cutoff,
        false,
        Some(usable.len() as f64 / KEYS.len() as f64),
        (!missing.is_empty()).then(|| format!("미사용 component: {}", missing.join(", "))),
    );
    let mut snapshot = PyDict::new();
    snapshot.set("observed_at", request.pit_cutoff.as_str());
    snapshot.set("source_revision", snapshot_revision.as_str());
    snapshot.set(
        "components",
        PyValue::List(components.iter().map(Component::to_py).collect()),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(snapshot),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_holders_answer_becomes_the_python_component() {
        let position = |shares: i64, value: i64| {
            json!({"report_date": "2026-06-30", "filing_date": "2026-08-27", "accession": format!("0000000000-26-{shares:06}"),
                   "shares": {"raw": shares, "scale": 0, "n": 1}, "value_usd": {"raw": value, "scale": 0, "n": 1}})
        };
        let holders = json!({
            "lag": "lag.", "coverage_gaps": [],
            "summary": {"latest_available_at_ns": 1_791_389_601_000_000_000_i64,
                        "report_dates": {"from": "2026-06-30", "to": "2026-06-30"}},
            "funds": [
                {"holder_key": "S0000000A", "holder_name": "A FUND", "ticker": null, "status": "ADDED",
                 "current": position(10, 300), "shares_change": {"raw": 2, "scale": 0, "n": 2},
                 "pct_of_outstanding": {"value": 0.001}, "weight_in_fund": {"value": 0.05}},
                {"holder_key": "S0000000B", "holder_name": "B FUND", "ticker": "SPY", "status": "FIRST_SEEN",
                 "current": position(20, 500), "shares_change": null,
                 "pct_of_outstanding": {"value": 0.002}, "weight_in_fund": {"missing": "NET_ASSETS_UNKNOWN"}},
                {"holder_key": "cik:123", "holder_name": "C FUND", "status": "EXITED", "current": null},
            ],
            "by_report_month": [{"report_month": "2026-06"}],
        });
        let c = nport_component_of(&holders, 20, "2026-10-08T00:00:00+00:00");
        assert_eq!(c.health, "LIVE");
        assert_eq!(c.record_ids.len(), 2);
        assert!(
            c.record_ids[0].ends_with(":S0000000B"),
            "largest value first"
        );
        assert_eq!(
            c.revision.as_deref(),
            Some("nport_contributions:2026-06-30@1791389601000000000")
        );
        assert_eq!(c.coverage, Some(1.0));
        let offline = nport_component_of(
            &json!({"lag": "none.", "summary": {}, "funds": []}),
            20,
            "x",
        );
        assert_eq!(offline.health, "OFFLINE");
    }

    #[test]
    fn a_component_serializes_every_key() {
        let c = Component::unavailable("segment_facts", "why", false);
        let text = compact_sorted(&c.to_py());
        assert_eq!(
            text,
            r#"{"as_of":null,"blank_reason":"why","cadence":"10-Q / 10-K","coverage":null,"health":"UNSUPPORTED","key":"segment_facts","label":"사업부·지역·제품 공시","records":[],"revision":null,"source":"SEC inline XBRL"}"#
        );
    }
}
