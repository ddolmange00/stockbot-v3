//! Piotroski F-Score over two annual periods — a rule-for-rule port of
//! `stockbot/strategies/signals/fundamentals/piotroski.py` (`compute_piotroski_f_score`, and
//! the gate and field mapping `dart_piotroski_gate`, `piotroski_snapshot_from_period` that
//! lived in `signals/enrich/fundamentals.py` until 2026-10-03) and the empty-result reason of
//! `stockbot/analysis/build_company_analysis.py` (`compute_piotroski_snapshot`).
//!
//! A criterion whose inputs are absent is `false` and **not** counted in `coverage`; its name
//! is listed missing. No criterion evaluable → no score (never a 0).

use chrono::{Datelike, NaiveDate};
use stock_lake::analysis_schema::PIOTROSKI_CRITERIA;

/// Account-period validation rules, independent of strategy weights.
pub const RULE_VERSION: &str = "piotroski.v2.account_duration";

/// Retained account metadata; dates are the source's original report boundaries.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportedFlow {
    /// Source account name.
    pub name: String,
    /// ANNUAL / YTD / QUARTER_3M or unknown.
    pub basis: Option<String>,
    /// Report start date.
    pub start: Option<i32>,
    /// Report end date.
    pub end: Option<i32>,
    /// Original reported account value.
    pub value: Option<f64>,
}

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
    /// None is legacy, unverified metadata; it never acquires inferred dates.
    pub reported_flows: Option<Vec<ReportedFlow>>,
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
    /// Original prior period, separately pinned.
    pub prior_fundamentals_revision: String,
    /// Known reported/partial/legacy period evidence.
    pub period_basis: &'static str,
    /// Reason per unavailable component (same order as criteria).
    pub component_reasons: [Option<&'static str>; 9],
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

fn flow<'a>(p: &'a PeriodInput, name: &str) -> Option<&'a ReportedFlow> {
    p.reported_flows.as_ref()?.iter().find(|f| f.name == name)
}

fn annual(p: &PeriodInput, names: &[&str]) -> bool {
    if p.reported_flows.is_none() {
        return true;
    }
    let rows = p.reported_flows.as_ref().expect("checked");
    let unique: std::collections::HashSet<&str> = rows.iter().map(|f| f.name.as_str()).collect();
    unique.len() == rows.len()
        && names.iter().all(|name| {
            flow(p, name).is_some_and(|f| {
                f.basis.as_deref() == Some("ANNUAL")
                    && f.start.zip(f.end).is_some_and(|(s, e)| {
                        s <= e && calendar_day(s).is_some() && calendar_day(e).is_some()
                    })
                    && finite(f.value).is_some()
            })
        })
}

fn same(p: &PeriodInput, names: &[&str]) -> bool {
    if p.reported_flows.is_none() {
        return true;
    }
    annual(p, names)
        && names.first().and_then(|n| flow(p, n)).is_some_and(|first| {
            names
                .iter()
                .all(|n| flow(p, n).is_some_and(|f| (f.start, f.end) == (first.start, first.end)))
        })
}

fn calendar_day(day: i32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(1970, 1, 1)?.checked_add_signed(chrono::Duration::days(i64::from(day)))
}

fn prior_day(day: i32) -> Option<i32> {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let current = calendar_day(day)?;
    let prior = current.with_year(current.year() - 1).or_else(|| {
        (current.month() == 2 && current.day() == 29)
            .then(|| NaiveDate::from_ymd_opt(current.year() - 1, 2, 28))
            .flatten()
    })?;
    i32::try_from((prior - epoch).num_days()).ok()
}

fn year_comparable(current: &PeriodInput, prior: &PeriodInput, names: &[&str]) -> bool {
    match (&current.reported_flows, &prior.reported_flows) {
        (None, None) => true,
        (Some(_), Some(_)) if same(current, names) && same(prior, names) => names
            .first()
            .and_then(|name| flow(current, name).zip(flow(prior, name)))
            .is_some_and(|(c, p)| {
                c.start.and_then(prior_day) == p.start && c.end.and_then(prior_day) == p.end
            }),
        _ => false,
    }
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
        || !matches!(current.scope.as_str(), "CONSOLIDATED" | "SEPARATE")
        || current.currency != prior.currency
        || current.currency.len() != 3
        || !current.currency.bytes().all(|c| c.is_ascii_uppercase())
        || current.currency == "XXX"
        || current.unit != prior.unit
        || current.unit <= 0
    {
        return Err(BLANK_NEEDS_SAME_BASIS);
    }
    Ok((current, prior))
}

/// `compute_piotroski_f_score` + `compute_piotroski_snapshot`.
pub fn score(periods: &[PeriodInput]) -> Result<Score, &'static str> {
    let (current, prior) = gate(periods)?;
    let (cfo_cur, proxy) = match current.cfo {
        Some(cfo) => (finite(Some(cfo)), false),
        None => (finite(current.operating_profit), true),
    };
    let cfo_field = if proxy {
        "operating_profit"
    } else {
        "operating_cash_flow"
    };
    let ni = finite(current.net_income);
    let both = |a: Option<f64>, b: Option<f64>| a.zip(b);
    let turnover = |p: &PeriodInput| match (finite(p.sales), finite(p.total_assets)) {
        (Some(s), Some(a)) if a > 0.0 => finite(Some(s / a)),
        _ => None,
    };
    let mut criteria: [Option<bool>; 9] = [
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
    let guards = [
        (
            annual(current, &["net_income"]),
            "CURRENT_NET_INCOME_NOT_ANNUAL",
        ),
        (
            annual(current, &[cfo_field]),
            "CURRENT_CFO_OR_PROXY_NOT_ANNUAL",
        ),
        (
            year_comparable(current, prior, &["net_income"]),
            "ROA_NET_INCOME_ANNUAL_PERIOD_MISMATCH",
        ),
        (
            same(current, &[cfo_field, "net_income"]),
            "CFO_NET_INCOME_ANNUAL_PERIOD_MISMATCH",
        ),
        (true, "INPUT_MISSING_OR_INVALID"),
        (true, "INPUT_MISSING_OR_INVALID"),
        (true, "INPUT_MISSING_OR_INVALID"),
        (
            year_comparable(current, prior, &["gross_profit", "revenue"]),
            "GROSS_MARGIN_ANNUAL_PERIOD_MISMATCH",
        ),
        (
            year_comparable(current, prior, &["revenue"]),
            "REVENUE_ANNUAL_PERIOD_MISMATCH",
        ),
    ];
    let mut component_reasons = [None; 9];
    for (i, (ready, reason)) in guards.into_iter().enumerate() {
        if !ready {
            criteria[i] = None;
            component_reasons[i] = Some(reason);
        } else if criteria[i].is_none() {
            component_reasons[i] = Some("INPUT_MISSING_OR_INVALID");
        }
    }
    let cfo_proxy_used =
        proxy && cfo_cur.is_some() && (criteria[1].is_some() || criteria[3].is_some());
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
        prior_fundamentals_revision: prior.source_revision.clone(),
        period_basis: match (&current.reported_flows, &prior.reported_flows) {
            (Some(_), Some(_)) => "REPORTED_ACCOUNT_DURATIONS",
            (None, None) => "LEGACY_UNVERIFIED_ACCOUNT_PERIODS",
            _ => "PARTIAL_ACCOUNT_DURATIONS",
        },
        component_reasons,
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
