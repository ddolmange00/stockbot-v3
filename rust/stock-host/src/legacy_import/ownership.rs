//! `ownership_events.v1` — the ownership filings the Python producer writes
//! per market (`python/stockbot_io/jobs/ingest_ownership.py`,
//! `data/state/ownership_events/<MARKET>.ownership_events.v1.json`): KR DART
//! 임원·주요주주 소유보고 / 대량보유 보고, US SEC Form 4 / 13D / 13G.
//!
//! Read whole, validated and kept typed; the event radar (`ui.event_radar.v1`,
//! `OWNERSHIP` rows) projects it. Every key the producer writes is known here
//! and an unknown one refuses the file, so a producer change cannot pass as
//! silently missing columns. A value the producer did not have is `null`,
//! never `0`; numbers stay the producer's exact decimal strings.

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::Value;

/// `schema` of the file.
pub const SCHEMA: &str = "ownership_events.v1";
/// Repository-relative path of one market's file.
pub const KR_PATH: &str = "data/state/ownership_events/KR.ownership_events.v1.json";
/// The US file.
pub const US_PATH: &str = "data/state/ownership_events/US.ownership_events.v1.json";

/// One market's document.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnershipFile {
    pub schema: String,
    pub market: String,
    pub produced_at_ns: i64,
    pub window: Window,
    pub importance_rule: String,
    pub sources: Vec<SourceRun>,
    pub events: Vec<OwnershipRow>,
}

/// The calendar window the document covers.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub from: NaiveDate,
    pub through: NaiveDate,
}

/// One source's run.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRun {
    pub source_id: String,
    /// `OK` | `PARTIAL`.
    pub status: String,
    pub detail: Option<String>,
    pub complete_from: Option<NaiveDate>,
    pub complete_through: Option<NaiveDate>,
    pub revision: Option<String>,
}

/// One filing.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnershipRow {
    pub event_id: String,
    pub market: String,
    pub instrument_id: String,
    pub name: Option<String>,
    /// `ELESTOCK` | `MAJORSTOCK` | `FORM4` | `SC13D` | `SC13G`.
    pub form: String,
    pub form_label: String,
    pub amendment: bool,
    pub filer: Option<String>,
    pub relation: Option<String>,
    pub filed_date: NaiveDate,
    /// The source's own acceptance instant, as written (SEC only).
    pub filed_at: Option<String>,
    pub shares_after: Option<String>,
    pub shares_change: Option<String>,
    pub pct_after: Option<String>,
    pub pct_change: Option<String>,
    pub transaction_codes: Vec<String>,
    pub transaction_price: Option<String>,
    pub reason: Option<String>,
    /// `HIGH` | `MEDIUM` | `INFO`, or `null` (no detail).
    pub importance: Option<String>,
    pub importance_basis: String,
    pub url: String,
    /// `PARSED` | `LIST_ONLY`.
    pub detail_status: String,
    pub detail_reason: Option<String>,
}

const FORMS: [&str; 5] = ["ELESTOCK", "MAJORSTOCK", "FORM4", "SC13D", "SC13G"];
const LEVELS: [&str; 3] = ["HIGH", "MEDIUM", "INFO"];

/// Parses and checks one market's file; `market` is the one its path names.
pub fn parse(bytes: &[u8], market: &str) -> Result<OwnershipFile, String> {
    let file: OwnershipFile =
        serde_json::from_slice(bytes).map_err(|e| format!("{SCHEMA} 형식 아님: {e}"))?;
    if file.schema != SCHEMA {
        return Err(format!("schema {:?} ≠ {SCHEMA}", file.schema));
    }
    if file.market != market {
        return Err(format!("{market} 파일에 market {:?}", file.market));
    }
    if file.window.from > file.window.through || file.produced_at_ns <= 0 {
        return Err("window 또는 produced_at_ns 가 틀림".to_string());
    }
    for row in &file.events {
        let why = |what: &str| format!("{}: {what}", row.event_id);
        if row.market != market || row.instrument_id.trim().is_empty() {
            return Err(why("시장·종목 id"));
        }
        if !FORMS.contains(&row.form.as_str()) {
            return Err(why("form"));
        }
        if row
            .importance
            .as_deref()
            .is_some_and(|level| !LEVELS.contains(&level))
        {
            return Err(why("importance"));
        }
        if !row.url.starts_with("https://") {
            return Err(why("url"));
        }
        match row.detail_status.as_str() {
            "PARSED" => {}
            "LIST_ONLY"
                if row
                    .detail_reason
                    .as_deref()
                    .is_some_and(|r| !r.trim().is_empty()) => {}
            _ => return Err(why("detail_status")),
        }
        for number in [
            &row.shares_after,
            &row.shares_change,
            &row.pct_after,
            &row.pct_change,
            &row.transaction_price,
        ]
        .into_iter()
        .flatten()
        {
            if !is_decimal(number) {
                return Err(why("수가 소수 문자열이 아님"));
            }
        }
        if row.filed_date < file.window.from || row.filed_date > file.window.through {
            return Err(why("제출일이 window 밖"));
        }
    }
    Ok(file)
}

/// [`parse`] of the KR file.
pub fn parse_kr(bytes: &[u8]) -> Result<OwnershipFile, String> {
    parse(bytes, "KR")
}

/// [`parse`] of the US file.
pub fn parse_us(bytes: &[u8]) -> Result<OwnershipFile, String> {
    parse(bytes, "US")
}

/// `-?digits(.digits)?`.
fn is_decimal(text: &str) -> bool {
    let body = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = body.split_once('.').unwrap_or((body, "0"));
    !whole.is_empty()
        && !fraction.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && fraction.bytes().all(|b| b.is_ascii_digit())
}

/// The facts an `OWNERSHIP` row shows as its key changes (scalars; `null`
/// values are left out by the screen).
pub fn facts(row: &OwnershipRow) -> serde_json::Map<String, Value> {
    let text = |value: &Option<String>| value.clone().map(Value::String).unwrap_or(Value::Null);
    let mut out = serde_json::Map::new();
    out.insert("relation".into(), text(&row.relation));
    out.insert("shares_after".into(), text(&row.shares_after));
    out.insert("shares_change".into(), text(&row.shares_change));
    out.insert("pct_after".into(), text(&row.pct_after));
    out.insert("pct_change_pp".into(), text(&row.pct_change));
    out.insert(
        "transaction_codes".into(),
        if row.transaction_codes.is_empty() {
            Value::Null
        } else {
            Value::String(row.transaction_codes.join("/"))
        },
    );
    out.insert("transaction_price".into(), text(&row.transaction_price));
    out.insert("reason".into(), text(&row.reason));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(extra: &str) -> String {
        format!(
            r#"{{"schema":"ownership_events.v1","market":"KR","produced_at_ns":1,
            "window":{{"from":"2026-09-01","through":"2026-09-26"}},"importance_rule":"r",
            "sources":[],"events":[{{"event_id":"DART:1","market":"KR","instrument_id":"005930",
            "name":null,"form":"ELESTOCK","form_label":"x","amendment":false,"filer":null,
            "relation":null,"filed_date":"2026-09-25","filed_at":null,"shares_after":"10",
            "shares_change":"-1.5","pct_after":null,"pct_change":null,"transaction_codes":[],
            "transaction_price":null,"reason":null,"importance":"INFO","importance_basis":"b",
            "url":"https://dart.fss.or.kr/x","detail_status":"PARSED","detail_reason":null{extra}}}]}}"#
        )
    }

    #[test]
    fn a_producer_file_is_checked_not_trusted() {
        let file = parse(row("").as_bytes(), "KR").expect("valid");
        assert_eq!(file.events[0].shares_change.as_deref(), Some("-1.5"));
        assert!(
            parse(row("").as_bytes(), "US").is_err(),
            "a KR file under the US path"
        );
        assert!(
            parse(row(r#","extra":1"#).as_bytes(), "KR").is_err(),
            "unknown key"
        );
        let bad = row("").replace(r#""importance":"INFO""#, r#""importance":"LOW""#);
        assert!(parse(bad.as_bytes(), "KR").is_err());
        let zero = row("").replace(r#""shares_after":"10""#, r#""shares_after":"1e3""#);
        assert!(
            parse(zero.as_bytes(), "KR").is_err(),
            "not an exact decimal"
        );
        let listed = row("").replace(
            r#""detail_status":"PARSED""#,
            r#""detail_status":"LIST_ONLY""#,
        );
        assert!(
            parse(listed.as_bytes(), "KR").is_err(),
            "LIST_ONLY states why"
        );
    }
}
