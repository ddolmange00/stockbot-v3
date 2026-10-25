//! Golden: the discovery planner (`composition::discovery`, Shadow runner
//! S-4b WP-D) — discovery signals, scenario coordinates, Families and closes
//! planned from crafted views and a bar store holding the instrument's bars.
//!
//! The package is the declared-only S04 that pins its discovery rule
//! (`stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only_discovery.toml`,
//! `D1_BREAKOUT_DETECTORS_V1`) with the swing factory's own target label
//! (`NONE`); its scenario factory is `SWING_SCENARIO_FACTORY_V1`. The view
//! carries the instrument's `STRUCTURE.BREAKOUT` fact — a rectangle breakout
//! of 10 000 detected at Friday 2026-09-25's close, its box bottom 9 500 —
//! and `FEATURE.atr_14` = 200; the store holds 30 daily bars ending that
//! Friday, and one `M15` and one `H1` bar ending at its close.
//!
//! What is pinned here is the planner's own contract, through the real scan
//! (the factory's arithmetic is `golden_factory.rs`'s, the kernels' are
//! `stock-data`'s):
//!
//! * a new detection is one signal with the detection's clocks, and the same
//!   detection delivered again — its candidate open, then closed — none; the
//!   planner keeps no state, so a new planner over the same scan answers the
//!   same;
//! * an observed candidate gets facts that keep the swing factory's contract
//!   (the entry at the level, a stop on the tick grid 1 to 3.4 ATR under it,
//!   the five-trading-day expiry), which the scan attaches;
//! * an observing candidate whose scenario cannot be built is closed with a
//!   code: a factory refusal, an ended or superseded detection, its horizon;
//! * the Family follows the primary close and is published only on change,
//!   never on a breakout fact the view does not report healthy;
//! * only a stepping package that pins the rule is planned for, an unreadable
//!   breakout fact is a fault, and views of another instant refuse the call.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use chrono::{DateTime, Datelike, Days, NaiveDate, Weekday};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::family::Family;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;
use stock_host::composition::discovery::{DiscoveryPlan, DiscoveryPlanner, PlannedClose};
use stock_host::composition::runner::DecisionInputs;
use stock_host::composition::scan::{ScanOutput, ScanRuntime, ScenarioAttach};
use stock_host::composition::{Admitted, BarStore, TruthView};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::registry::capability::{self, CapabilityId, RuntimeCapability};
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── the package ─────────────────────────────────────────────────────────────

const S04: &str = "S04_SWING_BREAKOUT";
const INSTRUMENT: &str = "KRX:005930";

fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

fn verified(source: &str) -> VerifiedPackage {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(source, &ctx)
        .unwrap_or_else(|error| panic!("fixture must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

/// The declared-only S04 that pins `D1_BREAKOUT_DETECTORS_V1`.
static PINNED: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only_discovery.toml"
    )))
});

/// The same package without the pin.
static UNPINNED: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    )))
});

/// `package` as a member in `state`, on the swing factory's own target
/// label (`NONE`).
fn member(package: &VerifiedPackage, state: RuntimeState) -> ActiveMember {
    let mut member = ActiveMember {
        package_id: package.compiled.package_hash.clone(),
        runtime_state: state,
        verified: package.clone(),
    };
    member
        .verified
        .compiled
        .frozen
        .ir
        .scenario
        .coordinates
        .target = None;
    member
}

fn set(member: ActiveMember) -> ActiveSet {
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members: BTreeMap::from([(S04.to_string(), member)]),
    }
}

/// The pinned package, active, on the trail target.
fn pinned() -> ActiveSet {
    set(member(&PINNED, RuntimeState::Active))
}

// ── the market ──────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const LEVEL: i64 = 10_000;
const BASE: i64 = 9_500;
const ATR: i64 = 200;

fn kst(date: &str, hh: u32, mm: u32) -> i64 {
    DateTime::parse_from_rfc3339(&format!("{date}T{hh:02}:{mm:02}:00+09:00"))
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit4")
}

fn px(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

/// Every weekday of 2026-07-01 through 10-31 open.
fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let first = NaiveDate::from_ymd_opt(2026, 7, 1).expect("date");
    let last = NaiveDate::from_ymd_opt(2026, 10, 31).expect("date");
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            open.insert(day);
        }
        day = day.checked_add_days(Days::new(1)).expect("date");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "kr-discovery").expect("calendar"))
}

/// The session close of local date `date`.
fn close(date: &str) -> i64 {
    let calendar = calendar();
    session_interval(
        Timeframe::D1,
        calendar.as_ref(),
        date.parse().expect("date"),
    )
    .expect("known")
    .expect("a trading day")
    .end_ns
}

/// Friday 2026-09-25's close: the detection's day.
fn friday() -> i64 {
    close("2026-09-25")
}

fn provider() -> ProviderId {
    ProviderId::new("DERIVE").expect("provider")
}

fn fact(capability: &str, at: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider(),
        route: format!("r-{capability}"),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: at,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::new(),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// A live rectangle detection made at `detected_at`, republished at `at`.
fn detection(detected_at: i64, at: i64) -> NormalizedFact {
    let mut live = fact("STRUCTURE.BREAKOUT", at);
    live.values = BTreeMap::from([
        ("breakout_level".to_string(), px(LEVEL)),
        ("base_low".to_string(), px(BASE)),
        ("detected_at_ns".to_string(), px(detected_at)),
    ]);
    live.codes = BTreeMap::from([("breakout_detector".to_string(), "RECTANGLE".to_string())]);
    live.flags = BTreeMap::from([("breakout_detected".to_string(), true)]);
    live
}

/// No detection is live at `at`.
fn ended(at: i64) -> NormalizedFact {
    let mut none = fact("STRUCTURE.BREAKOUT", at);
    none.flags = BTreeMap::from([("breakout_detected".to_string(), false)]);
    none
}

fn atr(at: i64) -> NormalizedFact {
    let mut feature = fact("FEATURE.atr_14", at);
    feature.values = BTreeMap::from([("atr_14".to_string(), px(ATR))]);
    feature
}

fn bar_fact(capability: &str, end: i64, close: i64) -> NormalizedFact {
    let mut bar = fact(capability, end);
    bar.values = BTreeMap::from([
        ("open".to_string(), px(close)),
        ("high".to_string(), px(close + 50)),
        ("low".to_string(), px(close - 100)),
        ("close".to_string(), px(close)),
        ("volume".to_string(), px(1_000)),
    ]);
    bar
}

/// One scan and its bar store, planned for on crafted views.
struct Market {
    scan: ScanRuntime,
    bars: BarStore,
    seq: u64,
    delivery: u64,
    /// What the next view carries, with the quality the view reports.
    facts: BTreeMap<CapabilityId, (NormalizedFact, Quality)>,
}

impl Market {
    /// 30 daily bars ending Friday (the last one the breakout day, closing at
    /// 10 100), the `M15` bar ending at Friday's close closing at `last`, the
    /// `H1` one at `primary`; the breakout and the ATR on the view.
    fn new(active: &ActiveSet, last: i64, primary: i64) -> Market {
        let calendar = calendar();
        let mut bars = BarStore::from_capabilities(&capability::builtin())
            .with_calendar(calendar.clone())
            .expect("calendar");
        for timeframe in [Timeframe::M15, Timeframe::H1, Timeframe::W1] {
            bars = bars.with_capacity(timeframe, 16).expect("capacity");
        }
        let mut market = Market {
            scan: ScanRuntime::new(active, &capability::builtin()).expect("scan"),
            bars,
            seq: 0,
            delivery: 0,
            facts: BTreeMap::new(),
        };
        let mut date: NaiveDate = "2026-09-25".parse().expect("date");
        let mut days = Vec::new();
        while days.len() < 30 {
            if let Some(session) =
                session_interval(Timeframe::D1, calendar.as_ref(), date).expect("known")
            {
                days.push(session.end_ns);
            }
            date = date.checked_sub_days(Days::new(1)).expect("date");
        }
        days.reverse();
        for (index, end) in days.iter().enumerate() {
            let close = if index + 1 == days.len() {
                10_100
            } else {
                9_600
            };
            market.admit("OHLCV.D1", bar_fact("OHLCV.D1", *end, close));
        }
        market.admit("OHLCV.M15", bar_fact("OHLCV.M15", friday(), last));
        market.admit("OHLCV.H1", bar_fact("OHLCV.H1", friday(), primary));
        market.carry(detection(friday(), friday()), Quality::Healthy);
        market.carry(atr(friday()), Quality::Healthy);
        market
    }

    fn admit(&mut self, capability: &str, bar: NormalizedFact) {
        let end = bar.occurred_at_ns;
        assert_eq!(
            self.bars.admit(&CapabilityId(capability.into()), &bar, end),
            Ok(Admitted::Appended)
        );
    }

    /// The next views carry `fact`, reported at `quality`.
    fn carry(&mut self, fact: NormalizedFact, quality: Quality) {
        let capability = CapabilityId(
            fact.route
                .strip_prefix("r-")
                .expect("a crafted route")
                .to_string(),
        );
        self.facts.insert(capability, (fact, quality));
    }

    fn view(&mut self, now: i64) -> TruthView {
        self.delivery += 1;
        TruthView {
            market: MarketId::Kr,
            instrument: INSTRUMENT.to_string(),
            delivery_seq: self.delivery,
            decision_at_ns: now,
            session: None,
            calendar_revision: String::new(),
            session_revision: String::new(),
            semantic_config_hash: String::new(),
            clock_healthy: true,
            tape: None,
            capabilities: self
                .facts
                .iter()
                .map(|(capability, (fact, quality))| {
                    (
                        capability.clone(),
                        RuntimeCapability {
                            id: capability.clone(),
                            quality: *quality,
                            observed_at_ns: fact.occurred_at_ns,
                            revision: "r".to_string(),
                            observations: 0,
                        },
                    )
                })
                .collect(),
            facts: self
                .facts
                .iter()
                .map(|(capability, (fact, _))| {
                    (capability.clone(), std::sync::Arc::new(fact.clone()))
                })
                .collect(),
        }
    }

    fn plan(&mut self, now: i64) -> DiscoveryPlan {
        let view = self.view(now);
        DiscoveryPlanner
            .plan(
                std::slice::from_ref(&view),
                &self.bars,
                &self.scan,
                pit(now),
            )
            .expect("planned")
    }

    /// Applies a plan as the runner does: signals, Families, scenarios,
    /// closes.
    fn apply(&mut self, plan: &DiscoveryPlan, now: i64) {
        for (signal, strategy) in &plan.signals {
            let outputs = self
                .scan
                .on_signal(signal.clone(), strategy)
                .expect("signal");
            assert!(outputs.is_empty(), "{outputs:?}");
        }
        for fact in &plan.families {
            self.scan
                .on_family(&fact.instrument, fact.family, fact.at)
                .expect("family");
        }
        for (candidate, facts, at) in &plan.scenario_facts {
            assert!(matches!(
                self.scan
                    .on_scenario_facts(candidate, facts.clone(), *at)
                    .expect("attached"),
                ScenarioAttach::Attached(_)
            ));
        }
        for close in &plan.closes {
            self.scan
                .close_candidate(&close.candidate, close.why, pit(now))
                .expect("closed");
        }
    }

    /// A view the scan steps on: a discovered candidate is observed.
    fn step(&mut self, now: i64) -> Vec<ScanOutput> {
        let view = self.view(now);
        self.scan
            .on_views(
                std::slice::from_ref(&view),
                &self.bars,
                &mut self.seq,
                pit(now),
            )
            .expect("scanned")
    }

    fn open(&self) -> Vec<CandidateId> {
        self.scan
            .candidates()
            .open_for_instrument(INSTRUMENT)
            .into_iter()
            .map(|record| record.id().clone())
            .collect()
    }

    /// Plans the detection's signal at `now`, applies it and observes the
    /// candidate a minute later.
    fn observed(&mut self, now: i64) -> CandidateId {
        let plan = self.plan(now);
        assert_eq!(plan.signals.len(), 1, "{plan:?}");
        self.apply(&plan, now);
        let id = self.open()[0].clone();
        assert!(self.step(now + MINUTE).is_empty());
        assert_eq!(
            self.scan.candidates().get(&id).expect("record").state(),
            CandidateState::Observing
        );
        id
    }
}

/// Friday 15:45, after the breakout day's close.
fn after_close() -> i64 {
    kst("2026-09-25", 15, 45)
}

// ── signals ─────────────────────────────────────────────────────────────────

/// A new detection is one signal: the rule's scope and horizon, the
/// detection's instant as its event, the fact's availability and receipt,
/// the view's decision instant. The same detection delivered again signals
/// nothing — neither while its candidate is open nor after it closed — and a
/// later detection does.
#[test]
fn a_new_detection_is_one_signal_and_its_redelivery_none() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let now = after_close();
    let plan = market.plan(now);
    assert_eq!(plan.signals.len(), 1, "{plan:?}");
    let (signal, strategy) = &plan.signals[0];
    assert_eq!(strategy, S04);
    assert_eq!(signal.instrument_id().as_str(), INSTRUMENT);
    assert_eq!(signal.structural_scope(), "D1_BREAKOUT");
    assert_eq!(signal.horizon(), Horizon::Days);
    assert_eq!(
        signal.at(),
        Pit4::new(friday(), friday(), friday(), now).expect("pit4")
    );
    assert!(plan.faults.is_empty(), "{:?}", plan.faults);
    market.apply(&plan, now);
    let id = market.open()[0].clone();
    assert_eq!(id.structural_scope(), "D1_BREAKOUT");
    assert_eq!(id.discovery_epoch(), 1);

    // Delivered again, the candidate open: nothing.
    assert!(market.plan(now + MINUTE).signals.is_empty());
    // Closed, the same detection is still not a new one.
    market
        .scan
        .close_candidate(
            &id,
            CandidateTerminalReason::Superseded,
            pit(now + 2 * MINUTE),
        )
        .expect("closed");
    assert!(market.plan(now + 3 * MINUTE).signals.is_empty());
    // A new planner over the same scan answers the same: nothing is kept.
    assert!(
        DiscoveryPlanner
            .plan(
                &[market.view(now + 3 * MINUTE)],
                &market.bars,
                &market.scan,
                pit(now + 3 * MINUTE)
            )
            .expect("planned")
            .signals
            .is_empty()
    );

    // Monday's detection is new: a second epoch.
    let monday = close("2026-09-28");
    market.carry(detection(monday, monday), Quality::Healthy);
    let later = monday + MINUTE;
    let plan = market.plan(later);
    assert_eq!(plan.signals.len(), 1, "{plan:?}");
    assert_eq!(plan.signals[0].0.at().occurred_at_ns(), monday);
    market.apply(&plan, later);
    assert_eq!(market.open()[0].discovery_epoch(), 2);
}

/// Each instrument is planned on its last view: of two views of one instant,
/// the later one — here without the detection — decides, whatever order
/// they come in.
#[test]
fn the_last_view_of_an_instrument_is_the_one_planned() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let now = after_close();
    let with = market.view(now);
    market.carry(ended(friday()), Quality::Healthy);
    let without = market.view(now);
    for views in [
        vec![with.clone(), without.clone()],
        vec![without.clone(), with.clone()],
    ] {
        let plan = DiscoveryPlanner
            .plan(&views, &market.bars, &market.scan, pit(now))
            .expect("planned");
        assert!(plan.signals.is_empty(), "{plan:?}");
    }
}

// ── scenarios ───────────────────────────────────────────────────────────────

/// An observing candidate gets facts that keep the swing factory's contract,
/// attached at the planning instant, which the scan takes: the entry at the
/// breakout level (already on the tick grid); a stop on the KRX tick grid (10
/// won from 5,000 to 20,000) at least 1 ATR under the entry and at most 3.4
/// ATR under it — a base no deeper than 3 ATR, less the 0.4 ATR buffer, else
/// the level itself; no target; the expiry five trading days on at the
/// creation's local time.
#[test]
fn an_observing_candidate_gets_the_factorys_facts() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let id = market.observed(after_close());
    let now = after_close() + 2 * MINUTE;
    let plan = market.plan(now);
    assert!(
        plan.signals.is_empty() && plan.closes.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.scenario_facts.len(), 1, "{plan:?}");
    let (candidate, facts, at) = &plan.scenario_facts[0];
    assert_eq!(candidate, &id);
    assert_eq!(*at, pit(now));
    assert_eq!(facts.scenario_id, format!("SCN:{id}"));
    assert_eq!(facts.entry_price, px(LEVEL));
    let stop = facts.stop_price.expect("a stop").raw();
    assert_eq!(stop % 10, 0, "{stop}");
    assert!(
        (LEVEL - 34 * ATR / 10 - 10..=LEVEL - ATR).contains(&stop),
        "{stop}"
    );
    assert_eq!(facts.target_price, None);
    assert_eq!(facts.expiry_at_ns, kst("2026-10-02", 15, 45));
    market.apply(&plan, now);
    assert_eq!(
        market.scan.candidates().get(&id).expect("record").state(),
        CandidateState::ScenarioReady
    );
    // Ready: nothing more to plan for it.
    let again = market.plan(now + MINUTE);
    assert!(again.scenario_facts.is_empty() && again.closes.is_empty());
}

/// A factory refusal closes the observing candidate for a lost structure,
/// with the refusal's code: a last price more than 10 % above the entry is a
/// stale breakout.
#[test]
fn a_factory_refusal_closes_the_candidate_with_its_code() {
    let mut market = Market::new(&pinned(), 11_200, 10_100);
    let id = market.observed(after_close());
    let now = after_close() + 2 * MINUTE;
    let plan = market.plan(now);
    assert!(plan.scenario_facts.is_empty(), "{plan:?}");
    assert_eq!(
        plan.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::StructureLost,
            code: "STALE_BREAKOUT".to_string(),
        }]
    );
    market.apply(&plan, now);
    assert!(market.open().is_empty());
}

/// An observing candidate whose detection ended is closed for a lost
/// structure; one whose detection a later one replaced is superseded, and the
/// later detection is signalled once it closed.
#[test]
fn an_ended_or_superseded_detection_closes_an_observing_candidate() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let id = market.observed(after_close());
    let monday = close("2026-09-28");
    market.carry(ended(monday), Quality::Healthy);
    let plan = market.plan(monday + MINUTE);
    assert_eq!(
        plan.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::StructureLost,
            code: "DETECTION_ENDED".to_string(),
        }]
    );

    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let id = market.observed(after_close());
    market.carry(detection(monday, monday), Quality::Healthy);
    let now = monday + MINUTE;
    let plan = market.plan(now);
    assert!(plan.signals.is_empty(), "the candidate is still open");
    assert_eq!(
        plan.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::Superseded,
            code: "DETECTION_SUPERSEDED".to_string(),
        }]
    );
    market.apply(&plan, now);
    let next = market.plan(now + MINUTE);
    assert_eq!(next.signals.len(), 1, "{next:?}");
    assert_eq!(next.signals[0].0.at().occurred_at_ns(), monday);
}

/// A candidate still observing when its would-be scenario expires is closed
/// at its horizon: the factory's facts would expire at the decision instant.
#[test]
fn an_observing_candidate_past_its_horizon_is_closed() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let id = market.observed(after_close());
    let expiry = kst("2026-10-02", 15, 45);
    let before = market.plan(expiry - 1);
    assert_eq!(before.scenario_facts.len(), 1, "{before:?}");
    let at = market.plan(expiry);
    assert!(at.scenario_facts.is_empty());
    assert_eq!(
        at.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::HorizonExpired,
            code: "HORIZON_EXPIRED".to_string(),
        }]
    );
}

// ── Family ──────────────────────────────────────────────────────────────────

/// `FAMILY_CLASSIFIER_V0` on the primary (`H1`) close: at the breakout level
/// the Family is `F02_BREAKOUT_CONTINUATION`, one won under it `UNRESOLVED`,
/// and an ended detection `UNRESOLVED`; each is published only when it
/// differs from the one the scan holds (none held counts as `UNRESOLVED`). A
/// breakout fact the view does not report healthy classifies nothing.
#[test]
fn the_family_follows_the_primary_close_and_is_published_on_change() {
    let mut market = Market::new(&pinned(), 10_050, LEVEL);
    let now = after_close();
    let plan = market.plan(now);
    assert_eq!(plan.families.len(), 1, "{plan:?}");
    let family = &plan.families[0];
    assert_eq!(family.instrument.as_str(), INSTRUMENT);
    assert_eq!(family.family, Family::F02BreakoutContinuation);
    assert_eq!(family.at, pit(now));
    market.apply(&plan, now);
    assert!(market.plan(now + MINUTE).families.is_empty(), "no change");

    // One won under the level on the next primary bar.
    let next_bar = close("2026-09-28");
    market.admit("OHLCV.H1", bar_fact("OHLCV.H1", next_bar, LEVEL - 1));
    let later = next_bar + MINUTE;
    let plan = market.plan(later);
    assert_eq!(
        plan.families
            .iter()
            .map(|fact| fact.family)
            .collect::<Vec<_>>(),
        [Family::Unresolved]
    );
    market.apply(&plan, later);
    assert!(market.plan(later + MINUTE).families.is_empty());

    // Back at the level, but the breakout fact is stale on the view: no
    // classification at all.
    let back = close("2026-09-29");
    market.admit("OHLCV.H1", bar_fact("OHLCV.H1", back, LEVEL));
    market.carry(detection(friday(), friday()), Quality::Stale);
    assert!(market.plan(back + MINUTE).families.is_empty());
    market.carry(detection(friday(), friday()), Quality::Healthy);
    let plan = market.plan(back + 2 * MINUTE);
    assert_eq!(plan.families[0].family, Family::F02BreakoutContinuation);
    market.apply(&plan, back + 2 * MINUTE);
    // The detection ends: UNRESOLVED.
    market.carry(ended(back), Quality::Healthy);
    let plan = market.plan(back + 3 * MINUTE);
    assert_eq!(plan.families[0].family, Family::Unresolved);
}

// ── packages and faults ─────────────────────────────────────────────────────

/// Only a stepping package that pins a discovery rule is planned for: the
/// same package without the pin, and the pinned one `NO_NEW`, get nothing.
#[test]
fn a_package_without_the_pin_or_not_stepping_is_never_planned_for() {
    for active in [
        set(member(&UNPINNED, RuntimeState::Active)),
        set(member(&PINNED, RuntimeState::NoNew)),
    ] {
        let mut market = Market::new(&active, 10_050, 10_100);
        assert_eq!(market.plan(after_close()), DiscoveryPlan::default());
    }
}

/// A breakout fact that claims a detection it cannot name is a fault of the
/// instrument, never a refusal of the call: it plans nothing for it —
/// no signal, no Family.
#[test]
fn an_unreadable_breakout_is_a_fault_and_plans_nothing() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let mut broken = detection(friday(), friday());
    broken.values.remove("breakout_level");
    market.carry(broken, Quality::Healthy);
    let plan = market.plan(after_close());
    assert!(
        plan.signals.is_empty() && plan.families.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.faults.len(), 1, "{plan:?}");
    assert_eq!(plan.faults[0].scope, INSTRUMENT);
    assert_eq!(plan.faults[0].code, "BREAKOUT_UNREADABLE");
}

/// Views of another instant than the tick's refuse the call, and the runner
/// gets the refusal with its code.
#[test]
fn views_of_another_instant_refuse_the_call() {
    let mut market = Market::new(&pinned(), 10_050, 10_100);
    let now = after_close();
    let view = market.view(now);
    let mut planner = DiscoveryPlanner;
    let refused = planner
        .on_views(
            std::slice::from_ref(&view),
            &market.bars,
            &market.scan,
            pit(now + 1),
        )
        .expect_err("another instant");
    assert!(
        refused.to_string().contains("VIEW_INSTANT_MISMATCH"),
        "{refused}"
    );
}
