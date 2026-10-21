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
//! * H.10 statistical release page's data file (`releases/h10/data/FRB_h10_xml.zip`, 2 MB): the
//!   zip holds `H10_data.xml` (SDMX compact, 27 MB) — one `<kf:Series … SERIES_NAME="<id>" …>`
//!   per series, its `<frb:Obs OBS_STATUS=… OBS_VALUE=… TIME_PERIOD="YYYY-MM-DD" />` rows; a
//!   missing value is `ND`. A series is found by its id, never by position. This replaced the Data
//!   Download Program's package CSV (`datadownload/Output.aspx?…&type=package`): the Board removes
//!   "Build Your Package" the week of 2026-11-09 and retires the DDP; "Historical data will remain
//!   available for download as XML files on statistical release pages" (terms addendum, Federal
//!   Reserve Board). Every failure names its cause code ([`H10_CAUSES`]).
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

/// `(series id, feature id)` of every kept H.10 series.
pub const H10_SERIES: [(&str, &str); 7] = [
    ("JRXWTFB_N.B", "us_macro_usd_broad"),
    ("JRXWTFN_N.B", "us_macro_usd_afe"),
    ("JRXWTFO_N.B", "us_macro_usd_eme"),
    ("RXI$US_N.B.EU", "us_macro_fx_eur"),
    ("RXI_N.B.JA", "us_macro_fx_jpy"),
    ("RXI_N.B.CH", "us_macro_fx_cny"),
    ("RXI_N.B.KO", "us_macro_fx_krw"),
];
/// The H.10 release page's data file (module doc).
pub const H10_XML_URL: &str = "https://www.federalreserve.gov/releases/h10/data/FRB_h10_xml.zip";
/// The data member of [`H10_XML_URL`]'s zip.
pub const H10_DATA_MEMBER: &str = "H10_data.xml";
/// The cause codes an H.10 read fails with: the download, the zip, its data member, a kept series
/// missing from it, a value that is not a positive number.
pub const H10_CAUSES: [&str; 5] = [
    "H10_RELEASE_FETCH_FAILED",
    "H10_ZIP_UNREADABLE",
    "H10_DATA_XML_MISSING",
    "H10_SERIES_MISSING",
    "H10_VALUE_INVALID",
];
/// `(EIA series, feature id)` of every kept EIA spot series.
pub const EIA_SERIES: [(&str, &str); 2] = [("RWTC", "us_macro_wti"), ("RBRTE", "us_macro_brent")];
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_public_macro";
/// The rule revision recorded on the commit.
pub const RULE: &str = "public-macro.2026-10-18.1";
/// The first date kept of H.10 (the broad index's base year; the file reaches back to 1971).
pub const H10_FROM: &str = "2006-01-01";

/// One kept value: the date, the feature id, the value.
pub type Observation = (NaiveDate, &'static str, f64);

/// The EIA series' daily history page.
pub fn eia_url(series: &str) -> String {
    format!("https://www.eia.gov/dnav/pet/hist/{series}D.htm")
}

/// A spot price: any finite number. WTI settled at -36.98 on 2020-04-20, a real price, so the
/// positivity rule of an exchange rate does not apply (2026-10-19/20: that one row refused the
/// whole EIA page and with it every H.10 and Brent row of the run).
fn finite(value: &str, at: usize, what: &str) -> Result<f64, String> {
    let v: f64 = value
        .parse()
        .map_err(|_| format!("{at}행: {what} 값 {value:?}"))?;
    if !v.is_finite() {
        return Err(format!("{at}행: {what} 값 {v} — 비유한은 값이 아님"));
    }
    Ok(v)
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
pub fn parse_h10_xml(
    xml: &str,
    series: &[(&str, &'static str)],
) -> Result<Vec<Observation>, String> {
    let from = NaiveDate::parse_from_str(H10_FROM, "%Y-%m-%d").map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut seen = Vec::new();
    // Each series block runs from its `<kf:Series` tag to the next one.
    let mut blocks = xml.split("<kf:Series ").skip(1);
    for block in blocks.by_ref() {
        let Some(id) = attribute(block, "SERIES_NAME") else {
            continue;
        };
        let Some(&(_, feature)) = series.iter().find(|(want, _)| *want == id) else {
            continue;
        };
        seen.push(id);
        for obs in block.split("<frb:Obs ").skip(1) {
            let (Some(day), Some(value)) =
                (attribute(obs, "TIME_PERIOD"), attribute(obs, "OBS_VALUE"))
            else {
                continue;
            };
            if value.eq_ignore_ascii_case("ND")
                || attribute(obs, "OBS_STATUS").is_some_and(|s| s.eq_ignore_ascii_case("ND"))
            {
                continue;
            }
            let date = NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_err(|_| format!("H10_VALUE_INVALID: {id} 날짜 {day:?}"))?;
            if date < from {
                continue;
            }
            let number: f64 = value
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite() && *v > 0.0)
                .ok_or_else(|| format!("H10_VALUE_INVALID: {id} {day} 값 {value:?}"))?;
            out.push((date, feature, number));
        }
    }
    if let Some((id, _)) = series.iter().find(|(id, _)| !seen.contains(id)) {
        return Err(format!(
            "H10_SERIES_MISSING: {H10_DATA_MEMBER} 에 {id} 계열 없음"
        ));
    }
    out.sort_by_key(|(date, feature, _)| (*date, *feature));
    Ok(out)
}

/// The value of `name="…"` in the first tag of `text` (the tag ends at its `>`).
fn attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let tag = &text[..text.find('>').unwrap_or(text.len())];
    let key = format!(" {name}=\"");
    let at = format!(" {tag}").find(&key)?;
    let rest = &tag[at + key.len() - 1..];
    rest.find('"').map(|end| &rest[..end])
}

/// [`H10_DATA_MEMBER`] of the release page's zip, as text.
///
/// # Errors
///
/// `H10_ZIP_UNREADABLE` / `H10_DATA_XML_MISSING`.
pub fn h10_xml_from_zip(bytes: &[u8]) -> Result<String, String> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("H10_ZIP_UNREADABLE: {e}"))?;
    let mut member = archive
        .by_name(H10_DATA_MEMBER)
        .map_err(|_| format!("H10_DATA_XML_MISSING: zip 에 {H10_DATA_MEMBER} 없음"))?;
    let mut text = String::new();
    member
        .read_to_string(&mut text)
        .map_err(|e| format!("H10_ZIP_UNREADABLE: {H10_DATA_MEMBER} {e}"))?;
    Ok(text)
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
/// is a week label and which has five more cells, from [`H10_FROM`] on. A week label that does
/// not read or a value that is not a finite number is an error.
pub fn parse_eia(html: &str, feature: &'static str) -> Result<Vec<Observation>, String> {
    // The same floor as H.10: the lake's instants start at 2000, and the page reaches back to
    // 1986 (2026-10-19/20: a 1987-05 row refused the whole lake write, exit 3).
    let from = NaiveDate::parse_from_str(H10_FROM, "%Y-%m-%d").map_err(|e| e.to_string())?;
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
            if date < from {
                continue;
            }
            out.push((date, feature, finite(value, number, feature)?));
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

/// Fetches the H.10 release file and every EIA series (one keyless call each). A source that
/// fails does not stop the others — its error is its own result.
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
    let h10 = match http.get(H10_XML_URL).send().await {
        Ok(response) if response.status().as_u16() == 200 => response
            .bytes()
            .await
            .map_err(|_| "H10_RELEASE_FETCH_FAILED: 본문을 받지 못함".to_owned())
            .and_then(|bytes| h10_xml_from_zip(&bytes))
            .and_then(|xml| parse_h10_xml(&xml, &H10_SERIES)),
        Ok(response) => Err(format!(
            "H10_RELEASE_FETCH_FAILED: HTTP {}",
            response.status().as_u16()
        )),
        Err(e) => Err(format!(
            "H10_RELEASE_FETCH_FAILED: 전송 실패 ({})",
            if e.is_timeout() {
                "시간 초과"
            } else {
                "연결"
            }
        )),
    };
    out.push(("H10:release_xml".to_owned(), h10));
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

    /// The release file's shape (2026-10-18 `H10_data.xml`): two kept series, an `ND`, a row
    /// before [`H10_FROM`], a series not kept.
    const H10: &str = r#"<frb:DataSet id="H10">
    <kf:Series CURRENCY="NA" FREQ="9" FX="BRD" SERIES_NAME="JRXWTFB_N.B" UNIT="Index:_1997_Jan_100" UNIT_MULT="1">
      <frb:Annotations><common:Annotation><common:AnnotationText>Nominal Broad Dollar Index</common:AnnotationText></common:Annotation></frb:Annotations>
      <frb:Obs OBS_STATUS="A" OBS_VALUE="101.4155" TIME_PERIOD="2005-12-30" />
      <frb:Obs OBS_STATUS="A" OBS_VALUE="121.4469" TIME_PERIOD="2026-10-08" />
      <frb:Obs OBS_STATUS="ND" OBS_VALUE="ND" TIME_PERIOD="2026-10-09" />
    </kf:Series>
    <kf:Series CURRENCY="KRW" FREQ="9" FX="KRW" SERIES_NAME="RXI_N.B.KO" UNIT="Currency" UNIT_MULT="1">
      <frb:Obs OBS_STATUS="A" OBS_VALUE="1380.5000" TIME_PERIOD="2026-10-09" />
    </kf:Series>
    <kf:Series CURRENCY="CAD" FREQ="9" FX="CAD" SERIES_NAME="RXI_N.B.CA" UNIT="Currency" UNIT_MULT="1">
      <frb:Obs OBS_STATUS="A" OBS_VALUE="1.3700" TIME_PERIOD="2026-10-09" />
    </kf:Series>
  </frb:DataSet>"#;

    const KEPT: [(&str, &str); 2] = [
        ("JRXWTFB_N.B", "us_macro_usd_broad"),
        ("RXI_N.B.KO", "us_macro_fx_krw"),
    ];

    #[test]
    fn the_release_file_reads_by_series_id_nd_and_old_rows_skipped() {
        let values = parse_h10_xml(H10, &KEPT).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        assert_eq!(
            values,
            vec![
                (day(8), "us_macro_usd_broad", 121.4469),
                (day(9), "us_macro_fx_krw", 1380.5)
            ],
            "the ND, the pre-2006 row and the series not kept leave"
        );
        let missing = parse_h10_xml(H10, &[("RXI_N.B.JA", "us_macro_fx_jpy")]).unwrap_err();
        assert!(missing.starts_with("H10_SERIES_MISSING"), "{missing}");
        let bad = H10.replace("1380.5000", "-1");
        assert!(
            parse_h10_xml(&bad, &KEPT)
                .unwrap_err()
                .starts_with("H10_VALUE_INVALID")
        );
        assert!(
            h10_xml_from_zip(b"not a zip")
                .unwrap_err()
                .starts_with("H10_ZIP_UNREADABLE")
        );
        assert_eq!(H10_SERIES.len(), 7);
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

    /// 2026-10-19/20: a 1987 row put an instant before the lake's range and the 2020-04-20 WTI
    /// print (-36.98) was refused as "not positive" — either one refused the whole run.
    #[test]
    fn an_eia_page_keeps_rows_from_2006_and_a_negative_spot_price() {
        let page = "<table><tr>\n <td class='B6'>&nbsp;&nbsp;1987 May-18 to May-22</td>\n <td class='B3'>19.10</td>\n <td class='B3'>19.20</td>\n <td class='B3'>19.30</td>\n <td class='B3'>19.40</td>\n <td class='B3'>19.50</td>\n </tr>\n<tr>\n <td class='B6'>&nbsp;&nbsp;2020 Apr-20 to Apr-24</td>\n <td class='B3'>-36.98</td>\n <td class='B3'>8.91</td>\n <td class='B3'>13.64</td>\n <td class='B3'>15.06</td>\n <td class='B3'>16.94</td>\n </tr></table>";
        let values = parse_eia(page, "us_macro_wti").unwrap();
        assert_eq!(values.len(), 5, "the 1987 week leaves: {values:?}");
        assert_eq!(
            values[0],
            (
                NaiveDate::from_ymd_opt(2020, 4, 20).unwrap(),
                "us_macro_wti",
                -36.98
            )
        );
    }

    #[test]
    fn rows_are_market_scope_at_the_new_york_open() {
        let values = parse_h10_xml(H10, &KEPT).unwrap();
        let rows = rows(&values, 7).unwrap();
        assert!(
            rows.iter()
                .all(|r| r.instrument_id == "MKT:US" && r.available_at_ns == 7)
        );
        assert_eq!(rows[0].ts_ns, label_ns(values[0].0).unwrap());
    }
}
