//! The US shadow book outside the export that plan/UI.md §15 reads.
//!
//! * `data/us/state/us_shadow_book.json` — waiting legs (`pending`) and open
//!   positions, counted the way `UsEntryDenyReader._book` (pending legs are
//!   the dict rows) and `UsShadowPerfReader._open_rows` (positions are the
//!   dict entries with a non-empty string `symbol`) count them.
//!
//! The latest US candidate file (`data/us/observe/candidates/US_*.json`) was
//! read here until STR-25 S4 (2026-10-03) retired its producer, the legacy US
//! display scan: the desk's US discovery is the Rust runner's own.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::py::{py_str, truthy};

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
}
