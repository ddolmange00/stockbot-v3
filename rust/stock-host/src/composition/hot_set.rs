//! The runner's HOT demand: which instruments need intraday facts now,
//! published for the collector as `hot_demand.v1`
//! (`stock_stream::hot_demand`).
//!
//! `STRATEGY.md` §9: the KIS minute, book and US tick feeds are HOT data —
//! "후보 대기·보유·주문만, 전 유니버스 금지". The runner is the one place that
//! knows which lots are open, which orders are working and which candidates
//! are waiting, so it states them, in the allocator's own vocabulary
//! (IN-0065), and the collector's allocator decides what fits under the
//! socket's cap:
//!
//! | runner fact | demand | why |
//! |---|---|---|
//! | a lot that is not `CLOSED`, holding shares (or `UNKNOWN_RECOVERY`) | `OPEN_POSITION` | capital at risk |
//! | a lot holding nothing while its entry works | `PENDING_ORDER` | an order waiting for a fill |
//! | a candidate whose entry is `ORDER_PENDING` | `PENDING_ORDER` | the same, before its lot is seen (an `ACTIVE` entry is its lot's claim) |
//! | a candidate `SCENARIO_READY` or `OBSERVING` | `ENTRY_NEAR_CANDIDATE` | its trigger, and before that its scenario, are read off completed intraday bars (`discovery.rs`: the latest `entry.trigger_tf` close) |
//!
//! `DISCOVERED` candidates are not HOT: they move on the next view of any
//! timeframe. Nothing else is — a general candidate is WARM (`STRATEGY.md` §9).
//!
//! # Precedence inside a rank
//!
//! Every candidate entry states its readiness tier (`priority`:
//! `SCENARIO_READY` before `OBSERVING`) and, when both are known, how far the
//! latest completed bar of its package's `entry.trigger_tf` closed from the
//! scenario's frozen trigger (`distance_bp`, absolute basis points of that
//! close). The collector's allocator ranks a rank's claims on the two before
//! their FIFO (`HotDemandEntry::urgency`), with a margin that keeps an
//! incumbent's subscription until a challenger is clearly nearer. An
//! `OBSERVING` candidate has no trigger yet: its distance is absent, never
//! guessed, and it queues behind every observing candidate that has one.
//! Lots state neither: a protective claim already outranks every candidate.
//!
//! # The FIFO inside a rank
//!
//! The allocator breaks ties inside one rank by the instant the claim was
//! raised. A candidate's claim is raised when it started waiting — its
//! `OBSERVING` instant — and it keeps that instant through `SCENARIO_READY`,
//! so its subscription does not move to the back of the queue at the moment
//! it matters most. A lot's claim is raised when this publisher first saw it;
//! protective claims are never cooled or evicted for a weaker one, so their
//! order only matters when the positions alone exceed the cap, which the
//! collector reports as a capacity breach.
//!
//! # Markets
//!
//! A lot knows its account's market. A candidate's market is the runner's
//! (the market of the views its instrument arrived on, or the one market the
//! runner trades); an instrument it cannot place is listed as unplaced rather
//! than guessed into a market.
//!
//! # Writing
//!
//! Built at most once per [`BUILD_INTERVAL_NS`] of the runner's clock, written
//! atomically when the set changed, and rewritten unchanged every
//! [`HOT_DEMAND_REPUBLISH_NS`] so the reader can tell a quiet runner from a
//! dead one. A write that fails is reported and retried; it never stops the
//! runtime.

use std::collections::BTreeMap;
use std::path::PathBuf;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_position::PositionPhase;
use stock_stream::hot_demand::{
    DemandReason, HOT_DEMAND_REPUBLISH_NS, HotDemandDocument, HotDemandEntry, PRIORITY_OBSERVING,
    PRIORITY_SCENARIO_READY, UnplacedDemand,
};

use super::manage::ManageRuntime;
use super::runner::Runner;
use super::scan::ScanRuntime;

/// The runner's clock between two builds of the document.
pub const BUILD_INTERVAL_NS: i64 = 1_000_000_000;

/// The demand at one instant. Pure: the same runner state and the same
/// first-seen memory give the same document.
///
/// `market_of` places a candidate's instrument; `first_seen` is the
/// publisher's memory of when each lot claim was first seen, updated here.
pub fn demand(
    scan: &ScanRuntime,
    manage: &ManageRuntime,
    market_of: &dyn Fn(&str) -> Option<MarketId>,
    at_ns: i64,
    first_seen: &mut BTreeMap<(String, &'static str), i64>,
) -> (Vec<HotDemandEntry>, Vec<UnplacedDemand>) {
    demand_with(scan, manage, market_of, &|_, _| None, at_ns, first_seen)
}

/// Absolute distance from `close` to `trigger` in basis points of `close`,
/// saturated at `u32::MAX`; `None` for a non-positive close.
pub fn distance_bp(close: Price, trigger: Price) -> Option<u32> {
    let scale = close.scale().max(trigger.scale());
    let lift = |price: Price| -> Option<i128> {
        let factor = 10_i128.checked_pow(u32::from(scale - price.scale()))?;
        i128::from(price.raw()).checked_mul(factor)
    };
    let (close, trigger) = (lift(close)?, lift(trigger)?);
    if close <= 0 {
        return None;
    }
    let bp = (trigger - close).abs().checked_mul(10_000)? / close;
    Some(u32::try_from(bp).unwrap_or(u32::MAX))
}

/// [`demand`] with each candidate's precedence (module doc, "Precedence
/// inside a rank"): `trigger_close(instrument, timeframe)` is the close of
/// the latest completed bar of that lane, when the runner holds one.
pub fn demand_with(
    scan: &ScanRuntime,
    manage: &ManageRuntime,
    market_of: &dyn Fn(&str) -> Option<MarketId>,
    trigger_close: &dyn Fn(&str, Timeframe) -> Option<Price>,
    at_ns: i64,
    first_seen: &mut BTreeMap<(String, &'static str), i64>,
) -> (Vec<HotDemandEntry>, Vec<UnplacedDemand>) {
    let triggers: BTreeMap<&str, Timeframe> = scan
        .stepping_packages()
        .map(|(strategy, ir)| (strategy, ir.entry.trigger_tf))
        .collect();
    let mut entries = Vec::new();
    let mut unplaced = Vec::new();
    let mut seen_now: BTreeMap<(String, &'static str), i64> = BTreeMap::new();
    for lot in manage.lots() {
        let state = lot.state();
        if state.phase() == PositionPhase::Closed {
            continue;
        }
        let instrument = state.instrument_id().as_str().to_string();
        // A lot holding nothing is one whose entry is still working; one in
        // recovery holds an unknown quantity and is protected as held.
        let reason = if state.qty().raw() == 0 && state.phase() != PositionPhase::UnknownRecovery {
            DemandReason::PendingOrder
        } else {
            DemandReason::OpenPosition
        };
        let key = (instrument.clone(), reason.code());
        let requested_at_ns = *first_seen.get(&key).unwrap_or(&at_ns);
        seen_now.insert(key, requested_at_ns);
        entries.push(HotDemandEntry {
            market: lot.account().market(),
            instrument_id: instrument,
            reason,
            strategy_id: Some(lot.memory().candidate_id().strategy_id().to_string()),
            requested_at_ns,
            priority: None,
            distance_bp: None,
        });
    }
    *first_seen = seen_now;
    // An instrument with a live lot is claimed by the lot, at least as
    // strongly as any candidate of it could.
    let lots: std::collections::BTreeSet<String> = entries
        .iter()
        .map(|entry| entry.instrument_id.clone())
        .collect();
    for record in scan.candidates().iter() {
        if lots.contains(record.id().instrument_id()) {
            continue;
        }
        let reason = match (record.state(), record.entry()) {
            (CandidateState::Discovered | CandidateState::Closed, _) => continue,
            // Its position is the lot's claim, stated above.
            (_, Some(EntryState::Active)) => continue,
            (_, Some(EntryState::OrderPending)) => DemandReason::PendingOrder,
            (CandidateState::Observing | CandidateState::ScenarioReady, _) => {
                DemandReason::EntryNearCandidate
            }
        };
        let instrument = record.id().instrument_id().to_string();
        let requested_at_ns = match (record.order(), record.observing_at_ns()) {
            (Some(order), _) if reason == DemandReason::PendingOrder => order.at_ns,
            (_, Some(observing)) => observing,
            _ => record.created().decision_at_ns(),
        };
        let (priority, distance) = match (reason, record.state()) {
            (DemandReason::EntryNearCandidate, CandidateState::ScenarioReady) => {
                let distance = record.scenario().and_then(|scenario| {
                    let tf = triggers.get(record.id().strategy_id())?;
                    let close = trigger_close(&instrument, *tf)?;
                    distance_bp(close, scenario.coordinates().entry())
                });
                (Some(PRIORITY_SCENARIO_READY), distance)
            }
            (DemandReason::EntryNearCandidate, _) => (Some(PRIORITY_OBSERVING), None),
            _ => (None, None),
        };
        let Some(market) = market_of(&instrument) else {
            unplaced.push(UnplacedDemand {
                instrument_id: instrument,
                reason,
                why: "the runner has seen no view of it and trades more than one market"
                    .to_string(),
            });
            continue;
        };
        entries.push(HotDemandEntry {
            market,
            instrument_id: instrument,
            reason,
            strategy_id: Some(record.id().strategy_id().to_string()),
            requested_at_ns,
            priority,
            distance_bp: distance,
        });
    }
    (entries, unplaced)
}

/// Writes the runner's demand below the state directory.
pub struct HotSetPublisher {
    state_dir: PathBuf,
    producer: String,
    first_seen: BTreeMap<(String, &'static str), i64>,
    built_at_ns: Option<i64>,
    written: Option<HotDemandDocument>,
    last_error: Option<String>,
}

impl HotSetPublisher {
    /// A publisher for `<state_dir>/hot_demand.v1.json`, naming itself as
    /// `producer` in every document.
    pub fn new(state_dir: impl Into<PathBuf>, producer: impl Into<String>) -> HotSetPublisher {
        HotSetPublisher {
            state_dir: state_dir.into(),
            producer: producer.into(),
            first_seen: BTreeMap::new(),
            built_at_ns: None,
            written: None,
            last_error: None,
        }
    }

    /// Builds the demand from `runner` at `now_ns` and writes it when it
    /// changed or is due for its republication. Returns the reason of a
    /// failed write the first time it is met (for the caller's log), `None`
    /// otherwise.
    pub fn publish(&mut self, runner: &Runner, now_ns: i64) -> Option<String> {
        if self
            .built_at_ns
            .is_some_and(|built| now_ns.saturating_sub(built) < BUILD_INTERVAL_NS)
        {
            return None;
        }
        self.built_at_ns = Some(now_ns);
        let market_of = |instrument: &str| runner.instrument_market(instrument);
        let trigger_close = |instrument: &str, timeframe: Timeframe| {
            runner
                .bars()
                .latest_completed(instrument, timeframe)
                .map(|latest| latest.bar.close())
        };
        let (entries, unplaced) = demand_with(
            runner.scan(),
            runner.manage(),
            &market_of,
            &trigger_close,
            now_ns,
            &mut self.first_seen,
        );
        let document = HotDemandDocument::new(now_ns, self.producer.clone(), entries, unplaced);
        let due = self.written.as_ref().is_none_or(|written| {
            !written.same_set(&document)
                || now_ns.saturating_sub(written.produced_at_ns) >= HOT_DEMAND_REPUBLISH_NS
        });
        if !due {
            return None;
        }
        match document.write(&self.state_dir) {
            Ok(()) => {
                self.written = Some(document);
                self.last_error = None;
                None
            }
            Err(error) => {
                let reason = format!("hot demand not written: {}", error.kind());
                let first = self.last_error.as_deref() != Some(reason.as_str());
                self.last_error = Some(reason.clone());
                first.then_some(reason)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(raw: i64, scale: u8) -> Price {
        Price::new(raw, scale).expect("price")
    }

    /// Absolute basis points of the close, across scales; no answer for a
    /// close that is not positive.
    #[test]
    fn distance_is_absolute_basis_points_of_the_close() {
        assert_eq!(distance_bp(price(10_000, 0), price(10_150, 0)), Some(150));
        assert_eq!(distance_bp(price(10_150, 0), price(10_000, 0)), Some(147));
        assert_eq!(distance_bp(price(1_852_300, 4), price(18_600, 2)), Some(41));
        assert_eq!(distance_bp(price(0, 0), price(1, 0)), None);
    }
}
