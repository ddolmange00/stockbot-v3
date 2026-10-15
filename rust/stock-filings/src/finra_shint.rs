//! `stock-filings finra-shint` (company_analysis US port, 8f handover 2026-10-15): FINRA's Equity
//! Short Interest — twice a month, each security's short position on the settlement date — into
//! `features.v1` `us_shint` (observe only, trading weight 0). The contract is the one the retired
//! Python collector (`stockbot_io.providers.us.finra_short_interest` 2.0.0) wrote, so
//! `stock_analysis::screen_inputs` and the company report read it unchanged.
//!
//! * The source (read 2026-10-03 and kept by the Python's notes): which settlement dates exist =
//!   the public partition list [`PARTITIONS_URL`] (`availablePartitions[].partitions[0]`; the data
//!   API itself needs a token and is never called); each date's file [`file_url`]
//!   (`shrt<YYYYMMDD>.csv`) — `|`-delimited, quoted, the Query API's field names
//!   (`accountingYearMonthNumber|symbolCode|issueName|…|settlementDate`). No key.
//! * The window: the settlement dates within the last `--days` ([`DEFAULT_DAYS`]) UTC days of the
//!   run. A listed date whose file answers 403/404 is not posted yet — a note, the next run.
//! * A row's `ts_ns` = 16:00 America/New_York of the settlement date (the day's closing position);
//!   its `available_at_ns` = the file's `Last-Modified` when it is not after the receipt, else the
//!   receipt — and never before the label.
//! * The values: `QTY` (exact integers at scale 0) short position, prior short position, average
//!   daily volume, change in shares; `STAT` days to cover, change percent; marks 1/0
//!   `stock_split` (`S`) and `prior_revised` (`R`). A blank or non-integer quantity, or a blank
//!   number, is `MISSING` (never a 0); a 0 in the two columns FINRA states "default value is 0"
//!   (average daily volume, days to cover) is `DEGRADED` — a real 0 and the default cannot be told
//!   apart.
//! * The symbol: resolved through the US symbol master (provider `kis`, any venue) at the run's
//!   start, as the Python's `resolve_pending`; an unresolved symbol's rows are not written and
//!   are listed (`<SYMBOL>:<status>`).
//! * Commit: [`stock_analysis::feature_commit`] per month partition
//!   `market=US/scope=INSTRUMENT/set=us_shint/period=<YYYY-MM>` — a key already committed keeps
//!   its first receipt (the twice-daily re-read of the same files is a re-observation); lineage =
//!   the files (`finra_shint:<YYYYMMDD>:<sha256[:16]>`) whose rows the partition holds. A job
//!   manifest per partition (`ingest_job.v1`, the Python's fields) at `<data>/lake/jobs`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use chrono::{NaiveDate, TimeZone};
use chrono_tz::America::New_York;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_analysis::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;

/// The source id (job manifests, revisions).
pub const SOURCE_ID: &str = "finra_shint";
/// The contract's version — the Python 2.0.0's rows, unchanged.
pub const PROVIDER_VERSION: &str = "2.0.0";
/// The public list of settlement dates.
pub const PARTITIONS_URL: &str =
    "https://api.finra.org/partitions/group/otcMarket/name/consolidatedShortInterest";
/// The feature set (partition `set=`).
pub const FEATURE_SET: &str = "us_shint";
/// Settlement dates within this many days of the run are read.
pub const DEFAULT_DAYS: i64 = 45;
/// One file's limit (≈2.7 MB on 2026-09-15).
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// One request start per this (the Python's public-source pace).
pub const SPACING: Duration = Duration::from_millis(250);
/// One response's limit.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The open-data collectors' user agent.
pub const USER_AGENT: &str = "stockbot-v3 open-data collector";
/// The writer recorded on the commit.
pub const WRITER_ID: &str = "stock_filings_finra_shint";
/// The provider the symbol master resolves FINRA's symbols as.
pub const SYMBOL_PROVIDER: &str = "kis";
/// Unresolved symbols a manifest names (the rest counted).
pub const MAX_UNRESOLVED_LINES: usize = 500;

/// What a FINRA feature collector writes as (shared with [`crate::finra_regsho`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Collector {
    /// The binary's command (log lines).
    pub command: &'static str,
    /// The source id (manifests, revisions).
    pub source_id: &'static str,
    /// The contract's version.
    pub version: &'static str,
    /// The feature set (partition `set=`).
    pub set: &'static str,
    /// The writer recorded on the commit.
    pub writer_id: &'static str,
}

/// `finra-shint`.
pub const SHINT: Collector = Collector {
    command: "finra-shint",
    source_id: SOURCE_ID,
    version: PROVIDER_VERSION,
    set: FEATURE_SET,
    writer_id: WRITER_ID,
};

/// The columns a file must have.
const REQUIRED: [&str; 3] = [
    "settlementDate",
    "symbolCode",
    "currentShortPositionQuantity",
];
/// `QTY` columns → feature names.
const QTY_FIELDS: [(&str, &str); 4] = [
    ("currentShortPositionQuantity", "short_position"),
    ("previousShortPositionQuantity", "prior_short_position"),
    ("averageDailyVolumeQuantity", "avg_daily_volume"),
    ("changePreviousNumber", "change_shares"),
];
/// `STAT` columns → feature names.
const STAT_FIELDS: [(&str, &str); 2] = [
    ("daysToCoverQuantity", "days_to_cover"),
    ("changePercent", "change_pct"),
];
/// Mark columns → feature names and the letter that sets them.
const MARKS: [(&str, &str, &str); 2] = [
    ("stockSplitFlag", "stock_split", "S"),
    ("revisionFlag", "prior_revised", "R"),
];
/// The columns whose 0 is FINRA's default as well as a real 0.
const DEFAULT_ZERO: [&str; 2] = ["averageDailyVolumeQuantity", "daysToCoverQuantity"];

/// A settlement date's file address.
pub fn file_url(day: NaiveDate) -> String {
    format!(
        "https://cdn.finra.org/equity/otcmarket/biweekly/shrt{}.csv",
        day.format("%Y%m%d")
    )
}

/// A date as the Python's `day_of` reads FINRA's: `YYYY-MM-DD` (the first 10 characters) or
/// `YYYYMMDD` (the first 8).
pub fn day_of(text: &str) -> Option<NaiveDate> {
    let raw = text.trim();
    let head = |n: usize| raw.get(..n.min(raw.len()));
    head(10)
        .and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok())
        .or_else(|| head(8).and_then(|t| NaiveDate::parse_from_str(t, "%Y%m%d").ok()))
}

/// The settlement dates of the partition list, oldest first. A body without
/// `availablePartitions` is an error — never "no dates".
pub fn settlement_dates(body: &Value) -> Result<Vec<NaiveDate>, String> {
    let items = body
        .get("availablePartitions")
        .and_then(Value::as_array)
        .ok_or("FINRA 파티션 목록에 availablePartitions 가 없다")?;
    let mut out = BTreeSet::new();
    for item in items {
        let Some(first) = item
            .get("partitions")
            .and_then(Value::as_array)
            .and_then(|values| values.first())
        else {
            continue;
        };
        let text = match first {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if let Some(day) = day_of(&text) {
            out.insert(day);
        }
    }
    Ok(out.into_iter().collect())
}

/// The records of a `|`-delimited, `"`-quoted text as Python's `csv` reads it: a field opening
/// with `"` is quoted (`""` inside = `"`), a quote inside an unquoted field is a character, a line
/// ends at `\n`, `\r\n` or `\r` outside quotes, and a blank line is no record.
pub fn records(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let (mut in_quotes, mut was_quoted, mut started) = (false, false, false);
    let mut chars = text.chars().peekable();
    let mut end_line = |record: &mut Vec<String>, field: &mut String, started: bool| {
        if started || !field.is_empty() || !record.is_empty() {
            record.push(std::mem::take(field));
            out.push(std::mem::take(record));
        }
    };
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !was_quoted => {
                in_quotes = true;
                was_quoted = true;
                started = true;
            }
            '|' => {
                record.push(std::mem::take(&mut field));
                was_quoted = false;
                started = true;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                end_line(&mut record, &mut field, started);
                was_quoted = false;
                started = false;
            }
            _ => {
                field.push(c);
                started = true;
            }
        }
    }
    end_line(&mut record, &mut field, started);
    out
}

/// One security's row of a file (its columns by header name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortRow {
    /// `symbolCode`, trimmed, upper case.
    pub symbol: String,
    /// The row's cells by (trimmed) header name.
    pub cells: HashMap<String, String>,
}

/// One file read: its rows of `day`, and what was dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRows {
    /// The rows of the settlement date.
    pub rows: Vec<ShortRow>,
    /// Rows of the settlement date (the Python's count, the symbol-less ones included).
    pub counted: usize,
    /// Rows of another settlement date (dropped).
    pub other_day: usize,
    /// Rows without a symbol (dropped).
    pub no_symbol: usize,
}

/// The rows of one settlement file for `day`. A header without [`REQUIRED`]'s columns is an
/// error naming it.
pub fn read_file(body: &[u8], day: NaiveDate) -> Result<FileRows, String> {
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut lines = records(text).into_iter();
    let header: Vec<String> = lines
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(|name| name.trim().to_owned())
        .collect();
    if REQUIRED
        .iter()
        .any(|name| !header.iter().any(|h| h == name))
    {
        return Err(format!(
            "FINRA {day} 파일 머리가 메타데이터 칸과 다르다: {header:?}"
        ));
    }
    let mut out = FileRows::default();
    for record in lines {
        let cells: HashMap<String, String> = header
            .iter()
            .zip(record)
            .filter(|(name, _)| !name.is_empty())
            .map(|(name, value)| (name.clone(), value))
            .collect();
        if cells.get("settlementDate").and_then(|d| day_of(d)) != Some(day) {
            out.other_day += 1;
            continue;
        }
        out.counted += 1;
        let symbol = cells
            .get("symbolCode")
            .map(|s| s.trim().to_uppercase())
            .unwrap_or_default();
        if symbol.is_empty() {
            out.no_symbol += 1;
            continue;
        }
        out.rows.push(ShortRow { symbol, cells });
    }
    Ok(out)
}

/// A finite decimal `[+-]digits[.digits][(e|E)[+-]digits]` as `(negative, digits, exponent)`
/// (`value = ±digits × 10^exponent`) — what Python's `Decimal` accepts of a plain number; `None`
/// for anything else (its special values included).
pub(crate) fn decimal(text: &str) -> Option<(bool, String, i64)> {
    let (negative, rest) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let (mantissa, exponent) = match rest.find(['e', 'E']) {
        Some(at) => (&rest[..at], rest[at + 1..].parse::<i64>().ok()?),
        None => (rest, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if (whole.is_empty() && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let exponent = exponent.checked_sub(i64::try_from(fraction.len()).ok()?)?;
    Some((negative, digits, exponent))
}

/// The Python's `decimal_text`: `,` removed and trimmed; blank, `-`, `NA`, `N/A`, `null`, `None`
/// or not a finite decimal = `None`. Returns the cleaned text.
fn number_text(cell: Option<&String>) -> Option<String> {
    let text = cell?.replace(',', "");
    let text = text.trim();
    if text.is_empty() || ["-", "NA", "N/A", "null", "None"].contains(&text) {
        return None;
    }
    decimal(text).map(|_| text.to_owned())
}

/// An integral decimal within Int64 (`exact_decimal` at scale 0); `None` when it has a fraction
/// or does not fit.
fn exact_integer(text: &str) -> Option<i64> {
    let (negative, digits, exponent) = decimal(text)?;
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(0);
    }
    let whole = if exponent >= 0 {
        if exponent > 20 {
            return None;
        }
        format!("{digits}{}", "0".repeat(usize::try_from(exponent).ok()?))
    } else {
        let cut = i64::try_from(digits.len()).ok()? + exponent;
        if cut <= 0 {
            return None;
        }
        let cut = usize::try_from(cut).ok()?;
        if digits[cut..].bytes().any(|b| b != b'0') {
            return None;
        }
        digits[..cut].to_owned()
    };
    let value = whole.parse::<i128>().ok()?;
    i64::try_from(if negative { -value } else { value }).ok()
}

/// 16:00 America/New_York of `day` (the settlement-date position label).
pub fn close_label_ns(day: NaiveDate) -> Option<i64> {
    New_York
        .from_local_datetime(&day.and_hms_opt(16, 0, 0)?)
        .single()?
        .timestamp_nanos_opt()
}

/// The `us_shint` rows of one security's settlement row (module doc).
pub fn features_of(
    row: &ShortRow,
    instrument: &str,
    ts_ns: i64,
    available_at_ns: i64,
) -> Vec<OwnedFeature> {
    let name = |field: &str| format!("{FEATURE_SET}__{field}");
    let mut out = Vec::with_capacity(QTY_FIELDS.len() + STAT_FIELDS.len() + MARKS.len());
    for (column, field) in QTY_FIELDS {
        let value = number_text(row.cells.get(column)).and_then(|text| exact_integer(&text));
        out.push(match value {
            Some(value) => {
                let quality = if DEFAULT_ZERO.contains(&column) && value == 0 {
                    "DEGRADED"
                } else {
                    "HEALTHY"
                };
                OwnedFeature::qty(
                    instrument,
                    ts_ns,
                    name(field),
                    value,
                    available_at_ns,
                    quality,
                )
            }
            None => OwnedFeature::missing(instrument, ts_ns, name(field), "QTY", available_at_ns),
        });
    }
    for (column, field) in STAT_FIELDS {
        let value = number_text(row.cells.get(column))
            .and_then(|text| text.parse::<f64>().ok())
            .filter(|v| v.is_finite());
        out.push(match value {
            Some(value) => {
                let quality = if DEFAULT_ZERO.contains(&column) && value == 0.0 {
                    "DEGRADED"
                } else {
                    "HEALTHY"
                };
                OwnedFeature::stat(
                    instrument,
                    ts_ns,
                    name(field),
                    value,
                    available_at_ns,
                    quality,
                )
            }
            None => OwnedFeature::missing(instrument, ts_ns, name(field), "STAT", available_at_ns),
        });
    }
    for (column, field, mark) in MARKS {
        let set = row
            .cells
            .get(column)
            .is_some_and(|cell| cell.trim().to_uppercase() == mark);
        out.push(OwnedFeature::stat(
            instrument,
            ts_ns,
            name(field),
            if set { 1.0 } else { 0.0 },
            available_at_ns,
            "HEALTHY",
        ));
    }
    out
}

/// One settlement file as received.
#[derive(Clone, Debug)]
pub struct SettlementFile {
    /// The settlement date.
    pub day: NaiveDate,
    /// The body.
    pub body: Vec<u8>,
    /// When it was received, UTC ns.
    pub received_ns: i64,
    /// Its `Last-Modified`, UTC ns.
    pub last_modified_ns: Option<i64>,
}

impl SettlementFile {
    /// `finra_shint:<YYYYMMDD>:<sha256[:16]>`.
    pub fn revision(&self) -> String {
        self.revision_as(SOURCE_ID)
    }

    /// `<source>:<YYYYMMDD>:<sha256[:16]>`.
    pub fn revision_as(&self, source_id: &str) -> String {
        let digest = hex::encode(Sha256::digest(&self.body));
        format!(
            "{source_id}:{}:{}",
            self.day.format("%Y%m%d"),
            &digest[..16]
        )
    }

    /// The file's publication: `Last-Modified` when not after the receipt, else the receipt
    /// (the Python's `published_ns`); the flag says whether `Last-Modified` was the basis.
    pub fn published_ns(&self) -> (i64, bool) {
        match self.last_modified_ns {
            Some(at) if at <= self.received_ns => (at, true),
            _ => (self.received_ns, false),
        }
    }
}

/// What the network gave.
#[derive(Clone, Debug, Default)]
pub struct Received {
    /// Settlement dates listed (all of them).
    pub listed: usize,
    /// The files received, oldest first.
    pub files: Vec<SettlementFile>,
    /// Notes (dates in the window without a file, …).
    pub notes: Vec<String>,
    /// Requests made.
    pub calls: usize,
}

pub(crate) async fn get(
    client: &reqwest::Client,
    url: &str,
    accept_json: bool,
) -> Result<(u16, Vec<u8>, Option<i64>), String> {
    let mut request = client.get(url);
    if accept_json {
        request = request.header("Accept", "application/json");
    }
    let mut response = request.send().await.map_err(|e| {
        format!(
            "{url}: {}",
            if e.is_timeout() {
                "시간 초과"
            } else {
                "전송 실패"
            }
        )
    })?;
    let status = response.status().as_u16();
    let last_modified_ns = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .and_then(|text| chrono::DateTime::parse_from_rfc2822(text).ok())
        .and_then(|at| at.timestamp_nanos_opt());
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        format!(
            "{url}: {}",
            if e.is_timeout() {
                "시간 초과"
            } else {
                "본문"
            }
        )
    })? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_FILE_BYTES {
            return Err(format!("{url}: {MAX_FILE_BYTES} 바이트를 넘는다"));
        }
    }
    Ok((status, body, last_modified_ns))
}

/// Reads the partition list and the files of the settlement dates within `days` of `now_ns`'s
/// UTC date. A list that does not read, or a file answering other than 200/403/404, is an error
/// (nothing is written from a partial read).
///
/// # Errors
///
/// The list or a file did not read (module doc).
pub async fn receive(
    client: &reqwest::Client,
    days: i64,
    now_ns: &impl Fn() -> i64,
) -> Result<Received, String> {
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns()).date_naive();
    let start = today - chrono::Duration::days(days);
    let mut out = Received::default();
    let (status, body, _) = get(client, PARTITIONS_URL, true).await?;
    out.calls += 1;
    if status != 200 {
        return Err(format!("FINRA 파티션 목록 HTTP {status}"));
    }
    let listing: Value =
        serde_json::from_slice(&body).map_err(|_| "FINRA 파티션 목록이 JSON 이 아니다")?;
    let dates = settlement_dates(&listing)?;
    out.listed = dates.len();
    let wanted: Vec<NaiveDate> = dates
        .into_iter()
        .filter(|d| start <= *d && *d <= today)
        .collect();
    if wanted.is_empty() {
        out.notes.push(format!(
            "{SOURCE_ID}: {start}~{today} 에 게시된 결제일 없음(파티션 목록)"
        ));
    }
    for day in wanted {
        tokio::time::sleep(SPACING).await;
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
                "{SOURCE_ID}: 결제일 {day} 파일 HTTP {status} — 목록엔 있으나 파일 미게시, 다음 실행"
            )),
            other => return Err(format!("FINRA 결제일 {day} 파일 HTTP {other}")),
        }
    }
    Ok(out)
}

/// The rows of the received files, ready to commit.
#[derive(Clone, Debug, Default)]
pub struct Built {
    /// Every row.
    pub rows: Vec<OwnedFeature>,
    /// Partition → the revisions of the files whose rows it holds.
    pub revisions: BTreeMap<String, BTreeSet<String>>,
    /// Notes, the Python's words.
    pub notes: Vec<String>,
    /// `<SYMBOL>:<status>` of the symbols the master did not resolve, sorted.
    pub unresolved: Vec<String>,
    /// Security-days not written (their symbol unresolved).
    pub dropped: usize,
}

/// The partition of a row of feature set `set`.
pub fn partition_of(set: &str, row: &OwnedFeature) -> Result<String, String> {
    Ok(instrument_features_segment(
        MarketId::Us,
        set,
        &month_of(row.ts_ns).map_err(|e| e.to_string())?,
    ))
}

/// The rows of `received`, each symbol resolved by `resolve` (`Ok(id)`, or `Err(status)`).
///
/// # Errors
///
/// A file whose header lacks the columns, or a settlement date without a label.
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
        let revision = file.revision();
        let (published, from_last_modified) = file.published_ns();
        if !from_last_modified {
            out.notes.push(format!(
                "{SOURCE_ID}: {} 파일 Last-Modified 없음 — 가용 시각 = 수신 순간",
                file.day
            ));
        }
        let read = read_file(&file.body, file.day)?;
        let ts_ns = close_label_ns(file.day)
            .ok_or_else(|| format!("{}: 결제일 라벨을 만들지 못함", file.day))?;
        let available = published.max(ts_ns);
        let partition = instrument_features_segment(
            MarketId::Us,
            FEATURE_SET,
            &month_of(ts_ns).map_err(|e| e.to_string())?,
        );
        out.revisions.entry(partition).or_default().insert(revision);
        if read.other_day > 0 {
            out.notes.push(format!(
                "{SOURCE_ID}: {} 파일에 다른 결제일 행 {} — 버림",
                file.day, read.other_day
            ));
        }
        if read.no_symbol > 0 {
            out.notes.push(format!(
                "{SOURCE_ID}: 결제일·심볼 없는 행 {} — 버림",
                read.no_symbol
            ));
        }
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
            "{SOURCE_ID}: 결제일 {} 행 {}",
            file.day, read.counted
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

/// One partition's commit and the revisions it carried.
#[derive(Clone, Debug)]
pub struct Written {
    /// The commit.
    pub write: PartitionWrite,
    /// The revisions given.
    pub revisions: Vec<String>,
}

/// Commits `built` into `features_root` (`<data>/lake/features`) as `collector`, one partition at
/// a time with its own lineage, in partition order. Returns the commits made and, when one
/// failed, the partition and why (the ones before it stay committed; the rest are not tried).
pub fn commit(
    collector: Collector,
    features_root: &Path,
    built: Built,
    dry_run: bool,
) -> (Vec<Written>, Option<(String, String)>) {
    let mut by_partition: BTreeMap<String, Vec<OwnedFeature>> = BTreeMap::new();
    for row in built.rows {
        match partition_of(collector.set, &row) {
            Ok(partition) => by_partition.entry(partition).or_default().push(row),
            Err(why) => return (Vec::new(), Some((String::new(), why))),
        }
    }
    let mut out = Vec::new();
    for (partition, rows) in by_partition {
        let revisions: Vec<String> = built
            .revisions
            .get(&partition)
            .map(|files| files.iter().cloned().collect())
            .unwrap_or_default();
        match commit_features(
            features_root,
            rows,
            |row| {
                partition_of(collector.set, row)
                    .map_err(stock_analysis::error::AnalysisError::Invalid)
            },
            collector.writer_id,
            &revisions,
            dry_run,
        ) {
            Ok(writes) => out.extend(writes.into_iter().map(|write| Written {
                write,
                revisions: revisions.clone(),
            })),
            Err(e) => return (out, Some((partition, e.to_string()))),
        }
    }
    (out, None)
}

/// What one manifest says (module doc).
pub struct ManifestFacts<'a> {
    /// The run's start, UTC ns.
    pub started_ns: i64,
    /// `<data>/lake/features`.
    pub features_root: &'a Path,
    /// The commit (`None` for a run that wrote nothing).
    pub written: Option<&'a Written>,
    /// Every revision of the run (a manifest without a partition).
    pub all_revisions: Vec<String>,
    /// The run's notes.
    pub notes: &'a [String],
    /// The unresolved symbols.
    pub unresolved: &'a [String],
    /// A dry run.
    pub dry_run: bool,
    /// The exit code.
    pub exit: u8,
    /// The error line.
    pub error: Option<String>,
}

/// The `ingest_job.v1` document of `collector` (the Python `ingest_open_data` manifest's fields).
pub fn manifest(collector: Collector, facts: &ManifestFacts<'_>, finished_ns: i64) -> Value {
    let seed = Sha256::digest(format!(
        "{}:{}:{}",
        facts.started_ns,
        std::process::id(),
        facts
            .written
            .map_or(String::new(), |w| w.write.partition.clone())
    ));
    let job_id = format!(
        "open-data-{}-{}-{}",
        collector.source_id,
        facts.started_ns,
        &hex::encode(seed)[..32]
    );
    let date = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(facts.started_ns)
        .date_naive()
        .to_string();
    let mut unresolved: Vec<String> = facts
        .unresolved
        .iter()
        .take(MAX_UNRESOLVED_LINES)
        .cloned()
        .collect();
    if facts.unresolved.len() > MAX_UNRESOLVED_LINES {
        unresolved.push(format!(
            "… {} more",
            facts.unresolved.len() - MAX_UNRESOLVED_LINES
        ));
    }
    let mut skipped = facts.notes.to_vec();
    if let Some(written) = facts.written {
        if written.write.reobserved > 0 {
            skipped.push(format!(
                "재관측 {}행 — 같은 값, 첫 수신 유지",
                written.write.reobserved
            ));
        }
        if written.write.conflicts > 0 {
            skipped.push(format!(
                "같은 순간 다른 값 {}행 — 첫 수신 유지, 쓰지 않음",
                written.write.conflicts
            ));
        }
    }
    let revisions = facts
        .written
        .filter(|w| !w.revisions.is_empty())
        .map_or_else(|| facts.all_revisions.clone(), |w| w.revisions.clone());
    json!({
        "schema": "ingest_job.v1",
        "job_id": job_id,
        "provider": collector.source_id,
        "version": collector.version,
        "market": MarketId::Us.code(),
        "timeframe": if facts.written.is_some() { "features" } else { "open_data" },
        "date": date,
        "lake_root": facts.features_root.display().to_string(),
        "partition": facts.written.map_or(String::new(), |w| w.write.partition.clone()),
        "rows": facts.written.map_or(0, |w| w.write.added),
        "generation": facts.written.and_then(|w| w.write.generation),
        "committed": facts.written.is_some_and(|w| w.write.generation.is_some()),
        "dry_run": facts.dry_run,
        "started_at_ns": facts.started_ns,
        "finished_at_ns": finished_ns,
        "exit_code": facts.exit,
        "source_revisions": revisions.into_iter().take(2000).collect::<Vec<_>>(),
        "degraded_rows": facts.written.map_or(0, |w| w.write.added_degraded),
        "id_scheme": "canonical",
        "unresolved_symbols": unresolved,
        "skipped": skipped,
        "error": facts.error,
    })
}

/// Writes `document` at `<data>/lake/jobs/<job_id>.json` (staged, renamed); returns its path.
///
/// # Errors
///
/// The directory or the file could not be written, or the job id is taken.
pub fn write_manifest(data_root: &Path, document: &Value) -> Result<String, String> {
    let job_id = document["job_id"].as_str().ok_or("job_id 없음")?;
    let dir = data_root.join("lake").join("jobs");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{job_id}.json"));
    if path.exists() {
        return Err(format!("job manifest 가 이미 있다: {}", path.display()));
    }
    let staging = dir.join(format!("{job_id}.json.{}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    std::fs::write(&staging, bytes).map_err(|e| format!("{}: {e}", staging.display()))?;
    std::fs::rename(&staging, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.display().to_string())
}

/// The rest of a run once the network is read (shared by `finra-shint` and `finra-regsho`): the
/// commit, a manifest per partition (printed on a dry run, else written) and the summary line.
/// The lines a binary prints are returned, never printed here.
pub struct Delivery<'a> {
    /// What writes.
    pub collector: Collector,
    /// `<data>`.
    pub data_root: &'a Path,
    /// The run's start, UTC ns.
    pub started_ns: i64,
    /// A dry run.
    pub dry_run: bool,
}

impl Delivery<'_> {
    fn features_root(&self) -> std::path::PathBuf {
        self.data_root.join("lake").join("features")
    }

    /// One manifest; a write that fails = exit 3.
    fn emit(
        &self,
        facts: &ManifestFacts<'_>,
        now_ns: i64,
        out: &mut Vec<String>,
    ) -> Result<(), u8> {
        let document = manifest(self.collector, facts, now_ns);
        if self.dry_run {
            out.push(document.to_string());
            return Ok(());
        }
        match write_manifest(self.data_root, &document) {
            Ok(path) => {
                out.push(format!(
                    "[{}] {} rows={} generation={} exit={} manifest={path}",
                    self.collector.command,
                    document["partition"].as_str().unwrap_or("-"),
                    document["rows"],
                    document["generation"],
                    document["exit_code"],
                ));
                Ok(())
            }
            Err(why) => {
                out.push(format!(
                    "[{}] job manifest write failed: {why}",
                    self.collector.command
                ));
                Err(3)
            }
        }
    }

    /// A run that stopped before its commit: its manifest and an error line; returns `exit`
    /// (3 when the manifest itself could not be written).
    pub fn fail(
        &self,
        exit: u8,
        why: &str,
        notes: &[String],
        unresolved: &[String],
        now_ns: i64,
        out: &mut Vec<String>,
    ) -> u8 {
        let features_root = self.features_root();
        let facts = ManifestFacts {
            started_ns: self.started_ns,
            features_root: &features_root,
            written: None,
            all_revisions: Vec::new(),
            notes,
            unresolved,
            dry_run: self.dry_run,
            exit,
            error: Some(why.to_owned()),
        };
        if let Err(code) = self.emit(&facts, now_ns, out) {
            return code;
        }
        out.push(
            json!({"producer": self.collector.command, "error": why, "exit": exit}).to_string(),
        );
        exit
    }

    /// Commits `built` and states it (module doc). `read` = what the network did (`listed`,
    /// `files`, `calls`, …), merged into the summary line. Nothing to write while symbols went
    /// unresolved = exit 2 (the Python's "쓸 행 0"); a refused commit = 3 after the manifests of the
    /// partitions written before it.
    pub fn deliver(
        &self,
        built: Built,
        read: Value,
        now_ns: &impl Fn() -> i64,
        out: &mut Vec<String>,
    ) -> u8 {
        let features_root = self.features_root();
        let (notes, unresolved) = (built.notes.clone(), built.unresolved.clone());
        let all_revisions: Vec<String> = built
            .revisions
            .values()
            .flatten()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (rows, dropped) = (built.rows.len(), built.dropped);
        let mut summary = json!({
            "producer": self.collector.command, "rows": rows,
            "unresolved": unresolved.len(), "dropped": dropped, "dry_run": self.dry_run,
        });
        if let (Some(target), Value::Object(fields)) = (summary.as_object_mut(), read) {
            target.extend(fields);
        }
        if rows == 0 {
            if !unresolved.is_empty() {
                return self.fail(
                    2,
                    &format!("쓸 행 0 — 판정 못 한 종목 {}개", unresolved.len()),
                    &notes,
                    &unresolved,
                    now_ns(),
                    out,
                );
            }
            let facts = ManifestFacts {
                started_ns: self.started_ns,
                features_root: &features_root,
                written: None,
                all_revisions,
                notes: &notes,
                unresolved: &unresolved,
                dry_run: self.dry_run,
                exit: 0,
                error: None,
            };
            if let Err(code) = self.emit(&facts, now_ns(), out) {
                return code;
            }
            out.push(summary.to_string());
            return 0;
        }
        let (writes, failure) = commit(self.collector, &features_root, built, self.dry_run);
        for written in &writes {
            let facts = ManifestFacts {
                started_ns: self.started_ns,
                features_root: &features_root,
                written: Some(written),
                all_revisions: all_revisions.clone(),
                notes: &notes,
                unresolved: &unresolved,
                dry_run: self.dry_run,
                exit: 0,
                error: None,
            };
            if let Err(code) = self.emit(&facts, now_ns(), out) {
                return code;
            }
        }
        if let Some((partition, why)) = failure {
            return self.fail(
                3,
                &format!("{partition}: {why} (넣으려던 행 {rows})"),
                &notes,
                &unresolved,
                now_ns(),
                out,
            );
        }
        summary["partitions"] = Value::Array(
            writes
                .iter()
                .map(|w| {
                    json!({
                        "partition": w.write.partition, "offered": w.write.offered,
                        "added": w.write.added, "reobserved": w.write.reobserved,
                        "conflicts": w.write.conflicts, "generation": w.write.generation,
                    })
                })
                .collect(),
        );
        out.push(summary.to_string());
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public file's header (`shrt20260915.csv`, read 2026-10-03) and three securities: one
    /// resolved with a revised prior and a default-zero volume, one the master does not know, one
    /// with a blank short position and a split mark (the retired Python test's fixture).
    const FILE: &str = "\"accountingYearMonthNumber\"|\"symbolCode\"|\"issueName\"|\"issuerServicesGroupExchangeCode\"|\"marketClassCode\"|\"currentShortPositionQuantity\"|\"previousShortPositionQuantity\"|\"stockSplitFlag\"|\"averageDailyVolumeQuantity\"|\"daysToCoverQuantity\"|\"revisionFlag\"|\"changePercent\"|\"changePreviousNumber\"|\"settlementDate\"\n\
\"20260915\"|\"AAPL\"|\"Apple Inc.\"|\"A\"|\"NMS\"|\"120000000\"|\"110000000\"||\"0\"|\"2.50\"|\"R\"|\"9.09\"|\"10000000\"|\"2026-09-15\"\n\
\"20260915\"|\"QQQQX\"|\"Unknown Co\"|\"A\"|\"NMS\"|\"1\"|\"1\"||\"5\"|\"1.00\"||\"0.00\"|\"0\"|\"2026-09-15\"\n\
\"20260915\"|\"NVDA\"|\"NVIDIA\"|\"A\"|\"NMS\"|\"\"|\"5\"|\"S\"|\"7\"|\"1.00\"||\"0.00\"|\"0\"|\"2026-09-15\"\n";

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

    /// Quoted fields, `""` inside quotes, empty fields, `\r\n` and blank lines as Python's `csv`.
    #[test]
    fn records_read_as_pythons_csv() {
        assert_eq!(
            records("\"a\"|\"b \"\"q\"\"\"||c\r\n\r\nx|\"y|z\"\n"),
            vec![vec!["a", "b \"q\"", "", "c"], vec!["x", "y|z"],]
        );
        assert!(records("").is_empty());
    }

    /// The settlement dates of the list, the window's filter left to the caller.
    #[test]
    fn the_partition_list_gives_the_settlement_dates() {
        let body = json!({
            "partitionFields": ["settlementDate"],
            "availablePartitions": [{"partitions": ["2026-09-30"]}, {"partitions": ["2026-09-15"]}, {"partitions": []}],
        });
        assert_eq!(
            settlement_dates(&body).unwrap(),
            [day("2026-09-15"), day("2026-09-30")]
        );
        assert!(settlement_dates(&json!({"datasetName": "x"})).is_err());
    }

    /// The retired Python test's rows: values, qualities, label and availability; the unknown
    /// symbol listed and its row not written.
    #[test]
    fn a_settlement_file_becomes_the_us_shint_rows() {
        let published = ns("2026-09-28T10:01:36Z");
        let received = Received {
            listed: 4,
            files: vec![SettlementFile {
                day: day("2026-09-15"),
                body: FILE.as_bytes().to_vec(),
                received_ns: ns("2026-10-06T00:00:00Z"),
                last_modified_ns: Some(published),
            }],
            notes: vec![],
            calls: 2,
        };
        let built = build(&received, resolve).unwrap();
        assert_eq!(built.unresolved, ["QQQQX:UNKNOWN"]);
        assert_eq!(built.dropped, 1);
        let label = ns("2026-09-15T16:00:00-04:00");
        let get = |instrument: &str, name: &str| {
            built
                .rows
                .iter()
                .find(|r| {
                    r.instrument_id == instrument && r.feature_id == format!("us_shint__{name}")
                })
                .cloned()
                .unwrap_or_else(|| panic!("{instrument} {name}"))
        };
        let short = get("US-000000015", "short_position");
        assert_eq!(
            (short.value_raw, short.value_scale, short.quality),
            (Some(120_000_000), Some(0), "HEALTHY")
        );
        assert_eq!((short.ts_ns, short.available_at_ns), (label, published));
        assert_eq!(get("US-000000015", "avg_daily_volume").quality, "DEGRADED");
        assert_eq!(get("US-000000015", "days_to_cover").value, Some(2.5));
        assert_eq!(get("US-000000015", "prior_revised").value, Some(1.0));
        assert_eq!(get("US-000000015", "stock_split").value, Some(0.0));
        let blank = get("US-000000016", "short_position");
        assert_eq!(
            (blank.value_raw, blank.sample_n, blank.quality),
            (None, None, "MISSING")
        );
        assert_eq!(get("US-000000016", "stock_split").value, Some(1.0));
        assert_eq!(built.rows.len(), 2 * 8);
        assert_eq!(
            built.revisions.keys().collect::<Vec<_>>(),
            ["market=US/scope=INSTRUMENT/set=us_shint/period=2026-09"]
        );
        assert!(
            built
                .notes
                .iter()
                .any(|n| n == "finra_shint: 결제일 2026-09-15 행 3")
        );
    }

    /// A `Last-Modified` before the label (or none) never makes a row available before it.
    #[test]
    fn availability_is_never_before_the_label() {
        let file = SettlementFile {
            day: day("2026-09-15"),
            body: FILE.as_bytes().to_vec(),
            received_ns: ns("2026-09-29T00:00:00Z"),
            last_modified_ns: Some(ns("2026-09-01T00:00:00Z")),
        };
        let received = Received {
            files: vec![file],
            ..Received::default()
        };
        let built = build(&received, resolve).unwrap();
        assert!(
            built
                .rows
                .iter()
                .all(|r| r.available_at_ns == ns("2026-09-15T16:00:00-04:00"))
        );
        let late = SettlementFile {
            day: day("2026-09-15"),
            body: Vec::new(),
            received_ns: 10,
            last_modified_ns: Some(20),
        };
        assert_eq!(late.published_ns(), (10, false));
    }

    /// Integers exact (a zero fraction is still whole); a fraction, a blank or a word is none.
    #[test]
    fn quantities_are_exact_integers_or_nothing() {
        assert_eq!(exact_integer("120000000"), Some(120_000_000));
        assert_eq!(exact_integer("12.00"), Some(12));
        assert_eq!(exact_integer("-1E+3"), Some(-1000));
        assert_eq!(exact_integer("0.0"), Some(0));
        assert_eq!(exact_integer("12.5"), None);
        assert_eq!(exact_integer("99999999999999999999"), None);
        assert_eq!(
            number_text(Some(&"1,234".to_owned())),
            Some("1234".to_owned())
        );
        assert_eq!(number_text(Some(&"N/A".to_owned())), None);
        assert_eq!(number_text(Some(&"abc".to_owned())), None);
        assert_eq!(number_text(None), None);
    }

    /// A header without the columns is refused, naming the date.
    #[test]
    fn a_file_without_its_columns_is_refused() {
        let error = read_file(b"symbol|date\nAAPL|2026-09-15\n", day("2026-09-15")).unwrap_err();
        assert!(error.contains("2026-09-15"), "{error}");
    }
}
