//! DART 거래소공시 `기업설명회(IR)개최(안내공시)` → the IR's scheduled day and time (G7 L2,
//! `docs/research/2026-10-14-report-gaps-design.md` §G7): the report calendar's confirmed earnings
//! release when the IR's purpose is the period's results.
//!
//! The exchange's one form (the four public filings of `tests/fixtures/dart_ir`, 2024–2026 —
//! OpenDART's `document.xml` answers as received: a zip of one `<rcept_no>.xml`, the form's HTML in
//! UTF-8), a table of numbered rows:
//!
//! | row (as filed) | read |
//! |---|---|
//! | `1. 일시 및 장소` · `일시` · `2026-10-30` · `10:10` | the day; the time, `--:--` = not stated |
//! | `3. 개최목적` | the purpose — results (`실적`) make it an earnings IR |
//! | `7. 결정일자` | the decision day |
//!
//! A correction (`[기재정정]`) puts its before/after table first (`정정일자`, `2. 정정관련
//! 공시서류제출일` = the corrected filing's day, `1. 일시 및 장소` · before · after); the form after
//! it is the corrected one, read by its own row (second cell `일시`). How a row is read: its cells (`TD`, `TH`, `TE`, `TU` — DART XML and the viewer's HTML
//! alike) with the tags stripped, the entities decoded and the spaces collapsed; a label is
//! compared by its key (no spaces, no punctuation), by containment, so the numbering and the
//! spacing of a revision of the form do not matter. A document without the day is refused with
//! why ([`IrError`]), never a day made up.
//!
//! A scanner, not an XML parser: a DART `document.xml` is not always well-formed (unescaped `&`,
//! unclosed cells), and the viewer's HTML is not XML at all — the Python providers read the same
//! way (`stockbot_io.providers.kr.dart_dividend`).

use chrono::{NaiveDate, NaiveTime};
use stock_analysis::dart_tables::{date_in, number_runs};
pub use stock_analysis::dart_tables::{key, table_rows};

/// Parser version: bump on every change that reads the same document differently.
pub const IR_PARSER_VERSION: &str = "dart-ir.2026-10-14.2";

/// The filing name of an IR notice, as a key ([`key`]): `기업설명회(IR)개최(안내공시)`, a
/// correction's `[기재정정]` prefix included.
const IR_TITLE_KEY: &str = "기업설명회IR개최";

/// What one IR notice states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrNotice {
    /// The IR's day.
    pub day: NaiveDate,
    /// Its time (KST), when stated.
    pub time: Option<NaiveTime>,
    /// Its purpose, as filed.
    pub purpose: Option<String>,
    /// The purpose is the period's results (`실적`).
    pub earnings: bool,
    /// The board's decision day.
    pub decided: Option<NaiveDate>,
    /// The filing corrects an earlier one (`정정일자` / `정정관련 공시서류`).
    pub corrected: bool,
    /// The corrected filing's day (`정정관련 공시서류제출일`), when stated.
    pub corrects: Option<NaiveDate>,
}

/// Why a document is not read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IrError {
    /// No `1. 일시 및 장소` · `일시` row.
    #[error("DISCLOSURE_IR_DAY_ROW_MISSING")]
    DayRowMissing,
    /// The row's day is not a date.
    #[error("DISCLOSURE_IR_DAY_UNREADABLE")]
    DayUnreadable,
}

/// Whether a filing name (`report_nm`) is an IR notice, a correction included.
pub fn is_ir_notice(report_name: &str) -> bool {
    key(report_name).contains(IR_TITLE_KEY)
}

/// The notice of one document (module doc).
pub fn parse(document: &str) -> Result<IrNotice, IrError> {
    let rows = table_rows(document);
    let labelled = |label: &str| {
        rows.iter().find(|cells| {
            cells
                .first()
                .is_some_and(|first| key(first).contains(label))
        })
    };
    let day_row = rows
        .iter()
        .find(|cells| {
            cells.len() >= 3 && key(&cells[0]).contains("일시및장소") && key(&cells[1]) == "일시"
        })
        .ok_or(IrError::DayRowMissing)?;
    let day = date_in(&day_row[2]).ok_or(IrError::DayUnreadable)?;
    let time = day_row.get(3).and_then(|cell| time_in(cell));
    let purpose = labelled("개최목적").and_then(|cells| cells.get(1)).cloned();
    let earnings = purpose.as_deref().is_some_and(|text| text.contains("실적"));
    let decided = labelled("결정일자")
        .and_then(|cells| cells.get(1))
        .and_then(|cell| date_in(cell));
    let corrected = rows.iter().any(|cells| {
        cells.first().is_some_and(|first| {
            matches!(key(first).as_str(), "정정일자") || key(first).contains("정정관련공시서류")
        })
    });
    let corrects = labelled("정정관련공시서류제출일")
        .and_then(|cells| cells.get(1))
        .and_then(|cell| date_in(cell));
    Ok(IrNotice {
        day,
        time,
        purpose,
        earnings,
        decided,
        corrected,
        corrects,
    })
}

/// `HH:MM` in `text`; `--:--` or none = not stated.
fn time_in(text: &str) -> Option<NaiveTime> {
    let numbers = number_runs(text);
    match numbers.as_slice() {
        [(_, hour), (_, minute), ..] if text.contains(':') => {
            NaiveTime::from_hms_opt(*hour, *minute, 0)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveTime};

    use super::{IrError, IrNotice, is_ir_notice, parse, table_rows};

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    /// The document of a fixture filing: its OpenDART answer (a zip), read as the producer reads
    /// it.
    fn fixture(rcept_no: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/dart_ir/{rcept_no}.zip",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let files = crate::ir_notices::read_archive(&bytes).expect("a zip");
        assert_eq!(files.len(), 1, "one file per filing");
        files
            .into_iter()
            .next()
            .map(|file| file.text)
            .expect("one file")
    }

    /// 현대모비스 2026-10-13 (rcpNo 20261013800231): an earnings call, its day and time.
    #[test]
    fn an_earnings_ir_reads_its_day_and_time() {
        assert_eq!(
            parse(&fixture("20261013800231")),
            Ok(IrNotice {
                day: day(2026, 10, 30),
                time: NaiveTime::from_hms_opt(10, 10, 0),
                purpose: Some("2026년 3분기 경영실적 발표".to_owned()),
                earnings: true,
                decided: Some(day(2026, 10, 13)),
                corrected: false,
                corrects: None,
            })
        );
    }

    /// 우리금융지주 2024-07-22 (rcpNo 20240722800230): a half year's results.
    #[test]
    fn a_half_years_results_ir_is_an_earnings_ir() {
        let notice = parse(&fixture("20240722800230")).expect("read");
        assert_eq!(notice.day, day(2024, 7, 25));
        assert_eq!(notice.time, NaiveTime::from_hms_opt(16, 0, 0));
        assert!(notice.earnings);
    }

    /// SGC에너지 2026-06-01 (rcpNo 20260601800805): a business briefing is no earnings IR.
    #[test]
    fn a_business_briefing_is_no_earnings_ir() {
        let notice = parse(&fixture("20260601800805")).expect("read");
        assert_eq!(notice.day, day(2026, 6, 15));
        assert!(!notice.earnings);
    }

    /// 달바글로벌 2026-07-15 (rcpNo 20260715800392): a correction — its before/after table is not
    /// the form; the corrected form's day stands and its time is not stated.
    #[test]
    fn a_correction_reads_the_corrected_form() {
        let notice = parse(&fixture("20260715800392")).expect("read");
        assert_eq!(notice.day, day(2026, 7, 24));
        assert_eq!(notice.time, None);
        assert!(notice.corrected);
        assert_eq!(notice.corrects, Some(day(2026, 7, 6)));
        assert!(!notice.earnings);
    }

    /// The filing names: the notice and its correction, not another filing.
    #[test]
    fn the_ir_notice_is_known_by_its_name() {
        assert!(is_ir_notice("기업설명회(IR)개최(안내공시)"));
        assert!(is_ir_notice("[기재정정]기업설명회(IR) 개최(안내공시)"));
        assert!(!is_ir_notice("영업(잠정)실적(공정공시)"));
    }

    /// A cell's tags and entities, the XML tag names and a form without its day.
    #[test]
    fn the_scanner_reads_xml_cells_and_refuses_a_form_without_a_day() {
        let xml = "<TABLE><TR><TE>1. 일시 및 장소</TE><TU>일시</TU><TD><P>2026.11.02</P></TD>\
                   <TD>14:00</TD></TR><TR><TD>3. 개최목적</TD><TD>R&amp;D&#44; 실적 발표</TD></TR>\
                   </TABLE>";
        assert_eq!(
            table_rows(xml),
            [
                vec![
                    "1. 일시 및 장소".to_owned(),
                    "일시".to_owned(),
                    "2026.11.02".to_owned(),
                    "14:00".to_owned()
                ],
                vec!["3. 개최목적".to_owned(), "R&D, 실적 발표".to_owned()]
            ]
        );
        let notice = parse(xml).expect("read");
        assert_eq!(
            (notice.day, notice.purpose.as_deref(), notice.earnings),
            (day(2026, 11, 2), Some("R&D, 실적 발표"), true)
        );
        assert_eq!(
            parse("<TABLE><TR><TD>3. 개최목적</TD><TD>x</TD></TR></TABLE>"),
            Err(IrError::DayRowMissing)
        );
    }
}
