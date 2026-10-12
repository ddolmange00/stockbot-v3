//! Where each demanded instrument of the window landed — the collector's health row per HOT
//! target (lead 46 2026-10-13: a candidate waiting for its data says where it waits, and the
//! desk reads it from the health snapshot).
//!
//! | field | meaning |
//! |---|---|
//! | `tier` | `WS` — the socket carries it (granted by the allocator) · `REST` — the REST tape polls its minutes (every demand the socket does not carry, when the tape runs) · `UNFED` — neither: no tape, or no wire identity |
//! | `ws_rank` | its place among the allocator's grants (1 = first), `None` off the socket |
//! | `tape_order` | its place in the tape's poll order (1 = first), `None` off the tape |
//! | `waiting` | why it is not on the socket: the allocator's rejection (`LIMIT_EXCEEDED`, `LIMIT_RESERVED_FOR_TRADING`, `COOLDOWN`), `UNSUPPORTED: <reason>`, or `NOT_GRANTED` (wanted, under the limit's order cut) |
//!
//! One row per demanded instrument, its strongest claim first (`claim`, the allocator's rank
//! order), rows in that order.

use std::collections::BTreeMap;

use serde::Serialize;
use stock_feed::alloc::Demand;

use crate::hot::HotUpdate;
use crate::tape::TapeTarget;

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
            }
        })
        .collect()
}
