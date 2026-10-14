use std::path::PathBuf;

use super::{UsRun, fiscal_quarter, fiscal_year, instrument_rows, produce, year_end_month};
use crate::sec_facts::{self, FactRow};
use crate::statements::{self, Basis, Line, Scope, StatementRow, as_of, bucket_of, ttm};
use crate::time::parse_date;

fn d(text: &str) -> i32 {
    parse_date(text).expect("a date")
}

fn day(text: &str) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
}

/// A `us-gaap` fact of filing `accn` (fiscal year `fy`, received `filed`).
fn fact(
    tag: &str,
    start: Option<&str>,
    end: &str,
    value: f64,
    accn: &str,
    fy: i32,
    filed: &str,
) -> FactRow {
    FactRow {
        instrument_id: "TEST".to_owned(),
        cik: 1_234,
        taxonomy: "us-gaap".to_owned(),
        tag: tag.to_owned(),
        unit: if tag.starts_with("EarningsPerShare") {
            "USD/shares"
        } else {
            "USD"
        }
        .to_owned(),
        start: start.map(d),
        end: d(end),
        value,
        fy: Some(fy),
        fp: None,
        form: "10-Q".to_owned(),
        filed: d(filed),
        accn: accn.to_owned(),
        frame: None,
        fetched_at_ns: 1,
    }
}

const NI: &str = "NetIncomeLoss";
const OCF: &str = "NetCashProvidedByUsedInOperatingActivities";

/// A December filer's fiscal 2025: income filed per quarter, cash flow year to date, the year's
/// report, and the next year's report restating the year.
fn december() -> Vec<FactRow> {
    vec![
        fact(
            NI,
            Some("2025-01-01"),
            "2025-03-31",
            10.0,
            "q1",
            2025,
            "2025-04-30",
        ),
        fact(
            NI,
            Some("2025-04-01"),
            "2025-06-30",
            12.0,
            "q2",
            2025,
            "2025-07-30",
        ),
        fact(
            NI,
            Some("2025-07-01"),
            "2025-09-30",
            14.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        fact(
            NI,
            Some("2025-01-01"),
            "2025-09-30",
            36.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        // A trailing twelve months a 10-Q states: not the fiscal year.
        fact(
            NI,
            Some("2024-10-01"),
            "2025-09-30",
            47.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        fact(
            NI,
            Some("2025-01-01"),
            "2025-12-31",
            50.0,
            "fy",
            2025,
            "2026-02-20",
        ),
        fact(
            NI,
            Some("2025-01-01"),
            "2025-12-31",
            49.0,
            "fy2",
            2026,
            "2027-02-20",
        ),
        fact(
            NI,
            Some("2026-01-01"),
            "2026-12-31",
            60.0,
            "fy2",
            2026,
            "2027-02-20",
        ),
        fact(
            OCF,
            Some("2025-01-01"),
            "2025-03-31",
            20.0,
            "q1",
            2025,
            "2025-04-30",
        ),
        fact(
            OCF,
            Some("2025-01-01"),
            "2025-06-30",
            45.0,
            "q2",
            2025,
            "2025-07-30",
        ),
        fact(
            OCF,
            Some("2025-01-01"),
            "2025-09-30",
            70.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        fact(
            OCF,
            Some("2025-01-01"),
            "2025-12-31",
            100.0,
            "fy",
            2025,
            "2026-02-20",
        ),
        // Six months ending at a third quarter's end: another calendar's period.
        fact(
            OCF,
            Some("2025-04-01"),
            "2025-09-30",
            50.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        // Two months: no band.
        fact(
            OCF,
            Some("2025-08-01"),
            "2025-09-30",
            5.0,
            "q3",
            2025,
            "2025-10-30",
        ),
        fact(
            "PaymentsToAcquirePropertyPlantAndEquipment",
            Some("2025-01-01"),
            "2025-12-31",
            -40.0,
            "fy",
            2025,
            "2026-02-20",
        ),
        fact(
            "StockholdersEquity",
            None,
            "2025-06-30",
            300.0,
            "q2",
            2025,
            "2025-07-30",
        ),
        fact(
            "StockholdersEquity",
            None,
            "2025-12-31",
            320.0,
            "fy",
            2025,
            "2026-02-20",
        ),
    ]
}

fn rows(facts: &[FactRow]) -> (Vec<StatementRow>, UsRun) {
    let mut run = UsRun::default();
    let rows = instrument_rows("TEST", facts, 9, &mut run).expect("rows");
    (rows, run)
}

fn of(rows: &[StatementRow], line: Line) -> Vec<&StatementRow> {
    rows.iter().filter(|row| row.line == line).collect()
}

/// The labels come from the period's end and the year-end month (the SEC normalizer's rule): a
/// December year, a June year (MSFT: its September quarter is the next fiscal year's first), a
/// 52/53-week January year (NVDA: a late-April end is the first quarter).
#[test]
fn labels_follow_the_fiscal_year_end_month() {
    assert_eq!(fiscal_year(day("2025-03-31"), 12), 2025);
    assert_eq!(fiscal_quarter(day("2025-03-31"), 12), 1);
    assert_eq!(fiscal_quarter(day("2025-12-31"), 12), 4);
    assert_eq!(fiscal_year(day("2024-09-30"), 6), 2025);
    assert_eq!(fiscal_quarter(day("2024-09-30"), 6), 1);
    assert_eq!(fiscal_quarter(day("2024-12-31"), 6), 2);
    assert_eq!(fiscal_year(day("2025-06-30"), 6), 2025);
    assert_eq!(fiscal_year(day("2025-04-27"), 1), 2026);
    assert_eq!(fiscal_quarter(day("2025-04-27"), 1), 1);
    assert_eq!(fiscal_quarter(day("2025-10-26"), 1), 3);
    assert_eq!(fiscal_year(day("2026-01-25"), 1), 2026);
    let facts = december();
    let refs: Vec<&FactRow> = facts.iter().collect();
    assert_eq!(year_end_month(&refs), Some(12));
}

/// Income filed per quarter stands; the fourth quarter is the year less nine months (one basis);
/// the next year's report restates the year (a second revision a later reader takes); cash flow
/// filed year to date gives every later quarter's three months; outflows are magnitudes, balances
/// labelled by quarter (none at the year's end); a twelve months that is not the fiscal year, a
/// year to date ending at another quarter and a period of no band are left out.
#[test]
fn a_december_filer_makes_its_quarters_and_revisions() {
    let (rows, run) = rows(&december());
    let income = of(&rows, Line::NetIncomeControlling);
    let filed_3m: Vec<(Option<i32>, f64)> = income
        .iter()
        .filter(|row| row.basis == Basis::Filed3m)
        .map(|row| (row.fiscal_quarter, row.value))
        .collect();
    assert_eq!(
        filed_3m,
        [(Some(1), 10.0), (Some(2), 12.0), (Some(3), 14.0)]
    );
    let q4: Vec<&&StatementRow> = income
        .iter()
        .filter(|row| row.basis == Basis::Derived3m)
        .collect();
    assert_eq!(
        q4.len(),
        1,
        "the restated year has no restated nine months to pair"
    );
    assert_eq!(q4[0].value, 14.0);
    assert_eq!(q4[0].fiscal_quarter, Some(4));
    assert_eq!(q4[0].fiscal_year, 2025);
    assert_eq!(q4[0].period_start, Some(d("2025-10-01")));
    assert_eq!(q4[0].source_revision, "fy+q3");
    let year: Vec<(f64, bool, i32)> = income
        .iter()
        .filter(|row| row.basis == Basis::FiledAnnual && row.fiscal_year == 2025)
        .map(|row| (row.value, row.restated, row.source_period_end))
        .collect();
    assert_eq!(
        year,
        [
            (50.0, false, d("2025-12-31")),
            (49.0, true, d("2026-12-31"))
        ]
    );
    assert_eq!(of(&rows, Line::NetIncome).len(), income.len());
    let cash: Vec<(Option<i32>, f64)> = of(&rows, Line::OperatingCashFlow)
        .iter()
        .filter(|row| row.basis == Basis::Derived3m)
        .map(|row| (row.fiscal_quarter, row.value))
        .collect();
    assert_eq!(cash, [(Some(2), 25.0), (Some(3), 25.0), (Some(4), 30.0)]);
    assert_eq!(of(&rows, Line::CapexPpe)[0].value, 40.0);
    let equity: Vec<(Option<i32>, f64)> = of(&rows, Line::EquityControlling)
        .iter()
        .map(|row| (row.fiscal_quarter, row.value))
        .collect();
    assert_eq!(equity, [(Some(2), 300.0), (None, 320.0)]);
    assert!(rows.iter().all(|row| row.scope == Scope::UsGaap
        && row.currency == "USD"
        && row.issuer_code == "1234"
        && row.source_account.starts_with("us-gaap:")));
    // Twice: the parent's net income and the whole both read `NetIncomeLoss` here.
    assert_eq!(run.skipped.get("annual_not_fiscal_year"), Some(&2));
    assert_eq!(
        run.skipped.get("ytd_end_contradicts_fiscal_calendar"),
        Some(&1)
    );
    assert_eq!(run.skipped.get("duration_outside_bands"), Some(&1));

    // A reader before the restatement takes the year as first filed, after it the restated one;
    // the trailing twelve months chains the four quarters.
    let seen =
        |on: &str| -> Vec<StatementRow> { as_of(&rows, d(on)).into_iter().cloned().collect() };
    let year_on = |on: &str| {
        seen(on)
            .into_iter()
            .find(|row| {
                row.line == Line::NetIncomeControlling
                    && row.basis == Basis::FiledAnnual
                    && row.fiscal_year == 2025
            })
            .map(|row| row.value)
    };
    assert_eq!(year_on("2026-03-01"), Some(50.0));
    assert_eq!(year_on("2027-03-01"), Some(49.0));
    let before = seen("2026-03-01");
    let refs: Vec<&StatementRow> = before.iter().collect();
    let twelve = ttm(&refs, Line::NetIncomeControlling, Scope::UsGaap).expect("four quarters");
    assert_eq!(twelve.value, 50.0);
    assert_eq!(twelve.through, (2025, 4));
}

/// A 52/53-week January year (NVDA-like): quarters of 90–98 days, the fourth from the year less
/// nine months — all labelled the fiscal year the January end falls in.
#[test]
fn a_fifty_two_week_january_year_derives_its_fourth_quarter() {
    let facts = vec![
        fact(
            NI,
            Some("2025-01-27"),
            "2025-04-27",
            20.0,
            "a",
            2026,
            "2025-05-28",
        ),
        fact(
            NI,
            Some("2025-04-28"),
            "2025-08-03",
            25.0,
            "b",
            2026,
            "2025-08-27",
        ),
        fact(
            NI,
            Some("2025-08-04"),
            "2025-10-26",
            27.0,
            "c",
            2026,
            "2025-11-19",
        ),
        fact(
            NI,
            Some("2025-01-27"),
            "2025-10-26",
            72.0,
            "c",
            2026,
            "2025-11-19",
        ),
        fact(
            NI,
            Some("2025-01-27"),
            "2026-01-25",
            100.0,
            "k",
            2026,
            "2026-02-25",
        ),
    ];
    let (rows, _) = rows(&facts);
    let income = of(&rows, Line::NetIncomeControlling);
    let labels: Vec<(i32, Option<i32>, f64)> = income
        .iter()
        .filter(|row| row.basis.is_three_months())
        .map(|row| (row.fiscal_year, row.fiscal_quarter, row.value))
        .collect();
    assert_eq!(
        labels,
        [
            (2026, Some(1), 20.0),
            (2026, Some(2), 25.0),
            (2026, Some(3), 27.0),
            (2026, Some(4), 28.0)
        ]
    );
}

/// A period takes the first tag that states it: a filer that moved from `Revenues` to the
/// contract-revenue tag keeps each period once, of the tag in front.
#[test]
fn a_period_takes_the_first_tag_that_states_it() {
    let revenue = "RevenueFromContractWithCustomerExcludingAssessedTax";
    let mut facts = december();
    facts.extend([
        fact(
            revenue,
            Some("2025-01-01"),
            "2025-12-31",
            900.0,
            "fy",
            2025,
            "2026-02-20",
        ),
        fact(
            "Revenues",
            Some("2025-01-01"),
            "2025-12-31",
            905.0,
            "fy",
            2025,
            "2026-02-20",
        ),
        fact(
            "Revenues",
            Some("2024-01-01"),
            "2024-12-31",
            800.0,
            "fy",
            2025,
            "2026-02-20",
        ),
    ]);
    let (rows, _) = rows(&facts);
    let mut years: Vec<(i32, f64, &str)> = of(&rows, Line::Revenue)
        .iter()
        .map(|row| (row.fiscal_year, row.value, row.source_account.as_str()))
        .collect();
    years.sort_by_key(|(year, ..)| *year);
    assert_eq!(
        years,
        [
            (2024, 800.0, "us-gaap:Revenues"),
            (
                2025,
                900.0,
                "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax"
            ),
        ]
    );
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-us-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The run reads the facts' bucket and commits the statements' bucket of the same number; a
/// second run over the same facts writes nothing.
#[test]
fn the_run_turns_a_facts_bucket_into_a_statements_bucket() {
    let tmp = TempDir::new("produce");
    let bucket = bucket_of("TEST");
    sec_facts::commit(&tmp.0, bucket, december()).expect("facts");
    let run = produce(&tmp.0, 9, true).expect("run");
    assert_eq!(
        (run.buckets, run.instruments, run.without_year_end),
        (1, 1, 0)
    );
    assert_eq!(run.commits.len(), 1);
    assert!(run.commits[0].written);
    let read = statements::read(&tmp.0, "US", &["TEST"])
        .expect("read")
        .expect("rows");
    assert_eq!(read["TEST"].len(), run.rows);
    let again = produce(&tmp.0, 10, true).expect("run");
    assert!(
        !again.commits[0].written,
        "unchanged content, another clock"
    );
}
