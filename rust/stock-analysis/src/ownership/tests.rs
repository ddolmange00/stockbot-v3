use serde_json::json;

use super::form4::{Filing, Owner, Transaction};
use super::{Kind, OwnershipRow, batch, dart, day_after_ns, form4, rows_of};

fn d(text: &str) -> i32 {
    crate::time::parse_date(text).expect("a date")
}

/// The fixture of `tests/unit/test_dart_governance_events.py` (`elestock` · `majorstock` rows as
/// OpenDART answers them).
fn elestock() -> serde_json::Value {
    json!({"status": "000", "list": [
        {"rcept_no": "20240807000304", "rcept_dt": "2024-08-07", "corp_code": "00126380",
         "corp_name": "삼성전자", "repror": "정용준", "isu_exctv_rgist_at": "비등기임원",
         "isu_exctv_ofcps": "부사장", "isu_main_shrholdr": "-",
         "sp_stock_lmp_cnt": "2,000", "sp_stock_lmp_irds_cnt": "1,000",
         "sp_stock_lmp_rate": "0", "sp_stock_lmp_irds_rate": "0"},
        {"rcept_no": "20260731000755", "rcept_dt": "2026-07-31", "corp_code": "00126380",
         "corp_name": "삼성전자", "repror": "노태문", "isu_exctv_rgist_at": "등기임원",
         "isu_exctv_ofcps": "대표사장", "isu_main_shrholdr": "-",
         "sp_stock_lmp_cnt": "124,280", "sp_stock_lmp_irds_cnt": "3,045",
         "sp_stock_lmp_rate": "0.00", "sp_stock_lmp_irds_rate": "0.00"},
        {"rcept_no": "", "repror": "번호 없음"}
    ]})
}

/// An insider report: its holding and change, the role from 등기여부 · 직위 (a `-` field left
/// out), the receipt's day, available from the next day; a row without a receipt is not read.
#[test]
fn elestock_reports_are_insider_rows() {
    let rows = dart::elestock_rows(&elestock(), "005930", "elestock_00126380", 7);
    assert_eq!(rows.len(), 2);
    let latest = &rows[1];
    assert_eq!(
        (
            latest.kind,
            latest.receipt_no.as_str(),
            latest.reporter.as_str(),
            latest.role.as_deref(),
        ),
        (
            Kind::Insider,
            "20260731000755",
            "노태문",
            Some("등기임원 · 대표사장")
        )
    );
    assert_eq!(
        (
            latest.shares_change,
            latest.shares_after,
            latest.holding_pct
        ),
        (Some(3_045.0), Some(124_280.0), Some(0.0))
    );
    assert_eq!(latest.filed_on, d("2026-07-31"));
    assert_eq!(latest.available_at_ns, day_after_ns(d("2026-07-31")));
    assert_eq!(
        (latest.market.as_str(), latest.source_id.as_str()),
        ("KR", "dart_elestock")
    );
}

/// A 5 %+ holder's report: the holding, its change, the report's type and reason.
#[test]
fn majorstock_reports_are_major_holder_rows() {
    let payload = json!({"status": "000", "list": [{
        "rcept_no": "20260731000779", "rcept_dt": "2026-07-31", "corp_code": "00126380",
        "corp_name": "삼성전자", "report_tp": "일반", "repror": "삼성물산",
        "stkqy": "1,151,275,799", "stkqy_irds": "-99,646", "stkrt": "19.69",
        "stkrt_irds": "-0.00", "ctr_stkqy": "39,580,000", "ctr_stkrt": "0.68",
        "report_resn": "- 보유주식수 변동\n- 보유주식등에 관한 계약의 변경"
    }]});
    let rows = dart::majorstock_rows(&payload, "005930", "majorstock_00126380", 7);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(
        (row.kind, row.reporter.as_str(), row.report_type.as_deref()),
        (Kind::MajorHolder, "삼성물산", Some("일반"))
    );
    assert_eq!(
        (
            row.shares_after,
            row.shares_change,
            row.holding_pct,
            row.holding_pct_change
        ),
        (
            Some(1_151_275_799.0),
            Some(-99_646.0),
            Some(19.69),
            Some(0.0)
        )
    );
    assert_eq!(
        row.text.as_deref(),
        Some("- 보유주식수 변동\n- 보유주식등에 관한 계약의 변경")
    );
}

/// The largest shareholder's table of a periodic report (the guide's fields): a line per
/// holder, the group's total line included; the change over the period against the start; a
/// `-` relation or note is not stated.
#[test]
fn hyslr_lines_are_largest_rows_of_their_report() {
    let payload = json!({"status": "000", "list": [
        {"rcept_no": "20260515001234", "corp_cls": "Y", "corp_code": "00126380",
         "corp_name": "삼성전자", "nm": "삼성생명보험", "relate": "최대주주 본인",
         "stock_knd": "보통주", "bsis_posesn_stock_co": "508,157,148",
         "bsis_posesn_stock_qota_rt": "8.51", "trmend_posesn_stock_co": "508,157,148",
         "trmend_posesn_stock_qota_rt": "8.51", "rm": "-", "stlm_dt": "2026-03-31"},
        {"rcept_no": "20260515001234", "corp_cls": "Y", "corp_code": "00126380",
         "corp_name": "삼성전자", "nm": "계", "relate": "-", "stock_knd": "보통주",
         "bsis_posesn_stock_co": "1,000,000", "bsis_posesn_stock_qota_rt": "20.50",
         "trmend_posesn_stock_co": "990,000", "trmend_posesn_stock_qota_rt": "20.25",
         "rm": "-", "stlm_dt": "2026-03-31"}
    ]});
    let rows = dart::largest_rows(
        &payload,
        "11013",
        "005930",
        "largest_00126380_2026_11013",
        7,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0].kind,
            rows[0].line_no,
            rows[0].role.as_deref(),
            rows[0].report_type.as_deref(),
            rows[0].security.as_deref(),
        ),
        (
            Kind::Largest,
            0,
            Some("최대주주 본인"),
            Some("1분기보고서"),
            Some("보통주")
        )
    );
    assert_eq!(rows[0].event_date, Some(d("2026-03-31")));
    assert_eq!(
        (rows[0].shares_change, rows[0].text.as_deref()),
        (Some(0.0), None)
    );
    let total = &rows[1];
    assert_eq!(
        (
            total.line_no,
            total.reporter.as_str(),
            total.role.as_deref()
        ),
        (1, "계", None)
    );
    assert_eq!(
        (total.shares_after, total.shares_change),
        (Some(990_000.0), Some(-10_000.0))
    );
    assert!((total.holding_pct_change.expect("a change") + 0.25).abs() < 1e-9);
}

/// The repository's Form 4 fixture: one officer, a sale and a grant in the document's order.
#[test]
fn a_form_4_reads_its_owner_and_non_derivative_transactions() {
    let xml = include_str!("../../../../tests/fixtures/sec_form4_aapl.xml");
    assert_eq!(
        form4::parse(xml).expect("a filing"),
        Filing {
            owners: vec![Owner {
                name: "DOE JOHN".to_owned(),
                roles: vec!["Chief Executive Officer".to_owned()],
                officer_title: Some("Chief Executive Officer".to_owned()),
                ten_percent_owner: false,
            }],
            transactions: vec![
                Transaction {
                    security: Some("Common Stock".to_owned()),
                    date: Some("2026-01-29".to_owned()),
                    code: Some("S".to_owned()),
                    shares: Some(1_000.0),
                    price: Some(237.5),
                    acquired_disposed: Some("D".to_owned()),
                    after: Some(5_000.0),
                    direct_indirect: Some("D".to_owned()),
                },
                Transaction {
                    security: Some("Restricted Stock Unit".to_owned()),
                    date: Some("2026-01-29".to_owned()),
                    code: Some("A".to_owned()),
                    shares: Some(200.0),
                    price: None,
                    acquired_disposed: Some("A".to_owned()),
                    after: Some(5_200.0),
                    direct_indirect: Some("D".to_owned()),
                },
            ],
        }
    );
    let record = json!({"accession": "0000320193-26-000010", "form": "4",
        "filed": "2026-01-30", "accepted": "2026-01-30T21:30:00.000Z", "xml": xml});
    let rows = form4::rows(&record, "AAPL", "form4_320193_0000320193-26-000010", 7).expect("rows");
    type Read<'r> = (i32, Option<&'r str>, Option<f64>, Option<f64>, Option<f64>);
    let read: Vec<Read<'_>> = rows
        .iter()
        .map(|row| {
            (
                row.line_no,
                row.transaction_code.as_deref(),
                row.shares_change,
                row.shares_after,
                row.price,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (0, Some("S"), Some(-1_000.0), Some(5_000.0), Some(237.5)),
            (1, Some("A"), Some(200.0), Some(5_200.0), None),
        ]
    );
    let accepted = chrono::DateTime::parse_from_rfc3339("2026-01-30T21:30:00.000Z")
        .expect("an instant")
        .timestamp_nanos_opt()
        .expect("in range");
    assert!(rows.iter().all(|row| row.available_at_ns == accepted
        && row.filed_on == d("2026-01-30")
        && row.event_date == Some(d("2026-01-29"))
        && row.role.as_deref() == Some("Chief Executive Officer")
        && row.market == "US"));
}

/// Entities resolved, two owners with their roles, a holding row and the derivative table not
/// read, an empty price not stated, an indirect holding said; without an acceptance instant the
/// filing day's rule.
#[test]
fn a_form_4_resolves_entities_and_reads_only_transactions() {
    let xml = r#"<?xml version="1.0"?><ownershipDocument>
<reportingOwner><reportingOwnerId><rptOwnerName>SMITH &amp; SONS LLC</rptOwnerName></reportingOwnerId>
<reportingOwnerRelationship><isTenPercentOwner>true</isTenPercentOwner></reportingOwnerRelationship></reportingOwner>
<reportingOwner><reportingOwnerId><rptOwnerName>SMITH JANE</rptOwnerName></reportingOwnerId>
<reportingOwnerRelationship><isDirector>1</isDirector><isOther>1</isOther><otherText>Trustee &#38; agent</otherText></reportingOwnerRelationship></reportingOwner>
<nonDerivativeTable>
<nonDerivativeHolding><securityTitle><value>Common</value></securityTitle></nonDerivativeHolding>
<nonDerivativeTransaction><transactionCoding><transactionCode>P</transactionCode></transactionCoding>
<transactionAmounts><transactionShares><value>1,500</value><footnoteId id="F1"/></transactionShares>
<transactionPricePerShare><value></value></transactionPricePerShare>
<transactionAcquiredDisposedCode><value>A</value></transactionAcquiredDisposedCode></transactionAmounts>
<ownershipNature><directOrIndirectOwnership><value>I</value></directOrIndirectOwnership></ownershipNature></nonDerivativeTransaction>
</nonDerivativeTable>
<derivativeTable><derivativeTransaction><transactionCoding><transactionCode>M</transactionCode></transactionCoding></derivativeTransaction></derivativeTable>
</ownershipDocument>"#;
    let filing = form4::parse(xml).expect("a filing");
    assert_eq!(
        filing.owners,
        [
            Owner {
                name: "SMITH & SONS LLC".to_owned(),
                roles: vec!["10% Owner".to_owned()],
                officer_title: None,
                ten_percent_owner: true,
            },
            Owner {
                name: "SMITH JANE".to_owned(),
                roles: vec!["Director".to_owned(), "Trustee & agent".to_owned()],
                officer_title: None,
                ten_percent_owner: false,
            },
        ]
    );
    assert_eq!(filing.transactions.len(), 1);
    let record =
        json!({"accession": "0001-26-1", "form": "4/A", "filed": "2026-02-02", "xml": xml});
    let rows = form4::rows(&record, "XYZ", "form4_1_0001-26-1", 7).expect("rows");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.reporter, "SMITH & SONS LLC · SMITH JANE");
    assert_eq!(
        row.role.as_deref(),
        Some("10% Owner; Director, Trustee & agent")
    );
    assert_eq!(
        (row.shares_change, row.price, row.text.as_deref()),
        (Some(1_500.0), None, Some("간접 보유"))
    );
    assert_eq!(row.report_type.as_deref(), Some("4/A"));
    assert_eq!(row.available_at_ns, day_after_ns(d("2026-02-02")));
    assert!(form4::rows(&json!({"accession": "x"}), "XYZ", "r", 7).is_err());
}

/// A row survives the contract's batch and back; a row without a reporter is refused.
#[test]
fn rows_round_trip_through_the_batch() {
    let rows = dart::elestock_rows(&elestock(), "005930", "elestock_00126380", 7);
    let back = rows_of(&batch(&rows).expect("a batch")).expect("rows");
    assert_eq!(back, rows);
    let mut nobody: OwnershipRow = rows[0].clone();
    nobody.reporter = " ".to_owned();
    assert!(batch(&[nobody]).is_err());
    assert_eq!(dart::receipt_day("20240807000304"), Some(d("2024-08-07")));
    assert_eq!(dart::receipt_day("2024"), None);
}
