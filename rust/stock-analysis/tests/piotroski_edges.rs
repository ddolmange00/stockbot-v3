//! Non-JSON numeric failures and old calendar boundaries cannot produce normal coverage.
use stock_analysis::piotroski::{self, PeriodInput, ReportedFlow};
use stock_analysis::time::parse_date;

fn pair() -> Vec<PeriodInput> {
    [2025, 2024]
        .into_iter()
        .map(|year| PeriodInput {
            period: format!("{year}FY"),
            fiscal_year: year,
            scope: "CONSOLIDATED".into(),
            currency: "USD".into(),
            unit: 1,
            net_income: Some(100.0),
            operating_profit: Some(120.0),
            cfo: Some(130.0),
            roa_pct: Some(if year == 2025 { 8.0 } else { 6.0 }),
            source_revision: format!("source-{year}"),
            ..PeriodInput::default()
        })
        .collect()
}

#[test]
fn invalid_direct_cash_never_uses_a_valid_operating_profit_proxy() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut periods = pair();
        periods[0].cfo = Some(value);
        let score = piotroski::score(&periods).expect("NI and ROA observed");
        assert!(!score.cfo_proxy_used);
        assert_eq!(score.coverage, 2);
        assert_eq!(score.criteria[1], None);
        assert_eq!(score.criteria[3], None);
    }
}

#[test]
fn overflowing_asset_turnover_is_an_exclusion() {
    let mut periods = pair();
    periods[0].sales = Some(1e308);
    periods[0].total_assets = Some(1e-308);
    periods[1].sales = Some(400.0);
    periods[1].total_assets = Some(1000.0);
    let score = piotroski::score(&periods).expect("other observed");
    assert_eq!(score.criteria[8], None);
    assert_eq!(score.component_reasons[8], Some("INPUT_MISSING_OR_INVALID"));
}

#[test]
fn reported_annual_dates_before_unix_epoch_are_comparable() {
    let mut periods = pair();
    for (p, year) in periods.iter_mut().zip([1969, 1968]) {
        p.fiscal_year = year;
        p.period = format!("{year}FY");
        p.reported_flows = Some(vec![ReportedFlow {
            name: "net_income".into(),
            basis: Some("ANNUAL".into()),
            start: Some(parse_date(&format!("{year}-01-01")).expect("date")),
            end: Some(parse_date(&format!("{year}-12-31")).expect("date")),
            value: Some(100.0),
        }]);
    }
    let score = piotroski::score(&periods).expect("NI and ROA observed");
    assert_eq!(score.criteria[0], Some(true));
    assert_eq!(score.criteria[2], Some(true));
    assert_eq!(score.coverage, 2);
}
