//! `us_research.capital_quality` — `build_capital_quality_component` (`sec_research.py`) over the
//! filer's companyfacts as of the cutoff ([`super::companyfacts`], `sec_facts.v1`) and the document's
//! own financial periods (the fundamentals section's selection — the Python normalised the same
//! companyfacts into the same periods; `periods[:8]`: the annual ones, then the newest quarters).
//!
//! * Per period: its end (`sec_financial_period_end`), then of each account the fact ending there
//!   whose length fits the period (`_period_fact`): R&D, share-based compensation, capital
//!   expenditure, dividends, buybacks, diluted weighted shares; with the period's operating cash
//!   flow, net income and free cash flow, the ratios to revenue and the cash conversion. A period
//!   with no metric is no record.
//! * Revision `sec_capital_` + sha256 of the CIK, the record ids and every metric value (Python's
//!   `str`); coverage `min(1, records / 4)`.
//! * The tags `sec_facts.v1` does not keep yet (R&D, the compensation and diluted-share tags — the
//!   collection's tag extension, T4.1-A) make the component [`super::pending`]: a missing value
//!   would read as "not filed".

use crate::py_compat::PyValue;
use crate::time::date_label;

use super::companyfacts::{self, DILUTED_SHARES_TAGS, Fact, Facts, period_fact};
use super::research::{Component, Inputs, labels, metric, record};
use super::{Request, pending, revision};

/// The component's key.
pub const KEY: &str = "capital_quality";
/// `_RD_TAGS`.
pub const RD_TAGS: [&str; 1] = ["ResearchAndDevelopmentExpense"];
/// `_SBC_TAGS`.
pub const SBC_TAGS: [&str; 2] = [
    "ShareBasedCompensation",
    "AllocatedShareBasedCompensationExpense",
];
/// `_DIVIDEND_TAGS`.
pub const DIVIDEND_TAGS: [&str; 2] = ["PaymentsOfDividendsCommonStock", "PaymentsOfDividends"];
/// `_CAPEX_TAGS`.
pub const CAPEX_TAGS: [&str; 2] = [
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
];
/// `_REPURCHASE_TAGS`.
pub const REPURCHASE_TAGS: [&str; 1] = ["PaymentsForRepurchaseOfCommonStock"];
/// Periods read (`periods[:8]`).
pub const PERIODS: usize = 8;
/// Every tag the component reads besides the fiscal-calendar anchors.
pub const TAGS: [&str; 10] = [
    RD_TAGS[0],
    SBC_TAGS[0],
    SBC_TAGS[1],
    CAPEX_TAGS[0],
    CAPEX_TAGS[1],
    DIVIDEND_TAGS[0],
    DIVIDEND_TAGS[1],
    REPURCHASE_TAGS[0],
    DILUTED_SHARES_TAGS[0],
    DILUTED_SHARES_TAGS[1],
];

fn number(period: &PyValue, name: &str) -> Option<f64> {
    period
        .as_dict()
        .and_then(|d| d.get(name))
        .and_then(PyValue::as_number)
        .filter(|v| v.is_finite())
}

fn text<'a>(period: &'a PyValue, name: &str) -> Option<&'a str> {
    period
        .as_dict()
        .and_then(|d| d.get(name))
        .and_then(PyValue::as_str)
}

/// The component of `request` from the filer's `facts` and the document's `periods` (module doc).
pub fn from_facts(request: &Request, facts: &Facts, periods: &[PyValue]) -> Component {
    let url = format!(
        "https://data.sec.gov/api/xbrl/companyfacts/CIK{:010}.json",
        facts.cik
    );
    let mut records = Vec::new();
    let mut ids = Vec::new();
    let mut values: Vec<String> = Vec::new();
    for period in periods.iter().take(PERIODS) {
        let Some(fy) = period
            .as_dict()
            .and_then(|d| d.get("fiscal_year"))
            .and_then(|v| match v {
                PyValue::Int(i) => i32::try_from(*i).ok(),
                _ => None,
            })
        else {
            continue;
        };
        let fq = period
            .as_dict()
            .and_then(|d| d.get("fiscal_quarter"))
            .and_then(|v| match v {
                PyValue::Int(i) => i32::try_from(*i).ok(),
                _ => None,
            });
        let kind = text(period, "period_type").unwrap_or_default();
        let annual = kind == "ANNUAL";
        let Some(end) = facts.period_end(fy, if annual { None } else { fq }) else {
            continue;
        };
        let at = |tags: &[&str], unit: &str| -> Option<f64> {
            let rows: Vec<&Fact> = facts.concat(tags, unit);
            period_fact(&rows, end, annual).map(|f| f.value)
        };
        let accounts: [(&str, &str, Option<f64>, &str); 6] = [
            ("rd", "R&D", at(&RD_TAGS, "USD"), "USD"),
            ("sbc", "주식보상비용", at(&SBC_TAGS, "USD"), "USD"),
            ("capex", "설비투자", at(&CAPEX_TAGS, "USD"), "USD"),
            ("dividends", "현금배당", at(&DIVIDEND_TAGS, "USD"), "USD"),
            (
                "repurchases",
                "자사주 매입",
                at(&REPURCHASE_TAGS, "USD"),
                "USD",
            ),
            (
                "diluted_shares",
                "희석 가중평균 주식수",
                at(&DILUTED_SHARES_TAGS, "shares"),
                "shares",
            ),
        ];
        let revenue = number(period, "revenue");
        let (ocf, ni) = (
            number(period, "operating_cash_flow"),
            number(period, "net_income"),
        );
        let mut metrics: Vec<(&str, &str, f64, &str)> = Vec::new();
        let mut put =
            |key: &'static str, label: &'static str, value: Option<f64>, unit: &'static str| {
                if let Some(v) = value.filter(|v| v.is_finite()) {
                    metrics.push((key, label, v, unit));
                }
            };
        put("operating_cash_flow", "영업현금흐름", ocf, "USD");
        put("net_income", "순이익", ni, "USD");
        put(
            "free_cash_flow",
            "잉여현금흐름",
            number(period, "free_cash_flow"),
            "USD",
        );
        for (key, label, value, unit) in accounts {
            put(key, label, value, unit);
        }
        for (key, label, ratio) in [
            ("rd_to_revenue_pct", "R&D/매출", accounts[0].2),
            ("sbc_to_revenue_pct", "SBC/매출", accounts[1].2),
            ("capex_to_revenue_pct", "CapEx/매출", accounts[2].2),
            (
                "repurchases_to_revenue_pct",
                "자사주매입/매출",
                accounts[4].2,
            ),
        ] {
            if let (Some(v), Some(r)) = (ratio, revenue.filter(|r| *r != 0.0)) {
                put(key, label, Some(v / r * 100.0), "%");
            }
        }
        if let (Some(o), Some(n)) = (ocf, ni.filter(|n| *n != 0.0)) {
            put(
                "cash_conversion_pct",
                "영업현금/순이익",
                Some(o / n * 100.0),
                "%",
            );
        }
        if metrics.is_empty() {
            continue;
        }
        let id = format!("capital:{}:{}:{kind}", facts.cik, date_label(end));
        let note = format!(
            "손익 basis={}, 현금흐름 basis={}",
            text(period, "income_basis")
                .filter(|s| !s.is_empty())
                .unwrap_or("미표기"),
            text(period, "cash_flow_basis")
                .filter(|s| !s.is_empty())
                .unwrap_or("미표기")
        );
        values.extend(metrics.iter().map(|m| PyValue::Float(m.2).py_str()));
        records.push(record(
            &id,
            kind,
            &format!(
                "{} 자본배분·현금전환",
                text(period, "period").unwrap_or_default()
            ),
            &date_label(end),
            &url,
            metrics
                .iter()
                .map(|(key, label, value, unit)| {
                    metric(key, label, PyValue::Float(*value), Some(*unit))
                })
                .collect(),
            Some(&note),
        ));
        ids.push(id);
    }
    let mut parts: Vec<String> = vec![facts.cik.to_string()];
    parts.extend(ids.iter().cloned());
    parts.extend(values);
    let any = !records.is_empty();
    let blank = companyfacts::not_kept_note(&TAGS)
        .map(|note| pending(&note))
        .or_else(|| (!any).then(|| "정규화 가능한 자본배분 계정이 없습니다.".to_string()));
    let (label, source, cadence) = labels(KEY);
    Component {
        key: KEY,
        label: label.to_string(),
        source: source.to_string(),
        cadence: cadence.to_string(),
        health: "LIVE",
        as_of: Some(request.pit_cutoff.clone()),
        revision: Some(revision("sec_capital_", &parts.join("|"))),
        coverage: Some((records.len() as f64 / 4.0).min(1.0)),
        records,
        record_ids: ids,
        blank_reason: blank,
        stopped_sources: Vec::new(),
    }
}

/// The component of `request` (module doc).
pub fn component(lakes: super::Lakes<'_>, request: &Request, inputs: &Inputs<'_>) -> Component {
    if inputs.cik.is_none() {
        return Component::unavailable(
            KEY,
            &format!("SEC 티커→CIK 맵에 {} 없음.", request.symbol),
            false,
        );
    }
    let rows = match companyfacts::read(lakes.analysis, &request.symbol) {
        Ok(rows) => rows.unwrap_or_default(),
        Err(_) => {
            return Component::unavailable(
                KEY,
                "capital_quality provider failed (LakeReadError)",
                true,
            );
        }
    };
    let Some(facts) = companyfacts::Facts::of_rows(&rows, &request.symbol, request.cutoff_ns)
    else {
        return Component::unavailable(
            KEY,
            &format!(
                "SEC companyfacts 응답이 없습니다 — sec_facts.v1 에 {} 행 없음 (stock-filings sec-facts).",
                request.symbol
            ),
            false,
        );
    };
    if inputs.periods.is_empty() {
        return Component::unavailable(KEY, "PIT 이전 정규화 재무 기간이 없습니다.", false);
    }
    from_facts(request, &facts, inputs.periods)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::company_us::companyfacts::tests::fact;
    use crate::py_compat::PyDict;

    fn period(
        label: &str,
        kind: &str,
        fy: i64,
        fq: Option<i64>,
        revenue: f64,
        ocf: f64,
        ni: f64,
    ) -> PyValue {
        let mut d = PyDict::new();
        d.set("period", label);
        d.set("period_type", kind);
        d.set("fiscal_year", fy);
        d.set("fiscal_quarter", fq.map_or(PyValue::Null, PyValue::Int));
        d.set("income_basis", "");
        d.set("cash_flow_basis", "QUARTER_3M");
        d.set("revenue", revenue);
        d.set("net_income", ni);
        d.set("operating_cash_flow", ocf);
        d.set("free_cash_flow", PyValue::Null);
        PyValue::Dict(d)
    }

    /// A period's end from the fiscal calendar, its accounts by length, the ratios; the Python's
    /// record and revision text.
    #[test]
    fn a_period_becomes_the_pythons_record() {
        let rows = vec![
            fact(
                "NetIncomeLoss",
                "USD",
                Some("2024-09-29"),
                "2025-09-27",
                112.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                "USD",
                Some("2024-09-29"),
                "2025-09-27",
                12.0,
                "2025-10-31",
                "a1",
            ),
            fact(
                "PaymentsToAcquirePropertyPlantAndEquipment",
                "USD",
                Some("2025-06-29"),
                "2025-09-27",
                3.0,
                "2025-10-31",
                "a1",
            ),
        ];
        let facts = Facts::of_rows(
            &rows,
            "AAPL",
            crate::company_us::companyfacts::tests::at("2026-01-30"),
        )
        .expect("facts");
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let periods = vec![
            period("2025FY", "ANNUAL", 2025, None, 400.0, 120.0, 112.0),
            period("2024FY", "ANNUAL", 2024, None, 380.0, 110.0, 0.0),
        ];
        let c = from_facts(&request, &facts, &periods);
        assert_eq!(
            c.record_ids,
            ["capital:320193:2025-09-27:ANNUAL"],
            "2024's end is not on file"
        );
        let text = crate::company_us::compact_sorted(&c.records[0]);
        assert!(
            text.contains(r#""key":"capex","label":"설비투자","unit":"USD","value":12.0"#),
            "{text}"
        );
        assert!(
            text.contains(
                r#""key":"capex_to_revenue_pct","label":"CapEx/매출","unit":"%","value":3.0"#
            ),
            "{text}"
        );
        assert!(
            text.contains("손익 basis=미표기, 현금흐름 basis=QUARTER_3M"),
            "{text}"
        );
        assert_eq!(c.coverage, Some(0.25));
        let parts =
            "320193|capital:320193:2025-09-27:ANNUAL|120.0|112.0|12.0|3.0|107.14285714285714";
        assert_eq!(c.revision, Some(revision("sec_capital_", parts)));
    }
}
