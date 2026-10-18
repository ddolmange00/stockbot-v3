//! `stock_analysis::screen_inputs` + `feature_commit` + `macro_window_feature`: the screener
//! input tags and the macro window written as observe-only features, over inputs in the shapes
//! the real sources write (field names copied from `data/state/acc_inputs/KR/*.acc_inputs.v1.json`,
//! `data/state/krx_supply_short/short_balance/KR_short_balance_<D>.json`, the analysis lake's
//! `fundamental_periods` and the FINRA `us_shint` feature rows, read 2026-10-04).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;
use sha2::{Digest, Sha256};
use stock_analysis::feature_commit::{OwnedFeature, commit_features};
use stock_analysis::ingest::read_committed;
use stock_analysis::macro_window_feature;
use stock_analysis::screen_inputs::{
    self as si, Clock, Families, Roots, SET_FLOW, SET_FUND, SET_SHORT,
};
use stock_analysis::staging::PeriodRow;
use stock_analysis::time::{day_start_ns, parse_date};
use stock_data::macro_window::MacroWindow;
use stock_domain::canonical::{EventRow, events_batch};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{instrument_features_segment, market_features_segment};
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::PERIOD_NUMBER_COLUMNS;
use stock_lake::commit::{CommitRequest, commit_partition};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-screen-inputs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HOUR: i64 = 3_600 * 1_000_000_000;

fn kst(date: &str, hour: i64) -> i64 {
    let tz = chrono_tz::Asia::Seoul;
    day_start_ns(tz, parse_date(date).unwrap()).unwrap() + hour * HOUR
}

fn resolve(ticker: &str, _at: i64) -> Option<String> {
    let map: BTreeMap<&str, &str> = [
        ("005930", "KR-000000335"),
        ("000660", "KR-000000044"),
        ("000020", "KR-000000001"),
        ("060310", "KR-000000500"),
    ]
    .into_iter()
    .collect();
    map.get(ticker).map(|s| (*s).to_string())
}

fn period(
    ticker: &str,
    year: i32,
    available: &str,
    ingested_ns: i64,
    numbers: &[(&str, f64)],
) -> PeriodRow {
    let mut values = vec![None; PERIOD_NUMBER_COLUMNS.len()];
    for (name, value) in numbers {
        let i = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|c| c == name)
            .unwrap();
        values[i] = Some(*value);
    }
    PeriodRow {
        instrument_id: ticker.into(),
        market: "KR".into(),
        period: format!("{year}FY"),
        period_type: "ANNUAL".into(),
        fiscal_year: year,
        fiscal_quarter: None,
        statement_scope: "CONSOLIDATED".into(),
        currency: "KRW".into(),
        unit: 1,
        income_basis: Some("ANNUAL".into()),
        cash_flow_basis: Some("ANNUAL".into()),
        flow_receipt: None,
        cash_flow_derivation: None,
        coverage: 1.0,
        proxy_fields: Vec::new(),
        numbers: values,
        source_id: "opendart_multi_account".into(),
        source_revision: format!("dartmulti:{year}:11011:CONSOLIDATED"),
        available_date: Some(parse_date(available).unwrap()),
        ingested_at_ns: ingested_ns,
        quality: "HEALTHY".into(),
        revision: 0,
    }
}

/// A strong company (all nine criteria met) with `eps` for 2021..=2025.
fn strong(ticker: &str, ingested: i64, eps: [f64; 5]) -> Vec<PeriodRow> {
    (2021..=2025)
        .map(|year| {
            let k = f64::from(year - 2020);
            period(
                ticker,
                year,
                &format!("{}-03-15", year + 1),
                ingested,
                &[
                    ("net_income", 100.0 * k),
                    ("operating_profit", 150.0 * k),
                    ("operating_cash_flow", 200.0 * k),
                    ("roa_pct", 5.0 + k),
                    ("debt_ratio_pct", 80.0 - k),
                    ("current_ratio_pct", 150.0 + k),
                    ("capital_stock", 1000.0),
                    ("gross_margin_pct", 30.0 + k),
                    ("revenue", 1000.0 * k * k),
                    ("total_assets", 10000.0 * k),
                    ("eps", eps[(year - 2021) as usize]),
                ],
            )
        })
        .collect()
}

fn values(
    rows: &[OwnedFeature],
    id: &str,
) -> BTreeMap<String, (Option<i64>, Option<f64>, &'static str)> {
    rows.iter()
        .filter(|r| r.instrument_id == id)
        .map(|r| (r.feature_id.clone(), (r.value_raw, r.value, r.quality)))
        .collect()
}

#[test]
fn fund_tags_are_point_in_time() {
    let now = kst("2026-10-05", 20);
    let clock = Clock::new("KR", None, now).unwrap();
    let mut periods = strong("005930", now - 24 * HOUR, [1.0, 1.3, 1.2, 1.5, 3.0]);
    // 000660: only one annual period filed by the as-of date — no Piotroski pair.
    periods.push(period(
        "000660",
        2025,
        "2026-03-10",
        now - HOUR,
        &[("net_income", 5.0)],
    ));
    periods.push(period(
        "000660",
        2024,
        "2026-10-06",
        now - HOUR,
        &[("net_income", 4.0)],
    ));
    // 000020: a pair, but ingested after the cutoff — not knowable.
    periods.extend(strong("000020", now + HOUR, [1.0; 5]));
    let mut report = si::Report::default();
    let rows = si::fund_rows(&periods, clock, &resolve, &mut report);

    let a = values(&rows, "KR-000000335");
    assert_eq!(a["scrin_fund__fund_quality_strong"].0, Some(1));
    assert_eq!(a["scrin_fund__piotroski_f_score"].0, Some(9));
    assert_eq!(a["scrin_fund__piotroski_coverage"].0, Some(9));
    // Five EPS points with spread: 3.0 after ±0.3 moves is a strong premium.
    assert_eq!(a["scrin_fund__eps_points"].0, Some(5));
    assert_eq!(a["scrin_fund__sue_premium"].0, Some(1));
    assert!(a["scrin_fund__sue_value"].1.unwrap() > 1.5);

    let b = values(&rows, "KR-000000044");
    assert_eq!(
        b["scrin_fund__fund_quality_strong"],
        (None, None, "MISSING")
    );
    assert_eq!(b["scrin_fund__sue_premium"], (None, None, "MISSING"));
    assert!(!b.contains_key("scrin_fund__piotroski_f_score"));

    assert!(values(&rows, "KR-000000001").is_empty());
    assert!(
        rows.iter()
            .all(|r| r.ts_ns == now && r.available_at_ns == now)
    );
    assert_eq!(
        report.unknown["scrin_fund__fund_quality_strong"]["PIOTROSKI_NO_SCORE"],
        1
    );
}

fn acc_doc(produced_ns: i64) -> serde_json::Value {
    let streak: Vec<serde_json::Value> = [
        ("2026-09-25", -5, 4),
        ("2026-09-29", 10, 3),
        ("2026-09-30", 20, 5),
        ("2026-10-01", 40, 12),
        ("2026-10-02", 1, 1),
        ("2026-10-05", 999, 999), // after the as-of date in the stale test
    ]
    .iter()
    .map(|(d, f, i)| json!({"date": d, "foreign": f, "institution": i}))
    .collect();
    json!({
        "as_of_date": "2026-10-02",
        "as_of_ns": produced_ns - HOUR,
        "defaults": {"holdings": {"reason": "기관 보유율 원천 없음", "status": "UNSUPPORTED"}},
        "instruments": {
            "005930": {
                "buybacks": {"status": "PRESENT", "records": []},
                "financials": {"status": "PRESENT", "eps_quarter": {"raw": 240, "scale": 0}},
                "flows": {"complete_from": "2026-07-02", "complete_through": "2026-10-02",
                          "quality": "DEGRADED", "records": streak, "status": "PRESENT"}
            },
            "000660": {"flows": {"reason": "수급 행 없음", "status": "MISSING"}},
            "999999": {"flows": {"status": "PRESENT", "quality": "HEALTHY", "records": []}}
        },
        "market": "KR",
        "produced_at_ns": produced_ns,
        "producer": {"job": "ingest_acc_inputs"},
        "schema": "acc_inputs.v1",
        "sources": []
    })
}

#[test]
fn flow_tags_from_acc_inputs() {
    let now = kst("2026-10-02", 21);
    let clock = Clock::new("KR", None, now).unwrap();
    let bytes = serde_json::to_vec(&acc_doc(now - HOUR)).unwrap();
    let mut report = si::Report::default();
    let rows = si::flow_rows(&bytes, clock, &resolve, &mut report).unwrap();
    let a = values(&rows, "KR-000000335");
    // 09-29..10-02 both positive: streak 4 ≥ 3; latest 2 is below the mean of 23/25/52.
    assert_eq!(a["scrin_flow__supply_streak"], (Some(1), None, "DEGRADED"));
    assert_eq!(a["scrin_flow__supply_accel"].0, Some(0));
    assert_eq!(a["scrin_flow__combined_streak"].0, Some(4));
    assert_eq!(a["scrin_flow__flows_age_days"].0, Some(0));
    let b = values(&rows, "KR-000000044");
    assert_eq!(b["scrin_flow__supply_streak"].2, "MISSING");
    assert!(report.unresolved.contains("999999"));

    // Eight days later the same document is stale: Unknown, not "no streak".
    let later = kst("2026-10-10", 21);
    let stale = Clock::new("KR", None, later).unwrap();
    let mut report = si::Report::default();
    let rows = si::flow_rows(&bytes, stale, &resolve, &mut report).unwrap();
    // On 10-10 the 10-05 row is on or before the as-of date and 5 days old (≤ 6): decided.
    assert_eq!(
        values(&rows, "KR-000000335")["scrin_flow__supply_streak"].0,
        Some(1)
    );
    let much_later = Clock::new("KR", None, kst("2026-10-20", 21)).unwrap();
    let mut report = si::Report::default();
    let rows = si::flow_rows(&bytes, much_later, &resolve, &mut report).unwrap();
    assert_eq!(
        values(&rows, "KR-000000335")["scrin_flow__supply_streak"].2,
        "MISSING"
    );
    assert_eq!(
        report.unknown["scrin_flow__supply_streak"]["FLOWS_STALE"],
        1
    );
}

#[test]
fn acc_inputs_choice_is_by_production_instant() {
    let tmp = Temp::new("pick");
    let dir = tmp.path();
    for ns in [100_i64, 300, 200] {
        std::fs::write(
            dir.join(format!("2026-10-02.{ns}.acc_inputs.v1.json")),
            b"{}",
        )
        .unwrap();
    }
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    let pick = si::pick_acc_inputs(dir, 250).unwrap().unwrap();
    assert_eq!(pick.1, 200);
    assert!(si::pick_acc_inputs(dir, 50).unwrap().is_none());
    assert!(
        si::pick_acc_inputs(&dir.join("absent"), 50)
            .unwrap()
            .is_none()
    );
}

/// One publication with a balance for each `(ticker, ratio)`.
fn balance_file_of(dir: &Path, day: &str, imported: &str, rows: &[(&str, f64)]) {
    let compact = day.replace('-', "");
    let bars: serde_json::Map<String, serde_json::Value> = rows
        .iter()
        .map(|(t, r)| {
            (
                (*t).to_owned(),
                json!([{"date": compact, "short_ratio_pct": r, "balance_qty": 1.0,
                        "listed_shares": 100.0, "market": "KOSDAQ"}]),
            )
        })
        .collect();
    let doc = json!({
        "version": 1, "published_for": compact, "imported_at_utc": imported,
        "sources": [], "conflicts": [], "bars": bars
    });
    std::fs::write(
        dir.join(format!("KR_short_balance_{compact}.json")),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
}

/// 대표님 2026-10-10: "five back" needs six KRX balance days — two observations are
/// not judged as five back, and a ticker missing one of its six days is a gap.
#[test]
fn kr_short_cover_needs_six_balance_days() {
    let tmp = Temp::new("short_six");
    let dir = tmp.path();
    let imported = "2026-09-04T18:41:58.798606+00:00";
    let days = [
        "2026-08-26",
        "2026-08-27",
        "2026-08-28",
        "2026-08-31",
        "2026-09-01",
        "2026-09-02",
    ];
    for (i, d) in days.iter().enumerate() {
        let mut rows = vec![("005930", 1.0 - 0.1 * i as f64)];
        // 000660 has the last two days only (1.00 → 0.50: −50 % over one day, not five).
        if i >= 4 {
            rows.push(("000660", if i == 4 { 1.0 } else { 0.5 }));
        }
        // 060310 misses 08-28: a hole in its window.
        if i != 2 {
            rows.push(("060310", 1.0 - 0.1 * i as f64));
        }
        balance_file_of(dir, d, imported, &rows);
    }
    let clock = Clock::new(
        "KR",
        Some(parse_date("2026-09-05").unwrap()),
        kst("2026-10-04", 12),
    )
    .unwrap();
    let mut report = si::Report::default();
    let rows = si::kr_short_rows(dir, clock, &resolve, &mut report).unwrap();
    let full = values(&rows, "KR-000000335");
    assert_eq!(full["scrin_short__short_cover"].0, Some(1));
    assert!((full["scrin_short__short_rel_change"].1.unwrap() + 0.5).abs() < 1e-9);
    let two = values(&rows, "KR-000000044");
    assert_eq!(two["scrin_short__short_cover"].2, "MISSING");
    assert_eq!(two["scrin_short__short_surge"].2, "MISSING");
    assert!(!two.contains_key("scrin_short__short_rel_change"));
    let holed = values(&rows, "KR-000000500");
    assert_eq!(holed["scrin_short__short_cover"].2, "MISSING");
    assert_eq!(
        report.unknown["scrin_short__short_cover"]["SHORT_BALANCE_HISTORY_SHORT"],
        1
    );
    assert_eq!(
        report.unknown["scrin_short__short_cover"][si::KRX_BALANCE_GAP],
        1
    );
}

fn balance_file(dir: &Path, day: &str, imported: &str, ratio: f64) {
    let compact = day.replace('-', "");
    let doc = json!({
        "version": 1, "published_for": compact, "imported_at_utc": imported,
        "sources": [{"filename": format!("KOSDAQ_{compact}.csv"), "market": "KOSDAQ", "rows": 1}],
        "conflicts": [],
        "bars": {"060310": [{"date": compact, "short_ratio_pct": ratio, "balance_qty": 790540.0,
                              "listed_shares": 53059040.0, "market": "KOSDAQ"}]}
    });
    std::fs::write(
        dir.join(format!("KR_short_balance_{compact}.json")),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
}

#[test]
fn kr_short_cover_from_the_inbox_ledger() {
    let tmp = Temp::new("short");
    let dir = tmp.path();
    let days = [
        "2026-08-26",
        "2026-08-27",
        "2026-08-28",
        "2026-08-31",
        "2026-09-01",
        "2026-09-02",
    ];
    let ratios = [1.49, 1.40, 1.30, 1.20, 1.10, 1.00];
    for (d, r) in days.iter().zip(ratios) {
        balance_file(dir, d, "2026-09-04T18:41:58.798606+00:00", r);
    }
    // A file imported after the cutoff is not read.
    balance_file(dir, "2026-09-03", "2026-09-07T00:00:00+00:00", 0.10);
    let clock = Clock::new(
        "KR",
        Some(parse_date("2026-09-05").unwrap()),
        kst("2026-10-04", 12),
    )
    .unwrap();
    let mut report = si::Report::default();
    let rows = si::kr_short_rows(dir, clock, &resolve, &mut report).unwrap();
    let a = values(&rows, "KR-000000500");
    // 1.00 vs 1.49: −32.9 % ≥ 30 % drop — and decided "no surge", not unknown.
    assert_eq!(a["scrin_short__short_cover"].0, Some(1));
    assert_eq!(a["scrin_short__short_surge"].0, Some(0));
    assert!((a["scrin_short__short_rel_change"].1.unwrap() + 0.3288590604).abs() < 1e-9);

    // Today (2026-10-04) the newest publication is 09-03: older than 12 days → Unknown.
    let today = Clock::new("KR", None, kst("2026-10-04", 12)).unwrap();
    let mut report = si::Report::default();
    let rows = si::kr_short_rows(dir, today, &resolve, &mut report).unwrap();
    assert_eq!(
        values(&rows, "KR-000000500")["scrin_short__short_cover"].2,
        "MISSING"
    );
    assert_eq!(
        report.unknown["scrin_short__short_cover"]["SHORT_BALANCE_STALE"],
        1
    );
}

fn shint_rows(id: &str, settlements: &[(&str, i64, f64)], available: i64) -> Vec<OwnedFeature> {
    let tz = chrono_tz::America::New_York;
    let mut out = Vec::new();
    for (day, position, split) in settlements {
        let ts = day_start_ns(tz, parse_date(day).unwrap()).unwrap();
        out.push(OwnedFeature::qty(
            id,
            ts,
            "us_shint__short_position".into(),
            *position,
            available,
            "HEALTHY",
        ));
        out.push(OwnedFeature::stat(
            id,
            ts,
            "us_shint__stock_split".into(),
            *split,
            available,
            "HEALTHY",
        ));
    }
    out
}

#[test]
fn us_short_cover_variant_reads_finra_rows() {
    let tmp = Temp::new("finra");
    let features = tmp.path().join("lake").join("features");
    let now = kst("2026-10-04", 8);
    let mut rows = shint_rows(
        "US-000000015",
        &[
            ("2026-07-15", 1000, 0.0),
            ("2026-07-31", 1000, 0.0),
            ("2026-08-15", 900, 0.0),
            ("2026-08-29", 900, 0.0),
            ("2026-09-15", 800, 0.0),
            ("2026-09-30", 600, 0.0),
        ],
        now - 24 * HOUR,
    );
    rows.extend(shint_rows(
        "US-000000020",
        &[
            ("2026-07-15", 500, 0.0),
            ("2026-07-31", 500, 0.0),
            ("2026-08-15", 500, 0.0),
            ("2026-08-29", 500, 0.0),
            ("2026-09-15", 100, 1.0),
            ("2026-09-30", 100, 0.0),
        ],
        now - 24 * HOUR,
    ));
    // Missing the 08-15 report: its six-report window has a hole.
    rows.extend(shint_rows(
        "US-000000030",
        &[
            ("2026-07-15", 1000, 0.0),
            ("2026-07-31", 1000, 0.0),
            ("2026-08-29", 900, 0.0),
            ("2026-09-15", 800, 0.0),
            ("2026-09-30", 100, 0.0),
        ],
        now - 24 * HOUR,
    ));
    commit_features(
        &features,
        rows,
        |r| {
            Ok(instrument_features_segment(
                MarketId::Us,
                "us_shint",
                &stock_analysis::feature_commit::month_of(r.ts_ns)?,
            ))
        },
        "test",
        &[],
        false,
    )
    .unwrap();
    let clock = Clock::new("US", None, now).unwrap();
    let mut report = si::Report::default();
    let out = si::us_short_rows(&features, clock, &mut report).unwrap();
    let a = values(&out, "US-000000015");
    assert_eq!(
        a["scrin_short__short_cover_finra"],
        (Some(1), None, "DEGRADED")
    );
    assert!((a["scrin_short__short_rel_change_finra"].1.unwrap() + 0.4).abs() < 1e-12);
    let b = values(&out, "US-000000020");
    assert_eq!(b["scrin_short__short_cover_finra"].2, "MISSING");
    assert_eq!(
        report.unknown["scrin_short__short_cover_finra"]["FINRA_SPLIT_IN_WINDOW"],
        1
    );
    let c = values(&out, "US-000000030");
    assert_eq!(c["scrin_short__short_cover_finra"].2, "MISSING");
    assert!(!c.contains_key("scrin_short__short_rel_change_finra"));
    assert_eq!(
        report.unknown["scrin_short__short_cover_finra"][si::FINRA_SETTLEMENT_GAP],
        1
    );
    // Rows not yet available at the cutoff are not read.
    let early = Clock::new("US", None, now - 48 * HOUR).unwrap();
    let mut report = si::Report::default();
    assert!(
        si::us_short_rows(&features, early, &mut report)
            .unwrap()
            .is_empty()
    );
}

/// Two settlement days in the lake (the 2026-10 state: 08-31, 09-15) cannot give a
/// five-report change: undecidable with the history reason, no change emitted. Six
/// decide.
#[test]
fn us_short_cover_needs_six_settlement_reports() {
    let tmp = Temp::new("finra-short-history");
    let now = kst("2026-10-04", 8);
    let commit = |features: &Path, rows: Vec<OwnedFeature>| {
        commit_features(
            features,
            rows,
            |r| {
                Ok(instrument_features_segment(
                    MarketId::Us,
                    "us_shint",
                    &stock_analysis::feature_commit::month_of(r.ts_ns)?,
                ))
            },
            "test",
            &[],
            false,
        )
        .unwrap();
    };
    let features = tmp.path().join("two").join("features");
    commit(
        &features,
        shint_rows(
            "US-000000015",
            &[("2026-08-31", 1000, 0.0), ("2026-09-15", 500, 0.0)],
            now - 24 * HOUR,
        ),
    );
    let clock = Clock::new("US", None, now).unwrap();
    let mut report = si::Report::default();
    let out = si::us_short_rows(&features, clock, &mut report).unwrap();
    let two = values(&out, "US-000000015");
    assert_eq!(two["scrin_short__short_cover_finra"].2, "MISSING");
    assert!(!two.contains_key("scrin_short__short_rel_change_finra"));
    assert_eq!(
        report.unknown["scrin_short__short_cover_finra"]["SHORT_BALANCE_HISTORY_SHORT"],
        1
    );

    let features = tmp.path().join("six").join("features");
    commit(
        &features,
        shint_rows(
            "US-000000015",
            &[
                ("2026-07-15", 1000, 0.0),
                ("2026-07-31", 1000, 0.0),
                ("2026-08-14", 1000, 0.0),
                ("2026-08-31", 1000, 0.0),
                ("2026-09-15", 500, 0.0),
                ("2026-09-30", 400, 0.0),
            ],
            now - 24 * HOUR,
        ),
    );
    let mut report = si::Report::default();
    let out = si::us_short_rows(&features, clock, &mut report).unwrap();
    let six = values(&out, "US-000000015");
    assert_eq!(
        six["scrin_short__short_cover_finra"],
        (Some(1), None, "DEGRADED"),
        "07-15 → 09-30 is five reports back: -60 %"
    );
    assert!((six["scrin_short__short_rel_change_finra"].1.unwrap() + 0.6).abs() < 1e-12);
}

#[test]
fn run_commits_merges_and_reobserves() {
    let tmp = Temp::new("run");
    let data = tmp.path();
    let now = kst("2026-10-02", 21);
    let acc = data.join("state").join("acc_inputs").join("KR");
    std::fs::create_dir_all(&acc).unwrap();
    std::fs::write(
        acc.join(format!("2026-10-02.{}.acc_inputs.v1.json", now - HOUR)),
        serde_json::to_vec(&acc_doc(now - HOUR)).unwrap(),
    )
    .unwrap();
    let roots = Roots {
        analysis: data.join("lake").join("analysis"),
        canonical: data.join("lake").join("canonical"),
        features: data.join("lake").join("features"),
        state: data.join("state"),
        theme_table: data.join("config").join("theme_etfs.v1.json"),
    };
    let families = Families {
        fund: true,
        flow: true,
        short: true,
        select: false,
        junk: false,
        story: false,
    };
    let clock = Clock::new("KR", None, now).unwrap();
    let dry = si::run("KR", &roots, clock, families, &resolve, true).unwrap();
    assert!(
        dry.writes
            .iter()
            .all(|w| w.generation.is_none() && w.added > 0)
    );
    let first = si::run("KR", &roots, clock, families, &resolve, false).unwrap();
    let flow = first
        .writes
        .iter()
        .find(|w| w.partition.contains("set=scrin_flow"))
        .unwrap();
    assert_eq!(flow.generation, Some(1));
    // Same instant again: every key is a re-observation, no new generation.
    let again = si::run("KR", &roots, clock, families, &resolve, false).unwrap();
    assert!(
        again
            .writes
            .iter()
            .all(|w| w.added == 0 && w.generation.is_none())
    );
    // A later run appends (the committed rows stay).
    let later = Clock::new("KR", None, now + HOUR).unwrap();
    let next = si::run("KR", &roots, later, families, &resolve, false).unwrap();
    let flow = next
        .writes
        .iter()
        .find(|w| w.partition.contains("set=scrin_flow"))
        .unwrap();
    assert_eq!(flow.generation, Some(2));
    let (_, batches) = read_committed(&roots.features, "features", &flow.partition)
        .unwrap()
        .unwrap();
    let rows = feature_rows(&batches).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r.feature_id == "scrin_flow__supply_streak")
            .count(),
        4
    );
    assert!(rows.iter().all(|r| r.feature_id.starts_with(SET_FLOW)));
    let _ = (SET_FUND, SET_SHORT);
}

type Scheduled = (String, String, i64, u32, String);

fn schedule_event(
    kind: &str,
    country: &str,
    at_ns: i64,
    known_ns: i64,
    id: &str,
    rev: u32,
) -> Scheduled {
    let payload = serde_json::to_string(&json!({
        "country": country, "kind": kind, "ledger_event_id": id,
        "scheduled_at_utc_ns": at_ns, "schedule_source": "BLS",
    }))
    .unwrap();
    (
        format!("macro_releases:{id}:MACRO_RELEASE_SCHEDULED:{rev}"),
        payload,
        known_ns,
        rev,
        id.to_string(),
    )
}

#[test]
fn macro_window_feature_from_schedule_events() {
    let tmp = Temp::new("macro");
    let canonical = tmp.path().join("lake").join("canonical");
    let features = tmp.path().join("lake").join("features");
    let cpi = 1_791_981_000_000_000_000_i64; // 2026-10-14T12:30Z
    let known = cpi - 48 * HOUR;
    let far = cpi + 20 * 24 * HOUR;
    let mut events: Vec<Scheduled> = ["FOMC", "CPI", "NFP", "PPI", "PCE", "GDP"]
        .iter()
        .map(|k| schedule_event(k, "US", far, known, &format!("US:X:{k}:far"), 0))
        .collect();
    events.push(schedule_event(
        "CPI",
        "US",
        cpi,
        known,
        "US:BLS:CPI:2026-10-14",
        0,
    ));
    let digests: Vec<Vec<u8>> = events
        .iter()
        .map(|e| Sha256::digest(e.1.as_bytes()).to_vec())
        .collect();
    let rows: Vec<EventRow<'_>> = events
        .iter()
        .zip(&digests)
        .map(|(e, d)| EventRow {
            event_id: &e.0,
            instrument_id: None,
            source_id: "macro_releases",
            source_event_id: &e.4,
            event_kind: "MACRO_RELEASE_SCHEDULED",
            source_event_kind: Some("FACT"),
            occurred_at_ns: None,
            available_at_ns: Some(e.2),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: e.2 + HOUR,
            revision: e.3,
            supersedes: None,
            payload_json: &e.1,
            payload_sha256: d,
            quality: "HEALTHY",
        })
        .collect();
    let batch = events_batch(&rows).unwrap();
    commit_partition(&CommitRequest {
        root: &canonical,
        dataset: "events",
        partition: "market=GLOBAL/source=macro_releases/period=2026",
        batches: &[batch],
        schema_version: "events.v1",
        key_columns: &["event_id"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .unwrap();

    let (state, n, writes) = macro_window_feature::run(
        MarketId::Us,
        &canonical,
        &features,
        cpi - 30 * 60 * 1_000_000_000,
        &[2026],
        false,
    )
    .unwrap();
    assert_eq!(n, 7);
    assert_eq!(state.code(), "ACTIVE");
    let w = &writes[0];
    assert_eq!(
        w.partition,
        market_features_segment(MarketId::Us, "2026-10")
    );
    let (_, batches) = read_committed(&features, "features", &w.partition)
        .unwrap()
        .unwrap();
    let rows = feature_rows(&batches).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instrument_id, "MKT:US");
    assert_eq!(rows[0].feature_id, "us_mkt_macro_event_window");
    assert_eq!(rows[0].value_raw, Some(1));

    // Three hours after: inactive (0); KR at the same instant lacks the KR kinds → MISSING.
    let (state, _, _) = macro_window_feature::run(
        MarketId::Us,
        &canonical,
        &features,
        cpi + 3 * HOUR,
        &[2026],
        false,
    )
    .unwrap();
    assert_eq!(state, MacroWindow::Inactive);
    let (state, _, writes) = macro_window_feature::run(
        MarketId::Kr,
        &canonical,
        &features,
        cpi + 3 * HOUR,
        &[2026],
        false,
    )
    .unwrap();
    assert_eq!(state.code(), "NOT_READY");
    let (_, batches) = read_committed(&features, "features", &writes[0].partition)
        .unwrap()
        .unwrap();
    let rows = feature_rows(&batches).unwrap();
    assert_eq!(rows[0].quality, "MISSING");
    assert_eq!(rows[0].value_raw, None);
}

/// One KIS business day of `kr_loan` + `kr_ssts` rows (session-open `ts_ns`, the
/// collector's shape: raw KIS field names, `STAT`, a blank = `MISSING`).
fn proxy_day(id: &str, day: &str, cells: [Option<f64>; 5], available: i64) -> Vec<OwnedFeature> {
    let ts = kst(day, 9);
    let names = [
        "kr_loan__rmnd_stcn",
        "kr_loan__new_stcn",
        "kr_loan__rdmp_stcn",
        "kr_ssts__ssts_cntg_qty",
        "kr_ssts__acml_vol",
    ];
    names
        .iter()
        .zip(cells)
        .map(|(name, v)| match v {
            Some(v) => OwnedFeature::stat(id, ts, (*name).into(), v, available, "HEALTHY"),
            None => OwnedFeature::missing(id, ts, (*name).into(), "STAT", available),
        })
        .collect()
}

#[test]
fn kr_short_surge_proxy_from_kis_lending_and_short_sales() {
    let tmp = Temp::new("proxy");
    let features = tmp.path().join("lake").join("features");
    let days = [
        "2026-09-07",
        "2026-09-08",
        "2026-09-09",
        "2026-09-10",
        "2026-09-11",
        "2026-09-14",
    ];
    let available = kst("2026-09-15", 7);
    let mut rows = Vec::new();
    // A: balance 1,000 → 1,100 with 40 new / 30 shorted a day — the hand case of
    // `stock-data/tests/golden_short_surge_proxy.rs` (predicted ≈ 0.806 ≥ 0.15).
    for (i, day) in days.iter().enumerate() {
        let (balance, new, short) = match i {
            0 => (1_000.0, 0.0, 0.0),
            5 => (1_100.0, 40.0, 30.0),
            _ => (1_000.0, 40.0, 30.0),
        };
        rows.extend(proxy_day(
            "KR-000000335",
            day,
            [
                Some(balance),
                Some(new),
                Some(0.0),
                Some(short),
                Some(100.0),
            ],
            available,
        ));
    }
    // B: flat, but the 09-10 short-sale cell is blank — undecided, never read as 0.
    for day in days {
        let short = if day == "2026-09-10" { None } else { Some(0.0) };
        rows.extend(proxy_day(
            "KR-000000044",
            day,
            [Some(1_000.0), Some(0.0), Some(0.0), short, Some(100.0)],
            available,
        ));
    }
    commit_features(
        &features,
        rows,
        |r| {
            let set = stock_domain::lake::feature_set_of(&r.feature_id).unwrap();
            Ok(instrument_features_segment(
                MarketId::Kr,
                set,
                &stock_analysis::feature_commit::month_of(r.ts_ns)?,
            ))
        },
        "test",
        &[],
        false,
    )
    .unwrap();

    let clock = Clock::new("KR", None, kst("2026-09-15", 21)).unwrap();
    let mut report = si::Report::default();
    let out = si::kr_short_proxy_rows(&features, clock, &mut report).unwrap();
    let a = values(&out, "KR-000000335");
    assert_eq!(a["scrin_short__short_surge_proxy"].0, Some(1));
    let pred = a["scrin_short__short_surge_proxy_pred"].1.unwrap();
    assert!((pred - 0.806_846_166_146_407_9).abs() < 1e-12, "{pred}");
    let b = values(&out, "KR-000000044");
    assert_eq!(b["scrin_short__short_surge_proxy"].2, "MISSING");
    assert!(!b.contains_key("scrin_short__short_surge_proxy_pred"));
    assert_eq!(
        report.unknown["scrin_short__short_surge_proxy"]["SHORT_PROXY_UNDECIDABLE"],
        1
    );

    // Rows received after the cutoff are not read (a research run as of 09-14).
    let early = Clock::new(
        "KR",
        Some(parse_date("2026-09-14").unwrap()),
        kst("2026-09-15", 21),
    )
    .unwrap();
    let mut report = si::Report::default();
    assert!(
        si::kr_short_proxy_rows(&features, early, &mut report)
            .unwrap()
            .is_empty()
    );
    // Eleven days later the newest lending row (09-14) is stale: undecided.
    let late = Clock::new("KR", None, kst("2026-09-25", 21)).unwrap();
    let mut report = si::Report::default();
    let out = si::kr_short_proxy_rows(&features, late, &mut report).unwrap();
    assert_eq!(
        values(&out, "KR-000000335")["scrin_short__short_surge_proxy"].2,
        "MISSING"
    );
    assert_eq!(
        report.unknown["scrin_short__short_surge_proxy"]["SHORT_PROXY_LENDING_STALE"],
        2
    );
}

#[test]
fn a_selection_rules_missing_reason_is_decided_in_order() {
    use stock_analysis::screen_inputs::{SELECT_MISSING_REASONS, select_rule_judgement as judge};
    // Outside the population wins over everything; then no statement, then the rule's input.
    assert_eq!(judge(4, None, false, None), Err((1, "outside_population")));
    assert_eq!(
        judge(4, Some(true), true, Some(1.0)),
        Err((1, "outside_population"))
    );
    assert_eq!(judge(0, None, false, None), Err((2, "no_annual_statement")));
    assert_eq!(
        judge(0, None, true, None),
        Err((3, "financial_input_missing"))
    );
    assert_eq!(judge(0, None, true, Some(0.5)), Err((4, "no_score")));
    assert_eq!(judge(0, Some(false), true, Some(0.5)), Ok(false));
    let codes: Vec<i64> = SELECT_MISSING_REASONS.iter().map(|(c, _)| *c).collect();
    assert_eq!(codes, [1, 2, 3, 4]);
}
