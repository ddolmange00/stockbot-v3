//! Where each demanded instrument of the window landed — the collector's health row per HOT
//! target (lead 46 2026-10-13: a candidate waiting for its data says where it waits, and the
//! desk reads it from the health snapshot).
//!
//! | field | meaning |
//! |---|---|
//! | `tier` | `WS` — the socket carries it (granted by the allocator) · `REST` — the REST tape polls its minutes (every demand the socket does not carry, when the tape runs) · `UNFED` — neither: no tape, or no wire identity |
//! | `ws_rank` | its place among the allocator's grants (1 = first), `None` off the socket |
//! | `tape_order` | its place in the tape's poll order (1 = first), `None` off the tape |
//! | `waiting` | why it is not on the socket: the allocator's rejection (`LIMIT_EXCEEDED`, `LIMIT_RESERVED_FOR_TRADING`, `COOLDOWN`), `BEYOND_ONE_ATR` (farther than one ATR from its entry line, or its distance unknown: the REST tape's by design, FIX-1021 §2-5), `UNSUPPORTED: <reason>`, or `NOT_GRANTED` (wanted, under the limit's order cut) |
//! | `tape_slot` | its place in the tape's last cycle (`crate::tape::LaneMark`): `HEAD`, `TAIL k/n` (polled in the tail window, k-th stalest of n), `TAIL_WAIT k/n`, `BACKFILL`, `BACKFILL_WAIT`, `EXTENDED`; `None` off the tape |
//! | `tape_age_ms` | how old its newest regular minute bar on the tape is at the snapshot (now − that bar's end); `None` off the tape or before its first bar (HOT proximity A-1 7, lead 46 2026-10-13) |
//! | `tape_seen_age_ms` | how old the newest complete minute the tape has seen is, a no-trade minute included (`LaneMark::last_seen_end_ns`): younger than `tape_age_ms` by a minute or more = it traded nothing since its last bar; a live lane only |
//! | `tape_last_bar_end_ns` · `tape_last_seen_end_ns` | the two instants the ages above are measured from, Unix ns: the collector's change detection renders the snapshot without its clock, so a reader that wants an age now computes it from these |
//! | `tape_paged_back_to_ns` | a backfilling lane's paging position (`LaneMark::paged_back_to_ns`): the earliest minute start its pages reached, Unix ns; it writes no minute until it reaches the open; `None` off the tape, before its first page, or live |
//! | `tape_received_through_ns` | a lane backfilling after a gap — a live lane away past the page cap (`LaneMark::gap_after_ns`): received from the open through this end, Unix ns; no newer minute is written until it is live again, so its last bar's age is no quiet market |
//!
//! One row per demanded instrument, its strongest claim first (`claim`, the allocator's rank
//! order), rows in that order.

use std::collections::BTreeMap;

use serde::Serialize;
use stock_feed::alloc::Demand;

use crate::hot::HotUpdate;
use crate::tape::{TapeTarget, TapeView};

/// One demanded instrument's placement (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Placement {
    /// The instrument.
    pub instrument: String,
    /// Its strongest claim (`DemandReason` code).
    pub claim: &'static str,
    /// `WS`, `REST` or `UNFED`.
    pub tier: &'static str,
    /// Its place among the socket's grants, 1 = first.
    pub ws_rank: Option<usize>,
    /// Its place in the REST tape's poll order, 1 = first.
    pub tape_order: Option<usize>,
    /// Why it is not on the socket; `None` on it.
    pub waiting: Option<String>,
    /// Its slot in the tape's last cycle (module doc).
    pub tape_slot: Option<String>,
    /// The age of its newest tape bar at the snapshot, ms (module doc).
    pub tape_age_ms: Option<i64>,
    /// The age of the newest complete minute the tape has seen, ms (module doc).
    pub tape_seen_age_ms: Option<i64>,
    /// The end of its newest tape bar, Unix ns: `tape_age_ms` without the snapshot's clock, so a
    /// reader ages it against its own (the collector's change detection reads no clock).
    pub tape_last_bar_end_ns: Option<i64>,
    /// The end of the newest complete minute the tape has seen, Unix ns (`tape_seen_age_ms`
    /// without the clock).
    pub tape_last_seen_end_ns: Option<i64>,
    /// A backfilling lane's paging position, Unix ns (module doc).
    pub tape_paged_back_to_ns: Option<i64>,
    /// A lane backfilling after a gap: received from the open through this end, Unix ns
    /// (module doc).
    pub tape_received_through_ns: Option<i64>,
}

/// `placements` with each one's tape slot and age from the tape's last `view`, at `now_ns`
/// (`None` = the clock could not be read: no age is stated).
pub fn with_tape(
    placements: &[Placement],
    view: Option<&TapeView>,
    now_ns: Option<i64>,
) -> Vec<Placement> {
    placements
        .iter()
        .map(|placement| {
            let mark = view.and_then(|view| {
                view.lanes
                    .iter()
                    .find(|mark| mark.instrument == placement.instrument)
            });
            Placement {
                tape_slot: mark.map(|mark| match &mark.tail_rank {
                    Some(rank) => format!("{} {rank}", mark.slot),
                    None => mark.slot.to_owned(),
                }),
                tape_age_ms: mark
                    .and_then(|mark| mark.last_bar_end_ns)
                    .zip(now_ns)
                    .map(|(end, now)| now.saturating_sub(end) / 1_000_000),
                tape_seen_age_ms: mark
                    .and_then(|mark| mark.last_seen_end_ns)
                    .zip(now_ns)
                    .map(|(end, now)| now.saturating_sub(end) / 1_000_000),
                tape_last_bar_end_ns: mark.and_then(|mark| mark.last_bar_end_ns),
                tape_last_seen_end_ns: mark.and_then(|mark| mark.last_seen_end_ns),
                tape_paged_back_to_ns: mark.and_then(|mark| mark.paged_back_to_ns),
                tape_received_through_ns: mark.and_then(|mark| mark.gap_after_ns),
                ..placement.clone()
            }
        })
        .collect()
}

/// The placements of `demands` after `update`, with the tape's targets `tape` (empty without a
/// tape). Module doc.
pub fn placements(demands: &[Demand], update: &HotUpdate, tape: &[TapeTarget]) -> Vec<Placement> {
    let mut strongest: BTreeMap<&str, &Demand> = BTreeMap::new();
    for demand in demands {
        let held = strongest
            .entry(demand.instrument_id.as_str())
            .or_insert(demand);
        if (demand.reason.rank(), demand.urgency, demand.requested_at_ns)
            < (held.reason.rank(), held.urgency, held.requested_at_ns)
        {
            *held = demand;
        }
    }
    let mut order: Vec<(&str, &Demand)> = strongest.into_iter().collect();
    order.sort_by_key(|(instrument, demand)| {
        (
            demand.reason.rank(),
            demand.urgency,
            demand.requested_at_ns,
            *instrument,
        )
    });
    let granted = |instrument: &str| {
        update
            .allocation
            .subscribed
            .iter()
            .position(|subscription| subscription.instrument_id.as_str() == instrument)
    };
    order
        .into_iter()
        .map(|(instrument, demand)| {
            let ws_rank = granted(instrument).map(|at| at + 1);
            let tape_order = tape
                .iter()
                .position(|target| target.instrument_id == instrument)
                .map(|at| at + 1);
            let waiting = if ws_rank.is_some() {
                None
            } else if let Some(rejection) = update
                .allocation
                .rejected
                .iter()
                .find(|rejection| rejection.instrument_id.as_str() == instrument)
            {
                Some(rejection.reason.code().to_owned())
            } else if update
                .allocation
                .rest_only
                .iter()
                .any(|rest| rest.as_str() == instrument)
            {
                Some("BEYOND_ONE_ATR".to_owned())
            } else if let Some(unsupported) = update
                .unsupported
                .iter()
                .find(|unsupported| unsupported.instrument_id.as_str() == instrument)
            {
                Some(format!("UNSUPPORTED: {}", unsupported.reason))
            } else {
                Some("NOT_GRANTED".to_owned())
            };
            Placement {
                instrument: instrument.to_owned(),
                claim: demand.reason.code(),
                tier: match (ws_rank, tape_order) {
                    (Some(_), _) => "WS",
                    (None, Some(_)) => "REST",
                    (None, None) => "UNFED",
                },
                ws_rank,
                tape_order,
                waiting,
                tape_slot: None,
                tape_age_ms: None,
                tape_seen_age_ms: None,
                tape_last_bar_end_ns: None,
                tape_last_seen_end_ns: None,
                tape_paged_back_to_ns: None,
                tape_received_through_ns: None,
            }
        })
        .collect()
}
