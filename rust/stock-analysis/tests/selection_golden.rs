//! The selection-quality axis against the research's own numbers (`STRATEGY.md` §3-2a, PLAN
//! STR-30). Fixtures = `scripts/research/acc_selection_golden.py` at formation date 2023-08-31
//! (research commit 306ef0fe, before 2024-03 so no `dartmulti` row and no amendment enters):
//!
//! * B — the research panel's cross-section (1,072 eligible names): the rule kernel gives the
//!   research's `pct_rank` / `pick` verdicts and percentiles.
//! * A — eight lanes' view bars and the market calendar: the factor kernel gives the panel's
//!   factor values (the research's matrices were `f32`: relative tolerance) and the population
//!   test agrees.
//!
//! The financial selector is pinned on its own (`plan/DAT.md` DAT-11): the newest fiscal year
//! known wins over an older year's late amendment (the research reader took the latest receipt
//! over all years — it differs there, and no measured cohort had such an amendment), the latest
//! receipt within the year wins, and the two DART API rows of one receipt merge field by field.

use std::collections::BTreeSet;
use std::path::PathBuf;

use chrono::NaiveDate;
use serde_json::Value;
use stock_analysis::daily_view::ViewSeries;
use stock_analysis::selection::{
    self as sel, Member, RULE_A, RULE_B, align, ineligible_bits, select_annual, technical_at,
};
use stock_analysis::staging::PeriodRow;
use stock_lake::analysis_schema::PERIOD_NUMBER_COLUMNS;

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/selection")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn opt(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn ymd(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y%m%d").expect("YYYYMMDD")
}

#[test]
fn the_rule_kernel_gives_the_research_verdicts() {
    let fx = fixture("golden_b_2023-08-31.json");
    let rows = fx["members"].as_array().unwrap();
    let members: Vec<Member> = rows
        .iter()
        .map(|m| Member {
            id: m["id"].as_str().unwrap().to_string(),
            near_high: m["near_high"].as_f64().unwrap(),
            trend_tpl: m["trend_tpl"].as_f64().unwrap(),
            cash_quality: opt(&m["cash_quality"]),
            earn_yield: opt(&m["earn_yield"]),
        })
        .collect();
    for (name, factors, verdict, pct) in [
        ("a", &RULE_A[..], "rule_a", "pctile_a"),
        ("b", &RULE_B[..], "rule_b", "pctile_b"),
    ] {
        let got = sel::rule(&members, factors);
        let mut picked = 0;
        for (m, (p, v)) in rows.iter().zip(&got) {
            assert_eq!(*v, m[verdict].as_bool(), "rule {name} {}", m["id"]);
            match (p, opt(&m[pct])) {
                (Some(p), Some(want)) => {
                    assert!((p - want).abs() < 1e-12, "{name} {} {p} {want}", m["id"])
                }
                (None, None) => {}
                other => panic!("rule {name} {}: {other:?}", m["id"]),
            }
            picked += usize::from(*v == Some(true));
        }
        assert_eq!(picked, if name == "a" { 98 } else { 88 });
    }
}

#[test]
fn the_factor_kernel_gives_the_research_values() {
    let fx = fixture("golden_a_2023-08-31.json");
    let cal: Vec<NaiveDate> = fx["calendar"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| ymd(d.as_str().unwrap()))
        .collect();
    let i = cal.len() - 1;
    assert_eq!(cal[i], NaiveDate::from_ymd_opt(2023, 8, 31).unwrap());
    let f = |v: &Value| -> Vec<f64> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect()
    };
    let mut checked = 0;
    for (id, want) in fx["expect"].as_object().unwrap() {
        let lane = &fx["lanes"][id];
        let series = ViewSeries {
            days: lane["days"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| ymd(d.as_str().unwrap()))
                .collect(),
            open: f(&lane["open"]),
            high: f(&lane["high"]),
            low: f(&lane["low"]),
            close: f(&lane["close"]),
            volume: f(&lane["volume"]),
            turnover: lane["turnover"]
                .as_array()
                .unwrap()
                .iter()
                .map(Value::as_f64)
                .collect(),
            cuts: lane["cuts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| ymd(d.as_str().unwrap()))
                .collect::<BTreeSet<_>>(),
        };
        let a = align(&series, &cal);
        let t = technical_at(&a, i);
        let bits = ineligible_bits(a.close[i], &t);
        if want["eligible"].as_bool() == Some(true) {
            assert_eq!(
                bits, 0,
                "{id} ({}) should be in the population",
                want["role"]
            );
            let got = t.eight();
            for (k, name) in [
                "mom_12_1",
                "mom_6",
                "near_high",
                "trend_tpl",
                "tight_base",
                "vol_contract",
                "turnover_surge",
                "low_vol",
            ]
            .iter()
            .enumerate()
            {
                let w = want[*name].as_f64().unwrap();
                let g = got[k].unwrap_or(f64::NAN);
                assert!(
                    (g - w).abs() <= 1e-5 * w.abs().max(1e-3),
                    "{id} {name}: got {g} want {w}"
                );
            }
        } else {
            assert_ne!(bits, 0, "{id} is outside the research population");
        }
        checked += 1;
    }
    assert_eq!(checked, 8);
}

fn period(
    year: i32,
    scope: &str,
    receipt: &str,
    api: &str,
    available: &str,
    numbers: &[(&str, f64)],
) -> PeriodRow {
    let mut values = vec![None; PERIOD_NUMBER_COLUMNS.len()];
    for (name, v) in numbers {
        let k = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|c| c == name)
            .expect("column");
        values[k] = Some(*v);
    }
    PeriodRow {
        instrument_id: "294090".into(),
        market: "KR".into(),
        period: format!("{year}FY"),
        period_type: "ANNUAL".into(),
        fiscal_year: year,
        fiscal_quarter: None,
        statement_scope: scope.into(),
        currency: "KRW".into(),
        unit: 1,
        income_basis: None,
        cash_flow_basis: None,
        flow_receipt: None,
        cash_flow_derivation: None,
        coverage: 1.0,
        proxy_fields: Vec::new(),
        numbers: values,
        source_id: "opendart_full_financial".into(),
        source_revision: format!("{api}:{receipt}:11011:{scope}"),
        available_date: Some(stock_analysis::time::date32(
            NaiveDate::parse_from_str(available, "%Y-%m-%d").unwrap(),
        )),
        ingested_at_ns: 0,
        quality: "HEALTHY".into(),
        revision: 0,
    }
}

#[test]
fn an_old_years_late_amendment_does_not_displace_the_new_year() {
    // 294090 shape (2026-10-07 lake): FY2024 filed 2025-03-31, FY2025 filed 2026-03-20, FY2024
    // amended 2026-09-30 — the research reader would take the 2024 amendment (latest receipt).
    let fy24 = period(
        2024,
        "CONSOLIDATED",
        "20250331002328",
        "dart",
        "2025-03-31",
        &[("eps", -2000.0)],
    );
    let fy25 = period(
        2025,
        "CONSOLIDATED",
        "20260320000001",
        "dart",
        "2026-03-20",
        &[("eps", 150.0)],
    );
    let fy24_amended = period(
        2024,
        "CONSOLIDATED",
        "20260930000004",
        "dart",
        "2026-09-30",
        &[("eps", -2866.0)],
    );
    let rows = vec![&fy24, &fy25, &fy24_amended];
    let day =
        |s: &str| stock_analysis::time::date32(NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap());
    let got = select_annual(&rows, day("2026-10-05"), i64::MAX).unwrap();
    assert_eq!((got.fiscal_year, got.eps), (2025, Some(150.0)));
    // An amendment of the newest year does replace it, from its receipt date on (not before).
    let fy25_amended = period(
        2025,
        "CONSOLIDATED",
        "20261001000009",
        "dart",
        "2026-10-01",
        &[("eps", 120.0)],
    );
    let rows = vec![&fy24, &fy25, &fy24_amended, &fy25_amended];
    assert_eq!(
        select_annual(&rows, day("2026-10-05"), i64::MAX)
            .unwrap()
            .eps,
        Some(120.0)
    );
    assert_eq!(
        select_annual(&rows, day("2026-09-30"), i64::MAX)
            .unwrap()
            .eps,
        Some(150.0)
    );
    // Filed after the session = not known (a date-only receipt counts from the next session).
    assert_eq!(
        select_annual(&rows, day("2026-03-19"), i64::MAX)
            .unwrap()
            .fiscal_year,
        2024
    );
}

#[test]
fn the_two_api_rows_of_one_receipt_merge_and_separate_is_only_a_fallback() {
    let day =
        |s: &str| stock_analysis::time::date32(NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap());
    let full = period(
        2024,
        "CONSOLIDATED",
        "20250318000739",
        "dart",
        "2025-03-18",
        &[("eps", 900.0), ("operating_cash_flow", 5.0)],
    );
    let multi = period(
        2024,
        "CONSOLIDATED",
        "20250318000739",
        "dartmulti",
        "2025-03-18",
        &[("operating_profit", 7.0)],
    );
    let separate = period(
        2024,
        "SEPARATE",
        "20250318000739",
        "dart",
        "2025-03-18",
        &[("eps", 1.0), ("operating_profit", -1.0)],
    );
    let got = select_annual(&[&multi, &separate, &full], day("2025-04-01"), i64::MAX).unwrap();
    assert_eq!(got.scope, "CONSOLIDATED");
    assert_eq!(
        (got.eps, got.operating_profit, got.operating_cash_flow),
        (Some(900.0), Some(7.0), Some(5.0))
    );
    assert_eq!(sel::cash_quality(&got), Some(1.0));
    let only_separate = select_annual(&[&separate], day("2025-04-01"), i64::MAX).unwrap();
    assert_eq!(
        (
            only_separate.scope.as_str(),
            sel::cash_quality(&only_separate)
        ),
        ("SEPARATE", None)
    );
}
