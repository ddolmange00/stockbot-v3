//! Today's trade-event partition of the shadow ledgers (plan/UI.md §15
//! `ui.automation.v1.today_fill_count`).
//!
//! The runner appends `trade_events-<KST date>.jsonl` under
//! `data/ledger/counterfactual` (KR) and `data/us/ledger/counterfactual` (US);
//! the file name's date is the KST partition key (`AutoDeskReader._last_event`).
//! A line is a fill when its `event_type` is `FILL` or `PARTIAL_FILL` — the
//! rows `AutoDeskReader._trade_event` classifies as `FILL`. Lines that are
//! blank are skipped and lines that do not parse to an object are counted as
//! malformed (`_iter_jsonl`), never as fills.

use std::path::Path;

use serde::Deserialize;

/// What one partition says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeEvents {
    /// Parsed object lines.
    pub rows: usize,
    /// `FILL` and `PARTIAL_FILL` rows.
    pub fills: usize,
    /// Lines that are not a JSON object.
    pub malformed: usize,
}

/// The one field a fill count needs.
#[derive(Deserialize)]
struct EventType {
    event_type: Option<serde_json::Value>,
}

/// Counts the fills of one partition (`_iter_jsonl`: `splitlines()`, blank
/// lines skipped). Invalid UTF-8 is an error (Python's `read_text` raises).
pub fn parse_trade_events(bytes: &[u8]) -> Result<TradeEvents, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| format!("UTF-8 디코딩 실패: {error}"))?;
    let mut events = TradeEvents::default();
    for line in super::py::py_splitlines(text) {
        if super::py::py_strip(line).is_empty() {
            continue;
        }
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(serde_json::Value::Object(row)) => {
                events.rows += 1;
                let kind = EventType::deserialize(serde_json::Value::Object(row))
                    .ok()
                    .and_then(|row| row.event_type)
                    .and_then(|value| value.as_str().map(str::to_string));
                if matches!(kind.as_deref(), Some("FILL" | "PARTIAL_FILL")) {
                    events.fills += 1;
                }
            }
            _ => events.malformed += 1,
        }
    }
    Ok(events)
}

/// `<dir>/trade_events-<date>.jsonl` (`dated_log_filename("trade_events", date)`).
pub fn partition_rel(dir: &str, date: &str) -> String {
    format!("{dir}/trade_events-{date}.jsonl")
}

/// The date of the newest `trade_events-<date>.jsonl` partition in `dir`:
/// `Ok(None)` when there is none (or no ledger directory yet), `Err` when the
/// directory cannot be listed — unknown is not "none".
pub fn latest_partition_date(root: &Path, dir: &str) -> Result<Option<String>, String> {
    let entries = match std::fs::read_dir(root.join(dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{dir} 목록 실패: {error}")),
    };
    let mut newest: Option<String> = None;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{dir} 목록 실패: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(date) = name
            .strip_prefix("trade_events-")
            .and_then(|rest| rest.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if is_iso_date(date) && newest.as_deref().is_none_or(|known| date > known) {
            newest = Some(date.to_string());
        }
    }
    Ok(newest)
}

fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_are_fill_and_partial_fill_rows_only() {
        let text = concat!(
            "{\"event_type\": \"FILL\", \"payload\": {\"qty\": 1}}\n",
            "{\"event_type\": \"PARTIAL_FILL\"}\n",
            "\n",
            "{\"event_type\": \"MANAGE_DECISION\"}\n",
            "{\"event_type\": \"TRADE_CLOSED\"}\n",
            "{broken\n",
            "[1, 2]\n",
            "{\"event_type\": 7}\n",
        );
        assert_eq!(
            parse_trade_events(text.as_bytes()).unwrap(),
            TradeEvents {
                rows: 5,
                fills: 2,
                malformed: 2
            }
        );
        assert!(parse_trade_events(&[0xff, b'\n']).is_err());
        assert_eq!(
            partition_rel("data/ledger/counterfactual", "2026-09-24"),
            "data/ledger/counterfactual/trade_events-2026-09-24.jsonl"
        );
    }

    #[test]
    fn the_newest_partition_is_named_and_a_listing_failure_is_not_none() {
        let root = std::env::temp_dir().join(format!("ledger-list-{}", std::process::id()));
        let dir = root.join("ledger");
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "trade_events-2026-09-21.jsonl",
            "trade_events-2026-09-23.jsonl",
            "trade_events-2026-9-30.jsonl",
            "band_events-2026-09-29.jsonl",
        ] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(
            latest_partition_date(&root, "ledger"),
            Ok(Some("2026-09-23".to_string()))
        );
        assert_eq!(latest_partition_date(&root, "absent"), Ok(None));
        // A file where the directory should be cannot be listed.
        std::fs::write(root.join("not_a_dir"), "").unwrap();
        assert!(latest_partition_date(&root, "not_a_dir").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
