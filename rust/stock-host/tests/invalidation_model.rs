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
use stock_host::composition::disclosure::DisclosureGate;
use stock_host::composition::manage::{
    AccountGates, CancelReason, Cause, EntryOpening, ExecutionFact, ForecastContext, HoldReason,
    InstrumentGates, ManageBatch, ManageGates, ManageOutput, ManageRuntime, Mark, QuoteState,
    StarterPlan, ViState, exit_by_avg, x_broken,
};
use stock_host::composition::plan::{
    InstrumentFacts, PlanAccount, PlanBatch, PlanInput, PlanMarket, PlanPolicy, SizingContext,
    StarterBatch, StarterDraft, StarterInput, plan, plan_starters, starter_draft, starter_lot_id,
};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::execution::{ExecutionPlan, KillView};
use stock_position::arbitration::{AccountId, AccountSnapshot};
use stock_position::{
    ExitReason, FillId, OrderId, PositionPhase, Purpose, RungKind, RungStatus, Side,
};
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
static PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source =
        include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml")
            .replace("\r\n", "\n");
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(&source, &ctx)
        .unwrap_or_else(|error| panic!("1.3.0 must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
});

fn active() -> ActiveSet {
    ActiveSet {
        revision: 1,
        members: BTreeMap::from([(
            S04.to_owned(),
            ActiveMember {
                package_id: PACKAGE.compiled.package_hash.clone(),
                runtime_state: RuntimeState::Active,
                verified: PACKAGE.clone(),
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
        last_market_event_ns: Some(at - NS),
        quote,
        vi: ViState::Clear {
            last_active_ns: None,
        },
        adv_turnover: None,
        sector: None,
        family: Some(Family::F02BreakoutContinuation),
        hidden_gem_grade: None,
        disclosure: DisclosureGate::Clear {
            source: "KR/2026-09-18/1/fixture".into(),
        },
        sizing: SizingContext::default(),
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
        paused: false,
        clock_blocks_new_risk: false,
        draining: false,
        fresh_instruments: BTreeSet::from([INSTRUMENT.to_owned()]),
        occupied_instruments: BTreeSet::new(),
        registered_intents: BTreeSet::new(),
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
}

impl Starter {
    fn new() -> Starter {
        Starter {
            at: kst(10, 0, 0),
            stop: H,
            supports: vec![9_950, 9_850],
        }
    }

    fn run(&self) -> StarterBatch {
        let mut seq = 0;
        let envelope = scenario_with(self.at, self.stop, None);
        let fact = EventId::new(format!("fact:kr-s1:{INSTRUMENT}:{}:0:ab", self.at)).expect("fact");
        let draft = starter_draft(
            &candidate(),
            &envelope,
            &active(),
            vec![fact],
            9,
            pit(self.at),
            &mut seq,
        )
        .expect("the starter's prefix");
        let starters = [StarterDraft {
            draft,
            price: price(10_000),
            supports_below: self.supports.clone(),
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
        };
        plan_starters(
            &StarterInput {
                starters: &starters,
                candidates: &registry,
                active: &active(),
                account: &account(),
                market: &market,
                policy: &policy(),
                mode: ExecutionMode::Shadow,
                at: pit(self.at),
                frame_budget: 64,
                started: &BTreeSet::new(),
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
}

/// §4-1 ①: no placeable leg — never a refused starter (1.1.0 refused it
/// `NO_LADDER_STRUCTURE`) — the starter is the whole 1R:
/// floor(100,000 / 400) = 250 at 10,000, fee ceil(375) + 249 = 624.
#[test]
fn no_placeable_leg_makes_the_starter_one_1r_entry() {
    let mut starter = Starter::new();
    starter.supports = Vec::new();
    let (plan, _, starter_plan, links) = starter.granted();
    assert_eq!(plan.intents[0].qty(), shares(250));
    assert_eq!(plan.fee_budget, money(624));
    assert!(starter_plan.rungs.is_empty());
    let capital = numbers(&links[3]);
    assert_eq!(capital["planned_risk"], 100_000);
    assert_eq!(capital["conditional_claim"], 0);
}

/// §4-1 STOP_TOO_WIDE is (anchor − H) against the package's 8 % of the
/// anchor: H 9,384 → 816 / 10,200 = 8.0 % exactly passes; H 9,380 → 820 /
/// 10,200 = 8.04 % refuses.
#[test]
fn stop_too_wide_is_the_anchor_to_h_under_the_package_cap() {
    let mut starter = Starter::new();
    starter.stop = 9_384;
    assert_eq!(starter.run().grants.len(), 1);
    starter.stop = 9_380;
    let batch = starter.run();
    let [skip] = batch.skipped.as_slice() else {
        panic!("one skip: {:?}", batch.grants);
    };
    assert_eq!(skip.code, "STARTER_REFUSED");
    assert!(skip.detail.contains("STOP_TOO_WIDE"), "{}", skip.detail);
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
    };
    let mut seq = 1_000;
    plan(
        &PlanInput {
            drafts: &drafts,
            candidates: &registry,
            active: &active(),
            account: &account(),
            market: &market,
            policy: &policy(),
            mode: ExecutionMode::Shadow,
            at: pit(at),
            frame_budget: 64,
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
///   old 1.5 floor — taken at ×0.5: floor(1e9 × 0.5 / 1e4 / 1,100) = 45 (§4-1
///   "손익비는 진입 거절 사유가 아니다").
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
    assert_eq!(planned.intents[0].qty(), shares(45));
    let capital = batch
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::CapitalDecision)
        .expect("capital link");
    assert_eq!(numbers(capital)["final_mult"], 500_000);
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
        let (plan, draft, starter_plan, _) = starter.granted();
        let mut manage = ManageRuntime::new([LazyLock::force(&PACKAGE)]).expect("manage");
        let calendar = calendar();
        let mut seq = 100;
        manage
            .open_entry(
                &EntryOpening {
                    plan: &plan,
                    draft: &draft,
                    atr: Some(Fixed::new(400, 0).expect("atr")),
                    starter: Some(&starter_plan),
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
                        },
                    )]),
                    new_risk_block: None,
                    add_blocks: BTreeMap::new(),
                    cash_available: Some(money(NAV - 1_000_000)),
                    buy_commission: Some(Fixed::new(15, 5).expect("rate")),
                    capital_base: None,
                    per_instrument_cap_ppm: None,
                    exposure_by_instrument: BTreeMap::new(),
                    unquoted_adds: false,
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

    fn fresh(&mut self, at: i64) {
        self.instrument().market_event_ns = Some(at);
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
    assert_eq!(lot.memory().x_exit(), None, "sent, so no longer pending");
}

/// §4-1 ③, the other branch: the starter filled at 9,700 (a gap under its
/// 10,000 limit), so the lot's average 9,700 is under X; the close 9,740 is
/// under the line 9,751 and at or above the average — the take-profit /
/// break-even exit, `EXIT_BY_AVG_TAKE_PROFIT`. The branch rule itself: under
/// the average a stop-loss, at or above it a take-profit.
#[test]
fn an_x_close_break_at_or_above_the_average_is_the_take_profit_exit() {
    assert_eq!(
        exit_by_avg(price(9_699), price(9_700)),
        (Cause::ExitByAvgStopLoss, ExitReason::ThesisInvalidated)
    );
    assert_eq!(
        exit_by_avg(price(9_700), price(9_700)),
        (Cause::ExitByAvgTakeProfit, ExitReason::TakeProfit)
    );
    let mut lot = Lot::starter_filled_at(&Starter::new(), 9_700);
    assert_eq!(lot.state().avg_price(), price(9_700));
    let exit = lot.close(9_740, kst(15, 22, 0));
    let (cause, plan) = one_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgTakeProfit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(STARTER_QTY));
}

/// The break confirmed while the starter is still working: nothing is held,
/// so the lot leaves by asking its entry to cancel — once — and no sell.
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
    assert_eq!(lot.memory().x_exit(), None, "asked once");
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
    assert_eq!(lot.memory().x_exit(), None);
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

    let next = lot.mark(10_050, kst_on(23, 9, 30, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert!(
        next.links
            .iter()
            .any(|link| link.item.id().contains(":LADDER_REARM:")),
        "{:?}",
        next.links
    );
    assert_eq!(lot.memory().entry_structure_lo(), Some(price(X)));
    assert_eq!(lot.state().stop(), Some(price(H)));
    let again = lot.mark(9_990, kst_on(23, 9, 31, 0));
    let (cause, plan) = one_plan(&again);
    assert_eq!(cause, Cause::LadderLeg);
    assert_eq!(plan.intents[0].limit(), Some(price(9_950)));
    assert_eq!(plan.intents[0].qty(), shares(47));
    assert_ne!(plan.intents[0].intent_id().as_str(), first);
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

/// Past the scenario's Horizon (its expiry, 5 days on) the planned legs are
/// written off on the next print.
#[test]
fn past_the_horizon_the_planned_legs_are_discarded() {
    let mut lot = Lot::starter_filled();
    lot.mark(10_050, kst_on(25, 10, 0, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    lot.mark(10_050, kst_on(28, 10, 0, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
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

/// The M15 bar ending at `end`, through `on_bar` a second after its close.
fn bar(
    lot: &mut Lot,
    bars: &mut stock_host::composition::BarStore,
    end: i64,
    ohlc: [i64; 4],
) -> ManageBatch {
    bar_with(lot, bars, end, ohlc, None)
}

/// [`bar`] with the session's activity: `(tick_rvol × 10⁴, session turnover)`
/// over 1,000 shares — the VWAP is the turnover / 1,000.
fn bar_with(
    lot: &mut Lot,
    bars: &mut stock_host::composition::BarStore,
    end: i64,
    ohlc: [i64; 4],
    activity: Option<(i64, i64)>,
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
        facts,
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

/// §4-1 ⑤: a flat lot (MFE 20 < 0.5R = 200) seen in six sessions —
/// `bars_held` 5, the time-stop's 5 — is cut only when no leg waits: with
/// both legs planned the five sessions after the entry's are waiting sessions
/// and the time-stop counts none of them; the lot whose plan had no leg (the
/// one 1R entry) is cut on the sixth session.
#[test]
fn the_time_stop_does_not_count_while_legs_wait() {
    let days = [22, 23, 24, 25, 28, 29];
    let run = |lot: &mut Lot| {
        let mut bars = store();
        let mut last = ManageBatch::default();
        for day in days {
            last = bar(
                lot,
                &mut bars,
                kst_on(day, 10, 30, 0),
                [10_000, 10_020, 10_000, 10_010],
            );
        }
        last
    };
    let mut laddered = Lot::starter_filled();
    let last = run(&mut laddered);
    assert_eq!(laddered.memory().sessions_seen(), 6);
    assert_eq!(laddered.memory().ladder_wait_sessions(), 5);
    assert_eq!(sells(&last), 0, "{:?}", last.outputs);
    assert_eq!(laddered.state().phase(), PositionPhase::Open);

    let mut single = Starter::new();
    single.supports = Vec::new();
    let mut lot = Lot::starter_filled_at(&single, 10_000);
    let last = run(&mut lot);
    assert_eq!(lot.memory().ladder_wait_sessions(), 0);
    let (cause, plan) = one_plan(&last);
    assert_eq!(cause, Cause::Rule(stock_position::Rule::TimeStop));
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(250));
}
