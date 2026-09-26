//! The two US files outside the export that plan/UI.md §15 reads.
//!
//! * `data/us/state/us_shadow_book.json` — waiting legs (`pending`) and open
//!   positions, counted the way `UsEntryDenyReader._book` (pending legs are
//!   the dict rows) and `UsShadowPerfReader._open_rows` (positions are the
//!   dict entries with a non-empty string `symbol`) count them.
//! * the latest `data/us/observe/candidates/US_*.json` (`candidate.v1`) —
//!   picked by modification time as `UsObserveReader.state` does (a tie is
//!   broken by name; Python keeps the directory order); its name must match
//!   `US_<scan_mode>_<observed_trading_date or trading_date>.json` (checked by
//!   the model, which knows the file name). The file-level rules of
//!   `parse_candidate_file` are checked with its messages (forbidden fields,
//!   `schema_version`, `trading_date`, `market`, `scan_mode`, the two times,
//!   `data_quality`, `candidates`, `scan_profile`); a violation refuses the
//!   file. Its `data_quality` fields, the `scan_run_evidence` block and the
//!   evidence's run id against `provenance.run_id` are checked too, and a
//!   violation there withholds the funnel only (plan/UI.md §15 review — the
//!   Python reader refuses the whole file for these). The per-candidate item
//!   contract (`_parse_candidate_item`, ~400 lines of Python) and the
//!   evidence's `providers`/`rejects` records are not re-checked — the four
//!   columns and counts read here are taken as written.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use super::US_CANDIDATES_DIR;
use super::py::{fromisoformat_utc, py_clip, py_repr, py_str, py_str_repr, truthy};

/// `us_shadow_book.json`, counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsBook {
    /// `schema_version`.
    pub schema_version: Option<Value>,
    /// Dict rows of `pending` (`[] ` when absent or not a list).
    pub pending: usize,
    /// `str(leg.band_state or "UNKNOWN")` → legs.
    pub band_states: BTreeMap<String, usize>,
    /// Dict entries of `positions` with a non-empty string `symbol`.
    pub positions: usize,
}

/// Parses the shadow book. A document that is not an object is unreadable
/// (the reader's "미장 shadow 장부가 JSON 객체가 아닙니다.").
pub fn parse_us_book(bytes: &[u8]) -> Result<UsBook, String> {
    let document: Value = serde_json::from_slice(bytes)
        .map_err(|error| format!("미장 shadow 장부 판독 실패: {error}"))?;
    let Value::Object(book) = document else {
        return Err("미장 shadow 장부가 JSON 객체가 아닙니다.".to_string());
    };
    let mut parsed = UsBook {
        schema_version: book.get("schema_version").cloned(),
        ..UsBook::default()
    };
    for leg in book
        .get("pending")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        parsed.pending += 1;
        let state = match leg.get("band_state") {
            Some(value) if truthy(value) => py_str(value),
            _ => "UNKNOWN".to_string(),
        };
        *parsed.band_states.entry(state).or_insert(0) += 1;
    }
    parsed.positions = book
        .get("positions")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .filter_map(Value::as_object)
        .filter(|entry| {
            entry
                .get("symbol")
                .and_then(Value::as_str)
                .is_some_and(|symbol| !symbol.is_empty())
        })
        .count();
    Ok(parsed)
}

/// One US candidate file (`candidate.v1`), reduced to the scan head and the
/// row columns the candidate model shows.
#[derive(Clone, Debug, PartialEq)]
pub struct UsCandidates {
    /// `schema_version`.
    pub schema_version: Option<String>,
    /// `market`.
    pub market: Option<String>,
    /// `trading_date` — the session the candidates are for.
    pub trading_date: Option<String>,
    /// `observed_trading_date` — the day the scan ran.
    pub observed_trading_date: Option<String>,
    /// `scan_mode`.
    pub scan_mode: Option<String>,
    /// `created_at_utc`.
    pub created_at_utc: Option<String>,
    /// `expires_at`.
    pub expires_at: Option<String>,
    /// The scan funnel: `Ok(None)` for a file without `scan_run_evidence` (an
    /// old file); `Err` when the file's `data_quality`, its evidence or the
    /// evidence's run id against `provenance.run_id` fails
    /// `parse_candidate_file` — the funnel is then not shown (plan/UI.md §15
    /// review; Python refuses the whole file for these).
    pub funnel: Result<Option<Funnel>, String>,
    /// `data_quality.status`.
    pub data_quality_status: Option<Value>,
    /// Dict candidates, reduced to [`US_CANDIDATE_KEYS`], in file order.
    pub rows: Vec<Map<String, Value>>,
    /// `scan_run_evidence` as written (`ui.discover.v1` shows its run id,
    /// times and rejects only when `funnel` is `Ok(Some(_))`).
    pub scan_run_evidence: Option<Value>,
}

/// The four counts of a scan-run evidence block that passed its checks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Funnel {
    /// `universe_count`.
    pub universe_count: u64,
    /// `filtered_count`.
    pub filtered_count: u64,
    /// `scout_count`.
    pub scout_count: u64,
    /// `candidate_count`.
    pub candidate_count: u64,
}

/// The US candidate columns kept (`ui.candidate_row.v1` reads the first
/// four; `ui.discover.v1` — plan/UI.md §17 — the rest).
pub const US_CANDIDATE_KEYS: &[&str] = &[
    "rank",
    "symbol",
    "context_score",
    "candidate_grade",
    "intraday_potential_score",
    "swing_context_score",
    "candidate_types",
    "allowed_playbooks",
    "activation_required",
    "risk_flags",
    "key_levels",
    "sector",
    "capture_price",
    "market_cap_usd",
    "playbook_score",
    "score_breakdown",
    "candidate_evidence",
];

fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `candidate_schema._FORBIDDEN_FIELDS`.
const FORBIDDEN_FIELDS: [&str; 8] = [
    "action",
    "buy",
    "buy_signal",
    "entry_signal",
    "order_side",
    "order_type",
    "sell",
    "trade_eligible",
];
/// `candidate_schema.SCHEMA_VERSION`.
const CANDIDATE_SCHEMA: &str = "candidate.v1";
/// `candidate_schema.MARKETS`, sorted as the error text prints it.
const MARKETS: [&str; 3] = ["CRYPTO", "KR", "US"];
/// `candidate_schema.SCAN_MODES`, sorted.
const SCAN_MODES: [&str; 3] = ["CLOSE", "INTRADAY", "PREMARKET"];
/// `candidate_schema.DATA_STATUSES`, sorted.
const DATA_STATUSES: [&str; 4] = ["CORRUPT", "OK", "STALE", "WARN"];
/// `instrument_evidence._MARKETS`.
const EVIDENCE_MARKETS: [&str; 3] = ["KR", "US", "CRYPTO"];
/// `instrument_evidence.SCAN_RUN_SCHEMA_VERSION`.
const SCAN_RUN_SCHEMA: &str = "scan_run_evidence.v1";

/// `_req_str(raw, key)`.
fn required_text<'a>(doc: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    doc.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("root.{key} must be non-empty string"))
}

/// `_req_enum(raw, key, allowed)`.
fn required_enum<'a>(
    doc: &'a Map<String, Value>,
    key: &str,
    allowed: &[&str],
) -> Result<&'a str, String> {
    let value = required_text(doc, key)?;
    if allowed.contains(&value) {
        return Ok(value);
    }
    let listed: Vec<String> = allowed.iter().map(|item| py_str_repr(item)).collect();
    Err(format!(
        "root.{key} must be one of [{}], got {}",
        listed.join(", "),
        py_str_repr(value)
    ))
}

/// `_validate_date`: `strptime("%Y-%m-%d")` and a zero-padded round trip.
fn validate_date(value: &str) -> Result<(), String> {
    let padded = value.len() == 10
        && value.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    match chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        Ok(_) if padded => Ok(()),
        Ok(_) => Err(format!(
            "trading_date must be zero-padded YYYY-MM-DD, got {}",
            py_str_repr(value)
        )),
        Err(_) => Err(format!(
            "trading_date must be YYYY-MM-DD, got {}",
            py_str_repr(value)
        )),
    }
}

/// The file-level rules of `parse_candidate_file`, in its order.
fn validate_file(doc: &Map<String, Value>) -> Result<(), String> {
    let found: Vec<&str> = FORBIDDEN_FIELDS
        .into_iter()
        .filter(|field| doc.contains_key(*field))
        .collect();
    if !found.is_empty() {
        let listed: Vec<String> = found.iter().map(|field| py_str_repr(field)).collect();
        return Err(format!(
            "root: forbidden fields detected (action/buy/sell type): [{}]",
            listed.join(", ")
        ));
    }
    let schema = required_text(doc, "schema_version")?;
    if schema != CANDIDATE_SCHEMA {
        return Err(format!(
            "schema_version must be {}, got {}",
            py_str_repr(CANDIDATE_SCHEMA),
            py_str_repr(schema)
        ));
    }
    validate_date(required_text(doc, "trading_date")?)?;
    required_enum(doc, "market", &MARKETS)?;
    required_enum(doc, "scan_mode", &SCAN_MODES)?;
    for key in ["created_at_utc", "expires_at"] {
        if fromisoformat_utc(required_text(doc, key)?).is_none() {
            return Err(format!("{key} must be ISO-8601 datetime"));
        }
    }
    if !doc.get("data_quality").is_some_and(Value::is_object) {
        return Err("data_quality must be an object".to_string());
    }
    if !doc.get("candidates").is_some_and(Value::is_array) {
        return Err("candidates must be a list".to_string());
    }
    if doc
        .get("scan_profile")
        .is_some_and(|profile| !profile.is_null() && !profile.is_string())
    {
        return Err("scan_profile must be a string when present".to_string());
    }
    Ok(())
}

/// `_parse_data_quality`: `status` in the vocabulary, a `provider`, a
/// `stale_symbols` list when present (the messages use `_req_*`'s `root.`).
fn check_data_quality(doc: &Map<String, Value>) -> Result<(), String> {
    let Some(Value::Object(quality)) = doc.get("data_quality") else {
        return Err("data_quality must be an object".to_string());
    };
    required_enum(quality, "status", &DATA_STATUSES)?;
    required_text(quality, "provider")?;
    if quality
        .get("stale_symbols")
        .is_some_and(|stale| !stale.is_array())
    {
        return Err("data_quality.stale_symbols must be a list".to_string());
    }
    Ok(())
}

/// `_parse_provenance(...).run_id`: the provenance block is lenient — one
/// without a string `run_id` and `generator` is no provenance.
fn provenance_run_id(doc: &Map<String, Value>) -> Option<&str> {
    let provenance = doc.get("provenance")?.as_object()?;
    provenance.get("generator")?.as_str()?;
    provenance.get("run_id")?.as_str()
}

/// `ScanRunEvidence.__post_init__`'s checks on the block itself, in its
/// order, with its messages. The `providers`/`rejects` records are not
/// re-checked.
fn check_evidence(raw: &Value) -> Result<Funnel, String> {
    let Value::Object(evidence) = raw else {
        return Err("scan run evidence must be an object".to_string());
    };
    let text = |key: &str| match evidence.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.as_str()),
        _ => Err(format!("{key} must be a non-empty string")),
    };
    let aware = |key: &str| -> Result<i64, String> {
        match fromisoformat_utc(text(key)?) {
            None => Err(format!("{key} must be an ISO-8601 datetime")),
            Some((_, false)) => Err(format!("{key} must include a timezone")),
            Some((instant, true)) => Ok(instant),
        }
    };
    let count = |key: &str| {
        evidence
            .get(key)
            .filter(|value| !value.is_boolean())
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("{key} must be a non-negative integer"))
    };
    text("scan_run_id")?;
    let market = evidence.get("market");
    if !market
        .and_then(Value::as_str)
        .is_some_and(|market| EVIDENCE_MARKETS.contains(&market))
    {
        return Err(format!(
            "unsupported market: {}",
            market.map_or_else(|| "None".to_string(), py_repr)
        ));
    }
    text("scan_profile")?;
    let pit = aware("pit_cutoff")?;
    let started = aware("started_at")?;
    let completed = aware("completed_at")?;
    text("generator_revision")?;
    if completed < started {
        return Err("completed_at cannot precede started_at".to_string());
    }
    if pit > completed {
        return Err("pit_cutoff cannot be later than completed_at".to_string());
    }
    let funnel = Funnel {
        universe_count: count("universe_count")?,
        filtered_count: count("filtered_count")?,
        scout_count: count("scout_count")?,
        candidate_count: count("candidate_count")?,
    };
    if funnel.universe_count < funnel.filtered_count || funnel.filtered_count < funnel.scout_count {
        return Err("funnel counts must satisfy universe >= filtered >= scout; candidate_count is independent because seed candidates can be additive".to_string());
    }
    if evidence.get("schema_version").and_then(Value::as_str) != Some(SCAN_RUN_SCHEMA) {
        return Err(format!(
            "schema_version must be {}",
            py_str_repr(SCAN_RUN_SCHEMA)
        ));
    }
    Ok(funnel)
}

/// The funnel of a file whose file-level rules passed: `parse_candidate_file`'s
/// `data_quality`, `scan_run_evidence` and run-id checks.
fn funnel_of(doc: &Map<String, Value>) -> Result<Option<Funnel>, String> {
    let refused = |message: String| py_clip(&format!("US 후보 파일 계약 위반: {message}"), 300);
    check_data_quality(doc).map_err(refused)?;
    let evidence = match doc.get("scan_run_evidence") {
        None | Some(Value::Null) => return Ok(None),
        Some(evidence) => evidence,
    };
    let funnel = check_evidence(evidence)
        .map_err(|message| refused(format!("scan_run_evidence invalid: {message}")))?;
    if evidence.get("scan_run_id").and_then(Value::as_str) != provenance_run_id(doc) {
        return Err(refused(
            "scan_run_evidence.scan_run_id must match provenance.run_id".to_string(),
        ));
    }
    Ok(Some(funnel))
}

/// Parses one US candidate file with `UsObserveReader.state`'s refusals: not
/// JSON (`US 후보 파일 손상`), not an object, a file-contract violation
/// (`US 후보 파일 계약 위반: …`) and another market. The checks behind the
/// funnel (`funnel_of`) withhold the funnel only.
pub fn parse_us_candidates(bytes: &[u8]) -> Result<UsCandidates, String> {
    let document: Value = serde_json::from_slice(bytes)
        .map_err(|error| py_clip(&format!("US 후보 파일 손상: {error}"), 300))?;
    let Value::Object(doc) = document else {
        return Err("US 후보 파일이 JSON 객체가 아님.".to_string());
    };
    validate_file(&doc)
        .map_err(|message| py_clip(&format!("US 후보 파일 계약 위반: {message}"), 300))?;
    if let Some(market) = doc
        .get("market")
        .filter(|market| market.as_str() != Some("US"))
    {
        return Err(format!(
            "US 후보 파일 market 계약 위반: {}",
            py_repr(market)
        ));
    }
    let rows = doc
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|row| {
            US_CANDIDATE_KEYS
                .iter()
                .filter_map(|key| row.get(*key).map(|value| (key.to_string(), value.clone())))
                .collect()
        })
        .collect();
    Ok(UsCandidates {
        schema_version: text(&doc, "schema_version"),
        market: text(&doc, "market"),
        trading_date: text(&doc, "trading_date"),
        observed_trading_date: text(&doc, "observed_trading_date")
            .filter(|date| !date.trim().is_empty()),
        scan_mode: text(&doc, "scan_mode"),
        created_at_utc: text(&doc, "created_at_utc"),
        expires_at: text(&doc, "expires_at"),
        funnel: funnel_of(&doc),
        data_quality_status: doc
            .get("data_quality")
            .and_then(Value::as_object)
            .and_then(|quality| quality.get("status").cloned()),
        scan_run_evidence: doc.get("scan_run_evidence").cloned(),
        rows,
    })
}

/// The newest `US_*.json` file (modification time, then name) as a
/// repository-relative path; `Ok(None)` when there is none.
pub fn latest_candidate_file(root: &Path) -> Result<Option<String>, String> {
    let entries = match std::fs::read_dir(root.join(US_CANDIDATES_DIR)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("US 후보 디렉토리 접근 실패: {error}")),
    };
    let mut best: Option<(Option<std::time::SystemTime>, String)> = None;
    for entry in entries {
        let entry = entry.map_err(|error| format!("US 후보 디렉토리 접근 실패: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("US_") && name.ends_with(".json")) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let candidate = (metadata.modified().ok(), name);
        if best.as_ref().is_none_or(|current| candidate > *current) {
            best = Some(candidate);
        }
    }
    Ok(best.map(|(_, name)| format!("{US_CANDIDATES_DIR}/{name}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_book_counts_follow_the_readers() {
        let book = json!({
            "schema_version": "us_shadow_book.v2",
            "pending": [{"band_state": "ARMED"}, {"band_state": null}, "junk", {"band_state": "ARMED"}],
            "positions": {"AAPL": {"symbol": "AAPL"}, "X": {"symbol": ""}, "Y": "junk", "Z": {"qty": 1}}
        });
        let parsed = parse_us_book(book.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.pending, 3);
        assert_eq!(
            parsed.band_states,
            BTreeMap::from([("ARMED".into(), 2), ("UNKNOWN".into(), 1)])
        );
        assert_eq!(parsed.positions, 1);
        assert!(parse_us_book(b"[1]").is_err());
        assert!(parse_us_book(b"{").is_err());
        // A list of positions is not the reader's dict schema: no open rows.
        let listed = parse_us_book(br#"{"positions": [{"symbol": "A"}]}"#).unwrap();
        assert_eq!((listed.pending, listed.positions), (0, 0));
    }

    fn candidate_file() -> Value {
        json!({
            "schema_version": "candidate.v1", "market": "US", "trading_date": "2026-09-22",
            "observed_trading_date": "2026-09-22", "scan_mode": "PREMARKET",
            "created_at_utc": "2026-09-22T12:30:00+00:00", "expires_at": "2026-09-22T20:00:00+00:00",
            "data_quality": {"status": "WARN"},
            "candidates": [{"symbol": "WBD", "rank": 1, "context_score": 93.1, "sector": "x"}, 7,
                           {"symbol": "ABC", "rank": 2}]
        })
    }

    #[test]
    fn candidate_rows_keep_their_order_and_columns() {
        let parsed = parse_us_candidates(candidate_file().to_string().as_bytes()).unwrap();
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(
            Value::Object(parsed.rows[0].clone()),
            json!({"rank": 1, "symbol": "WBD", "context_score": 93.1, "sector": "x"})
        );
        assert_eq!(parsed.data_quality_status, Some(json!("WARN")));
        assert_eq!(
            parse_us_candidates(b"[]").unwrap_err(),
            "US 후보 파일이 JSON 객체가 아님."
        );
    }

    #[test]
    fn file_contract_violations_use_the_python_messages() {
        let refused = |edit: &dyn Fn(&mut Map<String, Value>)| {
            let mut file = candidate_file();
            edit(file.as_object_mut().unwrap());
            parse_us_candidates(file.to_string().as_bytes()).unwrap_err()
        };
        assert_eq!(
            refused(&|f| {
                f.insert("sell".into(), json!(1));
                f.insert("action".into(), json!(1));
            }),
            "US 후보 파일 계약 위반: root: forbidden fields detected (action/buy/sell type): ['action', 'sell']"
        );
        assert_eq!(
            refused(&|f| {
                f.insert("trading_date".into(), json!("2026-9-22"));
            }),
            "US 후보 파일 계약 위반: trading_date must be zero-padded YYYY-MM-DD, got '2026-9-22'"
        );
        assert_eq!(
            refused(&|f| {
                f.insert("scan_mode".into(), json!("NIGHT"));
            }),
            "US 후보 파일 계약 위반: root.scan_mode must be one of ['CLOSE', 'INTRADAY', 'PREMARKET'], got 'NIGHT'"
        );
        assert_eq!(
            refused(&|f| {
                f.remove("expires_at");
            }),
            "US 후보 파일 계약 위반: root.expires_at must be non-empty string"
        );
        assert_eq!(
            refused(&|f| {
                f.insert("market".into(), json!("KR"));
            }),
            "US 후보 파일 market 계약 위반: 'KR'"
        );
    }

    fn with_evidence() -> Value {
        let mut file = candidate_file();
        file["data_quality"] =
            json!({"status": "WARN", "provider": "yfinance", "stale_symbols": []});
        file["provenance"] = json!({"run_id": "run-1", "generator": "us_scan"});
        file["scan_run_evidence"] = json!({
            "schema_version": "scan_run_evidence.v1", "scan_run_id": "run-1", "market": "US",
            "scan_profile": "us_scan_v1", "pit_cutoff": "2026-09-22T20:01:25+00:00",
            "started_at": "2026-09-22T20:01:25+00:00", "completed_at": "2026-09-22T20:02:00Z",
            "generator_revision": "git:x", "universe_count": 6177, "filtered_count": 2505,
            "scout_count": 800, "candidate_count": 25, "providers": [], "rejects": []
        });
        file
    }

    /// Review S3: the funnel is shown only when `data_quality`, the evidence
    /// and its run id pass `parse_candidate_file`; the rows stay.
    #[test]
    fn the_funnel_needs_data_quality_evidence_and_a_matching_run_id() {
        let parsed = parse_us_candidates(with_evidence().to_string().as_bytes()).unwrap();
        assert_eq!(
            parsed.funnel,
            Ok(Some(Funnel {
                universe_count: 6177,
                filtered_count: 2505,
                scout_count: 800,
                candidate_count: 25
            }))
        );
        let withheld = |edit: &dyn Fn(&mut Value)| {
            let mut file = with_evidence();
            edit(&mut file);
            let parsed = parse_us_candidates(file.to_string().as_bytes()).unwrap();
            assert_eq!(parsed.rows.len(), 2, "the rows stay");
            parsed.funnel.unwrap_err()
        };
        assert_eq!(
            withheld(&|f| f["provenance"]["run_id"] = json!("run-2")),
            "US 후보 파일 계약 위반: scan_run_evidence.scan_run_id must match provenance.run_id"
        );
        assert_eq!(
            withheld(&|f| {
                f.as_object_mut().unwrap().remove("provenance");
            }),
            "US 후보 파일 계약 위반: scan_run_evidence.scan_run_id must match provenance.run_id"
        );
        assert_eq!(
            withheld(&|f| f["data_quality"]["status"] = json!("GOOD")),
            "US 후보 파일 계약 위반: root.status must be one of ['CORRUPT', 'OK', 'STALE', 'WARN'], got 'GOOD'"
        );
        assert_eq!(
            withheld(&|f| {
                f["data_quality"]
                    .as_object_mut()
                    .unwrap()
                    .remove("provider");
            }),
            "US 후보 파일 계약 위반: root.provider must be non-empty string"
        );
        assert_eq!(
            withheld(&|f| f["scan_run_evidence"]["scout_count"] = json!(3000)),
            "US 후보 파일 계약 위반: scan_run_evidence invalid: funnel counts must satisfy universe >= filtered >= scout; candidate_count is independent because seed candidates can be additive"
        );
        assert_eq!(
            withheld(&|f| f["scan_run_evidence"]["completed_at"] = json!("2026-09-22T20:02:00")),
            "US 후보 파일 계약 위반: scan_run_evidence invalid: completed_at must include a timezone"
        );
        assert_eq!(
            withheld(&|f| f["scan_run_evidence"]["universe_count"] = json!(-1)),
            "US 후보 파일 계약 위반: scan_run_evidence invalid: universe_count must be a non-negative integer"
        );
        // No evidence at all: an old file, no funnel and no refusal.
        let mut old = with_evidence();
        old.as_object_mut().unwrap().remove("scan_run_evidence");
        let parsed = parse_us_candidates(old.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.funnel, Ok(None));
    }
}
