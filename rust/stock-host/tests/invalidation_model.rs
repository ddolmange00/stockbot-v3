//! Golden: the `STRATEGY.md` §4-1 invalidation model in the runner (PLAN
//! STR-27) — `S04_SWING_BREAKOUT@1.3.0` (`SWING_PM_V3`,
//! `SWING_SCENARIO_FACTORY_V2`, `SWING_INVALIDATION_LADDER_V1`) through the
//! planner (`composition::plan`) and position management
//! (`composition::manage`).
//!
//! New semantics: every figure is computed by hand beside its test; nothing
//! here is pinned to a Python original (the legacy had no X/H model).
//!
//! # The hand-computed plan
//!
//! KRW at scale 0. NAV 20,000,000 → 1R = 0.5 % = 100,000 (no target: `rr`
//! ×1.0, every other axis neutral). The candidate waits under its trigger
//! 10,200; its invalidation line X = 9,800 (the base zone's low) and hard stop
//! H = 9,600 (X − 0.5 × ATR 400); the book is 9,990 / 10,000.
//!
//! | figure | value |
//! |---|---|
//! | starter limit | the ask, 10,000 (below the trigger, inside the 300 bp band) |
//! | width | (10,200 − 9,600) / 10,200 = 5.9 % of the anchor, under the package's 8 % |
//! | legs (ATR 400, supports 9,950 · 9,850) | max(9,950, 10,000 − 200) = 9,950 · max(9,850, 10,000 − 400) = 9,850 — both above X |
//! | main | 10,200 × 1.03 = 10,506 → tick 10 → 10,500 |
//! | weights (four tranches) | 3 · 2 · 2 · 2 |
//! | D = Σ w (p − H) | 3 × 400 + 2 × 900 + 2 × 350 + 2 × 250 = 4,200 |
//! | S = Σ w p | 30,000 + 21,000 + 19,900 + 19,700 = 90,600 |
//! | notional cap | 20 % = 4,000,000 → B' = min(100,000, floor(4,000,000 × 4,200 / 90,600) = 185,430) = 100,000 |
//! | quantities | starter floor(300,000 / 4,200) = 71 · main, leg2, leg3 floor(200,000 / 4,200) = 47 |
//! | Σ q (p − H) | 28,400 + 42,300 + 16,450 + 11,750 = 98,900 ≤ 1R |
//! | planned average | (710,000 + 493,500 + 467,650 + 462,950) / 212 = 2,134,100 / 212; (avg − H) × 212 = 98,900 |
//! | fee budget | ceil(710,000 × 0.015 %) + (71 − 1) = 107 + 70 = 177 |
//! | conditional claim | 47 × (10,500 + 9,950 + 9,850) = 1,424,100 |

#[path = "support/entry_gate.rs"]
mod entry_gate;
#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{MarketCalendar, SessionState, TradingDaySet};
use stock_data::cost::KrCostModel;
use stock_domain::candidate::{CandidateId, CandidateState};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::{AccountKey, FeeSchedule, OrderEvent, PreflightQuote};
use stock_features::{OpenEstimate, OpenEstimateGap, OpenEstimateSource};
use stock_host::composition::manage::{
    AccountGates, CancelReason, CandidateMove, Cause, EntryOpening, ExecutionFact, ForecastContext,
    HoldReason, InstrumentGates, LadderOrigin, LotLinesOutcome, LotLinesRequest, ManageBatch,
    ManageGates, ManageOutput, ManageRuntime, Mark, NoteKind, PlannedRung, QuoteState, StarterPlan,
    StopRaiseOutcome, StopRaiseRequest, TicketLine, TicketLines, ViState, line_qty,
    stop_lines_in_force, x_broken,
};
use stock_host::composition::manage::{EXIT_QUOTE_FALLBACK, EXIT_QUOTE_WAIT_NS};
use stock_host::composition::plan::{
    GateInput, InstrumentFacts, MacroDial, PlanAccount, PlanBatch, PlanInput, PlanMarket,
    PlanPolicy, SUPPORTS_NO_KEY_LEVELS, SUPPORTS_UNSTATED, SetupCapital, SizingContext,
    StarterBatch, StarterDraft, StarterInput, plan, plan_starters, starter_draft, starter_lot_id,
};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::execution::{ExecutionPlan, KillView};
use stock_position::arbitration::{AccountId, AccountSnapshot};
use stock_position::{FillId, OrderId, PositionPhase, Purpose, RungKind, RungStatus, Side};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::event::EventId;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::swing_ladder::StarterGrade;
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── the package ─────────────────────────────────────────────────────────────

const S04: &str = "S04_SWING_BREAKOUT";
const VERSION: &str = "1.3.0";

/// `S04_SWING_BREAKOUT@1.3.0`, compiled and re-verified the way activation
/// does.
static PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| verified(&source()));

/// 1.3.0 confirming a break of X on two closes in a row, not one.
static TWO_CLOSES: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source = source();
    let two = source.replacen(
        "invalidation_confirm_bars = 1 ",
        "invalidation_confirm_bars = 2 ",
        1,
    );
    assert_ne!(two, source, "the key is in the package");
    verified(&two)
});

fn source() -> String {
    include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml")
        .replace("\r\n", "\n")
}

fn verified(source: &str) -> VerifiedPackage {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(source, &ctx)
        .unwrap_or_else(|error| panic!("1.3.0 must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

fn active() -> ActiveSet {
    active_of(LazyLock::force(&PACKAGE))
}

fn active_of(package: &VerifiedPackage) -> ActiveSet {
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members: BTreeMap::from([(
            S04.to_owned(),
            ActiveMember {
                package_id: package.compiled.package_hash.clone(),
                runtime_state: RuntimeState::Active,
                verified: package.clone(),
            },
        )]),
    }
}

// ── numbers and time ────────────────────────────────────────────────────────

const ACCOUNT: &str = "KR-ACCT-1";
const INSTRUMENT: &str = "KRX:005930";
const REVISION: u64 = 7;
const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const DAY: i64 = 24 * 60 * MINUTE;
const TRIGGER: i64 = 10_200;
const X: i64 = 9_800;
const H: i64 = 9_600;
const NAV: i64 = 20_000_000;
const STARTER_QTY: i64 = 71;

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

/// 2026-09-`day` at `h:m:s` KST (the 22nd is a Tuesday).
fn kst_on(day: u32, h: u32, m: u32, s: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .with_ymd_and_hms(2026, 9, day, h, m, s)
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn kst(h: u32, m: u32, s: u32) -> i64 {
    kst_on(22, h, m, s)
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit")
}

/// Every weekday of 2026-09 … 2026-12 is a KR trading day.
fn calendar() -> TradingDaySet {
    let start = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
    let end = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
    TradingDaySet::new(
        MarketId::Kr,
        start
            .iter_days()
            .take_while(|day| *day <= end)
            .filter(|day| day.weekday().number_from_monday() <= 5)
            .collect(),
        Default::default(),
        Default::default(),
        (start, end),
        "x-model-fixture-v1",
    )
    .expect("calendar")
}

fn candidate() -> CandidateId {
    CandidateId::new(INSTRUMENT, S04, VERSION, "BASE", Horizon::Days, 1).expect("candidate")
}

/// The X/H scenario: trigger 10,200, H `stop`, X 9,800, `target`.
fn scenario_with(at: i64, stop: i64, target: Option<i64>) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        "SCN-1".to_owned(),
        1,
        candidate(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        ScenarioCoordinates::new(
            price(TRIGGER),
            Some(price(stop)),
            target.map(price),
            "await_break_accept".to_owned(),
            at + 5 * DAY,
        )
        .expect("coordinates")
        .with_structure_floor(price(X))
        .expect("X above H"),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "invalidation_line_close_break".to_owned(),
        }],
        "1.0.0".to_owned(),
        Vec::new(),
    )
    .expect("scenario")
}

fn scenario(at: i64) -> ScenarioEnvelope {
    scenario_with(at, H, None)
}

fn record(at: i64, entry: EntryState, envelope: ScenarioEnvelope) -> CandidateRecordWire {
    CandidateRecordWire {
        id: candidate(),
        state: CandidateState::ScenarioReady,
        discovery_axis: DiscoveryAxis::Structural,
        created: pit(at - DAY),
        revision: 6,
        observing_at_ns: Some(at - DAY),
        scenario: Some(envelope),
        ready_at_ns: Some(at - DAY),
        entry: Some(entry),
        last_step_at_ns: Some(at - MINUTE),
        decision: None,
        last_why_not: None,
        order: None,
        terminal: None,
    }
}

fn book(at: i64) -> PreflightQuote {
    PreflightQuote::new(
        price(9_990),
        price(10_000),
        shares(1_000),
        shares(1_000),
        at - NS,
        Quality::Healthy,
    )
    .expect("quote")
}

fn facts(at: i64, quote: Option<PreflightQuote>) -> InstrumentFacts {
    InstrumentFacts {
        market: MarketId::Kr,
        session: Some(SessionState::Regular),
        session_after_lead: Some(SessionState::Regular),
        pre_open_orders: false,
        last_market_event_ns: Some(at - NS),
        quote,
        adv_turnover: None,
        sector: None,
        family: Some(Family::F02BreakoutContinuation),
        hidden_gem_grade: None,
        sizing: SizingContext::default(),
        macro_window: MacroDial::Inactive,
        price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
        broker_band: None,
        zones: Err("NO_CONFLUENCE_FACT"),
        zones_as_of_ns: None,
    }
}

fn account() -> PlanAccount {
    PlanAccount {
        account: AccountKey::new(ACCOUNT, MarketId::Kr).expect("account"),
        snapshot: AccountSnapshot::new(
            AccountId::new(ACCOUNT).expect("account id"),
            REVISION,
            money(NAV),
            money(0),
            Vec::new(),
        )
        .expect("snapshot"),
        kill: KillView::Absent,
        kill_scopes: Default::default(),
        paused: false,
        clock_blocks_new_risk: false,
        draining: false,
        occupied_instruments: BTreeSet::new(),
        registered_intents: BTreeSet::new(),
        capital_base_evidence: Vec::new(),
    }
}

fn policy() -> PlanPolicy {
    PlanPolicy::v1(
        FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees")),
        60 * NS,
    )
    .expect("policy")
}

fn numbers(link: &TapeLink) -> BTreeMap<String, i128> {
    link.item
        .numeric()
        .iter()
        .map(|n| (n.label().to_owned(), n.raw()))
        .collect()
}

// ── planning: the starter ───────────────────────────────────────────────────

struct Starter {
    at: i64,
    stop: i64,
    supports: Vec<i128>,
    supports_absent: Option<&'static str>,
    package: &'static VerifiedPackage,
}

impl Starter {
    fn new() -> Starter {
        Starter {
            at: kst(10, 0, 0),
            stop: H,
            supports: vec![9_950, 9_850],
            supports_absent: None,
            package: LazyLock::force(&PACKAGE),
        }
    }

    fn run(&self) -> StarterBatch {
        let mut seq = 0;
        let envelope = scenario_with(self.at, self.stop, None);
        let fact = EventId::new(format!("fact:kr-s1:{INSTRUMENT}:{}:0:ab", self.at)).expect("fact");
        let active = active_of(self.package);
        let draft = starter_draft(
            &candidate(),
            &envelope,
            &active,
            vec![fact],
            9,
            pit(self.at),
            &mut seq,
        )
        .expect("the starter's prefix");
        let starters = [StarterDraft {
            draft,
            price: price(10_000),
            price_quality: Quality::Healthy,
            price_at_ns: self.at - NS,
            supports_below: self.supports.clone(),
            supports_absent: self.supports_absent,
            atr: Some(400),
            grade: Some(StarterGrade::A),
            source_eligible: Some(true),
        }];
        let registry =
            CandidateRegistry::restore(vec![record(self.at, EntryState::Watch, envelope)])
                .expect("registry");
        let market = PlanMarket {
            instruments: BTreeMap::from([(
                INSTRUMENT.to_owned(),
                facts(self.at, Some(book(self.at))),
            )]),
            held_sectors: BTreeMap::new(),
            rebuy: BTreeMap::new(),
            cooldown: BTreeMap::new(),
            junk: BTreeMap::new(),
        };
        let (account, policy) = (account(), policy());
        let sources = entry_gate::sources(
            &account,
            &market,
            policy.quote_max_age_ns,
            self.at,
            &entry_gate::raw_of(&market, self.at),
        );
        plan_starters(
            &StarterInput {
                starters: &starters,
                candidates: &registry,
                active: &active,
                account: &account,
                market: &market,
                policy: &policy,
                mode: ExecutionMode::Shadow,
                at: pit(self.at),
                frame_budget: 64,
                started: &BTreeSet::new(),
                setup: SetupCapital::none(),
            },
            &GateInput {
                judgment: entry_gate::judgment(),
                sources: &sources,
                holds: None,
            },
            &mut seq,
        )
        .expect("the starters plan")
    }

    fn granted(&self) -> (ExecutionPlan, EntryIntentDraft, StarterPlan, Vec<TapeLink>) {
        let batch = self.run();
        let [grant] = batch.grants.as_slice() else {
            panic!("one grant: {:?}", batch.skipped);
        };
        (
            grant.plan.clone(),
            grant.draft.clone(),
            grant.starter.clone(),
            batch.links.clone(),
        )
    }
}

fn rungs(plan: &StarterPlan) -> Vec<(String, RungKind, i64, i64)> {
    plan.rungs
        .iter()
        .map(|rung| (rung.id.clone(), rung.kind, rung.price.raw(), rung.qty.raw()))
        .collect()
}

/// §4-1 ①·⑨: H < X < every leg < the anchor, every tranche sized at the
/// planned average with all of them filled — 98,900 ≤ 1R (module doc table).
#[test]
fn the_starter_plan_sizes_every_tranche_at_the_planned_average() {
    let (plan, _, starter, links) = Starter::new().granted();
    let intent = &plan.intents[0];
    assert_eq!(intent.side(), Side::Buy);
    assert_eq!(intent.qty(), shares(STARTER_QTY));
    assert_eq!(intent.limit(), Some(price(10_000)));
    assert_eq!(plan.fee_budget, money(177));
    assert_eq!(starter.budget_1r, money(100_000));
    assert_eq!(
        rungs(&starter),
        vec![
            ("main".to_owned(), RungKind::Main, 10_500, 47),
            ("leg2".to_owned(), RungKind::Ladder, 9_950, 47),
            ("leg3".to_owned(), RungKind::Ladder, 9_850, 47),
        ]
    );
    for rung in &starter.rungs {
        assert!(rung.price.raw() > X && X > H, "H < X < {}", rung.id);
    }
    let capital = numbers(&links[3]);
    assert_eq!(capital["qty"], 71);
    assert_eq!(capital["requested"], 710_177);
    assert_eq!(capital["budget_1r"], 100_000);
    assert_eq!(capital["conditional_claim"], 1_424_100);
    assert_eq!(capital["x_line"], 9_800);
    assert_eq!(capital["planned_qty"], 212);
    assert_eq!(capital["planned_notional"], 2_134_100);
    assert_eq!(capital["planned_risk"], 98_900);
    // The 1R denominator is the planned average less H.
    assert_eq!(2_134_100 - 9_600 * 212, 98_900);
    // The plan's shape and the supports it was placed on.
    assert_eq!(capital["supports_below"], 2);
    assert_eq!(capital["planned_rungs_main"], 1);
    assert_eq!(capital["planned_rungs_ladder"], 2);
    assert!(
        !capital
            .keys()
            .any(|label| label.starts_with("supports_absent")),
        "{capital:?}"
    );
}

/// §4-1 ① / STR-27 M6: no placeable leg — never a refused starter (1.1.0
/// refused it `NO_LADDER_STRUCTURE`) and never the whole 1R at once (the
/// phase-1 answer, 250 shares now, chased the budget in): a third now, two
/// thirds at the trigger. Weights 1, 2: D = 400 + 2 × 900 = 2,200, S =
/// 10,000 + 21,000 = 31,000, the cap's B' = floor(4,000,000 × 2,200 / 31,000)
/// = 283,870 > 1R → q = floor(100,000 / 2,200) = 45 · floor(200,000 / 2,200) =
/// 90; risk 18,000 + 81,000 = 99,000; fee ceil(450,000 × 0.015 % = 67.5) + 44
/// = 112; conditional claim 90 × 10,500 = 945,000.
#[test]
fn no_placeable_leg_is_a_third_now_and_two_thirds_at_the_trigger() {
    let mut starter = Starter::new();
    starter.supports = Vec::new();
    starter.supports_absent = Some(SUPPORTS_NO_KEY_LEVELS);
    let (plan, _, starter_plan, links) = starter.granted();
    assert_eq!(plan.intents[0].qty(), shares(45));
    assert_eq!(plan.fee_budget, money(112));
    assert_eq!(
        rungs(&starter_plan),
        vec![("main".to_owned(), RungKind::Main, 10_500, 90)]
    );
    let capital = numbers(&links[3]);
    assert_eq!(capital["planned_qty"], 135);
    assert_eq!(capital["planned_risk"], 99_000);
    assert_eq!(capital["conditional_claim"], 945_000);
    // The shape — a main entry, no ladder — and why there is no ladder.
    assert_eq!(capital["supports_below"], 0);
    assert_eq!(capital["planned_rungs_main"], 1);
    assert_eq!(capital["planned_rungs_ladder"], 0);
    assert_eq!(capital["supports_absent_no_key_levels"], 1);

    // A draft that does not say why is said not to.
    starter.supports_absent = None;
    let (_, _, _, links) = starter.granted();
    assert_eq!(numbers(&links[3])[SUPPORTS_UNSTATED], 1);
}

/// §4-1 width is (anchor − H) against the package's 8 % of the anchor: H 9,384 → 816 / 10,200 =
/// 8.0 % exactly is within, nothing recorded; H 9,380 → 820 / 10,200 = 8.04 % is over — 정민님
/// 2026-11-03: no refusal (`STOP_TOO_WIDE` before), the starter plans on that H within its 1R and
/// the capital link records it (the width ⌊820 × 10⁶ / 10,200⌋ = 80,392 ppm, the cap 80,000).
#[test]
fn a_starter_over_the_package_cap_plans_and_is_recorded() {
    let mut starter = Starter::new();
    starter.stop = 9_384;
    let (_, _, _, links) = starter.granted();
    let within = numbers(&links[3]);
    assert!(!within.contains_key("stop_over_cap"), "{within:?}");
    starter.stop = 9_380;
    let (plan, _, _, links) = starter.granted();
    assert!(plan.intents[0].qty().raw() > 0);
    let capital = numbers(&links[3]);
    assert_eq!(capital["stop_over_cap"], 1, "{capital:?}");
    assert_eq!(capital["stop_width_ppm"], 80_392);
    assert_eq!(capital["stop_width_cap_ppm"], 80_000);
    assert_eq!(capital["budget_1r"], 100_000, "the whole 1R, no haircut");
    assert!(capital["planned_risk"] <= 100_000, "{capital:?}");
}

// ── planning: the trigger without a starter ─────────────────────────────────

/// The scan's trigger of the candidate at `at` on `envelope`.
fn trigger_draft(at: i64, envelope: ScenarioEnvelope) -> EntryIntentDraft {
    let candidate = candidate();
    let entry_id = format!("entry:{candidate}@{at}");
    let pin = PositionPin::new(
        S04.to_owned(),
        PACKAGE.compiled.package_hash.clone(),
        VERSION.to_owned(),
        "SCN-1".to_owned(),
        1,
        "3.0.0".to_owned(),
        entry_id.clone(),
        S04.to_owned(),
    )
    .expect("pin");
    let item = |kind: StepKind, id: String, seq: u64, class: u8| {
        StepItem::new(
            kind,
            id.clone(),
            "a".repeat(64),
            OrderingKey {
                engine_delivery_seq: seq,
                priority_class: class,
                source_seq: 12,
                stable_id: id,
            },
            Vec::new(),
        )
        .expect("item")
    };
    let cand = item(
        StepKind::CandidateTransition,
        format!("{candidate}@{at}"),
        900,
        4,
    );
    let scn = item(StepKind::ScenarioRevision, format!("SCN-1@1@{at}"), 901, 2);
    let entry = item(StepKind::EntryPmIntent, entry_id, 902, 2);
    let fact = EventId::new(format!("fact:kr-m15:{INSTRUMENT}:{at}:0:ab")).expect("fact");
    let decision = DecisionStep::new(
        vec![fact.clone()],
        vec![cand.clone(), scn.clone(), entry.clone()],
    )
    .expect("prefix");
    let root = TapeLink::new(None, vec![fact], cand);
    let middle = TapeLink::new(Some(root.link_id.clone()), Vec::new(), scn);
    let leaf = TapeLink::new(Some(middle.link_id.clone()), Vec::new(), entry);
    EntryIntentDraft {
        candidate_id: candidate,
        scenario: envelope,
        pin,
        decision,
        links: vec![root, middle, leaf],
        notes: Vec::new(),
    }
}

fn trigger_plan(stop: i64, target: Option<i64>) -> PlanBatch {
    let at = kst(11, 0, 0);
    let envelope = scenario_with(kst(10, 0, 0), stop, target);
    let drafts = [trigger_draft(at, envelope.clone())];
    let registry = CandidateRegistry::restore(vec![record(at, EntryState::Triggered, envelope)])
        .expect("registry");
    let market = PlanMarket {
        instruments: BTreeMap::from([(INSTRUMENT.to_owned(), facts(at, Some(book(at))))]),
        held_sectors: BTreeMap::new(),
        rebuy: BTreeMap::new(),
        cooldown: BTreeMap::new(),
        junk: BTreeMap::new(),
    };
    let mut seq = 1_000;
    let (account, policy) = (account(), policy());
    let sources = entry_gate::sources(
        &account,
        &market,
        policy.quote_max_age_ns,
        at,
        &entry_gate::raw_of(&market, at),
    );
    plan(
        &PlanInput {
            drafts: &drafts,
            candidates: &registry,
            active: &active(),
            account: &account,
            market: &market,
            policy: &policy,
            mode: ExecutionMode::Shadow,
            at: pit(at),
            frame_budget: 64,
            setup: SetupCapital::none(),
            rank: None,
        },
        &GateInput {
            judgment: entry_gate::judgment(),
            sources: &sources,
            holds: None,
        },
        &mut seq,
    )
    .expect("the trigger plans")
}

/// The trigger path (no starter lot): the limit is the chase limit 10,500 and
/// the risk a share 10,500 − H.
///
/// * H 9,400: the width is (10,200 − 9,400) / 10,200 = 7.84 % of the anchor —
///   taken; the pre-§4-1 rule measured (10,500 − 9,400) / 10,500 = 10.5 % of
///   the limit and refused it. qty = floor(20,000,000 × 50 bp / 1,100) = 90.
/// * a target 11,600: reward/risk (11,600 − 10,500) / 1,100 = 1.0, under the
///   old 1.5 floor — taken (§4-1 "손익비는 진입 거절 사유가 아니다") at the same
///   90: the ×0.5 is recorded (`final_mult`, `size_mult_recorded_only`), never
///   applied (decision h, 정민님 2026-10-13 03:0x).
#[test]
fn the_trigger_entry_is_sized_on_h_without_a_reward_risk_floor() {
    let batch = trigger_plan(9_400, None);
    let [planned] = batch.plans.as_slice() else {
        panic!("one plan: {:?}", batch.no_trades);
    };
    assert_eq!(planned.intents[0].qty(), shares(90));
    assert_eq!(planned.intents[0].limit(), Some(price(10_500)));

    let batch = trigger_plan(9_400, Some(11_600));
    let [planned] = batch.plans.as_slice() else {
        panic!("one plan: {:?}", batch.no_trades);
    };
    assert_eq!(planned.intents[0].qty(), shares(90));
    let capital = batch
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::CapitalDecision)
        .expect("capital link");
    assert_eq!(numbers(capital)["final_mult"], 500_000);
    assert_eq!(numbers(capital)["size_mult_recorded_only"], 1);
}

// ── management ──────────────────────────────────────────────────────────────

struct Order {
    side: Side,
    qty: i64,
    filled: i64,
    cancelled: i64,
    state: OrderState,
}

struct Lot {
    manage: ManageRuntime,
    calendar: TradingDaySet,
    seq: u64,
    causal: u64,
    orders: BTreeMap<String, Order>,
    gates: ManageGates,
    lot_id: String,
    position_id: String,
    starter: String,
    starter_qty: i64,
}

impl Lot {
    fn open_with(starter: &Starter) -> Lot {
        Lot::open_as(starter, None)
    }

    /// [`Lot::open_with`], or — `person` — as a person's ticket opens it (owner ticket design
    /// 2026-10-19): the entry the person's (actor `HUMAN`), the plan the ticket's legs, the lines
    /// the ticket's.
    fn open_as(starter: &Starter, person: Option<(&StarterPlan, &TicketLines)>) -> Lot {
        let (mut plan, draft, starter_plan, _) = starter.granted();
        if person.is_some() {
            let intent =
                plan.intents[0]
                    .clone()
                    .with_provenance(stock_domain::human::ActionProvenance {
                        book: stock_domain::human::EconomicBook::Shadow,
                        actor: stock_domain::human::ActionActor::Human,
                    });
            plan.intents[0] = intent;
        }
        let mut manage = ManageRuntime::new([starter.package]).expect("manage");
        let calendar = calendar();
        let mut seq = 100;
        manage
            .open_entry(
                &EntryOpening {
                    plan: &plan,
                    draft: &draft,
                    atr: Some(Fixed::new(400, 0).expect("atr")),
                    starter: Some(person.map_or(&starter_plan, |(legs, _)| legs)),
                    playbook: None,
                    take_profit: None,
                    ticket: person.map(|(_, ticket)| ticket),
                    stop: None,
                },
                &calendar,
                &mut seq,
                pit(starter.at),
            )
            .expect("the starter lot opens");
        let intent = plan.intents[0].intent_id().as_str().to_owned();
        let starter_qty = plan.intents[0].qty().raw();
        let lot_id = starter_lot_id(&candidate(), starter.at);
        let gates = ManageGates {
            writer_fenced: false,
            draining: false,
            accounts: BTreeMap::from([(
                ACCOUNT.to_owned(),
                AccountGates {
                    sources: stock_features::Sources::default(),
                    untradable: BTreeSet::new(),
                    capital_actions: BTreeMap::new(),
                    sell_ceilings: BTreeMap::new(),
                    frozen_ledger_only: BTreeMap::new(),
                    corporate_watch: BTreeMap::new(),
                    account_revision: REVISION,
                    money_scale: 0,
                    position_revisions: BTreeMap::from([(lot_id.clone(), 3)]),
                    ledger_qty: BTreeMap::new(),
                    instruments: BTreeMap::from([(
                        INSTRUMENT.to_owned(),
                        InstrumentGates {
                            truth_fresh: true,
                            market_event_ns: Some(starter.at),
                            quote: QuoteState::Usable,
                            book: None,
                            adv_turnover: None,
                            vi: ViState::Clear {
                                last_active_ns: None,
                            },
                            entry_live_x: None,
                            warn_freeze: false,
                            price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
                        },
                    )]),
                    new_risk_block: None,
                    add_blocks: BTreeMap::new(),
                    junk_blocks: BTreeMap::new(),
                    freeze_filings: BTreeMap::new(),
                    cash_available: Some(money(NAV - 1_000_000)),
                    buy_commission: Some(Fixed::new(15, 5).expect("rate")),
                    capital_base: None,
                    per_instrument_cap_ppm: None,
                    exposure_by_instrument: BTreeMap::new(),
                    unquoted_adds: false,
                    order_capable: true,
                    extended_orders: true,
                    opposite_buy_refused: false,
                    live_caps: None,
                },
            )]),
        };
        Lot {
            manage,
            calendar,
            seq,
            causal: 0,
            orders: BTreeMap::from([(
                intent.clone(),
                Order {
                    side: Side::Buy,
                    qty: starter_qty,
                    filled: 0,
                    cancelled: 0,
                    state: OrderState::Intent,
                },
            )]),
            gates,
            position_id: format!("{ACCOUNT}:{lot_id}"),
            lot_id,
            starter: intent,
            starter_qty,
        }
    }

    fn take(&mut self, batch: ManageBatch) -> ManageBatch {
        for output in &batch.outputs {
            if let ManageOutput::Plan { plan, .. } = output {
                let intent = &plan.intents[0];
                self.orders.insert(
                    intent.intent_id().as_str().to_owned(),
                    Order {
                        side: intent.side(),
                        qty: intent.qty().raw(),
                        filled: 0,
                        cancelled: 0,
                        state: OrderState::Intent,
                    },
                );
            }
        }
        batch
    }

    fn fact(&mut self, intent: &str, event: OrderEvent, at: i64) -> ExecutionFact {
        let order = self.orders.get_mut(intent).expect("a known order");
        match &event {
            OrderEvent::Fill { qty, .. } => {
                order.filled += qty.raw();
                order.state = if order.filled + order.cancelled == order.qty {
                    OrderState::Filled
                } else {
                    OrderState::Partial
                };
            }
            OrderEvent::CancelRequested => order.state = OrderState::PendingCancel,
            OrderEvent::CancelAck { cancelled_qty } => {
                order.cancelled += cancelled_qty.raw();
                order.state = OrderState::Cancelled;
            }
            OrderEvent::Submitted { .. } => order.state = OrderState::Submitted,
            OrderEvent::Ack => order.state = OrderState::Ack,
            OrderEvent::Unknown { .. } => order.state = OrderState::UnknownRecovery,
            // Refused before any venue worked it: what was left of the order is cancelled.
            OrderEvent::PreflightDenied { .. } | OrderEvent::Rejected { .. } => {
                order.cancelled = order.qty - order.filled;
                order.state = OrderState::Rejected;
            }
            OrderEvent::ReconcileResolved {
                observed,
                cumulative_filled,
                observed_cancelled,
                ..
            } => {
                order.filled = cumulative_filled.raw();
                if let Some(cancelled) = observed_cancelled {
                    order.cancelled = cancelled.raw();
                }
                order.state = *observed;
            }
            _ => {}
        }
        let (side, filled, cancelled, qty, state) = (
            order.side,
            order.filled,
            order.cancelled,
            order.qty,
            order.state,
        );
        self.causal += 1;
        ExecutionFact {
            causal_seq: self.causal,
            event_id: format!("ev-{}", self.causal),
            intent_id: intent.to_owned(),
            account_id: ACCOUNT.to_owned(),
            instrument_id: InstrumentId::new(INSTRUMENT).expect("instrument"),
            side,
            event,
            occurred_at_ns: at,
            order_id: Some(OrderId::new(format!("sim:{intent}")).expect("order id")),
            state,
            cumulative_filled: shares(filled),
            remaining: shares(qty - filled - cancelled),
            cancelled: shares(cancelled),
        }
    }

    fn exec(&mut self, facts: Vec<ExecutionFact>) -> ManageBatch {
        let batch = self
            .manage
            .on_execution(&facts, &mut self.seq)
            .expect("on_execution");
        self.take(batch)
    }

    fn ack(&mut self, intent: &str, at: i64) {
        let facts = vec![
            self.fact(
                intent,
                OrderEvent::Submitted {
                    order_id: OrderId::new(format!("sim:{intent}")).expect("order id"),
                },
                at,
            ),
            self.fact(intent, OrderEvent::Ack, at),
        ];
        self.exec(facts);
    }

    fn fill(&mut self, intent: &str, fill: &str, qty: i64, at_price: i64, at: i64) -> ManageBatch {
        let fact = self.fact(
            intent,
            OrderEvent::Fill {
                fill_id: FillId::new(fill).expect("fill id"),
                qty: shares(qty),
                price: price(at_price),
                fee: money(0),
            },
            at,
        );
        self.exec(vec![fact])
    }

    /// A person's `STOP_RAISE` of the lot to `stop` at `at` (`ManageRuntime::on_human_stop_raise`:
    /// raise-only, no gate, no session), its batch taken.
    fn stop_raise(&mut self, stop: i64, at: i64) -> StopRaiseOutcome {
        self.fresh(at);
        let request = StopRaiseRequest {
            command_id: format!("cmd-stop-{stop}"),
            position_id: self.position_id.clone(),
            stop: price(stop),
        };
        let (batch, outcome) = self
            .manage
            .on_human_stop_raise(
                &request,
                Some(SessionState::Regular),
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_human_stop_raise");
        self.take(batch);
        outcome
    }

    /// The venue ends an order unfilled (a `DAY` expiry): no cancel was asked
    /// here.
    fn expire(&mut self, intent: &str, at: i64) {
        let qty = self.orders[intent].qty - self.orders[intent].filled;
        let facts = vec![
            self.fact(intent, OrderEvent::CancelRequested, at),
            self.fact(
                intent,
                OrderEvent::CancelAck {
                    cancelled_qty: shares(qty),
                },
                at,
            ),
        ];
        self.exec(facts);
    }

    /// The starter fills whole at `at_price` (its limit is 10,000).
    fn starter_filled_at(starter: &Starter, at_price: i64) -> Lot {
        let mut lot = Lot::open_with(starter);
        let intent = lot.starter.clone();
        let at = kst(10, 0, 1);
        lot.ack(&intent, at);
        lot.fill(&intent, "f-starter", lot.starter_qty, at_price, at);
        let qty = lot.starter_qty;
        lot.ledger(qty);
        lot
    }

    fn starter_filled() -> Lot {
        Lot::starter_filled_at(&Starter::new(), 10_000)
    }

    fn ledger(&mut self, qty: i64) {
        self.gates
            .accounts
            .get_mut(ACCOUNT)
            .expect("account")
            .ledger_qty
            .insert(self.lot_id.clone(), shares(qty));
    }

    fn instrument(&mut self) -> &mut InstrumentGates {
        self.gates
            .accounts
            .get_mut(ACCOUNT)
            .expect("account")
            .instruments
            .get_mut(INSTRUMENT)
            .expect("instrument")
    }

    /// The market event at `at`, and the feature layer's inputs of the gates then
    /// (`entry_gate::sync_manage_sources`).
    fn fresh(&mut self, at: i64) {
        self.instrument().market_event_ns = Some(at);
        entry_gate::sync_manage_sources(&mut self.gates, MarketId::Kr, at, &BTreeMap::new());
    }

    fn print(raw: i64, at: i64) -> NormalizedFact {
        NormalizedFact {
            provider: ProviderId::new("KIS_WS").expect("provider"),
            route: "kr-s1".into(),
            instrument: INSTRUMENT.into(),
            market: MarketId::Kr,
            occurred_at_ns: at,
            available_at_ns: at,
            ingested_at_ns: at,
            revision: 0,
            quality: Quality::Healthy,
            values: BTreeMap::from([("close".to_owned(), price(raw))]),
            codes: BTreeMap::new(),
            flags: BTreeMap::new(),
        }
    }

    fn mark(&mut self, raw: i64, at: i64) -> ManageBatch {
        let fact = Lot::print(raw, at);
        self.fresh(at);
        let batch = self
            .manage
            .on_mark(
                &Mark {
                    fact: &fact,
                    price: price(raw),
                    session: Some(SessionState::Regular),
                    delivery_seq: 11,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_mark");
        self.take(batch)
    }

    /// The closing judgement (`on_close_confirm`) on a print at `at`, under
    /// the calendar's session.
    fn close(&mut self, raw: i64, at: i64) -> ManageBatch {
        let fact = Lot::print(raw, at);
        self.fresh(at);
        let session = self.calendar.session_state(at).ok();
        let batch = self
            .manage
            .on_close_confirm(
                &Mark {
                    fact: &fact,
                    price: price(raw),
                    session,
                    delivery_seq: 11,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_close_confirm");
        self.take(batch)
    }

    fn trigger(&mut self, at: i64) -> ManageBatch {
        self.fresh(at);
        let mut seq = self.seq.max(1_000);
        let batch = self
            .manage
            .on_main_trigger(
                &trigger_draft(at, scenario(kst(10, 0, 0))),
                Some(SessionState::Regular),
                &self.calendar,
                &self.gates,
                &mut seq,
                pit(at),
            )
            .expect("on_main_trigger")
            .expect("the candidate has a starter lot");
        self.seq = seq;
        self.take(batch)
    }

    fn rung(&self, id: &str) -> RungStatus {
        self.state()
            .ladder()
            .rungs()
            .iter()
            .find(|rung| rung.id().as_str() == id)
            .expect("the rung")
            .status()
    }

    fn state(&self) -> &stock_position::PositionState {
        self.manage.lot(&self.position_id).expect("the lot").state()
    }

    fn memory(&self) -> &stock_host::composition::manage::ManageMemory {
        self.manage
            .lot(&self.position_id)
            .expect("the lot")
            .memory()
    }
}

fn plans(batch: &ManageBatch) -> Vec<(Cause, &ExecutionPlan)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Plan { cause, plan, .. } => Some((*cause, plan.as_ref())),
            _ => None,
        })
        .collect()
}

fn one_plan(batch: &ManageBatch) -> (Cause, &ExecutionPlan) {
    let plans = plans(batch);
    let [plan] = plans.as_slice() else {
        panic!("one plan, got {:?}", batch.outputs);
    };
    *plan
}

fn sells(batch: &ManageBatch) -> usize {
    plans(batch)
        .iter()
        .filter(|(_, plan)| plan.intents[0].side() == Side::Sell)
        .count()
}

fn holds(batch: &ManageBatch) -> Vec<(Cause, HoldReason)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held { cause, reason, .. } => Some((*cause, *reason)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_lot_freezes_x_h_and_the_whole_plan() {
    let lot = Lot::open_with(&Starter::new());
    let state = lot.state();
    assert_eq!(state.initial_risk_1r(), money(100_000));
    assert_eq!(state.initial_stop(), Some(price(H)));
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));
    assert_eq!(
        lot.memory().ladder_horizon_ns(),
        Some(kst(10, 0, 0) + 5 * DAY)
    );
    assert_eq!(state.conditional_claim().expect("claim"), money(1_424_100));
}

/// §4-1 ②: a normal pullback into the band of leg 2 (9,990 is within 1 %
/// above 9,950) rests the leg; nothing about it invalidates the lot.
#[test]
fn a_normal_pullback_rests_the_leg_and_never_invalidates() {
    let mut lot = Lot::starter_filled();
    let near = lot.mark(9_990, kst(10, 6, 0));
    let (cause, plan) = one_plan(&near);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].side(), Side::Buy);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    // Deeper, still above X: leg 3's band (9,880 ≤ 9,850 × 1.01): it rests.
    let deeper = lot.mark(9_880, kst(10, 7, 0));
    assert_eq!(one_plan(&deeper).1.intents[0].limit(), Some(price(9_850)));
    assert_eq!(sells(&deeper), 0);
    assert_eq!(lot.memory().x_exit(), None);
}

/// 정민님 X10 (2026-10-13): a price that traded through leg 2 (9,950) but is
/// still over `X` (9,800) sends leg 2 now at its own price, marketable, to
/// fill at the better one; a price through `X` (9,780, over `H` 9,600) writes
/// both legs off — no fill under the invalidation line is invented.
#[test]
fn a_gap_through_a_leg_sends_it_over_x_and_writes_it_off_under_x() {
    let mut lot = Lot::starter_filled();
    let over = lot.mark(9_900, kst(10, 6, 0));
    let (cause, plan) = one_plan(&over);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);

    let mut lot = Lot::starter_filled();
    let under = lot.mark(9_780, kst(10, 6, 0));
    assert_eq!(buys(&under), 0, "{:?}", under.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
}

/// §4-1 ③: the closing judgement of X — 9,800 × (1 − 50 bp) = 9,751: a print
/// at 9,751 is not under the line, 9,750 is — and the lot's average 10,000 is
/// above it: `EXIT_BY_AVG_STOP_LOSS`, the whole lot at the market.
#[test]
fn an_x_close_break_under_the_average_is_the_stop_loss_exit() {
    assert!(!x_broken(price(9_751), price(X), 50));
    assert!(x_broken(price(9_750), price(X), 50));
    let mut lot = Lot::starter_filled();
    let held = lot.close(9_751, kst(15, 21, 0));
    assert_eq!(sells(&held), 0, "{:?}", held.outputs);
    let x = lot.memory().x_confirm().expect("judged");
    assert!(!x.broken);
    let exit = lot.close(9_750, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
    assert_eq!(plan.purpose, Purpose::Exit);
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
    assert_eq!(
        lot.memory().x_exit(),
        Some(Cause::ExitByAvgStopLoss),
        "decided until the lot is closed"
    );
}

/// §4-1 ③, the other branch: the starter filled at 9,700 (a gap under its
/// 10,000 limit), so the lot's average 9,700 is under X; the close 9,740 is
/// under the line 9,751 and at or above the average — the take-profit /
/// break-even exit, `EXIT_BY_AVG_TAKE_PROFIT`. The branch rule itself (under the average a
/// stop-loss, at or above it a take-profit) is the exit table's `close_window_print_lt_avg`
/// (stock-judge `tables_exit`, the boundary subject).
#[test]
fn an_x_close_break_at_or_above_the_average_is_the_take_profit_exit() {
    let mut lot = Lot::starter_filled_at(&Starter::new(), 9_700);
    assert_eq!(lot.state().avg_price(), price(9_700));
    let exit = lot.close(9_740, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgTakeProfit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
}

/// The break confirmed while the starter is still working: nothing is held,
/// so the lot leaves by asking its entry to cancel — once: the decision stays,
/// but a buy already asked to cancel is not asked again — and no sell.
/// OVERHAUL-1103 O-28 (the AI adjustment's counterfactual): the starter's `ENTRY` note keeps the
/// plan the lot opened with past its `position_state` row — the scenario and its revision, the
/// frozen `X` (the legs' floor), the D1 ATR at entry and every planned rung (the main entry
/// 10,500, the legs 9,950 · 9,850: kind, price, shares, status). TP1 is not drawn at the fill
/// (the first actionable bar after it draws it), so the note carries none — the `EXIT` note does.
#[test]
fn the_starter_entry_note_keeps_the_plan_it_opened_with() {
    let mut lot = Lot::open_with(&Starter::new());
    let intent = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&intent, at);
    let qty = lot.starter_qty;
    let batch = lot.fill(&intent, "f-starter", qty, 10_000, at);
    let entry: Vec<_> = batch
        .notes
        .iter()
        .filter(|note| note.kind == NoteKind::Entry)
        .collect();
    assert_eq!(entry.len(), 1, "{:?}", batch.notes);
    let values = &entry[0].values;
    assert_eq!(values["scenario"]["id"], "SCN-1", "{values:?}");
    assert_eq!(values["scenario"]["revision"], 1, "{values:?}");
    let x = lot
        .memory()
        .entry_structure_lo()
        .expect("X frozen at the fill");
    assert_eq!(
        values["x"].as_str(),
        Some(x.raw().to_string().as_str()),
        "the X the lot is managed on (after the fill's re-anchor): {values:?}"
    );
    assert!(values["atr"].as_str().is_some(), "{values:?}");
    let legs: Vec<(String, String, String)> = values["legs"]
        .as_array()
        .expect("the planned rungs")
        .iter()
        .map(|leg| {
            (
                leg["kind"].as_str().unwrap_or_default().to_owned(),
                leg["price"].as_str().unwrap_or_default().to_owned(),
                leg["status"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    for (kind, price) in [("MAIN", "10500"), ("LADDER", "9950"), ("LADDER", "9850")] {
        assert!(
            legs.iter()
                .any(|leg| leg.0 == kind && leg.1 == price && leg.2 == "PLANNED"),
            "{kind} {price}: {legs:?}"
        );
    }
    assert!(values.get("tp1").is_none(), "TP1 is drawn after the fill");
}

#[test]
fn an_x_close_break_before_the_starter_fills_withdraws_the_entry() {
    let mut lot = Lot::open_with(&Starter::new());
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    let exit = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(sells(&exit), 0, "{:?}", exit.outputs);
    assert!(
        exit.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Cancel { intent_id, .. } if *intent_id == starter
        )),
        "{:?}",
        exit.outputs
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
    let again = lot.close(9_690, kst(15, 23, 0));
    assert!(
        !again.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Cancel { .. } | ManageOutput::Plan { .. }
        )),
        "{:?}",
        again.outputs
    );
}

impl Lot {
    /// The engine clock at `at` (`ManageRuntime::on_clock`) with the instrument's open estimate
    /// as the runner hands it (`gate_sources`; `None` = not handed) — set after the gates' inputs
    /// are rebuilt for `at`.
    fn clock_with(
        &mut self,
        at: i64,
        estimate: Option<Result<OpenEstimate, OpenEstimateGap>>,
    ) -> ManageBatch {
        self.fresh(at);
        if let Some(estimate) = estimate {
            self.gates
                .accounts
                .get_mut(ACCOUNT)
                .expect("account")
                .sources
                .set_open_estimate(MarketId::Kr, INSTRUMENT, estimate);
        }
        let batch = self
            .manage
            .on_clock(&self.calendar, &self.gates, &mut self.seq, pit(at))
            .expect("on_clock");
        self.take(batch)
    }
}

/// The KRX opening call's expected price `raw` as of `age_ns` before `at`.
fn krx_estimate(raw: i64, at: i64, age_ns: i64) -> Option<Result<OpenEstimate, OpenEstimateGap>> {
    Some(Ok(OpenEstimate {
        price: price(raw),
        volume: Some(5_000),
        as_of_ns: at - age_ns,
        received_ns: at - age_ns,
        source: OpenEstimateSource::KrxExpected,
    }))
}

fn cancels(batch: &ManageBatch) -> Vec<(String, CancelReason)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Cancel {
                intent_id, reason, ..
            } => Some((intent_id.clone(), *reason)),
            _ => None,
        })
        .collect()
}

fn recorded(batch: &ManageBatch) -> Vec<&str> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, .. } => Some(code.as_str()),
            _ => None,
        })
        .collect()
}

/// FIX-1025 D6 (§2 D9, 정민님 "갭다운 시가체결 보호"): the starter resting at 10,000 from the pre-open,
/// its scenario's `X` 9,800 frozen with the lot. In the five minutes before the open a fresh
/// opening-call estimate at or under `X` withdraws it `ENTRY_OPEN_GAP_BELOW_X` (at `X` too) — the
/// candidate goes back to waiting; one over `X` keeps it; none, or one past its age limit, keeps
/// it and is recorded once a session (`LADDER_OPEN_ESTIMATE_MISSING`); before the span (08:50)
/// nothing is checked. Never a sell: nothing is held.
#[test]
fn a_fresh_open_estimate_at_or_under_x_withdraws_the_resting_entry_before_the_open() {
    let opened = |at: i64| {
        let mut lot = Lot::open_with(&Starter::new());
        let starter = lot.starter.clone();
        lot.ack(&starter, at);
        (lot, starter)
    };
    let check = kst(8, 57, 0);

    // At X: withdrawn.
    let (mut lot, starter) = opened(kst(8, 31, 0));
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));
    let gap = lot.clock_with(check, krx_estimate(X, check, 30 * NS));
    assert_eq!(
        cancels(&gap),
        vec![(starter, CancelReason::EntryOpenGapBelowX)]
    );
    assert_eq!(sells(&gap), 0, "{:?}", gap.outputs);

    // Over X: it rests for the auction.
    let (mut lot, _) = opened(kst(8, 31, 0));
    let over = lot.clock_with(check, krx_estimate(X + 10, check, 30 * NS));
    assert!(cancels(&over).is_empty(), "{:?}", over.outputs);
    assert!(recorded(&over).is_empty(), "{:?}", over.outputs);

    // None: recorded once a session, never withdrawn.
    let (mut lot, _) = opened(kst(8, 31, 0));
    let none = lot.clock_with(check, Some(Err(OpenEstimateGap::NotObserved)));
    assert!(cancels(&none).is_empty(), "{:?}", none.outputs);
    assert_eq!(recorded(&none), ["LADDER_OPEN_ESTIMATE_MISSING"]);
    let again = lot.clock_with(check + MINUTE, Some(Err(OpenEstimateGap::NotObserved)));
    assert!(cancels(&again).is_empty(), "{:?}", again.outputs);
    assert!(
        recorded(&again).is_empty(),
        "once a session: {:?}",
        again.outputs
    );

    // Stale (4 min old, under X): recorded, never acted on.
    let (mut lot, _) = opened(kst(8, 31, 0));
    let stale = lot.clock_with(check, krx_estimate(X - 100, check, 4 * MINUTE));
    assert!(cancels(&stale).is_empty(), "{:?}", stale.outputs);
    assert_eq!(recorded(&stale), ["LADDER_OPEN_ESTIMATE_MISSING"]);

    // Before the span: not checked.
    let (mut lot, _) = opened(kst(8, 31, 0));
    let early = kst(8, 50, 0);
    let before = lot.clock_with(early, krx_estimate(X - 100, early, 30 * NS));
    assert!(cancels(&before).is_empty(), "{:?}", before.outputs);
    assert!(recorded(&before).is_empty(), "{:?}", before.outputs);
}

/// A decided EXIT_BY_AVG held at a gate (the quote unusable) stays decided
/// and goes out on the next print.
#[test]
fn a_held_exit_by_average_is_tried_again_on_the_next_print() {
    let mut lot = Lot::starter_filled();
    lot.instrument().quote = QuoteState::Unusable;
    let held = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(
        holds(&held),
        vec![(Cause::ExitByAvgStopLoss, HoldReason::QuoteUnusable)]
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
    lot.instrument().quote = QuoteState::Usable;
    let sent = lot.mark(9_720, kst(15, 23, 0));
    let (cause, plan) = one_plan(&sent);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    // FIX-1028: a usable quote keeps the discretionary sell, past the minute too.
    assert_eq!(plan.purpose, Purpose::Exit);
    assert!(!fell_back(&sent), "{:?}", sent.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
    // Leaving: the next print sends nothing more.
    assert_eq!(sells(&lot.mark(9_710, kst(15, 24, 0))), 0);
}

/// The one sell plan of `batch`: its purpose, its limit (`None` = `MARKET`) and its shares.
fn sell_plan(batch: &ManageBatch) -> (Purpose, Option<Price>, Qty) {
    let (cause, plan) = one_plan(batch);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    (plan.purpose, plan.intents[0].limit(), plan.intents[0].qty())
}

/// The intent id of the one plan of `batch`.
fn plan_intent(batch: &ManageBatch) -> String {
    one_plan(batch).1.intents[0].intent_id().as_str().to_owned()
}

/// A preflight refusal `code` as execd records it.
fn denied(code: &str) -> OrderEvent {
    OrderEvent::PreflightDenied {
        reason: format!(r#"{{"reason":"{code}","detail":"x"}}"#),
    }
}

/// Whether `batch` records the `X` stop-loss going as the protective sell (FIX-1028).
fn fell_back(batch: &ManageBatch) -> bool {
    recorded(batch).contains(&EXIT_QUOTE_FALLBACK)
}

/// FIX-1028 (KR-PAPER-1 006280, 10-26/27: the `X` stop-loss decided 15:20 waited two sessions on
/// the quote): the `X` stop-loss held `QUOTE_UNUSABLE` waits at most `EXIT_QUOTE_WAIT_NS` (60 s)
/// that day — at 59 s nothing goes, at 60 s the same cause goes as the protective `MARKET` sell,
/// recorded once a day (`PM_EXIT_QUOTE_FALLBACK`). While it works nothing more goes; refused, it
/// goes again as the protective sell once its own backoff is out, not recorded again.
#[test]
fn an_x_stop_loss_held_on_the_quote_goes_as_the_protective_sell_after_a_minute() {
    assert_eq!(EXIT_QUOTE_WAIT_NS, 60 * NS);
    let mut lot = Lot::starter_filled();
    lot.instrument().quote = QuoteState::Unusable;
    let held = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(
        holds(&held),
        vec![(Cause::ExitByAvgStopLoss, HoldReason::QuoteUnusable)]
    );
    let waiting = lot.mark(9_720, kst(15, 22, 59));
    assert_eq!(sells(&waiting), 0, "{:?}", waiting.outputs);
    assert!(!fell_back(&waiting), "{:?}", waiting.outputs);

    let sent = lot.mark(9_720, kst(15, 23, 0));
    assert_eq!(
        sell_plan(&sent),
        (Purpose::ProtectiveExit, None, shares(STARTER_QTY))
    );
    assert!(fell_back(&sent), "{:?}", sent.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
    // Working: no second sell on a print or on the clock.
    assert_eq!(sells(&lot.mark(9_710, kst(15, 23, 2))), 0);
    assert_eq!(sells(&lot.clock_with(kst(15, 23, 3), None)), 0);

    // Refused: protective again once its backoff is out, recorded once a day.
    let intent = plan_intent(&sent);
    let refused = lot.fact(&intent, denied("SESSION_CLOSED"), kst(15, 23, 5));
    lot.exec(vec![refused]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    let again = lot.mark(9_710, kst(15, 23, 20));
    assert_eq!(
        sell_plan(&again),
        (Purpose::ProtectiveExit, None, shares(STARTER_QTY))
    );
    assert!(!fell_back(&again), "once a day: {:?}", again.outputs);
}

/// FIX-1028: preflight refusing the `X` stop-loss on the quote (`QUOTE_STALE`) and then on the
/// market's lane (`MARKET_QUALITY_NOT_HEALTHY`, 10-26's 15:20–15:30 refusals) while the runner's
/// own quote is usable: inside the minute from the first refusal it goes as before,
/// discretionary; past it, as the protective sell.
#[test]
fn an_x_stop_loss_refused_on_the_market_data_goes_as_the_protective_sell_after_a_minute() {
    let mut lot = Lot::starter_filled();
    let first = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(sell_plan(&first).0, Purpose::Exit);
    let intent = plan_intent(&first);
    let refused = lot.fact(&intent, denied("QUOTE_STALE"), kst(15, 22, 1));
    lot.exec(vec![refused]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);

    let inside = lot.mark(9_720, kst(15, 22, 30));
    assert_eq!(sell_plan(&inside).0, Purpose::Exit, "inside the minute");
    let intent = plan_intent(&inside);
    let refused = lot.fact(
        &intent,
        denied("MARKET_QUALITY_NOT_HEALTHY"),
        kst(15, 22, 31),
    );
    // FIX-1029: the repeat's escalation names the refuser's words after its own sentence.
    let repeat = lot.exec(vec![refused]);
    let escalated: Vec<&str> = repeat
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                reason: HoldReason::ReissueBackoff,
                detail: Some(detail),
                ..
            } => Some(detail.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        escalated.len() == 1
            && escalated[0].starts_with("MARKET_QUALITY_NOT_HEALTHY 2 times in a row")
            && escalated[0].ends_with("; refused: x"),
        "{escalated:?}"
    );

    let past = lot.mark(9_720, kst(15, 23, 1));
    assert_eq!(
        sell_plan(&past),
        (Purpose::ProtectiveExit, None, shares(STARTER_QTY))
    );
    assert!(fell_back(&past), "{:?}", past.outputs);
}

/// FIX-1028: a quiet name prints nothing to try the held `X` stop-loss on — the engine clock
/// sells it once the minute is out, under the kill switch too (it refuses no exit), and no more
/// than the durable ledger holds; then nothing more while it works.
#[test]
fn the_clock_sells_a_held_x_stop_loss_after_a_minute_under_kill_and_to_the_ledger() {
    let mut lot = Lot::starter_filled();
    lot.ledger(50);
    lot.instrument().quote = QuoteState::Unusable;
    {
        let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
        account.new_risk_block = Some("kill switch ENGAGED".to_owned());
    }
    let held = lot.close(9_700, kst(15, 22, 0));
    assert!(
        holds(&held).contains(&(Cause::ExitByAvgStopLoss, HoldReason::QuoteUnusable)),
        "{:?}",
        held.outputs
    );
    let early = lot.clock_with(kst(15, 22, 59), None);
    assert_eq!(sells(&early), 0, "{:?}", early.outputs);

    let sent = lot.clock_with(kst(15, 23, 0), None);
    assert_eq!(
        sell_plan(&sent),
        (Purpose::ProtectiveExit, None, shares(50))
    );
    assert!(fell_back(&sent), "{:?}", sent.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
    assert_eq!(sells(&lot.clock_with(kst(15, 23, 5), None)), 0);
}

/// §4-1 ③ H: a print at or under H is the protective exit whatever new risk
/// is blocked by — the kill switch, an A11 block, a VI in force.
#[test]
fn an_h_touch_is_protective_under_kill_a11_and_vi() {
    let mut lot = Lot::starter_filled();
    {
        let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
        account.new_risk_block = Some("kill switch ENGAGED".to_owned());
        account.add_blocks.insert(
            INSTRUMENT.to_owned(),
            "DISCLOSURE_BLOCK: 횡령 (A11)".to_owned(),
        );
    }
    lot.instrument().vi = ViState::Active;
    let quiet = lot.mark(9_601, kst(10, 10, 0));
    assert_eq!(sells(&quiet), 0);
    let exit = lot.mark(9_600, kst(10, 11, 0));
    let (_, plan) = plans(&exit)
        .into_iter()
        .find(|(_, plan)| plan.intents[0].side() == Side::Sell)
        .expect("a sell");
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
}

/// §4-1 ④: leg 2 rests and the venue ends it unfilled at the close; the same
/// day nothing is re-armed; the next session's first print re-arms it at
/// 9,950 × 47 (`LADDER_REARM`) with X and H unchanged, and a pullback into
/// its band rests it again under a new intent.
#[test]
fn an_unfilled_day_leg_is_re_armed_the_next_session_with_x_unchanged() {
    let mut lot = Lot::starter_filled();
    let first = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&first, kst(10, 6, 1));
    lot.expire(&first, kst(15, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    let same_day = lot.mark(10_050, kst(15, 35, 0));
    assert!(plans(&same_day).is_empty());
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);

    // Re-armed and, legs resting at any distance (ladder l11, 2026-10-22), laid on the same print.
    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert!(
        next.links
            .iter()
            .any(|link| link.item.id().contains(":LADDER_REARM:")),
        "{:?}",
        next.links
    );
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));
    assert_eq!(lot.state().stop(), Some(price(H)));
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_ne!(plan.intents[0].intent_id().as_str(), first);
}

/// 2026-10-29 (the lead's item 2: 047050's and 171090's legs, sent 10-28, ended by the broker's
/// daily-order reconciliation at 16:00 KST — "a DAY order past its trade date"): a leg whose `DAY`
/// order is stated ended after the close is re-armed at the next session's first print and laid at
/// once, that print 10,500 standing 550 over it — more than the entry ATR (400): legs rest at any
/// distance while the scenario lives (FIX-1025 C4's reach gone).
#[test]
fn a_day_leg_ended_after_the_close_is_re_armed_and_laid_however_far_the_print() {
    let mut lot = Lot::starter_filled();
    let first = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&first, kst(10, 6, 1));
    lot.expire(&first, kst(16, 0, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    let next = lot.mark(10_500, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
}

/// PM 97 (2026-10-11): a leg the stop in force rose over stays reaped — the
/// next session never re-arms it (`LADDER_REARM`), and a print inside its old
/// band, over the stop, sends nothing: re-armed, it could only be folded
/// `LADDER_UNDER_STOP`. The rise is a person's `STOP_RAISE` after the day's
/// close (K3 and the owner's 10-06 rules retired the 0.75R break-even arm that
/// once raised it): 9,960, over leg 2's 9,950 and under the day's last print.
#[test]
fn a_leg_the_stop_rose_over_is_never_re_armed() {
    let mut lot = Lot::starter_filled();
    let first = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&first, kst(10, 6, 1));
    lot.expire(&first, kst(15, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    let raised = lot.stop_raise(9_960, kst(15, 31, 0));
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );
    let stop = lot.state().stop().expect("a stop").raw();
    assert!(
        (9_950..10_040).contains(&stop),
        "break-even over leg 2, under the next print: {stop}"
    );

    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped, "never re-armed");
    assert!(
        !next
            .links
            .iter()
            .any(|link| link.item.id().contains(":LADDER_REARM:")),
        "{:?}",
        next.links
    );
    let band = lot.mark(10_040, kst_on(23, 9, 31, 0));
    assert!(plans(&band).is_empty(), "{:?}", band.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
}

/// A leg the kill switch withdrew is not re-armed: only the venue's own end
/// of a `DAY` order is.
#[test]
fn a_leg_the_kill_withdrew_is_not_re_armed() {
    let mut lot = Lot::starter_filled();
    let leg = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg, kst(10, 6, 1));
    let mut seq = lot.seq;
    let killed = lot
        .manage
        .on_kill(ACCOUNT, true, &mut seq, pit(kst(10, 7, 0)))
        .expect("on_kill");
    lot.seq = seq;
    assert!(killed.outputs.contains(&ManageOutput::Cancel {
        position_id: lot.position_id.clone(),
        intent_id: leg.clone(),
        reason: CancelReason::KillRestingBuy,
    }));
    let facts = vec![lot.fact(
        &leg,
        OrderEvent::CancelAck {
            cancelled_qty: shares(47),
        },
        kst(10, 7, 1),
    )];
    lot.exec(facts);
    let mut seq = lot.seq;
    lot.manage
        .on_kill(ACCOUNT, false, &mut seq, pit(kst(10, 8, 0)))
        .expect("released");
    lot.seq = seq;
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
}

/// §4-1 "본진입 뒤에도 남은 leg 는 유지": the trigger sends the main entry,
/// 47 at 10,500 — min(the plan's 47, floor((100,000 − 28,400 − 47 × 350) /
/// 900) = 61) with leg 2 resting — and asks no leg to cancel; leg 3 stays
/// planned.
#[test]
fn the_main_entry_keeps_the_remaining_legs() {
    let mut lot = Lot::starter_filled();
    let leg2 = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    let batch = lot.trigger(kst(11, 0, 0));
    let (cause, plan) = one_plan(&batch);
    assert_eq!(cause, Cause::MainEntry);
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_eq!(plan.intents[0].limit(), Some(price(10_500)));
    assert!(
        !batch
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Cancel { .. })),
        "{:?}",
        batch.outputs
    );
    assert_eq!(lot.rung("main"), RungStatus::Working);
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
    // Every tranche at its worst: 28,400 + 47 × 900 + 47 × 350 + 47 × 250 ≤ 1R.
    let main = plan.intents[0].intent_id().as_str().to_owned();
    lot.ack(&main, kst(11, 0, 1));
    lot.fill(&main, "f-main", 47, 10_500, kst(11, 0, 2));
    lot.fill(&leg2, "f-leg2", 47, 9_950, kst(11, 30, 0));
    assert!(lot.state().total_committed_risk().expect("risk").raw() <= 100_000);
}

/// Lead 46 L1 (정민님 10-06: no holding time): a lot that holds shares keeps its planned legs
/// past the scenario's Horizon (its expiry, 5 days on) — only X, a kill, a zone breakout or
/// PB-BRK's 1 R withdraw them.
#[test]
fn a_filled_lots_legs_outlive_the_horizon() {
    let kept = |status: RungStatus| matches!(status, RungStatus::Planned | RungStatus::Working);
    let mut lot = Lot::starter_filled();
    lot.mark(10_050, kst_on(25, 10, 0, 0));
    assert!(kept(lot.rung("leg2")), "{:?}", lot.rung("leg2"));
    lot.mark(10_050, kst_on(28, 10, 0, 0));
    assert!(kept(lot.rung("leg2")), "{:?}", lot.rung("leg2"));
    assert!(kept(lot.rung("leg3")), "{:?}", lot.rung("leg3"));
}

/// The closing judgement follows a VI-extended close: at 15:31 — after the
/// dated completion, inside the two-minute extension — with the VI in force
/// the break is judged and the exit goes out; without a VI nothing is.
#[test]
fn the_closing_judgement_follows_a_vi_extended_close() {
    let mut lot = Lot::starter_filled();
    let quiet = lot.close(9_700, kst(15, 31, 0));
    assert!(quiet.outputs.is_empty(), "{:?}", quiet.outputs);
    assert!(lot.memory().x_confirm().is_none());
    lot.instrument().vi = ViState::Active;
    let exit = lot.close(9_700, kst(15, 31, 30));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    // After the extension, even with the VI: nothing.
    let mut later = Lot::starter_filled();
    later.instrument().vi = ViState::Active;
    assert!(later.close(9_700, kst(15, 32, 0)).outputs.is_empty());
}

/// A restart between any two steps decides what an uninterrupted runtime
/// decides — X, H, the legs, the re-arm and the closing judgement included.
#[test]
fn a_restart_mid_ladder_decides_the_same() {
    let script = |restart: bool| {
        let restore = |lot: &mut Lot| {
            if restart {
                let snapshot = lot.manage.snapshot().expect("snapshot");
                lot.manage =
                    ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
            }
        };
        let mut lot = Lot::starter_filled();
        restore(&mut lot);
        let first = lot.mark(9_990, kst(10, 6, 0));
        let leg = one_plan(&first).1.intents[0]
            .intent_id()
            .as_str()
            .to_owned();
        lot.ack(&leg, kst(10, 6, 1));
        lot.expire(&leg, kst(15, 30, 0));
        restore(&mut lot);
        let rearm = lot.mark(10_050, kst_on(23, 9, 30, 0));
        restore(&mut lot);
        let judged = lot.close(9_760, kst_on(23, 15, 21, 0));
        restore(&mut lot);
        let exit = lot.close(9_700, kst_on(23, 15, 22, 0));
        (
            first,
            rearm,
            judged,
            exit,
            lot.seq,
            lot.manage.snapshot().expect("snapshot"),
        )
    };
    assert_eq!(script(false), script(true));
}

// ── ② and ⑤ on closed bars ───────────────────────────────────────────────────

/// A bar store holding the fifteen weekdays of September before the lot's day
/// as a strictly falling daily history (Wilder RSI 0 — momentum against).
fn falling_history() -> stock_host::composition::BarStore {
    let mut bars = store();
    let d1 = stock_strategy::registry::capability::CapabilityId("OHLCV.D1".to_owned());
    let mut day = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
    let mut close = 12_000;
    while day < NaiveDate::from_ymd_opt(2026, 9, 22).expect("date") {
        if day.weekday().number_from_monday() <= 5 {
            let at = FixedOffset::east_opt(9 * 3600)
                .expect("KST")
                .from_local_datetime(&day.and_hms_opt(15, 30, 0).expect("time"))
                .single()
                .expect("instant")
                .timestamp_nanos_opt()
                .expect("in range");
            let fact = bar_fact(
                "kr-d1",
                at,
                [close + 10, close + 20, close - 60, close - 50],
            );
            bars.admit(&d1, &fact, at + MINUTE).expect("daily bar");
            close -= 50;
        }
        day = day.succ_opt().expect("next day");
    }
    bars
}

/// §4-1 ② "가격이 내려갈 때 나빠지는 지표는 단독 무효화·leg 거절 사유가
/// 아니다": a pullback bar closing at 9,900 — above X — on a falling daily
/// history (RSI 0), under the session VWAP 10,100 on RVOL 0.5 sells nothing
/// and leaves both legs planned; the same indicators on a close under X
/// (9,790) are the ③.42 reverse-signal exit — the indicators were against the
/// lot all along, and only the break of X made them count.
#[test]
fn weak_indicators_above_x_never_exit_and_never_refuse_a_leg() {
    let mut lot = Lot::starter_filled();
    let mut bars = falling_history();
    let weak = Some((5_000, 10_100_000));
    let above = bar_with(
        &mut lot,
        &mut bars,
        kst(10, 15, 0),
        [10_000, 10_000, 9_890, 9_900],
        weak,
    );
    assert_eq!(sells(&above), 0, "{:?}", above.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    let below = bar_with(
        &mut lot,
        &mut bars,
        kst(10, 30, 0),
        [9_900, 9_900, 9_780, 9_790],
        weak,
    );
    let (cause, plan) = one_plan(&below);
    assert_eq!(cause, Cause::Rule(stock_position::Rule::ReverseSignal));
    assert_eq!(plan.intents[0].side(), Side::Sell);
}

// ── ⑤ the time-stop while legs wait (bars) ───────────────────────────────────

fn bar_fact(route: &str, at: i64, ohlc: [i64; 4]) -> NormalizedFact {
    NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("provider"),
        route: route.into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: at,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".to_owned(), price(ohlc[0])),
            ("high".to_owned(), price(ohlc[1])),
            ("low".to_owned(), price(ohlc[2])),
            ("close".to_owned(), price(ohlc[3])),
            ("volume".to_owned(), Fixed::new(1_000, 0).expect("volume")),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn store() -> stock_host::composition::BarStore {
    stock_host::composition::BarStore::from_capabilities(
        &stock_strategy::registry::capability::builtin(),
    )
    .with_capacity(stock_domain::arrow_schema::Timeframe::M15, 512)
    .expect("M15 capacity")
    .with_calendar(std::sync::Arc::new(calendar()))
    .expect("calendar")
}

/// The M15 bar ending at `end`, through `on_bar` a second after its close, with the session's
/// activity: `(tick_rvol × 10⁴, session turnover)` over 1,000 shares — the VWAP is the turnover /
/// 1,000.
fn bar_with(
    lot: &mut Lot,
    bars: &mut stock_host::composition::BarStore,
    end: i64,
    ohlc: [i64; 4],
    activity: Option<(i64, i64)>,
) -> ManageBatch {
    bar_full(lot, bars, end, ohlc, activity, None)
}

/// [`bar_with`] whose view also carries a `D1` fact: `(its end, its close)`.
fn bar_full(
    lot: &mut Lot,
    bars: &mut stock_host::composition::BarStore,
    end: i64,
    ohlc: [i64; 4],
    activity: Option<(i64, i64)>,
    daily: Option<(i64, i64)>,
) -> ManageBatch {
    use stock_strategy::registry::capability::{CapabilityId, RuntimeCapability};
    let decision = end + NS;
    let m15 = CapabilityId("OHLCV.M15".to_owned());
    let fact = bar_fact("kr-m15", end, ohlc);
    bars.admit(&m15, &fact, decision).expect("bar");
    let capability = |id: &CapabilityId| RuntimeCapability {
        id: id.clone(),
        quality: Quality::Healthy,
        observed_at_ns: end,
        revision: "0".to_owned(),
        observations: 200,
    };
    let mut capabilities = BTreeMap::from([(m15.clone(), capability(&m15))]);
    let mut facts = BTreeMap::from([(m15, fact)]);
    if let Some((daily_end, close)) = daily {
        let d1 = CapabilityId("OHLCV.D1".to_owned());
        capabilities.insert(d1.clone(), capability(&d1));
        facts.insert(
            d1,
            bar_fact("kr-d1", daily_end, [close, close, close, close]),
        );
    }
    if let Some((rvol, turnover)) = activity {
        let session = CapabilityId("SESSION.ACTIVITY".to_owned());
        capabilities.insert(session.clone(), capability(&session));
        let mut activity = bar_fact("kr-activity", end, [1, 1, 1, 1]);
        activity.values = BTreeMap::from([
            ("tick_rvol".to_owned(), Fixed::new(rvol, 4).expect("rvol")),
            (
                "session_turnover".to_owned(),
                Fixed::new(turnover, 0).expect("turnover"),
            ),
            (
                "session_volume".to_owned(),
                Fixed::new(1_000, 0).expect("volume"),
            ),
            (
                "session_start_ns".to_owned(),
                Fixed::new(kst(9, 0, 0), 0).expect("start"),
            ),
        ]);
        facts.insert(session, activity);
    }
    lot.fresh(decision);
    let view = stock_host::composition::TruthView {
        market: MarketId::Kr,
        instrument: INSTRUMENT.to_owned(),
        delivery_seq: 50,
        decision_at_ns: decision,
        session: Some(SessionState::Regular),
        calendar_revision: "x-model-fixture-v1".to_owned(),
        session_revision: "session-v1".to_owned(),
        semantic_config_hash: "config".to_owned(),
        clock_healthy: true,
        tape: None,
        capabilities,
        facts: facts
            .into_iter()
            .map(|(id, fact)| (id, std::sync::Arc::new(fact)))
            .collect(),
    };
    let batch = lot
        .manage
        .on_bar(
            &view,
            bars,
            &lot.calendar,
            &lot.gates,
            &ForecastContext::default(),
            &mut lot.seq,
            Pit4::new(end, end, decision, decision).expect("pit4"),
        )
        .expect("on_bar");
    lot.take(batch)
}

// ── STR-27 fixes (safety audit M1–M8, §4-1 close timing) ───────────────────

fn moves(batch: &ManageBatch) -> Vec<CandidateMove> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Candidate(candidate) => Some(candidate.clone()),
            _ => None,
        })
        .collect()
}

fn buys(batch: &ManageBatch) -> usize {
    plans(batch)
        .iter()
        .filter(|(_, plan)| plan.intents[0].side() == Side::Buy)
        .count()
}

impl Lot {
    /// Leg 2 rests on a pullback to 9,990 at 10:06 and is acknowledged.
    fn rest_leg2(&mut self) -> String {
        let leg = one_plan(&self.mark(9_990, kst(10, 6, 0))).1.intents[0]
            .intent_id()
            .as_str()
            .to_owned();
        self.ack(&leg, kst(10, 6, 1));
        leg
    }

    /// A scope hold on the lot's instrument (자동매매 OFF / the daily loss limit hold the
    /// strategy's lots as a scoped kill would) — `held` = on, else released; the account's kill
    /// switch never engages.
    fn scope_hold(&mut self, held: bool, at: i64) -> ManageBatch {
        let scopes: std::collections::BTreeSet<String> = if held {
            std::collections::BTreeSet::from([format!("INSTRUMENT:{INSTRUMENT}")])
        } else {
            std::collections::BTreeSet::new()
        };
        let mut seq = self.seq;
        let batch = self
            .manage
            .on_kill_scoped(ACCOUNT, false, &scopes, &mut seq, pit(at))
            .expect("on_kill_scoped");
        self.seq = seq;
        self.take(batch)
    }

    fn release_scope_latches(&mut self, at: i64) -> ManageBatch {
        let mut seq = self.seq;
        let batch = self
            .manage
            .release_scope_latches(ACCOUNT, &mut seq, pit(at))
            .expect("release_scope_latches");
        self.seq = seq;
        self.take(batch)
    }

    fn kill(&mut self, engaged: bool, at: i64) -> ManageBatch {
        let mut seq = self.seq;
        let batch = self
            .manage
            .on_kill(ACCOUNT, engaged, &mut seq, pit(at))
            .expect("on_kill");
        self.seq = seq;
        self.take(batch)
    }

    /// The candidate's scenario closed (`invalidated` or not) at `at`.
    fn scenario_closed(&mut self, invalidated: bool, at: i64) -> ManageBatch {
        entry_gate::sync_manage_sources(&mut self.gates, MarketId::Kr, at, &BTreeMap::new());
        let session = self.calendar.session_state(at).ok();
        let batch = self
            .manage
            .on_candidate_closed(
                &candidate(),
                invalidated,
                &[],
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_candidate_closed");
        self.take(batch)
    }
}

/// STR-27 M1: a decided EXIT_BY_AVG stays decided until the lot is closed.
/// The decision writes the plan's main entry and legs off at once; the exit's
/// sell then ends without a fill (the venue cancels it) and the lot is back
/// `OPEN` — the next session's pullback into leg 2's old band sends the sell
/// again, never a buy. (Before the fix the decision was cleared once the sell
/// went out, the legs stayed planned, and leg 2 rested at 9,950 the next day.)
#[test]
fn an_exit_that_ends_unfilled_keeps_the_scenario_invalidated() {
    let mut lot = Lot::starter_filled();
    let exit = lot.close(9_700, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    let sell = plan.intents[0].intent_id().as_str().to_owned();
    for rung in ["main", "leg2", "leg3"] {
        assert_eq!(lot.rung(rung), RungStatus::Discarded, "{rung}");
    }
    lot.ack(&sell, kst(15, 22, 1));
    // While the sell works, a print decides nothing more — and keeps the
    // decision.
    let working = lot.mark(9_710, kst(15, 23, 0));
    assert!(plans(&working).is_empty(), "{:?}", working.outputs);
    assert!(
        holds(&working).is_empty(),
        "decided nothing, held nothing: {:?}",
        working.outputs
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
    lot.expire(&sell, kst(15, 30, 0));
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(STARTER_QTY));
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));

    let next = lot.mark(9_990, kst_on(23, 9, 30, 0));
    assert_eq!(buys(&next), 0, "{:?}", next.outputs);
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
}

/// STR-27 M2: X confirmed while one of the lot's buys is unknown (leg 2's
/// order lost) is decided all the same — `x_exit`, the candidate invalidated.
/// The lot holds the starter's shares, so since SB-50 the lost answer leaves
/// it open with leg 2 unknown (`STRATEGY.md` §14), and the exit is not held:
/// it goes out on the same print, and so does leg 2's withdrawal — an order
/// whose answer was lost may still work at the venue (SB-50-CXL: execd sends
/// that cancel once and applies nothing it answers). (Before STR-27 the
/// confirmed break was only a hold and no decision survived it; before SB-50
/// the sell waited for the reconciliation; before SB-50-CXL leg 2's cancel
/// waited for its answer.)
#[test]
fn an_x_break_confirmed_under_an_unknown_leg_is_sent_at_once() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    let lost = lot.fact(
        &leg2,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(15, 0, 0),
    );
    lot.exec(vec![lost]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert!(lot.state().has_unknown_buy());

    let sent = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
    let (cause, plan) = one_plan(&sent);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
    let withdrawal = ManageOutput::Cancel {
        position_id: lot.position_id.clone(),
        intent_id: leg2.clone(),
        reason: CancelReason::ExitWithdrawsBuy,
    };
    let withdraws_leg2 = |batch: &ManageBatch| batch.outputs.contains(&withdrawal);
    assert!(
        withdraws_leg2(&sent),
        "the exit and leg 2's withdrawal on one print: {:?}",
        sent.outputs
    );

    // Leg 2's answer: working, nothing bought. The cancel already went: it is
    // not asked again.
    let truth = lot.fact(
        &leg2,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Ack,
            order_id: Some(OrderId::new(format!("sim:{leg2}")).expect("order id")),
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: Some(Vec::new()),
        },
        kst(15, 23, 0),
    );
    let answered = lot.exec(vec![truth]);
    assert!(!lot.state().has_unknown_buy());
    assert!(!withdraws_leg2(&answered), "{:?}", answered.outputs);
}

/// SB-50-CXL (나), lead 46 2026-10-13: the withdrawal of the unknown leg 2
/// comes too late — the broker refuses the cancel, the leg had filled. The
/// refusal is evidence only (execd); the leg's fill reaches the lot once
/// execd releases it, the lot is larger than its exit, and the decided exit
/// sells the rest on the print after the first sell fills: no share bought
/// back after the exit stays held.
#[test]
fn a_leg_that_filled_before_its_withdrawal_is_sold_by_the_decided_exit() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    let leg_qty = lot.orders[&leg2].qty;
    let lost = lot.fact(
        &leg2,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(15, 0, 0),
    );
    lot.exec(vec![lost]);

    let sent = lot.close(9_700, kst(15, 22, 0));
    let (_, plan) = one_plan(&sent);
    let sell = plan.intents[0].intent_id().as_str().to_owned();
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
    lot.ack(&sell, kst(15, 22, 1));

    // The leg had filled whole; its fill arrives after the exit went out.
    lot.fill(&leg2, "f-leg2", leg_qty, 9_950, kst(15, 23, 0));
    assert_eq!(lot.state().qty(), shares(STARTER_QTY + leg_qty));
    lot.fill(&sell, "f-exit", STARTER_QTY, 9_700, kst(15, 24, 0));
    assert_eq!(lot.state().qty(), shares(leg_qty));

    let rest = lot.mark(9_790, kst(15, 25, 0));
    let (cause, plan) = one_plan(&rest);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(leg_qty));
}

/// STR-27 M2 on a frozen lot (lead 46 review of eb88bf1ff): the decided
/// EXIT_BY_AVG's sell loses its answer — a sell's lost answer still freezes
/// the held lot (SB-50 frees only a buy's) — and the decision survives the
/// freeze: a print meanwhile sends nothing and keeps `x_exit`; once a
/// reconciliation states the sell ended unfilled, the next print sends the
/// exit again, once.
#[test]
fn a_decided_exit_whose_sell_is_lost_is_sent_once_the_freeze_resolves() {
    let mut lot = Lot::starter_filled();
    let exit = lot.close(9_700, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    let sell = plan.intents[0].intent_id().as_str().to_owned();
    lot.ack(&sell, kst(15, 22, 1));
    let lost = lot.fact(
        &sell,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(15, 23, 0),
    );
    lot.exec(vec![lost]);
    assert_eq!(lot.state().phase(), PositionPhase::UnknownRecovery);

    let held = lot.mark(9_710, kst(15, 24, 0));
    assert!(plans(&held).is_empty(), "{:?}", held.outputs);
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));

    // The venue ended the sell unfilled.
    let truth = lot.fact(
        &sell,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Cancelled,
            order_id: Some(OrderId::new(format!("sim:{sell}")).expect("order id")),
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: Some(shares(STARTER_QTY)),
            counted_fill_ids: Some(Vec::new()),
        },
        kst(15, 25, 0),
    );
    lot.exec(vec![truth]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(STARTER_QTY));

    let sent = lot.mark(9_720, kst(15, 26, 0));
    let (cause, plan) = one_plan(&sent);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
}

/// STR-27 M3: while a decided EXIT_BY_AVG waits — the durable ledger is
/// behind the lot, so the sell is cut to nothing — the scenario's trigger
/// sends no main entry and the next day's pullback rests no leg. Two guards
/// stand: the decision wrote the planned main off (the trigger is no longer
/// this lot's), and a lot with a decided exit holds every buy
/// `SCENARIO_INVALIDATED`. (Before the fix the main went out at 10,500.)
#[test]
fn a_decided_exit_blocks_the_main_entry_and_the_legs() {
    let mut lot = Lot::starter_filled();
    lot.ledger(0);
    let held = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(sells(&held), 0, "{:?}", held.outputs);
    // Held for the ledger (g20d, escalated LEDGER_BEHIND), by no other gate.
    assert!(
        holds(&held)
            .iter()
            .all(|(_, reason)| *reason == HoldReason::LedgerBehind)
            && holds(&held).contains(&(Cause::ExitByAvgStopLoss, HoldReason::LedgerBehind)),
        "{:?}",
        held.outputs
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
    assert_eq!(lot.rung("main"), RungStatus::Discarded);

    let at = kst_on(23, 10, 0, 0);
    lot.fresh(at);
    let mut seq = lot.seq.max(1_000);
    let answered = lot
        .manage
        .on_main_trigger(
            &trigger_draft(at, scenario(kst(10, 0, 0))),
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger");
    lot.seq = seq;
    if let Some(batch) = answered {
        assert_eq!(buys(&batch), 0, "{:?}", batch.outputs);
        assert!(
            moves(&batch).iter().any(|answer| matches!(
                answer,
                CandidateMove::TriggerReleased {
                    reason: "SCENARIO_INVALIDATED",
                    ..
                }
            )),
            "{:?}",
            batch.outputs
        );
    }
    let pullback = lot.mark(9_990, kst_on(23, 10, 1, 0));
    assert_eq!(buys(&pullback), 0, "{:?}", pullback.outputs);
}

/// STR-27 M4: only a `DAY` expiry re-arms a leg. Leg 2 cancelled at 11:00 by
/// somebody this lot never asked — execd's kill sweep, an operator, a drain
/// during the session — ended before the session's completion and is never
/// planned again. (Before the fix any cancel the lot had not asked for counted
/// as the expiry.)
#[test]
fn a_leg_cancelled_during_the_session_is_not_re_armed() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(11, 0, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    // The control: the same leg ended at the session's completion re-arms.
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
}

/// OVERHAUL-1103 O-24 (096770 SK이노베이션, 11-02 → 11-03; 161890 · 443060 · 259960 11-03 → 11-04):
/// the install stops the stack after the close (15:43) and the host's drain asks the resting leg
/// to cancel `DRAIN_RESTING_BUY`; the venue refuses (its `DAY` order is past the session), execd
/// restarts and its reconcile states the order `CANCELLED` at 16:48. That end is the venue's
/// expiry — the drain sets no latch (SB-48 D2) — so the next session's first print re-arms the leg
/// at 9,950 × 47 and lays it again. Before the fix the drain's stamp read as somebody's cancel and
/// the leg stayed reaped for good. The control: a drain whose cancel ends the order inside the
/// session (11:00) is still never re-armed (STR-27 M4).
#[test]
fn a_leg_drained_after_the_close_is_re_armed_the_next_session() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    let mut seq = lot.seq;
    let drained = lot
        .manage
        .on_drain(ACCOUNT, &mut seq, pit(kst(15, 43, 16)))
        .expect("on_drain");
    lot.seq = seq;
    assert!(
        drained.outputs.contains(&ManageOutput::Cancel {
            position_id: lot.position_id.clone(),
            intent_id: leg2.clone(),
            reason: CancelReason::DrainRestingBuy,
        }),
        "{:?}",
        drained.outputs
    );
    let refused = vec![
        lot.fact(&leg2, OrderEvent::CancelRequested, kst(15, 43, 16)),
        lot.fact(&leg2, OrderEvent::CancelRejected, kst(15, 43, 17)),
    ];
    lot.exec(refused);
    let resolved = lot.fact(
        &leg2,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Cancelled,
            order_id: Some(OrderId::new(format!("sim:{leg2}")).expect("order id")),
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: Some(shares(47)),
            counted_fill_ids: None,
        },
        kst(16, 48, 31),
    );
    lot.exec(vec![resolved]);
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    assert_eq!(
        lot.memory().buy_cancel_reason(&leg2),
        Some(CancelReason::DrainRestingBuy)
    );

    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
    assert!(
        next.links
            .iter()
            .any(|link| link.item.id().contains(":LADDER_REARM:")),
        "{:?}",
        next.links
    );
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_ne!(plan.intents[0].intent_id().as_str(), leg2);
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));

    // The control: drained at 11:00, its cancel acknowledged inside the session.
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    let mut seq = lot.seq;
    lot.manage
        .on_drain(ACCOUNT, &mut seq, pit(kst(11, 0, 0)))
        .expect("on_drain");
    lot.seq = seq;
    lot.expire(&leg2, kst(11, 0, 5));
    assert_eq!(
        lot.memory().buy_cancel_reason(&leg2),
        Some(CancelReason::DrainRestingBuy)
    );
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Reaped,
        "a cancel inside the session"
    );
}

/// OVERHAUL-1103 O-24b (lead decision 11-04; MNST · WDS · OMCL · IBM 10-23
/// `ACCOUNT_TRUTH_NOT_HEALTHY`, 008930 10-30 `STALE_POSITION_REVISION`): a leg the preflight refused
/// for a reason of the moment keeps the refusal and is laid again the next session — 9,950 × 47
/// under a new intent, `LADDER_REARM`, X unchanged — never the same session. A refusal that would
/// refuse the same order again (the price band) keeps it ended. Before the fix every refused leg
/// stayed reaped for good (`leg_rearms` read `CANCELLED` only).
#[test]
fn a_leg_refused_for_a_reason_of_the_moment_is_re_armed_the_next_session() {
    let mut lot = Lot::starter_filled();
    let leg = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    let refused = lot.fact(&leg, denied("ACCOUNT_TRUTH_NOT_HEALTHY"), kst(10, 6, 1));
    lot.exec(vec![refused]);
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    assert_eq!(
        lot.memory().leg_refusal(&leg),
        Some("ACCOUNT_TRUTH_NOT_HEALTHY")
    );
    assert!(
        lot.manage.refused_legs_unread().is_empty(),
        "kept at the fact"
    );
    lot.mark(10_050, kst(11, 0, 0));
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Reaped,
        "never the same session"
    );

    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
    assert!(
        next.links
            .iter()
            .any(|link| link.item.id().contains(":LADDER_REARM:")),
        "{:?}",
        next.links
    );
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_ne!(plan.intents[0].intent_id().as_str(), leg);
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));

    // The price band would refuse it again: never re-armed.
    let mut lot = Lot::starter_filled();
    let leg = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    let refused = lot.fact(&leg, denied("PRICE_OUTSIDE_DAILY_LIMIT"), kst(10, 6, 1));
    lot.exec(vec![refused]);
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped, "a lasting refusal");
    // A refusal kept stays: the ledger's reading never replaces it.
    lot.manage
        .note_leg_refusal(&leg, &denied_text("SESSION_CLOSED"));
    assert_eq!(
        lot.memory().leg_refusal(&leg),
        Some("PRICE_OUTSIDE_DAILY_LIMIT")
    );
}

/// OVERHAUL-1103 O-24b (INSTALL-20261104b #9 — MNST · IBM, refused 10-23/24 before lots kept
/// refusals): a lot restored from a sidecar written without `ladder.leg_refused` lists its refused
/// leg as unread; the runner's ledger reading (`HostService::latest_refusal_of`, the preflight
/// record exactly as tests/runner_seam.rs `the_ledger_states_each_refused_orders_latest_refusal`
/// reads it back) is kept as its code, the list empties, the same session stays REAPED, and the
/// next session re-arms the leg at its price and size. A venue code the registry does not list
/// keeps an old leg ended.
#[test]
fn a_leg_refused_before_lots_kept_refusals_is_re_armed_from_the_ledger_reading() {
    let old_sidecar = |lot: &mut Lot| {
        let mut snapshot = lot.manage.snapshot().expect("snapshot");
        for row in &mut snapshot.lots {
            if let Some(ladder) = row
                .sidecar
                .get_mut("ladder")
                .and_then(|l| l.as_object_mut())
            {
                ladder.remove("leg_refused");
            }
        }
        lot.manage =
            ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
    };
    let ledger = |code: &str| {
        format!(
            r#"{{"reason":"{code}","detail":"the account's broker reads are STALE and BUY ADD adds risk","escalate":false}}"#
        )
    };

    let mut lot = Lot::starter_filled();
    let leg = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    let refused = lot.fact(&leg, denied("BROKER_READ_STALE"), kst(10, 6, 1));
    lot.exec(vec![refused]);
    old_sidecar(&mut lot);
    assert_eq!(lot.memory().leg_refusal(&leg), None, "an old sidecar");
    assert_eq!(lot.manage.refused_legs_unread(), vec![leg.clone()]);
    lot.manage
        .note_leg_refusal(&leg, &ledger("BROKER_READ_STALE"));
    assert_eq!(lot.memory().leg_refusal(&leg), Some("BROKER_READ_STALE"));
    assert!(lot.manage.refused_legs_unread().is_empty(), "read once");
    // The reading survives the next restart.
    let snapshot = lot.manage.snapshot().expect("snapshot");
    lot.manage = ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
    assert_eq!(lot.memory().leg_refusal(&leg), Some("BROKER_READ_STALE"));
    lot.mark(10_050, kst(11, 0, 0));
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Reaped,
        "never the same session"
    );
    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
    let (cause, plan) = one_plan(&next);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_ne!(plan.intents[0].intent_id().as_str(), leg);

    // A venue code the registry does not list: the old leg stays ended.
    let mut lot = Lot::starter_filled();
    let leg = one_plan(&lot.mark(9_990, kst(10, 6, 0))).1.intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    let refused = lot.fact(&leg, denied("BROKER_READ_STALE"), kst(10, 6, 1));
    lot.exec(vec![refused]);
    old_sidecar(&mut lot);
    lot.manage.note_leg_refusal(&leg, "APBK0919");
    assert_eq!(lot.memory().leg_refusal(&leg), Some("APBK0919"));
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped, "a lasting refusal");
}

/// OVERHAUL-1103 O-24c (lead safety check 11-04, OMCL · GCT: the stop refused `SESSION_CLOSED` at
/// the close, the lot back to `OPEN`): leg 2 expires at day 1's close; day 2 opens at H — no ladder
/// action at H (l5), the protective exit goes and is refused; the price comes back over H and the
/// leg is neither re-armed nor laid, nor leg 3: no leg's buy beside a stop that has not sold
/// (`exit_pending`, AGENTS §2).
#[test]
fn no_leg_is_re_armed_or_laid_beside_a_stop_that_has_not_sold() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    let touch = lot.mark(9_600, kst_on(23, 9, 30, 0));
    let sell = plans(&touch)
        .into_iter()
        .find(|(_, plan)| plan.intents[0].side() == Side::Sell)
        .map(|(_, plan)| plan.intents[0].intent_id().as_str().to_owned())
        .expect("the protective sell");
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Reaped,
        "no ladder action at H"
    );
    let refused = lot.fact(&sell, denied("SESSION_CLOSED"), kst_on(23, 9, 30, 1));
    lot.exec(vec![refused]);
    let back = lot.mark(10_050, kst_on(23, 9, 31, 0));
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Reaped,
        "not re-armed beside the stop"
    );
    assert_eq!(lot.rung("leg3"), RungStatus::Planned, "nor laid");
    assert_eq!(buys(&back), 0, "{:?}", back.outputs);
}

/// The reason text of [`denied`].
fn denied_text(code: &str) -> String {
    match denied(code) {
        OrderEvent::PreflightDenied { reason } => reason,
        _ => unreachable!(),
    }
}

/// O-24b: which refusals are of the moment — by the head of the kept refusal, O-30's
/// `PREFLIGHT_UNOBSERVED: <why>` included; every listed code is the registry's (O-30 registers its
/// own on its branch).
#[test]
fn a_refusal_of_the_moment_is_read_by_its_registry_code() {
    use stock_host::composition::manage::{LEG_REFUSALS_OF_THE_MOMENT, leg_refusal_retries};
    assert!(leg_refusal_retries("ACCOUNT_TRUTH_NOT_HEALTHY"));
    assert!(leg_refusal_retries("SESSION_CLOSED"));
    assert!(leg_refusal_retries(
        "PREFLIGHT_UNOBSERVED: market_snapshot: no observation"
    ));
    assert!(leg_refusal_retries("INSUFFICIENT_BUYING_POWER"));
    for lasting in [
        "PRICE_OUTSIDE_DAILY_LIMIT",
        "QTY_NOT_POSITIVE",
        "INSTRUMENT_HALTED",
        "KILL_ENGAGED",
        "PERMANENT_REJECT: APBK0919",
        "REJECTED",
        "",
    ] {
        assert!(!leg_refusal_retries(lasting), "{lasting}");
    }
    for code in LEG_REFUSALS_OF_THE_MOMENT {
        assert!(
            code == "PREFLIGHT_UNOBSERVED"
                || stock_reasons::Reason::all().any(|reason| reason.code() == code),
            "{code} is no registry code"
        );
    }
}

/// FIX-1025 H3 (lead 10-25, replacing Review C2's `LEG_WINDOW_CLOSED`): a leg
/// still resting a minute before the regular session ends stays — no cancel on
/// the clock; its `DAY` order ends with the session and the next session
/// re-arms it with `X` unchanged.
#[test]
fn a_leg_rests_through_the_close_and_is_re_armed_the_next_session() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    let at = kst(15, 19, 0);
    lot.fresh(at);
    let mut seq = lot.seq;
    let batch = lot
        .manage
        .on_clock(&lot.calendar, &lot.gates, &mut seq, pit(at))
        .expect("on_clock");
    lot.seq = seq;
    let batch = lot.take(batch);
    assert!(
        !batch.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Cancel { intent_id, .. } if *intent_id == leg2
        )),
        "{:?}",
        batch.outputs
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "it rests");
    lot.expire(&leg2, kst(15, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));
}

/// STR-27 M4 (§4-1 "kill 해제 뒤 자동 재무장하지 않는다"): leg 2 expires at the
/// close; the kill engages before the next session and is released in it —
/// the expired leg is never re-armed: a resumption after a human stop is a new
/// decision. (Before the fix the release let the next print re-arm it.)
#[test]
fn a_kill_released_never_re_arms_a_leg() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    lot.kill(true, kst_on(23, 8, 50, 0));
    lot.kill(false, kst_on(23, 9, 10, 0));
    let laid = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    // Leg 3, never sent, is only held by a kill: released, it rests at once.
    assert_eq!(one_plan(&laid).1.intents[0].limit(), Some(price(9_850)));
}

/// Audit 11-01 (정민님 '권장대로'): a scope hold — 자동매매 OFF or the daily loss limit, the account's
/// kill switch never engaged — withdraws the resting buys as a kill does, but its release is no
/// new decision: the expired leg re-arms at the next print, as it would without the hold.
#[test]
fn a_scope_hold_released_re_arms_the_leg() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    lot.scope_hold(true, kst_on(23, 8, 50, 0));
    lot.scope_hold(false, kst_on(23, 9, 10, 0));
    let laid = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_ne!(lot.rung("leg2"), RungStatus::Reaped, "{:?}", laid.outputs);
}

/// Audit 11-01: a latch set off by a kill goes back on through `release_scope_latches` (the
/// runner calls it only for an account whose kill switch never engaged — a scope hold's latch of
/// before the fix); the expired leg then re-arms.
#[test]
fn a_released_scope_latch_re_arms_the_leg() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    lot.kill(true, kst_on(23, 8, 50, 0));
    lot.kill(false, kst_on(23, 9, 10, 0));
    lot.release_scope_latches(kst_on(23, 9, 20, 0));
    let laid = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_ne!(lot.rung("leg2"), RungStatus::Reaped, "{:?}", laid.outputs);
}

/// STR-27 M5: no scenario, no re-arm. Leg 2 expires at the close and the
/// candidate's scenario closes after it (superseded — not invalidated): its
/// planned rungs are written off and the expired leg is never planned again.
/// (Before the fix the next session re-armed it.)
#[test]
fn a_closed_scenario_never_re_arms_a_leg() {
    let mut lot = Lot::starter_filled();
    let leg2 = lot.rest_leg2();
    lot.expire(&leg2, kst(15, 30, 0));
    lot.scenario_closed(false, kst(15, 45, 0));
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
}

/// STR-27 M5: a close under X not yet confirmed (a package that confirms on
/// two closes) leaves the scenario in doubt — no re-arm on it. Day 22 closes
/// at 9,700 (broken, one of two), leg 2 expires; day 23 re-arms nothing; day
/// 23 closes at 9,900 (X holds again); day 24 re-arms leg 2. (Before the fix
/// day 23 re-armed it on the unconfirmed break.)
#[test]
fn an_unconfirmed_x_break_holds_the_re_arm() {
    let mut starter = Starter::new();
    starter.package = LazyLock::force(&TWO_CLOSES);
    let mut lot = Lot::starter_filled_at(&starter, 10_000);
    let leg2 = lot.rest_leg2();
    let judged = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(sells(&judged), 0, "one close of two: {:?}", judged.outputs);
    assert_eq!(
        lot.memory().x_exit(),
        None,
        "one close of two decides no exit"
    );
    assert!(lot.memory().x_confirm().expect("judged").broken);
    lot.expire(&leg2, kst(15, 30, 0));
    lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    lot.close(9_900, kst_on(23, 15, 22, 0));
    assert!(!lot.memory().x_confirm().expect("judged").broken);
    lot.mark(10_050, kst_on(24, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "re-armed and laid");
}

/// STR-27 M7: the scenario an X break or an H touch ended is invalidated —
/// the candidate is closed `THESIS_INVALIDATED` and never entered again (the
/// runner's `close_candidate` under the registry's usual cooldown). A stop
/// that was raised off H (a break-even) is a trail, not H: no invalidation.
#[test]
fn an_x_break_or_an_h_touch_invalidates_the_candidate() {
    let mut lot = Lot::starter_filled();
    let exit = lot.close(9_700, kst(15, 22, 0));
    assert_eq!(
        moves(&exit),
        vec![CandidateMove::Invalidated {
            candidate: candidate(),
            cause: "EXIT_BY_AVG_STOP_LOSS",
        }]
    );

    let mut lot = Lot::starter_filled();
    let exit = lot.mark(9_600, kst(10, 11, 0));
    assert_eq!(sells(&exit), 1, "{:?}", exit.outputs);
    assert_eq!(
        moves(&exit),
        vec![CandidateMove::Invalidated {
            candidate: candidate(),
            cause: "PROTECTIVE_STOP",
        }]
    );
    // With the candidate closed invalidated, the X exit owns the lot's way
    // out: the close adds no second exit.
    let mut lot = Lot::starter_filled();
    lot.instrument().quote = QuoteState::Unusable;
    lot.close(9_700, kst(15, 22, 0));
    let closed = lot.scenario_closed(true, kst(15, 22, 30));
    assert_eq!(sells(&closed), 0, "{:?}", closed.outputs);
    // No second exit decided — not one the unusable quote holds.
    assert!(
        holds(&closed)
            .iter()
            .all(|(cause, _)| *cause != Cause::ThesisInvalidated),
        "{:?}",
        closed.outputs
    );
}

/// §4-1 "근사 오차는 다음 날 실제 종가와 대조해 기록" (STR-27): the day's
/// judgement read 9,900 (X holds); the next session's first bar view carries
/// the day's D1 close 9,880 — the lot sets it beside the judged print and puts
/// both on the tape with the gap (9,900 − 9,880) × 10⁴ / 9,880 = 20.24 → 20 bp.
/// Once: the next bar records nothing more.
#[test]
fn the_judged_print_is_set_beside_the_actual_close() {
    let mut lot = Lot::starter_filled();
    lot.close(9_900, kst(15, 21, 0));
    let judged = lot.memory().x_confirm().expect("judged");
    assert_eq!(
        (judged.price, judged.actual_close),
        (Some(price(9_900)), None)
    );
    let mut bars = store();
    let daily = Some((kst(15, 30, 0), 9_880));
    let batch = bar_full(
        &mut lot,
        &mut bars,
        kst_on(23, 9, 15, 0),
        [10_000, 10_010, 9_990, 10_000],
        None,
        daily,
    );
    let link = batch
        .links
        .iter()
        .find(|link| link.item.id().contains(":INVALIDATION_JUDGEMENT:"))
        .expect("the record");
    let numbers = numbers(link);
    assert_eq!(numbers["x_judged_print"], 9_900);
    assert_eq!(numbers["x_actual_close"], 9_880);
    assert_eq!(numbers["x_close_gap_bp"], 20);
    assert_eq!(
        lot.memory().x_confirm().expect("judged").actual_close,
        Some(price(9_880))
    );
    let again = bar_full(
        &mut lot,
        &mut bars,
        kst_on(23, 9, 30, 0),
        [10_000, 10_010, 9_990, 10_000],
        None,
        daily,
    );
    assert!(
        !again
            .links
            .iter()
            .any(|link| link.item.id().contains(":INVALIDATION_JUDGEMENT:"))
    );
}

/// 2026-10-28 (the position-management audit's #4, coordinator D — 000080 10-27: the 15:19 print
/// under X, the close over it, sold the next morning): the day's judgement reads 9,700 under X
/// 9,800 — `EXIT_BY_AVG_STOP_LOSS` latched, its sell sent and ended unfilled at the close. The next
/// bar view carries the day's settled D1 close 9,850, over X: the latch goes back to Holding
/// (`EXIT_X_BREAK_UNLATCHED`), and the next print sells nothing. A settled close of 9,700 confirms
/// the break: the latch stands and the bar sells. A sell that sold a share keeps it too.
#[test]
fn a_settled_close_over_x_unlatches_the_judged_break() {
    let latched = |lot: &mut Lot| {
        let exit = lot.close(9_700, kst(15, 22, 0));
        let (cause, plan) = one_plan(&exit);
        assert_eq!(cause, Cause::ExitByAvgStopLoss);
        let sell = plan.intents[0].intent_id().as_str().to_owned();
        lot.ack(&sell, kst(15, 22, 1));
        assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
        sell
    };

    let mut lot = Lot::starter_filled();
    let sell = latched(&mut lot);
    lot.expire(&sell, kst(15, 30, 0));
    let mut bars = store();
    let held = bar_full(
        &mut lot,
        &mut bars,
        kst_on(23, 9, 15, 0),
        [9_900, 9_920, 9_880, 9_900],
        None,
        Some((kst(15, 30, 0), 9_850)),
    );
    assert!(
        recorded(&held).contains(&"EXIT_X_BREAK_UNLATCHED"),
        "{:?}",
        held.outputs
    );
    assert_eq!(sells(&held), 0, "{:?}", held.outputs);
    assert_eq!(lot.memory().x_exit(), None);
    let next = lot.mark(9_890, kst_on(23, 9, 30, 0));
    assert_eq!(sells(&next), 0, "{:?}", next.outputs);
    assert_eq!(lot.state().qty(), shares(STARTER_QTY));

    let mut lot = Lot::starter_filled();
    let sell = latched(&mut lot);
    lot.expire(&sell, kst(15, 30, 0));
    let mut bars = store();
    let broke = bar_full(
        &mut lot,
        &mut bars,
        kst_on(23, 9, 15, 0),
        [9_720, 9_740, 9_690, 9_710],
        None,
        Some((kst(15, 30, 0), 9_700)),
    );
    assert!(
        !recorded(&broke).contains(&"EXIT_X_BREAK_UNLATCHED"),
        "{:?}",
        broke.outputs
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));

    let mut lot = Lot::starter_filled();
    let sell = latched(&mut lot);
    lot.fill(&sell, "fill-x-part", 10, 9_700, kst(15, 25, 0));
    lot.expire(&sell, kst(15, 30, 0));
    assert_eq!(lot.state().qty(), shares(STARTER_QTY - 10));
    let mut bars = store();
    let sold = bar_full(
        &mut lot,
        &mut bars,
        kst_on(23, 9, 15, 0),
        [9_900, 9_920, 9_880, 9_900],
        None,
        Some((kst(15, 30, 0), 9_850)),
    );
    assert!(
        !recorded(&sold).contains(&"EXIT_X_BREAK_UNLATCHED"),
        "{:?}",
        sold.outputs
    );
    assert_eq!(lot.memory().x_exit(), Some(Cause::ExitByAvgStopLoss));
}

/// The closing judgement on a print no decision may read decides nothing —
/// and says so (`INVALIDATION_JUDGEMENT` held `DATA_NOT_ACTIONABLE`) instead
/// of passing in silence.
#[test]
fn a_closing_print_no_decision_may_read_is_held_and_said() {
    let mut lot = Lot::starter_filled();
    let mut fact = Lot::print(9_700, kst(15, 22, 0));
    fact.quality = Quality::Stale;
    lot.fresh(kst(15, 22, 0));
    let session = lot.calendar.session_state(kst(15, 22, 0)).ok();
    let batch = lot
        .manage
        .on_close_confirm(
            &Mark {
                fact: &fact,
                price: price(9_700),
                session,
                delivery_seq: 11,
            },
            &lot.calendar,
            &lot.gates,
            &mut lot.seq,
            pit(kst(15, 22, 0)),
        )
        .expect("on_close_confirm");
    assert_eq!(sells(&batch), 0);
    assert_eq!(
        holds(&batch),
        vec![(Cause::InvalidationJudgement, HoldReason::DataNotActionable)]
    );
    assert!(lot.memory().x_confirm().is_none());
}

// ── a person's ticket (owner ticket design 2026-10-19, lead 10-19) ─────────────
//
// The starter's order (71 at 10,000, the scenario's stop H 9,600) as a person's first leg, their
// legs below it — 30 at 9,950, 40 at 9,850, rising shares — their stop lines 60 at 9,700 and 81
// at 9,600 (every leg's 141 shares, the lowest the lot's stop), on the X-model package (its own X
// 9,800 less 50 bp judges the close unless the person drew a line). 1R = every leg filled and
// stopped at the lowest line: 71 × 400 + 30 × 350 + 40 × 250 = 48,900.

fn ticket_plan() -> StarterPlan {
    StarterPlan {
        budget_1r: money(71 * 400 + 30 * 350 + 40 * 250),
        rungs: vec![
            PlannedRung {
                id: "leg2".to_owned(),
                kind: RungKind::Ladder,
                price: price(9_950),
                qty: shares(30),
            },
            PlannedRung {
                id: "leg3".to_owned(),
                kind: RungKind::Ladder,
                price: price(9_850),
                qty: shares(40),
            },
        ],
        origin: LadderOrigin::Person,
    }
}

fn line(at: i64, qty: i64) -> TicketLine {
    TicketLine {
        price: price(at),
        qty: shares(qty),
    }
}

fn ticket(tps: Vec<TicketLine>, invalidation: Option<i64>) -> TicketLines {
    TicketLines {
        stops: vec![line(9_700, 60), line(H, 81)],
        tps,
        invalidation: invalidation.map(price),
        legs: BTreeMap::from([("leg2".to_owned(), false), ("leg3".to_owned(), false)]),
        ended: BTreeMap::new(),
    }
}

/// The take-profit touch orders a batch planned.
fn take_profits(batch: &ManageBatch) -> Vec<&ExecutionPlan> {
    plans(batch)
        .into_iter()
        .filter(|(cause, _)| *cause == Cause::HumanTp)
        .map(|(_, plan)| plan)
        .collect()
}

impl Lot {
    /// A person's ticket opened with `plan` and `lines`, its first leg filled whole at 10,000.
    fn ticket_filled_with(plan: &StarterPlan, lines: &TicketLines) -> Lot {
        let mut lot = Lot::open_as(&Starter::new(), Some((plan, lines)));
        let intent = lot.starter.clone();
        let at = kst(10, 0, 1);
        lot.ack(&intent, at);
        lot.fill(&intent, "f-ticket", lot.starter_qty, 10_000, at);
        let qty = lot.starter_qty;
        lot.ledger(qty);
        lot
    }

    fn ticket_filled(lines: &TicketLines) -> Lot {
        Lot::ticket_filled_with(&ticket_plan(), lines)
    }

    /// A person's `LOT_LINES` of the lot at `at` (`ManageRuntime::on_human_lot_lines`: a brake,
    /// no gate, no session), its batch taken.
    fn lines(
        &mut self,
        stops: Option<Vec<TicketLine>>,
        tps: Option<Vec<TicketLine>>,
        invalidation: Option<Option<i64>>,
        at: i64,
    ) -> LotLinesOutcome {
        self.fresh(at);
        let request = LotLinesRequest {
            command_id: format!("cmd-lines-{at}"),
            position_id: self.position_id.clone(),
            stops,
            tps,
            invalidation: invalidation.map(|line| line.map(price)),
            keep_legs: None,
        };
        let (batch, outcome) = self
            .manage
            .on_human_lot_lines(
                &request,
                Some(SessionState::Regular),
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_human_lot_lines");
        self.take(batch);
        outcome
    }

    /// The instrument's book at `bid` / `ask`, a second old at `at`.
    fn quote(&mut self, bid: i64, ask: i64, at: i64) {
        let book = PreflightQuote::new(
            price(bid),
            price(ask),
            shares(1_000),
            shares(1_000),
            at - NS,
            Quality::Healthy,
        )
        .expect("quote");
        let instrument = self.instrument();
        instrument.quote = QuoteState::Usable;
        instrument.book = Some(book);
    }

    /// The engine clock at `at` (`ManageRuntime::on_clock`), its batch taken.
    fn tick_clock(&mut self, at: i64) -> ManageBatch {
        self.fresh(at);
        let mut seq = self.seq;
        let batch = self
            .manage
            .on_clock(&self.calendar, &self.gates, &mut seq, pit(at))
            .expect("on_clock");
        self.seq = seq;
        self.take(batch)
    }
}

/// Owner ticket design 2026-10-19: a ticket's later legs are the lot's planned rungs of the
/// person's shares (rising: the quantities are theirs), the 1R every leg filled and stopped at
/// the lowest line, and that lowest line is the lot's stop — the one x3, the 1R and
/// `BELOW_INVALIDATION` read. The ladder sends a leg as it does any leg — within 1 % above it —
/// as the person's order.
#[test]
fn a_tickets_legs_are_planned_rungs_and_its_lowest_line_is_the_lots_stop() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    assert_eq!(lot.state().initial_risk_1r(), money(48_900));
    assert_eq!(lot.state().stop(), Some(price(H)));
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
    assert_eq!(line_qty(lot.state()), 141, "held 71 and every leg to come");
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(9_700, 60), line(H, 81)]
    );
    let near = lot.mark(9_990, kst(10, 6, 0));
    let (cause, plan) = one_plan(&near);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(30), "the person's shares");
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(stock_domain::human::ActionActor::Human),
        "the person's order"
    );
}

/// Lead decision 2 (10-19): a person's leg that did not fill does not die at the session's end —
/// it rests through the close, as every leg (FIX-1025 H3: no withdrawal before the closing call),
/// its `DAY` order ends with the session, and it is laid again the next session at its price and
/// shares and sent again at once (ladder l11, 2026-10-22: no arming band).
#[test]
fn a_tickets_unfilled_leg_carries_over_to_the_next_session() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    let leg2 = lot.rest_leg2();
    let closing = lot.tick_clock(kst(15, 19, 0));
    assert!(
        !closing.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Cancel { intent_id, .. } if *intent_id == leg2
        )),
        "{:?}",
        closing.outputs
    );
    lot.expire(&leg2, kst(15, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Reaped);
    let again = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working, "laid again and sent");
    let (cause, plan) = one_plan(&again);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(
        (plan.intents[0].limit(), plan.intents[0].qty()),
        (Some(price(9_950)), shares(30))
    );
}

/// Owner ticket design 2026-10-19 (lead contract): a `LOT_LINES` is judged per share — no
/// share's stop may fall, so moving shares from the higher line to the lower one is refused, and
/// the lines' shares are the lot's (held and still to buy); a refused batch changes nothing.
/// Raised, the highest line withdraws the legs at or under it (leg 3 at 9,850 under 9,900: they
/// would buy under a stop), their shares coming off the lowest line, and the lowest line raised
/// is the lot's stop.
#[test]
fn lot_lines_raise_every_share_and_withdraw_the_legs_under_the_highest_line() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    let at = kst(10, 10, 0);
    let refused = |outcome: &LotLinesOutcome| match outcome {
        LotLinesOutcome::Refused { code, .. } => code.clone(),
        LotLinesOutcome::Applied { detail } => panic!("applied: {detail}"),
    };
    let lowered = lot.lines(Some(vec![line(9_700, 40), line(H, 101)]), None, None, at);
    assert_eq!(refused(&lowered), "EXEC_STOP_LINE_LOWERED");
    let short = lot.lines(Some(vec![line(9_700, 60), line(H, 80)]), None, None, at);
    assert_eq!(refused(&short), "EXEC_LINE_QTY_MISMATCH");
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(9_700, 60), line(H, 81)],
        "refused whole: unchanged"
    );
    let up = lot.lines(Some(vec![line(9_700, 80), line(H, 61)]), None, None, at);
    assert!(matches!(up, LotLinesOutcome::Applied { .. }), "{up:?}");
    let raised = lot.lines(
        Some(vec![line(9_900, 80), line(H, 61)]),
        None,
        None,
        at + NS,
    );
    assert!(
        matches!(raised, LotLinesOutcome::Applied { .. }),
        "{raised:?}"
    );
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded, "under the line");
    // The desk's leg state reads why (`TicketLines::ended`): withdrawn under a stop line.
    assert_eq!(
        lot.memory()
            .ticket()
            .and_then(|ticket| ticket.ended.get("leg3"))
            .map(String::as_str),
        Some("LADDER_LEG_WITHDRAWN_BELOW_STOP")
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned, "over it");
    assert_eq!(line_qty(lot.state()), 101);
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(9_900, 80), line(H, 21)],
        "leg 3's shares came off the lowest line"
    );
    assert_eq!(lot.state().stop(), Some(price(H)));
    let unchanged = lot.lines(
        Some(vec![line(9_900, 80), line(H, 21)]),
        None,
        None,
        at + 2 * NS,
    );
    assert_eq!(refused(&unchanged), "EXEC_LINES_UNCHANGED");
    let lowest = lot.lines(
        Some(vec![line(9_900, 80), line(9_650, 21)]),
        None,
        None,
        at + 3 * NS,
    );
    assert!(
        matches!(lowest, LotLinesOutcome::Applied { .. }),
        "{lowest:?}"
    );
    assert_eq!(
        lot.state().stop(),
        Some(price(9_650)),
        "the lowest line raised is the lot's stop"
    );
}

/// Owner ticket design 2026-10-19 (exit x3h): a print at or under the person's higher stop line
/// sells that line's shares — a protective partial sale, the rest under the lot's stop — and its
/// fill takes them off the lines.
#[test]
fn a_tickets_higher_stop_line_sells_its_shares_on_its_touch() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    let touch = lot.mark(9_700, kst(10, 10, 0));
    let sales: Vec<(Cause, &ExecutionPlan)> = plans(&touch)
        .into_iter()
        .filter(|(_, plan)| plan.intents[0].side() == Side::Sell)
        .collect();
    let [(cause, plan)] = sales.as_slice() else {
        panic!("one sale: {:?}", touch.outputs);
    };
    assert_eq!(*cause, Cause::HumanStopLine);
    assert_eq!(plan.intents[0].qty(), shares(60), "the line's shares");
    let sale = plan.intents[0].intent_id().as_str().to_owned();
    lot.ack(&sale, kst(10, 10, 1));
    lot.fill(&sale, "f-line", 60, 9_700, kst(10, 10, 2));
    assert_eq!(lot.state().qty(), shares(11));
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(H, 11)],
        "the line it sold is gone; the lot's stop covers the rest"
    );
}

/// Owner ticket design 2026-10-19: a person's invalidation line is judged on the close as the
/// lot's `X` is — one close under it, no buffer — and its break exits the whole lot and writes
/// its unsent legs off; cleared (`LOT_LINES`), the close is judged on the package's own `X` again.
#[test]
fn a_tickets_invalidation_line_exits_the_lot_on_its_first_close_under_it() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), Some(9_900)));
    let held = lot.close(9_900, kst(15, 21, 0));
    assert_eq!(
        sells(&held),
        0,
        "at the line is not under it: {:?}",
        held.outputs
    );
    let exit = lot.close(9_890, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY), "the whole lot");
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);

    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), Some(9_900)));
    let cleared = lot.lines(None, None, Some(None), kst(14, 0, 0));
    assert!(
        matches!(cleared, LotLinesOutcome::Applied { .. }),
        "{cleared:?}"
    );
    let kept = lot.close(9_760, kst(15, 22, 0));
    assert_eq!(
        sells(&kept),
        0,
        "over the package's X less its buffer (9,751): {:?}",
        kept.outputs
    );
}

/// Owner ticket design 2026-10-19 (lead decision 3): a ticket's take-profit lines are resting
/// `LIMIT` sells — on Shadow the nearest rests whatever the bid, alone (one sell at a time), for
/// its own shares; the price coming to the lot's leg makes it yield (the leg is the pair's one
/// side then). The lines' shares are at most the lot's.
#[test]
fn a_tickets_nearest_take_profit_rests_alone_and_yields_to_a_leg() {
    let mut lot = Lot::ticket_filled(&ticket(vec![line(10_300, 30), line(10_500, 41)], None));
    let at = kst(10, 10, 0);
    lot.quote(10_050, 10_060, at);
    let first = lot.tick_clock(at);
    let placed = take_profits(&first);
    let [tp] = placed.as_slice() else {
        panic!("one take-profit: {:?}", first.outputs);
    };
    assert_eq!(
        (tp.intents[0].limit(), tp.intents[0].qty()),
        (Some(price(10_300)), shares(30)),
        "the nearest line, its shares"
    );
    let touch = tp.intents[0].intent_id().as_str().to_owned();
    lot.ack(&touch, at + NS);
    lot.quote(10_050, 10_060, at + 2 * NS);
    assert!(
        take_profits(&lot.tick_clock(at + 2 * NS)).is_empty(),
        "one sell at a time: the farther line waits"
    );
    lot.quote(9_990, 10_000, at + 3 * NS);
    let yields = lot.tick_clock(at + 3 * NS);
    assert!(
        yields.outputs.contains(&ManageOutput::Cancel {
            position_id: lot.position_id.clone(),
            intent_id: touch,
            reason: CancelReason::HumanTpYieldsToLeg,
        }),
        "{:?}",
        yields.outputs
    );
    let over = lot.lines(
        None,
        Some(vec![line(10_300, 100), line(10_500, 100)]),
        None,
        at + 4 * NS,
    );
    assert!(
        matches!(&over, LotLinesOutcome::Refused { code, .. } if code == "EXEC_TP_QTY_OVER"),
        "{over:?}"
    );
}

/// Owner ticket design 2026-10-19: an `ADD` in legs lays its later legs as the person's planned
/// rungs once its first is sent, every leg above the lot's highest stop line — and the shares it
/// adds join the lowest line (a stop only rises: no share's stop moves).
#[test]
fn an_adds_legs_are_planned_and_its_shares_join_the_lowest_line() {
    use stock_host::composition::manage::{HumanAddOutcome, HumanAddRequest};
    let lines = TicketLines {
        stops: vec![line(9_700, 30), line(H, 41)],
        tps: Vec::new(),
        invalidation: None,
        legs: BTreeMap::new(),
        ended: BTreeMap::new(),
    };
    let alone = StarterPlan {
        budget_1r: money(71 * 400),
        rungs: Vec::new(),
        origin: LadderOrigin::Person,
    };
    let mut lot = Lot::ticket_filled_with(&alone, &lines);
    let at = kst(10, 20, 0);
    let position_id = lot.position_id.clone();
    let add = |leg: i64| HumanAddRequest {
        command_id: format!("cmd-add-{leg}"),
        position_id: position_id.clone(),
        quantity: shares(10),
        limit: price(10_100),
        reservation: price(10_100),
        tif: stock_execution::TimeInForce::Day,
        confirm_high_value: false,
        legs: vec![line(leg, 20)],
        mark: price(10_100),
        evidence: Vec::new(),
    };
    let under = add(9_700);
    lot.fresh(at);
    let (_, outcome) = lot
        .manage
        .on_human_add(
            &under,
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut lot.seq,
            pit(at),
        )
        .expect("on_human_add");
    assert!(
        matches!(&outcome, HumanAddOutcome::Refused { code, .. } if code == "BELOW_INVALIDATION"),
        "a leg at the highest line: {outcome:?}"
    );
    let over = add(9_900);
    let (batch, outcome) = lot
        .manage
        .on_human_add(
            &over,
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut lot.seq,
            pit(at + NS),
        )
        .expect("on_human_add");
    lot.take(batch);
    assert!(matches!(outcome, HumanAddOutcome::Sent(_)), "{outcome:?}");
    assert_eq!(lot.rung("pyramid1-leg2"), RungStatus::Planned);
    assert_eq!(
        lot.memory()
            .ticket()
            .map(|ticket| ticket.legs.get("pyramid1-leg2").copied()),
        Some(Some(false)),
        "the person's leg"
    );
    assert_eq!(
        line_qty(lot.state()),
        101,
        "71 held, the add's 10, its leg's 20"
    );
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(9_700, 30), line(H, 71)],
        "the added shares join the lowest line"
    );
}

/// Lead decision 2 (10-19): a person's unfilled leg lives until they withdraw it — a `LOT_LINES`
/// keeps the legs it names and withdraws every other (a planned one written off; the lines then
/// cover the shares left, the lowest giving way first); it lays none, so a kept leg that is none
/// of the lot's is refused.
#[test]
fn lot_lines_keep_the_legs_they_name_and_withdraw_the_others() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    let at = kst(10, 10, 0);
    let keep = |lot: &mut Lot, legs: Vec<TicketLine>, at: i64| {
        lot.fresh(at);
        let request = LotLinesRequest {
            command_id: format!("cmd-keep-{at}"),
            position_id: lot.position_id.clone(),
            stops: None,
            tps: None,
            invalidation: None,
            keep_legs: Some(legs),
        };
        let (batch, outcome) = lot
            .manage
            .on_human_lot_lines(
                &request,
                Some(SessionState::Regular),
                &lot.calendar,
                &lot.gates,
                &mut lot.seq,
                pit(at),
            )
            .expect("on_human_lot_lines");
        lot.take(batch);
        outcome
    };
    let stray = keep(&mut lot, vec![line(9_950, 30), line(9_900, 10)], at);
    assert!(
        matches!(&stray, LotLinesOutcome::Refused { code, .. } if code == "EXEC_LEG_UNKNOWN"),
        "{stray:?}"
    );
    assert_eq!(lot.rung("leg3"), RungStatus::Planned, "refused whole");
    let kept = keep(&mut lot, vec![line(9_950, 30)], at + NS);
    assert!(matches!(kept, LotLinesOutcome::Applied { .. }), "{kept:?}");
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(
        lot.rung("leg3"),
        RungStatus::Discarded,
        "not kept: withdrawn"
    );
    assert_eq!(
        lot.memory()
            .ticket()
            .and_then(|ticket| ticket.ended.get("leg3"))
            .map(String::as_str),
        Some("LADDER_LEG_WITHDRAWN_BY_PERSON"),
        "the desk shows it ended by the person"
    );
    assert_eq!(line_qty(lot.state()), 101);
    assert_eq!(
        stop_lines_in_force(lot.memory(), lot.state()),
        vec![line(9_700, 60), line(H, 41)],
        "the lowest line gave leg 3's shares up"
    );
}

/// Lead int75 A (safety recheck HIGH, 10-19): a ticket's take-profit resting on Shadow never holds
/// the lot's decided exit behind it. The close under the invalidation line decides the exit; the
/// gate asks the take-profit to cancel first (`LADDER_TP_YIELDS_TO_EXIT`, g17c) and holds the exit
/// with no second sell while the cancel is pending; once the venue answers, the next print sends
/// the exit, the whole lot.
#[test]
fn a_resting_take_profit_yields_to_the_lots_decided_exit() {
    let mut lot = Lot::ticket_filled(&ticket(vec![line(10_300, 30)], Some(9_900)));
    let at = kst(10, 10, 0);
    lot.quote(10_050, 10_060, at);
    let first = lot.tick_clock(at);
    let placed = take_profits(&first);
    let [tp] = placed.as_slice() else {
        panic!("one take-profit: {:?}", first.outputs);
    };
    let touch = tp.intents[0].intent_id().as_str().to_owned();
    lot.ack(&touch, at + NS);

    lot.quote(9_880, 9_890, kst(15, 22, 0));
    let decided = lot.close(9_890, kst(15, 22, 0));
    assert!(
        decided.outputs.contains(&ManageOutput::Cancel {
            position_id: lot.position_id.clone(),
            intent_id: touch.clone(),
            reason: CancelReason::TpYieldsToExit,
        }),
        "{:?}",
        decided.outputs
    );
    assert_eq!(
        sells(&decided),
        0,
        "held behind the cancel: {:?}",
        decided.outputs
    );
    lot.quote(9_880, 9_885, kst(15, 22, 1));
    let pending = lot.mark(9_885, kst(15, 22, 1));
    assert_eq!(
        sells(&pending),
        0,
        "no second sell while the cancel is pending"
    );

    // The venue answers the cancel: the next print sends the exit.
    lot.expire(&touch, kst(15, 22, 2));
    lot.quote(9_875, 9_880, kst(15, 22, 3));
    let exit = lot.mark(9_880, kst(15, 22, 3));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY), "the whole lot");
}

/// Lead int75 D and int78 (10-19): the person's legs are judged against the highest stop line in
/// force — a print under it (a gap past the legs, over the lot's stop) sends no leg below the
/// standing line beside its sale, and folds every leg it came to (`LADDER_LEG_WITHDRAWN_BELOW_STOP`,
/// ladder l5f): none is kept to buy back what the line's sale sells.
#[test]
fn a_gap_under_a_higher_stop_line_sends_no_leg_under_it() {
    let mut lot = Lot::ticket_filled(&ticket(Vec::new(), None));
    let gap = lot.mark(9_650, kst(10, 10, 0));
    let buys = plans(&gap)
        .iter()
        .filter(|(_, plan)| plan.intents[0].side() == Side::Buy)
        .count();
    assert_eq!(buys, 0, "{:?}", gap.outputs);
    for leg in ["leg2", "leg3"] {
        assert_eq!(lot.rung(leg), RungStatus::Discarded, "{leg}");
        assert_eq!(
            lot.memory()
                .ticket()
                .and_then(|ticket| ticket.ended.get(leg))
                .map(String::as_str),
            Some("LADDER_LEG_WITHDRAWN_BELOW_STOP"),
            "{leg}"
        );
    }
}
