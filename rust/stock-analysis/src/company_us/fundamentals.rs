//! `financial_periods` and `piotroski` (section `fundamentals`) — the filed SEC periods of the
//! stage-1 `fundamental_periods.v1` rows (the same `FinancialPeriod` objects the Python producer
//! normalised from companyfacts, their flow receipts verbatim) instead of a companyfacts call per
//! analysis (`sec_fundamentals_loader`, PUB:796-841).
//!
//! * Selection = the Python's strict PIT rule: a period label's best row filed **before** the
//!   cutoff's UTC day ([`crate::compute::select_periods_limited`] at the day before), three annual
//!   and eight quarterly periods (the Python's `normalize_sec_financials` defaults).
//! * A receipt is the stored original text, parsed as Python parses it (the validator re-derives
//!   every number from it, so it is never rebuilt).
//! * The F-Score is [`crate::piotroski`] over the selected annual pair (`compute_piotroski_snapshot`;
//!   `source` = `financial_annual_pair`); a gate failure is the `missing_capabilities` code.

use stock_lake::analysis_schema::{PERIOD_NUMBER_COLUMNS, PIOTROSKI_CRITERIA};

use crate::compute::{piotroski_inputs, select_periods_limited};
use crate::piotroski;
use crate::py_compat::{PyDict, PyValue, loads};
use crate::read::periods_for;
use crate::staging::PeriodRow;

use super::{Evidence, Fail, Request, revision};

/// The evidence source.
pub const SOURCE: &str = "lake_fundamental_periods(sec_edgar_companyfacts)";
/// Annual periods in the document.
pub const ANNUAL: usize = 3;
/// Quarterly periods in the document.
pub const QUARTERLY: usize = 8;

/// The section's outputs.
#[derive(Clone, Debug)]
pub struct Fundamentals {
    /// Its evidence.
    pub evidence: Evidence,
    /// `financial_periods`.
    pub periods: Vec<PyValue>,
    /// `piotroski`.
    pub piotroski: Option<PyValue>,
    /// The Piotroski gate's code when there is no snapshot.
    pub piotroski_blank: Option<String>,
}

/// `FinancialPeriod.to_dict()` of a stored row.
///
/// # Errors
///
/// A stored receipt that is not JSON.
pub fn period_dict(row: &PeriodRow) -> Result<PyValue, String> {
    let mut d = PyDict::new();
    d.set("period", row.period.as_str());
    d.set("period_type", row.period_type.as_str());
    d.set("fiscal_year", i64::from(row.fiscal_year));
    d.set(
        "fiscal_quarter",
        row.fiscal_quarter
            .map_or(PyValue::Null, |q| PyValue::Int(i64::from(q))),
    );
    d.set("statement_scope", row.statement_scope.as_str());
    d.set("currency", row.currency.as_str());
    d.set("unit", row.unit);
    d.set("source_revision", row.source_revision.as_str());
    d.set("coverage", row.coverage);
    d.set("proxy_fields", PyValue::str_list(&row.proxy_fields));
    d.set("income_basis", row.income_basis.clone().unwrap_or_default());
    d.set(
        "cash_flow_basis",
        row.cash_flow_basis.clone().unwrap_or_default(),
    );
    for (name, receipt) in [
        ("cash_flow_derivation", &row.cash_flow_derivation),
        ("flow_receipt", &row.flow_receipt),
    ] {
        if let Some(receipt) = receipt {
            let value = loads(receipt.source()).map_err(|e| format!("{name}: {e}"))?;
            d.set(name, value);
        }
    }
    for (name, value) in PERIOD_NUMBER_COLUMNS.iter().zip(&row.numbers) {
        d.set(*name, value.map_or(PyValue::Null, PyValue::Float));
    }
    Ok(PyValue::Dict(d))
}

fn cik_of(revision: &str) -> Option<u64> {
    revision
        .strip_prefix("sec:")?
        .split(':')
        .next()?
        .parse()
        .ok()
}

/// `PiotroskiSnapshot.to_dict()` of a score.
pub fn piotroski_dict(score: &piotroski::Score) -> PyValue {
    let components: Vec<PyValue> = PIOTROSKI_CRITERIA
        .iter()
        .zip(score.criteria.iter())
        .map(|(name, met)| {
            PyValue::List(vec![
                PyValue::from(*name),
                PyValue::Bool(met.unwrap_or(false)),
            ])
        })
        .collect();
    let missing = piotroski::missing(score);
    let reasons: Vec<PyValue> = PIOTROSKI_CRITERIA
        .iter()
        .zip(score.component_reasons.iter())
        .filter_map(|(name, reason)| {
            reason.map(|r| PyValue::List(vec![PyValue::from(*name), PyValue::from(r)]))
        })
        .collect();
    let mut d = PyDict::new();
    d.set("f_score", i64::from(score.f_score));
    d.set("coverage", i64::from(score.coverage));
    d.set("source", "financial_annual_pair");
    d.set(
        "fundamentals_revision",
        score.fundamentals_revision.as_str(),
    );
    d.set("current_period", score.current_period.as_str());
    d.set("prior_period", score.prior_period.as_str());
    d.set("cfo_proxy_used", score.cfo_proxy_used);
    d.set("components", PyValue::List(components));
    d.set("missing_components", PyValue::str_list(&missing));
    d.set("rule_version", piotroski::RULE_VERSION);
    d.set("period_basis", score.period_basis);
    d.set("component_reasons", PyValue::List(reasons));
    d.set(
        "prior_fundamentals_revision",
        score.prior_fundamentals_revision.as_str(),
    );
    PyValue::Dict(d)
}

/// The section of `request` (module doc).
pub fn load(lakes: super::Lakes<'_>, request: &Request) -> Fundamentals {
    let failed = |fail: Fail| Fundamentals {
        evidence: fail.evidence("fundamentals", SOURCE),
        periods: Vec::new(),
        piotroski: None,
        piotroski_blank: Some(piotroski::BLANK_NEEDS_TWO_ANNUAL.to_string()),
    };
    let rows = match periods_for(
        lakes.analysis,
        super::MARKET,
        Some(&[request.symbol.as_str()]),
    ) {
        Ok(Some((_, mut by))) => by.remove(&request.symbol).unwrap_or_default(),
        Ok(None) => Vec::new(),
        Err(error) => return failed(error.into()),
    };
    let refs: Vec<&PeriodRow> = rows.iter().collect();
    let selected = select_periods_limited(&refs, request.utc_day() - 1, ANNUAL, QUARTERLY);
    if selected.is_empty() {
        return failed(Fail::Unavailable(format!(
            "lake fundamental_periods 에 {} 의 컷오프({}) 이전 제출 SEC 재무 기간이 없음.",
            request.symbol,
            crate::time::date_label(request.utc_day())
        )));
    }
    let mut periods = Vec::with_capacity(selected.len());
    for row in &selected {
        match period_dict(row) {
            Ok(value) => periods.push(value),
            Err(_) => return failed(Fail::Broken("InvalidStoredReceipt".to_string())),
        }
    }
    let members: Vec<String> = selected.iter().map(|r| r.source_revision.clone()).collect();
    let cik = selected
        .iter()
        .find_map(|r| cik_of(&r.source_revision))
        .unwrap_or(0);
    let rev = revision(
        "sec_financial_",
        &format!("{}|CIK{cik:010}|{}", request.symbol, members.join("|")),
    );
    let coverage =
        crate::py_compat::py_sum(&selected.iter().map(|r| r.coverage).collect::<Vec<_>>())
            / selected.len() as f64;
    let evidence = Evidence::usable(
        "fundamentals",
        SOURCE,
        rev,
        members,
        &request.pit_cutoff,
        false,
        Some(coverage),
        None,
    );
    let annual: Vec<&PeriodRow> = selected
        .iter()
        .copied()
        .filter(|r| r.period_type == "ANNUAL")
        .collect();
    let (piotroski, piotroski_blank) = match piotroski::score(&piotroski_inputs(&annual)) {
        Ok(score) => (Some(piotroski_dict(&score)), None),
        Err(code) => (None, Some(code.to_string())),
    };
    Fundamentals {
        evidence,
        periods,
        piotroski,
        piotroski_blank,
    }
}
