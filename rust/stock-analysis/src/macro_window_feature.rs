//! `STRATEGY.md` §9 macro event window as a market-scope feature:
//! `MKT:<M>` · `<m>_mkt_macro_event_window` (QTY 1 = a scheduled official release's
//! window is open, 0 = none is, `MISSING` row = the schedule cannot tell —
//! [`stock_data::macro_window`]).
//!
//! Input = the macro schedule events (`lake/canonical/events/market=GLOBAL/source=
//! macro_releases/period=<YYYY>`, written by `stockbot_io.jobs.ingest_macro_schedule`
//! from the `macro_releases.sqlite3` ledger; `available_at_ns` = the ledger's receipt).
//!
//! A row samples the state at the run instant (`ts_ns` = `available_at_ns` = now): it
//! is an observation for the tape and the desk. The runner should evaluate the state
//! itself at its decision instant over the same events with
//! [`stock_data::macro_window::macro_window`] — a sampled row is late by up to the
//! sampling period at every window edge.

use std::path::Path;

use arrow::array::{Array, Int64Array, StringArray};
use serde_json::Value;
use stock_data::event_windows::MacroReleaseRow;
use stock_data::macro_window::{MAX_LEDGER_AGE_NS, MacroWindow, ScheduleRow, macro_window};
use stock_domain::lake::{market_features_segment, market_scope_id};
use stock_domain::market::MarketId;

use crate::error::{Result, invalid};
use crate::feature_commit::{OwnedFeature, PartitionWrite, commit_features, month_of};
use crate::ingest::read_committed;

/// Source family of the schedule events.
pub const MACRO_SOURCE: &str = "macro_releases";
/// Writer identity.
pub const WRITER_ID: &str = "stock_analysis.macro_window";

/// The feature id of `market`.
pub fn feature_id(market: MarketId) -> String {
    format!(
        "{}_mkt_macro_event_window",
        market.code().to_ascii_lowercase()
    )
}

/// The schedule rows committed for the UTC years `years`.
///
/// # Errors
///
/// An unreadable partition or a payload that is not the schedule's JSON.
pub fn read_schedule(canonical_root: &Path, years: &[i32]) -> Result<Vec<ScheduleRow>> {
    let mut out = Vec::new();
    for year in years {
        let partition = format!("market=GLOBAL/source={MACRO_SOURCE}/period={year:04}");
        let Some((_, batches)) = read_committed(canonical_root, "events", &partition)? else {
            continue;
        };
        for batch in &batches {
            let column = |name: &str| {
                batch
                    .column_by_name(name)
                    .ok_or_else(|| invalid(format!("{partition}: no column {name}")))
            };
            let available = column("available_at_ns")?
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| invalid("available_at_ns is not Int64"))?
                .clone();
            let payloads = column("payload_json")?
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| invalid("payload_json is not Utf8"))?
                .clone();
            for i in 0..batch.num_rows() {
                if available.is_null(i) {
                    continue; // a date-only row states no instant; the writer never makes one
                }
                let payload: Value = serde_json::from_str(payloads.value(i))
                    .map_err(|e| invalid(format!("{partition}: payload: {e}")))?;
                let text = |k: &str| payload[k].as_str().map(str::to_string);
                out.push(ScheduleRow {
                    known_at_ns: available.value(i),
                    row: MacroReleaseRow {
                        kind: text("kind").unwrap_or_default(),
                        country: text("country"),
                        scheduled_at_utc_ns: payload["scheduled_at_utc_ns"].as_i64(),
                        event_id: text("ledger_event_id"),
                    },
                });
            }
        }
    }
    Ok(out)
}

/// The state at `now_ns` and the row that states it.
///
/// # Errors
///
/// The kernel's arithmetic errors.
pub fn state_row(
    market: MarketId,
    schedule: &[ScheduleRow],
    now_ns: i64,
) -> Result<(MacroWindow, OwnedFeature)> {
    let state = macro_window(now_ns, market, schedule, MAX_LEDGER_AGE_NS)
        .map_err(|e| invalid(e.to_string()))?;
    let id = market_scope_id(market);
    let row = match &state {
        MacroWindow::Active { .. } => {
            OwnedFeature::qty(id, now_ns, feature_id(market), 1, now_ns, "HEALTHY")
        }
        MacroWindow::Inactive => {
            OwnedFeature::qty(id, now_ns, feature_id(market), 0, now_ns, "HEALTHY")
        }
        MacroWindow::NotReady { .. } => {
            OwnedFeature::missing(id, now_ns, feature_id(market), "QTY", now_ns)
        }
    };
    Ok((state, row))
}

/// Computes and (unless `dry_run`) commits the row of `market` at `now_ns`.
///
/// # Errors
///
/// An unreadable schedule or a refused commit.
pub fn run(
    market: MarketId,
    canonical_root: &Path,
    features_root: &Path,
    now_ns: i64,
    years: &[i32],
    dry_run: bool,
) -> Result<(MacroWindow, usize, Vec<PartitionWrite>)> {
    let schedule = read_schedule(canonical_root, years)?;
    let (state, row) = state_row(market, &schedule, now_ns)?;
    let lineage = vec![
        format!("rule:{}", stock_data::macro_window::MACRO_WINDOW_RULE),
        format!("input:canonical/events/market=GLOBAL/source={MACRO_SOURCE}"),
    ];
    let writes = commit_features(
        features_root,
        vec![row],
        |r| Ok(market_features_segment(market, &month_of(r.ts_ns)?)),
        WRITER_ID,
        &lineage,
        dry_run,
    )?;
    Ok((state, schedule.len(), writes))
}
