//! Why a US name has no socket-fed lane (SB-47 part 2, lead 46 2026-10-13 decision (ii);
//! 정민님 "모르는 값이 없게 — 없으면 원인을 정확히").
//!
//! Since SB-47 a US name's `M1` (and every lane above it) is rolled from the socket's prints:
//! a name the socket does not carry has no `M1`, its price conditions are `MISSING` and the
//! scan records `DATA_NOT_READY` ("undecidable inputs: …"). This module names why, from two
//! facts the collector publishes, and the runner appends it to that row's condition as
//! `lane_cause <placement> <coverage>`:
//!
//! | part | source | reads as |
//! |---|---|---|
//! | placement | `<state>/health/stock-stream.json` — the collector's snapshot, its `hot_placement` (`stock_stream::placement`) and `hot.limit`, as of the supervisor's `last_snapshot_ns` | `WS_SLOT_FULL:<limit> demand_rank=<i>/<n> claim=<reason> tier=<REST\|UNFED> tape_order=<n\|-> waiting=<why>` — the socket's slots went to stronger claims; `WS_NOT_GRANTED:<why> …` — refused for another reason (cooldown, unsupported); `WS_PLACED rank=<n>` — on the socket (the coverage part says what the feed did); `NOT_DEMANDED` — the runner's demand did not name it; `PLACEMENT_*` — the snapshot cannot say (no file, no snapshot, one taken after the decision, unreadable) |
//! | coverage | `stream_coverage` (2a, `stock_stream::coverage`) for the decision's market day and the second before the decision | `NO_TRADE` · `NOT_WS_SUBSCRIBED[:last_to=<ns>]` · `FEED_MISSING:short_ms=<n>` · `PRE_SB47_SESSION:<yyyymmdd>` · `COVERAGE_WRITER_FAILED:<yyyymmdd>` · `COVERAGE_PARTITION_ABSENT:<yyyymmdd>` · `COVERAGE_UNREADABLE:<why>` |
//!
//! PIT: coverage rows are the ones committed at or before the decision (`rows_as_of`); the
//! placement snapshot is the latest one, used only when the supervisor saw it at or before the
//! decision — a replay of a past decision reads `PLACEMENT_AFTER_DECISION`, never a later
//! placement.

use std::path::{Path, PathBuf};

use stock_domain::market::MarketId;
use stock_stream::coverage::{
    EmptySecond, absent_coverage, classify_empty_second, coverage_partition,
    read_committed_coverage, rows_as_of,
};
use stock_stream::hot::TR_OVERSEAS_TRADE;

/// Rule version of this module (bump on any change of a reading or a code).
pub const LANE_CAUSE_RULE: &str = "lane-cause.2026-10-13.1";

const SECOND_NS: i64 = 1_000_000_000;

/// Where the runner reads a lane's cause (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneCauseSources {
    /// `<state>/health/stock-stream.json`.
    pub collector_health: PathBuf,
    /// The lake root and bucket count the collector writes `stream_coverage` under; `None`
    /// when the runner reads no collector lake (`runner.quotes = NONE`).
    pub coverage: Option<(PathBuf, u16)>,
}

/// `lane_cause` of a US `instrument` at `at_ns` (module doc): the placement part, then the
/// coverage part.
pub fn explain(sources: &LaneCauseSources, instrument: &str, at_ns: i64) -> String {
    let placement = placement_cause(&sources.collector_health, instrument, at_ns);
    match &sources.coverage {
        Some((root, buckets)) => {
            format!(
                "{placement} {}",
                coverage_cause(root, *buckets, instrument, at_ns)
            )
        }
        None => format!("{placement} COVERAGE_NOT_READ"),
    }
}

/// The placement part (module doc).
pub fn placement_cause(path: &Path, instrument: &str, at_ns: i64) -> String {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return "PLACEMENT_NO_FILE".to_owned();
        }
        Err(error) => return format!("PLACEMENT_UNREADABLE:{}", error.kind()),
    };
    let document: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(document) => document,
        Err(_) => return "PLACEMENT_UNREADABLE:json".to_owned(),
    };
    placement_of(&document, instrument, at_ns)
}

/// [`placement_cause`] of a parsed `<state>/health/stock-stream.json` document.
pub fn placement_of(document: &serde_json::Value, instrument: &str, at_ns: i64) -> String {
    let Some(seen) = document
        .pointer("/supervisor/last_snapshot_ns")
        .and_then(serde_json::Value::as_i64)
    else {
        return "PLACEMENT_NO_SNAPSHOT".to_owned();
    };
    if seen > at_ns {
        return "PLACEMENT_AFTER_DECISION".to_owned();
    }
    let Some(rows) = document
        .pointer("/snapshot/hot_placement")
        .and_then(serde_json::Value::as_array)
    else {
        return "PLACEMENT_NO_SNAPSHOT".to_owned();
    };
    let Some((index, row)) = rows.iter().enumerate().find(|(_, row)| {
        row.get("instrument").and_then(serde_json::Value::as_str) == Some(instrument)
    }) else {
        return "NOT_DEMANDED".to_owned();
    };
    let text = |key: &str| {
        row.get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("-")
            .to_owned()
    };
    let number = |key: &str| {
        row.get(key)
            .and_then(serde_json::Value::as_u64)
            .map_or_else(|| "-".to_owned(), |n| n.to_string())
    };
    if text("tier") == "WS" {
        return format!("WS_PLACED rank={}", number("ws_rank"));
    }
    let waiting = text("waiting");
    let detail = format!(
        "demand_rank={}/{} claim={} tier={} tape_order={} waiting={waiting}",
        index + 1,
        rows.len(),
        text("claim"),
        text("tier"),
        number("tape_order"),
    );
    // The socket's slots went to stronger claims: the cap, or the order cut under it.
    if matches!(
        waiting.as_str(),
        "LIMIT_EXCEEDED" | "LIMIT_RESERVED_FOR_TRADING" | "NOT_GRANTED"
    ) {
        let limit = document
            .pointer("/snapshot/hot/limit")
            .and_then(serde_json::Value::as_u64)
            .map_or_else(|| "-".to_owned(), |n| n.to_string());
        format!("WS_SLOT_FULL:{limit} {detail}")
    } else {
        format!("WS_NOT_GRANTED:{waiting} {detail}")
    }
}

/// The coverage part (module doc): the second before `at_ns` on the US trade TR.
pub fn coverage_cause(root: &Path, buckets: u16, instrument: &str, at_ns: i64) -> String {
    let tz = stock_data::calendar::market_tz(MarketId::Us);
    let date = stock_data::calendar::local_datetime(at_ns, tz)
        .date_naive()
        .to_string();
    let yyyymmdd = date.replace('-', "");
    match absent_coverage(root, MarketId::Us, &date, instrument, buckets) {
        Ok(Some(absent)) => return format!("{}:{yyyymmdd}", absent.code()),
        Ok(None) => {}
        Err(error) => return format!("COVERAGE_UNREADABLE:{error}"),
    }
    let partition = match coverage_partition(MarketId::Us, &date, instrument, buckets) {
        Ok(partition) => partition,
        Err(error) => return format!("COVERAGE_UNREADABLE:{error}"),
    };
    let rows = match read_committed_coverage(root, &partition) {
        Ok(Some((_, rows))) => rows,
        // Committed a moment ago, gone now: the writer's gc or a race — said, never guessed.
        Ok(None) => return format!("COVERAGE_PARTITION_ABSENT:{yyyymmdd}"),
        Err(error) => return format!("COVERAGE_UNREADABLE:{error}"),
    };
    let usable = rows_as_of(&rows, at_ns);
    let second = (at_ns.div_euclid(SECOND_NS) - 1) * SECOND_NS;
    match classify_empty_second(&usable, instrument, TR_OVERSEAS_TRADE, second) {
        EmptySecond::NoTrade => "NO_TRADE".to_owned(),
        EmptySecond::NotWsSubscribed {
            last_subscribed_to_ns,
        } => match last_subscribed_to_ns {
            Some(to) => format!("NOT_WS_SUBSCRIBED:last_to={to}"),
            None => "NOT_WS_SUBSCRIBED".to_owned(),
        },
        EmptySecond::FeedMissing { short_ns, .. } => {
            format!("FEED_MISSING:short_ms={}", short_ns / 1_000_000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(seen: i64, rows: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "service": "STOCK_STREAM",
            "supervisor": {"last_snapshot_ns": seen},
            "snapshot": {"hot": {"limit": 40}, "hot_placement": rows},
        })
    }

    /// The placement part names the full socket with the name's rank and why it waits, a
    /// name on the socket, a name nobody demanded, and a snapshot from after the decision.
    #[test]
    fn the_placement_says_where_the_name_waits() {
        let rows = serde_json::json!([
            {"instrument": "XNAS:AAPL", "claim": "OPEN_POSITION", "tier": "WS", "ws_rank": 1,
             "tape_order": null, "waiting": null},
            {"instrument": "XNAS:NVDA", "claim": "ENTRY_NEAR_CANDIDATE", "tier": "REST",
             "ws_rank": null, "tape_order": 7, "waiting": "LIMIT_EXCEEDED"},
        ]);
        let document = health(100, rows);
        assert_eq!(
            placement_of(&document, "XNAS:NVDA", 200),
            "WS_SLOT_FULL:40 demand_rank=2/2 claim=ENTRY_NEAR_CANDIDATE tier=REST tape_order=7 \
             waiting=LIMIT_EXCEEDED"
        );
        assert_eq!(
            placement_of(&document, "XNAS:AAPL", 200),
            "WS_PLACED rank=1"
        );
        assert_eq!(placement_of(&document, "XNAS:MSFT", 200), "NOT_DEMANDED");
        assert_eq!(
            placement_of(&document, "XNAS:NVDA", 50),
            "PLACEMENT_AFTER_DECISION"
        );
    }
}
