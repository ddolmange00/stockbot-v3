use serde_json::json;

use super::{
    INVESTMENT_RISKS_TITLE, Item, Kind, RISK_MANAGEMENT_TITLE, Reading, batch,
    financial_risk_management, investment_risks, item_1a, item_1a_risks, kr_rows, kr_section,
    rows_of, us_rows,
};
use crate::ownership::day_after_ns;

fn d(text: &str) -> i32 {
    crate::time::parse_date(text).expect("a date")
}

/// The cut sections of `tests/fixtures/risk_factors` — real filings, abridged by whole elements:
/// two 증권신고서 (2026-08, equity and debt; two boxes per category), two 사업보고서' 위험관리 및
/// 파생거래 (headed; a pointer), Apple's 10-K 2025 Item 1A (two categories, two risks each, a
/// page footer between paragraphs, the Item 1B heading).
fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/risk_factors/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// (category, title, the excerpt's first words, its characters, its last words).
type Pin<'a> = (Option<&'a str>, &'a str, &'a str, usize, &'a str);

fn assert_items(items: &[Item], pins: &[Pin<'_>]) {
    assert_eq!(items.len(), pins.len(), "{items:#?}");
    for (item, &(category, title, start, chars, end)) in items.iter().zip(pins) {
        assert_eq!(item.category.as_deref(), category, "{title}");
        assert_eq!(item.title, title);
        let excerpt = item.excerpt.as_deref().unwrap_or_default();
        assert!(excerpt.starts_with(start), "{title}: {excerpt}");
        assert_eq!(excerpt.chars().count(), chars, "{title}: {excerpt}");
        assert!(excerpt.ends_with(end), "{title}: {excerpt}");
    }
}

/// An equity 증권신고서's boxed risks: the heading without its ordinal under the SECTION-2's
/// category, the box's words after it (a long box cut at a sentence end) — inline tags joined
/// without a space.
#[test]
fn an_equity_filings_boxes_are_its_risks() {
    let items = investment_risks(&fixture("20260818000282-investment-risks.xml"));
    assert_items(
        &items,
        &[
            (
                Some("사업위험"),
                "국내외 경기침체 및 경기변동에 따른 사업환경 악화 위험",
                "당사가 영위하는 사업 중 유방재건, 화상ㆍ외",
                314,
                "점 유의하시기 바랍니다.",
            ),
            (
                Some("사업위험"),
                "인체조직 이식재 및 인체조직 기반 의료기기 시장 둔화에 따른 성장성 및 수익성 악화 위험",
                "인체조직 이식재 및 인체조직 기반 의료기기",
                360,
                "점 유의하시기 바랍니다.",
            ),
            (
                Some("회사위험"),
                "매출 및 수익성 악화 관련 위험",
                "당사의 매출은 93% 이상이 국내에서 발생하",
                835,
                "항목에 주로 기인합니다.",
            ),
            (
                Some("회사위험"),
                "재무안정성 관련 위험",
                "최근 3년간 당사의 연결기준 부채비율은 20",
                881,
                "한 점에 주로 기인합니다.",
            ),
            (
                Some("기타위험"),
                "최대주주의 지분율 변동 관련 위험",
                "당사 최대주주는 개인 자금 사정을 고려하여",
                491,
                "점 유의하시기 바랍니다.",
            ),
            (
                Some("기타위험"),
                "관리종목 지정 및 상장폐지 관련 위험",
                "당사는 코스닥시장 상장법인으로서, 관련 거래",
                533,
                "여 투자해 주시기 바랍니다",
            ),
        ],
    );
    // `영향</SPAN>⏎<SPAN>을` is one word.
    assert!(
        items[0]
            .excerpt
            .as_deref()
            .is_some_and(|e| e.contains("부정적인 영향을 미칠 수 있으니"))
    );
}

/// A debt 증권신고서's bracketed headings, in a SPAN or a whole P.
#[test]
fn a_debt_filings_bracketed_boxes_are_its_risks() {
    let items = investment_risks(&fixture("20260831001435-investment-risks.xml"));
    assert_items(
        &items,
        &[
            (
                Some("사업위험"),
                "국내외 경기 불확실성 증대 및 경제성장률 둔화에 따른 위험",
                "당사는 정수기, 공기청정기, 비데 등의 렌탈",
                695,
                "점 유의하시기 바랍니다.",
            ),
            (
                Some("사업위험"),
                "렌탈 산업 구조적 성장과 관련된 위험",
                "당사는 정수기, 공기청정기, 비데 등 환경가",
                429,
                "점을 유의하시기 바랍니다.",
            ),
            (
                Some("회사위험"),
                "국내사업 매출액 하락 위험",
                "당사의 매출 유형은 렌탈 매출, 일시불 매출",
                515,
                "점을 유의하시기 바랍니다.",
            ),
            (
                Some("회사위험"),
                "해외사업 매출액 하락 위험",
                "당사는 2026년 반기 기준 20개의 종속회",
                665,
                "양지하여 주시기 바랍니다.",
            ),
            (
                Some("기타위험"),
                "환금성 제약 위험",
                "금번 발행되는 제10-1회, 제10-2회 및",
                142,
                "성이 제약될 수 있습니다.",
            ),
            (
                Some("기타위험"),
                "기한이익 상실 위험",
                "당사가 본 사채의 발행과 관련하여 사채관리회",
                173,
                "함을 선언할 수 있습니다.",
            ),
        ],
    );
    assert!(
        items[0]
            .excerpt
            .as_deref()
            .is_some_and(|e| e.contains("위험요인으로 지목하였습니다"))
    );
}

/// Not a box: words directly in the cell (a quoted rule list), a note's two cells, a `주)` line;
/// an empty first `P` is passed over.
#[test]
fn quotations_and_notes_are_not_boxes() {
    let region = "<SECTION-1><TITLE>III. 투자위험요소</TITLE><SECTION-2><TITLE>3. 기타위험</TITLE>
<TABLE><TBODY><TR><TD>가) 신규 신규상장법인의 경우. 다만, 신규상장일이 속하는 분기에 한정함.</TD></TR></TBODY></TABLE>
<TABLE><TBODY><TR><TD>주)</TD><TD><SPAN>가. 종속기업 지배 판단</SPAN></TD></TR></TBODY></TABLE>
<TABLE><TBODY><TR><TD><SPAN>주) 과반수 미만의 의결권을 보유하고 있습니다.</SPAN></TD></TR></TBODY></TABLE>
<TABLE><TBODY><TR><TD><P USERMARK=\"F-13 B\"></P><SPAN>다. 유상증자 철회에 따른 위험</SPAN>
<SPAN>본 유상증자는 철회될 수 </SPAN>
<SPAN>있습니다.</SPAN></TD></TR></TBODY></TABLE>
</SECTION-2></SECTION-1>";
    assert_eq!(
        investment_risks(region),
        [Item {
            category: Some("기타위험".to_owned()),
            title: "유상증자 철회에 따른 위험".to_owned(),
            excerpt: Some("본 유상증자는 철회될 수 있습니다.".to_owned()),
        }]
    );
}

/// A 사업보고서's 위험관리 및 파생거래: each heading with none under it is an item under its top
/// heading (a bold SPAN beside its words included), tables not read; a pointer is the section's
/// statement.
#[test]
fn risk_management_reads_its_headed_items_or_its_statement() {
    let Some(Reading::Items(items)) =
        financial_risk_management(&fixture("20260813000607-risk-management.xml"))
    else {
        panic!("items");
    };
    assert_items(
        &items,
        &[
            (
                Some("위험관리"),
                "재무위험관리요소",
                "회사가 노출되어 있는 재무위험 및 이러한 위",
                150,
                "목적으로 하고 있습니다.",
            ),
            (
                Some("위험관리"),
                "자본위험관리",
                "회사의 자본 관리 목적은 계속기업으로서 주주",
                222,
                "참조하여 주시기 바랍니다.",
            ),
            (
                None,
                "파생거래",
                "- 당사는 파생상품계약을 체결하지 않았습니다",
                25,
                "약을 체결하지 않았습니다.",
            ),
        ],
    );
    assert!(
        items[0]
            .excerpt
            .as_deref()
            .is_some_and(|e| !e.contains("신용위험")),
        "the table is not read"
    );
    assert_eq!(
        financial_risk_management(&fixture("20260814004149-risk-management.xml")),
        Some(Reading::Statement(
            "- 당사는 시장위험에 대한 노출이 주요하지 않아 기재를 생략합니다.".to_owned()
        ))
    );
}

/// A 10-K's Item 1A: the bold-italic risks under their bold categories, each its paragraphs; the
/// page footer between paragraphs is not read; the Item 1B heading ends it.
#[test]
fn a_10k_item_1a_reads_its_risk_factors() {
    let Some(Reading::Items(items)) = item_1a_risks(&fixture("aapl-20250927-item-1a.htm")) else {
        panic!("items");
    };
    assert_items(
        &items,
        &[
            (
                Some("Macroeconomic and Industry Risks"),
                "The Company’s operations and performance depend significantly on global and regional economic conditions and adverse economic conditions can materially adversely affect the Company’s business, results of operations, financial condition and stock price.",
                "The Company has internat",
                739,
                "and services.",
            ),
            (
                Some("Macroeconomic and Industry Risks"),
                "The Company’s business can be impacted by political events, trade and other international disputes, geopolitical tensions, conflict, terrorism, natural disasters, public health issues, industrial accidents and other business interruptions.",
                "Political events, trade",
                883,
                "ed in the U.S.",
            ),
            (
                Some("Business Risks"),
                "To remain competitive and stimulate customer demand, the Company must successfully manage frequent introductions and transitions of products and services.",
                "Due to the highly volati",
                784,
                "technologies.",
            ),
            (
                Some("Business Risks"),
                "The Company depends on component and product manufacturing and logistical services provided by outsourcing partners, many of which are located outside of the U.S.",
                "A significant majority o",
                720,
                "distribution.",
            ),
        ],
    );
    assert!(
        items.iter().all(|item| !item
            .excerpt
            .as_deref()
            .unwrap_or_default()
            .contains("Form 10-K |")),
        "the page footer is not text"
    );
}

/// Item 1A's other forms: a smaller reporting company's "Not applicable" is the statement; a risk
/// whose emphasized lead sentence opens its paragraph; a page number is not text.
#[test]
fn item_1a_statements_and_lead_sentences() {
    let statement = "<div><span style=\"font-weight:700\">Item 1A. Risk Factors</span></div>
<div><span style=\"font-weight:400\">Not applicable.</span></div>
<div><span style=\"font-weight:700\">Item 1B. Unresolved Staff Comments</span></div>";
    assert_eq!(
        item_1a_risks(statement),
        Some(Reading::Statement("Not applicable.".to_owned()))
    );
    let lead = "<div style=\"font-weight:bold\">ITEM 1A.&#160;RISK FACTORS</div>
<p><b>Risks Related to Our Business</b></p>
<p><i>We may not be able to raise additional capital on acceptable terms.</i> If we cannot raise
capital, our growth may slow.</p>
<p>Page 12</p>
<p>More body text.</p>
<div>Item 2. Properties</div>";
    assert_eq!(
        item_1a_risks(lead),
        Some(Reading::Items(vec![Item {
            category: Some("Risks Related to Our Business".to_owned()),
            title: "We may not be able to raise additional capital on acceptable terms.".to_owned(),
            excerpt: Some(
                "If we cannot raise capital, our growth may slow. More body text.".to_owned()
            ),
        }]))
    );
}

/// The fetchers' cuts: the DART section around its title (not the 핵심투자위험 summary), the
/// 10-K's Item 1A with the most words (not the table of contents' entry).
#[test]
fn the_sections_kept_are_cut_from_the_document() {
    let dart = "<SECTION-1><TITLE>요약정보</TITLE><SECTION-2><TITLE>1. 핵심투자위험</TITLE><P>요약</P>\
</SECTION-2></SECTION-1>\n<SECTION-1 ACLASS=\"MANDATORY\">\n<TITLE ATOC=\"Y\">III. 투자위험요소</TITLE>\n\
<SECTION-2>\n<TITLE>1. 사업위험</TITLE>\n<P>본문</P>\n</SECTION-2>\n</SECTION-1>\n\
<SECTION-1><TITLE>IV. 인수인의 의견</TITLE></SECTION-1>";
    assert_eq!(
        kr_section(dart, INVESTMENT_RISKS_TITLE),
        Some(
            "<SECTION-1 ACLASS=\"MANDATORY\">\n<TITLE ATOC=\"Y\">III. 투자위험요소</TITLE>\n\
<SECTION-2>\n<TITLE>1. 사업위험</TITLE>\n<P>본문</P>\n</SECTION-2>\n</SECTION-1>"
        )
    );
    assert_eq!(kr_section(dart, RISK_MANAGEMENT_TITLE), None);
    for (name, title) in [
        (
            "20260818000282-investment-risks.xml",
            INVESTMENT_RISKS_TITLE,
        ),
        ("20260813000607-risk-management.xml", RISK_MANAGEMENT_TITLE),
    ] {
        let section = fixture(name);
        assert_eq!(
            kr_section(&section, title),
            Some(section.as_str()),
            "{name}"
        );
    }

    let tenk = "<html><body><table><tr><td>Item 1A.</td><td>Risk Factors</td><td>12</td></tr>\
<tr><td>Item 1B.</td><td>Unresolved Staff Comments</td><td>20</td></tr></table>\
<p>See Item 1A for the risks.</p>\
<div style=\"font-weight:700\">Item 1A. Risk Factors</div>\
<div style=\"font-weight:700;font-style:italic\">Our business depends on one customer.</div>\
<div>We sell most of our products to one customer, and its loss would hurt us.</div>\
<div style=\"font-weight:700\">Item 1B. Unresolved Staff Comments</div>\
<div>None.</div></body></html>";
    let region = item_1a(tenk).expect("Item 1A");
    assert_eq!(
        region,
        "<div style=\"font-weight:700\">Item 1A. Risk Factors</div>\
<div style=\"font-weight:700;font-style:italic\">Our business depends on one customer.</div>\
<div>We sell most of our products to one customer, and its loss would hurt us.</div>"
    );
    assert_eq!(
        item_1a_risks(region),
        Some(Reading::Items(vec![Item {
            category: None,
            title: "Our business depends on one customer.".to_owned(),
            excerpt: Some(
                "We sell most of our products to one customer, and its loss would hurt us."
                    .to_owned()
            ),
        }]))
    );
    let apple = fixture("aapl-20250927-item-1a.htm");
    let region = item_1a(&apple).expect("Item 1A");
    assert!(apple.starts_with(region) && !region.contains("Item 1B."));
    assert_eq!(item_1a_risks(region), item_1a_risks(&apple));
}

/// A kept section becomes rows at each of the filer's instruments (receipt day, the listed
/// name), and they survive the contract's batch; a statement is one row with no title; an
/// incomplete or unread record says so.
#[test]
fn kept_sections_become_rows_that_round_trip() {
    let both = ["005930".to_owned(), "005935".to_owned()];
    let record = json!({"rcept_no": "20260818000282", "report_nm": "증권신고서(지분증권)",
        "rcept_dt": "20260818", "corp_code": "01181515", "section": "investment_risks",
        "region": fixture("20260818000282-investment-risks.xml")});
    let (rows, statement) = kr_rows(&record, &both, "riskdoc_20260818000282", 7).expect("rows");
    assert!(!statement);
    assert_eq!(rows.len(), 12);
    assert_eq!(
        (
            rows[6].instrument_id.as_str(),
            rows[6].kind,
            rows[6].line_no,
            rows[6].document.as_str(),
            rows[6].filed_on,
            rows[6].available_at_ns,
            rows[6].source_id.as_str()
        ),
        (
            "005935",
            Kind::InvestmentRisk,
            0,
            "증권신고서(지분증권)",
            d("2026-08-18"),
            day_after_ns(d("2026-08-18")),
            "dart_riskdoc"
        )
    );
    assert_eq!(rows_of(&batch(&rows).expect("batch")).expect("rows"), rows);

    let pointer = json!({"rcept_no": "20260814004149", "report_nm": "사업보고서 (2026.05)",
        "rcept_dt": "20260814", "corp_code": "01437186", "section": "risk_management",
        "region": fixture("20260814004149-risk-management.xml")});
    let (rows, statement) =
        kr_rows(&pointer, &both[..1], "riskdoc_20260814004149", 7).expect("rows");
    assert!(statement);
    assert_eq!(
        (
            rows.len(),
            rows[0].kind,
            rows[0].line_no,
            rows[0].title.as_deref(),
            rows[0].excerpt.as_deref()
        ),
        (
            1,
            Kind::FinancialRiskManagement,
            0,
            None,
            Some("- 당사는 시장위험에 대한 노출이 주요하지 않아 기재를 생략합니다.")
        )
    );
    assert_eq!(rows_of(&batch(&rows).expect("batch")).expect("rows"), rows);

    let tenk = json!({"accession": "0000320193-25-000079", "form": "10-K",
        "filed": "2025-10-31", "accepted": "2025-10-31T06:01:26.000Z",
        "region": fixture("aapl-20250927-item-1a.htm")});
    let (rows, _) = us_rows(
        &tenk,
        &["AAPL".to_owned()],
        "tenk_320193_0000320193-25-000079",
        7,
    )
    .expect("rows");
    assert_eq!(
        (
            rows.len(),
            rows[0].kind,
            rows[0].document.as_str(),
            rows[0].filed_on,
            rows[0].available_at_ns
        ),
        (
            4,
            Kind::TenKRiskFactor,
            "10-K",
            d("2025-10-31"),
            1_761_890_486_000_000_000
        )
    );

    assert_eq!(
        kr_rows(&json!({"rcept_no": "x"}), &both, "r", 7),
        Err("RISK_RECORD_INCOMPLETE")
    );
    let mut unknown = record.clone();
    unknown["section"] = json!("other");
    assert_eq!(
        kr_rows(&unknown, &both, "r", 7),
        Err("RISK_SECTION_UNKNOWN")
    );
    let mut empty = record;
    empty["region"] = json!("<SECTION-1><TITLE>III. 투자위험요소</TITLE><P>본문</P></SECTION-1>");
    assert_eq!(kr_rows(&empty, &both, "r", 7), Err("RISK_NO_ITEMS"));

    let mut titleless = rows[0].clone();
    titleless.title = None;
    titleless.excerpt = None;
    assert!(batch(&[titleless]).is_err());
}
