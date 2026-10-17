//! The US Treasury par yield curve: the company report's risk-free rate (`plan/impl/COMPANY-REPORT.md`
//! §1, lead 46 2026-10-14) and the desk's macro panel (`plan/impl/DESK-1018.md` §5.5, f1 2026-10-18)
//! — the U.S. Treasury's Daily Treasury Par Yield Curve Rates, the primary source, keyless — into
//! `features.v1` `MKT:US` `us_rate_ust_<tenor>` (`STAT`, percent), one feature per tenor of
//! [`TENORS`]. `us_rate_ust_10y` keeps its id (the company report reads it). FRED republishes the same
//! series but is not used (its terms forbid storing its content, `crate::public_macro`).
//!
//! The source: one CSV per calendar year,
//! `https://home.treasury.gov/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/<YYYY>/all?type=daily_treasury_yield_curve&field_tdr_date_value=<YYYY>&page&_format=csv`
//! (read 2026-10-14: header `Date,"1 Mo","1.5 Month","2 Mo","3 Mo","4 Mo","6 Mo","1 Yr","2 Yr","3 Yr","5 Yr","7 Yr","10 Yr","20 Yr","30 Yr"`,
//! dates `MM/DD/YYYY`, newest first). A column is found by its header, never by position. `10 Yr`
//! must be there (an error otherwise — the curve's anchor); another tenor's column absent from a
//! year's file is no rows for that tenor that year (the Treasury added `2 Mo` in 2018 and `4 Mo` in
//! 2022). A blank or `N/A` cell is no row (never a zero). `1.5 Month` (2025–) is not kept.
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

/// The anchor tenor's feature id (the company report's risk-free rate).
pub const FEATURE_ID: &str = "us_rate_ust_10y";
/// The anchor tenor's CSV column — required in every year's file.
pub const COLUMN: &str = "10 Yr";
/// `(CSV column, feature id)` of every kept tenor, shortest first.
pub const TENORS: [(&str, &str); 13] = [
    ("1 Mo", "us_rate_ust_1m"),
    ("2 Mo", "us_rate_ust_2m"),
    ("3 Mo", "us_rate_ust_3m"),
    ("4 Mo", "us_rate_ust_4m"),
    ("6 Mo", "us_rate_ust_6m"),
    ("1 Yr", "us_rate_ust_1y"),
    ("2 Yr", "us_rate_ust_2y"),
    ("3 Yr", "us_rate_ust_3y"),
    ("5 Yr", "us_rate_ust_5y"),
    ("7 Yr", "us_rate_ust_7y"),
    (COLUMN, FEATURE_ID),
    ("20 Yr", "us_rate_ust_20y"),
    ("30 Yr", "us_rate_ust_30y"),
];
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_treasury";
/// The rule revision recorded on the commit.
pub const RULE: &str = "treasury-par-yield-curve.2026-10-18.1";

/// One kept cell: the date, the tenor's feature id, the percent.
pub type CurvePoint = (NaiveDate, &'static str, f64);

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

/// Every kept cell of the file, oldest date first and [`TENORS`] order within a date; a header
/// without `Date` or [`COLUMN`], or a date or value that does not read, is an error naming the line.
pub fn parse_csv(text: &str) -> Result<Vec<CurvePoint>, String> {
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header = lines.next().ok_or("빈 CSV")?;
    let columns: Vec<&str> = header.split(',').map(unquote).collect();
    let date_at = columns
        .iter()
        .position(|c| *c == "Date")
        .ok_or("Date 열 없음")?;
    if !columns.contains(&COLUMN) {
        return Err(format!("{COLUMN} 열 없음 — 헤더 {header}"));
    }
    let present: Vec<(usize, &'static str)> = TENORS
        .iter()
        .filter_map(|(column, feature)| {
            columns
                .iter()
                .position(|c| c == column)
                .map(|at| (at, *feature))
        })
        .collect();
    let mut out = Vec::new();
    for (number, line) in lines.enumerate() {
        let cells: Vec<&str> = line.split(',').map(unquote).collect();
        let Some(date) = cells.get(date_at) else {
            return Err(format!("{}행: 열이 모자람", number + 2));
        };
        let date = NaiveDate::parse_from_str(date, "%m/%d/%Y")
            .map_err(|_| format!("{}행: 날짜 {date:?}", number + 2))?;
        for (at, feature) in &present {
            let Some(value) = cells.get(*at) else {
                return Err(format!("{}행: 열이 모자람", number + 2));
            };
            if value.is_empty() || value.eq_ignore_ascii_case("N/A") {
                continue;
            }
            let rate: f64 = value
                .parse()
                .map_err(|_| format!("{}행: {feature} 값 {value:?}", number + 2))?;
            // A bill can print 0.00 (2020–21, 2011–15); a negative or non-finite one is no value.
            if !(rate.is_finite() && rate >= 0.0) {
                return Err(format!(
                    "{}행: {feature} 값 {rate} — 음수·비유한은 값이 아님",
                    number + 2
                ));
            }
            out.push((date, *feature, rate));
        }
    }
    let order = |feature: &str| TENORS.iter().position(|(_, f)| *f == feature);
    out.sort_by_key(|(date, feature, _)| (*date, order(feature)));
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

/// The `features.v1` rows of `points`, received at `received_ns`.
pub fn rows(points: &[CurvePoint], received_ns: i64) -> Result<Vec<OwnedFeature>, String> {
    points
        .iter()
        .map(|(date, feature, rate)| {
            Ok(OwnedFeature {
                instrument_id: market_scope_id(MarketId::Us).to_owned(),
                ts_ns: label_ns(*date).ok_or_else(|| format!("{date}: 시각을 만들 수 없음"))?,
                feature_id: (*feature).to_owned(),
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
pub async fn fetch(years: &[i32]) -> Result<Vec<CurvePoint>, String> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent("stockbot-v3 personal research (Treasury par yield curve)")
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
    let order = |feature: &str| TENORS.iter().position(|(_, f)| *f == feature);
    out.sort_by_key(|(date, feature, _)| (*date, order(feature)));
    out.dedup_by_key(|(date, feature, _)| (*date, *feature));
    Ok(out)
}

/// Commits `points` into `features_root` (`…/lake/features`).
pub fn commit(
    features_root: &Path,
    points: &[CurvePoint],
    received_ns: i64,
    dry_run: bool,
) -> Result<Vec<PartitionWrite>, String> {
    let rows = rows(points, received_ns)?;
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

    /// The 2026-10-14 answer's first lines (newest first), with a blank 10-year cell added.
    const CSV: &str = "Date,\"1 Mo\",\"1.5 Month\",\"2 Mo\",\"3 Mo\",\"4 Mo\",\"6 Mo\",\"1 Yr\",\"2 Yr\",\"3 Yr\",\"5 Yr\",\"7 Yr\",\"10 Yr\",\"20 Yr\",\"30 Yr\"\n\
10/09/2026,4.13,4.13,4.13,4.25,4.29,4.32,4.47,4.80,4.89,5.02,5.13,5.24,5.65,5.60\n\
10/08/2026,4.14,4.14,4.13,4.23,4.29,4.30,4.44,4.75,4.85,4.99,5.11,5.22,5.64,5.60\n\
10/07/2026,4.07,4.13,4.14,4.22,4.28,4.28,4.42,4.77,4.87,5.03,5.15,,5.71,5.67\n";

    fn on(points: &[CurvePoint], feature: &str) -> Vec<(NaiveDate, f64)> {
        points
            .iter()
            .filter(|(_, f, _)| *f == feature)
            .map(|(d, _, v)| (*d, *v))
            .collect()
    }

    #[test]
    fn every_tenor_by_its_header_oldest_first_blank_skipped() {
        let points = parse_csv(CSV).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        assert_eq!(
            on(&points, FEATURE_ID),
            vec![(day(8), 5.22), (day(9), 5.24)]
        );
        assert_eq!(
            on(&points, "us_rate_ust_2y"),
            vec![(day(7), 4.77), (day(8), 4.75), (day(9), 4.80)]
        );
        // 13 tenors × 3 dates − the blank 10-year cell; `1.5 Month` is not kept.
        assert_eq!(points.len(), 13 * 3 - 1);
        assert_eq!(points[0], (day(7), "us_rate_ust_1m", 4.07));
        assert!(
            points
                .iter()
                .all(|(_, f, _)| TENORS.iter().any(|(_, t)| t == f))
        );
    }

    #[test]
    fn the_ten_year_is_required_other_tenors_may_be_absent() {
        assert!(parse_csv("Date,\"5 Yr\"\n10/09/2026,5.0\n").is_err());
        // A 2017 file has no `2 Mo` / `4 Mo` columns: those tenors are simply absent.
        let old = parse_csv("Date,\"1 Mo\",\"10 Yr\"\n12/29/2017,1.20,2.40\n").unwrap();
        assert_eq!(old.len(), 2);
        assert!(parse_csv("Date,\"10 Yr\"\n2026-10-09,5.0\n").is_err());
        assert!(parse_csv("Date,\"10 Yr\"\n10/09/2026,-0.1\n").is_err());
        // A zero bill yield is a value (2020–21), not a missing cell.
        let zero = parse_csv("Date,\"1 Mo\",\"10 Yr\"\n04/09/2020,0.00,0.73\n").unwrap();
        assert_eq!(zero[0].2, 0.0);
    }

    #[test]
    fn a_row_is_labelled_at_the_new_york_open() {
        // 2026-10-09 09:30 EDT = 13:30 UTC.
        let at = label_ns(NaiveDate::from_ymd_opt(2026, 10, 9).unwrap()).unwrap();
        assert_eq!(at, 1_791_552_600_000_000_000);
        let rows = rows(&parse_csv(CSV).unwrap(), 42).unwrap();
        let ten = rows
            .iter()
            .filter(|r| r.feature_id == FEATURE_ID)
            .next_back()
            .unwrap();
        assert_eq!(ten.instrument_id, "MKT:US");
        assert_eq!(
            (ten.value, ten.available_at_ns, ten.ts_ns),
            (Some(5.24), 42, at)
        );
    }
}
