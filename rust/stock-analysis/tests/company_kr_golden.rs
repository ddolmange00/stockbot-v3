//! The KR company analysis document (`stock_analysis::company_kr`) of a fixed draft — every section
//! the assembler fills, built by its own pure functions — against the committed golden
//! `tests/fixtures/company_kr/005930.json`. The Python contract checks that golden
//! (`tests/unit/test_company_kr_golden.py`: `parse_company_analysis`, `analysis_id` /
//! `evidence_set_id` recomputed by the Python rules, the completed chart set re-derived, the
//! technicals and drawdown recomputed by the Python chain), so the Rust shapes and digests are pinned
//! on both sides. Regenerate with `STOCK_ANALYSIS_UPDATE_GOLDEN=company_kr`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::json;
use stock_analysis::company_kr::calendar::KrCalendar;
use stock_analysis::company_kr::credit::{self, Stored};
use stock_analysis::company_kr::flow::{self, Cell, GROUPS};
use stock_analysis::company_kr::governance::{self, Decision};
use stock_analysis::company_kr::identity::{self, Profile, Resolved};
use stock_analysis::company_kr::issuer::Filer;
use stock_analysis::company_kr::price::{self, Inputs, Peers, PreferredLane, ShareBlock};
use stock_analysis::company_kr::short::{self, BalanceDay};
use stock_analysis::company_kr::{
    Draft, Evidence, Request, business, consensus, finish, fundamentals, news,
};
use stock_analysis::company_news::NewsRow;
use stock_analysis::company_us::price::{DayBar, SessionCalendar};
use stock_analysis::py_compat::{PyDict, PyValue};
use stock_analysis::staging::PeriodRow;
use stock_data::screen::pyf::Ohlcv;

fn day(text: &str) -> i32 {
    stock_analysis::time::parse_date(text).expect("date")
}

/// 2026-08-20T07:21:03.123456Z = 16:21 KST, after the close.
const CUTOFF_NS: i64 = 1_787_210_463_123_456_000;

fn period(
    label: &str,
    kind: &str,
    year: i32,
    quarter: Option<i32>,
    revenue: f64,
    ni: f64,
) -> PeriodRow {
    let mut numbers = vec![None; 25];
    numbers[0] = Some(revenue);
    numbers[1] = Some(ni * 1.2);
    numbers[2] = Some(ni);
    numbers[3] = Some(revenue * 2.0);
    numbers[4] = Some(revenue);
    numbers[5] = Some(revenue);
    numbers[6] = Some(1_000.0);
    numbers[7] = Some(ni * 1.1);
    numbers[10] = Some(ni / (revenue * 2.0) * 100.0);
    numbers[11] = Some(100.0);
    numbers[12] = Some(150.0);
    numbers[13] = Some(40.0);
    let code = if quarter.is_some() { "11012" } else { "11011" };
    PeriodRow {
        instrument_id: "005930".to_string(),
        market: "KR".to_string(),
        period: label.to_string(),
        period_type: kind.to_string(),
        fiscal_year: year,
        fiscal_quarter: quarter,
        statement_scope: "CONSOLIDATED".to_string(),
        currency: "KRW".to_string(),
        unit: 1,
        income_basis: Some(
            if quarter.is_some() {
                "QUARTER_3M"
            } else {
                "ANNUAL"
            }
            .to_string(),
        ),
        cash_flow_basis: Some(
            if quarter.is_some() {
                "QUARTER_3M"
            } else {
                "ANNUAL"
            }
            .to_string(),
        ),
        flow_receipt: None,
        cash_flow_derivation: None,
        coverage: 0.8,
        proxy_fields: Vec::new(),
        numbers,
        source_id: "opendart_full_financial".to_string(),
        source_revision: format!(
            "dart:{year}0310000{}:{code}:CONSOLIDATED",
            quarter.unwrap_or(0) + 100
        ),
        available_date: Some(day("2026-03-10")),
        ingested_at_ns: 0,
        quality: "HEALTHY".to_string(),
        revision: 0,
    }
}

/// 300 KR sessions of a fixed path through 2026-08-20 (the calendar's days), the class share's
/// and the KOSPI lane's.
fn lanes() -> (Vec<DayBar>, Vec<DayBar>, BTreeMap<i32, f64>) {
    let mut calendar = KrCalendar::new(None, BTreeSet::new());
    let mut days = Vec::new();
    let mut date = chrono::NaiveDate::from_ymd_opt(2026, 8, 20).expect("date");
    while days.len() < 300 {
        if calendar.trading(date) {
            days.push(date);
        }
        date = date.pred_opt().expect("previous");
    }
    days.reverse();
    let (mut common, mut preferred, mut kospi) = (Vec::new(), Vec::new(), BTreeMap::new());
    for (i, d) in days.iter().enumerate() {
        let x = i as f64;
        let c = 70_000.0 + 6_000.0 * (x / 11.0).sin() + 30.0 * x;
        let p = c * 0.81 + 400.0 * (x / 7.0).cos();
        let bar = |close: f64| DayBar {
            day: stock_analysis::time::date32(*d),
            ohlcv: Ohlcv {
                open: close - 100.0 + (i % 3) as f64 * 50.0,
                high: close + 600.0 + (i % 5) as f64 * 40.0,
                low: close - 550.0 - (i % 7) as f64 * 30.0,
                close,
                volume: 12_000_000.0 + (i % 17) as f64 * 300_000.0,
            },
        };
        common.push(bar(c));
        preferred.push(bar(p));
        kospi.insert(
            stock_analysis::time::date32(*d),
            2_600.0 + 90.0 * (x / 13.0).sin() + 0.4 * x + 3.0 * (x / 3.0).cos(),
        );
    }
    (common, preferred, kospi)
}

fn credit_row(deal: i32, balance: f64) -> Stored {
    let mut d = PyDict::new();
    let f = PyValue::Float;
    d.set("date", stock_analysis::time::date_label(deal));
    d.set(
        "settlement_date",
        stock_analysis::time::date_label(deal + 2),
    );
    d.set("close", f(71_000.0));
    d.set("loan_new_qty", f(600_000.0));
    d.set("loan_redeem_qty", f(500_000.0));
    d.set("loan_balance_qty", f(balance));
    d.set("loan_new_amount", f(42_000.0));
    d.set("loan_redeem_amount", f(35_000.0));
    d.set("loan_balance_amount", f(1_500_000.0));
    d.set("loan_balance_ratio_pct", f(0.36));
    d.set("loan_offer_ratio_pct", f(10.09));
    d.set("short_loan_new_qty", f(1_000.0));
    d.set("short_loan_redeem_qty", f(900.0));
    d.set("short_loan_balance_qty", f(20_000.0));
    d.set("short_loan_balance_ratio_pct", f(0.01));
    d.set("short_loan_offer_ratio_pct", f(0.02));
    Stored {
        deal_date: deal,
        revision: 0,
        available_ns: CUTOFF_NS - 86_400_000_000_000,
        row: PyValue::Dict(d),
        balance: (Some(balance), Some(0.36)),
    }
}

/// A `company_news.v1` KR row of 005930 received at `at`.
fn news_row(kind: &str, key: &str, at: i64, published: Option<i64>, headline: &str) -> NewsRow {
    NewsRow {
        market: "KR".into(),
        row_kind: kind.into(),
        instrument_id: Some("KR-005930".into()),
        ticker: "005930".into(),
        name_queried: Some("삼성전자".into()),
        item_key: key.into(),
        provider_id: None,
        published_at_ns: published,
        headline: (!headline.is_empty()).then(|| headline.to_string()),
        source: None,
        url: Some(format!("https://news.example.com/{key}")),
        summary: None,
        category: None,
        related: None,
        window_from: None,
        window_to: None,
        items: None,
        status: (kind == "READ").then(|| "OK".to_string()),
        available_at_ns: at,
        last_seen_ns: at,
        source_id: stock_analysis::company_news::NAVER_SOURCE_ID.into(),
        source_revision: stock_analysis::company_news::NAVER_SOURCE_REVISION.into(),
        collected_at_ns: at,
    }
}

/// The news section: a read every day of the 20 held days, two held headlines a day in the base
/// window (one 호재, one without a dictionary term) and the last three days' — 수주(호재) ·
/// 급락(악재) · 유상증자 결정(악재); nothing stored beside the held items (Naver terms K1 2.3).
fn news_section(request: &Request) -> stock_analysis::company_us::Loaded {
    const DAY: i64 = 86_400_000_000_000;
    let as_of = day("2026-08-20");
    // Seoul noon of a day (UTC ns).
    let noon = |d: i32| i64::from(d) * DAY + 3 * 3_600_000_000_000;
    let read = |d: i32| {
        news_row(
            "READ",
            &format!("read|{}", stock_analysis::time::date_label(d)),
            noon(d),
            None,
            "",
        )
    };
    let mut rows: Vec<NewsRow> = ((as_of - 19)..=as_of).map(read).collect();
    for d in (as_of - 18)..(as_of - 3) {
        rows.push(news_row(
            "ITEM",
            &format!("naver_b{d}g"),
            noon(d) + 1,
            Some(noon(d)),
            "삼성전자 수주",
        ));
        rows.push(news_row(
            "ITEM",
            &format!("naver_b{d}n"),
            noon(d) + 1,
            Some(noon(d)),
            "삼성전자 사옥 방문기",
        ));
    }
    for (key, d, headline) in [
        (
            "naver_0001",
            as_of - 3,
            "삼성전자, 美 빅테크와 <b>공급계약</b> 체결",
        ),
        ("naver_0002", as_of - 2, "삼성전자 주가 급락…외국인 매도"),
        ("naver_0003", as_of - 1, "삼성전자 계열사 유상증자 결정"),
    ] {
        rows.push(news_row("ITEM", key, noon(d) + 1, Some(noon(d)), headline));
    }
    let names = stock_analysis::news_relevance::ListedNames::from_names(
        ["삼성전자", "삼성전자우", "SK하이닉스"].map(str::to_string),
    );
    news::from_parts(request, "005930", &rows, &names).expect("news")
}

/// The disclosures section: four filings of the window — a supply contract whose original is kept
/// (the live DRGEM original), a rights issue whose original is not kept yet, a routine report and
/// a 거래정지 merged with its structured default event — and the audit opinion's own row.
fn disclosures_section(request: &Request) -> (Vec<PyValue>, Evidence) {
    use stock_analysis::company_kr::disclosures::{
        self, AUDIT_ENDPOINT, Originals, Record, Structured, StructuredFact,
    };
    let record = |receipt: &str, title: &str| Record {
        report_nm: title.into(),
        rcept_dt: receipt[..8].into(),
        rcept_no: receipt.into(),
    };
    let records = vec![
        record("20260812000012", "단일판매ㆍ공급계약체결(자율공시)"),
        record("20260803000003", "주요사항보고서(유상증자결정)"),
        record("20260814000014", "분기보고서 (2026.06)"),
        record("20260810000010", "주권매매거래정지"),
    ];
    let original = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/dart_supply_contract_drgem.html"),
    )
    .expect("the DRGEM original");
    let mut originals = Originals::default();
    originals
        .documents
        .insert("20260812000012".into(), original);
    originals
        .documents
        .insert("20260814000014".into(), String::new());
    let fact = |endpoint: &str,
                receipt: &str,
                category: &str,
                title: &str,
                risk: &str,
                severity: i64,
                block: bool,
                summary: &str,
                items: &[&str]| StructuredFact {
        endpoint: endpoint.into(),
        receipt_no: receipt.into(),
        filed_date: receipt[..8].into(),
        category: category.into(),
        title: title.into(),
        risk_level: risk.into(),
        severity,
        block_entry: block,
        summary: summary.into(),
        filing_items: items.iter().map(|s| (*s).to_string()).collect(),
    };
    let structured = Structured {
        facts: vec![
            fact(
                "dfOcr",
                "20260810000010",
                "default_occurrence",
                "채무불이행 발생",
                "CRITICAL",
                -95,
                true,
                "내용: 원리금 미지급 / 금액: 1,000,000,000",
                &[
                    "structured_endpoint:dfOcr",
                    "deterministic_block:default_occurrence",
                ],
            ),
            fact(
                AUDIT_ENDPOINT,
                "20260310000784",
                "audit_opinion",
                "사업보고서 (2025.12) 감사의견",
                "INFO",
                0,
                false,
                "감사의견: 적정 / 감사인: 삼정회계법인",
                &[
                    "structured_endpoint:accnutAdtorNmNdAdtOpinion",
                    "audit_opinion:적정",
                ],
            ),
        ],
        statuses: vec![
            (AUDIT_ENDPOINT.into(), "OK".into()),
            ("dfOcr".into(), "OK".into()),
            ("ctrcvsBgrq".into(), "NO_DATA".into()),
            ("bsnSp".into(), "NO_DATA".into()),
            ("dsRsOcr".into(), "NO_DATA".into()),
        ],
        errors: Vec::new(),
    };
    disclosures::assemble(
        request,
        &records,
        Some("전기·전자"),
        &originals,
        Some(&structured),
    )
}

fn draft(request: &Request) -> Draft {
    let filer = Filer {
        corp_code: "00126380".into(),
        code: "005930".into(),
        issuer_of: None,
    };
    // identity
    let as_of = day("2026-08-20");
    let resolved = Resolved {
        name: Some("삼성전자".into()),
        sector: Some("전기·전자".into()),
        sector_code: Some("0013".into()),
        board: Some("KOSPI".into()),
        issuer_code: Some("00126380".into()),
        fiscal_month: Some(12),
        market_cap: Some((4.2e14, "krx_openapi_daily".into(), as_of)),
        sector_as_of: Some(as_of),
        used: vec![
            (
                "kis_sector_master".into(),
                as_of,
                "kis_sector:20260820".into(),
                0,
            ),
            (
                "opendart_corp_code".into(),
                as_of,
                "corp_codes:20260820".into(),
                0,
            ),
            ("krx_openapi_daily".into(), as_of, "krx:20260820".into(), 0),
        ],
    };
    let profile = Profile {
        stock_name: Some("삼성전자".into()),
        ceo_name: Some("전영현".into()),
        corp_class: Some("Y".into()),
        address: Some("경기도 수원시 영통구 삼성로 129".into()),
        homepage_url: Some("https://www.samsung.com/sec".into()),
        ir_url: None,
        industry_code: Some("264".into()),
        established_date: Some("1969-01-13".into()),
        fiscal_month: Some(12),
        record_sha256: "ab".repeat(32),
    };
    let id = identity::from_parts(request, &filer, resolved, Some(profile), Vec::new());
    // fundamentals + piotroski
    let rows = [
        period("2025FY", "ANNUAL", 2025, None, 3.0e14, 3.4e13),
        period("2024FY", "ANNUAL", 2024, None, 2.6e14, 1.5e13),
        period("2026Q2", "QUARTERLY", 2026, Some(2), 7.4e13, 1.0e13),
    ];
    let funds = fundamentals::from_rows(request, &filer, &rows);
    // price_bars, market_snapshot, technicals, derived_metrics (no M1 in the lake)
    let (common, preferred_bars, kospi) = lanes();
    let calendar = KrCalendar::new(None, kospi.keys().copied().collect());
    let mut peers = Peers {
        as_of: Some(as_of),
        members: BTreeMap::new(),
    };
    for (code, cap) in [("005930", 4.2e14), ("000660", 1.3e14), ("066570", 1.6e13)] {
        peers
            .members
            .insert(code.into(), (Some("0013".into()), Some(cap)));
    }
    let inputs = Inputs {
        dropped: None,
        calendar: &calendar,
        shares: Ok(ShareBlock {
            listed_shares: Some(5_919_637_922.0),
            paid_in_capital_raw: Some(7_780.0),
            face_value: Some(100.0),
            reference_pbr: Some(1.21),
            day: Some(as_of),
        }),
        bench: kospi.clone(),
        bench_label: "KOSPI",
        identity: &id,
        peers: &peers,
        preferred: Ok(PreferredLane {
            code: "005935".into(),
            name: "삼성전자우".into(),
            count: 1,
            bars: &preferred_bars,
        }),
    };
    let mut no_minutes = |_: &Request,
                          _: i32,
                          _: (i64, i64)|
     -> stock_analysis::error::Result<Option<(f64, i64)>> { Ok(None) };
    let prices = price::sections(request, &common, inputs, &mut no_minutes);
    // investor_flow + supply: the last 30 completed sessions, a run broken 25 sessions back
    let sessions: Vec<chrono::NaiveDate> = prices.sessions[prices.sessions.len() - 30..]
        .iter()
        .map(|d| stock_analysis::time::date_of(*d).expect("date"))
        .collect();
    let cells: Vec<Cell> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| match i {
            4 => Cell::Unknown,
            9 => Cell::NoTrade,
            _ => Cell::Row(
                format!("kis:KR:005930:{s}:0"),
                GROUPS
                    .iter()
                    .enumerate()
                    .map(|(g, _)| {
                        let q = (i as f64 - 12.0) * 1_000.0 + g as f64 * 10.0;
                        (Some(q), Some(q * 71_000.0))
                    })
                    .collect(),
            ),
        })
        .collect();
    let investor = flow::investor_flow(request, &sessions, &cells).expect("investor flow");
    let supply = flow::supply(request, &sessions, &cells).expect("supply");
    // short flow (kr_ssts / kr_loan by day) and the pre-stop short-interest ledger
    let mut sales = BTreeMap::new();
    let mut loans = BTreeMap::new();
    for (i, d) in prices.sessions.iter().rev().take(60).enumerate() {
        let x = i as f64;
        let cell = |pairs: &[(&str, f64)]| -> BTreeMap<String, Option<f64>> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), Some(*v)))
                .collect()
        };
        sales.insert(
            *d,
            cell(&[
                ("stck_clpr", 71_000.0 + x),
                ("ssts_cntg_qty", 150_000.0 + x * 1_000.0),
                ("ssts_tr_pbmn", 1.0e10 + x * 1.0e7),
                ("ssts_vol_rlim", 1.2 + x * 0.01),
                ("ssts_tr_pbmn_rlim", 1.1),
                ("avrg_prc", 70_900.0),
                ("acml_ssts_cntg_qty", 9_000_000.0),
                ("acml_ssts_cntg_qty_rlim", 0.9),
                ("acml_vol", 12_000_000.0),
                ("acml_tr_pbmn", 8.5e11),
            ]),
        );
        if i > 0 {
            loans.insert(
                *d,
                cell(&[
                    ("new_stcn", 2_000_000.0),
                    ("rdmp_stcn", 1_900_000.0),
                    ("rmnd_stcn", 94_663_584.0 - x * 10_000.0),
                    ("prdy_rmnd_vrss", -10_000.0),
                    ("rmnd_amt", 24_849_190.0),
                    ("stck_prpr", 71_000.0),
                ]),
            );
        }
    }
    let short_flow = short::flow_from(request, &sales, &loans).expect("short flow");
    let ledger: Vec<BalanceDay> = (0..8)
        .map(|i| BalanceDay {
            day: day("2026-08-06") + i * 2,
            ratio_pct: 0.20 + f64::from(i) * 0.02,
            balance_qty: Some(11_840_000.0 + f64::from(i) * 1_000_000.0),
        })
        .collect();
    let short_interest = short::interest_from(request, &ledger).expect("short interest");
    // credit balance: 30 trade days to the settlement reference two sessions back
    let settlement = *prices.sessions.last().expect("sessions");
    let credit_rows: Vec<Stored> = prices.sessions
        [prices.sessions.len() - 33..prices.sessions.len() - 2]
        .iter()
        .enumerate()
        .map(|(i, d)| credit_row(*d, 21_607_489.0 + i as f64 * 1_000.0))
        .collect();
    let credit = credit::from_rows(request, settlement, credit_rows).expect("credit");
    // consensus: the kept opinion union
    let opinions = vec![
        json!({"stck_bsop_date": "20260812", "mbcr_name": "삼성", "invt_opnn": "BUY", "invt_opnn_cls_code": "2",
            "rgbf_invt_opnn": "BUY", "rgbf_invt_opnn_cls_code": "3", "hts_goal_prc": "95000",
            "stck_prdy_clpr": "71000", "dprt": "-24.1", "nday_dprt": "-25.3",
            "first_seen_at_ns": CUTOFF_NS - 600_000_000_000_000, "source_tr": "FHKST663300C0"}),
        json!({"stck_bsop_date": "20260731", "mbcr_name": "NH", "invt_opnn": "BUY", "rgbf_invt_opnn": "HOLD",
            "hts_goal_prc": "90000", "stck_prdy_clpr": "69000", "dprt": "-20.0",
            "first_seen_at_ns": CUTOFF_NS - 1_700_000_000_000_000, "source_tr": "FHKST663400C0"}),
        json!({"stck_bsop_date": "20260115", "mbcr_name": "KB", "invt_opnn": "BUY",
            "hts_goal_prc": "80000", "first_seen_at_ns": 1, "source_tr": "FHKST663300C0"}),
    ];
    let consensus = consensus::from_rows(request, &opinions).expect("consensus");
    // governance: the filer's insider and 5 % answers and its DS005 decisions
    let insiders = [
        json!({"rcept_no": "20260810000321", "rcept_dt": "2026-08-10", "repror": "홍길동",
            "isu_exctv_rgist_at": "등기임원", "isu_exctv_ofcps": "사내이사", "isu_main_shrholdr": "-",
            "sp_stock_lmp_cnt": "10,000", "sp_stock_lmp_irds_cnt": "2,000", "sp_stock_lmp_rate": "0.00",
            "sp_stock_lmp_irds_rate": "0.00"}),
    ]
    .iter()
    .filter_map(governance::insider)
    .collect();
    let holders = [
        json!({"rcept_no": "20260701000111", "rcept_dt": "2026-07-01", "repror": "국민연금공단",
            "report_tp": "일반", "stkqy": "430,000,000", "stkqy_irds": "-5,000,000", "stkrt": "7.21",
            "stkrt_irds": "-0.08", "ctr_stkqy": "0", "ctr_stkrt": "0.00", "report_resn": "보유주식등의 수 변동"}),
    ]
    .iter()
    .filter_map(governance::holder)
    .collect();
    let decisions = vec![
        Decision {
            endpoint: "tsstkAqDecsn".into(),
            receipt: "20260128000123".into(),
            revision: 0,
            detail: vec![
                json!({"aqpln_stk_ostk": "50,000,000", "aqpln_prc_ostk": "3,500,000,000,000",
                "aq_dd": "2026년 01월 28일", "aqexpd_bgd": "2026년 01월 29일", "aqexpd_edd": "2026년 04월 28일",
                "aq_pp": "주주가치 제고", "aq_mth": "장내매수"}),
            ],
        },
        Decision {
            endpoint: "cvbdIsDecsn".into(),
            receipt: "20250604000088".into(),
            revision: 1,
            detail: vec![
                json!({"cv_prc": "72,000", "cvisstk_cnt": "1,000,000", "cvisstk_tisstk_vs": "0.02",
                "act_mktprcfl_cvprc_lwtrsprc": "50,400", "bd_fta": "72,000,000,000", "bddd": "2025-06-04",
                "bdis_mthn": "사모", "bd_knd": "무기명식 무보증 사모 전환사채", "fdpp_op": "72,000,000,000"}),
            ],
        },
    ];
    let governance =
        governance::from_parts(request, &filer, Ok(insiders), Ok(holders), Ok(decisions))
            .expect("governance");
    // business: sentences of the kept II. 사업의 내용
    let region = "<SECTION-2><TITLE>1. 사업의 개요</TITLE><P>당사는 본사를 거점으로 한국과 DX 부문 산하 해외 9개 지역총괄 및 DS 부문 산하 해외 5개 지역총괄을 두고 있습니다. 당사의 사업은 DX 부문과 DS 부문으로 구분됩니다.</P><P>※ 상세 현황은 각 부문의 사업 내용을 참고하시기 바랍니다.</P></SECTION-2>";
    let business = business::from_sentences(
        request,
        "20260310000784",
        &business::sentences(region),
        None,
    );
    let news = news_section(request);
    let disclosed = disclosures_section(request);
    Draft {
        sections: vec![
            id.evidence,
            business.evidence,
            funds.evidence,
            disclosed.1,
            prices.price_evidence,
            news.evidence,
            supply.evidence,
            short_interest.evidence,
            consensus.evidence,
            investor.evidence,
            short_flow.evidence,
            prices.derived_evidence,
            governance.evidence,
            credit.evidence,
        ],
        identity: id.payload,
        business_facts: business.payload.as_list().expect("facts").to_vec(),
        financial_periods: funds.periods,
        disclosures: disclosed.0,
        market_snapshot: prices.market_snapshot,
        supply_snapshot: Some(supply.payload),
        short_interest: Some(short_interest.payload),
        news: Vec::new(),
        news_activity: Some(news.payload),
        technicals: prices.technicals,
        consensus: Some(consensus.payload),
        investor_flow: Some(investor.payload),
        short_flow: Some(short_flow.payload),
        derived_metrics: prices.derived_metrics,
        piotroski: funds.piotroski,
        piotroski_blank: funds.piotroski_blank,
        governance: Some(governance.payload),
        credit_balance: Some(credit.payload),
        institutional_ownership: None,
        upcoming_earnings: None,
        us_research: None,
        charts: prices.series,
        chart_latest: prices.latest,
    }
}

/// `tests/fixtures/company_kr/<name>`, written under `STOCK_ANALYSIS_UPDATE_GOLDEN=company_kr`,
/// compared otherwise (line endings aside).
fn golden(name: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/company_kr")
        .join(name);
    if std::env::var("STOCK_ANALYSIS_UPDATE_GOLDEN").as_deref() == Ok("company_kr") {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, text).expect("write golden");
    }
    let stored = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("golden {name} (STOCK_ANALYSIS_UPDATE_GOLDEN=company_kr)"));
    assert_eq!(
        text.replace("\r\n", "\n"),
        stored.replace("\r\n", "\n"),
        "{name}"
    );
}

#[test]
fn the_document_of_a_fixed_draft_is_the_golden() {
    let request = Request::new("005930", CUTOFF_NS);
    let done = finish(&request, draft(&request)).expect("finish");
    golden("005930.json", &done.text);
    // The pinned chart sets (completed, then raw) and the benchmark's closes, for the Python side
    // to re-derive the completed set and the technicals from.
    assert_eq!(done.charts.len(), 2);
    golden("005930.chart_completed.json", &done.charts[0]);
    golden("005930.chart_raw.json", &done.charts[1]);
    let (_, _, kospi) = lanes();
    let closes: serde_json::Map<String, serde_json::Value> = kospi
        .iter()
        .map(|(d, c)| (stock_analysis::time::date_label(*d), serde_json::json!(c)))
        .collect();
    golden(
        "005930.benchmark.json",
        &format!("{}\n", serde_json::to_string_pretty(&closes).expect("json")),
    );
    assert!(
        done.not_assembled.is_empty(),
        "every KR section is assembled"
    );
    let healthy = |section: &str| {
        done.health
            .iter()
            .any(|(s, h)| *s == section && matches!(h.as_str(), "LIVE" | "STALE"))
    };
    for section in [
        "identity",
        "business",
        "fundamentals",
        "disclosures",
        "price_bars",
        "news",
        "ownership",
        "short",
        "consensus",
        "investor_flow",
        "short_flow",
        "derived_metrics",
        "governance",
        "credit_balance",
    ] {
        assert!(healthy(section), "{section} is usable");
    }
    assert!(
        !done.missing_capabilities.contains(&"ownership".to_string()),
        "supply present"
    );
    assert!(
        done.missing_capabilities.contains(&"industry".to_string()),
        "KR never fills industry"
    );
    assert!(
        !done
            .missing_capabilities
            .contains(&"market_cap_krw".to_string())
    );
}

#[test]
fn a_cutoff_after_the_ledger_stopped_carries_the_cause_code() {
    let request = Request::new("005930", CUTOFF_NS + 60 * 86_400_000_000_000);
    let lakes = stock_analysis::company_kr::Lakes {
        canonical: Path::new("/nonexistent"),
        analysis: Path::new("/nonexistent"),
        features: Path::new("/nonexistent"),
        state: Path::new("/nonexistent"),
        observe: Path::new("/nonexistent"),
    };
    let (evidence, payload) = short::interest_section(lakes, &request);
    assert!(payload.is_none());
    assert_eq!(evidence.error_code.as_deref(), Some(short::STOPPED_CODE));
    assert_eq!(evidence.health.as_str(), "UNSUPPORTED");
}

/// A beta left null says why in the price evidence (G2-T4 LOW 7): a KOSDAQ name whose benchmark
/// lane has no bar by the cutoff, a name without a board, too few shared sessions; with the
/// benchmark's full history no such note.
#[test]
fn a_null_beta_names_its_benchmark_cause() {
    let request = Request::new("005930", CUTOFF_NS);
    let filer = Filer {
        corp_code: "00126380".into(),
        code: "005930".into(),
        issuer_of: None,
    };
    let id = identity::from_parts(&request, &filer, Resolved::default(), None, Vec::new());
    let (common, _, kospi) = lanes();
    let calendar = KrCalendar::new(None, kospi.keys().copied().collect());
    let peers = Peers::default();
    let run = |bench: BTreeMap<i32, f64>, label: &str| {
        let inputs = Inputs {
            dropped: None,
            calendar: &calendar,
            shares: Err("none".into()),
            bench,
            bench_label: label,
            identity: &id,
            peers: &peers,
            preferred: Err("none".into()),
        };
        let mut no_minutes =
            |_: &Request,
             _: i32,
             _: (i64, i64)|
             -> stock_analysis::error::Result<Option<(f64, i64)>> { Ok(None) };
        let prices = price::sections(&request, &common, inputs, &mut no_minutes);
        let beta = prices
            .technicals
            .as_ref()
            .and_then(PyValue::as_dict)
            .and_then(|t| t.get("beta").cloned());
        (prices.price_evidence.blank_reason.unwrap_or_default(), beta)
    };
    let (note, beta) = run(BTreeMap::new(), "KOSDAQ");
    assert!(
        note.contains("기준 지수 KOSDAQ 의 컷오프 이전 일봉이 lake 에 없음"),
        "{note}"
    );
    assert_eq!(beta, Some(PyValue::Null));
    let (note, _) = run(BTreeMap::new(), "");
    assert!(note.contains("시장 구분(KOSPI·KOSDAQ)이 없어"), "{note}");
    let few: BTreeMap<i32, f64> = kospi.iter().rev().take(10).map(|(d, c)| (*d, *c)).collect();
    let (note, beta) = run(few, "KOSDAQ");
    assert!(note.contains("겹치는 완료 일봉 10일"), "{note}");
    assert_eq!(beta, Some(PyValue::Null));
    let (note, beta) = run(kospi.clone(), "KOSPI");
    assert!(!note.contains("베타"), "{note}");
    assert!(matches!(beta, Some(PyValue::Float(_))), "{beta:?}");
}
