//! `stock-filings finra-regsho` (company_analysis US port, 8f handover 2026-10-15): FINRA's Reg SHO
//! daily short-sale volume — the consolidated NMS file, one per trade day — into `features.v1`
//! `us_regsho` (observe only, trading weight 0), the input of the company report's `short_flow`
//! section. The LuxAlgo CC0 dump the Python relied on for the same quantity (`us_shvol`) never
//! reached the lake: measured 2026-10-15, no `set=us_shvol` partition exists and the dump's
//! manifest is dated 2026-09-07.
//!
//! * The source: [`file_url`] (`CNMSshvol<YYYYMMDD>.txt`) — `|`-separated
//!   `Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market`, a header line and a trailer;
//!   FINRA TRF/ADF off-exchange trades only, not the whole market's short sales. No key.
//! * The window: every weekday of the last `--days` ([`DEFAULT_DAYS`], about ten trade days) New
//!   York days up to the run's; a weekday answering 403/404 is a holiday or not posted yet — a
//!   note, and the next run reads it again.
//! * A row (one symbol of one day): `ts_ns` = 09:30 America/New_York of the trade date; its
//!   `available_at_ns` = the file's `Last-Modified` when not after the receipt, else the receipt,
//!   never before the label. Short volume, short-exempt volume and total volume as exact `QTY`
//!   decimals — volumes may be fractional since 2026-02-23 — and one mark `STAT` 1 per reporting
//!   facility the `Market` field names (`us_regsho__facility_<code>`). The Python's row rules: six
//!   fields, the volumes non-negative, the total positive (a total ≤ 0 is refused, never a 0
//!   ratio), a market stated; a row of another date than the file's is dropped and counted; of a
//!   symbol twice the first is kept.
//! * The symbol: resolved through the US symbol master (provider `kis`, any venue) at the run's
//!   start; an unresolved symbol's rows are not written and are listed.
//! * Commit and manifests: [`crate::finra_shint::Delivery`] — per month partition
//!   `market=US/scope=INSTRUMENT/set=us_regsho/period=<YYYY-MM>`, a key already committed keeps its
//!   first receipt (the re-read of the window's files is a re-observation), lineage = the files
//!   (`finra_regsho:<YYYYMMDD>:<sha256[:16]>`) whose rows the partition holds.

use std::collections::{BTreeMap, HashSet};

use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
use chrono_tz::America::New_York;
use stock_analysis::feature_commit::{OwnedFeature, month_of};
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;

use crate::finra_shint::{Built, Collector, Received, SPACING, SettlementFile, decimal, get};

/// The source id (job manifests, revisions).
pub const SOURCE_ID: &str = "finra_regsho";
/// The contract's version.
pub const PROVIDER_VERSION: &str = "1.0.0";
/// The feature set (partition `set=`).
pub const FEATURE_SET: &str = "us_regsho";
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_finra_regsho";
/// New York days read back from the run's (weekdays only — about ten trade days).
pub const DEFAULT_DAYS: i64 = 14;

/// `finra-regsho`.
pub const REGSHO: Collector = Collector {
    command: "finra-regsho",
    source_id: SOURCE_ID,
    version: PROVIDER_VERSION,
    set: FEATURE_SET,
    writer_id: WRITER_ID,
};

/// A trade date's consolidated NMS file.
pub fn file_url(day: NaiveDate) -> String {
    format!(
        "https://cdn.finra.org/equity/regsho/daily/CNMSshvol{}.txt",
        day.format("%Y%m%d")
    )
}

/// 09:30 America/New_York of `day` (the trade-day label of the daily market features).
pub fn open_label_ns(day: NaiveDate) -> Option<i64> {
    New_York
        .from_local_datetime(&day.and_hms_opt(9, 30, 0)?)
        .single()?
        .timestamp_nanos_opt()
}

/// An exact non-negative decimal as `(raw, scale)` — Python's `Decimal.normalize()`: trailing
/// fractional zeros dropped, the scale at most 18, the raw within Int64; `None` otherwise.
pub fn exact_decimal(text: &str) -> Option<(i64, u8)> {
    let (negative, digits, mut exponent) = decimal(text.trim())?;
    let mut digits = digits.trim_start_matches('0').to_owned();
    if digits.is_empty() {
        return Some((0, 0));
    }
    while exponent < 0 && digits.ends_with('0') {
        digits.pop();
        exponent += 1;
    }
    let (raw, scale) = if exponent >= 0 {
        if exponent > 18 {
            return None;
        }
        (
            format!("{digits}{}", "0".repeat(usize::try_from(exponent).ok()?)),
            0,
        )
    } else {
        (digits, u8::try_from(-exponent).ok()?)
    };
    if scale > 18 {
        return None;
    }
    let value = raw.parse::<i128>().ok()?;
    let value = i64::try_from(if negative { -value } else { value }).ok()?;
    Some((value, scale))
}

/// One symbol's line of a day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeRow {
    /// The symbol, upper case.
    pub symbol: String,
    /// Short volume `(raw, scale)`.
    pub short: (i64, u8),
    /// Short-exempt volume `(raw, scale)`.
    pub exempt: (i64, u8),
    /// Total volume `(raw, scale)`, positive.
    pub total: (i64, u8),
    /// The reporting facilities the `Market` field names (lower case, `[a-z0-9]+`).
    pub facilities: Vec<String>,
}

/// One file read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DayRows {
    /// The day's rows, first of a symbol kept.
    pub rows: Vec<VolumeRow>,
    /// Lines of another date (dropped).
    pub other_day: usize,
    /// Lines refused by the row rules (dropped).
    pub refused: usize,
    /// A symbol's later lines (dropped).
    pub repeated: usize,
    /// Facility codes that are not `[a-z0-9]+` (not marked).
    pub odd_facilities: usize,
}

/// The rows of one day's file for `day` (module doc). Lines that are not six fields (the trailer)
/// and the header are skipped.
pub fn read_file(body: &[u8], day: NaiveDate) -> DayRows {
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out = DayRows::default();
    let mut seen: HashSet<String> = HashSet::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.trim().split('|').collect();
        if parts.len() != 6 || parts[0].trim() == "Date" {
            continue;
        }
        let compact = parts[0].trim();
        let date = (compact.len() == 8 && compact.bytes().all(|b| b.is_ascii_digit()))
            .then(|| NaiveDate::parse_from_str(compact, "%Y%m%d").ok())
            .flatten();
        let Some(date) = date else {
            out.refused += 1;
            continue;
        };
        if date != day {
            out.other_day += 1;
            continue;
        }
        let symbol = parts[1].trim().to_uppercase();
        let market = parts[5].trim();
        let (Some(short), Some(exempt), Some(total)) = (
            exact_decimal(parts[2]),
            exact_decimal(parts[3]),
            exact_decimal(parts[4]),
        ) else {
            out.refused += 1;
            continue;
        };
        if symbol.is_empty() || market.is_empty() || short.0 < 0 || exempt.0 < 0 || total.0 <= 0 {
            out.refused += 1;
            continue;
        }
        if !seen.insert(symbol.clone()) {
            out.repeated += 1;
            continue;
        }
        let mut facilities = Vec::new();
        for code in market.split(',').map(|c| c.trim().to_lowercase()) {
            if !code.is_empty() && code.bytes().all(|b| b.is_ascii_alphanumeric()) {
                if !facilities.contains(&code) {
                    facilities.push(code);
                }
            } else {
                out.odd_facilities += 1;
            }
        }
        out.rows.push(VolumeRow {
            symbol,
            short,
            exempt,
            total,
            facilities,
        });
    }
    out
}

/// The `us_regsho` rows of one symbol's day (module doc).
pub fn features_of(
    row: &VolumeRow,
    instrument: &str,
    ts_ns: i64,
    available_at_ns: i64,
) -> Vec<OwnedFeature> {
    let quantity = |name: &str, (raw, scale): (i64, u8)| OwnedFeature {
        value_scale: Some(scale),
        ..OwnedFeature::qty(
            instrument,
            ts_ns,
            format!("{FEATURE_SET}__{name}"),
            raw,
            available_at_ns,
            "HEALTHY",
        )
    };
    let mut out = vec![
        quantity("short_volume", row.short),
        quantity("short_exempt_volume", row.exempt),
        quantity("total_volume", row.total),
    ];
    for code in &row.facilities {
        out.push(OwnedFeature::stat(
            instrument,
            ts_ns,
            format!("{FEATURE_SET}__facility_{code}"),
            1.0,
            available_at_ns,
            "HEALTHY",
        ));
    }
    out
}

/// The weekdays of the `days` New York days up to `now_ns`'s, oldest first.
pub fn window(now_ns: i64, days: i64) -> Vec<NaiveDate> {
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns)
        .with_timezone(&New_York)
        .date_naive();
    (0..=days)
        .rev()
        .map(|back| today - chrono::Duration::days(back))
        .filter(|d| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
        .collect()
}

/// Reads the window's files (module doc). A file answering other than 200/403/404 is an error
/// (nothing is written from a partial read).
///
/// # Errors
///
/// A file did not read.
pub async fn receive(
    client: &reqwest::Client,
    days: i64,
    now_ns: &impl Fn() -> i64,
) -> Result<Received, String> {
    let mut out = Received::default();
    let dates = window(now_ns(), days);
    out.listed = dates.len();
    for day in dates {
        if out.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        let (status, body, last_modified_ns) = get(client, &file_url(day), false).await?;
        out.calls += 1;
        match status {
            200 => out.files.push(SettlementFile {
                day,
                body,
                received_ns: now_ns(),
                last_modified_ns,
            }),
            403 | 404 => out.notes.push(format!(
                "{SOURCE_ID}: {day} 파일 HTTP {status} — 휴장일이거나 아직 게시 전, 다음 실행"
            )),
            other => return Err(format!("FINRA Reg SHO {day} 파일 HTTP {other}")),
        }
    }
    Ok(out)
}

/// The rows of `received`, each symbol resolved by `resolve` (`Ok(id)`, or `Err(status)`).
///
/// # Errors
///
/// A trade date without a label.
pub fn build(
    received: &Received,
    resolve: impl Fn(&str) -> Result<String, String>,
) -> Result<Built, String> {
    let mut out = Built {
        notes: received.notes.clone(),
        ..Built::default()
    };
    let mut verdicts: BTreeMap<String, Result<String, String>> = BTreeMap::new();
    for file in &received.files {
        let (published, from_last_modified) = file.published_ns();
        if !from_last_modified {
            out.notes.push(format!(
                "{SOURCE_ID}: {} 파일 Last-Modified 없음 — 가용 시각 = 수신 순간",
                file.day
            ));
        }
        let read = read_file(&file.body, file.day);
        let ts_ns = open_label_ns(file.day)
            .ok_or_else(|| format!("{}: 거래일 라벨을 만들지 못함", file.day))?;
        let available = published.max(ts_ns);
        let partition = instrument_features_segment(
            MarketId::Us,
            FEATURE_SET,
            &month_of(ts_ns).map_err(|e| e.to_string())?,
        );
        out.revisions
            .entry(partition)
            .or_default()
            .insert(file.revision_as(SOURCE_ID));
        for row in &read.rows {
            let verdict = verdicts
                .entry(row.symbol.clone())
                .or_insert_with(|| resolve(&row.symbol));
            match verdict {
                Ok(instrument) => out
                    .rows
                    .extend(features_of(row, instrument, ts_ns, available)),
                Err(_) => out.dropped += 1,
            }
        }
        out.notes.push(format!(
            "{SOURCE_ID}: {} 행 {} · 다른 날짜 {} · 규칙 거부(총량 ≤ 0 · 음수 · 빈 칸) {} · 같은 종목 반복 {} · \
             읽지 못한 시장 코드 {}",
            file.day,
            read.rows.len(),
            read.other_day,
            read.refused,
            read.repeated,
            read.odd_facilities
        ));
    }
    out.unresolved = verdicts
        .into_iter()
        .filter_map(|(symbol, verdict)| verdict.err().map(|status| format!("{symbol}:{status}")))
        .collect();
    if out.dropped > 0 {
        out.notes.push(format!(
            "판정 못 한 종목의 행 묶음 {}개 — 행 없음(unresolved_symbols)",
            out.dropped
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A day's file in FINRA's layout: a whole and a fractional row, a total of 0, a symbol the
    /// master does not know, a line of another date, a repeated symbol and the trailer.
    const FILE: &str = "Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market\n\
20261014|AAPL|1234567|1234|3456789|B,Q,N\n\
20261014|NVDA|1000.50|0|2000.25|Q\n\
20261014|ZERO|1|0|0|Q\n\
20261014|QQQQX|1|0|2|N\n\
20261013|OLD|1|0|2|N\n\
20261014|AAPL|9|9|9|N\n\
7\n";

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn ns(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("an instant")
            .timestamp_nanos_opt()
            .expect("in range")
    }

    fn resolve(symbol: &str) -> Result<String, String> {
        match symbol {
            "AAPL" => Ok("US-000000015".to_owned()),
            "NVDA" => Ok("US-000000016".to_owned()),
            _ => Err("UNKNOWN".to_owned()),
        }
    }

    /// The row rules: the zero total refused, the other date and the repeat dropped, the trailer
    /// skipped; fractional volumes exact.
    #[test]
    fn a_day_file_reads_by_the_row_rules() {
        let read = read_file(FILE.as_bytes(), day("2026-10-14"));
        assert_eq!(
            read.rows
                .iter()
                .map(|r| r.symbol.as_str())
                .collect::<Vec<_>>(),
            ["AAPL", "NVDA", "QQQQX"]
        );
        assert_eq!((read.refused, read.other_day, read.repeated), (1, 1, 1));
        let nvda = &read.rows[1];
        assert_eq!(
            (nvda.short, nvda.exempt, nvda.total),
            ((10005, 1), (0, 0), (200_025, 2))
        );
        assert_eq!(read.rows[0].facilities, ["b", "q", "n"]);
    }

    /// Exact decimals as Python's `normalize`: zeros dropped, no float.
    #[test]
    fn volumes_are_exact_decimals() {
        assert_eq!(exact_decimal("1234567"), Some((1_234_567, 0)));
        assert_eq!(exact_decimal("1000.50"), Some((10005, 1)));
        assert_eq!(exact_decimal("0.000"), Some((0, 0)));
        assert_eq!(exact_decimal("1E+3"), Some((1000, 0)));
        assert_eq!(exact_decimal("-2.5"), Some((-25, 1)));
        assert_eq!(exact_decimal("abc"), None);
        assert_eq!(exact_decimal("0.0000000000000000001"), None);
    }

    /// The rows, their label, availability and lineage; the unknown symbol listed.
    #[test]
    fn a_day_becomes_the_us_regsho_rows() {
        let published = ns("2026-10-14T22:30:00Z");
        let received = Received {
            listed: 1,
            files: vec![SettlementFile {
                day: day("2026-10-14"),
                body: FILE.as_bytes().to_vec(),
                received_ns: ns("2026-10-14T23:10:00Z"),
                last_modified_ns: Some(published),
            }],
            notes: vec![],
            calls: 1,
        };
        let built = build(&received, resolve).unwrap();
        assert_eq!(built.unresolved, ["QQQQX:UNKNOWN"]);
        assert_eq!(built.dropped, 1);
        let label = ns("2026-10-14T09:30:00-04:00");
        let get = |instrument: &str, name: &str| {
            built
                .rows
                .iter()
                .find(|r| {
                    r.instrument_id == instrument && r.feature_id == format!("us_regsho__{name}")
                })
                .cloned()
                .unwrap_or_else(|| panic!("{instrument} {name}"))
        };
        let total = get("US-000000016", "total_volume");
        assert_eq!(
            (total.value_kind, total.value_raw, total.value_scale),
            ("QTY", Some(200_025), Some(2))
        );
        assert_eq!((total.ts_ns, total.available_at_ns), (label, published));
        assert_eq!(get("US-000000015", "facility_q").value, Some(1.0));
        assert_eq!(built.rows.len(), (3 + 3) + (3 + 1));
        assert!(
            built.revisions["market=US/scope=INSTRUMENT/set=us_regsho/period=2026-10"]
                .iter()
                .all(|r| r.starts_with("finra_regsho:20261014:"))
        );
    }

    /// The window's weekdays, oldest first, the run's New York day included.
    #[test]
    fn the_window_is_the_weekdays_up_to_the_new_york_day() {
        // 2026-10-15 08:10 KST = 2026-10-14 19:10 New York (a Wednesday).
        let dates = window(ns("2026-10-14T23:10:00Z"), 6);
        assert_eq!(
            dates,
            [
                day("2026-10-08"),
                day("2026-10-09"),
                day("2026-10-12"),
                day("2026-10-13"),
                day("2026-10-14")
            ]
        );
    }
}
