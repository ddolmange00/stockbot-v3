//! Planner goldens (Shadow runner S-6): capital planning and arbitration of
//! the scan's triggers (`stock_host::composition::plan`).
//!
//! Every gate is pinned at its success boundary and at the very next failure
//! boundary; the sizing numbers are computed by hand in the comments; the
//! batch is checked for permutation invariance, restart parity, the tape it
//! extends, and — through the public `HostService` of `support/world.rs` — for
//! what the tick contract promises about it: every plan is admitted, and the
//! writer is not fenced (`WAVE2_CONTRACT` §3).

#[path = "support/entry_gate.rs"]
mod entry_gate;
#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use chrono::{FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{SessionState, local_minute, market_tz, session_state_at};
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_data::regime::TrendState;
use stock_data::screen::setups::Timing;
use stock_domain::candidate::{CandidateId, CandidateState};
use stock_domain::capital::CapitalPolicy;
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::{AccountKey, FeeSchedule, PreflightQuote, TimeInForce};
use stock_host::composition::disclosure::DisclosureGate;
use stock_host::composition::manage::LadderOrigin;
use stock_host::composition::plan::{
    BasisEvidence, BasisNotReady, BasisSector, CAPITAL_BASE_AT_COST, CandidateDirective,
    CooldownGate, DesignationGate, EntryGrades, GateInput, InstrumentFacts, JunkHold, LiveCaps,
    MAX_STOP_WIDTH_BP, MacroDial, MarkedHolding, PlanAccount, PlanBatch, PlanError, PlanInput,
    PlanMarket, PlanPolicy, RankEntry, RankHold, RankInput, RankTable, RebuyGate,
    SETUP_TYPE_RISK_TIERS_V1, SetupCapital, SizingContext, SkippedDraft, StarterBatch,
    StarterDraft, StarterInput, Statistic, UNCLASSIFIED_SECTOR, Zone, entry_intent_id,
    entry_lot_id, hold_request_on, plan, plan_together, rank_of, standing_order, starter_draft,
    starter_intent_id, takes_starter,
};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::composition::setup_priority::{PriorityRow, PriorityStatus, SetupPriorityTable};
use stock_host::composition::vi::{ViState, ViUnknown};
use stock_host::execution::{
    CapitalView, CrashPoint, KillView, ObservationScope, ReconcileObservation, TickCommit,
};
use stock_position::arbitration::{AccountId, AccountSnapshot, PositionExposure, SectorId};
use stock_position::{Purpose, RungKind, Side};
use stock_runtime::event::EventId;
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord};
use stock_runtime::tape::{DecisionStep, DecisionTape, StepItem, StepKind, TapeLink};
use stock_strategy::accumulate::Grade;
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DecisionMark, OrderMark};
use stock_strategy::playbook::Playbook;
use stock_strategy::registry::policy::X_MODEL_TRANCHE_V2;
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::swing_ladder::StarterGrade;
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};

// ── the packages ────────────────────────────────────────────────────────────

const S04: &str = "S04_SWING_BREAKOUT";
const ACC: &str = "ACC_HIDDEN_GEM";
/// A setup package (STR-31 WP-F): the pullback pairs C2 x2, C3, C4, D1, D2 on T4 and
/// C5 on T5, `D1_SETUPS_PULLBACK_V1`.
const S03S: &str = "S03S_SWING_PULLBACK_BUY";
const VERSION: &str = "1.0.0";
/// S03S as the step o set deploys it (STR-31 v1.15).
const S03S_VERSION: &str = "1.1.0";
/// The intraday momentum package (STR-32 PB-MOM): no setup pair, rule `IntradayMomentumV1`.
const S11: &str = "S11_INTRADAY_MOMENTUM";

/// Compiles, lowers and re-verifies a declared-only fixture the way
/// activation does.
fn verified(source: &str) -> VerifiedPackage {
    let source = source.replace("\r\n", "\n");
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(&source, &ctx)
        .unwrap_or_else(|error| panic!("fixture must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

/// S04: `RISK_BASED` / `NAV_RISK_0P5PCT_V1`, a price stop, `DAYS`.
static S04_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
});

/// ACC: `TARGET_WEIGHT`, no price stop, `MONTHS` (`STRATEGY.md` §7-2).
static ACC_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(include_str!(
        "../../stock-strategy/tests/fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    ))
});

/// S03S as the repository ships it (`strategies/packages`, WP-F).
static S11_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(include_str!(
        "../../../strategies/packages/S11_INTRADAY_MOMENTUM/1.0.0/strategy.toml"
    ))
});

static S03S_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(include_str!(
        "../../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.1.0/strategy.toml"
    ))
});

/// The fixture `strategy` names.
fn package(strategy: &str) -> &'static VerifiedPackage {
    match strategy {
        S04 => LazyLock::force(&S04_PACKAGE),
        ACC => LazyLock::force(&ACC_PACKAGE),
        S03S => LazyLock::force(&S03S_PACKAGE),
        S11 => LazyLock::force(&S11_PACKAGE),
        other => panic!("no fixture for {other}"),
    }
}

fn package_hash() -> String {
    S04_PACKAGE.compiled.package_hash.clone()
}

/// `strategy`'s active member, its `capital_policy` replaced by `policy`.
fn member(strategy: &str, policy: Option<CapitalPolicy>) -> ActiveMember {
    let verified = package(strategy);
    let mut member = ActiveMember {
        package_id: verified.compiled.package_hash.clone(),
        runtime_state: RuntimeState::Active,
        verified: verified.clone(),
    };
    if let Some(policy) = policy {
        member.verified.compiled.frozen.ir.capital_policy = policy;
    }
    member
}

// ── time ────────────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const DAY: i64 = 24 * 60 * MINUTE;

/// 2026-09-22 (a Tuesday) at `h:m:s` KST, in ns.
fn kst(h: u32, m: u32, s: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST offset")
        .with_ymd_and_hms(2026, 9, 22, h, m, s)
        .single()
        .expect("a KST instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

/// The default decision instant: 10:00:00 KST, inside the regular session.
fn at_default() -> i64 {
    kst(10, 0, 0)
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit")
}

// ── drafts ──────────────────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

fn key(seq: u64, class: u8, id: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: class,
        source_seq: 7,
        stable_id: id.to_string(),
    }
}

/// A scenario's geometry.
#[derive(Clone, Copy)]
struct Geometry {
    entry: i64,
    stop: Option<i64>,
    target: Option<i64>,
}

/// Entry 10 000, stop 9 500, target 12 000.
const BASE_GEOMETRY: Geometry = Geometry {
    entry: 10_000,
    stop: Some(9_500),
    target: Some(12_000),
};

/// ACC's geometry: an entry, no price stop, no target.
const STOPLESS: Geometry = Geometry {
    entry: 10_000,
    stop: None,
    target: None,
};

/// The scan's trigger of `candidate` at `at` — the draft, its registry record
/// and nothing else — under the fixture its strategy names. Its three links
/// take `seq + 1 ..= seq + 3`.
///
/// The record is at revision 6, which counts every move a record of any entry
/// state shows (observation, scenario, the four entry moves up to `ACTIVE`),
/// so a test may move its entry state and still restore it.
fn trigger(
    candidate: &CandidateId,
    geometry: Geometry,
    at: i64,
    seq: u64,
) -> (EntryIntentDraft, CandidateRecordWire) {
    trigger_floored(candidate, geometry, None, at, seq)
}

/// [`trigger`] whose scenario states its structural level `X` at `floor`
/// (the setup factory's: a setup ladder is planned between `E` and `X`).
fn trigger_floored(
    candidate: &CandidateId,
    geometry: Geometry,
    floor: Option<i64>,
    at: i64,
    seq: u64,
) -> (EntryIntentDraft, CandidateRecordWire) {
    trigger_with(candidate, geometry, floor, None, at, seq)
}

/// [`trigger_floored`] whose scenario may be a support scenario (TRADING-PIPELINE §7-3).
fn trigger_with(
    candidate: &CandidateId,
    geometry: Geometry,
    floor: Option<i64>,
    support: Option<stock_domain::scenario::SupportRevision>,
    at: i64,
    seq: u64,
) -> (EntryIntentDraft, CandidateRecordWire) {
    let strategy = candidate.strategy_id();
    let version = candidate.strategy_version();
    let scenario_id = format!(
        "SCN-{}-{}",
        candidate.instrument_id(),
        candidate.structural_scope()
    );
    let coordinates = ScenarioCoordinates::new(
        price(geometry.entry),
        geometry.stop.map(price),
        geometry.target.map(price),
        "await_break_accept".to_string(),
        at + 5 * DAY,
    )
    .expect("coordinates");
    let coordinates = match floor {
        Some(floor) => coordinates.with_structure_floor(price(floor)).expect("X"),
        None => coordinates,
    };
    let coordinates = match support {
        Some(support) => coordinates
            .with_support(support)
            .expect("a support scenario"),
        None => coordinates,
    };
    let scenario = ScenarioEnvelope::new(
        scenario_id.clone(),
        1,
        candidate.clone(),
        candidate.horizon(),
        String::new(),
        Vec::new(),
        coordinates,
        vec![Invalidation {
            kind: InvalidationKind::Thesis,
            spec: "rvol_collapse".to_string(),
        }],
        version.to_string(),
        Vec::new(),
    )
    .expect("scenario");
    let entry_id = format!("entry:{candidate}@{at}");
    let pin = PositionPin::new(
        strategy.to_string(),
        package(strategy).compiled.package_hash.clone(),
        version.to_string(),
        scenario_id.clone(),
        1,
        version.to_string(),
        entry_id.clone(),
        strategy.to_string(),
    )
    .expect("pin");
    let fingerprint = "a".repeat(64);
    let item = |kind: StepKind, id: String, seq: u64, class: u8| {
        StepItem::new(
            kind,
            id.clone(),
            fingerprint.clone(),
            key(seq, class, &id),
            Vec::new(),
        )
        .expect("item")
    };
    let cand = item(
        StepKind::CandidateTransition,
        format!("{candidate}@{at}"),
        seq + 1,
        4,
    );
    let scn = item(
        StepKind::ScenarioRevision,
        format!("{scenario_id}@1@{at}"),
        seq + 2,
        2,
    );
    let entry = item(StepKind::EntryPmIntent, entry_id, seq + 3, 2);
    let fact = EventId::new(format!(
        "fact:kr-m15:{}:{at}:0:ab",
        candidate.instrument_id()
    ))
    .expect("fact id");
    let decision = DecisionStep::new(
        vec![fact.clone()],
        vec![cand.clone(), scn.clone(), entry.clone()],
    )
    .expect("the scan's prefix");
    let root = TapeLink::new(None, vec![fact], cand);
    let middle = TapeLink::new(Some(root.link_id.clone()), Vec::new(), scn);
    let leaf = TapeLink::new(Some(middle.link_id.clone()), Vec::new(), entry);
    let record = CandidateRecordWire {
        id: candidate.clone(),
        state: CandidateState::ScenarioReady,
        discovery_axis: DiscoveryAxis::Structural,
        created: pit(at - DAY),
        revision: 6,
        observing_at_ns: Some(at - DAY),
        scenario: Some(scenario.clone()),
        ready_at_ns: Some(at - DAY),
        entry: Some(EntryState::Triggered),
        last_step_at_ns: Some(at),
        decision: Some(DecisionMark {
            at_ns: at,
            read: "b".repeat(64),
        }),
        last_why_not: None,
        order: None,
        terminal: None,
    };
    let draft = EntryIntentDraft {
        candidate_id: candidate.clone(),
        scenario,
        pin,
        decision,
        links: vec![root, middle, leaf],
        notes: Vec::new(),
    };
    (draft, record)
}

/// An S04 candidate (`DAYS`).
fn candidate(instrument: &str, scope: &str) -> CandidateId {
    CandidateId::new(instrument, S04, VERSION, scope, Horizon::Days, 1).expect("candidate id")
}

/// An ACC candidate (`MONTHS`).
fn acc_candidate(instrument: &str) -> CandidateId {
    CandidateId::new(instrument, ACC, VERSION, "BASE", Horizon::Months, 1).expect("candidate id")
}

// ── account, market, policy ─────────────────────────────────────────────────

const ACCOUNT: &str = "KR-ACCT-1";
const REVISION: u64 = 7;

/// The quote tolerance of the tests' venue preflight: `support/world.rs`
/// configures its `StaleThresholds` with 60 s.
const QUOTE_TOLERANCE: i64 = 60 * NS;

/// What the execution outbox takes with nothing unacknowledged: the host's
/// bound of 64 frames.
const EMPTY_OUTBOX: usize = 64;

/// A KR account at revision 7: `cash` free, `pending` reserved, `held`
/// instruments at their cost basis, every instrument of `fresh` reconciled.
fn account(cash: i64, pending: i64, held: &[(&str, i64)]) -> PlanAccount {
    let positions = held
        .iter()
        .map(|(instrument, notional)| {
            PositionExposure::new(
                stock_domain::instrument::InstrumentId::new(*instrument).expect("instrument"),
                SectorId::new(UNCLASSIFIED_SECTOR).expect("sector"),
                money(*notional),
            )
            .expect("exposure")
        })
        .collect();
    PlanAccount {
        account: AccountKey::new(ACCOUNT, MarketId::Kr).expect("account"),
        snapshot: AccountSnapshot::new(
            AccountId::new(ACCOUNT).expect("account id"),
            REVISION,
            money(cash),
            money(pending),
            positions,
        )
        .expect("snapshot"),
        kill: KillView::Absent,
        kill_scopes: Default::default(),
        paused: false,
        clock_blocks_new_risk: false,
        draining: false,
        occupied_instruments: held.iter().map(|(i, _)| (*i).to_string()).collect(),
        registered_intents: BTreeSet::new(),
        capital_base_evidence: Vec::new(),
    }
}

/// A 10-bp book, bid 10 000 / ask 10 010, as of `as_of`.
fn quote_as_of(as_of: i64) -> PreflightQuote {
    PreflightQuote::new(
        price(10_000),
        price(10_010),
        Qty::new(1_000, 0).expect("qty"),
        Qty::new(1_000, 0).expect("qty"),
        as_of,
        Quality::Healthy,
    )
    .expect("quote")
}

/// The book a second before `at`.
fn quote(at: i64) -> PreflightQuote {
    quote_as_of(at - NS)
}

/// Regular session, a market event a second old, a healthy tight book, no
/// ADV, no sector, Family F02 (breakout, 300 bp).
fn facts(at: i64) -> InstrumentFacts {
    InstrumentFacts {
        market: MarketId::Kr,
        session: Some(SessionState::Regular),
        session_after_lead: Some(SessionState::Regular),
        pre_open_orders: false,
        last_market_event_ns: Some(at - NS),
        quote: Some(quote(at)),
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

/// The score readings of an instrument of [`facts`] at `at`: one known row so a playbook card
/// has a score (rule .8: no known row = no entry) — RS 11 %p on the 0..20 line = f 0.55, grade
/// B, the base risk the cases size by; stated in the layer's RS inputs
/// (`support/entry_gate.rs` [`entry_gate::ScoreRaw`]), checked against every table's rows.
fn default_score(at: i64, instrument: &str) -> entry_gate::ScoreRaw {
    entry_gate::ScoreRaw::of(
        &entry_gate::ScoreAt {
            market: MarketId::Kr,
            instrument,
            at,
            entry: None,
            stop: None,
            playbook: None,
        },
        &[(stock_strategy::playbook::score::RS_3M_VS_MARKET_PP, 11.0)],
        &[],
    )
}

/// The score readings of `KRX:005930`'s C2 T4 draft ([`setup_candidate`] on [`BASE_GEOMETRY`]:
/// `E` 10,000, `H` 9,500), carded on PB-PULL's table, at `at`: `values` and `causes` each in its
/// producer's input (`support/entry_gate.rs` [`entry_gate::ScoreRaw`]).
fn pull_score(
    at: i64,
    values: &[(&str, f64)],
    causes: &[(&str, &str, i64)],
) -> entry_gate::ScoreRaw {
    entry_gate::ScoreRaw::of(
        &entry_gate::ScoreAt {
            market: MarketId::Kr,
            instrument: "KRX:005930",
            at,
            entry: Some(price(BASE_GEOMETRY.entry)),
            stop: BASE_GEOMETRY.stop.map(price),
            playbook: Some(Playbook::Pull),
        },
        values,
        causes,
    )
}

fn kr_fees() -> FeeSchedule {
    FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees"))
}

fn policy() -> PlanPolicy {
    PlanPolicy::v1(kr_fees(), QUOTE_TOLERANCE).expect("policy")
}

/// One planner call's inputs, owned.
struct Case {
    at: i64,
    seq: u64,
    mode: ExecutionMode,
    active: ActiveSet,
    account: PlanAccount,
    market: PlanMarket,
    policy: PlanPolicy,
    frame_budget: usize,
    drafts: Vec<EntryIntentDraft>,
    records: Vec<CandidateRecordWire>,
    /// The setup packages' capital order: the pinned table and the open lots
    /// by pair scope (none by default).
    setup_table: Option<SetupPriorityTable>,
    setup_open: BTreeMap<String, u32>,
    /// The VI, A16 and A11 answers a case states beside its facts' verdicts, and the score
    /// readings it states (`support/entry_gate.rs`).
    raw: entry_gate::Raw,
    /// The account's standing capital rank (none by default).
    rank: Option<RankTable>,
}

impl Case {
    /// 10 000 000 KRW free cash, nothing reserved or held, S04 active, an
    /// empty outbox.
    fn new(at: i64) -> Case {
        Case {
            at,
            seq: 0,
            mode: ExecutionMode::Shadow,
            active: ActiveSet {
                revision: 1,
                held: Default::default(),
                members: BTreeMap::from([(S04.to_string(), member(S04, None))]),
            },
            account: account(10_000_000, 0, &[]),
            market: PlanMarket::default(),
            policy: policy(),
            frame_budget: EMPTY_OUTBOX,
            drafts: Vec::new(),
            records: Vec::new(),
            setup_table: None,
            setup_open: BTreeMap::new(),
            raw: entry_gate::Raw::default(),
            rank: None,
        }
    }

    /// `instrument`'s VI, stated as the answers its verdict is read from (the layer's input).
    fn set_vi(&mut self, instrument: &str, vi: ViState) {
        match entry_gate::vi_source(vi, self.at) {
            Some(source) => self.raw.vi.insert(instrument.to_owned(), source),
            None => self.raw.vi.remove(instrument),
        };
    }

    /// `instrument`'s A16 designation, stated as the fields its verdict is read from (the
    /// layer's input).
    fn set_designation(&mut self, instrument: &str, gate: DesignationGate) {
        match entry_gate::designation_source(&gate) {
            Some(source) => self.raw.designation.insert(instrument.to_owned(), source),
            None => self.raw.designation.remove(instrument),
        };
    }

    /// `instrument`'s A11 verdict, as the input it is read from.
    fn set_disclosure(&mut self, instrument: &str, gate: DisclosureGate) {
        let market = self.facts(instrument).market;
        self.raw.disclosures.insert(
            instrument.to_owned(),
            entry_gate::disclosure_source(&gate, market, self.at),
        );
    }

    /// Adds an S04 trigger of `instrument`/`scope` ([`Case::add_id`]).
    fn add(&mut self, instrument: &str, scope: &str, geometry: Geometry) -> CandidateId {
        self.add_id(candidate(instrument, scope), geometry)
    }

    /// Adds a trigger of `id`, its facts and its reconciled truth; the
    /// draft's links take the next three sequence values.
    fn add_id(&mut self, id: CandidateId, geometry: Geometry) -> CandidateId {
        self.add_at_floor(id, geometry, None)
    }

    /// [`Case::add_id`] whose scenario states its `X` at `floor`.
    fn add_at_floor(
        &mut self,
        id: CandidateId,
        geometry: Geometry,
        floor: Option<i64>,
    ) -> CandidateId {
        let (draft, record) = trigger_floored(&id, geometry, floor, self.at, self.seq);
        self.seq += 3;
        self.drafts.push(draft);
        self.records.push(record);
        let instrument = id.instrument_id().to_string();
        self.market
            .instruments
            .entry(instrument.clone())
            .or_insert_with(|| facts(self.at));
        self.raw.fresh.insert(instrument);
        id
    }

    /// [`Case::add_id`] on a support scenario (TRADING-PIPELINE §7-3).
    fn add_support(
        &mut self,
        id: CandidateId,
        geometry: Geometry,
        support: stock_domain::scenario::SupportRevision,
    ) -> CandidateId {
        let (draft, record) = trigger_with(&id, geometry, None, Some(support), self.at, self.seq);
        self.seq += 3;
        self.drafts.push(draft);
        self.records.push(record);
        let instrument = id.instrument_id().to_string();
        self.market
            .instruments
            .entry(instrument.clone())
            .or_insert_with(|| facts(self.at));
        self.raw.fresh.insert(instrument);
        id
    }

    /// Activates ACC beside S04, its capital policy replaced by `policy`.
    fn activate_acc(&mut self, policy: Option<CapitalPolicy>) {
        self.active
            .members
            .insert(ACC.to_string(), member(ACC, policy));
    }

    fn facts(&mut self, instrument: &str) -> &mut InstrumentFacts {
        self.market
            .instruments
            .get_mut(instrument)
            .expect("the instrument has facts")
    }

    /// The raw inputs the gate table and the score read: the case's, every instrument whose
    /// score readings the case does not state reading [`default_score`]'s — what [`facts`]
    /// carried.
    fn raw(&self) -> entry_gate::Raw {
        let mut raw = self.raw.clone();
        for instrument in self.market.instruments.keys() {
            raw.score
                .entry(instrument.clone())
                .or_insert_with(|| default_score(self.at, instrument));
        }
        raw
    }

    fn registry(&self) -> CandidateRegistry {
        CandidateRegistry::restore(self.records.clone()).expect("the records restore")
    }

    /// The planner's input over `drafts` and `candidates`.
    fn input<'a>(
        &'a self,
        drafts: &'a [EntryIntentDraft],
        candidates: &'a CandidateRegistry,
    ) -> PlanInput<'a> {
        PlanInput {
            drafts,
            candidates,
            active: &self.active,
            account: &self.account,
            market: &self.market,
            policy: &self.policy,
            mode: self.mode,
            at: pit(self.at),
            frame_budget: self.frame_budget,
            setup: SetupCapital {
                table: self.setup_table.as_ref(),
                open: &self.setup_open,
            },
            rank: self.rank.as_ref(),
        }
    }

    /// The standing rank's hold of `draft` (`plan::hold_request_on`): the first tranche its
    /// trigger would request now, on the case's account and facts.
    fn hold(&self, draft: &EntryIntentDraft) -> Result<Money, &'static str> {
        let sources = entry_gate::sources(
            &self.account,
            &self.market,
            self.policy.quote_max_age_ns,
            self.at,
            &self.raw(),
        );
        let gates = GateInput {
            judgment: entry_gate::judgment(),
            sources: &sources,
            holds: None,
        };
        let candidates = self.registry();
        hold_request_on(draft, &self.input(&[], &candidates), &gates, self.seq)
            .expect("gate 0 passes")
    }

    /// Plans, and hands back the cursor after the batch.
    fn run(&self) -> Result<(PlanBatch, u64), PlanError> {
        self.run_with(&self.drafts, &self.registry())
    }

    fn run_with(
        &self,
        drafts: &[EntryIntentDraft],
        candidates: &CandidateRegistry,
    ) -> Result<(PlanBatch, u64), PlanError> {
        let mut seq = self.seq;
        let batch = self.plan(drafts, candidates, &mut seq)?;
        Ok((batch, seq))
    }

    /// The planner over `drafts` and `candidates` from `seq`, through the
    /// gate table on the case's facts (`support/entry_gate.rs`); no hold — a
    /// held trigger is the runner's.
    fn plan(
        &self,
        drafts: &[EntryIntentDraft],
        candidates: &CandidateRegistry,
        seq: &mut u64,
    ) -> Result<PlanBatch, PlanError> {
        let sources = entry_gate::sources(
            &self.account,
            &self.market,
            self.policy.quote_max_age_ns,
            self.at,
            &self.raw(),
        );
        let gates = GateInput {
            judgment: entry_gate::judgment(),
            sources: &sources,
            holds: None,
        };
        plan(&self.input(drafts, candidates), &gates, seq)
    }

    fn ok(&self) -> PlanBatch {
        self.run().expect("the batch plans").0
    }

    /// Adds a starter of `id` waiting under [`STARTER_GEOMETRY`] (`WATCH`),
    /// its facts and its reconciled truth, read at the book's ask on one
    /// print fact; its links take the next three sequence values. S04
    /// plans a starter only under [`starter_case`]'s policy.
    fn add_starter(&mut self, id: CandidateId) -> StarterDraft {
        let (_, mut record) = trigger(&id, STARTER_GEOMETRY, self.at, self.seq);
        record.entry = Some(EntryState::Watch);
        record.decision = None;
        record.last_step_at_ns = Some(self.at - MINUTE);
        let scenario = record.scenario.clone().expect("the record's scenario");
        let instrument = id.instrument_id().to_string();
        let fact =
            EventId::new(format!("fact:kr-s1:{instrument}:{}:0:ab", self.at)).expect("fact id");
        let draft = starter_draft(
            &id,
            &scenario,
            &self.active,
            vec![fact],
            7,
            pit(self.at),
            &mut self.seq,
        )
        .expect("the starter's prefix");
        self.records.push(record);
        self.market
            .instruments
            .entry(instrument.clone())
            .or_insert_with(|| facts(self.at));
        self.raw.fresh.insert(instrument);
        StarterDraft {
            draft,
            price: price(10_010),
            price_quality: Quality::Healthy,
            price_at_ns: self.at - NS,
            supports_below: vec![9_850, 9_750],
            supports_absent: None,
            atr: Some(400),
            grade: Some(StarterGrade::A),
            source_eligible: Some(true),
        }
    }

    /// [`plan_together`] over the case's triggers and `starters`, none
    /// started, through the gate table on the case's facts: the two batches
    /// of the account's tick.
    fn together(&self, starters: &[StarterDraft]) -> (PlanBatch, StarterBatch) {
        let registry = self.registry();
        let sources = entry_gate::sources(
            &self.account,
            &self.market,
            self.policy.quote_max_age_ns,
            self.at,
            &self.raw(),
        );
        let gates = GateInput {
            judgment: entry_gate::judgment(),
            sources: &sources,
            holds: None,
        };
        let triggers = self.input(&self.drafts, &registry);
        let started = BTreeSet::new();
        let mut seq = self.seq;
        plan_together(
            &triggers,
            &StarterInput {
                starters,
                candidates: &registry,
                active: &self.active,
                account: &self.account,
                market: &self.market,
                policy: &self.policy,
                mode: self.mode,
                at: pit(self.at),
                frame_budget: self.frame_budget,
                started: &started,
                setup: triggers.setup,
            },
            &gates,
            &mut seq,
        )
        .expect("the tick plans")
    }
}

// ── reading the batch ───────────────────────────────────────────────────────

fn numbers(link: &TapeLink) -> BTreeMap<String, (i128, u8)> {
    link.item
        .numeric()
        .iter()
        .map(|n| (n.label().to_string(), (n.raw(), n.scale())))
        .collect()
}

/// A KR instant's regime basis: KOSPI read whole (270 bars, as of
/// 2026-10-05) with `target` — the hand calculations' fixture value, the
/// table's own when there is one (`regime_basis.rs`).
fn kospi(target: Option<f64>) -> Option<BasisEvidence> {
    Some(BasisEvidence {
        basis: "KOSPI".to_owned(),
        sector: BasisSector::Market,
        bars: 270,
        as_of: NaiveDate::from_ymd_opt(2026, 10, 5),
        vol_target_annual_pct: target.map(Statistic),
        not_ready: None,
    })
}

fn capital_links(batch: &PlanBatch) -> Vec<&TapeLink> {
    batch
        .links
        .iter()
        .filter(|link| link.item.kind() == StepKind::CapitalDecision)
        .collect()
}

fn row_of<'a>(batch: &'a PlanBatch, id: &CandidateId) -> &'a NoTradeRecord {
    batch
        .no_trades
        .iter()
        .find(|row| row.candidate_id() == id)
        .expect("a row for the candidate")
}

fn release(id: &CandidateId, reason: NoTradeReason) -> CandidateDirective {
    CandidateDirective::ReleaseTrigger {
        candidate: id.clone(),
        reason,
        marker: None,
    }
}

fn ordered(id: &CandidateId, at: i64) -> CandidateDirective {
    CandidateDirective::MarkOrdered {
        candidate: id.clone(),
        intent_id: entry_intent_id(id, at),
    }
}

fn intents(batch: &PlanBatch) -> Vec<String> {
    batch
        .plans
        .iter()
        .map(|plan| plan.intents[0].intent_id().as_str().to_string())
        .collect()
}

/// A refusal before arbitration: one policy row with `reason`, a release,
/// no plan, no link, the cursor untouched.
fn assert_refused(case: &Case, id: &CandidateId, reason: NoTradeReason) -> NoTradeRecord {
    assert_refused_by(case, id, release(id, reason))
}

/// A score refusal (the gate table's `g19c*`): [`assert_refused`]'s
/// `CAPITAL_DENY` row, its trigger released `WATCH_BELOW_THRESHOLD` — the
/// card stays on the watch list (정민님 §19 ④).
fn assert_refused_watching(case: &Case, id: &CandidateId) -> NoTradeRecord {
    assert_refused_by(
        case,
        id,
        CandidateDirective::ReleaseTrigger {
            candidate: id.clone(),
            reason: NoTradeReason::CapitalDeny,
            marker: Some("WATCH_BELOW_THRESHOLD".to_owned()),
        },
    )
}

/// [`assert_refused`] released by `directive`.
fn assert_refused_by(
    case: &Case,
    id: &CandidateId,
    directive: CandidateDirective,
) -> NoTradeRecord {
    let CandidateDirective::ReleaseTrigger { reason, .. } = &directive else {
        panic!("a refusal releases its trigger");
    };
    let reason = *reason;
    let (batch, seq) = case.run().expect("the batch plans");
    assert!(batch.plans.is_empty(), "no plan");
    assert!(batch.links.is_empty(), "no capital link before arbitration");
    assert!(batch.allocation.is_none(), "nothing reached arbitration");
    assert_eq!(seq, case.seq, "no sequence value issued");
    assert_eq!(batch.directives, vec![directive]);
    let row = row_of(&batch, id).clone();
    assert_eq!(row.reasons(), [reason]);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert!(row.missing_condition().is_some());
    row
}

// ── the normal plan ─────────────────────────────────────────────────────────

/// The hand-computed plan of one breakout trigger.
///
/// ```text
/// capital_base = 10 000 000          1R = 50 bp = 50 000
/// limit  = tick_floor(10 000 × 1.03) = 10 300   (tick 10 in 5 000–20 000)
/// risk   = 10 300 − 9 500 = 800      width = 800 / 10 300 = 7.8 % ≤ 8 %
/// reward = 12 000 − 10 300 = 1 700  rr = 2.125 ∈ [1.5, 3.0)   final_mult = 0.5, recorded only
/// qty    = floor(10 000 000 × 50 / (10 000 × 800)) = floor(62.5) = 62   (decision h: no multiplier)
/// cap    = floor(2 000 000 / 10 300) = 194   (no clip)
/// fee    = ceil(62 × 10 300 × 0.00015) + (62 − 1) = ceil(95.79) + 61 = 157
/// ```
#[test]
fn one_trigger_is_sized_by_hand_and_ordered() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let (batch, seq) = case.run().expect("plans");

    assert_eq!(batch.plans.len(), 1);
    let plan = &batch.plans[0];
    let intent = &plan.intents[0];
    assert_eq!(intent.intent_id().as_str(), entry_intent_id(&id, at));
    assert_eq!(
        intent.lot_id().map(|lot| lot.as_str().to_string()),
        Some(entry_lot_id(&id, at))
    );
    assert_eq!(intent.side(), Side::Buy);
    assert_eq!(intent.qty(), Qty::new(62, 0).unwrap());
    assert_eq!(intent.limit(), Some(price(10_300)));
    assert_eq!(intent.pin(), &case.drafts[0].pin);
    assert_eq!(intent.account().account_id(), ACCOUNT);
    assert_eq!(plan.reservation_price, price(10_300));
    assert_eq!(plan.fee_budget, money(157));
    assert_eq!(plan.expected_account_revision, REVISION);
    assert_eq!(plan.expected_position_revision, 0);
    assert_eq!(plan.intent_revision, 1);
    assert_eq!(plan.purpose, Purpose::Add);
    assert_eq!(plan.tif, TimeInForce::Day);
    assert_eq!(
        plan.decision, case.drafts[0].decision,
        "the scan's prefix, unchanged"
    );
    assert_eq!(batch.directives, vec![ordered(&id, at)]);
    assert!(batch.no_trades.is_empty());
    assert!(batch.skipped.is_empty());

    let allocation = batch.allocation.as_ref().expect("one arbitration");
    assert_eq!(allocation.decided_at_ns, at);
    assert_eq!(
        allocation.allocation_id,
        format!("allocation:{}", allocation.record.input_digest)
    );
    assert_eq!(allocation.record.snapshot_revision, REVISION);
    let grant = &allocation.record.grants[0];
    assert!(grant.is_granted());
    assert_eq!(grant.granted(), money(62 * 10_300 + 157));

    // CAPITAL_DECISION under the entry link, ORDER_INTENT under it, the
    // cursor advanced by exactly the two.
    assert_eq!(seq, case.seq + 2);
    let [capital, order] = batch.links.as_slice() else {
        panic!("two links: {:?}", batch.links);
    };
    let entry_link = &case.drafts[0].links[2];
    assert_eq!(capital.parent.as_deref(), Some(entry_link.link_id.as_str()));
    assert_eq!(capital.item.kind(), StepKind::CapitalDecision);
    assert_eq!(capital.item.id(), format!("capital:{id}@{at}"));
    assert_eq!(capital.item.ordering().engine_delivery_seq, case.seq + 1);
    assert_eq!(capital.item.ordering().priority_class, 2);
    assert_eq!(capital.item.ordering().source_seq, 7);
    assert_eq!(
        capital.item.semantic_fingerprint(),
        entry_link.item.semantic_fingerprint()
    );
    assert!(capital.after.is_none() && capital.market_fact_ids.is_empty());
    assert_eq!(order.parent.as_deref(), Some(capital.link_id.as_str()));
    assert_eq!(order.item.kind(), StepKind::OrderIntent);
    assert_eq!(order.item.id(), entry_intent_id(&id, at));
    assert_eq!(order.item.ordering().engine_delivery_seq, case.seq + 2);
    assert_eq!(order.item.ordering().priority_class, 1);
    assert_eq!(
        intent.ordering(),
        order.item.ordering(),
        "the intent is keyed as its link"
    );

    let capital = numbers(capital);
    assert_eq!(capital["qty"], (62, 0));
    assert_eq!(capital["limit"], (10_300, 0));
    assert_eq!(capital["requested"], (638_757, 0));
    assert_eq!(capital["granted"], (638_757, 0));
    assert_eq!(capital["budget_1r"], (50_000, 0));
    // Decision h: the chain is stamped, never applied.
    assert_eq!(capital["final_mult"], (500_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));
    assert_eq!(
        capital["adv_absent"],
        (1, 0),
        "no ADV: not clipped, stamped"
    );
    assert!(!capital.contains_key("spread_unobserved"));
    let order = numbers(order);
    assert_eq!(order["qty"], (62, 0));
    assert_eq!(order["fee_budget"], (157, 0));
}

/// `STRATEGY.md` §5-3: the legacy chain's `vol`, `regime` and `overheat`
/// axes over the instant's [`SizingContext`], times the exact `rr` axis, by
/// hand on the base geometry (`rr` 0.5, risk 800, 1R 50 000) — the vol
/// target 12 is the stated KOSPI basis's ([`kospi`], a fixture value). Decision
/// h (정민님 2026-10-13 03:0x): the chain is stamped on the capital link and
/// never applied — every size below is the risk budget's:
///
/// ```text
/// vol 16 %            clamp(12 / 16, 1.0, 1.5)          = 1.0   (the vol floor, 대표님 2026-10-05)
/// sideways, F02       breakout sideways                 = 0.8
/// RSI 77.5            1 − (77.5 − 70) / 15 × (1 − 0.6)  = 0.8
/// vol × regime        0.8        × rr 0.5 = 0.4    recorded
/// vol × regime × rsi  0.64       × rr 0.5 = 0.32   recorded
/// bear, F04 (other)   0.8, bull 1.0
/// qty = floor(10 000 000 × 50 / (10 000 × 800)) = floor(62.5) = 62   whatever the chain
/// ```
///
/// Each known axis is stamped on the capital link; an unknown one is not —
/// it is stamped `<axis>_not_ready` instead
/// (`missing_axis_inputs_are_stamped_not_ready`).
#[test]
fn the_vol_regime_and_overheat_axes_are_recorded_not_applied() {
    let at = at_default();
    let sized = |sizing: SizingContext, family: Family| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "AXES", BASE_GEOMETRY);
        let facts = case.facts("KRX:005930");
        facts.sizing = sizing;
        facts.family = Some(family);
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };
    let vol = Some(Statistic(16.0));
    let (qty, capital) = sized(
        SizingContext {
            regime: Some(TrendState::Sideways),
            realized_vol_annual_pct: vol,
            rsi_14: None,
            basis: kospi(Some(12.0)),
        },
        Family::F02BreakoutContinuation,
    );
    // 12 % / 16 % = 0.75 clamps to the vol floor 1.0 — a volatile name is not
    // sized down (대표님 2026-10-05); final = 1.0 × 0.8 × 0.5 = 0.4, recorded.
    assert_eq!(qty, 62, "the risk budget's size");
    assert_eq!(capital["vol_mult"], (1_000_000, 6));
    assert_eq!(capital["regime_mult"], (800_000, 6));
    assert!(!capital.contains_key("overheat_mult"));
    assert_eq!(capital["final_mult"], (400_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));

    let (qty, capital) = sized(
        SizingContext {
            regime: Some(TrendState::Sideways),
            realized_vol_annual_pct: vol,
            rsi_14: Some(Statistic(77.5)),
            basis: kospi(Some(12.0)),
        },
        Family::F02BreakoutContinuation,
    );
    // 1.0 × 0.8 × 0.8 × 0.5 = 0.32 — above the 0.25 chain floor, recorded.
    assert_eq!(qty, 62, "the risk budget's size");
    assert_eq!(capital["overheat_mult"], (800_000, 6));
    assert_eq!(capital["final_mult"], (320_000, 6));

    // `regime_mult` by archetype: a pullback Family in a bear market 0.8, a
    // bull market none; the pullback chase cap (100 bp) moves the limit, so
    // only the stamped axis is read here.
    let (_, capital) = sized(
        SizingContext {
            regime: Some(TrendState::Bear),
            ..SizingContext::default()
        },
        Family::F04PullbackContinuation,
    );
    assert_eq!(capital["regime_mult"], (800_000, 6));
    let (_, capital) = sized(
        SizingContext {
            regime: Some(TrendState::Bull),
            ..SizingContext::default()
        },
        Family::F02BreakoutContinuation,
    );
    assert_eq!(capital["regime_mult"], (1_000_000, 6));
    assert!(!capital.contains_key("vol_mult"));

    // Nothing known: the base plan, no axis multiplier stamped.
    let (qty, capital) = sized(SizingContext::default(), Family::F02BreakoutContinuation);
    assert_eq!(qty, 62);
    assert_eq!(capital["final_mult"], (500_000, 6));
    for axis in ["vol_mult", "regime_mult", "overheat_mult"] {
        assert!(!capital.contains_key(axis), "{axis}");
    }
}

/// `STRATEGY.md` §5-3: an axis whose input the instant does not know is 1.0
/// and says so — `<axis>_not_ready` = 1 on the capital link, never a silent
/// neutral — and an axis it knows stamps the input it read beside its
/// multiplier (statistics at scale 4):
///
/// ```text
/// nothing known        vol_mult_not_ready · regime_mult_not_ready · overheat_mult_not_ready = 1
/// vol 16 %             realized_vol_annual_pct = 160 000
/// RSI 77.5             rsi_14 = 775 000
/// sideways, F02        regime_sideways = 1
/// sideways, no Family  regime_sideways = 1 · regime_mult_not_ready = 1 (no archetype to read it by)
/// ```
#[test]
fn missing_axis_inputs_are_stamped_not_ready() {
    let at = at_default();
    let capital = |sizing: SizingContext, family: Option<Family>| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "AXES", BASE_GEOMETRY);
        let facts = case.facts("KRX:005930");
        facts.sizing = sizing;
        facts.family = family;
        numbers(capital_links(&case.ok())[0])
    };
    let not_ready = [
        "vol_mult_not_ready",
        "regime_mult_not_ready",
        "overheat_mult_not_ready",
    ];
    let read = [
        "realized_vol_annual_pct",
        "rsi_14",
        "regime_bull",
        "regime_sideways",
        "regime_bear",
    ];

    let unknown = capital(
        SizingContext::default(),
        Some(Family::F02BreakoutContinuation),
    );
    for label in not_ready {
        assert_eq!(unknown[label], (1, 0), "{label}");
    }
    for label in read {
        assert!(!unknown.contains_key(label), "{label}");
    }

    let known = capital(
        SizingContext {
            regime: Some(TrendState::Sideways),
            realized_vol_annual_pct: Some(Statistic(16.0)),
            rsi_14: Some(Statistic(77.5)),
            basis: kospi(Some(12.0)),
        },
        Some(Family::F02BreakoutContinuation),
    );
    assert_eq!(known["realized_vol_annual_pct"], (160_000, 4));
    assert_eq!(known["rsi_14"], (775_000, 4));
    assert_eq!(known["regime_sideways"], (1, 0));
    for label in not_ready {
        assert!(!known.contains_key(label), "{label}");
    }

    // The regime read, but no Family to read it by: the label is stamped,
    // the axis is 1.0 and says so.
    let unread = capital(
        SizingContext {
            regime: Some(TrendState::Sideways),
            ..SizingContext::default()
        },
        None,
    );
    assert_eq!(unread["regime_sideways"], (1, 0));
    assert_eq!(unread["regime_mult_not_ready"], (1, 0));
    assert!(!unread.contains_key("regime_mult"));
}

/// 대표님 2026-10-06: a US instrument's `vol` and `regime` read its regime
/// basis (`regime_basis.rs`), and the capital link states it beside the axes
/// — on the base geometry (`rr` 0.5, 1R 50 000, risk 800). The axes are
/// recorded, never applied (decision h, 정민님 2026-10-13 03:0x): every size is
/// the risk budget's, floor(50 000 / 800) = 62.
///
/// ```text
/// SPY, Finance, bull, F02     vol clamp(12.4 / 10, 1.0, 1.5) = 1.24   final 1.24 × 0.5 = 0.62 recorded   qty 62
/// QQQ, Technology, target —   vol 1.0 not ready (realized 10 stated)  sideways 0.8   final 0.4 recorded   qty 62
/// SPY, stale                  vol · regime not ready, regime_basis_stale, as-of stated
/// SPY, no bar                 regime_basis_insufficient, no as-of
/// QQQ, 261 bars               realized read, no label: regime_basis_trend_unread
/// ```
///
/// KR reads KOSPI by the same rule, its target not yet measured: vol not
/// ready, the regime axis unchanged. An instant with no basis states none of
/// the `regime_basis_*` / `vol_target_*` labels and has no vol axis.
#[test]
fn a_us_regime_basis_is_read_and_stated_on_the_capital_link() {
    let at = at_default();
    let sized = |sizing: SizingContext| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASIS", BASE_GEOMETRY);
        let facts = case.facts("KRX:005930");
        facts.sizing = sizing;
        facts.family = Some(Family::F02BreakoutContinuation);
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };
    let as_of = NaiveDate::from_ymd_opt(2026, 10, 5).expect("date");
    let basis = |id: &str, sector: BasisSector, bars: usize, target: Option<f64>| BasisEvidence {
        basis: id.to_owned(),
        sector,
        bars,
        as_of: Some(as_of),
        vol_target_annual_pct: target.map(Statistic),
        not_ready: None,
    };
    let stated = |capital: &BTreeMap<String, (i128, u8)>| -> BTreeSet<String> {
        capital
            .keys()
            .filter(|label| label.starts_with("regime_basis") || label.starts_with("vol_target"))
            .cloned()
            .collect()
    };

    // SPY (Finance): the basis's own target 12.4, not 12.
    let (qty, capital) = sized(SizingContext {
        regime: Some(TrendState::Bull),
        realized_vol_annual_pct: Some(Statistic(10.0)),
        rsi_14: None,
        basis: Some(basis("SPY", BasisSector::Mapped, 270, Some(12.4))),
    });
    assert_eq!(capital["vol_mult"], (1_240_000, 6));
    assert_eq!(capital["regime_mult"], (1_000_000, 6));
    assert_eq!(capital["final_mult"], (620_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));
    assert_eq!(qty, 62, "the risk budget's size");
    assert_eq!(capital["realized_vol_annual_pct"], (100_000, 4));
    assert_eq!(capital["regime_bull"], (1, 0));
    assert_eq!(capital["regime_basis_spy"], (1, 0));
    assert_eq!(capital["regime_basis_bars"], (270, 0));
    assert_eq!(capital["regime_basis_as_of"], (20_261_005, 0));
    assert_eq!(capital["vol_target_annual_pct"], (124_000, 4));
    assert_eq!(
        stated(&capital),
        BTreeSet::from(
            [
                "regime_basis_spy",
                "regime_basis_bars",
                "regime_basis_as_of",
                "vol_target_annual_pct"
            ]
            .map(String::from)
        )
    );
    for label in ["vol_mult_not_ready", "regime_mult_not_ready"] {
        assert!(!capital.contains_key(label), "{label}");
    }

    // A calm SPY never sizes past 1.5, a volatile one never below 1.0.
    let (_, calm) = sized(SizingContext {
        realized_vol_annual_pct: Some(Statistic(4.0)),
        basis: Some(basis("SPY", BasisSector::Mapped, 270, Some(12.4))),
        ..SizingContext::default()
    });
    assert_eq!(calm["vol_mult"], (1_500_000, 6));
    let (_, wild) = sized(SizingContext {
        realized_vol_annual_pct: Some(Statistic(40.0)),
        basis: Some(basis("SPY", BasisSector::Mapped, 270, Some(12.4))),
        ..SizingContext::default()
    });
    assert_eq!(wild["vol_mult"], (1_000_000, 6));

    // QQQ (Technology), target not measured: vol 1.0 not ready, the regime
    // still read.
    let (qty, capital) = sized(SizingContext {
        regime: Some(TrendState::Sideways),
        realized_vol_annual_pct: Some(Statistic(10.0)),
        rsi_14: None,
        basis: Some(basis("QQQ", BasisSector::Mapped, 290, None)),
    });
    assert!(!capital.contains_key("vol_mult"));
    assert_eq!(capital["vol_mult_not_ready"], (1, 0));
    assert_eq!(capital["vol_target_unmeasured"], (1, 0));
    assert_eq!(capital["realized_vol_annual_pct"], (100_000, 4));
    assert_eq!(capital["regime_mult"], (800_000, 6));
    assert_eq!(capital["regime_basis_qqq"], (1, 0));
    assert_eq!(capital["final_mult"], (400_000, 6));
    assert_eq!(qty, 62, "the risk budget's size");
    assert!(!capital.contains_key("regime_basis_spy"));

    // A stale basis: neither axis read, why stated, the as-of the stale bar's.
    let (_, capital) = sized(SizingContext {
        basis: Some(BasisEvidence {
            not_ready: Some(BasisNotReady::Stale),
            ..basis("SPY", BasisSector::Absent, 270, Some(12.4))
        }),
        ..SizingContext::default()
    });
    for label in [
        "vol_mult_not_ready",
        "regime_mult_not_ready",
        "regime_basis_stale",
        "regime_basis_no_sector",
    ] {
        assert_eq!(capital[label], (1, 0), "{label}");
    }
    assert_eq!(capital["regime_basis_as_of"], (20_261_005, 0));
    assert!(!capital.contains_key("regime_basis_trend_unread"));
    assert!(!capital.contains_key("realized_vol_annual_pct"));

    // No bar of the basis at all.
    let (_, capital) = sized(SizingContext {
        basis: Some(BasisEvidence {
            as_of: None,
            not_ready: Some(BasisNotReady::Insufficient),
            ..basis("SPY", BasisSector::Unmapped, 0, Some(12.4))
        }),
        ..SizingContext::default()
    });
    assert_eq!(capital["regime_basis_insufficient"], (1, 0));
    assert_eq!(capital["regime_basis_sector_unmapped"], (1, 0));
    assert_eq!(capital["regime_basis_bars"], (0, 0));
    assert!(!capital.contains_key("regime_basis_as_of"));

    // QQQ's 261 sessions today: a realized volatility, no 264-bar label.
    let (_, capital) = sized(SizingContext {
        realized_vol_annual_pct: Some(Statistic(18.0)),
        basis: Some(basis("QQQ", BasisSector::Mapped, 261, None)),
        ..SizingContext::default()
    });
    assert_eq!(capital["regime_basis_trend_unread"], (1, 0));
    assert_eq!(capital["regime_mult_not_ready"], (1, 0));
    assert_eq!(capital["vol_mult_not_ready"], (1, 0));

    // KR (대표님 2026-10-06, the same rule): KOSPI's target not measured yet —
    // vol 1.0 not ready, never the legacy 12; the regime axis as before, no
    // sector stamp (one basis for the market).
    let (qty, capital) = sized(SizingContext {
        regime: Some(TrendState::Sideways),
        realized_vol_annual_pct: Some(Statistic(10.0)),
        rsi_14: None,
        basis: kospi(None),
    });
    assert!(!capital.contains_key("vol_mult"));
    assert_eq!(capital["vol_mult_not_ready"], (1, 0));
    assert_eq!(capital["regime_mult"], (800_000, 6));
    assert_eq!(qty, 62, "the risk budget's size");
    assert_eq!(
        stated(&capital),
        BTreeSet::from(
            [
                "regime_basis_kospi",
                "regime_basis_bars",
                "regime_basis_as_of",
                "vol_target_unmeasured"
            ]
            .map(String::from)
        )
    );

    // No basis stated at all (no table deployed): no target, so no vol axis —
    // nothing of a basis stamped.
    let (_, capital) = sized(SizingContext {
        regime: Some(TrendState::Bull),
        realized_vol_annual_pct: Some(Statistic(10.0)),
        ..SizingContext::default()
    });
    assert!(stated(&capital).is_empty(), "{:?}", stated(&capital));
    assert!(!capital.contains_key("vol_mult"));
    assert_eq!(capital["vol_mult_not_ready"], (1, 0));
    assert_eq!(capital["realized_vol_annual_pct"], (100_000, 4));
}

/// `STRATEGY.md` §9 "이벤트 창 사이징 다이얼 0.5": while a scheduled release's
/// window is open the dial reads 0.5 — stamped on the capital link and never
/// applied (decision h, 정민님 2026-10-13 03:0x: the size is the risk budget
/// alone) — on the base geometry (1R 50 000, risk 800):
///
/// ```text
/// closed     macro_mult 1.0                     qty = floor(50 000 / 800) = floor(62.5) = 62
/// open       macro_mult 0.5, recorded           qty                                     = 62
/// not ready  macro_mult_not_ready = 1           qty                                     = 62
/// open, vol 16 %, sideways, RSI 77.5: final_mult 1.0 × 0.8 × 0.8 × 0.5 = 0.32, recorded
///                                               qty                                     = 62
/// ```
///
/// What the dial would apply when the schedule cannot tell is 대표님's
/// decision; the link says the dial was not read.
#[test]
fn the_macro_dial_is_recorded_never_applied() {
    let at = at_default();
    let sized = |dial: MacroDial, sizing: SizingContext| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "MACRO", BASE_GEOMETRY);
        let facts = case.facts("KRX:005930");
        facts.macro_window = dial;
        facts.sizing = sizing;
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };

    let (qty, capital) = sized(MacroDial::Inactive, SizingContext::default());
    assert_eq!(qty, 62);
    assert_eq!(capital["macro_mult"], (1_000_000, 6));
    assert!(!capital.contains_key("macro_mult_not_ready"));

    let (qty, capital) = sized(MacroDial::Active, SizingContext::default());
    assert_eq!(qty, 62, "the dial is recorded, not applied");
    assert_eq!(capital["macro_mult"], (500_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));
    assert_eq!(
        capital["final_mult"],
        (500_000, 6),
        "the §5-3 chain is untouched"
    );

    let (qty, capital) = sized(MacroDial::NotReady, SizingContext::default());
    assert_eq!(qty, 62, "nothing applied, nor claimed closed");
    assert_eq!(capital["macro_mult_not_ready"], (1, 0));
    assert!(!capital.contains_key("macro_mult"));

    let (qty, capital) = sized(
        MacroDial::Active,
        SizingContext {
            regime: Some(TrendState::Sideways),
            realized_vol_annual_pct: Some(Statistic(16.0)),
            rsi_14: Some(Statistic(77.5)),
            basis: None,
        },
    );
    // The vol floor 1.0 (대표님 2026-10-05): final 0.32 and the dial 0.5,
    // both recorded; the size is the risk budget's.
    assert_eq!(capital["final_mult"], (320_000, 6));
    assert_eq!(capital["macro_mult"], (500_000, 6));
    assert_eq!(qty, 62, "neither the chain nor the dial is applied");
}

/// Decision h (정민님 2026-10-13 03:0x): the worst every axis can be at once —
/// a breakout in a bear market, RSI at the overheat's full, reward/risk in the
/// halving band and a macro window open — is stamped on the capital link and
/// leaves the size the risk budget's, the same as with nothing known and the
/// window closed. On the base geometry (limit 10 300, risk 800, 1R 50 000):
///
/// ```text
/// bear, F02           breakout bear                     = 0.6
/// RSI 85              1 − (85 − 70) / 15 × (1 − 0.6)    = 0.6
/// rr                  (12 000 − 10 300) / 800 = 2.125 ∈ [1.5, 3.0)   × 0.5
/// final_mult          clamp(0.6 × 0.6 × 0.5 = 0.18, 0.25, 2.0) = 0.25   recorded
/// macro_mult          0.5                                               recorded
/// qty                 floor(10 000 000 × 50 / (10 000 × 800)) = floor(62.5) = 62
/// ```
#[test]
fn worst_axes_and_open_macro_window_leave_the_risk_budget_size() {
    let at = at_default();
    let sized = |dial: MacroDial, sizing: SizingContext| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "WORST", BASE_GEOMETRY);
        let facts = case.facts("KRX:005930");
        facts.family = Some(Family::F02BreakoutContinuation);
        facts.macro_window = dial;
        facts.sizing = sizing;
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };

    let (neutral, _) = sized(MacroDial::Inactive, SizingContext::default());
    assert_eq!(neutral, 62);

    let (qty, capital) = sized(
        MacroDial::Active,
        SizingContext {
            regime: Some(TrendState::Bear),
            realized_vol_annual_pct: None,
            rsi_14: Some(Statistic(85.0)),
            basis: None,
        },
    );
    assert_eq!(capital["regime_mult"], (600_000, 6));
    assert_eq!(capital["overheat_mult"], (600_000, 6));
    assert_eq!(
        capital["final_mult"],
        (250_000, 6),
        "stamped at the clamp floor"
    );
    assert_eq!(capital["macro_mult"], (500_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));
    assert!(!capital.contains_key("rr_below_floor"), "rr 2.125");
    assert_eq!(qty, neutral, "the risk budget's size");
    assert_eq!(capital["qty"], (62, 0));
    assert_eq!(capital["budget_1r"], (50_000, 0));
}

/// The chase cap follows the Family: breakout 300 bp, recovery 150 bp,
/// pullback 100 bp — and a Family no playbook maps, or none, the tightest.
/// The limit is floored onto the tick grid, never above the cap. A stop 500
/// below the entry stays inside 8 % of every limit here.
#[test]
fn the_chase_cap_follows_the_family_and_floors_onto_the_grid() {
    let at = at_default();
    let limit = |family: Option<Family>, entry: i64| {
        let mut case = Case::new(at);
        case.add(
            "KRX:005930",
            "BASE",
            Geometry {
                entry,
                stop: Some(entry - 500),
                target: None,
            },
        );
        case.facts("KRX:005930").family = family;
        case.ok().plans[0].intents[0]
            .limit()
            .expect("a limit")
            .raw()
    };
    assert_eq!(limit(Some(Family::F02BreakoutContinuation), 10_000), 10_300);
    assert_eq!(limit(Some(Family::F08ReclaimRecovery), 10_000), 10_150);
    assert_eq!(limit(Some(Family::F04PullbackContinuation), 10_000), 10_100);
    assert_eq!(limit(Some(Family::F07RangeState), 10_000), 10_100);
    assert_eq!(limit(Some(Family::Unresolved), 10_000), 10_100);
    assert_eq!(limit(None, 10_000), 10_100);
    // 19 700 × 1.03 = 20 291 → the 50-won band floors it to 20 250.
    assert_eq!(limit(Some(Family::F02BreakoutContinuation), 19_700), 20_250);
}

// ── reward/risk and the stop ────────────────────────────────────────────────

/// `(target − limit) / risk` with limit 10 300 and risk 800. Decision h
/// (정민님 2026-10-13 03:0x): reward/risk sizes nothing — every target plans at
/// the risk budget's floor(50 000 / 800) = 62. Its ×0.5 below 3.0 is inside the
/// recorded `final_mult` only: 3.0 exactly stamps 1.0, one won less 0.5, no
/// target 1.0. Below the old 1.5 floor (target 11 499: 1 199 / 800 =
/// 1.49875) is no refusal any more: it plans, stamped `rr_below_floor`; 1.5
/// exactly is not stamped.
#[test]
fn reward_risk_is_recorded_and_never_refuses_or_sizes() {
    let at = at_default();
    let run = |target: Option<i64>| {
        let mut case = Case::new(at);
        let id = case.add(
            "KRX:005930",
            "BASE",
            Geometry {
                target,
                ..BASE_GEOMETRY
            },
        );
        (case, id)
    };
    let sized = |target| {
        let (case, _) = run(target);
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };
    for (target, final_mult, why) in [
        (Some(11_500), 500_000, "rr 1.5: ×0.5, recorded"),
        (Some(12_699), 500_000, "rr 2.99875: ×0.5, recorded"),
        (Some(12_700), 1_000_000, "rr 3.0: ×1.0"),
        (None, 1_000_000, "no target: neutral"),
    ] {
        let (qty, capital) = sized(target);
        assert_eq!(qty, 62, "{why}");
        assert_eq!(capital["final_mult"], (final_mult, 6), "{why}");
        assert!(!capital.contains_key("rr_below_floor"), "{why}");
    }

    // Below the old floor: planned at the same size, stamped.
    let (qty, capital) = sized(Some(11_499));
    assert_eq!(qty, 62, "rr 1.49875: not refused, not shrunk");
    assert_eq!(capital["rr_below_floor"], (1, 0));
    assert_eq!(capital["final_mult"], (500_000, 6));
    assert_eq!(capital["size_mult_recorded_only"], (1, 0));
}

/// The stop may sit at most 8 % of the limit below it (`STRATEGY.md` §6
/// `STOP_TOO_WIDE`), compared in integers. With limit 10 300, stop 9 476 is
/// 824 below = exactly 800 bp of the limit and plans at the risk budget's
/// size (decision h: rr 2.06's ×0.5 is recorded only):
/// qty = floor(10 000 000 × 50 / (10 000 × 824)) = floor(60.68) = 60.
/// Stop 9 475 is one won wider and is refused `SAFETY_DENY`.
#[test]
fn a_stop_wider_than_eight_percent_is_refused() {
    assert_eq!(MAX_STOP_WIDTH_BP, 800);
    let at = at_default();
    let run = |stop: i64| {
        let mut case = Case::new(at);
        let id = case.add(
            "KRX:005930",
            "BASE",
            Geometry {
                stop: Some(stop),
                ..BASE_GEOMETRY
            },
        );
        (case, id)
    };
    let (edge, _) = run(9_476);
    let batch = edge.ok();
    assert_eq!(batch.plans[0].intents[0].limit(), Some(price(10_300)));
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 60);

    let (wide, id) = run(9_475);
    let row = assert_refused(&wide, &id, NoTradeReason::SafetyDeny);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("STOP_TOO_WIDE: stop 9475 is 825 below limit 10300"),
        "{:?}",
        row.missing_condition()
    );
}

/// 정민님 2026-11-03 ("다 권장대로"): an X-model draft whose `E − H` is over the package's cap is
/// no refusal (`STOP_TOO_WIDE` before) — it plans on its own `H`, sized on 1R alone, no haircut,
/// and the capital link records it. C2 T4 on S03S 1.1.0 (cap 8 %, cushion 0.5), E 10 000, X 8 800,
/// H 8 500 — 15 % of E:
///
/// ```text
/// qty = ⌊50 000 / (10 000 − 8 500)⌋ = 33      stop_over_cap 1 · stop_width_ppm 150 000 · cap 80 000
/// ```
///
/// Within the cap (X 9 600, H 9 500) nothing is recorded. On a 1 000 000 account (1R 5 000) a
/// per-share risk of 6 000 (X 4 500, H 4 000) is still below one share: `CAPITAL_DENY`. On the V2
/// ladder pin (the staged entry the live packages take) the same wide draft is staged on that H —
/// the whole plan within 1R — and recorded the same way.
#[test]
fn a_stop_over_the_package_cap_plans_on_one_r_and_is_recorded() {
    let at = at_default();
    let draft = |floor: i64, stop: i64| {
        let mut case = setup_case(at);
        let id = case.add_at_floor(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            Geometry {
                entry: 10_000,
                stop: Some(stop),
                target: None,
            },
            Some(floor),
        );
        (case, id)
    };
    let (case, id) = draft(8_800, 8_500);
    let batch = case.ok();
    let order = &batch.plans[0].intents[0];
    assert_eq!(order.limit(), Some(price(10_000)));
    assert_eq!(order.qty().raw(), 33, "1R / (E - H), no multiplier");
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stop_over_cap"], (1, 0));
    assert_eq!(capital["stop_width_ppm"], (150_000, 6));
    assert_eq!(capital["stop_width_cap_ppm"], (80_000, 6));
    assert_eq!(capital["qty"], (33, 0));

    let (case, id) = draft(9_600, 9_500);
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &id, at));
    assert!(!capital.contains_key("stop_over_cap"), "{capital:?}");

    let (mut case, id) = draft(4_500, 4_000);
    case.account = account(1_000_000, 0, &[]);
    let row = assert_refused(&case, &id, NoTradeReason::CapitalDeny);
    assert!(
        row.missing_condition()
            .unwrap_or_default()
            .contains("is below one share"),
        "{:?}",
        row.missing_condition()
    );

    // The staged entry (`SWING_INVALIDATION_LADDER_V2`).
    let (mut case, id) = draft(8_800, 8_500);
    case.active
        .members
        .insert(S03S.to_string(), on_ladder_v2(S03S));
    let batch = case.ok();
    let order = &batch.plans[0].intents[0];
    assert_eq!(order.limit(), Some(price(10_000)), "the first tranche at E");
    assert!(order.qty().raw() * 1_500 <= 50_000, "{:?}", order.qty());
    let intent = entry_intent_id(&id, at);
    assert!(
        !batch.setup_ladders[&intent].rungs.is_empty(),
        "staged, with its legs"
    );
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stop_over_cap"], (1, 0));
    assert_eq!(capital["stop_width_ppm"], (150_000, 6));
    assert_eq!(capital["stop_width_cap_ppm"], (80_000, 6));
    let (risk, _) = capital["planned_risk"];
    assert!(risk > 0 && risk <= 50_000, "{capital:?}");
}

/// A limit that does not clear the stop has no risk to size against:
/// refused, never divided by zero. Reached by an off-grid sub-won entry whose
/// cap the tick grid floors below its stop.
#[test]
fn a_limit_at_or_below_the_stop_is_refused() {
    let at = at_default();
    let mut case = Case::new(at);
    let scale2 = |raw: i64| Price::new(raw, 2).unwrap();
    case.account.snapshot = AccountSnapshot::new(
        AccountId::new(ACCOUNT).unwrap(),
        REVISION,
        Money::new(1_000_000_000, 2).unwrap(),
        Money::new(0, 2).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let id = candidate("KRX:000001", "PENNY");
    let (mut draft, record) = trigger(&id, BASE_GEOMETRY, at, 0);
    // Entry 1.50, stop 1.49: 1.50 × 1.01 = 1.515 → floored to the 1-won grid = 1.00.
    let coordinates = ScenarioCoordinates::new(
        scale2(150),
        Some(scale2(149)),
        None,
        "await".to_string(),
        at + 5 * DAY,
    )
    .unwrap();
    draft.scenario = ScenarioEnvelope::new(
        draft.scenario.scenario_id().to_string(),
        1,
        id.clone(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        coordinates,
        draft.scenario.invalidation().to_vec(),
        VERSION.to_string(),
        Vec::new(),
    )
    .unwrap();
    let mut record = record;
    record.scenario = Some(draft.scenario.clone());
    case.seq = 3;
    case.drafts.push(draft);
    case.records.push(record);
    let mut facts = facts(at);
    facts.family = None;
    case.market
        .instruments
        .insert("KRX:000001".to_string(), facts);
    case.raw.fresh.insert("KRX:000001".to_string());
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .contains("is not above stop")
    );
}

// ── the account gates ───────────────────────────────────────────────────────

/// A named account gate and how to close it.
type Gate = (&'static str, fn(&mut PlanAccount));

/// Kill engaged or unreadable, new risk paused, clock health, draining: each
/// refuses every draft with `SAFETY_DENY` and plans nothing; an absent or
/// clear kill passes.
#[test]
fn account_safety_refuses_every_draft() {
    let at = at_default();
    let base = || {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        (case, id)
    };
    for kill in [KillView::Absent, KillView::Clear] {
        let (mut case, _) = base();
        case.account.kill = kill;
        assert_eq!(case.ok().plans.len(), 1, "{kill:?} admits new risk");
    }
    let gates: [Gate; 5] = [
        ("ENGAGED", |a| a.kill = KillView::Engaged),
        ("UNREADABLE", |a| a.kill = KillView::Unreadable),
        ("paused", |a| a.paused = true),
        ("clock", |a| a.clock_blocks_new_risk = true),
        ("draining", |a| a.draining = true),
    ];
    for (word, gate) in gates {
        let (mut case, id) = base();
        gate(&mut case.account);
        let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
        assert!(
            row.missing_condition().unwrap().contains(word),
            "{word}: {:?}",
            row.missing_condition()
        );
        assert_eq!(row.data_quality(), Quality::Healthy);
    }
}

/// Lead 46 2026-10-13: a scoped kill refuses a draft of its strategy or its
/// instrument `SAFETY_DENY` (`KILL_SCOPE_ENGAGED: <scope>`); a scope of
/// another instrument leaves the draft planned.
#[test]
fn a_scoped_kill_refuses_only_the_drafts_of_its_scope() {
    let at = at_default();
    let base = || {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        (case, id)
    };
    let strategy = {
        let (case, _) = base();
        case.drafts[0].pin.management_owner_strategy().to_owned()
    };
    for scope in [
        "INSTRUMENT:KRX:005930".to_owned(),
        format!("STRATEGY:{strategy}"),
    ] {
        let (mut case, id) = base();
        case.account.kill_scopes.insert(scope.clone());
        let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
        assert!(
            row.missing_condition()
                .unwrap()
                .contains(&format!("KILL_SCOPE_ENGAGED: {scope}")),
            "{scope}: {:?}",
            row.missing_condition()
        );
    }
    let (mut case, _) = base();
    case.account
        .kill_scopes
        .insert("INSTRUMENT:KRX:000660".to_owned());
    assert_eq!(case.ok().plans.len(), 1, "another instrument's scope");
}

// ── the instrument gates ────────────────────────────────────────────────────

/// New risk in the regular session and its pre-open order window (FIX-1021 A3: KRX takes the
/// day's orders from 08:30 — the runner states it, `InstrumentFacts::pre_open_orders`), read off
/// the KR calendar table: 08:20 (NXT's pre-market, before the window) is refused, 08:31 and
/// 08:59:59 (the opening call) rest a DAY limit for the open, 09:00:00 and 15:19:59 are regular,
/// 15:20:00 is the closing auction; a calendar with no verdict refuses.
#[test]
fn new_risk_enters_in_the_regular_session_and_its_pre_open_window() {
    let session = |at: i64| {
        let market = MarketId::Kr;
        session_state_at(market, local_minute(at, market_tz(market)), true, false)
    };
    let run = |at: i64, verdict: Option<SessionState>, window: bool| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").session = verdict;
        case.facts("KRX:005930").pre_open_orders = window;
        (case, id)
    };
    for (h, m, s, window, admitted) in [
        (8, 20, 0, false, false),
        (8, 31, 0, true, true),
        (8, 59, 59, true, true),
        (9, 0, 0, false, true),
        (15, 19, 59, false, true),
        (15, 20, 0, false, false),
    ] {
        let at = kst(h, m, s);
        let (case, id) = run(at, Some(session(at)), window);
        if admitted {
            assert_eq!(
                session(at) == SessionState::Regular,
                !window,
                "{h:02}:{m:02}:{s:02}"
            );
            let batch = case.ok();
            assert_eq!(batch.plans.len(), 1, "{h:02}:{m:02}:{s:02}");
            assert_eq!(batch.plans[0].tif, TimeInForce::Day);
        } else {
            let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
            assert!(
                row.missing_condition()
                    .unwrap()
                    .contains("new risk in REGULAR or its pre-open order window only"),
                "{:?}",
                row.missing_condition()
            );
        }
    }
    let (case, id) = run(at_default(), None, false);
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .contains("no session verdict")
    );
}

/// Broker truth not `MATCHED` and valid refuses, as `reserve` would.
#[test]
fn an_instrument_without_fresh_truth_is_refused() {
    let mut case = Case::new(at_default());
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.raw.fresh.clear();
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("not MATCHED"));
}

/// One position per instrument: held, with a working BUY, or sized earlier
/// in the same batch — the later draft by entry key is refused.
#[test]
fn duplicates_are_refused_three_ways() {
    let at = at_default();

    let mut held = Case::new(at);
    let id = held.add("KRX:005930", "BASE", BASE_GEOMETRY);
    held.account = account(10_000_000, 0, &[("KRX:005930", 1_000_000)]);
    let row = assert_refused(&held, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("already held"));

    let mut working = Case::new(at);
    let id = working.add("KRX:005930", "BASE", BASE_GEOMETRY);
    working
        .account
        .occupied_instruments
        .insert("KRX:005930".to_string());
    let row = assert_refused(&working, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("working BUY"));

    let mut batch = Case::new(at);
    let first = batch.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let second = batch.add("KRX:005930", "RETEST", BASE_GEOMETRY);
    let planned = batch.ok();
    assert_eq!(intents(&planned), [entry_intent_id(&first, at)]);
    assert_eq!(
        planned.directives,
        vec![
            ordered(&first, at),
            release(&second, NoTradeReason::SafetyDeny)
        ]
    );
    let row = row_of(&planned, &second);
    assert!(
        row.missing_condition()
            .unwrap()
            .contains(&format!("sized earlier in this batch by {first}"))
    );
}

/// No price stop: the 1R has no denominator — `SAFETY_DENY` (`HARD_GATE`).
#[test]
fn a_scenario_without_a_stop_is_refused() {
    let mut case = Case::new(at_default());
    let id = case.add(
        "KRX:005930",
        "BASE",
        Geometry {
            stop: None,
            ..BASE_GEOMETRY
        },
    );
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("no price stop"));
}

/// A11 공시 하드블록 (`STRATEGY.md` §5-1): a block-grade filing in the window
/// refuses `SAFETY_DENY` naming it; input that cannot show the window clear
/// is `DATA_NOT_READY` / `MISSING`; a market without the rule plans on. The
/// gate holds an ACCUMULATE tranche too ("나머지 HARD_GATE 는 동일 적용").
#[test]
fn the_disclosure_hard_gate_refuses_new_risk() {
    let at = at_default();
    let run = |gate: DisclosureGate| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.set_disclosure("KRX:005930", gate);
        (case, id)
    };
    let hit = |title: &str| stock_strategy::disclosure::Hit {
        date: chrono::NaiveDate::from_ymd_opt(2026, 9, 17).expect("date"),
        filing: "20260917000123".into(),
        title: title.into(),
        classification: stock_strategy::disclosure::classify(title),
    };

    let (case, id) = run(DisclosureGate::Blocked {
        source: "KR/2026-09-17/1/abcd".into(),
        hit: hit("주요사항보고서(횡령ㆍ배임 혐의발생)"),
    });
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    let text = row.missing_condition().unwrap();
    assert!(
        text.starts_with("DISCLOSURE_BLOCK: embezzlement (severity -95) 2026-09-17 20260917000123"),
        "{text}"
    );
    assert!(text.contains("KR/2026-09-17/1/abcd"), "{text}");

    let (case, id) = run(DisclosureGate::Unknown {
        reason: "no KR acc_inputs.v1 snapshot is admissible".into(),
    });
    let row = assert_refused(&case, &id, NoTradeReason::DataNotReady);
    // The feature layer's words (`disclosure.rs` `feed_of`): the list missing, and why.
    let text = row.missing_condition().unwrap();
    assert!(
        text.starts_with(
            "DISCLOSURE_UNKNOWN: 공시 목록 없음: no KR acc_inputs.v1 snapshot is admissible"
        ),
        "{text}"
    );
    assert_eq!(row.data_quality(), Quality::Missing);

    let (case, _) = run(DisclosureGate::NotApplicable);
    assert_eq!(case.ok().plans.len(), 1, "no rule for the market: plans");

    let mut case = Case::new(at);
    case.activate_acc(None);
    let id = case.add_id(acc_candidate("KRX:000660"), STOPLESS);
    case.facts("KRX:000660").hidden_gem_grade = Some(Grade::A);
    case.set_disclosure(
        "KRX:000660",
        DisclosureGate::Blocked {
            source: "KR/2026-09-17/1/abcd".into(),
            hit: hit("주권매매거래정지"),
        },
    );
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("DISCLOSURE_BLOCK: trading_halt"),
        "ACCUMULATE is held to the same gate"
    );
}

/// FLOW-1018 §1-1 (T1.1, lead 10-18 — "잡주 거르개를 못 넘으면 등급 무관 진입 없음"): a candidate
/// whose stock a junk rule holds for now (`PlanMarket::junk`, the runner's
/// `junk_filter::judge_at`) is refused `SAFETY_DENY` with the rule (gate g12j,
/// `JUNK_ENTRY_BLOCKED`); one the filter does not hold for — a pass or a filter not judged,
/// absent from the facts — plans on.
#[test]
fn an_entry_of_a_stock_turned_junk_is_refused() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.market.junk.insert(
        "KRX:005930".to_owned(),
        JunkHold {
            rule: "JUNK_DILUTION_REPEAT",
            detail: "J3 JUNK_DILUTION_REPEAT (DILUTION_FILINGS, as of 2026-10-15) — the run of \
                     2026-10-16 (rule junk.2026-10-18.1)"
                .to_owned(),
        },
    );
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    let condition = row.missing_condition().unwrap_or_default();
    assert!(
        condition.starts_with(
            "JUNK_ENTRY_BLOCKED: KRX:005930 fails the first filter now - JUNK_DILUTION_REPEAT"
        ),
        "{condition}"
    );

    let mut clean = Case::new(at);
    clean.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let (batch, _) = clean.run().expect("plans");
    assert_eq!(batch.plans.len(), 1, "no junk hold: it plans on");
}

/// 2026-10-28 (lead decision, `g12k`): an instrument a loss-cutting exit closed a lot of this session
/// or the last takes no new entry of any strategy — a setup pair's and an S04 entry alike are refused
/// `SAFETY_DENY` (`GATE_REENTRY_COOLDOWN`, the exit's cause, its lot and the cooldown's last session
/// in the condition); another instrument plans, and so does this one once the runner's
/// `ManageRuntime::cooldown_gates` no longer names it.
#[test]
fn a_loss_cutting_exit_holds_the_instrument_from_any_new_entry() {
    let at = at_default();
    let cooldown = |case: &mut Case| {
        case.market.cooldown.insert(
            "KRX:005930".to_owned(),
            CooldownGate {
                cause: "EXIT_BY_AVG_STOP_LOSS".to_owned(),
                exit_day: 20_260_921,
                until_day: Some(20_260_922),
                lot_id: "LOT-STOP-1".to_owned(),
            },
        );
    };
    let refused = |case: &Case, id: &CandidateId| {
        let row = assert_refused(case, id, NoTradeReason::SafetyDeny);
        let condition = row.missing_condition().unwrap_or_default();
        assert!(
            condition.starts_with(
                "GATE_REENTRY_COOLDOWN: KRX:005930 EXIT_BY_AVG_STOP_LOSS closed lot LOT-STOP-1 on \
                 20260921 - no new entry of any strategy through 20260922"
            ),
            "{condition}"
        );
    };

    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    cooldown(&mut case);
    refused(&case, &id);

    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    cooldown(&mut case);
    refused(&case, &id);

    let mut case = Case::new(at);
    case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    cooldown(&mut case);
    assert_eq!(case.ok().plans.len(), 1, "another instrument plans");

    let mut case = Case::new(at);
    case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    assert_eq!(case.ok().plans.len(), 1, "no cooldown: it plans");
}

/// FLOW-1018 §1-7 '프로필' (`g12r`; G2 strategy audit M2, lead 10-18): in a rebuy watch the
/// instrument rebuys only a support setup's entry — a limit at a support line (T4) whose `E` is
/// under the exit's price. The T4 pair at the exit, a T5 pair under it and an entry that is no
/// setup under it are refused `SAFETY_DENY` (`GATE_REBUY_ABOVE_EXIT`); the T4 pair under it plans,
/// as every entry does once the watch is gone (the cards here carry no story: ungraded, so the
/// watch is not ended by a grade under A).
#[test]
fn a_rebuy_watch_rebuys_only_a_support_setup_under_the_exit() {
    let at = at_default();
    let watch = |case: &mut Case, exit: i64| {
        case.market.rebuy.insert(
            "KRX:005930".to_owned(),
            RebuyGate {
                exit_price: price(exit),
                exit_day: 20_261_016,
                until_day: 20_261_023,
                lot_id: "LOT-REBUY-1".to_owned(),
            },
        );
    };
    let refused = |case: &Case, id: &CandidateId, wanted: &str| {
        let row = assert_refused(case, id, NoTradeReason::SafetyDeny);
        let condition = row.missing_condition().unwrap_or_default();
        assert!(
            condition.starts_with("GATE_REBUY_ABOVE_EXIT: KRX:005930 rebuy watch of LOT-REBUY-1")
                && condition.contains(wanted),
            "{condition}"
        );
    };

    // A support setup (C2 T4, E 10,000) under the exit 10,500: it rebuys.
    let mut case = setup_case(at);
    case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    watch(&mut case, 10_500);
    let (batch, _) = case.run().expect("plans");
    assert_eq!(
        batch.plans.len(),
        1,
        "a support setup under the exit rebuys"
    );

    // The same pair at the exit: not under it.
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    watch(&mut case, 10_000);
    refused(&case, &id, "is not under the exit");

    // A signal bar's pair (C5 T5) under the exit: no support setup's.
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C5_H2_PULLBACK", "T5"),
        BASE_GEOMETRY,
    );
    watch(&mut case, 10_500);
    refused(&case, &id, "no support setup's");

    // An entry that is no setup (S04) under the exit: the same.
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    watch(&mut case, 10_500);
    refused(&case, &id, "no support setup's");

    // No watch: the T5 pair plans.
    let mut case = setup_case(at);
    case.add_id(
        setup_candidate("KRX:005930", "C5_H2_PULLBACK", "T5"),
        BASE_GEOMETRY,
    );
    let (batch, _) = case.run().expect("plans");
    assert_eq!(batch.plans.len(), 1, "no watch: it plans on");
}

/// `STRATEGY.md` §2 종목 상태 · §5-1 A16: a KRX HARD designation in the
/// instrument's observation of the date refuses `SAFETY_DENY` naming it, in the
/// feature layer's words (phase B 4: the blocks its explanation states, in
/// `kr_status::Block` order; the observation instant is no longer stated);
/// input that cannot decide is `DATA_NOT_READY` / `MISSING` — except a replay
/// with no observation at all, which plans stamped `designation_unobserved`;
/// a market without a designation source plans on. The gate holds an
/// ACCUMULATE tranche too ("나머지 HARD_GATE 는 동일 적용").
#[test]
fn the_designation_hard_gate_refuses_new_risk() {
    let at = at_default();
    let run = |gate: DesignationGate, mode: ExecutionMode| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.set_designation("KRX:005930", gate);
        case.mode = mode;
        (case, id)
    };
    let observed_ns = at - 3_600 * NS;

    let (case, id) = run(
        DesignationGate::Blocked {
            blocks: vec!["MANAGEMENT", "INVEST_WARNING"],
            observed_ns,
        },
        ExecutionMode::Shadow,
    );
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert_eq!(
        row.missing_condition(),
        Some("DESIGNATION_BLOCK: MANAGEMENT,INVEST_WARNING (§2 · §5-1 A16 HARD_GATE)")
    );

    // The feature layer's words: an answer whose status code is missing, or no answer since
    // the session began (`entry_gate::designation_source`).
    for (observed, words) in [
        (
            true,
            r#"DESIGNATION_UNKNOWN: the kr_status observation cannot decide: missing ["iscd_stat_cls_code"]"#,
        ),
        (
            false,
            "DESIGNATION_UNKNOWN: no kr_status answer since the session began",
        ),
    ] {
        let (case, id) = run(
            DesignationGate::Unknown {
                reason: "no kr_status observation since 2026-09-22".into(),
                observed,
            },
            ExecutionMode::Shadow,
        );
        let row = assert_refused(&case, &id, NoTradeReason::DataNotReady);
        let text = row.missing_condition().unwrap();
        assert!(text.starts_with(words), "{text}");
        assert_eq!(row.data_quality(), Quality::Missing);
    }

    let (case, _) = run(
        DesignationGate::Clear { observed_ns },
        ExecutionMode::Shadow,
    );
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "clear: plans");
    assert!(!numbers(capital_links(&batch)[0]).contains_key("designation_unobserved"));
    let (case, _) = run(DesignationGate::NotApplicable, ExecutionMode::Shadow);
    assert_eq!(case.ok().plans.len(), 1, "no source for the market: plans");

    // A replay with no observation at all plans, stamped; one that read an
    // observation that cannot decide does not.
    let (replay, _) = run(
        DesignationGate::Unknown {
            reason: "no kr_status observation".into(),
            observed: false,
        },
        ExecutionMode::Replay,
    );
    let batch = replay.ok();
    assert_eq!(batch.plans.len(), 1);
    assert_eq!(
        numbers(capital_links(&batch)[0])["designation_unobserved"],
        (1, 0)
    );
    let (case, id) = run(
        DesignationGate::Unknown {
            reason: "a field is missing".into(),
            observed: true,
        },
        ExecutionMode::Replay,
    );
    assert_refused(&case, &id, NoTradeReason::DataNotReady);

    let mut case = Case::new(at);
    case.activate_acc(None);
    let id = case.add_id(acc_candidate("KRX:000660"), STOPLESS);
    case.facts("KRX:000660").hidden_gem_grade = Some(Grade::A);
    case.set_designation(
        "KRX:000660",
        DesignationGate::Blocked {
            blocks: vec!["TRADING_HALT"],
            observed_ns,
        },
    );
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("DESIGNATION_BLOCK: TRADING_HALT"),
        "ACCUMULATE is held to the same gate"
    );
}

/// FIX-1021 §2-4 (정민님 2026-10-21 "그냥 지정가 걸어두면 사지는거 아니냐"): an entry is a DAY
/// limit resting at its line, so nothing of the live tape decides it — no quote, a quote past the
/// venue's tolerance, unhealthy or from the future, no market event, one 20 minutes old or from
/// the future, a VI in force, resuming or unknown: each plans the same order at the full limit,
/// no row written and nothing stamped unobserved.
#[test]
fn an_entry_plans_without_a_live_quote_vi_or_market_event() {
    let at = at_default();
    let degraded = PreflightQuote::new(
        price(10_000),
        price(10_010),
        Qty::new(1, 0).unwrap(),
        Qty::new(1, 0).unwrap(),
        at - NS,
        Quality::Degraded,
    )
    .unwrap();
    type Edit = (&'static str, Box<dyn Fn(&mut Case)>);
    let edits: Vec<Edit> = vec![
        ("no quote", Box::new(|c| c.facts("KRX:005930").quote = None)),
        (
            "a quote past the tolerance",
            Box::new(move |c| {
                c.facts("KRX:005930").quote = Some(quote_as_of(at - QUOTE_TOLERANCE - 1));
            }),
        ),
        (
            "a degraded quote",
            Box::new(move |c| c.facts("KRX:005930").quote = Some(degraded)),
        ),
        (
            "a quote from the future",
            Box::new(move |c| c.facts("KRX:005930").quote = Some(quote_as_of(at + 1))),
        ),
        (
            "no market event",
            Box::new(|c| c.facts("KRX:005930").last_market_event_ns = None),
        ),
        (
            "a market event 20 minutes old",
            Box::new(move |c| c.facts("KRX:005930").last_market_event_ns = Some(at - 20 * MINUTE)),
        ),
        (
            "a market event from the future",
            Box::new(move |c| c.facts("KRX:005930").last_market_event_ns = Some(at + 1)),
        ),
        (
            "a VI in force",
            Box::new(|c| c.set_vi("KRX:005930", ViState::Active)),
        ),
        (
            "a VI resuming",
            Box::new(move |c| {
                c.set_vi(
                    "KRX:005930",
                    ViState::Clear {
                        last_active_ns: Some(at - NS),
                    },
                );
            }),
        ),
        (
            "a VI unknown",
            Box::new(|c| {
                c.set_vi(
                    "KRX:005930",
                    ViState::Unknown {
                        why: ViUnknown::NoObservation,
                    },
                );
            }),
        ),
        (
            "all of them at once",
            Box::new(move |c| {
                c.facts("KRX:005930").quote = None;
                c.facts("KRX:005930").last_market_event_ns = Some(at - 20 * MINUTE);
                c.set_vi(
                    "KRX:005930",
                    ViState::Unknown {
                        why: ViUnknown::Stale,
                    },
                );
            }),
        ),
    ];
    for (what, edit) in edits {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        edit(&mut case);
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{what}");
        assert!(batch.no_trades.is_empty(), "{what}: {:?}", batch.no_trades);
        assert_eq!(
            batch.plans[0].intents[0].limit(),
            Some(price(10_300)),
            "{what}: the full limit (entry 10 000 × 1.03)"
        );
        let numbers = numbers(capital_links(&batch)[0]);
        assert!(!numbers.contains_key("spread_unobserved"), "{what}");
        assert!(!numbers.contains_key("vi_unobserved"), "{what}");
    }
}

/// What still refuses that same entry on that same dead tape (FIX-1021 §2-4, the order's safety
/// set): the kill, broker truth not on record, the instrument already held, the cash short.
#[test]
fn the_safety_set_still_refuses_an_entry_on_a_dead_tape() {
    let at = at_default();
    let dead = || {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").quote = None;
        case.facts("KRX:005930").last_market_event_ns = Some(at - 20 * MINUTE);
        case.set_vi(
            "KRX:005930",
            ViState::Unknown {
                why: ViUnknown::NoObservation,
            },
        );
        (case, id)
    };
    let (mut killed, id) = dead();
    killed.account.kill = KillView::Engaged;
    let row = assert_refused(&killed, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("ENGAGED"));

    let (mut untrue, id) = dead();
    untrue.raw.fresh.clear();
    let row = assert_refused(&untrue, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("TRUTH_MISSING"),
        "{:?}",
        row.missing_condition()
    );

    let (mut held, id) = dead();
    held.account = account(10_000_000, 0, &[("KRX:005930", 1_000_000)]);
    let row = assert_refused(&held, &id, NoTradeReason::SafetyDeny);
    assert!(row.missing_condition().unwrap().contains("already held"));

    let (mut poor, id) = dead();
    poor.account = account(1_000, 0, &[]);
    assert_eq!(poor.ok().plans.len(), 0, "cash for no share");
    let (batch, _) = poor.run().unwrap();
    assert!(
        batch
            .no_trades
            .iter()
            .any(|row| row.candidate_id() == &id
                && row.reasons().contains(&NoTradeReason::CapitalDeny)),
        "{:?}",
        batch.no_trades
    );
}

/// Spread against the mid (decision h, 정민님 2026-10-13 03:0x: a record, no
/// longer `LIQUIDITY_DENY`): bid 9 975 / ask 10 025 is 50 bp exactly and plans
/// unstamped; ask 10 026 is wider and plans the same size, stamped:
///
/// ```text
/// 2 × 10 000 × 50 = 1 000 000 = 50 × 20 000           not wider: no stamp
/// 2 × 10 000 × 51 = 1 020 000 > 50 × 20 001 = 1 000 050   spread_above_cap = 1
/// spread_bp = floor(200 × 10 000 × 51 / 20 001) = floor(5 099.745) = 5 099   (scale 2: 50.99 bp)
/// qty       = floor(50 000 / 800) = 62 both
/// ```
#[test]
fn a_spread_wider_than_fifty_bp_is_recorded_not_refused() {
    let at = at_default();
    let run = |ask: i64| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").quote = Some(
            PreflightQuote::new(
                price(9_975),
                price(ask),
                Qty::new(100, 0).unwrap(),
                Qty::new(100, 0).unwrap(),
                at - NS,
                Quality::Healthy,
            )
            .unwrap(),
        );
        (case, id)
    };
    let (exact, _) = run(10_025);
    let batch = exact.ok();
    assert_eq!(batch.plans.len(), 1);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 62);
    let capital = numbers(capital_links(&batch)[0]);
    assert!(!capital.contains_key("spread_above_cap"));
    assert!(!capital.contains_key("spread_bp"));

    let (wide, _) = run(10_026);
    let batch = wide.ok();
    assert_eq!(batch.plans.len(), 1, "not refused");
    assert!(batch.no_trades.is_empty());
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 62, "not shrunk");
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(capital["spread_above_cap"], (1, 0));
    assert_eq!(capital["spread_bp"], (5_099, 2));
}

// ── size limits ─────────────────────────────────────────────────────────────

/// ADV 1 %: ADV 20 600 000 caps the order at 206 000 = 20 shares at 10 300
/// (the 1R size is 62); ADV 1 029 999 leaves 10 299, below one share —
/// `LIQUIDITY_DENY` (the market's depth, not the cash, refuses); ADV
/// 1 030 000 leaves exactly one share.
#[test]
fn adv_participation_clips_the_size_and_refuses_below_one_share() {
    let at = at_default();
    let run = |adv: i64| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").adv_turnover = Some(money(adv));
        (case, id)
    };
    let (clipped, _) = run(20_600_000);
    let batch = clipped.ok();
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 20);
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(capital["adv_cap_qty"], (20, 0));
    assert!(!capital.contains_key("adv_absent"));

    let (one, _) = run(1_030_000);
    assert_eq!(one.ok().plans[0].intents[0].qty().raw(), 1);
    let (none, id) = run(1_029_999);
    let row = assert_refused(&none, &id, NoTradeReason::LiquidityDeny);
    assert!(row.missing_condition().unwrap().contains("ADV"));
}

/// The notional cap is 30 % of the capital base (정민님 2026-10-13 "전 종목 30%").
/// A pullback entry of 10 000 with a stop of 9 999 has limit 10 100 and risk
/// 101, so the 1R size of a 10 100 000 base is 500 shares; the cap is exactly
/// 3 030 000 = 300 × 10 100 — granted to the won. Five won less of base caps
/// it at floor(3 029 998.5) = 3 029 998, which the 300th share would exceed by
/// two won: 299. A base whose cap is below one share (30 000 → 9 000; its 1R
/// size is one share) refuses (`CAPITAL_DENY`, policy).
#[test]
fn the_notional_cap_is_thirty_percent_to_the_won() {
    let at = at_default();
    let tight = Geometry {
        entry: 10_000,
        stop: Some(9_999),
        target: None,
    };
    let run = |cash: i64| {
        let mut case = Case::new(at);
        case.account = account(cash, 0, &[]);
        let id = case.add("KRX:005930", "BASE", tight);
        case.facts("KRX:005930").family = Some(Family::F04PullbackContinuation);
        (case, id)
    };
    let (exact, _) = run(10_100_000);
    let batch = exact.ok();
    assert_eq!(batch.plans[0].intents[0].limit(), Some(price(10_100)));
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 300);
    let grant = &batch.allocation.as_ref().unwrap().record.grants[0];
    assert!(
        grant.is_granted(),
        "exactly 30 % is inside the instrument ceiling"
    );
    assert_eq!(numbers(capital_links(&batch)[0])["qty"], (300, 0));

    let (over, _) = run(10_099_995);
    assert_eq!(over.ok().plans[0].intents[0].qty().raw(), 299);

    let (small, id) = run(30_000);
    let row = assert_refused(&small, &id, NoTradeReason::CapitalDeny);
    assert!(row.missing_condition().unwrap().contains("notional cap"));
}

/// A 1R budget below one share refuses before arbitration, as a policy
/// counterfactual: nothing was requested, so there is no capital denial.
#[test]
fn a_budget_below_one_share_is_a_policy_capital_denial() {
    let mut case = Case::new(at_default());
    case.account = account(10_000, 0, &[]);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let row = assert_refused(&case, &id, NoTradeReason::CapitalDeny);
    assert!(row.capital_denial().is_none());
    assert!(row.missing_condition().unwrap().contains("below one share"));
}

// ── the fee budget ──────────────────────────────────────────────────────────

/// What the shadow venue charges one `BUY` fill of `qty` at `limit`: the
/// schedule's exact fee (`FeeSchedule::fill_fee`) rounded up to the won, as
/// `execution::shadow_adapter` books every fill.
fn venue_fee(fees: &FeeSchedule, limit: i64, qty: i64) -> i64 {
    let exact = fees
        .fill_fee(Side::Buy, price(limit), Qty::new(qty, 0).expect("qty"))
        .expect("a fee");
    let unit = 10_i64.pow(u32::from(exact.scale()));
    exact
        .round_to_tick(unit, RoundMode::Up)
        .and_then(|fee| fee.normalize_to(0))
        .expect("a fee in won")
        .raw()
}

/// The fee budget covers every way the order can fill. The venue charges
/// each fill its own fee rounded up to the won, so a split order costs more
/// than a whole one: 30 shares at 10 300 cost ceil(46.35) = 47 in one fill,
/// 3 × ceil(15.45) = 48 in three fills of ten, 30 × ceil(1.545) = 60 in
/// thirty fills of one. The budget is ceil(46.35) + 29 = 76, and the costliest
/// split of the 30 shares — found by trying every one — is 60.
///
/// Sizing: a 4 800 000 base with the base geometry gives the risk budget's
/// floor(4 800 000 × 50 / (10 000 × 800)) = floor(30.0) = 30 (decision h: no
/// multiplier); the notional cap floor(1 440 000 / 10 300) = 139 does not clip.
#[test]
fn the_fee_budget_covers_every_split_of_the_order() {
    let at = at_default();
    let mut case = Case::new(at);
    case.account = account(4_800_000, 0, &[]);
    case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    let plan = &batch.plans[0];
    assert_eq!(plan.intents[0].qty().raw(), 30);
    assert_eq!(plan.fee_budget, money(76));
    assert_eq!(
        numbers(capital_links(&batch)[0])["requested"],
        (30 * 10_300 + 76, 0)
    );

    let fees = &case.policy.fees;
    let fee = |qty: usize| venue_fee(fees, 10_300, i64::try_from(qty).expect("small"));
    assert_eq!(fee(30), 47);
    assert_eq!(
        3 * fee(10),
        48,
        "three fills of ten cost more than one of thirty"
    );
    assert_eq!(30 * fee(1), 60);
    // worst[n] = the costliest split of n shares into fills at the limit.
    let mut worst: Vec<i64> = vec![0];
    for n in 1..=30_usize {
        let costliest = (1..=n)
            .map(|k| worst[n - k] + fee(k))
            .max()
            .expect("a split");
        worst.push(costliest);
    }
    assert_eq!(worst[30], 60);
    assert!(worst[30] <= plan.fee_budget.raw());
}

// ── arbitration ─────────────────────────────────────────────────────────────

/// FIX-1025 C5 (D6, 정민님 O3 "돈이 모자라면 살 수 있는 만큼") held to half (2026-10-28, lead decision on
/// the capital starvation — 10-28 삼성E&A ₩64,910 and 팬오션 ₩6,061, one share each): a request the
/// free cash does not pay buys the whole shares it does when they are at least half its own. The
/// base is held at 10 000 000 by a position so every request sizes at 62 shares = 62 × 10 300 + 157
/// = 638 757 with its fee. On 330 000 free it buys 32 (half is 31): 32 × 10 300 = 329 600 and its
/// fee budget ⌈49.44⌉ + 31 = 81 — 329 681 (33 would need 339 900) — noted `cash_clipped_from_qty`
/// = 62.
///
/// Under half of it — 29 shares on 300 000 free, or not one on 10 000 — the request goes to the
/// arbitration whole: `CAPITAL_DENY`, a capital counterfactual carrying the arbitration's precise
/// denial, released, the shares the cash would have bought on its link (`cash_buys_qty`). The cash
/// freed, a later pass funds it whole.
#[test]
fn a_request_short_of_cash_buys_what_the_cash_pays_from_half_its_shares_and_under_half_is_a_capital_denial()
 {
    let at = at_default();
    let mut case = Case::new(at);
    case.account = account(330_000, 0, &[("KRX:999999", 9_670_000)]);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 32);
    assert_eq!(batch.plans[0].fee_budget, money(81));
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["requested"], (329_681, 0));
    assert_eq!(capital["cash_clipped_from_qty"], (62, 0));
    assert_eq!(capital["cash_for_entry"], (330_000, 0));
    assert_eq!(capital["plan_fits_cash"], (1, 0));
    assert!(batch.allocation.as_ref().unwrap().record.grants[0].is_granted());

    for (free, buys) in [(300_000, 29), (10_000, 0)] {
        let mut case = Case::new(at);
        case.account = account(free, 0, &[("KRX:999999", 10_000_000 - free)]);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        let (batch, seq) = case.run().unwrap();
        assert!(batch.plans.is_empty(), "{free}");
        assert_eq!(
            batch.directives,
            vec![release(&id, NoTradeReason::CapitalDeny)]
        );
        let row = row_of(&batch, &id);
        assert_eq!(row.counterfactual(), Counterfactual::Capital);
        assert_eq!(row.reasons(), [NoTradeReason::CapitalDeny]);
        let denial = row.capital_denial().expect("the capital axis");
        assert_eq!(denial.reason_code(), "INSUFFICIENT_CASH");
        assert_eq!(denial.requested(), money(638_757));
        assert_eq!(denial.granted(), money(0));
        assert!(row.competing_opportunity().is_none());
        let allocation = batch.allocation.as_ref().unwrap();
        assert!(
            row.evidence_refs()
                .contains(&format!("allocation:{}", allocation.record.allocation_hash))
        );
        // The refused request still leaves its capital decision on the tape.
        let [capital] = batch.links.as_slice() else {
            panic!("one capital link");
        };
        assert_eq!(numbers(capital)["granted"], (0, 0));
        assert_eq!(numbers(capital)["cash_buys_qty"], (buys, 0), "{free}");
        assert_eq!(seq, case.seq + 1);
    }

    // The cash freed: a later pass funds it whole.
    let mut case = Case::new(at);
    case.account = account(700_000, 0, &[("KRX:999999", 9_300_000)]);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 62);
}

/// 2026-10-28 (lead decision, capital starvation): the stock's own grade orders the capital first —
/// S before A, then the card, the composite and the score as before. Two S04 entries of a package
/// declaring S·A, cash for one whole (900 000 free on the 10 000 000 base): the S stock takes its
/// 62 shares whatever its entry key, and the A stock is left 261 243 — 25 of its 62 shares, under
/// half — denied in the arbitration, nothing ordered. The grades swapped, the order swaps.
#[test]
fn the_stock_grade_orders_the_capital_and_a_remainder_under_half_orders_nothing() {
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let case_with = |s_on: &str| {
        let mut case = Case::new(at);
        case.active
            .members
            .get_mut(S04)
            .expect("the S04 member")
            .verified
            .compiled
            .frozen
            .ir
            .entry
            .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        case.account = account(900_000, 0, &[("KRX:999999", 9_100_000)]);
        let first = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        let second = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
        for instrument in ["KRX:005930", "KRX:000660"] {
            let story: &[(&str, f64)] = if instrument == s_on {
                STORY_S
            } else {
                &[("eg_oi_yoy_pct", 30.0)]
            };
            case.raw.score.insert(
                instrument.to_owned(),
                default_score(at, instrument).with_story(story_day, story),
            );
        }
        (case, first, second)
    };
    for (s_on, s_index) in [("KRX:000660", 1), ("KRX:005930", 0)] {
        let (case, first, second) = case_with(s_on);
        let ids = [first, second];
        let batch = case.ok();
        assert_eq!(
            intents(&batch),
            [entry_intent_id(&ids[s_index], at)],
            "the S stock first: {s_on}"
        );
        assert_eq!(batch.plans[0].intents[0].qty().raw(), 62, "its whole size");
        let left = &ids[1 - s_index];
        let denial = row_of(&batch, left)
            .capital_denial()
            .expect("the A stock denied")
            .reason_code()
            .to_owned();
        assert_eq!(denial, "INSUFFICIENT_CASH");
        assert_eq!(
            numbers(capital_of(&batch, left, at))["cash_buys_qty"],
            (25, 0)
        );
    }
}

/// Two requests of 638 757 on 645 000 of cash (a 10 000 000 base): the
/// first by entry key is granted, leaving 6 243 — not one share of the second
/// at 10 300 (FIX-1025 C5: one share or more it would buy what is left). The
/// second, granted alone, lost to it in the arbitration —
/// `[CAPITAL_DENY, COMPETING_OPPORTUNITY]` naming the first.
#[test]
fn a_request_that_lost_to_an_earlier_one_names_its_competitor() {
    let at = at_default();
    let mut case = Case::new(at);
    cash_for_one_alone(&mut case);
    let first = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let second = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1);
    assert_eq!(
        batch.directives,
        vec![
            ordered(&first, at),
            release(&second, NoTradeReason::CompetingOpportunity)
        ]
    );
    let row = row_of(&batch, &second);
    assert_eq!(row.counterfactual(), Counterfactual::Capital);
    assert_eq!(
        row.reasons(),
        [
            NoTradeReason::CapitalDeny,
            NoTradeReason::CompetingOpportunity
        ]
    );
    assert_eq!(row.competing_opportunity(), Some(&first));
    assert_eq!(
        row.capital_denial().unwrap().reason_code(),
        "INSUFFICIENT_CASH"
    );
    let grants = &batch.allocation.as_ref().unwrap().record.grants;
    assert!(grants[0].is_granted() && !grants[1].is_granted());
}

/// The batch is a set: every order of three to five requests plans the same
/// bytes — allocation, rows, plans, links, moves — and advances the cursor
/// by the same amount, with the outbox empty and with room for two plans.
#[test]
fn every_permutation_of_the_requests_plans_the_same_batch() {
    let at = at_default();
    let mut case = Case::new(at);
    // 2 000 000 of cash: three of five 638 757 requests fit whole (3 × 638 757
    // = 1 916 271); the 83 729 left pays 8 of the fourth's 62 shares — under half
    // (2026-10-28, lead decision) — so the fourth and the fifth are denied in the
    // arbitration.
    case.account = account(2_000_000, 0, &[("KRX:999999", 8_000_000)]);
    let instruments = [
        "KRX:005930",
        "KRX:000660",
        "KRX:035420",
        "KRX:051910",
        "KRX:068270",
    ];
    for instrument in instruments {
        case.add(instrument, "BASE", BASE_GEOMETRY);
    }
    let registry = case.registry();
    let (reference, reference_seq) = case.run().unwrap();
    assert_eq!(reference.plans.len(), 3);
    assert_eq!(reference.no_trades.len(), 2);
    let mut sizes: Vec<i64> = reference
        .plans
        .iter()
        .map(|plan| plan.intents[0].qty().raw())
        .collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [62, 62, 62]);
    // Each grant its two links, each denial its capital decision.
    assert_eq!(reference_seq, case.seq + 3 * 2 + 2);
    let bytes = |batch: &PlanBatch| {
        serde_json::to_string(&(
            &batch.plans,
            &batch.no_trades,
            &batch.links,
            batch.allocation.as_ref().map(|a| &a.record),
        ))
        .unwrap()
    };
    for budget in [EMPTY_OUTBOX, 2] {
        for size in 3..=5 {
            let drafts: Vec<EntryIntentDraft> = case.drafts[..size].to_vec();
            let mut sub = Case::new(at);
            sub.account = case.account.clone();
            sub.market = case.market.clone();
            sub.seq = case.seq;
            sub.frame_budget = budget;
            let (expected, expected_seq) = sub.run_with(&drafts, &registry).unwrap();
            assert!(expected.plans.len() <= budget);
            let mut indices: Vec<usize> = (0..size).collect();
            permutations(&mut indices, 0, &mut |order| {
                let shuffled: Vec<EntryIntentDraft> =
                    order.iter().map(|&i| drafts[i].clone()).collect();
                let (batch, seq) = sub.run_with(&shuffled, &registry).unwrap();
                assert_eq!(batch, expected, "budget {budget}, order {order:?}");
                assert_eq!(bytes(&batch), bytes(&expected));
                assert_eq!(seq, expected_seq);
            });
        }
    }
}

fn permutations(items: &mut Vec<usize>, k: usize, visit: &mut dyn FnMut(&[usize])) {
    if k == items.len() {
        visit(items);
        return;
    }
    for i in k..items.len() {
        items.swap(k, i);
        permutations(items, k + 1, visit);
        items.swap(k, i);
    }
}

/// Every plan of one batch carries the snapshot's revision: `commit_tick`
/// checks the batch against that one revision and applies the plans in order
/// (the reservation advances it once per plan inside the transaction).
#[test]
fn every_plan_of_a_batch_expects_the_snapshot_revision() {
    let at = at_default();
    let mut case = Case::new(at);
    for instrument in ["KRX:005930", "KRX:000660", "KRX:035420"] {
        case.add(instrument, "BASE", BASE_GEOMETRY);
    }
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 3);
    for plan in &batch.plans {
        assert_eq!(plan.expected_account_revision, REVISION);
    }
}

/// Every plan is paired with the `ORDER_INTENT` link of its tick whose item
/// id is the plan's intent id — the id `ExecutionPlan::order` submits under,
/// by which `commit_tick` pairs a plan with its link — hung under the plan's
/// own capital decision, under its draft's entry intent.
#[test]
fn every_plan_is_paired_with_its_order_intent_link() {
    let at = at_default();
    let mut case = Case::new(at);
    let ids: Vec<CandidateId> = ["KRX:005930", "KRX:000660", "KRX:035420"]
        .iter()
        .map(|instrument| case.add(instrument, "BASE", BASE_GEOMETRY))
        .collect();
    let batch = case.ok();
    let orders: Vec<&TapeLink> = batch
        .links
        .iter()
        .filter(|link| link.item.kind() == StepKind::OrderIntent)
        .collect();
    assert_eq!(batch.plans.len(), 3);
    assert_eq!(orders.len(), batch.plans.len(), "one order link per plan");
    for ((plan, order), (id, draft)) in batch
        .plans
        .iter()
        .zip(&orders)
        .zip(ids.iter().zip(&case.drafts))
    {
        let intent = plan.intents[0].intent_id().as_str();
        assert_eq!(order.item.id(), intent);
        assert_eq!(intent, entry_intent_id(id, at));
        let capital = batch
            .links
            .iter()
            .find(|link| Some(link.link_id.as_str()) == order.parent.as_deref())
            .expect("the order hangs under a capital decision of the batch");
        assert_eq!(capital.item.kind(), StepKind::CapitalDecision);
        assert_eq!(
            capital.parent.as_deref(),
            Some(draft.links[2].link_id.as_str())
        );
    }
}

/// A starter's scenario: `E` 10 100, stop 9 700, no target — the book's ask
/// 10 010 is 89 bp under `E`, inside the breakout band.
const STARTER_GEOMETRY: Geometry = Geometry {
    entry: 10_100,
    stop: Some(9_700),
    target: None,
};

/// [`Case::new`] with S04 planning starters (`SWING_STARTER_LADDER_V1`, as
/// `S04_SWING_BREAKOUT@1.1.0` ships it); its triggers are sized as
/// [`Case::new`]'s.
fn starter_case(at: i64) -> Case {
    let mut case = Case::new(at);
    let ladder = CapitalPolicy::risk_based(
        "NAV_RISK_0P5PCT_V1",
        "SWING_STARTER_LADDER_V1",
        "STRUCTURAL_INVALIDATION_V1",
    )
    .expect("the starter ladder's capital policy");
    case.active
        .members
        .insert(S04.to_string(), member(S04, Some(ladder)));
    case
}

/// The allocation a trigger batch carries: each request's id and whether it
/// was granted, in the allocation's order.
fn allocation_order(batch: &PlanBatch) -> Vec<(String, bool)> {
    batch
        .allocation
        .as_ref()
        .expect("the tick's allocation")
        .record
        .grants
        .iter()
        .map(|grant| (grant.request_id().as_str().to_string(), grant.is_granted()))
        .collect()
}

/// An S04 trigger of KRX:005930 and a starter of KRX:000660 on 643 757 of cash — the trigger's
/// 638 757 and 5 000 — on a 10 000 000 base, the starter added before or after the trigger (its
/// entry key earlier or later): the trigger, the starter and the tick's batches.
fn contest(at: i64, starter_first: bool) -> (CandidateId, CandidateId, PlanBatch, StarterBatch) {
    let mut case = starter_case(at);
    let cash = 638_757 + 5_000;
    case.account = account(cash, 0, &[("KRX:999999", 10_000_000 - cash)]);
    let starter = candidate("KRX:000660", "BASE");
    let mut starters = Vec::new();
    if starter_first {
        starters.push(case.add_starter(starter.clone()));
    }
    let trigger = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    if !starter_first {
        starters.push(case.add_starter(starter.clone()));
    }
    let (plans, starts) = case.together(&starters);
    (trigger, starter, plans, starts)
}

/// A7 (lead 6e 10-14, `plan::arbitration`): an account's triggers and
/// starters are planned in one capital order and one arbitration on one
/// snapshot (`plan_together`). On one instrument a trigger's request
/// supersedes the tick's starter (`a0`, `STARTER_SUPERSEDED_BY_TRIGGER`, by
/// the request's presence); a trigger the gates refused requests nothing and
/// the starter goes on; on two instruments both sides stand in the one capital
/// order (grade, score, then the entry key) and one allocation, whichever side
/// comes first. A replayed day need not hold these combinations, so the
/// contract is fixed here.
///
/// The book is 10 000 / 10 010, the base 10 000 000 (1R 50 000). The trigger
/// (`E` 10 000, stop 9 500) requests 62 × 10 300 + 157 = 638 757; the starter
/// ([`STARTER_GEOMETRY`], at the ask 10 010) ceil(floor(50 000 / 310) / 3) =
/// 54 × 10 010 + 135 = 540 675. 643 757 of cash ([`contest`]) takes either's
/// first tranche whole, not both. S04's drafts carry no playbook card (the card is a playbook draft's,
/// STR-32 §0-2 — [`the_grade_orders_setup_and_other_drafts_alike`]'s breakout
/// draft with no card, the base grade B), so grade and score tie and the entry
/// key decides across the sides: the earlier request takes the cash, trigger
/// or starter. (The cross-side score contest needs a playbook starter — a T2
/// setup pair's — which no planner fixture builds yet.)
#[test]
fn one_ticks_triggers_and_starters_share_one_capital_order() {
    let at = at_default();
    let starter = candidate("KRX:005930", "RETEST");

    // a0: the trigger requested for KRX:005930 supersedes the instrument's starter.
    let mut case = starter_case(at);
    let trigger = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let draft = case.add_starter(starter.clone());
    let (plans, starts) = case.together(&[draft]);
    assert_eq!(intents(&plans), [entry_intent_id(&trigger, at)]);
    assert_eq!(plans.directives, vec![ordered(&trigger, at)]);
    assert_eq!(
        starts.skipped,
        vec![SkippedDraft {
            candidate: starter.clone(),
            code: "STARTER_SUPERSEDED_BY_TRIGGER",
            detail:
                "a trigger of KRX:005930 is planned this tick: one request an instrument a tick"
                    .to_string(),
        }]
    );
    assert!(starts.grants.is_empty() && starts.links.is_empty());
    // The superseded starter never reaches the allocation; the triggers' batch carries it.
    assert_eq!(
        allocation_order(&plans),
        [(entry_intent_id(&trigger, at), true)]
    );
    assert!(starts.allocation.is_none());
    assert!(plans.defects.is_empty() && starts.defects.is_empty());

    // A trigger the gates refused (no price stop) requests nothing: the starter goes on.
    let mut case = starter_case(at);
    let trigger = case.add(
        "KRX:005930",
        "BASE",
        Geometry {
            stop: None,
            ..BASE_GEOMETRY
        },
    );
    let draft = case.add_starter(starter.clone());
    let (plans, starts) = case.together(&[draft]);
    assert!(plans.plans.is_empty());
    assert_eq!(
        plans.directives,
        vec![release(&trigger, NoTradeReason::SafetyDeny)]
    );
    assert!(
        row_of(&plans, &trigger)
            .missing_condition()
            .unwrap()
            .contains("no price stop")
    );
    assert_eq!(starts.skipped, Vec::new());
    let [grant] = starts.grants.as_slice() else {
        panic!("one starter granted, got {}", starts.grants.len());
    };
    assert_eq!(
        grant.plan.intents[0].intent_id().as_str(),
        starter_intent_id(&starter, at)
    );
    assert!(plans.allocation.is_none());
    let allocation = starts
        .allocation
        .as_ref()
        .expect("the starters' allocation");
    assert_eq!(allocation.record.grants.len(), 1);
    assert!(plans.defects.is_empty() && starts.defects.is_empty());

    // Two instruments, the cards equal, the first tranches in one capital order (FIX-1025 C5,
    // D6; 2026-10-29: the room holds a first tranche and its ladder legs). The starter's entry
    // key the earlier: its first tranche of 540 675 and its legs of 1 048 650 are not held by
    // 643 757 — even at the flat level under half its shares, its first tranche alone held: it is
    // refused GATE_PLAN_UNFUNDED and waits for cash, taking none of the room; the trigger then
    // takes its 638 757 whole.
    let (trigger, starter, plans, starts) = contest(at, true);
    assert!(starts.grants.is_empty());
    let [skipped] = starts.skipped.as_slice() else {
        panic!("one starter skipped, got {:?}", starts.skipped);
    };
    assert_eq!(skipped.candidate, starter);
    assert_eq!(skipped.code, "STARTER_REFUSED");
    assert!(
        skipped
            .detail
            .starts_with("CAPITAL_DENY: GATE_PLAN_UNFUNDED{plan=1589325,cash=643757}: "),
        "{}",
        skipped.detail
    );
    // Which plan and what cash: the candidate, the first tranche, every leg and the free cash.
    for part in [
        starter.as_str(),
        "the first tranche 54 × 10010",
        "leg2 ",
        "643757",
    ] {
        assert!(skipped.detail.contains(part), "{part}: {}", skipped.detail);
    }
    assert_eq!(intents(&plans), [entry_intent_id(&trigger, at)]);
    assert_eq!(plans.plans[0].intents[0].qty().raw(), 62);
    assert_eq!(plans.directives, vec![ordered(&trigger, at)]);
    assert_eq!(
        allocation_order(&plans),
        [(entry_intent_id(&trigger, at), true)]
    );
    assert!(plans.defects.is_empty() && starts.defects.is_empty());

    // The trigger's entry key the earlier: the trigger takes its 638 757, and the 5 000 left is
    // not one share of the starter at 10 010 — the starter goes to the arbitration whole and is
    // denied there.
    let (trigger, starter, plans, starts) = contest(at, false);
    assert_eq!(intents(&plans), [entry_intent_id(&trigger, at)]);
    assert_eq!(plans.plans[0].intents[0].qty().raw(), 62);
    assert_eq!(plans.directives, vec![ordered(&trigger, at)]);
    assert!(starts.grants.is_empty() && starts.links.is_empty());
    let [skipped] = starts.skipped.as_slice() else {
        panic!("one starter skipped, got {:?}", starts.skipped);
    };
    assert_eq!(skipped.candidate, starter);
    assert_eq!(skipped.code, "STARTER_REFUSED");
    assert_eq!(skipped.detail, "CAPITAL_DENY: INSUFFICIENT_CASH");
    let order = allocation_order(&plans);
    assert_eq!(order.len(), 2, "{order:?}");
    assert_eq!(order[0], (entry_intent_id(&trigger, at), true));
    assert!(!order[1].1, "{order:?}");
    assert!(starts.allocation.is_none());
    assert!(plans.defects.is_empty() && starts.defects.is_empty());
}

/// Lead 6e 10-14 (§9-1): a live account's request is held to the account's declared caps — the
/// owner's own limits, so a clip is recorded, never a multiplier. The trigger (E 10 000, stop
/// 9 500) at its chase limit 10 300 is 62 shares unclipped. The per-order cap floors the shares
/// at the limit (`live_cap_clipped_from_qty`, `live_cap_order`); what the daily cap leaves holds
/// a batch's later request to what the earlier ones left (`live_cap_daily`); less than one share
/// refuses it `CAPITAL_DENY` with the cap's code, no intent the venue's admit would refuse.
#[test]
fn a_live_request_is_held_to_the_accounts_declared_caps() {
    let at = at_default();
    let live = |per_order: i64, daily_left: i64| {
        let mut case = Case::new(at);
        case.mode = ExecutionMode::LimitedLive;
        case.policy.live_caps = Some(LiveCaps {
            per_order: money(per_order),
            daily_left: money(daily_left),
        });
        case
    };
    let qty_of = |batch: &PlanBatch, id: &CandidateId| {
        let intent = format!("{}#{ACCOUNT}", entry_intent_id(id, at));
        batch
            .plans
            .iter()
            .find(|plan| plan.intents[0].intent_id().as_str() == intent)
            .map(|plan| plan.intents[0].qty().raw())
    };

    // The per-order cap: 300 000 / 10 300 = 29 shares.
    let mut case = live(300_000, 10_000_000);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert_eq!(qty_of(&batch, &id), Some(29));
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["qty"], (29, 0));
    assert_eq!(capital["live_cap_clipped_from_qty"], (62, 0));
    assert_eq!(capital["live_cap_order"], (1, 0));

    // The day's room, 700 000: the first request whole (62 x 10 300 = 638 600), the second what
    // the first left, 61 400 / 10 300 = 5 shares.
    let mut case = live(1_000_000, 700_000);
    let first = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let second = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert_eq!(qty_of(&batch, &first), Some(62));
    assert_eq!(qty_of(&batch, &second), Some(5));
    let capital = numbers(capital_of(&batch, &second, at));
    assert_eq!(capital["live_cap_clipped_from_qty"], (62, 0));
    assert_eq!(capital["live_cap_daily"], (1, 0));
    assert!(!numbers(capital_of(&batch, &first, at)).contains_key("live_cap_clipped_from_qty"));

    // Less than one share: refused, no plan.
    let mut case = live(1_000_000, 5_000);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    assert!(batch.plans.is_empty());
    let row = row_of(&batch, &id);
    assert_eq!(row.reasons(), [NoTradeReason::CapitalDeny]);
    let condition = row.missing_condition().unwrap_or_default();
    assert!(
        condition.starts_with("LIVE_DAILY_NEW_RISK_CAP"),
        "{condition}"
    );
}

/// Lead 6e 10-14: a live starter the per-order cap clips (300 000 / 10 010 = 29 shares) takes
/// its plan's ladder legs down to its shares — a `NON_INCREASING` plan's leg is never larger than
/// its entry, which the lot's opening checks — recorded (`live_cap_legs_clipped`); its main
/// entry, no ladder leg, is left as planned.
#[test]
fn a_clipped_live_starter_clips_its_legs_to_its_shares() {
    let at = at_default();
    let run = |caps: Option<LiveCaps>| {
        let mut case = starter_case(at);
        case.mode = ExecutionMode::LimitedLive;
        case.policy.live_caps = caps;
        let draft = case.add_starter(candidate("KRX:005930", "RETEST"));
        let (_, starts) = case.together(&[draft]);
        starts
    };
    let whole = run(None);
    let clipped = run(Some(LiveCaps {
        per_order: money(300_000),
        daily_left: money(10_000_000),
    }));
    let [whole] = whole.grants.as_slice() else {
        panic!("the unclipped starter granted: {:?}", whole.skipped);
    };
    let [grant] = clipped.grants.as_slice() else {
        panic!("the clipped starter granted: {:?}", clipped.skipped);
    };
    assert_eq!(grant.plan.intents[0].qty().raw(), 29);
    let mut legs = 0;
    for (cut, planned) in grant.starter.rungs.iter().zip(&whole.starter.rungs) {
        if cut.kind == RungKind::Ladder {
            assert!(planned.qty.raw() > 29, "{planned:?}");
            assert_eq!(cut.qty.raw(), 29, "{cut:?}");
            legs += 1;
        } else {
            assert_eq!(cut.qty, planned.qty, "the main entry as planned");
        }
    }
    assert!(legs > 0, "the plan has ladder legs");
    let capital = clipped
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::CapitalDecision)
        .expect("the starter's capital link");
    assert_eq!(numbers(capital)["live_cap_legs_clipped"], (legs, 0));
}

// ── the outbox budget ───────────────────────────────────────────────────────

/// The execution outbox takes `frame_budget` more intents this tick: at most
/// that many plans are granted, in arbitration order, and every later request
/// is refused `SAFETY_DENY` (`OUTBOX_BACKPRESSURE`) and released before
/// arbitration — no capital decision, no share of the allocation — so
/// `commit_tick` never meets a batch the outbox refuses. With no room at all
/// nothing is arbitrated and no sequence value is issued.
#[test]
fn the_outbox_budget_caps_the_plans_and_refuses_the_rest() {
    let at = at_default();
    let three = |budget: usize| {
        let mut case = Case::new(at);
        case.frame_budget = budget;
        let ids: Vec<CandidateId> = ["KRX:005930", "KRX:000660", "KRX:035420"]
            .iter()
            .map(|instrument| case.add(instrument, "BASE", BASE_GEOMETRY))
            .collect();
        (case, ids)
    };
    for budget in [3, EMPTY_OUTBOX] {
        assert_eq!(three(budget).0.ok().plans.len(), 3, "room for {budget}");
    }

    let (case, ids) = three(2);
    let (batch, seq) = case.run().unwrap();
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&ids[0], at), entry_intent_id(&ids[1], at)]
    );
    assert_eq!(
        batch.directives,
        vec![
            ordered(&ids[0], at),
            ordered(&ids[1], at),
            release(&ids[2], NoTradeReason::SafetyDeny)
        ]
    );
    let [row] = batch.no_trades.as_slice() else {
        panic!("one row: {:?}", batch.no_trades);
    };
    assert_eq!(row.candidate_id(), &ids[2]);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(row.reasons(), [NoTradeReason::SafetyDeny]);
    assert!(row.capital_denial().is_none());
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("OUTBOX_BACKPRESSURE"),
        "{:?}",
        row.missing_condition()
    );
    let grants = &batch.allocation.as_ref().unwrap().record.grants;
    assert_eq!(
        grants.len(),
        2,
        "the allocation states only what reaches the venue"
    );
    assert_eq!(capital_links(&batch).len(), 2);
    assert_eq!(seq, case.seq + 4);

    let (case, ids) = three(0);
    let (batch, seq) = case.run().unwrap();
    assert!(batch.plans.is_empty() && batch.links.is_empty());
    assert!(batch.allocation.is_none());
    assert_eq!(seq, case.seq);
    assert_eq!(
        batch.directives,
        ids.iter()
            .map(|id| release(id, NoTradeReason::SafetyDeny))
            .collect::<Vec<_>>()
    );
    assert_eq!(batch.no_trades.len(), 3);
}

/// A request arbitration refuses uses none of the budget. With room for one
/// plan, 4 400 000 of cash on a 10 000 000 base and pending exposure capped at
/// 20 % of it (2 000 000):
///
/// ```text
/// A  pullback 10 000 / 9 999: limit 10 100, 1R size 495, notional cap 297
///    requested = 297 × 10 100 + ceil(449.955) + 296 = 3 000 446  refused, pending
/// B  base geometry: 62 × 10 300 + 157 = 638 757                   granted
/// C  base geometry: 638 757 — cash would cover it (760 797 left)  cut
/// ```
///
/// A keeps its capital row, B is planned, C is refused `OUTBOX_BACKPRESSURE`;
/// the prefix is decided as it was. (The cash pays A whole, so the capital
/// order's first tranches hold it as it is — FIX-1025 C5 — and the
/// arbitration refuses it on the pending cap.)
#[test]
fn a_refused_request_uses_none_of_the_outbox_budget() {
    let at = at_default();
    let mut case = Case::new(at);
    case.frame_budget = 1;
    case.account = account(4_400_000, 0, &[("KRX:999999", 5_600_000)]);
    case.policy.limits =
        stock_position::arbitration::ConcentrationLimits::new(300_000, 1_000_000, 200_000)
            .expect("limits");
    let short = case.add(
        "KRX:005930",
        "BASE",
        Geometry {
            entry: 10_000,
            stop: Some(9_999),
            target: None,
        },
    );
    case.facts("KRX:005930").family = Some(Family::F04PullbackContinuation);
    let granted = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    let cut = case.add("KRX:035420", "BASE", BASE_GEOMETRY);
    let (batch, seq) = case.run().unwrap();

    assert_eq!(intents(&batch), [entry_intent_id(&granted, at)]);
    assert_eq!(
        batch.directives,
        vec![
            release(&short, NoTradeReason::CapitalDeny),
            ordered(&granted, at),
            release(&cut, NoTradeReason::SafetyDeny)
        ]
    );
    let denied = row_of(&batch, &short);
    assert_eq!(denied.counterfactual(), Counterfactual::Capital);
    let denial = denied.capital_denial().expect("the capital axis");
    assert_eq!(denial.reason_code(), "PENDING_EXPOSURE_LIMIT");
    assert_eq!(denial.requested(), money(3_000_446));
    assert!(denied.competing_opportunity().is_none());
    let cut_row = row_of(&batch, &cut);
    assert!(
        cut_row
            .missing_condition()
            .unwrap()
            .starts_with("OUTBOX_BACKPRESSURE")
    );
    let grants = &batch.allocation.as_ref().unwrap().record.grants;
    assert_eq!(grants.len(), 2);
    assert!(!grants[0].is_granted() && grants[1].is_granted());
    assert_eq!(capital_links(&batch).len(), 2);
    assert_eq!(seq, case.seq + 3, "A's capital decision, B's two links");
}

// ── the tape ────────────────────────────────────────────────────────────────

/// The planner's links extend the scan's: replayed after them in key order
/// they form one valid tape whose paths end where each decision did —
/// granted at its order intent, refused in arbitration at its capital
/// decision, refused before it at its entry.
#[test]
fn the_links_extend_the_scans_tape_in_key_order() {
    let at = at_default();
    let mut case = Case::new(at);
    // Cash for one 638 757 request of the two, and not one share of the other.
    cash_for_one_alone(&mut case);
    let granted = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let lost = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    let stopless = case.add(
        "KRX:035420",
        "BASE",
        Geometry {
            stop: None,
            ..BASE_GEOMETRY
        },
    );
    let (batch, seq) = case.run().unwrap();
    let mut links: Vec<TapeLink> = case
        .drafts
        .iter()
        .flat_map(|draft| draft.links.clone())
        .collect();
    links.extend(batch.links.clone());
    let issued: Vec<u64> = batch
        .links
        .iter()
        .map(|link| link.item.ordering().engine_delivery_seq)
        .collect();
    assert_eq!(issued, [case.seq + 1, case.seq + 2, case.seq + 3]);
    assert_eq!(seq, case.seq + 3);
    links.sort_by(|a, b| a.item.ordering().cmp(b.item.ordering()));
    let tape = DecisionTape::from_links(links).expect("one valid tape");
    let leaves: BTreeMap<String, StepKind> = tape
        .paths()
        .unwrap()
        .iter()
        .map(|path| {
            let entry = path.item(StepKind::EntryPmIntent).unwrap().id().to_string();
            let leaf = StepKind::ALL
                .into_iter()
                .rev()
                .find(|kind| path.item(*kind).is_some())
                .unwrap();
            (entry, leaf)
        })
        .collect();
    assert_eq!(
        leaves[&format!("entry:{granted}@{at}")],
        StepKind::OrderIntent
    );
    assert_eq!(
        leaves[&format!("entry:{lost}@{at}")],
        StepKind::CapitalDecision
    );
    assert_eq!(
        leaves[&format!("entry:{stopless}@{at}")],
        StepKind::EntryPmIntent
    );
}

// ── candidate standing ──────────────────────────────────────────────────────

/// A registered intent is not submitted again: the candidate is moved to
/// `ORDER_PENDING` under it and nothing else happens.
#[test]
fn a_registered_intent_is_never_submitted_again() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.account
        .registered_intents
        .insert(entry_intent_id(&id, at));
    let (batch, seq) = case.run().unwrap();
    assert!(batch.plans.is_empty() && batch.links.is_empty() && batch.no_trades.is_empty());
    assert!(batch.allocation.is_none());
    assert_eq!(batch.directives, vec![ordered(&id, at)]);
    assert_eq!(seq, case.seq);
}

/// A draft its record no longer backs is left alone: ordered already under
/// its intent (`ALREADY_ORDERED`), back at `WATCH` (`STALE_DRAFT`) or at or
/// after its expiry (`EXPIRED_DRAFT`, the scan's TTL closes it).
#[test]
fn a_draft_its_record_no_longer_backs_is_skipped() {
    let at = at_default();
    let run = |edit: &dyn Fn(&mut CandidateRecordWire, &CandidateId)| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        edit(&mut case.records[0], &id);
        let (batch, seq) = case.run().unwrap();
        assert!(batch.plans.is_empty() && batch.directives.is_empty());
        assert!(batch.no_trades.is_empty() && batch.links.is_empty());
        assert_eq!(seq, case.seq);
        batch.skipped
    };
    let ordered_already = run(&|record, id| {
        record.entry = Some(EntryState::OrderPending);
        record.order = Some(OrderMark {
            intent_id: entry_intent_id(id, at),
            at_ns: at,
        });
    });
    assert_eq!(ordered_already[0].code, "ALREADY_ORDERED");
    let watching = run(&|record, _| record.entry = Some(EntryState::Watch));
    assert_eq!(watching[0].code, "STALE_DRAFT");
    let later = run(&|record, _| record.last_step_at_ns = Some(at + 1));
    assert_eq!(later[0].code, "STALE_DRAFT");
    let skipped: Vec<SkippedDraft> = {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        let registry = CandidateRegistry::new();
        case.run_with(&case.drafts, &registry).unwrap().0.skipped
    };
    assert_eq!(skipped[0].code, "STALE_DRAFT");
}

/// FIX-1021 A8: a paper account keeps its own book — its draft stands on the candidate's
/// scenario, floor and expiry, never on the entry state the Shadow account moved it to. The
/// Shadow account's order of the same candidate (`ORDER_PENDING` under the Shadow intent) or its
/// refusal (back at `WATCH`) leaves the paper account's limit planned, under the paper account's
/// own intent; the Shadow account itself skips the draft as before.
#[test]
fn a_paper_account_plans_its_own_limit_whatever_the_shadow_account_did() {
    let at = at_default();
    let run = |mode: ExecutionMode, edit: &dyn Fn(&mut CandidateRecordWire, &CandidateId)| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.mode = mode;
        edit(&mut case.records[0], &id);
        case.run().unwrap().0
    };
    let shadow_ordered = |record: &mut CandidateRecordWire, id: &CandidateId| {
        record.entry = Some(EntryState::OrderPending);
        record.order = Some(OrderMark {
            intent_id: entry_intent_id(id, at),
            at_ns: at,
        });
    };
    let shadow_refused = |record: &mut CandidateRecordWire, _: &CandidateId| {
        record.entry = Some(EntryState::Watch);
    };
    for (what, edit) in [
        (
            "ordered",
            &shadow_ordered as &dyn Fn(&mut CandidateRecordWire, &CandidateId),
        ),
        ("refused", &shadow_refused),
    ] {
        let paper = run(ExecutionMode::Paper, edit);
        assert_eq!(paper.plans.len(), 1, "{what}: {:?}", paper.skipped);
        assert!(
            paper.plans[0].intents[0]
                .intent_id()
                .as_str()
                .ends_with(&format!("#{ACCOUNT}")),
            "{what}: the paper account's own intent, {}",
            paper.plans[0].intents[0].intent_id()
        );
        let shadow = run(ExecutionMode::Shadow, edit);
        assert!(shadow.plans.is_empty(), "{what}");
        assert_eq!(shadow.skipped.len(), 1, "{what}");
    }
}

/// Every refused trigger writes its row. Releasing a refused trigger stores
/// the refusal's code as the candidate's why_not marker, and the kernel
/// clears that marker when the entry triggers again, so a trigger refused on
/// a later tick is a new decision with a row of its own — and a record that
/// still carries the refusal's code is refused with its row all the same.
#[test]
fn every_refused_trigger_writes_its_row() {
    let run = |at: i64, marker: Option<&str>| {
        let mut case = Case::new(at);
        let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.account.kill = KillView::Engaged;
        case.records[0].last_why_not = marker.map(str::to_string);
        let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
        (case, id, row)
    };
    let first = kst(10, 0, 0);
    let (case, id, row) = run(first, None);
    assert_eq!(row.decided_at_ns(), first);
    // The runner applies the release: WATCH, the refusal's code as marker.
    let mut registry = case.registry();
    registry
        .release_trigger(&id, first, NoTradeReason::SafetyDeny.code())
        .expect("the trigger is released");
    let released = registry.get(&id).expect("the record");
    assert_eq!(released.entry(), Some(EntryState::Watch));
    assert_eq!(released.last_why_not(), Some("SAFETY_DENY"));

    let later = kst(10, 5, 0);
    let (_, _, again) = run(later, None);
    assert_eq!(again.decided_at_ns(), later);
    let (_, _, marked) = run(later, Some("SAFETY_DENY"));
    assert_eq!(marked, again, "the marker changes nothing");
}

/// Rows cite the read set the trigger decided on, then the account snapshot,
/// under the draft's package pin, decided at the instant.
#[test]
fn rows_cite_the_trigger_read_set_and_the_account() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.account.paused = true;
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    let refs = row.evidence_refs();
    assert!(refs[0].starts_with("read_set:"), "{refs:?}");
    assert_eq!(
        refs[1],
        case.drafts[0].decision.market_fact_ids()[0].as_str()
    );
    assert_eq!(refs[2], format!("account:{ACCOUNT}@{REVISION}"));
    assert_eq!(refs.len(), 3);
    assert_eq!(row.decided_at_ns(), at);
    assert_eq!(row.strategy_package().package_hash(), package_hash());
    assert_eq!(row.strategy_package().strategy_package_id(), S04);
}

// ── restart ─────────────────────────────────────────────────────────────────

/// A restarted runner planning the same tick from its snapshot — the
/// registry restored from its wire records, the same account and facts —
/// decides the same batch, byte for byte.
#[test]
fn a_restart_plans_the_same_batch() {
    let at = at_default();
    let mut case = Case::new(at);
    case.account = account(700_000, 0, &[("KRX:999999", 9_300_000)]);
    case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    case.add(
        "KRX:035420",
        "BASE",
        Geometry {
            target: Some(11_499),
            ..BASE_GEOMETRY
        },
    );
    let continuous = case.run().unwrap();
    let restored = CandidateRegistry::restore(case.registry().records()).unwrap();
    let drafts: Vec<EntryIntentDraft> = case.drafts.clone();
    let restarted = case.run_with(&drafts, &restored).unwrap();
    assert_eq!(continuous, restarted);
    assert_eq!(
        serde_json::to_string(&continuous.0.plans).unwrap(),
        serde_json::to_string(&restarted.0.plans).unwrap()
    );
}

// ── one draft's refusal, and the runner's contract ─────────────────────────

/// A draft this planner cannot order is that draft's refusal, never the
/// batch's: an ACC trigger (`TARGET_WEIGHT`, `STRATEGY.md` §7-2) between two
/// S04 triggers is sized and refused `SAFETY_DENY` `ACCUMULATE_UNMANAGED`
/// with its row and released, and both S04 triggers plan exactly as they
/// would alone.
#[test]
fn a_draft_the_planner_cannot_order_is_refused_beside_plannable_ones() {
    let at = at_default();
    let mut case = Case::new(at);
    case.activate_acc(None);
    let first = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let acc = case.add_id(acc_candidate("KRX:000660"), STOPLESS);
    case.facts("KRX:000660").hidden_gem_grade = Some(Grade::A);
    let last = case.add("KRX:035420", "BASE", BASE_GEOMETRY);
    let (batch, seq) = case.run().expect("the batch plans");

    assert_eq!(
        intents(&batch),
        [entry_intent_id(&first, at), entry_intent_id(&last, at)]
    );
    for plan in &batch.plans {
        assert_eq!(plan.intents[0].qty().raw(), 62, "sized as alone");
        assert_eq!(plan.fee_budget, money(157));
    }
    assert_eq!(
        batch.directives,
        vec![
            ordered(&first, at),
            release(&acc, NoTradeReason::SafetyDeny),
            ordered(&last, at)
        ]
    );
    let [row] = batch.no_trades.as_slice() else {
        panic!("one row: {:?}", batch.no_trades);
    };
    assert_eq!(row.candidate_id(), &acc);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(row.reasons(), [NoTradeReason::SafetyDeny]);
    assert_eq!(row.strategy_package().strategy_package_id(), ACC);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("ACCUMULATE_UNMANAGED: tranche 1/12 sized 12 at limit 10000"),
        "{:?}",
        row.missing_condition()
    );
    let grants = &batch.allocation.as_ref().unwrap().record.grants;
    assert_eq!(
        grants.len(),
        2,
        "the refused draft never reaches arbitration"
    );
    assert_eq!(seq, case.seq + 4);
}

/// A draft spoiled one way, added beside a healthy S04 trigger.
struct Spoiled {
    /// What the refused row's condition contains.
    word: &'static str,
    reason: NoTradeReason,
    quality: Quality,
    add: fn(&mut Case) -> CandidateId,
}

/// Each condition of one draft's own package or data refuses that draft —
/// its row, its release — while the healthy trigger beside it plans: a
/// package sized by `FIXED_NOTIONAL`, a risk budget with no rate, no facts,
/// another market's facts, an ADV off the account's scale, a negative ADV, a
/// chase limit that leaves `i64`.
#[test]
fn each_condition_of_one_draft_refuses_only_that_draft() {
    let at = at_default();
    let spoiled = [
        Spoiled {
            word: "UNSUPPORTED_CAPITAL_POLICY: ACC_HIDDEN_GEM sizes by FIXED_NOTIONAL",
            reason: NoTradeReason::SafetyDeny,
            quality: Quality::Healthy,
            add: |case| {
                case.activate_acc(Some(
                    CapitalPolicy::fixed_notional("FIXED_1M_V1").expect("policy"),
                ));
                case.add_id(acc_candidate("KRX:000660"), STOPLESS)
            },
        },
        Spoiled {
            word: "UNSUPPORTED_RISK_BUDGET: NAV_RISK_1PCT_V1 of ACC_HIDDEN_GEM",
            reason: NoTradeReason::SafetyDeny,
            quality: Quality::Healthy,
            add: |case| {
                case.activate_acc(Some(
                    CapitalPolicy::risk_based(
                        "NAV_RISK_1PCT_V1",
                        "SWING_3_TRANCHE_V1",
                        "STRUCTURAL_INVALIDATION_V1",
                    )
                    .expect("policy"),
                ));
                case.add_id(acc_candidate("KRX:000660"), BASE_GEOMETRY)
            },
        },
        Spoiled {
            word: "no market facts for KRX:000660",
            reason: NoTradeReason::DataNotReady,
            quality: Quality::Missing,
            add: |case| {
                let id = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
                case.market.instruments.remove("KRX:000660");
                id
            },
        },
        Spoiled {
            word: "MARKET_MISMATCH",
            reason: NoTradeReason::DataNotReady,
            quality: Quality::Unsupported,
            add: |case| {
                let id = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
                case.facts("KRX:000660").market = MarketId::Us;
                id
            },
        },
        Spoiled {
            word: "SCALE_MISMATCH",
            reason: NoTradeReason::DataNotReady,
            quality: Quality::Unsupported,
            add: |case| {
                let id = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
                case.facts("KRX:000660").adv_turnover =
                    Some(Money::new(100_000_000, 2).expect("money"));
                id
            },
        },
        Spoiled {
            word: "ADV -1 of KRX:000660 is negative",
            reason: NoTradeReason::DataNotReady,
            quality: Quality::Conflicted,
            add: |case| {
                let id = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
                case.facts("KRX:000660").adv_turnover = Some(money(-1));
                id
            },
        },
        Spoiled {
            word: "the BREAKOUT chase limit of entry 9000000000000000000 cannot be placed",
            reason: NoTradeReason::SafetyDeny,
            quality: Quality::Healthy,
            add: |case| {
                let entry = 9_000_000_000_000_000_000;
                case.add(
                    "KRX:000660",
                    "BASE",
                    Geometry {
                        entry,
                        stop: Some(entry - 500),
                        target: None,
                    },
                )
            },
        },
    ];
    for spoil in spoiled {
        let word = spoil.word;
        let mut case = Case::new(at);
        let healthy = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        let refused = (spoil.add)(&mut case);
        let (batch, seq) = case
            .run()
            .unwrap_or_else(|error| panic!("{word}: the batch plans: {error}"));
        assert_eq!(intents(&batch), [entry_intent_id(&healthy, at)], "{word}");
        assert_eq!(
            batch.directives,
            vec![ordered(&healthy, at), release(&refused, spoil.reason)],
            "{word}"
        );
        let [row] = batch.no_trades.as_slice() else {
            panic!("{word}: one row: {:?}", batch.no_trades);
        };
        assert_eq!(row.candidate_id(), &refused, "{word}");
        assert_eq!(row.counterfactual(), Counterfactual::Policy, "{word}");
        assert_eq!(row.reasons(), [spoil.reason], "{word}");
        assert_eq!(row.data_quality(), spoil.quality, "{word}");
        assert!(
            row.missing_condition().unwrap().contains(word),
            "{word}: {:?}",
            row.missing_condition()
        );
        assert_eq!(seq, case.seq + 2, "{word}: only the healthy draft's links");
    }
}

/// Breaks of the runner's contract refuse the whole batch, nothing planned
/// and the cursor untouched — no later tick could cure them: a pin naming
/// another package hash, a package the active set does not hold, a mode that
/// may not hand an order off, a draft decided after the instant, a cursor
/// behind the drafts' links, one candidate twice, a snapshot of another
/// account, another market's fees, a quote tolerance that is not positive.
#[test]
fn contract_breaks_refuse_the_whole_batch() {
    let at = at_default();
    let fails = |case: &Case, code: &str| {
        let registry = case.registry();
        let mut seq = case.seq;
        let error = case
            .plan(&case.drafts, &registry, &mut seq)
            .expect_err("refused");
        assert_eq!(error.code(), code, "{error}");
        assert_eq!(seq, case.seq, "the cursor is untouched");
    };
    let base = || {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case
    };

    let mut pinned = base();
    pinned.drafts[0].pin = PositionPin::new(
        S04.to_string(),
        "c".repeat(64),
        VERSION.to_string(),
        pinned.drafts[0].scenario.scenario_id().to_string(),
        1,
        VERSION.to_string(),
        pinned.drafts[0].pin.entry_decision_id().to_string(),
        S04.to_string(),
    )
    .unwrap();
    fails(&pinned, "PACKAGE_MISMATCH");
    let mut absent = base();
    absent.active.members.clear();
    fails(&absent, "PACKAGE_MISMATCH");

    let mut production = base();
    production.mode = ExecutionMode::ProductionLive;
    fails(&production, "UNSUPPORTED_MODE");
    // A live account's plans (STAGE-BOUNDARIES §9-1): planned as a paper account's, its
    // intent carrying the account's suffix; whether it is sent stays execd's.
    let mut live = base();
    live.mode = ExecutionMode::LimitedLive;
    let id = candidate("KRX:005930", "BASE");
    let batch = live.ok();
    assert_eq!(
        intents(&batch),
        [format!("{}#{ACCOUNT}", entry_intent_id(&id, at))]
    );
    // Its lot is kept in the AUTO_LIVE book (lead 6e decision 2); a Shadow account's in SHADOW.
    let book = |batch: &PlanBatch| {
        batch.plans[0].intents[0]
            .provenance()
            .map(|provenance| (provenance.book, provenance.actor))
    };
    assert_eq!(
        book(&batch),
        Some((
            stock_domain::human::EconomicBook::AutoLive,
            stock_domain::human::ActionActor::Auto
        ))
    );
    assert_eq!(
        book(&base().ok()),
        Some((
            stock_domain::human::EconomicBook::Shadow,
            stock_domain::human::ActionActor::Auto
        ))
    );

    // A draft decided after the tick it is planned on. One decided before it
    // is no break since lead 46 2026-10-13: a trigger held for its broker
    // truth, planned under its own instant
    // (`a_trigger_held_for_its_truth_plans_under_its_own_instant`).
    let mut ahead = base();
    ahead.at -= 1;
    fails(&ahead, "DRAFT_MALFORMED");
    let mut behind = base();
    behind.seq -= 1;
    fails(&behind, "SEQ_REGRESSION");
    let mut twice = base();
    twice.drafts.push(twice.drafts[0].clone());
    fails(&twice, "DRAFT_MALFORMED");

    let mut foreign = base();
    foreign.account.snapshot = AccountSnapshot::new(
        AccountId::new("KR-ACCT-2").unwrap(),
        REVISION,
        money(10_000_000),
        money(0),
        Vec::new(),
    )
    .unwrap();
    fails(&foreign, "ACCOUNT_CONTRACT");
    let mut us_fees = base();
    us_fees.policy.fees = FeeSchedule::Us(UsCostModel::default_2026().unwrap());
    fails(&us_fees, "ACCOUNT_CONTRACT");

    let mut blind = base();
    blind.policy.quote_max_age_ns = 0;
    fails(&blind, "POLICY_CONTRACT");
    for tolerance in [0, -1] {
        let error = PlanPolicy::v1(kr_fees(), tolerance).expect_err("refused");
        assert_eq!(error.code(), "POLICY_CONTRACT", "{tolerance}");
    }
    assert_eq!(PlanPolicy::v1(kr_fees(), 1).unwrap().quote_max_age_ns, 1);
}

/// Lead 46 2026-10-13 (`runner.rs` `hold_for_truth`): a trigger held for its
/// broker truth is planned on a later tick as it was drafted, under its own
/// instant — the intent the record's trigger names, which a restarted runner
/// finds it by — and is skipped `STALE_DRAFT` once the record no longer
/// states that trigger.
#[test]
fn a_trigger_held_for_its_truth_plans_under_its_own_instant() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.at = at + 1;
    let (batch, _) = case.run().unwrap();
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&id, at)],
        "the trigger's instant, not the tick's"
    );
    case.records[0].last_step_at_ns = Some(at + 1);
    let (batch, seq) = case.run().unwrap();
    assert!(batch.plans.is_empty(), "{batch:?}");
    assert_eq!(batch.skipped[0].code, "STALE_DRAFT");
    assert_eq!(seq, case.seq);
}

/// The runtime's read seam maps onto the planner's account: free cash, the
/// hard reservations as pending exposure, each held instrument at its cost
/// basis in the sector the facts name, every gate as read.
#[test]
fn the_capital_view_maps_onto_the_planner_account() {
    let at = at_default();
    let mut market = PlanMarket::default();
    let mut held = facts(at);
    held.sector = Some(SectorId::new("SEMICONDUCTOR").unwrap());
    market.instruments.insert("KRX:000660".to_string(), held);
    let view = CapitalView {
        account_id: ACCOUNT.to_string(),
        market: MarketId::Kr,
        scale: 0,
        opening: money(10_000_000),
        cash_available: money(6_000_000),
        hard_reserved: money(1_000_000),
        deployed: money(3_000_000),
        open_fee_basis: money(0),
        realized_pnl: money(0),
        deployed_by_instrument: BTreeMap::from([
            ("KRX:000660".to_string(), money(2_000_000)),
            ("KRX:005380".to_string(), money(1_000_000)),
        ]),
        pending_buy_by_instrument: BTreeMap::from([("KRX:035420".to_string(), money(1_000_000))]),
        account_revision: 12,
        kill: KillView::Unreadable,
        paused: true,
        clock_blocks_new_risk: true,
        draining: false,
        fresh_instruments: BTreeSet::from(["KRX:005930".to_string()]),
        broker_truth: Default::default(),
        broker_equity: None,
        occupied_instruments: BTreeSet::from([
            "KRX:000660".to_string(),
            "KRX:005380".to_string(),
            "KRX:035420".to_string(),
        ]),
        registered_intents: BTreeSet::from(["buy:x".to_string()]),
        kill_scopes: Default::default(),
    };
    let account = PlanAccount::from_view(&view, &market).unwrap();
    assert_eq!(
        account.account,
        AccountKey::new(ACCOUNT, MarketId::Kr).unwrap()
    );
    assert_eq!(account.snapshot.snapshot_revision(), 12);
    assert_eq!(account.snapshot.cash_available(), money(6_000_000));
    assert_eq!(account.snapshot.pending_exposure(), money(1_000_000));
    assert_eq!(account.snapshot.capital_base().unwrap(), money(10_000_000));
    let sectors: Vec<(&str, &str)> = account
        .snapshot
        .positions()
        .iter()
        .map(|p| (p.instrument().as_str(), p.sector().as_str()))
        .collect();
    assert_eq!(
        sectors,
        [
            ("KRX:000660", "SEMICONDUCTOR"),
            ("KRX:005380", UNCLASSIFIED_SECTOR)
        ]
    );
    assert_eq!(account.kill, KillView::Unreadable);
    assert!(account.paused && account.clock_blocks_new_risk && !account.draining);
    assert_eq!(account.occupied_instruments, view.occupied_instruments);
    assert_eq!(account.registered_intents, view.registered_intents);

    // Lead 46 2026-10-13: the capital base is the NAV — a holding at its
    // market value where the runner has a mark, at cost (named) where it
    // never had a price; the mark's source, price and age are evidence.
    let marks = BTreeMap::from([(
        "KRX:000660".to_string(),
        MarkedHolding {
            value: money(2_500_000),
            mark: price(125_000),
            source: "TRADE",
            as_of_ns: 1_000,
        },
    )]);
    let marked = PlanAccount::from_view_marked(&view, &market, &marks, 4_000).unwrap();
    assert_eq!(
        marked.snapshot.capital_base().unwrap(),
        money(6_000_000 + 1_000_000 + 2_500_000 + 1_000_000)
    );
    assert_eq!(
        marked.capital_base_evidence,
        [
            "capital_base_mark:KRX:000660:TRADE:125000@0:age_ns=3000".to_string(),
            format!("{CAPITAL_BASE_AT_COST}:KRX:005380"),
        ]
    );
    // Without marks every holding is at cost, and each says so.
    assert_eq!(
        account.capital_base_evidence,
        [
            format!("{CAPITAL_BASE_AT_COST}:KRX:000660"),
            format!("{CAPITAL_BASE_AT_COST}:KRX:005380"),
        ]
    );
}

// ── the durable seam ────────────────────────────────────────────────────────

/// A one-won book at 1 029 / 1 030 as of `at`.
fn book(at: i64) -> PreflightQuote {
    PreflightQuote::new(
        price(1_029),
        price(1_030),
        Qty::new(1_000, 0).unwrap(),
        Qty::new(1_000, 0).unwrap(),
        at,
        Quality::Healthy,
    )
    .unwrap()
}

/// Reconciles `instrument` for the World's KR account at the current step.
fn reconcile(world: &mut world::World, instrument: &str) {
    let now = world.tick();
    let observation = ReconcileObservation {
        observation_id: format!("obs-{instrument}-{}", now.unix_ns),
        account_id: world::ACCOUNT_KR.to_string(),
        instrument_id: stock_domain::instrument::InstrumentId::new(instrument).unwrap(),
        observed_at_ns: now.unix_ns,
        valid_until_ns: now.unix_ns + NS,
        position_qty: Some(Qty::new(0, 0).unwrap()),
        orders: Vec::new(),
        scope: ObservationScope::AllOrders,
    };
    world.execd().reconcile_execution(observation, now).unwrap();
    world.pump();
}

/// The planner's batch commits as one tick through the public `HostService`:
/// the tick is numbered after the last recorded one, both plans are admitted
/// against the one revision they carry, the capital they reserve is what was
/// requested, the links and the allocation are written, and the writer is not
/// fenced. Then a single plan through `submit_execution_plan` is admitted the
/// same way.
///
/// The session fact is injected as the runner would inject it; the calendar
/// boundary is pinned by `new_risk_enters_only_in_the_regular_session`.
#[test]
fn the_batch_commits_through_the_host_without_fencing_it() {
    let mut world = world::World::new();
    world.initialize(&world::kr());
    let instruments = ["KR:005930", "KR:000660"];
    for instrument in instruments {
        reconcile(&mut world, instrument);
    }
    let now = world.tick();
    let at = now.unix_ns;
    let view = world.runtime().capital_view(&world::kr(), now).unwrap();
    let revision = view.account_revision;

    let mut case = Case::new(at);
    // Entry 1 000, stop 950, no target: limit 1 030, risk 80 (7.8 % of the
    // limit), qty = floor(10 000 000 × 50 / (10 000 × 80)) = 625,
    // fee = ceil(625 × 1 030 × 0.00015) + 624 = ceil(96.5625) + 624 = 721.
    let geometry = Geometry {
        entry: 1_000,
        stop: Some(950),
        target: None,
    };
    let ids: Vec<CandidateId> = instruments
        .iter()
        .map(|instrument| case.add(instrument, "BASE", geometry))
        .collect();
    for instrument in instruments {
        let facts = case.facts(instrument);
        facts.quote = Some(book(at));
        facts.last_market_event_ns = Some(at);
    }
    case.account = PlanAccount::from_view(&view, &case.market).unwrap();
    let (batch, seq) = case.run().unwrap();
    assert_eq!(batch.plans.len(), 2);
    for plan in &batch.plans {
        assert_eq!(plan.expected_account_revision, revision);
        assert_eq!(plan.intents[0].qty().raw(), 625);
        assert_eq!(plan.fee_budget, money(721));
    }

    let tick_seq = world
        .runtime()
        .runner_state()
        .expect("the runner state reads")
        .last_tick_seq
        + 1;
    let commit = TickCommit {
        tick_seq,
        issued_seq: seq,
        allocations: batch.allocation.clone().into_iter().collect(),
        plans: batch.plans.clone(),
        ..TickCommit::default()
    };
    let now = world.tick();
    let receipt = world
        .runtime()
        .commit_tick(commit, ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("the planned tick commits");
    assert_eq!(receipt.tick_seq, tick_seq);
    assert!(!receipt.replayed);
    let intents: Vec<String> = ids.iter().map(|id| entry_intent_id(id, at)).collect();
    assert_eq!(receipt.admitted, intents);
    let order_links: Vec<&str> = batch
        .links
        .iter()
        .filter(|link| link.item.kind() == StepKind::OrderIntent)
        .map(|link| link.item.id())
        .collect();
    assert_eq!(
        receipt.admitted, order_links,
        "order() submits under the ORDER_INTENT link's item id"
    );
    assert_eq!(receipt.issued_seq, seq);
    assert!(!world.runtime().snapshot().fenced);

    let now = world.now();
    let after = world.runtime().capital_view(&world::kr(), now).unwrap();
    let requested = 2 * (625 * 1_030 + 721);
    assert_eq!(after.hard_reserved, money(requested));
    assert_eq!(after.cash_available, money(world::OPENING - requested));
    assert_eq!(after.account_revision, revision + 2);
    for intent in &intents {
        assert!(after.registered_intents.contains(intent));
    }
    world.pump();
    assert_eq!(
        world.count(
            stock_runtime::lifecycle::ServiceKind::Execd,
            "SELECT count(*) FROM execution_intents"
        ),
        2,
        "execd received both intents"
    );

    // One more trigger, planned on the new picture and submitted alone.
    reconcile(&mut world, "KR:035720");
    let now = world.tick();
    let at = now.unix_ns;
    let view = world.runtime().capital_view(&world::kr(), now).unwrap();
    let mut single = Case::new(at);
    single.seq = seq;
    let id = single.add("KR:035720", "BASE", geometry);
    single.facts("KR:035720").quote = Some(book(at));
    single.facts("KR:035720").last_market_event_ns = Some(at);
    single.account = PlanAccount::from_view(&view, &single.market).unwrap();
    let (planned, _) = single.run().unwrap();
    let [plan] = planned.plans.as_slice() else {
        panic!("one plan: {planned:?}");
    };
    let now = world.tick();
    let submitted = world
        .runtime()
        .submit_execution_plan(plan.clone(), ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("the planned intent is admitted");
    assert_eq!(submitted, entry_intent_id(&id, at));
    let order = planned
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::OrderIntent)
        .expect("the plan's order link");
    assert_eq!(submitted, order.item.id());
    assert!(!world.runtime().snapshot().fenced);
}

// ── ACCUMULATE (TARGET_WEIGHT, 대표님 확정 2026-09-27) ──────────────────────

/// ACC's first tranche on the 10 000 000 account, by hand (`STRATEGY.md` §7-2):
///
/// ```text
/// target    = 10 000 000 × 1 000 bp = 1 000 000       scheduled = floor(/12) = 83 333
/// limit     = tick_floor(10 000) = 10 000               no chase
/// grade A   = × 1.5 → 124 999 → 12 shares             grade B = 83 333 → 8 shares
/// ```
///
/// Sized within the caps, then refused `ACCUMULATE_UNMANAGED`: no plan, no
/// reservation, no link — ACCUMULATE lots are not managed yet.
#[test]
fn an_accumulate_first_tranche_is_sized_within_the_caps_and_never_ordered() {
    let at = at_default();
    let acc_case = |grade: Option<Grade>| {
        let mut case = Case::new(at);
        case.activate_acc(None);
        let id = case.add_id(acc_candidate("KRX:000660"), STOPLESS);
        case.facts("KRX:000660").hidden_gem_grade = grade;
        (case, id)
    };
    let condition = |row: &NoTradeRecord| row.missing_condition().unwrap().to_string();

    let (case, id) = acc_case(Some(Grade::A));
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    let text = condition(&row);
    assert!(
        text.starts_with(
            "ACCUMULATE_UNMANAGED: tranche 1/12 sized 12 at limit 10000 (target 1000000"
        ),
        "{text}"
    );
    assert!(text.contains("scheduled 83333"), "{text}");
    assert!(text.contains("= 1500000 ppm"), "{text}");

    let (case, id) = acc_case(Some(Grade::B));
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(text.contains("sized 8 at limit 10000"), "{text}");

    // No decided grade: not ready. Grade C: no entry.
    let (case, id) = acc_case(None);
    let text = condition(&assert_refused(&case, &id, NoTradeReason::DataNotReady));
    assert!(text.starts_with("HIDDEN_GEM.GRADE of KRX:000660"), "{text}");
    let (case, id) = acc_case(Some(Grade::C));
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(text.contains("등급 C"), "{text}");

    // ADV 1 %: 5 000 000 → 50 000 → 5 shares, clipped; 900 000 → below one.
    let (mut case, id) = acc_case(Some(Grade::A));
    case.facts("KRX:000660").adv_turnover = Some(money(5_000_000));
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(text.contains("sized 5 at limit 10000"), "{text}");
    assert!(text.contains("ADV-clipped"), "{text}");
    let (mut case, id) = acc_case(Some(Grade::A));
    case.facts("KRX:000660").adv_turnover = Some(money(900_000));
    assert_refused(&case, &id, NoTradeReason::LiquidityDeny);

    // No spread gate (decision h, 정민님 2026-10-13 03:0x): a 100 bp book is
    // sized as the tight one, 12 shares, and refused only as unmanaged.
    let (mut case, id) = acc_case(Some(Grade::A));
    case.facts("KRX:000660").quote = Some(
        PreflightQuote::new(
            price(10_000),
            price(10_100),
            Qty::new(1_000, 0).expect("qty"),
            Qty::new(1_000, 0).expect("qty"),
            at - NS,
            Quality::Healthy,
        )
        .expect("quote"),
    );
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(
        text.starts_with("ACCUMULATE_UNMANAGED: tranche 1/12 sized 12 at limit 10000"),
        "{text}"
    );

    // Four other names at 9 % each (36 % above 5 %): a first tranche is at
    // most 1/12 × 10 % × 2.0 = 1.67 % of capital, so it never crosses 5 % and
    // neither cap binds (the kernel's goldens clip later tranches): still 12.
    let (mut case, id) = acc_case(Some(Grade::A));
    case.account = account(
        6_400_000,
        0,
        &[
            ("KRX:000001", 900_000),
            ("KRX:000002", 900_000),
            ("KRX:000003", 900_000),
            ("KRX:000004", 900_000),
        ],
    );
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(text.contains("sized 12 at limit 10000"), "{text}");
    assert!(!text.contains("cap-clipped"), "{text}");

    // An accumulation plan the planner does not know.
    let mut case = Case::new(at);
    case.activate_acc(Some(
        CapitalPolicy::target_weight(1_000, "EQUAL_4_TRANCHE_V9").expect("policy"),
    ));
    let id = case.add_id(acc_candidate("KRX:000660"), STOPLESS);
    case.facts("KRX:000660").hidden_gem_grade = Some(Grade::A);
    let text = condition(&assert_refused(&case, &id, NoTradeReason::SafetyDeny));
    assert!(
        text.starts_with("UNSUPPORTED_ACCUMULATION_PLAN: EQUAL_4_TRANCHE_V9"),
        "{text}"
    );
}

// ── setup packages: entries and the capital priority (STR-31 WP-D) ─────────

/// The repository's capital priority table (`plan/impl/STR-31-setups.md` §5,
/// the L2 job's). The tests read a pair's rank, value, source and status from
/// its row, so a re-measured table changes no test.
fn priority_table() -> SetupPriorityTable {
    SetupPriorityTable::parse(include_bytes!(
        "../../../strategies/capital/setup_priority.v1.json"
    ))
    .expect("the repository's table")
}

/// An S03S 1.1.0 candidate of `setup` on timing `short` (`T4`, `T5`).
fn setup_candidate(instrument: &str, setup: &str, short: &str) -> CandidateId {
    CandidateId::new(
        instrument,
        S03S,
        S03S_VERSION,
        &format!("D1_SETUP_{setup}_{short}"),
        Horizon::Days,
        1,
    )
    .expect("candidate id")
}

/// S03S active beside S04, the repository's table pinned.
fn setup_case(at: i64) -> Case {
    let mut case = Case::new(at);
    case.active
        .members
        .insert(S03S.to_string(), member(S03S, None));
    case.setup_table = Some(priority_table());
    case
}

/// The row of `setup` on `timing` in S03S 1.1.0.
fn s03s_row(setup: &str, timing: Timing) -> PriorityRow {
    priority_table()
        .row("S03S_SWING_PULLBACK_BUY@1.1.0", setup, timing)
        .cloned()
        .expect("the table ranks the pair")
}

/// The capital link of `id` in `batch`.
fn capital_of<'a>(batch: &'a PlanBatch, id: &CandidateId, at: i64) -> &'a TapeLink {
    let wanted = format!("capital:{id}@{at}");
    capital_links(batch)
        .into_iter()
        .find(|link| link.item.id() == wanted)
        .unwrap_or_else(|| panic!("no capital link {wanted}"))
}

/// Lead 46 L5 (was STR-31 §5's rank order): one tick's setup requests are judged and
/// arbitrated by grade, score, then the entry key — two PB-PULL cards of the same grade and
/// score go in entry-key order, D1 (the earlier) first though the table ranks C2 first —
/// under keys minted in that order, and each capital link still states the pair's row.
#[test]
fn equal_cards_go_by_the_entry_key_and_state_their_row() {
    let at = at_default();
    let mut case = setup_case(at);
    // D1 triggered first (the earlier entry key), C2 second.
    let d1 = case.add_id(
        setup_candidate("KRX:000660", "D1_BOX_BOTTOM", "T4"),
        BASE_GEOMETRY,
    );
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let (c2_row, d1_row) = (
        s03s_row("C2_EMA21_PULLBACK", Timing::LimitAtLine),
        s03s_row("D1_BOX_BOTTOM", Timing::LimitAtLine),
    );
    assert!(c2_row.rank < d1_row.rank, "the table ranks C2 first");
    let (batch, seq) = case.run().expect("plans");

    let order: Vec<String> = capital_links(&batch)
        .iter()
        .map(|link| link.item.id().to_string())
        .collect();
    let (c2_card, d1_card) = (
        numbers(capital_of(&batch, &c2, at)),
        numbers(capital_of(&batch, &d1, at)),
    );
    assert_eq!(
        c2_card["score_ppm"], d1_card["score_ppm"],
        "the same score on the same geometry and facts"
    );
    assert_eq!(
        order,
        [format!("capital:{d1}@{at}"), format!("capital:{c2}@{at}")],
        "the entry keys' order, not the table's rank (L5)"
    );
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&d1, at), entry_intent_id(&c2, at)]
    );
    // Two arbitration keys minted beside the four links.
    assert_eq!(seq, case.seq + 2 + 4);
    let c2_numbers = numbers(capital_of(&batch, &c2, at));
    assert_eq!(c2_numbers["capital_rank"], (i128::from(c2_row.rank), 0));
    assert_eq!(
        c2_numbers["capital_value_ppm"],
        (i128::from(c2_row.value_ppm), 0)
    );
    assert_eq!(c2_numbers[c2_row.source.link_label()], (1, 0));
    assert_eq!(
        c2_numbers.contains_key("measurement_insufficient"),
        c2_row.status != PriorityStatus::Measured
    );
    assert_eq!(
        c2_numbers["setup_cap"],
        (i128::from(c2_row.max_concurrent), 0)
    );
    assert_eq!(c2_numbers["setup_open"], (0, 0));
    assert!(!c2_numbers.contains_key("priority_row_missing"));

    // Both kinds of row, whatever the repository's table measured: C2's row
    // made PREREGISTERED (unmeasured) states that source and
    // `measurement_insufficient`.
    let bytes = include_bytes!("../../../strategies/capital/setup_priority.v1.json");
    let mut document: serde_json::Value = serde_json::from_slice(bytes).expect("json");
    for row in document["rows"].as_array_mut().expect("rows") {
        if row["setup"] == "C2_EMA21_PULLBACK" {
            row["source"] = serde_json::Value::from("PREREGISTERED");
            row["status"] = serde_json::Value::from("MEASUREMENT_INSUFFICIENT");
            row["measurement"] = serde_json::Value::Null;
        }
    }
    case.setup_table =
        Some(SetupPriorityTable::from_value(&document, &"0".repeat(64)).expect("the table"));
    let batch = case.ok();
    let c2_numbers = numbers(capital_of(&batch, &c2, at));
    assert_eq!(c2_numbers["capital_source_preregistered"], (1, 0));
    assert_eq!(c2_numbers["measurement_insufficient"], (1, 0));
    assert!(!c2_numbers.contains_key("capital_source_research_l2"));
}

/// STR-31 §4: a T4 pair's order rests at its line `E` and never above it; a
/// T5 pair's chases up to its rule's archetype cap (pullback: 100 bp) — not
/// the Family's.
#[test]
fn a_t4_order_rests_at_its_line_and_a_t5_order_chases_its_rules_cap() {
    let at = at_default();
    let mut case = setup_case(at);
    let t4 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let t5 = case.add_id(
        setup_candidate("KRX:000660", "C5_H2_PULLBACK", "T5"),
        BASE_GEOMETRY,
    );
    let batch = case.ok();
    let limit_of = |id: &CandidateId| {
        batch
            .plans
            .iter()
            .find(|plan| plan.intents[0].intent_id().as_str() == entry_intent_id(id, at))
            .expect("planned")
            .intents[0]
            .limit()
    };
    assert_eq!(limit_of(&t4), Some(price(10_000)), "T4 rests at E");
    // tick_floor(10 000 × 1.01) = 10 100 (tick 10 in 5 000–20 000), not the
    // fixture Family's breakout 300 bp.
    assert_eq!(limit_of(&t5), Some(price(10_100)), "T5 chases 100 bp");
}

/// No per-pair concurrency cap (정민님 2026-10-13 03:0x, the account limits
/// alone arbitrate): a pair whose open lots already reach its row's
/// `max_concurrent` is planned all the same, its capital link stamped
/// `setup_cap_reached` beside `setup_cap` and `setup_open` — and the next
/// request is planned too, unstamped.
#[test]
fn setup_cap_reached_is_recorded_not_refused() {
    let at = at_default();
    let mut case = setup_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let d1 = case.add_id(
        setup_candidate("KRX:000660", "D1_BOX_BOTTOM", "T4"),
        BASE_GEOMETRY,
    );
    let cap = s03s_row("C2_EMA21_PULLBACK", Timing::LimitAtLine).max_concurrent;
    case.setup_open
        .insert(c2.structural_scope().to_string(), cap);
    let batch = case.ok();

    // The capital order: the same card, so the entry key — C2 (the earlier) first, then D1.
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&c2, at), entry_intent_id(&d1, at)]
    );
    assert!(batch.no_trades.is_empty(), "{:?}", batch.no_trades);
    assert_eq!(batch.directives, [ordered(&c2, at), ordered(&d1, at)]);
    let c2_numbers = numbers(capital_of(&batch, &c2, at));
    assert_eq!(c2_numbers["setup_cap"], (i128::from(cap), 0));
    assert_eq!(c2_numbers["setup_open"], (i128::from(cap), 0));
    assert_eq!(c2_numbers["setup_cap_reached"], (1, 0));
    assert!(c2_numbers["granted"].0 > 0, "granted");
    let d1_numbers = numbers(capital_of(&batch, &d1, at));
    assert_eq!(d1_numbers["setup_open"], (0, 0));
    assert!(!d1_numbers.contains_key("setup_cap_reached"));
}

/// STR-31 §5: a pair the table holds no row for is ordered as any other (lead 46 L5: grade,
/// score, then the entry key — C2, the earlier, first) and its capital link says
/// `priority_row_missing`.
#[test]
fn a_pair_without_a_row_is_ordered_as_any_other() {
    let at = at_default();
    let mut case = setup_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let d1 = case.add_id(
        setup_candidate("KRX:000660", "D1_BOX_BOTTOM", "T4"),
        BASE_GEOMETRY,
    );
    // The table without C2's row.
    let bytes = include_bytes!("../../../strategies/capital/setup_priority.v1.json");
    let mut document: serde_json::Value = serde_json::from_slice(bytes).expect("json");
    document["rows"]
        .as_array_mut()
        .expect("rows")
        .retain(|row| row["setup"] != "C2_EMA21_PULLBACK");
    case.setup_table =
        Some(SetupPriorityTable::from_value(&document, &"0".repeat(64)).expect("the table"));
    let batch = case.ok();

    assert_eq!(
        intents(&batch),
        [entry_intent_id(&c2, at), entry_intent_id(&d1, at)]
    );
    let c2_numbers = numbers(capital_of(&batch, &c2, at));
    assert_eq!(c2_numbers["priority_row_missing"], (1, 0));
    assert!(!c2_numbers.contains_key("capital_rank"));
}

/// STR-31 §2-1: one position per instrument holds for setup packages — a
/// second pair's signal on an instrument sized earlier in the batch is refused
/// by name, never dropped.
#[test]
fn a_second_pair_on_one_instrument_is_refused_by_name() {
    let at = at_default();
    let mut case = setup_case(at);
    // D1 triggered first; both cards are the same (one instrument, one geometry), so the
    // entry key judges D1 first (lead 46 L5 — the table's rank, C2 first, orders nothing) and
    // D1 takes the instrument.
    assert!(
        s03s_row("C2_EMA21_PULLBACK", Timing::LimitAtLine).rank
            < s03s_row("D1_BOX_BOTTOM", Timing::LimitAtLine).rank,
        "the table ranks C2 first"
    );
    let d1 = case.add_id(
        setup_candidate("KRX:005930", "D1_BOX_BOTTOM", "T4"),
        BASE_GEOMETRY,
    );
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let batch = case.ok();

    assert_eq!(intents(&batch), [entry_intent_id(&d1, at)]);
    let row = row_of(&batch, &c2);
    assert_eq!(row.reasons(), [NoTradeReason::SafetyDeny]);
    assert_eq!(
        row.missing_condition(),
        Some(
            format!("INSTRUMENT_TAKEN: KRX:005930 is sized earlier in this batch by {d1}").as_str()
        )
    );
    assert!(
        batch
            .directives
            .contains(&release(&c2, NoTradeReason::SafetyDeny))
    );
}

/// 정민님 2026-10-22: a new plan's hard stop is at least 1.0 D1 ATR under `E`. A C4 whose X sits
/// 50 under E (9 950) and whose structure stop is X − 0.5 ATR (9 750, ATR 400 read back from the
/// cushion) is planned at `E − ATR = 9 600` instead — the plan sized on it and the lot opened with
/// it (`entry_stops`):
///
/// ```text
/// legs     = ⌊9 975⌋₁₀ = 9 970, ⌊9 962⌋₁₀ = 9 960
/// Σ(p − H) = 400 + 370 + 360 = 1 130  →  q = ⌊50 000 / 1 130⌋ = 44 a tranche
/// ```
#[test]
fn a_structure_stop_inside_one_atr_is_floored_for_the_plan_and_the_lot() {
    let at = at_default();
    let mut case = setup_case(at);
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_750),
            target: None,
        },
        Some(9_950),
    );
    let batch = case.ok();
    let intent = entry_intent_id(&c4, at);
    assert_eq!(intents(&batch), std::slice::from_ref(&intent));
    assert_eq!(batch.entry_stops.get(&intent), Some(&price(9_600)));
    let order = &batch.plans[0].intents[0];
    assert_eq!(order.qty(), Qty::new(44, 0).expect("qty"));
}

/// STR-31 §4 "Ladders" (lead-signed: equal shares, STRATEGY.md:303): a C4
/// trigger is one plan of equal tranches at `E`, `⌊(E + X)/2⌋` and
/// `⌊X + (E − X)/4⌋` on the tick grid — the request its first tranche, a DAY
/// limit at `E`; the legs ride on its lot, the whole plan's 1R with them.
///
/// ```text
/// E = 10 000, X = 9 500, H = 9 300           width 700 / 10 000 = 7 % ≤ 8 %
/// legs     = 9 750, ⌊9 625⌋ on the 10 grid = 9 620, each above X
/// Σ(p − H) = 700 + 450 + 320 = 1 470       Σp = 29 370
/// 1R       = 10 000 000 × 50 bp = 50 000   (no target: × 1.0)
/// budget   = min(50 000, 3 000 000 × 1 470 / 29 370 = 150 153) = 50 000
/// q        = ⌊50 000 / 1 470⌋ = 34 a tranche, 102 in all
/// risk     = 34 × 1 470 = 49 980 ≤ 1R     notional = 34 × 29 370 = 998 580
/// entry    = 34 at 10 000: loss 34 × 700 = 23 800, fee ⌈51⌉ + 33 = 84
/// claim    = 34 × 9 750 + 34 × 9 620 = 658 580
/// ```
#[test]
fn a_support_zone_ladder_plans_equal_tranches_from_its_line() {
    let at = at_default();
    let mut case = setup_case(at);
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_300),
            target: None,
        },
        Some(9_500),
    );
    let batch = case.ok();

    let intent = entry_intent_id(&c4, at);
    assert_eq!(intents(&batch), std::slice::from_ref(&intent));
    assert_eq!(batch.directives, [ordered(&c4, at)]);
    let order = &batch.plans[0].intents[0];
    assert_eq!(order.limit(), Some(price(10_000)), "the first tranche at E");
    assert_eq!(order.qty(), Qty::new(34, 0).expect("qty"));
    let ladder = &batch.setup_ladders[&intent];
    assert_eq!(ladder.origin, LadderOrigin::Setup);
    assert_eq!(ladder.budget_1r, money(50_000), "the whole plan's 1R");
    let legs: Vec<(&str, RungKind, Price, Qty)> = ladder
        .rungs
        .iter()
        .map(|rung| (rung.id.as_str(), rung.kind, rung.price, rung.qty))
        .collect();
    let q = Qty::new(34, 0).expect("qty");
    assert_eq!(
        legs,
        [
            ("leg2", RungKind::Ladder, price(9_750), q),
            ("leg3", RungKind::Ladder, price(9_620), q),
        ]
    );
    let numbers = numbers(capital_of(&batch, &c4, at));
    for (label, raw) in [
        ("qty", 34),
        ("limit", 10_000),
        ("requested", 340_084),
        ("budget_1r", 50_000),
        ("x_line", 9_500),
        ("planned_qty", 102),
        ("planned_notional", 998_580),
        ("planned_risk", 49_980),
        ("conditional_claim", 658_580),
        ("planned_rungs_ladder", 2),
    ] {
        assert_eq!(numbers[label], (raw, 0), "{label}");
    }
    assert_eq!(numbers["final_mult"], (1_000_000, 6));
}

/// STR-31 §4: a ladder is planned between its scenario's `E` and `X`; a
/// scenario without `X` is refused `NO_INVALIDATION_LINE` — never sized as
/// one tranche — and a single-entry pair needs none.
#[test]
fn a_ladder_without_its_x_is_refused_by_name() {
    let at = at_default();
    let geometry = Geometry {
        entry: 10_000,
        stop: Some(9_300),
        target: None,
    };
    let mut case = setup_case(at);
    let c4 = case.add_id(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        geometry,
    );
    let row = assert_refused(&case, &c4, NoTradeReason::SafetyDeny);
    let condition = row.missing_condition().expect("a condition");
    assert!(
        condition.starts_with("NO_INVALIDATION_LINE:"),
        "{condition}"
    );

    // STR-31 v1.15 sec. 4: C3's ladder profile (S03S 1.1.0) is planned
    // between E and X as well - refused by name without X.
    let mut case = setup_case(at);
    let c3 = case.add_id(
        setup_candidate("KRX:005930", "C3_SMA50_FIRST_TOUCH", "T4"),
        geometry,
    );
    let row = assert_refused(&case, &c3, NoTradeReason::SafetyDeny);
    let condition = row.missing_condition().expect("a condition");
    assert!(
        condition.starts_with("NO_INVALIDATION_LINE:"),
        "{condition}"
    );

    // A plain T4 pair needs no X: one tranche at E.
    let mut case = setup_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        geometry,
    );
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&c2, at)]);
    assert!(batch.setup_ladders.is_empty(), "one tranche, no legs");
}

/// `strategy`'s member on the V2 ladder pin (`SWING_INVALIDATION_LADDER_V2`), its risk budget and
/// loss policies kept.
fn on_ladder_v2(strategy: &str) -> ActiveMember {
    let CapitalPolicy::RiskBased {
        risk_budget_policy_ref,
        loss_definition_ref,
        ..
    } = &package(strategy).compiled.frozen.ir.capital_policy
    else {
        panic!("{strategy} is RISK_BASED");
    };
    let v2 = CapitalPolicy::risk_based(
        risk_budget_policy_ref,
        X_MODEL_TRANCHE_V2,
        loss_definition_ref,
    )
    .expect("the V2 capital policy");
    member(strategy, Some(v2))
}

/// 2026-10-29 (정민님 "3차진입까지 내가 구현하라 했잖아", the lead's 05:2x order; 25 of the 38 lots
/// opened 10-26..28 planned no leg): a package pinning `SWING_INVALIDATION_LADDER_V2` stages
/// every entry — a plain T4 pair (C2, no setup ladder, no profile; the `buy:` path, where the
/// S04 breakouts, retests, springs and trend entries went without a leg) buys its first tranche
/// at `E` and lays its legs under it on the lot, as a setup ladder's ride:
///
/// ```text
/// E = 10 000, X = 9 500, H = 9 400            cushion 0.5 ATR → ATR = 100 / 0.5 = 200
/// legs (no frozen support: the ATR fallback, each ≥ 0.75 ATR = 150 under the tranche above)
///          leg2 = max(min(10 000 − 200, 10 000 − 150), X) = 9 800
///          leg3 = max(min(10 000 − 400, 9 800 − 150), X) = 9 600
/// weights  2 : 1 : 1   D = 2 × 600 + 400 + 200 = 1 800   S = 39 400
/// budget   = min(50 000, 3 000 000 × 1 800 / 39 400 = 137 055) = 50 000
/// q        = ⌊2 × 50 000 / 1 800⌋ = 55 · ⌊50 000 / 1 800⌋ = 27 · 27
/// risk     = 55 × 600 + 27 × 400 + 27 × 200 = 49 200 ≤ 1R
/// claim    = 27 × 9 800 + 27 × 9 600 = 523 800
/// ```
///
/// The same draft on the V1 pin is one tranche at `E` with no leg (its pin keeps its meaning).
#[test]
fn every_entry_on_the_v2_ladder_pin_is_staged_with_its_legs() {
    let at = at_default();
    let geometry = Geometry {
        entry: 10_000,
        stop: Some(9_400),
        target: None,
    };
    let mut case = setup_case(at);
    case.active
        .members
        .insert(S03S.to_string(), on_ladder_v2(S03S));
    let c2 = case.add_at_floor(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        geometry,
        Some(9_500),
    );
    let batch = case.ok();
    let intent = entry_intent_id(&c2, at);
    assert_eq!(intents(&batch), std::slice::from_ref(&intent));
    let order = &batch.plans[0].intents[0];
    assert_eq!(order.limit(), Some(price(10_000)), "the first tranche at E");
    assert_eq!(order.qty(), Qty::new(55, 0).expect("qty"));
    let ladder = &batch.setup_ladders[&intent];
    assert_eq!(ladder.origin, LadderOrigin::Setup);
    assert_eq!(ladder.budget_1r, money(50_000), "the whole plan's 1R");
    let legs: Vec<(&str, RungKind, Price, Qty)> = ladder
        .rungs
        .iter()
        .map(|rung| (rung.id.as_str(), rung.kind, rung.price, rung.qty))
        .collect();
    let q = Qty::new(27, 0).expect("qty");
    assert_eq!(
        legs,
        [
            ("leg2", RungKind::Ladder, price(9_800), q),
            ("leg3", RungKind::Ladder, price(9_600), q),
        ]
    );
    let numbers = numbers(capital_of(&batch, &c2, at));
    for (label, raw) in [
        ("qty", 55),
        ("limit", 10_000),
        ("x_line", 9_500),
        ("planned_qty", 109),
        ("planned_risk", 49_200),
        ("conditional_claim", 523_800),
        ("planned_rungs_ladder", 2),
        ("ladder_levels_fallback", 1),
    ] {
        assert_eq!(numbers[label], (raw, 0), "{label}");
    }

    // The V1 pin: one tranche at E, no leg.
    let mut case = setup_case(at);
    let c2 = case.add_at_floor(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        geometry,
        Some(9_500),
    );
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&c2, at)]);
    assert!(batch.setup_ladders.is_empty(), "one tranche, no legs");
}

/// 2026-10-29 (the lead's 06:5x order, 정민님 "3차진입까지"): short of two legs over X, the staged
/// entry lays one more between X and H — only on a real support band (the decision's
/// `STRUCTURE.CONFLUENCE` band, its upper edge), at or over H + 0.25 ATR and 0.75 ATR under the
/// tranche above. C2 on S03S's V2 pin, E 10 000, X 9 400, H 9 200 (cushion 0.5 → ATR 400):
///
/// ```text
/// over X     leg2 = max(min(9 600, 9 700), 9 400) = 9 600; leg3's ATR level falls on X 9 400,
///            200 under leg2 — not laid
/// under X    a band 9 250–9 300: 9 300 = H + 100 (0.25 ATR), 300 under 9 600 → laid
///            weights 2 · 1 · 1, D = 1 600 + 400 + 100 = 2 100: q = 47 · 23 · 23, risk 49 100
/// no band    weights 3 · 1, D = 2 400 + 400 = 2 800: q = 53 · 17
/// ```
#[test]
fn a_staged_entry_lays_a_third_leg_under_x_only_on_a_support_band() {
    let at = at_default();
    let run = |zones: Result<Vec<Zone>, &'static str>| {
        let mut case = setup_case(at);
        case.active
            .members
            .insert(S03S.to_string(), on_ladder_v2(S03S));
        let c2 = case.add_at_floor(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            Geometry {
                entry: 10_000,
                stop: Some(9_200),
                target: None,
            },
            Some(9_400),
        );
        case.facts("KRX:005930").zones = zones;
        case.facts("KRX:005930").zones_as_of_ns = Some(at - 60 * NS);
        let batch = case.ok();
        let intent = entry_intent_id(&c2, at);
        let legs: Vec<(i64, i64)> = batch.setup_ladders[&intent]
            .rungs
            .iter()
            .map(|rung| (rung.price.raw(), rung.qty.raw()))
            .collect();
        (
            batch.plans[0].intents[0].qty().raw(),
            legs,
            numbers(capital_of(&batch, &c2, at)),
        )
    };
    let band: Zone = (price(9_250), price(9_300), 3, 2, Ok(0.6), false);
    let (first, legs, capital) = run(Ok(vec![band]));
    assert_eq!(first, 47);
    assert_eq!(legs, [(9_600, 23), (9_300, 23)]);
    assert_eq!(capital["planned_risk"], (49_100, 0));
    assert_eq!(capital["ladder_leg_under_x"], (9_300, 0));
    // Which band, from where and as of when.
    assert_eq!(capital["ladder_leg_under_x_band_lo"], (9_250, 0));
    assert_eq!(capital["ladder_leg_under_x_band_hi"], (9_300, 0));
    assert_eq!(capital["ladder_leg_under_x_band_evidence"], (3, 0));
    assert_eq!(capital["ladder_leg_under_x_band_tfs"], (2, 0));
    assert_eq!(
        capital["ladder_leg_under_x_as_of_ns"],
        (i128::from(at - 60 * NS), 0)
    );
    assert_eq!(
        capital["ladder_leg_under_x_source_structure_confluence"],
        (1, 0)
    );
    let (first, legs, capital) = run(Err("NO_CONFLUENCE_FACT"));
    assert_eq!(first, 53);
    assert_eq!(legs, [(9_600, 17)]);
    assert!(!capital.contains_key("ladder_leg_under_x"));
}

/// 2026-10-29 (the lead's 07:1x order): on the V2 ladder pin a setup ladder places its legs as V2
/// does — the next support 0.75 D1 ATR under the tranche above, else the ATR level, never under
/// H + 0.25 ATR. C4 on S03S's V2 pin, E 10 000, X 9 400, H 9 200 (cushion 0.5 → ATR 400, gap
/// 300, floor 9 300); the setup geometry would be 10 000 · 9 700 · 9 550 (150 apart):
///
/// ```text
/// legs     9 600 (E − 1 ATR) · max(min(9 200, 9 300), 9 300) = 9 300 (300 under, H + 0.25 ATR — under X)
/// D = 800 + 400 + 100 = 1 300   S = 28 900   budget = min(50 000, 3 000 000 × 1 300 / 28 900) = 50 000
/// q = ⌊50 000 / 1 300⌋ = 38 a tranche   risk 49 400   claim 38 × 9 600 + 38 × 9 300 = 718 200
/// ```
#[test]
fn a_v2_setup_ladder_places_its_legs_three_quarters_of_an_atr_apart() {
    let at = at_default();
    let mut case = setup_case(at);
    case.active
        .members
        .insert(S03S.to_string(), on_ladder_v2(S03S));
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_200),
            target: None,
        },
        Some(9_400),
    );
    let batch = case.ok();
    let intent = entry_intent_id(&c4, at);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 38);
    let legs: Vec<(String, i64, i64)> = batch.setup_ladders[&intent]
        .rungs
        .iter()
        .map(|rung| (rung.id.clone(), rung.price.raw(), rung.qty.raw()))
        .collect();
    assert_eq!(
        legs,
        [
            ("leg2".to_owned(), 9_600, 38),
            ("leg3".to_owned(), 9_300, 38)
        ]
    );
    let capital = numbers(capital_of(&batch, &c4, at));
    for (label, raw) in [
        ("planned_qty", 114),
        ("ladder_leg_under_x", 9_300),
        ("planned_risk", 49_400),
        ("conditional_claim", 718_200),
        ("planned_rungs_ladder", 2),
    ] {
        assert_eq!(capital[label], (raw, 0), "{label}");
    }
}

/// 2026-10-29 (the lead's 05:2x order; KR legs held `LOT_PLAN_UNFUNDED` 682 · 249 · 1,272 times
/// on 10-26..28, MMSI's third leg sent 43 of 92 shares, WOR's 5 of 101): the room holds the whole
/// plan — the first tranche gives way, not the legs. The staged C2 plan above (55 at 10 000 with
/// its fee 550 137; legs 27 × 9 800 + 27 × 9 600 = 523 800; 1 073 937 in all) on less cash:
///
/// ```text
/// 900 000 free   the legs kept: 900 000 − 523 800 = 376 200 pays 37 (370 000 + fee 56 + 36 = 370 092)
///                 37 ≥ the largest leg 27 → 37 · 27 · 27, the plan 893 892 ≤ 900 000
/// 600 000 free   the first would be 7 (76 200), under the largest leg: the first and each leg at
///                 most L shares, L × 29 400 + fee ≤ 600 000 → L = 20 (588 049) → 20 · 20 · 20
/// 300 000 free   L = 10 (294 024): 30 of the plan's 109 shares, under half, and the first tranche
///                 alone not held: the arbitration's own denial (INSUFFICIENT_CASH), nothing ordered
/// ```
#[test]
fn an_unfunded_plan_shrinks_its_first_tranche_not_its_legs() {
    let at = at_default();
    let geometry = Geometry {
        entry: 10_000,
        stop: Some(9_400),
        target: None,
    };
    let run = |free: i64| {
        let mut case = setup_case(at);
        case.active
            .members
            .insert(S03S.to_string(), on_ladder_v2(S03S));
        case.account = account(free, 0, &[("KRX:999999", 10_000_000 - free)]);
        let c2 = case.add_at_floor(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            geometry,
            Some(9_500),
        );
        (case, c2)
    };
    let legs = |batch: &PlanBatch, intent: &str| -> Vec<(String, i64)> {
        batch.setup_ladders[intent]
            .rungs
            .iter()
            .map(|rung| (rung.id.clone(), rung.qty.raw()))
            .collect()
    };

    let (case, c2) = run(900_000);
    let batch = case.ok();
    let intent = entry_intent_id(&c2, at);
    assert_eq!(
        batch.plans[0].intents[0].qty().raw(),
        37,
        "the first gives way"
    );
    assert_eq!(
        legs(&batch, &intent),
        [("leg2".to_owned(), 27), ("leg3".to_owned(), 27)],
        "the legs kept"
    );
    let capital = numbers(capital_of(&batch, &c2, at));
    assert_eq!(capital["cash_clipped_from_qty"], (55, 0));
    assert_eq!(capital["plan_fits_cash"], (1, 0));
    assert!(!capital.contains_key("cash_plan_scaled"));

    let (case, c2) = run(600_000);
    let batch = case.ok();
    let intent = entry_intent_id(&c2, at);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 20);
    assert_eq!(
        legs(&batch, &intent),
        [("leg2".to_owned(), 20), ("leg3".to_owned(), 20)]
    );
    let capital = numbers(capital_of(&batch, &c2, at));
    assert_eq!(capital["cash_plan_scaled"], (1, 0));
    assert_eq!(capital["plan_fits_cash"], (1, 0));

    let (case, c2) = run(300_000);
    let (batch, _) = case.run().unwrap();
    assert!(batch.plans.is_empty());
    assert_eq!(
        batch.directives,
        vec![release(&c2, NoTradeReason::CapitalDeny)]
    );
}

/// 5a's seam: the setup screen's capital rank is read through the planner's
/// own row — the rank the capital link states, `None` where the planner
/// stamps `priority_row_missing` (no table, or a row measured under another
/// PM axis), refused for a pair the package never ranks.
#[test]
fn the_setup_screens_rank_is_the_planners() {
    let table = priority_table();
    let s03s = &package(S03S).compiled;
    let c2_rank = s03s_row("C2_EMA21_PULLBACK", Timing::LimitAtLine).rank;
    assert_eq!(
        rank_of(Some(&table), s03s, "C2_EMA21_PULLBACK", Timing::LimitAtLine),
        Ok(Some(c2_rank))
    );
    assert_eq!(
        rank_of(Some(&table), s03s, "C5_H2_PULLBACK", Timing::SignalBar),
        Ok(Some(s03s_row("C5_H2_PULLBACK", Timing::SignalBar).rank))
    );
    assert_eq!(
        rank_of(None, s03s, "D1_BOX_BOTTOM", Timing::LimitAtLine),
        Ok(None)
    );
    assert!(
        rank_of(Some(&table), s03s, "C5_H2_PULLBACK", Timing::LimitAtLine).is_err(),
        "C5 enters on T5 in S03S"
    );
    assert!(
        rank_of(
            Some(&table),
            &package(S04).compiled,
            "A1_52W_HIGH",
            Timing::LineCross
        )
        .is_err(),
        "S04 1.0.0 is no setup package"
    );

    // A row measured under another PM axis is no row, for both.
    let bytes = include_bytes!("../../../strategies/capital/setup_priority.v1.json");
    let mut document: serde_json::Value = serde_json::from_slice(bytes).expect("json");
    for row in document["rows"].as_array_mut().expect("rows") {
        if row["setup"] == "C2_EMA21_PULLBACK" {
            row["pm"] = serde_json::Value::from("4.0.0+SWING_PM_V4@1.0.0#another");
        }
    }
    let other = SetupPriorityTable::from_value(&document, &"0".repeat(64)).expect("the table");
    assert_eq!(
        rank_of(Some(&other), s03s, "C2_EMA21_PULLBACK", Timing::LimitAtLine),
        Ok(None)
    );

    // The capital link of the same pair states the same rank.
    let at = at_default();
    let mut case = setup_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let batch = case.ok();
    assert_eq!(
        numbers(capital_of(&batch, &c2, at))["capital_rank"],
        (i128::from(c2_rank), 0)
    );
    case.setup_table = Some(other);
    let batch = case.ok();
    assert_eq!(
        numbers(capital_of(&batch, &c2, at))["priority_row_missing"],
        (1, 0)
    );
}

/// 2026-10-28 (the pre-breakout entry): no setup pair takes a starter any more — the T2 pairs were
/// the breakout pairs, whose entry is the resting limit inside the base; every candidate of a
/// package that is not a setup one still does.
#[test]
fn no_setup_pair_takes_a_starter() {
    let s03s = &package(S03S).compiled.frozen.ir;
    for (setup, short) in [("C3_SMA50_FIRST_TOUCH", "T4"), ("C5_H2_PULLBACK", "T5")] {
        assert!(
            !takes_starter(s03s, &setup_candidate("KRX:005930", setup, short)),
            "{setup} {short}"
        );
    }
    let s04 = &package(S04).compiled.frozen.ir;
    assert!(takes_starter(s04, &candidate("KRX:005930", "BASE")));

    let breakout = verified(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.5.0/strategy.toml"
    ));
    let pair = |scope: &str| {
        CandidateId::new("KRX:005930", S04, "1.5.0", scope, Horizon::Days, 1).expect("candidate id")
    };
    let ir = &breakout.compiled.frozen.ir;
    assert!(!takes_starter(ir, &pair("D1_SETUP_A1_52W_HIGH_T2")));
    assert!(!takes_starter(ir, &pair("D1_SETUP_A5_HIGH_TIGHT_FLAG_T3")));
}

/// The chase limit never rests above the KR session's upper limit (KIS
/// refuses it; `stock_data::order_price::marketable_buy_limit`): entry
/// 10,000 with the breakout chase 300 bp is 10,300, capped at an upper limit
/// of 10,200 and stamped `limit_at_upper`; risk 10,200 − 9,500 = 700, so
/// qty = ⌊50,000 / 700⌋ = 71. An unknown upper limit leaves the chase limit
/// and is stamped `upper_limit_unknown` with its cause
/// (`price_band_unknown:<cause>`, D-5-BAND condition 1); one above it leaves
/// both unstamped. The plan carries the band to preflight check 10, or none.
#[test]
fn the_chase_limit_is_capped_at_the_upper_limit() {
    use stock_execution::PriceBand;
    let at = at_default();
    let band = |upper: i64| PriceBand {
        lower: price(7_000),
        upper: price(upper),
    };
    let run = |upper: Option<i64>| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").price_band = upper
            .map(band)
            .ok_or(stock_host::composition::plan::NO_REFERENCE_CLOSE);
        let batch = case.ok();
        let intent = &batch.plans[0].intents[0];
        assert_eq!(batch.plans[0].price_band, upper.map(band));
        let capital = numbers(capital_links(&batch)[0]);
        (
            intent.limit().expect("a limit").raw(),
            intent.qty().raw(),
            capital,
        )
    };
    let (limit, qty, capital) = run(Some(10_200));
    assert_eq!((limit, qty), (10_200, 71));
    assert_eq!(capital["limit_at_upper"], (1, 0));
    assert!(!capital.contains_key("upper_limit_unknown"));

    let (limit, qty, capital) = run(None);
    assert_eq!((limit, qty), (10_300, 62));
    assert_eq!(capital["upper_limit_unknown"], (1, 0));
    assert_eq!(capital["price_band_unknown:NO_REFERENCE_CLOSE"], (1, 0));
    assert!(!capital.contains_key("limit_at_upper"));

    let (limit, _, capital) = run(Some(13_000));
    assert_eq!(limit, 10_300);
    assert!(!capital.contains_key("limit_at_upper"));
    assert!(!capital.contains_key("upper_limit_unknown"));
}

/// D-5-BAND-VI: the broker's daily limits beside the rule's — when both are
/// known and differ the draft states `PRICE_BAND_MISMATCH:<rule>/<broker>`;
/// the same limits, or none from the broker, state nothing. Evidence only:
/// the limit and the quantity do not move.
#[test]
fn a_brokers_daily_limits_that_differ_from_the_rules_are_stated_not_used() {
    use stock_execution::PriceBand;
    let at = at_default();
    let band = |upper: i64| PriceBand {
        lower: price(7_000),
        upper: price(upper),
    };
    let run = |broker: Option<PriceBand>| {
        let mut case = Case::new(at);
        case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        case.facts("KRX:005930").price_band = Ok(band(13_000));
        case.facts("KRX:005930").broker_band = broker;
        let batch = case.ok();
        let intent = &batch.plans[0].intents[0];
        let capital = numbers(capital_links(&batch)[0]);
        (
            intent.limit().expect("a limit").raw(),
            intent.qty().raw(),
            capital,
        )
    };
    let (limit, qty, capital) = run(Some(band(12_900)));
    assert_eq!((limit, qty), (10_300, 62));
    assert_eq!(capital["PRICE_BAND_MISMATCH:7000-13000/7000-12900"], (1, 0));
    for broker in [Some(band(13_000)), None] {
        let (limit, qty, capital) = run(broker);
        assert_eq!((limit, qty), (10_300, 62));
        assert!(
            !capital
                .keys()
                .any(|key| key.starts_with("PRICE_BAND_MISMATCH")),
            "{broker:?}"
        );
    }
}

/// Every PB-PULL row at f = 1 but the 52-week nearness, no-news, breadth and three sector-heat
/// rows ([`pull_score`]): the zone at `E` (4 evidence, 3 timeframes, hold 1), both trends
/// `HH_HL`, the tiers `PULLBACK_IN_UPTREND`, the SMA50 slope, the pullback volume 0.4, RS 20 and
/// 10 %p, the room 3 R. The slope is 6.25 % where the host's input said 5.0 (f = 1 either way, 5
/// the line's end): the layer reads it as (SMA50 now ÷ then − 1) × 100, which no SMA pair makes
/// exactly 5.0 (F-20). `regime_index_vs_sma200_pct` is gone: no table reads it and the layer has
/// no producer of it.
const BEST_PULL: &[(&str, f64)] = &[
    ("zone_evidence_count", 4.0),
    ("zone_timeframe_count", 3.0),
    ("zone_hold_at_e", 1.0),
    ("trend_d1_hh_hl", 1.0),
    ("tiers_alignment_rank", 2.0),
    ("trend_w1_hh_hl", 1.0),
    ("trend_sma50_slope_pct", 6.25),
    ("pullback_volume_ratio", 0.4),
    ("rs_3m_vs_market_pp", 20.0),
    ("rs_3m_vs_sector_pp", 10.0),
    ("next_resistance_r", 3.0),
];

/// STR-32 §0-2 (정민님 2026-10-13 03:2x): a setup draft's playbook grade picks
/// one risk step of the base 50 bp — no multiplier chain. C2 T4 (PB-PULL),
/// limit = E = 10,000, stop 9,500, risk 500:
///
/// ```text
/// nothing supplied   no score → not entered, SCORE_COVERAGE_LOW:0 (rule .8, never a forced B)
/// every row at f = 1 score 1.0, coverage 1 → A          ⌊50 × 1.25⌋ = 62 bp → 62,000 / 500 = 124
/// every row at f = 0 score 0,   coverage 1 → D          not entered (§0-3: under 0.35), recorded
/// ```
#[test]
fn a_playbook_grade_steps_the_risk_once() {
    let at = at_default();
    let best = BEST_PULL;
    let worst: &[(&str, f64)] = &[
        ("zone_evidence_count", 1.0),
        ("zone_timeframe_count", 1.0),
        ("zone_hold_at_e", 0.0),
        ("trend_d1_hh_hl", 0.0),
        ("tiers_alignment_rank", 0.0),
        ("trend_w1_hh_hl", 0.0),
        ("trend_sma50_slope_pct", 0.0),
        ("pullback_volume_ratio", 1.0),
        ("rs_3m_vs_market_pp", 0.0),
        ("rs_3m_vs_sector_pp", 0.0),
        ("next_resistance_r", 1.0),
    ];
    let run = |values: &[(&str, f64)]| {
        let mut case = setup_case(at);
        case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        case.raw
            .score
            .insert("KRX:005930".to_owned(), pull_score(at, values, &[]));
        let batch = case.ok();
        let capital = numbers(capital_links(&batch)[0]);
        (batch.plans[0].intents[0].qty().raw(), capital)
    };

    // Nothing known: no score to grade — refused by the coverage, each row saying why.
    let refused_with = |values: &[(&str, f64)], causes: &[(&str, &str, i64)]| {
        let mut case = setup_case(at);
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        case.raw
            .score
            .insert("KRX:005930".to_owned(), pull_score(at, values, causes));
        let row = assert_refused_watching(&case, &id);
        row.missing_condition().unwrap_or_default().to_owned()
    };
    let condition = refused_with(&[], &[]);
    assert!(
        condition.starts_with("SCORE_COVERAGE_LOW:0: score_coverage_low PB_PULL"),
        "{condition}"
    );
    // The layer states every row, each with its own cause: no `STRUCTURE.CONFLUENCE` fact is the
    // trend row's (FEAT-SCORE-READINGS, F-20: the host's `NO_PRODUCER` here before).
    assert!(
        condition.contains("score_missing_trend_d1_hh_hl__NO_CONFLUENCE_FACT=1"),
        "a row with no input says why: {condition}"
    );
    assert!(
        condition.contains("score_missing_zone_evidence_count__NO_CONFLUENCE_FACT=1"),
        "the planner's own zone reading says why it has none: {condition}"
    );

    // A producer that cannot state a reading gives its cause and its number: 37 D1 bars held,
    // the 52-week row's (F-20: the zone row's own causes carry no number, so the row moved).
    let condition = refused_with(&[], &[("high52w_nearness", "D1_HISTORY_SHORT", 37)]);
    assert!(
        condition.contains("score_missing_high52w_nearness__D1_HISTORY_SHORT=37"),
        "{condition}"
    );

    let (qty, capital) = run(best);
    assert_eq!(qty, 124);
    assert_eq!(capital["score_grade_a"], (1, 0));
    assert_eq!(capital["risk_tier_ppm"], (1_250_000, 6));
    assert_eq!(capital["score_ppm"], (1_000_000, 6));
    // Eleven PULL rows known (the market regime is in no table since rule .6, §4-0-2), the
    // 52w nearness, no-news, breadth and three sector-heat rows not: 640,000.
    assert_eq!(capital["score_coverage_ppm"], (640_000, 6));
    assert_eq!(capital["score_f_zone_evidence_count"], (1_000_000, 6));
    assert_eq!(
        capital["tiers_alignment_pullback_in_uptrend"],
        (1, 0),
        "the alignment code itself is on the link (rule .7)"
    );
    assert!(!capital.contains_key("score_coverage_low"));

    // Grade D does not enter (STR-32 §0-3 5): a policy refusal with the score.
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, worst, &[]));
    let row = assert_refused_watching(&case, &id);
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(
        condition.starts_with(
            "SCORE_BELOW_THRESHOLD: score_below_threshold PB_PULL score_ppm 0 under 350000"
        ),
        "{condition}"
    );
    // The refused row carries the card's evidence, row by row (lead 46 pre-install review 9).
    assert!(
        condition.contains(" | evidence ")
            && condition.contains("score_grade_d=1")
            && condition.contains("score_f_zone_evidence_count=0e-6"),
        "{condition}"
    );
}

/// TRADING-PIPELINE §7-3 (lead 46 2026-10-13): a support scenario's request is carded on its
/// playbook's table and says why it is one — `scenario_support_<cause>`, the revision depth and
/// the `E` of the definition it came from, recorded only — so the forward measurement counts
/// "found as a breakout, entered as a support" apart.
#[test]
fn a_support_scenario_is_carded_as_its_playbook_and_says_why() {
    let at = at_default();
    let mut case = setup_case(at);
    case.add_support(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
        stock_domain::scenario::SupportRevision {
            cause: stock_domain::scenario::SupportRevision::NEXT_SUPPORT.to_owned(),
            playbook: "PB_PULL".to_owned(),
            timing: "T4_LIMIT_AT_LINE".to_owned(),
            from_entry: price(10_500),
            depth: 2,
        },
    );
    let batch = case.ok();
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(capital["score_playbook_pb_pull"], (1, 0));
    assert_eq!(capital["scenario_support_scenario_next_support"], (1, 0));
    assert_eq!(capital["scenario_revision_depth"], (2, 0));
    assert_eq!(capital["scenario_support_from_entry"], (10_500, 0));
    assert_eq!(batch.plans.len(), 1, "it enters as any card of its grade");
}

/// FIX-1025 B6: the batch hands back the card each draft was judged on — the card its capital
/// link states, score and playbook — for the runner's day records (a trigger no list preview
/// saw), with the stock grade the capital link states (DESK-1101 P1-1: the gate's own); a draft
/// with no card (S04's, no score table) hands back none.
#[test]
fn the_batch_hands_back_the_card_each_draft_was_judged_on() {
    let at = at_default();
    let mut case = setup_case(at);
    let candidate = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, BEST_PULL, &[]));
    let batch = case.ok();
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(batch.cards.len(), 1, "{:?}", batch.cards);
    let (id, card, stock, _) = &batch.cards[0];
    assert_eq!(id, &candidate);
    assert_eq!(card.playbook.code(), "PB_PULL");
    assert_eq!(
        card.score_ppm.map(i128::from),
        Some(capital["score_ppm"].0),
        "the card the capital link states"
    );
    let stated = match &stock.graded {
        stock_strategy::playbook::profile::Graded::Grade { grade, .. } => {
            format!("stock_grade_{}", grade.code().to_ascii_lowercase())
        }
        stock_strategy::playbook::profile::Graded::Ungraded { cause } => {
            format!("stock_grade_unjudged__{cause}")
        }
    };
    assert_eq!(
        capital.get(&stated),
        Some(&(1, 0)),
        "the stock grade the capital link states: {stock:?} {capital:?}"
    );
    assert_eq!(
        capital.contains_key("stock_grade_from_record"),
        stock.record == "FILL"
    );

    let mut plain = Case::new(at);
    plain.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = plain.ok();
    assert_eq!(batch.plans.len(), 1);
    assert!(batch.cards.is_empty(), "{:?}", batch.cards);
}

/// 정민님 2026-11-03 (`composition/card_tape.rs`): the causes the batch hands back beside a card are
/// the ones the planner states for it — every playbook row without an `f`, the same cause and
/// number as its refusal's `score_missing_<id>__<CAUSE>` — so the runner's `card_day` file and the
/// planner's records say one thing (`plan::CardCauses`).
#[test]
fn the_cards_causes_are_the_ones_its_refusal_states() {
    let at = at_default();
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw.score.insert(
        "KRX:005930".to_owned(),
        pull_score(at, &[], &[("high52w_nearness", "D1_HISTORY_SHORT", 37)]),
    );
    let condition = assert_refused_watching(&case, &id)
        .missing_condition()
        .unwrap_or_default()
        .to_owned();
    let (batch, _) = case.run().expect("the batch plans");
    assert_eq!(batch.cards.len(), 1, "{:?}", batch.cards);
    let (judged, card, _, causes) = &batch.cards[0];
    assert_eq!(judged, &id);
    let high52w = card
        .per_indicator
        .iter()
        .find(|row| row.id == "high52w_nearness")
        .expect("the 52-week row");
    assert_eq!(causes.row(high52w), Some(("D1_HISTORY_SHORT", 37)));
    let mut stated = 0;
    for reading in card.per_indicator.iter().filter(|row| row.f_ppm.is_none()) {
        if let Some((cause, number)) = causes.row(reading) {
            stated += 1;
            let label = format!("score_missing_{}__{cause}={number}", reading.id);
            assert!(condition.contains(&label), "{label} in {condition}");
        }
    }
    assert!(stated > 1, "every row unknown: {card:?}");
}

/// SB-64 record rows (weight 0): the capital link states every one — a supplied reading at its
/// scale (`margin_balance_change_pct` 1.25 % at scale 4 = 12,500), a stated cause with its
/// number, and the layer's own cause for one whose input it was not handed — and the score is
/// the one without them.
///
/// F-20 (FEAT-SCORE-READINGS): the layer states every record row from its producer's input. The
/// supplied value is the margin row's, no longer `sector_index_intraday_pct`'s: the sector index
/// row that states it also states `sector_return_today_pct` in the session (one row, the index
/// override), a PB-PULL score row, so that record row cannot ride unscored. The investor rows'
/// unpublished window is `FLOW_NOT_PUBLISHED` (the layer's code, its number the sessions read;
/// `KRX_NOT_PUBLISHED` was a code no producer writes), and the book rows read `BOOK_UNREADABLE`
/// (no book handed to the layer) where nobody stated them before (`NO_PRODUCER`).
#[test]
fn record_rows_ride_on_the_card_unscored() {
    let at = at_default();
    let mut values = BEST_PULL.to_vec();
    values.push(("margin_balance_change_pct", 1.25));
    let capital = |values: &[(&str, f64)], causes: &[(&str, &str, i64)]| {
        let mut case = setup_case(at);
        case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        case.raw
            .score
            .insert("KRX:005930".to_owned(), pull_score(at, values, causes));
        numbers(capital_links(&case.ok())[0])
    };
    let with = capital(&values, &[("foreign_net_ratio", "FLOW_NOT_PUBLISHED", 1)]);
    let without = capital(BEST_PULL, &[]);
    assert_eq!(with["score_rec_margin_balance_change_pct"], (12_500, 4));
    assert_eq!(
        with["score_rec_missing_foreign_net_ratio__FLOW_NOT_PUBLISHED"],
        (1, 0)
    );
    assert_eq!(
        with["score_rec_missing_book_age_ms__BOOK_UNREADABLE"],
        (1, 0)
    );
    assert_eq!(with["score_ppm"], without["score_ppm"]);
    assert_eq!(with["score_coverage_ppm"], without["score_coverage_ppm"]);
    // ec: the rule that scored the card, one-hot (`playbook_score.2026-10-13.8` →
    // `score_rule_20261013_8`).
    let (date, rev) = stock_strategy::playbook::score::SCORE_RULE
        .strip_prefix("playbook_score.")
        .and_then(|rest| rest.rsplit_once('.'))
        .expect("the rule's spelling");
    assert_eq!(
        with[&format!("score_rule_{}_{rev}", date.replace('-', ""))],
        (1, 0)
    );
}

/// 정민님 §19 ④ (2026-10-13): a candidate refused under the threshold waits on the watch list;
/// the scan notes its next fire (`watch_promoted_on_rescore`, read before the trigger clears
/// the marker). A rescore that clears the score states the note on its capital link; one that
/// does not writes its policy row again, with no capital link.
#[test]
fn a_watched_card_that_clears_its_rescore_says_so() {
    let at = at_default();
    let watched = |values: &[(&str, f64)]| {
        let mut case = setup_case(at);
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        case.drafts
            .last_mut()
            .expect("the draft")
            .notes
            .push(("watch_promoted_on_rescore", 1));
        case.raw
            .score
            .insert("KRX:005930".to_owned(), pull_score(at, values, &[]));
        (case, id)
    };

    let (case, _) = watched(BEST_PULL);
    let batch = case.ok();
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(capital["score_grade_a"], (1, 0));
    assert_eq!(capital["watch_promoted_on_rescore"], (1, 0), "{capital:?}");

    // Refused again (no score known): its policy row, no capital link to say it on.
    let (case, id) = watched(&[]);
    let row = assert_refused_watching(&case, &id);
    assert!(
        row.missing_condition()
            .unwrap_or_default()
            .starts_with("SCORE_COVERAGE_LOW:0"),
        "{row:?}"
    );
    assert!(capital_links(&case.ok()).is_empty());
}

/// A C2 T4 setup draft's readings that score it C — the three zone rows and both RS rows at
/// f = 1 (70k + 70k + 60k + 90k of the 640k known under rule .7: 453,125).
const C_GRADE_PULL: &[(&str, f64)] = &[
    ("zone_evidence_count", 4.0),
    ("zone_timeframe_count", 3.0),
    ("zone_hold_at_e", 1.0),
    ("tiers_alignment_rank", 0.0),
    ("trend_d1_hh_hl", 0.0),
    ("trend_w1_hh_hl", 0.0),
    ("trend_sma50_slope_pct", 0.0),
    ("pullback_volume_ratio", 1.0),
    ("rs_3m_vs_market_pp", 20.0),
    ("rs_3m_vs_sector_pp", 10.0),
    ("next_resistance_r", 1.0),
];

/// FIX-1025 C2 (정민님 2026-10-25 "매매 등급도 A,B등급만"): a card over the threshold graded C is
/// refused under the default entry grades (A and B) — `GATE_GRADE_NOT_ADMITTED`, a `CAPITAL_DENY`
/// policy row, its trigger released `WATCH_GRADE_NOT_ADMITTED` (on the watch list, judged again at
/// its next trigger) — and enters once the deploy's `runner.entry_grades` names C.
#[test]
fn a_grade_c_card_enters_only_where_the_entry_grades_admit_c() {
    let at = at_default();
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, C_GRADE_PULL, &[]));
    let row = assert_refused_by(
        &case,
        &id,
        CandidateDirective::ReleaseTrigger {
            candidate: id.clone(),
            reason: NoTradeReason::CapitalDeny,
            marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
        },
    );
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(
        condition.starts_with("GATE_GRADE_NOT_ADMITTED: PB_PULL grade C (score_ppm 453125"),
        "{condition}"
    );
    assert!(condition.contains("entry grade (A·B)"), "{condition}");

    case.policy.entry_grades =
        EntryGrades::new(["A", "B", "C"].map(str::to_owned)).expect("grades");
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "admitted at A·B·C");
    assert_eq!(
        numbers(capital_of(&batch, &id, at))["score_grade_c"],
        (1, 0)
    );
    assert!(EntryGrades::new(Vec::new()).is_err());
    assert!(EntryGrades::new(["E".to_owned()]).is_err());
}

/// The story run's fields of a stock its grade table grades S (every item at f = 1: operating
/// profit +50 %, surprise +20 %, a fresh positive filing of severity 30, two good headlines,
/// the top theme and net buying 20 % of ADV; the up/down volume 1.5 the run also carries is no
/// grade item since `stock-grade.2026-10-29.2`).
const STORY_S: &[(&str, f64)] = &[
    ("eg_turnaround", 0.0),
    ("eg_oi_yoy_pct", 50.0),
    ("eg_rev_yoy_pct", 10.0),
    ("es_surprise_pct", 20.0),
    ("cf_count", 1.0),
    ("cf_severity", 30.0),
    ("cf_age", 0.0),
    ("ns_tone_rule", 2_026_101_901.0),
    ("ns_good_3d", 2.0),
    ("ns_bad_3d", 0.0),
    ("tl_themes", 1.0),
    ("tl_top_pct", 0.1),
    ("sm_ud_ratio50", 1.5),
    ("sm_net20_adv_pct", 20.0),
];

/// The same fields of a stock its grade table grades C (every item at f = 0).
const STORY_C: &[(&str, f64)] = &[
    ("eg_turnaround", 0.0),
    ("eg_oi_yoy_pct", 0.0),
    ("eg_rev_yoy_pct", 10.0),
    ("es_surprise_pct", 0.0),
    ("cf_count", 0.0),
    ("ns_tone_rule", 2_026_101_901.0),
    ("ns_good_3d", 0.0),
    ("ns_bad_3d", 2.0),
    ("tl_themes", 0.0),
    ("sm_ud_ratio50", 1.0),
    ("sm_net20_adv_pct", 0.0),
];

/// 정민님 2026-10-28 ("S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"): a package declaring `[entry]
/// stock_grades = ["S", "A"]` enters a card on a stock its story grades S, and refuses the same
/// card on a stock graded C or with no story at all — `GATE_STOCK_GRADE_NOT_ADMITTED`, a
/// `CAPITAL_DENY` policy row released `WATCH_GRADE_NOT_ADMITTED`, its grade and basis in the
/// condition. One known item grades the stock from that item (operating profit +30 %: f 0.6, A),
/// the coverage stated — 1 of 6 items. A package declaring none gates no stock grade.
#[test]
fn a_new_entry_needs_a_stock_graded_s_or_a_where_the_package_declares_it() {
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let case_with = |story: Option<&[(&str, f64)]>, declared: bool| {
        let mut case = setup_case(at);
        if declared {
            case.active
                .members
                .get_mut(S03S)
                .expect("the S03S member")
                .verified
                .compiled
                .frozen
                .ir
                .entry
                .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        }
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        let score = pull_score(at, BEST_PULL, &[]);
        let score = match story {
            Some(columns) => score.with_story(story_day, columns),
            None => score,
        };
        case.raw.score.insert("KRX:005930".to_owned(), score);
        (case, id)
    };

    // S: it enters, the capital link states the grade and its basis.
    let (case, id) = case_with(Some(STORY_S), true);
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "an S stock enters");
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stock_grade_s"], (1, 0), "{capital:?}");
    assert_eq!(capital["stock_grade_items_used"], (6, 0), "{capital:?}");
    assert_eq!(capital["stock_grade_items_all"], (6, 0), "{capital:?}");
    assert_eq!(
        capital["stock_grade_story_session"],
        (20_260_921, 0),
        "the run's as-of: {capital:?}"
    );

    // C and no story: refused at g19c6, on the watch list.
    for (story, stated) in [(Some(STORY_C), "grade C"), (None, "ungraded")] {
        let (case, id) = case_with(story, true);
        let row = assert_refused_by(
            &case,
            &id,
            CandidateDirective::ReleaseTrigger {
                candidate: id.clone(),
                reason: NoTradeReason::CapitalDeny,
                marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
            },
        );
        let condition = row.missing_condition().unwrap_or_default().to_owned();
        assert!(
            condition.starts_with(&format!(
                "GATE_STOCK_GRADE_NOT_ADMITTED: PB_PULL stock {stated}"
            )),
            "{condition}"
        );
        assert!(
            condition.contains("(S·A·B, rule stock-grade."),
            "{condition}"
        );
    }

    // One item known: graded from it (A), 1 of 6 items, the rest missing with their causes.
    let (case, id) = case_with(Some(&[("eg_oi_yoy_pct", 30.0)]), true);
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "an A stock enters on one known item");
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stock_grade_a"], (1, 0), "{capital:?}");
    assert_eq!(capital["stock_grade_items_used"], (1, 0), "{capital:?}");
    assert_eq!(
        capital["stock_grade_weight_used_ppm"],
        (222_222, 6),
        "{capital:?}"
    );
    assert_eq!(
        capital["stock_grade_missing_earn_surprise__ROW_ABSENT"],
        (1, 0),
        "{capital:?}"
    );

    // Not declared: no stock grade gate (a C stock's card enters as before).
    let (case, _) = case_with(Some(STORY_C), false);
    assert_eq!(case.ok().plans.len(), 1, "no declaration, no gate");
}

/// 2026-10-28 (the grade fill): the per-symbol record decides the stock grade over a story run of
/// the same or an older session — a C story run (09-21) with an A record of 09-21 enters, the
/// capital link stating `stock_grade_from_record`; a record of an older session (09-18) leaves the
/// run's C, refused at g19c6 with 'story run 2026-09-21'.
#[test]
fn the_grade_fill_record_decides_over_a_run_no_newer_than_it() {
    use stock_strategy::playbook::profile::{GradeBasis, Graded, StockGrade, StockGradeRecord};
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let record = |session: NaiveDate| StockGradeRecord {
        graded: Graded::Grade {
            grade: StockGrade::A,
            story_ppm: 600_000,
            basis: GradeBasis {
                used: vec!["earn_growth", "news_tone"],
                missing: vec![("earn_surprise", "NO_SURPRISE_ROW".to_owned())],
                weight_used_ppm: 350_000,
            },
        },
        story_session: Some(session),
        as_of_ns: at - 3_600 * 1_000_000_000,
    };
    let case_with = |record: StockGradeRecord| {
        let mut case = setup_case(at);
        case.active
            .members
            .get_mut(S03S)
            .expect("the S03S member")
            .verified
            .compiled
            .frozen
            .ir
            .entry
            .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        let score = pull_score(at, BEST_PULL, &[])
            .with_story(story_day, STORY_C)
            .with_grade_record(record);
        case.raw.score.insert("KRX:005930".to_owned(), score);
        (case, id)
    };

    let (case, id) = case_with(record(story_day));
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "the record's A enters");
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stock_grade_a"], (1, 0), "{capital:?}");
    assert_eq!(capital["stock_grade_from_record"], (1, 0), "{capital:?}");
    assert_eq!(
        capital["stock_grade_missing_earn_surprise__NO_SURPRISE_ROW"],
        (1, 0),
        "{capital:?}"
    );

    let older = NaiveDate::from_ymd_opt(2026, 9, 18).expect("an older session");
    let (case, id) = case_with(record(older));
    let row = assert_refused_by(
        &case,
        &id,
        CandidateDirective::ReleaseTrigger {
            candidate: id.clone(),
            reason: NoTradeReason::CapitalDeny,
            marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
        },
    );
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(
        condition.starts_with("GATE_STOCK_GRADE_NOT_ADMITTED: PB_PULL stock grade C"),
        "{condition}"
    );
    assert!(condition.contains("story run 2026-09-21"), "{condition}");
}

/// The session's AI selection file of the case's candidate (`KRX:005930`, its card's playbook
/// `PB_PULL`): `rows` as `(setup, verdict, decided_at_ns)`, `missing` as `(setup, cause, at_ns)`.
fn ai_file(
    rows: &[(
        &str,
        stock_strategy::playbook::ai_selection::AiFinalGrade,
        i64,
    )],
    missing: &[(
        &str,
        stock_strategy::playbook::ai_selection::AiMissingCause,
        i64,
    )],
) -> stock_strategy::playbook::ai_selection::AiSelectionFile {
    use stock_strategy::playbook::ai_selection::{
        AiConfidence, AiFinalGrade, AiMissingRow, AiRunStatus, AiSelectionFile, AiSelectionRow,
        SCHEMA,
    };
    AiSelectionFile {
        schema: SCHEMA.to_owned(),
        market: "KR".to_owned(),
        session: "2026-09-22".to_owned(),
        run_id: "run-1".to_owned(),
        produced_at_ns: 0,
        model: "claude-opus-5-5".to_owned(),
        prompt_revision: "ai-selection.test".to_owned(),
        status: if missing.is_empty() {
            AiRunStatus::Complete
        } else {
            AiRunStatus::Partial
        },
        rows: rows
            .iter()
            .map(|(setup, grade, at)| AiSelectionRow {
                symbol: "KRX:005930".to_owned(),
                setup: (*setup).to_owned(),
                strategies: vec!["S03S_SWING_PULLBACK_BUY@1.9.0".to_owned()],
                final_grade: *grade,
                rank: (*grade == AiFinalGrade::Final).then_some(2),
                confidence: AiConfidence::Medium,
                decided_at_ns: *at,
                review_id: format!("review-{setup}-{at}"),
                bundle_hash: "00".repeat(32),
                earnings_view: None,
            })
            .collect(),
        missing: missing
            .iter()
            .map(|(setup, cause, at)| AiMissingRow {
                symbol: "KRX:005930".to_owned(),
                setup: (*setup).to_owned(),
                cause: *cause,
                detail: "the call did not answer".to_owned(),
                at_ns: *at,
            })
            .collect(),
    }
}

/// DESK-1101 I-4 (정민님 2026-11-01 "s,a등급 종목들 최종 ai검수 … 종목 최종후보 오르면 그날 매매를 하는
/// 방식" · "AI 늦으면 원래 규칙대로 S/A를 원래 수치로 매매"): on a card that clears every gate before it —
/// the score, the entry grade, the stock grade (an S story on a package declaring S · A) — the AI
/// selection of the session decides the new entry where it gave a verdict: `FINAL` enters, the
/// capital link stating its rank and confidence; `WATCH` and `REJECT` are refused at g19c7
/// (`GATE_AI_NOT_FINAL`, a `CAPITAL_DENY` policy row released `WATCH_GRADE_NOT_ADMITTED`). No
/// verdict enters by the rule, the capital link stating why (`AI_FALLBACK_RULE`): a file that does
/// not hold the card's setup (`AI_NOT_REVIEWED`), no file read (`AI_NO_FILE`), a failed review
/// (`AI_TIMEOUT`), and a review decided after the decision instant (not read: `AI_NOT_REVIEWED`).
/// The AI only narrows: a `FINAL` on a C stock is still the stock grade's refusal.
#[test]
fn a_new_entry_needs_the_ai_selections_final_where_it_gave_a_verdict() {
    use stock_strategy::playbook::ai_selection::{AiFinalGrade, AiMissingCause, AiReading};
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let case_with = |story: &[(&str, f64)], reading: Option<AiReading>| {
        let mut case = setup_case(at);
        case.active
            .members
            .get_mut(S03S)
            .expect("the S03S member")
            .verified
            .compiled
            .frozen
            .ir
            .entry
            .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        let score = pull_score(at, BEST_PULL, &[]).with_story(story_day, story);
        let score = match reading {
            Some(reading) => score.with_ai_reading(reading),
            None => score,
        };
        case.raw.score.insert("KRX:005930".to_owned(), score);
        (case, id)
    };
    let decided = at - 600 * 1_000_000_000;
    let reading = |rows: &[(&str, AiFinalGrade, i64)], missing: &[(&str, AiMissingCause, i64)]| {
        ai_file(rows, missing).reading("KRX:005930", at)
    };

    // FINAL: it enters, the capital link stating the AI's admission beside the stock grade.
    let (case, id) = case_with(
        STORY_S,
        Some(reading(&[("PB_PULL", AiFinalGrade::Final, decided)], &[])),
    );
    let batch = case.ok();
    assert_eq!(batch.plans.len(), 1, "a final candidate enters");
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["stock_grade_s"], (1, 0), "{capital:?}");
    assert_eq!(capital["ai_final"], (1, 0), "{capital:?}");
    assert_eq!(capital["ai_final_rank"], (2, 0), "{capital:?}");
    assert_eq!(capital["ai_final_conf_medium"], (1, 0), "{capital:?}");
    assert!(
        !capital
            .keys()
            .any(|key| key.starts_with("ai_fallback_rule__")),
        "{capital:?}"
    );

    // WATCH and REJECT: refused at g19c7, on the watch list.
    for (grade, code) in [
        (AiFinalGrade::Watch, "WATCH"),
        (AiFinalGrade::Reject, "REJECT"),
    ] {
        let (case, id) = case_with(STORY_S, Some(reading(&[("PB_PULL", grade, decided)], &[])));
        let row = assert_refused_by(
            &case,
            &id,
            CandidateDirective::ReleaseTrigger {
                candidate: id.clone(),
                reason: NoTradeReason::CapitalDeny,
                marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
            },
        );
        let condition = row.missing_condition().unwrap_or_default().to_owned();
        assert!(
            condition.starts_with(&format!(
                "GATE_AI_NOT_FINAL: PB_PULL AI {code} (confidence MEDIUM, review review-PB_PULL-{decided}, decided_at_ns {decided}, session 2026-09-22) - no new entry"
            )),
            "{condition}"
        );
    }

    // No verdict: the rule's entry, the capital link stating why.
    let review_after = at + 1;
    for (reading, cause) in [
        // The file holds another setup's review only.
        (
            Some(reading(&[("PB_BRK", AiFinalGrade::Reject, decided)], &[])),
            "AI_NOT_REVIEWED",
        ),
        // No file read for the session.
        (None, "AI_NO_FILE"),
        // The review failed: a missing row, no verdict.
        (
            Some(reading(
                &[],
                &[("PB_PULL", AiMissingCause::AiTimeout, decided)],
            )),
            "AI_TIMEOUT",
        ),
        // A REJECT decided after the decision instant is not read.
        (
            Some(reading(
                &[("PB_PULL", AiFinalGrade::Reject, review_after)],
                &[],
            )),
            "AI_NOT_REVIEWED",
        ),
    ] {
        let (case, id) = case_with(STORY_S, reading);
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{cause}: the rule's entry");
        let capital = numbers(capital_of(&batch, &id, at));
        assert_eq!(
            capital[&format!("ai_fallback_rule__{cause}")],
            (1, 0),
            "{capital:?}"
        );
        assert!(!capital.contains_key("ai_final"), "{capital:?}");
    }

    // The AI never widens: a final candidate on a C stock is the stock grade's refusal.
    let (case, id) = case_with(
        STORY_C,
        Some(reading(&[("PB_PULL", AiFinalGrade::Final, decided)], &[])),
    );
    let row = assert_refused_by(
        &case,
        &id,
        CandidateDirective::ReleaseTrigger {
            candidate: id.clone(),
            reason: NoTradeReason::CapitalDeny,
            marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
        },
    );
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(
        condition.starts_with("GATE_STOCK_GRADE_NOT_ADMITTED: PB_PULL stock grade C"),
        "{condition}"
    );
}

/// OVERHAUL-1103 O-17 · O-17b (정민님 2026-11-03 SHOP: an intraday candidate the AI never reviewed,
/// entered by the rule the session before its report and −15 % at the next open; 11-04 09:0x
/// "예상 실적이 안좋게 나올거같으면 막던가 … 국장미장 똑같이"): on a card that clears every gate before it,
/// an earnings event reacting within the window refuses the new entry at g19c8
/// (`GATE_EARNINGS_AHEAD{date,hour,source}`, `CAPITAL_DENY`, released `WATCH_GRADE_NOT_ADMITTED` —
/// the candidate stays and is judged again after the event) with no AI verdict (the SHOP path) and
/// with a final one whose view the checker dropped; a final view expecting a miss (or a fall at
/// `MID`) is refused at g19c9 (`AI_EARNINGS_DEFER`); a final `BEAT` or `UNSURE` view enters
/// (`earnings_ai_admitted`, `earnings_ai_expect__…`); the rule's weak expectation under `rule_hold`
/// refuses at g19c8 even a `BEAT`. An event outside the window, an unknown date and an event in the
/// window with the gate off all enter, the capital link stating what was known.
#[test]
fn an_earnings_event_in_the_window_defers_a_new_entry() {
    use stock_strategy::playbook::ai_selection::{AiFinalGrade, AiReading};
    use stock_strategy::playbook::earnings::{
        EarningsAhead, EarningsConfidence, EarningsEvent, EarningsExpect, EarningsHour,
        EarningsReaction, EarningsReading, EarningsSource, EarningsView, Reaction,
    };
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let event_day = NaiveDate::from_ymd_opt(2026, 9, 23).expect("the event's day");
    let event = EarningsEvent {
        date: event_day,
        hour: EarningsHour::Bmo,
        source: EarningsSource::FinnhubCalendar,
        estimated: false,
        reaction_proxy: false,
        window_from: None,
        window_to: None,
        fiscal: Some("2026Q3".to_owned()),
        eps_estimate: Some(0.4684),
        revenue_estimate: Some(3.82e9),
        detail: None,
    };
    let in_window = EarningsAhead::InWindow {
        event: event.clone(),
        reaction: Reaction {
            first: 1,
            last: 1,
            during_today: false,
        },
        window: 2,
        stale: false,
        read_day: story_day,
    };
    let reading = |ahead: EarningsAhead, gated: bool, rule: bool| EarningsReading {
        ahead,
        gated,
        rule_weak: rule.then(|| "지난 실적 반응 4번 중 −1 ATR 이하 2번".to_owned()),
    };
    let case_with = |earnings: EarningsReading, ai: Option<AiReading>| {
        let mut case = setup_case(at);
        case.active
            .members
            .get_mut(S03S)
            .expect("the S03S member")
            .verified
            .compiled
            .frozen
            .ir
            .entry
            .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        let id = case.add_id(
            setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
            BASE_GEOMETRY,
        );
        let score = pull_score(at, BEST_PULL, &[])
            .with_story(story_day, STORY_S)
            .with_earnings(earnings);
        let score = match ai {
            Some(ai) => score.with_ai_reading(ai),
            None => score,
        };
        case.raw.score.insert("KRX:005930".to_owned(), score);
        (case, id)
    };
    let decided = at - 600 * 1_000_000_000;
    let final_with = |view: Option<EarningsView>| {
        let mut file = ai_file(&[("PB_PULL", AiFinalGrade::Final, decided)], &[]);
        file.rows[0].earnings_view = view;
        file.reading("KRX:005930", at)
    };
    let view = |expect, reaction, confidence| EarningsView {
        expect,
        reaction,
        confidence,
        reasons: vec!["ERN-NEXT".to_owned()],
        event_date: Some("2026-09-23".to_owned()),
    };
    let release = |id: &CandidateId| CandidateDirective::ReleaseTrigger {
        candidate: id.clone(),
        reason: NoTradeReason::CapitalDeny,
        marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
    };
    let head = "GATE_EARNINGS_AHEAD{date=2026-09-23,hour=BMO,source=FINNHUB_CALENDAR}: KRX:005930 PB_PULL earnings 2026-09-23 BMO";

    // No AI verdict (the SHOP path: an intraday candidate the AI never read): refused at g19c8.
    let (case, id) = case_with(reading(in_window.clone(), true, false), None);
    let row = assert_refused_by(&case, &id, release(&id));
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(condition.starts_with(head), "{condition}");
    assert!(
        condition.ends_with("- no new entry until the event has traded"),
        "{condition}"
    );

    assert!(condition.contains("- no AI earnings view -"), "{condition}");

    // A final review whose earnings view the checker dropped: held the same way.
    let (case, id) = case_with(
        reading(in_window.clone(), true, false),
        Some(final_with(None)),
    );
    let row = assert_refused_by(&case, &id, release(&id));
    assert!(
        row.missing_condition()
            .unwrap_or_default()
            .starts_with(head),
        "{row:?}"
    );

    // A final BEAT (and an UNSURE) view enters, stated.
    for (expect, reaction, word) in [
        (EarningsExpect::Beat, EarningsReaction::Up, "BEAT"),
        (EarningsExpect::Unsure, EarningsReaction::Unsure, "UNSURE"),
    ] {
        let (case, id) = case_with(
            reading(in_window.clone(), true, false),
            Some(final_with(Some(view(
                expect,
                reaction,
                EarningsConfidence::Mid,
            )))),
        );
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{word}: the AI's view admits it");
        let capital = numbers(capital_of(&batch, &id, at));
        assert_eq!(capital["earnings_ai_admitted"], (1, 0), "{capital:?}");
        assert_eq!(
            capital[format!("earnings_ai_expect__{word}").as_str()],
            (1, 0),
            "{capital:?}"
        );
    }

    // A final MISS view, and a DOWN at MID: refused at g19c9, the view stated.
    for (expect, reaction) in [
        (EarningsExpect::Miss, EarningsReaction::Flat),
        (EarningsExpect::Inline, EarningsReaction::Down),
    ] {
        let (case, id) = case_with(
            reading(in_window.clone(), true, false),
            Some(final_with(Some(view(
                expect,
                reaction,
                EarningsConfidence::Mid,
            )))),
        );
        let row = assert_refused_by(&case, &id, release(&id));
        let condition = row.missing_condition().unwrap_or_default().to_owned();
        assert!(
            condition.starts_with(
                "AI_EARNINGS_DEFER{date=2026-09-23,hour=BMO,source=FINNHUB_CALENDAR}: KRX:005930 PB_PULL"
            ),
            "{condition}"
        );
        assert!(condition.contains("expects a bad result"), "{condition}");
    }

    // The rule hold on and the rule reading the event weak: even a BEAT view is held at g19c8.
    let (case, id) = case_with(
        reading(in_window.clone(), true, true),
        Some(final_with(Some(view(
            EarningsExpect::Beat,
            EarningsReaction::Up,
            EarningsConfidence::High,
        )))),
    );
    let row = assert_refused_by(&case, &id, release(&id));
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(condition.starts_with(head), "{condition}");
    assert!(
        condition.contains("the rule reads the expectation weak"),
        "{condition}"
    );

    // Outside the window, an unknown date, an ungated market: each enters, stated.
    for (earnings, key, value) in [
        (
            reading(
                EarningsAhead::Clear {
                    next: Some((event.clone(), Some(5))),
                },
                true,
                false,
            ),
            "earnings_next_sessions",
            5,
        ),
        (
            reading(
                EarningsAhead::Unknown {
                    cause: "EARNINGS_NOT_COVERED".to_owned(),
                    estimate: None,
                },
                true,
                false,
            ),
            "earnings_date_missing__EARNINGS_NOT_COVERED",
            1,
        ),
        (
            reading(in_window.clone(), false, false),
            "earnings_in_window_ungated",
            1,
        ),
    ] {
        let (case, id) = case_with(earnings, None);
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{key}: enters");
        let capital = numbers(capital_of(&batch, &id, at));
        assert_eq!(capital[key], (value, 0), "{capital:?}");
    }
}

/// S09 1.10.0 as the repository ships it (OVERHAUL-1103 O-18): its discovery rule
/// (`D1_SETUPS_VALUE_V1`, the D3 pair's) is lent to the D3 filter cases' S03S member.
static S09_1_10_0: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(include_str!(
        "../../../strategies/packages/S09_VALUE_PULLBACK_BUY/1.10.0/strategy.toml"
    ))
});

/// A selection run of 2026-09-21 whose D3 filter is `d3f` (OVERHAUL-1103 O-18).
fn select_run(
    d3f: stock_strategy::candidate_tags::D3Filter,
) -> stock_strategy::candidate_tags::SelectReading {
    stock_strategy::candidate_tags::SelectReading::Judged {
        session: NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session"),
        rule_a: Some(true),
        rule_b: None,
        d3f,
    }
}

/// OVERHAUL-1103 O-18 (정민님 2026-11-03 23:0x "D3 유지 · 3년 고점 대비 −54 % 초과 하락 또는 영업이익 적자면
/// 신규 진입 없음 · 데이터가 없는 종목은 거르지 않음"): on a card that clears every gate before it — the
/// score, the entry grade, the stock grade (an S story), the AI (no file: the rule's) — a new
/// `D3_DOWNTREND_SUPPORT_LADDER` entry of a package that reads the D3 filter in the account's
/// market (`entry.d3_filter_markets`) is refused at g19c10 when the selection run judged the stock a
/// hit — the drawdown alone, or the operating loss alone (`GATE_D3_FILTER_HIT`, a `CAPITAL_DENY`
/// policy row released `WATCH_D3_FILTER_HIT`, the counterfactual a policy one). A clear filter, an
/// undecided one (a part unknown, the other clear), an unknown run and no run at all enter, the
/// capital link stating which. The filter reads nothing where the package does not declare it, in
/// a market it does not name, or on another pair.
#[test]
fn a_new_d3_entry_is_refused_on_a_d3_filter_hit_and_unknown_never_refuses() {
    use stock_strategy::candidate_tags::{D3Filter, SelectReading};
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let d3 = || {
        CandidateId::new(
            "KRX:005930",
            S03S,
            S03S_VERSION,
            "D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4",
            Horizon::Days,
            1,
        )
        .expect("candidate id")
    };
    // The S03S member — on S09's discovery rule for the D3 pair —, S · A, the filter in `markets`.
    let case_with = |markets: Option<&[&str]>, id: CandidateId, reading: Option<SelectReading>| {
        let mut case = setup_case(at);
        let ir = &mut case
            .active
            .members
            .get_mut(S03S)
            .expect("the S03S member")
            .verified
            .compiled
            .frozen
            .ir;
        if id.structural_scope().starts_with("D1_SETUP_D3_") {
            ir.discovery.policy_ref = S09_1_10_0.compiled.frozen.ir.discovery.policy_ref.clone();
        }
        ir.entry.stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        ir.entry.d3_filter_markets =
            markets.map(|markets| markets.iter().map(|m| (*m).to_owned()).collect());
        let id = case.add_at_floor(
            id,
            Geometry {
                entry: 10_000,
                stop: Some(9_300),
                target: None,
            },
            Some(9_500),
        );
        let score = pull_score(at, BEST_PULL, &[]).with_story(story_day, STORY_S);
        let score = match reading {
            Some(reading) => score.with_select_reading(reading),
            None => score,
        };
        case.raw.score.insert("KRX:005930".to_owned(), score);
        (case, id)
    };
    let hit_deep = D3Filter {
        hit: Some(true),
        dd756_deep: Some(true),
        operating_loss: None,
    };
    let hit_loss = D3Filter {
        hit: Some(true),
        dd756_deep: Some(false),
        operating_loss: Some(true),
    };

    // A hit — the drawdown alone (the operating profit unknown), the operating loss alone.
    for (d3f, words) in [
        (
            hit_deep,
            "dd756_deep yes (bound -0.543), operating_loss unknown (latest annual), selection run session 2026-09-21",
        ),
        (
            hit_loss,
            "dd756_deep no (bound -0.543), operating_loss yes (latest annual), selection run session 2026-09-21",
        ),
    ] {
        let (case, id) = case_with(Some(&["KR"][..]), d3(), Some(select_run(d3f)));
        let row = assert_refused_by(
            &case,
            &id,
            CandidateDirective::ReleaseTrigger {
                candidate: id.clone(),
                reason: NoTradeReason::CapitalDeny,
                marker: Some("WATCH_D3_FILTER_HIT".to_owned()),
            },
        );
        let condition = row.missing_condition().unwrap_or_default().to_owned();
        assert!(
            condition.starts_with("GATE_D3_FILTER_HIT: PB_PULL KRX:005930 D3 filter hit - "),
            "{condition}"
        );
        assert!(condition.contains(words), "{condition}");
    }

    // Not a hit: a clear filter, an undecided one, an unknown run, no run read — the rule's entry.
    for (reading, state) in [
        (
            Some(select_run(D3Filter {
                hit: Some(false),
                dd756_deep: Some(false),
                operating_loss: Some(false),
            })),
            "d3_filter_clear",
        ),
        (
            Some(select_run(D3Filter {
                hit: None,
                dd756_deep: Some(false),
                operating_loss: None,
            })),
            "d3_filter_undecided",
        ),
        (
            Some(SelectReading::Unknown("오래된 판정".to_owned())),
            "d3_filter_unknown",
        ),
        (None, "d3_filter_unread"),
    ] {
        let (case, id) = case_with(Some(&["KR"][..]), d3(), reading);
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{state}: the rule's entry");
        let capital = numbers(capital_of(&batch, &id, at));
        assert_eq!(capital[state], (1, 0), "{capital:?}");
    }

    // A hit where the filter does not read: a package that declares none (S09 1.9.0's), a market
    // it does not name (the account is KR), another pair.
    let other = setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4");
    for (markets, id, why) in [
        (None, d3(), "no declaration"),
        (Some(&["US"][..]), d3(), "another market"),
        (Some(&["KR"][..]), other, "another pair"),
    ] {
        let (case, id) = case_with(markets, id, Some(select_run(hit_deep)));
        let batch = case.ok();
        assert_eq!(batch.plans.len(), 1, "{why}: the filter reads nothing");
        let capital = numbers(capital_of(&batch, &id, at));
        assert!(
            !capital.keys().any(|key| key.starts_with("d3_filter_")),
            "{why}: {capital:?}"
        );
    }
}

/// 2026-10-28 (coordinator: the event packages get the S/A gate too): a draft with no score card
/// (S04's here, as S07 / S08's PB-EVT) on a package that declares `[entry] stock_grades` is graded
/// from the sources alone, in the order every card follows (record, then the story run with its
/// as-of, then ungraded): an S story enters; a C story and no story at all are refused at g19c6,
/// "(no score card)" in the condition. A package declaring none gates nothing (the C stock enters).
#[test]
fn a_draft_without_a_card_is_gated_on_the_stocks_own_grade() {
    let at = at_default();
    let story_day = NaiveDate::from_ymd_opt(2026, 9, 21).expect("the run's session");
    let case_with = |story: Option<&[(&str, f64)]>, declared: bool| {
        let mut case = Case::new(at);
        if declared {
            case.active
                .members
                .get_mut(S04)
                .expect("the S04 member")
                .verified
                .compiled
                .frozen
                .ir
                .entry
                .stock_grades = Some(vec!["S".to_owned(), "A".to_owned()]);
        }
        let id = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
        let score = default_score(at, "KRX:000660");
        let score = match story {
            Some(columns) => score.with_story(story_day, columns),
            None => score,
        };
        case.raw.score.insert("KRX:000660".to_owned(), score);
        (case, id)
    };

    let (case, _) = case_with(Some(STORY_S), true);
    assert_eq!(case.ok().plans.len(), 1, "an S stock enters without a card");

    for (story, stated) in [(Some(STORY_C), "grade C"), (None, "ungraded")] {
        let (case, id) = case_with(story, true);
        let row = assert_refused_by(
            &case,
            &id,
            CandidateDirective::ReleaseTrigger {
                candidate: id.clone(),
                reason: NoTradeReason::CapitalDeny,
                marker: Some("WATCH_GRADE_NOT_ADMITTED".to_owned()),
            },
        );
        let condition = row.missing_condition().unwrap_or_default().to_owned();
        assert!(
            condition.starts_with(&format!(
                "GATE_STOCK_GRADE_NOT_ADMITTED: BASE (no score card) stock {stated}"
            )),
            "{condition}"
        );
        assert!(
            condition.contains("(S·A·B, rule stock-grade."),
            "{condition}"
        );
    }

    let (case, _) = case_with(Some(STORY_C), false);
    assert_eq!(case.ok().plans.len(), 1, "no declaration, no gate");
}

/// Lead 46 pre-install review 8 (decision h, one order): the grade orders every draft of a
/// tick, setup or not. A C2 T4 setup draft scored C ([`C_GRADE_PULL`], admitted here: the entry
/// grades widened to C) is judged after a breakout draft with no card
/// (the base grade B), whose entry key is the later one; before, every setup draft came first.
#[test]
fn the_grade_orders_setup_and_other_drafts_alike() {
    let at = at_default();
    let c_grade = C_GRADE_PULL;
    let mut case = setup_case(at);
    case.policy.entry_grades =
        EntryGrades::new(["A", "B", "C"].map(str::to_owned)).expect("grades");
    let setup = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, c_grade, &[]));
    let breakout = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    let (batch, _) = case.run().expect("plans");
    let order: Vec<String> = capital_links(&batch)
        .iter()
        .map(|link| link.item.id().to_string())
        .collect();
    assert_eq!(
        order,
        [
            format!("capital:{breakout}@{at}"),
            format!("capital:{setup}@{at}")
        ],
        "grade B before grade C, whatever the class"
    );
    assert_eq!(
        numbers(capital_of(&batch, &setup, at))["score_grade_c"],
        (1, 0)
    );
}

/// Lead 46 C2 review 1: a PB-MOM draft (S11, no Family fact — the deployed set has no Family
/// producer) is priced by its rule's archetype, `BREAKOUT` 300 bp — the cap its trigger fires
/// under — so E 10,000 rests at 10,300, where an E × 1.02 fire still fills; the Family's
/// default (100 bp, 10,100) would rest under the market.
#[test]
fn a_momentum_draft_is_priced_by_its_rule_cap() {
    let at = at_default();
    let mut case = Case::new(at);
    case.active
        .members
        .insert(S11.to_string(), member(S11, None));
    let id = case.add_id(
        CandidateId::new(
            "KRX:005930",
            S11,
            "1.0.0",
            "M1_INTRADAY_MOMENTUM",
            Horizon::Intraday,
            1,
        )
        .expect("candidate id"),
        BASE_GEOMETRY,
    );
    case.facts("KRX:005930").family = None;
    let score = entry_gate::ScoreRaw::of(
        &entry_gate::ScoreAt {
            market: MarketId::Kr,
            instrument: "KRX:005930",
            at,
            entry: Some(price(BASE_GEOMETRY.entry)),
            stop: BASE_GEOMETRY.stop.map(price),
            playbook: Some(Playbook::Mom),
        },
        &[
            (stock_strategy::playbook::score::CATALYST_TODAY, 1.0),
            (stock_strategy::playbook::score::VWAP_POSITION_SIGMA, 1.0),
        ],
        &[],
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), score.clone());
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    assert_eq!(batch.plans[0].intents[0].limit(), Some(price(10_300)));

    // 2026-10-29: on the V2 ladder pin, its X stated, PB-MOM still enters once — its cushion is
    // an M3 ATR's, which cannot space D1 legs (the staged entry is every other playbook's).
    let mut case = Case::new(at);
    case.active
        .members
        .insert(S11.to_string(), on_ladder_v2(S11));
    let id = case.add_at_floor(
        CandidateId::new(
            "KRX:005930",
            S11,
            "1.0.0",
            "M1_INTRADAY_MOMENTUM",
            Horizon::Intraday,
            1,
        )
        .expect("candidate id"),
        BASE_GEOMETRY,
        Some(9_600),
    );
    case.facts("KRX:005930").family = None;
    case.raw.score.insert("KRX:005930".to_owned(), score);
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    assert!(batch.setup_ladders.is_empty(), "PB-MOM: one entry, no legs");
}

/// STR-32 §0-3 5: the threshold sits at 0.35 — a score of 0.3125 with ample
/// coverage stays out, said with its score; a coverage under 0.5 is grade B
/// and enters at the base risk (C2 T4, risk 500: 50,000 / 500 = 100).
///
/// ```text
/// 0.31: zone_evidence_count f 1 (w 70k) + zone_timeframe_count f 1 (w 70k) + zone_hold_at_e f 1
///       (w 60k), the other eight known PULL rows f 0 (w 440k), the rest unknown:
///       ⌊200,000 × 10⁶ / 640,000⌋ = 312,500 < 350,000 → D
/// sparse: zone rows (2 × 70k + hold 60k) at f 1, next_resistance_r (60k), rs market (45k) and
///         rs sector (45k) at f 0 known = 350k < 500k → B
/// ```
///
/// F-20 (FEAT-SCORE-READINGS): `sparse` states `next_resistance_r` (1 R, f 0) beside the zone
/// rows — the layer reads both off one `STRUCTURE.CONFLUENCE` fact, so with the zone at `E`
/// known the room is known too (a band above: its R; none: `NO_BAND_ABOVE`, f 1). Its coverage
/// is 350,000 where it was 290,000 and its score 571,428 where it was 689,655; the grade (B), the
/// low coverage and the quantity (100) are the same.
#[test]
fn the_entry_threshold_is_a_score_of_point_three_five() {
    let at = at_default();
    let thirty: &[(&str, f64)] = &[
        ("zone_evidence_count", 4.0),
        ("zone_timeframe_count", 3.0),
        ("zone_hold_at_e", 1.0),
        ("trend_d1_hh_hl", 0.0),
        ("tiers_alignment_rank", 0.0),
        ("trend_w1_hh_hl", 0.0),
        ("trend_sma50_slope_pct", 0.0),
        ("pullback_volume_ratio", 1.0),
        ("rs_3m_vs_market_pp", 0.0),
        ("rs_3m_vs_sector_pp", 0.0),
        ("next_resistance_r", 1.0),
    ];
    let mut case = setup_case(at);
    let id = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, thirty, &[]));
    let row = assert_refused_watching(&case, &id);
    let condition = row.missing_condition().unwrap_or_default().to_owned();
    assert!(
        condition.contains("score_ppm 312500 under 350000"),
        "{condition}"
    );

    // Rule .8: a coverage under half is recorded, the grade the score's — the zone rows at
    // f = 1 (70k + 70k + 60k), the room and both RS rows at 0 (150k): 200,000 / 350,000 =
    // 571,428 → B.
    let sparse: &[(&str, f64)] = &[
        ("zone_evidence_count", 4.0),
        ("zone_timeframe_count", 3.0),
        ("zone_hold_at_e", 1.0),
        ("next_resistance_r", 1.0),
        ("rs_3m_vs_market_pp", 0.0),
        ("rs_3m_vs_sector_pp", 0.0),
    ];
    let mut case = setup_case(at);
    case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, sparse, &[]));
    let batch = case.ok();
    let capital = numbers(capital_links(&batch)[0]);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 100);
    assert_eq!(capital["score_grade_b"], (1, 0));
    assert_eq!(capital["score_coverage_low"], (1, 0));
    assert_eq!(capital["score_coverage_ppm"], (350_000, 6));
    assert_eq!(capital["score_ppm"], (571_428, 6));
}

/// The regular session's last minute holds new entries (`SESSION_CLOSING`):
/// an order sent then is withdrawn at the next clock (`ENTRY_WINDOW_CLOSED`).
#[test]
fn no_new_entry_in_the_sessions_last_minute() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    case.facts("KRX:005930").session_after_lead = Some(SessionState::CloseAuction);
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    assert!(
        row.missing_condition()
            .unwrap()
            .starts_with("SESSION_CLOSING"),
        "{:?}",
        row.missing_condition()
    );
}

// ── FLOW-1018 §1-4 (T1.4): the setup-type risk table ─────────────────────────

/// `strategy`'s member on the setup-type risk table: its risk budget swapped for
/// `SETUP_TYPE_RISK_TIERS_V1`, its tranche and loss policies kept (the V6 packages' switch).
fn on_tiers(strategy: &str) -> ActiveMember {
    let CapitalPolicy::RiskBased {
        tranche_policy_ref,
        loss_definition_ref,
        ..
    } = &package(strategy).compiled.frozen.ir.capital_policy
    else {
        panic!("{strategy} is RISK_BASED");
    };
    let tiers = CapitalPolicy::risk_based(
        SETUP_TYPE_RISK_TIERS_V1,
        tranche_policy_ref,
        loss_definition_ref,
    )
    .expect("the setup-type capital policy");
    member(strategy, Some(tiers))
}

/// [`setup_case`] with S04 and S03S both on the setup-type risk table.
fn tiers_case(at: i64) -> Case {
    let mut case = setup_case(at);
    for strategy in [S04, S03S] {
        case.active
            .members
            .insert(strategy.to_string(), on_tiers(strategy));
    }
    case
}

/// FLOW-1018 §1-4 (정민님 10-18 4′ "매집형 작게"): on the setup-type table an immediate entry
/// takes the most risk and an accumulation ladder the least — the reverse of the flat 0.5 % and
/// its 4 % profile. One lookup each, on 10 000 000 at grade B:
///
/// ```text
/// S04 trigger, no pair (T-I)  1R 150 000 = 1.5 %   qty ⌊150 000 / 800⌋ = 187   (cap ⌊3 000 000 / 10 300⌋ = 291)
/// C2 T4 (T-II)                1R 125 000 = 1.25 %  qty ⌊125 000 / 500⌋ = 250   (cap 300)
/// C4 T4 ladder (T-III)        1R 100 000 = 1.0 %   budget min(100 000, 150 153) = 100 000
///                                                  q ⌊100 000 / 1 470⌋ = 68 a tranche, 204 in all,
///                                                  risk 68 × 1 470 = 99 960, notional 68 × 29 370 = 1 997 160
/// ```
///
/// Each capital link states its type and base (`setup_risk_type_<t>` = 1, `setup_risk_base_ppm`).
#[test]
fn t1_breakout_gets_more_risk_than_t3_ladder() {
    let at = at_default();

    let mut case = tiers_case(at);
    let s04 = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &s04, at));
    assert_eq!(capital["qty"], (187, 0));
    assert_eq!(capital["budget_1r"], (150_000, 0));
    assert_eq!(capital["setup_risk_type_t_i"], (1, 0));
    assert_eq!(capital["setup_risk_base_ppm"], (15_000, 0));

    let mut case = tiers_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &c2, at));
    assert_eq!(capital["qty"], (250, 0));
    assert_eq!(capital["budget_1r"], (125_000, 0));
    assert_eq!(capital["setup_risk_type_t_ii"], (1, 0));
    assert_eq!(capital["setup_risk_base_ppm"], (12_500, 0));

    let mut case = tiers_case(at);
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_300),
            target: None,
        },
        Some(9_500),
    );
    let batch = case.ok();
    assert_eq!(
        batch.plans[0].intents[0].qty(),
        Qty::new(68, 0).expect("qty")
    );
    let capital = numbers(capital_of(&batch, &c4, at));
    for (label, raw) in [
        ("qty", 68),
        ("budget_1r", 100_000),
        ("planned_qty", 204),
        ("planned_risk", 99_960),
        ("planned_notional", 1_997_160),
        ("setup_risk_type_t_iii", 1),
        ("setup_risk_base_ppm", 10_000),
    ] {
        assert_eq!(capital[label], (raw, 0), "{label}");
    }

    // The flat rate's links state no type: nothing changes until a package names the table.
    let mut case = setup_case(at);
    let flat = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &flat, at));
    assert_eq!(capital["budget_1r"], (50_000, 0));
    assert!(
        !capital.keys().any(|key| key.starts_with("setup_risk_")),
        "{capital:?}"
    );
}

/// FLOW-1018 §1-4: a T-III profile ladder's planned loss — at `H`, every leg filled at plan — is
/// the type table's 1.0 % (100 000 on 10 000 000), not the profile's own 4 %
/// (`ladder_profile_loss_pct`, a flat-rate package's): C3 T4 in S03S 1.1.0's KR profile, `E` 10 000,
/// `X` 9 500, `H` 9 300. The kernel never passes `L`; at its notional cap 30 % the plan's risk is
/// still over the old 0.5 % 1R.
#[test]
fn ladder_full_fill_loss_is_the_t3_budget() {
    let at = at_default();
    let mut case = tiers_case(at);
    let c3 = case.add_at_floor(
        setup_candidate("KRX:005930", "C3_SMA50_FIRST_TOUCH", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_300),
            target: None,
        },
        Some(9_500),
    );
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &c3, at));
    let (planned, _) = capital["planned_risk"];
    assert!(
        planned <= 100_000 && planned > 50_000,
        "planned risk {planned}"
    );
    assert_eq!(
        capital["budget_1r"],
        (planned, 0),
        "the lot's 1R is the plan's loss"
    );
    assert_eq!(capital["setup_risk_type_t_iii"], (1, 0));
    assert_eq!(capital["setup_risk_base_ppm"], (10_000, 0));
}

/// FLOW-1018 §1-4: the grade steps the type's base once — C2 T4 (T-II) at grade A
/// ([`BEST_PULL`]) is 12 500 × 1.25 = 15 625 ppm, exact (the flat rate floors 62.5 bp to 62) —
/// and the notional cap still clips after it: ⌊156 250 / 500⌋ = 312 over ⌊3 000 000 / 10 000⌋ =
/// 300 → 300; the 1R stays the budget.
#[test]
fn the_notional_cap_still_clips_after_the_tier() {
    let at = at_default();
    let mut case = tiers_case(at);
    let c2 = case.add_id(
        setup_candidate("KRX:005930", "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    case.raw
        .score
        .insert("KRX:005930".to_owned(), pull_score(at, BEST_PULL, &[]));
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &c2, at));
    assert_eq!(capital["qty"], (300, 0));
    assert_eq!(capital["budget_1r"], (156_250, 0));
    assert_eq!(capital["setup_risk_type_t_ii"], (1, 0));
}

// ── FLOW-1018 §1-4 (T1.4): the sector role ──────────────────────────────────

/// The sector the role cases contend in.
fn semis() -> SectorId {
    SectorId::new("SEMIS").expect("sector")
}

/// [`default_score`] of `instrument` at `at` stating its 3-month RS against its sector as
/// `sector_pp` %p (`rs_3m_vs_sector_pp`, the sector's members — no index table in a case).
fn rs_score(at: i64, instrument: &str, sector_pp: f64) -> entry_gate::ScoreRaw {
    entry_gate::ScoreRaw::of(
        &entry_gate::ScoreAt {
            market: MarketId::Kr,
            instrument,
            at,
            entry: None,
            stop: None,
            playbook: None,
        },
        &[
            (stock_strategy::playbook::score::RS_3M_VS_MARKET_PP, 11.0),
            (
                stock_strategy::playbook::score::RS_3M_VS_SECTOR_PP,
                sector_pp,
            ),
        ],
        &[],
    )
}

/// An S04 trigger of `instrument` on the base geometry in [`semis`], its RS `sector_pp` (`None`:
/// [`default_score`]'s, which states no sector RS).
fn semis_trigger(case: &mut Case, instrument: &str, sector_pp: Option<f64>) -> CandidateId {
    let id = case.add(instrument, "BASE", BASE_GEOMETRY);
    case.facts(instrument).sector = Some(semis());
    if let Some(pp) = sector_pp {
        let at = case.at;
        case.raw
            .score
            .insert(instrument.to_owned(), rs_score(at, instrument, pp));
    }
    id
}

/// `cash` free and one held position of `notional` — as the runner states one: in the
/// unclassified bucket (no facts of its own), its sector in [`PlanMarket::held_sectors`] — with
/// its RS `sector_pp` stated (the case's sources read it through a sectorless fact) — an open lot
/// of the account.
fn hold_in(
    case: &mut Case,
    cash: i64,
    (instrument, sector, notional): (&str, SectorId, i64),
    sector_pp: f64,
) {
    case.account = account(cash, 0, &[(instrument, notional)]);
    case.market
        .held_sectors
        .insert(instrument.to_owned(), sector);
    let at = case.at;
    case.market
        .instruments
        .insert(instrument.to_owned(), facts(at));
    case.raw
        .score
        .insert(instrument.to_owned(), rs_score(at, instrument, sector_pp));
}

/// FLOW-1018 §1-4 (정민님 10-18 4′ "같은 섹터는 강한 쪽 크게"): two S04 triggers in one sector on
/// the setup-type table — RS 15 %p against the sector leads at ×1.0, RS 5 %p follows at ×0.5. An
/// allotment of the one lookup (T-I × grade B × role), recorded on each capital link:
///
/// ```text
/// leader    1R 10 000 000 × 15 000 ppm          = 150 000   qty ⌊150 000 / 800⌋ = 187
/// follower  1R 10 000 000 × 15 000 × 0.5 ppm    =  75 000   qty ⌊ 75 000 / 800⌋ =  93
/// ```
#[test]
fn sector_leader_takes_full_follower_half() {
    let at = at_default();
    let mut case = tiers_case(at);
    let strong = semis_trigger(&mut case, "KRX:005930", Some(15.0));
    let weak = semis_trigger(&mut case, "KRX:000660", Some(5.0));
    let batch = case.ok();
    let lead = numbers(capital_of(&batch, &strong, at));
    let follow = numbers(capital_of(&batch, &weak, at));
    for (label, raw) in [
        ("qty", 187),
        ("budget_1r", 150_000),
        ("sector_role_leader", 1),
        ("sector_contenders", 2),
    ] {
        assert_eq!(lead[label], (raw, 0), "leader {label}");
    }
    for (label, raw) in [
        ("qty", 93),
        ("budget_1r", 75_000),
        ("sector_role_follower", 1),
        ("sector_contenders", 2),
    ] {
        assert_eq!(follow[label], (raw, 0), "follower {label}");
    }
    // The flat rate has no role: the same two on S04 as it ships size alike, no role stated.
    let mut case = Case::new(at);
    let strong = semis_trigger(&mut case, "KRX:005930", Some(15.0));
    let weak = semis_trigger(&mut case, "KRX:000660", Some(5.0));
    let batch = case.ok();
    for id in [&strong, &weak] {
        let capital = numbers(capital_of(&batch, id, at));
        assert_eq!(capital["budget_1r"], (50_000, 0));
        for label in [
            "sector_role_leader",
            "sector_role_follower",
            "sector_contenders",
            "sector_rank_unknown",
        ] {
            assert!(!capital.contains_key(label), "{label}: {capital:?}");
        }
    }
}

/// FLOW-1018 §1-4: never a cut on what is not known — an entry whose RS is unknown, the entry
/// beside it whose peer's RS is unknown, and an entry with no sector each take the full ×1.0,
/// stating `sector_rank_unknown` and why.
#[test]
fn unknown_sector_or_rs_is_neutral() {
    let at = at_default();
    let mut case = tiers_case(at);
    let known = semis_trigger(&mut case, "KRX:005930", Some(15.0));
    let unknown = semis_trigger(&mut case, "KRX:000660", None);
    let unsectored = case.add("KRX:035720", "BASE", BASE_GEOMETRY);
    let batch = case.ok();
    for (id, cause) in [
        (&unknown, "sector_rank_missing__SECTOR_UNMAPPED"),
        (&known, "sector_rank_missing__PEER_RS_UNKNOWN"),
        (&unsectored, "sector_rank_missing__SECTOR_UNKNOWN"),
    ] {
        let capital = numbers(capital_of(&batch, id, at));
        assert_eq!(capital["budget_1r"], (150_000, 0), "{cause}");
        assert_eq!(capital["qty"], (187, 0), "{cause}");
        assert_eq!(capital["sector_rank_unknown"], (1, 0), "{cause}");
        assert_eq!(capital[cause], (1, 0), "{cause}");
        assert!(
            !capital.contains_key("sector_role_follower"),
            "{cause}: {capital:?}"
        );
    }
}

/// FLOW-1018 §1-4: an open lot contends but is never resized — held in the sector at RS 20 %p it
/// leads, so a new entry at 15 %p follows (×0.5); a new entry at 25 %p leads (×1.0) and the
/// held lot is asked nothing. The base stays 10 000 000 (9 000 000 cash + 1 000 000 held).
#[test]
fn open_lots_are_not_resized_by_a_new_leader() {
    let at = at_default();
    let held = ("KRX:035420", semis(), 1_000_000);

    let mut case = tiers_case(at);
    hold_in(&mut case, 9_000_000, held.clone(), 20.0);
    let follower = semis_trigger(&mut case, "KRX:005930", Some(15.0));
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &follower, at));
    assert_eq!(capital["sector_role_follower"], (1, 0));
    assert_eq!(capital["sector_contenders"], (2, 0));
    assert_eq!(capital["budget_1r"], (75_000, 0));

    let mut case = tiers_case(at);
    hold_in(&mut case, 9_000_000, held, 20.0);
    let leader = semis_trigger(&mut case, "KRX:005930", Some(25.0));
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &leader, at));
    assert_eq!(capital["sector_role_leader"], (1, 0));
    assert_eq!(capital["budget_1r"], (150_000, 0));
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&leader, at)],
        "the held lot is asked nothing"
    );
}

/// 정민님 2026-10-20: the capital order is grade → sector composite → score → entry key (the role
/// sizes, it orders nothing). Two C2 T4 setup drafts (T-II, 1.25 %) of grade B in one sector at
/// one card score and ADV, the follower (RS 3.5 against the sector) triggered first: the leader
/// (RS 4, the higher RS percentile — composite 0.65 over 0.35) still takes the cash first — 2 505 000
/// free (7 495 000 held in another sector keeps the base 10 000 000) holds the leader's 250 ×
/// 10 000 and its fee and not one share of the follower's 125 × 10 000 beside it; the follower
/// first would have left the leader short.
#[test]
fn allocation_is_grade_then_sector_composite() {
    let at = at_default();
    let mut case = tiers_case(at);
    hold_in(
        &mut case,
        2_505_000,
        (
            "KRX:105560",
            SectorId::new("BANKS").expect("sector"),
            7_495_000,
        ),
        0.0,
    );
    let weak = pull_trigger(&mut case, "KRX:000660", (17.0, 3.5), Some(1_000_000_000));
    let strong = pull_trigger(&mut case, "KRX:005930", (16.0, 4.0), Some(1_000_000_000));
    let batch = case.ok();
    assert_eq!(
        allocation_order(&batch),
        [
            (entry_intent_id(&strong, at), true),
            (entry_intent_id(&weak, at), false)
        ]
    );
    let capital = numbers(capital_of(&batch, &strong, at));
    assert_eq!(capital["sector_role_leader"], (1, 0));
    assert_eq!(capital["qty"], (250, 0));
    assert_eq!(capital["score_ppm"], (600_000, 6));
    assert_eq!(capital["sector_composite_ppm"], (650_000, 6));
}

// ── 정민님 2026-10-20: the sector composite and the same-sector holding cap ───

/// PB-PULL's score readings of `instrument`'s C2 T4 draft on [`BASE_GEOMETRY`] at `at`: its
/// 3-month RS against the market `rs.0` %p and against its sector `rs.1` %p alone — the table's
/// two RS rows weigh alike, so the card scores their mean (0..20 and 0..10 lines).
fn pull_rs_score(at: i64, instrument: &str, rs: (f64, f64)) -> entry_gate::ScoreRaw {
    entry_gate::ScoreRaw::of(
        &entry_gate::ScoreAt {
            market: MarketId::Kr,
            instrument,
            at,
            entry: Some(price(BASE_GEOMETRY.entry)),
            stop: BASE_GEOMETRY.stop.map(price),
            playbook: Some(Playbook::Pull),
        },
        &[
            (stock_strategy::playbook::score::RS_3M_VS_MARKET_PP, rs.0),
            (stock_strategy::playbook::score::RS_3M_VS_SECTOR_PP, rs.1),
        ],
        &[],
    )
}

/// A C2 T4 setup draft of `instrument` on [`BASE_GEOMETRY`] in [`semis`], carded on PB-PULL at its
/// RS `rs` ([`pull_rs_score`]), its ADV `adv` (KRW; `None` = not known).
fn pull_trigger(
    case: &mut Case,
    instrument: &str,
    rs: (f64, f64),
    adv: Option<i64>,
) -> CandidateId {
    let id = case.add_id(
        setup_candidate(instrument, "C2_EMA21_PULLBACK", "T4"),
        BASE_GEOMETRY,
    );
    let facts = case.facts(instrument);
    facts.sector = Some(semis());
    facts.adv_turnover = adv.map(money);
    let at = case.at;
    case.raw
        .score
        .insert(instrument.to_owned(), pull_rs_score(at, instrument, rs));
    id
}

/// `id`'s capital link's number `label`.
fn capital_number(batch: &PlanBatch, id: &CandidateId, at: i64, label: &str) -> (i128, u8) {
    numbers(capital_of(batch, id, at))[label]
}

/// 정민님 2026-10-20: within a grade the sector composite orders the capital — card score 50 %, RS
/// against the sector 30 %, ADV 20 %, each a percentile among the sector's drafts of the tick —
/// not the score alone. Three grade-B setup drafts in one sector, cash for one and not one share
/// of another (1 005 000 free, 8 995 000 held in another sector keeps the base 10 000 000:
/// 100 × 10 000 each):
///
/// ```text
///        RS mkt · sector   score    ADV    composite
/// X      20   · 2          0.6000   1e9    0.5·1   + 0.3·0   + 0.2·0   = 0.50
/// Z      16.5 · 3          0.5625   2e9    0.5·0   + 0.3·0.5 + 0.2·0.5 = 0.25
/// Y      15   · 4          0.5750   3e9    0.5·0.5 + 0.3·1   + 0.2·1   = 0.75   ← the cash
/// ```
///
/// Y triggered last and scores below X: the composite alone puts it first.
#[test]
fn the_sector_composite_orders_capital_within_a_grade() {
    let at = at_default();
    let mut case = setup_case(at);
    hold_in(
        &mut case,
        1_005_000,
        (
            "KRX:105560",
            SectorId::new("BANKS").expect("sector"),
            8_995_000,
        ),
        0.0,
    );
    let x = pull_trigger(&mut case, "KRX:000660", (20.0, 2.0), Some(1_000_000_000));
    let z = pull_trigger(&mut case, "KRX:042700", (16.5, 3.0), Some(2_000_000_000));
    let y = pull_trigger(&mut case, "KRX:005930", (15.0, 4.0), Some(3_000_000_000));
    let batch = case.ok();
    assert_eq!(
        allocation_order(&batch),
        [
            (entry_intent_id(&y, at), true),
            (entry_intent_id(&x, at), false),
            (entry_intent_id(&z, at), false),
        ]
    );
    for (label, raw) in [
        ("sector_composite_ppm", 750_000),
        ("sector_composite_score_pct", 500_000),
        ("sector_composite_rs_pct", 1_000_000),
        ("sector_composite_adv_pct", 1_000_000),
        ("score_ppm", 575_000),
        ("qty", 100),
    ] {
        assert_eq!(capital_number(&batch, &y, at, label).0, raw, "{label}");
    }
    assert_eq!(
        capital_number(&batch, &y, at, "sector_composite_contenders"),
        (3, 0)
    );
    // With the cash for all three, each states its composite and its card.
    let mut rich = case;
    rich.account = account(10_000_000, 0, &[]);
    let all = rich.ok();
    for (id, composite, score) in [(&x, 500_000, 600_000), (&z, 250_000, 562_500)] {
        assert_eq!(
            capital_number(&all, id, at, "sector_composite_ppm"),
            (composite, 6)
        );
        assert_eq!(capital_number(&all, id, at, "score_ppm"), (score, 6));
    }
}

/// 정민님 2026-10-13 '등급 순' stays first: an A-grade card with the sector's lowest RS and ADV
/// (composite 0.50) is arbitrated before the B-grade card whose composite is 0.75, and the two B
/// cards go by their composite, not their entry key.
///
/// ```text
///        RS mkt · sector   score        ADV    composite
/// Z      10 · 7            0.60 (B)     2e9    0.25
/// Y      10 · 8            0.65 (B)     3e9    0.75
/// W      20 · 6            0.80 (A)     1e9    0.50
/// ```
#[test]
fn the_grade_still_orders_before_the_sector_composite() {
    let at = at_default();
    let mut case = setup_case(at);
    let z = pull_trigger(&mut case, "KRX:042700", (10.0, 7.0), Some(2_000_000_000));
    let y = pull_trigger(&mut case, "KRX:000660", (10.0, 8.0), Some(3_000_000_000));
    let w = pull_trigger(&mut case, "KRX:005930", (20.0, 6.0), Some(1_000_000_000));
    let batch = case.ok();
    assert_eq!(
        allocation_order(&batch),
        [
            (entry_intent_id(&w, at), true),
            (entry_intent_id(&y, at), true),
            (entry_intent_id(&z, at), true),
        ]
    );
    for (id, grade, score, composite) in [
        (&w, "score_grade_a", 800_000, 500_000),
        (&y, "score_grade_b", 650_000, 750_000),
        (&z, "score_grade_b", 600_000, 250_000),
    ] {
        assert_eq!(capital_number(&batch, id, at, grade), (1, 0), "{id}");
        assert_eq!(
            capital_number(&batch, id, at, "score_ppm"),
            (score, 6),
            "{id}"
        );
        assert_eq!(
            capital_number(&batch, id, at, "sector_composite_ppm"),
            (composite, 6),
            "{id}"
        );
    }
}

/// An input not known leaves the entry without a composite: it orders after the known ones of its
/// grade — here though its card scores highest and it triggered first — its cause stated, and the
/// known ones still rank among themselves. A draft without a card (S04 here: base grade B) is one.
#[test]
fn an_unknown_composite_input_orders_after_the_known() {
    let at = at_default();
    let mut case = setup_case(at);
    let no_adv = pull_trigger(&mut case, "KRX:000660", (20.0, 2.0), None);
    let no_card = semis_trigger(&mut case, "KRX:035420", None);
    case.facts("KRX:035420").adv_turnover = Some(money(5_000_000_000));
    let low = pull_trigger(&mut case, "KRX:042700", (16.5, 3.0), Some(1_000_000_000));
    let high = pull_trigger(&mut case, "KRX:005930", (15.0, 4.0), Some(2_000_000_000));
    let batch = case.ok();
    assert_eq!(
        allocation_order(&batch)
            .into_iter()
            .map(|(intent, _)| intent)
            .collect::<Vec<_>>(),
        // The unknown two by their score (the carded one first), then the entry key.
        [&high, &low, &no_adv, &no_card].map(|id| entry_intent_id(id, at))
    );
    for (id, cause) in [
        (&no_adv, "sector_composite_missing__ADV_UNKNOWN"),
        (&no_card, "sector_composite_missing__SCORE_NO_CARD"),
    ] {
        let capital = numbers(capital_of(&batch, id, at));
        assert_eq!(capital["sector_composite_unknown"], (1, 0), "{cause}");
        assert_eq!(capital[cause], (1, 0), "{cause}");
        assert!(!capital.contains_key("sector_composite_ppm"), "{capital:?}");
    }
    assert_eq!(
        capital_number(&batch, &high, at, "sector_composite_contenders"),
        (2, 0)
    );
    assert_eq!(
        capital_number(&batch, &high, at, "sector_composite_ppm"),
        (1_000_000, 6)
    );
    assert_eq!(
        capital_number(&batch, &low, at, "sector_composite_ppm"),
        (0, 6)
    );
}

/// `count` instruments `KRX:9000<i>` held (100 000 each) or with a working BUY, in `sector` as
/// the runner states them ([`PlanMarket::held_sectors`]); `None` = of no sector.
fn hold_names(case: &mut Case, held: usize, working: usize, sector: Option<SectorId>) {
    let names: Vec<String> = (0..held + working)
        .map(|i| format!("KRX:9000{i:02}"))
        .collect();
    let positions: Vec<(&str, i64)> = names[..held]
        .iter()
        .map(|name| (name.as_str(), 100_000))
        .collect();
    case.account = account(10_000_000, 0, &positions);
    for name in &names {
        case.account.occupied_instruments.insert(name.clone());
        if let Some(sector) = &sector {
            case.market
                .held_sectors
                .insert(name.clone(), sector.clone());
        }
    }
}

/// 정민님 2026-10-20: at most 5 distinct instruments of one sector at once. Four held and one with a
/// working BUY in the sector: a sixth name is refused `CAPITAL_DENY` by name before it is sized —
/// `SECTOR_HOLD_CAP{sector=SEMIS,held=5}` — and the working BUY is what fills it (four held alone
/// leave the seat).
#[test]
fn the_sector_hold_cap_refuses_a_sixth_name_a_working_buy_counting() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = semis_trigger(&mut case, "KRX:005930", None);
    hold_names(&mut case, 4, 1, Some(semis()));
    let row = assert_refused(&case, &id, NoTradeReason::CapitalDeny);
    let condition = row.missing_condition().expect("condition");
    assert!(
        condition.starts_with("SECTOR_HOLD_CAP{sector=SEMIS,held=5}: "),
        "{condition}"
    );

    // A sell frees a seat at once: four held, no working BUY — the entry takes the fifth.
    let mut case = Case::new(at);
    let id = semis_trigger(&mut case, "KRX:005930", None);
    hold_names(&mut case, 4, 0, Some(semis()));
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    assert_eq!(
        numbers(capital_of(&batch, &id, at))["sector_hold_count"],
        (4, 0)
    );
}

/// The tick's own sizes count: four held, two new names in the sector — the first in the capital
/// order takes the fifth seat, the second is refused; a name of another sector is not.
#[test]
fn the_sector_hold_cap_counts_the_batchs_earlier_sizes() {
    let at = at_default();
    let mut case = Case::new(at);
    let first = semis_trigger(&mut case, "KRX:005930", None);
    let sixth = semis_trigger(&mut case, "KRX:000660", None);
    let other = case.add("KRX:105560", "BASE", BASE_GEOMETRY);
    case.facts("KRX:105560").sector = Some(SectorId::new("BANKS").expect("sector"));
    hold_names(&mut case, 4, 0, Some(semis()));
    let batch = case.ok();
    assert_eq!(
        intents(&batch),
        [entry_intent_id(&first, at), entry_intent_id(&other, at)]
    );
    assert!(
        batch
            .directives
            .contains(&release(&sixth, NoTradeReason::CapitalDeny)),
        "{:?}",
        batch.directives
    );
    let condition = row_of(&batch, &sixth)
        .missing_condition()
        .expect("condition");
    assert!(
        condition.starts_with("SECTOR_HOLD_CAP{sector=SEMIS,held=5}: "),
        "{condition}"
    );
}

/// An add to a held name is never the cap's: with five held in the sector a new draft of one of
/// them is the duplicate gate's (`INSTRUMENT_HELD` — an add is manage's path), never
/// `SECTOR_HOLD_CAP`.
#[test]
fn the_sector_hold_cap_never_refuses_an_add_to_a_held_name() {
    let at = at_default();
    let mut case = Case::new(at);
    hold_names(&mut case, 5, 0, Some(semis()));
    let id = case.add("KRX:900000", "BASE", BASE_GEOMETRY);
    case.facts("KRX:900000").sector = Some(semis());
    let row = assert_refused(&case, &id, NoTradeReason::SafetyDeny);
    let condition = row.missing_condition().expect("condition");
    assert!(condition.starts_with("INSTRUMENT_HELD"), "{condition}");
    assert!(!condition.contains("SECTOR_HOLD_CAP"), "{condition}");
}

/// Never a block on what is not known: an entry of no sector beside five held in SEMIS is sized,
/// stating that the cap could not be read for it; five held of no sector are not counted against
/// a SEMIS entry, which states them.
#[test]
fn an_unclassified_sector_is_neither_counted_nor_capped() {
    let at = at_default();
    let mut case = Case::new(at);
    let id = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    hold_names(&mut case, 5, 0, Some(semis()));
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["sector_hold_cap_unknown"], (1, 0));
    assert_eq!(capital["sector_hold_cap_missing__SECTOR_UNKNOWN"], (1, 0));

    let mut case = Case::new(at);
    let id = semis_trigger(&mut case, "KRX:005930", None);
    hold_names(&mut case, 5, 0, None);
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&id, at)]);
    let capital = numbers(capital_of(&batch, &id, at));
    assert_eq!(capital["sector_hold_uncounted"], (5, 0));
    assert!(!capital.contains_key("sector_hold_count"), "{capital:?}");
}

// ── the standing capital rank (정민님 2026-10-21) ────────────────────────────

/// What the base trigger requests on a 10 000 000 base: 62 at 10 300 and its fee budget of 157.
const BASE_REQUESTED: i128 = 62 * 10_300 + 157;

/// A table entry of `candidate` (no sector) holding `hold`.
fn ranked(candidate: &CandidateId, hold: RankHold) -> RankEntry {
    RankEntry {
        candidate: candidate.clone(),
        sector: None,
        hold,
    }
}

/// 1 000 000 KRW free — cash for one base trigger — on a 10 000 000 base (9 000 000 held
/// elsewhere), so the size is the base case's.
fn cash_for_one(case: &mut Case) {
    case.account = account(1_000_000, 0, &[("KRX:999999", 9_000_000)]);
}

/// 645 000 KRW free on a 10 000 000 base (9 355 000 held elsewhere): one base trigger's 638 757,
/// and the 6 243 after it not one share of another at 10 300 (FIX-1025 C5 — a share or more and
/// the second would buy what is left).
fn cash_for_one_alone(case: &mut Case) {
    case.account = account(645_000, 0, &[("KRX:999999", 9_355_000)]);
}

/// 정민님 2026-10-21 "미리 순위를 정해둬야지": a lower-ranked trigger may use only the cash left after
/// the first tranches of the better-ranked candidates waiting near their lines. The better one
/// holds 638 757 of 1 000 000 free: the lower one's request of 638 757 buys what the 361 243 left
/// pays (FIX-1025 C5, D6) — 35 × 10 300 and its fee ⌈54.075⌉ + 34 = 89 (360 589; 36 would need
/// 370 800). Of 645 000 free the 6 243 left is not one share: refused `CAPITAL_DENY` +
/// `COMPETING_OPPORTUNITY` naming the holder, its trigger released so it fires again when the
/// cash frees.
#[test]
fn a_lower_ranked_trigger_buys_only_what_a_better_one_waiting_near_its_line_leaves() {
    let at = at_default();
    let mut case = Case::new(at);
    let low = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let high = candidate("KRX:000660", "BASE");
    cash_for_one(&mut case);
    case.rank = Some(RankTable::new(vec![
        ranked(&high, RankHold::Holds(BASE_REQUESTED)),
        ranked(&low, RankHold::Clear("RANK_IN_TICK")),
    ]));
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&low, at)]);
    let capital = numbers(capital_of(&batch, &low, at));
    assert_eq!(capital["reserved_above"], (638_757, 0));
    assert_eq!(capital["cash_after_rank"], (361_243, 0));
    assert_eq!(capital["cash_clipped_from_qty"], (62, 0));
    assert_eq!(capital["qty"], (35, 0));
    assert_eq!(capital["requested"], (360_589, 0));

    let mut case = Case::new(at);
    let low = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    cash_for_one_alone(&mut case);
    case.rank = Some(RankTable::new(vec![
        ranked(&high, RankHold::Holds(BASE_REQUESTED)),
        ranked(&low, RankHold::Clear("RANK_IN_TICK")),
    ]));
    let batch = case.ok();
    assert!(batch.plans.is_empty(), "{:?}", intents(&batch));
    assert_eq!(
        batch.directives,
        [release(&low, NoTradeReason::CompetingOpportunity)]
    );
    let row = row_of(&batch, &low);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(
        row.reasons(),
        [
            NoTradeReason::CapitalDeny,
            NoTradeReason::CompetingOpportunity
        ]
    );
    assert_eq!(row.competing_opportunity(), Some(&high));
    let condition = row.missing_condition().expect("condition");
    assert!(
        condition.starts_with("GATE_RANK_RESERVED{rank=2,above=1,reserved=638757}: "),
        "{condition}"
    );
    // The code reads in the reason registry's text form.
    let code = condition.split(':').next().expect("code");
    assert!(
        stock_reasons::ReasonRef::parse_text(stock_reasons::Owner::Gate, code).is_some(),
        "{code}"
    );
}

/// The hold is released as the better one leaves: out of reach (or closed — gone from the
/// table) the lower trigger is admitted on the next tick, its capital link stating its rank,
/// the holds above it (none) and the cash it was judged against; and when the better one
/// triggers itself the cash is its.
#[test]
fn a_hold_released_admits_the_lower_trigger_and_a_better_trigger_takes_its_cash() {
    let at = at_default();
    for table in [
        vec![
            ranked(
                &candidate("KRX:000660", "BASE"),
                RankHold::Clear("RANK_OUT_OF_REACH"),
            ),
            ranked(
                &candidate("KRX:005930", "BASE"),
                RankHold::Clear("RANK_IN_TICK"),
            ),
        ],
        vec![ranked(
            &candidate("KRX:005930", "BASE"),
            RankHold::Clear("RANK_IN_TICK"),
        )],
    ] {
        let mut case = Case::new(at);
        let low = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        cash_for_one(&mut case);
        let rank = i128::try_from(table.len()).expect("rank");
        case.rank = Some(RankTable::new(table));
        let batch = case.ok();
        assert_eq!(intents(&batch), [entry_intent_id(&low, at)]);
        let capital = numbers(capital_of(&batch, &low, at));
        assert_eq!(capital["standing_rank"], (rank, 0));
        assert_eq!(capital["standing_holders_above"], (0, 0));
        assert_eq!(capital["reserved_above"], (0, 0));
        assert_eq!(capital["cash_after_rank"], (1_000_000, 0));
    }

    // The better one triggers: its own hold is the batch's, nothing above it.
    let mut case = Case::new(at);
    let high = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
    cash_for_one(&mut case);
    case.rank = Some(RankTable::new(vec![
        ranked(&high, RankHold::Holds(BASE_REQUESTED)),
        ranked(
            &candidate("KRX:005930", "BASE"),
            RankHold::Clear("RANK_OUT_OF_REACH"),
        ),
    ]));
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&high, at)]);
    assert_eq!(capital_number(&batch, &high, at, "standing_rank"), (1, 0));
}

/// A hold is the first tranche (FIX-1025 C5, D6 — 정민님 O3 10-25; the whole plan 10-22 to 10-25):
/// a C4 support-zone ladder holds what its trigger requests — 34 at `E` and the fee ⌈51⌉ + 33,
/// 340 084 — and not its legs below (34 at 9 750 and 34 at 9 620, 658 580: they hold cash only
/// within an ATR of the print, once the lot is open), by the planner's own sizing.
#[test]
fn a_hold_is_the_first_tranche() {
    let at = at_default();
    let mut case = setup_case(at);
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_300),
            target: None,
        },
        Some(9_500),
    );
    let draft = case.drafts[0].clone();
    assert_eq!(case.hold(&draft), Ok(money(340_084)));
    let batch = case.ok();
    let capital = numbers(capital_of(&batch, &c4, at));
    assert_eq!(capital["requested"], (340_084, 0));
    assert_eq!(capital["planned_notional"], (998_580, 0));
    assert_eq!(capital["plan_beyond_entry"], (658_580, 0));

    // A stopless ACC tranche is not RISK_BASED: it holds nothing (it is refused unmanaged).
    let mut case = Case::new(at);
    case.activate_acc(None);
    case.add_id(acc_candidate("KRX:005930"), STOPLESS);
    let draft = case.drafts[0].clone();
    assert_eq!(case.hold(&draft), Err("RANK_NOT_RISK_BASED"));
}

/// A holder the sector cap would refuse holds nothing: five SEMIS names held, a better-ranked
/// SEMIS candidate's hold is dropped and the lower BANKS trigger is admitted; with four held the
/// sector has one seat, so of two SEMIS holders only the first's hold counts.
#[test]
fn a_holder_the_sector_cap_refuses_holds_nothing() {
    let at = at_default();
    let semis_holder = |instrument: &str, hold: i128| RankEntry {
        candidate: candidate(instrument, "BASE"),
        sector: Some(semis()),
        hold: RankHold::Holds(hold),
    };
    for (held, holds) in [(5, 0), (4, 1)] {
        let mut case = Case::new(at);
        hold_names(&mut case, held, 0, Some(semis()));
        let low = case.add("KRX:105560", "BASE", BASE_GEOMETRY);
        case.facts("KRX:105560").sector = Some(SectorId::new("BANKS").expect("sector"));
        case.rank = Some(RankTable::new(vec![
            semis_holder("KRX:005930", 1_000),
            semis_holder("KRX:000660", 2_000),
            ranked(&low, RankHold::Clear("RANK_IN_TICK")),
        ]));
        let batch = case.ok();
        assert_eq!(intents(&batch), [entry_intent_id(&low, at)]);
        let capital = numbers(capital_of(&batch, &low, at));
        assert_eq!(capital["standing_rank"], (3, 0));
        assert_eq!(capital["standing_holders_above"], (holds, 0), "{held} held");
        assert_eq!(
            capital["reserved_above"],
            (if holds == 0 { 0 } else { 1_000 }, 0),
            "{held} held"
        );
    }

    // A holder on an instrument the account holds or buys holds nothing either.
    let mut case = Case::new(at);
    let low = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    cash_for_one(&mut case);
    case.rank = Some(RankTable::new(vec![
        ranked(
            &candidate("KRX:999999", "BASE"),
            RankHold::Holds(BASE_REQUESTED),
        ),
        ranked(&low, RankHold::Clear("RANK_IN_TICK")),
    ]));
    assert_eq!(intents(&case.ok()), [entry_intent_id(&low, at)]);
}

/// The standing order is the planner's capital order over the ready candidates: grade first;
/// within a grade the sector composite among the table's candidates of the sector, an entry
/// with an input unknown after the known ones of its grade (whatever its score), then the
/// score; the candidate id breaks what is left.
#[test]
fn the_standing_order_is_grade_then_composite_with_unknown_inputs_last_in_their_grade() {
    let input =
        |candidate: &'static str, grade: &'static str, score: u32, rs: Option<f64>| RankInput {
            candidate,
            sector: "SEMIS",
            grade: Some(grade),
            score: Ok(score),
            rs: rs.ok_or_else(|| stock_features::score_inputs::Missing {
                code: "RS_UNKNOWN",
                value: 1,
                detail: String::new(),
            }),
            adv: Ok(1_000_000),
        };
    let inputs = [
        input("b-strong", "B", 700_000, Some(10.0)),
        input("b-unknown", "B", 950_000, None),
        input("a-weak", "A", 600_000, Some(1.0)),
        input("b-weak", "B", 650_000, Some(2.0)),
        input("c-strong", "C", 900_000, Some(20.0)),
        input("b-tie-2", "B", 620_000, None),
    ];
    let order: Vec<&str> = standing_order(&inputs, UNCLASSIFIED_SECTOR)
        .into_iter()
        .map(|index| inputs[index].candidate)
        .collect();
    assert_eq!(
        order,
        [
            "a-weak",
            "b-strong",
            "b-weak",
            "b-unknown",
            "b-tie-2",
            "c-strong"
        ]
    );
    // No card is the base grade B; ties go by the candidate id.
    let tied = [
        RankInput {
            grade: None,
            ..input("z", "B", 700_000, Some(1.0))
        },
        input("y", "B", 700_000, Some(1.0)),
    ];
    let order: Vec<&str> = standing_order(&tied, UNCLASSIFIED_SECTOR)
        .into_iter()
        .map(|index| tied[index].candidate)
        .collect();
    assert_eq!(order, ["y", "z"]);
}

/// Within one tick the arbitration is today's: two drafts of the tick both in the table hold
/// nothing against each other — the batch plans as it does without a table.
#[test]
fn the_ticks_own_drafts_keep_todays_arbitration() {
    let at = at_default();
    let build = |rank: bool| {
        let mut case = Case::new(at);
        let first = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
        let second = case.add("KRX:000660", "BASE", BASE_GEOMETRY);
        cash_for_one_alone(&mut case);
        if rank {
            case.rank = Some(RankTable::new(vec![
                ranked(&second, RankHold::Holds(BASE_REQUESTED)),
                ranked(&first, RankHold::Holds(BASE_REQUESTED)),
            ]));
        }
        (case.ok(), first, second)
    };
    let (without, first, second) = build(false);
    let (with, ..) = build(true);
    assert_eq!(intents(&with), intents(&without));
    assert_eq!(with.directives, without.directives);
    assert_eq!(intents(&with), [entry_intent_id(&first, at)]);
    assert_eq!(
        row_of(&with, &second).reasons(),
        row_of(&without, &second).reasons()
    );
}

/// The standing rank's cost at the scale of 10-20's burst: 250 ranked candidates ordered once,
/// and a 100-draft batch judged against a 250-entry table — printed for the report, the order
/// held under a bound far above what a tick spends.
#[test]
fn the_standing_rank_costs_little_at_250_candidates() {
    let names: Vec<String> = (0..250).map(|i| format!("KRX:{i:06}")).collect();
    let sectors = ["SEMIS", "BANKS", "AUTOS", "BIO", "SHIP"];
    let inputs: Vec<RankInput<'_>> = names
        .iter()
        .enumerate()
        .map(|(i, name)| RankInput {
            candidate: name.as_str(),
            sector: sectors[i % sectors.len()],
            grade: Some(["A", "B", "C"][i % 3]),
            score: Ok(u32::try_from(500_000 + i * 1_000).expect("score")),
            rs: Ok(f64::from(u32::try_from(i % 17).expect("rs"))),
            adv: Ok(i64::try_from(1_000_000 + i * 10).expect("adv")),
        })
        .collect();
    let started = std::time::Instant::now();
    let order = standing_order(&inputs, UNCLASSIFIED_SECTOR);
    let ordered = started.elapsed();
    assert_eq!(order.len(), 250);

    let at = at_default();
    let mut case = Case::new(at);
    let mut without = Case::new(at);
    for i in 0..100 {
        case.add(&format!("KRX:{i:06}"), "BASE", BASE_GEOMETRY);
        without.add(&format!("KRX:{i:06}"), "BASE", BASE_GEOMETRY);
    }
    case.rank = Some(RankTable::new(
        order
            .iter()
            .map(|&index| ranked(&candidate(&names[index], "BASE"), RankHold::Holds(1_000)))
            .collect(),
    ));
    let started = std::time::Instant::now();
    let ranked_batch = case.ok();
    let with_rank = started.elapsed();
    let started = std::time::Instant::now();
    let plain = without.ok();
    let plain_time = started.elapsed();
    println!(
        "standing rank: order of 250 in {ordered:?}; a 100-draft batch {with_rank:?} with the \
         table, {plain_time:?} without"
    );
    assert!(!ranked_batch.plans.is_empty() && !plain.plans.is_empty());
    assert!(
        ordered < std::time::Duration::from_millis(50),
        "{ordered:?}"
    );
}

// ── the whole plan at the entry (정민님 2026-10-22 "진입할 때 추가매수 물량까지 계산") ─────

/// A C4 support-zone ladder on a 10 000 000 base with `cash` free (the rest held elsewhere): its
/// trigger requests 340 084 at `E` and plans 658 580 of legs below — 998 664 in all.
fn c4_with_cash(at: i64, cash: i64) -> (Case, CandidateId) {
    let mut case = setup_case(at);
    let c4 = case.add_at_floor(
        setup_candidate("KRX:005930", "C4_SUPPORT_ZONE", "T4"),
        Geometry {
            entry: 10_000,
            stop: Some(9_300),
            target: None,
        },
        Some(9_500),
    );
    case.account = account(cash, 0, &[("KRX:999999", 10_000_000 - cash)]);
    (case, c4)
}

/// 2026-10-29 (the lead's 05:2x order; FIX-1025 C5's record-only fit of 10-25 replaced): the
/// room holds the C4 ladder's first tranche and its legs (34 at 10 000 with its fee 340 084; legs
/// 34 × 9 750 + 34 × 9 620 = 658 580; 998 664 in all). 998 664 free holds it whole. 998 663 does
/// not: the first would be 33, under its legs of 34 — the first and each leg at most 33, 330 082 +
/// 33 × 19 370 = 969 292 (34 would need 998 664), the plan held (`plan_fits_cash` 1). 340 083 free
/// holds 11 of each (323 097) — 33 of the plan's 102 shares, under half, the first tranche alone
/// (340 084) not held: the arbitration's own denial, nothing ordered.
#[test]
fn an_entry_whose_legs_the_cash_does_not_hold_gives_way_in_its_first_tranche() {
    let at = at_default();
    let (case, c4) = c4_with_cash(at, 998_664);
    let batch = case.ok();
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 34);
    let capital = numbers(capital_of(&batch, &c4, at));
    assert_eq!(capital["requested"], (340_084, 0));
    assert_eq!(capital["plan_beyond_entry"], (658_580, 0));
    assert_eq!(capital["plan_fits_cash"], (1, 0));
    assert_eq!(capital["cash_for_entry"], (998_664, 0));

    let (case, c4) = c4_with_cash(at, 998_663);
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&c4, at)]);
    assert_eq!(batch.plans[0].intents[0].qty().raw(), 33);
    let intent = entry_intent_id(&c4, at);
    let legs: Vec<i64> = batch.setup_ladders[&intent]
        .rungs
        .iter()
        .map(|rung| rung.qty.raw())
        .collect();
    assert_eq!(legs, [33, 33]);
    let capital = numbers(capital_of(&batch, &c4, at));
    assert_eq!(capital["cash_clipped_from_qty"], (34, 0));
    assert_eq!(capital["requested"], (330_082, 0));
    assert_eq!(capital["cash_plan_scaled"], (1, 0));
    assert_eq!(capital["plan_fits_cash"], (1, 0));

    let (case, c4) = c4_with_cash(at, 340_083);
    let (batch, _) = case.run().unwrap();
    assert!(batch.plans.is_empty());
    assert_eq!(
        batch.directives,
        vec![release(&c4, NoTradeReason::CapitalDeny)]
    );
}

/// The standing rank protects a better-ranked candidate's first tranche (FIX-1025 C5, D6 — its
/// legs hold nothing until they come within an ATR): holding 340 084 of 700 000 free, it leaves
/// 359 916 — the lower trigger's 638 757 buys 34 of its 62: 350 200 and its fee ⌈52.53⌉ + 33 = 86
/// (350 286; 35 would need 360 500).
#[test]
fn the_rank_protects_a_better_candidates_first_tranche() {
    let at = at_default();
    let mut case = Case::new(at);
    let low = case.add("KRX:005930", "BASE", BASE_GEOMETRY);
    let high = candidate("KRX:000660", "BASE");
    case.account = account(700_000, 0, &[("KRX:999999", 9_300_000)]);
    case.rank = Some(RankTable::new(vec![
        ranked(&high, RankHold::Holds(340_084)),
        ranked(&low, RankHold::Clear("RANK_IN_TICK")),
    ]));
    let batch = case.ok();
    assert_eq!(intents(&batch), [entry_intent_id(&low, at)]);
    let capital = numbers(capital_of(&batch, &low, at));
    assert_eq!(capital["reserved_above"], (340_084, 0));
    assert_eq!(capital["cash_after_rank"], (359_916, 0));
    assert_eq!(capital["cash_clipped_from_qty"], (62, 0));
    assert_eq!(capital["qty"], (34, 0));
    assert_eq!(capital["requested"], (350_286, 0));
}
