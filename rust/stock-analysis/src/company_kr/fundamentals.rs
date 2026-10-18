//! `financial_periods` and `piotroski` (section `fundamentals`) — the filer's DART periods of the
//! stage-1 `fundamental_periods.v1` KR rows (`opendart_full_financial` — the 사업·분기보고서
//! 전체 재무제표, CFS before OFS — and `opendart_multi_account`; the same `FinancialPeriod`
//! objects and receipts) instead of the `fnlttSinglAcntAll` calls of every analysis
//! (`fundamentals_loader`, KRP:646-667; `build_dart_fundamentals_load`, DAL:120-165).
//!
//! * Selection = [`crate::compute::select_periods_limited`] (the full statement over the main
//!   accounts, then the latest filing, then the highest revision) of the rows filed **before** the
//!   cutoff's Seoul day (DART's receipt day is a Seoul date; the US uses the UTC day), three annual
//!   and eight quarterly periods (`_QUARTERLY_REPORT_TARGET`).
//! * A class share reads its issuer's periods ([`super::issuer`]).
//! * The revision is the Python's (`dart_financial_manifest_` + the digest of the symbol and the
//!   members); the coverage the mean of the periods' (`py_sum`).
//! * The F-Score = [`crate::piotroski`] over the selected annual pair (the US module's shapes).

use crate::company_us::fundamentals::{period_dict, piotroski_dict};
use crate::compute::{piotroski_inputs, select_periods_limited};
use crate::piotroski;
use crate::py_compat::{PyDict, PyValue};
use crate::staging::PeriodRow;

use super::issuer::Filer;
use super::{Batch, Evidence, Fail, Request, compact_sorted, kst_day, revision};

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

/// The evidence source of `selected` (their `source_id`s).
fn source_of(selected: &[&PeriodRow]) -> String {
    let mut ids: Vec<&str> = selected.iter().map(|r| r.source_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    format!("lake_fundamental_periods({})", ids.join("+"))
}

fn failed(fail: Fail) -> Fundamentals {
    Fundamentals {
        evidence: fail.evidence("fundamentals", "lake_fundamental_periods(opendart)"),
        periods: Vec::new(),
        piotroski: None,
        piotroski_blank: Some(piotroski::BLANK_NEEDS_TWO_ANNUAL.to_string()),
    }
}

/// The section of `request` (module doc) from the batch.
pub fn load(request: &Request, batch: &Batch, filer: &Filer) -> Fundamentals {
    match &batch.periods {
        Ok(by) => from_rows(
            request,
            filer,
            by.get(&filer.code).map(Vec::as_slice).unwrap_or(&[]),
        ),
        Err(fail) => failed(fail.clone()),
    }
}

/// The section of `request` from the filer's period rows `rows` (module doc) — no I/O.
pub fn from_rows(request: &Request, filer: &Filer, rows: &[PeriodRow]) -> Fundamentals {
    let refs: Vec<&PeriodRow> = rows.iter().collect();
    let day = kst_day(request);
    let selected = select_periods_limited(&refs, day - 1, ANNUAL, QUARTERLY);
    if selected.is_empty() {
        return failed(Fail::Empty(format!(
            "lake fundamental_periods 에 {} 의 컷오프({}) 이전 접수 DART 재무 기간이 없음",
            filer.code,
            crate::time::date_label(day)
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
    let mut manifest = PyDict::new();
    manifest.set("symbol", request.symbol.as_str());
    manifest.set("members", PyValue::str_list(&members));
    let rev = revision(
        "dart_financial_manifest_",
        &compact_sorted(&PyValue::Dict(manifest)),
    );
    let coverage =
        crate::py_compat::py_sum(&selected.iter().map(|r| r.coverage).collect::<Vec<_>>())
            / selected.len() as f64;
    let note = filer
        .issuer_of
        .as_ref()
        .map(|issuer| format!("발행사 보통주 {issuer} 의 재무(우선주)"));
    let evidence = Evidence::usable(
        "fundamentals",
        &source_of(&selected),
        rev,
        members,
        &request.pit_cutoff,
        false,
        Some(coverage),
        note,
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
