//! The US risk-free rate of the company report (`plan/impl/COMPANY-REPORT.md` §1, lead 46
//! 2026-10-14): the 10-year par yield of the U.S. Treasury's Daily Treasury Par Yield Curve
//! Rates — the primary source, keyless — into `features.v1` `MKT:US` `us_rate_ust_10y` (`STAT`,
//! percent). FRED `DGS10` republishes the same series and is the stated fallback only.
//!
//! The source: one CSV per calendar year,
//! `https://home.treasury.gov/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/<YYYY>/all?type=daily_treasury_yield_curve&field_tdr_date_value=<YYYY>&page&_format=csv`
//! (read 2026-10-14: header `Date,"1 Mo",…,"10 Yr","20 Yr","30 Yr"`, dates `MM/DD/YYYY`, newest
//! first). The column is found by its header `10 Yr`, never by position; a blank or `N/A` cell is
//! no row (never a zero).
//!
//! A row's `ts_ns` = 09:30 America/New_York of its date (the daily label rule of the market
//! features; a bond-market day the equity calendar closes still has its own date), its
//! `available_at_ns` = the receipt. A date already committed keeps its first receipt
//! (`stock_analysis::feature_commit`): a re-run adds only the new dates.

use std::path::Path;

use chrono::{NaiveDate, TimeZone};
use chrono_tz::America::New_York;
use stock_analysis::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use stock_domain::lake::{market_features_segment, market_scope_id};
use stock_domain::market::MarketId;

/// The feature id.
pub const FEATURE_ID: &str = "us_rate_ust_10y";
/// The CSV column.
pub const COLUMN: &str = "10 Yr";
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_treasury";
/// The rule revision recorded on the commit.
pub const RULE: &str = "treasury-par-yield-10y.2026-10-14.1";

/// The year's CSV address.
pub fn csv_url(year: i32) -> String {
    format!(
        "https://home.treasury.gov/resource-center/data-chart-center/interest-rates/\
         daily-treasury-rates.csv/{year}/all?type=daily_treasury_yield_curve\
         &field_tdr_date_value={year}&page&_format=csv"
    )
}

fn unquote(cell: &str) -> &str {
    cell.trim().trim_matches('"').trim()
}

/// `(date, percent)` of every row with a 10-year value, oldest first; a header without the column,
/// or a date or value that does not read, is an error naming the line.
pub fn parse_csv(text: &str) -> Result<Vec<(NaiveDate, f64)>, String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header = lines.next().ok_or("빈 CSV")?;
    let columns: Vec<&str> = header.split(',').map(unquote).collect();
    let date_at = columns
        .iter()
        .position(|c| *c == "Date")
        .ok_or("Date 열 없음")?;
    let value_at = columns
        .iter()
        .position(|c| *c == COLUMN)
        .ok_or_else(|| format!("{COLUMN} 열 없음 — 헤더 {header}"))?;
    let mut out = Vec::new();
    for (number, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').map(unquote).collect();
        let (Some(date), Some(value)) = (cells.get(date_at), cells.get(value_at)) else {
            return Err(format!("{}행: 열이 모자람", number + 2));
        };
        let date = NaiveDate::parse_from_str(date, "%m/%d/%Y")
            .map_err(|_| format!("{}행: 날짜 {date:?}", number + 2))?;
        if value.is_empty() || value.eq_ignore_ascii_case("N/A") {
            continue;
        }
        let rate: f64 = value
            .parse()
            .map_err(|_| format!("{}행: 값 {value:?}", number + 2))?;
        if !(rate.is_finite() && rate > 0.0) {
            return Err(format!(
                "{}행: 값 {rate} — 0 이하·비유한은 값이 아님",
                number + 2
            ));
        }
        out.push((date, rate));
    }
    out.sort_by_key(|(date, _)| *date);
    Ok(out)
}

/// 09:30 New York of `date`, UTC ns.
pub fn label_ns(date: NaiveDate) -> Option<i64> {
    let local = date.and_hms_opt(9, 30, 0)?;
    New_York
        .from_local_datetime(&local)
        .single()?
        .timestamp_nanos_opt()
}

/// The `features.v1` rows of `values`, received at `received_ns`.
pub fn rows(values: &[(NaiveDate, f64)], received_ns: i64) -> Result<Vec<OwnedFeature>, String> {
    values
        .iter()
        .map(|(date, rate)| {
            Ok(OwnedFeature {
                instrument_id: market_scope_id(MarketId::Us).to_owned(),
                ts_ns: label_ns(*date).ok_or_else(|| format!("{date}: 시각을 만들 수 없음"))?,
                feature_id: FEATURE_ID.to_owned(),
                feature_version: "1.0.0",
                value_kind: "STAT",
                value: Some(*rate),
                value_raw: None,
                value_scale: None,
                sample_n: Some(1),
                available_at_ns: received_ns,
                quality: "HEALTHY",
            })
        })
        .collect()
}

/// Fetches `years`' CSVs (one call each).
pub async fn fetch(years: &[i32]) -> Result<Vec<(NaiveDate, f64)>, String> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent("stockbot-v3 personal research (company report risk-free rate)")
        .build()
        .map_err(|_| "HTTP 클라이언트를 만들지 못함".to_owned())?;
    let mut out = Vec::new();
    for year in years {
        let response = http.get(csv_url(*year)).send().await.map_err(|e| {
            format!(
                "{year}: 전송 실패 ({})",
                if e.is_timeout() {
                    "시간 초과"
                } else {
                    "연결"
                }
            )
        })?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!("{year}: HTTP {status}"));
        }
        let text = response
            .text()
            .await
            .map_err(|_| format!("{year}: 본문을 받지 못함"))?;
        out.extend(parse_csv(&text).map_err(|e| format!("{year}: {e}"))?);
    }
    out.sort_by_key(|(date, _)| *date);
    out.dedup_by_key(|(date, _)| *date);
    Ok(out)
}

/// Commits `values` into `features_root` (`…/lake/features`).
pub fn commit(
    features_root: &Path,
    values: &[(NaiveDate, f64)],
    received_ns: i64,
    dry_run: bool,
) -> Result<Vec<PartitionWrite>, String> {
    let rows = rows(values, received_ns)?;
    commit_features(
        features_root,
        rows,
        |row| Ok(market_features_segment(MarketId::Us, &month_of(row.ts_ns)?)),
        WRITER_ID,
        &[
            format!("rule:{RULE}"),
            "source:home.treasury.gov daily_treasury_yield_curve".to_owned(),
        ],
        dry_run,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 2026-10-14 answer's first lines (newest first), with a blank cell added.
    const CSV: &str = "Date,\"1 Mo\",\"1.5 Month\",\"2 Mo\",\"3 Mo\",\"4 Mo\",\"6 Mo\",\"1 Yr\",\"2 Yr\",\"3 Yr\",\"5 Yr\",\"7 Yr\",\"10 Yr\",\"20 Yr\",\"30 Yr\"\n\
10/09/2026,4.13,4.13,4.13,4.25,4.29,4.32,4.47,4.80,4.89,5.02,5.13,5.24,5.65,5.60\n\
10/08/2026,4.14,4.14,4.13,4.23,4.29,4.30,4.44,4.75,4.85,4.99,5.11,5.22,5.64,5.60\n\
10/07/2026,4.07,4.13,4.14,4.22,4.28,4.28,4.42,4.77,4.87,5.03,5.15,,5.71,5.67\n";

    #[test]
    fn the_ten_year_by_its_header_oldest_first_blank_skipped() {
        let values = parse_csv(CSV).unwrap();
        assert_eq!(
            values,
            vec![
                (NaiveDate::from_ymd_opt(2026, 10, 8).unwrap(), 5.22),
                (NaiveDate::from_ymd_opt(2026, 10, 9).unwrap(), 5.24),
            ]
        );
        assert!(parse_csv("Date,\"5 Yr\"\n10/09/2026,5.0\n").is_err());
        assert!(parse_csv("Date,\"10 Yr\"\n2026-10-09,5.0\n").is_err());
        assert!(parse_csv("Date,\"10 Yr\"\n10/09/2026,0\n").is_err());
    }

    #[test]
    fn a_row_is_labelled_at_the_new_york_open() {
        // 2026-10-09 09:30 EDT = 13:30 UTC.
        let at = label_ns(NaiveDate::from_ymd_opt(2026, 10, 9).unwrap()).unwrap();
        assert_eq!(at, 1_791_552_600_000_000_000);
        let rows = rows(&parse_csv(CSV).unwrap(), 42).unwrap();
        assert_eq!(rows[1].instrument_id, "MKT:US");
        assert_eq!(rows[1].feature_id, FEATURE_ID);
        assert_eq!((rows[1].value, rows[1].available_at_ns), (Some(5.24), 42));
    }
}
