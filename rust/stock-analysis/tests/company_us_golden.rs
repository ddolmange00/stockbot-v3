//! The US company analysis document (`stock_analysis::company_us`) of a fixed draft — every
//! section the assembler fills, built by its own pure functions — against the committed golden
//! `tests/fixtures/company_us/AAPL.json`. The Python contract checks that golden
//! (`tests/unit/test_company_us_golden.py`: `parse_company_analysis`, and `analysis_id` /
//! `evidence_set_id` recomputed by the Python rules), so the Rust shapes and digests are pinned on
//! both sides. Regenerate with `STOCK_ANALYSIS_UPDATE_GOLDEN=company_us`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;
use stock_analysis::company_us::fundamentals::{period_dict, piotroski_dict};
use stock_analysis::company_news::NewsRow;
use stock_analysis::company_us::earnings::{self, CalendarRead};
use stock_analysis::company_us::price::{self, DayBar, UsCalendar};
use stock_analysis::consensus::{ConsensusRow, Kind};
use stock_data::screen::pyf::Ohlcv;
use stock_analysis::company_us::research::{self, Component, nport_component_of};
use stock_analysis::company_us::short::{ShortInterestInputs, flow_from, interest_from};
use stock_analysis::company_us::{
    Draft, Evidence, NO_CREDIT_BALANCE, NO_INVESTOR_FLOW, NO_SUPPLY, NOT_ASSEMBLED, Request,
    finish, identity,
};
use stock_analysis::compute::piotroski_inputs;
use stock_analysis::py_compat::PyValue;
use stock_analysis::sec_13f::{FilingRow, HoldingRow, build};
use stock_analysis::staging::PeriodRow;

fn day(text: &str) -> i32 {
    stock_analysis::time::parse_date(text).expect("date")
}

fn period(label: &str, kind: &str, year: i32, quarter: Option<i32>, revenue: f64, ni: f64) -> PeriodRow {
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
    PeriodRow {
        instrument_id: "AAPL".to_string(),
        market: "US".to_string(),
        period: label.to_string(),
        period_type: kind.to_string(),
        fiscal_year: year,
        fiscal_quarter: quarter,
        statement_scope: "CONSOLIDATED".to_string(),
        currency: "USD".to_string(),
        unit: 1,
        income_basis: Some(if quarter.is_some() { "QUARTER_3M" } else { "ANNUAL" }.to_string()),
        cash_flow_basis: Some(if quarter.is_some() { "QUARTER_3M" } else { "ANNUAL" }.to_string()),
        flow_receipt: None,
        cash_flow_derivation: None,
        coverage: 0.8,
        proxy_fields: Vec::new(),
        numbers,
        source_id: "sec_edgar_companyfacts".to_string(),
        source_revision: format!("sec:320193:{year}:{}:filed=2026-01-30", quarter.map_or("FY".to_string(), |q| format!("Q{q}"))),
        available_date: Some(day("2026-01-30")),
        ingested_at_ns: 0,
        quality: "HEALTHY".to_string(),
        revision: 0,
    }
}

/// 300 sessions of a fixed path through 2026-10-14 (NYSE days) and the benchmark's closes.
fn price_inputs() -> (Vec<DayBar>, BTreeMap<i32, f64>) {
    let mut calendar = UsCalendar::default();
    let mut days = Vec::new();
    let mut date = chrono::NaiveDate::from_ymd_opt(2026, 10, 14).expect("date");
    while days.len() < 300 {
        if calendar.trading(date) {
            days.push(date);
        }
        date = date.pred_opt().expect("previous");
    }
    days.reverse();
    let mut bars = Vec::new();
    let mut bench = BTreeMap::new();
    for (i, d) in days.iter().enumerate() {
        let x = i as f64;
        let c = 150.0 + 20.0 * (x / 11.0).sin() + 0.08 * x;
        bars.push(DayBar {
            day: stock_analysis::time::date32(*d),
            ohlcv: Ohlcv {
                open: c - 0.4 + (i % 3) as f64 * 0.3,
                high: c + 1.2 + (i % 5) as f64 * 0.3,
                low: c - 1.1 - (i % 7) as f64 * 0.2,
                close: c,
                volume: 50_000_000.0 + (i % 17) as f64 * 1_000_000.0,
            },
        });
        bench.insert(
            stock_analysis::time::date32(*d),
            500.0 + 30.0 * (x / 13.0).sin() + 0.1 * x + 0.3 * (x / 3.0).cos(),
        );
    }
    (bars, bench)
}

/// A `company_news.v1` row of AAPL received at `at`.
fn news_row(kind: &str, key: &str, at: i64, published: Option<i64>, headline: &str) -> NewsRow {
    NewsRow {
        market: "US".into(),
        row_kind: kind.into(),
        instrument_id: Some("US-0000000001".into()),
        ticker: "AAPL".into(),
        name_queried: None,
        item_key: key.into(),
        provider_id: published.map(|p| p / 1_000_000_000),
        published_at_ns: published,
        headline: Some(headline.into()),
        source: Some("Reuters".into()),
        url: Some(format!("https://example.com/news/{key}")),
        summary: None,
        category: Some("company".into()),
        related: Some("AAPL".into()),
        window_from: None,
        window_to: None,
        items: None,
        status: (kind == "READ").then(|| "OK".to_string()),
        available_at_ns: at,
        last_seen_ns: at,
        source_id: "finnhub_company_news".into(),
        source_revision: "finnhub:/company-news".into(),
        collected_at_ns: at,
    }
}

/// A `consensus.v1` RECOMMENDATION count of AAPL read on `observed`.
fn rec_row(period: &str, metric: &str, value: f64) -> ConsensusRow {
    ConsensusRow {
        instrument_id: "AAPL".into(),
        market: "US".into(),
        kind: Kind::Recommendation,
        period_kind: Some("MONTH".into()),
        period_end: Some(day(period)),
        metric: metric.into(),
        stat: "COUNT".into(),
        firm: None,
        value: Some(value),
        text: None,
        observed_on: day("2026-10-12"),
        available_at_ns: 1_791_800_000_000_000_000,
        source_id: "finnhub_recommendation".into(),
        source_revision: "provider_cache:finnhub:recommendation_AAPL_20261012".into(),
        currency: None,
        rule_version: "consensus.2026-10-14.1".into(),
        computed_at_ns: 1_791_800_000_000_000_000,
    }
}

fn draft(request: &Request) -> Draft {
    let pending = |s: &'static str| Evidence::unsupported(s, NOT_ASSEMBLED);
    // price_bars, market_snapshot, technicals, derived_metrics (no M1 in the lake)
    let (bars, bench) = price_inputs();
    let mut no_minutes =
        |_: i32, _: (i64, i64)| -> stock_analysis::error::Result<Option<(f64, i64)>> { Ok(None) };
    let prices = price::sections(request, &bars, None, &bench, &mut no_minutes);
    // identity
    let identity_rev = "us_profile_0123456789abcdef01234567".to_string();
    let identity_evidence = Evidence::usable(
        "identity",
        identity::source(),
        identity_rev.clone(),
        vec![identity_rev],
        &request.pit_cutoff,
        false,
        Some(1.0),
        None,
    );
    let identity = identity::payload(
        request,
        "Apple Inc. Common Stock",
        Some("Technology"),
        Some("Computer Manufacturing"),
        Some(3_512_000_000_000.0),
        Some("NASDAQ"),
    );
    // fundamentals + piotroski
    let rows = [
        period("2025FY", "ANNUAL", 2025, None, 416_000_000_000.0, 112_000_000_000.0),
        period("2024FY", "ANNUAL", 2024, None, 391_000_000_000.0, 93_700_000_000.0),
        period("2026Q2", "QUARTERLY", 2026, Some(2), 94_000_000_000.0, 23_400_000_000.0),
    ];
    let periods: Vec<PyValue> = rows.iter().map(|r| period_dict(r).expect("period")).collect();
    let members: Vec<String> = rows.iter().map(|r| r.source_revision.clone()).collect();
    let fundamentals = Evidence::usable(
        "fundamentals",
        stock_analysis::company_us::fundamentals::SOURCE,
        "sec_financial_0123456789abcdef01234567".to_string(),
        members,
        &request.pit_cutoff,
        false,
        Some(0.8),
        None,
    );
    let annual: Vec<&PeriodRow> = rows.iter().filter(|r| r.period_type == "ANNUAL").collect();
    let piotroski = stock_analysis::piotroski::score(&piotroski_inputs(&annual))
        .map(|s| piotroski_dict(&s))
        .ok();
    // institutional ownership (the 13F reader's own builder)
    let filings = vec![
        FilingRow {
            accession: "0000000001-26-000001".into(),
            manager_cik: 1,
            manager_name: "Manager One".into(),
            form_type: "13F-HR".into(),
            amendment_type: None,
            report_period: day("2026-06-30"),
            filing_date: day("2026-08-10"),
        },
        FilingRow {
            accession: "0000000002-26-000001".into(),
            manager_cik: 2,
            manager_name: "Manager Two".into(),
            form_type: "13F-HR".into(),
            amendment_type: None,
            report_period: day("2026-06-30"),
            filing_date: day("2026-08-12"),
        },
    ];
    let holdings = vec![HoldingRow {
        cusip: "037833100".into(),
        accession: "0000000001-26-000001".into(),
        issuer_name: Some("APPLE INC".into()),
        title_class: Some("COM".into()),
        shares: (1_200_000, 0),
        value: (300_000_000, 0),
        lines: 1,
    }];
    let (snapshot, _) = build(
        &filings,
        &holdings,
        "037833100",
        request.cutoff_ns,
        &|_| true,
        "sec_13f:0123456789abcdef01234567",
    )
    .expect("13F");
    let snapshot = snapshot.expect("snapshot");
    let inst = Evidence::usable(
        "institutional_ownership",
        stock_analysis::company_us::ownership::SOURCE,
        snapshot.source_revision.clone(),
        vec![snapshot.source_revision.clone(), "sec_ftd:0123456789abcdef01234567".into()],
        &request.pit_cutoff,
        false,
        Some(1.0),
        Some(stock_analysis::company_us::ownership::NOTE.to_string()),
    );
    let inst_payload = PyValue::from(&serde_json::to_value(&snapshot).expect("json"));
    // short interest and flow
    let short = interest_from(
        request,
        &ShortInterestInputs {
            day: day("2026-09-30"),
            current: 120_000_000.0,
            previous: Some(110_000_000.0),
            change: Some(9.09),
            denominator: 14_800_000_000.0,
            basis: "SEC_COMMON_OUTSTANDING".into(),
            denominator_date: "2026-07-18".into(),
        },
    );
    let flow = flow_from(request, day("2026-10-14"), 2_100_000.5, 5_000_000.0, &mut vec!["Q".into(), "N".into()]);
    // us_research: FTD and N-PORT components, the others not assembled
    let ftd = Component {
        key: "fails_to_deliver",
        label: "인도 실패 잔고".into(),
        source: "SEC Fails-to-Deliver".into(),
        cadence: "semi-monthly publication / daily balances".into(),
        health: "LIVE",
        as_of: Some("2026-10-01T12:00:00+00:00".into()),
        revision: Some("sec_ftd:0123456789abcdef01234567".into()),
        records: vec![research::record(
            "ftd:AAPL:2026-09-29:037833100",
            "FTD_BALANCE",
            "AAPL 미결제 인도 잔고",
            "2026-09-29",
            research::FTD_PAGE,
            vec![
                research::metric("quantity", "미결제 수량", PyValue::Int(1200), Some("shares")),
                research::metric("price", "전일 종가", PyValue::Float(210.5), Some("USD")),
                research::metric("cusip", "CUSIP", PyValue::from("037833100"), None),
            ],
            Some("SEC/NSCC 일별 누적 잔고이며 신규 실패량·공매도 원인·불법 공매 증거가 아닙니다."),
        )],
        record_ids: vec!["ftd:AAPL:2026-09-29:037833100".into()],
        blank_reason: None,
        coverage: Some(1.0),
    };
    let nport = nport_component_of(
        &json!({
            "lag": "가장 늦은 보고일 2026-06-30.", "coverage_gaps": [],
            "summary": {"latest_available_at_ns": 1_791_389_601_000_000_000_i64,
                        "report_dates": {"from": "2026-06-30", "to": "2026-06-30"}},
            "funds": [{"holder_key": "S0000000A", "holder_name": "A FUND", "ticker": "VTI", "status": "ADDED",
                       "current": {"report_date": "2026-06-30", "filing_date": "2026-08-27",
                                   "accession": "0000000000-26-000010",
                                   "shares": {"raw": 10, "scale": 0, "n": 1},
                                   "value_usd": {"raw": 2105, "scale": 0, "n": 1}},
                       "shares_change": {"raw": 2, "scale": 0, "n": 2},
                       "pct_of_outstanding": {"value": 0.001}, "weight_in_fund": {"value": 0.05}}],
            "by_report_month": [{"report_month": "2026-06"}],
        }),
        20,
        &request.pit_cutoff,
    );
    // news (the read of 10-14 NY, received 10-14T23:00Z), consensus, the calendar read of 10-14
    let read_at = 1_792_018_800_000_000_000;
    let news_rows = vec![
        news_row("READ", "read|2026-10-14", read_at, None, ""),
        news_row("ITEM", "n1", read_at, Some(1_792_000_000_000_000_000), "Apple raises its buyback"),
        news_row("ITEM", "n2", read_at, Some(1_791_900_000_000_000_000), " 애플, 신제품 발표 "),
    ];
    let (news_evidence, news) =
        stock_analysis::company_us::news::from_rows(request, &news_rows).expect("news");
    let mut rec_rows = Vec::new();
    for (i, period) in ["2026-08-01", "2026-09-01", "2026-10-01"].iter().enumerate() {
        for (metric, base) in [("strong_buy", 12.0), ("buy", 20.0), ("hold", 8.0), ("sell", 1.0), ("strong_sell", 0.0)] {
            rec_rows.push(rec_row(period, metric, base + i as f64));
        }
    }
    let consensus =
        stock_analysis::company_us::consensus::from_rows(request, &rec_rows).expect("consensus");
    let calendar = CalendarRead {
        day: day("2026-10-14"),
        key: "calendar_AAPL_20261014".into(),
        sha256: "ab".repeat(32),
        rows: json!([
            {"date": "2026-10-29", "symbol": "AAPL", "hour": "amc", "quarter": 4, "year": 2026,
             "epsEstimate": 1.78, "revenueEstimate": 1.02e11},
            {"date": "2026-07-30", "symbol": "AAPL", "hour": "amc", "epsActual": 1.57, "epsEstimate": 1.43,
             "revenueActual": 9.4e10, "revenueEstimate": 8.9e10},
            {"date": "2026-04-30", "symbol": "AAPL", "hour": "amc", "epsActual": 1.65, "epsEstimate": 1.62},
            {"date": "2026-01-29", "symbol": "AAPL", "hour": "amc", "epsActual": 2.4, "epsEstimate": 2.35}
        ])
        .as_array()
        .cloned()
        .expect("rows"),
    };
    let upcoming = earnings::upcoming_from(request, &calendar).expect("upcoming");
    let business = stock_analysis::company_us::business::from_tenk(
        request,
        320_193,
        &json!({"cik": 320193, "accession": "0000320193-25-000079", "form": "10-K",
            "accepted": "2025-10-31T06:01:26.000Z", "primary_document": "aapl-20250927.htm",
            "business": ["Apple Inc. designs, manufactures and markets smartphones, personal computers, tablets, wearables and accessories, and sells a variety of related services.",
                         "The Company's fiscal year is the 52- or 53-week period that ends on the last Saturday of September."]}),
    )
    .expect("business");
    let history = earnings::history_from(
        request,
        &calendar,
        prices.pinned.as_ref().map(|(id, bars)| (id.as_str(), bars.as_slice())),
    );
    assert_eq!(history.health, "LIVE");
    let components: Vec<Component> = research::KEYS
        .iter()
        .map(|key| match *key {
            "fails_to_deliver" => ftd.clone(),
            "fund_holdings" => nport.clone(),
            "earnings_history" => history.clone(),
            other => Component::unavailable(other, NOT_ASSEMBLED, false),
        })
        .collect();
    let us_research = research::section(request, components).expect("research");
    Draft {
        sections: vec![
            identity_evidence,
            business.evidence,
            fundamentals,
            pending("disclosures"),
            prices.price_evidence,
            news_evidence,
            Evidence::unsupported("ownership", NO_SUPPLY),
            short.evidence,
            consensus.evidence,
            Evidence::unsupported("investor_flow", NO_INVESTOR_FLOW),
            flow.evidence,
            prices.derived_evidence,
            pending("governance"),
            Evidence::unsupported("credit_balance", NO_CREDIT_BALANCE),
            inst,
            upcoming.evidence,
            us_research.evidence,
        ],
        identity,
        business_facts: business.payload.as_list().expect("facts").to_vec(),
        financial_periods: periods,
        disclosures: Vec::new(),
        market_snapshot: prices.market_snapshot,
        supply_snapshot: None,
        short_interest: Some(short.payload),
        news,
        technicals: prices.technicals,
        consensus: Some(consensus.payload),
        investor_flow: None,
        short_flow: Some(flow.payload),
        derived_metrics: prices.derived_metrics,
        piotroski,
        piotroski_blank: None,
        governance: None,
        credit_balance: None,
        institutional_ownership: Some(inst_payload),
        upcoming_earnings: Some(upcoming.payload),
        us_research: Some(us_research.payload),
        charts: prices.series,
        chart_latest: prices.latest,
    }
}

/// `tests/fixtures/company_us/<name>`, written under `STOCK_ANALYSIS_UPDATE_GOLDEN=company_us`,
/// compared otherwise (line endings aside).
fn golden(name: &str, text: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/company_us")
        .join(name);
    if std::env::var("STOCK_ANALYSIS_UPDATE_GOLDEN").as_deref() == Ok("company_us") {
        std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
        std::fs::write(&path, text).expect("write golden");
    }
    let stored = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("golden {name} (STOCK_ANALYSIS_UPDATE_GOLDEN=company_us)"));
    assert_eq!(text.replace("\r\n", "\n"), stored.replace("\r\n", "\n"), "{name}");
}

#[test]
fn the_document_of_a_fixed_draft_is_the_golden() {
    // 2026-10-15T07:21:03.123456Z
    let request = Request::new("AAPL", 1_792_048_863_123_456_000);
    let done = finish(&request, draft(&request)).expect("finish");
    golden("AAPL.json", &done.text);
    // The pinned chart sets (completed, then raw) and the benchmark's closes, for the Python side
    // to re-derive the completed set and the technicals from.
    assert_eq!(done.charts.len(), 2);
    golden("AAPL.chart_completed.json", &done.charts[0]);
    golden("AAPL.chart_raw.json", &done.charts[1]);
    let (_, bench) = price_inputs();
    let closes: serde_json::Map<String, serde_json::Value> = bench
        .iter()
        .map(|(d, c)| (stock_analysis::time::date_label(*d), serde_json::json!(c)))
        .collect();
    golden(
        "AAPL.benchmark.json",
        &format!("{}\n", serde_json::to_string_pretty(&closes).expect("json")),
    );
    assert!(!done.not_assembled.contains(&"price_bars".to_string()));
    assert!(done.not_assembled.contains(&"disclosures".to_string()));
    assert!(!done.not_assembled.contains(&"business".to_string()));
    assert!(!done.not_assembled.contains(&"news".to_string()));
    assert!(!done.not_assembled.contains(&"us_research.earnings_history".to_string()));
    assert!(done.not_assembled.contains(&"us_research.segment_facts".to_string()));
    assert!(!done.missing_capabilities.contains(&"ownership".to_string()), "13F present");
    assert!(!done.missing_capabilities.contains(&"price_bars".to_string()), "completed through the last session");
}
