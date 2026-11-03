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
    AccountGates, BrokerPosition, CancelReason, CandidateMove, Cause, CostSource, ENTRY_UNFILLED,
    EntryOpening, ExecutionFact, HoldReason, InstrumentGates, LadderOrigin, ManageBatch,
    ManageGates, ManageOutput, ManageRuntime, Mark, NoteKind, PLAN_UNFUNDED, PlanFunding,
    QuoteState, StarterPlan, StopRaiseOutcome, StopRaiseRequest, VI_RESUME_HOLD_NS, ViState,
    ViUnknown,
};
use stock_host::composition::manage::{CorporateFacts, CorporateWatch, LotActionRequest};
use stock_host::composition::plan::{
    GateInput, InstrumentFacts, LiveCaps, MacroDial, PlanAccount, PlanMarket, PlanPolicy,
    SUPPORTS_NONE_BELOW, SetupCapital, SizingContext, StarterBatch, StarterDraft, StarterInput,
    plan_starters, starter_draft, starter_intent_id, starter_lot_id,
};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::execution::{
    CrashPoint, ExecutionPlan, KillView, ObservationScope, ReconcileObservation, TickCommit,
};
use stock_position::arbitration::{AccountId, AccountSnapshot};
use stock_position::{FillId, OrderId, PositionPhase, Purpose, RungKind, RungStatus, Side};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::event::EventId;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};
use stock_strategy::playbook::profile::{GradeBasis, Graded, StockGrade, StockGradeRecord};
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

/// 1.1.0's own text published again as `1.11.0` declaring `[entry] stock_grades = ["S", "A"]` (as
/// the 10-28 round's versions do): loaded beside 1.1.0, whose lot opened before the stock grade
/// rule — the lots whose B and C ladder adds DESK-1101 P0-4 found.
static DECLARED: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source =
        include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml")
            .replace("\r\n", "\n")
            .replacen("version = \"1.1.0\"", "version = \"1.11.0\"", 1)
            .replacen("[entry]\n", "[entry]\nstock_grades = [\"S\", \"A\"]\n", 1);
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(&source, &ctx)
        .unwrap_or_else(|error| panic!("the declared copy must compile: {} {error}", error.code()));
    let package = load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source");
    assert_eq!(
        package.compiled.frozen.ir.entry.stock_grades,
        Some(vec!["S".to_owned(), "A".to_owned()])
    );
    package
});

fn active() -> ActiveSet {
    ActiveSet {
        revision: 1,
        held: Default::default(),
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
        pre_open_orders: false,
        last_market_event_ns: Some(at - NS),
        quote: Some(book(at)),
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
    /// The instrument's VI verdict, as the answers it is read from
    /// (`entry_gate::vi_source`); `None` = none stated.
    vi: Option<ViState>,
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
                held_sectors: BTreeMap::new(),
                rebuy: BTreeMap::new(),
                cooldown: BTreeMap::new(),
                junk: BTreeMap::new(),
            },
            started: BTreeSet::new(),
            disclosure: None,
            vi: None,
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
        if let Some(vi) = self.vi.and_then(|vi| entry_gate::vi_source(vi, self.at)) {
            raw.vi.insert(INSTRUMENT.to_owned(), vi);
        }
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

    // FIX-1021 §2-4: VI is no entry's gate — a VI in force, or a VI state nobody knows, plans
    // the starter's limit all the same (the exchange runs its own call).
    for vi in [
        ViState::Active,
        ViState::Unknown {
            why: ViUnknown::Stale,
        },
    ] {
        let mut starter = Starter::new();
        starter.vi = Some(vi);
        let _ = starter.granted();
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
    /// The grade fill's record a test stated for an instrument (the runner's `story_source`):
    /// handed with every sync from then on; none = no record.
    grades: BTreeMap<String, StockGradeRecord>,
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
                    ticket: None,
                    stop: None,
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
                    cash_available: Some(money(NAV - 1_110_277)),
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
            grades: BTreeMap::new(),
        };
        lot.take(batch);
        lot
    }

    /// The feature layer's inputs of the gates at `now` (`entry_gate::sync_manage_sources`), with
    /// the grade records the test stated.
    fn sync(&mut self, now: i64) {
        entry_gate::sync_manage_sources(&mut self.gates, MarketId::Kr, now, &self.disclosures);
        for account in self.gates.accounts.values_mut() {
            for (instrument, record) in &self.grades {
                account
                    .sources
                    .set_grade_record(MarketId::Kr, instrument, record.clone());
            }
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
            // Refused before any venue worked it: what was left of the order is cancelled.
            OrderEvent::PreflightDenied { .. } | OrderEvent::Rejected { .. } => {
                order.cancelled = order.qty - order.filled;
                order.state = OrderState::Rejected;
            }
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
        self.sync(now);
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

    /// The market event of the instrument at `at`: the gates of a decision
    /// that reads no price of its own — and the feature layer's inputs of them
    /// at `at` ([`Lot::sync`]).
    fn fresh(&mut self, at: i64) {
        if let Some(account) = self.gates.accounts.get_mut(ACCOUNT)
            && let Some(instrument) = account.instruments.get_mut(INSTRUMENT)
        {
            instrument.market_event_ns = Some(at);
        }
        self.sync(at);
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

/// The first print after the starter filled rests leg2 at 9,850 for 111 shares, sized against
/// what the starter left of 1R — at any distance (ladder l11, 정민님 2026-10-22: the legs are
/// orders placed ahead; 9,950 is over the 1 % band that once held it back).
#[test]
fn a_leg_rests_at_its_price_once_the_starter_filled() {
    let mut lot = Lot::starter_filled();
    let near = lot.mark(9_950, kst(10, 5, 0));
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

// ── DESK-1101 P0-4b: a held lot buys only on an S or A stock ────────────────

/// The grade fill's record of `INSTRUMENT` at `grade`, judging the session before the lot's day
/// (Monday 2026-09-21) — it decides over no story run (`StockGradeRecord::supersedes`): one item
/// of two known.
fn graded(grade: StockGrade) -> StockGradeRecord {
    StockGradeRecord {
        graded: Graded::Grade {
            grade,
            story_ppm: 500_000,
            basis: GradeBasis {
                used: vec!["eg_oi_yoy_pct"],
                missing: vec![("es_surprise_pct", "NOT_SUPPLIED".to_owned())],
                weight_used_ppm: 600_000,
            },
        },
        story_session: NaiveDate::from_ymd_opt(2026, 9, 21),
        as_of_ns: kst(8, 0, 0),
    }
}

/// The starter's filled lot (1.1.0, opened before the stock grade rule) restored with its
/// strategy's [`DECLARED`] version loaded beside it, as the runner loads every version a set
/// holds, and the stock graded `grade` (`None`: no record, no story run — ungraded).
fn pre_rule_lot(grade: Option<StockGrade>) -> Lot {
    let mut lot = Lot::starter_filled();
    let snapshot = lot.manage.snapshot().expect("snapshot");
    lot.manage = ManageRuntime::restore(
        [LazyLock::force(&PACKAGE), LazyLock::force(&DECLARED)],
        snapshot,
    )
    .expect("restore");
    if let Some(grade) = grade {
        lot.grades.insert(INSTRUMENT.to_owned(), graded(grade));
    }
    lot
}

/// Every hold of a batch with its detail.
fn hold_details(batch: &ManageBatch) -> Vec<(Cause, HoldReason, Option<String>)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                cause,
                reason,
                detail,
                ..
            } => Some((*cause, *reason, detail.clone())),
            _ => None,
        })
        .collect()
}

/// The protective exit of a stop breach: a `MARKET` sell of every share the lot holds.
fn assert_protective_exit(batch: &ManageBatch, qty: i64) {
    let plan = buy_or_sell(batch);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit, "{:?}", batch.outputs);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(qty));
}

/// 정민님 2026-11-01 ("아직도 S,A등급만 매수를 하는게 아님"; P0-4: US PNTG B · EXPO C · MMSI B · KR
/// 171090 C bought ladder adds of lots opened before the 10-28 gate): a lot pinned to a version
/// that declares no stock grades takes its strategy's newest loaded declaration (S · A). A B stock's
/// leg holds `NEW_RISK_BLOCKED` at g19c6a, its detail the entry's code with the grade, its basis and
/// the declaring version; the leg stays planned, the lot's stop does not move and a stop breach
/// still sells the whole lot. A C stock and an ungraded one (no record, no story run) hold alike.
#[test]
fn a_pre_rule_lots_leg_on_a_b_stock_holds_and_its_stop_still_sells() {
    let mut lot = pre_rule_lot(Some(StockGrade::C));
    let held = lot.mark(9_900, kst(10, 6, 0));
    let holds = hold_details(&held);
    assert_eq!(holds.len(), 1, "{:?}", held.outputs);
    let (cause, reason, detail) = &holds[0];
    assert_eq!(
        (*cause, *reason),
        (Cause::LadderLeg, HoldReason::NewRiskBlocked)
    );
    assert_eq!(
        detail.as_deref(),
        Some(
            "GATE_STOCK_GRADE_NOT_ADMITTED: KRX:005930 stock grade C (story_ppm 500000, 1/2 items, \
             weight_used_ppm 600000, missing es_surprise_pct:NOT_SUPPLIED) is not an admitted stock \
             grade (S·A·B, S04_SWING_BREAKOUT@1.11.0, rule stock-grade.2026-11-03.1) - no buy of the \
             held lot; its stop and exits stand"
        )
    );
    assert!(!plans_any(&held), "no buy goes out: {:?}", held.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    assert_eq!(lot.state().stop(), Some(price(STOP)));
    // The stop: a protective MARKET sell of the whole lot, the grade unread.
    let exit = lot.mark(9_690, kst(10, 7, 0));
    assert_protective_exit(&exit, 111);

    for (grade, words) in [
        (Some(StockGrade::C), "stock grade C ("),
        (None, "stock ungraded (STORY_NOT_SUPPLIED)"),
    ] {
        let mut lot = pre_rule_lot(grade);
        let held = lot.mark(9_900, kst(10, 6, 0));
        let holds = hold_details(&held);
        assert_eq!(holds.len(), 1, "{grade:?}: {:?}", held.outputs);
        let (cause, reason, detail) = &holds[0];
        assert_eq!(
            (*cause, *reason),
            (Cause::LadderLeg, HoldReason::NewRiskBlocked)
        );
        let detail = detail.as_deref().unwrap_or_default();
        assert!(
            detail.starts_with("GATE_STOCK_GRADE_NOT_ADMITTED: ") && detail.contains(words),
            "{grade:?}: {detail}"
        );
        assert_eq!(lot.rung("leg2"), RungStatus::Planned);
        assert_protective_exit(&lot.mark(9_690, kst(10, 7, 0)), 111);
    }
}

/// An S or A stock's leg rests at its price as before (9,850 for 111, `Purpose::Add`).
#[test]
fn a_pre_rule_lots_leg_on_an_s_or_a_stock_rests_as_before() {
    for grade in [StockGrade::S, StockGrade::A] {
        let mut lot = pre_rule_lot(Some(grade));
        let near = lot.mark(9_950, kst(10, 5, 0));
        assert!(holds(&near).is_empty(), "{grade:?}: {:?}", near.outputs);
        let plan = buy(&near);
        assert_eq!(plan.purpose, Purpose::Add, "{grade:?}");
        assert_eq!(plan.intents[0].side(), Side::Buy);
        assert_eq!(plan.intents[0].qty(), shares(111));
        assert_eq!(plan.intents[0].limit(), Some(price(9_850)));
        assert_eq!(lot.rung("leg2"), RungStatus::Working, "{grade:?}");
    }
}

/// A strategy none of whose loaded versions declares stock grades (1.1.0 alone) keeps today's
/// behaviour: a B stock's leg rests as before.
#[test]
fn a_lot_no_loaded_version_grades_buys_as_before() {
    let mut lot = Lot::starter_filled();
    lot.grades
        .insert(INSTRUMENT.to_owned(), graded(StockGrade::B));
    let near = lot.mark(9_950, kst(10, 5, 0));
    assert!(holds(&near).is_empty(), "{:?}", near.outputs);
    assert_eq!(buy(&near).intents[0].limit(), Some(price(9_850)));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
}

/// A grade that drops mid-session: leg2 rests and fills while the stock is A; the grade fill's
/// next record grades it B — leg3 holds `GATE_STOCK_GRADE_NOT_ADMITTED` at its print, and a stop
/// breach sells all 222 shares.
#[test]
fn a_grade_that_drops_mid_session_holds_the_next_leg_and_never_the_exit() {
    let mut lot = pre_rule_lot(Some(StockGrade::A));
    let leg2 = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg2, kst(10, 6, 1));
    lot.fill(&leg2, "f-leg2", 111, 9_850, kst(10, 20, 0));
    assert_eq!(lot.state().qty(), shares(222));
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(222));

    lot.grades.insert(
        INSTRUMENT.to_owned(),
        StockGradeRecord {
            as_of_ns: kst(10, 25, 0),
            ..graded(StockGrade::C)
        },
    );
    let held = lot.mark(9_800, kst(10, 30, 0));
    let holds = hold_details(&held);
    assert_eq!(holds.len(), 1, "{:?}", held.outputs);
    let (cause, reason, detail) = &holds[0];
    assert_eq!(
        (*cause, *reason),
        (Cause::LadderLeg, HoldReason::NewRiskBlocked)
    );
    assert!(
        detail.as_deref().is_some_and(|detail| detail
            .starts_with("GATE_STOCK_GRADE_NOT_ADMITTED: KRX:005930 stock grade C (")),
        "{detail:?}"
    );
    assert!(!plans_any(&held), "{:?}", held.outputs);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
    assert_protective_exit(&lot.mark(9_690, kst(10, 35, 0)), 222);
}

/// The trigger's main entry is a buy of the held lot too: on a B stock it holds at g19c6a and the
/// trigger is released under the hold's reason, the legs kept; a stop breach still sells.
#[test]
fn a_pre_rule_lots_main_entry_on_a_b_stock_holds() {
    let mut lot = pre_rule_lot(Some(StockGrade::C));
    let at = kst(11, 0, 0);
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
    let batch = lot.take(batch);
    let holds = hold_details(&batch);
    assert_eq!(holds.len(), 1, "{:?}", batch.outputs);
    let (cause, reason, detail) = &holds[0];
    assert_eq!(
        (*cause, *reason),
        (Cause::MainEntry, HoldReason::NewRiskBlocked)
    );
    assert!(
        detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with("GATE_STOCK_GRADE_NOT_ADMITTED: ")),
        "{detail:?}"
    );
    assert!(!plans_any(&batch), "{:?}", batch.outputs);
    assert!(
        batch
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::TriggerReleased {
                candidate: candidate(),
                reason: "NEW_RISK_BLOCKED",
            }))
    );
    assert_eq!(lot.rung("main"), RungStatus::Planned);
    assert_protective_exit(&lot.mark(9_690, kst(11, 5, 0)), 111);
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

/// The main rung's limit — its trigger price, the one price the reducer orders it at.
fn main_limit(lot: &Lot) -> i64 {
    lot.state()
        .ladder()
        .rungs()
        .iter()
        .find(|rung| rung.kind() == RungKind::Main)
        .expect("the main")
        .trigger_price()
        .raw()
}

/// FIX-1025 D7 (§2 D10, 정민님 2026-10-25): a chase entry — the starter lot's main entry, its
/// limit above `E` — is no longer cancelled 10 s after it went out (w3c removed): it works while
/// the price stays at or under its limit, and a print that runs past that limit cancels it
/// `ENTRY_CHASE_EXCEEDED` (ladder w3r) — the run left without it, nothing is chased higher. A
/// partial fill keeps its shares and the remainder is asked; a restart judges the same order
/// (the chase entries ride in the sidecar). The starter, whose limit rests under `E`, is not a
/// chase entry: a print over it cancels nothing.
#[test]
fn a_chase_entry_the_print_runs_past_is_cancelled_and_no_clock_cancels_it() {
    let sent = kst(11, 0, 0);

    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let limit = main_limit(&lot);
    assert!(limit > TRIGGER, "the main chases above E: {limit}");
    let later = clock(&mut lot, sent + 60 * NS);
    assert!(cancels(&later).is_empty(), "{:?}", later.outputs);
    let at_limit = lot.mark(limit, sent + 61 * NS);
    assert!(cancels(&at_limit).is_empty(), "{:?}", at_limit.outputs);
    let past = lot.mark(limit + 10, sent + 62 * NS);
    assert_eq!(
        cancels(&past),
        vec![(main.clone(), CancelReason::EntryChaseExceeded)]
    );
    // Its answer lost: the order waits for reconciliation, nothing is asked again.
    let requested = lot.fact(&main, OrderEvent::CancelRequested, sent + 63 * NS);
    lot.exec(vec![requested]);
    let lost = lot.fact(
        &main,
        OrderEvent::Unknown {
            reason: "no answer".to_owned(),
        },
        sent + 64 * NS,
    );
    lot.exec(vec![lost]);
    let quiet = lot.mark(limit + 20, sent + 65 * NS);
    assert!(cancels(&quiet).is_empty(), "{:?}", quiet.outputs);

    // A partial fill: the lot keeps what filled, the remainder is asked.
    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let limit = main_limit(&lot);
    let before = lot.state().qty().raw();
    lot.fill(&main, "f-main-part", 10, TRIGGER, sent + 3 * NS);
    let past = lot.mark(limit + 10, sent + 5 * NS);
    assert_eq!(
        cancels(&past),
        vec![(main, CancelReason::EntryChaseExceeded)]
    );
    assert_eq!(lot.state().qty(), shares(before + 10));

    // A restart between the send and the print cancels the same.
    let mut lot = Lot::starter_filled();
    let main = rest_main(&mut lot, sent);
    let limit = main_limit(&lot);
    let snapshot = lot.manage.snapshot().expect("snapshot");
    lot.manage = ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
    let past = lot.mark(limit + 10, sent + 5 * NS);
    assert_eq!(
        cancels(&past),
        vec![(main, CancelReason::EntryChaseExceeded)]
    );

    // The starter rests under `E`: not a chase entry, a print over its limit cancels nothing.
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(10, 0, 1));
    let over = lot.mark(10_100, kst(10, 5, 0));
    assert!(cancels(&over).is_empty(), "{:?}", over.outputs);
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

/// FIX-1021 (정민님 2026-10-21): a resting entry stays through a VI call — the
/// lot's own and the main entry; its limit caps the single price, and a
/// withdrawn limit would not rest again until the next session.
#[test]
fn resting_entry_stays_through_vi() {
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
    assert!(cancels(&halted).is_empty(), "{:?}", halted.outputs);

    let mut lot = Lot::starter_filled();
    let _main = rest_main(&mut lot, kst(11, 0, 0));
    set_vi(&mut lot, ViState::Active);
    // Five seconds after the main (a breakout main chases above E) went out.
    let halted = clock(&mut lot, kst(11, 0, 5));
    assert!(cancels(&halted).is_empty(), "{:?}", halted.outputs);
}

/// FIX-1021 A3: an entry placed in the KR pre-open order window (08:30-09:00)
/// rests for the opening auction; the clock does not withdraw it as outside
/// the regular session.
#[test]
fn a_pre_open_entry_rests_for_the_auction() {
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    lot.ack(&starter, kst(8, 31, 0));
    let early = clock(&mut lot, kst(8, 40, 0));
    assert!(cancels(&early).is_empty(), "{:?}", early.outputs);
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

/// 2026-10-28 (the position-management audit's #10, coordinator E — GFL 10-23: a starter sold at
/// +2.56R on its candidate's invalidation, its stop over its average): the starter's stop raised to
/// its average 10,000 (a person's raise) — the scenario invalidated sells nothing, the lot stays
/// open on its own stop and a later print sells nothing either.
#[test]
fn a_starter_whose_stop_is_at_its_average_is_kept_when_its_scenario_is_invalidated() {
    let mut lot = Lot::starter_filled();
    lot.mark(10_200, kst(10, 15, 0));
    lot.stop_raise(10_000, kst(10, 20, 0));
    assert_eq!(lot.state().stop(), Some(price(10_000)));
    let batch = close_invalidated(&mut lot, kst(10, 30, 0));
    assert!(!plans_any(&batch), "{:?}", batch.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(111));
    let later = lot.mark(10_150, kst(10, 31, 0));
    assert!(!plans_any(&later), "{:?}", later.outputs);
    assert_eq!(lot.state().qty(), shares(111));
}

/// FIX-1025 D1 · D2 (TNL 10-23: the starter's invalidation exit refused `QUOTE_STALE` was never
/// sold again): the want outlives a print while the sell works and the sell's refusal; a refusal
/// of preflight's quote check waits for a book newer than it — an older book keeps the wait, a
/// newer one ends it before the timer.
#[test]
fn a_refused_invalidation_exit_is_sold_again_on_the_next_fresh_book() {
    let mut lot = Lot::starter_filled();
    let batch = close_invalidated(&mut lot, kst(10, 30, 0));
    let first = buy_or_sell(&batch).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    assert_eq!(buy_or_sell(&batch).intents[0].side(), Side::Sell);
    let stale = |intent: &str| OrderEvent::PreflightDenied {
        reason: format!(
            r#"{{"reason":"QUOTE_STALE","detail":"quote 48719448900ns old for {intent}, tolerance 30000000000ns"}}"#
        ),
    };
    let book_as_of = |lot: &mut Lot, as_of: i64| {
        let book = PreflightQuote::new(
            price(9_940),
            price(9_950),
            shares(1_000),
            shares(1_000),
            as_of,
            Quality::Healthy,
        )
        .expect("quote");
        lot.gates
            .accounts
            .get_mut(ACCOUNT)
            .expect("account")
            .instruments
            .get_mut(INSTRUMENT)
            .expect("instrument")
            .book = Some(book);
    };

    // A print while the sell works decides nothing — and no longer drops the want.
    let working = lot.mark(9_950, kst(10, 30, 5));
    assert!(!plans_any(&working), "{:?}", working.outputs);

    // Refused: the lot is open again; inside the first wait (1 s) nothing goes …
    let refused = lot.fact(&first, stale(&first), kst(10, 30, 10));
    lot.exec(vec![refused]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    let waiting = lot.mark(9_950, kst(10, 30, 10) + NS / 2);
    assert!(!plans_any(&waiting), "{:?}", waiting.outputs);
    // … past it the wanted exit is sold again on the print (D1).
    let again = lot.mark(9_950, kst(10, 30, 12));
    let second = buy_or_sell(&again).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    assert_eq!(buy_or_sell(&again).intents[0].side(), Side::Sell);
    assert_eq!(buy_or_sell(&again).intents[0].qty(), shares(111));
    assert_ne!(second, first);

    // Refused again (a 2 s wait from 10:30:13): a book older than the refusal keeps the wait …
    let refused = lot.fact(&second, stale(&second), kst(10, 30, 13));
    lot.exec(vec![refused]);
    book_as_of(&mut lot, kst(10, 30, 12) + NS / 2);
    let older = lot.mark(9_950, kst(10, 30, 13) + NS / 2);
    assert!(!plans_any(&older), "{:?}", older.outputs);
    // … a book newer than it ends the wait before the timer (D2).
    book_as_of(&mut lot, kst(10, 30, 13) + NS / 2);
    let fresh = lot.mark(9_950, kst(10, 30, 13) + 6 * NS / 10);
    assert_eq!(buy_or_sell(&fresh).intents[0].side(), Side::Sell);
    assert_eq!(buy_or_sell(&fresh).intents[0].qty(), shares(111));
}

/// FIX-1028: the starter's invalidation exit (`x6c`, then `x6` on each print) held on the quote
/// (`QUOTE_UNUSABLE`) waits at most `EXIT_QUOTE_WAIT_NS` (60 s) that day: at 59 s a print sends
/// nothing, at 60 s the same cause goes as the protective `MARKET` sell of the whole lot, recorded
/// once (`PM_EXIT_QUOTE_FALLBACK`).
#[test]
fn a_starter_invalidation_held_on_the_quote_goes_as_the_protective_sell_after_a_minute() {
    use stock_host::composition::manage::{EXIT_QUOTE_FALLBACK, EXIT_QUOTE_WAIT_NS};
    assert_eq!(EXIT_QUOTE_WAIT_NS, MINUTE);
    let mut lot = Lot::starter_filled();
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .instruments
        .get_mut(INSTRUMENT)
        .expect("instrument")
        .quote = QuoteState::Unusable;
    let held = close_invalidated(&mut lot, kst(10, 30, 0));
    assert!(!plans_any(&held), "{:?}", held.outputs);
    assert!(
        holds(&held).contains(&(Cause::ThesisInvalidated, HoldReason::QuoteUnusable)),
        "{:?}",
        held.outputs
    );
    let waiting = lot.mark(9_950, kst(10, 30, 59));
    assert!(!plans_any(&waiting), "{:?}", waiting.outputs);

    let sent = lot.mark(9_950, kst(10, 31, 0));
    let plan = buy_or_sell(&sent);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].limit(), None);
    assert_eq!(plan.intents[0].qty(), shares(111));
    assert!(
        sent.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Recorded { cause: Cause::ThesisInvalidated, code, .. }
                if code == EXIT_QUOTE_FALLBACK
        )),
        "{:?}",
        sent.outputs
    );
    assert_eq!(lot.state().phase(), PositionPhase::Exiting);
}

/// The scan closed the candidate invalidated at `at` (`ManageRuntime::on_candidate_closed`), the
/// market seen then; the batch taken.
fn close_invalidated(lot: &mut Lot, at: i64) -> ManageBatch {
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
    lot.take(batch)
}

/// FIX-1025 D3: a held lot states no tier; once its exit is wanted — working, and after the
/// sell's refusal while it waits to go again — its claim states `PRIORITY_EXIT_PENDING`, which
/// ranks it first among the held names and has the REST tape take its book every cycle.
#[test]
fn a_lot_that_wants_out_claims_its_book_first() {
    use stock_host::composition::hot_set::demand;
    use stock_stream::hot_demand::{DemandReason, PRIORITY_EXIT_PENDING};

    let scan = stock_host::composition::scan::ScanRuntime::new(
        &active(),
        &stock_strategy::registry::capability::builtin(),
    )
    .expect("scan");
    let tier = |lot: &Lot, at: i64| {
        let (entries, _) = demand(
            &scan,
            &lot.manage,
            &|_| Some(MarketId::Kr),
            at,
            &mut BTreeMap::new(),
        );
        entries
            .iter()
            .filter(|entry| entry.instrument_id == INSTRUMENT)
            .map(|entry| (entry.reason, entry.priority))
            .collect::<Vec<_>>()
    };
    let mut lot = Lot::starter_filled();
    let at = kst(10, 30, 0);
    assert_eq!(tier(&lot, at), [(DemandReason::OpenPosition, None)]);
    let batch = close_invalidated(&mut lot, at);
    let sell = buy_or_sell(&batch).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    assert_eq!(
        tier(&lot, at),
        [(DemandReason::OpenPosition, Some(PRIORITY_EXIT_PENDING))],
        "the sell works"
    );
    let refused = lot.fact(
        &sell,
        OrderEvent::PreflightDenied {
            reason: r#"{"reason":"QUOTE_STALE","detail":"stale"}"#.to_owned(),
        },
        kst(10, 30, 10),
    );
    lot.exec(vec![refused]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(
        tier(&lot, kst(10, 30, 10)),
        [(DemandReason::OpenPosition, Some(PRIORITY_EXIT_PENDING))],
        "refused, the exit still wanted"
    );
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

    // 40 leg shares the lot never saw, beside the starter's 111: the starter's cost in the
    // books plus the leg's broker cost (40 × 9,850), over 151, rounded up (2026-10-23
    // KR-PAPER-1 215200 — refused before, the lot stayed at the starter's shares).
    let starter_cost = stuck.state().cost_basis().raw();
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
    assert!(!stuck.state().has_unknown_buy());
    assert_eq!(stuck.state().qty(), shares(151));
    let cost = starter_cost + 40 * 9_850;
    assert_eq!(stuck.state().avg_price(), price((cost + 150) / 151));
    assert!(holds(&batch).is_empty(), "{:?}", holds(&batch));

    // The leg's next answer restates its 40 priced shares and adds 20 more: the 40 come back
    // out at the cost the last answer recorded, all 60 go in at the order's new average.
    let before = stuck.state().cost_basis().raw();
    let row = stuck.fact(
        &leg,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: working, part filled".to_owned(),
        },
        kst(10, 9, 0),
    );
    stuck.exec(vec![row]);
    let more = stuck.fact(
        &leg,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
            cumulative_filled: shares(60),
            avg_fill_price: Some(price(9_840)),
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        kst(10, 9, 0),
    );
    let batch = stuck.exec(vec![more]);
    assert!(holds(&batch).is_empty(), "{:?}", holds(&batch));
    assert_eq!(stuck.state().qty(), shares(171));
    let cost = before - 40 * 9_850 + 60 * 9_840;
    assert_eq!(stuck.state().avg_price(), price((cost + 170) / 171));
}

/// A lot left stuck on an answer its books could not state (`reconcile_stuck`) takes the order's
/// latest answer again when the runner hands it back after a restart
/// (`ManageRuntime::restate_stuck` — 2026-10-23 KR-PAPER-1 215200, refused by the build before
/// the leg's shares could be priced beside the starter's): the stuck lot names the leg, an answer
/// its books already state changes nothing, and one they now can moves the lot.
#[test]
fn a_stuck_lot_takes_its_legs_latest_answer_again() {
    let mut lot = Lot::starter_filled();
    let leg = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg, kst(10, 6, 1));
    let row = lot.fact(
        &leg,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: working, part filled".to_owned(),
        },
        kst(10, 7, 0),
    );
    lot.exec(vec![row]);
    let answer = |average: Option<i64>| OrderEvent::ReconcileResolved {
        observed: OrderState::Partial,
        order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
        cumulative_filled: shares(2),
        avg_fill_price: average.map(price),
        observed_cancelled: Some(shares(0)),
        counted_fill_ids: None,
    };
    let unpriced = lot.fact(&leg, answer(None), kst(10, 8, 0));
    let batch = lot.exec(vec![unpriced.clone()]);
    // FIX-1025 A10: an answer the books cannot state holds nothing — the leg is read again,
    // and the broker's holding restates the lot at its next guarded answer.
    assert!(holds(&batch).is_empty(), "{:?}", batch.outputs);
    assert_eq!(lot.state().qty(), shares(111));
    assert!(lot.manage.stuck_buy_intents().contains(&leg));

    // The same unpriced answer again: still not stated, nothing moves.
    let mut seq = lot.seq;
    lot.manage
        .restate_stuck(std::slice::from_ref(&unpriced), &mut seq)
        .expect("restate");
    assert_eq!(lot.state().qty(), shares(111));

    // The answer with the leg's average (what a build that prices it reads back).
    let priced = ExecutionFact {
        event: answer(Some(9_850)),
        ..unpriced
    };
    let starter_cost = lot.state().cost_basis().raw();
    lot.manage
        .restate_stuck(std::slice::from_ref(&priced), &mut seq)
        .expect("restate");
    assert_eq!(lot.state().qty(), shares(113));
    assert_eq!(
        lot.state().avg_price(),
        price((starter_cost + 2 * 9_850 + 112) / 113)
    );
    assert!(lot.manage.stuck_buy_intents().is_empty());

    // Stated now: the answer again changes nothing.
    lot.manage
        .restate_stuck(std::slice::from_ref(&priced), &mut seq)
        .expect("restate");
    assert_eq!(lot.state().qty(), shares(113));
}

/// A leg whose first shares came as named fills and the rest only in the broker's
/// daily-order answer (2026-11-03 KR-PAPER-1 008930: 22 named of 161, the 139 others
/// refused — the lot stayed at its 37, the broker's 176 restated down): the named shares
/// are priced from their own fills, the answer moves the lot to the broker's count at the
/// books' other cost plus the order's broker cost.
#[test]
fn a_leg_part_named_part_answered_takes_the_whole_answer() {
    let mut lot = Lot::starter_filled();
    let leg = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg, kst(10, 6, 1));
    let starter_cost = lot.state().cost_basis().raw();
    lot.fill(&leg, "f-leg-1", 10, 9_900, kst(10, 6, 5));
    lot.fill(&leg, "f-leg-2", 12, 9_880, kst(10, 6, 6));
    assert_eq!(lot.state().qty(), shares(133));
    let row = lot.fact(
        &leg,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: working, part filled".to_owned(),
        },
        kst(10, 50, 0),
    );
    lot.exec(vec![row]);
    let answer = lot.fact(
        &leg,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
            cumulative_filled: shares(40),
            avg_fill_price: Some(price(9_885)),
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        kst(10, 50, 1),
    );
    let batch = lot.exec(vec![answer]);
    assert!(holds(&batch).is_empty(), "{:?}", batch.outputs);
    assert!(!lot.state().has_unknown_buy());
    assert_eq!(lot.state().qty(), shares(151));
    let cost = starter_cost + 40 * 9_885;
    assert_eq!(lot.state().avg_price(), price((cost + 150) / 151));
    assert!(lot.manage.stuck_buy_intents().is_empty());
}

/// 정민님 2026-11-03: the broker's holding of the lot's pair as the runner states it for the tick
/// (`ManageRuntime::set_broker_positions`) — `shared` `None`: the lot's alone.
fn broker_holds(lot: &mut Lot, qty: i64, cost: i64, at: i64, shared: Option<&str>) {
    let position = BrokerPosition {
        qty: shares(qty),
        cost: money(cost),
        observed_at_ns: at,
        shared: shared.map(str::to_owned),
    };
    lot.manage
        .set_broker_positions(BTreeMap::from([(lot.position_id.clone(), position)]));
}

/// The leg the starter lot sends at 9,900 (111 at 9,850), acknowledged.
fn leg_working(lot: &mut Lot) -> String {
    let leg = buy(&lot.mark(9_900, kst(10, 6, 0))).intents[0]
        .intent_id()
        .as_str()
        .to_owned();
    lot.ack(&leg, kst(10, 6, 1));
    leg
}

/// The broker's daily-order answer of `leg` (2026-10-30 KR-PAPER-1 008930's shape): the row first
/// — the order's truth unknown — then its resolution, `cumulative` at `average`, none cancelled.
fn leg_answer(
    lot: &mut Lot,
    leg: &str,
    cumulative: i64,
    average: Option<Price>,
    at: i64,
) -> (ExecutionFact, ManageBatch) {
    let row = lot.fact(
        leg,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: the broker's daily-order row \
                     (cumulative, no fill identity): filled"
                .to_owned(),
        },
        at,
    );
    lot.exec(vec![row]);
    let answer = lot.fact(
        leg,
        OrderEvent::ReconcileResolved {
            observed: if cumulative == 111 {
                OrderState::Filled
            } else {
                OrderState::Partial
            },
            order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
            cumulative_filled: shares(cumulative),
            avg_fill_price: average,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        at,
    );
    let batch = lot.exec(vec![answer.clone()]);
    (answer, batch)
}

/// The details of the batch's holds of `reason`.
fn held_for(batch: &ManageBatch, reason: HoldReason) -> Vec<String> {
    hold_details(batch)
        .into_iter()
        .filter(|(_, held, _)| *held == reason)
        .map(|(_, _, detail)| detail.unwrap_or_default())
        .collect()
}

/// `ceil(cost / qty)`: the broker's 매입평균가 on the lot's price scale.
fn broker_avg(cost: i64, qty: i64) -> Price {
    price((cost + qty - 1) / qty)
}

/// 정민님 2026-11-03 ("이거 증권사를 따라가야지 … 다른 종목에도 그럴수 있으니 근본원인 찾아서
/// 해결해"): every shape of answer the leg's fills cannot book — no average, an average on another
/// scale, books restated below the orders' shares, the leg's earlier shares unpriced, shares sold
/// before — is taken at the broker's holding when it is the lot's alone: its 보유수량 and
/// 매입금액 ÷ 보유수량, the leg settled (`FILLED`, its unknown cleared), the cost marked the
/// broker's, escalated once with the lot's note — never left short of the broker.
#[test]
fn an_answer_its_fills_cannot_book_takes_the_brokers_holding_when_it_is_the_lots_alone() {
    type Shape = fn(&mut Lot, &str) -> (i64, i64, Option<Price>);
    let shapes: [(&str, Shape); 5] = [
        ("no average", |_, _| (222, 2_203_500, None)),
        ("an average on another scale", |_, _| {
            (222, 2_203_500, Some(Price::new(985_000, 2).expect("price")))
        }),
        ("books restated below the orders' shares", |lot, _| {
            let mut seq = lot.seq;
            let (_, refused) = lot
                .manage
                .restate_from_broker(
                    &[(lot.position_id.clone(), shares(100), money(1_000_000))],
                    &mut seq,
                    kst(10, 7, 0),
                )
                .expect("restate");
            lot.seq = seq;
            assert!(refused.is_empty(), "{refused:?}");
            assert_eq!(lot.state().qty(), shares(100));
            (211, 2_093_350, Some(price(9_850)))
        }),
        ("the leg's earlier shares unpriced", |lot, leg| {
            // 50 priced by an answer, then the same 50 restated without an average: their cost
            // is no longer recorded, and no named fill holds them.
            let (_, batch) = leg_answer(lot, leg, 50, Some(price(9_850)), kst(10, 7, 0));
            assert!(holds(&batch).is_empty(), "{:?}", batch.outputs);
            assert_eq!(lot.state().qty(), shares(161));
            leg_answer(lot, leg, 50, None, kst(10, 7, 30));
            assert_eq!(lot.state().qty(), shares(161));
            (222, 2_203_500, Some(price(9_850)))
        }),
        ("shares sold before", |lot, _| {
            let exit = lot.mark(9_690, kst(10, 7, 0));
            assert_protective_exit(&exit, 111);
            let sell = buy(&exit).intents[0].intent_id().as_str().to_owned();
            lot.ack(&sell, kst(10, 7, 1));
            lot.fill(&sell, "f-sell-1", 50, 9_690, kst(10, 7, 2));
            assert_eq!(lot.state().qty(), shares(61));
            (172, 1_701_000, Some(price(9_850)))
        }),
    ];
    for (shape, before) in shapes {
        let mut lot = Lot::starter_filled();
        let leg = leg_working(&mut lot);
        let (qty, cost, average) = before(&mut lot, &leg);
        let books_before = lot.state().qty();
        broker_holds(&mut lot, qty, cost, kst(10, 9, 0), None);
        let (_, batch) = leg_answer(&mut lot, &leg, 111, average, kst(10, 9, 1));
        assert_eq!(
            lot.state().qty(),
            shares(qty),
            "{shape}: {:?}",
            batch.outputs
        );
        assert_eq!(lot.state().avg_price(), broker_avg(cost, qty), "{shape}");
        assert_eq!(lot.rung("leg2"), RungStatus::Filled, "{shape}");
        assert!(!lot.state().has_unknown_buy(), "{shape}");
        assert!(lot.manage.stuck_buy_intents().is_empty(), "{shape}");
        let memory = lot.manage.lot(&lot.position_id).expect("the lot").memory();
        assert_eq!(
            memory.cost_source(),
            Some(CostSource::BrokerPositionAvg {
                observed_at_ns: kst(10, 9, 0)
            }),
            "{shape}"
        );
        let notes = held_for(&batch, HoldReason::LotBrokerAdopted);
        assert_eq!(notes.len(), 1, "{shape}: {:?}", batch.outputs);
        let note = &notes[0];
        assert!(
            note.contains(&format!("{}주(평단", books_before.raw()))
                && note.contains(&format!("{qty}주(평단"))
                && note.contains("누적 111주"),
            "{shape}: {note}"
        );
        assert!(
            held_for(&batch, HoldReason::LotBrokerUnadopted).is_empty(),
            "{shape}: {:?}",
            batch.outputs
        );
    }
}

/// 정민님 2026-11-03: a lot that took the broker's holding (222 at its 매입평균가) is protected on
/// those 222 — a print under the stop sells all of them, never the 111 its fills once held.
#[test]
fn an_adopted_lots_stop_sells_the_brokers_shares() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    broker_holds(&mut lot, 222, 2_203_500, kst(10, 9, 0), None);
    leg_answer(&mut lot, &leg, 111, None, kst(10, 9, 1));
    assert_eq!(lot.state().qty(), shares(222));
    // ④¾ restates the ledger to the broker's in the same tick.
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(222));
    assert_eq!(lot.state().stop(), Some(price(STOP)));
    let exit = lot.mark(9_690, kst(10, 20, 0));
    assert_protective_exit(&exit, 222);
}

/// 2026-11-03 KR-PAPER-1 008930, the shape the install finds: a leg 22 of whose shares came as
/// named fills, asked to cancel by a scoped kill (`CANCEL_PENDING`), its answer refused by the
/// build before — the
/// lot stuck at the starter's shares plus those 22. At the next fresh broker answer of the pair
/// the stuck lot's orders are read again (`stuck_buy_intents_on_new_answer`) and the lot takes the
/// broker's holding; the same answer again reads nothing.
#[test]
fn a_lot_stuck_before_the_install_takes_the_brokers_holding_at_its_next_answer() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    lot.fill(&leg, "f-leg-1", 10, 9_850, kst(10, 6, 5));
    lot.fill(&leg, "f-leg-2", 12, 9_850, kst(10, 6, 6));
    assert_eq!(lot.state().qty(), shares(133));
    // 008930's leg was asked to cancel by a scoped kill (`KILL_SCOPE_RESTING_BUY`).
    let scopes = BTreeSet::from([format!("INSTRUMENT:{INSTRUMENT}")]);
    let mut seq = lot.seq;
    let killed = lot
        .manage
        .on_kill_scoped(ACCOUNT, false, &scopes, &mut seq, pit(kst(11, 0, 0)))
        .expect("on_kill_scoped");
    lot.seq = seq;
    lot.take(killed);
    assert_eq!(lot.rung("leg2"), RungStatus::CancelPending);
    // The answer the build before refused (stated here without an average, which this build
    // cannot book from fills either), no broker holding read yet: the lot is stuck at 133.
    let (stuck, batch) = leg_answer(&mut lot, &leg, 111, None, kst(11, 1, 0));
    assert!(holds(&batch).is_empty(), "{:?}", batch.outputs);
    assert_eq!(lot.state().qty(), shares(133));
    assert_eq!(lot.rung("leg2"), RungStatus::CancelPending);
    assert!(lot.manage.stuck_buy_intents().contains(&leg));
    assert!(lot.manage.stuck_buy_intents_on_new_answer().is_empty());

    // The install: the broker's holding is read — 222 shares, 매입금액 2,203,500.
    broker_holds(&mut lot, 222, 2_203_500, kst(11, 5, 0), None);
    let due = lot.manage.stuck_buy_intents_on_new_answer();
    assert!(due.contains(&leg), "{due:?}");
    let mut seq = lot.seq;
    let batch = lot
        .manage
        .restate_stuck(std::slice::from_ref(&stuck), &mut seq)
        .expect("restate");
    lot.seq = seq;
    assert_eq!(lot.state().qty(), shares(222), "{:?}", batch.outputs);
    assert_eq!(lot.state().avg_price(), broker_avg(2_203_500, 222));
    assert_eq!(lot.rung("leg2"), RungStatus::Filled);
    assert!(!lot.state().has_unknown_buy());
    assert!(lot.manage.stuck_buy_intents().is_empty());
    let notes = held_for(&batch, HoldReason::LotBrokerAdopted);
    assert_eq!(notes.len(), 1, "{:?}", batch.outputs);
    assert!(notes[0].contains("133주(평단"), "{}", notes[0]);
    // The same broker answer again: nothing is read again.
    broker_holds(&mut lot, 222, 2_203_500, kst(11, 5, 0), None);
    assert!(lot.manage.stuck_buy_intents_on_new_answer().is_empty());
}

/// Whether the batch sends a sell.
fn sells(batch: &ManageBatch) -> bool {
    batch.outputs.iter().any(|output| {
        matches!(output, ManageOutput::Plan { plan, .. } if plan.intents[0].side() == Side::Sell)
    })
}

/// Safety audit F1: a balance answer that has not caught up — 100 shares while the lot holds
/// 111 — never cuts the lot: it waits, the order is read again, and the next answer stating the
/// broker's 222 is taken.
#[test]
fn a_lagging_smaller_balance_answer_never_cuts_the_lot() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    broker_holds(&mut lot, 100, 1_000_000, kst(10, 9, 0), None);
    let (answer, batch) = leg_answer(&mut lot, &leg, 111, None, kst(10, 9, 1));
    assert_eq!(lot.state().qty(), shares(111), "{:?}", batch.outputs);
    assert_eq!(lot.state().avg_price(), price(10_000));
    assert!(held_for(&batch, HoldReason::LotBrokerAdopted).is_empty());
    assert!(!sells(&batch), "{:?}", batch.outputs);
    assert!(lot.manage.stuck_buy_intents().contains(&leg));

    broker_holds(&mut lot, 222, 2_203_500, kst(10, 9, 30), None);
    assert!(lot.manage.stuck_buy_intents_on_new_answer().contains(&leg));
    let mut seq = lot.seq;
    lot.manage
        .restate_stuck(std::slice::from_ref(&answer), &mut seq)
        .expect("restate");
    lot.seq = seq;
    assert_eq!(lot.state().qty(), shares(222));
}

/// Safety audit F2: an answer whose fill identity contradicts the books (it counts none of the
/// leg's 10 named shares) would leave the lot frozen in recovery — that trial is never taken:
/// the lot keeps its 121 and its phase, nothing is marked outside it as surplus, and the
/// refusal is escalated.
#[test]
fn a_trial_the_reducer_freezes_is_never_taken() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    lot.fill(&leg, "f-leg-1", 10, 9_850, kst(10, 6, 5));
    assert_eq!(lot.state().qty(), shares(121));
    let phase = lot.state().phase();
    broker_holds(&mut lot, 222, 2_203_500, kst(10, 9, 0), None);
    let row = lot.fact(
        &leg,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: filled".to_owned(),
        },
        kst(10, 9, 1),
    );
    lot.exec(vec![row]);
    let answer = lot.fact(
        &leg,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: Some(OrderId::new(format!("sim:{leg}")).expect("order id")),
            cumulative_filled: shares(111),
            avg_fill_price: None,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: Some(Vec::new()),
        },
        kst(10, 9, 1),
    );
    let batch = lot.exec(vec![answer]);
    assert_eq!(lot.state().qty(), shares(121), "{:?}", batch.outputs);
    assert_eq!(lot.state().phase(), phase);
    assert!(held_for(&batch, HoldReason::LotBrokerAdopted).is_empty());
    let said = held_for(&batch, HoldReason::LotBrokerUnadopted);
    assert_eq!(said.len(), 1, "{:?}", batch.outputs);
    assert!(
        said[0].contains("복구 상태") && !said[0].contains("어느 주문의 것도 아님"),
        "{}",
        said[0]
    );
    let memory = lot.manage.lot(&lot.position_id).expect("the lot").memory();
    assert_eq!(memory.cost_source(), None);
}

/// Safety audit F4: an adoption whose 1R rule lifts the stop under the last price (222 at the
/// broker's 10,200: the stop 9,700 → 9,750, the last print 9,900) keeps the raise and says it —
/// in the adoption's record and as the lot's `STOP_RAISE` note.
#[test]
fn an_adoption_that_raises_the_stop_says_so() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    broker_holds(&mut lot, 222, 2_264_400, kst(10, 9, 0), None);
    let (_, batch) = leg_answer(&mut lot, &leg, 111, None, kst(10, 9, 1));
    assert_eq!(lot.state().qty(), shares(222), "{:?}", batch.outputs);
    assert_eq!(lot.state().stop(), Some(price(9_750)));
    let notes = held_for(&batch, HoldReason::LotBrokerAdopted);
    assert_eq!(notes.len(), 1, "{:?}", batch.outputs);
    assert!(
        notes[0].contains("손절 9,700 → 9,750 (1R 규칙)"),
        "{}",
        notes[0]
    );
    let raised: Vec<&str> = batch
        .notes
        .iter()
        .filter(|note| note.kind == NoteKind::StopRaise && note.rule == "LOT_BROKER_ADOPTED")
        .map(|note| note.text.as_str())
        .collect();
    assert_eq!(raised.len(), 1, "{:?}", batch.notes);
    assert!(raised[0].contains("9,700 → 9,750"), "{}", raised[0]);
    assert!(!sells(&batch), "{:?}", batch.outputs);
}

/// Safety audit F5 (the lead's decision): an adoption never sells by itself. 222 at the broker's
/// 10,400 would lift the stop to 9,950 — over the last print 9,900 — so the stop stays 9,700, the
/// 1R grows by the adopted shares' risk, the record says both numbers, nothing is sold, and the
/// stop still protects all 222.
#[test]
fn an_adoption_never_sells_by_itself() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    let risk = lot.state().initial_risk_1r();
    broker_holds(&mut lot, 222, 2_308_800, kst(10, 9, 0), None);
    let (_, batch) = leg_answer(&mut lot, &leg, 111, None, kst(10, 9, 1));
    assert_eq!(lot.state().qty(), shares(222), "{:?}", batch.outputs);
    assert_eq!(lot.state().avg_price(), price(10_400));
    assert_eq!(lot.state().stop(), Some(price(STOP)));
    assert!(lot.state().initial_risk_1r().raw() >= 222 * (10_400 - STOP));
    assert!(lot.state().initial_risk_1r().raw() > risk.raw());
    assert!(!sells(&batch), "{:?}", batch.outputs);
    let notes = held_for(&batch, HoldReason::LotBrokerAdopted);
    assert_eq!(notes.len(), 1, "{:?}", batch.outputs);
    assert!(
        notes[0].contains("손절 9,700 유지")
            && notes[0].contains("9,950")
            && notes[0].contains("1R"),
        "{}",
        notes[0]
    );
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(222));
    let above = lot.mark(9_880, kst(10, 20, 0));
    assert!(!sells(&above), "{:?}", above.outputs);
    assert_protective_exit(&lot.mark(9_690, kst(10, 21, 0)), 222);
}

/// 정민님 2026-11-03: a holding that is not the lot's alone — another lot of the pair, or a
/// person's lines on the lot — is never taken: the lot keeps its own 111, says so once an episode
/// (`LOT_BROKER_UNADOPTED`: the broker's 222, the lot's 111, 111 outside it), and its stop still
/// sells its own shares (no freeze).
#[test]
fn a_shared_holding_keeps_the_lots_shares_and_says_so() {
    let mut lot = Lot::starter_filled();
    let leg = leg_working(&mut lot);
    broker_holds(
        &mut lot,
        222,
        2_203_500,
        kst(10, 9, 0),
        Some("이 계좌에 이 종목의 열린 보유분 2개"),
    );
    let (answer, batch) = leg_answer(&mut lot, &leg, 111, None, kst(10, 9, 1));
    assert_eq!(lot.state().qty(), shares(111));
    assert!(lot.manage.stuck_buy_intents().contains(&leg));
    assert!(
        held_for(&batch, HoldReason::LotBrokerAdopted).is_empty(),
        "{:?}",
        batch.outputs
    );
    let said = held_for(&batch, HoldReason::LotBrokerUnadopted);
    assert_eq!(said.len(), 1, "{:?}", batch.outputs);
    assert!(
        said[0].contains("증권사 보유 222주, 보유분 장부 111주 — 장부 밖 111주")
            && said[0].contains("열린 보유분 2개"),
        "{}",
        said[0]
    );
    let memory = lot.manage.lot(&lot.position_id).expect("the lot").memory();
    assert_eq!(memory.cost_source(), None);
    // Once an episode: the same answer read again says nothing more.
    let mut seq = lot.seq;
    let again = lot
        .manage
        .restate_stuck(std::slice::from_ref(&answer), &mut seq)
        .expect("restate");
    lot.seq = seq;
    assert!(
        held_for(&again, HoldReason::LotBrokerUnadopted).is_empty(),
        "{:?}",
        again.outputs
    );
    assert_eq!(lot.state().qty(), shares(111));
    // Its own shares stay protected.
    assert_protective_exit(&lot.mark(9_690, kst(10, 20, 0)), 111);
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

/// Commits one runner tick of `plans` and `allocations`. No decision tape is kept (runtime
/// generation 29): a plan is admitted by its intent and its idempotency key alone.
fn commit(
    world: &mut world::World,
    plans: Vec<ExecutionPlan>,
    allocations: Vec<stock_host::execution::AllocationCommit>,
    issued_seq: u64,
) -> stock_host::execution::TickReceipt {
    let tick_seq = world
        .runtime()
        .runner_state()
        .expect("the runner state reads")
        .last_tick_seq
        + 1;
    let commit = TickCommit {
        tick_seq,
        issued_seq,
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
        held_sectors: BTreeMap::new(),
        rebuy: BTreeMap::new(),
        cooldown: BTreeMap::new(),
        junk: BTreeMap::new(),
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
                ticket: None,
                stop: None,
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
                frozen_ledger_only: BTreeMap::new(),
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
                        entry_live_x: None,
                        warn_freeze: false,
                        price_band: Err(stock_host::composition::plan::NO_REFERENCE_CLOSE),
                    },
                )]),
                new_risk_block: None,
                add_blocks: BTreeMap::new(),
                junk_blocks: BTreeMap::new(),
                freeze_filings: BTreeMap::new(),
                cash_available: Some(view.cash_available),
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
    let receipt = commit(&mut world, vec![plan.clone()], Vec::new(), cursor);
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

/// The candidate's `ORDER_PENDING → ACTIVE` follows the entry's first share
/// however the broker states it: a named fill notice (the KR paper account's
/// path) or a broker order row restating the cumulative with no fill id,
/// answered by reconciliation (the US paper account's path, 2026-10-21). The
/// row's answer moves the lot and its candidate only with an average to price
/// the shares by — without one the lot stays `UNKNOWN_RECOVERY` with no shares
/// and the candidate `ORDER_PENDING` (US-PAPER-1 TNL/KBR/MPC: the venue read an
/// off-grid average as none; `kis_venue::average_price` now puts it on the grid).
#[test]
fn the_entrys_first_share_moves_the_candidate_by_notice_or_by_row() {
    // KR: the named notice.
    let mut named = Lot::open_setup();
    let entry = named.starter.clone();
    named.ack(&entry, kst(10, 0, 1));
    let filled = named.fill(&entry, "f-entry", 111, 10_000, kst(10, 0, 2));
    assert_eq!(
        moves(&filled),
        [&CandidateMove::Active {
            candidate: candidate()
        }]
    );

    // US: the order row's cumulative, no fill id — Unknown, then the answer.
    let row = |average: Option<i64>| {
        let mut lot = Lot::open_setup();
        let entry = lot.starter.clone();
        lot.ack(&entry, kst(10, 0, 1));
        let held = lot.fact(
            &entry,
            OrderEvent::Unknown {
                reason: "broker daily-order reconciliation: filled".to_owned(),
            },
            kst(10, 0, 5),
        );
        lot.exec(vec![held]);
        let answer = lot.fact(
            &entry,
            OrderEvent::ReconcileResolved {
                observed: OrderState::Filled,
                order_id: Some(OrderId::new(format!("sim:{entry}")).expect("order id")),
                cumulative_filled: shares(111),
                avg_fill_price: average.map(price),
                observed_cancelled: Some(shares(0)),
                counted_fill_ids: None,
            },
            kst(10, 0, 5),
        );
        let batch = lot.exec(vec![answer]);
        (lot, batch)
    };
    let (lot, batch) = row(Some(9_990));
    assert_eq!(
        moves(&batch),
        [&CandidateMove::Active {
            candidate: candidate()
        }]
    );
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(111));
    assert_eq!(lot.state().avg_price(), price(9_990));

    let (lot, batch) = row(None);
    assert!(moves(&batch).is_empty(), "{:?}", batch.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::UnknownRecovery);
    assert_eq!(lot.state().qty(), shares(0));
    assert_eq!(
        holds(&batch),
        vec![(Cause::Reconcile, HoldReason::ReconcileUnrepresentable)]
    );
}

/// The recovery of a lot stuck by an unpriced answer (US-PAPER-1 TNL/KBR/MPC/GFL 2026-10-21):
/// execd restates the sealed order with the broker's average
/// (`HostService::restate_sealed_average` — the same state, cumulative and cancelled, only the
/// average added) and the runner's lot takes it exactly as it would have taken the first
/// answer had it carried one: its shares and cost, `OPEN`, the candidate `ACTIVE` — and from
/// there the stop is managed: a breach sells the whole lot as a protective exit.
#[test]
fn a_sealed_entrys_restated_average_opens_the_lot_and_its_stop_is_managed() {
    let mut lot = Lot::open_setup();
    let entry = lot.starter.clone();
    lot.ack(&entry, kst(10, 0, 1));
    let held = lot.fact(
        &entry,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: filled".to_owned(),
        },
        kst(10, 0, 5),
    );
    lot.exec(vec![held]);
    let answer = |average: Option<i64>| OrderEvent::ReconcileResolved {
        observed: OrderState::Filled,
        order_id: Some(OrderId::new(format!("sim:{entry}")).expect("order id")),
        cumulative_filled: shares(111),
        avg_fill_price: average.map(price),
        observed_cancelled: Some(shares(0)),
        counted_fill_ids: None,
    };
    let unpriced = lot.fact(&entry, answer(None), kst(10, 0, 5));
    let stuck = lot.exec(vec![unpriced]);
    assert!(moves(&stuck).is_empty(), "{:?}", stuck.outputs);
    assert_eq!(lot.state().phase(), PositionPhase::UnknownRecovery);
    assert_eq!(lot.state().qty(), shares(0));

    // The restatement, a session later (execd's sweep at boot).
    let restated = lot.fact(&entry, answer(Some(9_990)), kst(10, 0, 5) + DAY);
    let batch = lot.exec(vec![restated]);
    assert_eq!(
        moves(&batch),
        [&CandidateMove::Active {
            candidate: candidate()
        }]
    );
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(111));
    assert_eq!(lot.state().avg_price(), price(9_990));
    assert_eq!(lot.state().stop(), Some(price(STOP)));

    // A repeat of the answer moves nothing again: one booking, one candidate move.
    let again = lot.fact(&entry, answer(Some(9_990)), kst(10, 0, 6) + DAY);
    let repeat = lot.exec(vec![again]);
    assert!(moves(&repeat).is_empty(), "{:?}", repeat.outputs);
    assert_eq!(lot.state().qty(), shares(111));

    // Managed: the stop's breach is a protective sell of the whole lot.
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(111));
    let exit = lot.mark(9_690, kst(10, 7, 0) + DAY);
    let plan = buy_or_sell(&exit);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(111));
}

/// GFL's state (US-PAPER-1 2026-10-21): a first row priced 6 shares (the lot `OPEN` with 6),
/// the next counted the whole order with no average — the lot stayed at 6 while the account
/// held 111. The restatement with the order's average brings the lot to every share — the 105
/// it had not counted priced at the broker's whole-order average (`reconciled_truth`'s rule) —
/// and the stop's breach sells all 111.
#[test]
fn a_restated_average_brings_a_part_priced_lot_to_every_share_the_order_filled() {
    let mut lot = Lot::open_setup();
    let entry = lot.starter.clone();
    lot.ack(&entry, kst(10, 0, 1));
    let id = Some(OrderId::new(format!("sim:{entry}")).expect("order id"));
    let unknown = |lot: &mut Lot, at| {
        let held = lot.fact(
            &entry,
            OrderEvent::Unknown {
                reason: "broker daily-order reconciliation: filled".to_owned(),
            },
            at,
        );
        lot.exec(vec![held]);
    };
    unknown(&mut lot, kst(10, 0, 5));
    let part = lot.fact(
        &entry,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: id.clone(),
            cumulative_filled: shares(6),
            avg_fill_price: Some(price(9_990)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
        kst(10, 0, 5),
    );
    let first = lot.exec(vec![part]);
    assert_eq!(
        moves(&first),
        [&CandidateMove::Active {
            candidate: candidate()
        }]
    );
    assert_eq!(lot.state().qty(), shares(6));

    unknown(&mut lot, kst(10, 5, 0));
    let whole = |average: Option<i64>| OrderEvent::ReconcileResolved {
        observed: OrderState::Filled,
        order_id: id.clone(),
        cumulative_filled: shares(111),
        avg_fill_price: average.map(price),
        observed_cancelled: Some(shares(0)),
        counted_fill_ids: None,
    };
    let unpriced = lot.fact(&entry, whole(None), kst(10, 5, 0));
    let stuck = lot.exec(vec![unpriced]);
    // FIX-1025 A10: held by nothing — read again (`stuck_buy_intents`), not escalated.
    assert!(holds(&stuck).is_empty(), "{:?}", stuck.outputs);
    assert!(lot.manage.stuck_buy_intents().contains(&entry));
    assert_eq!(
        lot.state().qty(),
        shares(6),
        "the lot stays at what it priced"
    );

    let restated = lot.fact(&entry, whole(Some(9_990)), kst(10, 5, 0) + DAY);
    lot.exec(vec![restated]);
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty(), shares(111));
    assert_eq!(lot.state().avg_price(), price(9_990));

    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(111));
    let exit = lot.mark(9_690, kst(10, 7, 0) + DAY);
    let plan = buy_or_sell(&exit);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(111));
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

    // The first print after the entry filled rests leg2 at 9,850 for its 111 shares, sized
    // against what the entry left of the plan's 1R (ladder l11: no arming band).
    let near = lot.mark(9_950, kst(10, 5, 0));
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
/// with it. Before the raise leg2 rests over the stop (ladder l11) and leg3 waits; a person's
/// `STOP_RAISE` (raise-only, no gate — K3 retired the grid's TP1 that once raised it) lifts the
/// stop to break-even over both; the next print withdraws the resting leg2 (l8c,
/// `LADDER_LEG_WITHDRAWN_BELOW_STOP`) and folds leg3, the lot stays free, and a print at the stop
/// still exits.
#[test]
fn a_leg_the_stop_rose_over_is_folded_and_the_lot_still_protects() {
    // The starter fills at 9,920: R = 220, break-even 9,920.
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&starter, at);
    lot.fill(&starter, "f-starter", 111, 9_920, at);
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.ledger_qty.insert(lot.lot_id.clone(), shares(111));

    // Before the raise: the first print rests leg2 above the stop (ladder l11); leg3 waits.
    assert_eq!(lot.state().stop(), Some(price(STOP)));
    let first = lot.mark(9_960, kst(10, 5, 0));
    let leg2 = buy(&first).intents[0].intent_id().as_str().to_owned();
    assert_eq!(buy(&first).intents[0].limit(), Some(price(9_850)));
    lot.ack(&leg2, kst(10, 5, 1));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);

    // The raise: a person's STOP_RAISE to break-even, under the last print 9,960.
    let raised = lot.stop_raise(9_920, kst(10, 30, 0));
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );
    let held = 111;
    assert_eq!(lot.state().stop(), Some(price(9_920)), "break-even");
    assert_eq!(
        lot.rung("leg2"),
        RungStatus::Working,
        "the raise itself cancels nothing"
    );

    // The next print, 9,930, over the stop: both legs sit under it — leg2, resting, is withdrawn
    // (l8c), leg3 folded, never sent; the lot not frozen.
    let near = lot.mark(9_930, kst(10, 40, 0));
    assert!(
        !near
            .outputs
            .iter()
            .any(|output| matches!(output, ManageOutput::Plan { .. })),
        "{:?}",
        near.outputs
    );
    assert!(
        near.outputs.contains(&ManageOutput::Cancel {
            position_id: lot.position_id.clone(),
            intent_id: leg2.clone(),
            reason: CancelReason::LegWithdrawnBelowStop,
        }),
        "{:?}",
        near.outputs
    );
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

/// PM 97 (2026-10-11): a main entry the lot's books refuse is held
/// `ADD_REFUSED` — the trigger released, so the candidate may trigger again —
/// never a `LOT_CONTRADICTION` freeze that would hold the protection too. The
/// refusal is the reducer's own: the stop in force is over the planned main's
/// 10,500, where the main can buy no positive risk — a person's `STOP_RAISE`
/// to 10,550 under a 10,700 print lifts it there (K3 retired the TP1, TP2 and
/// chandelier that once did). A later trigger is held the same way, and a
/// print under the stop still exits.
#[test]
fn a_main_entry_the_books_refuse_is_held_and_released_never_frozen() {
    let mut lot = Lot::starter_filled();
    lot.mark(10_700, kst(10, 30, 0));
    let raised = lot.stop_raise(10_550, kst(10, 30, 1));
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );
    let stop = lot.state().stop().expect("a stop").raw();
    assert_eq!(stop, 10_550, "the stop over the main");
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

// ── the plan reservation (정민님 2026-10-22 "진입할 때 추가매수 물량까지 계산") ─────────

/// The starter lot's planned main entry and legs (the conditional claim, 3,047,100).
const PLAN_CLAIM: i64 = 3_047_100;

/// States `cash` as the account's free cash before the reservation, the way the runner does
/// (`plan_reserve`): management learns the funding, the gates read the cash it leaves.
fn reserve(lot: &mut Lot, cash: i64) -> PlanFunding {
    let funding = lot.manage.plan_funding(ACCOUNT, cash);
    lot.manage
        .set_plan_funding(BTreeMap::from([(ACCOUNT.to_owned(), funding.clone())]));
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .cash_available = Some(money(cash - funding.reserved));
    funding
}

/// A lot's planned main entry and legs are its reservation while the account's cash holds them
/// — moved out of the cash new entries see — and unfunded (holding nothing) past it; another
/// account's cash (a US account beside this KR one) neither holds nor is held by it.
#[test]
fn a_lots_plan_is_reserved_while_the_cash_holds_it_and_unfunded_past_it() {
    let lot = Lot::open();
    assert_eq!(
        lot.state().conditional_claim().expect("claim"),
        money(PLAN_CLAIM)
    );
    let funded = lot.manage.plan_funding(ACCOUNT, PLAN_CLAIM + 5);
    assert_eq!(funded.reserved, PLAN_CLAIM);
    assert_eq!(funded.unfunded, 0);
    assert_eq!(
        funded.available(),
        5,
        "new entries see what the plan leaves"
    );
    assert_eq!(funded.lots.len(), 1);
    assert!(funded.lots[0].funded && funded.lots[0].why.is_none());
    assert_eq!(funded.lots[0].claim, PLAN_CLAIM);

    let short = lot.manage.plan_funding(ACCOUNT, PLAN_CLAIM - 1);
    assert_eq!(
        short.reserved, 0,
        "never a negative cash: the plan is unfunded"
    );
    assert_eq!(short.unfunded, PLAN_CLAIM);
    assert_eq!(short.available(), PLAN_CLAIM - 1);
    assert_eq!(short.lots[0].why, Some(PLAN_UNFUNDED));
    assert!(!short.lots[0].funded);

    let other = lot.manage.plan_funding("US-PAPER-1", 100_000_000);
    assert!(other.lots.is_empty());
    assert_eq!(other.reserved, 0);
    assert_eq!(other.available(), 100_000_000);
}

/// The reservation is derived from the lots' durable plans: a restarted runtime reads the same.
#[test]
fn the_reservation_survives_a_restart() {
    let lot = Lot::starter_filled();
    for cash in [PLAN_CLAIM, PLAN_CLAIM - 1] {
        let before = lot.manage.plan_funding(ACCOUNT, cash);
        let snapshot = lot.manage.snapshot().expect("snapshot");
        let restored =
            ManageRuntime::restore([LazyLock::force(&PACKAGE)], snapshot).expect("restore");
        assert_eq!(restored.plan_funding(ACCOUNT, cash), before);
    }
}

/// FIX-1025 C5 follow-up (lead 2026-10-25 — 정민님: legs sit at real supports and stand for the
/// scenario's life): the reservation funds the older lot's planned legs before a new lot's. A new
/// entry whose plan the cash cannot hold beside them takes what is left and is the one unfunded;
/// newest first it would have starved the older lot's legs.
#[test]
fn a_new_lot_never_unfunds_an_older_lots_legs() {
    let mut lot = Lot::starter_filled();
    // A second entry of the setup, decided at 10:30 and not yet filled: the new lot.
    let mut second = Starter::new();
    second.at = kst(10, 30, 0);
    second.market.instruments = BTreeMap::from([(INSTRUMENT.to_owned(), facts(second.at))]);
    let (plan, draft, starter_plan) = second.granted();
    let opened = lot
        .manage
        .open_entry(
            &EntryOpening {
                plan: &plan,
                draft: &draft,
                atr: Some(Fixed::new(400, 0).expect("atr")),
                starter: Some(&starter_plan),
                playbook: None,
                take_profit: None,
                ticket: None,
                stop: None,
            },
            &lot.calendar,
            &mut lot.seq,
            pit(second.at),
        )
        .expect("the new lot opens");
    lot.take(opened);
    let new_lot = format!("{ACCOUNT}:{}", starter_lot_id(&candidate(), second.at));

    let plenty = lot.manage.plan_funding(ACCOUNT, 1_000_000_000);
    let order: Vec<&str> = plenty
        .lots
        .iter()
        .map(|line| line.position_id.as_str())
        .collect();
    assert_eq!(
        order,
        [lot.position_id.as_str(), new_lot.as_str()],
        "oldest first: the filled lot, then the new one"
    );
    let (older, newer) = (plenty.lots[0].claim, plenty.lots[1].claim);
    assert!(older > 0 && newer > 0, "{plenty:?}");

    // The cash holds one plan, not both: the older lot keeps its legs.
    let short = lot.manage.plan_funding(ACCOUNT, older + newer - 1);
    assert_eq!(short.lots[0].position_id, lot.position_id);
    assert!(short.lots[0].funded, "{short:?}");
    assert_eq!(short.lots[0].why, None);
    assert_eq!(short.lots[1].position_id, new_lot);
    assert!(!short.lots[1].funded);
    assert_eq!(short.lots[1].why, Some(PLAN_UNFUNDED));
    assert_eq!(short.reserved, older);
    assert_eq!(short.unfunded, newer);
    assert_eq!(
        short.available(),
        newer - 1,
        "the new lot takes what is left"
    );
}

/// An unfunded lot's leg is held `CASH_SHORT` (`LOT_PLAN_UNFUNDED`) however much free cash the
/// account shows — nothing sold to fund it — and its protective exit still goes; a funded lot's
/// leg rests on its own claim with no other free cash than its fee.
#[test]
fn an_unfunded_lots_leg_is_held_and_a_funded_one_rests_on_its_own_claim() {
    let mut lot = Lot::starter_filled();
    reserve(&mut lot, PLAN_CLAIM - 1);
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .cash_available = Some(money(50_000_000));
    let held = lot.mark(9_948, kst(10, 6, 0));
    assert!(
        holds(&held).contains(&(Cause::LadderLeg, HoldReason::CashShort)),
        "{:?}",
        held.outputs
    );
    assert!(!plans_any(&held), "{:?}", held.outputs);
    assert_eq!(lot.rung("leg2"), RungStatus::Planned);
    let exit = lot.mark(9_690, kst(10, 7, 0));
    let plan = buy_or_sell(&exit);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents[0].side(), Side::Sell);
    assert_eq!(plan.intents[0].qty(), shares(111));

    // Funded: the whole plan is out of the free cash, which keeps only the leg's fee (275).
    let mut lot = Lot::starter_filled();
    let funding = reserve(&mut lot, PLAN_CLAIM + 275);
    assert_eq!(funding.reserved, PLAN_CLAIM);
    let near = lot.mark(9_948, kst(10, 6, 0));
    let plan = buy(&near);
    assert_eq!(plan.intents[0].qty(), shares(111));
    assert_eq!(plan.intents[0].limit(), Some(price(9_850)));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);

    // Funded, but the fee is not there: the claim pays the shares, never more — FIX-1025 C5 (D6,
    // 정민님 O3 "돈이 모자라면 살 수 있는 만큼"): the leg goes for the whole shares its claim of
    // 111 × 9,850 = 1,093,350 pays with their fee — 110 (1,083,500 + fee ⌈162.525⌉ + 109 = 1,083,772;
    // 111 would need 1,093,350 + 275) — noted `ladder_leg_cash_short`, as a ladder profile's did.
    let mut lot = Lot::starter_filled();
    reserve(&mut lot, PLAN_CLAIM);
    let short = lot.mark(9_948, kst(10, 6, 0));
    let plan = buy(&short);
    assert_eq!(plan.intents[0].qty(), shares(110));
    assert_eq!(plan.intents[0].limit(), Some(price(9_850)));
    let read = add_read(&short);
    assert_eq!(read["ladder_leg_cash_short"], 1);
    assert_eq!(read["ladder_leg_planned_qty"], 111);
}

/// 2026-10-29 (정민님 "3차진입까지", the lead's 05:2x order — FIX-1025 C4's one-ATR reach of 10-25
/// gone): a leg rests and holds its cash however far under the print. The setup lot (no main
/// entry): legs 9,850 × 111 and 9,750 × 111, the print 10,300 — more than one entry ATR (400)
/// over both.
///
/// ```text
/// before the print   reserved 111 × 9,850 + 111 × 9,750 = 2,175,600 (every planned leg)
/// print 10,300       l11 rests leg2 (LIMIT 9,850 × 111); leg3 planned, its claim held
/// print 10,310       l11 rests leg3 (LIMIT 9,750 × 111)
/// ```
#[test]
fn a_leg_far_under_the_print_rests_and_holds_its_cash() {
    let mut lot = Lot::open_setup();
    let starter = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&starter, at);
    lot.fill(&starter, "f-starter", 111, 10_000, at);
    lot.gates
        .accounts
        .get_mut(ACCOUNT)
        .expect("account")
        .ledger_qty
        .insert(lot.lot_id.clone(), shares(111));
    let cash = 50_000_000;

    let funding = reserve(&mut lot, cash);
    assert_eq!(
        funding.reserved,
        111 * 9_850 + 111 * 9_750,
        "every planned leg"
    );
    assert!(funding.lots[0].funded);
    assert_eq!(funding.lots[0].why, None);

    let far = lot.mark(10_300, kst(10, 5, 0));
    let plan = buy(&far);
    assert_eq!(plan.intents[0].qty(), shares(111));
    assert_eq!(plan.intents[0].limit(), Some(price(9_850)));
    assert_eq!(lot.rung("leg2"), RungStatus::Working);
    assert_eq!(lot.rung("leg3"), RungStatus::Planned);
    let funding = lot.manage.plan_funding(ACCOUNT, cash);
    assert_eq!(
        funding.reserved,
        111 * 9_750,
        "leg2 is an order now (its cash the broker's), leg3 still held"
    );

    let next = lot.mark(10_310, kst(10, 6, 0));
    let plan = buy(&next);
    assert_eq!(plan.intents[0].limit(), Some(price(9_750)));
    assert_eq!(lot.rung("leg3"), RungStatus::Working);
}

/// Released: a leg the stop rose over is folded and its claim leaves the reservation; the
/// scenario's end discards every planned rung — nothing reserved; the trigger's main entry
/// withdraws the legs — nothing reserved once it is sent.
#[test]
fn the_reservation_is_released_by_a_stop_raise_the_scenarios_end_and_the_main_entry() {
    // The stop rises over both legs: only the main entry's claim is left.
    let mut lot = Lot::open();
    let starter = lot.starter.clone();
    let at = kst(10, 0, 1);
    lot.ack(&starter, at);
    lot.fill(&starter, "f-starter", 111, 9_920, at);
    let account = lot.gates.accounts.get_mut(ACCOUNT).expect("account");
    account.ledger_qty.insert(lot.lot_id.clone(), shares(111));
    reserve(&mut lot, 10_000_000);
    let legs: i64 = lot
        .state()
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Ladder)
        .map(|rung| rung.planned_qty().raw() * rung.trigger_price().raw())
        .sum();
    assert!(legs > 0);
    lot.stop_raise(9_920, kst(10, 30, 0));
    lot.mark(9_930, kst(10, 40, 0));
    assert_eq!(lot.rung("leg2"), RungStatus::Discarded);
    assert_eq!(lot.rung("leg3"), RungStatus::Discarded);
    let after = lot.manage.plan_funding(ACCOUNT, 10_000_000);
    assert_eq!(after.reserved, PLAN_CLAIM - legs);

    // The scenario ends: every planned rung discarded, the lot leaving — nothing held.
    let mut lot = Lot::starter_filled();
    let at = kst(10, 30, 0);
    lot.fresh(at);
    let mut seq = lot.seq;
    lot.manage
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
    let after = lot.manage.plan_funding(ACCOUNT, 10_000_000);
    assert!(after.lots.is_empty(), "{after:?}");
    assert_eq!(after.reserved, 0);

    // The main entry: sent, and the legs withdrawn — nothing planned is left to hold.
    let mut lot = Lot::starter_filled();
    reserve(&mut lot, 10_000_000);
    let batch = main_trigger(&mut lot, kst(11, 0, 0));
    assert!(plans_any(&batch), "{:?}", batch.outputs);
    let after = lot.manage.plan_funding(ACCOUNT, 10_000_000);
    assert!(after.lots.is_empty(), "{after:?}");
}
