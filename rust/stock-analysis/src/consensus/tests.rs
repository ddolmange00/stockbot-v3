use std::path::PathBuf;

use serde_json::json;

use super::{ConsensusRow, Kind, alpha_vantage, as_of, batch, commit, read, rows_of, ticker_at};
use crate::time::parse_date;

fn d(text: &str) -> i32 {
    parse_date(text).expect("a date")
}

/// An Alpha Vantage response: a fiscal year with the EPS history and revisions, a fiscal quarter
/// whose high is `None`, an estimate of another horizon (not read).
fn response() -> serde_json::Value {
    json!({
        "symbol": "TEST",
        "estimates": [
            {"date": "2026-12-31", "horizon": "fiscal year",
             "eps_estimate_average": "7.4600", "eps_estimate_high": "8.0000",
             "eps_estimate_low": "6.9000", "eps_estimate_analyst_count": "38",
             "eps_estimate_average_7_days_ago": "7.4500",
             "eps_estimate_average_30_days_ago": "7.4000",
             "eps_estimate_average_60_days_ago": "7.3000",
             "eps_estimate_average_90_days_ago": "7.2000",
             "eps_estimate_revision_up_trailing_7_days": "2",
             "eps_estimate_revision_down_trailing_7_days": "0",
             "eps_estimate_revision_up_trailing_30_days": "5",
             "eps_estimate_revision_down_trailing_30_days": "1",
             "revenue_estimate_average": "416000000000", "revenue_estimate_high": "420000000000",
             "revenue_estimate_low": "410000000000", "revenue_estimate_analyst_count": "35"},
            {"date": "2026-12-31", "horizon": "fiscal quarter",
             "eps_estimate_average": "2.10", "eps_estimate_high": "None",
             "eps_estimate_low": "", "eps_estimate_analyst_count": "30"},
            {"date": "2027-12-31", "horizon": "fiscal decade", "eps_estimate_average": "1"}
        ]
    })
}

fn rows() -> Vec<ConsensusRow> {
    alpha_vantage::rows(&response(), "TEST", d("2026-10-14"), 100, "ev#0", 9)
}

/// The year's EPS (average, high, low, analysts, four earlier averages, four revision counts) and
/// revenue (average, high, low, analysts); the quarter's average and analysts (a `None` and an
/// empty field are no value); another horizon is not read. An earlier average is that day's.
#[test]
fn an_alpha_vantage_response_gives_its_estimates() {
    let rows = rows();
    let year: Vec<&ConsensusRow> = rows
        .iter()
        .filter(|row| row.period_kind.as_deref() == Some("FY"))
        .collect();
    assert_eq!(year.len(), 16);
    let quarter: Vec<(&str, f64)> = rows
        .iter()
        .filter(|row| row.period_kind.as_deref() == Some("FQ"))
        .map(|row| (row.stat.as_str(), row.value.expect("a value")))
        .collect();
    assert_eq!(quarter, [("AVERAGE", 2.1), ("COUNT", 30.0)]);
    let history: Vec<(i32, f64)> = year
        .iter()
        .filter(|row| row.metric == "eps" && row.stat == "AVERAGE")
        .map(|row| (row.observed_on, row.value.expect("a value")))
        .collect();
    assert_eq!(
        history,
        [
            (d("2026-10-14"), 7.46),
            (d("2026-10-07"), 7.45),
            (d("2026-09-14"), 7.4),
            (d("2026-08-15"), 7.3),
            (d("2026-07-16"), 7.2),
        ]
    );
    assert!(rows.iter().all(|row| row.kind == Kind::Estimate
        && row.period_end == Some(d("2026-12-31"))
        && row.available_at_ns == 100
        && row.source_id == alpha_vantage::SOURCE));
    let count = year
        .iter()
        .find(|row| row.metric == "revenue" && row.stat == "COUNT")
        .expect("revenue analysts");
    assert_eq!(count.currency, None);
    assert_eq!(count.value, Some(35.0));
}

/// A batch reads back as written; a reader takes per key the value received last by its instant.
#[test]
fn rows_read_back_and_the_last_receipt_stands() {
    let first = rows();
    assert_eq!(
        rows_of(&batch(&first).expect("batch")).expect("rows"),
        first
    );
    let mut later = alpha_vantage::rows(&response(), "TEST", d("2026-10-14"), 200, "ev#1", 9);
    for row in &mut later {
        if let Some(value) = row.value.as_mut() {
            *value += 1.0;
        }
    }
    let all: Vec<ConsensusRow> = first.iter().cloned().chain(later).collect();
    let average = |at: i64| {
        as_of(&all, at)
            .into_iter()
            .find(|row| {
                row.metric == "eps"
                    && row.stat == "AVERAGE"
                    && row.period_kind.as_deref() == Some("FY")
                    && row.observed_on == d("2026-10-14")
            })
            .and_then(|row| row.value)
    };
    assert_eq!(average(150), Some(7.46));
    assert_eq!(average(250), Some(7.46 + 1.0));
    assert_eq!(average(50), None);
}

/// The ticker of a permanent id is the one listing window covering the instant.
#[test]
fn a_permanent_id_reads_as_the_ticker_of_its_window() {
    let windows = vec![
        ("FB".to_owned(), 0, Some(100)),
        ("META".to_owned(), 100, None),
        ("META".to_owned(), 100, None),
    ];
    assert_eq!(ticker_at(&windows, 50).as_deref(), Some("FB"));
    assert_eq!(ticker_at(&windows, 150).as_deref(), Some("META"));
    assert_eq!(ticker_at(&windows, -1), None);
    let clash = vec![("A".to_owned(), 0, None), ("B".to_owned(), 0, None)];
    assert_eq!(ticker_at(&clash, 1), None);
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A bucket commits and reads back by instrument; a row stated twice in one response is kept once,
/// while the fiscal year's and the fiscal quarter's estimates of one day (both end 2026-12-31) are
/// each kept; an estimate's absent firm is stated in the `row_key`, never a NULL key column.
#[test]
fn a_bucket_commits_and_reads_back() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp =
        TempDir(std::env::temp_dir().join(format!("sa-consensus-{}-{nanos}", std::process::id())));
    std::fs::create_dir_all(&tmp.0).expect("temp dir");
    let mut made = rows();
    made.push(made[0].clone());
    let bucket = crate::statements::bucket_of("TEST");
    commit(&tmp.0, "US", bucket, made).expect("commit");
    let back = read(&tmp.0, "US", "TEST").expect("read").expect("rows");
    assert_eq!(back.len(), rows().len());
    assert_eq!(
        back.iter()
            .filter(|row| row.period_kind.as_deref() == Some("FQ"))
            .count(),
        2,
        "the quarter's average and analysts beside the year's of the same day"
    );
    assert_eq!(
        read(&tmp.0, "US", "OTHER").expect("read").map(|r| r.len()),
        {
            if crate::statements::bucket_of("OTHER") == bucket {
                Some(0)
            } else {
                None
            }
        }
    );
}

/// A Finnhub read gives each quarter's EPS as reported, its estimate, the surprise and its
/// percentage, observed on the read's day; a quarter without a period is not read; a key names
/// its ticker and day.
#[test]
fn a_finnhub_read_gives_its_surprises() {
    let payload = json!([
        {"actual": 1.88, "estimate": 1.97, "period": "2026-03-31", "quarter": 2, "surprise": -0.09,
         "surprisePercent": -4.5685, "symbol": "TEST", "year": 2026},
        {"actual": 2.1, "estimate": null, "period": "2025-12-31", "quarter": 1, "symbol": "TEST",
         "year": 2026},
        {"actual": 1.0, "estimate": 1.0, "quarter": 4, "symbol": "TEST", "year": 2025}
    ]);
    let rows = super::finnhub::rows(
        &payload,
        "TEST",
        d("2026-10-14"),
        7,
        "earnings_TEST_20261014",
        9,
    );
    let stated: Vec<(i32, &str, f64)> = rows
        .iter()
        .map(|row| {
            (
                row.period_end.expect("an end"),
                row.stat.as_str(),
                row.value.expect("a value"),
            )
        })
        .collect();
    assert_eq!(
        stated,
        [
            (d("2026-03-31"), "ACTUAL", 1.88),
            (d("2026-03-31"), "ESTIMATE", 1.97),
            (d("2026-03-31"), "SURPRISE", -0.09),
            (d("2026-03-31"), "SURPRISE_PCT", -4.5685),
            (d("2025-12-31"), "ACTUAL", 2.1),
        ]
    );
    assert!(rows.iter().all(|row| row.kind == Kind::Surprise
        && row.observed_on == d("2026-10-14")
        && row.source_id == super::finnhub::SOURCE));
    assert_eq!(
        super::finnhub::key_parts("earnings_BRK.B_20261014"),
        Some(("BRK.B", "20261014"))
    );
    assert_eq!(super::finnhub::key_parts("earnings_X_2026"), None);
}

/// A Finnhub recommendation read gives each month's opinion counts, observed on the read's day and
/// available from its receipt; a count not stated (or negative) is no row, never a 0; a month whose
/// period is not `YYYY-MM-DD` is refused and counted.
#[test]
fn a_finnhub_recommendation_read_gives_its_counts() {
    let payload = json!([
        {"buy": 24, "hold": 7, "period": "2026-10-01", "sell": 0, "strongBuy": 13, "strongSell": 0,
         "symbol": "TEST"},
        {"buy": 22, "hold": null, "period": "2026-09-01", "sell": -1, "strongBuy": 12,
         "symbol": "TEST"},
        {"buy": 1, "period": "2026-08", "symbol": "TEST"}
    ]);
    let (rows, refused) = super::finnhub_recommendation::rows(
        &payload,
        "TEST",
        d("2026-10-14"),
        7,
        "recommendation_TEST_20261014",
        9,
    );
    assert_eq!(refused, 1);
    let stated: Vec<(i32, &str, f64)> = rows
        .iter()
        .map(|row| {
            (
                row.period_end.expect("an end"),
                row.metric.as_str(),
                row.value.expect("a value"),
            )
        })
        .collect();
    assert_eq!(
        stated,
        [
            (d("2026-10-01"), "strong_buy", 13.0),
            (d("2026-10-01"), "buy", 24.0),
            (d("2026-10-01"), "hold", 7.0),
            (d("2026-10-01"), "sell", 0.0),
            (d("2026-10-01"), "strong_sell", 0.0),
            (d("2026-09-01"), "strong_buy", 12.0),
            (d("2026-09-01"), "buy", 22.0),
        ]
    );
    assert!(rows.iter().all(|row| row.kind == Kind::Recommendation
        && row.period_kind.as_deref() == Some("MONTH")
        && row.stat == "COUNT"
        && row.observed_on == d("2026-10-14")
        && row.available_at_ns == 7
        && row.source_id == super::finnhub_recommendation::SOURCE));
    assert_eq!(
        super::finnhub_recommendation::key_parts("recommendation_BRK.B_20261014"),
        Some(("BRK.B", "20261014"))
    );
    assert_eq!(
        super::finnhub_recommendation::key_parts("earnings_X_20261014"),
        None
    );
}

/// A kept KIS opinion is one firm's target and opinion of its day, available from when it was
/// first seen; a row without a firm, a day or anything stated is not read; a 0 target is none.
#[test]
fn kept_kis_opinions_give_targets() {
    let record = json!({"rows": [
        {"stck_bsop_date": "20261013", "mbcr_name": "A증권", "invt_opnn": "매수",
         "hts_goal_prc": "95,000", "first_seen_at_ns": 20},
        {"stck_bsop_date": "20261001", "mbcr_name": "B증권", "invt_opnn": "중립",
         "hts_goal_prc": "0", "first_seen_at_ns": 10},
        {"stck_bsop_date": "20261001", "mbcr_name": "", "invt_opnn": "매수", "first_seen_at_ns": 10},
        {"stck_bsop_date": "2026", "mbcr_name": "C증권", "invt_opnn": "매수", "first_seen_at_ns": 10}
    ]});
    let rows = super::kis::rows(&record, "005930", "opinions_005930", 9);
    type Read<'r> = (i32, &'r str, Option<f64>, Option<&'r str>, i64);
    let read: Vec<Read<'_>> = rows
        .iter()
        .map(|row| {
            (
                row.observed_on,
                row.firm.as_deref().expect("a firm"),
                row.value,
                row.text.as_deref(),
                row.available_at_ns,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (d("2026-10-13"), "A증권", Some(95_000.0), Some("매수"), 20),
            (d("2026-10-01"), "B증권", None, Some("중립"), 10),
        ]
    );
    assert!(
        rows.iter()
            .all(|row| row.kind == Kind::Target && row.market == "KR")
    );
    assert_eq!(rows[1].currency, None);
}

/// A kr_est snapshot gives the estimate years' columns (E-marked labels) of the pinned rows, in
/// won, observed on the estimate's day; an actual year, an unmarked label (a snapshot before the
/// mark was kept) or no estimate day gives none.
#[test]
fn kis_estimate_snapshots_give_the_marked_years() {
    let cells: std::collections::BTreeMap<String, f64> = [
        ("o1_estdate", 20_260_812.0),
        ("o4_r00_dt", 2025.12),
        ("o4_r00_dt_e", 0.0),
        ("o4_r01_dt", 2026.12),
        ("o4_r01_dt_e", 1.0),
        ("o4_r02_dt", 2027.12),
        ("o2_r00_data1", 122_847.0),
        ("o2_r00_data2", 133_663.0),
        ("o2_r00_data3", 137_057.0),
        ("o2_r02_data2", 4_893.0),
        ("o3_r01_data2", 111_828.0),
        ("o2_r04_data2", 2_230.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let rows = super::kis_estimates::rows(&cells, "000120", 50, "kr_est@50", 9);
    type Read<'r> = (&'r str, Option<i32>, Option<f64>, i32, &'r str);
    let read: Vec<Read<'_>> = rows
        .iter()
        .map(|row| {
            (
                row.metric.as_str(),
                row.period_end,
                row.value,
                row.observed_on,
                row.stat.as_str(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (
                "revenue",
                Some(d("2026-12-31")),
                Some(133_663.0e8),
                d("2026-08-12"),
                "VALUE"
            ),
            (
                "operating_profit",
                Some(d("2026-12-31")),
                Some(4_893.0e8),
                d("2026-08-12"),
                "VALUE"
            ),
            (
                "eps",
                Some(d("2026-12-31")),
                Some(111_828.0 * 0.1),
                d("2026-08-12"),
                "VALUE"
            ),
        ]
    );
    assert!(rows.iter().all(|row| row.kind == Kind::Estimate
        && row.available_at_ns == 50
        && row.currency.as_deref() == Some("KRW")));
    let mut undated = cells.clone();
    undated.remove("o1_estdate");
    assert!(super::kis_estimates::rows(&undated, "000120", 50, "r", 9).is_empty());
    assert!(
        super::kis_estimates::reads("o2_r00_data5") && super::kis_estimates::reads("o4_r03_dt_e")
    );
    assert!(
        !super::kis_estimates::reads("o2_r04_data1") && !super::kis_estimates::reads("o1_capital")
    );
}
