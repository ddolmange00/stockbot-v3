//! `kr_earnings` → `kr_earnings_calendar.json` (`kr_earnings_calendar.refresh_kr_earnings_calendar`
//! as the coordinator calls it): the next earnings date of the runner's held KR symbols and the
//! latest scan candidates, estimated from DART filings (L3: the median offset of the last two
//! years' earnings filings from their quarter end, by annual / quarterly bucket, clamped to the
//! statutory deadline; L4: the deadline itself with fewer than two samples).
//!
//! # Inputs
//!
//! The symbols are the runner's held KR codes first (`holding_events.read_held_kr_symbols`: each
//! deployment's `runtime.sqlite` read-only, `open_positions` of market `KR` oldest first, mapped
//! to a six-character code through that deployment's `shadow_config.v1` —
//! [`InstrumentMap::load`]), then the latest `KR_*.json` candidate file's symbols
//! (`symbols_from_latest_candidates`, at most 60), deduplicated upper-case; the first 60 are
//! asked. They are read only when the day's calendar is due (Python read them on every call; the
//! same symbols reach the same branch).
//!
//! # One run
//!
//! A calendar of today's KST date is returned as it is; without `DART_API_KEY` or symbols the
//! stored one is. Otherwise the listed-company map (`corpCode.xml`, a ZIP) and one `list.json` per
//! symbol (`page_count=100`, from the **UTC** date of the run 730 days back, as Python's
//! `now.date()` reads it) give the filings; a symbol without a code or whose call failed is
//! skipped; no row keeps the stored calendar. The coordinator records `OK` without a row count
//! (the calendar dict has neither key).
//!
//! Deliberate differences, each an honest failure where Python's catch-all returned `None` and
//! the coordinator recorded `OK`: a damaged stored calendar, a filing date that is no calendar
//! date, an unwritable file. The ZIP reader takes stored and deflated entries (Python also reads bzip2
//! and LZMA) and not ZIP64; any other ZIP failure is Python's outcome (no map, the stored
//! calendar kept).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use stock_data::event_windows::{
    STATUTORY_ANNUAL_DAYS, quarter_end_on_or_before, statutory_filing_days,
};

use super::clock::iso_utc;
use super::market_data::{AxisOutcome, write_json};
use super::xmltree::parse_document;
use super::{DeskContext, PublicJson};
use crate::legacy_import::py::{is_py_space, kst_date, py_float_repr, py_str, py_strip, truthy};
use crate::surface_http::runtime::read::InstrumentMap;

/// The calendar below the state directory.
pub const KR_EARNINGS_CALENDAR_FILE: &str = "kr_earnings_calendar.json";
/// `dart_client._CORPCODE_URL`.
pub const DART_CORPCODE_URL: &str = "https://opendart.fss.or.kr/api/corpCode.xml";
/// `dart_client._LIST_URL`.
pub const DART_LIST_URL: &str = "https://opendart.fss.or.kr/api/list.json";
/// `_default_get_bytes`' timeout.
pub const CORPCODE_TIMEOUT: Duration = Duration::from_secs(30);
/// `_default_get_json`' timeout.
pub const LIST_TIMEOUT: Duration = Duration::from_secs(10);
/// `_LOOKBACK_DAYS`.
pub const LOOKBACK_DAYS: i64 = 730;
/// `_MIN_PATTERN_SAMPLES`.
pub const MIN_PATTERN_SAMPLES: usize = 2;
/// `_MAX_SYMBOLS`.
pub const MAX_SYMBOLS: usize = 60;
/// `holding_events.RUNTIME_READ_TIMEOUT_S`.
pub const RUNTIME_READ_TIMEOUT: Duration = Duration::from_millis(250);
/// The calendar's `source` (the layers wired and not).
pub const CALENDAR_SOURCE: &str =
    "DART pattern-backcast (L3) + statutory fallback (L4) — L1 KIND/L2 IR 미배선";

// ── inputs ──────────────────────────────────────────────────────────────────────────────

/// `holding_events._kr_symbol`: six characters of `[0-9A-Z]`.
fn is_kr_code(symbol: &str) -> bool {
    symbol.len() == 6
        && symbol
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
}

/// Python `str(value)` of a stored instrument id.
fn sql_text(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Text(text) | ValueRef::Blob(text) => String::from_utf8_lossy(text).into_owned(),
        ValueRef::Integer(number) => number.to_string(),
        ValueRef::Real(number) => py_float_repr(number),
        ValueRef::Null => "None".to_owned(),
    }
}

/// `holding_events._held_instruments`: the KR instrument ids of `open_positions`, oldest held
/// first — one read-only, query-only connection.
fn held_instruments(db: &Path) -> rusqlite::Result<Vec<String>> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(RUNTIME_READ_TIMEOUT)?;
    conn.execute_batch("PRAGMA query_only = 1")?;
    let mut statement = conn.prepare(
        "SELECT instrument_id, min(opened_at_ns) FROM open_positions WHERE market = 'KR' \
         GROUP BY instrument_id ORDER BY min(opened_at_ns), instrument_id",
    )?;
    let ids = statement
        .query_map([], |row| row.get_ref(0).map(sql_text))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// `read_held_kr_symbols(deployments).symbols`: the held KR codes in holding order, each once; a
/// deployment whose `runtime.sqlite` is missing or unreadable adds none.
pub fn held_kr_symbols(deployments: &[(PathBuf, Vec<PathBuf>)]) -> Vec<String> {
    let mut symbols: Vec<String> = Vec::new();
    for (state_dir, configs) in deployments {
        let db = state_dir.join("runtime.sqlite");
        if !db.is_file() {
            continue;
        }
        let instruments = InstrumentMap::load(configs);
        let Ok(held) = held_instruments(&db) else {
            continue;
        };
        for instrument_id in held {
            if instruments.market(&instrument_id) != Some("KR") {
                continue;
            }
            if let Some(code) = instruments.symbol(&instrument_id).filter(|s| is_kr_code(s))
                && !symbols.iter().any(|known| known == code)
            {
                symbols.push(code.to_owned());
            }
        }
    }
    symbols
}

/// `symbols_from_latest_candidates(directory, cap=cap)`: the symbols of the last `KR_*.json` by
/// name (Windows' case-insensitive glob and path order), first appearance kept; an unreadable or
/// damaged file is none.
pub fn symbols_from_latest_candidates(directory: &Path, cap: usize) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let latest = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            (name.starts_with("kr_") && name.ends_with(".json")).then(|| (name, entry.path()))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((_, path)) = latest else {
        return Vec::new();
    };
    let Some(Value::Object(document)) = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    if let Some(Value::Array(candidates)) = document.get("candidates") {
        for candidate in candidates {
            if let Some(symbol) = candidate.get("symbol").and_then(Value::as_str)
                && !symbol.is_empty()
                && !out.iter().any(|known| known == symbol)
            {
                out.push(symbol.to_owned());
            }
        }
    }
    out.truncate(cap);
    out
}

/// `refresh_desk_market_data._unique_symbols`: stripped, upper-case, non-empty, first kept.
pub fn unique_symbols<'a>(symbols: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in symbols {
        let symbol = py_strip(raw).to_uppercase();
        if !symbol.is_empty() && !out.contains(&symbol) {
            out.push(symbol);
        }
    }
    out
}

/// The coordinator's `kr_earnings` symbols (module doc, "Inputs").
pub fn earnings_symbols<H, A>(ctx: &DeskContext<H, A>) -> Vec<String> {
    let held = held_kr_symbols(&ctx.runtime_deployments);
    let candidates =
        symbols_from_latest_candidates(&ctx.observe_dir.join("candidates"), MAX_SYMBOLS);
    unique_symbols(held.iter().chain(candidates.iter()).map(String::as_str))
}

// ── the listed-company map (corpCode.xml) ───────────────────────────────────────────────

fn le16(bytes: &[u8], at: usize) -> Option<usize> {
    let slice = bytes.get(at..at + 2)?;
    Some(usize::from(u16::from_le_bytes([slice[0], slice[1]])))
}

fn le32(bytes: &[u8], at: usize) -> Option<usize> {
    let slice = bytes.get(at..at + 4)?;
    usize::try_from(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])).ok()
}

/// One central-directory entry.
struct ZipEntry {
    name: Vec<u8>,
    flags: usize,
    method: usize,
    crc: u32,
    compressed: usize,
    header: usize,
}

/// `zipfile._EndRecData`: where the end-of-central-directory record starts.
fn end_record(bytes: &[u8]) -> Option<usize> {
    const SIGNATURE: &[u8] = b"PK\x05\x06";
    let fixed = bytes.len().checked_sub(22)?;
    if &bytes[fixed..fixed + 4] == SIGNATURE && bytes[bytes.len() - 2..] == [0_u8, 0] {
        return Some(fixed);
    }
    let start = bytes.len().saturating_sub((1 << 16) + 22);
    let found = bytes[start..]
        .windows(4)
        .rposition(|window| window == SIGNATURE)?;
    let at = start + found;
    (bytes.len() - at >= 22).then_some(at)
}

/// `ZipFile._RealGetContents`: the central directory's entries.
fn zip_entries(bytes: &[u8]) -> Option<Vec<ZipEntry>> {
    let end = end_record(bytes)?;
    let size_cd = le32(bytes, end + 12)?;
    let offset_cd = le32(bytes, end + 16)?;
    let start_dir = end.checked_sub(size_cd)?;
    // Data prepended to the archive shifts every offset by the same amount (`concat`).
    let concat = start_dir.checked_sub(offset_cd)?;
    let mut entries = Vec::new();
    let mut at = start_dir;
    while at < start_dir + size_cd {
        if bytes.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let name_len = le16(bytes, at + 28)?;
        let extra_len = le16(bytes, at + 30)?;
        let comment_len = le16(bytes, at + 32)?;
        let crc = u32::from_le_bytes(bytes.get(at + 16..at + 20)?.try_into().ok()?);
        entries.push(ZipEntry {
            name: bytes.get(at + 46..at + 46 + name_len)?.to_vec(),
            flags: le16(bytes, at + 8)?,
            method: le16(bytes, at + 10)?,
            crc,
            compressed: le32(bytes, at + 20)?,
            header: le32(bytes, at + 42)? + concat,
        });
        at += 46 + name_len + extra_len + comment_len;
    }
    Some(entries)
}

/// `ZipFile.read`: one entry's bytes, CRC-checked.
fn zip_read(bytes: &[u8], entry: &ZipEntry) -> Option<Vec<u8>> {
    let at = entry.header;
    if bytes.get(at..at + 4)? != b"PK\x03\x04" || entry.flags & 0x1 != 0 {
        return None;
    }
    let name_len = le16(bytes, at + 26)?;
    let extra_len = le16(bytes, at + 28)?;
    if bytes.get(at + 30..at + 30 + name_len)? != entry.name.as_slice() {
        return None;
    }
    let start = at + 30 + name_len + extra_len;
    let data = bytes.get(start..start + entry.compressed)?;
    let content = match entry.method {
        0 => data.to_vec(),
        8 => {
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(data)
                .read_to_end(&mut out)
                .ok()?;
            out
        }
        _ => return None,
    };
    let mut crc = flate2::Crc::new();
    crc.update(&content);
    (crc.sum() == entry.crc).then_some(content)
}

/// `dart_client.parse_corp_code_zip`: listed `stock_code → corp_code` of the archive's
/// `CORPCODE.xml` (else its first `.xml`); an archive or document that cannot be read is no map.
pub fn corp_code_map(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(entries) = zip_entries(bytes) else {
        return out;
    };
    let names: Vec<String> = entries
        .iter()
        .map(|entry| String::from_utf8_lossy(&entry.name).into_owned())
        .collect();
    let target = names
        .iter()
        .find(|name| {
            name.rsplit('/')
                .next()
                .is_some_and(|base| base.to_lowercase() == "corpcode.xml")
        })
        .or_else(|| {
            names
                .iter()
                .find(|name| name.to_lowercase().ends_with(".xml"))
        });
    let Some(target) = target else {
        return out;
    };
    // `getinfo(name)`: the last entry of that name.
    let Some(entry) = entries
        .iter()
        .rev()
        .find(|entry| String::from_utf8_lossy(&entry.name) == target.as_str())
    else {
        return out;
    };
    let Some(Ok(text)) = zip_read(bytes, entry).map(String::from_utf8) else {
        return out;
    };
    let Ok(root) = parse_document(&text) else {
        return out;
    };
    for item in root.children.iter().filter(|child| child.is(None, "list")) {
        let stock = item.findtext(None, "stock_code").unwrap_or_default();
        let corp = item.findtext(None, "corp_code").unwrap_or_default();
        let (stock, corp) = (py_strip(&stock), py_strip(&corp));
        if !stock.is_empty() && !corp.is_empty() {
            out.insert(stock.to_owned(), corp.to_owned());
        }
    }
    out
}

// ── filings ─────────────────────────────────────────────────────────────────────────────

/// `dart_client.parse_disclosure_list`: `(report_nm, rcept_dt)` of a `list.json` answer (`013`
/// = none); `Err` for an error status or a malformed success.
fn disclosures(payload: &Value) -> Result<Vec<(String, String)>, String> {
    let Value::Object(payload) = payload else {
        return Err("DartApiError: DART payload is not a dict".to_owned());
    };
    match payload.get("status").and_then(Value::as_str) {
        Some("013") => return Ok(Vec::new()),
        Some("000") => {}
        _ => return Err("DartApiError: DART status".to_owned()),
    }
    let Some(Value::Array(items)) = payload.get("list") else {
        return Err("DartApiError: DART status=000 but 'list' missing/invalid".to_owned());
    };
    let text_or_empty = |value: Option<&Value>| match value {
        Some(value) if truthy(value) => py_strip(&py_str(value)).to_owned(),
        _ => String::new(),
    };
    let mut out = Vec::new();
    for item in items.iter().filter_map(Value::as_object) {
        let name = text_or_empty(item.get("report_nm"));
        if name.is_empty() {
            continue;
        }
        let date = text_or_empty(item.get("rcept_dt"));
        let valid = date.chars().count() == 8 && date.bytes().all(|b| b.is_ascii_digit());
        out.push((name, if valid { date } else { String::new() }));
    }
    Ok(out)
}

/// `_EARNINGS_TITLE_RX.search(name)`: `영업\s*\(?잠정\)?\s*실적`, or a periodic report.
fn earnings_title(name: &str) -> bool {
    if ["분기보고서", "반기보고서", "사업보고서"]
        .iter()
        .any(|report| name.contains(report))
    {
        return true;
    }
    let chars: Vec<char> = name.chars().collect();
    let skip_space = |mut at: usize| {
        while at < chars.len() && is_py_space(chars[at]) {
            at += 1;
        }
        at
    };
    (0..chars.len()).any(|start| {
        if !chars[start..].starts_with(&['영', '업']) {
            return false;
        }
        let mut at = skip_space(start + 2);
        if chars.get(at) == Some(&'(') {
            at += 1;
        }
        if !chars[at..].starts_with(&['잠', '정']) {
            return false;
        }
        at += 2;
        if chars.get(at) == Some(&')') {
            at += 1;
        }
        at = skip_space(at);
        chars[at..].starts_with(&['실', '적'])
    })
}

fn shift(day: NaiveDate, days: i64) -> Result<NaiveDate, String> {
    day.checked_add_signed(TimeDelta::days(days))
        .ok_or_else(|| "OverflowError: date value out of range".to_owned())
}

fn quarter_end(day: NaiveDate) -> Result<NaiveDate, String> {
    quarter_end_on_or_before(day).map_err(|error| format!("ValueError: {error}"))
}

/// `estimate_next_earnings(past_filings, today)` (module doc).
///
/// # Errors
///
/// A date outside the calendar's range.
pub fn estimate_next_earnings(
    past: &[NaiveDate],
    today: NaiveDate,
) -> Result<Map<String, Value>, String> {
    let latest_q = quarter_end(today)?;
    let target_q = if past.iter().any(|filed| *filed > latest_q) {
        quarter_end(shift(latest_q, 93)?)?
    } else {
        latest_q
    };
    let deadline = shift(target_q, statutory_filing_days(target_q))?;
    let mut offsets: Vec<i64> = Vec::new();
    for filed in past {
        let anchor = quarter_end(shift(*filed, -1)?)?;
        if (anchor.month() == 12) != (target_q.month() == 12) {
            continue;
        }
        let offset = (*filed - anchor).num_days();
        if (1..=STATUTORY_ANNUAL_DAYS + 30).contains(&offset) {
            offsets.push(offset);
        }
    }
    let (date, basis) = if offsets.len() >= MIN_PATTERN_SAMPLES {
        offsets.sort_unstable();
        let median = offsets[offsets.len() / 2];
        (shift(target_q, median)?.min(deadline), "pattern")
    } else {
        (deadline, "statutory")
    };
    let mut row = Map::new();
    row.insert("date".into(), json!(date.format("%Y-%m-%d").to_string()));
    row.insert("basis".into(), json!(basis));
    row.insert("estimated".into(), json!(true));
    row.insert("n_samples".into(), json!(offsets.len()));
    row.insert(
        "deadline".into(),
        json!(deadline.format("%Y-%m-%d").to_string()),
    );
    Ok(row)
}

/// `date(int(d[:4]), int(d[4:6]), int(d[6:]))` of an eight-digit filing date.
fn filing_date(text: &str) -> Result<NaiveDate, String> {
    let part = |range: std::ops::Range<usize>| text.get(range).and_then(|s| s.parse::<u32>().ok());
    let (Some(year), Some(month), Some(day)) = (part(0..4), part(4..6), part(6..8)) else {
        return Err(format!("ValueError: filing date {text}"));
    };
    i32::try_from(year)
        .ok()
        .filter(|year| *year >= 1)
        .and_then(|year| NaiveDate::from_ymd_opt(year, month, day))
        .ok_or_else(|| format!("ValueError: filing date {text} is not a calendar date"))
}

// ── the axis ────────────────────────────────────────────────────────────────────────────

/// `_read_cache`: the stored calendar when it is an object; a missing file is none.
///
/// # Errors
///
/// The file cannot be read or is not JSON (module doc: a deliberate difference).
fn read_cache(path: &Path) -> Result<Option<Value>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("OSError: {KR_EARNINGS_CALENDAR_FILE}: {error}")),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("JSONDecodeError: {KR_EARNINGS_CALENDAR_FILE}: {error}"))?;
    Ok(value.is_object().then_some(value))
}

/// `refresh_kr_earnings_calendar(DART_API_KEY, symbols, state_dir, now=now)` (module doc) and
/// the coordinator's reading of its value.
///
/// # Errors
///
/// The deliberate differences of the module doc.
pub async fn kr_earnings<H: PublicJson, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    let path = ctx.state_dir.join(KR_EARNINGS_CALENDAR_FILE);
    let kst_iso = kst_date(now.timestamp_micros()).unwrap_or_default();
    let cached = read_cache(&path)?;
    if let Some(cached) = &cached
        && cached.get("kst_date").and_then(Value::as_str) == Some(kst_iso.as_str())
    {
        return Ok(AxisOutcome::of_result(Some(cached)));
    }
    let Some(api_key) = ctx.producer.get("DART_API_KEY") else {
        return Ok(AxisOutcome::of_result(cached.as_ref()));
    };
    let symbols = earnings_symbols(ctx);
    if symbols.is_empty() {
        return Ok(AxisOutcome::of_result(cached.as_ref()));
    }
    let corp_map = match ctx
        .http
        .get_bytes_keyed(
            DART_CORPCODE_URL,
            &[("crtfc_key", api_key)],
            CORPCODE_TIMEOUT,
        )
        .await
    {
        Ok(bytes) => corp_code_map(&bytes),
        // `fetch_corp_code_map` failed: the stored calendar is kept.
        Err(_) => return Ok(AxisOutcome::of_result(cached.as_ref())),
    };
    let today = now.date_naive();
    let begin = shift(today, -LOOKBACK_DAYS)?.format("%Y%m%d").to_string();
    let end = today.format("%Y%m%d").to_string();
    let mut rows: Vec<Map<String, Value>> = Vec::new();
    for symbol in symbols.iter().take(MAX_SYMBOLS) {
        let Some(corp) = corp_map.get(symbol).filter(|corp| !corp.is_empty()) else {
            continue;
        };
        let params = [
            ("crtfc_key", api_key),
            ("corp_code", corp.as_str()),
            ("bgn_de", begin.as_str()),
            ("end_de", end.as_str()),
            ("page_count", "100"),
        ];
        let answer = ctx
            .http
            .get_json_keyed(DART_LIST_URL, &params, &[], LIST_TIMEOUT)
            .await;
        let Ok(records) = answer
            .map_err(|error| error.to_string())
            .and_then(|payload| disclosures(&payload))
        else {
            continue;
        };
        let mut past: BTreeSet<NaiveDate> = BTreeSet::new();
        for (name, date) in &records {
            if !date.is_empty() && earnings_title(name) {
                past.insert(filing_date(date)?);
            }
        }
        let past: Vec<NaiveDate> = past.into_iter().collect();
        let mut row = Map::new();
        row.insert("symbol".into(), json!(symbol));
        row.extend(estimate_next_earnings(&past, today)?);
        rows.push(row);
    }
    if rows.is_empty() {
        return Ok(AxisOutcome::of_result(cached.as_ref()));
    }
    rows.sort_by(|a, b| {
        let date = |row: &Map<String, Value>| {
            row.get("date")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        date(a).cmp(&date(b))
    });
    let calendar = json!({
        "kst_date": kst_iso,
        "generated_at_utc": iso_utc(ctx.now()),
        "source": CALENDAR_SOURCE,
        "rows": rows,
    });
    write_json(&path, &calendar)?;
    Ok(AxisOutcome::of_result(Some(&calendar)))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{
        FakeHttp, ScriptedKis, assert_json_eq, context_in, producer_keys, scratch_dir,
    };
    use super::*;

    /// 08:30 KST on 2026-07-19 = 23:30 UTC on 2026-07-18 (the KST cache date and the UTC
    /// `today` differ, as in production before 09:00 KST).
    const NOW: &str = "2026-07-18T23:30:00.125000+00:00";

    /// `gen_kr_earnings.py`'s CORPCODE.xml ZIP (deflated): 005930, 000660, 035720, 0220W0 and an
    /// unlisted company.
    const ZIP_HEX: &str = "504b0304140000000800ae554e5d6acd7f4fb9000000300200000c000000434f5250434f44452e786d6cb3294a2d2ecd29b1b3c9c92c0692c9f94505f1c9f929a9760606864666c6160636fa083188745e626eaadd9ba63d6f5a36be59d0f266de04a812b0b84d71497e7236cc08534b63a001484236fa107bb0d86666626e6e89c3b660efb75367bc99bbe57577e79bae25b8ed33303323d63e23530b0b03435cbedbb9058466e0b6cad8d4dc8848ab803e333431c26955f78257dbe7bc696e7c336f294edb8c8c0cc2890e4830c061dbeb9d2d10abde34adc1651b567bf4a1e90400504b01021400140000000800ae554e5d6acd7f4fb9000000300200000c0000000000000000000000800100000000434f5250434f44452e786d6c504b050600000000010001003a000000e30000000000";

    /// `test_dart_client._corp_zip` (stored): 005930 and an unlisted company.
    const STORED_ZIP_HEX: &str = "504b0304140000000000ae554e5d55df2fa6e7000000e70000000c000000434f5250434f44452e786d6c3c726573756c743e3c6c6973743e3c636f72705f636f64653e30303132363338303c2f636f72705f636f64653e3c636f72705f6e616d653eec82bcec84b1eca084ec9e903c2f636f72705f6e616d653e3c73746f636b5f636f64653e3030353933303c2f73746f636b5f636f64653e3c2f6c6973743e3c6c6973743e3c636f72705f636f64653e30303131313131313c2f636f72705f636f64653e3c636f72705f6e616d653eebb984ec8381ec9ea5ec82ac3c2f636f72705f6e616d653e3c73746f636b5f636f64653e3c2f73746f636b5f636f64653e3c2f6c6973743e3c2f726573756c743e504b01021400140000000000ae554e5d55df2fa6e7000000e70000000c0000000000000000000000800100000000434f5250434f44452e786d6c504b050600000000010001003a000000110100000000";

    /// The calendar the Python axis wrote on the same answers (`gen_kr_earnings.py`).
    const OBSERVED: &str = r#"{"kst_date": "2026-07-19",
        "generated_at_utc": "2026-07-18T23:30:00.125000+00:00",
        "source": "DART pattern-backcast (L3) + statutory fallback (L4) — L1 KIND/L2 IR 미배선",
        "rows": [
         {"symbol": "005930", "date": "2026-08-11", "basis": "pattern", "estimated": true,
          "n_samples": 3, "deadline": "2026-08-14"},
         {"symbol": "000660", "date": "2026-08-14", "basis": "pattern", "estimated": true,
          "n_samples": 4, "deadline": "2026-08-14"},
         {"symbol": "035720", "date": "2026-08-14", "basis": "statutory", "estimated": true,
          "n_samples": 0, "deadline": "2026-08-14"}]}"#;

    /// The stored calendar of the keep-the-cache cases (`test_kr_earnings_calendar.py`).
    const OLD: &str = r#"{"kst_date": "2026-07-18", "rows": [{"symbol": "005930", "date": "2026-08-11", "basis": "pattern", "estimated": true}]}"#;

    fn answer(text: &str) -> Result<Value, &'static str> {
        Ok(serde_json::from_str(text).expect("a recorded body"))
    }

    /// The recorded DART answers by corp code (`test_dart_client.py` shapes).
    fn recorded(zip: Result<Vec<u8>, &'static str>) -> FakeHttp {
        let mut http = FakeHttp::default();
        http.bytes.insert(DART_CORPCODE_URL.to_owned(), zip);
        let by = |corp: &str| format!("{DART_LIST_URL}?corp_code={corp}");
        http.by_query.insert(by("00164779"), answer(r#"{"status": "000", "list": [
            {"report_nm": "반기보고서 (2025.06)", "rcept_dt": "20250814", "rcept_no": "20250814000111"},
            {"report_nm": "분기보고서 (2025.09)", "rcept_dt": "20251114", "rcept_no": "20251114000222"},
            {"report_nm": "연결재무제표기준영업(잠정)실적(공정공시)", "rcept_dt": "20260423",
             "rcept_no": "20260423000333"},
            {"report_nm": "사업보고서 (2025.12)", "rcept_dt": "20260310", "rcept_no": "20260310000444"},
            {"report_nm": "분기보고서 (2026.03)", "rcept_dt": "20260515", "rcept_no": "20260515000555"},
            {"report_nm": "정기주주총회결과", "rcept_dt": "20260320", "rcept_no": ""}]}"#));
        http.by_query.insert(
            by("00126380"),
            answer(
                r#"{"status": "000", "list": [
            {"report_nm": "분기보고서 (2026.03)", "rcept_dt": "20260514"},
            {"report_nm": "분기보고서", "rcept_dt": "20251111"},
            {"report_nm": "반기보고서", "rcept_dt": "20250811"},
            {"report_nm": "기업설명회(IR)개최", "rcept_dt": "20260102"}]}"#,
            ),
        );
        http.by_query.insert(
            by("00258801"),
            answer(r#"{"status": "013", "message": "no data"}"#),
        );
        http.by_query.insert(by("01641421"), Err("HTTPStatusError"));
        http
    }

    /// A runner deployment (holdings 000660 then 005930, a US lot, an unmapped KR lot) and the
    /// two candidate files of `gen_kr_earnings.py`.
    fn inputs(root: &Path) -> Vec<(PathBuf, Vec<PathBuf>)> {
        let runner = root.join("runner_state");
        std::fs::create_dir_all(&runner).expect("runner state");
        let conn = Connection::open(runner.join("runtime.sqlite")).expect("runtime");
        conn.execute_batch(
            "CREATE TABLE open_positions (position_id TEXT, account_id TEXT, market TEXT, \
             instrument_id TEXT, opened_at_ns INTEGER);
             INSERT INTO open_positions VALUES ('p1', 'kr-shadow', 'KR', 'I-HYNIX', 100),
               ('p2', 'kr-shadow', 'KR', 'I-SAMSUNG', 200), ('p3', 'us-shadow', 'US', 'I-AAPL', 50),
               ('p4', 'kr-shadow', 'KR', 'I-UNMAPPED', 300), ('p5', 'kr-shadow', 'KR', 'I-HYNIX', 400);",
        )
        .expect("holdings");
        drop(conn);
        let config = root.join("shadow_config.json");
        std::fs::write(
            &config,
            r#"{"schema": "shadow_config.v1", "instruments": [
            {"instrument_id": "I-HYNIX", "venue_symbol": {"market": "KR", "symbol": "000660"}},
            {"instrument_id": "I-SAMSUNG", "venue_symbol": {"market": "KR", "symbol": "005930"}},
            {"instrument_id": "I-AAPL", "venue_symbol": {"market": "US", "symbol": "AAPL"}}]}"#,
        )
        .expect("config");
        let candidates = root.join("observe").join("candidates");
        std::fs::create_dir_all(&candidates).expect("candidates");
        std::fs::write(
            candidates.join("KR_PREMARKET_2026-07-16.json"),
            r#"{"candidates": [{"symbol": "OLD"}]}"#,
        )
        .expect("old candidates");
        std::fs::write(
            candidates.join("KR_PREMARKET_2026-07-17.json"),
            r#"{"candidates": [{"symbol": "005930"}, {"symbol": "035720"}, {"symbol": "005930"},
                {"symbol": "0220W0"}, {"symbol": "999999"}, {"name": "no symbol"}]}"#,
        )
        .expect("candidates");
        vec![(runner, vec![config])]
    }

    fn run_context(
        root: &Path,
        http: FakeHttp,
        key: Option<&str>,
    ) -> DeskContext<FakeHttp, ScriptedKis> {
        let deployments = inputs(root);
        let mut ctx = context_in(
            http,
            Err("none".into()),
            (root.join("state"), root.join("observe")),
            NOW,
        );
        ctx.producer = producer_keys(
            &key.map(|key| vec![("DART_API_KEY", key)])
                .unwrap_or_default(),
        );
        ctx.runtime_deployments = deployments;
        ctx
    }

    fn written(root: &Path) -> Value {
        serde_json::from_slice(
            &std::fs::read(root.join("state").join(KR_EARNINGS_CALENDAR_FILE)).expect("written"),
        )
        .expect("json")
    }

    /// The Python calendar on the recorded answers: the held symbols first, the KST cache date
    /// with the UTC `today` (`bgn_de` / `end_de`), a symbol without a code and a failed call
    /// skipped, `013` = the statutory deadline; the same KST day again = no call.
    #[tokio::test]
    async fn the_python_calendar_on_recorded_answers() {
        let root = scratch_dir("kr-earnings");
        let http = recorded(Ok(hex::decode(ZIP_HEX).expect("zip")));
        let calls = http.calls.clone();
        let ctx = run_context(&root, http, Some("dart-key"));
        assert_eq!(
            earnings_symbols(&ctx),
            ["000660", "005930", "035720", "0220W0", "999999"]
        );
        let now = ctx.now();
        assert_eq!(
            kr_earnings(&ctx, now).await,
            Ok(AxisOutcome::new("OK", None))
        );
        assert_json_eq(
            &written(&root),
            &serde_json::from_str(OBSERVED).expect("expected"),
        );
        let list = format!("KEYED {DART_LIST_URL}?crtfc_key&corp_code&bgn_de&end_de&page_count []");
        assert_eq!(
            calls.lock().expect("calls").clone(),
            [
                format!("BYTES {DART_CORPCODE_URL}?crtfc_key"),
                list.clone(),
                list.clone(),
                list.clone(),
                list,
            ]
        );
        assert_eq!(
            kr_earnings(&ctx, now).await,
            Ok(AxisOutcome::new("OK", None))
        );
        assert_eq!(
            calls.lock().expect("calls").len(),
            5,
            "same KST day: no call"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// No key or a failed map keeps the stored calendar (`OK`, untouched); a damaged calendar
    /// fails by name (module doc).
    #[tokio::test]
    async fn kept_calendar_and_the_named_failures() {
        for (key, zip) in [
            (None, Ok(hex::decode(ZIP_HEX).expect("zip"))),
            (Some("dart-key"), Err("ConnectError")),
        ] {
            let root = scratch_dir("kr-earnings-kept");
            std::fs::create_dir_all(root.join("state")).expect("state");
            std::fs::write(root.join("state").join(KR_EARNINGS_CALENDAR_FILE), OLD).expect("old");
            let ctx = run_context(&root, recorded(zip), key);
            let now = ctx.now();
            assert_eq!(
                kr_earnings(&ctx, now).await,
                Ok(AxisOutcome::new("OK", None))
            );
            assert_eq!(
                std::fs::read_to_string(root.join("state").join(KR_EARNINGS_CALENDAR_FILE))
                    .expect("kept"),
                OLD
            );
            let _ = std::fs::remove_dir_all(root);
        }
        let root = scratch_dir("kr-earnings-damaged");
        let ctx = run_context(&root, recorded(Err("ConnectError")), Some("dart-key"));
        let now = ctx.now();
        std::fs::create_dir_all(root.join("state")).expect("state");
        std::fs::write(
            root.join("state").join(KR_EARNINGS_CALENDAR_FILE),
            "{not json",
        )
        .expect("x");
        let damaged = kr_earnings(&ctx, now).await.expect_err("damaged");
        assert!(damaged.starts_with("JSONDecodeError: "), "{damaged}");
        let _ = std::fs::remove_dir_all(root);
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// `test_kr_earnings_calendar.py`'s estimate table, the ZIP of `test_dart_client._corp_zip`,
    /// and the earnings title rule.
    #[test]
    fn estimate_map_and_title_as_python() {
        let estimate = |past: &[&str], today: &str| {
            let past: Vec<NaiveDate> = past.iter().copied().map(day).collect();
            Value::Object(estimate_next_earnings(&past, day(today)).expect("estimated"))
        };
        assert_eq!(
            estimate(&["2025-08-11", "2025-11-11", "2026-05-14"], "2026-07-19"),
            json!({"date": "2026-08-11", "basis": "pattern", "estimated": true, "n_samples": 3,
                   "deadline": "2026-08-14"})
        );
        assert_eq!(
            estimate(&["2025-08-20", "2025-11-19"], "2026-07-19")["date"],
            "2026-08-14"
        );
        assert_eq!(
            estimate(&["2026-05-14"], "2026-07-19"),
            json!({"date": "2026-08-14", "basis": "statutory", "estimated": true, "n_samples": 1,
                   "deadline": "2026-08-14"})
        );
        assert_eq!(
            estimate(
                &["2025-03-15", "2026-03-20", "2026-05-14", "2026-08-12"],
                "2027-01-15"
            ),
            json!({"date": "2027-03-20", "basis": "pattern", "estimated": true, "n_samples": 2,
                   "deadline": "2027-03-31"})
        );
        let advanced = estimate(&["2026-04-10", "2026-07-10"], "2026-07-19");
        assert_eq!(
            (advanced["date"].clone(), advanced["deadline"].clone()),
            (json!("2026-10-10"), json!("2026-11-14"))
        );
        let stored = corp_code_map(&hex::decode(STORED_ZIP_HEX).expect("zip"));
        assert_eq!(
            stored.into_iter().collect::<Vec<_>>(),
            [("005930".to_owned(), "00126380".to_owned())]
        );
        assert!(corp_code_map(b"not a zip").is_empty());
        assert!(corp_code_map(b"").is_empty());
        assert!(earnings_title("연결재무제표기준영업(잠정)실적(공정공시)"));
        assert!(earnings_title("영업 (잠정) 실적"));
        assert!(earnings_title("분기보고서 (2026.03)"));
        assert!(!earnings_title("기업설명회(IR)개최"));
        assert!(!earnings_title("영업실적 전망"));
    }
}
