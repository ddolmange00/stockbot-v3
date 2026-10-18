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
//! | a `SCENARIO_READY` candidate whose entry is being decided (below) | `PENDING_ENTRY` | the planner sizes its entry only on a book at most `quote_max_age_ns` (30 s) old |
//! | a person's `NEW_ENTRY` or `ADD` the runner has not placed yet (§9-3; audit #4 HIGH-1, 10-15) | `PENDING_ENTRY` (`HUMAN_MANUAL`'s, tier `SCENARIO_READY` at proximity 0) | the commit admits a buy only on the instrument's fresh `MATCHED` broker truth, which execd reconciles for a HOT pair: the order waits for it within its TTL ([`person_entries`]) |
//! | any other `SCENARIO_READY` candidate whose package takes a starter on its pair (`plan.rs` `plans_starter` and `takes_starter`: a setup package's line-cross pair), KR and US, while its freshest close is in that starter's band below `E` (`plan::starter_band_bp`, `swing_ladder::decide_starter_band` — lead 6e D9 2026-10-14 [U]) | `STARTER_ENTRY` | the runner may place its starter at any tick before a trigger, on the price of the socket's prints — a name off the socket has none (SB-47; KR too, lead 46 2026-10-13 decision h); one out of its band (or with no close) is a near candidate like any other, so far breakouts no longer outrank the pullbacks near their line |
//! | any other candidate `SCENARIO_READY` or `OBSERVING` | `ENTRY_NEAR_CANDIDATE` | its trigger, and before that its scenario, are read off completed intraday bars (`discovery.rs`: the latest `entry.trigger_tf` close) |
//!
//! `DISCOVERED` candidates are not HOT: they move on the next view of any
//! timeframe. Nothing else is — a general candidate is WARM (`STRATEGY.md` §9).
//!
//! # Pending entries
//!
//! The scan steps a ready candidate's entry at every view (each minute of the
//! tape), not only at its trigger timeframe's close: the trigger's volume
//! terms (`tick_rvol`, the session turnover) move every minute, and a refused
//! trigger is released to `WATCH` and triggers again on the next view. Measured
//! on 2026-09-30: every entry intent of the day came from three instruments
//! re-triggering about every 60 s, spread evenly over the minutes of each
//! quarter hour. So the entry is decided at any minute, and the book it is
//! sized on has to be fresh at any minute — which the socket gives and a
//! quarter-hourly REST book does not.
//!
//! The price alone does not say which candidate is about to trigger: on
//! 2026-09-29/30 about 60 of the ~80 ready candidates closed every quarter
//! hour at or above their trigger, waiting on volume. What does say it is the
//! entry FSM itself, so a ready candidate is `PENDING_ENTRY` when
//!
//! * its entry is `ARMED` (the arm guard held: price over the trigger and the
//!   volume band) or `TRIGGERED` (being planned), or
//! * its record's revision moved since the publisher's last build while it
//!   stayed `SCENARIO_READY` — on such a record only an entry move bumps the
//!   revision (an arm, a trigger, a release after a refused plan, a disarm),
//!   so it went through an arm or a trigger since — and from then on, while
//!   its entry is `WATCH`, for one width of its package's `entry.trigger_tf`
//!   (`stock_data::resample::fixed_width_ns`: the trigger bar that let it arm
//!   stands that long). A trigger timeframe without a fixed width (`D1`,
//!   `W1`) holds nothing: only `ARMED`/`TRIGGERED` count.
//!
//! The memory is the publisher's ([`PendingMemory`]); a restarted publisher
//! knows only the `ARMED`/`TRIGGERED` ones until the next move. A cold
//! `WATCH` candidate that arms and triggers in one step cannot be told in
//! advance: its first trigger is decided on whatever book its tier holds, and
//! its re-trigger a minute later on the socket's.
//!
//! # Precedence inside a rank
//!
//! Every candidate entry states its readiness tier (`priority`:
//! `SCENARIO_READY` before `OBSERVING`) and, when both are known, how far the
//! latest completed bar of its package's `entry.trigger_tf` closed from the
//! scenario's frozen trigger (`distance_bp`, absolute basis points of that
//! close); a `PENDING_ENTRY` states the same two. The collector's allocator
//! ranks a rank's claims on the two before
//! their FIFO (`HotDemandEntry::urgency`), with a margin that keeps an
//! incumbent's subscription until a challenger is clearly nearer. An
//! `OBSERVING` candidate has no trigger yet: its distance is absent, never
//! guessed, and it queues behind every observing candidate that has one.
//! Lots state neither: a protective claim already outranks every candidate.
//!
//! ## Band and capital order (lead 46, 2026-10-12)
//!
//! Inside a tier the order is: the band (the line within one ATR of the latest
//! close — [`BAND_NEAR`] — before a farther one), then the capital order of
//! the candidate's pair (`setup_priority` `rank`, the S1 selection grade
//! first, as the planner reads it), then the distance. On 2026-10-12 all
//! 1,691 candidates were discovered in one tick after the close, none had a
//! trigger, and the FIFO's equal instants left the code order: the 20 US
//! socket instruments were AA … ADSK. So an `OBSERVING` setup candidate also
//! states its distance — to the entry line its judged day published (the line
//! its scenario will freeze), from the latest completed trigger-timeframe
//! close, else the latest daily close — and every candidate of a setup
//! package states its capital rank ([`Runner::demand_hints`]). The ATR is
//! the instrument's latest `HEALTHY` `FEATURE.atr_14`; without it, or
//! without a distance, the band is absent and ranks after both.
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
//! # The watch list
//!
//! B v1 (lead 46 2026-10-13): names the intraday setups (`derive.rs`, "Intraday
//! setups") should read — a WATCH pair of the judged day within 1.5 ATR of its
//! entry (`D1_WATCH`), a name on the ranking lists with a setup pair
//! (`RANK_SURGE`), or the instrument of a rebuy watch in force — a swing lot's
//! take-profit at a strong band's rejection, its 5 sessions, distance 0
//! (`REBUY_WATCH`, G2 strategy audit M1) — are claimed `SETUP_WATCH`, below every other claim and not
//! a trading claim (never degraded, never a breach): nearest first, at most
//! [`SETUP_WATCH_K`] per market for both sources together, and none for a name
//! another claim already holds. Their minutes come mostly from the REST tape's
//! tail.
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

use stock_data::resample::fixed_width_ns;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_position::PositionPhase;
use stock_strategy::lifecycle::CandidateRecord;
use stock_stream::hot_demand::{
    BAND_FAR, BAND_NEAR, DemandReason, HOT_DEMAND_REPUBLISH_NS, HotDemandDocument, HotDemandEntry,
    PRIORITY_OBSERVING, PRIORITY_SCENARIO_READY, UnplacedDemand,
};

use super::manage::ManageRuntime;
use super::runner::Runner;
use super::scan::ScanRuntime;

/// One name the intraday setups watch (module doc, "The watch list"; B v1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchClaim {
    /// The market a view placed it on.
    pub market: MarketId,
    /// The runtime's instrument id.
    pub instrument_id: String,
    /// `|E − close| / ATR` of its nearest pair, thousandths (0 = a candidate-shaped pair).
    pub distance_atr_milli: u32,
    /// `D1_WATCH`, `RANK_SURGE` or `REBUY_WATCH`.
    pub source: &'static str,
}

/// `SETUP_WATCH` claims kept per market (module doc, "The watch list"): what the REST tape's tail
/// can read about once in five minutes beside the trading claims, `[U]` (B v1 design B-1 2).
pub const SETUP_WATCH_K: usize = 40;

/// The `SETUP_WATCH` entries of `watch` (module doc, "The watch list"): nearest first, at most
/// [`SETUP_WATCH_K`] per market, one per instrument, none an instrument of `held` (claimed
/// otherwise), raised at `at_ns`.
pub fn watch_entries(
    watch: &[WatchClaim],
    held: &std::collections::BTreeSet<String>,
    at_ns: i64,
) -> Vec<HotDemandEntry> {
    let mut watch: Vec<&WatchClaim> = watch
        .iter()
        .filter(|claim| !held.contains(&claim.instrument_id))
        .collect();
    watch.sort_by(|a, b| {
        (a.market.code(), a.distance_atr_milli, &a.instrument_id).cmp(&(
            b.market.code(),
            b.distance_atr_milli,
            &b.instrument_id,
        ))
    });
    let mut taken: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut named: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for claim in watch {
        let count = taken.entry(claim.market.code()).or_default();
        if *count >= SETUP_WATCH_K || !named.insert(claim.instrument_id.as_str()) {
            continue;
        }
        *count += 1;
        out.push(HotDemandEntry {
            market: claim.market,
            instrument_id: claim.instrument_id.clone(),
            reason: DemandReason::SetupWatch,
            strategy_id: None,
            requested_at_ns: at_ns,
            priority: Some(PRIORITY_OBSERVING),
            distance_bp: None,
            band: Some(if claim.distance_atr_milli <= 1_000 {
                BAND_NEAR
            } else {
                BAND_FAR
            }),
            setup_rank: None,
            distance_atr_milli: Some(claim.distance_atr_milli),
            proximity_cause: None,
            watch_source: Some(claim.source.to_owned()),
        });
    }
    out
}

/// The `PENDING_ENTRY` claims of a person's orders the runner has not placed yet (module doc;
/// `plan/impl/STAGE-BOUNDARIES.md` §9-3, audit #4 HIGH-1 10-15): one per instrument of `claims`
/// ([`Runner::human_claims`]), `HUMAN_MANUAL`'s, tier `SCENARIO_READY` at proximity 0 — the
/// order is decided at its own price now, so no candidate of the tier is nearer — raised when
/// the publisher first saw it (`first_seen`, updated here: an instrument no longer claimed is
/// forgotten).
pub fn person_entries(
    claims: &BTreeMap<String, MarketId>,
    at_ns: i64,
    first_seen: &mut BTreeMap<String, i64>,
) -> Vec<HotDemandEntry> {
    first_seen.retain(|instrument, _| claims.contains_key(instrument));
    claims
        .iter()
        .map(|(instrument, market)| HotDemandEntry {
            market: *market,
            instrument_id: instrument.clone(),
            reason: DemandReason::PendingEntry,
            strategy_id: Some(super::human::HUMAN_MANUAL.to_owned()),
            requested_at_ns: *first_seen.entry(instrument.clone()).or_insert(at_ns),
            priority: Some(PRIORITY_SCENARIO_READY),
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: Some(0),
            proximity_cause: None,
            watch_source: None,
        })
        .collect()
}

/// The runner's clock between two builds of the document.
pub const BUILD_INTERVAL_NS: i64 = 1_000_000_000;

/// What the runner knows of one candidate beside its record (module doc,
/// "Band and capital order"; [`Runner::demand_hints`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CandidateHints {
    /// The instrument's latest `HEALTHY` ATR, in price units.
    pub atr: Option<f64>,
    /// The capital rank of the candidate's pair (`setup_priority`).
    pub setup_rank: Option<u32>,
    /// The entry line the judged day published for the candidate's pair.
    pub setup_line: Option<Price>,
    /// The band (bp of `E`) of the starter the candidate's package takes on its
    /// pair, KR or US (module doc, `STARTER_ENTRY`); `None` = no starter.
    pub starter: Option<u32>,
}

/// Lead 6e D9 (2026-10-14) [U]: a ready candidate takes the `STARTER_ENTRY` slot only while
/// `close` is in its starter's band — below `E` within `band_bp`, the planner's own test
/// (`swing_ladder::decide_starter_band`); out of it, crossed, or with no close it does not.
fn starter_in_band(record: &CandidateRecord, close: Option<Price>, band_bp: u32) -> bool {
    let (Some(close), Some(entry)) = (
        close,
        record
            .scenario()
            .map(|scenario| scenario.coordinates().entry()),
    ) else {
        return false;
    };
    close.scale() == entry.scale()
        && stock_strategy::swing_ladder::decide_starter_band(
            i128::from(close.raw()),
            i128::from(entry.raw()),
            stock_strategy::swing_ladder::ApproachSide::Below,
            band_bp,
        )
        .eligible
}

/// [`BAND_NEAR`] when `close` is within `atr` of `line`, [`BAND_FAR`]
/// beyond; `None` when either price cannot be read or there is no ATR.
pub fn band_of(close: Price, line: Price, atr: Option<f64>) -> Option<u8> {
    let atr = atr.filter(|atr| atr.is_finite() && *atr > 0.0)?;
    let gap = (to_f64(close) - to_f64(line)).abs();
    gap.is_finite()
        .then_some(if gap <= atr { BAND_NEAR } else { BAND_FAR })
}

/// `|close − line|` in thousandths of `atr`, rounded, saturated at `u32::MAX`;
/// `None` when either price cannot be read or there is no positive ATR
/// (`HotDemandEntry::distance_atr_milli`).
pub fn atr_milli(close: Price, line: Price, atr: Option<f64>) -> Option<u32> {
    let atr = atr.filter(|atr| atr.is_finite() && *atr > 0.0)?;
    let milli = ((to_f64(close) - to_f64(line)).abs() / atr * 1_000.0).round();
    if !milli.is_finite() {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let saturated = milli.min(f64::from(u32::MAX)) as u32;
    Some(saturated)
}

fn to_f64(price: Price) -> f64 {
    stock_data::bar::to_f64(price)
}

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
    demand_with(
        scan,
        manage,
        market_of,
        &|_, _| None,
        &|_| CandidateHints::default(),
        at_ns,
        first_seen,
        &mut PendingMemory::default(),
        &[],
    )
}

/// What the publisher remembers of each `SCENARIO_READY` candidate between
/// two builds (module doc, "Pending entries"): the record revision it last
/// saw and the last instant the candidate was pending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingMemory {
    seen: BTreeMap<String, PendingSeen>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingSeen {
    revision: u32,
    pending_at_ns: Option<i64>,
}

impl PendingMemory {
    /// Whether a ready candidate at `entry` and `revision` is pending at
    /// `at_ns`, remembering what was seen for the next build into `next`.
    /// `hold_ns` is the width of its package's trigger timeframe, `None`
    /// when that has no fixed width.
    fn judge(
        &self,
        next: &mut BTreeMap<String, PendingSeen>,
        candidate: &str,
        entry: Option<EntryState>,
        revision: u32,
        hold_ns: Option<i64>,
        at_ns: i64,
    ) -> bool {
        let previous = self.seen.get(candidate);
        let moved = previous.is_some_and(|seen| seen.revision != revision);
        let now = matches!(entry, Some(EntryState::Armed | EntryState::Triggered)) || moved;
        let pending_at_ns = if now {
            Some(at_ns)
        } else {
            previous.and_then(|seen| seen.pending_at_ns)
        };
        next.insert(
            candidate.to_string(),
            PendingSeen {
                revision,
                pending_at_ns,
            },
        );
        now || matches!(
            (hold_ns, pending_at_ns),
            (Some(hold), Some(since)) if at_ns.saturating_sub(since) < hold
        )
    }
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
/// inside a rank", "Band and capital order") and the publisher's memory of
/// pending entries (module doc, "Pending entries"):
/// `trigger_close(instrument, timeframe)` is the close of the latest
/// completed bar of that lane, when the runner holds one; `hints(record)`
/// what the runner knows of the candidate beside its record.
#[allow(clippy::too_many_arguments)]
pub fn demand_with(
    scan: &ScanRuntime,
    manage: &ManageRuntime,
    market_of: &dyn Fn(&str) -> Option<MarketId>,
    trigger_close: &dyn Fn(&str, Timeframe) -> Option<Price>,
    hints: &dyn Fn(&CandidateRecord) -> CandidateHints,
    at_ns: i64,
    first_seen: &mut BTreeMap<(String, &'static str), i64>,
    pending: &mut PendingMemory,
    watch: &[WatchClaim],
) -> (Vec<HotDemandEntry>, Vec<UnplacedDemand>) {
    let mut pending_seen: BTreeMap<String, PendingSeen> = BTreeMap::new();
    let triggers: BTreeMap<&str, (Timeframe, Timeframe)> = scan
        .stepping_packages()
        // The price conditions' timeframe (STR-32 WP2: `entry.price_tf`,
        // else `trigger_tf`): the close a distance is measured from and the
        // bar a pending entry is held for.
        .map(|(strategy, ir)| (strategy, (ir.entry.price_timeframe(), ir.entry.trigger_tf)))
        .collect();
    // The lane a candidate's price conditions read: its price TF in KR and the US alike
    // (SB-47). One rule for the pending-entry hold and the distance below.
    let price_lane = |strategy: &str, _instrument: &str| -> Option<Timeframe> {
        triggers.get(strategy).map(|&(price, _)| price)
    };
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
            band: None,
            setup_rank: None,
            distance_atr_milli: None,
            proximity_cause: None,
            watch_source: None,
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
        let known = hints(record);
        let instrument = record.id().instrument_id().to_string();
        let tf = price_lane(record.id().strategy_id(), &instrument);
        // The freshest completed close the runner holds (HOT proximity A-1 2, lead 46 2026-10-13):
        // the minute tape's, else the price lane's, else — for an observing candidate — the
        // daily's. The price lane alone moved the distance only at its own close (M15 for a US
        // package until SB-47).
        let freshest = |instrument: &str, daily: bool| {
            trigger_close(instrument, Timeframe::M1)
                .or_else(|| tf.and_then(|tf| trigger_close(instrument, tf)))
                .or_else(|| {
                    if daily {
                        trigger_close(instrument, Timeframe::D1)
                    } else {
                        None
                    }
                })
        };
        let reason = match (record.state(), record.entry()) {
            (CandidateState::Discovered | CandidateState::Closed, _) => continue,
            // Its position is the lot's claim, stated above.
            (_, Some(EntryState::Active)) => continue,
            (_, Some(EntryState::OrderPending)) => DemandReason::PendingOrder,
            (CandidateState::ScenarioReady, entry) => {
                let hold_ns = price_lane(record.id().strategy_id(), record.id().instrument_id())
                    .and_then(fixed_width_ns);
                if pending.judge(
                    &mut pending_seen,
                    record.id().as_str(),
                    entry,
                    record.revision(),
                    hold_ns,
                    at_ns,
                ) {
                    DemandReason::PendingEntry
                } else if known.starter.is_some_and(|band_bp| {
                    starter_in_band(record, freshest(&instrument, false), band_bp)
                }) {
                    DemandReason::StarterEntry
                } else {
                    DemandReason::EntryNearCandidate
                }
            }
            (CandidateState::Observing, _) => DemandReason::EntryNearCandidate,
        };
        let requested_at_ns = match (record.order(), record.observing_at_ns()) {
            (Some(order), _) if reason == DemandReason::PendingOrder => order.at_ns,
            (_, Some(observing)) => observing,
            _ => record.created().decision_at_ns(),
        };
        let (priority, line, close) = match (reason, record.state()) {
            (
                DemandReason::EntryNearCandidate
                | DemandReason::PendingEntry
                | DemandReason::StarterEntry,
                CandidateState::ScenarioReady,
            ) => (
                Some(PRIORITY_SCENARIO_READY),
                record
                    .scenario()
                    .map(|scenario| scenario.coordinates().entry()),
                freshest(&instrument, false),
            ),
            // No trigger yet: the line its judged day published, from the
            // freshest close, else the latest daily close (module doc, "Band
            // and capital order").
            (DemandReason::EntryNearCandidate, _) => (
                Some(PRIORITY_OBSERVING),
                known.setup_line,
                freshest(&instrument, true),
            ),
            _ => (None, None, None),
        };
        let measured = close.zip(line);
        let distance = measured.and_then(|(close, line)| distance_bp(close, line));
        let band = measured.and_then(|(close, line)| band_of(close, line, known.atr));
        let distance_atr_milli =
            measured.and_then(|(close, line)| atr_milli(close, line, known.atr));
        // A candidate's absent proximity says which input is missing (module doc).
        let proximity_cause = priority
            .filter(|_| distance_atr_milli.is_none())
            .map(|_| match (line, close) {
                (None, _) => "NO_LINE",
                (_, None) => "NO_CLOSE",
                _ => "NO_ATR",
            })
            .map(str::to_owned);
        let setup_rank = priority.and(known.setup_rank);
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
            band,
            setup_rank,
            distance_atr_milli,
            proximity_cause,
            watch_source: None,
        });
    }
    pending.seen = pending_seen;
    // The watch list (module doc): nearest first, K per market, none another claim holds.
    let held: std::collections::BTreeSet<String> = entries
        .iter()
        .map(|entry| entry.instrument_id.clone())
        .collect();
    entries.extend(watch_entries(watch, &held, at_ns));
    (entries, unplaced)
}

/// Writes the runner's demand below the state directory.
pub struct HotSetPublisher {
    state_dir: PathBuf,
    producer: String,
    first_seen: BTreeMap<(String, &'static str), i64>,
    /// When each instrument of a person's unplaced order was first claimed ([`person_entries`]).
    person_seen: BTreeMap<String, i64>,
    pending: PendingMemory,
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
            person_seen: BTreeMap::new(),
            pending: PendingMemory::default(),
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
        let hints = |record: &CandidateRecord| runner.demand_hints(record);
        let watch = runner.watch_claims();
        let (mut entries, unplaced) = demand_with(
            runner.scan(),
            runner.manage(),
            &market_of,
            &trigger_close,
            &hints,
            now_ns,
            &mut self.first_seen,
            &mut self.pending,
            &watch,
        );
        entries.extend(person_entries(
            runner.human_claims(),
            now_ns,
            &mut self.person_seen,
        ));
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

    /// The watch list (module doc): nearest first, at most `SETUP_WATCH_K` a market, none a name
    /// another claim holds, below every claim and with its source.
    #[test]
    fn the_watch_list_is_the_nearest_k_per_market_beside_the_other_claims() {
        let claim = |market, id: &str, milli, source| WatchClaim {
            market,
            instrument_id: id.to_owned(),
            distance_atr_milli: milli,
            source,
        };
        let mut watch: Vec<WatchClaim> = (0..SETUP_WATCH_K + 5)
            .map(|k| {
                claim(
                    MarketId::Kr,
                    &format!("{k:06}"),
                    u32::try_from(1_500 - k * 10).expect("milli"),
                    "D1_WATCH",
                )
            })
            .collect();
        watch.push(claim(MarketId::Us, "NVDA", 0, "RANK_SURGE"));
        watch.push(claim(MarketId::Us, "AAPL", 900, "D1_WATCH"));
        let held: std::collections::BTreeSet<String> = ["000044".to_owned()].into();
        let out = watch_entries(&watch, &held, 7);
        let kr: Vec<&HotDemandEntry> = out
            .iter()
            .filter(|entry| entry.market == MarketId::Kr)
            .collect();
        assert_eq!(kr.len(), SETUP_WATCH_K);
        assert!(
            kr.iter().all(|entry| entry.instrument_id != "000044"),
            "held"
        );
        assert!(
            kr.windows(2)
                .all(|w| w[0].distance_atr_milli <= w[1].distance_atr_milli),
            "nearest first"
        );
        let us: Vec<(&str, Option<&str>, Option<u8>)> = out
            .iter()
            .filter(|entry| entry.market == MarketId::Us)
            .map(|entry| {
                (
                    entry.instrument_id.as_str(),
                    entry.watch_source.as_deref(),
                    entry.band,
                )
            })
            .collect();
        assert_eq!(
            us,
            [
                ("NVDA", Some("RANK_SURGE"), Some(BAND_NEAR)),
                ("AAPL", Some("D1_WATCH"), Some(BAND_NEAR))
            ]
        );
        assert!(
            out.iter()
                .all(|entry| entry.reason == DemandReason::SetupWatch
                    && !entry.reason.is_trading()
                    && entry.requested_at_ns == 7)
        );
    }

    fn price(raw: i64, scale: u8) -> Price {
        Price::new(raw, scale).expect("price")
    }

    /// The band is one ATR either side of the line, inclusive; no ATR (or
    /// one that is not an ATR) is no band.
    #[test]
    fn the_band_is_one_atr_either_side() {
        let line = price(10_000, 0);
        assert_eq!(
            band_of(price(10_400, 0), line, Some(400.0)),
            Some(BAND_NEAR)
        );
        assert_eq!(band_of(price(9_600, 0), line, Some(400.0)), Some(BAND_NEAR));
        assert_eq!(band_of(price(10_401, 0), line, Some(400.0)), Some(BAND_FAR));
        assert_eq!(
            band_of(price(1_000_500, 2), line, Some(6.0)),
            Some(BAND_NEAR)
        );
        assert_eq!(band_of(price(10_100, 0), line, None), None);
        assert_eq!(band_of(price(10_100, 0), line, Some(0.0)), None);
        assert_eq!(band_of(price(10_100, 0), line, Some(f64::NAN)), None);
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

    /// Module doc, "Pending entries": `ARMED`/`TRIGGERED` are pending at
    /// once; a `WATCH` record is pending only after its revision moved under
    /// the publisher's eyes, and then for one hold width; a first sight never
    /// counts as a move; without a hold width only the move's own build
    /// counts.
    #[test]
    fn a_ready_candidate_is_pending_while_armed_and_one_hold_after_a_move() {
        const MIN: i64 = 60_000_000_000;
        let hold = Some(15 * MIN);
        let mut memory = PendingMemory::default();
        let mut step = |entry: EntryState, revision: u32, hold: Option<i64>, at: i64| {
            let mut next = BTreeMap::new();
            let pending = memory.judge(&mut next, "C", Some(entry), revision, hold, at);
            memory.seen = next;
            pending
        };
        assert!(
            !step(EntryState::Watch, 3, hold, 0),
            "first sight is no move"
        );
        assert!(!step(EntryState::Watch, 3, hold, MIN));
        assert!(step(EntryState::Armed, 4, hold, 2 * MIN), "armed");
        assert!(
            step(EntryState::Watch, 5, hold, 3 * MIN),
            "disarmed: a move"
        );
        assert!(
            step(EntryState::Watch, 5, hold, 17 * MIN),
            "inside the hold"
        );
        assert!(
            !step(EntryState::Watch, 5, hold, 18 * MIN),
            "the hold ran out"
        );
        assert!(
            step(EntryState::Triggered, 6, hold, 19 * MIN),
            "being planned"
        );
        assert!(
            step(EntryState::Watch, 9, None, 20 * MIN),
            "released: the move's build"
        );
        assert!(
            !step(EntryState::Watch, 9, None, 20 * MIN + 1),
            "no hold width"
        );

        let mut fresh = PendingMemory::default();
        let mut next = BTreeMap::new();
        assert!(
            fresh.judge(&mut next, "D", Some(EntryState::Armed), 1, hold, 0),
            "a restarted publisher still knows an armed entry"
        );
        fresh.seen = next;
        assert_eq!(fresh.seen.len(), 1);
    }
}
