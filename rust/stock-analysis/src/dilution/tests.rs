use serde_json::json;

use super::documents::{Stated, is_read, read};
use super::{Bond, Event, batch, decisions, document_rows, number, rows_of};
use crate::ownership::day_after_ns;

fn d(text: &str) -> i32 {
    crate::time::parse_date(text).expect("a date")
}

/// The real exchange filings of `tests/fixtures/dilution` (the viewer's HTML the lake's
/// `filing_documents` kept, 2026-07…10).
fn fixture(receipt: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/dilution/{receipt}.html",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// A CB's price adjustment: the before and after price, the unconverted face and the
/// convertible shares after, the day it applies from.
#[test]
fn a_cb_refixing_states_its_series_after() {
    let read = read(&fixture("20260728900584"), "전환가액의조정").expect("read");
    assert_eq!((read.bond, read.event), (Bond::Cb, Event::Refix));
    assert_eq!(
        read.series,
        [Stated {
            series: "11".to_owned(),
            price_before: Some(6_249.0),
            price: Some(4_375.0),
            outstanding: Some(1_000_000_000.0),
            convertible_shares: Some(228_571.0),
            day: Some(d("2026-07-28")),
            ..Stated::default()
        }]
    );
}

/// A BW's exercise-price adjustment reads the same way; the combined notice's bond comes from
/// its 증권의 종류 row (its name names all three).
#[test]
fn a_bw_refixing_and_the_combined_notice_name_their_bond() {
    let bw = read(&fixture("20260720900453"), "신주인수권행사가액의조정").expect("read");
    assert_eq!((bw.bond, bw.event), (Bond::Bw, Event::Refix));
    assert_eq!(
        (
            bw.series[0].price_before,
            bw.series[0].price,
            bw.series[0].outstanding,
            bw.series[0].convertible_shares,
            bw.series[0].day
        ),
        (
            Some(4_043.0),
            Some(2_831.0),
            Some(11_020_024_976.0),
            Some(3_892_626.0),
            Some(d("2026-07-18"))
        )
    );
    let notice = read(
        &fixture("20260805800414"),
        "전환가액ㆍ신주인수권행사가액ㆍ교환가액의조정(안내공시)",
    )
    .expect("read");
    assert_eq!((notice.bond, notice.event), (Bond::Cb, Event::Refix));
    assert_eq!(
        (
            notice.series[0].series.as_str(),
            notice.series[0].price_before,
            notice.series[0].price,
            notice.series[0].outstanding,
            notice.series[0].convertible_shares,
            notice.series[0].day
        ),
        (
            "8",
            Some(2_856.0),
            Some(2_850.0),
            Some(2_500_000_000.0),
            Some(877_192.0),
            Some(d("2026-07-27"))
        )
    );
}

/// Claims: the series' balance row is the state (face at issue, outstanding, price, convertible
/// shares — prior conversions included); the claims' shares sum to the filing's own count
/// (126,244 = 61,961 + 27,107 + 37,176); a correction's quoted text is not the claims' header.
#[test]
fn claims_state_the_balance_and_their_shares() {
    let claims = read(&fixture("20260811900863"), "전환청구권행사").expect("read");
    assert_eq!((claims.bond, claims.event), (Bond::Cb, Event::Exercise));
    assert_eq!(
        claims.series,
        [Stated {
            series: "1".to_owned(),
            price: Some(32_278.0),
            face: Some(40_000_000_000.0),
            outstanding: Some(32_645_000_000.0),
            shares: Some(126_244.0),
            convertible_shares: Some(1_011_369.0),
            day: Some(d("2026-08-11")),
            ..Stated::default()
        }]
    );
    let corrected = read(&fixture("20261002900875"), "[기재정정]전환청구권행사").expect("read");
    assert_eq!(
        (
            corrected.series[0].series.as_str(),
            corrected.series[0].outstanding,
            corrected.series[0].convertible_shares,
            corrected.series[0].shares,
            corrected.series[0].day
        ),
        (
            "5",
            Some(4_250_000_000.0),
            Some(1_396_189.0),
            Some(246_385.0),
            Some(d("2026-09-30"))
        )
    );
}

/// An acquisition before maturity: the series from the form's first row, the price, the face
/// acquired and left after it (a CB fully acquired: 0; a BW: 13,368,600,000 left), the day.
#[test]
fn an_acquisition_before_maturity_states_the_face_left() {
    let cb = read(
        &fixture("20260820900650"),
        "전환사채(해외전환사채포함)발행후만기전사채취득(제2회차)",
    )
    .expect("read");
    assert_eq!((cb.bond, cb.event), (Bond::Cb, Event::Acquire));
    assert_eq!(
        cb.series,
        [Stated {
            series: "2".to_owned(),
            price: Some(5_370.0),
            outstanding: Some(0.0),
            acquired_face: Some(600_000_000.0),
            day: Some(d("2026-08-20")),
            ..Stated::default()
        }]
    );
    let bw = read(
        &fixture("20260715900471"),
        "신주인수권부사채(해외신주인수권부사채포함)발행후만기전사채취득(제3회차)",
    )
    .expect("read");
    assert_eq!((bw.bond, bw.event), (Bond::Bw, Event::Acquire));
    assert_eq!(
        (
            bw.series[0].series.as_str(),
            bw.series[0].price,
            bw.series[0].outstanding,
            bw.series[0].acquired_face,
            bw.series[0].day
        ),
        (
            "3",
            Some(4_613.0),
            Some(13_368_600_000.0),
            Some(5_000_000_000.0),
            Some(d("2026-07-15"))
        )
    );
    assert!(is_read("전환사채(해외전환사채포함)발행후만기전사채취득"));
    assert!(!is_read(
        "기타경영사항(자율공시)(제14회차신주인수권부사채만기전취득후재매각)"
    ));
}

/// The names read: adjustments and claims of a bond, a correction included; a convertible
/// preferred share's or another filing's are not; a document without its table says why.
#[test]
fn the_filing_names_read_and_a_missing_table() {
    assert!(is_read("[기재정정]전환청구권행사(제1회차)"));
    assert!(is_read("전환청구권ㆍ신주인수권ㆍ교환청구권행사"));
    assert!(is_read("신주인수권행사"));
    assert!(!is_read("전환주식의전환청구권행사(전환우선주)"));
    assert!(!is_read("유상증자결정"));
    assert_eq!(
        read("<TABLE><TR><TD>x</TD></TR></TABLE>", "전환가액의조정"),
        Err("DILUTION_TABLE_MISSING")
    );
    assert_eq!(number("2,000,000,000원"), Some(2_000_000_000.0));
    assert_eq!(number("-"), None);
    assert_eq!(number("2026-08-18"), None);
}

/// A real `cvbdIsDecsn` answer (the cache's `governance_00919966_cvbdIsDecsn_…`): the series'
/// issue terms; the floor `-` not stated.
#[test]
fn a_cb_decision_states_its_terms() {
    let path = format!(
        "{}/tests/fixtures/dilution/governance_00919966_cvbdIsDecsn_20230910_20260909.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json");
    let rows = decisions::rows("cvbdIsDecsn", &record["payload"], "215600", "k", 7);
    assert_eq!(rows.len(), 1);
    let issue = &rows[0];
    assert_eq!(
        (issue.bond, issue.event, issue.series.as_str()),
        (Bond::Cb, Event::Issue, "34")
    );
    assert_eq!(
        (
            issue.face_amount,
            issue.outstanding,
            issue.price,
            issue.shares,
            issue.refix_floor
        ),
        (
            Some(1_000_000_000.0),
            Some(1_000_000_000.0),
            Some(2_360.0),
            Some(423_728.0),
            None
        )
    );
    assert_eq!(
        (
            issue.event_date,
            issue.paid_on,
            issue.convertible_from,
            issue.convertible_to,
            issue.matures_on
        ),
        (
            Some(d("2025-03-26")),
            Some(d("2025-04-01")),
            Some(d("2026-04-01")),
            Some(d("2028-03-01")),
            Some(d("2028-04-01"))
        )
    );
    assert_eq!(issue.filed_on, d("2025-03-26"));
    assert_eq!(issue.available_at_ns, day_after_ns(d("2025-03-26")));
    assert!(decisions::rows("piicDecsn", &record["payload"], "215600", "k", 7).is_empty());
}

/// A kept exchange filing becomes its series' rows (receipt day, title as the text), and they
/// survive the contract's batch; an incomplete record says so.
#[test]
fn a_kept_filing_becomes_rows_that_round_trip() {
    let record = json!({"rcept_no": "20260811900863", "report_nm": "전환청구권행사",
        "corp_code": "00000001", "document": fixture("20260811900863")});
    let rows = document_rows(&record, "000001", "dilutiondoc_20260811900863", 7).expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].event,
            rows[0].filed_on,
            rows[0].text.as_deref(),
            rows[0].source_id.as_str()
        ),
        (
            Event::Exercise,
            d("2026-08-11"),
            Some("전환청구권행사"),
            "dart_exchange_filing"
        )
    );
    assert_eq!(rows_of(&batch(&rows).expect("batch")).expect("rows"), rows);
    assert_eq!(
        document_rows(&json!({"rcept_no": "x"}), "000001", "r", 7),
        Err("DILUTION_RECORD_INCOMPLETE")
    );
}
