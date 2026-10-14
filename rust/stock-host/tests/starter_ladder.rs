//! Golden: the starter and its ladder (`STRATEGY.md` §5-2 스타터 + 사다리,
//! `SWING_STARTER_LADDER_V1`, `S04_SWING_BREAKOUT@1.1.0`) through the planner
//! (`composition::plan::plan_starters`) and position management
//! (`composition::manage`: the starter lot, its legs, its main entry, its
//! scenario's end).
//!
//! # The hand-computed plan
//!
//! KRW at scale 0. NAV 20,000,000 → 1R = 0.5 % = 100,000 (no target: `rr`
//! ×1.0, every other axis neutral). The candidate waits under its trigger
//! 10,200 with its stop 9,700; the book is 9,990 / 10,000.
//!
//! | figure | value |
//! |---|---|
//! | starter limit | the ask, 10,000 (below the trigger, 196 bp under it — inside the 300 bp breakout band) |
//! | risk a share | 10,000 − 9,700 = 300 (3 % of the limit, under the 8 % cap) |
//! | `Q` | floor(100,000 / 300) = 333 (cap 30 % = 6,000,000 → 600 shares, not binding; 정민님 2026-10-13 "전 종목 30%") |
//! | starter | ceil(333 / 3) = 111 |
//! | ladder (ATR 400, supports 9,850 · 9,750) | leg2 = max(9,850, 10,000 − 200) = 9,850 (structure) × 111 · leg3 = max(9,750, 10,000 − 400) = 9,750 (structure) × 111 |
//! | ladder worst case | 111 × 300 + 111 × 150 + 111 × 50 = 55,500 ≤ 1R |
//! | main limit | 10,200 × 1.03 = 10,506 → tick 10 → 10,500 (width 800 / 10,500 = 7.6 %) |
//! | main | min(floor((100,000 − 33,300) / 800) = 83, floor((6,000,000 − 1,110,000 − 1,093,350 − 1,082,250) / 10,500) = 258) = 83 |
//! | fee budget | ceil(1,110,000 × 0.015 %) + (111 − 1) = 167 + 110 = 277 |
//! | requested | 1,110,000 + 277 = 1,110,277 |
//! | conditional claim | 83 × 10,500 + 111 × 9,850 + 111 × 9,750 = 3,047,100 |

#[path = "support/entry_gate.rs"]
mod entry_gate;
#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{
    CalendarRevision, MarketCalendar, SessionState, TradingDay, TradingDaySet, TradingDayVerdict,
};
use stock_data::cost::KrCostModel;
use stock_data::error::KernelError;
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
use stock_execution::{AccountKey, FeeSchedule, OrderEvent, PreflightQuote, TimeInForce};
use stock_host::composition::disclosure::DisclosureGate;
use stock_host::composition::manage::{
    AccountGates, CancelReason, CandidateMove, Cause, ENTRY_UNFILLED, EntryOpening, ExecutionFact,
    ForecastContext, HoldReason, InstrumentGates, LadderOrigin, ManageBatch, ManageGates,
    ManageOutput, ManageRuntime, Mark, QuoteState, StarterPlan, VI_RESUME_HOLD_NS, ViState,
    ViUnknown,
};
use stock_host::composition::manage::{CorporateFacts, CorporateWatch, LotActionRequest};
use stock_host::composition::plan::{
    DesignationGate, GateInput, InstrumentFacts, LiveCaps, MacroDial, PlanAccount, PlanMarket,
    PlanPolicy, SUPPORTS_NONE_BELOW, SetupCapital, SizingContext, StarterBatch, StarterDraft,
    StarterInput, plan_starters, starter_draft, starter_intent_id, starter_lot_id,
};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::execution::{
    CrashPoint, ExecutionPlan, KillView, ObservationScope, ReconcileObservation, RunLink,
    RunOpening, TickCommit,
};
use stock_position::arbitration::{AccountId, AccountSnapshot};
use stock_position::{FillId, OrderId, PositionPhase, Purpose, RungKind, RungStatus, Side};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::event::EventId;
use stock_runtime::replay::ReplayMode;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::swing_ladder::StarterGrade;
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── the package ─────────────────────────────────────────────────────────────

const S04: &str = "S04_SWING_BREAKOUT";
const VERSION: &str = "1.1.0";

/// The canonical `S04_SWING_BREAKOUT@1.1.0`, compiled and re-verified the way
/// activation does.
static PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source =
        include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml")
            .replace("\r\n", "\n");
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(&source, &ctx)
        .unwrap_or_else(|error| panic!("1.1.0 must compile: {} {error}", error.code()));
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
const STOP: i64 = 9_700;
const NAV: i64 = 20_000_000;

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

/// 2026-09-22 (a Tuesday) at `h:m:s` KST.
fn kst(h: u32, m: u32, s: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .with_ymd_and_hms(2026, 9, 22, h, m, s)
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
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
        "starter-fixture-v1",
    )
    .expect("calendar")
}

/// [`calendar`] with every instant in the `REGULAR` session: the host-commit test runs on the
/// world's clock (`world::BASE_NS`, 2023), outside that table, and tells `on_main_trigger` the
/// session is regular; the main entry's last-minute hold reads the calendar too (review C2,
/// `add_window_open`), so the calendar says the same.
struct RegularAllDay(TradingDaySet);

impl TradingDayVerdict for RegularAllDay {
    fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
        self.0.is_open_day(date)
    }
}

impl MarketCalendar for RegularAllDay {
    fn market(&self) -> MarketId {
        self.0.market()
    }

    fn session_state(&self, _at_utc_ns: i64) -> Result<SessionState, KernelError> {
        Ok(SessionState::Regular)
    }

    fn trading_day(&self, at_utc_ns: i64) -> Result<Option<TradingDay>, KernelError> {
        self.0.trading_day(at_utc_ns)
    }

    fn latest_completed_session(&self, at_utc_ns: i64) -> Result<Option<NaiveDate>, KernelError> {
        self.0.latest_completed_session(at_utc_ns)
    }

    fn revision(&self) -> CalendarRevision {
        self.0.revision()
    }
}

fn candidate() -> CandidateId {
    CandidateId::new(INSTRUMENT, S04, VERSION, "BASE", Horizon::Days, 1).expect("candidate")
}

fn scenario(at: i64) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        "SCN-1".to_owned(),
        1,
        candidate(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        ScenarioCoordinates::new(
            price(TRIGGER),
            Some(price(STOP)),
            None,
            "await_break_accept".to_owned(),
            at + 5 * DAY,
        )
        .expect("coordinates"),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "trigger_level_break_intraday".to_owned(),
        }],
        "1.0.0".to_owned(),
        Vec::new(),
    )
    .expect("scenario")
}

/// The candidate waiting under its trigger (`WATCH`).
fn record(at: i64, entry: EntryState) -> CandidateRecordWire {
    CandidateRecordWire {
        id: candidate(),
        state: CandidateState::ScenarioReady,
        discovery_axis: DiscoveryAxis::Structural,
        created: pit(at - DAY),
        revision: 6,
        observing_at_ns: Some(at - DAY),
        scenario: Some(scenario(at)),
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

fn facts(at: i64) -> InstrumentFacts {
    InstrumentFacts {
        market: MarketId::Kr,
        session: Some(SessionState::Regular),
        session_after_lead: Some(SessionState::Regular),
        last_market_event_ns: Some(at - NS),
        quote: Some(book(at)),
        vi: ViState::Clear {
            last_active_ns: None,
        },
        adv_turnover: None,
        sector: None,
        family: Some(Family::F02BreakoutContinuation),
        hidden_gem_grade: None,
        designation: DesignationGate::Clear { observed_ns: 0 },
        sizing: SizingContext::default(),
        macro_window: MacroDial::Inactive,
        price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
        broker_band: None,
        score_inputs: Vec::new(),
        regime_bucket: Err(("NO_REGIME_FACT", 1)),
        score_context: Default::default(),
        resistance_above: Err("NO_CONFLUENCE_FACT"),
        zones: Err("NO_CONFLUENCE_FACT"),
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

// ── planning ────────────────────────────────────────────────────────────────

/// One starter planning call, owned.
struct Starter {
    at: i64,
    seq: u64,
    grade: Option<StarterGrade>,
    source: Option<bool>,
    price: i64,
    supports: Vec<i128>,
    supports_absent: Option<&'static str>,
    entry: EntryState,
    account: PlanAccount,
    market: PlanMarket,
    started: BTreeSet<String>,
    /// The instrument's A11 verdict, as the input it is read from; `None` = the window clear.
    disclosure: Option<DisclosureGate>,
}

impl Starter {
    fn new() -> Starter {
        let at = kst(10, 0, 0);
        Starter {
            at,
            seq: 0,
            grade: Some(StarterGrade::A),
            source: Some(true),
            price: 10_000,
            supports: vec![9_850, 9_750],
            supports_absent: None,
            entry: EntryState::Watch,
            account: account(),
            market: PlanMarket {
                instruments: BTreeMap::from([(INSTRUMENT.to_owned(), facts(at))]),
            },
            started: BTreeSet::new(),
            disclosure: None,
        }
    }

    /// The starter's draft at `self.at`, read on one print fact.
    fn draft(&self, seq: &mut u64) -> EntryIntentDraft {
        let fact = EventId::new(format!("fact:kr-s1:{INSTRUMENT}:{}:0:ab", self.at)).expect("fact");
        starter_draft(
            &candidate(),
            &scenario(self.at),
            &active(),
            vec![fact],
            9,
            pit(self.at),
            seq,
        )
        .expect("the starter's prefix")
    }

    fn run(&self) -> (StarterBatch, u64) {
        let mut seq = self.seq;
        let draft = self.draft(&mut seq);
        let starters = [StarterDraft {
            draft,
            price: price(self.price),
            price_quality: Quality::Healthy,
            price_at_ns: self.at - NS,
            supports_below: self.supports.clone(),
            supports_absent: self.supports_absent,
            atr: Some(400),
            grade: self.grade,
            source_eligible: self.source,
        }];
        let registry =
            CandidateRegistry::restore(vec![record(self.at, self.entry)]).expect("registry");
        let active = active();
        let policy = policy();
        // The gate's inputs: the case's facts in the feature layer's shape, its verdicts' answers.
        let mut raw = entry_gate::raw_of(&self.market, self.at);
        if let Some(gate) = &self.disclosure {
            raw.disclosures.insert(
                INSTRUMENT.to_owned(),
                entry_gate::disclosure_source(gate, MarketId::Kr, self.at),
            );
        }
        let sources = entry_gate::sources(
            &self.account,
            &self.market,
            policy.quote_max_age_ns,
            self.at,
            &raw,
        );
        let batch = plan_starters(
            &StarterInput {
                starters: &starters,
                candidates: &registry,
                active: &active,
                account: &self.account,
                market: &self.market,
                policy: &policy,
                mode: ExecutionMode::Shadow,
                at: pit(self.at),
                frame_budget: 64,
                started: &self.started,
                setup: SetupCapital::none(),
            },
            &GateInput {
                judgment: entry_gate::judgment(),
                sources: &sources,
                holds: None,
            },
            &mut seq,
        )
        .expect("the starters plan");
        (batch, seq)
    }

    fn granted(&self) -> (ExecutionPlan, EntryIntentDraft, StarterPlan) {
        let (batch, _) = self.run();
        assert_eq!(batch.skipped, Vec::new(), "nothing skipped");
        let [grant] = batch.grants.as_slice() else {
            panic!("one starter granted, got {}", batch.grants.len());
        };
        (
            grant.plan.clone(),
            grant.draft.clone(),
            grant.starter.clone(),
        )
    }

    fn skipped(&self) -> (String, String) {
        let (batch, _) = self.run();
        assert!(batch.grants.is_empty(), "no starter granted");
        assert!(
            batch.links.is_empty(),
            "a refused starter puts nothing on the tape"
        );
        let [skip] = batch.skipped.as_slice() else {
            panic!("one skip");
        };
        (skip.code.to_owned(), skip.detail.clone())
    }
}

fn numbers(link: &TapeLink) -> BTreeMap<String, i128> {
    link.item
        .numeric()
        .iter()
        .map(|n| (n.label().to_owned(), n.raw()))
        .collect()
}

#[test]
fn the_hand_computed_starter_and_its_plan() {
    let starter = Starter::new();
    let (batch, _) = starter.run();
    let [grant] = batch.grants.as_slice() else {
        panic!("one grant: {:?}", batch.skipped);
    };
    let at = starter.at;
    let intent = &grant.plan.intents[0];
    assert_eq!(
        intent.intent_id().as_str(),
        starter_intent_id(&candidate(), at)
    );
    assert_eq!(
        intent.lot_id().map(|lot| lot.as_str().to_owned()),
        Some(starter_lot_id(&candidate(), at))
    );
    assert_eq!(intent.side(), Side::Buy);
    assert_eq!(intent.qty(), shares(111));
    assert_eq!(intent.limit(), Some(price(10_000)));
    assert_eq!(grant.plan.purpose, Purpose::Add);
    assert_eq!(grant.plan.tif, TimeInForce::Day);
    assert_eq!(grant.plan.fee_budget, money(277));
    assert_eq!(grant.plan.expected_account_revision, REVISION);

    assert_eq!(grant.starter.budget_1r, money(100_000));
    let rungs: Vec<(&str, RungKind, i64, i64)> = grant
        .starter
        .rungs
        .iter()
        .map(|rung| {
            (
                rung.id.as_str(),
                rung.kind,
                rung.price.raw(),
                rung.qty.raw(),
            )
        })
        .collect();
    assert_eq!(
        rungs,
        vec![
            ("main", RungKind::Main, 10_500, 83),
            ("leg2", RungKind::Ladder, 9_850, 111),
            ("leg3", RungKind::Ladder, 9_750, 111),
        ]
    );

    // The tape: the starter's three prefix links, then capital and order.
    let kinds: Vec<StepKind> = batch.links.iter().map(|link| link.item.kind()).collect();
    assert_eq!(
        kinds,
        vec![
            StepKind::CandidateTransition,
            StepKind::ScenarioRevision,
            StepKind::EntryPmIntent,
            StepKind::CapitalDecision,
            StepKind::OrderIntent,
        ]
    );
    let capital = numbers(&batch.links[3]);
    assert_eq!(capital["qty"], 111);
    assert_eq!(capital["requested"], 1_110_277);
    assert_eq!(capital["budget_1r"], 100_000);
    assert_eq!(capital["conditional_claim"], 3_047_100);
    // The plan's shape and the supports it was placed on.
    assert_eq!(capital["supports_below"], 2);
    assert_eq!(capital["planned_rungs_main"], 1);
    assert_eq!(capital["planned_rungs_ladder"], 2);
    assert!(batch.allocation.is_some());
    // The plan forms an order on the starter's own decision prefix.
    assert_eq!(
        grant
            .plan
            .decision
            .item(StepKind::EntryPmIntent)
            .map(StepItem::id),
        Some(format!("starter-entry:{}@{at}", candidate()).as_str())
    );
}

/// 정민님 2026-10-13 decision h: the §3-3 grade and the source are recorded on the starter's
/// `CAPITAL_DECISION`, never gates — a grade B, an unknown grade or an unknown source takes the
/// same starter as grade A.
#[test]
fn the_canon_grade_and_source_are_recorded_never_gates() {
    let mut starter = Starter::new();
    let (batch, _) = starter.run();
    let capital = numbers(&batch.links[3]);
    assert_eq!(capital.get("starter_grade_a"), Some(&1));
    assert_eq!(capital.get("starter_source_eligible"), Some(&1));
    for (grade, source, grade_label, source_label) in [
        (
            Some(StarterGrade::B),
            Some(true),
            "starter_grade_b",
            "starter_source_eligible",
        ),
        (
            None,
            Some(true),
            "starter_grade_unknown",
            "starter_source_eligible",
        ),
        (
            Some(StarterGrade::A),
            None,
            "starter_grade_a",
            "starter_source_unknown",
        ),
        (
            Some(StarterGrade::C),
            Some(false),
            "starter_grade_c",
            "starter_source_ineligible",
        ),
    ] {
        starter.grade = grade;
        starter.source = source;
        let (batch, _) = starter.run();
        assert_eq!(
            batch.grants.len(),
            1,
            "{grade:?} {source:?}: {:?}",
            batch.skipped
        );
        let capital = numbers(&batch.links[3]);
        assert_eq!(capital.get(grade_label), Some(&1), "{grade:?}");
        assert_eq!(capital.get(source_label), Some(&1), "{source:?}");
        assert_eq!(capital["qty"], 111, "the same starter whatever the grade");
    }
}

#[test]
fn a_price_outside_the_band_or_past_the_trigger_takes_no_starter() {
    let mut starter = Starter::new();
    // 10,200 × (1 − 3 %) = 9,894: one won under it is outside the band.
    starter.price = 9_893;
    assert_eq!(starter.skipped().1, "OUTSIDE_PROXIMITY_BAND");
    starter.price = 10_200;
    assert_eq!(starter.skipped().1, "ALREADY_CROSSED_ANCHOR");
}

#[test]
fn no_support_below_means_no_starter_never_an_atr_invented_ladder() {
    let mut starter = Starter::new();
    starter.supports = Vec::new();
    starter.supports_absent = Some(SUPPORTS_NONE_BELOW);
    let (code, detail) = starter.skipped();
    assert_eq!(code, "STARTER_REFUSED");
    assert!(detail.contains("NO_LADDER_STRUCTURE"), "{detail}");
    // The refusal says why there were no supports.
    assert!(detail.ends_with("(supports_absent_none_below)"), "{detail}");
}

#[test]
fn the_new_risk_gates_hold_the_starter() {
    let mut starter = Starter::new();
    starter.account.kill = KillView::Engaged;
    let (code, detail) = starter.skipped();
    assert_eq!(code, "STARTER_REFUSED");
    assert!(
        detail.starts_with("SAFETY_DENY: kill switch ENGAGED"),
        "{detail}"
    );

    let mut starter = Starter::new();
    starter.disclosure = Some(DisclosureGate::Unknown {
        reason: "no admissible snapshot".to_owned(),
    });
    let (code, detail) = starter.skipped();
    assert_eq!(code, "STARTER_REFUSED");
    assert!(detail.contains("DISCLOSURE_UNKNOWN"), "{detail}");

    // `STRATEGY.md` §5-1 X-3: a VI in force, and a VI state nobody knows.
    for (vi, expected) in [
        (ViState::Active, "SAFETY_DENY: VI_ACTIVE"),
        (
            ViState::Unknown {
                why: ViUnknown::Stale,
            },
            "DATA_NOT_READY: VI_UNKNOWN: VI_STALE",
        ),
    ] {
        let mut starter = Starter::new();
        starter
            .market
            .instruments
            .get_mut(INSTRUMENT)
            .expect("facts")
            .vi = vi;
        let (code, detail) = starter.skipped();
        assert_eq!(code, "STARTER_REFUSED");
        assert!(detail.starts_with(expected), "{detail}");
    }
}

#[test]
fn one_starter_per_candidate_and_only_while_it_waits() {
    let mut starter = Starter::new();
    starter.started.insert(candidate().as_str().to_owned());
    assert_eq!(
        starter.skipped(),
        (
            "STARTER_STALE".to_owned(),
            "the candidate has had its starter".to_owned()
        )
    );
    let mut starter = Starter::new();
    starter.entry = EntryState::Triggered;
    assert_eq!(starter.skipped().1, "the entry is TRIGGERED");
}

#[test]
fn the_same_inputs_plan_the_same_starter() {
    let first = Starter::new().run();
    let second = Starter::new().run();
    assert_eq!(first, second);
}

// ── management ──────────────────────────────────────────────────────────────

/// One order as execd's record keeps it.
struct Order {
    side: Side,
    qty: i64,
    filled: i64,
    cancelled: i64,
    state: OrderState,
}

/// A starter lot under management.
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
    outputs: Vec<ManageOutput>,
    /// The filings a test stated for an instrument: its A11 input from then on; every other
    /// instrument's window reads clear (`entry_gate::sync_manage_sources`).
    disclosures: BTreeMap<String, stock_features::DisclosureSource>,
}

impl Lot {
    /// The granted starter's lot, opened at 10:00:00 and its starter sent.
    fn open() -> Lot {
        Lot::open_planned(|plan| plan)
    }

    /// The same entry opened as a setup ladder's lot
    /// (`plan/impl/STR-31-setups.md` §4, [`LadderOrigin::Setup`]): the
    /// starter's legs below it, no main entry, the same 1R — its entry
    /// is the candidate's own.
    fn open_setup() -> Lot {
        Lot::open_planned(|plan| StarterPlan {
            rungs: plan
                .rungs
                .into_iter()
                .filter(|rung| rung.kind == RungKind::Ladder)
                .collect(),
            origin: LadderOrigin::Setup,
            ..plan
        })
    }

    /// [`Lot::open`] with the granted plan reshaped by `shape`.
    fn open_planned(shape: impl FnOnce(StarterPlan) -> StarterPlan) -> Lot {
        let starter = Starter::new();
        let (plan, draft, starter_plan) = starter.granted();
        let starter_plan = shape(starter_plan);
        let draft = &draft;
        let mut manage = ManageRuntime::new([LazyLock::force(&PACKAGE)]).expect("manage");
        let calendar = calendar();
        let mut seq = 100;
        let batch = manage
            .open_entry(
                &EntryOpening {
                    plan: &plan,
                    draft,
                    atr: Some(Fixed::new(400, 0).expect("atr")),
                    starter: Some(&starter_plan),
                    playbook: None,
                    take_profit: None,
                },
                &calendar,
                &mut seq,
                pit(starter.at),
            )
            .expect("the starter lot opens");
        let intent = plan.intents[0].intent_id().as_str().to_owned();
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
                            entry_hold: false,
                            warn_freeze: false,
                            price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
                        },
                    )]),
                    new_risk_block: None,
                    add_blocks: BTreeMap::new(),
                    cash_available: Some(money(NAV - 1_110_277)),
                    buy_commission: Some(Fixed::new(15, 5).expect("rate")),
                    capital_base: None,
                    per_instrument_cap_ppm: None,
                    exposure_by_instrument: BTreeMap::new(),
                    unquoted_adds: false,
                    order_capable: true,
                    extended_orders: true,
                    frames_held: None,
                    live_caps: None,
                },
            )]),
        };
        let mut lot = Lot {
            manage,
            calendar,
            seq,
            causal: 0,
            orders: BTreeMap::from([(
                intent.clone(),
                Order {
                    side: Side::Buy,
                    qty: 111,
                    filled: 0,
                    cancelled: 0,
                    state: OrderState::Intent,
                },
            )]),
            gates,
            position_id: format!("{ACCOUNT}:{lot_id}"),
            lot_id,
            starter: intent,
            outputs: Vec::new(),
            disclosures: BTreeMap::new(),
        };
        lot.take(batch);
        lot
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
        self.outputs.extend(batch.outputs.iter().cloned());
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
            OrderEvent::Unknown { .. } => order.state = OrderState::UnknownRecovery,
            OrderEvent::Submitted { .. } => order.state = OrderState::Submitted,
            OrderEvent::Ack => order.state = OrderState::Ack,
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

    /// Submitted and acknowledged at the venue.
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

    /// The starter fills whole at 10,000.
    fn starter_filled() -> Lot {
        let mut lot = Lot::open();
        let starter = lot.starter.clone();
        let at = kst(10, 0, 1);
        lot.ack(&starter, at);
        let batch = lot.fill(&starter, "f-starter", 111, 10_000, at);
        // The candidate waits for its trigger: the starter's fill moves it not.
        assert!(
            !batch
                .outputs
                .iter()
                .any(|output| matches!(output, ManageOutput::Candidate(_))),
            "{:?}",
            batch.outputs
        );
        lot.gates
            .accounts
            .get_mut(ACCOUNT)
            .expect("account")
            .ledger_qty
            .insert(lot.lot_id.clone(), shares(111));
        lot
    }

    fn mark(&mut self, raw: i64, at: i64) -> ManageBatch {
        self.mark_late(raw, at, at)
    }

    /// A print of `occurred` judged at `now` (delivered late).
    fn mark_late(&mut self, raw: i64, occurred: i64, now: i64) -> ManageBatch {
        let at = occurred;
        let fact = NormalizedFact {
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
        };
        if let Some(account) = self.gates.accounts.get_mut(ACCOUNT)
            && let Some(instrument) = account.instruments.get_mut(INSTRUMENT)
        {
            instrument.market_event_ns = Some(now);
        }
        entry_gate::sync_manage_sources(&mut self.gates, MarketId::Kr, now, &self.disclosures);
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
                pit(now),
            )
            .expect("on_mark");
        self.take(batch)
    }

    /// The market event of the instrument at `at`: the gates of a decision
    /// that reads no price of its own — and the feature layer's inputs of them
    /// at `at` (`entry_gate::sync_manage_sources`).
    fn fresh(&mut self, at: i64) {
        if let Some(account) = self.gates.accounts.get_mut(ACCOUNT)
            && let Some(instrument) = account.instruments.get_mut(INSTRUMENT)
        {
            instrument.market_event_ns = Some(at);
        }
        entry_gate::sync_manage_sources(&mut self.gates, MarketId::Kr, at, &self.disclosures);
    }

    fn rung(&self, id: &str) -> RungStatus {
        let lot = self.manage.lot(&self.position_id).expect("the lot");
        lot.state()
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
}

/// The one BUY plan of a batch.
fn buy(batch: &ManageBatch) -> &ExecutionPlan {
    let plans: Vec<&ExecutionPlan> = batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Plan { plan, .. } => Some(plan.as_ref()),
            _ => None,
        })
        .collect();
    let [plan] = plans.as_slice() else {
        panic!("one plan, got {:?}", batch.outputs);
    };
    plan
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
fn the_starter_lot_freezes_the_whole_plan_and_one_r() {
    let lot = Lot::open();
    let state = lot.state();
    assert_eq!(state.initial_risk_1r(), money(100_000));
    assert_eq!(state.initial_stop(), Some(price(STOP)));
    assert_eq!(state.conditional_claim().expect("claim"), money(3_047_100));
    assert_eq!(state.reservation().reserved_qty(), shares(111));
    assert_eq!(lot.rung("main"), RungStatus::Planned);
    assert!(
        lot.manage
            .lot(&lot.position_id)
            .expect("lot")
            .memory()
            .is_starter()
    );
    assert_eq!(
        lot.manage.started_candidates(),
        BTreeSet::from([candidate().as_str().to_owned()])
    );
}

/// Design §14-2, appendix D: a starter lot's `judge_view` has one `ladder` row for the lot —
/// each reducer rung in its arguments with the ladder table's spelling of its status — beside
/// `ladder.rearm`, `On` while nothing turned re-arming off.
#[test]
fn a_starter_lots_judge_view_has_one_ladder_row_with_every_rung() {
    let lot = Lot::open();
    let managed = lot.manage.lot(&lot.position_id).expect("lot");
    let rows = managed
        .judge_view(&lot.manage.table_hashes(), None, None, kst(10, 0, 1))
        .expect("rows");
    let ladders: Vec<_> = rows.iter().filter(|row| row.machine == "ladder").collect();
    let [ladder] = ladders.as_slice() else {
        panic!("one ladder row: {rows:?}");
    };
    let rungs = ladder.state_args["rungs"].as_array().expect("rungs");
    assert_eq!(rungs.len(), managed.state().ladder().rungs().len());
    let main = rungs
        .iter()
        .find(|rung| rung["id"] == serde_json::json!("main"))
        .expect("the main entry's rung");
    assert_eq!(main["state"], "Planned");
    assert_eq!(
        rows.iter()
            .find(|row| row.machine == "ladder.rearm")
            .expect("the re-arm latch")
            .state,
        "On"
    );
}

/// The price comes within 1 % above leg2 (9,850 × 1.01 = 9,948.5): leg2 rests
/// at 9,850 for 111 shares, sized against what the starter left of 1R.
#[test]
fn a_leg_rests_at_its_price_once_the_pullback_reaches_its_band() {
    let mut lot = Lot::starter_filled();
    // 9,950 is still outside the band: nothing.
    let far = lot.mark(9_950, kst(10, 5, 0));
    assert!(far.outputs.is_empty(), "{:?}", far.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);

    let near = lot.mark(9_948, kst(10, 6, 0));
    let plan = buy(&near);
    let intent = &plan.intents[0];
    assert_eq!(intent.side(), Side::Buy);
    assert_eq!(intent.qty(), shares(111));
    assert_eq!(intent.limit(), Some(price(9_850)));
    assert_eq!(plan.purpose, Purpose::Add);
    assert_eq!(plan.tif, TimeInForce::Day);
    // ceil(1,093,350 × 0.015 %) + 110 = 165 + 110.
    assert_eq!(plan.fee_budget, money(275));
    assert_eq!(plan.expected_position_revision, 3);
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    // The order's cash is now a hard claim on the lot.
    assert_eq!(lot.state().reservation().reserved_qty(), shares(111));
    // The tape: a PM link and its ORDER_INTENT under it.
    let kinds: Vec<StepKind> = near.links.iter().map(|link| link.item.kind()).collect();
    assert_eq!(kinds, vec![StepKind::EntryPmIntent, StepKind::OrderIntent]);
    assert!(plan.order_ok());
}

/// leg2 fills; leg3 rests and expires unfilled at the close: its remainder
/// is released, nothing else.
#[test]
fn leg2_fills_and_leg3_expires_unfilled() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    lot.fill(&leg2, "f-leg2", 111, 9_850, kst(10, 20, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Filled);
    assert_eq!(lot.state().qty(), shares(222));
    // 111 × 300 + 111 × 150 = 49,950 committed.
    assert_eq!(
        lot.state().total_committed_risk().expect("risk"),
        money(49_950)
    );
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(222));

    let leg3 = buy(&lot.mark(9_800, kst(10, 30, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    assert_eq!(lot.rung("leg3"), RungStatus::Working);
    lot.ack(&leg3, kst(10, 30, 1));
    let close = kst(15, 30, 0);
    let facts = vec![
        lot.fact(&leg3, OrderEvent::CancelRequested, close),
        lot.fact(
            &leg3,
            OrderEvent::CancelAck {
                cancelled_qty: shares(111),
            },
            close,
        ),
    ];
    lot.exec(facts);
    assert_eq!(lot.rung("leg3"), RungStatus::Reaped);
    assert_eq!(lot.state().reservation().reserved_qty(), shares(0));
    assert_eq!(lot.state().qty(), shares(222));
    assert_eq!(lot.state().phase(), PositionPhase::Open);
}

/// 정민님 X10 (2026-10-13): the market trades through leg2 (9,850) before it
/// rests, still over the lot's floor — the stop 9,700, as this scenario states
/// no `X`: leg2 is not written off but goes out now at its own price,
/// marketable, to fill at the better one. No share is invented, and leg3
/// waits for the next price.
#[test]
fn a_gap_through_a_leg_above_the_floor_sends_it_at_its_price() {
    let mut lot = Lot::starter_filled();
    let batch = lot.mark(9_840, kst(10, 6, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(buy(&batch).intents[0].limit(), Some(price(9_850)));
    assert_eq!(lot.state().qty(), shares(111), "no share was invented");
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
}

/// The breakout: the trigger of the candidate is the lot's main entry,
/// sized against what the starter left of 1R (83; the notional cap the plan froze, 258 at
/// 30 %, does not bind), and the legs below are discarded.
#[test]
fn the_trigger_is_the_main_entry_and_withdraws_the_legs() {
    let mut lot = Lot::starter_filled();
    let at = kst(11, 0, 0);
    let trigger = trigger_draft(at);
    lot.fresh(at);
    let mut seq = lot.seq.max(1_000);
    let batch = lot
        .manage
        .on_main_trigger(
            &trigger,
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("the candidate has a starter lot");
    lot.seq = seq;
    let batch = lot.take(batch);
    let plan = buy(&batch);
    let intent = &plan.intents[0];
    assert_eq!(
        intent.intent_id().as_str(),
        format!("buy:{}@{at}", candidate())
    );
    assert_eq!(intent.qty(), shares(83));
    assert_eq!(intent.limit(), Some(price(10_500)));
    assert_eq!(plan.decision, trigger.decision, "the trigger's own prefix");
    assert!(
        batch
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::Ordered {
                candidate: candidate(),
                intent_id: intent.intent_id().as_str().to_owned(),
            }))
    );
    assert_eq!(lot.rung("main"), RungStatus::Working);
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);

    // Its fill moves the candidate to ACTIVE; the lot holds 1R at most.
    let main = intent.intent_id().as_str().to_owned();
    lot.ack(&main, at);
    let filled = lot.fill(&main, "f-main", 83, 10_500, at + NS);
    assert!(
        filled
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::Active {
                candidate: candidate()
            }))
    );
    // 33,300 + 83 × 800 = 99,700 ≤ 1R.
    assert_eq!(
        lot.state().total_committed_risk().expect("risk"),
        money(99_700)
    );
}

/// A leg resting when the trigger comes is withdrawn, and the main is sized
/// against its worst case meanwhile: (66,700 − 111 × 150) / 800 = 62.
#[test]
fn a_resting_leg_is_asked_to_cancel_and_counted_against_the_main() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    let at = kst(11, 0, 0);
    let mut seq = lot.seq;
    lot.fresh(at);
    let batch = lot
        .manage
        .on_main_trigger(
            &trigger_draft(at),
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("a starter lot");
    lot.seq = seq;
    assert_eq!(buy(&batch).intents[0].qty(), shares(62));
    assert!(batch.outputs.contains(&ManageOutput::Cancel {
        position_id: lot.position_id.clone(),
        intent_id: leg2,
        reason: CancelReason::MainWithdrawsLegs,
    }));
}

/// Kill, a pause or an A11 block hold every new leg — and a stop breach still
/// sells the lot.
#[test]
fn new_risk_blocks_hold_the_legs_but_never_the_protective_exit() {
    let mut lot = Lot::starter_filled();
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .new_risk_block = Some("kill ENGAGED".to_owned());
    let held = lot.mark(9_900, kst(10, 6, 0));
    assert_eq!(
        holds(&held),
        vec![(Cause::LadderLeg, HoldReason::NewRiskBlocked)]
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);

    // A11 as the gate reads it (the layer's disclosure input): the window cannot be read — no
    // admissible snapshot — so the leg holds NEW_RISK_BLOCKED (`DISCLOSURE_UNKNOWN`, g13b).
    let mut lot = Lot::starter_filled();
    lot.disclosures.insert(
        INSTRUMENT.to_owned(),
        stock_features::DisclosureSource {
            feed: stock_features::DisclosureFeed::NoSnapshot(
                "no acc_inputs.v1 snapshot is admissible".to_owned(),
            ),
            polled: Vec::new(),
        },
    );
    let held = lot.mark(9_900, kst(10, 6, 0));
    assert_eq!(
        holds(&held),
        vec![(Cause::LadderLeg, HoldReason::NewRiskBlocked)]
    );
    // The stop: a protective MARKET sell of the whole lot.
    let exit = lot.mark(9_690, kst(10, 7, 0));
    let plan = buy_or_sell(&exit);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(111));
}

/// `STRATEGY.md` §5-1 X-3 on a starter lot: the VI poll fell silent (the
/// state is unknown) — a leg reaching its band is held `VI_UNKNOWN`; a VI in
/// force holds the trigger's main entry and releases the trigger to `WATCH`;
/// 60 s after the VI the main goes out. Through all of it a stop breach still
/// sells the lot: a protective exit never reads the VI.
#[test]
fn a_vi_holds_the_legs_and_the_main_but_never_the_protective_exit() {
    fn vi_of(lot: &mut Lot) -> &mut ViState {
        &mut lot
            .gates
            .accounts
            .get_mut(ACCOUNT)
            .expect("account")
            .instruments
            .get_mut(INSTRUMENT)
            .expect("instrument")
            .vi
    }
    let mut lot = Lot::starter_filled();
    *vi_of(&mut lot) = ViState::Unknown {
        why: ViUnknown::Stale,
    };
    let held = lot.mark(9_900, kst(10, 6, 0));
    assert_eq!(
        holds(&held),
        vec![(Cause::LadderLeg, HoldReason::ViUnknown)]
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    let exit = lot.mark(9_690, kst(10, 7, 0));
    let plan = buy_or_sell(&exit);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(111));

    let mut lot = Lot::starter_filled();
    let main = |lot: &mut Lot, at: i64| {
        lot.fresh(at);
        let mut seq = lot.seq.max(1_000);
        let batch = lot
            .manage
            .on_main_trigger(
                &trigger_draft(at),
                Some(SessionState::Regular),
                &lot.calendar,
                &lot.gates,
                &mut seq,
                pit(at),
            )
            .expect("on_main_trigger")
            .expect("a starter lot");
        lot.seq = seq;
        lot.take(batch)
    };
    let at = kst(11, 0, 0);
    *vi_of(&mut lot) = ViState::Active;
    let halted = main(&mut lot, at);
    assert_eq!(
        holds(&halted),
        vec![(Cause::MainEntry, HoldReason::ViActive)]
    );
    assert!(
        halted
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::TriggerReleased {
                candidate: candidate(),
                reason: "VI_ACTIVE",
            }))
    );
    assert_eq!(lot.rung("main"), RungStatus::Planned);
    let later = kst(11, 15, 0);
    *vi_of(&mut lot) = ViState::Clear {
        last_active_ns: Some(later - VI_RESUME_HOLD_NS),
    };
    let sent = main(&mut lot, later);
    assert_eq!(buy(&sent).intents[0].limit(), Some(price(10_500)));
    assert_eq!(lot.rung("main"), RungStatus::Working);
}

/// The cancels a batch asks for: intent and reason.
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

/// Whether a batch plans an order.
fn plans_any(batch: &ManageBatch) -> bool {
    batch
        .outputs
        .iter()
        .any(|output| matches!(output, ManageOutput::Plan { .. }))
}

/// The engine clock at `at` (`ManageRuntime::on_clock`), the market seen then.
fn clock(lot: &mut Lot, at: i64) -> ManageBatch {
    lot.fresh(at);
    let batch = lot
        .manage
        .on_clock(&lot.calendar, &lot.gates, &mut lot.seq, pit(at))
        .expect("on_clock");
    lot.take(batch)
}

/// The trigger at `at` takes the main entry, and the venue acknowledges it:
/// its intent.
fn rest_main(lot: &mut Lot, at: i64) -> String {
    lot.fresh(at);
    let mut seq = lot.seq.max(1_000);
    let batch = lot
        .manage
        .on_main_trigger(
            &trigger_draft(at),
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("a starter lot");
    lot.seq = seq;
    let main = buy(&lot.take(batch)).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&main, at);
    assert_eq!(lot.rung("main"), RungStatus::Working);
    main
}

/// The runner's gates under a §7-1c warn filing since the entry (`runner.rs`
/// `gates`): the add block that holds every new leg and the flag the clock
/// withdraws the resting ones by.
fn warn_freeze(lot: &mut Lot) {
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.add_blocks.insert(
        INSTRUMENT.to_owned(),
        "DISCLOSURE_WARN_FREEZE: rights_issue (severity -40) (§7-1c)".to_owned(),
    );
    account
        .instruments
        .get_mut(INSTRUMENT)
        .expect("instrument")
        .warn_freeze = true;
}

/// `STRATEGY.md` §4-1 약화 · §7-1c (review C1): under a 감자·유증 filing since
/// the entry the clock withdraws the resting new legs — a ladder leg, the
/// main entry — `DISCLOSURE_WARN_FREEZE`, and the lot is kept: no sell. The
/// lot's own entry (the starter) is not a new leg: a warn filing does not
/// refuse a first entry (A11 blocks the five only), so withdrawing it would
/// only fire the candidate again.
#[test]
fn a_warn_filing_withdraws_the_resting_new_legs_but_not_the_lots_own_entry() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_948, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    warn_freeze(&mut lot);
    let frozen = clock(&mut lot, kst(10, 10, 0));
    assert_eq!(
        cancels(&frozen),
        vec![(leg2, CancelReason::DisclosureWarnFreeze)]
    );
    assert!(!plans_any(&frozen), "{:?}", frozen.outputs);
    assert_eq!(lot.state().qty(), shares(111));

    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, kst(11, 0, 0));
    warn_freeze(&mut lot);
    let frozen = clock(&mut lot, kst(11, 5, 0));
    assert_eq!(
        cancels(&frozen),
        vec![(main, CancelReason::DisclosureWarnFreeze)]
    );

    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    warn_freeze(&mut lot);
    let kept = clock(&mut lot, kst(10, 5, 0));
    assert!(cancels(&kept).is_empty(), "{:?}", kept.outputs);
}

/// Review C2: a resting entry — the lot's own (the starter) and the main
/// entry — is withdrawn `ENTRY_WINDOW_CLOSED` a minute before the regular
/// session ends, not earlier: a `DAY` limit left resting would fill at the KR
/// closing call's single price. Nor does a leg go out in that last minute.
#[test]
fn resting_entry_withdrawn_before_kr_closing_call() {
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    let early = clock(&mut lot, kst(15, 18, 30));
    assert!(cancels(&early).is_empty(), "{:?}", early.outputs);
    let late = clock(&mut lot, kst(15, 19, 0));
    assert_eq!(
        cancels(&late),
        vec![(starter, CancelReason::EntryWindowClosed)]
    );

    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, kst(11, 0, 0));
    let late = clock(&mut lot, kst(15, 19, 0));
    assert_eq!(
        cancels(&late),
        vec![(main, CancelReason::EntryWindowClosed)]
    );

    let mut lot = Lot::starter_filled();
    let held = lot.mark(9_948, kst(15, 19, 30));
    assert_eq!(
        holds(&held),
        vec![(Cause::LadderLeg, HoldReason::SessionClosed)]
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
}

/// STR-32 WP8 (lead 46 2026-10-13): a trigger entry — the starter lot's main
/// entry — still unfilled [`ENTRY_UNFILLED_CANCEL_NS`] after it went out is
/// cancelled `ENTRY_UNFILLED_CANCELLED`, not a nanosecond before; a partial
/// fill keeps its shares and the remainder is asked; a cancel whose answer is
/// lost (`UNKNOWN_RECOVERY`) is not asked again; a restart cancels on the same
/// clock. The starter, whose limit rests under `E`, is not a trigger entry.
#[test]
fn an_unfilled_trigger_entry_is_cancelled_ten_seconds_after_it_went_out() {
    use stock_host::composition::manage::ENTRY_UNFILLED_CANCEL_NS;
    let sent = kst(11, 0, 0);
    let due = sent + ENTRY_UNFILLED_CANCEL_NS;

    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let early = clock(&mut lot, due - 1);
    assert!(cancels(&early).is_empty(), "{:?}", early.outputs);
    let cancelled = clock(&mut lot, due);
    assert_eq!(
        cancels(&cancelled),
        vec![(main.clone(), CancelReason::EntryUnfilledCancelled)]
    );
    // Its answer lost: the order waits for reconciliation, nothing is asked again.
    let requested = lot.fact(&main, OrderEvent::CancelRequested, due + 1);
    lot.exec(vec![requested]);
    let lost = lot.fact(
        &main,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        due + 2,
    );
    lot.exec(vec![lost]);
    let quiet = clock(&mut lot, due + 60 * NS);
    assert!(cancels(&quiet).is_empty(), "{:?}", quiet.outputs);

    // A partial fill: the lot keeps what filled, the remainder is asked.
    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let before = lot.state().qty().raw();
    lot.fill(&main, "f-main-part", 10, TRIGGER, sent + 3 * NS);
    let cancelled = clock(&mut lot, due);
    assert_eq!(
        cancels(&cancelled),
        vec![(main, CancelReason::EntryUnfilledCancelled)]
    );
    assert_eq!(lot.state().qty(), shares(before + 10));

    // A restart between the send and the clock cancels the same.
    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let snapshot = lot.manage.snapshot().expect("snapshot");
    lot.manage = ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
    let cancelled = clock(&mut lot, due);
    assert_eq!(
        cancels(&cancelled),
        vec![(main, CancelReason::EntryUnfilledCancelled)]
    );

    // The starter rests under `E`: not a trigger entry, not cancelled.
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    let resting = clock(&mut lot, kst(10, 5, 0));
    assert!(cancels(&resting).is_empty(), "{:?}", resting.outputs);
}

/// The instrument's VI state, as the runner's gates read it.
fn set_vi(lot: &mut Lot, vi: ViState) {
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .instruments
        .get_mut(INSTRUMENT)
        .expect("instrument")
        .vi = vi;
}

/// Review C3: a VI call in force withdraws a resting entry — the lot's own
/// and the main entry — `ENTRY_VI_HALT`, as its single price could fill it;
/// an unknown state (and the resume minute) only holds new sends.
#[test]
fn resting_entry_withdrawn_on_vi() {
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    set_vi(
        &mut lot,
        ViState::Unknown {
            why: ViUnknown::Stale,
        },
    );
    let unknown = clock(&mut lot, kst(10, 1, 0));
    assert!(cancels(&unknown).is_empty(), "{:?}", unknown.outputs);
    set_vi(&mut lot, ViState::Active);
    let halted = clock(&mut lot, kst(10, 2, 0));
    assert_eq!(cancels(&halted), vec![(starter, CancelReason::EntryViHalt)]);

    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, kst(11, 0, 0));
    set_vi(&mut lot, ViState::Active);
    let halted = clock(&mut lot, kst(11, 1, 0));
    assert_eq!(cancels(&halted), vec![(main, CancelReason::EntryViHalt)]);
}

/// The scenario invalidated after the starter: the planned rungs are
/// written off and the starter leaves at the market.
#[test]
fn invalidation_after_the_starter_exits_it() {
    let mut lot = Lot::starter_filled();
    let at = kst(10, 30, 0);
    lot.fresh(at);
    let mut seq = lot.seq;
    let batch = lot
        .manage
        .on_candidate_closed(
            &candidate(),
            true,
            &[EventId::new("read_set:x").expect("evidence")],
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("closed");
    lot.seq = seq;
    let plan = buy_or_sell(&batch);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.purpose, Purpose::Exit);
    assert_eq!(plan.intents[0].qty(), shares(111));
    for rung in ["main", "leg2", "leg3"] {
        assert_eq!(lot.rung(rung), RungStatus::Discarded, "{rung}");
    }
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
}

/// A partial leg fill, its cancel and a lost answer: nothing is released
/// early and nothing new goes out. The lot holds the starter's shares, so the
/// leg goes unknown and the lot stays open (SB-50): its sells still go, every
/// buy is held `UNKNOWN_BUY`.
#[test]
fn partial_cancel_and_unknown_release_nothing_early() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    lot.fill(&leg2, "f-leg2-a", 50, 9_850, kst(10, 10, 0));
    assert_eq!(lot.state().reservation().reserved_qty(), shares(61));
    let requested = lot.fact(&leg2, OrderEvent::CancelRequested, kst(10, 11, 0));
    lot.exec(vec![requested]);
    assert_eq!(lot.rung("leg2"), RungStatus::CancelPending);
    assert_eq!(lot.state().reservation().reserved_qty(), shares(61));
    let lost = lot.fact(
        &leg2,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(10, 12, 0),
    );
    lot.exec(vec![lost]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert!(lot.state().has_unknown_buy());
    assert_eq!(lot.state().reservation().reserved_qty(), shares(61));
    // A leg price (leg3 arms at 9,800) and a trigger change nothing.
    let quiet = lot.mark(9_800, kst(10, 13, 0));
    assert!(
        !quiet
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        quiet.outputs
    );
    assert!(
        holds(&quiet).contains(&(Cause::LadderLeg, HoldReason::UnknownBuy)),
        "{:?}",
        quiet.outputs
    );
    let at = kst(11, 0, 0);
    entry_gate::sync_manage_sources(&mut lot.gates, MarketId::Kr, at, &lot.disclosures);
    let mut seq = lot.seq;
    let batch = lot
        .manage
        .on_main_trigger(
            &trigger_draft(at),
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("a starter lot");
    assert!(
        batch
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::TriggerReleased {
                candidate: candidate(),
                reason: HoldReason::UnknownBuy.code(),
            }))
    );
    assert_eq!(lot.state().reservation().reserved_qty(), shares(61));
}

/// A leg's lost answer is resolved by the leg's own broker truth: the leg is
/// no longer unknown, the starter's shares committed and the leg's remainder
/// still claimed. Broker truth that bought new leg shares beside the
/// starter's cannot be priced from the leg's average alone: the leg stays
/// unknown, the lot open (SB-50: its sells still go), its claim untouched,
/// and the answer is escalated.
#[test]
fn a_leg_lost_answer_is_resolved_by_its_own_broker_truth() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    let lost = lot.fact(
        &leg2,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(10, 7, 0),
    );
    lot.exec(vec![lost]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert!(lot.state().has_unknown_buy());

    let mut stuck = Lot::starter_filled();
    let leg = buy(&stuck.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    stuck.ack(&leg, kst(10, 6, 1));
    let lost = stuck.fact(
        &leg,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        kst(10, 7, 0),
    );
    stuck.exec(vec![lost]);

    // Nothing filled on the leg: the truth is stated, the lot recovers.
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
        kst(10, 8, 0),
    );
    lot.exec(vec![truth]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert!(!lot.state().has_unknown_buy());
    assert_eq!(lot.state().qty(), shares(111));
    assert_eq!(lot.state().reservation().reserved_qty(), shares(111));
    assert_eq!(lot.state().reservation().committed_qty(), shares(111));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);

    // 40 leg shares the lot never saw, beside the starter's 111.
    let truth = stuck.fact(
        &leg,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
            cumulative_filled: shares(40),
            avg_fill_price: Some(price(9_850)),
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        kst(10, 8, 0),
    );
    let batch = stuck.exec(vec![truth]);
    assert_eq!(stuck.state().phase(), PositionPhase::Open);
    assert!(stuck.state().has_unknown_buy());
    assert_eq!(stuck.state().qty(), shares(111));
    assert_eq!(stuck.state().reservation().reserved_qty(), shares(111));
    assert_eq!(
        holds(&batch),
        vec![(Cause::Reconcile, HoldReason::ReconcileUnrepresentable)]
    );
}

/// A restart between any two steps decides what an uninterrupted runtime
/// decides: the same plans, ids and sequence numbers.
#[test]
fn a_restart_decides_the_same() {
    let script = |restart: bool| {
        let mut lot = Lot::starter_filled();
        if restart {
            let snapshot = lot.manage.snapshot().expect("snapshot");
            lot.manage =
                ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
        }
        let first = lot.mark(9_900, kst(10, 6, 0));
        if restart {
            let snapshot = lot.manage.snapshot().expect("snapshot");
            lot.manage =
                ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
        }
        let second = lot.mark(9_840, kst(10, 7, 0));
        (
            first,
            second,
            lot.seq,
            lot.manage.snapshot().expect("snapshot"),
        )
    };
    assert_eq!(script(false), script(true));
}

/// The one plan of a batch, whichever side.
fn buy_or_sell(batch: &ManageBatch) -> &ExecutionPlan {
    buy(batch)
}

/// The scan's trigger of the candidate at `at` (the scan's own id spelling).
fn trigger_draft(at: i64) -> EntryIntentDraft {
    let candidate = candidate();
    let entry_id = format!("entry:{candidate}@{at}");
    let pin = PositionPin::new(
        S04.to_owned(),
        PACKAGE.compiled.package_hash.clone(),
        VERSION.to_owned(),
        "SCN-1".to_owned(),
        1,
        "1.0.0".to_owned(),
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
        scenario: scenario(kst(10, 0, 0)),
        pin,
        decision,
        links: vec![root, middle, leaf],
        notes: Vec::new(),
    }
}

/// `ExecutionPlan::order` is crate-private: the plan forms an order when its
/// intent and its decision prefix are what a plan carries.
trait OrderOk {
    fn order_ok(&self) -> bool;
}

impl OrderOk for ExecutionPlan {
    fn order_ok(&self) -> bool {
        self.decision.item(StepKind::EntryPmIntent).is_some()
            && self.decision.item(StepKind::CapitalDecision).is_none()
            && self.decision.item(StepKind::OrderIntent).is_none()
            && self.intents.len() == 1
            && self.intents[0].lot_id().is_some()
            && self.intents[0].provenance().is_some()
    }
}

// ── through the host ────────────────────────────────────────────────────────

/// Broker truth for the instrument, valid for an hour: both ticks below
/// decide on it.
fn reconciled(world: &mut world::World) {
    let now = world.tick();
    world
        .execd()
        .reconcile_execution(
            ReconcileObservation {
                observation_id: format!("obs-{}", now.unix_ns),
                account_id: world::ACCOUNT_KR.to_owned(),
                instrument_id: InstrumentId::new(INSTRUMENT).expect("instrument"),
                observed_at_ns: now.unix_ns,
                valid_until_ns: now.unix_ns + 3_600 * NS,
                position_qty: Some(shares(0)),
                orders: Vec::new(),
                scope: ObservationScope::AllOrders,
            },
            now,
        )
        .expect("reconciled");
    world.pump();
}

fn commit(
    world: &mut world::World,
    run: &str,
    open_run: bool,
    links: Vec<TapeLink>,
    plans: Vec<ExecutionPlan>,
    allocations: Vec<stock_host::execution::AllocationCommit>,
    issued_seq: u64,
) -> stock_host::execution::TickReceipt {
    let mut links: Vec<RunLink> = links
        .into_iter()
        .map(|link| RunLink {
            run_id: run.to_owned(),
            link,
        })
        .collect();
    links.sort_by(|a, b| a.link.item.ordering().cmp(b.link.item.ordering()));
    let tick_seq = world
        .runtime()
        .runner_state()
        .expect("the runner state reads")
        .last_tick_seq
        + 1;
    let commit = TickCommit {
        tick_seq,
        issued_seq,
        runs: if open_run {
            vec![RunOpening {
                run_id: run.to_owned(),
                account_id: world::ACCOUNT_KR.to_owned(),
                replay_mode: ReplayMode::Shadow,
                release_identity: "release-test".to_owned(),
            }]
        } else {
            Vec::new()
        },
        links,
        allocations,
        plans,
        ..TickCommit::default()
    };
    let now = world.tick();
    world
        .runtime()
        .commit_tick(commit, ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("the tick commits")
}

/// The starter and then the main entry, as the runner commits them, through
/// the public `HostService`: each plan is paired with its `ORDER_INTENT` link
/// and admitted against the account's cash, the starter `HARD_RESERVED` at
/// its limit, the main entry `HARD_RESERVED` only when it is sent — the
/// writer is never fenced (`WAVE2_CONTRACT` §3).
///
/// NAV 10,000,000 → 1R 50,000; Q = floor(50,000 / 300) = 166; the starter
/// ceil(166 / 3) = 56 at 10,000, fee ceil(560,000 × 0.015 %) + 55 = 84 + 55 =
/// 139; the main min(floor((50,000 − 16,800) / 800) = 41, floor((2,000,000 −
/// 560,000 − 56 × 9,850 − 54 × 9,750) / 10,500) = 34) = 34 at 10,500, fee
/// ceil(357,000 × 0.015 %) + 33 = 54 + 33 = 87.
#[test]
fn the_starter_and_its_main_entry_commit_through_the_host() {
    let mut world = world::World::new();
    world.initialize(&world::kr());
    reconciled(&mut world);
    let now = world.tick();
    let at = now.unix_ns;
    let view = world
        .runtime()
        .capital_view(&world::kr(), now)
        .expect("view");

    let mut starter = Starter::new();
    starter.at = at;
    starter.market = PlanMarket {
        instruments: BTreeMap::from([(INSTRUMENT.to_owned(), facts(at))]),
    };
    starter.account = PlanAccount::from_view(&view, &starter.market).expect("account");
    let (batch, seq) = starter.run();
    let [grant] = batch.grants.as_slice() else {
        panic!("one grant: {:?}", batch.skipped);
    };
    assert_eq!(grant.plan.intents[0].qty(), shares(56));
    assert_eq!(grant.plan.fee_budget, money(139));
    let receipt = commit(
        &mut world,
        "run-starter-1",
        true,
        batch.links.clone(),
        vec![grant.plan.clone()],
        batch.allocation.clone().into_iter().collect(),
        seq,
    );
    let starter_intent = starter_intent_id(&candidate(), at);
    assert_eq!(receipt.admitted, vec![starter_intent.clone()]);
    assert!(!world.runtime().snapshot().fenced);
    let now = world.now();
    let after = world
        .runtime()
        .capital_view(&world::kr(), now)
        .expect("view");
    assert_eq!(after.hard_reserved, money(560_000 + 139));
    assert!(after.registered_intents.contains(&starter_intent));

    // The lot, and the trigger that is its main entry.
    let mut manage = ManageRuntime::new([LazyLock::force(&PACKAGE)]).expect("manage");
    let calendar = calendar();
    let mut cursor = seq;
    manage
        .open_entry(
            &EntryOpening {
                plan: &grant.plan,
                draft: &grant.draft,
                atr: Some(Fixed::new(400, 0).expect("atr")),
                starter: Some(&grant.starter),
                playbook: None,
                take_profit: None,
            },
            &calendar,
            &mut cursor,
            pit(at),
        )
        .expect("the starter lot opens");
    let now = world.tick();
    let at = now.unix_ns;
    let view = world
        .runtime()
        .capital_view(&world::kr(), now)
        .expect("view");
    let mut gates = ManageGates {
        writer_fenced: false,
        draining: false,
        accounts: BTreeMap::from([(
            world::ACCOUNT_KR.to_owned(),
            AccountGates {
                sources: stock_features::Sources::default(),
                untradable: BTreeSet::new(),
                capital_actions: BTreeMap::new(),
                sell_ceilings: BTreeMap::new(),
                corporate_watch: BTreeMap::new(),
                account_revision: view.account_revision,
                money_scale: view.scale,
                position_revisions: BTreeMap::new(),
                ledger_qty: BTreeMap::new(),
                instruments: BTreeMap::from([(
                    INSTRUMENT.to_owned(),
                    InstrumentGates {
                        truth_fresh: view.fresh_instruments.contains(INSTRUMENT),
                        market_event_ns: Some(at),
                        quote: QuoteState::Usable,
                        book: None,
                        adv_turnover: None,
                        vi: ViState::Clear {
                            last_active_ns: None,
                        },
                        entry_hold: false,
                        warn_freeze: false,
                        price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
                    },
                )]),
                new_risk_block: None,
                add_blocks: BTreeMap::new(),
                cash_available: Some(view.cash_available),
                buy_commission: Some(Fixed::new(15, 5).expect("rate")),
                capital_base: None,
                per_instrument_cap_ppm: None,
                exposure_by_instrument: BTreeMap::new(),
                unquoted_adds: false,
                order_capable: true,
                extended_orders: true,
                frames_held: None,
                live_caps: None,
            },
        )]),
    };
    let trigger = {
        let mut trigger = trigger_draft(at);
        trigger.scenario = grant.draft.scenario.clone();
        trigger
    };
    let mut cursor = cursor.max(1_000);
    entry_gate::sync_manage_sources(&mut gates, MarketId::Kr, at, &BTreeMap::new());
    let batch = manage
        .on_main_trigger(
            &trigger,
            Some(SessionState::Regular),
            &RegularAllDay(calendar.clone()),
            &gates,
            &mut cursor,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("the candidate has a starter lot");
    let plan = buy(&batch).clone();
    // The 30 % cap (정민님 2026-10-13): 41 shares, fee ⌈41 × 10,500 × 0.015 %⌉ + 40 = 105.
    assert_eq!(plan.intents[0].qty(), shares(41));
    assert_eq!(plan.fee_budget, money(105));
    let mut links = trigger.links.clone();
    links.extend(batch.links.clone());
    let receipt = commit(
        &mut world,
        "run-starter-1",
        false,
        links,
        vec![plan.clone()],
        Vec::new(),
        cursor,
    );
    assert_eq!(
        receipt.admitted,
        vec![plan.intents[0].intent_id().as_str().to_owned()]
    );
    assert!(!world.runtime().snapshot().fenced);
    let now = world.now();
    let after = world
        .runtime()
        .capital_view(&world::kr(), now)
        .expect("view");
    assert_eq!(after.hard_reserved, money(560_139 + 430_500 + 105));
}

// ── ⑥.5 pyramiding on a starter lot ──────────────────────────────────────────

/// A bar store holding the fifteen weekdays of September before the lot's
/// day as a strictly rising daily history (Wilder RSI 100 — momentum +1).
fn rising_history() -> stock_host::composition::BarStore {
    let mut bars = stock_host::composition::BarStore::from_capabilities(
        &stock_strategy::registry::capability::builtin(),
    )
    .with_capacity(stock_domain::arrow_schema::Timeframe::M15, 512)
    .expect("M15 capacity")
    .with_calendar(std::sync::Arc::new(calendar()))
    .expect("calendar");
    let d1 = stock_strategy::registry::capability::CapabilityId("OHLCV.D1".to_owned());
    let mut day = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
    let mut close = 9_000;
    while day < NaiveDate::from_ymd_opt(2026, 9, 22).expect("date") {
        if day.weekday().number_from_monday() <= 5 {
            let at = FixedOffset::east_opt(9 * 3600)
                .expect("KST")
                .from_local_datetime(&day.and_hms_opt(15, 30, 0).expect("time"))
                .single()
                .expect("instant")
                .timestamp_nanos_opt()
                .expect("in range");
            let fact = bar_fact("kr-d1", at, [close - 10, close + 10, close - 20, close]);
            bars.admit(&d1, &fact, at + MINUTE).expect("daily bar");
            close += 50;
        }
        day = day.succ_opt().expect("next day");
    }
    bars
}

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

/// The M15 bar ending at `end`, with a strong session (VWAP 10,000, RVOL 2.5)
/// when `strong`, through `on_bar` one second after its close.
fn bar(
    lot: &mut Lot,
    bars: &mut stock_host::composition::BarStore,
    end: i64,
    ohlc: [i64; 4],
    strong: bool,
) -> ManageBatch {
    use stock_strategy::registry::capability::{CapabilityId, RuntimeCapability};
    let decision = end + NS;
    let capability = |id: &CapabilityId| RuntimeCapability {
        id: id.clone(),
        quality: Quality::Healthy,
        observed_at_ns: end,
        revision: "0".to_owned(),
        observations: 200,
    };
    let m15 = CapabilityId("OHLCV.M15".to_owned());
    let fact = bar_fact("kr-m15", end, ohlc);
    bars.admit(&m15, &fact, decision).expect("bar");
    let mut capabilities = BTreeMap::from([(m15.clone(), capability(&m15))]);
    let mut facts = BTreeMap::from([(m15, fact)]);
    if strong {
        let session = CapabilityId("SESSION.ACTIVITY".to_owned());
        capabilities.insert(session.clone(), capability(&session));
        let mut activity = bar_fact("kr-activity", end, [1, 1, 1, 1]);
        activity.values = BTreeMap::from([
            ("tick_rvol".to_owned(), Fixed::new(25_000, 4).expect("rvol")),
            (
                "session_turnover".to_owned(),
                Fixed::new(10_000_000, 0).expect("turnover"),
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
        calendar_revision: "starter-fixture-v1".to_owned(),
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

/// The starter (111 at 10,000, stop 9,700, R 300) with its TP1 taken — 27 of
/// it at 10,300, the stop at break-even — and the gates an entry passes open.
fn starter_past_tp1(lot: &mut Lot, bars: &mut stock_host::composition::BarStore) {
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.cash_available = Some(money(NAV));
    account.capital_base = Some(money(NAV));
    account.per_instrument_cap_ppm = Some(200_000);
    account
        .exposure_by_instrument
        .insert(INSTRUMENT.to_owned(), money(1_110_000));
    account
        .instruments
        .get_mut(INSTRUMENT)
        .expect("instrument")
        .book = Some(book(kst(10, 0, 0)));
    let tp1 = bar(
        lot,
        bars,
        kst(10, 30, 0),
        [10_200, 10_310, 10_190, 10_300],
        false,
    );
    let plan = buy_or_sell(&tp1);
    assert_eq!(plan.purpose, Purpose::Reduce, "{:?}", tp1.outputs);
    assert_eq!(plan.intents[0].qty(), shares(27));
    let intent = plan.intents[0].intent_id().as_str().to_owned();
    let at = kst(10, 30, 5);
    lot.ack(&intent, at);
    lot.fill(&intent, "f-tp1", 27, 10_300, at);
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(84));
    assert_eq!(lot.state().stop(), Some(price(10_000)));
}

/// §7-1 "피라미딩 arm 시 미체결 사다리 leg 를 먼저 전량 회수": the planned main
/// entry and both legs are written off, and the add — half the starter's 111
/// — goes out in the same decision.
#[test]
fn an_add_withdraws_the_starter_plan_first() {
    let mut lot = Lot::starter_filled();
    let mut bars = rising_history();
    starter_past_tp1(&mut lot, &mut bars);
    let add = bar(
        &mut lot,
        &mut bars,
        kst(10, 45, 0),
        [10_310, 10_405, 10_300, 10_400],
        true,
    );
    assert_eq!(lot.rung("main"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
    let plan = buy(&add);
    assert_eq!(plan.purpose, Purpose::Add);
    assert_eq!(plan.intents[0].side(), Side::Buy);
    assert_eq!(plan.intents[0].qty(), shares(55));
    assert_eq!(plan.intents[0].limit(), Some(price(10_400)));
    assert_eq!(lot.rung("pyramid1"), RungStatus::Working);
    let at = kst(10, 45, 5);
    let intent = plan.intents[0].intent_id().as_str().to_owned();
    lot.ack(&intent, at);
    lot.fill(&intent, "f-add", 55, 10_400, at);
    // The plan's frozen 1R (100,000) still bounds the lot: 84 × 10,000 +
    // 55 × 10,400 = 1,412,000 over 139, the stop at break-even 10,000.
    assert!(lot.state().planned_risk().expect("risk").raw() <= 100_000);
}

/// A leg resting at the venue is asked to cancel and the add waits for it.
#[test]
fn a_resting_leg_is_withdrawn_before_the_add_and_the_add_waits() {
    let mut lot = Lot::starter_filled();
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    let mut bars = rising_history();
    starter_past_tp1(&mut lot, &mut bars);
    let waiting = bar(
        &mut lot,
        &mut bars,
        kst(10, 45, 0),
        [10_310, 10_405, 10_300, 10_400],
        true,
    );
    assert!(
        waiting
            .outputs
            .iter()
            .all(|output| !matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        waiting.outputs
    );
    assert!(waiting.outputs.contains(&ManageOutput::Cancel {
        position_id: lot.position_id.clone(),
        intent_id: leg2,
        reason: CancelReason::PyramidWithdrawsPlan,
    }));
    assert_eq!(
        holds(&waiting),
        vec![(
            Cause::Rule(stock_position::Rule::Pyramid),
            HoldReason::PlanWithdrawing
        )]
    );
    assert_eq!(lot.rung("main"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
}

/// STR-27 M7, the older pin: 1.1.0's stop exit leaves the candidate as it
/// always did — closing the scenario invalidated on an H touch is §4-1's
/// (`S04_SWING_BREAKOUT@1.3.0`) alone.
#[test]
fn a_v1_stop_exit_never_invalidates_the_candidate() {
    let mut lot = Lot::starter_filled();
    let exit = lot.mark(9_690, kst(10, 7, 0));
    assert_eq!(buy_or_sell(&exit).purpose, Purpose::ProtectiveExit);
    assert!(
        !exit.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Candidate(CandidateMove::Invalidated { .. })
        )),
        "{:?}",
        exit.outputs
    );
}

// ── capital actions and the ladder (LIVE-12) ────────────────────────────────

/// LIVE-12 3b: the next session's 9,948 — the print that rests leg2 on a lot no watch
/// reaches (`a_leg_rests_at_its_price_once_the_pullback_reaches_its_band`) — is outside
/// KRX's daily limit of the prior close 20,000: suspected of a capital action the lot
/// has not taken, it sends no leg.
#[test]
fn a_suspected_price_sends_no_ladder_leg() {
    let mut lot = Lot::starter_filled();
    let day = |d: u32| chrono::NaiveDate::from_ymd_opt(2026, 9, d).expect("date");
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .corporate_watch
        .insert(
            lot.lot_id.clone(),
            CorporateWatch {
                prior_close: price(20_000),
                prior_session: day(22),
                previous_session: Some(day(22)),
                session_date: day(23),
                session_start_ns: kst(0, 0, 0) + DAY,
                broker: None,
            },
        );
    let near = lot.mark(9_948, kst(10, 6, 0) + DAY);
    assert!(
        !near
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        near.outputs
    );
    // Held by the suspicion, not by a gate the test does not name.
    let held = holds(&near);
    assert!(
        !held.is_empty()
            && held
                .iter()
                .all(|(_, reason)| *reason == HoldReason::CorporateActionSuspected),
        "{:?}",
        near.outputs
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
}

/// LIVE-12: after a 2:1 rebase ex 2026-09-24 (legs 9,850 → 4,925), a print of the
/// session before (old basis) delivered after the ex-date's midnight sends no leg —
/// 4,970 would arm the rebased leg2 if it were read on the new basis.
#[test]
fn a_print_from_before_the_ex_date_sends_no_ladder_leg() {
    use stock_execution::corporate::ShareAction;
    use stock_host::execution::LotActionOutcome;
    use stock_host::execution::share_actions::{KnownAction, ShareActions};
    let mut lot = Lot::starter_filled();
    let boundary = kst(0, 0, 0) + 2 * DAY;
    let facts = BTreeMap::from([(
        (ACCOUNT.to_owned(), INSTRUMENT.to_owned()),
        CorporateFacts {
            actions: Some(ShareActions {
                known: vec![KnownAction {
                    identity: "KR-000000001:2026-09-24:SHARE".into(),
                    revision: 0,
                    rows: vec![("kis_ksd:fixture:r0".into(), 0)],
                    ex_date: "2026-09-24".into(),
                    share: ShareAction {
                        boundary_ns: boundary,
                        factor: stock_position::QtyFactor::new(2, 1).expect("factor"),
                    },
                    prior: None,
                }],
                unresolved: Vec::new(),
            }),
            broker: None,
        },
    )]);
    let mut apply = |_: &LotActionRequest| Ok(LotActionOutcome::Applied { lots: 1 });
    let now = boundary + 8 * 3_600 * NS;
    let (batch, _) = lot
        .manage
        .on_corporate_actions(&facts, &mut apply, &mut lot.seq, pit(now))
        .expect("on_corporate_actions");
    lot.take(batch);
    let legs: Vec<i64> = lot
        .manage
        .lot(&lot.position_id)
        .expect("the lot")
        .state()
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Ladder)
        .map(|rung| rung.trigger_price().raw())
        .collect();
    assert_eq!(legs.first(), Some(&4_925), "{legs:?}");
    let late = lot.mark_late(4_970, kst(15, 0, 0) + DAY, now + 60 * NS);
    assert!(
        !late
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        late.outputs
    );
    // A print of the old basis is read by no machine: nothing asked, nothing held.
    assert!(holds(&late).is_empty(), "{:?}", late.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
}

// ── a setup ladder's lot (STR-31 §4) ────────────────────────────────────────

/// The candidate moves of `batch`.
fn moves(batch: &ManageBatch) -> Vec<&CandidateMove> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Candidate(candidate_move) => Some(candidate_move),
            _ => None,
        })
        .collect()
}

/// STR-31 §4 "Ladders": a setup ladder's lot plans its legs as a starter lot
/// does, but its entry is the candidate's own — its first fill moves the
/// candidate `ACTIVE` (a starter's does not) and no main entry waits for a
/// trigger; the legs then follow the band rule as a starter's.
#[test]
fn a_setup_ladders_entry_moves_its_candidate_and_its_legs_follow_the_band() {
    let mut lot = Lot::open_setup();
    let opened = lot.manage.lot(&lot.position_id).expect("the lot");
    assert!(
        !opened.memory().is_starter(),
        "a setup ladder's lot is no starter lot"
    );
    assert!(lot.manage.started_candidates().is_empty());
    assert!(lot.manage.starter_lot_for(&candidate()).is_none());
    assert_eq!(lot.state().initial_risk_1r(), money(100_000));
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);

    let entry = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&entry, at);
    let filled = lot.fill(&entry, "f-entry", 111, 10_000, at);
    assert_eq!(
        moves(&filled),
        [&CandidateMove::Active {
            candidate: candidate()
        }]
    );
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(111));

    // 9,950 is outside leg2's band, 9,948 inside: leg2 rests at 9,850 for
    // its 111 shares, sized against what the entry left of the plan's 1R.
    let far = lot.mark(9_950, kst(10, 5, 0));
    assert!(far.outputs.is_empty(), "{:?}", far.outputs);
    let near = lot.mark(9_948, kst(10, 6, 0));
    let plan = buy(&near);
    assert_eq!(plan.intents[0].limit(), Some(price(9_850)));
    assert_eq!(plan.intents[0].qty(), shares(111));
    assert_eq!(plan.purpose, Purpose::Add);
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert!(moves(&near).is_empty());
}

/// STR-31 §4 T4: an entry that ends unfilled sends its candidate back to
/// `WATCH` (`ENTRY_ORDER_ENDED_UNFILLED`), where the T4 kernel fires it again
/// a later session — a starter's unfilled end moves nothing. The closed lot's
/// legs never trade.
#[test]
fn an_unfilled_setup_ladder_entry_sends_its_candidate_back_to_watch() {
    let mut lot = Lot::open_setup();
    let entry = lot.starter.clone();
    lot.ack(&entry, kst(10, 0, 1));
    let close = kst(15, 30, 0);
    let facts = vec![
        lot.fact(&entry, OrderEvent::CancelRequested, close),
        lot.fact(
            &entry,
            OrderEvent::CancelAck {
                cancelled_qty: shares(111),
            },
            close,
        ),
    ];
    let ended = lot.exec(facts);
    assert_eq!(
        moves(&ended),
        [&CandidateMove::Released {
            candidate: candidate(),
            reason: ENTRY_UNFILLED,
        }]
    );
    assert_eq!(lot.state().phase(), PositionPhase::Closed);
    assert!(lot.manage.started_candidates().is_empty());
    let later = lot.mark(9_848, kst(15, 31, 0));
    assert!(
        !later
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        later.outputs
    );

    // The starter's own unfilled end moves no candidate.
    let mut starter = Lot::open();
    let intent = starter.starter.clone();
    starter.ack(&intent, kst(10, 0, 1));
    let facts = vec![
        starter.fact(&intent, OrderEvent::CancelRequested, close),
        starter.fact(
            &intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(111),
            },
            close,
        ),
    ];
    assert!(moves(&starter.exec(facts)).is_empty());
}

// ── a leg the stop rose over (PM 97, 2026-10-11) ────────────────────────────

/// PM 97 (2026-10-11): a planned leg the stop in force has risen to
/// (RAISE_ONLY) is folded `LADDER_UNDER_STOP` the next time the legs are
/// judged — never sent: the reducer refuses an add at or under the stop, and
/// that refusal froze the lot (`LOT_CONTRADICTION`), its protective exit
/// with it. Before the raise the leg waits under a stop below it; TP1 raises
/// the stop to break-even inside leg2's band (9,850 × 1.01 = 9,948.5); a
/// print in that band folds both legs, the lot stays free, and a print at
/// the stop still exits.
#[test]
fn a_leg_the_stop_rose_over_is_folded_and_the_lot_still_protects() {
    // The starter fills at 9,920: R = 220, TP1 at +1R, break-even 9,920.
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&starter, at);
    lot.fill(&starter, "f-starter", 111, 9_920, at);
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.ledger_qty.insert(lot.lot_id.clone(), shares(111));

    // Before the raise: both legs wait above the stop.
    assert_eq!(lot.state().stop(), Some(price(STOP)));
    let far = lot.mark(9_960, kst(10, 5, 0));
    assert!(far.outputs.is_empty(), "{:?}", far.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);

    // The raise: TP1 takes its part and moves the stop to break-even.
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.cash_available = Some(money(NAV));
    account.capital_base = Some(money(NAV));
    account.per_instrument_cap_ppm = Some(200_000);
    account
        .exposure_by_instrument
        .insert(INSTRUMENT.to_owned(), money(111 * 9_920));
    account
        .instruments
        .get_mut(INSTRUMENT)
        .expect("instrument")
        .book = Some(book(kst(10, 0, 0)));
    let mut bars = rising_history();
    let tp1 = bar(
        &mut lot,
        &mut bars,
        kst(10, 30, 0),
        [10_200, 10_310, 10_190, 10_300],
        false,
    );
    let plan = buy_or_sell(&tp1);
    assert_eq!(plan.purpose, Purpose::Reduce, "{:?}", tp1.outputs);
    let sold = plan.intents[0].qty().raw();
    let intent = plan.intents[0].intent_id().as_str().to_owned();
    lot.ack(&intent, kst(10, 30, 5));
    lot.fill(&intent, "f-tp1", sold, 10_300, kst(10, 30, 5));
    let held = 111 - sold;
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(held));
    assert_eq!(lot.state().stop(), Some(price(9_920)), "break-even");
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Planned,
        "the raise folds nothing"
    );

    // Band entry: 9,930 is over the stop and inside leg2's band. Both legs
    // sit at or under the stop: folded, never sent, the lot not frozen.
    let near = lot.mark(9_930, kst(10, 40, 0));
    assert!(
        !near
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        near.outputs
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
    assert!(
        !holds(&near)
            .iter()
            .any(|(_, reason)| *reason == HoldReason::LotContradiction),
        "{:?}",
        near.outputs
    );
    let managed = lot.manage.lot(&lot.position_id).expect("the lot");
    assert!(!managed.memory().contradicted(), "the lot is not frozen");
    let fold = near
        .links
        .iter()
        .find(|link| link.item.id().contains(":LADDER_UNDER_STOP:"))
        .expect("the fold's PM link");
    let said: BTreeMap<String, i128> = numbers(fold);
    assert_eq!(said["discard_leg2"], 9_850);
    assert_eq!(said["discard_leg3"], 9_750);
    assert_eq!(said["stop"], 9_920);
    assert!(said.contains_key("average"), "the average beside the stop");

    // The protection is untouched: a print at the stop exits what is held.
    let exit = lot.mark(9_910, kst(10, 45, 0));
    let sell = buy_or_sell(&exit);
    assert_eq!(sell.intents[0].side(), Side::Sell, "{:?}", exit.outputs);
    assert_eq!(sell.intents[0].qty(), shares(held));
}

// ── a main entry the books refuse (PM 97, 2026-10-11) ───────────────────────

/// The main entry fired from `trigger_draft(at)` on `lot`.
fn main_trigger(lot: &mut Lot, at: i64) -> ManageBatch {
    let trigger = trigger_draft(at);
    lot.fresh(at);
    let mut seq = lot.seq.max(1_000);
    let batch = lot
        .manage
        .on_main_trigger(
            &trigger,
            Some(SessionState::Regular),
            &lot.calendar,
            &lot.gates,
            &mut seq,
            pit(at),
        )
        .expect("on_main_trigger")
        .expect("the candidate has a starter lot");
    lot.seq = seq;
    lot.take(batch)
}

/// The sell plan of `batch`, acknowledged and filled whole at `at_price`,
/// the ledger following it; `None` when `batch` sent none.
fn fill_sell(lot: &mut Lot, batch: &ManageBatch, at_price: i64, at: i64) -> Option<i64> {
    let plan = batch.outputs.iter().find_map(|output| match output {
        ManageOutput::Plan { plan, .. } if plan.intents[0].side() == Side::Sell => {
            Some(plan.as_ref().clone())
        }
        _ => None,
    })?;
    let intent = plan.intents[0].intent_id().as_str().to_owned();
    let sold = plan.intents[0].qty().raw();
    lot.ack(&intent, at);
    lot.fill(&intent, &format!("f-{at}"), sold, at_price, at);
    let held = lot.state().qty().raw();
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(held));
    Some(sold)
}

/// PM 97 (2026-10-11): a main entry the lot's books refuse is held
/// `ADD_REFUSED` — the trigger released, so the candidate may trigger again —
/// never a `LOT_CONTRADICTION` freeze that would hold the protection too. The
/// refusal is the reducer's own: TP1 (break-even 10,000), then TP2 and the
/// chandelier (high − 3 × ATR 400) lift the stop over the planned main's
/// 10,500, where the main can buy no positive risk. A later trigger is held
/// the same way, and a print under the stop still exits.
#[test]
fn a_main_entry_the_books_refuse_is_held_and_released_never_frozen() {
    let mut lot = Lot::starter_filled();
    let mut bars = rising_history();
    starter_past_tp1(&mut lot, &mut bars);
    let tp2 = bar(
        &mut lot,
        &mut bars,
        kst(10, 45, 0),
        [10_400, 11_800, 10_390, 11_750],
        false,
    );
    fill_sell(&mut lot, &tp2, 11_750, kst(10, 45, 5));
    let trail = bar(
        &mut lot,
        &mut bars,
        kst(11, 0, 0),
        [11_750, 11_900, 11_700, 11_850],
        false,
    );
    fill_sell(&mut lot, &trail, 11_850, kst(11, 0, 5));
    let stop = lot.state().stop().expect("a stop").raw();
    assert!(
        stop > 10_500,
        "the trail lifted the stop over the main: {stop} ({:?})",
        lot.outputs
    );
    assert_eq!(lot.rung("main"), RungStatus::Planned);

    // The first trigger records the hold; the retry is held again, the hold
    // already on record (once an episode), the trigger released again.
    for (at, recorded) in [(kst(11, 10, 0), true), (kst(11, 25, 0), false)] {
        let held = main_trigger(&mut lot, at);
        assert!(
            !held
                .outputs
                .iter()
                .any(|output| matches!(output, ManageOutput::Plan { .. })),
            "{:?}",
            held.outputs
        );
        assert_eq!(
            holds(&held).contains(&(Cause::MainEntry, HoldReason::AddRefused)),
            recorded,
            "{:?}",
            held.outputs
        );
        assert!(
            moves(&held).contains(&&CandidateMove::TriggerReleased {
                candidate: candidate(),
                reason: HoldReason::AddRefused.code(),
            }),
            "{:?}",
            held.outputs
        );
        let managed = lot.manage.lot(&lot.position_id).expect("the lot");
        assert!(!managed.memory().contradicted(), "the lot is not frozen");
        assert_eq!(lot.rung("main"), RungStatus::Planned);
    }

    // The protection is untouched.
    let exit = lot.mark(stop - 10, kst(11, 30, 0));
    let sell = buy_or_sell(&exit);
    assert_eq!(sell.intents[0].side(), Side::Sell, "{:?}", exit.outputs);
    assert_eq!(sell.intents[0].qty(), lot.state().qty());
}

// ── a live account's legs (STAGE-BOUNDARIES §9-1, lead 6e 10-14) ──────────────

/// The PM link of `batch`'s add, its numbers.
fn add_read(batch: &ManageBatch) -> BTreeMap<String, i128> {
    numbers(
        batch
            .links
            .iter()
            .find(|link| link.item.kind() == StepKind::EntryPmIntent)
            .expect("the add's PM link"),
    )
}

/// §9-1 (lead 6e 10-14): a live account's legs are held to its declared caps
/// (`live_add_room`). The per-order cap 500,000 clips leg2 at 9,850 to 50 of its 111 shares,
/// recorded on its PM link; leg3 is then held to leg2's 50 though the cap alone would take 51
/// at 9,750 — a deeper leg never buys more than the one a cap clipped (`live_cap_ladder`).
#[test]
fn a_live_accounts_legs_are_held_to_its_declared_caps() {
    let mut lot = Lot::starter_filled();
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .live_caps = Some(LiveCaps {
        per_order: money(500_000),
        daily_left: money(NAV),
    });
    let near = lot.mark(9_948, kst(10, 6, 0));
    let leg2 = buy(&near);
    assert_eq!(leg2.intents[0].qty(), shares(50));
    assert_eq!(leg2.intents[0].limit(), Some(price(9_850)));
    let read = add_read(&near);
    assert_eq!(read["live_cap_clipped_from_qty"], 111);
    assert_eq!(read["live_cap_order"], 1);
    let leg2 = leg2.intents[0].intent_id().as_str().to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    lot.fill(&leg2, "f-leg2", 50, 9_850, kst(10, 20, 0));
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(161));
    let deeper = lot.mark(9_800, kst(10, 30, 0));
    let leg3 = buy(&deeper);
    assert_eq!(leg3.intents[0].qty(), shares(50));
    assert_eq!(leg3.intents[0].limit(), Some(price(9_750)));
    assert_eq!(add_read(&deeper)["live_cap_ladder"], 1);
}

/// §9-1 (lead 6e 10-14): a leg the day's room cannot buy one share of is held `ADD_REFUSED` with
/// the cap's code, and the lot is not touched — the leg stays planned, nothing is sent.
#[test]
fn a_live_leg_the_days_room_cannot_buy_is_held_and_the_lot_untouched() {
    let mut lot = Lot::starter_filled();
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .live_caps = Some(LiveCaps {
        per_order: money(NAV),
        daily_left: money(5_000),
    });
    let near = lot.mark(9_948, kst(10, 6, 0));
    assert!(!plans_any(&near), "{:?}", near.outputs);
    let held: Vec<&str> = near
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                reason: HoldReason::AddRefused,
                detail: Some(detail),
                ..
            } => Some(detail.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        held.iter()
            .any(|detail| detail.starts_with("LIVE_DAILY_NEW_RISK_CAP")),
        "{:?}",
        near.outputs
    );
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
}
