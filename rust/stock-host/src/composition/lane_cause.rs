//! Why a name has no current minute lane (SB-47 part 2, lead 46 2026-10-13 decision (ii);
//! 정민님 "모르는 값이 없게 — 없으면 원인을 정확히"; KR and the tape's slot and age since HOT
//! proximity A-1 7, lead 46 2026-10-13).
//!
//! A name whose `M1` is not current has its price conditions `MISSING` and the scan records
//! `DATA_NOT_READY` ("undecidable inputs: …"). Where the market's lanes take the REST minute
//! tape (`LaneCauseSources::tape_markets`: KR, and US since lead 6e 2026-10-14 decision 3)
//! the tape has not reached it or saw no trade; where they roll from the socket's prints
//! (SB-47, the US before that) the socket does not carry it. This module names why, from two
//! facts the collector publishes, and the runner appends it to that row's condition as
//! `lane_cause <placement> <coverage>`:
//!
//! | part | source | reads as |
//! |---|---|---|
//! | placement | `<state>/health/stock-stream.json` — the collector's snapshot, its `hot_placement` (`stock_stream::placement`) and `hot.limit`, as of the supervisor's `last_snapshot_ns` | `WS_SLOT_FULL:<limit> demand_rank=<i>/<n> claim=<reason> tier=<REST\|UNFED> tape_order=<n\|-> tape_slot=<HEAD\|TAIL k/n\|TAIL_WAIT k/n\|BACKFILL…\|-> tape_age_ms=<n\|-> waiting=<why>` — the socket's slots went to stronger claims; `WS_NOT_GRANTED:<why> …` — refused for another reason (cooldown, unsupported); `WS_PLACED rank=<n>` — on the socket (the coverage part says what the feed did); `NOT_DEMANDED` — the runner's demand did not name it; `PLACEMENT_*` — the snapshot cannot say (no file, no snapshot, one taken after the decision, unreadable) |
//! | coverage | a tape market: the REST tape's own minutes in the placement row (`tape_age_ms`, `tape_seen_age_ms` — the collector keeps no per-second coverage of the tape); a prints market: `stream_coverage` (2a, `stock_stream::coverage`) for the decision's US market day and the second before the decision | tape: `NO_TRADE:seen_ms=<n>` (the tape saw the minutes since its last bar and nothing traded) · `TAPE_STALE:seen_ms=<n>` (it has not seen a minute for over [`TAPE_STALE_MS`]) · `COLLECT_TAPE_BACKFILLING_AFTER_GAP{received_through=<ns>[,paged_to=<ns>]}` (a live lane away past the page cap pages back to the open before it writes again: received from the open through that end only — not a quiet market) · `COLLECT_TAPE_BACKFILLING{paged_to=<ns>}` (a first contact paging back to the open, nothing written yet) · `TAPE_NOT_REACHED` (no minute seen) · prints: `NO_TRADE` · `NOT_WS_SUBSCRIBED[:last_to=<ns>]` · `FEED_MISSING:short_ms=<n>` · `PRE_SB47_SESSION:<yyyymmdd>` · `COVERAGE_WRITER_FAILED:<yyyymmdd>` · `COVERAGE_PARTITION_ABSENT:<yyyymmdd>` · `COVERAGE_UNREADABLE:<why>` |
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
pub const LANE_CAUSE_RULE: &str = "lane-cause.2026-10-14.4";

/// A tape lane whose newest seen minute is older than this is stale, not quiet: two minutes
/// past the one-minute poll.
pub const TAPE_STALE_MS: i64 = 120_000;

const SECOND_NS: i64 = 1_000_000_000;

/// Where the runner reads a lane's cause (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneCauseSources {
    /// `<state>/health/stock-stream.json`.
    pub collector_health: PathBuf,
    /// The lake root and bucket count the collector writes `stream_coverage` under; `None`
    /// when the runner reads no collector lake (`runner.quotes = NONE`).
    pub coverage: Option<(PathBuf, u16)>,
    /// The markets whose lanes take the REST minute tape (`bar_lanes.source` `M1`): their
    /// coverage part is the tape's; the others' the socket's `stream_coverage`.
    pub tape_markets: Vec<MarketId>,
}

/// `lane_cause` of `instrument` of `market` at `at_ns` (module doc): the placement part, then
/// the coverage part.
pub fn explain(
    sources: &LaneCauseSources,
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> String {
    let placement = placement_cause(&sources.collector_health, instrument, at_ns);
    match &sources.coverage {
        _ if sources.tape_markets.contains(&market) => format!(
            "{placement} {}",
            tape_cause(&sources.collector_health, instrument)
        ),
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
    let age = row
        .get("tape_age_ms")
        .and_then(serde_json::Value::as_i64)
        .map_or_else(|| "-".to_owned(), |ms| ms.to_string());
    let detail = format!(
        "demand_rank={}/{} claim={} tier={} tape_order={} tape_slot={} tape_age_ms={age} \
         waiting={waiting}",
        index + 1,
        rows.len(),
        text("claim"),
        text("tier"),
        number("tape_order"),
        text("tape_slot"),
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

/// A tape market's coverage part (module doc), from the instrument's placement row.
pub fn tape_cause(path: &Path, instrument: &str) -> String {
    let document: Option<serde_json::Value> = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let row = document.as_ref().and_then(|document| {
        document
            .pointer("/snapshot/hot_placement")?
            .as_array()?
            .iter()
            .find(|row| {
                row.get("instrument").and_then(serde_json::Value::as_str) == Some(instrument)
            })
            .cloned()
    });
    let number = |key: &str| {
        row.as_ref()
            .and_then(|row| row.get(key))
            .and_then(serde_json::Value::as_i64)
    };
    backfill_reading(
        number("tape_received_through_ns"),
        number("tape_paged_back_to_ns"),
    )
    .unwrap_or_else(|| tape_reading(number("tape_age_ms"), number("tape_seen_age_ms")))
}

/// A backfilling lane's reading, ahead of [`tape_reading`]: a lane paging back toward the open
/// writes no minute, so its last bar's age is no quiet market (`stock_stream::tape`, lead 6e
/// 2026-10-14). After a gap (a live lane away past the page cap) it was received from the open
/// through `received_through_ns` only; a first contact has paged back to `paged_back_to_ns`.
/// `None` = not backfilling, or a first contact not reached yet ([`tape_reading`]).
pub fn backfill_reading(
    received_through_ns: Option<i64>,
    paged_back_to_ns: Option<i64>,
) -> Option<String> {
    match (received_through_ns, paged_back_to_ns) {
        (Some(through), Some(paged)) => Some(format!(
            "COLLECT_TAPE_BACKFILLING_AFTER_GAP{{received_through={through},paged_to={paged}}}"
        )),
        (Some(through), None) => Some(format!(
            "COLLECT_TAPE_BACKFILLING_AFTER_GAP{{received_through={through}}}"
        )),
        (None, Some(paged)) => Some(format!("COLLECT_TAPE_BACKFILLING{{paged_to={paged}}}")),
        (None, None) => None,
    }
}

/// [`tape_cause`] of a row's bar age and seen age.
pub fn tape_reading(bar_age_ms: Option<i64>, seen_age_ms: Option<i64>) -> String {
    match seen_age_ms {
        None => "TAPE_NOT_REACHED".to_owned(),
        Some(seen) if seen > TAPE_STALE_MS => format!("TAPE_STALE:seen_ms={seen}"),
        Some(seen) if bar_age_ms.is_none_or(|bar| bar >= seen + 60_000) => {
            format!("NO_TRADE:seen_ms={seen}")
        }
        Some(seen) => format!("TAPE_CURRENT:seen_ms={seen}"),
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
             "ws_rank": null, "tape_order": 7, "tape_slot": "TAIL_WAIT 3/40",
             "tape_age_ms": 241000, "waiting": "LIMIT_EXCEEDED"},
            {"instrument": "005930", "claim": "ENTRY_NEAR_CANDIDATE", "tier": "REST",
             "ws_rank": null, "tape_order": 2, "tape_slot": "HEAD", "tape_age_ms": 31000,
             "waiting": "LIMIT_EXCEEDED"},
        ]);
        let document = health(100, rows);
        assert_eq!(
            placement_of(&document, "XNAS:NVDA", 200),
            "WS_SLOT_FULL:40 demand_rank=2/3 claim=ENTRY_NEAR_CANDIDATE tier=REST tape_order=7 \
             tape_slot=TAIL_WAIT 3/40 tape_age_ms=241000 waiting=LIMIT_EXCEEDED"
        );
        // A tape market (KR, US since decision 3): the coverage part reads the tape's own
        // minutes; a prints market without a collector lake says it read none.
        let sources = LaneCauseSources {
            collector_health: PathBuf::from("does-not-exist.json"),
            coverage: None,
            tape_markets: vec![MarketId::Kr, MarketId::Us],
        };
        assert_eq!(
            explain(&sources, MarketId::Kr, "005930", 200),
            "PLACEMENT_NO_FILE TAPE_NOT_REACHED"
        );
        assert_eq!(
            explain(&sources, MarketId::Us, "XNAS:NVDA", 200),
            "PLACEMENT_NO_FILE TAPE_NOT_REACHED"
        );
        let prints = LaneCauseSources {
            tape_markets: vec![MarketId::Kr],
            ..sources
        };
        assert_eq!(
            explain(&prints, MarketId::Us, "XNAS:NVDA", 200),
            "PLACEMENT_NO_FILE COVERAGE_NOT_READ"
        );
        assert_eq!(
            tape_reading(Some(400_000), Some(30_000)),
            "NO_TRADE:seen_ms=30000"
        );
        assert_eq!(tape_reading(None, Some(30_000)), "NO_TRADE:seen_ms=30000");
        assert_eq!(
            tape_reading(Some(400_000), Some(300_000)),
            "TAPE_STALE:seen_ms=300000"
        );
        assert_eq!(
            tape_reading(Some(31_000), Some(30_000)),
            "TAPE_CURRENT:seen_ms=30000"
        );
        assert_eq!(tape_reading(None, None), "TAPE_NOT_REACHED");
        // A lane paging back is no quiet market: after a gap it says how far it was received
        // from the open, a first contact how far it has paged; each reads back from the registry.
        let collect = stock_reasons::Owner::from_id("collect").expect("the collect owner");
        for (through, paged, text) in [
            (
                Some(1_000),
                Some(500),
                "COLLECT_TAPE_BACKFILLING_AFTER_GAP{received_through=1000,paged_to=500}",
            ),
            (
                Some(1_000),
                None,
                "COLLECT_TAPE_BACKFILLING_AFTER_GAP{received_through=1000}",
            ),
            (None, Some(500), "COLLECT_TAPE_BACKFILLING{paged_to=500}"),
        ] {
            assert_eq!(backfill_reading(through, paged).as_deref(), Some(text));
            assert!(
                stock_reasons::ReasonRef::parse_text(collect, text).is_some(),
                "{text}"
            );
        }
        assert_eq!(backfill_reading(None, None), None);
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
