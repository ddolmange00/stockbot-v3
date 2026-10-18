//! The KR statements over real cached responses (`tests/statements_kr.json`: public filings of
//! 010130 고려아연 — December, consolidated, the four 2025 reports and the 2024 annual, the 2024
//! one and the 2025 third quarter corrected in 2026; 289080 — fiscal year ending in March, the
//! first three quarters of term 19 and its annual; 000540 흥국화재 — an insurer, separate
//! statements), each kept to the rows the mapping reads. Expected values read off the responses
//! by hand (Python, 2026-10-14).

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use serde_json::json;

use super::{
    Filings, KrRun, Report, TreasuryRead, instrument_rows, key_parts, make, parse_report,
    parse_treasury, term_of, treasury_key,
};
use crate::statements::{Basis, Line, Scope, StatementRow, as_of, ttm};
use crate::time::date32;

fn day(y: i32, m: u32, d: u32) -> i32 {
    date32(NaiveDate::from_ymd_opt(y, m, d).expect("a date"))
}

fn fixture() -> BTreeMap<String, serde_json::Value> {
    let path = format!("{}/tests/statements_kr.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).expect("the fixture")
}

/// The fixture's reports of `corp`, oldest receipt first.
fn reports(corp: &str) -> Vec<Report> {
    let mut out: Vec<Report> = fixture()
        .into_iter()
        .filter(|(key, _)| key.contains(&format!("_{corp}_")))
        .map(|(key, record)| {
            parse_report(&key, &record.to_string())
                .expect("readable")
                .expect("data")
        })
        .collect();
    out.sort_by(|a, b| (a.received, &a.receipt).cmp(&(b.received, &b.receipt)));
    out
}

fn filings(corp: &str) -> Filings {
    Filings {
        reports: reports(corp),
        treasury: Vec::new(),
    }
}

fn made(corp: &str, fiscal_month: u32) -> (Vec<StatementRow>, KrRun) {
    let mut run = KrRun::default();
    let rows = instrument_rows("X", corp, &filings(corp), fiscal_month, 1, &mut run);
    (rows, run)
}

/// The rows of one period and line.
fn of(
    rows: &[StatementRow],
    line: Line,
    basis: Basis,
    end: i32,
    quarter: Option<i32>,
) -> Vec<&StatementRow> {
    rows.iter()
        .filter(|row| {
            row.line == line
                && row.basis == basis
                && row.period_end == end
                && row.fiscal_quarter == quarter
        })
        .collect()
}

/// The one row of one period and line.
fn one(
    rows: &[StatementRow],
    line: Line,
    basis: Basis,
    end: i32,
    quarter: Option<i32>,
) -> &StatementRow {
    let found = of(rows, line, basis, end, quarter);
    assert_eq!(
        found.len(),
        1,
        "{} {end} {quarter:?}: {found:?}",
        line.code()
    );
    found[0]
}

const ZINC: &str = "00102858";

#[test]
fn keys_terms_and_amounts_parse() {
    assert_eq!(term_of("제 50 기 3분기말"), Some(50));
    assert_eq!(term_of("제 80 기"), Some(80));
    assert_eq!(term_of("당기"), None);
    let (corp, year, kind, scope) = key_parts("financial_00102858_2025_11014_CFS").expect("a key");
    assert_eq!(
        (corp.as_str(), year, kind, scope),
        ("00102858", 2025, super::ReportKind::Q3, Scope::Cfs)
    );
    assert!(key_parts("financial_00102858_2025_11099_CFS").is_none());
    assert!(key_parts("governance_00102858_2025").is_none());
}

/// A synthetic response: no data, two currencies, two values of one id, a row without an id read
/// by its name, a row with a detail not read, an outflow's magnitude.
#[test]
fn a_response_is_read_by_its_rows() {
    let key = "financial_00000001_2025_11011_CFS";
    let row = |div: &str, id: &str, name: &str, amount: &str, currency: &str| {
        json!({"rcept_no": "20260310000001", "sj_div": div, "account_id": id, "account_nm": name,
               "account_detail": "-", "thstrm_nm": "제 9 기", "thstrm_amount": amount,
               "currency": currency})
    };
    let record = |rows: Vec<serde_json::Value>| {
        json!({"request": {}, "payload": {"status": "000", "list": rows}}).to_string()
    };
    assert_eq!(
        parse_report(
            key,
            &json!({"payload": {"status": "013", "message": "no data"}}).to_string()
        ),
        Ok(None)
    );
    assert_eq!(
        parse_report(
            key,
            &record(vec![
                row("CIS", "ifrs-full_Revenue", "매출", "1", "KRW"),
                row("CIS", "ifrs-full_CostOfSales", "매출원가", "1", "USD"),
            ])
        ),
        Err("currency")
    );
    let mut detailed = row("BS", "ifrs-full_Inventories", "재고자산", "7", "KRW");
    detailed["account_detail"] = json!("자본 [구성요소]");
    let report = parse_report(
        key,
        &record(vec![
            row("CIS", "-표준계정코드 미사용-", " 매출액 ", "1,000", "KRW"),
            row("CIS", "ifrs-full_CostOfSales", "매출원가", "600", "KRW"),
            row("IS", "ifrs-full_CostOfSales", "매출원가", "650", "KRW"),
            row(
                "CF",
                "ifrs-full_PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
                "유형자산의 취득",
                "-300",
                "KRW",
            ),
            row("CIS", "ifrs-full_UnknownLine", "기타", "5", "KRW"),
            detailed,
        ]),
    )
    .expect("readable")
    .expect("data");
    assert_eq!((report.term, report.received), (Some(9), day(2026, 3, 10)));
    assert_eq!(
        report.accounts.len(),
        4,
        "the unknown id and the detail row are not kept"
    );
    let mut run = KrRun::default();
    let filings = Filings {
        reports: vec![report],
        treasury: Vec::new(),
    };
    let rows = instrument_rows("X", "00000001", &filings, 12, 1, &mut run);
    let fy = day(2025, 12, 31);
    let revenue = one(&rows, Line::Revenue, Basis::FiledAnnual, fy, None);
    assert_eq!(
        (revenue.value, revenue.source_account.as_str()),
        (1_000.0, "name:매출액")
    );
    assert_eq!(
        one(&rows, Line::CapexPpe, Basis::FiledAnnual, fy, None).value,
        300.0
    );
    assert!(of(&rows, Line::CostOfSales, Basis::FiledAnnual, fy, None).is_empty());
    assert_eq!(run.ambiguous.get("cost_of_sales"), Some(&1));
    assert!(of(&rows, Line::Inventory, Basis::Balance, fy, None).is_empty());
}

/// 고려아연 2025: the filed three months of the income statement, the fourth quarter the year
/// less nine months (available from the later receipt, the corrected third quarter's), the cash
/// flow's quarters from its year-to-date values, the trailing twelve months of operating profit =
/// the year.
#[test]
fn the_december_quarters_and_the_fourth() {
    let (rows, run) = made(ZINC, 12);
    let op =
        |end: i32, q: i32| one(&rows, Line::OperatingProfit, Basis::Filed3m, end, Some(q)).value;
    assert_eq!(op(day(2025, 3, 31), 1), 271_105_783_093.0);
    assert_eq!(op(day(2025, 6, 30), 2), 258_885_283_093.0);
    assert_eq!(op(day(2025, 9, 30), 3), 273_406_534_801.0);
    let q4 = one(
        &rows,
        Line::OperatingProfit,
        Basis::Derived3m,
        day(2025, 12, 31),
        Some(4),
    );
    assert_eq!(q4.value, 428_529_174_804.0);
    assert_eq!(
        (q4.fiscal_year, q4.period_start, q4.available_date),
        (2025, Some(day(2025, 10, 1)), day(2026, 8, 13))
    );
    assert_eq!(
        q4.derivation.as_deref(),
        Some("FILED_ANNUAL:20260601001725-FILED_YTD:20260813001721")
    );
    let ocf = |basis: Basis, end: i32, q: i32| {
        one(&rows, Line::OperatingCashFlow, basis, end, Some(q)).value
    };
    assert_eq!(ocf(Basis::Filed3m, day(2025, 3, 31), 1), -468_357_495_786.0);
    assert_eq!(
        ocf(Basis::Derived3m, day(2025, 6, 30), 2),
        -174_005_711_024.0
    );
    assert_eq!(
        ocf(Basis::Derived3m, day(2025, 9, 30), 3),
        124_098_712_570.0
    );
    assert_eq!(
        ocf(Basis::Derived3m, day(2025, 12, 31), 4),
        -109_946_227_713.0
    );
    let seen = as_of(&rows, day(2026, 10, 14));
    let trailing = ttm(&seen, Line::OperatingProfit, Scope::Cfs).expect("four quarters");
    assert_eq!(trailing.value, 1_231_926_775_791.0);
    assert_eq!(trailing.through, (2025, 4));
    assert!(
        ttm(
            &as_of(&rows, day(2026, 7, 1)),
            Line::OperatingProfit,
            Scope::Cfs
        )
        .is_none()
    );
    let capex = one(
        &rows,
        Line::CapexPpe,
        Basis::FiledAnnual,
        day(2025, 12, 31),
        None,
    );
    assert_eq!(
        (capex.value, capex.source_account.as_str()),
        (
            889_578_561_811.0,
            "ifrs-full_PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities"
        )
    );
    assert_eq!(
        one(
            &rows,
            Line::EpsBasic,
            Basis::FiledAnnual,
            day(2025, 12, 31),
            None
        )
        .value,
        42_566.0
    );
    assert!(
        rows.iter()
            .all(|row| !(row.line == Line::EpsBasic && row.basis == Basis::Derived3m))
    );
    let equity = |end: i32, q: Option<i32>| {
        one(&rows, Line::EquityControlling, Basis::Balance, end, q).value
    };
    assert_eq!(equity(day(2025, 9, 30), Some(3)), 7_602_168_290_321.0);
    assert_eq!(equity(day(2025, 12, 31), None), 10_937_740_250_977.0);
    assert_eq!(run.series.receipt_conflicts, 0);
}

/// 고려아연's 2024 controlling net income: 300.8 bn as its 2024 annual filed it (corrected
/// 2026-08-13), 190.9 bn as the 2025 annual (2026-06-01) restates it. A reader takes the newer
/// report's basis even after the older report's correction; before either receipt, nothing.
#[test]
fn a_newer_reports_restatement_outranks_an_older_reports_correction() {
    let (rows, _) = made(ZINC, 12);
    let fy2024 = day(2024, 12, 31);
    let revisions = of(
        &rows,
        Line::NetIncomeControlling,
        Basis::FiledAnnual,
        fy2024,
        None,
    );
    assert_eq!(revisions.len(), 2);
    let seen = |on: i32| {
        as_of(&rows, on)
            .into_iter()
            .find(|row| {
                row.line == Line::NetIncomeControlling
                    && row.basis == Basis::FiledAnnual
                    && row.period_end == fy2024
            })
            .map(|row| (row.value, row.restated))
    };
    assert_eq!(seen(day(2026, 5, 1)), None);
    assert_eq!(seen(day(2026, 7, 1)), Some((190_929_712_012.0, true)));
    assert_eq!(seen(day(2026, 9, 1)), Some((190_929_712_012.0, true)));
    let filed = revisions
        .iter()
        .find(|row| !row.restated)
        .expect("as filed");
    assert_eq!(
        (filed.value, filed.available_date),
        (300_817_351_283.0, day(2026, 8, 13))
    );
}

/// 289080, fiscal year ending in March: term 19's first three quarters are labelled 2024
/// (Jun–Dec 2024), its year 2025 (to 2025-03-31); the fourth quarter (Jan–Mar 2025) is the year
/// less the nine months to December. Read with a December fiscal month instead, the terms keep
/// them apart: no fourth quarter, never a wrong one.
#[test]
fn a_march_fiscal_year_pairs_by_its_term() {
    let (rows, _) = made("00599151", 3);
    let q4 = |line: Line| one(&rows, line, Basis::Derived3m, day(2025, 3, 31), Some(4));
    let revenue = q4(Line::Revenue);
    assert_eq!(
        (revenue.value, revenue.fiscal_year, revenue.period_start),
        (3_601_428_098.0, 2025, Some(day(2025, 1, 1)))
    );
    assert_eq!(q4(Line::NetIncome).value, -3_926_277_939.0);
    let (wrong, run) = made("00599151", 12);
    assert!(
        wrong
            .iter()
            .all(|row| !(row.line == Line::Revenue && row.fiscal_quarter == Some(4)))
    );
    assert!(run.series.unpaired.get("term").is_some_and(|n| *n > 0));
}

/// 흥국화재 (an insurer, separate statements): no revenue line is filed, so none is written; its
/// interest expense, combined depreciation, borrowing flows (bond proceeds less repayments, an
/// empty proceeds cell no value) and intangibles with goodwill are.
#[test]
fn an_insurers_separate_statements() {
    let (rows, _) = made("00103176", 12);
    let fy = day(2025, 12, 31);
    assert!(rows.iter().all(|row| row.scope == Scope::Ofs));
    assert!(rows.iter().all(|row| row.line != Line::Revenue));
    assert!(
        rows.iter()
            .all(|row| row.line != Line::NetIncomeControlling)
    );
    assert_eq!(
        one(&rows, Line::InterestExpense, Basis::FiledAnnual, fy, None).value,
        20_504_000_000.0
    );
    assert_eq!(
        one(
            &rows,
            Line::DepreciationAmortisation,
            Basis::FiledAnnual,
            fy,
            None
        )
        .value,
        29_335_000_000.0
    );
    let borrowing = one(&rows, Line::BorrowingNet, Basis::FiledAnnual, fy, None);
    assert_eq!(
        (borrowing.value, borrowing.source_account.as_str()),
        (
            -150_000_000_000.0,
            "borrowing:ifrs-full_RepaymentsOfBondsNotesAndDebentures"
        )
    );
    let before = one(
        &rows,
        Line::BorrowingNet,
        Basis::FiledAnnual,
        day(2024, 12, 31),
        None,
    );
    assert_eq!((before.value, before.restated), (99_202_000_000.0, true));
    let intangibles = one(&rows, Line::Intangibles, Basis::Balance, fy, None);
    assert_eq!(
        (intangibles.value, intangibles.source_account.as_str()),
        (38_378_000_000.0, "ifrs-full_IntangibleAssetsAndGoodwill")
    );
}

/// The run groups instruments by bucket: a preferred share gets its filer's rows beside the
/// common; one without a fiscal month is counted, not written; a filer with no report writes
/// nothing.
#[test]
fn instruments_get_their_filers_rows_by_bucket() {
    let mut by_corp: HashMap<String, Filings> = HashMap::new();
    by_corp.insert(ZINC.to_owned(), filings(ZINC));
    let instruments: BTreeMap<String, String> = [
        ("010130", ZINC),
        ("010135", ZINC),
        ("010139", ZINC),
        ("999990", "00000009"),
    ]
    .into_iter()
    .map(|(i, c)| (i.to_owned(), c.to_owned()))
    .collect();
    let months: HashMap<String, u32> = [("010130", 12), ("010135", 12), ("999990", 12)]
        .into_iter()
        .map(|(i, m)| (i.to_owned(), m))
        .collect();
    let mut run = KrRun::default();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    make(
        &by_corp,
        &instruments,
        &months,
        7,
        &mut run,
        |bucket, rows, _| {
            for row in rows {
                assert_eq!(crate::statements::bucket_of(&row.instrument_id), bucket);
                assert_eq!(row.issuer_code, ZINC);
                *seen.entry(row.instrument_id).or_default() += 1;
            }
            Ok(())
        },
    )
    .expect("made");
    assert_eq!(seen.len(), 2);
    assert_eq!(seen.get("010130"), seen.get("010135"));
    assert_eq!(
        (
            run.instruments,
            run.instruments_without_fiscal_month,
            run.filers
        ),
        (2, 1, 1)
    );
}

/// The real treasury-stock responses (`tests/statements_kr_treasury.json`, fetched 2026-10-14):
/// 005930's annual — the common total's period-end count at its settlement date, one `ISSUER`
/// count row (the preferred total and the methods' rows not read); 010130's third quarter and
/// 289080's annual — every cell `-`, not stated (never a zero). Synthetic: numbers without a
/// common total, or two different totals, are unreadable; status 013 is no data.
#[test]
fn a_treasury_report_is_the_common_total_and_a_dash_table_is_not_stated() {
    let path = format!(
        "{}/tests/statements_kr_treasury.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let fixture: BTreeMap<String, serde_json::Value> =
        serde_json::from_str(&text).expect("the fixture");
    let read = |key: &str| parse_treasury(key, &fixture[key].to_string());
    let samsung = match read("treasury_00126380_2025_11011") {
        Ok(TreasuryRead::Held(report)) => report,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        (samsung.common, samsung.settled, samsung.received),
        (91_828_987.0, Some(day(2025, 12, 31)), day(2026, 3, 10))
    );
    // 29,700,000 + 118,314,495 acquired − 6,040,880 disposed − 50,144,628 retired = 91,828,987.
    assert_eq!(samsung.retired_common, Some(50_144_628.0));
    assert_eq!(
        read("treasury_00102858_2025_11014"),
        Ok(TreasuryRead::NotStated)
    );
    assert_eq!(
        read("treasury_00599151_2025_11011"),
        Ok(TreasuryRead::NotStated)
    );
    assert_eq!(
        treasury_key("00126380", 2025, super::ReportKind::Annual),
        "treasury_00126380_2025_11011"
    );
    let filings = Filings {
        reports: Vec::new(),
        treasury: vec![samsung],
    };
    let mut run = KrRun::default();
    let rows = instrument_rows("005930", "00126380", &filings, 12, 1, &mut run);
    let held = one(
        &rows,
        Line::TreasurySharesCommon,
        Basis::Balance,
        day(2025, 12, 31),
        None,
    );
    assert_eq!(
        (held.value, held.scope, held.currency.as_str()),
        (91_828_987.0, Scope::Issuer, "SHARES")
    );
    let retired = one(
        &rows,
        Line::TreasuryRetiredCommon,
        Basis::FiledAnnual,
        day(2025, 12, 31),
        None,
    );
    assert_eq!(
        (
            retired.value,
            retired.scope,
            retired.currency.as_str(),
            retired.period_start
        ),
        (50_144_628.0, Scope::Issuer, "SHARES", Some(day(2025, 1, 1)))
    );
    let key = "treasury_00000001_2025_11011";
    let row = |m1: &str, kind: &str, end: &str| {
        json!({"rcept_no": "20260310000001", "acqs_mth1": m1, "stock_knd": kind,
               "trmend_qy": end, "stlm_dt": "2025-12-31"})
    };
    let record = |rows: Vec<serde_json::Value>| {
        json!({"request": {}, "payload": {"status": "000", "list": rows}}).to_string()
    };
    assert_eq!(
        parse_treasury(key, &record(vec![row("기타취득", "보통주", "5")])),
        Err("treasury_total")
    );
    assert_eq!(
        parse_treasury(
            key,
            &record(vec![row("총계", "보통주", "5"), row("총계", "보통주", "6")])
        ),
        Err("treasury_total")
    );
    match parse_treasury(key, &record(vec![row("총계", "보통주", "0")])) {
        Ok(TreasuryRead::Held(report)) => assert_eq!(report.common, 0.0, "a stated zero"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        parse_treasury(key, &json!({"payload": {"status": "013"}}).to_string()),
        Ok(TreasuryRead::NoData)
    );
}

/// DART may answer another report for one not filed: rows of another report code or business
/// year than the key's are refused (the Python loader's rule), never read as the report asked.
#[test]
fn another_reports_rows_are_refused() {
    let record = json!({"request": {}, "payload": {"status": "000", "list": [
        {"rcept_no": "20251114000001", "reprt_code": "11014", "bsns_year": "2025", "sj_div": "CIS",
         "account_id": "ifrs-full_Revenue", "account_nm": "매출", "account_detail": "-",
         "thstrm_nm": "제 9 기 3분기", "thstrm_amount": "1", "currency": "KRW"}
    ]}})
    .to_string();
    assert_eq!(
        parse_report("financial_00000001_2025_11011_CFS", &record),
        Err("report_mismatch")
    );
    assert_eq!(
        parse_report("financial_00000001_2024_11014_CFS", &record),
        Err("report_mismatch")
    );
    assert!(matches!(
        parse_report("financial_00000001_2025_11014_CFS", &record),
        Ok(Some(_))
    ));
}
