//! Piotroski F-Score over two annual periods — a rule-for-rule port of
//! `stockbot/strategies/signals/fundamentals/piotroski.py` (`compute_piotroski_f_score`) with
//! the gate and field mapping of `stockbot/strategies/signals/enrich/fundamentals.py`
//! (`dart_piotroski_gate`, `piotroski_snapshot_from_period`) and the empty-result reason of
//! `stockbot/analysis/build_company_analysis.py` (`compute_piotroski_snapshot`).
//!
//! A criterion whose inputs are absent is `false` and **not** counted in `coverage`; its name
//! is listed missing. No criterion evaluable → no score (never a 0).

use stock_lake::analysis_schema::PIOTROSKI_CRITERIA;

/// Gate: fewer than two annual periods.
pub const BLANK_NEEDS_TWO_ANNUAL: &str = "piotroski_requires_two_annual_reports";
/// Gate: the two newest annual periods are not consecutive fiscal years.
pub const BLANK_NEEDS_CONSECUTIVE: &str = "piotroski_requires_consecutive_fiscal_years";
/// Gate: the two periods differ in scope, currency or unit.
pub const BLANK_NEEDS_SAME_BASIS: &str = "piotroski_requires_same_scope_currency_unit";
/// Both periods present but no criterion evaluable.
pub const BLANK_NO_COMPONENTS: &str = "piotroski_no_evaluable_components";

/// The fields of one annual period the score reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeriodInput {
    /// Period label.
    pub period: String,
    /// Fiscal year.
    pub fiscal_year: i32,
    /// Statement scope.
    pub scope: String,
    /// Currency.
    pub currency: String,
    /// Amount multiplier.
    pub unit: i64,
    /// Net income.
    pub net_income: Option<f64>,
    /// Operating profit (CFO proxy).
    pub operating_profit: Option<f64>,
    /// Operating cash flow.
    pub cfo: Option<f64>,
    /// ROA %.
    pub roa_pct: Option<f64>,
    /// Debt ratio %.
    pub debt_ratio: Option<f64>,
    /// Current ratio %.
    pub current_ratio: Option<f64>,
    /// Capital stock (new-issuance proxy).
    pub capital_stock: Option<f64>,
    /// Gross margin %.
    pub gross_margin: Option<f64>,
    /// Revenue.
    pub sales: Option<f64>,
    /// Total assets.
    pub total_assets: Option<f64>,
    /// Revision of the period (the snapshot pins the current one).
    pub source_revision: String,
}

/// A computed F-Score.
#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    /// Criteria met (0–9).
    pub f_score: i32,
    /// Criteria evaluable.
    pub coverage: i32,
    /// Current period label.
    pub current_period: String,
    /// Prior period label.
    pub prior_period: String,
    /// Operating profit stood in for operating cash flow.
    pub cfo_proxy_used: bool,
    /// Per criterion ([`PIOTROSKI_CRITERIA`] order): `Some(met)` or `None` when not evaluable.
    pub criteria: [Option<bool>; 9],
    /// Revision of the current period.
    pub fundamentals_revision: String,
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

/// `dart_piotroski_gate`: the two newest annual periods, or the reason there is no pair.
pub fn gate(annual: &[PeriodInput]) -> Result<(&PeriodInput, &PeriodInput), &'static str> {
    let mut sorted: Vec<&PeriodInput> = annual.iter().collect();
    // Python: sorted(..., key=fiscal_year, reverse=True) — stable, so equal years keep order.
    sorted.sort_by_key(|p| std::cmp::Reverse(p.fiscal_year));
    if sorted.len() < 2 {
        return Err(BLANK_NEEDS_TWO_ANNUAL);
    }
    let (current, prior) = (sorted[0], sorted[1]);
    if current.fiscal_year - prior.fiscal_year != 1 {
        return Err(BLANK_NEEDS_CONSECUTIVE);
    }
    if current.scope != prior.scope
        || current.currency != prior.currency
        || current.unit != prior.unit
    {
        return Err(BLANK_NEEDS_SAME_BASIS);
    }
    Ok((current, prior))
}

/// `compute_piotroski_f_score` + `compute_piotroski_snapshot`.
pub fn score(annual: &[PeriodInput]) -> Result<Score, &'static str> {
    let (current, prior) = gate(annual)?;
    let (cfo_cur, proxy) = match finite(current.cfo) {
        Some(cfo) => (Some(cfo), false),
        None => (finite(current.operating_profit), true),
    };
    let cfo_proxy_used = proxy && cfo_cur.is_some();
    let ni = finite(current.net_income);
    let both = |a: Option<f64>, b: Option<f64>| a.zip(b);
    let turnover = |p: &PeriodInput| match (finite(p.sales), finite(p.total_assets)) {
        (Some(s), Some(a)) if a > 0.0 => Some(s / a),
        _ => None,
    };
    let criteria: [Option<bool>; 9] = [
        ni.map(|v| v > 0.0),
        cfo_cur.map(|v| v > 0.0),
        both(finite(current.roa_pct), finite(prior.roa_pct)).map(|(c, p)| c > p),
        both(cfo_cur, ni).map(|(c, n)| c > n),
        both(finite(current.debt_ratio), finite(prior.debt_ratio)).map(|(c, p)| c < p),
        both(finite(current.current_ratio), finite(prior.current_ratio)).map(|(c, p)| c > p),
        both(finite(current.capital_stock), finite(prior.capital_stock)).map(|(c, p)| c <= p),
        both(finite(current.gross_margin), finite(prior.gross_margin)).map(|(c, p)| c > p),
        both(turnover(current), turnover(prior)).map(|(c, p)| c > p),
    ];
    let coverage = criteria.iter().filter(|c| c.is_some()).count();
    if coverage == 0 {
        return Err(BLANK_NO_COMPONENTS);
    }
    let met = criteria.iter().filter(|c| **c == Some(true)).count();
    Ok(Score {
        f_score: i32::try_from(met).unwrap_or(0),
        coverage: i32::try_from(coverage).unwrap_or(0),
        current_period: current.period.clone(),
        prior_period: prior.period.clone(),
        cfo_proxy_used,
        criteria,
        fundamentals_revision: current.source_revision.clone(),
    })
}

/// Names of the criteria not evaluable in `score`.
pub fn missing(score: &Score) -> Vec<&'static str> {
    PIOTROSKI_CRITERIA
        .iter()
        .zip(score.criteria.iter())
        .filter(|(_, c)| c.is_none())
        .map(|(name, _)| *name)
        .collect()
}
