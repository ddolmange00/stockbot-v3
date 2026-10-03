//! `stock_analysis::core_screen` (CLEAN-5): a `core_screen.v1` document stored in the analysis
//! lake comes back as the same document — the per-date JSON file it replaced held exactly that.

use std::path::PathBuf;

use serde_json::{Value, json};
use stock_analysis::core_screen::{dates, get, latest, latest_key, put};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-core-screen-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn row(symbol: &str, score: f64, us: bool) -> Value {
    let mut row = json!({
        "symbol": symbol, "name": format!("name {symbol}"), "board": if us { "" } else { "KOSPI" },
        "sector": "유통", "sector_code": "1011", "percentile_basis": "SECTOR",
        "sector_group_size": 12, "composite_score": score,
        "family_scores": {"value": 81.25, "quality_proxy": null, "momentum": 40.0},
        "axis_percentiles": {"earnings_yield": 81.25, "momentum_12_7": null},
        "axis_values": {"earnings_yield": 0.071234, "momentum_12_7": null},
        "market_cap_100m": if us { Value::Null } else { json!(12_345) },
        "median_turnover_krw": 1.5e9, "close": 70_000.0, "close_date": "20260803",
        "fiscal_period_end": "20260331", "months_accumulated": 3,
        "flags": ["thin_liquidity"], "blank_reasons": []
    });
    if us {
        let obj = row.as_object_mut().unwrap();
        obj.insert("market".into(), json!("US"));
        obj.insert("exchange".into(), json!("NASDAQ"));
        obj.insert("market_cap_usd".into(), json!(3.5e12));
        obj.insert("median_dollar_volume_usd".into(), json!(1.0e9));
        obj.insert("total_equity_asof".into(), json!("20260630"));
        obj.insert("shares_asof".into(), json!("20260725"));
    }
    row
}

fn document(market: &str, date: &str, rows: usize) -> Value {
    let us = market == "US";
    json!({
        "schema": "core_screen.v1", "market": market, "trading_date": date,
        "generated_at_utc": "2026-08-04T05:00:00+00:00", "price_asof": date.replace('-', ""),
        "value_asof": "20260803", "sector_asof": "", "momentum_window": ["20250721", "20251223"],
        "weights": {"value": 0.35, "quality_proxy": 0.35, "momentum": 0.2},
        "design_weight_covered": 0.9,
        "effective_axis_exposure": {"price_yield": 0.6, "quality_non_price": 0.2, "momentum": 0.2},
        "fiscal_vintage_counts": {"20260331": 2},
        "missing_design_axes": ["investment"], "universe_count": 40,
        "ranked_count": rows, "top_n": 2, "notes": ["n"],
        "exclusion_reason_counts": {"family_missing:value": 1},
        "rows": (0..rows).map(|i| row(&format!("{i:06}"), 90.0 - i as f64, us)).collect::<Vec<_>>(),
        "exclusions": [{"symbol": "999999", "name": "x", "reasons": ["family_missing:value"]}],
        "realized_axis_exposure": {"price_yield": 0.5, "quality_non_price": 0.3, "momentum": 0.2},
        "family_row_counts": {"value": rows}
    })
}

#[test]
fn a_stored_screen_reads_back_as_the_same_document() {
    let tmp = Temp::new("same");
    let lake = tmp.path();
    for (market, date) in [("KR", "2026-08-03"), ("US", "2026-08-04")] {
        let doc = document(market, date, 3);
        let out = put(lake, &doc.to_string(), 1).unwrap();
        assert_eq!((out.rows, out.unchanged), (3, false));
        assert_eq!(get(lake, market, date).unwrap().unwrap(), doc);
        // The same document again commits nothing.
        assert!(put(lake, &doc.to_string(), 2).unwrap().unchanged);
    }
    assert_eq!(dates(lake, "KR").unwrap(), vec!["2026-08-03"]);
    assert_eq!(latest(lake, "US").unwrap().unwrap().0, "2026-08-04");
    assert!(get(lake, "KR", "2026-08-04").unwrap().is_none());
}

#[test]
fn screening_a_session_again_replaces_it_whole() {
    let tmp = Temp::new("again");
    let lake = tmp.path();
    put(lake, &document("KR", "2026-08-03", 5).to_string(), 1).unwrap();
    let key = latest_key(lake, "KR").unwrap().unwrap();
    let fewer = document("KR", "2026-08-03", 2);
    let out = put(lake, &fewer.to_string(), 2).unwrap();
    assert!(!out.unchanged && out.rows_generation.is_some());
    // No row of the earlier, longer screen survives.
    assert_eq!(get(lake, "KR", "2026-08-03").unwrap().unwrap(), fewer);
    assert_ne!(latest_key(lake, "KR").unwrap().unwrap(), key);
}

#[test]
fn a_head_without_its_rows_is_refused_not_served() {
    let tmp = Temp::new("half");
    let lake = tmp.path();
    put(lake, &document("KR", "2026-08-03", 3).to_string(), 1).unwrap();
    std::fs::remove_dir_all(lake.join("core_screen_rows/market=KR/date=2026-08-03")).unwrap();
    assert!(get(lake, "KR", "2026-08-03").is_err());
}

#[test]
fn a_document_of_another_shape_is_refused() {
    let tmp = Temp::new("shape");
    let lake = tmp.path();
    let mut doc = document("KR", "2026-08-03", 3);
    doc["ranked_count"] = json!(4);
    assert!(put(lake, &doc.to_string(), 1).is_err());
    let mut doc = document("KR", "2026-08-03", 3);
    doc["schema"] = json!("core_screen.v0");
    assert!(put(lake, &doc.to_string(), 1).is_err());
    let doc = document("JP", "2026-08-03", 3);
    assert!(put(lake, &doc.to_string(), 1).is_err());
    assert!(dates(lake, "KR").unwrap().is_empty());
}
