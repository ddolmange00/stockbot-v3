//! Golden: the discovery planner on a setup package (`composition::discovery`,
//! STR-31 WP-C, `plan/impl/STR-31-setups.md` §1-§3) — signals, scenario
//! coordinates and closes planned from crafted `STRUCTURE.SETUPS` facts.
//!
//! The package is `S04_SWING_RETEST@1.0.0` (`strategies/packages`, WP-F): the
//! rule `D1_SETUPS_RETEST_V1` with the pairs `B1_PIVOT_RETEST` and
//! `B2_FLIP_RETEST` on T4, the factory `SETUP_SCENARIO_FACTORY_V1`, trigger TF
//! `M15`. The view carries the instrument's setups fact — judged at Friday
//! 2026-09-25's close — and `FEATURE.atr_14` = 200; the store holds 30 daily
//! bars ending that Friday and one `M15` bar ending at its close.
//!
//! What is pinned here is the planner's own contract, through the real scan
//! (the factory's arithmetic is `golden_factory.rs`'s, the kernel's
//! `golden_scan_setups.rs`'s):
//!
//! * each pair of the rule the judged day names is one signal in its own
//!   scope `D1_SETUP_<SETUP>_<Tn>` with the pair's clocks; a pair of another
//!   rule's is not this package's; the same detection delivered again
//!   signals nothing;
//! * an observed candidate gets exactly the setup factory's facts for the
//!   pair's lines as published, the ATR and the trigger close;
//! * a judged day without the pair ends the candidate, a later detection of
//!   the pair supersedes it, a factory refusal closes it with its code;
//! * a day that is not judged, or a fact the view does not report healthy,
//!   decides nothing, and an unreadable fact is a fault;
//! * a setup package takes no part in the Family, and a factory that does not
//!   fit the rule's kind is a fault of the package;
//! * on `S04_SWING_RETEST@1.5.0` (`SETUP_SCENARIO_FACTORY_V2`, its last price on
//!   `OHLCV.M1`): a ready, unfilled first scenario whose D1 bar was restated
//!   after it was built is rebuilt on the attach path once (`s4`), closed when
//!   the restated day loses the pair (`s4c`), and left alone when the rebuild
//!   is the same scenario or the entry triggered or filled; each restated bar
//!   revision is composed once, and a rebuilt scenario's machine state is read
//!   off the scenario, not its revision count (lead 2026-10-27).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use chrono::{DateTime, Datelike, Days, NaiveDate, Weekday};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::indicators::AtrValue;
use stock_data::resample::session_interval;
use stock_data::screen::setups::{Timing, fact_id};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::scenario::{Horizon, ScenarioEnvelope};
use stock_domain::time::Pit4;
use stock_host::composition::derive::{
    SETUP_BUCKET_READY, SETUP_DETECTED_AT_NS, SETUP_ENTRY, SETUP_FIRED, SETUP_INVALIDATION,
    SETUP_PROXIMITY_OK, SETUPS, SETUPS_AS_OF, SETUPS_JUDGED, SETUPS_UNJUDGED, setup_key,
};
use stock_host::composition::discovery::{
    DiscoveryPlan, DiscoveryPlanner, PlannedClose, scenario_state,
};
use stock_host::composition::scan::{ScanRuntime, ScenarioAttach};
use stock_host::composition::{Admitted, BarStore, TruthView};
use stock_judge::machines::ScenarioState;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{FIRST_SCENARIO_REVISION, OrderMark, SetupInputs, setup_scenario};
use stock_strategy::registry::capability::{self, CapabilityId, RuntimeCapability};
use stock_strategy::registry::policy::{PolicyKind, PolicyRef};
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── the package ─────────────────────────────────────────────────────────────

const RETEST: &str = "S04_SWING_RETEST";
const INSTRUMENT: &str = "KRX:005930";

/// The rule's two pairs and a pair of another rule's (S04 1.5.0's box
/// breakout on T2).
const B1: (&str, Timing) = ("B1_PIVOT_RETEST", Timing::LimitAtLine);
const B2: (&str, Timing) = ("B2_FLIP_RETEST", Timing::LimitAtLine);
const A2: (&str, Timing) = ("A2_BOX_BREAKOUT", Timing::LineCross);

fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

fn verified(source: &str) -> VerifiedPackage {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(source, &ctx)
        .unwrap_or_else(|error| panic!("the package must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

/// `S04_SWING_RETEST@1.0.0` as deployed.
static PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_RETEST/1.0.0/strategy.toml"
    )))
});

/// `S04_SWING_RETEST@1.5.0` as deployed: the same rule and pairs on
/// `SETUP_SCENARIO_FACTORY_V2`, its last price on `OHLCV.M1` (`entry.price_tf`).
static PACKAGE_V2: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_RETEST/1.5.0/strategy.toml"
    )))
});

/// `S04_SWING_BREAKOUT@1.12.0` as deployed (2026-10-28): `D1_SETUPS_BREAKOUT_V2` on
/// `SETUP_SCENARIO_FACTORY_V2` — its PB-BRK pairs' first scenario is the pre-breakout line.
static PACKAGE_BRK: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.12.0/strategy.toml"
    )))
});

fn active_brk() -> ActiveSet {
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members: BTreeMap::from([(
            "S04_SWING_BREAKOUT".to_string(),
            ActiveMember {
                package_id: PACKAGE_BRK.compiled.package_hash.clone(),
                runtime_state: RuntimeState::Active,
                verified: PACKAGE_BRK.clone(),
            },
        )]),
    }
}

fn active(member: ActiveMember) -> ActiveSet {
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members: BTreeMap::from([(RETEST.to_string(), member)]),
    }
}

fn member() -> ActiveMember {
    ActiveMember {
        package_id: PACKAGE.compiled.package_hash.clone(),
        runtime_state: RuntimeState::Active,
        verified: PACKAGE.clone(),
    }
}

fn member_v2() -> ActiveMember {
    ActiveMember {
        package_id: PACKAGE_V2.compiled.package_hash.clone(),
        runtime_state: RuntimeState::Active,
        verified: PACKAGE_V2.clone(),
    }
}

// ── the market ──────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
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

fn px(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("in contract")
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
    Arc::new(TradingDaySet::kr(open, (first, last), "kr-setup-discovery").expect("calendar"))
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

/// Friday 2026-09-25's close: the judged day.
fn friday() -> i64 {
    close("2026-09-25")
}

/// Friday 15:45, after the judged day's close.
fn after_close() -> i64 {
    kst("2026-09-25", 15, 45)
}

fn fact(capability: &str, at: i64) -> NormalizedFact {
    NormalizedFact {
        provider: ProviderId::new("DERIVE").expect("provider"),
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

/// The lines of one named pair: entry and invalidation as the producer
/// publishes them (a statistic, before any tick rounding).
#[derive(Clone, Copy)]
struct Lines {
    entry: Fixed,
    invalidation: Fixed,
}

/// B1's and B2's lines: off the KRX tick grid on purpose — the planner hands
/// them to the factory as published.
fn retest_lines() -> Lines {
    Lines {
        entry: px(100_035, 1),
        invalidation: px(949_625, 2),
    }
}

/// The setups fact of the day judged at `detected_at`, republished at `at`,
/// naming `pairs`.
fn judged(detected_at: i64, at: i64, pairs: &[((&str, Timing), Lines)]) -> NormalizedFact {
    let mut setups = fact(SETUPS, at);
    setups.flags.insert(SETUPS_JUDGED.to_string(), true);
    setups
        .values
        .insert(SETUPS_AS_OF.to_string(), px(20_260_925, 0));
    for ((setup, timing), lines) in pairs {
        let id = fact_id(setup, *timing);
        let key = |field: &str| setup_key(&id, field);
        setups.values.insert(key(SETUP_ENTRY), lines.entry);
        setups
            .values
            .insert(key(SETUP_INVALIDATION), lines.invalidation);
        setups
            .values
            .insert(key(SETUP_DETECTED_AT_NS), px(detected_at, 0));
        setups.flags.insert(key(SETUP_FIRED), false);
        setups.flags.insert(key(SETUP_BUCKET_READY), true);
        setups.flags.insert(key(SETUP_PROXIMITY_OK), true);
    }
    setups
}

/// The setups fact of a window the lake does not judge.
fn unjudged(at: i64) -> NormalizedFact {
    let mut setups = fact(SETUPS, at);
    setups.flags.insert(SETUPS_JUDGED.to_string(), false);
    setups
        .values
        .insert(SETUPS_AS_OF.to_string(), px(20_260_925, 0));
    setups.codes.insert(
        SETUPS_UNJUDGED.to_string(),
        "PRICE_BREAK_UNADJUSTED:40/60".to_string(),
    );
    setups
}

fn atr(at: i64) -> NormalizedFact {
    let mut feature = fact("FEATURE.atr_14", at);
    feature.values.insert("atr_14".to_string(), px(ATR, 0));
    feature
}

fn bar_fact(capability: &str, end: i64, close: i64) -> NormalizedFact {
    let mut bar = fact(capability, end);
    bar.values = BTreeMap::from([
        ("open".to_string(), px(close, 0)),
        ("high".to_string(), px(close + 50, 0)),
        ("low".to_string(), px(close - 100, 0)),
        ("close".to_string(), px(close, 0)),
        ("volume".to_string(), px(1_000, 0)),
    ]);
    bar
}

/// One scan and its bar store, planned for on crafted views.
struct Market {
    scan: ScanRuntime,
    bars: BarStore,
    seq: u64,
    delivery: u64,
    facts: BTreeMap<CapabilityId, (NormalizedFact, Quality)>,
}

impl Market {
    /// 30 daily bars ending Friday closing at 10 050, the `M15` and `M1` bars
    /// ending at Friday's close closing at `last`; on the view the setups fact
    /// naming B1 and A2 and the ATR.
    fn new(active: &ActiveSet, last: i64) -> Market {
        let calendar = calendar();
        let mut bars = BarStore::from_capabilities(&capability::builtin())
            .with_calendar(calendar.clone())
            .expect("calendar");
        for timeframe in [Timeframe::M1, Timeframe::M15, Timeframe::H1, Timeframe::W1] {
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
        for end in &days {
            market.admit("OHLCV.D1", bar_fact("OHLCV.D1", *end, 10_050));
        }
        market.admit("OHLCV.M15", bar_fact("OHLCV.M15", friday(), last));
        market.admit("OHLCV.M1", bar_fact("OHLCV.M1", friday(), last));
        market.carry(
            judged(
                friday(),
                friday(),
                &[(B1, retest_lines()), (A2, retest_lines())],
            ),
            Quality::Healthy,
        );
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

    /// Friday's D1 bar restated: `revision` (the one after the held one),
    /// received at `at`, closing at `close` (the bars [`Market::new`] admits
    /// close at 10 050).
    fn restate_friday(&mut self, at: i64, close: i64, revision: u32) {
        let mut bar = bar_fact("OHLCV.D1", friday(), close);
        bar.available_at_ns = at;
        bar.ingested_at_ns = at;
        bar.revision = revision;
        assert_eq!(
            self.bars.admit(&CapabilityId("OHLCV.D1".into()), &bar, at),
            Ok(Admitted::Revised {
                from: revision - 1,
                to: revision
            })
        );
    }

    /// `id`'s scenario.
    fn scenario(&self, id: &CandidateId) -> ScenarioEnvelope {
        self.scan
            .candidates()
            .get(id)
            .and_then(|record| record.scenario())
            .cloned()
            .expect("a scenario")
    }

    /// B1 observed after Friday's close and its scenario attached two minutes
    /// later: the candidate and the instant it became ready.
    fn ready(&mut self) -> (CandidateId, i64) {
        let id = self.observed(after_close());
        let ready = after_close() + 2 * MINUTE;
        let plan = self.plan(ready);
        assert_eq!(plan.scenario_facts.len(), 1, "{plan:?}");
        self.apply(&plan, ready);
        let record = self.scan.candidates().get(&id).expect("record");
        assert_eq!(record.state(), CandidateState::ScenarioReady);
        assert_eq!(record.entry(), Some(EntryState::Watch));
        assert_eq!(self.scenario(&id).revision(), FIRST_SCENARIO_REVISION);
        (id, ready)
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

    /// Applies a plan as the runner does: signals, scenarios, closes, the
    /// restated bars composed.
    fn apply(&mut self, plan: &DiscoveryPlan, now: i64) {
        for (candidate, bar) in &plan.basis_composed {
            self.scan.note_basis_composed(candidate.clone(), *bar);
        }
        for (signal, strategy) in &plan.signals {
            let outputs = self
                .scan
                .on_signal(signal.clone(), strategy)
                .expect("signal");
            assert!(outputs.is_empty(), "{outputs:?}");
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

    fn open(&self) -> Vec<CandidateId> {
        self.scan
            .candidates()
            .open_for_instrument(INSTRUMENT)
            .into_iter()
            .map(|record| record.id().clone())
            .collect()
    }

    /// Plans B1's signal at `now`, applies it and observes the candidate a
    /// minute later.
    fn observed(&mut self, now: i64) -> CandidateId {
        let plan = self.plan(now);
        assert_eq!(plan.signals.len(), 1, "{plan:?}");
        self.apply(&plan, now);
        let id = self.open()[0].clone();
        let view = self.view(now + MINUTE);
        let outputs = self
            .scan
            .on_views(
                std::slice::from_ref(&view),
                &self.bars,
                &mut self.seq,
                pit(now + MINUTE),
            )
            .expect("scanned");
        assert!(outputs.is_empty(), "{outputs:?}");
        assert_eq!(
            self.scan.candidates().get(&id).expect("record").state(),
            CandidateState::Observing
        );
        id
    }
}

// ── signals ─────────────────────────────────────────────────────────────────

/// The judged day names B1 (the rule's) and A2 (another rule's): one signal,
/// B1's, in B1's own scope, of the rule's horizon, with the pair's detection
/// instant as its event and the fact's availability and receipt. Delivered
/// again, the candidate open or closed, the same detection signals nothing;
/// B2 named the next session is a second identity beside B1's, and B1
/// detected again that session is B1's second epoch once B1's first closed.
#[test]
fn each_named_pair_of_the_rule_is_one_signal_in_its_own_scope() {
    let mut market = Market::new(&active(member()), 10_050);
    let now = after_close();
    let plan = market.plan(now);
    assert!(plan.faults.is_empty(), "{:?}", plan.faults);
    assert_eq!(plan.signals.len(), 1, "{plan:?}");
    let (signal, strategy) = &plan.signals[0];
    assert_eq!(strategy, RETEST);
    assert_eq!(signal.instrument_id().as_str(), INSTRUMENT);
    assert_eq!(signal.structural_scope(), "D1_SETUP_B1_PIVOT_RETEST_T4");
    assert_eq!(signal.horizon(), Horizon::Days);
    assert_eq!(
        signal.at(),
        Pit4::new(friday(), friday(), friday(), now).expect("pit4")
    );
    market.apply(&plan, now);
    let b1 = market.open()[0].clone();
    assert_eq!(b1.structural_scope(), "D1_SETUP_B1_PIVOT_RETEST_T4");
    assert!(market.plan(now + MINUTE).signals.is_empty(), "open");
    market
        .scan
        .close_candidate(
            &b1,
            CandidateTerminalReason::Superseded,
            pit(now + 2 * MINUTE),
        )
        .expect("closed");
    assert!(
        market.plan(now + 3 * MINUTE).signals.is_empty(),
        "the same detection, closed"
    );

    let monday = close("2026-09-28");
    market.carry(
        judged(
            monday,
            monday,
            &[(B1, retest_lines()), (B2, retest_lines())],
        ),
        Quality::Healthy,
    );
    let later = monday + MINUTE;
    let plan = market.plan(later);
    let scopes: BTreeSet<&str> = plan
        .signals
        .iter()
        .map(|(signal, _)| signal.structural_scope())
        .collect();
    assert_eq!(
        scopes,
        BTreeSet::from(["D1_SETUP_B1_PIVOT_RETEST_T4", "D1_SETUP_B2_FLIP_RETEST_T4"])
    );
    assert!(
        plan.signals
            .iter()
            .all(|(signal, _)| signal.at().occurred_at_ns() == monday)
    );
    market.apply(&plan, later);
    let epochs: BTreeMap<String, u32> = market
        .open()
        .iter()
        .map(|id| (id.structural_scope().to_string(), id.discovery_epoch()))
        .collect();
    assert_eq!(
        epochs,
        BTreeMap::from([
            ("D1_SETUP_B1_PIVOT_RETEST_T4".to_string(), 2),
            ("D1_SETUP_B2_FLIP_RETEST_T4".to_string(), 1),
        ])
    );
}

// ── scenarios ───────────────────────────────────────────────────────────────

/// An observing candidate gets exactly the setup factory's facts for its
/// pair's lines as published (off the tick grid: the factory rounds), the
/// ATR on the daily bars' scale, the pair's timing and the latest `M15` close
/// — attached at the planning instant, which the scan takes. The factory's
/// own contract shows through: T4's entry rounded down onto the KRX grid, a
/// stop under the invalidation line, no target, the five-trading-day expiry.
#[test]
fn an_observing_setup_candidate_gets_the_setup_factorys_facts() {
    let mut market = Market::new(&active(member()), 10_050);
    let id = market.observed(after_close());
    let now = after_close() + 2 * MINUTE;
    let plan = market.plan(now);
    assert!(
        plan.signals.is_empty() && plan.closes.is_empty() && plan.faults.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.scenario_facts.len(), 1, "{plan:?}");
    let (candidate, facts, at) = &plan.scenario_facts[0];
    assert_eq!(candidate, &id);
    assert_eq!(*at, pit(now));

    let record = market.scan.candidates().get(&id).expect("record");
    let lines = retest_lines();
    let expected = setup_scenario(
        &PACKAGE.compiled.frozen.ir,
        record,
        &SetupInputs {
            market: MarketId::Kr,
            last_price: px(10_050, 0),
            entry: lines.entry,
            invalidation: lines.invalidation,
            detected_at_ns: friday(),
            timing: Timing::LimitAtLine,
            atr_14: AtrValue::new(ATR as f64, 0).expect("an ATR"),
        },
        calendar().as_ref(),
    )
    .expect("the factory's facts");
    assert_eq!(facts, &expected.facts);
    assert_eq!(facts.entry_price, px(10_000, 0), "T4 rounds the entry down");
    let stop = facts.stop_price.expect("a stop").raw();
    assert_eq!(stop % 10, 0, "{stop}");
    assert!(stop < 9_496, "{stop}");
    assert_eq!(facts.target_price, None);
    assert_eq!(facts.expiry_at_ns, kst("2026-10-02", 15, 45));
    market.apply(&plan, now);
    assert_eq!(
        market.scan.candidates().get(&id).expect("record").state(),
        CandidateState::ScenarioReady
    );
    let again = market.plan(now + MINUTE);
    assert!(again.scenario_facts.is_empty() && again.closes.is_empty());
}

/// A judged day that no longer names the candidate's pair ends it as a lost
/// structure with the setup factory's `SETUP_NOT_LIVE` (the factory's inputs
/// cannot say the pair is absent, so the planner raises it); a later
/// detection of the pair supersedes it, and that detection is signalled once
/// it closed.
#[test]
fn a_judged_day_without_the_pair_ends_it_and_a_later_detection_supersedes_it() {
    let monday = close("2026-09-28");
    let mut market = Market::new(&active(member()), 10_050);
    let id = market.observed(after_close());
    market.carry(
        judged(monday, monday, &[(B2, retest_lines())]),
        Quality::Healthy,
    );
    let plan = market.plan(monday + MINUTE);
    assert_eq!(
        plan.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::StructureLost,
            code: "SETUP_NOT_LIVE".to_string(),
        }]
    );

    let mut market = Market::new(&active(member()), 10_050);
    let id = market.observed(after_close());
    market.carry(
        judged(monday, monday, &[(B1, retest_lines())]),
        Quality::Healthy,
    );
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

/// A factory refusal closes the observing candidate as a lost structure with
/// the refusal's code: an invalidation line at 100 puts the hard stop at
/// 100 − ⌈0.5 × 200⌉ = 0, `DEGENERATE_STOP`. A line 20 % under the entry puts
/// the hard stop past the 8 % width cap — no refusal since 정민님 2026-11-03:
/// the scenario attaches on that stop (H 7,900) and its note says
/// `stop_over_cap=1`.
#[test]
fn a_setup_factory_refusal_closes_the_candidate_with_its_code() {
    let mut market = Market::new(&active(member()), 10_050);
    let degenerate = Lines {
        entry: px(10_000, 0),
        invalidation: px(100, 0),
    };
    market.carry(
        judged(friday(), friday(), &[(B1, degenerate)]),
        Quality::Healthy,
    );
    let id = market.observed(after_close());
    let now = after_close() + 2 * MINUTE;
    let plan = market.plan(now);
    assert!(plan.scenario_facts.is_empty(), "{plan:?}");
    assert_eq!(
        plan.closes,
        [PlannedClose {
            candidate: id,
            why: CandidateTerminalReason::StructureLost,
            code: "DEGENERATE_STOP".to_string(),
        }]
    );

    let mut market = Market::new(&active(member()), 10_050);
    let deep = Lines {
        entry: px(10_000, 0),
        invalidation: px(8_000, 0),
    };
    market.carry(judged(friday(), friday(), &[(B1, deep)]), Quality::Healthy);
    let id = market.observed(after_close());
    let plan = market.plan(now);
    assert!(plan.closes.is_empty(), "{plan:?}");
    let [(candidate, facts, _)] = plan.scenario_facts.as_slice() else {
        panic!("one scenario: {plan:?}");
    };
    assert_eq!(candidate, &id);
    assert_eq!(facts.structure_floor, Some(px(8_000, 0)));
    assert_eq!(facts.stop_price, Some(px(7_900, 0)));
    let note = plan
        .scenario_notes
        .iter()
        .find(|note| note.candidate == id)
        .expect("the wide stop's note");
    assert!(
        note.detail.contains("stop_over_cap=1 h=7900"),
        "{}",
        note.detail
    );
}

// ── a restated basis ────────────────────────────────────────────────────────

/// Friday's final statement, received at 20:20 (the US final pass's hour; the
/// rule is the lane's, not the market's).
fn restated_at() -> i64 {
    kst("2026-09-25", 20, 20)
}

/// B1's lines as the judged day reads them on the restated bar: E 10 053.5
/// (10 050 on the KRX grid, T4 down), X 9 546.25.
fn restated_lines() -> Lines {
    Lines {
        entry: px(100_535, 1),
        invalidation: px(954_625, 2),
    }
}

/// Lead 2026-10-27 (`discovery/scenario.rs` "A restated basis"): B1's first
/// scenario was built at 15:47 on Friday's bar as first stated. The judged day
/// re-derived with other lines while the bar stands revises nothing (the
/// ordinary machinery leaves a ready scenario alone). Friday's bar restated at
/// 20:20, the next pass rebuilds the scenario on the attach path — the same
/// candidate and scenario id, revision 2, E 10 050, its note
/// `cause=D1_BASIS_REVISED` — which the scan takes as the next revision
/// (`on_scenario_revision`), the entry still WATCH and the ready instant
/// unchanged, its machine state `Own` (B1 is no PB-BRK pair: the scenario as
/// composed, though at revision 2); the pass after composes and revises
/// nothing more.
#[test]
fn a_restated_d1_bar_rebuilds_an_unfilled_first_scenario_once() {
    let mut market = Market::new(&active(member_v2()), 10_050);
    let (id, ready) = market.ready();
    let first = market.scenario(&id);
    assert_eq!(first.coordinates().entry(), px(10_000, 0));

    market.carry(
        judged(friday(), restated_at() - MINUTE, &[(B1, restated_lines())]),
        Quality::Healthy,
    );
    let plan = market.plan(restated_at() - MINUTE / 2);
    assert!(
        plan.scenario_revisions.is_empty() && plan.closes.is_empty(),
        "the bar stands: {plan:?}"
    );

    market.restate_friday(restated_at(), 10_100, 1);
    let now = restated_at() + MINUTE;
    let plan = market.plan(now);
    assert!(
        plan.closes.is_empty() && plan.scenario_facts.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.basis_composed, [(id.clone(), (friday(), 1))]);
    assert_eq!(plan.scenario_revisions.len(), 1, "{plan:?}");
    let (candidate, facts, at) = &plan.scenario_revisions[0];
    assert_eq!(candidate, &id);
    assert_eq!(*at, pit(now));
    assert_eq!(facts.scenario_id, first.scenario_id());
    assert_eq!(facts.entry_price, px(10_050, 0));
    assert_ne!(facts.structure_floor, first.coordinates().structure_floor());
    let note = plan
        .scenario_notes
        .iter()
        .find(|note| &note.candidate == candidate)
        .expect("the rebuild's note");
    assert!(
        note.detail.ends_with(&format!(
            "revision={} cause=D1_BASIS_REVISED",
            FIRST_SCENARIO_REVISION + 1
        )),
        "{}",
        note.detail
    );

    assert!(matches!(
        market
            .scan
            .on_scenario_revision(candidate, facts.clone(), *at)
            .expect("revised"),
        ScenarioAttach::Attached(_)
    ));
    let revised = market.scenario(&id);
    assert_eq!(revised.revision(), FIRST_SCENARIO_REVISION + 1);
    assert_eq!(revised.coordinates().entry(), px(10_050, 0));
    market.apply(&plan, now);
    let record = market.scan.candidates().get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.ready_at_ns(), Some(ready));
    assert_eq!(
        scenario_state(record, &PACKAGE_V2.compiled.frozen.ir),
        ScenarioState::Own,
        "read off the scenario, not its revision count"
    );

    let again = market.plan(now + MINUTE);
    assert!(
        again.scenario_revisions.is_empty()
            && again.closes.is_empty()
            && again.basis_composed.is_empty(),
        "rebuilt once: {again:?}"
    );
}

/// A restated bar whose rebuild is the scenario already held — the judged
/// day's lines as they were, the bar's close unchanged — revises and closes
/// nothing, and is composed once (lead 2026-10-27, the tick's latency): the
/// plan hands the bar revision to the scan, and the next passes compose
/// nothing. A later revision of the bar is composed once again.
#[test]
fn a_restated_bar_that_rebuilds_the_same_scenario_revises_nothing_and_composes_once() {
    let mut market = Market::new(&active(member_v2()), 10_050);
    let (id, _) = market.ready();
    let first = market.scenario(&id);
    market.restate_friday(restated_at(), 10_050, 1);
    let now = restated_at() + MINUTE;
    let plan = market.plan(now);
    assert!(
        plan.scenario_revisions.is_empty() && plan.closes.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.basis_composed, [(id.clone(), (friday(), 1))]);
    market.apply(&plan, now);
    for pass in 1..=3 {
        let again = market.plan(now + pass * MINUTE);
        assert!(
            again.basis_composed.is_empty()
                && again.scenario_revisions.is_empty()
                && again.closes.is_empty(),
            "pass {pass} composes nothing: {again:?}"
        );
    }
    assert_eq!(market.scenario(&id), first);

    let later = restated_at() + 10 * MINUTE;
    market.restate_friday(later, 10_050, 2);
    let plan = market.plan(later + MINUTE);
    assert_eq!(plan.basis_composed, [(id.clone(), (friday(), 2))]);
    assert!(plan.scenario_revisions.is_empty(), "{plan:?}");
    market.apply(&plan, later + MINUTE);
    assert!(market.plan(later + 2 * MINUTE).basis_composed.is_empty());
    assert_eq!(market.scenario(&id), first);
}

/// 2026-10-28 (the pre-breakout entry, coordinator's follow-up): A2 on S04 1.12.0, its lines E
/// 10 103.5 (the pivot 10 110, T2 up) and X 9 496.25 (9 490), ATR 200, Friday's closes 10 050 under
/// the pivot. Its first scenario is the pre-breakout line — `E` = 10 110 − 200 = 9 910, X 9 490,
/// `SCENARIO_PRE_BREAKOUT` (PB_BRK on T4, `from_entry` 10 110) — the pair's own (`Own`).
///
/// Monday closes 10 200, over the pivot, with the scenario's DAY limit out (`ORDER_PENDING`, no
/// fill): the machine revises nothing — the limit stays at 9 910, nothing chases the breakout. The
/// order ends unfilled at the close (`WATCH`, `ENTRY_ORDER_ENDED_UNFILLED`): the next pass revises
/// the pair to PB-BRK-PB (`s1`, `cause=BRK_TO_BRK_PB`) — the breakout read over the pivot, not over
/// 9 910 — `E` the pivot 10 110 (under Monday's close: a pullback limit, no chase), X its breakout
/// band 10 010 × (1 − 50 bp) → 9 950 moved 1 D1 ATR under E (9 910), H 9 860, no support; its machine
/// state `BrkPb`. A runner tick applies discovery's revisions before its planning pass
/// (`Runner::tick` ⑥ then the pass), so a batch tick places the revised limit, not the old one.
#[test]
fn a_pre_breakout_scenario_moves_to_brk_pb_on_a_close_over_its_pivot_once_its_order_is_gone() {
    let brk_lines = Lines {
        entry: px(101_035, 1),
        invalidation: px(949_625, 2),
    };
    let mut market = Market::new(&active_brk(), 10_050);
    market.carry(
        judged(friday(), friday(), &[(A2, brk_lines)]),
        Quality::Healthy,
    );
    let (id, _) = market.ready();
    let first = market.scenario(&id);
    let coordinates = first.coordinates();
    assert_eq!(coordinates.entry(), px(9_910, 0));
    assert_eq!(coordinates.structure_floor(), Some(px(9_490, 0)));
    assert_eq!(
        coordinates.support(),
        Some(&stock_domain::scenario::SupportRevision {
            cause: stock_domain::scenario::SupportRevision::PRE_BREAKOUT.to_owned(),
            playbook: "PB_BRK".to_owned(),
            timing: "T4_LIMIT_AT_LINE".to_owned(),
            from_entry: px(10_110, 0),
            depth: 1,
        })
    );
    assert_eq!(coordinates.breakout_line(), px(10_110, 0));
    let ir = &PACKAGE_BRK.compiled.frozen.ir;
    let record = market.scan.candidates().get(&id).expect("record");
    assert_eq!(scenario_state(record, ir), ScenarioState::Own);

    // The scenario's DAY limit is out (WATCH → ARMED → TRIGGERED → ORDER_PENDING).
    let ready_snapshot = market.scan.snapshot();
    let mut snapshot = ready_snapshot.clone();
    let pending = snapshot
        .records
        .iter_mut()
        .find(|record| record.id == id)
        .expect("the record");
    pending.entry = Some(EntryState::OrderPending);
    pending.revision += 3;
    pending.last_step_at_ns = Some(kst("2026-09-28", 8, 30));
    pending.order = Some(OrderMark {
        intent_id: "intent-pre-breakout".to_string(),
        at_ns: kst("2026-09-28", 8, 30),
    });
    market.scan =
        ScanRuntime::restore(&active_brk(), &capability::builtin(), snapshot).expect("restored");

    // Monday closes over the pivot; the limit was not filled.
    market.admit(
        "OHLCV.D1",
        bar_fact("OHLCV.D1", close("2026-09-28"), 10_200),
    );
    let plan = market.plan(kst("2026-09-28", 15, 45));
    assert!(
        plan.scenario_revisions.is_empty() && plan.closes.iter().all(|close| close.candidate != id),
        "the order is out: no revision, no chase: {plan:?}"
    );
    assert_eq!(market.scenario(&id), first);

    // The DAY order ended unfilled at the close: back to WATCH (ORDER_PENDING → WATCH).
    let mut snapshot = ready_snapshot;
    let watching = snapshot
        .records
        .iter_mut()
        .find(|record| record.id == id)
        .expect("the record");
    watching.entry = Some(EntryState::Watch);
    watching.revision += 4;
    watching.last_step_at_ns = Some(close("2026-09-28"));
    market.scan =
        ScanRuntime::restore(&active_brk(), &capability::builtin(), snapshot).expect("restored");
    let now = kst("2026-09-28", 16, 0);
    let plan = market.plan(now);
    assert!(
        plan.closes.iter().all(|close| close.candidate != id),
        "{plan:?}"
    );
    assert_eq!(plan.scenario_revisions.len(), 1, "{plan:?}");
    let (candidate, facts, at) = &plan.scenario_revisions[0];
    assert_eq!(candidate, &id);
    assert_eq!(facts.scenario_id, first.scenario_id());
    assert_eq!(
        facts.entry_price,
        px(10_110, 0),
        "the pivot, under the close"
    );
    assert!(facts.entry_price.raw() < 10_200, "no chase");
    assert_eq!(facts.structure_floor, Some(px(9_910, 0)));
    assert_eq!(facts.stop_price, Some(px(9_860, 0)));
    assert_eq!(facts.support, None, "PB-BRK-PB is the pair's own");
    let note = plan
        .scenario_notes
        .iter()
        .find(|note| &note.candidate == candidate)
        .expect("the revision's note");
    assert!(
        note.detail.ends_with(&format!(
            "revision={} cause=BRK_TO_BRK_PB",
            FIRST_SCENARIO_REVISION + 1
        )),
        "{}",
        note.detail
    );
    assert!(matches!(
        market
            .scan
            .on_scenario_revision(candidate, facts.clone(), *at)
            .expect("revised"),
        ScenarioAttach::Attached(_)
    ));
    let record = market.scan.candidates().get(&id).expect("record");
    assert_eq!(scenario_state(record, ir), ScenarioState::BrkPb);
}

/// A `STRUCTURE.CONFLUENCE` fact at `at` stating the support bands `(k, lo, hi, strength × 1000,
/// state, tfs)`.
fn confluence(at: i64, bands: &[(u8, i64, i64, i64, &str, &str)]) -> NormalizedFact {
    let mut stated = fact("STRUCTURE.CONFLUENCE", at);
    for (k, lo, hi, strength, state, tfs) in bands {
        let key = |field: &str| format!("sup{k}_{field}");
        stated.values.insert(key("lo"), px(*lo, 0));
        stated.values.insert(key("hi"), px(*hi, 0));
        stated.values.insert(key("strength"), px(*strength, 3));
        stated.values.insert(key("evidence_n"), px(3, 0));
        stated.codes.insert(key("state"), (*state).to_string());
        stated.codes.insert(key("tfs"), (*tfs).to_string());
    }
    stated
}

/// OVERHAUL-1103 O-5 (정민님 2026-11-03: a wide stop is recorded and sized by the 1R, never
/// reshaped): the A2 pair of [`a_pre_breakout_scenario_moves_to_brk_pb_on_a_close_over_its_pivot_once_its_order_is_gone`]
/// on S04 1.12.0 (the weekly stop rule, cushion 0.25 ATR, the 20 % cap), the level engine stating
/// a weak band 9,400–9,500 (2.000) within reach and a strong one 7,000–7,500 (6.000 D1) far under.
/// `H` sits under the strong one: X ⌊6,965⌋₁₀ = 6,960, H 6,910 — 30.3 % of the pre-breakout `E`
/// 9,910, 31.6 % of the pivot 10,110. Before, the attach turned such a breakout into a support
/// pullback (`SCENARIO_BREAKOUT_TO_SUPPORT`, PB-PULL on T4), and a pair it did not turn lost its
/// BRK → BRK-PB move silently (the factory's PB-PULL answer dropped). Now the first scenario is
/// the pair's own pre-breakout line, its width recorded, and Monday's close over the pivot moves
/// it to PB-BRK-PB (`s1`) on the same `X`, `stop_over_cap=1` on the note.
#[test]
fn a_breakout_over_its_cap_keeps_its_scenario_and_moves_to_brk_pb() {
    let brk_lines = Lines {
        entry: px(101_035, 1),
        invalidation: px(949_625, 2),
    };
    let mut market = Market::new(&active_brk(), 10_050);
    market.carry(
        judged(friday(), friday(), &[(A2, brk_lines)]),
        Quality::Healthy,
    );
    market.carry(
        confluence(
            friday(),
            &[
                (1, 9_400, 9_500, 2_000, "TESTED", "D1"),
                (2, 7_000, 7_500, 6_000, "TESTED", "D1"),
            ],
        ),
        Quality::Healthy,
    );
    let (id, _) = market.ready();
    let first = market.scenario(&id);
    let coordinates = first.coordinates();
    assert_eq!(
        (
            coordinates.entry(),
            coordinates.structure_floor(),
            coordinates.stop()
        ),
        (px(9_910, 0), Some(px(6_960, 0)), Some(px(6_910, 0)))
    );
    assert_eq!(
        coordinates.support().map(|support| support.cause.as_str()),
        Some(stock_domain::scenario::SupportRevision::PRE_BREAKOUT),
        "the pair's own scenario, no support pullback"
    );
    let ir = &PACKAGE_BRK.compiled.frozen.ir;
    let record = market.scan.candidates().get(&id).expect("record");
    assert_eq!(scenario_state(record, ir), ScenarioState::Own);

    // Monday closes over the pivot, the candidate at WATCH: s1.
    market.admit(
        "OHLCV.D1",
        bar_fact("OHLCV.D1", close("2026-09-28"), 10_200),
    );
    let plan = market.plan(kst("2026-09-28", 16, 0));
    assert!(
        plan.faults
            .iter()
            .all(|fault| fault.code != "SCENARIO_REVISION_REFUSED"),
        "{plan:?}"
    );
    assert!(
        plan.closes.iter().all(|close| close.candidate != id),
        "{plan:?}"
    );
    assert_eq!(plan.scenario_revisions.len(), 1, "{plan:?}");
    let (candidate, facts, at) = &plan.scenario_revisions[0];
    assert_eq!(candidate, &id);
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(10_110, 0), Some(px(6_960, 0)), Some(px(6_910, 0)))
    );
    assert_eq!(facts.support, None, "PB-BRK-PB is the pair's own");
    let note = plan
        .scenario_notes
        .iter()
        .find(|note| &note.candidate == candidate)
        .expect("the revision's note");
    assert_eq!(note.code, "PB_BRK_PB");
    assert!(
        note.detail.contains(" stop_over_cap=1")
            && note.detail.ends_with(&format!(
                "revision={} cause=BRK_TO_BRK_PB",
                FIRST_SCENARIO_REVISION + 1
            )),
        "{}",
        note.detail
    );
    assert!(matches!(
        market
            .scan
            .on_scenario_revision(candidate, facts.clone(), *at)
            .expect("revised"),
        ScenarioAttach::Attached(_)
    ));
    let record = market.scan.candidates().get(&id).expect("record");
    assert_eq!(scenario_state(record, ir), ScenarioState::BrkPb);
}

/// A triggered or filled candidate is never rebuilt: the restated bar and
/// the judged day's new lines leave its scenario — the `X` the lot froze —
/// as it was, with no revision and no close.
#[test]
fn a_restated_bar_leaves_a_triggered_or_filled_candidates_scenario_alone() {
    // Each with the entry moves that reach it counted in the record's revision (WATCH → ARMED →
    // TRIGGERED, then ORDER_PENDING → ACTIVE), as the registry's restore requires.
    for (entry, moves, order) in [
        (EntryState::Triggered, 2, None),
        (
            EntryState::Active,
            4,
            Some(OrderMark {
                intent_id: "intent-b1".to_string(),
                at_ns: after_close() + 3 * MINUTE,
            }),
        ),
    ] {
        let mut market = Market::new(&active(member_v2()), 10_050);
        let (id, _) = market.ready();
        let first = market.scenario(&id);
        let mut snapshot = market.scan.snapshot();
        let record = snapshot
            .records
            .iter_mut()
            .find(|record| record.id == id)
            .expect("the record");
        record.entry = Some(entry);
        record.revision += moves;
        record.last_step_at_ns = Some(after_close() + 3 * MINUTE);
        record.order = order;
        market.scan = ScanRuntime::restore(&active(member_v2()), &capability::builtin(), snapshot)
            .expect("restored");

        market.carry(
            judged(friday(), restated_at(), &[(B1, restated_lines())]),
            Quality::Healthy,
        );
        market.restate_friday(restated_at(), 10_100, 1);
        let plan = market.plan(restated_at() + MINUTE);
        assert!(
            plan.basis_composed.is_empty()
                && plan.scenario_revisions.is_empty()
                && plan.closes.iter().all(|close| close.candidate != id),
            "{entry:?}: {plan:?}"
        );
        assert_eq!(market.scenario(&id), first, "{entry:?}");
        assert_eq!(
            market.scenario(&id).coordinates().structure_floor(),
            first.coordinates().structure_floor()
        );
    }
}

/// The restated day no longer names B1: the rebuild loses the structure and
/// the candidate closes `STRUCTURE_LOST`
/// (`SCENARIO_REVISION_REFUSED:SETUP_NOT_LIVE`, `s4c`). The same judged day
/// on a bar that stands closes nothing — a ready scenario is not re-composed.
#[test]
fn a_restated_bar_that_loses_the_pair_closes_the_candidate() {
    let mut market = Market::new(&active(member_v2()), 10_050);
    let (id, _) = market.ready();
    market.carry(
        judged(friday(), restated_at() - MINUTE, &[(B2, retest_lines())]),
        Quality::Healthy,
    );
    let plan = market.plan(restated_at() - MINUTE / 2);
    assert!(
        plan.closes.is_empty() && plan.scenario_revisions.is_empty(),
        "the bar stands: {plan:?}"
    );

    market.restate_friday(restated_at(), 10_100, 1);
    let plan = market.plan(restated_at() + MINUTE);
    assert!(plan.scenario_revisions.is_empty(), "{plan:?}");
    assert_eq!(plan.basis_composed, [(id.clone(), (friday(), 1))]);
    assert_eq!(
        plan.closes
            .iter()
            .filter(|close| close.candidate == id)
            .cloned()
            .collect::<Vec<_>>(),
        [PlannedClose {
            candidate: id.clone(),
            why: CandidateTerminalReason::StructureLost,
            code: "SCENARIO_REVISION_REFUSED:SETUP_NOT_LIVE".to_string(),
        }]
    );
}

// ── what decides nothing ────────────────────────────────────────────────────

/// A window the lake does not judge, and a fact the view does not report
/// healthy, decide nothing: no signal, no scenario, no close, no fault — the
/// observing candidate waits.
#[test]
fn an_unjudged_or_unhealthy_day_decides_nothing() {
    let mut market = Market::new(&active(member()), 10_050);
    let id = market.observed(after_close());
    let monday = close("2026-09-28");
    for (fact, quality) in [
        (unjudged(monday), Quality::Healthy),
        (
            judged(monday, monday, &[(B2, retest_lines())]),
            Quality::Stale,
        ),
    ] {
        market.carry(fact, quality);
        let plan = market.plan(monday + MINUTE);
        assert_eq!(plan, DiscoveryPlan::default(), "{plan:?}");
        assert_eq!(
            market.scan.candidates().get(&id).expect("record").state(),
            CandidateState::Observing
        );
    }
}

/// A setups fact the planner cannot read — a named pair without its
/// invalidation line, or a judged fact without `setups_judged` — is a fault of
/// the instrument and plans nothing for it.
#[test]
fn an_unreadable_setups_fact_is_a_fault_and_plans_nothing() {
    let mut without_line = judged(friday(), friday(), &[(B1, retest_lines())]);
    without_line
        .values
        .remove(&setup_key(&fact_id(B1.0, B1.1), SETUP_INVALIDATION));
    let mut without_flag = judged(friday(), friday(), &[(B1, retest_lines())]);
    without_flag.flags.remove(SETUPS_JUDGED);
    for broken in [without_line, without_flag] {
        let mut market = Market::new(&active(member()), 10_050);
        market.carry(broken, Quality::Healthy);
        let plan = market.plan(after_close());
        assert!(
            plan.signals.is_empty() && plan.families.is_empty(),
            "{plan:?}"
        );
        assert_eq!(plan.faults.len(), 1, "{plan:?}");
        assert_eq!(plan.faults[0].scope, INSTRUMENT);
        assert_eq!(plan.faults[0].code, "SETUPS_UNREADABLE");
    }
}

// ── Family and packages ─────────────────────────────────────────────────────

/// A setup package takes no part in the Family: a live breakout on the view
/// classifies nothing for it.
#[test]
fn a_setup_package_gets_no_family() {
    let mut market = Market::new(&active(member()), 10_050);
    let mut breakout = fact("STRUCTURE.BREAKOUT", friday());
    breakout.values = BTreeMap::from([
        ("breakout_level".to_string(), px(10_000, 0)),
        ("detected_at_ns".to_string(), px(friday(), 0)),
    ]);
    breakout.codes =
        BTreeMap::from([("breakout_detector".to_string(), "MOMENTUM_52W".to_string())]);
    breakout.flags = BTreeMap::from([("breakout_detected".to_string(), true)]);
    market.carry(breakout, Quality::Healthy);
    let plan = market.plan(after_close());
    assert!(plan.families.is_empty(), "{plan:?}");
    assert_eq!(plan.signals.len(), 1, "B1 only: {plan:?}");
}

/// A setup rule beside a swing factory is a fault of the package, which is
/// not planned for: no candidate of it could get a scenario. (The compiler
/// refuses such a package; the IR is edited after compiling to reach the
/// planner's own guard — or the scan's, if it refuses the package first.)
#[test]
fn a_factory_that_does_not_fit_the_rule_is_a_package_fault() {
    let mut misfit = member();
    misfit.verified.compiled.frozen.ir.scenario.policy_refs = vec![PolicyRef {
        id: "SWING_SCENARIO_FACTORY_V2".to_string(),
        version: "1.0.0".to_string(),
        kind: PolicyKind::Scenario,
    }];
    let misfit = active(misfit);
    if let Err(refusal) = ScanRuntime::new(&misfit, &capability::builtin()) {
        let text = refusal.to_string();
        assert!(
            text.contains("FACTORY") || text.contains("factory"),
            "the scan refuses the package for its factory: {text}"
        );
        return;
    }
    let mut market = Market::new(&misfit, 10_050);
    let plan = market.plan(after_close());
    assert!(
        plan.signals.is_empty() && plan.scenario_facts.is_empty() && plan.closes.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.faults.len(), 1, "{plan:?}");
    assert_eq!(plan.faults[0].scope, RETEST);
    assert_eq!(plan.faults[0].code, "FACTORY_RULE_MISMATCH");
}
