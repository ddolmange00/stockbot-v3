//! Public-domain macro series of the desk's macro panel (`plan/impl/DESK-1018.md` §5.5, f1
//! 2026-10-18): the dollar, the main currencies and crude oil, read from the U.S. government
//! publishers themselves into `features.v1` `MKT:US` (`STAT`).
//!
//! # Why these sources (2026-10-18 terms check, `docs/research/handoff-20261018/t3.md`)
//!
//! FRED was the first plan and is **not used**: its legal terms forbid storing FRED content or
//! incorporating it in a database without written consent (fred.stlouisfed.org/legal (p)), and
//! Coinbase's note on its bitcoin series forbids reproduction. The publishers below put their data
//! in the public domain:
//!
//! * Federal Reserve Board, H.10 — "information on Board's website is in the public domain and
//!   may be copied and distributed without permission" (federalreserve.gov/disclaimer.htm).
//! * U.S. Energy Information Administration — "U.S. government publications are in the public
//!   domain … You may use and/or distribute any of our data, files, databases" (eia.gov/about/
//!   copyrights_reuse.php); cite as "Source: U.S. Energy Information Administration".
//!
//! | publisher | series | feature | unit |
//! |---|---|---|---|
//! | Fed H.10 | `JRXWTFB_N.B` Nominal Broad Dollar Index | `us_macro_usd_broad` | index, Jan 2006 = 100 |
//! | Fed H.10 | `JRXWTFN_N.B` Nominal Advanced Foreign Economies Dollar Index | `us_macro_usd_afe` | index |
//! | Fed H.10 | `JRXWTFO_N.B` Nominal Emerging Market Economies Dollar Index | `us_macro_usd_eme` | index |
//! | Fed H.10 | `RXI$US_N.B.EU` euro | `us_macro_fx_eur` | USD per EUR |
//! | Fed H.10 | `RXI_N.B.JA` yen | `us_macro_fx_jpy` | JPY per USD |
//! | Fed H.10 | `RXI_N.B.CH` yuan | `us_macro_fx_cny` | CNY per USD |
//! | Fed H.10 | `RXI_N.B.KO` won | `us_macro_fx_krw` | KRW per USD (New York noon buying rate) |
//! | EIA | `RWTC` WTI Cushing spot | `us_macro_wti` | USD per barrel |
//! | EIA | `RBRTE` Brent Europe spot | `us_macro_brent` | USD per barrel |
//!
//! # The answers (read 2026-10-18)
//!
//! * H.10 Data Download Program, one CSV per package (`Output.aspx?rel=H10&series=<package>&…&
//!   filetype=csv&label=include&layout=seriescolumn&type=package`): six label lines, the last
//!   `"Time Period","<id>",…`, then `YYYY-MM-DD,<value>,…`; a missing value is `ND`. A column is
//!   found by its series id, never by position.
//! * EIA spot price history pages (`dnav/pet/hist/<SERIES>D.htm`): one table row a week, the
//!   week's label `YYYY Mon- D to Mon- D` (the year of its first day) and five cells Monday to
//!   Friday, a holiday blank. The row's first day is a Monday; cell `i` is that day + `i`.
//!
//! A row's `ts_ns` = 09:30 America/New_York of its date ([`crate::treasury::label_ns`]), its
//! `available_at_ns` = the receipt; a date already committed keeps its first receipt (a later
//! revision is a counted conflict, not written).

use std::path::Path;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use stock_analysis::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use stock_domain::lake::{market_features_segment, market_scope_id};
use stock_domain::market::MarketId;

use crate::treasury::label_ns;

/// `(H.10 package, [(series id, feature id)])` of every kept H.10 series.
pub const H10_PACKAGES: [(&str, &[(&str, &str)]); 2] = [
    (
        "122e3bcb627e8e53f1bf72a1a09cfb81",
        &[
            ("JRXWTFB_N.B", "us_macro_usd_broad"),
            ("JRXWTFN_N.B", "us_macro_usd_afe"),
            ("JRXWTFO_N.B", "us_macro_usd_eme"),
        ],
    ),
    (
        "60f32914ab61dfab590e0e470153e3ae",
        &[
            ("RXI$US_N.B.EU", "us_macro_fx_eur"),
            ("RXI_N.B.JA", "us_macro_fx_jpy"),
            ("RXI_N.B.CH", "us_macro_fx_cny"),
            ("RXI_N.B.KO", "us_macro_fx_krw"),
        ],
    ),
];
/// `(EIA series, feature id)` of every kept EIA spot series.
pub const EIA_SERIES: [(&str, &str); 2] = [("RWTC", "us_macro_wti"), ("RBRTE", "us_macro_brent")];
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_public_macro";
/// The rule revision recorded on the commit.
pub const RULE: &str = "public-macro.2026-10-18.1";
/// The first date asked of H.10 (the broad index's base year).
pub const H10_FROM: &str = "2006-01-01";

/// One kept value: the date, the feature id, the value.
pub type Observation = (NaiveDate, &'static str, f64);

/// The H.10 package's CSV address, every observation from [`H10_FROM`].
pub fn h10_url(package: &str) -> String {
    format!(
        "https://www.federalreserve.gov/datadownload/Output.aspx?rel=H10&series={package}\
         &lastobs=&from={H10_FROM}&to=&filetype=csv&label=include&layout=seriescolumn&type=package"
    )
}

/// The EIA series' daily history page.
pub fn eia_url(series: &str) -> String {
    format!("https://www.eia.gov/dnav/pet/hist/{series}D.htm")
}

fn unquote(cell: &str) -> &str {
    cell.trim().trim_matches('"').trim()
}

fn positive(value: &str, at: usize, what: &str) -> Result<f64, String> {
    let v: f64 = value
        .parse()
        .map_err(|_| format!("{at}행: {what} 값 {value:?}"))?;
    if !(v.is_finite() && v > 0.0) {
        return Err(format!("{at}행: {what} 값 {v} — 0 이하·비유한은 값이 아님"));
    }
    Ok(v)
}

/// The kept series of one H.10 package CSV, oldest first; a package without the `Time Period`
/// header line or without one of `series`' ids, or a date or value that does not read, is an
/// error naming the line.
pub fn parse_h10(text: &str, series: &[(&str, &'static str)]) -> Result<Vec<Observation>, String> {
    let mut lines = text.lines().enumerate();
    let header = loop {
        let Some((_, line)) = lines.next() else {
            return Err("Time Period 머리 줄 없음".to_owned());
        };
        if unquote(line.split(',').next().unwrap_or("")) == "Time Period" {
            break line.split(',').map(unquote).collect::<Vec<_>>();
        }
    };
    let mut at = Vec::new();
    for (id, feature) in series {
        let column = header
            .iter()
            .position(|c| c == id)
            .ok_or_else(|| format!("{id} 열 없음"))?;
        at.push((column, *feature));
    }
    let mut out = Vec::new();
    for (number, line) in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split(',').map(unquote).collect();
        let date = NaiveDate::parse_from_str(cells[0], "%Y-%m-%d")
            .map_err(|_| format!("{}행: 날짜 {:?}", number + 1, cells[0]))?;
        for (column, feature) in &at {
            let Some(value) = cells.get(*column) else {
                return Err(format!("{}행: 열이 모자람", number + 1));
            };
            if value.is_empty() || value.eq_ignore_ascii_case("ND") {
                continue;
            }
            out.push((date, *feature, positive(value, number + 1, feature)?));
        }
    }
    out.sort_by_key(|(date, feature, _)| (*date, *feature));
    Ok(out)
}

/// The first day of an EIA week label (`2026 Oct- 5 to Oct- 9` → 2026-10-05), which must be a
/// Monday.
fn week_start(label: &str) -> Result<NaiveDate, String> {
    let label = label.replace("&nbsp;", " ");
    let mut words = label.split_whitespace();
    let year: i32 = words
        .next()
        .and_then(|y| y.parse().ok())
        .ok_or_else(|| format!("주 이름 {label:?}"))?;
    let rest: String = words.collect::<Vec<_>>().join(" ");
    let first = rest.split(" to ").next().unwrap_or("");
    let (month, day) = first
        .split_once('-')
        .ok_or_else(|| format!("주 이름 {label:?}"))?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| *m == month.trim())
    .ok_or_else(|| format!("주 이름 {label:?}: 월"))?;
    let day: u32 = day
        .trim()
        .parse()
        .map_err(|_| format!("주 이름 {label:?}: 일"))?;
    let date = NaiveDate::from_ymd_opt(year, u32::try_from(month + 1).unwrap_or(1), day)
        .ok_or_else(|| format!("주 이름 {label:?}: 날짜"))?;
    if date.weekday() != Weekday::Mon {
        return Err(format!("주 이름 {label:?}: 월요일이 아님"));
    }
    Ok(date)
}

/// The text of every `<td …>…</td>` of `row`, in order.
fn cells_of(row: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = row;
    while let Some(open) = rest.find("<td") {
        let after = &rest[open..];
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(close) = body.find("</td>") else {
            break;
        };
        out.push(body[..close].replace("&nbsp;", " ").trim().to_owned());
        rest = &body[close + 5..];
    }
    out
}

/// The daily values of one EIA spot history page, oldest first: every table row whose first cell
/// is a week label and which has five more cells. A week label that does not read or a value that
/// is not a positive number is an error.
pub fn parse_eia(html: &str, feature: &'static str) -> Result<Vec<Observation>, String> {
    let mut out = Vec::new();
    let mut rest = html;
    let mut number = 0_usize;
    while let Some(open) = rest.find("<tr") {
        let after = &rest[open..];
        let Some(close) = after.find("</tr>") else {
            break;
        };
        let row = &after[..close];
        rest = &after[close + 5..];
        let cells = cells_of(row);
        if cells.len() != 6
            || !cells[0].contains(" to ")
            || !cells[0].starts_with(|c: char| c.is_ascii_digit())
        {
            continue;
        }
        number += 1;
        let start = week_start(&cells[0])?;
        for (offset, value) in cells[1..].iter().enumerate() {
            if value.is_empty() {
                continue;
            }
            let date = start + Duration::days(i64::try_from(offset).unwrap_or(0));
            out.push((date, feature, positive(value, number, feature)?));
        }
    }
    if out.is_empty() {
        return Err("표 줄 없음 — 페이지 모양이 바뀌었는지 확인".to_owned());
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

/// What one source's fetch gave: its name, and the values or why none.
pub type SourceResult = (String, Result<Vec<Observation>, String>);

/// Fetches every H.10 package and EIA series (one keyless call each). A source that fails does
/// not stop the others — its error is its own result.
pub async fn fetch() -> Result<Vec<SourceResult>, String> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .user_agent("stockbot-v3 personal research (desk macro panel)")
        .build()
        .map_err(|_| "HTTP 클라이언트를 만들지 못함".to_owned())?;
    async fn body(http: &reqwest::Client, url: &str) -> Result<String, String> {
        let response = http.get(url).send().await.map_err(|e| {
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
        response
            .text()
            .await
            .map_err(|_| "본문을 받지 못함".to_owned())
    }
    let mut out = Vec::new();
    for (package, series) in H10_PACKAGES {
        let result = body(&http, &h10_url(package))
            .await
            .and_then(|text| parse_h10(&text, series));
        out.push((format!("H10:{package}"), result));
    }
    for (series, feature) in EIA_SERIES {
        let result = body(&http, &eia_url(series))
            .await
            .and_then(|text| parse_eia(&text, feature));
        out.push((format!("EIA:{series}"), result));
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
            "source:federalreserve.gov H.10 · eia.gov spot prices (public domain)".to_owned(),
        ],
        dry_run,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 2026-10-18 answer's head (package 122e3bcb…), an `ND` added.
    const H10: &str = "\"Series Description\",\"Nominal Broad Dollar Index\",\"Nominal Advanced Foreign Economies Dollar Index\",\"Nominal Emerging Market Economies Dollar Index\"\n\
\"Unit:\",\"Index:_1997_Jan_100\",\"Index:_1997_Jan_100\",\"Index:_1997_Jan_100\"\n\
\"Multiplier:\",\"1\",\"1\",\"1\"\n\
\"Currency:\",\"NA\",\"NA\",\"NA\"\n\
\"Unique Identifier: \",\"H10/H10/JRXWTFB_N.B\",\"H10/H10/JRXWTFN_N.B\",\"H10/H10/JRXWTFO_N.B\"\n\
\"Time Period\",\"JRXWTFB_N.B\",\"JRXWTFN_N.B\",\"JRXWTFO_N.B\"\n\
2026-10-08,121.4469,115.2510,129.4339\n\
2026-10-09,121.6023,ND,129.7715\n";

    #[test]
    fn an_h10_package_reads_by_series_id_nd_skipped() {
        let values = parse_h10(H10, H10_PACKAGES[0].1).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        assert_eq!(values.len(), 5, "six cells less the ND");
        assert!(values.contains(&(day(9), "us_macro_usd_broad", 121.6023)));
        assert!(
            !values
                .iter()
                .any(|(d, f, _)| *d == day(9) && *f == "us_macro_usd_afe")
        );
        assert!(parse_h10(H10, &[("NOPE", "us_macro_x")]).is_err());
        assert!(parse_h10("no header\n2026-10-09,1\n", H10_PACKAGES[0].1).is_err());
    }

    /// Two rows of the 2026-10-18 RWTCD page (one with a holiday blank) and a non-data row.
    const EIA: &str = "<table><tr>\n <td class='B6'>&nbsp;&nbsp;2026 Oct- 5 to Oct- 9</td>\n <td class='B3'>96.13</td>\n <td class='B3'>96.24</td>\n <td class='B3'>95.02</td>\n <td class='B3'>98.26</td>\n <td class='B3'>98.73</td>\n </tr>\n<tr>\n <td height='10'></td>\n </tr>\n<tr>\n <td class='B6'>&nbsp;&nbsp;2025 Dec-29 to Jan- 2</td>\n <td class='B3'>70.10</td>\n <td class='B3'>70.20</td>\n <td class='B3'>70.30</td>\n <td class='B3'></td>\n <td class='B3'>70.50</td>\n </tr></table>";

    #[test]
    fn an_eia_week_is_five_days_from_its_monday_across_a_year() {
        let values = parse_eia(EIA, "us_macro_wti").unwrap();
        assert_eq!(values.len(), 9, "ten cells less the holiday blank");
        assert_eq!(
            values[0],
            (
                NaiveDate::from_ymd_opt(2025, 12, 29).unwrap(),
                "us_macro_wti",
                70.10
            )
        );
        // The week crosses the year: its Friday is 2026-01-02.
        assert!(values.contains(&(
            NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
            "us_macro_wti",
            70.50
        )));
        assert!(values.contains(&(
            NaiveDate::from_ymd_opt(2026, 10, 9).unwrap(),
            "us_macro_wti",
            98.73
        )));
        assert!(parse_eia("<table></table>", "us_macro_wti").is_err());
        assert!(week_start("2026 Oct- 6 to Oct-10").is_err(), "not a Monday");
    }

    #[test]
    fn rows_are_market_scope_at_the_new_york_open() {
        let values = parse_h10(H10, H10_PACKAGES[0].1).unwrap();
        let rows = rows(&values, 7).unwrap();
        assert!(
            rows.iter()
                .all(|r| r.instrument_id == "MKT:US" && r.available_at_ns == 7)
        );
        assert_eq!(rows[0].ts_ns, label_ns(values[0].0).unwrap());
    }
}
