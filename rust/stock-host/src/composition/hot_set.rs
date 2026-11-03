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
//! | a lot that is not `CLOSED`, holding shares (or `UNKNOWN_RECOVERY`) | `OPEN_POSITION` | capital at risk; the only claim the ten-level book is subscribed for (`stock_stream::hot`, "The book is for held names") |
//! | a lot holding nothing while its entry works | `PENDING_ORDER` | an order waiting for a fill |
//! | a candidate whose entry is `ORDER_PENDING` | `PENDING_ORDER` | the same, before its lot is seen (an `ACTIVE` entry is its lot's claim) |
//! | a person's `NEW_ENTRY` or `ADD` the runner has not placed yet (§9-3; audit #4 HIGH-1, 10-15) | `PENDING_ORDER` (`HUMAN_MANUAL`'s) | an order about to be placed: the commit admits a buy only on the instrument's fresh `MATCHED` broker truth, which execd reconciles for a HOT pair, working orders before every candidate ([`person_entries`]) |
//! | any other candidate `SCENARIO_READY` or `OBSERVING` | `ENTRY_NEAR_CANDIDATE` | its entry rests at `E`: what matters is how near the price is ([`candidate_entry`]) |
//!
//! `DISCOVERED` candidates are not HOT: they move on the next view of any
//! timeframe — except an intraday momentum one, which claims as an observing
//! candidate (REST only, no line): a ranking-list name has no view until
//! something demands it, and its next daily view comes after the close
//! (11-03, [`candidate_reason`]). Nothing else is — a general candidate is
//! WARM (`STRATEGY.md` §9).
//!
//! # A lot that wants out (FIX-1025 D3)
//!
//! A held lot whose full exit works or is decided and waits to go
//! (`ManageRuntime::lot_leaving`: `LOT_EXITING`, `PROTECTION_DUE`,
//! `SCENARIO_EXIT`) states the tier `PRIORITY_EXIT_PENDING`: it ranks
//! first among the held names, and the REST tape takes its book every cycle
//! instead of at the `M15` boundary (`stock_stream::tape::TapeTarget::exit_due`)
//! — a discretionary sell refused on a stale quote (TNL 10-23, `QUOTE_STALE`)
//! meets a fresh book on its next try, which ends its wait
//! (`manage::exit_backed_off`). One book a minute per such lot.
//!
//! # Distance to the line (FIX-1021 §2-5, 정민님 2026-10-21)
//!
//! The entry is a limit resting at `E`, so the socket goes to the names whose
//! price is near it: the held names and the working orders, then every
//! candidate by `|price − E| / ATR` ascending, and no candidate farther than
//! one ATR (`stock_stream::hot_demand` "Within reach of the socket": REST only,
//! no socket). Each candidate entry states, when all three are known:
//!
//! * `E` — a `SCENARIO_READY` candidate's frozen entry
//!   (`scenario.coordinates().entry()`); an `OBSERVING` one has no scenario
//!   yet, so the entry line its judged day published for its pair (the line
//!   its scenario will freeze, [`CandidateHints::setup_line`]);
//! * the price — the freshest completed close the runner holds: its minute
//!   tape's `M1`, else its package's price lane (`entry.price_timeframe()`),
//!   else the latest daily close (`Runner::bars().latest_completed`) — so a
//!   ready candidate states its distance before the open too, when its limit
//!   rests and no minute of the day has completed;
//! * the ATR — the instrument's latest `HEALTHY` `FEATURE.atr_14`
//!   ([`CandidateHints::atr`], `Runner::demand_hints`).
//!
//! The distance is `distance_atr_milli` (thousandths of an ATR); one input
//! missing leaves it absent and says which ([`HotDemandEntry::proximity_cause`]
//! — `NO_LINE`, `NO_CLOSE`, `NO_ATR`), and such a claim ranks after every one
//! that states a distance and takes no socket. The collector's allocator ranks
//! a candidate's claims by `HotDemandEntry::urgency` — the readiness tier
//! (`SCENARIO_READY`, whose order rests, before `OBSERVING`), then the
//! distance, then the capital rank of its pair (`setup_priority`), then the
//! FIFO below, then the instrument id: a deterministic order — with a margin
//! of 0.05 ATR that keeps an incumbent's subscription until a challenger is
//! clearly nearer. Lots state none: a protective claim already outranks every
//! candidate.
//!
//! The entry state machine's movement no longer claims anything: the
//! `PENDING_ENTRY` class (an armed or triggered candidate, or one whose record
//! moved within a trigger bar) measured 219 of 555 claims on 2026-10-21 and
//! took 60 of the 64 candidate slots while 38 names within 0.1 ATR of `E` sat
//! on REST; it is gone, and so is `STARTER_ENTRY`, a claim class that outranked
//! the distance the same way.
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
//! tail; past one ATR of their entry they take no socket either.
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
use stock_strategy::lifecycle::CandidateRecord;
use stock_stream::hot_demand::{
    BAND_FAR, BAND_NEAR, DemandReason, HOT_DEMAND_REPUBLISH_NS, HotDemandDocument, HotDemandEntry,
    PRIORITY_EXIT_PENDING, PRIORITY_OBSERVING, PRIORITY_SCENARIO_READY, UnplacedDemand,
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

/// The claims of a person's orders the runner has not placed yet (module doc;
/// `plan/impl/STAGE-BOUNDARIES.md` §9-3, audit #4 HIGH-1 10-15): one `PENDING_ORDER` per
/// instrument of `claims` ([`Runner::human_claims`]), `HUMAN_MANUAL`'s — an order about to be
/// placed, which execd reconciles with the working orders, ahead of every candidate — raised when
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
            reason: DemandReason::PendingOrder,
            strategy_id: Some(super::human::HUMAN_MANUAL.to_owned()),
            requested_at_ns: *first_seen.entry(instrument.clone()).or_insert(at_ns),
            priority: None,
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: None,
            proximity_cause: None,
            watch_source: None,
        })
        .collect()
}

/// The runner's clock between two builds of the document.
pub const BUILD_INTERVAL_NS: i64 = 1_000_000_000;

/// What the runner knows of one candidate beside its record (module doc,
/// "Distance to the line"; [`Runner::demand_hints`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CandidateHints {
    /// The instrument's latest `HEALTHY` ATR, in price units.
    pub atr: Option<f64>,
    /// The capital rank of the candidate's pair (`setup_priority`).
    pub setup_rank: Option<u32>,
    /// The entry line the judged day published for the candidate's pair.
    pub setup_line: Option<Price>,
    /// The band (bp of `E`) of the starter the candidate's package takes on its
    /// pair; `None` = no starter. Not read here since FIX-1021 §2-5: a starter
    /// is no claim class, its candidate ranks by its distance like any other.
    pub starter: Option<u32>,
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

/// Where one candidate stands against its line (module doc, "Distance to the
/// line"): its readiness tier, its line `E` and the freshest close the runner
/// holds. A claim that states no precedence (a working order) has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Proximity {
    /// [`PRIORITY_SCENARIO_READY`] or [`PRIORITY_OBSERVING`].
    pub tier: Option<u8>,
    /// `E`: the frozen entry, or the published setup line.
    pub line: Option<Price>,
    /// The freshest completed close.
    pub close: Option<Price>,
}

/// One candidate's entry in the document (module doc, "Distance to the
/// line"): its distance to `E` in ATR (and in bp, and its band, for the
/// record), or which input is missing, and its capital rank — all only for a
/// claim that states a tier.
pub fn candidate_entry(
    market: MarketId,
    instrument_id: String,
    strategy_id: String,
    reason: DemandReason,
    requested_at_ns: i64,
    proximity: Proximity,
    hints: &CandidateHints,
) -> HotDemandEntry {
    let Proximity { tier, line, close } = proximity;
    let measured = close.zip(line).filter(|_| tier.is_some());
    let distance_atr_milli = measured.and_then(|(close, line)| atr_milli(close, line, hints.atr));
    // A candidate's absent proximity says which input is missing (module doc).
    let proximity_cause = tier
        .filter(|_| distance_atr_milli.is_none())
        .map(|_| match (line, close) {
            (None, _) => "NO_LINE",
            (_, None) => "NO_CLOSE",
            _ => "NO_ATR",
        })
        .map(str::to_owned);
    HotDemandEntry {
        market,
        instrument_id,
        reason,
        strategy_id: Some(strategy_id),
        requested_at_ns,
        priority: tier,
        distance_bp: measured.and_then(|(close, line)| distance_bp(close, line)),
        band: measured.and_then(|(close, line)| band_of(close, line, hints.atr)),
        setup_rank: tier.and(hints.setup_rank),
        distance_atr_milli,
        proximity_cause,
        watch_source: None,
    }
}

/// A candidate's claim (module doc table), `None` = none. A `DISCOVERED` intraday momentum
/// candidate claims as an observing one — it moves to `OBSERVING` on its next view, and a
/// ranking-list name has no view until something demands it (11-03: on 11-02, 134 of 257 KR
/// momentum candidates sat `DISCOVERED` a median 461 min, 93 never on the REST tape); with no
/// line it is REST only, never a socket.
fn candidate_reason(
    state: CandidateState,
    entry: Option<EntryState>,
    momentum: bool,
) -> Option<DemandReason> {
    match (state, entry) {
        (CandidateState::Discovered, _) if momentum => Some(DemandReason::EntryNearCandidate),
        (CandidateState::Discovered | CandidateState::Closed, _) => None,
        // Its position is the lot's claim, stated above.
        (_, Some(EntryState::Active)) => None,
        (_, Some(EntryState::OrderPending)) => Some(DemandReason::PendingOrder),
        (CandidateState::ScenarioReady | CandidateState::Observing, _) => {
            Some(DemandReason::EntryNearCandidate)
        }
    }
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
        &[],
    )
}

/// [`demand`] with each candidate's distance to its line (module doc,
/// "Distance to the line"): `latest_close(instrument, timeframe)` is the close
/// of the latest completed bar of that lane, when the runner holds one;
/// `hints(record)` what the runner knows of the candidate beside its record.
#[allow(clippy::too_many_arguments)]
pub fn demand_with(
    scan: &ScanRuntime,
    manage: &ManageRuntime,
    market_of: &dyn Fn(&str) -> Option<MarketId>,
    latest_close: &dyn Fn(&str, Timeframe) -> Option<Price>,
    hints: &dyn Fn(&CandidateRecord) -> CandidateHints,
    at_ns: i64,
    first_seen: &mut BTreeMap<(String, &'static str), i64>,
    watch: &[WatchClaim],
) -> (Vec<HotDemandEntry>, Vec<UnplacedDemand>) {
    // The price conditions' timeframe of each package (STR-32 WP2: `entry.price_tf`, else
    // `trigger_tf`), KR and US alike (SB-47): the close a distance is measured from when the
    // minute tape has none.
    let price_lanes: BTreeMap<&str, Timeframe> = scan
        .stepping_packages()
        .map(|(strategy, ir)| (strategy, ir.entry.price_timeframe()))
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
        // FIX-1025 D3 (module doc, "A lot that wants out"): its full exit works or is decided.
        let leaving = manage
            .lot_leaving(lot.position_id())
            .is_some_and(|why| why != "LOT_CLOSED");
        entries.push(HotDemandEntry {
            market: lot.account().market(),
            instrument_id: instrument,
            reason,
            strategy_id: Some(lot.memory().candidate_id().strategy_id().to_string()),
            requested_at_ns,
            priority: (reason == DemandReason::OpenPosition && leaving)
                .then_some(PRIORITY_EXIT_PENDING),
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
        let instrument = record.id().instrument_id().to_string();
        let lane = price_lanes.get(record.id().strategy_id()).copied();
        // The freshest completed close the runner holds (HOT proximity A-1 2, lead 46 2026-10-13):
        // the minute tape's, else the price lane's, else the daily's — before the open (FIX-1021
        // §2-5: the limits rest from the pre-open) a ready candidate has no minute of the day, and
        // without a close it would take no socket at the open.
        let freshest = || {
            latest_close(&instrument, Timeframe::M1)
                .or_else(|| lane.and_then(|lane| latest_close(&instrument, lane)))
                .or_else(|| latest_close(&instrument, Timeframe::D1))
        };
        let momentum = record.id().structural_scope()
            == stock_strategy::registry::policy::M1_INTRADAY_MOMENTUM_SCOPE;
        let Some(reason) = candidate_reason(record.state(), record.entry(), momentum) else {
            continue;
        };
        let requested_at_ns = match (record.order(), record.observing_at_ns()) {
            (Some(order), _) if reason == DemandReason::PendingOrder => order.at_ns,
            (_, Some(observing)) => observing,
            _ => record.created().decision_at_ns(),
        };
        let known = hints(record);
        let proximity = match (reason, record.state()) {
            (DemandReason::EntryNearCandidate, CandidateState::ScenarioReady) => Proximity {
                tier: Some(PRIORITY_SCENARIO_READY),
                line: record
                    .scenario()
                    .map(|scenario| scenario.coordinates().entry()),
                close: freshest(),
            },
            // No scenario yet: the line its judged day published (module doc, "Distance to the
            // line").
            (DemandReason::EntryNearCandidate, _) => Proximity {
                tier: Some(PRIORITY_OBSERVING),
                line: known.setup_line,
                close: freshest(),
            },
            _ => Proximity::default(),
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
        entries.push(candidate_entry(
            market,
            instrument,
            record.id().strategy_id().to_string(),
            reason,
            requested_at_ns,
            proximity,
            &known,
        ));
    }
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
        let latest_close = |instrument: &str, timeframe: Timeframe| {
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
            &latest_close,
            &hints,
            now_ns,
            &mut self.first_seen,
            &watch,
        );
        // A person's order on a name a lot or a candidate already claims is one claim more of
        // the same instrument: the allocator merges them, the strongest rank wins.
        entries.extend(person_entries(
            runner.human_claims(),
            now_ns,
            &mut self.person_seen,
        ));
        // OVERHAUL-1103 D10: the candidates seated for the morning batch, before the open — the
        // collector reads their pre-open prices (`runner/resting.rs`, the pre-open read).
        let document = HotDemandDocument::new(now_ns, self.producer.clone(), entries, unplaced)
            .with_pre_open_seats(runner.pre_open_seats(now_ns));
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

    /// A `DISCOVERED` intraday momentum candidate claims as an observing one; a
    /// `DISCOVERED` setup candidate and a closed one claim nothing; the entry's states
    /// keep their claims.
    #[test]
    fn a_discovered_momentum_candidate_claims_the_tape() {
        use CandidateState::{Closed, Discovered, Observing, ScenarioReady};
        assert_eq!(
            candidate_reason(Discovered, None, true),
            Some(DemandReason::EntryNearCandidate)
        );
        assert_eq!(candidate_reason(Discovered, None, false), None);
        assert_eq!(candidate_reason(Closed, None, true), None);
        for momentum in [true, false] {
            assert_eq!(
                candidate_reason(Observing, None, momentum),
                Some(DemandReason::EntryNearCandidate)
            );
            assert_eq!(
                candidate_reason(ScenarioReady, Some(EntryState::OrderPending), momentum),
                Some(DemandReason::PendingOrder)
            );
            assert_eq!(
                candidate_reason(ScenarioReady, Some(EntryState::Active), momentum),
                None
            );
        }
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

    /// `E` = 10,000 won and an ATR of 200 won: a ready candidate whose close is `milli`
    /// thousandths of an ATR above `E`.
    fn ready(id: String, milli: i64) -> HotDemandEntry {
        candidate_entry(
            MarketId::Kr,
            id,
            "S03S_SWING_PULLBACK".to_owned(),
            DemandReason::EntryNearCandidate,
            1,
            Proximity {
                tier: Some(PRIORITY_SCENARIO_READY),
                line: Some(price(10_000, 0)),
                close: Some(price(10_000 + milli / 5, 0)),
            },
            &CandidateHints {
                atr: Some(200.0),
                ..CandidateHints::default()
            },
        )
    }

    /// A held lot's claim, as `demand_with` states it.
    fn held(id: String) -> HotDemandEntry {
        HotDemandEntry {
            market: MarketId::Kr,
            instrument_id: id,
            reason: DemandReason::OpenPosition,
            strategy_id: Some("S03S_SWING_PULLBACK".to_owned()),
            requested_at_ns: 1,
            priority: None,
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: None,
            proximity_cause: None,
            watch_source: None,
        }
    }

    /// The collector's HOT set over two keys (80 units), the book on for held names.
    fn socket() -> stock_stream::hot::HotSet {
        stock_stream::hot::HotSet::new(
            stock_stream::collector::collector_hot_config(MarketId::Kr, true, &BTreeMap::new()),
            80,
            60_000_000_000,
        )
        .expect("hot set")
        .with_hysteresis(stock_stream::hot_demand::URGENCY_HYSTERESIS)
    }

    fn subscribed(update: &stock_stream::hot::HotUpdate) -> Vec<String> {
        update
            .allocation
            .subscribed
            .iter()
            .map(|subscription| subscription.instrument_id.as_str().to_owned())
            .collect()
    }

    /// FIX-1021 A7 (10-21 KR: 555 claims on ~403 names, 80 wire units): 400 candidates of which
    /// 60 are within one ATR of `E`, and 5 held names. The socket carries the 5 held names on the
    /// book and the trade feed (two units each) and the 60 within one ATR on the trade feed alone
    /// (one unit each), 70 units; none beyond one ATR, those REST only. With 100 within one ATR
    /// the 70 nearest fill the 80 units exactly.
    #[test]
    fn the_socket_is_the_held_names_then_the_nearest_within_one_atr() {
        let build = |within: i64| -> Vec<HotDemandEntry> {
            let mut entries: Vec<HotDemandEntry> =
                (0..5).map(|i| held(format!("{:06}", 900_000 + i))).collect();
            entries.extend((0..400_i64).map(|i| {
                let milli = if i < within {
                    10 + i * 980 / within
                } else {
                    1_050 + i * 10
                };
                ready(format!("{:06}", 100_000 + i), milli)
            }));
            entries
        };
        let document = HotDemandDocument::new(2, "runner", build(60), vec![]);
        assert!(
            document
                .entries
                .iter()
                .filter(|entry| entry.reason == DemandReason::EntryNearCandidate)
                .all(|entry| entry.distance_atr_milli.is_some()),
            "every candidate states its distance"
        );
        let demands = document.demands(MarketId::Kr).expect("demands");
        let mut hot = socket();
        let update = hot.apply(&demands, 3).expect("allocation");
        let granted = subscribed(&update);
        assert_eq!(granted.len(), 65, "{granted:?}");
        assert_eq!(update.wire_units(), 70);
        let books: Vec<&str> = update
            .targets
            .iter()
            .filter(|feed| feed.tr_id == stock_stream::hot::TR_KRX_QUOTE)
            .map(|feed| feed.tr_key.as_str())
            .collect();
        assert_eq!(
            books,
            ["900000", "900001", "900002", "900003", "900004"],
            "the book for the held names only"
        );
        assert!(
            granted
                .iter()
                .filter(|id| id.starts_with('1'))
                .all(|id| id.as_str() < "100060"),
            "none beyond one ATR: {granted:?}"
        );
        assert_eq!(update.allocation.rest_only.len(), 340);
        assert!(update.allocation.rejected.is_empty());
        assert!(update.allocation.degraded.is_empty());

        let document = HotDemandDocument::new(2, "runner", build(100), vec![]);
        let mut hot = socket();
        let update = hot
            .apply(&document.demands(MarketId::Kr).expect("demands"), 3)
            .expect("allocation");
        assert_eq!(update.wire_units(), 80);
        let nearest: Vec<String> = (0..70).map(|i| format!("{:06}", 100_000 + i)).collect();
        let mut candidates: Vec<String> = subscribed(&update)
            .into_iter()
            .filter(|id| id.starts_with('1'))
            .collect();
        candidates.sort();
        assert_eq!(candidates, nearest, "the 70 nearest");
        assert_eq!(update.allocation.rest_only.len(), 300);
    }

    /// A name moving from 1.2 ATR to 0.4 ATR of `E` takes the slot of the farthest one on a full
    /// socket; at 1.2 ATR it was REST only. The tiebreak is deterministic: at one distance the
    /// FIFO, then the instrument id.
    #[test]
    fn a_name_coming_within_reach_takes_the_slot_of_the_farthest() {
        let full = |mover: i64| -> Vec<HotDemandEntry> {
            let mut entries: Vec<HotDemandEntry> =
                (0..5).map(|i| held(format!("{:06}", 900_000 + i))).collect();
            // 70 in the band, 0.10 … 0.79 ATR: the socket is full.
            entries.extend((0..70_i64).map(|i| ready(format!("{:06}", 100_000 + i), 100 + i * 10)));
            entries.push(ready("200000".to_owned(), mover));
            entries
        };
        let mut hot = socket();
        let far = HotDemandDocument::new(2, "runner", full(1_200), vec![]);
        let update = hot
            .apply(&far.demands(MarketId::Kr).expect("demands"), 3)
            .expect("allocation");
        assert_eq!(update.wire_units(), 80);
        assert_eq!(
            update
                .allocation
                .rest_only
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            ["200000"]
        );
        let near = HotDemandDocument::new(4, "runner", full(400), vec![]);
        let update = hot
            .apply(&near.demands(MarketId::Kr).expect("demands"), 5)
            .expect("allocation");
        let granted = subscribed(&update);
        assert!(granted.contains(&"200000".to_owned()), "{granted:?}");
        assert!(!granted.contains(&"100069".to_owned()), "the farthest gives way");
        assert_eq!(
            update
                .removed
                .iter()
                .map(|feed| feed.tr_key.as_str())
                .collect::<Vec<_>>(),
            ["100069"]
        );
        assert_eq!(update.wire_units(), 80);

        // Two at one distance: the earlier claim, then the lower id.
        let twins = |first: i64| {
            let mut a = ready("300001".to_owned(), 500);
            let mut b = ready("300000".to_owned(), 500);
            a.requested_at_ns = first;
            b.requested_at_ns = 1;
            [a.urgency(), b.urgency()]
        };
        let [a, b] = twins(1);
        assert_eq!(a, b, "the same word: the FIFO and then the id decide");
    }

    /// A candidate's distance is `|close − E| / ATR` in thousandths, from the price lane's close;
    /// one missing input leaves it absent and says which; an observing candidate measures from
    /// its published line; a working order states none.
    #[test]
    fn a_candidate_states_its_distance_to_its_line_or_what_is_missing() {
        let hints = CandidateHints {
            atr: Some(200.0),
            setup_rank: Some(3),
            ..CandidateHints::default()
        };
        let at = |tier, line: Option<i64>, close: Option<i64>, hints: &CandidateHints| {
            candidate_entry(
                MarketId::Kr,
                "005930".to_owned(),
                "S03S_SWING_PULLBACK".to_owned(),
                DemandReason::EntryNearCandidate,
                1,
                Proximity {
                    tier,
                    line: line.map(|raw| price(raw, 0)),
                    close: close.map(|raw| price(raw, 0)),
                },
                hints,
            )
        };
        let entry = at(
            Some(PRIORITY_SCENARIO_READY),
            Some(10_000),
            Some(9_920),
            &hints,
        );
        assert_eq!(entry.distance_atr_milli, Some(400));
        assert_eq!(entry.band, Some(BAND_NEAR));
        assert_eq!(entry.setup_rank, Some(3));
        assert!(entry.socket(), "0.4 ATR: on the socket");
        let far = at(Some(PRIORITY_OBSERVING), Some(10_000), Some(10_240), &hints);
        assert_eq!(
            (far.distance_atr_milli, far.priority),
            (Some(1_200), Some(PRIORITY_OBSERVING))
        );
        assert!(!far.socket(), "1.2 ATR: REST only");
        for (entry, cause) in [
            (
                at(Some(PRIORITY_SCENARIO_READY), None, Some(9_920), &hints),
                "NO_LINE",
            ),
            (
                at(Some(PRIORITY_SCENARIO_READY), Some(10_000), None, &hints),
                "NO_CLOSE",
            ),
            (
                at(
                    Some(PRIORITY_SCENARIO_READY),
                    Some(10_000),
                    Some(9_920),
                    &CandidateHints::default(),
                ),
                "NO_ATR",
            ),
        ] {
            assert_eq!(entry.distance_atr_milli, None);
            assert_eq!(entry.proximity_cause.as_deref(), Some(cause));
            assert!(!entry.socket(), "{cause}: an unknown distance is not within reach");
        }
        let order = at(None, Some(10_000), Some(9_920), &hints);
        assert_eq!(
            (
                order.distance_atr_milli,
                order.proximity_cause,
                order.setup_rank
            ),
            (None, None, None)
        );
    }

    /// A person's order the runner has not placed yet is a working order's claim — `HUMAN_MANUAL`'s,
    /// on the socket whatever its distance — raised when first seen and forgotten once gone.
    #[test]
    fn a_persons_unplaced_order_is_claimed_as_a_working_order() {
        let mut seen = BTreeMap::new();
        let claims: BTreeMap<String, MarketId> = [("005930".to_owned(), MarketId::Kr)].into();
        let first = person_entries(&claims, 5, &mut seen);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].reason, DemandReason::PendingOrder);
        assert_eq!(
            first[0].strategy_id.as_deref(),
            Some(super::super::human::HUMAN_MANUAL)
        );
        assert!(first[0].socket());
        assert_eq!(person_entries(&claims, 9, &mut seen)[0].requested_at_ns, 5);
        assert!(person_entries(&BTreeMap::new(), 10, &mut seen).is_empty());
        assert!(seen.is_empty());
    }
}
