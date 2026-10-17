//! Keyless FRED series of the desk's macro panel (`plan/impl/DESK-1018.md` §5.5, f1 2026-10-18):
//! the dollar, oil, copper and bitcoin the panel shows next to the curve ([`crate::treasury`]) —
//! one `fredgraph.csv` per series into `features.v1` `MKT:US` (`STAT`).
//!
//! | series | what | cadence | feature |
//! |---|---|---|---|
//! | `DTWEXBGS` | Fed H.10 Nominal Broad U.S. Dollar Index (Jan 2006 = 100) — the dollar gauge (ICE DXY is licensed) | daily, updated weekly | `us_macro_usd_broad` |
//! | `DCOILWTICO` | WTI crude, Cushing spot, USD/bbl (EIA) | daily | `us_macro_wti` |
//! | `DCOILBRENTEU` | Brent crude, Europe spot, USD/bbl (EIA) | daily | `us_macro_brent` |
//! | `CBBTCUSD` | Coinbase bitcoin, USD | daily (7 days) | `us_macro_btc` |
//! | `PCOPPUSDM` | IMF global copper price, USD/metric ton | monthly | `us_macro_copper` |
//!
//! The source: `https://fred.stlouisfed.org/graph/fredgraph.csv?id=<series>` (read 2026-10-18:
//! header `observation_date,<series>`, dates `YYYY-MM-DD`, oldest first, the whole history). A
//! blank or `.` cell is no row (FRED's missing mark — never a zero). FRED's terms leave each
//! series' copyright with its owner; these rows are read for this personal desk only and are not
//! republished (`docs/research/handoff-20261018/t3.md`).
//!
//! A row's `ts_ns` = 09:30 America/New_York of its observation date (the treasury rule; a monthly
//! series is labelled at its month's first day — the value describes the month, and as-of reads
//! go by `available_at_ns`), `available_at_ns` = the receipt. A date already committed keeps its
//! first receipt: a later revision is counted as a conflict and not written (`features.v1` cannot
//! restate an instant).

use std::path::Path;

use chrono::NaiveDate;
use stock_analysis::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use stock_domain::lake::{market_features_segment, market_scope_id};
use stock_domain::market::MarketId;

use crate::treasury::label_ns;

/// `(FRED series, feature id)` of every kept series.
pub const SERIES: [(&str, &str); 5] = [
    ("DTWEXBGS", "us_macro_usd_broad"),
    ("DCOILWTICO", "us_macro_wti"),
    ("DCOILBRENTEU", "us_macro_brent"),
    ("CBBTCUSD", "us_macro_btc"),
    ("PCOPPUSDM", "us_macro_copper"),
];
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_fred";
/// The rule revision recorded on the commit.
pub const RULE: &str = "fred-macro-series.2026-10-18.1";

/// One kept value: the observation date, the feature id, the value.
pub type Observation = (NaiveDate, &'static str, f64);

/// The series' CSV address.
pub fn csv_url(series: &str) -> String {
    format!("https://fred.stlouisfed.org/graph/fredgraph.csv?id={series}")
}

/// The values of one series' CSV, oldest first; a header that does not name `series`, or a date
/// or value that does not read, is an error naming the line.
pub fn parse_csv(
    series: &str,
    feature: &'static str,
    text: &str,
) -> Result<Vec<Observation>, String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header = lines.next().ok_or("빈 CSV")?;
    let columns: Vec<&str> = header.split(',').map(str::trim).collect();
    let date_at = columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case("observation_date") || c.eq_ignore_ascii_case("DATE"))
        .ok_or_else(|| format!("날짜 열 없음 — 헤더 {header}"))?;
    let value_at = columns
        .iter()
        .position(|c| *c == series)
        .ok_or_else(|| format!("{series} 열 없음 — 헤더 {header}"))?;
    let mut out = Vec::new();
    for (number, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        let (Some(date), Some(value)) = (cells.get(date_at), cells.get(value_at)) else {
            return Err(format!("{}행: 열이 모자람", number + 2));
        };
        let date = NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map_err(|_| format!("{}행: 날짜 {date:?}", number + 2))?;
        if value.is_empty() || *value == "." {
            continue;
        }
        let v: f64 = value
            .parse()
            .map_err(|_| format!("{}행: 값 {value:?}", number + 2))?;
        if !(v.is_finite() && v > 0.0) {
            return Err(format!(
                "{}행: 값 {v} — 0 이하·비유한은 값이 아님",
                number + 2
            ));
        }
        out.push((date, feature, v));
    }
    out.sort_by_key(|(date, _, _)| *date);
    out.dedup_by_key(|(date, _, _)| *date);
    Ok(out)
}

/// The `features.v1` rows of `observations`, received at `received_ns`.
pub fn rows(observations: &[Observation], received_ns: i64) -> Result<Vec<OwnedFeature>, String> {
    observations
        .iter()
        .map(|(date, feature, value)| {
            Ok(OwnedFeature {
                instrument_id: market_scope_id(MarketId::Us).to_owned(),
                ts_ns: label_ns(*date).ok_or_else(|| format!("{date}: 시각을 만들 수 없음"))?,
                feature_id: (*feature).to_owned(),
                feature_version: "1.0.0",
                value_kind: "STAT",
                value: Some(*value),
                value_raw: None,
                value_scale: None,
                sample_n: Some(1),
                available_at_ns: received_ns,
                quality: "HEALTHY",
            })
        })
        .collect()
}

/// What one series' fetch gave: the values, or why none.
pub type SeriesResult = (&'static str, Result<Vec<Observation>, String>);

/// Fetches every series of [`SERIES`] (one keyless call each). A series that fails does not stop
/// the others — its error is its own result.
pub async fn fetch() -> Result<Vec<SeriesResult>, String> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent("stockbot-v3 personal research (desk macro panel)")
        .build()
        .map_err(|_| "HTTP 클라이언트를 만들지 못함".to_owned())?;
    let mut out = Vec::new();
    for (series, feature) in SERIES {
        let result = async {
            let response = http.get(csv_url(series)).send().await.map_err(|e| {
                format!(
                    "전송 실패 ({})",
                    if e.is_timeout() {
                        "시간 초과"
                    } else {
                        "연결"
                    }
                )
            })?;
            let status = response.status().as_u16();
            if status != 200 {
                return Err(format!("HTTP {status}"));
            }
            let text = response
                .text()
                .await
                .map_err(|_| "본문을 받지 못함".to_owned())?;
            parse_csv(series, feature, &text)
        }
        .await;
        out.push((series, result));
    }
    Ok(out)
}

/// Commits `observations` into `features_root` (`…/lake/features`).
pub fn commit(
    features_root: &Path,
    observations: &[Observation],
    received_ns: i64,
    dry_run: bool,
) -> Result<Vec<PartitionWrite>, String> {
    let rows = rows(observations, received_ns)?;
    commit_features(
        features_root,
        rows,
        |row| Ok(market_features_segment(MarketId::Us, &month_of(row.ts_ns)?)),
        WRITER_ID,
        &[
            format!("rule:{RULE}"),
            "source:fred.stlouisfed.org fredgraph.csv".to_owned(),
        ],
        dry_run,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_series_reads_by_its_header_missing_marks_skipped() {
        let csv = "observation_date,DCOILWTICO\n2026-10-12,.\n2026-10-13,71.25\n2026-10-14,\n2026-10-15,70.80\n";
        let values = parse_csv("DCOILWTICO", "us_macro_wti", csv).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        assert_eq!(
            values,
            vec![
                (day(13), "us_macro_wti", 71.25),
                (day(15), "us_macro_wti", 70.80)
            ]
        );
        // The older header spelling.
        assert_eq!(
            parse_csv(
                "DTWEXBGS",
                "us_macro_usd_broad",
                "DATE,DTWEXBGS\n2026-10-09,121.6023\n"
            )
            .unwrap()
            .len(),
            1
        );
    }

    #[test]
    fn a_wrong_header_a_bad_date_or_a_non_positive_value_is_an_error() {
        assert!(
            parse_csv(
                "DCOILWTICO",
                "us_macro_wti",
                "observation_date,DCOILBRENTEU\n2026-10-13,1\n"
            )
            .is_err()
        );
        assert!(
            parse_csv(
                "DCOILWTICO",
                "us_macro_wti",
                "observation_date,DCOILWTICO\n10/13/2026,1\n"
            )
            .is_err()
        );
        assert!(
            parse_csv(
                "DCOILWTICO",
                "us_macro_wti",
                "observation_date,DCOILWTICO\n2026-10-13,0\n"
            )
            .is_err()
        );
    }

    #[test]
    fn rows_are_market_scope_labelled_at_the_new_york_open() {
        let values = vec![(
            NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            "us_macro_copper",
            13542.82,
        )];
        let rows = rows(&values, 7).unwrap();
        assert_eq!(rows[0].instrument_id, "MKT:US");
        assert_eq!(rows[0].feature_id, "us_macro_copper");
        assert_eq!(rows[0].available_at_ns, 7);
        assert_eq!(rows[0].ts_ns, label_ns(values[0].0).unwrap());
        assert!(
            SERIES
                .iter()
                .all(|(s, f)| !s.is_empty() && f.starts_with("us_macro_"))
        );
    }
}
