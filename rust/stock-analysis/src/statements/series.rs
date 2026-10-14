//! A filer's filed values into the rows of `statements.v1` (module doc of [`super`]): the
//! revisions kept, and the three-month flows two filed values make.
//!
//! * Revisions: per period and line, in the order a reader ranks them (the filing report's period
//!   end, then the receipt), a revision equal to the one before it is not kept; two different
//!   values of one receipt keep the first (counted).
//! * Cumulative values of a fiscal year: quarter 1's three months, the half's and the nine
//!   months' year-to-date, the year — all from the fiscal year's first day. Quarter `q`'s three
//!   months (2–4) = cumulative(`q`) − cumulative(`q − 1`) where no filed three months of that
//!   quarter is kept: the fourth quarter always, a cash flow's second and third (filed year to
//!   date only).
//! * A pair is one scope, line and account, both from one fiscal year's first day, of one fiscal
//!   year (`term` — DART's 기수 — equal where both state it), the later ending [`QUARTER_GAP_DAYS`]
//!   after the earlier — and both filed in reports of one fiscal year (`source_term`, one basis):
//!   per basis the latest receipt of each makes one revision, available from the later of the
//!   two receipts. A restated nine months (the next year's report) never meets the year as first
//!   filed; the next year's restated year meets it.
//! * A per-share value (EPS) and a balance are never derived.

use std::collections::BTreeMap;

use super::{Basis, Line, LineKind, QUARTER_GAP_DAYS, Scope};

/// One filed value of a filer (or one this derives).
#[derive(Clone, Debug, PartialEq)]
pub struct Filed {
    /// The market's fiscal year label.
    pub fiscal_year: i32,
    /// 1–4; `None` for a fiscal year and a year-end balance.
    pub quarter: Option<i32>,
    /// The period's first day (Date32); `None` for a balance.
    pub start: Option<i32>,
    /// The period's last day (Date32).
    pub end: i32,
    /// How the value covers the period.
    pub basis: Basis,
    /// Which statements.
    pub scope: Scope,
    /// The line.
    pub line: Line,
    /// The value.
    pub value: f64,
    /// The account (or tag) read.
    pub account: String,
    /// The receipt it was filed in (two joined by `+` for a derived value).
    pub receipt: String,
    /// The receipt's day (Date32).
    pub available: i32,
    /// A later report's comparative figure.
    pub restated: bool,
    /// The fiscal year of the value's period where the source states one (DART's 기수).
    pub term: Option<i64>,
    /// The period end (Date32) of the report that filed it.
    pub source_end: i32,
    /// The fiscal year of the report that filed it (DART's 기수 of its own columns): one basis.
    pub source_term: Option<i64>,
    /// A derived value's two filed values.
    pub derivation: Option<String>,
}

/// What [`finish`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeriesReport {
    /// Revisions equal to the one before them, not kept.
    pub equal_revisions: usize,
    /// Second values of one receipt for one period and line, not kept.
    pub receipt_conflicts: usize,
    /// Derived revisions kept.
    pub derived: usize,
    /// Quarters with a cumulative value but no pair, by why (`no_earlier` · `term` · `gap` ·
    /// `basis` · `account`).
    pub unpaired: BTreeMap<&'static str, usize>,
}

impl SeriesReport {
    /// Adds `other`'s counts.
    pub fn add(&mut self, other: &SeriesReport) {
        self.equal_revisions += other.equal_revisions;
        self.receipt_conflicts += other.receipt_conflicts;
        self.derived += other.derived;
        for (why, n) in &other.unpaired {
            *self.unpaired.entry(why).or_default() += n;
        }
    }
}

type PeriodKey = (Scope, Line, Basis, i32, Option<i32>);

fn period_key(filed: &Filed) -> PeriodKey {
    (
        filed.scope,
        filed.line,
        filed.basis,
        filed.end,
        filed.quarter,
    )
}

/// The order a reader ranks one period's revisions in: the filing report's period, then the
/// receipt.
fn rank(filed: &Filed) -> (i32, i32, &str) {
    (filed.source_end, filed.available, filed.receipt.as_str())
}

/// The rows of one filer's filed values (module doc): the revisions kept and the derived three
/// months.
pub fn finish(mut filed: Vec<Filed>, report: &mut SeriesReport) -> Vec<Filed> {
    filed.sort_by(|a, b| (period_key(a), rank(a)).cmp(&(period_key(b), rank(b))));
    let mut kept: Vec<Filed> = Vec::with_capacity(filed.len());
    for value in filed {
        if let Some(previous) = kept
            .last()
            .filter(|previous| period_key(previous) == period_key(&value))
        {
            if previous.receipt == value.receipt {
                if previous.value != value.value {
                    report.receipt_conflicts += 1;
                }
                continue;
            }
            if previous.value == value.value {
                report.equal_revisions += 1;
                continue;
            }
        }
        kept.push(value);
    }
    let derived = derive(&kept, report);
    report.derived += derived.len();
    kept.extend(derived);
    kept
}

fn derive(kept: &[Filed], report: &mut SeriesReport) -> Vec<Filed> {
    // Per scope and flow line: the cumulative values by (fiscal year start, quarter), and which
    // quarters have a filed three months.
    let mut cumulative: BTreeMap<(Scope, Line, i32, i32), Vec<&Filed>> = BTreeMap::new();
    let mut filed_3m: BTreeMap<(Scope, Line, i32, i32), ()> = BTreeMap::new();
    for value in kept {
        if value.line.kind() != LineKind::Flow {
            continue;
        }
        let Some(start) = value.start else { continue };
        let quarter = match (value.basis, value.quarter) {
            (Basis::FiledAnnual, None) => 4,
            (Basis::FiledYtd, Some(q @ 2..=3)) => q,
            (Basis::Filed3m, Some(1)) => 1,
            (Basis::Filed3m, Some(q)) => {
                filed_3m.insert((value.scope, value.line, value.end, q), ());
                continue;
            }
            _ => continue,
        };
        cumulative
            .entry((value.scope, value.line, start, quarter))
            .or_default()
            .push(value);
    }
    let mut out = Vec::new();
    for ((scope, line, start, quarter), later) in &cumulative {
        if *quarter == 1 {
            continue;
        }
        let Some(end) = later.first().map(|value| value.end) else {
            continue;
        };
        if filed_3m.contains_key(&(*scope, *line, end, *quarter)) {
            continue;
        }
        let Some(earlier) = cumulative.get(&(*scope, *line, *start, quarter - 1)) else {
            *report.unpaired.entry("no_earlier").or_default() += 1;
            continue;
        };
        match pair(later, earlier) {
            Ok(values) => out.extend(values),
            Err(why) => *report.unpaired.entry(why).or_default() += 1,
        }
    }
    out
}

/// Of each basis (`source_term`), the latest receipt.
fn by_basis<'a>(revisions: &[&'a Filed]) -> BTreeMap<i64, &'a Filed> {
    let mut out: BTreeMap<i64, &'a Filed> = BTreeMap::new();
    for value in revisions {
        let Some(basis) = value.source_term else {
            continue;
        };
        if out.get(&basis).is_none_or(|held| rank(value) > rank(held)) {
            out.insert(basis, value);
        }
    }
    out
}

/// The derived revisions of `later − earlier` (module doc), or why the two are no pair.
fn pair(later: &[&Filed], earlier: &[&Filed]) -> Result<Vec<Filed>, &'static str> {
    let (Some(a), Some(b)) = (later.first(), earlier.first()) else {
        return Err("no_earlier");
    };
    if let (Some(x), Some(y)) = (a.term, b.term)
        && x != y
    {
        return Err("term");
    }
    if !QUARTER_GAP_DAYS.contains(&(a.end - b.end)) {
        return Err("gap");
    }
    let (later, earlier) = (by_basis(later), by_basis(earlier));
    let mut out: Vec<Filed> = Vec::new();
    let mut accounts_differ = false;
    for (basis, a) in &later {
        let Some(b) = earlier.get(basis) else {
            continue;
        };
        if a.account != b.account {
            accounts_differ = true;
            continue;
        }
        out.push(Filed {
            fiscal_year: a.fiscal_year,
            quarter: a.quarter.or(Some(4)),
            start: Some(b.end + 1),
            end: a.end,
            basis: Basis::Derived3m,
            scope: a.scope,
            line: a.line,
            value: a.value - b.value,
            account: a.account.clone(),
            receipt: format!("{}+{}", a.receipt, b.receipt),
            available: a.available.max(b.available),
            restated: a.restated || b.restated,
            term: a.term.or(b.term),
            source_end: a.source_end.max(b.source_end),
            source_term: Some(*basis),
            derivation: Some(format!(
                "{}:{}-{}:{}",
                a.basis.code(),
                a.receipt,
                b.basis.code(),
                b.receipt
            )),
        });
    }
    if out.is_empty() {
        return Err(if accounts_differ { "account" } else { "basis" });
    }
    out.sort_by(|x, y| rank(x).cmp(&rank(y)));
    out.dedup_by(|next, previous| next.value == previous.value);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Filed, SeriesReport, finish};
    use crate::statements::{Basis, Line, Scope};

    /// Day numbers of a December fiscal year 2025 (Date32 of 2025-03-31 … 2025-12-31).
    const Q1: i32 = 20_178;
    const H1: i32 = 20_269;
    const Q3: i32 = 20_361;
    const FY: i32 = 20_453;
    const START: i32 = 20_089;
    /// A year later.
    const YEAR: i32 = 365;

    /// A value of fiscal year 2025 (term 57) as its own report (basis 57) filed it.
    fn filed(
        basis: Basis,
        quarter: Option<i32>,
        start: i32,
        end: i32,
        value: f64,
        receipt: &str,
        available: i32,
    ) -> Filed {
        Filed {
            fiscal_year: 2025,
            quarter,
            start: Some(start),
            end,
            basis,
            scope: Scope::Cfs,
            line: Line::OperatingCashFlow,
            value,
            account: "ifrs-full_CashFlowsFromUsedInOperatingActivities".to_owned(),
            receipt: receipt.to_owned(),
            available,
            restated: false,
            term: Some(57),
            source_end: end,
            source_term: Some(57),
            derivation: None,
        }
    }

    /// The same value as the next year's report (basis 58) restates it.
    fn restated(value: Filed, amount: f64, receipt: &str, available: i32) -> Filed {
        Filed {
            value: amount,
            receipt: receipt.to_owned(),
            available,
            restated: true,
            source_end: value.end + YEAR,
            source_term: Some(58),
            ..value
        }
    }

    fn derived(rows: &[Filed]) -> Vec<(Option<i32>, f64, &str, i32)> {
        rows.iter()
            .filter(|row| row.basis == Basis::Derived3m)
            .map(|row| (row.quarter, row.value, row.receipt.as_str(), row.available))
            .collect()
    }

    /// A cash flow filed year to date: each later quarter's three months is the difference of
    /// two year-to-date values of one basis, the fourth the year less nine months. The next
    /// year's restated nine months meets only the next year's restated year (a second revision of
    /// the fourth quarter from the later of their receipts); without a restated half there is no
    /// restated third quarter.
    #[test]
    fn cumulative_values_of_one_basis_make_the_three_months() {
        let q3 = filed(Basis::FiledYtd, Some(3), START, Q3, 45.0, "q3", Q3 + 45);
        let fy = filed(Basis::FiledAnnual, None, START, FY, 70.0, "fy", FY + 80);
        let rows = vec![
            filed(Basis::Filed3m, Some(1), START, Q1, 10.0, "q1", Q1 + 45),
            filed(Basis::FiledYtd, Some(2), START, H1, 25.0, "h1", H1 + 45),
            restated(q3.clone(), 44.0, "q3b", Q3 + YEAR + 45),
            restated(fy.clone(), 71.0, "fyb", FY + YEAR + 80),
            q3,
            fy,
        ];
        let mut report = SeriesReport::default();
        let out = finish(rows, &mut report);
        assert_eq!(
            derived(&out),
            [
                (Some(2), 15.0, "h1+q1", H1 + 45),
                (Some(3), 20.0, "q3+h1", Q3 + 45),
                (Some(4), 25.0, "fy+q3", FY + 80),
                (Some(4), 27.0, "fyb+q3b", FY + YEAR + 80),
            ]
        );
        assert_eq!(report.derived, 4);
        let q4 = out.iter().find(|row| row.receipt == "fy+q3").expect("Q4");
        assert_eq!((q4.start, q4.end), (Some(Q3 + 1), FY));
        assert_eq!(
            q4.derivation.as_deref(),
            Some("FILED_ANNUAL:fy-FILED_YTD:q3")
        );
        let q4b = out.iter().find(|row| row.receipt == "fyb+q3b").expect("Q4");
        assert!(q4b.restated);
        assert_eq!(q4b.source_end, FY + YEAR);
    }

    /// A filed three months stands (no derivation of that quarter); a revision equal to the one
    /// before it is not kept; a value of another fiscal year (기수) is no pair.
    #[test]
    fn filed_quarters_stand_and_pairs_are_one_fiscal_year() {
        let q1 = filed(Basis::Filed3m, Some(1), START, Q1, 10.0, "q1", Q1 + 45);
        let rows = vec![
            filed(Basis::Filed3m, Some(2), Q1 + 1, H1, 15.0, "h1", H1 + 45),
            filed(Basis::FiledYtd, Some(2), START, H1, 25.0, "h1", H1 + 45),
            restated(q1.clone(), 10.0, "q1b", Q1 + YEAR + 45),
            q1,
            filed(Basis::FiledAnnual, None, START, FY, 70.0, "fy", FY + 80),
            Filed {
                term: Some(56),
                ..filed(Basis::FiledYtd, Some(3), START, Q3, 45.0, "q3", Q3 + 45)
            },
        ];
        let mut report = SeriesReport::default();
        let out = finish(rows, &mut report);
        assert!(derived(&out).is_empty());
        assert_eq!(report.equal_revisions, 1);
        assert_eq!(
            report.unpaired.get("term"),
            Some(&2),
            "the third quarter and the fourth"
        );
    }

    /// EPS and balances are never derived.
    #[test]
    fn per_share_values_are_not_derived() {
        let eps = |basis, quarter, end, value, receipt: &str| Filed {
            line: Line::EpsBasic,
            ..filed(basis, quarter, START, end, value, receipt, end + 45)
        };
        let rows = vec![
            eps(Basis::FiledYtd, Some(3), Q3, 900.0, "q3"),
            eps(Basis::FiledAnnual, None, FY, 1_200.0, "fy"),
        ];
        let mut report = SeriesReport::default();
        assert!(derived(&finish(rows, &mut report)).is_empty());
    }
}
