//! Golden: position management (`composition::manage`, Shadow runner S-7).
//!
//! The lot is the parity fixture's (`stock-position/tests/fixtures/policy_parity.json`):
//! whole KRW (scale 0, inside the 1-won tick band), 100 shares at 1,500, stop
//! 1,400 — `R = 100`, `1R = 10,000` — and a daily ATR of 30 frozen at the
//! entry. The package is the declared-only S04 fixture
//! (`stock-strategy/tests/fixtures/accept`) with its take-profit keys set to
//! the §7-1 canonical numbers (40 % at 1R, 50 % at 2R, a 1R trail) by text
//! substitution — keys no judgment table reads since K3 retired the grid's
//! rungs; they stay the package these goldens pin.
//!
//! The draft the scan would have produced and the planner's `CAPITAL_DECISION`
//! and `ORDER_INTENT` links are built here by hand on the same engine
//! sequence, so every tape link management issues is checked against the
//! whole path by `DecisionTape::from_links`. Execution facts come from a small
//! order model that keeps each order's record the way execd's reducer does.
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — the §7-1 rungs K3 left a lot through `on_bar` at the
//!   parity values (③, ③.42, a V4 lot's raises and structural add; no TP1,
//!   TP2, trail, giveback or time rung); a protective exit on a mark; a human
//!   protective command; the tape assembles;
//! * **boundary** — the 15- and 30-minute stale tiers; the protection deadline
//!   at and past 1,000 ms; the manage window's end;
//! * **malformed / missing** — execution facts no lot owns; a fenced writer;
//!   a stale bar; truth not matched; no quote; an `ACCUMULATE` package; a
//!   sequence below the one issued; a snapshot whose package is not loaded; a
//!   decision instant before a lot's engine clock; another market's calendar;
//! * **restart / duplicate / race** — snapshot and restore mid-run; the same
//!   fact delivered twice; a fill id stated again; ③ and the clock on one
//!   breach; a person's sell resting under a breach; two lots breaching
//!   together; a protective exit refused at preflight; a kill while an entry
//!   is on its way to the venue; a lot whose books refuse a decision beside
//!   one that breaches.

#[path = "support/entry_gate.rs"]
mod entry_gate;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{DateTime, Datelike, NaiveDate};
use stock_data::calendar::{MarketCalendar, SessionState, TradingDaySet, add_trading_days};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::execution::OrderState;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::corporate::ShareAction;
use stock_execution::{
    AccountKey, IntentId, LotId, OrderEvent, StrategyId, StrategyIntent, TimeInForce,
};
use stock_features::{DisclosureFeed, DisclosureSource, ExtendedMinute, ExtendedTape};
use stock_host::composition::extended_tape::{KRX_AFTER, NXT_AFTER};
use stock_host::composition::manage::ExtendedMark;
use stock_host::composition::manage::HumanSell;
use stock_host::composition::manage::LiveFrameRoom;
use stock_host::composition::manage::{
    AccountGates, CancelReason, CandidateMove, Cause, ENTRY_UNFILLED, EntryOpening, ExecutionFact,
    ForecastContext, HoldEvidence, HoldReason, InstrumentGates, LotSnapshot, ManageBatch,
    ManageError, ManageGates, ManageOutput, ManageRuntime, ManageSnapshot, ManagedLot, Mark,
    PROTECT_WAITING_NS, ProtectRequest, QuoteState, ViState, ViUnknown,
};
use stock_host::composition::manage::{
    BandBasis, HumanAddOutcome, HumanAddRequest, HumanCancelMark, HumanCancelOutcome, LotNoteDraft,
    LotOrigin, NoteKind, StopRaiseOutcome, StopRaiseRequest, TpLineOutcome, TpWindow,
    is_take_profit_intent, tp_window,
};
use stock_host::composition::manage::{
    CORPORATE_ACTION_UNRESOLVED, CorporateFacts, CorporateWatch, LotActionRequest, SUSPECT_WAIT_NS,
};
use stock_host::composition::manage::{
    EXIT_QUOTE_FALLBACK, EXIT_QUOTE_WAIT_NS, PM_ENTRY_ATR_FILLED,
};
use stock_host::composition::manage::{
    LotLinesOutcome, LotLinesRequest, TicketLine, stop_lines_in_force,
};
use stock_host::composition::plan::LiveCaps;
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::composition::{BarStore, TruthView};
use stock_host::execution::extended_hours;
use stock_host::execution::share_actions::{KnownAction, ShareActions, UnresolvedAction};
use stock_host::execution::{BrokerTruthStamp, ExecutionPlan, LotActionOutcome};
use stock_position::policies::focus::{FocusEvent, LevelKind};
use stock_position::policies::pyramid::PyramidParams;
use stock_position::{
    FillId, KillState, LadderStage, OrderId, PositionPhase, PositionState, Purpose, QtyFactor,
    Ratio, RebaseStatus, Rule, Side,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::event::EventId;
use stock_runtime::tape::{DecisionStep, DecisionTape, StepItem, StepKind, TapeLink};
use stock_strategy::ir::CompileContext;
use stock_strategy::playbook::profile::{GradeBasis, Graded, StockGrade, StockGradeRecord};
use stock_strategy::registry::capability::{self, CapabilityId, RuntimeCapability};
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── packages ────────────────────────────────────────────────────────────────

const S04: &str = "S04_SWING_BREAKOUT";

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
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

fn s04_source() -> String {
    lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
}

fn substituted(mut source: String, pairs: &[(&str, &str)]) -> String {
    for (from, to) in pairs {
        let next = source.replacen(from, to, 1);
        assert_ne!(next, source, "{from} is in the fixture");
        source = next;
    }
    source
}

/// The fixture with the §7-1 canonical take-profit keys — the parity
/// fixture's thresholds.
fn canonical_source() -> String {
    substituted(
        s04_source(),
        &[
            ("tp1_fraction = 0.25", "tp1_fraction = 0.4"),
            ("tp2_r = 3.0", "tp2_r = 2.0"),
            ("tp2_fraction = 0.33", "tp2_fraction = 0.5"),
            ("trail_r = 2.0", "trail_r = 1.0"),
        ],
    )
}

static CANONICAL: LazyLock<VerifiedPackage> = LazyLock::new(|| verified(&canonical_source()));
static FIXTURE: LazyLock<VerifiedPackage> = LazyLock::new(|| verified(&s04_source()));
static ACC: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    )))
});

// ── numbers and time ────────────────────────────────────────────────────────

const ACCOUNT: &str = "KR-ACCT-1";
const INSTRUMENT: &str = "KRX:005930";
const OTHER: &str = "KRX:000660";
const THIRD: &str = "KRX:035420";
const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const BAR: i64 = 15 * MINUTE;
const ACCOUNT_REVISION: u64 = 7;
const POSITION_REVISION: u64 = 3;

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn kst(date: NaiveDate, hms: &str) -> i64 {
    DateTime::parse_from_rfc3339(&format!("{date}T{hms}+09:00"))
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit4")
}

/// Every weekday of 2026-09 … 2026-12 is a KR trading day.
fn calendar() -> TradingDaySet {
    weekdays(MarketId::Kr)
}

/// Every weekday of 2026-09 … 2026-12 is a trading day of `market`.
fn weekdays(market: MarketId) -> TradingDaySet {
    let start = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
    let end = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
    let open = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| day.weekday().number_from_monday() <= 5)
        .collect();
    TradingDaySet::new(
        market,
        open,
        Default::default(),
        Default::default(),
        (start, end),
        "manage-fixture-v1",
    )
    .expect("calendar")
}

/// Monday 2026-09-21: the entry's trading day.
fn day0() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, 21).expect("date")
}

fn ohlcv(bar: [i64; 4]) -> BTreeMap<String, Fixed> {
    BTreeMap::from([
        ("open".into(), price(bar[0])),
        ("high".into(), price(bar[1])),
        ("low".into(), price(bar[2])),
        ("close".into(), price(bar[3])),
        ("volume".into(), Fixed::new(1_000, 0).expect("volume")),
    ])
}

fn fact(
    provider: &str,
    route: &str,
    instrument: &str,
    at: (i64, i64),
    values: BTreeMap<String, Fixed>,
    quality: Quality,
) -> NormalizedFact {
    let (occurred, ingested) = at;
    NormalizedFact {
        provider: ProviderId::new(provider).expect("provider"),
        route: route.into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: occurred,
        available_at_ns: occurred,
        ingested_at_ns: ingested,
        revision: 0,
        quality,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn runtime_capability(id: &CapabilityId, quality: Quality, at: i64) -> RuntimeCapability {
    RuntimeCapability {
        id: id.clone(),
        quality,
        observed_at_ns: at,
        revision: "0".to_owned(),
        observations: 200,
    }
}

// ── the harness ─────────────────────────────────────────────────────────────

/// One order as execd's record keeps it.
struct Order {
    /// The account it is of.
    account: String,
    instrument: String,
    side: Side,
    qty: i64,
    filled: i64,
    cancelled: i64,
    state: OrderState,
    broker: Option<OrderId>,
}

impl Order {
    fn new(instrument: &str, side: Side, qty: i64) -> Order {
        Order {
            account: ACCOUNT.to_owned(),
            instrument: instrument.to_owned(),
            side,
            qty,
            filled: 0,
            cancelled: 0,
            state: OrderState::Intent,
            broker: None,
        }
    }

    const fn remaining(&self) -> i64 {
        self.qty - self.filled - self.cancelled
    }
}

/// A lot the harness opened.
#[derive(Clone, Debug)]
struct Lot {
    position_id: String,
    lot_id: String,
    entry: String,
    limit: i64,
    scenario_link: String,
}

/// What a lot opens with.
#[derive(Clone, Copy)]
struct Open<'a> {
    tag: &'a str,
    instrument: &'a str,
    entry: i64,
    stop: i64,
    qty: i64,
    atr: Option<i64>,
    structure_lo: Option<i64>,
}

impl Open<'_> {
    /// The parity lot: 100 at 1,500, stop 1,400, ATR 30.
    const fn parity(tag: &str) -> Open<'_> {
        Open {
            tag,
            instrument: INSTRUMENT,
            entry: 1_500,
            stop: 1_400,
            qty: 100,
            atr: Some(30),
            structure_lo: None,
        }
    }
}

/// The session's activity a bar view carries (`SESSION.ACTIVITY`, what the
/// exit forecast reads): the RVOL at scale 4 and the session totals whose
/// quotient is the VWAP.
#[derive(Clone, Copy)]
struct Activity {
    rvol_bp: i64,
    turnover: i64,
    volume: i64,
}

/// One closed M15 bar and what its view carries besides the prices.
#[derive(Clone, Copy)]
struct BarSpec {
    day: u32,
    index: i64,
    ohlc: [i64; 4],
    swing_low: Option<i64>,
    activity: Option<Activity>,
    quality: Quality,
    instrument: &'static str,
    /// The view's `STRUCTURE.CONFLUENCE` fact (the zone machine's first resistance), published
    /// at the bar's end; `None` = the view carries none.
    zone: Option<ZoneFact>,
}

impl BarSpec {
    /// Bar `index` of trading day `day` (index 0 = 09:00–09:15 KST).
    const fn at(day: u32, index: i64, ohlc: [i64; 4]) -> BarSpec {
        BarSpec {
            day,
            index,
            ohlc,
            swing_low: None,
            activity: None,
            quality: Quality::Healthy,
            instrument: INSTRUMENT,
            zone: None,
        }
    }
}

/// The first resistance band af's level engine states on `STRUCTURE.CONFLUENCE` (`res1_lo`,
/// `res1_hi`, `res1_id`, `res1_strength` at scale 3 when stated) — what
/// `composition::manage` `zone_res1` reads.
#[derive(Clone, Copy)]
struct ZoneFact {
    lo: i64,
    hi: i64,
    id: &'static str,
    strength_milli: Option<i64>,
}

/// The market a harness trades in: its prices' scale and the local clock its
/// session opens on.
#[derive(Clone, Copy)]
struct Venue {
    market: MarketId,
    /// Price and money scale: whole won, US cents.
    scale: u8,
    /// The regular session's local open.
    open: &'static str,
    /// The local UTC offset of the fixture's dates (2026-09/10: KST, EDT).
    offset: &'static str,
}

impl Venue {
    const KR: Venue = Venue {
        market: MarketId::Kr,
        scale: 0,
        open: "09:00:00",
        offset: "+09:00",
    };
    const US: Venue = Venue {
        market: MarketId::Us,
        scale: 2,
        open: "09:30:00",
        offset: "-04:00",
    };
}

struct Harness {
    packages: Vec<&'static VerifiedPackage>,
    manage: ManageRuntime,
    venue: Venue,
    calendar: TradingDaySet,
    bars: BarStore,
    seq: u64,
    causal: u64,
    delivery: u64,
    orders: BTreeMap<String, Order>,
    links: Vec<TapeLink>,
    gates: ManageGates,
    /// How old the market event is at every call.
    market_age: i64,
    /// Quality of the marks.
    mark_quality: Quality,
    /// Durable ledger quantities pinned by a test, by lot id; every other lot's
    /// ledger follows the lot's own quantity, as a host that settled every
    /// fill it applied would.
    ledger_pins: BTreeMap<String, i64>,
    /// The market regime and sector strength every bar decision reads.
    context: ForecastContext,
    /// The account the next lot opens in ([`Harness::open_in`]; [`ACCOUNT`] otherwise).
    opening: &'static str,
    /// A person's take-profit line the next lot opens with (`EntryOpening::take_profit`, §9-3
    /// U9); taken by that opening.
    take_profit: Option<i64>,
    /// The actor of every lot's entry the harness opens (`AUTO` unless a test says).
    opening_actor: ActionActor,
    /// The filings a test stated for an instrument ([`Harness::disclose`]): its A11 input from
    /// then on; every other instrument's window reads clear ([`Harness::sync_sources`]).
    disclosures: BTreeMap<String, DisclosureSource>,
    /// The story runs a test states by instrument (FLOW-1018 §1-7 '프로필': a held lot's stock
    /// grade reads it) — handed in every account's sources ([`Harness::sync_sources`]).
    stories: BTreeMap<String, stock_features::sources::StoryRun>,
    /// The grade fill's records a test states by instrument (the runner's `story_source`; a held
    /// lot's buys read the stock's grade, DESK-1101 P0-4b) — handed as the story runs are.
    grades: BTreeMap<String, StockGradeRecord>,
}

impl Harness {
    fn new(package: &'static VerifiedPackage) -> Harness {
        Harness::with(vec![package])
    }

    fn with(packages: Vec<&'static VerifiedPackage>) -> Harness {
        let manage = ManageRuntime::new(packages.iter().copied()).expect("packages load");
        Harness {
            packages,
            manage,
            venue: Venue::KR,
            calendar: calendar(),
            bars: BarStore::from_capabilities(&capability::builtin())
                .with_capacity(Timeframe::M15, 512)
                .expect("M15 capacity"),
            seq: 0,
            causal: 0,
            delivery: 0,
            orders: BTreeMap::new(),
            links: Vec::new(),
            gates: ManageGates {
                writer_fenced: false,
                draining: false,
                accounts: BTreeMap::from([(
                    ACCOUNT.to_owned(),
                    AccountGates {
                        sources: stock_features::Sources::default(),
                        untradable: std::collections::BTreeSet::new(),
                        capital_actions: BTreeMap::new(),
                        sell_ceilings: BTreeMap::new(),
                        frozen_ledger_only: BTreeMap::new(),
                        corporate_watch: BTreeMap::new(),
                        account_revision: ACCOUNT_REVISION,
                        money_scale: 0,
                        position_revisions: BTreeMap::new(),
                        ledger_qty: BTreeMap::new(),
                        instruments: BTreeMap::new(),
                        new_risk_block: None,
                        add_blocks: BTreeMap::new(),
                        junk_blocks: BTreeMap::new(),
                        freeze_filings: BTreeMap::new(),
                        cash_available: None,
                        buy_commission: None,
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
            },
            market_age: 0,
            mark_quality: Quality::Healthy,
            ledger_pins: BTreeMap::new(),
            context: ForecastContext::default(),
            opening: ACCOUNT,
            take_profit: None,
            opening_actor: ActionActor::Auto,
            disclosures: BTreeMap::new(),
            stories: BTreeMap::new(),
            grades: BTreeMap::new(),
        }
    }

    /// A harness of the US account: cents, the New York session, the US
    /// weekday calendar.
    fn us(package: &'static VerifiedPackage) -> Harness {
        let mut h = Harness::new(package);
        h.venue = Venue::US;
        h.calendar = weekdays(MarketId::Us);
        h.account().money_scale = Venue::US.scale;
        h
    }

    /// Pins `lot`'s durable ledger quantity (module doc, "Durable ledger").
    fn pin_ledger(&mut self, lot: &Lot, qty: i64) {
        self.ledger_pins.insert(lot.lot_id.clone(), qty);
    }

    /// A price on the venue's scale.
    fn px(&self, raw: i64) -> Price {
        Price::new(raw, self.venue.scale).expect("price")
    }

    /// `hms` local time of trading day `day`.
    fn at(&self, day: u32, hms: &str) -> i64 {
        let date = add_trading_days(&self.calendar, day0(), day)
            .expect("calendar")
            .expect("in range");
        DateTime::parse_from_rfc3339(&format!("{date}T{hms}{}", self.venue.offset))
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("in range")
    }

    /// `seconds` after the regular open of trading day `day`.
    fn open_at(&self, day: u32, seconds: i64) -> i64 {
        self.at(day, self.venue.open) + seconds * NS
    }

    fn account(&mut self) -> &mut AccountGates {
        self.gates.accounts.get_mut(ACCOUNT).expect("account gates")
    }

    /// The gates of the account the next lot opens in.
    fn opening_gates(&mut self) -> &mut AccountGates {
        let account = self.opening;
        self.gates
            .accounts
            .get_mut(account)
            .expect("opening account gates")
    }

    /// [`Harness::open`] in `account`, its gates [`ACCOUNT`]'s as they stand when it has none
    /// yet: a second account managed beside the first in the same calls.
    fn open_in(&mut self, account: &'static str, package: &VerifiedPackage, open: Open<'_>) -> Lot {
        if !self.gates.accounts.contains_key(account) {
            let gates = self.account().clone();
            self.gates.accounts.insert(account.to_owned(), gates);
        }
        self.opening = account;
        let lot = self.open(package, open);
        self.opening = ACCOUNT;
        lot
    }

    fn instrument(&mut self, instrument: &str) -> &mut InstrumentGates {
        self.account()
            .instruments
            .get_mut(instrument)
            .expect("instrument gates")
    }

    fn item(&mut self, kind: StepKind, id: &str, class: u8) -> StepItem {
        self.seq += 1;
        let key = OrderingKey {
            engine_delivery_seq: self.seq,
            priority_class: class,
            source_seq: 1,
            stable_id: id.to_owned(),
        };
        StepItem::new(kind, id, "a".repeat(64), key, Vec::new()).expect("item")
    }

    fn open(&mut self, package: &VerifiedPackage, open: Open<'_>) -> Lot {
        self.try_open(package, open).expect("open_entry")
    }

    /// The scan's draft, the planner's capital and order links and entry plan
    /// (`composition::plan` spells the ids the same way), and the lot
    /// `open_entry` opens from them, a second after day 0's open.
    fn try_open(&mut self, package: &VerifiedPackage, open: Open<'_>) -> Result<Lot, ManageError> {
        self.try_open_planned(package, open, None)
    }

    /// [`Harness::try_open`] with the plan a starter or a setup ladder carries beyond the entry
    /// (`EntryOpening::starter`): its frozen 1R and its planned rungs.
    fn try_open_planned(
        &mut self,
        package: &VerifiedPackage,
        open: Open<'_>,
        starter: Option<&stock_host::composition::manage::StarterPlan>,
    ) -> Result<Lot, ManageError> {
        let at = self.open_at(0, 1);
        let candidate = CandidateId::new(open.instrument, S04, "1.0.0", open.tag, Horizon::Days, 1)
            .expect("candidate");
        let scenario_id = format!("SCN-{}", open.tag);
        let coordinates = ScenarioCoordinates::new(
            self.px(open.entry),
            Some(self.px(open.stop)),
            Some(self.px(open.entry + 3 * (open.entry - open.stop))),
            "await".to_owned(),
            at + 30 * 24 * 60 * MINUTE,
        )
        .expect("coordinates");
        // The scenario's structural level, frozen by the lot it opens.
        let coordinates = match open.structure_lo {
            Some(level) => coordinates
                .with_structure_floor(self.px(level))
                .expect("structure floor"),
            None => coordinates,
        };
        let scenario = ScenarioEnvelope::new(
            scenario_id.clone(),
            1,
            candidate.clone(),
            Horizon::Days,
            String::new(),
            Vec::new(),
            coordinates,
            vec![Invalidation {
                kind: InvalidationKind::PriceStop,
                spec: "base_low".to_owned(),
            }],
            "1.0.0".to_owned(),
            Vec::new(),
        )
        .expect("scenario");
        let ir = &package.compiled.frozen.ir;
        let entry_decision = format!("entry:{candidate}@{at}");
        let pin = PositionPin::new(
            S04.to_owned(),
            package.compiled.package_hash.clone(),
            ir.identity.version.clone(),
            scenario_id.clone(),
            1,
            ir.position_policy.version.clone(),
            entry_decision.clone(),
            S04.to_owned(),
        )
        .expect("pin");
        let read = EventId::new(format!(
            "fact:kr-m15:{}:{at}:0:{}",
            open.instrument, open.tag
        ))
        .expect("fact id");
        let cand = self.item(
            StepKind::CandidateTransition,
            &format!("{candidate}@{at}"),
            4,
        );
        let scn = self.item(
            StepKind::ScenarioRevision,
            &format!("{scenario_id}@1@{at}"),
            2,
        );
        let entry = self.item(StepKind::EntryPmIntent, &entry_decision, 2);
        let decision = DecisionStep::new(
            vec![read.clone()],
            vec![cand.clone(), scn.clone(), entry.clone()],
        )
        .expect("decision");
        let cand_link = TapeLink::new(None, vec![read], cand);
        let scn_link = TapeLink::new(Some(cand_link.link_id.clone()), Vec::new(), scn);
        let entry_link = TapeLink::new(Some(scn_link.link_id.clone()), Vec::new(), entry);
        let draft = EntryIntentDraft {
            candidate_id: candidate.clone(),
            scenario,
            pin: pin.clone(),
            decision: decision.clone(),
            links: vec![cand_link.clone(), scn_link.clone(), entry_link.clone()],
            notes: Vec::new(),
        };

        let intent_id = format!("buy:{candidate}@{at}");
        let lot_id = format!("lot:{candidate}@{at}");
        let capital = self.item(
            StepKind::CapitalDecision,
            &format!("capital:{candidate}@{at}"),
            2,
        );
        let capital_link = TapeLink::new(Some(entry_link.link_id.clone()), Vec::new(), capital);
        let order = self.item(StepKind::OrderIntent, &intent_id, 1);
        let order_key = order.ordering().clone();
        let order_link = TapeLink::new(Some(capital_link.link_id.clone()), Vec::new(), order);
        let intent = StrategyIntent::new(
            IntentId::new(intent_id.clone()).expect("intent id"),
            StrategyId::new(S04).expect("strategy"),
            pin,
            Some(LotId::new(lot_id.clone()).expect("lot id")),
            AccountKey::new(self.opening, self.venue.market).expect("account"),
            InstrumentId::new(open.instrument).expect("instrument"),
            Side::Buy,
            shares(open.qty),
            Some(self.px(open.entry)),
            order_key,
        )
        .expect("entry intent")
        .with_provenance(ActionProvenance {
            book: EconomicBook::Shadow,
            actor: self.opening_actor,
        });
        let plan = ExecutionPlan {
            intents: vec![intent],
            intent_revision: 1,
            expected_account_revision: ACCOUNT_REVISION,
            expected_position_revision: 0,
            purpose: Purpose::Add,
            tif: TimeInForce::Day,
            reservation_price: self.px(open.entry),
            fee_budget: Money::new(0, self.venue.scale).expect("money"),
            decision,
            price_band: None,
            session: Default::default(),
        };
        self.links.extend([
            cand_link,
            scn_link.clone(),
            entry_link,
            capital_link,
            order_link,
        ]);
        self.orders.insert(
            intent_id.clone(),
            Order {
                account: self.opening.to_owned(),
                ..Order::new(open.instrument, Side::Buy, open.qty)
            },
        );
        self.opening_gates()
            .position_revisions
            .insert(lot_id.clone(), POSITION_REVISION);
        self.opening_gates().instruments.insert(
            open.instrument.to_owned(),
            InstrumentGates {
                truth_fresh: true,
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
        );
        let batch = self.manage.open_entry(
            &EntryOpening {
                plan: &plan,
                draft: &draft,
                atr: open.atr.map(price),
                starter,
                playbook: None,
                take_profit: self.take_profit.take().map(price),
                ticket: None,
                stop: None,
            },
            &self.calendar,
            &mut self.seq,
            pit(at),
        )?;
        self.absorb(&batch);
        Ok(Lot {
            position_id: format!("{}:{lot_id}", self.opening),
            lot_id,
            entry: intent_id,
            limit: open.entry,
            scenario_link: scn_link.link_id,
        })
    }

    /// Records a batch: its links, and an order for each of its plans.
    fn absorb(&mut self, batch: &ManageBatch) {
        self.links.extend(batch.links.iter().cloned());
        for output in &batch.outputs {
            if let ManageOutput::Plan { plan, .. } = output {
                let intent = &plan.intents[0];
                self.orders.insert(
                    intent.intent_id().as_str().to_owned(),
                    Order {
                        account: intent.account().account_id().to_owned(),
                        ..Order::new(
                            intent.instrument_id().as_str(),
                            intent.side(),
                            intent.qty().raw(),
                        )
                    },
                );
            }
        }
    }

    /// One execution fact for `intent`, with the order's record after it.
    fn fact(&mut self, intent: &str, event: OrderEvent, at: i64) -> ExecutionFact {
        let order = self.orders.get_mut(intent).expect("a known order");
        match &event {
            OrderEvent::PreflightPassed => order.state = OrderState::Preflight,
            OrderEvent::Submitted { order_id } => {
                order.broker = Some(order_id.clone());
                order.state = OrderState::Submitted;
            }
            OrderEvent::Ack => order.state = OrderState::Ack,
            OrderEvent::Fill { qty, .. } => {
                order.filled += qty.raw();
                order.state = if order.remaining() == 0 {
                    OrderState::Filled
                } else if order.state == OrderState::PendingCancel {
                    OrderState::PendingCancel
                } else {
                    OrderState::Partial
                };
            }
            OrderEvent::CancelRequested => order.state = OrderState::PendingCancel,
            OrderEvent::CancelAck { cancelled_qty } => {
                order.cancelled += cancelled_qty.raw();
                order.state = OrderState::Cancelled;
            }
            OrderEvent::CancelRejected => {
                order.state = if order.filled > 0 {
                    OrderState::Partial
                } else {
                    OrderState::Ack
                };
            }
            OrderEvent::PreflightDenied { .. } | OrderEvent::Rejected { .. } => {
                order.cancelled += order.remaining();
                order.state = OrderState::Rejected;
            }
            OrderEvent::Unknown { .. } => order.state = OrderState::UnknownRecovery,
            OrderEvent::ReconcileResolved {
                observed,
                order_id,
                cumulative_filled,
                observed_cancelled,
                ..
            } => {
                order.filled = cumulative_filled.raw();
                if let Some(cancelled) = observed_cancelled {
                    order.cancelled = cancelled.raw();
                }
                if order.broker.is_none() {
                    order.broker.clone_from(order_id);
                }
                order.state = *observed;
            }
        }
        self.record(intent, event, at)
    }

    /// An event that restates the order's record without moving it: the named
    /// fills `reconcile_observation` replays after a `ReconcileResolved` that
    /// already counted their shares (`service/durable/chain.rs`).
    fn restate(&mut self, intent: &str, event: OrderEvent, at: i64) -> ExecutionFact {
        self.record(intent, event, at)
    }

    /// `event` as execd records it, beside the order's record as it stands.
    fn record(&mut self, intent: &str, event: OrderEvent, at: i64) -> ExecutionFact {
        let order = &self.orders[intent];
        self.causal += 1;
        ExecutionFact {
            causal_seq: self.causal,
            event_id: format!("ev-{}", self.causal),
            intent_id: intent.to_owned(),
            account_id: order.account.clone(),
            instrument_id: InstrumentId::new(order.instrument.clone()).expect("instrument"),
            side: order.side,
            event,
            occurred_at_ns: at,
            order_id: order.broker.clone(),
            state: order.state,
            cumulative_filled: shares(order.filled),
            remaining: shares(order.remaining()),
            cancelled: shares(order.cancelled),
        }
    }

    fn exec(&mut self, facts: &[ExecutionFact]) -> ManageBatch {
        let batch = self
            .manage
            .on_execution(facts, &mut self.seq)
            .expect("on_execution");
        self.absorb(&batch);
        batch
    }

    fn submitted(intent: &str) -> OrderEvent {
        OrderEvent::Submitted {
            order_id: OrderId::new(format!("sim:{intent}")).expect("order id"),
        }
    }

    /// Preflight, submission and the venue's acknowledgement.
    fn submit(&mut self, intent: &str, at: i64) -> ManageBatch {
        let facts = [
            self.fact(intent, OrderEvent::PreflightPassed, at),
            self.fact(intent, Harness::submitted(intent), at),
            self.fact(intent, OrderEvent::Ack, at),
        ];
        self.exec(&facts)
    }

    fn fill_fact(
        &mut self,
        intent: &str,
        fill: &str,
        qty: i64,
        at_price: i64,
        at: i64,
    ) -> ExecutionFact {
        self.fact(
            intent,
            OrderEvent::Fill {
                fill_id: FillId::new(fill).expect("fill id"),
                qty: shares(qty),
                price: self.px(at_price),
                fee: Money::new(0, self.venue.scale).expect("fee"),
            },
            at,
        )
    }

    fn fill(&mut self, intent: &str, fill: &str, qty: i64, at_price: i64, at: i64) -> ManageBatch {
        let fact = self.fill_fact(intent, fill, qty, at_price, at);
        self.exec(&[fact])
    }

    /// What `reconcile_observation` records for one order whose broker truth
    /// it restates (`service/durable/chain.rs`): a `ReconcileResolved`
    /// counting every observed fill, then each observed fill again as a named
    /// `Fill` whose shares that answer already counted. `fills` are `(id,
    /// qty, price)` at one price.
    fn reconcile(
        &mut self,
        intent: &str,
        observed: OrderState,
        fills: &[(&str, i64, i64)],
        cancelled: i64,
        at: i64,
    ) -> Vec<ExecutionFact> {
        let filled = fills.iter().map(|(_, qty, _)| qty).sum::<i64>();
        let resolved = OrderEvent::ReconcileResolved {
            observed,
            order_id: Some(OrderId::new(format!("sim:{intent}")).expect("order id")),
            cumulative_filled: shares(filled),
            avg_fill_price: fills.first().map(|(_, _, at_price)| price(*at_price)),
            observed_cancelled: Some(shares(cancelled)),
            counted_fill_ids: Some(
                fills
                    .iter()
                    .map(|(id, ..)| FillId::new(*id).expect("fill id"))
                    .collect(),
            ),
        };
        let mut facts = vec![self.fact(intent, resolved, at)];
        for (id, qty, at_price) in fills {
            let named = OrderEvent::Fill {
                fill_id: FillId::new(*id).expect("fill id"),
                qty: shares(*qty),
                price: price(*at_price),
                fee: Money::new(0, 0).expect("fee"),
            };
            facts.push(self.restate(intent, named, at));
        }
        facts
    }

    /// Submits and fills the whole entry at its limit, two seconds after day
    /// 0's open.
    fn fill_entry(&mut self, lot: &Lot) -> ManageBatch {
        let at = self.open_at(0, 2);
        self.submit(&lot.entry, at);
        let qty = self.orders[&lot.entry].qty;
        self.fill(
            &lot.entry,
            &format!("fill-{}", lot.entry),
            qty,
            lot.limit,
            at,
        )
    }

    /// The gates a runner reads before a decision call: market ages, and each
    /// lot's durable `open_positions` row.
    fn refresh(&mut self, now: i64) {
        let age = self.market_age;
        for account in self.gates.accounts.values_mut() {
            for gates in account.instruments.values_mut() {
                gates.market_event_ns = Some(now - age);
            }
        }
        let rows: Vec<(String, String, i64)> = self
            .manage
            .lots()
            .map(|lot| {
                let lot_id = lot.lot_id().as_str().to_owned();
                let qty = self
                    .ledger_pins
                    .get(&lot_id)
                    .copied()
                    .unwrap_or(lot.state().qty().raw());
                (lot.account().account_id().to_owned(), lot_id, qty)
            })
            .collect();
        for (account, lot_id, qty) in rows {
            if let Some(gates) = self.gates.accounts.get_mut(&account) {
                gates.ledger_qty.insert(lot_id, shares(qty));
            }
        }
        self.sync_sources(now);
    }

    /// The feature layer's inputs of each account's gates at `now` (`AccountGates::sources`), as
    /// the runner fills them (`gate_sources`, `account_sources`) — read off the same scenario the
    /// test states in its instruments' gates, so the gate table's columns and the effector read
    /// one scenario (lead 6e 10-15: the gate decides truth, the market event, the quote, VI, A11
    /// and A16 on these columns since S6): each instrument's broker truth (`MATCHED` and valid,
    /// or `RECOVERING` when not fresh), its market event, its quote (`HEALTHY` a second old when
    /// usable, `STALE`-quality when not; none when absent), its VI answers (KR,
    /// `entry_gate::vi_source`, an explicit clear answer where that states none), its designation
    /// fields clear (KR), and its A11 input — the filings a test stated ([`Harness::disclose`]),
    /// else a window read clear; the quote age limit and the market's sessions.
    fn sync_sources(&mut self, now: i64) {
        entry_gate::sync_manage_sources(&mut self.gates, self.venue.market, now, &self.disclosures);
        for account in self.gates.accounts.values_mut() {
            for (instrument, run) in &self.stories {
                account
                    .sources
                    .set_story(self.venue.market, instrument, Ok(run.clone()));
            }
            for (instrument, record) in &self.grades {
                account
                    .sources
                    .set_grade_record(self.venue.market, instrument, record.clone());
            }
        }
    }

    fn bar(&mut self, day: u32, index: i64, ohlc: [i64; 4]) -> ManageBatch {
        self.bar_with(BarSpec::at(day, index, ohlc))
    }

    fn bar_with(&mut self, spec: BarSpec) -> ManageBatch {
        let batch = self.try_bar(spec).expect("on_bar");
        self.absorb(&batch);
        batch
    }

    /// Admits the bar to the store, then hands its view to `on_bar` one
    /// second after the bar closed.
    fn try_bar(&mut self, spec: BarSpec) -> Result<ManageBatch, ManageError> {
        let end = self.open_at(spec.day, 0) + (spec.index + 1) * BAR;
        let decision = end + NS;
        let m15 = CapabilityId("OHLCV.M15".to_owned());
        let mut values = ohlcv(spec.ohlc);
        for key in ["open", "high", "low", "close"] {
            let raw = values[key].raw();
            values.insert(key.to_owned(), self.px(raw));
        }
        let market = self.venue.market;
        let on_venue = |mut fact: NormalizedFact| {
            fact.market = market;
            fact
        };
        let bar = on_venue(fact(
            "KIS_WS",
            "kr-m15",
            spec.instrument,
            (end, decision),
            values,
            Quality::Healthy,
        ));
        self.bars.admit(&m15, &bar, decision).expect("bar admitted");
        let mut capabilities =
            BTreeMap::from([(m15.clone(), runtime_capability(&m15, spec.quality, end))]);
        let mut facts = BTreeMap::from([(m15, bar)]);
        if let Some(activity) = spec.activity {
            let session = CapabilityId("SESSION.ACTIVITY".to_owned());
            capabilities.insert(
                session.clone(),
                runtime_capability(&session, Quality::Healthy, end),
            );
            facts.insert(
                session,
                on_venue(fact(
                    "HOST",
                    "kr-activity",
                    spec.instrument,
                    (end, decision),
                    BTreeMap::from([
                        (
                            "tick_rvol".to_owned(),
                            Fixed::new(activity.rvol_bp, 4).expect("rvol"),
                        ),
                        (
                            "session_turnover".to_owned(),
                            Fixed::new(activity.turnover, 0).expect("turnover"),
                        ),
                        (
                            "session_volume".to_owned(),
                            Fixed::new(activity.volume, 0).expect("volume"),
                        ),
                        (
                            "session_start_ns".to_owned(),
                            Fixed::new(self.open_at(spec.day, 0), 0).expect("start"),
                        ),
                    ]),
                    Quality::Healthy,
                )),
            );
        }
        if let Some(low) = spec.swing_low {
            let swings = CapabilityId("STRUCTURE.SWINGS".to_owned());
            capabilities.insert(
                swings.clone(),
                runtime_capability(&swings, Quality::Healthy, end),
            );
            facts.insert(
                swings,
                on_venue(fact(
                    "LEVEL_MAP",
                    "kr-swings",
                    spec.instrument,
                    (end, decision),
                    BTreeMap::from([("swing_low".to_owned(), self.px(low))]),
                    Quality::Healthy,
                )),
            );
        }
        if let Some(zone) = spec.zone {
            let confluence = CapabilityId("STRUCTURE.CONFLUENCE".to_owned());
            capabilities.insert(
                confluence.clone(),
                runtime_capability(&confluence, Quality::Healthy, end),
            );
            let mut levels = BTreeMap::from([
                ("res1_lo".to_owned(), self.px(zone.lo)),
                ("res1_hi".to_owned(), self.px(zone.hi)),
            ]);
            if let Some(strength) = zone.strength_milli {
                levels.insert(
                    "res1_strength".to_owned(),
                    Fixed::new(strength, 3).expect("strength"),
                );
            }
            let mut band = on_venue(fact(
                "LEVEL_MAP",
                "kr-confluence",
                spec.instrument,
                (end, decision),
                levels,
                Quality::Healthy,
            ));
            band.codes.insert("res1_id".to_owned(), zone.id.to_owned());
            facts.insert(confluence, band);
        }
        self.delivery += 1;
        let view = TruthView {
            market: self.venue.market,
            instrument: spec.instrument.to_owned(),
            delivery_seq: self.delivery,
            decision_at_ns: decision,
            session: self.calendar.session_state(decision).ok(),
            calendar_revision: "manage-fixture-v1".to_owned(),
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
        self.refresh(decision);
        self.manage.on_bar(
            &view,
            &self.bars,
            &self.calendar,
            &self.gates,
            &self.context,
            &mut self.seq,
            Pit4::new(end, end, decision, decision).expect("pit4"),
        )
    }

    fn mark_fact(&self, instrument: &str, at: i64, last: i64) -> NormalizedFact {
        let mut fact = fact(
            "KIS_WS",
            "kr-s1",
            instrument,
            (at - NS, at),
            BTreeMap::from([("close".to_owned(), self.px(last))]),
            self.mark_quality,
        );
        fact.market = self.venue.market;
        fact
    }

    fn mark(&mut self, instrument: &str, at: i64, last: i64) -> ManageBatch {
        let fact = self.mark_fact(instrument, at, last);
        self.delivery += 1;
        self.refresh(at);
        let batch = self
            .manage
            .on_mark(
                &Mark {
                    fact: &fact,
                    price: self.px(last),
                    session: self.calendar.session_state(at).ok(),
                    delivery_seq: self.delivery,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_mark");
        self.absorb(&batch);
        batch
    }

    /// The lot's instrument in the KRX after-market at `at`, its cumulative
    /// low `low` (a minute before), and the broker's window when `window`.
    fn extended(&mut self, at: i64, low: i64, window: bool) -> ManageBatch {
        self.extended_as(KRX_AFTER, true, at, low, window)
    }

    /// The `kind` session at `at`: when `collected`, its tape holds one minute
    /// (a minute before, low `low`, received when it ended) of a session that
    /// started half an hour before; else the lake holds no tape of it.
    fn extended_as(
        &mut self,
        kind: &'static str,
        collected: bool,
        at: i64,
        low: i64,
        window: bool,
    ) -> ManageBatch {
        self.refresh(at);
        let date = stock_data::calendar::local_datetime(
            at,
            stock_data::calendar::market_tz(self.venue.market),
        )
        .date_naive();
        let tape = if collected {
            ExtendedTape::Minutes {
                start_ns: at - 30 * MINUTE,
                minutes: vec![ExtendedMinute {
                    ts_ns: at - MINUTE,
                    low: self.px(low),
                    close: self.px(low),
                    volume: 100,
                    received_ns: at,
                    revision: 0,
                }],
            }
        } else {
            ExtendedTape::NotCollected
        };
        // The observation's own session's window (KRX's and NXT's after-markets overlap from
        // 16:00), as the runner hands it (D7).
        let window = if window {
            stock_execution::OrderSession::ALL
                .into_iter()
                .find(|session| !session.is_regular() && session.code() == kind)
                .and_then(|session| extended_hours::window(&self.calendar, session, date))
        } else {
            None
        };
        let batch = self
            .manage
            .on_extended(
                &ExtendedMark {
                    market: self.venue.market,
                    instrument: INSTRUMENT,
                    session_kind: kind,
                    session_date: date,
                    tape: &tape,
                    generation: Some(1),
                    window,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_extended");
        self.absorb(&batch);
        batch
    }

    fn clock(&mut self, at: i64) -> ManageBatch {
        self.refresh(at);
        let batch = self
            .manage
            .on_clock(&self.calendar, &self.gates, &mut self.seq, pit(at))
            .expect("on_clock");
        self.absorb(&batch);
        batch
    }

    fn kill(&mut self, at: i64) -> ManageBatch {
        let batch = self
            .manage
            .on_kill(ACCOUNT, true, &mut self.seq, pit(at))
            .expect("on_kill");
        self.absorb(&batch);
        batch
    }

    /// SB-48 D2: the account's draining tick.
    fn drain(&mut self, at: i64) -> ManageBatch {
        let batch = self
            .manage
            .on_drain(ACCOUNT, &mut self.seq, pit(at))
            .expect("on_drain");
        self.absorb(&batch);
        batch
    }

    fn protect(&mut self, request: &ProtectRequest, at: i64) -> ManageBatch {
        self.refresh(at);
        let session = self.calendar.session_state(at).ok();
        let batch = self
            .manage
            .on_protect(
                request,
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_protect");
        self.absorb(&batch);
        batch
    }

    fn lot(&self, lot: &Lot) -> &ManagedLot {
        self.manage.lot(&lot.position_id).expect("the lot")
    }

    fn state(&self, lot: &Lot) -> &PositionState {
        self.lot(lot).state()
    }

    /// Snapshot, a JSON round trip of every row as `position_state` stores
    /// it, and a new runtime restored from it.
    fn restart(&mut self) {
        let snapshot = self.manage.snapshot().expect("snapshot");
        let lots = snapshot
            .lots
            .into_iter()
            .map(|row| {
                let state = serde_json::to_string(&row.state).expect("state json");
                let sidecar = serde_json::to_string(&row.sidecar).expect("sidecar json");
                LotSnapshot {
                    state: serde_json::from_str(&state).expect("state restored"),
                    sidecar: serde_json::from_str(&sidecar).expect("sidecar restored"),
                    ..row
                }
            })
            .collect();
        self.manage = ManageRuntime::restore(
            self.packages.iter().copied(),
            ManageSnapshot {
                issued_seq: snapshot.issued_seq,
                lots,
            },
        )
        .expect("restore");
    }

    /// Every link issued so far forms one valid tape.
    fn assert_tape(&self) {
        DecisionTape::from_links(self.links.iter().cloned()).expect("the links assemble");
    }
}

// ── reading outputs ─────────────────────────────────────────────────────────

fn plans(batch: &ManageBatch) -> Vec<(String, Cause, ExecutionPlan)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Plan {
                position_id,
                cause,
                plan,
            } => Some((position_id.clone(), *cause, (**plan).clone())),
            _ => None,
        })
        .collect()
}

fn held(batch: &ManageBatch) -> Vec<(String, Cause, HoldReason)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                position_id,
                cause,
                reason,
                ..
            } => Some((position_id.clone(), *cause, *reason)),
            _ => None,
        })
        .collect()
}

/// Whether `batch` decided anything under `cause`: a plan of it, or a hold under it. A request
/// the gate held is still decided, so an assertion of no plan alone would pass on a hold the
/// test does not name (lead 6e 10-15: the first build's run must not pass it for that reason).
fn decided(batch: &ManageBatch, cause: Cause) -> bool {
    plans(batch).iter().any(|(_, decided, _)| *decided == cause)
        || held(batch).iter().any(|(_, decided, _)| *decided == cause)
}

/// The evidence of every hold of a batch that carries one.
fn details(batch: &ManageBatch) -> Vec<(HoldReason, String)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                reason,
                detail: Some(detail),
                ..
            } => Some((*reason, detail.clone())),
            _ => None,
        })
        .collect()
}

/// The machine-readable evidence of every hold of a batch.
fn evidences(batch: &ManageBatch) -> Vec<HoldEvidence> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held { evidence, .. } => Some(evidence.clone()),
            _ => None,
        })
        .collect()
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

/// `(purpose, qty, limit)` of a plan's one sell.
fn sell(plan: &ExecutionPlan) -> (Purpose, i64, Option<i64>) {
    assert_eq!(plan.intents.len(), 1, "one intent per exit plan");
    let intent = &plan.intents[0];
    assert_eq!(intent.side(), Side::Sell);
    (
        plan.purpose,
        intent.qty().raw(),
        intent.limit().map(Price::raw),
    )
}

/// The one plan of a batch.
fn only_plan(batch: &ManageBatch) -> (Cause, ExecutionPlan) {
    let mut all = plans(batch);
    assert_eq!(all.len(), 1, "exactly one plan: {:?}", batch.outputs);
    let (_, cause, plan) = all.remove(0);
    (cause, plan)
}

fn intent_of(plan: &ExecutionPlan) -> String {
    plan.intents[0].intent_id().as_str().to_owned()
}

fn pm_link(batch: &ManageBatch) -> Option<&TapeLink> {
    batch
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::EntryPmIntent)
}

/// The rung a batch's PM decision names: `pm:<lot>:<cause>:<decision_at_ns>`.
fn rung(batch: &ManageBatch) -> Option<Rule> {
    let id = pm_link(batch)?.item.id();
    let cause = id.rsplit(':').nth(1).expect("pm:<lot>:<cause>:<ns>");
    Some(Rule::from_code(cause).expect("a rung"))
}

/// The stop a PM decision moved to: its link's `stop` number.
fn moved_stop(batch: &ManageBatch) -> Option<i64> {
    let stop = pm_link(batch)?
        .item
        .numeric()
        .iter()
        .find(|number| number.label() == "stop")?;
    Some(i64::try_from(stop.raw()).expect("an i64 price"))
}

/// A lot with its entry filled.
fn filled(package: &'static VerifiedPackage, open: Open<'_>) -> (Harness, Lot) {
    let mut h = Harness::new(package);
    let lot = h.open(package, open);
    h.fill_entry(&lot);
    (h, lot)
}

fn parity() -> (Harness, Lot) {
    filled(&CANONICAL, Open::parity("BASE"))
}

/// A fresh lot and the batch of its first bar.
fn fire(open: Open<'static>, spec: BarSpec) -> (ManageBatch, Harness, Lot) {
    let (mut h, lot) = filled(&CANONICAL, open);
    let batch = h.bar_with(spec);
    (batch, h, lot)
}

const BREACH_BAR: [i64; 4] = [1_450, 1_460, 1_390, 1_395];
const STALL_BAR: [i64; 4] = [1_505, 1_515, 1_500, 1_510];

/// ③.42's lot: the parity lot with its scenario's structure frozen at 1,450.
fn reverse_lot(tag: &'static str) -> (Harness, Lot) {
    filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity(tag)
        },
    )
}

/// ③.42's bar on a [`reverse_lot`]: under the frozen 1,450 in the range's bottom third, the
/// 1,500 VWAP above, RVOL 0.3 — an EXIT lean on a loser under its structure, a discretionary
/// `MARKET` sell of the whole lot (`REVERSE_SIGNAL`, pm row v1): the one discretionary exit a
/// `SWING_PM_V1` lot's machines still decide on a bar (K3 retired its grid's giveback,
/// take-profits, trail and time rungs — `strategies/judge/pm.toml`).
fn reverse_bar(day: u32, index: i64) -> BarSpec {
    BarSpec {
        activity: Some(Activity {
            rvol_bp: 3_000,
            turnover: 1_500_000,
            volume: 1_000,
        }),
        ..BarSpec::at(day, index, [1_460, 1_460, 1_430, 1_440])
    }
}

/// A lot of `open` whose person set a take-profit line at 1,700 (§9-3), its entry filled and the
/// bid touching the line: the next clock call asks the touch order — a `LIMIT` `DAY` reduce of
/// the whole lot at the line (`HUMAN_TP`), the take-profit that is left (K3) and, as the retired
/// TP1 was, a sell of the gate's `REDUCE` class.
fn take_profit_line_lot(open: Open<'static>) -> (Harness, Lot) {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_700);
    let lot = h.open(&CANONICAL, open);
    h.fill_entry(&lot);
    quote_at(&mut h, 1_700, 1_701);
    (h, lot)
}

// ── 1. the lattice, rung by rung ────────────────────────────────────────────

#[test]
fn each_rung_of_the_lattice_fires_through_the_manage_tick() {
    let base = Open::parity("BASE");

    // ③ close at or below the stop: the whole lot, protective, at market.
    let (batch, ..) = fire(base, BarSpec::at(0, 1, BREACH_BAR));
    assert_eq!(rung(&batch), Some(Rule::ProtectiveStop));
    assert_eq!(
        sell(&only_plan(&batch).1),
        (Purpose::ProtectiveExit, 100, None)
    );

    // K3 retired the rest of a `SWING_PM_V1` lot's grid on a bar (giveback, the break-even and
    // structure raises, TP1 / TP2, the holding limit — `strategies/judge/pm.toml`); ③.42 runs
    // in the `reverse_bar` tests.
}

/// D-5-BAND-MANAGE: a priced sell carries the daily limits the runner states for its
/// instrument to preflight check 10; without them the plan carries none and its decision states
/// why (`price_band_unknown:<cause>`). The sell is a person's priced `REDUCE` (K3: no table
/// emits `TAKE_PROFIT_1`), its plan as `emit_exit` builds every sell's: `DAY`, reserved at its
/// limit, no fee budget, the revisions it was decided on. The band is the parity reference's
/// ±30 %: 1,500 × 0.7 = 1,050 and 1,500 × 1.3 = 1,950, the 1,600 limit inside.
#[test]
fn a_persons_priced_sell_carries_its_instruments_daily_limits_or_why_not() {
    let band = stock_execution::PriceBand {
        lower: price(1_050),
        upper: price(1_950),
    };
    let run = |known: bool| {
        let (mut h, lot) = parity();
        if known {
            h.instrument(INSTRUMENT).price_band = Ok(band);
        }
        let at = h.at(0, "10:00:00");
        let request = ProtectRequest {
            command_id: "cmd-limit".to_owned(),
            position_id: lot.position_id.clone(),
            quantity: shares(30),
            expires_at_ns: at + MINUTE,
            sell: Some(HumanSell {
                limit: Some(price(1_600)),
                tif: TimeInForce::Day,
            }),
        };
        let batch = h.protect(&request, at);
        let (cause, plan) = only_plan(&batch);
        assert_eq!(cause, Cause::HumanReduce);
        assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 30, Some(1_600)));
        assert_eq!(plan.tif, TimeInForce::Day);
        assert_eq!(plan.reservation_price, price(1_600));
        assert_eq!(plan.fee_budget, Money::new(0, 0).expect("money"));
        assert_eq!(plan.intent_revision, 1);
        assert_eq!(plan.expected_account_revision, ACCOUNT_REVISION);
        assert_eq!(plan.expected_position_revision, POSITION_REVISION);
        assert_eq!(h.state(&lot).phase(), PositionPhase::Reducing);
        let stated: Vec<String> = pm_link(&batch)
            .expect("a PM link")
            .item
            .numeric()
            .iter()
            .map(|number| number.label().to_owned())
            .filter(|label| label.starts_with("price_band_unknown:"))
            .collect();
        (plan.price_band, stated)
    };
    assert_eq!(run(true), (Some(band), Vec::new()));
    assert_eq!(
        run(false),
        (
            None,
            vec!["price_band_unknown:NO_REFERENCE_CLOSE".to_owned()]
        )
    );
}

// ── 7. kill ─────────────────────────────────────────────────────────────────

/// Lead 46 2026-10-13: a scoped kill (one instrument) withdraws only that
/// instrument's resting buy (`KILL_SCOPE_RESTING_BUY`) and holds only its lot;
/// another instrument's lot is untouched, a protective exit of the killed
/// scope still goes, and the lot is cleared once the scope is released.
#[test]
fn a_scoped_kill_withdraws_only_its_scopes_buys_and_leaves_protection_alone() {
    let mut h = Harness::new(&CANONICAL);
    let scoped = h.open(&CANONICAL, Open::parity("SCOPED"));
    let other = h.open(
        &CANONICAL,
        Open {
            instrument: OTHER,
            ..Open::parity("OTHER")
        },
    );
    let at = h.at(0, "09:00:02");
    h.submit(&scoped.entry, at);
    h.submit(&other.entry, at);
    let scopes = std::collections::BTreeSet::from([format!("INSTRUMENT:{INSTRUMENT}")]);
    let mut seq = h.seq;
    let killed = h
        .manage
        .on_kill_scoped(ACCOUNT, false, &scopes, &mut seq, pit(h.at(0, "10:00:00")))
        .expect("on_kill_scoped");
    h.seq = seq;
    h.absorb(&killed);
    assert_eq!(
        cancels(&killed),
        vec![(scoped.entry.clone(), CancelReason::KillScopeRestingBuy)]
    );
    assert_eq!(h.state(&scoped).kill(), KillState::Engaged);
    assert_eq!(h.state(&other).kill(), KillState::Clear);

    // Released: the lot is cleared.
    let mut seq = h.seq;
    let cleared = h
        .manage
        .on_kill_scoped(
            ACCOUNT,
            false,
            &std::collections::BTreeSet::new(),
            &mut seq,
            pit(h.at(0, "10:00:05")),
        )
        .expect("on_kill_scoped");
    h.seq = seq;
    h.absorb(&cleared);
    assert!(cancels(&cleared).is_empty());
    assert_eq!(h.state(&scoped).kill(), KillState::Clear);
}

#[test]
fn a_kill_asks_working_entries_to_cancel_and_leaves_protection_alone() {
    let mut h = Harness::new(&CANONICAL);
    let resting = h.open(&CANONICAL, Open::parity("RESTING"));
    let pending = h.open(
        &CANONICAL,
        Open {
            instrument: OTHER,
            ..Open::parity("PENDING")
        },
    );
    let holding = h.open(
        &CANONICAL,
        Open {
            instrument: THIRD,
            ..Open::parity("HELD")
        },
    );
    let at = h.at(0, "09:00:02");
    h.submit(&resting.entry, at);
    let preflight = h.fact(&pending.entry, OrderEvent::PreflightPassed, at);
    h.exec(&[preflight]);
    h.fill_entry(&holding);

    let killed = h.kill(h.at(0, "10:00:00"));
    assert_eq!(
        cancels(&killed),
        vec![(resting.entry.clone(), CancelReason::KillRestingBuy)],
        "the entry at the venue now; the one still in preflight when it gets there"
    );
    for lot in [&resting, &pending, &holding] {
        assert_eq!(h.state(lot).kill(), KillState::Engaged);
    }

    // The in-flight entry reaches the venue: its wanted cancel goes, once.
    let t = h.at(0, "10:00:01");
    let facts = [
        h.fact(&pending.entry, Harness::submitted(&pending.entry), t),
        h.fact(&pending.entry, OrderEvent::Ack, t),
    ];
    let reached = h.exec(&facts);
    assert_eq!(
        cancels(&reached),
        vec![(pending.entry.clone(), CancelReason::KillRestingBuy)]
    );
    assert!(
        h.kill(h.at(0, "10:00:02")).outputs.is_empty(),
        "nothing asked twice"
    );

    // The held lot's stop is still protected under the kill.
    let breach = h.mark(THIRD, h.at(0, "10:00:03"), 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );

    // The venue refuses the resting entry's cancel: under the kill it is asked
    // again at once, as the order's next attempt.
    let t = h.at(0, "10:00:04");
    let facts = [
        h.fact(&resting.entry, OrderEvent::CancelRequested, t),
        h.fact(&resting.entry, OrderEvent::CancelRejected, t),
    ];
    let refused = h.exec(&facts);
    assert_eq!(
        cancels(&refused),
        vec![(resting.entry.clone(), CancelReason::KillRestingBuy)]
    );

    // The second attempt is confirmed: nothing was bought, the lot closes and
    // the candidate goes back to WATCH.
    let t = h.at(0, "10:00:05");
    let facts = [
        h.fact(&resting.entry, OrderEvent::CancelRequested, t),
        h.fact(
            &resting.entry,
            OrderEvent::CancelAck {
                cancelled_qty: shares(100),
            },
            t,
        ),
    ];
    let closed = h.exec(&facts);
    assert_eq!(h.state(&resting).phase(), PositionPhase::Closed);
    assert_eq!(h.state(&resting).reservation().reserved_qty(), shares(0));
    assert_eq!(
        closed.outputs,
        vec![
            ManageOutput::Candidate(CandidateMove::Released {
                candidate: h.lot(&resting).memory().candidate_id().clone(),
                reason: ENTRY_UNFILLED,
            }),
            ManageOutput::Closed {
                position_id: resting.position_id.clone()
            },
        ]
    );
}

#[test]
fn a_full_exit_withdraws_the_working_entry_remainder() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("PART"));
    let at = h.at(0, "09:00:02");
    h.submit(&lot.entry, at);
    h.fill(&lot.entry, "fill-part", 60, 1_500, at);
    assert_eq!(h.state(&lot).qty(), shares(60));

    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(
        cancels(&breach),
        vec![(lot.entry.clone(), CancelReason::ExitWithdrawsBuy)]
    );
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 60, None),
        "the shares held, not the ones still to buy"
    );

    // Refused by the venue, the withdrawal is asked again: a buy left working
    // under a lot being sold out would buy it back.
    let t = h.at(0, "10:00:01");
    let facts = [
        h.fact(&lot.entry, OrderEvent::CancelRequested, t),
        h.fact(&lot.entry, OrderEvent::CancelRejected, t),
    ];
    let refused = h.exec(&facts);
    assert_eq!(
        cancels(&refused),
        vec![(lot.entry.clone(), CancelReason::ExitWithdrawsBuy)]
    );
}

// ── 8. stale market ─────────────────────────────────────────────────────────

/// The take-profit is a person's line's touch order and the discretionary exit ③.42's (K3: no
/// table emits `TAKE_PROFIT_1` or `GIVEBACK`); a market 15 minutes old still takes the profit,
/// one 30 minutes old holds both (gate g14), never the protection.
#[test]
fn a_fifteen_minute_market_still_takes_profit_and_a_thirty_minute_one_holds_all_but_protection() {
    let (mut h, _) = take_profit_line_lot(Open::parity("TP_15"));
    h.market_age = 15 * MINUTE;
    let placed = take_profits(&h.clock(h.at(0, "09:20:00")));
    assert_eq!(placed.len(), 1, "{placed:?}");

    let (mut h, lot) = take_profit_line_lot(Open {
        structure_lo: Some(1_450),
        ..Open::parity("TP_30")
    });
    h.market_age = 30 * MINUTE;
    let batch = h.clock(h.at(0, "09:20:00"));
    assert!(plans(&batch).is_empty());
    assert_eq!(
        held(&batch),
        vec![(
            lot.position_id.clone(),
            Cause::HumanTp,
            HoldReason::StaleEscalation
        )]
    );
    let reverse = h.bar_with(reverse_bar(0, 1));
    assert!(plans(&reverse).is_empty());
    assert_eq!(
        held(&reverse),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ReverseSignal),
            HoldReason::StaleEscalation
        )]
    );
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

// ── 9. truth not matched right after a fill ─────────────────────────────────

/// The take-profit is a person's line's touch order (K3: no table emits `TAKE_PROFIT_1`): a
/// `REDUCE`-class sell, held `TRUTH_NOT_FRESH` (gate g11) until the truth matches. A person's
/// priced `REDUCE` would not show it — it takes the protective chain (`judge/human.rs`), as the
/// breach below does.
#[test]
fn a_take_profit_waits_for_matched_truth_and_protection_does_not() {
    let (mut h, lot) = take_profit_line_lot(Open::parity("TP_TRUTH"));
    h.instrument(INSTRUMENT).truth_fresh = false;
    let at = h.at(0, "09:30:00");
    let batch = h.clock(at);
    assert!(take_profits(&batch).is_empty());
    assert_eq!(
        held(&batch),
        vec![(
            lot.position_id.clone(),
            Cause::HumanTp,
            HoldReason::TruthNotFresh
        )]
    );
    h.instrument(INSTRUMENT).truth_fresh = true;
    let matched = take_profits(&h.clock(at + NS));
    assert_eq!(matched.len(), 1, "{matched:?}");
    assert_eq!(sell(&matched[0]), (Purpose::Reduce, 100, Some(1_700)));

    let (mut h, _) = parity();
    h.instrument(INSTRUMENT).truth_fresh = false;
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

// ── 10. facts no lot owns ───────────────────────────────────────────────────

#[test]
fn an_execution_fact_no_lot_owns_changes_nothing() {
    let (mut h, lot) = parity();
    let before = h.lot(&lot).clone();
    h.orders.insert(
        "buy:orphan".to_owned(),
        Order::new(INSTRUMENT, Side::Buy, 10),
    );
    let orphan = h.fill_fact("buy:orphan", "fill-orphan", 10, 1_500, h.at(0, "10:00:00"));
    let batch = h.exec(&[orphan]);
    assert!(batch.outputs.is_empty() && batch.links.is_empty() && batch.changed.is_empty());
    assert_eq!(batch.unowned, vec!["buy:orphan".to_owned()]);
    assert_eq!(h.lot(&lot), &before);
    assert_eq!(h.manage.lots().count(), 1, "nothing adopted");
}

// ── 11. restart ─────────────────────────────────────────────────────────────

/// A person's priced `REDUCE` of 30 resting from 09:30 and filled at 09:30:05, then a breach on
/// bar 2 — optionally restarted between (K3: no TP1 / TP2 to script).
fn script(h: &mut Harness, lot: &Lot, restart_after_fill: bool) -> ManageBatch {
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(h, lot, at);
    h.fill(&resting, "fill-reduce", 30, 1_600, at + 5 * NS);
    if restart_after_fill {
        h.restart();
    }
    h.bar(0, 2, BREACH_BAR)
}

#[test]
fn a_restored_runtime_decides_what_the_continuous_one_decides() {
    let (mut continuous, lot_a) = parity();
    let (mut restarted, lot_b) = parity();
    let a = script(&mut continuous, &lot_a, false);
    let b = script(&mut restarted, &lot_b, true);
    let (cause, plan) = only_plan(&b);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(
        sell(&plan),
        (Purpose::ProtectiveExit, 70, None),
        "100 − the 30 the person sold"
    );
    assert_eq!(a, b, "the same plan, intent id, links and changed rows");
    assert_eq!(continuous.seq, restarted.seq);
    assert_eq!(
        continuous.manage.issued_seq(),
        restarted.manage.issued_seq()
    );
    assert_eq!(
        continuous.manage.snapshot().expect("a"),
        restarted.manage.snapshot().expect("b")
    );
    restarted.assert_tape();
}

#[test]
fn a_snapshot_whose_package_is_not_loaded_is_an_orphan() {
    let (h, _) = parity();
    let snapshot = h.manage.snapshot().expect("snapshot");
    let error = ManageRuntime::restore([&*FIXTURE], snapshot).expect_err("orphan");
    assert_eq!(error.code(), "ORPHAN_LOT");
}

/// The parity package at a later version of the same strategy, its trail changed.
static CANONICAL_NEXT: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&substituted(
        canonical_source(),
        &[
            ("version = \"1.0.0\"", "version = \"1.1.0\""),
            ("trail_r = 1.0", "trail_r = 2.0"),
        ],
    ))
});

/// FIX-1025 C6(c) (owner 2026-10-25): a lot entered under one version of its strategy is
/// managed on that version's rules after a restart that also loads a newer version of the
/// strategy — the set holding the old one `NO_NEW` beside the new member (`ActiveSet::loaded`,
/// what the runner's `restore_manage` hands management). It decides exactly what the runtime
/// that loaded its version alone decides; with only the newer version it is an orphan.
#[test]
fn a_lot_keeps_its_own_version_when_a_newer_one_is_loaded_beside_it() {
    let (mut alone, lot_a) = parity();
    let (mut beside, lot_b) = parity();
    beside.packages = vec![&*CANONICAL_NEXT, &*CANONICAL];
    let a = script(&mut alone, &lot_a, true);
    let b = script(&mut beside, &lot_b, true);
    assert_eq!(a, b, "the lot decides on the version it entered under");
    let snapshot = beside.manage.snapshot().expect("snapshot");
    let error = ManageRuntime::restore([&*CANONICAL_NEXT], snapshot).expect_err("orphan");
    assert_eq!(error.code(), "ORPHAN_LOT");
}

// ── 12. nothing is applied twice ────────────────────────────────────────────

#[test]
fn a_fact_delivered_twice_and_a_fill_stated_twice_move_nothing() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("DUP"));
    let at = h.at(0, "09:00:02");
    h.submit(&lot.entry, at);
    let fill = h.fill_fact(&lot.entry, "fill-dup", 60, 1_500, at);
    let first = h.exec(std::slice::from_ref(&fill));
    let kinds: Vec<StepKind> = first.links.iter().map(|link| link.item.kind()).collect();
    assert_eq!(kinds, vec![StepKind::Fill, StepKind::PositionMutation]);
    let after = h.lot(&lot).clone();
    let again = h.exec(std::slice::from_ref(&fill));
    assert_eq!(again, ManageBatch::default(), "the cursor had passed it");
    assert_eq!(h.lot(&lot), &after);

    // The remainder's cancel acknowledgement releases 40 exactly once: a
    // second delivery would release shares the lot no longer reserves.
    let requested = h.fact(&lot.entry, OrderEvent::CancelRequested, at);
    let ack = h.fact(
        &lot.entry,
        OrderEvent::CancelAck {
            cancelled_qty: shares(40),
        },
        at,
    );
    h.exec(&[requested, ack.clone()]);
    assert_eq!(h.state(&lot).reservation().reserved_qty(), shares(0));
    let after = h.lot(&lot).clone();
    assert_eq!(h.exec(&[ack]), ManageBatch::default());
    assert_eq!(h.lot(&lot), &after);

    // The same fill id at a later cursor position: the reducer's replay.
    let restated = ExecutionFact {
        causal_seq: 999,
        event_id: "ev-999".to_owned(),
        ..fill
    };
    let batch = h.exec(&[restated]);
    assert!(batch.outputs.is_empty() && batch.links.is_empty());
    assert_eq!(h.state(&lot).qty(), shares(60), "bought once");
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.lot(&lot).applied_cursor(), 999);
}

#[test]
fn a_lot_the_lattice_cannot_size_is_still_protected_by_the_deadline() {
    // Filled at the stop: no 1R, so the lattice proposes nothing — the breach
    // it cannot see arms the deadline, and the clock sells.
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("GAP"));
    let at = h.at(0, "09:00:02");
    h.submit(&lot.entry, at);
    h.fill(&lot.entry, "fill-gap", 100, 1_400, at);
    let breach_at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, breach_at, 1_395);
    assert!(breach.outputs.is_empty() && breach.links.is_empty());
    assert_eq!(h.state(&lot).protection_due_ns(), Some(breach_at + NS));
    let missed = h.clock(breach_at + NS + 1);
    let (cause, plan) = only_plan(&missed);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    h.assert_tape();
}

#[test]
fn a_lot_whose_broker_truth_is_unknown_is_frozen() {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);
    let lost = h.fact(
        &resting,
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_owned(),
        },
        at + 2 * NS,
    );
    h.exec(&[lost]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::UnknownRecovery);

    let bar = h.bar(0, 2, BREACH_BAR);
    assert_eq!(
        bar.outputs,
        vec![ManageOutput::Held {
            position_id: lot.position_id.clone(),
            cause: Cause::Lattice,
            reason: HoldReason::UnknownRecovery,
            detail: None,
            evidence: HoldEvidence::default(),
        }]
    );
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert!(breach.outputs.is_empty(), "the same hold, recorded once");
    assert_eq!(h.state(&lot).protection_due_ns(), None);
    let request = ProtectRequest {
        command_id: "cmd-unknown".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: h.at(0, "10:05:00"),
        sell: None,
    };
    let command = h.protect(&request, h.at(0, "10:00:01"));
    assert_eq!(
        held(&command),
        vec![(
            lot.position_id.clone(),
            Cause::HumanProtect,
            HoldReason::UnknownRecovery
        )]
    );
}

/// A sell filled by reconciliation moves the books with no mutation link: a person's priced
/// `REDUCE` of 30 whose answer was lost, all 30 sold — 100 − 30 = 70 left, the lot open again.
/// (K3: the TP lattice's half — the stage locked, TP2 next — is gone; the stage stays
/// INITIAL_RISK.)
#[test]
fn a_persons_sell_filled_by_reconciliation_moves_the_books_with_no_mutation_link() {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);
    let lost = h.fact(
        &resting,
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_owned(),
        },
        at + 2 * NS,
    );
    h.exec(&[lost]);

    // The broker's order detail: all 30 sold, no fill this book knows.
    let answer = h.fact(
        &resting,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(30),
            avg_fill_price: Some(price(1_600)),
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: Some(Vec::new()),
        },
        h.at(0, "09:40:00"),
    );
    let batch = h.exec(&[answer]);
    assert!(
        batch.links.is_empty(),
        "shares that arrive by reconciliation carry no mutation link"
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(70));
    assert_eq!(h.lot(&lot).memory().stage(), LadderStage::InitialRisk);
}

#[test]
fn a_breach_answered_by_the_lattice_leaves_the_clock_nothing_to_send() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert_eq!(only_plan(&breach).0, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(h.state(&lot).protection_due_ns(), None);
    assert!(h.clock(at + 5 * NS).outputs.is_empty(), "one exit, not two");
    assert_eq!(h.state(&lot).exit_outstanding_raw(), 100);
}

#[test]
fn a_breach_the_lattice_cannot_read_falls_back_to_one_protective_exit() {
    let (mut h, lot) = parity();
    h.mark_quality = Quality::Stale;
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert!(plans(&breach).is_empty());
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::DataNotActionable
        )]
    );
    assert_eq!(
        h.state(&lot).protection_due_ns(),
        Some(at + 1_000 * 1_000_000),
        "armed for PM_PROTECTION_MS"
    );
    assert!(
        h.clock(at + NS).outputs.is_empty(),
        "at the deadline, not past it"
    );
    let missed = h.clock(at + NS + 1);
    let (cause, plan) = only_plan(&missed);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    let pm = pm_link(&missed).expect("pm link");
    assert_eq!(
        pm.market_fact_ids.len(),
        1,
        "the fallback names the breach that armed it"
    );
    assert!(
        h.clock(at + 3 * NS).outputs.is_empty(),
        "the fallback fires once"
    );
    h.assert_tape();
}

// ── 12½. 정민님 결정 ⑦: the extended sessions ───────────────────────────────

/// The after-market's cumulative low within `stop − 0.3·ATR` (stop 1,400,
/// ATR 30: 1,391) decides nothing; under it, with the broker's window open,
/// the whole lot's protective sell goes out for the KRX after-market
/// (`AFTER_H_BREACH`), the regular stop untouched.
#[test]
fn an_after_hours_breach_sells_in_the_after_market() {
    let (mut h, lot) = parity();
    let at = h.at(0, "16:30:00");
    let inside = h.extended(at, 1_391, true);
    assert!(plans(&inside).is_empty() && held(&inside).is_empty());
    assert_eq!(h.state(&lot).protection_due_ns(), None);

    let breach = h.extended(at + 60 * NS, 1_390, true);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::AfterHoursBreach);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.session, stock_execution::OrderSession::KrxAfterMarket);
    assert_eq!(h.state(&lot).exit_outstanding_raw(), 100);
    assert_eq!(h.state(&lot).stop().map(|stop| stop.raw()), Some(1_400));
    // Working: the next minute sends nothing more.
    let again = h.extended(at + 120 * NS, 1_380, true);
    assert!(plans(&again).is_empty());
    h.assert_tape();
}

/// Without a broker window for the session the breach is held
/// `EXT_SESSION_ORDER_UNSUPPORTED` and arms the protection deadline (the next
/// window or the regular open answers it). An NXT session whose minutes are
/// not collected printed nothing: it decides and records nothing (every
/// held lot, every morning before 09:00). NXT's after-market is a session of
/// its own (정민님 2026-10-14 D7): a breach printed there, its window open,
/// sells there — `NXT_AFTER`, not the KRX after-market open beside it.
#[test]
fn an_after_hours_breach_without_a_window_arms_the_deadline_and_nxt_sells_in_its_own_session() {
    let (mut h, lot) = parity();
    let at = h.at(0, "16:30:00");
    let unprinted = h.extended_as(NXT_AFTER, false, at, 0, true);
    assert!(
        unprinted.outputs.is_empty(),
        "nothing printed, nothing recorded: {:?}",
        unprinted.outputs
    );

    let closed = h.extended(at + NS, 1_390, false);
    assert!(plans(&closed).is_empty());
    assert_eq!(
        held(&closed),
        vec![(
            lot.position_id.clone(),
            Cause::AfterHoursBreach,
            HoldReason::ExtSessionOrderUnsupported
        )]
    );
    assert!(
        h.state(&lot).protection_due_ns().is_some(),
        "the breach armed it"
    );

    let nxt = h.extended_as(NXT_AFTER, true, at + 60 * NS, 1_390, true);
    let (cause, plan) = only_plan(&nxt);
    assert_eq!(cause, Cause::AfterHoursBreach);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.session, stock_execution::OrderSession::NxtAfter);
}

/// ⑦ on a KIS paper account (lead 6e 2026-10-14; D6 정민님 2026-10-14):
/// KIS 모의투자 takes no after-hours order ("모의투자에서는 시간외매매는
/// 불가"), so a paper lot's breach inside the after-market's open window sends
/// nothing — it is held `EXT_SESSION_ORDER_UNSUPPORTED`, its detail naming the
/// venue as the cause — and arms no deadline: the first regular print that can
/// match judges it again. Above the stop the breach is recorded recovered
/// (`EXT_BREACH_RECOVERED_AT_OPEN`) and nothing sells; at or under it the
/// lot's stop breach sells on that print. The Shadow account's lot in the same
/// window sells there, as before.
#[test]
fn a_paper_accounts_after_hours_breach_is_judged_again_at_the_regular_open() {
    let (mut h, lot) = parity();
    h.account().extended_orders = false;
    let at = h.at(0, "16:30:00");
    let breach = h.extended(at, 1_390, true);
    assert!(plans(&breach).is_empty(), "{:?}", breach.outputs);
    let found = details(&breach);
    assert!(
        found.len() == 1
            && found[0].0 == HoldReason::ExtSessionOrderUnsupported
            && found[0]
                .1
                .contains("the account's venue takes no KRX_AFTER_MARKET order"),
        "{found:?}"
    );
    assert_eq!(
        h.state(&lot).protection_due_ns(),
        None,
        "D6: the breach arms no deadline"
    );
    assert!(
        plans(&h.clock(h.at(1, "09:00:01"))).is_empty(),
        "no deadline to fall back on"
    );
    let recovered = h.mark(INSTRUMENT, h.at(1, "09:00:02"), 1_410);
    assert!(plans(&recovered).is_empty(), "{:?}", recovered.outputs);
    let records: Vec<&str> = recovered
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, cause, .. } if *cause == Cause::AfterHoursBreach => {
                Some(code.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(records, ["EXT_BREACH_RECOVERED_AT_OPEN"]);
    assert!(
        h.mark(INSTRUMENT, h.at(1, "09:00:03"), 1_411)
            .outputs
            .iter()
            .all(|output| !matches!(output, ManageOutput::Recorded { .. })),
        "judged once"
    );

    let (mut h, _) = parity();
    h.account().extended_orders = false;
    let at = h.at(0, "16:30:00");
    assert!(plans(&h.extended(at, 1_390, true)).is_empty());
    let (cause, plan) = only_plan(&h.mark(INSTRUMENT, h.at(1, "09:00:02"), 1_395));
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.session, stock_execution::OrderSession::Regular);

    let (mut h, _) = parity();
    let at = h.at(0, "16:30:00");
    let (cause, plan) = only_plan(&h.extended(at, 1_390, true));
    assert_eq!(cause, Cause::AfterHoursBreach);
    assert_eq!(plan.session, stock_execution::OrderSession::KrxAfterMarket);
}

/// OVERHAUL-1103 item 1 (068270, adopted 10-21 by `paper_adopt` with no entry ATR): a lot whose
/// entry froze no ATR holds every extended observation `EXT_ATR_UNKNOWN` (row `e1`, ahead of the
/// breach rows — the session's breach is never judged) until its entry ATR is frozen
/// (`ManageRuntime::fill_entry_atr`, recorded `PM_ENTRY_ATR_FILLED` once, on the stop's scale,
/// rounded up); then the same breach sells in the after-market. An ATR the lot holds is never
/// written over, and one not positive on the stop's scale is not frozen.
#[test]
fn a_lot_without_an_entry_atr_judges_its_extended_breach_once_the_atr_is_frozen() {
    let (mut h, lot) = filled(
        &CANONICAL,
        Open {
            atr: None,
            ..Open::parity("NOATR")
        },
    );
    // A lot an entry judged on a view keeps its designed fallback: the runner lists only the
    // adopted ones for a frozen ATR (`tests/paper_adopt.rs`).
    assert!(h.manage.lots_without_entry_atr().is_empty());
    let entry_date = h.lot(&lot).memory().entry_date().expect("the entry date");
    let at = h.at(0, "16:30:00");
    let blind = h.extended(at, 1_390, true);
    assert!(plans(&blind).is_empty(), "{:?}", blind.outputs);
    assert_eq!(
        details(&blind)
            .into_iter()
            .map(|(reason, _)| reason)
            .collect::<Vec<_>>(),
        vec![HoldReason::ExtAtrUnknown]
    );

    let through = entry_date.pred_opt().expect("the day before");
    let zero = Fixed::new(0, 2).expect("atr");
    let (none, why) = h
        .manage
        .fill_entry_atr(&lot.position_id, zero, through, &mut h.seq, pit(at + NS))
        .expect("fill");
    assert!(none.outputs.is_empty() && why.is_some(), "{why:?}");
    assert_eq!(h.lot(&lot).memory().atr_at_entry(), None);

    // 29.01 on a whole-won lot: 30, as an entry freezes it.
    let atr = Fixed::new(2_901, 2).expect("atr");
    let (frozen, why) = h
        .manage
        .fill_entry_atr(&lot.position_id, atr, through, &mut h.seq, pit(at + NS))
        .expect("fill");
    assert_eq!(why, None);
    let records: Vec<(&str, Cause)> = frozen
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, cause, .. } => Some((code.as_str(), *cause)),
            _ => None,
        })
        .collect();
    assert_eq!(records, [(PM_ENTRY_ATR_FILLED, Cause::Lattice)]);
    assert!(frozen.changed.contains(&lot.position_id), "persisted");
    assert_eq!(
        h.lot(&lot).memory().atr_at_entry().map(|atr| atr.raw()),
        Some(30)
    );
    assert_eq!(h.state(&lot).stop().map(|stop| stop.raw()), Some(1_400));

    let wider = Fixed::new(9_900, 2).expect("atr");
    let (again, why) = h
        .manage
        .fill_entry_atr(
            &lot.position_id,
            wider,
            through,
            &mut h.seq,
            pit(at + 2 * NS),
        )
        .expect("fill");
    assert!(
        again.outputs.is_empty() && why.is_none(),
        "{:?}",
        again.outputs
    );
    assert_eq!(
        h.lot(&lot).memory().atr_at_entry().map(|atr| atr.raw()),
        Some(30),
        "never written over"
    );

    // stop 1,400 − ⌈0.3 × 30⌉ = 1,391: the same low now breaches and sells.
    let breach = h.extended(at + 60 * NS, 1_390, true);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::AfterHoursBreach);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.session, stock_execution::OrderSession::KrxAfterMarket);
}

// ── 13. human protection ────────────────────────────────────────────────────

#[test]
fn a_human_command_protects_the_whole_lot_or_reduces_part_of_it() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let request = ProtectRequest {
        command_id: "cmd-1".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at + MINUTE,
        sell: None,
    };
    let batch = h.protect(&request, at);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanProtect);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(ActionActor::Human)
    );
    let pm = pm_link(&batch).expect("pm link");
    assert_eq!(pm.item.ordering().priority_class, 0, "P0 safety");
    assert!(
        h.protect(&request, at + NS).outputs.is_empty(),
        "a command is acted on once"
    );

    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let expired = ProtectRequest {
        command_id: "cmd-old".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at - 1,
        sell: None,
    };
    assert!(h.protect(&expired, at).outputs.is_empty());

    let partial = ProtectRequest {
        command_id: "cmd-2".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: None,
    };
    let batch = h.protect(&partial, at);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanReduce);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 30, None));
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Reducing,
        "registered as a REDUCE"
    );
    let intent = intent_of(&plan);
    h.submit(&intent, at);
    h.fill(&intent, "fill-human", 30, 1_450, at);
    assert_eq!(h.state(&lot).qty(), shares(70));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
}

// ── 14. phases recover ──────────────────────────────────────────────────────

/// A person's priced `REDUCE` (the resting reduce there is, K3) filled settles `REDUCING` back;
/// ③.42's discretionary exit the broker cancels settles `EXITING` back.
#[test]
fn reducing_and_exiting_settle_back_to_open() {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let (_, intent) = resting_reduce(&mut h, &lot, at);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Reducing);
    h.fill(&intent, "fill-reduce", 30, 1_600, at + 2 * NS);
    assert_eq!(h.state(&lot).qty(), shares(70), "100 − 30");
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);

    // A discretionary exit the broker cancels hands the lattice back.
    let (mut h, lot) = reverse_lot("REV_CANCEL");
    let reverse = h.bar_with(reverse_bar(0, 1));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    let intent = intent_of(&only_plan(&reverse).1);
    let at = h.at(0, "09:30:05");
    h.submit(&intent, at);
    let facts = [
        h.fact(&intent, OrderEvent::CancelRequested, at),
        h.fact(
            &intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(100),
            },
            at,
        ),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert!(h.lot(&lot).memory().working_exits().is_empty());
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(only_plan(&breach).0, Cause::Rule(Rule::ProtectiveStop));
}

#[test]
fn a_protective_exit_refused_at_preflight_is_handed_back_and_fires_again() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let first = intent_of(&only_plan(&breach).1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);

    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            reason: "SESSION_CLOSED".to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Open,
        "no full exit is working any more"
    );
    assert_eq!(h.state(&lot).exit_outstanding_raw(), 0);

    let again = h.mark(INSTRUMENT, at + 2 * NS, 1_385);
    let (cause, plan) = only_plan(&again);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_ne!(intent_of(&plan), first, "a new intent");
}

// ── 15. cancel first ────────────────────────────────────────────────────────

/// A person's priced `REDUCE` resting — the resting `LIMIT` sell there is (K3: no table emits
/// `TAKE_PROFIT_1`) — under a breach is asked to cancel first (g17p); the protection waits for
/// its answer and then sells the whole lot.
#[test]
fn a_breach_under_a_persons_resting_sell_cancels_it_first_then_exits() {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);

    // No sale moved the stop: 1,390 breaches the 1,400.
    let breach_at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, breach_at, 1_390);
    assert!(plans(&breach).is_empty(), "no sell beside the resting one");
    assert_eq!(
        cancels(&breach),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ExitWorking
        )]
    );

    // The deadline passes before the broker answers: still waiting, and the
    // attempt in flight is not doubled.
    let waiting = h.clock(breach_at + 2 * NS);
    assert!(plans(&waiting).is_empty() && cancels(&waiting).is_empty());
    assert_eq!(
        held(&waiting),
        vec![(
            lot.position_id.clone(),
            Cause::ProtectionDeadline,
            HoldReason::ExitWorking
        )]
    );

    // The venue refuses the first attempt: the person's sell works on and the
    // cancel is asked again rather than left to stall the protection.
    let t = breach_at + 3 * NS;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(&resting, OrderEvent::CancelRejected, t),
    ];
    let refused = h.exec(&facts);
    assert!(plans(&refused).is_empty());
    assert_eq!(
        cancels(&refused),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Reducing);

    // Its 30 shares acknowledged cancelled, nothing sold: 100 left.
    let t = breach_at + 4 * NS;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(
            &resting,
            OrderEvent::CancelAck {
                cancelled_qty: shares(30),
            },
            t,
        ),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);

    let replaced = h.clock(breach_at + 5 * NS);
    let (cause, plan) = only_plan(&replaced);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

/// Safety audit #6 HIGH-1 (lead 6e 10-15, inverting audit #5 HIGH-3): a cancel whose answer was
/// lost — execd's attempt went `UNKNOWN`, then the broker's order detail found the person's
/// resting sell still open — is not asked again by management: the runtime still holds that
/// attempt (`CANCEL_REQUESTED`) and execd re-drives it itself, so a second ask would refuse the
/// whole tick. The protective sell held behind it waits `EXIT_WORKING` past the deadline, and
/// `PROTECTION_OVERDUE_GRACE_MS` (10 s) past it escalates `PROTECTION_OVERDUE` (`g17d`), once,
/// naming the resting sell and its cancel.
#[test]
fn a_cancel_whose_answer_was_lost_is_not_asked_again_and_the_overdue_protection_escalates() {
    let (mut h, lot) = parity();
    let placed_at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, placed_at);

    let breach_at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, breach_at, 1_385);
    assert_eq!(
        cancels(&breach),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );

    // execd sends the attempt; its answer is lost.
    let t = breach_at + NS / 10;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(
            &resting,
            OrderEvent::Unknown {
                reason: "TIMEOUT".to_owned(),
            },
            t,
        ),
    ];
    let lost = h.exec(&facts);
    assert!(
        cancels(&lost).is_empty(),
        "no second attempt while the first is unresolved"
    );

    // The broker's order detail: the sell still rests, untouched — the attempt execd holds is
    // its to drive again, not asked a second time here.
    let answer = h.fact(
        &resting,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Ack,
            order_id: None,
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: Some(Vec::new()),
        },
        breach_at + NS / 5,
    );
    let found = h.exec(&[answer]);
    assert!(
        cancels(&found).is_empty(),
        "the attempt the runtime holds is not asked again"
    );
    let view = h.manage.order_cancel(&resting).expect("the order's record");
    assert_eq!(view.wanted, Some(CancelReason::ProtectCancelFirst));
    assert!(view.sent, "still the first attempt's");

    // The deadline (1 s) passes with that attempt unanswered: a plain wait, the attempt not
    // doubled.
    let waiting = h.clock(breach_at + 2 * NS);
    assert!(plans(&waiting).is_empty() && cancels(&waiting).is_empty());
    assert_eq!(
        held(&waiting),
        vec![(
            lot.position_id.clone(),
            Cause::ProtectionDeadline,
            HoldReason::ExitWorking
        )]
    );
    assert!(
        held(&h.clock(breach_at + 11 * NS)).is_empty(),
        "at the grace's end, still the same wait"
    );

    // Past the grace (10 s after the deadline): the hold escalates, names the resting sell and
    // its cancel, and the attempt is not doubled.
    let overdue = h.clock(breach_at + 11 * NS + 1);
    assert!(plans(&overdue).is_empty() && cancels(&overdue).is_empty());
    let escalated: Vec<(HoldReason, Option<String>)> = overdue
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                position_id,
                cause: Cause::ProtectionDeadline,
                reason,
                detail,
                ..
            } if *position_id == lot.position_id => Some((*reason, detail.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(escalated.len(), 1, "{:?}", overdue.outputs);
    assert_eq!(escalated[0].0, HoldReason::ProtectionOverdue);
    let detail = escalated[0].1.clone().unwrap_or_default();
    assert!(
        detail.contains(&format!("{resting} ACK cancel PROTECT_CANCEL_FIRST sent")),
        "{detail}"
    );
    assert!(
        held(&h.clock(breach_at + 12 * NS)).is_empty(),
        "escalated once"
    );
}

// ── 16. one sequence ────────────────────────────────────────────────────────

#[test]
fn management_continues_the_scan_and_planner_sequence_and_refuses_one_below_it() {
    let (mut h, lot) = parity();
    let issued = h.manage.issued_seq();
    assert_eq!(
        issued, h.seq,
        "the draft's, the planner's and management's numbers"
    );
    let before = h.lot(&lot).clone();
    let at = h.at(0, "10:00:00");
    let fact = h.mark_fact(INSTRUMENT, at, 1_390);
    let mut stale = issued - 1;
    let error = h
        .manage
        .on_mark(
            &Mark {
                fact: &fact,
                price: price(1_390),
                session: h.calendar.session_state(at).ok(),
                delivery_seq: 1,
            },
            &h.calendar,
            &h.gates,
            &mut stale,
            pit(at),
        )
        .expect_err("a sequence below the one issued");
    assert_eq!(error.code(), "SEQ_REGRESSION");
    assert_eq!(stale, issued - 1, "the cursor is untouched");
    assert_eq!(h.lot(&lot), &before, "nothing applied");
    assert_eq!(h.manage.issued_seq(), issued);

    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert!(!breach.links.is_empty());
    for link in &breach.links {
        assert!(link.item.ordering().engine_delivery_seq > issued);
    }
    assert_eq!(h.manage.issued_seq(), h.seq);
    h.assert_tape();
}

// ── 17. two lots of one instrument ──────────────────────────────────────────

#[test]
fn two_lots_breaching_together_exit_one_after_the_other() {
    let mut h = Harness::new(&CANONICAL);
    let first = h.open(&CANONICAL, Open::parity("LOTA"));
    let second = h.open(&CANONICAL, Open::parity("LOTB"));
    h.fill_entry(&first);
    h.fill_entry(&second);
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let all = plans(&breach);
    assert_eq!(all.len(), 1, "one sell per instrument at a time");
    assert_eq!(all[0].0, first.position_id);
    assert_eq!(
        held(&breach),
        vec![(
            second.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ExitWorking
        )]
    );
    let intent = intent_of(&all[0].2);
    h.submit(&intent, at + 100);
    h.fill(&intent, "fill-a-out", 100, 1_390, at + 100);
    assert_eq!(h.state(&first).phase(), PositionPhase::Closed);

    let next = h.mark(INSTRUMENT, at + NS / 2, 1_389);
    let all = plans(&next);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, second.position_id);
    assert_eq!(sell(&all[0].2), (Purpose::ProtectiveExit, 100, None));
    h.assert_tape();
}

// ── the order-intent pair and the tape ──────────────────────────────────────

/// The exit plan here is a person's priced `REDUCE` (K3: no table emits `TAKE_PROFIT_1`); its
/// decision is spelled as every sell's (`emit_exit`).
#[test]
fn every_exit_plan_is_paired_with_its_order_intent_link() {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let request = ProtectRequest {
        command_id: "cmd-limit".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: Some(price(1_600)),
            tif: TimeInForce::Day,
        }),
    };
    let batch = h.protect(&request, at);
    let (_, plan) = only_plan(&batch);
    let intent = intent_of(&plan);
    let pm = pm_link(&batch).expect("pm link");
    let order = batch
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::OrderIntent)
        .expect("order link");
    assert_eq!(
        order.item.id(),
        intent,
        "the link's item id is the plan's intent id"
    );
    assert_eq!(order.parent.as_deref(), Some(pm.link_id.as_str()));
    assert_eq!(
        plan.intents[0].ordering(),
        order.item.ordering(),
        "the intent is keyed as its link"
    );
    assert_eq!(pm.item.id(), intent, "pm:<lot>:<CAUSE>:<decision_at_ns>");
    let lot_id = h.lot(&lot).lot_id().as_str().to_owned();
    assert_eq!(intent, format!("pm:{lot_id}:HUMAN_REDUCE:{at}"));
    assert_eq!(pm.parent.as_deref(), Some(lot.scenario_link.as_str()));
    assert_eq!(
        pm.after,
        Some(format!(
            "POSITION_MUTATION:{}@fill-{}",
            lot.position_id, lot.entry
        )),
        "after the entry fill's mutation"
    );
    assert_eq!(plan.decision.item(StepKind::EntryPmIntent), Some(&pm.item));
    assert_eq!(plan.decision.item(StepKind::OrderIntent), None);
    assert_eq!(plan.decision.item(StepKind::CapitalDecision), None);

    // Its fill hangs under that order link.
    let at = h.at(0, "09:30:05");
    h.submit(&intent, at);
    let filled = h.fill(&intent, "fill-reduce", 30, 1_600, at);
    let fill = filled
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::Fill)
        .expect("fill link");
    assert_eq!(fill.parent.as_deref(), Some(order.link_id.as_str()));
    h.assert_tape();
}

#[test]
fn a_lot_that_sells_out_ends_in_an_outcome_link() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let intent = intent_of(&only_plan(&breach).1);
    h.submit(&intent, at + 1);
    let out = h.fill(&intent, "fill-out", 100, 1_390, at + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    let outcome = out
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::Outcome)
        .expect("outcome link");
    assert_eq!(outcome.item.id(), lot.position_id);
    assert_eq!(
        outcome.parent,
        Some(format!("POSITION_MUTATION:{}@fill-out", lot.position_id))
    );
    assert!(out.outputs.contains(&ManageOutput::Closed {
        position_id: lot.position_id.clone()
    }));
    h.assert_tape();
}

// ── gates the others do not reach ───────────────────────────────────────────

/// K3 left a `SWING_PM_V1` lot no raise and no take-profit on a bar, so the window is shown on
/// a V4 lot's structure raise (stage 2; the break-even stage went with pm `v3`, 2026-10-29): the
/// add geometry's daily higher low 1,508 less ⌈0.3 × 20⌉ = 1,502, at the close 1,540 (one entry
/// ATR of room). Inside the window it moves the stop; the same raise after 15:40 is held
/// `SESSION_CLOSED` (gate g5s).
#[test]
fn the_manage_window_ends_at_15_40() {
    // Bar 25 closes 15:30 (the closing auction, inside); bar 26 closes 15:45.
    let (mut h, lot) = ladder_lot("LADDER_WINDOW_IN");
    add_geometry(&mut h);
    let inside = h.bar(7, 25, RAISE_BAR);
    assert_eq!(rung(&inside), Some(Rule::StructureBreakeven));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));

    let (mut h, lot) = ladder_lot("LADDER_WINDOW_OUT");
    add_geometry(&mut h);
    let outside = h.bar(7, 26, RAISE_BAR);
    assert!(plans(&outside).is_empty());
    assert_eq!(
        held(&outside),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::StructureBreakeven),
            HoldReason::SessionClosed
        )]
    );
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)), "unmoved");
}

#[test]
fn a_stale_trigger_bar_decides_nothing_but_its_breach_still_arms_the_deadline() {
    let (mut h, lot) = parity();
    let batch = h.bar_with(BarSpec {
        quality: Quality::Stale,
        ..BarSpec::at(0, 1, BREACH_BAR)
    });
    assert!(plans(&batch).is_empty());
    assert_eq!(
        held(&batch),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::DataNotActionable
        )]
    );
    assert!(h.state(&lot).protection_due_ns().is_some());
}

/// The take-profit held is a person's line's touch order, a `REDUCE`-class sell (gate g8d; K3:
/// no table emits `TAKE_PROFIT_1`).
#[test]
fn draining_admits_protective_exits_only() {
    let (mut h, lot) = take_profit_line_lot(Open::parity("DRAIN"));
    h.gates.draining = true;
    let touch = h.clock(h.at(0, "09:30:00"));
    assert!(take_profits(&touch).is_empty());
    assert_eq!(
        held(&touch),
        vec![(
            lot.position_id.clone(),
            Cause::HumanTp,
            HoldReason::Draining
        )]
    );
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(only_plan(&breach).0, Cause::Rule(Rule::ProtectiveStop));
}

/// The discretionary `MARKET` exit is ③.42's (K3: no table emits `GIVEBACK`): held
/// `QUOTE_UNUSABLE` without a quote (gate g15d), the protection not.
#[test]
fn a_discretionary_market_exit_needs_a_quote_and_protection_does_not() {
    let (mut h, lot) = reverse_lot("REV_QUOTE");
    h.instrument(INSTRUMENT).quote = QuoteState::Absent;
    let reverse = h.bar_with(reverse_bar(0, 1));
    assert!(plans(&reverse).is_empty());
    assert_eq!(
        held(&reverse),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ReverseSignal),
            HoldReason::QuoteUnusable
        )]
    );
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert_eq!(only_plan(&breach).0, Cause::Rule(Rule::ProtectiveStop));
}

#[test]
fn a_fenced_writer_refuses_the_call_and_applies_nothing() {
    let (mut h, lot) = parity();
    let before = h.lot(&lot).clone();
    let seq = h.seq;
    h.gates.writer_fenced = true;
    let error = h
        .try_bar(BarSpec::at(0, 1, BREACH_BAR))
        .expect_err("fenced");
    assert_eq!(error.code(), "WRITER_FENCED");
    assert_eq!(h.lot(&lot), &before);
    assert_eq!(h.seq, seq);
}

#[test]
fn an_accumulate_entry_opens_no_managed_lot() {
    // ACCUMULATE packages load beside SWING ones …
    let mut h = Harness::with(vec![&CANONICAL, &ACC]);
    let lot = h.open(&CANONICAL, Open::parity("SWING"));
    assert!(h.manage.lot(&lot.position_id).is_some());
    // … but an entry pinned to one is not this slice's to manage.
    let mut refused = Harness::new(&ACC);
    let error = refused
        .try_open(&ACC, Open::parity("ACC"))
        .expect_err("ACCUMULATE");
    assert_eq!(error.code(), "ENTRY_REFUSED");
    assert_eq!(refused.manage.lots().count(), 0);
}

/// An entry refused at preflight releases its candidate to `WATCH` (FIX-1021
/// A2: no same-day refusal lock any more — the candidate may enter again).
#[test]
fn an_entry_that_ends_unfilled_releases_its_candidate() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("UNFILLED"));
    let denied = h.fact(
        &lot.entry,
        OrderEvent::PreflightDenied {
            reason: "KILL".to_owned(),
        },
        h.at(0, "09:00:02"),
    );
    let batch = h.exec(&[denied]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    assert_eq!(h.state(&lot).reservation().reserved_qty(), shares(0));
    let candidate = h.lot(&lot).memory().candidate_id().clone();
    assert_eq!(
        batch.outputs,
        vec![
            ManageOutput::Candidate(CandidateMove::Released {
                candidate,
                reason: ENTRY_UNFILLED,
            }),
            ManageOutput::Closed {
                position_id: lot.position_id.clone()
            },
        ]
    );
    assert!(batch.links.is_empty(), "nothing filled, nothing mutated");
}

// ── audit round 1: cancels are decided once per call (S1-1) ─────────────────

/// A person's priced `REDUCE` of 30 resting under a breach (1,390 under the 1,400 stop), its
/// first cancel sent.
fn resting_sell_under_a_breach() -> (Harness, Lot, String, i64) {
    let (mut h, lot) = parity();
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);
    let breach_at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, breach_at, 1_390);
    assert_eq!(
        cancels(&breach),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );
    (h, lot, resting, breach_at)
}

#[test]
fn a_cancel_refused_then_filled_in_one_batch_is_not_asked_again() {
    let (mut h, lot, resting, breach_at) = resting_sell_under_a_breach();
    let t = breach_at + NS / 2;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(&resting, OrderEvent::CancelRejected, t),
        h.fill_fact(&resting, "fill-reduce-race", 30, 1_600, t),
    ];
    let batch = h.exec(&facts);
    assert!(
        cancels(&batch).is_empty(),
        "the order ended FILLED: a cancel for it would refuse the whole tick"
    );
    assert_eq!(h.state(&lot).qty(), shares(70), "100 − the 30 it sold");
    // The breach is still unanswered: the deadline sells what is left.
    let missed = h.clock(breach_at + 2 * NS);
    assert_eq!(
        sell(&only_plan(&missed).1),
        (Purpose::ProtectiveExit, 70, None)
    );
}

#[test]
fn a_refused_kill_cancel_then_filled_in_one_batch_is_not_asked_again() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("RACE"));
    h.submit(&lot.entry, h.at(0, "09:00:02"));
    let killed = h.kill(h.at(0, "10:00:00"));
    assert_eq!(
        cancels(&killed),
        vec![(lot.entry.clone(), CancelReason::KillRestingBuy)]
    );
    let t = h.at(0, "10:00:01");
    let facts = [
        h.fact(&lot.entry, OrderEvent::CancelRequested, t),
        h.fact(&lot.entry, OrderEvent::CancelRejected, t),
        h.fill_fact(&lot.entry, "fill-race", 100, 1_500, t),
    ];
    let batch = h.exec(&facts);
    assert!(cancels(&batch).is_empty());
    assert_eq!(h.state(&lot).qty(), shares(100));
}

#[test]
fn a_cancel_wanted_before_the_venue_is_not_sent_for_an_order_filled_in_the_same_batch() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("INFLIGHT"));
    let preflight = h.fact(&lot.entry, OrderEvent::PreflightPassed, h.at(0, "09:00:02"));
    h.exec(&[preflight]);
    let killed = h.kill(h.at(0, "10:00:00"));
    assert!(cancels(&killed).is_empty(), "not at the venue yet");
    let t = h.at(0, "10:00:01");
    let facts = [
        h.fact(&lot.entry, Harness::submitted(&lot.entry), t),
        h.fact(&lot.entry, OrderEvent::Ack, t),
        h.fill_fact(&lot.entry, "fill-inflight", 100, 1_500, t),
    ];
    let batch = h.exec(&facts);
    assert!(cancels(&batch).is_empty());
    assert_eq!(h.state(&lot).qty(), shares(100));
}

// ── audit round 1: a lot whose truth is unknown (S1-2) ──────────────────────

/// 60 of the entry filled, then a breach: the exit X for the 60 and the
/// entry's remainder asked to cancel; X's acknowledgement is then lost.
fn withdrawn_entry_then_lost_exit() -> (Harness, Lot, String) {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("PART"));
    let at = h.at(0, "09:00:02");
    h.submit(&lot.entry, at);
    h.fill(&lot.entry, "fill-part", 60, 1_500, at);
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    let exit = intent_of(&only_plan(&breach).1);
    assert_eq!(
        cancels(&breach),
        vec![(lot.entry.clone(), CancelReason::ExitWithdrawsBuy)]
    );
    let t = h.at(0, "10:00:01");
    h.submit(&exit, t);
    let facts = [
        h.fact(
            &exit,
            OrderEvent::Unknown {
                reason: "TIMEOUT".to_owned(),
            },
            t,
        ),
        h.fact(&lot.entry, OrderEvent::CancelRequested, t),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).phase(), PositionPhase::UnknownRecovery);
    (h, lot, exit)
}

#[test]
fn another_orders_cancel_ack_waits_out_the_unknown_exit() {
    let (mut h, lot, exit) = withdrawn_entry_then_lost_exit();
    let ack = h.fact(
        &lot.entry,
        OrderEvent::CancelAck {
            cancelled_qty: shares(40),
        },
        h.at(0, "10:00:02"),
    );
    h.exec(&[ack]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::UnknownRecovery);
    let answer = h.reconcile(
        &exit,
        OrderState::Filled,
        &[("fill-x", 60, 1_390)],
        0,
        h.at(0, "10:00:03"),
    );
    let batch = h.exec(&answer);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    assert_eq!(h.state(&lot).qty(), shares(0));
    assert_eq!(h.state(&lot).reservation().reserved_qty(), shares(0));
    assert!(batch.outputs.contains(&ManageOutput::Closed {
        position_id: lot.position_id.clone()
    }));
    h.assert_tape();
}

#[test]
fn another_orders_fill_waits_out_the_unknown_exit() {
    let (mut h, lot, exit) = withdrawn_entry_then_lost_exit();
    let rest = h.fill_fact(&lot.entry, "fill-rest", 40, 1_500, h.at(0, "10:00:02"));
    h.exec(&[rest]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::UnknownRecovery);
    let answer = h.reconcile(
        &exit,
        OrderState::Filled,
        &[("fill-x", 60, 1_390)],
        0,
        h.at(0, "10:00:03"),
    );
    h.exec(&answer);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(40), "100 bought, 60 sold");
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:05"), 1_385);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 40, None)
    );
    h.assert_tape();
}

#[test]
fn an_execd_restart_reconciles_every_order_and_the_lot_ends_consistent() {
    let (mut h, lot, exit) = withdrawn_entry_then_lost_exit();
    let lost = h.fact(
        &lot.entry,
        OrderEvent::Unknown {
            reason: "EXECD_RESTART".to_owned(),
        },
        h.at(0, "10:00:02"),
    );
    h.exec(&[lost]);
    h.restart();
    let entry = h.reconcile(
        &lot.entry,
        OrderState::Cancelled,
        &[("fill-part", 60, 1_500)],
        40,
        h.at(0, "10:00:03"),
    );
    let (answer, replayed) = entry.split_at(1);
    h.exec(answer);
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Exiting,
        "the exit still works as far as anything knows"
    );
    // execd's replay of the fill this lot applied long ago restates another
    // remainder; it is recognised and moves nothing — no reducer event, no
    // sequence number, no recovery round trip.
    let seq = h.seq;
    let restated = h.exec(replayed);
    assert!(restated.outputs.is_empty() && restated.links.is_empty());
    assert_eq!(h.seq, seq);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    h.restart();
    let exit_answer = h.reconcile(
        &exit,
        OrderState::Filled,
        &[("fill-x", 60, 1_390)],
        0,
        h.at(0, "10:00:04"),
    );
    h.exec(&exit_answer);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    assert_eq!(h.state(&lot).reservation().reserved_qty(), shares(0));
    h.assert_tape();
}

// ── audit round 1: human commands, backoff, the closing auction ────────────

#[test]
fn a_refused_human_protection_is_handled_again() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let request = ProtectRequest {
        command_id: "cmd-refused".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at + MINUTE,
        sell: None,
    };
    let first = intent_of(&only_plan(&h.protect(&request, at)).1);
    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            reason: "QUOTE_UNUSABLE".to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    let again = h.protect(&request, at + 5 * NS);
    assert_eq!(only_plan(&again).0, Cause::HumanProtect);
}

#[test]
fn a_refused_protective_exit_backs_off_before_it_is_issued_again() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            reason: "HALTED".to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 1 + NS));
    let soon = h.mark(INSTRUMENT, at + NS / 2, 1_389);
    assert!(plans(&soon).is_empty(), "inside the first second: held");
    assert_eq!(
        held(&soon),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ReissueBackoff
        )]
    );
    assert_eq!(
        details(&soon),
        vec![(HoldReason::ReissueBackoff, "HALTED".to_owned())]
    );
    // The breach seen during the wait armed the deadline: its fallback issues
    // the sell once the wait is over.
    let second_plan = h.mark(INSTRUMENT, at + 2 * NS, 1_388);
    let (cause, plan) = only_plan(&second_plan);
    assert_eq!(cause, Cause::ProtectionDeadline);
    let second = intent_of(&plan);
    let denied = h.fact(
        &second,
        OrderEvent::PreflightDenied {
            reason: "HALTED".to_owned(),
        },
        at + 2 * NS + 1,
    );
    h.exec(&[denied]);
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(at + 4 * NS + 1),
        "the second refusal in a row waits twice as long"
    );
    assert!(
        plans(&h.mark(INSTRUMENT, at + 3 * NS, 1_387)).is_empty(),
        "two seconds after the second refusal"
    );
    let third = h.mark(INSTRUMENT, at + 5 * NS, 1_386);
    let (cause, plan) = only_plan(&third);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    // A fill ends the backoff.
    let third = intent_of(&plan);
    h.submit(&third, at + 5 * NS);
    h.fill(&third, "fill-third", 100, 1_386, at + 5 * NS);
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);
}

/// A whole protective sell preflight refused `STALE_POSITION_REVISION` — a
/// fill moved the lot under it in the same instant — is issued again by the
/// next engine clock on the revision the account read for that call states.
/// No price comes in between (a quiet name): the clock alone re-issues it. A
/// second such refusal in a row is escalated with its count and issued again
/// once the backoff is over, still with no price.
#[test]
fn a_protective_exit_refused_on_a_stale_revision_is_issued_again_by_the_next_clock() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (cause, plan) = only_plan(&h.mark(INSTRUMENT, at, 1_390));
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(plan.expected_position_revision, POSITION_REVISION);
    let first = intent_of(&plan);
    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            // As execd records a preflight denial (`service/durable/chain.rs`).
            reason: r#"{"reason":"STALE_POSITION_REVISION","detail":"intent expected position revision 3, lot lot-1 is at 4"}"#
                .to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    // execd's ledger holds the fill that moved the lot: the account read for
    // the next call says so.
    h.account()
        .position_revisions
        .insert(lot.lot_id.clone(), POSITION_REVISION + 1);
    let tick = at + NS / 20;
    let again = h.clock(tick);
    let (cause, plan) = only_plan(&again);
    assert_eq!(
        cause,
        Cause::Rule(Rule::ProtectiveStop),
        "the refused sell's cause"
    );
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.expected_position_revision, POSITION_REVISION + 1);
    assert_ne!(intent_of(&plan), first);

    let second = intent_of(&plan);
    let denied = h.fact(
        &second,
        OrderEvent::PreflightDenied {
            reason: "STALE_POSITION_REVISION".to_owned(),
        },
        tick + 1,
    );
    let repeated = h.exec(&[denied]);
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(tick + 1 + 2 * NS),
        "the second refusal in a row backs off"
    );
    assert_eq!(
        held(&repeated),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ReissueBackoff
        )],
        "and is escalated, not silent"
    );
    let escalated = details(&repeated);
    assert!(
        escalated.len() == 1
            && escalated[0]
                .1
                .starts_with("STALE_POSITION_REVISION 2 times in a row"),
        "{escalated:?}"
    );
    assert!(plans(&h.clock(tick + NS)).is_empty(), "inside the wait");
    let third = h.clock(tick + 3 * NS);
    let (cause, plan) = only_plan(&third);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    h.assert_tape();
}

/// Stale refusals count in a row whatever broker truth said when each sell
/// went out, and restored truth does not end their wait (a reconcile does not
/// answer a stale revision): with the truth alternating between issues the
/// waits still run 0 → 2 s → 4 s, each repeat escalated once.
#[test]
fn stale_refusals_count_in_a_row_whatever_the_truth_said() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let stale = |h: &mut Harness, intent: &str, at: i64| {
        let denied = h.fact(
            intent,
            OrderEvent::PreflightDenied {
                reason: r#"{"reason":"STALE_POSITION_REVISION","detail":"the lot moved"}"#
                    .to_owned(),
            },
            at,
        );
        h.exec(&[denied])
    };
    let escalated = |batch: &ManageBatch, count: &str| {
        let found = details(batch);
        assert!(
            found.len() == 1
                && found[0].0 == HoldReason::ReissueBackoff
                && found[0]
                    .1
                    .starts_with(&format!("STALE_POSITION_REVISION {count} times in a row")),
            "{found:?}"
        );
    };

    // Truth fresh: the first refusal waits nothing.
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    assert!(held(&stale(&mut h, &first, at + 1)).is_empty());
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 1));

    // Truth not fresh when the second goes out: still the second in a row.
    h.instrument(INSTRUMENT).truth_fresh = false;
    let t2 = at + NS / 20;
    let second = intent_of(&only_plan(&h.clock(t2)).1);
    escalated(&stale(&mut h, &second, t2 + 1), "2");
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(t2 + 1 + 2 * NS)
    );

    // Truth restored inside the wait: the wait stands, nothing is recorded.
    h.instrument(INSTRUMENT).truth_fresh = true;
    let quiet = h.clock(t2 + NS);
    assert!(
        plans(&quiet).is_empty() && held(&quiet).is_empty(),
        "{quiet:?}"
    );

    // The wait over (truth fresh): the third, refused — four seconds now.
    let t3 = t2 + 3 * NS;
    let third = intent_of(&only_plan(&h.clock(t3)).1);
    escalated(&stale(&mut h, &third, t3 + 1), "3");
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(t3 + 1 + 4 * NS)
    );
    h.instrument(INSTRUMENT).truth_fresh = false;
    assert!(plans(&h.clock(t3 + 3 * NS)).is_empty(), "inside the 4 s");
    let fourth = h.clock(t3 + 5 * NS);
    assert_eq!(
        sell(&only_plan(&fourth).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// A `STALE_POSITION_REVISION` repeat is escalated once, when the refusal
/// comes in: the holds while its backoff runs record nothing more — not the
/// breach on the next price, and not after a price above the stop ended the
/// hold episode in between (which re-records any other hold).
#[test]
fn a_stale_repeat_is_escalated_once_while_its_backoff_runs() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let stale = |h: &mut Harness, intent: &str, at: i64| {
        let denied = h.fact(
            intent,
            OrderEvent::PreflightDenied {
                reason: r#"{"reason":"STALE_POSITION_REVISION","detail":"the lot moved"}"#
                    .to_owned(),
            },
            at,
        );
        h.exec(&[denied])
    };
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    assert!(held(&stale(&mut h, &first, at + 1)).is_empty());
    let tick = at + NS / 20;
    let second = intent_of(&only_plan(&h.clock(tick)).1);
    let repeat = stale(&mut h, &second, tick + 1);
    assert_eq!(
        held(&repeat),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ReissueBackoff
        )],
        "the repeat, escalated when it comes in"
    );
    // Inside the 2 s wait: a breach, a price above the stop (the episode
    // ends), a breach again, the clock — held, recording nothing.
    for (offset, price) in [(NS / 2, 1_389), (NS * 6 / 10, 1_500), (NS * 7 / 10, 1_388)] {
        let batch = h.mark(INSTRUMENT, tick + offset, price);
        assert!(
            plans(&batch).is_empty() && held(&batch).is_empty(),
            "{batch:?}"
        );
    }
    let quiet = h.clock(tick + NS);
    assert!(
        plans(&quiet).is_empty() && held(&quiet).is_empty(),
        "{quiet:?}"
    );
    // The wait over: issued again.
    let third = h.clock(tick + 3 * NS);
    assert_eq!(
        sell(&only_plan(&third).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// A hold is recorded once per contiguous episode: the same hold on the next
/// price records nothing, but once a decision of its kind has seen the lot
/// unheld — here a price back above the stop — the same hold coming back is
/// a new episode and is recorded again (`manage_hold_record`).
#[test]
fn a_hold_that_ends_and_comes_back_is_recorded_again() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            reason: "HALTED".to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    let backoff = (
        lot.position_id.clone(),
        Cause::Rule(Rule::ProtectiveStop),
        HoldReason::ReissueBackoff,
    );
    assert_eq!(
        held(&h.mark(INSTRUMENT, at + NS / 4, 1_389)),
        vec![backoff.clone()]
    );
    assert!(
        held(&h.mark(INSTRUMENT, at + NS / 2, 1_388)).is_empty(),
        "the same episode: recorded once"
    );
    assert!(held(&h.mark(INSTRUMENT, at + NS * 6 / 10, 1_500)).is_empty());
    assert_eq!(
        held(&h.mark(INSTRUMENT, at + NS * 7 / 10, 1_387)),
        vec![backoff],
        "back under the stop after a price above it: a new episode"
    );
}

#[test]
fn a_backoff_ends_when_what_the_refusal_was_about_changes() {
    let (mut h, lot) = parity();
    h.instrument(INSTRUMENT).truth_fresh = false;
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let denied = h.fact(
        &first,
        OrderEvent::PreflightDenied {
            reason: "TRUTH_NOT_FRESH".to_owned(),
        },
        at + 1,
    );
    h.exec(&[denied]);
    assert!(plans(&h.mark(INSTRUMENT, at + NS / 4, 1_389)).is_empty());
    // Broker truth is restored inside the wait: the next price sells.
    h.instrument(INSTRUMENT).truth_fresh = true;
    let restored = h.mark(INSTRUMENT, at + NS / 2, 1_388);
    assert_eq!(
        sell(&only_plan(&restored).1),
        (Purpose::ProtectiveExit, 100, None)
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);
}

/// D-7 (lead 46 2026-10-13): a refused protective sell as execd records it.
fn refuse_as(h: &mut Harness, intent: &str, code: &str, at: i64) -> ManageBatch {
    let denied = h.fact(
        intent,
        OrderEvent::PreflightDenied {
            reason: format!(r#"{{"reason":"{code}","detail":"d-7 test"}}"#),
        },
        at,
    );
    h.exec(&[denied])
}

/// D-7: the batch's one escalation, `REISSUE_BACKOFF` "`code` `count` times in
/// a row".
fn assert_escalated(batch: &ManageBatch, code: &str, count: u32) {
    let found = details(batch);
    assert!(
        found.len() == 1
            && found[0].0 == HoldReason::ReissueBackoff
            && found[0]
                .1
                .starts_with(&format!("{code} {count} times in a row")),
        "{found:?}"
    );
}

/// FIX-1029 (KR-PAPER-1 006280 · 000080, 10-26–28): a repeated refusal's escalation states why —
/// the refuser's own words (preflight's `detail`, a venue's `msg`) end the `REISSUE_BACKOFF` text,
/// whose head (`<CODE> <n> times in a row`) reads as before.
#[test]
fn a_repeated_refusal_states_the_refusers_words() {
    let (mut h, _lot) = parity();
    h.account().order_capable = false;
    let code = "ORDER_CAPABILITY_DOWN";
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    refuse_as(&mut h, &first, code, at + 1);
    let t2 = at + 2 * NS;
    let second = intent_of(&only_plan(&h.mark(INSTRUMENT, t2, 1_389)).1);
    let found = details(&refuse_as(&mut h, &second, code, t2 + 1));
    assert!(
        found.len() == 1
            && found[0].0 == HoldReason::ReissueBackoff
            && found[0]
                .1
                .starts_with("ORDER_CAPABILITY_DOWN 2 times in a row")
            && found[0].1.ends_with("or later; refused: d-7 test"),
        "{found:?}"
    );
}

/// D-7 (lead 46 2026-10-13): a refusal is counted on its own axis. Broker
/// truth lapsing and coming back between `ORDER_CAPABILITY_DOWN` refusals is
/// not what they were about: the count runs on (1 s → 2 s → 4 s), the wait
/// stands, and each repeat is escalated once — the holds inside its wait
/// record nothing more.
#[test]
fn capability_refusals_count_in_a_row_whatever_the_truth_said() {
    let (mut h, lot) = parity();
    h.account().order_capable = false;
    let code = "ORDER_CAPABILITY_DOWN";
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let refused = refuse_as(&mut h, &first, code, at + 1);
    assert!(
        held(&refused).is_empty(),
        "the first refusal: not escalated"
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 1 + NS));

    // Truth lapsed when the second goes out: still the second in a row.
    h.instrument(INSTRUMENT).truth_fresh = false;
    let t2 = at + 2 * NS;
    let second = intent_of(&only_plan(&h.mark(INSTRUMENT, t2, 1_389)).1);
    assert_escalated(&refuse_as(&mut h, &second, code, t2 + 1), code, 2);
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(t2 + 1 + 2 * NS)
    );

    // Truth restored inside the wait: the wait stands, nothing is recorded.
    h.instrument(INSTRUMENT).truth_fresh = true;
    let quiet = h.mark(INSTRUMENT, t2 + NS, 1_388);
    assert!(
        plans(&quiet).is_empty() && held(&quiet).is_empty(),
        "{quiet:?}"
    );

    let t3 = t2 + 3 * NS;
    let third = intent_of(&only_plan(&h.mark(INSTRUMENT, t3, 1_387)).1);
    assert_escalated(&refuse_as(&mut h, &third, code, t3 + 1), code, 3);
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(t3 + 1 + 4 * NS)
    );
    let quiet = h.clock(t3 + 2 * NS);
    assert!(
        plans(&quiet).is_empty() && held(&quiet).is_empty(),
        "{quiet:?}"
    );
}

/// D-7: an `ORDER_CAPABILITY_DOWN` refusal waits on the venue, and the venue
/// taking orders again ends the wait at once — the next price sells, its
/// count gone with it.
#[test]
fn a_capability_refusal_is_issued_again_as_soon_as_the_venue_takes_orders() {
    let (mut h, lot) = parity();
    h.account().order_capable = false;
    let code = "ORDER_CAPABILITY_DOWN";
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    refuse_as(&mut h, &first, code, at + 1);
    let t2 = at + 2 * NS;
    let second = intent_of(&only_plan(&h.mark(INSTRUMENT, t2, 1_389)).1);
    refuse_as(&mut h, &second, code, t2 + 1);
    assert!(plans(&h.mark(INSTRUMENT, t2 + NS / 2, 1_388)).is_empty());

    h.account().order_capable = true;
    let restored = h.mark(INSTRUMENT, t2 + NS, 1_387);
    assert_eq!(
        sell(&only_plan(&restored).1),
        (Purpose::ProtectiveExit, 100, None),
        "inside the 2 s wait: issued at once"
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);
}

/// D-7: a refusal on broker truth (`POSITION_TRUTH_MISSING`) ends when the
/// truth is restored — the next price sells inside the wait.
#[test]
fn a_position_truth_refusal_is_issued_again_when_the_truth_is_restored() {
    let (mut h, lot) = parity();
    h.instrument(INSTRUMENT).truth_fresh = false;
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    refuse_as(&mut h, &first, "POSITION_TRUTH_MISSING", at + 1);
    assert!(plans(&h.mark(INSTRUMENT, at + NS / 4, 1_389)).is_empty());
    h.instrument(INSTRUMENT).truth_fresh = true;
    let restored = h.mark(INSTRUMENT, at + NS / 2, 1_388);
    assert_eq!(
        sell(&only_plan(&restored).1),
        (Purpose::ProtectiveExit, 100, None)
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);
}

/// D-7: a `SESSION_CLOSED` refusal waits on the session, and its phase
/// changing ends the wait at once: refused in the last second of KR
/// continuous trading, the sell goes on the first price of the closing
/// call, inside its wait; refused in the call's last second, it waits out
/// the close (no matching, held `SESSION_CLOSED`) and goes on the next
/// open's first price.
#[test]
fn a_session_closed_refusal_is_issued_again_on_the_first_tick_of_the_next_phase() {
    let (mut h, lot) = parity();
    let code = "SESSION_CLOSED";
    let at = h.at(0, "15:19:59") + NS * 6 / 10;
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    refuse_as(&mut h, &first, code, at + 1);
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 1 + NS));
    assert!(
        plans(&h.mark(INSTRUMENT, at + NS / 4, 1_389)).is_empty(),
        "the same phase: held"
    );
    let call = h.at(0, "15:20:00") + NS / 10;
    assert!(call < at + 1 + NS, "inside the wait");
    let second = only_plan(&h.mark(INSTRUMENT, call, 1_388)).1;
    assert_eq!(
        sell(&second),
        (Purpose::ProtectiveExit, 100, None),
        "the closing call's first price"
    );

    let late = h.at(0, "15:29:59") + NS * 6 / 10;
    refuse_as(&mut h, &intent_of(&second), code, late);
    let closed = h.mark(INSTRUMENT, h.at(0, "15:30:01"), 1_387);
    assert!(plans(&closed).is_empty(), "no matching after 15:30");
    let open = h.mark(INSTRUMENT, h.at(1, "09:00:00") + NS / 10, 1_386);
    assert_eq!(
        sell(&only_plan(&open).1),
        (Purpose::ProtectiveExit, 100, None),
        "the next open's first price"
    );
}

/// D-7: kill, mode approval and buying power never hold a protective sell —
/// a refusal on one is a contract breach, recorded at each refusal
/// (`PROTECTIVE_SELL_GATE_BREACH`), and waited out like the rest.
#[test]
fn a_protective_sell_refused_by_a_gate_that_never_holds_one_is_a_recorded_breach() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let refused = refuse_as(&mut h, &first, "KILL_ENGAGED", at + 1);
    let found = details(&refused);
    assert!(
        found.len() == 1
            && found[0].0 == HoldReason::ProtectiveSellGateBreach
            && found[0].1.starts_with("KILL_ENGAGED: a protective sell"),
        "{found:?}"
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 1 + NS));
    let t2 = at + 2 * NS;
    let second = intent_of(&only_plan(&h.mark(INSTRUMENT, t2, 1_389)).1);
    // Preflight's deny code, not its check's name (`BUYING_POWER`), which no
    // refusal carries.
    let again = details(&refuse_as(
        &mut h,
        &second,
        "INSUFFICIENT_BUYING_POWER",
        t2 + 1,
    ));
    assert!(
        again
            .iter()
            .any(|(reason, _)| *reason == HoldReason::ProtectiveSellGateBreach),
        "recorded at each refusal: {again:?}"
    );
}

/// IN-0064 (lead 46): a protective sell refused while it could not physically
/// execute — a VI single-price call in force, a mark at the 하한가 — records
/// `FAILED_TO_EXECUTE_PROTECTION` once (the lock and the refusal), invents no
/// fill, and is issued again on the first price after the lock clears, not
/// after its backoff.
#[test]
fn a_protective_sell_refused_under_a_lock_is_recorded_and_issued_again_when_it_clears() {
    let refuse = |h: &mut Harness, intent: &str, at: i64| {
        let denied = h.fact(
            intent,
            OrderEvent::PreflightDenied {
                reason: "ORDER_CAPABILITY_DOWN".to_owned(),
            },
            at,
        );
        h.exec(&[denied])
    };
    let failed = |batch: &ManageBatch| {
        details(batch)
            .into_iter()
            .filter(|(reason, _)| *reason == HoldReason::FailedToExecuteProtection)
            .map(|(_, detail)| detail)
            .collect::<Vec<_>>()
    };

    // A VI single-price call.
    let (mut h, lot) = parity();
    h.instrument(INSTRUMENT).vi = ViState::Active;
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let refused = refuse(&mut h, &first, at + 1);
    let recorded = failed(&refused);
    assert_eq!(recorded.len(), 1, "{:?}", refused.outputs);
    assert!(
        recorded[0].starts_with("VI_SINGLE_PRICE: ORDER_CAPABILITY_DOWN"),
        "{recorded:?}"
    );
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Open,
        "no fill invented"
    );
    assert!(
        plans(&h.mark(INSTRUMENT, at + NS / 4, 1_389)).is_empty(),
        "still in the call"
    );
    h.instrument(INSTRUMENT).vi = ViState::Clear {
        last_active_ns: Some(at + NS / 2),
    };
    let cleared = h.mark(INSTRUMENT, at + NS / 2, 1_388);
    assert_eq!(
        sell(&only_plan(&cleared).1),
        (Purpose::ProtectiveExit, 100, None),
        "issued again on the first price after the call, inside the backoff"
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);

    // A mark at the 하한가.
    let (mut h, lot) = parity();
    h.instrument(INSTRUMENT).price_band = Ok(stock_execution::PriceBand {
        lower: price(1_390),
        upper: price(2_600),
    });
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    let refused = refuse(&mut h, &first, at + 1);
    let recorded = failed(&refused);
    assert_eq!(recorded.len(), 1, "{:?}", refused.outputs);
    assert!(
        recorded[0].starts_with("LOWER_LIMIT_LOCK: ORDER_CAPABILITY_DOWN"),
        "{recorded:?}"
    );
    let off = h.mark(INSTRUMENT, at + NS / 2, 1_391);
    assert_eq!(
        sell(&only_plan(&off).1),
        (Purpose::ProtectiveExit, 100, None),
        "off the limit: issued again at once"
    );
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), None);
}

/// What execd records for Toss's 409 on a sell while a buy of the account works on
/// the symbol (`broker_rejection`, `service/durable/chain.rs`; STAGE-BOUNDARIES §9-4).
const TOSS_OPPOSITE_PENDING: &str = r#"{"venue":"TOSS","class":"MARKET_STATE","refusal":"OPPOSITE_ORDER_PENDING","code":"opposite-pending-order-exists","msg":""}"#;
/// What execd records for a KIS paper venue's permanent reject of a sell.
const KIS_PAPER_PERMANENT: &str = r#"{"venue":"KIS_PAPER","class":"PERMANENT_REJECT","refusal":"PERMANENT_REJECT","code":"APBK0000","msg":"fixture"}"#;
/// What execd records for a sell it never got out — every send withdrawn behind the
/// buy cancels it waits for, until the resend window closed (`BROKER_RESEND_WINDOW_NS`).
const NOT_SENT_IN_WINDOW: &str = r#"{"venue":"TOSS","class":"NOT_SENT","refusal":"NOT_SENT","code":"NOT_SENT","msg":"every send was withdrawn before it left, until the resend window closed"}"#;

/// What Toss's fill poll records for an order it had accepted and the row then states
/// `REJECTED`, nothing filled (`toss_venue.rs`): the class is generic, the `code` the broker's
/// order id — no refusal code.
const TOSS_ROW_REJECTED: &str =
    r#"{"venue":"TOSS","class":"PERMANENT_REJECT","refusal":"ROW_REJECTED","code":"T-ORDER-1"}"#;
/// What a restart records for Toss's 409 from the send attempt's row (`chain.rs`, `RECORDED`):
/// the refusal is in the message's prefix, the code Toss's own.
const RECORDED_OPPOSITE_PENDING: &str = r#"{"venue":"TOSS","class":"RECORDED","refusal":"RECORDED","code":"opposite-pending-order-exists","msg":"[OPPOSITE_ORDER_PENDING] an opposite order is pending"}"#;
/// What a restart records for a KIS paper venue's permanent reject from the attempt's row.
const RECORDED_KIS_PERMANENT: &str = r#"{"venue":"KIS_PAPER","class":"RECORDED","refusal":"RECORDED","code":"APBK0000","msg":"[PERMANENT_REJECT] fixture"}"#;
/// What execd records for an order the venue cannot express (`chain.rs`, a `PreflightDenied`
/// of the venue's capability).
const VENUE_PAYLOAD_DENIED: &str = r#"{"check":"VENUE_CAPABILITY","reason":"VENUE_PAYLOAD_UNBUILDABLE","detail":"fixture","escalate":true}"#;
/// What execd records for an exit over Toss's per-order maximum (`422 max-order-amount-exceeded`,
/// ₩30억): a permanent reject under the venue's own code.
const TOSS_MAX_AMOUNT: &str = r#"{"venue":"TOSS","class":"PERMANENT_REJECT","refusal":"PERMANENT_REJECT","code":"MAX_ORDER_AMOUNT_EXCEEDED","msg":"maximum order amount exceeded"}"#;
/// What execd records for a person's sell the venue did not send beside a `BUY` a person placed
/// (safety audit #6 LOW-2, `toss_venue`: only the system's protective exit cancels that `BUY`).
const TOSS_BUY_KEPT: &str = r#"{"venue":"TOSS","class":"MARKET_STATE","refusal":"OPPOSITE_ORDER_PENDING","code":"OPPOSITE_BUY_KEPT","msg":"a person's SELL never cancels a BUY a person placed"}"#;
/// The same refusal as a restart records it from the attempt's row.
const RECORDED_MAX_AMOUNT: &str = r#"{"venue":"TOSS","class":"RECORDED","refusal":"RECORDED","code":"MAX_ORDER_AMOUNT_EXCEEDED","msg":"[PERMANENT_REJECT] maximum order amount exceeded"}"#;

/// A sell rejected by the broker as execd records it (`rejection`).
fn reject_as(h: &mut Harness, intent: &str, rejection: &str, at: i64) -> ManageBatch {
    let rejected = h.fact(
        intent,
        OrderEvent::Rejected {
            reason: rejection.to_owned(),
        },
        at,
    );
    h.exec(&[rejected])
}

/// A sell denied before it left as execd records it (`deny`).
fn deny_as(h: &mut Harness, intent: &str, deny: &str, at: i64) -> ManageBatch {
    let denied = h.fact(
        intent,
        OrderEvent::PreflightDenied {
            reason: deny.to_owned(),
        },
        at,
    );
    h.exec(&[denied])
}

/// §9 X1 (lead 6e 10-14): a protective sell the broker rejected — Toss's 409
/// `OPPOSITE_ORDER_PENDING` (execd cancels the buy it placed and tells an operator), a
/// KIS paper venue's reject, or a send execd never got out in its resend window
/// (`NOT_SENT`) — is handed back to the lot and issued again as a new intent after the
/// backoff; a repeat is escalated under the refusal's code, read from the record execd
/// keeps (`{"venue", "class", "refusal", "code", "msg"}`), never as the whole record.
#[test]
fn a_protective_sell_the_broker_rejected_is_issued_again_under_its_code() {
    type Refuse = fn(&mut Harness, &str, &str, i64) -> ManageBatch;
    // Audit #3 LOW-1: every record shape execd keeps, read under its specific code — a
    // permanent reject's venue code under its class (84 10-15: the head a registered word), the
    // refusal a restart's RECORDED row names, a fill poll's ROW_REJECTED (whose `code` is an
    // order id), a venue capability's PreflightDenied.
    let cases: [(Refuse, &str, &str); 7] = [
        (reject_as, TOSS_OPPOSITE_PENDING, "OPPOSITE_ORDER_PENDING"),
        (reject_as, KIS_PAPER_PERMANENT, "PERMANENT_REJECT: APBK0000"),
        (reject_as, NOT_SENT_IN_WINDOW, "NOT_SENT"),
        (reject_as, TOSS_ROW_REJECTED, "ROW_REJECTED"),
        (
            reject_as,
            RECORDED_OPPOSITE_PENDING,
            "OPPOSITE_ORDER_PENDING",
        ),
        (
            reject_as,
            RECORDED_KIS_PERMANENT,
            "PERMANENT_REJECT: APBK0000",
        ),
        (deny_as, VENUE_PAYLOAD_DENIED, "VENUE_PAYLOAD_UNBUILDABLE"),
    ];
    for (refuse, rejection, code) in cases {
        let (mut h, lot) = parity();
        let at = h.at(0, "10:00:00");
        let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
        refuse(&mut h, &first, rejection, at + 1);
        assert_eq!(
            h.state(&lot).phase(),
            PositionPhase::Open,
            "{code}: the shares are back on the lot"
        );
        assert_eq!(
            h.lot(&lot).memory().reissue_after_ns(),
            Some(at + 1 + NS),
            "{code}"
        );
        let second = intent_of(&only_plan(&h.mark(INSTRUMENT, at + 2 * NS, 1_388)).1);
        assert_ne!(second, first, "{code}: the exit goes again as a new intent");
        let repeated = refuse(&mut h, &second, rejection, at + 2 * NS + 1);
        assert_escalated(&repeated, code, 2);
        let third = h.mark(INSTRUMENT, at + 5 * NS, 1_386);
        assert_eq!(
            sell(&only_plan(&third).1),
            (Purpose::ProtectiveExit, 100, None),
            "{code}"
        );
    }
}

/// Audit #3 LOW-1: an exit over Toss's per-order maximum (₩30억) is refused under the venue's own
/// code, `MAX_ORDER_AMOUNT_EXCEEDED` — live or as a restart records it — and the same exit would
/// be refused the same way, so it is parked: escalated once (`FAILED_TO_EXECUTE_PROTECTION` under
/// the code), and no protective sell is planned again on any mark, clock, deadline or later day.
/// A person's protective command lifts it (and goes); so does a change of the lot's shares.
#[test]
fn an_exit_over_the_venues_per_order_maximum_is_parked_until_a_person_acts() {
    for record in [TOSS_MAX_AMOUNT, RECORDED_MAX_AMOUNT] {
        let (mut h, lot) = parity();
        let at = h.at(0, "10:00:00");
        let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
        let refused = reject_as(&mut h, &first, record, at + 1);
        let escalated: Vec<(HoldReason, String)> = details(&refused)
            .into_iter()
            .filter(|(reason, _)| *reason == HoldReason::FailedToExecuteProtection)
            .collect();
        assert_eq!(escalated.len(), 1, "{record}: {:?}", refused.outputs);
        assert!(
            escalated[0].1.starts_with("MAX_ORDER_AMOUNT_EXCEEDED: "),
            "{}",
            escalated[0].1
        );
        assert_eq!(
            h.state(&lot).phase(),
            PositionPhase::Open,
            "the shares are back"
        );
        for later in [
            h.mark(INSTRUMENT, at + 2 * NS, 1_388),
            h.clock(at + 120 * NS),
            h.mark(INSTRUMENT, at + 600 * NS, 1_380),
            h.mark(INSTRUMENT, h.at(1, "09:00:05"), 1_375),
        ] {
            assert!(
                plans(&later).is_empty(),
                "{record}: parked, {:?}",
                later.outputs
            );
            assert!(
                details(&later)
                    .iter()
                    .all(|(reason, _)| *reason != HoldReason::FailedToExecuteProtection),
                "{record}: escalated once"
            );
        }
        let request = ProtectRequest {
            command_id: "cmd-split".to_owned(),
            position_id: lot.position_id.clone(),
            quantity: shares(100),
            expires_at_ns: h.at(1, "09:05:00"),
            sell: None,
        };
        let acted = h.protect(&request, h.at(1, "09:00:06"));
        assert_eq!(
            sell(&only_plan(&acted).1),
            (Purpose::ProtectiveExit, 100, None),
            "{record}: a person's command lifts the park"
        );
    }
}

/// §9 X1 (lead 6e 10-14): a buy the system did not place (the owner's, in the Toss app)
/// makes Toss refuse the protective sell on every attempt, and execd cancels only the
/// orders it placed. The sell is planned again on a bounded cadence, never in a tight
/// loop: each wait doubles from `REISSUE_BACKOFF_BASE_MS` to `REISSUE_BACKOFF_CAP_MS` and
/// holds every price inside it, and each repeat is escalated once (`REISSUE_BACKOFF`,
/// the desk's escalation row) under `OPPOSITE_ORDER_PENDING`.
#[test]
fn a_sell_the_broker_refuses_on_every_attempt_is_planned_again_at_a_bounded_cadence() {
    let cap = i64::from(stock_host::composition::manage::REISSUE_BACKOFF_CAP_MS) * 1_000_000;
    let (mut h, lot) = parity();
    let mut now = h.at(0, "10:00:00");
    let mut mark = 1_390;
    let mut intent = intent_of(&only_plan(&h.mark(INSTRUMENT, now, mark)).1);
    let mut waits = Vec::new();
    for attempt in 1..=9_u32 {
        let refused = reject_as(&mut h, &intent, TOSS_OPPOSITE_PENDING, now + 1);
        if attempt > 1 {
            assert_escalated(&refused, "OPPOSITE_ORDER_PENDING", attempt);
        }
        let wait = (NS << (attempt - 1).min(6)).min(cap);
        waits.push(wait / NS);
        let until = now + 1 + wait;
        assert_eq!(
            h.lot(&lot).memory().reissue_after_ns(),
            Some(until),
            "attempt {attempt}: 1 s doubling to the cap"
        );
        mark -= 1;
        assert!(
            plans(&h.mark(INSTRUMENT, until - 1, mark)).is_empty(),
            "attempt {attempt}: no sell inside its wait"
        );
        now = until;
        mark -= 1;
        intent = intent_of(&only_plan(&h.mark(INSTRUMENT, now, mark)).1);
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60], "seconds");
}

#[test]
fn a_protective_exit_after_the_closing_auction_waits_for_the_next_open() {
    let (mut h, lot) = parity();
    let late = h.mark(INSTRUMENT, h.at(0, "15:35:00"), 1_390);
    assert!(
        plans(&late).is_empty(),
        "no matching between 15:30 and 15:40"
    );
    assert_eq!(h.state(&lot).protection_due_ns(), None);
    let open = h.mark(INSTRUMENT, h.at(1, "09:00:05"), 1_385);
    assert_eq!(only_plan(&open).0, Cause::Rule(Rule::ProtectiveStop));
}

#[test]
fn a_deadline_missed_after_the_closing_auction_fires_at_the_next_open() {
    let (mut h, lot) = parity();
    h.mark_quality = Quality::Stale;
    let at = h.at(0, "15:29:59");
    h.mark(INSTRUMENT, at, 1_390);
    assert_eq!(h.state(&lot).protection_due_ns(), Some(at + NS));
    let closed = h.clock(h.at(0, "15:30:01"));
    assert!(plans(&closed).is_empty(), "no matching after 15:30");
    assert_eq!(
        h.state(&lot).protection_due_ns(),
        Some(at + NS),
        "still pending"
    );
    let open = h.clock(h.at(1, "09:00:01"));
    let (cause, plan) = only_plan(&open);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

// ── audit round 1: data that cannot arm the deadline (S2-3) ────────────────

#[test]
fn a_breach_seen_through_conflicted_data_arms_nothing() {
    let (mut h, lot) = parity();
    h.mark_quality = Quality::Conflicted;
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert!(plans(&breach).is_empty());
    assert_eq!(h.state(&lot).protection_due_ns(), None);
    assert!(
        plans(&h.clock(at + 2 * NS)).is_empty(),
        "no forced exit a second later"
    );

    let (mut h, lot) = parity();
    let bar = h.bar_with(BarSpec {
        quality: Quality::Conflicted,
        ..BarSpec::at(0, 1, BREACH_BAR)
    });
    assert!(plans(&bar).is_empty());
    assert_eq!(h.state(&lot).protection_due_ns(), None);
}

// ── audit round 1: restore and reconcile escalations (S3) ──────────────────

#[test]
fn a_closed_lot_restores_without_its_package() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let exit = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    h.submit(&exit, at + 1);
    h.fill(&exit, "fill-out", 100, 1_390, at + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    let snapshot = h.manage.snapshot().expect("snapshot");
    let restored =
        ManageRuntime::restore([&*FIXTURE], snapshot).expect("a closed lot needs no package");
    assert_eq!(
        restored
            .lot(&lot.position_id)
            .map(|restored| restored.state().phase()),
        Some(PositionPhase::Closed)
    );
}

/// FIX-1025 A10 (정민님 2026-10-25; lead decision (a)): an answer the order-level books cannot
/// state is no hold of ours — the lot stays as it was, its buy is read again
/// (`ManageRuntime::stuck_buy_intents`), and the broker's holding row restates its shares and
/// cost at its next guarded answer. No `RECONCILE_UNREPRESENTABLE`.
#[test]
fn an_unrepresentable_reconcile_is_read_again_not_escalated() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("UNPRICED"));
    let at = h.at(0, "09:00:02");
    h.submit(&lot.entry, at);
    h.fill(&lot.entry, "fill-first", 60, 1_500, at);
    let lost = h.fact(
        &lot.entry,
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_owned(),
        },
        at,
    );
    h.exec(&[lost]);
    // More shares bought, and no average price for them.
    let answer = h.fact(
        &lot.entry,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: None,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        h.at(0, "09:10:00"),
    );
    let batch = h.exec(std::slice::from_ref(&answer));
    // SB-50: the lot holds 60 confirmed shares, so the entry's lost answer
    // left it open with the entry unknown; an answer it cannot state leaves
    // it so — read again, not held.
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert!(h.state(&lot).has_unknown_buy());
    assert!(held(&batch).is_empty(), "{:?}", batch.outputs);
    assert_eq!(h.manage.stuck_buy_intents(), vec![lot.entry.clone()]);
    // The same answer again holds nothing either.
    let again = ExecutionFact {
        causal_seq: answer.causal_seq + 1,
        event_id: "ev-again".to_owned(),
        ..answer
    };
    h.causal = again.causal_seq;
    assert!(held(&h.exec(&[again])).is_empty());
}

// ── audit round 1: the durable lot ledger (S1-3) ────────────────────────────

#[test]
fn a_lot_ahead_of_its_durable_ledger_sells_only_what_the_ledger_holds() {
    let (mut h, lot) = parity();
    h.pin_ledger(&lot, 60);
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let (_, plan) = only_plan(&breach);
    assert_eq!(
        sell(&plan),
        (Purpose::ProtectiveExit, 60, None),
        "never above the ledger"
    );
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::LedgerBehind
        )]
    );
    assert_eq!(
        details(&breach),
        vec![(
            HoldReason::LedgerBehind,
            "the lot holds 100 shares, the durable lot ledger 60".to_owned()
        )]
    );
    let exit = intent_of(&plan);
    h.submit(&exit, at + 1);
    h.fill(&exit, "fill-ledger", 60, 1_390, at + 1);
    h.pin_ledger(&lot, 0);
    assert_eq!(h.state(&lot).qty(), shares(40));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);

    // Nothing left the host lets it sell: held, and escalated only once.
    let again = h.mark(INSTRUMENT, at + NS, 1_389);
    assert!(again.outputs.is_empty(), "the same episode");
    assert!(
        plans(&h.clock(at + 3 * NS)).is_empty(),
        "the deadline waits for the ledger"
    );
    assert!(h.state(&lot).protection_due_ns().is_some());

    // The ledger catches up: the deadline sells the rest.
    h.pin_ledger(&lot, 40);
    let caught_up = h.clock(at + 4 * NS);
    let (cause, plan) = only_plan(&caught_up);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 40, None));
    assert!(held(&caught_up).is_empty());
}

/// ③.42's whole-lot exit waits for the ledger (g20d); a person's priced `REDUCE` the ledger
/// covers goes (K3: no table emits `GIVEBACK` or `TAKE_PROFIT_1`).
#[test]
fn a_discretionary_exit_waits_for_the_durable_ledger_and_a_persons_reduce_it_covers_does_not() {
    let (mut h, lot) = reverse_lot("LEDGER_REV");
    h.pin_ledger(&lot, 60);
    let reverse = h.bar_with(reverse_bar(0, 1));
    assert!(plans(&reverse).is_empty());
    assert_eq!(
        held(&reverse),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ReverseSignal),
            HoldReason::LedgerBehind
        )]
    );

    let (mut h, lot) = parity();
    h.pin_ledger(&lot, 60);
    let at = h.at(0, "09:30:00");
    let request = ProtectRequest {
        command_id: "cmd-limit".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: Some(price(1_600)),
            tif: TimeInForce::Day,
        }),
    };
    assert_eq!(
        sell(&only_plan(&h.protect(&request, at)).1),
        (Purpose::ProtectiveExit, 30, Some(1_600)),
        "30 of the 60 the ledger holds"
    );
}

// ── lead round / FIX-1025 A10: one lot's contradiction is that lot's stated fault alone ──

/// FIX-1025 A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): a fill that comes after
/// the lot closed is dropped and stated as that lot's fault (`GATE_DECISION_FAULT`), never a freeze
/// — the other lot's fact in the same batch applies, its exit still goes, and a reconciliation
/// that agrees with the closed books holds nothing.
#[test]
fn a_fill_after_a_lot_closed_is_that_lots_stated_fault_alone() {
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("RACEA"));
    let b = h.open(
        &CANONICAL,
        Open {
            instrument: OTHER,
            ..Open::parity("RACEB")
        },
    );
    let at = h.at(0, "09:00:02");
    h.submit(&a.entry, at);
    h.fill(&a.entry, "fill-a-part", 60, 1_500, at);
    h.submit(&b.entry, at);
    // A breaches: its exit sells the 60, the remainder is withdrawn, and the
    // lot closes.
    let t = h.at(0, "10:00:00");
    let exit = intent_of(&only_plan(&h.mark(INSTRUMENT, t, 1_390)).1);
    let facts = [
        h.fact(&a.entry, OrderEvent::CancelRequested, t + 1),
        h.fact(
            &a.entry,
            OrderEvent::CancelAck {
                cancelled_qty: shares(40),
            },
            t + 1,
        ),
    ];
    h.exec(&facts);
    h.submit(&exit, t + 2);
    h.fill(&exit, "fill-a-out", 60, 1_390, t + 2);
    assert_eq!(h.state(&a).phase(), PositionPhase::Closed);

    // The venue filled the remainder before the cancel took: execd reports it
    // after the lot closed, in the same batch as B's entry fill.
    h.orders.get_mut(&a.entry).expect("order").cancelled = 0;
    let raced = h.fill_fact(&a.entry, "fill-a-raced", 40, 1_500, t + 3);
    let b_fill = h.fill_fact(&b.entry, "fill-b", 100, 1_500, t + 3);
    let batch = h.exec(&[raced, b_fill]);
    assert_eq!(
        h.state(&a).phase(),
        PositionPhase::Closed,
        "the lot keeps its books"
    );
    assert_eq!(h.state(&a).qty(), shares(0));
    assert_eq!(
        h.state(&b).qty(),
        shares(100),
        "the other lot's fact applied"
    );
    assert!(!batch.links.is_empty(), "B's fill links went out");
    assert_eq!(
        held(&batch),
        vec![(
            a.position_id.clone(),
            Cause::Execution,
            HoldReason::DecisionFault
        )]
    );
    assert_eq!(
        details(&batch),
        vec![(
            HoldReason::DecisionFault,
            format!(
                "FILL of {} (ev-{}) dropped, the broker's holding restates the lot: the lot \
                 closed before it",
                a.entry,
                h.causal - 1
            )
        )]
    );
    assert!(!h.lot(&a).memory().contradicted(), "no freeze");
    assert!(
        h.lot(&a).memory().deferred().is_empty(),
        "nothing held back"
    );
    assert_eq!(
        h.lot(&a).applied_cursor(),
        h.causal - 1,
        "the cursor moved past it"
    );
    let b_exit = h.mark(OTHER, t + 5 * NS, 1_390);
    assert_eq!(
        sell(&only_plan(&b_exit).1),
        (Purpose::ProtectiveExit, 100, None),
        "and B's exit still goes out"
    );

    // The broker's own answer about A's entry agrees with the closed books: nothing is held.
    let answer = h.reconcile(
        &a.entry,
        OrderState::Cancelled,
        &[("fill-a-part", 60, 1_500)],
        40,
        t + 6 * NS,
    );
    let agreed = h.exec(&answer);
    assert!(!h.lot(&a).memory().contradicted());
    assert!(held(&agreed).is_empty(), "{:?}", agreed.outputs);
}

/// FIX-1025 A10: a move held back while the lot's truth was unknown that comes after the lot
/// closed is that lot's stated fault (`GATE_DECISION_FAULT`) — not a freeze, not a refused call.
#[test]
fn a_late_held_back_move_after_the_lot_closed_is_a_stated_fault_not_a_refused_call() {
    let (mut h, lot, exit) = withdrawn_entry_then_lost_exit();
    let t = h.at(0, "10:00:02");
    let ack = h.fact(
        &lot.entry,
        OrderEvent::CancelAck {
            cancelled_qty: shares(40),
        },
        t,
    );
    h.orders.get_mut(&lot.entry).expect("order").cancelled = 0;
    let raced = h.fill_fact(&lot.entry, "fill-raced", 40, 1_500, t);
    h.exec(&[ack, raced]);
    let answer = h.reconcile(
        &exit,
        OrderState::Filled,
        &[("fill-x", 60, 1_390)],
        0,
        h.at(0, "10:00:03"),
    );
    let batch = h.exec(&answer);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    assert!(batch.outputs.contains(&ManageOutput::Closed {
        position_id: lot.position_id.clone()
    }));
    assert_eq!(
        held(&batch),
        vec![(
            lot.position_id.clone(),
            Cause::Execution,
            HoldReason::DecisionFault
        )],
        "stated, not refused"
    );
    assert!(!h.lot(&lot).memory().contradicted(), "no freeze");
    h.assert_tape();
}

/// The parity lot with a cancel acknowledgement for an entry that filled
/// whole: its books cannot take it.
fn contradicted(h: &mut Harness, lot: &Lot, at: i64) -> ManageBatch {
    let ack = h.fact(
        &lot.entry,
        OrderEvent::CancelAck {
            cancelled_qty: shares(40),
        },
        at,
    );
    h.exec(&[ack])
}

/// The broker's own answer about the parity lot's entry: what its books say.
fn consistent_entry(h: &mut Harness, lot: &Lot, at: i64) -> ManageBatch {
    let fill = format!("fill-{}", lot.entry);
    let answer = h.reconcile(
        &lot.entry,
        OrderState::Filled,
        &[(fill.as_str(), 100, 1_500)],
        0,
        at,
    );
    h.exec(&answer)
}

/// FIX-1025 A10 (정민님 2026-10-25; lead decision (a) — "our own ledger never blocks"): a fact the
/// lot's books cannot take is dropped and stated (`GATE_DECISION_FAULT`, the fact named first),
/// and the lot is not frozen: its books stay, nothing is held back, the kill latches at once, a
/// breach sells the whole lot protectively, and the broker's agreeing answer holds nothing.
#[test]
fn a_fact_a_lots_books_cannot_take_is_a_stated_fault_and_the_lot_trades_on() {
    let (mut h, lot) = parity();
    let t = h.at(0, "10:00:00");
    let refused = contradicted(&mut h, &lot, t);
    assert_eq!(h.state(&lot).qty(), shares(100), "the lot keeps its books");
    assert_eq!(
        held(&refused),
        vec![(
            lot.position_id.clone(),
            Cause::Execution,
            HoldReason::DecisionFault
        )]
    );
    let (_, detail) = &details(&refused)[0];
    assert!(
        detail.starts_with(&format!("CANCEL_ACK of {}", lot.entry)),
        "{detail}"
    );
    assert!(!h.lot(&lot).memory().contradicted(), "no freeze");
    assert!(
        h.lot(&lot).memory().deferred().is_empty(),
        "nothing held back"
    );
    // The kill's latch is taken at once.
    h.kill(t + NS / 2);
    assert_eq!(h.state(&lot).kill(), KillState::Engaged);
    let breach = h.mark(INSTRUMENT, t + NS, 1_390);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));

    // The broker's own answer about the entry agrees with the books: nothing is held, and the
    // protective sell already decided keeps working.
    let at = h.at(0, "10:30:03");
    let agreed = consistent_entry(&mut h, &lot, at);
    assert!(held(&agreed).is_empty(), "{:?}", agreed.outputs);
    let resumed = h.mark(INSTRUMENT, h.at(0, "10:30:04"), 1_390);
    assert!(
        plans(&resumed).is_empty(),
        "the protective sell decided before works: {:?}",
        resumed.outputs
    );
}

/// FIX-1025 A10: a lot with a stated fault of its books sells like any other — no more than the
/// broker holds of it (`AccountGates::sell_ceilings`): 60 of the books' 100, and one the broker
/// holds none of is held `BROKER_HOLDING_SHORT` (no `LOT_CONTRADICTION` of a frozen lot), never
/// sent.
#[test]
fn a_lot_with_a_stated_fault_sells_no_more_than_the_broker_holds() {
    for (broker, want) in [(60, Some(60)), (0, None)] {
        let (mut h, lot) = parity();
        let t = h.at(0, "10:00:00");
        contradicted(&mut h, &lot, t);
        let lot_id = h.lot(&lot).lot_id().as_str().to_owned();
        h.account().sell_ceilings.insert(lot_id, shares(broker));
        let breach = h.mark(INSTRUMENT, t + NS, 1_390);
        match want {
            Some(qty) => {
                let (cause, plan) = only_plan(&breach);
                assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
                assert_eq!(sell(&plan), (Purpose::ProtectiveExit, qty, None));
            }
            None => {
                assert!(plans(&breach).is_empty(), "{:?}", breach.outputs);
                assert_eq!(
                    held(&breach),
                    vec![(
                        lot.position_id.clone(),
                        Cause::Rule(Rule::ProtectiveStop),
                        HoldReason::BrokerHoldingShort
                    )],
                    "{:?}",
                    breach.outputs
                );
            }
        }
    }
}

/// FIX-1025 A10 (정민님 2026-10-25: the broker's holding is the answer): any lot's protective sell
/// asks for no more than the broker holds of it (`AccountGates::sell_ceilings`, the runner's from
/// the broker's holding less the pair's other lots) — 60 of the books' 100 — and one the broker
/// holds none of is held `BROKER_HOLDING_SHORT`, never sent and never read as a capital action's.
#[test]
fn a_lots_stop_sells_no_more_than_the_broker_holds() {
    for (broker, want) in [(60, Some(60)), (0, None)] {
        let (mut h, lot) = parity();
        let t = h.at(0, "10:00:00");
        let lot_id = h.lot(&lot).lot_id().as_str().to_owned();
        h.account().sell_ceilings.insert(lot_id, shares(broker));
        let breach = h.mark(INSTRUMENT, t, 1_390);
        match want {
            Some(qty) => {
                let (cause, plan) = only_plan(&breach);
                assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
                assert_eq!(sell(&plan), (Purpose::ProtectiveExit, qty, None));
            }
            None => {
                assert!(plans(&breach).is_empty(), "{:?}", breach.outputs);
                assert_eq!(
                    held(&breach),
                    vec![(
                        lot.position_id.clone(),
                        Cause::Rule(Rule::ProtectiveStop),
                        HoldReason::BrokerHoldingShort
                    )],
                    "{:?}",
                    breach.outputs
                );
            }
        }
    }
}

/// FIX-1025 A10: a lot with a stated fault of its books is not frozen, so no frozen sale is capped
/// at the ledger alone — with no broker answer to cap it, the protective sell is the books' 100,
/// and a runner's leftover `frozen_ledger_only` entry for it records nothing
/// (`GATE_FROZEN_SELL_LEDGER_ONLY` is a frozen lot's only).
#[test]
fn a_lot_with_a_stated_fault_and_no_broker_answer_sells_its_books() {
    let (mut h, lot) = parity();
    let t = h.at(0, "10:00:00");
    contradicted(&mut h, &lot, t);
    let lot_id = h.lot(&lot).lot_id().as_str().to_owned();
    h.account()
        .frozen_ledger_only
        .insert(lot_id, "the broker's answer lapsed at 1 (now 2)".to_owned());
    let breach = h.mark(INSTRUMENT, t + NS, 1_390);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert!(
        !breach.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Recorded { code, .. } if code == "GATE_FROZEN_SELL_LEDGER_ONLY"
        )),
        "{:?}",
        breach.outputs
    );
}

/// FIX-1025 A10: after a stated fault of its books, the lot's protective sell that ends with
/// nothing sold — denied before it left — is taken at once like any lot's: nothing waits for a
/// reconciliation, the lot is back `OPEN` with its shares, no `LOT_CONTRADICTION` is raised, and
/// the exit goes again as a new intent after the reissue wait.
#[test]
fn a_protective_sell_that_ends_unsold_after_a_stated_fault_is_taken_at_once() {
    let (mut h, lot) = parity();
    let t = h.at(0, "10:00:00");
    contradicted(&mut h, &lot, t);
    let breach = h.mark(INSTRUMENT, t + NS, 1_390);
    let first = intent_of(&only_plan(&breach).1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    h.submit(&first, t + NS + 1);
    assert!(
        h.lot(&lot).memory().deferred().is_empty(),
        "its submission is taken, not held back"
    );
    let refused = deny_as(&mut h, &first, "HALTED", t + 2 * NS);
    assert!(h.lot(&lot).memory().deferred().is_empty());
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        Some(t + 2 * NS + NS)
    );
    assert!(
        !held(&refused)
            .iter()
            .any(|(_, _, reason)| *reason == HoldReason::LotContradiction),
        "{:?}",
        refused.outputs
    );
    let soon = h.mark(INSTRUMENT, t + 2 * NS + NS / 2, 1_389);
    assert!(plans(&soon).is_empty(), "inside the reissue wait");
    let again = h.mark(INSTRUMENT, t + 4 * NS, 1_388);
    let (cause, plan) = only_plan(&again);
    assert!(
        matches!(
            cause,
            Cause::Rule(Rule::ProtectiveStop) | Cause::ProtectionDeadline
        ),
        "{cause:?}"
    );
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_ne!(intent_of(&plan), first, "a new sell");
}

/// FIX-1025 A10: a protective sell sent before a stated fault of the lot's books that ends with
/// nothing sold is taken at once too — the lot is not left `EXITING` on it.
#[test]
fn a_protective_sell_sent_before_a_stated_fault_that_ends_unsold_is_taken_at_once() {
    let (mut h, lot) = parity();
    let t = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, t, 1_390)).1);
    h.submit(&first, t + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    contradicted(&mut h, &lot, t + 2);
    assert!(!h.lot(&lot).memory().contradicted(), "no freeze");
    let refused = deny_as(&mut h, &first, "HALTED", t + 3);
    assert!(
        h.lot(&lot).memory().deferred().is_empty(),
        "the refusal is taken, not held back"
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert!(
        !held(&refused)
            .iter()
            .any(|(_, _, reason)| *reason == HoldReason::LotContradiction),
        "{:?}",
        refused.outputs
    );
}

/// G3 8th audit A-1 F-A (lead 10-19): a deadline armed before the books were contradicted still
/// sells when it passes (FIX-1025 A10: no lot is frozen on its books).
#[test]
fn a_deadline_armed_before_a_contradiction_still_sells() {
    let (mut h, lot) = parity();
    let t = h.at(0, "10:00:00");
    h.mark_quality = Quality::Stale;
    h.mark(INSTRUMENT, t, 1_390);
    assert_eq!(h.state(&lot).protection_due_ns(), Some(t + NS));
    contradicted(&mut h, &lot, t + 1);
    let (cause, plan) = only_plan(&h.clock(t + 2 * NS));
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

/// FIX-1025 A10: a broker answer a closed lot's books disagree with is that lot's stated fault
/// (`GATE_DECISION_FAULT`), not a freeze and not a refused call; the closed books stay.
#[test]
fn a_closed_lot_the_broker_contradicts_is_a_stated_fault_not_refused() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let exit = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    h.submit(&exit, at + 1);
    h.fill(&exit, "fill-out", 100, 1_390, at + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    // The broker says only 90 of the exit filled.
    let answer = h.reconcile(
        &exit,
        OrderState::Cancelled,
        &[("fill-out-90", 90, 1_390)],
        10,
        at + 2,
    );
    let batch = h.exec(&answer);
    assert_eq!(
        held(&batch),
        vec![(
            lot.position_id.clone(),
            Cause::Execution,
            HoldReason::DecisionFault
        )]
    );
    assert!(!h.lot(&lot).memory().contradicted(), "no freeze");
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Closed,
        "the closed books stay"
    );
}

// ── lead round: a decision one lot's books refuse is that lot's alone ──────

/// Two filled parity lots of one instrument, `a` decided first.
fn two_lots() -> (Harness, Lot, Lot) {
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("LOTA"));
    let b = h.open(&CANONICAL, Open::parity("LOTB"));
    h.fill_entry(&a);
    h.fill_entry(&b);
    assert!(a.position_id < b.position_id, "a is decided first");
    (h, a, b)
}

/// `lot`'s row as a runner would restore it from a write later than its
/// runner state: its books' last event is past every number this runtime
/// issues for a long while, so the reducer refuses every event for the lot.
fn books_ahead(h: &mut Harness, lot: &Lot) {
    let mut snapshot = h.manage.snapshot().expect("snapshot");
    let row = snapshot
        .lots
        .iter_mut()
        .find(|row| row.position_id == lot.position_id)
        .expect("the lot's row");
    let mut state = serde_json::to_value(&row.state).expect("state json");
    state["last_event_seq"]["engine_delivery_seq"] = serde_json::json!(1_u64 << 40);
    state["last_event_seq"]["stable_id"] = serde_json::json!("a later write");
    row.state = serde_json::from_value(state).expect("the books stay well formed");
    h.manage = ManageRuntime::restore(h.packages.iter().copied(), snapshot).expect("restore");
}

/// The one hold of `batch`: `lot`'s decision of `cause` refused by its books — an internal fault,
/// escalated `GATE_DECISION_FAULT`, the lot not frozen (G3 8th audit A-1 F-A).
fn assert_faulted(batch: &ManageBatch, lot: &Lot, cause: Cause) {
    assert_eq!(
        held(batch),
        vec![(lot.position_id.clone(), cause, HoldReason::DecisionFault)]
    );
}

#[test]
fn a_decision_one_lots_books_refuse_is_that_lots_fault_and_the_other_still_exits() {
    let (mut h, a, b) = two_lots();
    books_ahead(&mut h, &a);
    let before = h.state(&a).clone();
    let issued = h.manage.issued_seq();
    let t = h.at(0, "10:00:00");
    // Both breach. A's books refuse the clock its breach feeds; B's
    // protective exit comes out of the same call.
    let breach = h.mark(INSTRUMENT, t, 1_390);
    let all = plans(&breach);
    assert_eq!(all.len(), 1, "{:?}", breach.outputs);
    assert_eq!(all[0].0, b.position_id);
    assert_eq!(all[0].1, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&all[0].2), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(
        pm_link(&breach)
            .expect("B's decision")
            .item
            .ordering()
            .engine_delivery_seq,
        issued + 4,
        "B's clock, its price, its exit request, its decision: A's refused one took no number"
    );
    assert_faulted(&breach, &a, Cause::Lattice);
    assert_eq!(
        details(&breach),
        vec![(
            HoldReason::DecisionFault,
            format!(
                "MARK at {t}: event ordering key clock:{t} is not after the last applied key \
                 a later write"
            )
        )]
    );
    assert!(
        !h.lot(&a).memory().contradicted(),
        "a fault freezes nothing"
    );
    assert_eq!(h.state(&a), &before, "A's books as they were");
    h.assert_tape();
    // A's books refuse its next decision too, and none refuses the call: inside the minute the
    // repeat is counted, not stated (G3 8th safety recheck LOW 6) ...
    let again = h.mark(INSTRUMENT, t + NS, 1_380);
    assert!(plans(&again).is_empty());
    assert!(held(&again).is_empty(), "{:?}", again.outputs);
    // ... and a minute after the first it is stated with its count.
    let minute = h.mark(INSTRUMENT, t + 61 * NS, 1_380);
    assert!(plans(&minute).is_empty());
    assert_faulted(&minute, &a, Cause::Lattice);
    let (_, detail) = &details(&minute)[0];
    assert!(
        detail.ends_with("(3 faults of this decision in a row, stated at most once a minute)"),
        "{detail}"
    );
}

/// `AGENTS.md` §2 (blocking one lot never blocks another's protection): a
/// price off one lot's grid is that lot's (`LOT_SCALE_MISMATCH`), not the
/// caller's. A's books are at tenths of a won, B's at whole won; one mark at
/// whole won breaches B's stop. A's decision is escalated `GATE_DECISION_FAULT`, its books as
/// they were, the lot not frozen (G3 8th audit A-1 F-A); B's protective exit comes out of the
/// same call.
#[test]
fn one_lots_price_grid_is_that_lots_fault_and_the_other_still_exits() {
    let mut h = Harness::new(&CANONICAL);
    h.venue.scale = 1;
    let a = h.open(
        &CANONICAL,
        Open {
            entry: 15_000,
            stop: 14_000,
            atr: None,
            ..Open::parity("LOTA")
        },
    );
    h.fill_entry(&a);
    h.venue.scale = 0;
    let b = h.open(&CANONICAL, Open::parity("LOTB"));
    h.fill_entry(&b);
    assert!(a.position_id < b.position_id, "a is decided first");
    assert_eq!(h.state(&a).avg_price().scale(), 1);
    let before = h.state(&a).clone();
    let t = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, t, 1_390);
    let all = plans(&breach);
    assert_eq!(all.len(), 1, "{:?}", breach.outputs);
    assert_eq!(all[0].0, b.position_id);
    assert_eq!(all[0].1, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&all[0].2), (Purpose::ProtectiveExit, 100, None));
    assert_faulted(&breach, &a, Cause::Lattice);
    assert_eq!(
        details(&breach),
        vec![(
            HoldReason::DecisionFault,
            format!(
                "MARK at {t}: manage: position {}: scale mismatch: a mark at scale 0 is not \
                 on its price grid (scale 1)",
                a.position_id
            )
        )]
    );
    assert!(
        !h.lot(&a).memory().contradicted(),
        "a fault freezes nothing"
    );
    assert_eq!(h.state(&a), &before, "A's books as they were");
    h.assert_tape();
    // A's next decision faults the same way, none refuses the call: counted inside the minute.
    let again = h.mark(INSTRUMENT, t + NS, 1_380);
    assert!(plans(&again).is_empty());
    assert!(held(&again).is_empty(), "{:?}", again.outputs);
    // Not frozen (G3 8th audit A-1 F-A): once B's exit has filled, a print on A's own grid under
    // its stop sells A protectively, the whole lot — with the account's money on A's grid too (a
    // sell's prices off the money scale are that lot's fault again, `emit_exit`).
    let b_exit = intent_of(&all[0].2);
    h.submit(&b_exit, t + NS + 1);
    h.fill(&b_exit, "fill-b-out", 100, 1_390, t + NS + 1);
    assert_eq!(h.state(&b).phase(), PositionPhase::Closed);
    h.venue.scale = 1;
    h.account().money_scale = 1;
    let own = h.mark(INSTRUMENT, t + 2 * NS, 13_900);
    let (cause, plan) = only_plan(&own);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(
        plan.intents[0].lot_id().map(|id| id.as_str()),
        Some(h.lot(&a).lot_id().as_str())
    );
}

#[test]
fn every_decision_call_keeps_a_lots_refusal_to_that_lot() {
    // on_bar: ③ on the trigger bar, B's exit beside A's refusal.
    let (mut h, a, b) = two_lots();
    books_ahead(&mut h, &a);
    let bar = h.bar(0, 1, BREACH_BAR);
    let all = plans(&bar);
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&all[0].0, all[0].1),
        (&b.position_id, Cause::Rule(Rule::ProtectiveStop))
    );
    assert_faulted(&bar, &a, Cause::Lattice);
    let decided = h.at(0, "09:30:01");
    assert!(
        details(&bar)[0]
            .1
            .starts_with(&format!("BAR at {decided}: "))
    );

    // on_clock: both deadlines armed by a stale breach and passed.
    let (mut h, a, b) = two_lots();
    let t = h.at(0, "10:00:00");
    h.mark_quality = Quality::Stale;
    h.mark(INSTRUMENT, t, 1_390);
    books_ahead(&mut h, &a);
    let clock = h.clock(t + 2 * NS);
    let all = plans(&clock);
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&all[0].0, all[0].1),
        (&b.position_id, Cause::ProtectionDeadline)
    );
    assert_faulted(&clock, &a, Cause::ProtectionDeadline);
    assert!(
        details(&clock)[0]
            .1
            .starts_with(&format!("CLOCK at {}: ", t + 2 * NS))
    );

    // on_protect: the command's lot alone, answered without a refusal.
    let (mut h, a, _) = two_lots();
    books_ahead(&mut h, &a);
    let request = ProtectRequest {
        command_id: "cmd-refused".to_owned(),
        position_id: a.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: t + MINUTE,
        sell: None,
    };
    let command = h.protect(&request, t);
    assert!(plans(&command).is_empty());
    assert_faulted(&command, &a, Cause::HumanProtect);
    assert!(
        details(&command)[0]
            .1
            .starts_with(&format!("PROTECT cmd-refused at {t}: "))
    );

    // on_mark, cancel first: A's protective decision found B's resting sell (a
    // person's priced REDUCE: K3 left no take-profit rung) and asked it to cancel
    // before A's books refused — the request goes with the refusal.
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(
        &CANONICAL,
        Open {
            stop: 1_450,
            ..Open::parity("LOTA")
        },
    );
    let b = h.open(
        &CANONICAL,
        Open {
            entry: 1_400,
            stop: 1_300,
            ..Open::parity("LOTB")
        },
    );
    h.fill_entry(&a);
    h.fill_entry(&b);
    let at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &b, at);
    books_ahead(&mut h, &a);
    let breach = h.mark(INSTRUMENT, t, 1_440);
    assert!(cancels(&breach).is_empty(), "{:?}", breach.outputs);
    assert!(plans(&breach).is_empty());
    assert_faulted(&breach, &a, Cause::Lattice);
    assert_eq!(h.lot(&b).memory().working_exits(), vec![resting.as_str()]);

    // on_kill: the refused lot's working buy is still asked to cancel, in the
    // same call as the other lot's.
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("LOTA"));
    let b = h.open(&CANONICAL, Open::parity("LOTB"));
    let at = h.at(0, "09:00:02");
    h.submit(&a.entry, at);
    h.submit(&b.entry, at);
    books_ahead(&mut h, &a);
    let t = h.at(0, "09:10:00");
    let killed = h.kill(t);
    assert_eq!(
        cancels(&killed),
        vec![
            (a.entry.clone(), CancelReason::KillRestingBuy),
            (b.entry.clone(), CancelReason::KillRestingBuy)
        ]
    );
    assert_faulted(&killed, &a, Cause::Kill);
    assert!(
        details(&killed)[0]
            .1
            .starts_with(&format!("KILL ENGAGED at {t}: "))
    );
    assert_eq!(
        h.state(&a).kill(),
        KillState::Clear,
        "A's books refused the latch (a fault); its working buy is cancelled all the same"
    );
    assert_eq!(h.state(&b).kill(), KillState::Engaged);
}

/// `on_mark` of a price of the parity instrument under `calendar` and
/// `gates`.
fn try_mark(
    h: &mut Harness,
    at: i64,
    price: Price,
    calendar: &TradingDaySet,
    gates: &ManageGates,
) -> Result<ManageBatch, ManageError> {
    let fact = h.mark_fact(INSTRUMENT, at, price.raw());
    h.delivery += 1;
    h.manage.on_mark(
        &Mark {
            fact: &fact,
            price,
            session: h.calendar.session_state(at).ok(),
            delivery_seq: h.delivery,
        },
        calendar,
        gates,
        &mut h.seq,
        pit(at),
    )
}

#[test]
fn a_callers_input_refuses_the_decision_call_and_freezes_no_lot() {
    let (mut h, lot) = parity();
    // A bar the lattice passes on moves the lot's engine clock to its instant.
    h.bar(0, 5, STALL_BAR);
    assert_eq!(h.state(&lot).clock_ns(), h.at(0, "10:30:01"));
    let before = h.lot(&lot).clone();
    let seq = h.seq;
    let (back, later) = (h.at(0, "10:00:00"), h.at(0, "10:45:00"));
    let (kr, us) = (calendar(), weekdays(MarketId::Us));
    let gates = h.gates.clone();
    let no_account = ManageGates {
        accounts: BTreeMap::new(),
        ..gates.clone()
    };
    let mut no_revision = gates.clone();
    no_revision
        .accounts
        .get_mut(ACCOUNT)
        .expect("account gates")
        .position_revisions
        .clear();
    let breach = price(1_390);
    for (result, code) in [
        // Before any lot: the runner's clock went back, another market's
        // calendar.
        (
            try_mark(&mut h, back, breach, &kr, &gates),
            "INSTANT_REGRESSION",
        ),
        (
            try_mark(&mut h, later, breach, &us, &gates),
            "CALENDAR_REFUSED",
        ),
        // Where the lot's decision first reads them: gates without its
        // account or its position revision. (A price off the lot's grid is
        // the lot's: `one_lots_price_grid_freezes_that_lot_and_the_other_still_exits`.)
        (
            try_mark(&mut h, later, breach, &kr, &no_account),
            "ACCOUNT_GATES_MISSING",
        ),
        (
            try_mark(&mut h, later, breach, &kr, &no_revision),
            "POSITION_REVISION_MISSING",
        ),
    ] {
        assert_eq!(result.expect_err(code).code(), code);
    }
    // The sequence every lot shares runs out inside the lot's decision.
    h.seq = u64::MAX - 1;
    let error = try_mark(&mut h, later, breach, &kr, &gates).expect_err("no number left");
    h.seq = seq;
    assert_eq!(error.code(), "SEQ_EXHAUSTED");
    // Trigger bars: one before the lot's clock, one under another market's
    // calendar.
    let error = h
        .try_bar(BarSpec::at(0, 4, STALL_BAR))
        .expect_err("a bar before the lot's clock");
    assert_eq!(error.code(), "INSTANT_REGRESSION");
    h.calendar = us;
    let error = h
        .try_bar(BarSpec::at(0, 6, STALL_BAR))
        .expect_err("a US calendar for a KR view");
    h.calendar = kr;
    assert_eq!(error.code(), "CALENDAR_REFUSED");
    // A bar store that cannot hold the lot's trigger timeframe.
    let view = TruthView {
        market: MarketId::Kr,
        instrument: INSTRUMENT.to_owned(),
        delivery_seq: h.delivery,
        decision_at_ns: later,
        session: h.calendar.session_state(later).ok(),
        calendar_revision: "manage-fixture-v1".to_owned(),
        session_revision: "session-v1".to_owned(),
        semantic_config_hash: "config".to_owned(),
        clock_healthy: true,
        tape: None,
        capabilities: BTreeMap::new(),
        facts: BTreeMap::new(),
    };
    let error = h
        .manage
        .on_bar(
            &view,
            &BarStore::from_capabilities(&capability::builtin()),
            &h.calendar,
            &gates,
            &ForecastContext::default(),
            &mut h.seq,
            pit(later),
        )
        .expect_err("no M15 lane");
    assert_eq!(error.code(), "BAR_STORE_UNFIT");

    assert_eq!(h.lot(&lot), &before, "nothing applied, no lot frozen");
    assert_eq!(h.seq, seq);
    // The lot's own instant is no regression; the runner's own inputs decide
    // the same breach.
    h.mark(INSTRUMENT, h.at(0, "10:30:01"), 1_450);
    let exit = h.mark(INSTRUMENT, later, 1_390);
    assert_eq!(
        sell(&only_plan(&exit).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

// ── §7-1 ⑤ adverse disclosures ──────────────────────────────────────────────

/// An A11 input that cannot show the window clear — no admissible snapshot: the gate holds every
/// add of the instrument `NEW_RISK_BLOCKED` (`DISCLOSURE_UNKNOWN`, gate `g13b`); no exit reads
/// it (`Harness::disclosures`, the layer's input the gate decides on since S6).
fn a11_unread() -> DisclosureSource {
    DisclosureSource {
        feed: DisclosureFeed::NoSnapshot("no acc_inputs.v1 snapshot is admissible".to_owned()),
        polled: Vec::new(),
    }
}

/// `lot`'s instrument's filings at `at` (`disclosure.rs` `disclosure_source`): the 300 s poll saw
/// a bankruptcy (부도) that day — one of the §7-1c ⑤ exit categories — a minute before; no
/// snapshot is admissible. (A rights issue only freezes new legs since 51f87cd4 / 7a7952495.)
fn adverse(h: &Harness, lot: &Lot, at: i64) -> (String, DisclosureSource) {
    let date =
        stock_data::calendar::local_datetime(at, stock_data::calendar::market_tz(h.venue.market))
            .date_naive();
    (
        lot.position_id.clone(),
        DisclosureSource {
            feed: DisclosureFeed::NoSnapshot("no acc_inputs.v1 snapshot is admissible".to_owned()),
            polled: vec![stock_strategy::disclosure::PolledFiling {
                date,
                filing: "20260921000777".to_owned(),
                title: "부도발생".to_owned(),
                available_at_ns: at - MINUTE,
            }],
        },
    )
}

impl Harness {
    /// `on_disclosure` as the runner calls it at `at` (c4a398cc2): `filing`'s input as the lot's
    /// instrument's in its account's sources (`AccountGates::sources`), then the account's lots
    /// judged on them. A lot no longer in the book is the harness's own instrument and account.
    fn disclose(&mut self, filing: &(String, DisclosureSource), at: i64) -> ManageBatch {
        self.refresh(at);
        let (account, market, instrument) = self
            .manage
            .lots()
            .find(|lot| lot.position_id() == filing.0)
            .map_or_else(
                || (ACCOUNT.to_owned(), self.venue.market, INSTRUMENT.to_owned()),
                |lot| {
                    (
                        lot.account().account_id().to_owned(),
                        lot.market(),
                        lot.instrument().to_owned(),
                    )
                },
            );
        self.disclosures
            .insert(instrument.clone(), filing.1.clone());
        self.gates
            .accounts
            .get_mut(&account)
            .expect("the lot's account")
            .sources
            .set_disclosures(market, &instrument, filing.1.clone());
        let session = self.calendar.session_state(at).ok();
        let batch = self
            .manage
            .on_disclosure(
                &account,
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_disclosure");
        self.absorb(&batch);
        batch
    }
}

/// An adverse filing leaves the whole lot at once: a protective `MARKET`
/// sell, `AUTO`, P0, naming the filing — under an engaged kill switch too
/// (`AGENTS.md` §2: blocking new risk never blocks protection). Presented
/// again while the sell works, it changes nothing.
#[test]
fn an_adverse_disclosure_exits_the_whole_lot_even_under_kill() {
    let (mut h, lot) = parity();
    h.kill(h.at(0, "09:59:00"));
    assert_eq!(h.state(&lot).kill(), KillState::Engaged);
    let at = h.at(0, "10:00:00");
    let exit = adverse(&h, &lot, at);
    let batch = h.disclose(&exit, at);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::AdverseDisclosure);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(ActionActor::Auto)
    );
    assert_eq!(
        intent_of(&plan),
        format!("pm:{}:ADVERSE_DISCLOSURE:{at}", lot.lot_id)
    );
    let pm = pm_link(&batch).expect("pm link");
    assert_eq!(pm.item.ordering().priority_class, 0, "P0 safety");
    assert!(
        pm.market_fact_ids
            .iter()
            .any(|fact| fact.as_str() == "disclosure:dart_list_poll:20260921000777"),
        "the decision names the filing: {:?}",
        pm.market_fact_ids
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    assert!(
        h.disclose(&exit, at + NS).outputs.is_empty(),
        "the working sell answers it"
    );

    let intent = intent_of(&plan);
    let t = h.at(0, "10:00:02");
    h.submit(&intent, t);
    h.fill(&intent, "fill-disclosure", 100, 1_480, t);
    assert!(h.state(&lot).phase().is_terminal(), "sold out");
    assert!(h.disclose(&exit, t + NS).outputs.is_empty(), "a closed lot");
    h.assert_tape();
}

/// `lot`'s instrument's filings at `at`: the 300 s poll saw each of `filings` (`(id, title)`) that
/// day, a minute before; no snapshot is admissible.
fn polled_filings(
    h: &Harness,
    lot: &Lot,
    at: i64,
    filings: &[(&str, &str)],
) -> (String, DisclosureSource) {
    let date =
        stock_data::calendar::local_datetime(at, stock_data::calendar::market_tz(h.venue.market))
            .date_naive();
    (
        lot.position_id.clone(),
        DisclosureSource {
            feed: DisclosureFeed::NoSnapshot("no acc_inputs.v1 snapshot is admissible".to_owned()),
            polled: filings
                .iter()
                .map(|(filing, title)| stock_strategy::disclosure::PolledFiling {
                    date,
                    filing: (*filing).to_owned(),
                    title: (*title).to_owned(),
                    available_at_ns: at - MINUTE,
                })
                .collect(),
        },
    )
}

/// FLOW-1018 §1-5: a reduce filing (유상증자) since the entry sells a third of the lot — ⌊100 / 3⌋
/// = 33 as a `MARKET` reduce, `AUTO`, the position class (no safety order), naming the filing —
/// once: presented again it sells nothing. The trim moves neither the stop nor the 1R. A second
/// reduce filing (CB) sells a third of the rest, ⌊67 / 3⌋ = 22; the first stays trimmed on across
/// a restart.
#[test]
fn a_reduce_filing_sells_a_third_once_per_filing() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let rights = ("20260921000888", "주요사항보고서(유상증자결정)");
    let first = polled_filings(&h, &lot, at, &[rights]);
    let batch = h.disclose(&first, at);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::AdverseReduce);
    assert_eq!(sell(&plan), (Purpose::Reduce, 33, None));
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(ActionActor::Auto)
    );
    assert_eq!(
        intent_of(&plan),
        format!("pm:{}:ADVERSE_REDUCE:{at}", lot.lot_id)
    );
    let pm = pm_link(&batch).expect("pm link");
    assert_ne!(
        pm.item.ordering().priority_class,
        0,
        "a trim is no safety order"
    );
    assert!(
        pm.market_fact_ids
            .iter()
            .any(|fact| fact.as_str() == "disclosure:dart_list_poll:20260921000888"),
        "the decision names the filing: {:?}",
        pm.market_fact_ids
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Reducing);
    let again = h.disclose(&first, at + NS);
    assert!(
        !decided(&again, Cause::AdverseReduce),
        "trimmed on once: {:?}",
        again.outputs
    );

    let intent = intent_of(&plan);
    let t = h.at(0, "10:00:02");
    h.submit(&intent, t);
    h.fill(&intent, "fill-reduce-1", 33, 1_480, t);
    assert_eq!(h.state(&lot).qty(), shares(67));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(
        h.state(&lot).stop(),
        Some(price(1_400)),
        "a trim raises nothing"
    );

    h.restart();
    let later = h.at(0, "11:00:00");
    let cb = ("20260921000999", "주요사항보고서(전환사채권발행결정)");
    let second = polled_filings(&h, &lot, later, &[rights, cb]);
    let batch = h.disclose(&second, later);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::AdverseReduce);
    assert_eq!(sell(&plan), (Purpose::Reduce, 22, None));
    assert!(
        pm_link(&batch)
            .expect("pm link")
            .market_fact_ids
            .iter()
            .any(|fact| fact.as_str() == "disclosure:dart_list_poll:20260921000999"),
        "the second filing: {:?}",
        batch.outputs
    );
    h.assert_tape();
}

/// G3 8th audit A-2 N-1 (lead 10-19): a reduce filing's third refused at the venue with nothing
/// sold — Toss's `OPPOSITE_BUY_KEPT`, a person's buy works on the pair — is not trimmed on: the
/// filing is asked again once its cause's wait is over (`REISSUE_BACKOFF`, escalated at once for a
/// person's buy), a new sell of the same 33; inside the first second the next disclosure tick
/// sells nothing.
#[test]
fn a_refused_reduce_filings_third_is_sold_again_after_its_wait() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let rights = ("20260921000888", "주요사항보고서(유상증자결정)");
    let filings = polled_filings(&h, &lot, at, &[rights]);
    let (cause, plan) = only_plan(&h.disclose(&filings, at));
    assert_eq!(cause, Cause::AdverseReduce);
    assert_eq!(sell(&plan), (Purpose::Reduce, 33, None));
    let first = intent_of(&plan);
    let refused = reject_as(&mut h, &first, TOSS_BUY_KEPT, at + 1);
    let escalated = details(&refused);
    assert!(
        escalated.len() == 1
            && escalated[0].0 == HoldReason::ReissueBackoff
            && escalated[0].1.contains("ADVERSE_REDUCE"),
        "{escalated:?}"
    );
    assert_eq!(h.state(&lot).qty(), shares(100), "nothing sold");
    let inside = h.disclose(&filings, at + NS / 2);
    assert!(
        !decided(&inside, Cause::AdverseReduce),
        "inside the first second: {:?}",
        inside.outputs
    );
    let (cause, plan) = only_plan(&h.disclose(&filings, at + 1 + NS));
    assert_eq!(cause, Cause::AdverseReduce);
    assert_eq!(sell(&plan), (Purpose::Reduce, 33, None));
    assert_ne!(intent_of(&plan), first, "a new sell");
}

/// G3 8th safety recheck LOW-MED 5 and narrow recheck A (lead 10-19): a reduce filing's third a
/// person cancelled is not asked again — the person chose not to sell that part — whether by
/// their `ORDER_CANCEL` or at the broker (a cancel nobody here asked, before the session's end;
/// this lot keeps no profile memory, so it is recorded `PM_PERSON_CANCELLED_SALE`, no session
/// hold). One cancelled with nothing sold otherwise (an attempt execd saw, answered) is asked
/// again only after its cause's wait — held `REISSUE_BACKOFF` inside it, never sold at once.
#[test]
fn a_cancelled_reduce_filings_third_is_asked_again_only_when_no_person_cancelled_it() {
    for (person, attempt) in [(true, true), (false, true), (false, false)] {
        let (mut h, lot) = parity();
        let at = h.at(0, "10:00:00");
        let rights = ("20260921000888", "주요사항보고서(유상증자결정)");
        let filings = polled_filings(&h, &lot, at, &[rights]);
        let (cause, plan) = only_plan(&h.disclose(&filings, at));
        assert_eq!(cause, Cause::AdverseReduce);
        let first = intent_of(&plan);
        h.submit(&first, at + 1);
        if person {
            let (_, asked) = h.human_cancel("cmd-cancel-reduce", &first, false, at + 2);
            assert_eq!(asked, HumanCancelOutcome::Asked);
        }
        if attempt {
            let requested = h.fact(&first, OrderEvent::CancelRequested, at + 3);
            h.exec(&[requested]);
        }
        let ack = h.fact(
            &first,
            OrderEvent::CancelAck {
                cancelled_qty: shares(33),
            },
            at + 3,
        );
        let acked = h.exec(&[ack]);
        assert_eq!(h.state(&lot).qty(), shares(100), "nothing sold");
        let reask = attempt && !person;
        let at_broker = !attempt && !person;
        assert_eq!(
            acked.outputs.iter().any(|output| matches!(
                output,
                ManageOutput::Recorded { code, .. } if code == "PM_PERSON_CANCELLED_SALE"
            )),
            at_broker,
            "{:?}",
            acked.outputs
        );
        let sold = |batch: &ManageBatch| {
            plans(batch)
                .iter()
                .any(|(_, cause, _)| *cause == Cause::AdverseReduce)
        };
        let soon = h.disclose(&filings, at + 4);
        assert!(!sold(&soon), "({person}, {attempt}): {:?}", soon.outputs);
        if reask {
            assert_eq!(
                held(&soon),
                vec![(
                    lot.position_id.clone(),
                    Cause::AdverseReduce,
                    HoldReason::ReissueBackoff
                )]
            );
        }
        let later = h.disclose(&filings, at + 4 + 2 * NS);
        assert_eq!(
            sold(&later),
            reask,
            "({person}, {attempt}): {:?}",
            later.outputs
        );
    }
}

/// G3 8th narrow recheck C (lead 10-19): a protective sell the venue ended with nothing sold by
/// itself — no cancel asked here, sent, nor a person's — waits the protective re-issue backoff as
/// a refused one does: held inside the first second, issued again after it.
#[test]
fn a_protective_sell_the_venue_ended_unsold_waits_its_backoff() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let first = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    h.submit(&first, at + 1);
    let ack = h.fact(
        &first,
        OrderEvent::CancelAck {
            cancelled_qty: shares(100),
        },
        at + 2,
    );
    h.exec(&[ack]);
    assert_eq!(h.state(&lot).qty(), shares(100), "nothing sold");
    assert_eq!(h.lot(&lot).memory().reissue_after_ns(), Some(at + 2 + NS));
    let soon = h.mark(INSTRUMENT, at + NS / 2, 1_389);
    assert!(
        plans(&soon).is_empty(),
        "inside the first second: {:?}",
        soon.outputs
    );
    let (cause, plan) = only_plan(&h.mark(INSTRUMENT, at + 2 * NS, 1_388));
    assert!(
        matches!(
            cause,
            Cause::Rule(Rule::ProtectiveStop) | Cause::ProtectionDeadline
        ),
        "{cause:?}"
    );
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_ne!(intent_of(&plan), first, "a new sell");
}

/// G3 8th audit A-2 N-3 (lead 10-19): on a venue that refuses the pair's buy beside its sell
/// (Toss: `opposite_buy_refused` — it would cancel the system's buys itself, unnamed), a partial
/// sale first withdraws the lot's working system buy, named `LADDER_PART_SALE_WITHDRAWS_BUY`: the entry's
/// remainder of 40 beside the reduce filing's third of the 60 held (20). On a venue that takes
/// both (Shadow) the remainder stays.
#[test]
fn a_partial_sale_on_toss_withdraws_the_lots_working_buys_first() {
    for toss in [true, false] {
        let mut h = Harness::new(&CANONICAL);
        let lot = h.open(&CANONICAL, Open::parity("PART_TOSS"));
        let at = h.at(0, "09:00:02");
        h.submit(&lot.entry, at);
        h.fill(&lot.entry, "fill-part", 60, 1_500, at);
        assert_eq!(h.state(&lot).qty(), shares(60));
        h.account().opposite_buy_refused = toss;
        let t = h.at(0, "10:00:00");
        let rights = ("20260921000888", "주요사항보고서(유상증자결정)");
        let filings = polled_filings(&h, &lot, t, &[rights]);
        let batch = h.disclose(&filings, t);
        let (cause, plan) = only_plan(&batch);
        assert_eq!(cause, Cause::AdverseReduce);
        assert_eq!(sell(&plan), (Purpose::Reduce, 20, None));
        let withdrawn: Vec<(String, CancelReason)> = cancels(&batch);
        if toss {
            assert_eq!(
                withdrawn,
                vec![(lot.entry.clone(), CancelReason::PartSaleWithdrawsBuy)]
            );
        } else {
            assert!(withdrawn.is_empty(), "{withdrawn:?}");
        }
    }
}

/// FLOW-1018 §1-5: a third of a two-share lot is no share — the filing is recorded
/// (`ADVERSE_REDUCE_QTY_ZERO`) and trimmed on, nothing sold, once.
#[test]
fn a_reduce_filing_of_a_lot_under_three_shares_records_only() {
    let (mut h, lot) = filled(
        &CANONICAL,
        Open {
            qty: 2,
            ..Open::parity("REDUCE_TWO")
        },
    );
    let at = h.at(0, "10:00:00");
    let filing = polled_filings(
        &h,
        &lot,
        at,
        &[("20260921000888", "주요사항보고서(감자결정)")],
    );
    let records = |batch: &ManageBatch| -> Vec<String> {
        batch
            .outputs
            .iter()
            .filter_map(|output| match output {
                ManageOutput::Recorded { code, .. } => Some(code.clone()),
                _ => None,
            })
            .collect()
    };
    let batch = h.disclose(&filing, at);
    assert!(plans(&batch).is_empty(), "{:?}", batch.outputs);
    assert_eq!(records(&batch), ["ADVERSE_REDUCE_QTY_ZERO"]);
    let again = h.disclose(&filing, at + NS);
    assert!(
        plans(&again).is_empty() && records(&again).is_empty(),
        "{:?}",
        again.outputs
    );
    assert_eq!(h.state(&lot).qty(), shares(2));
}

/// FLOW-1018 §1-5: an existential filing (부도) beside a reduce filing on the same tick sells the
/// whole lot — x1, ranked first — never a third.
#[test]
fn an_exit_filing_beside_a_reduce_filing_sells_the_whole_lot() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let filings = polled_filings(
        &h,
        &lot,
        at,
        &[
            ("20260921000777", "부도발생"),
            ("20260921000888", "주요사항보고서(유상증자결정)"),
        ],
    );
    let (cause, plan) = only_plan(&h.disclose(&filings, at));
    assert_eq!(cause, Cause::AdverseDisclosure);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

/// Review C X1: a lot that bought and has closed — here on a §7-1 ⑤ filing,
/// which invalidates nothing — closes its candidate `LOT_CLOSED` (the
/// runner's `close_candidate`). Before, the candidate stayed `ACTIVE` for
/// good: its pair was never discovered again and its package version could
/// not be handed over.
#[test]
fn candidate_closes_when_its_lot_exits() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let filing = adverse(&h, &lot, at);
    let plan = only_plan(&h.disclose(&filing, at)).1;
    let intent = intent_of(&plan);
    let t = h.at(0, "10:00:02");
    h.submit(&intent, t);
    let closed = h.fill(&intent, "fill-disclosure", 100, 1_480, t);
    assert!(h.state(&lot).phase().is_terminal(), "sold out");
    assert!(
        closed
            .outputs
            .contains(&ManageOutput::Candidate(CandidateMove::LotClosed {
                candidate: h.lot(&lot).memory().candidate_id().clone(),
                position_id: lot.position_id.clone(),
            })),
        "{:?}",
        closed.outputs
    );
}

/// Outside matching the exit holds `SESSION_CLOSED` (recorded once) and goes
/// at the next open; a lot holding nothing — its entry still working — is
/// left to its `DAY` entry.
#[test]
fn an_adverse_disclosure_after_the_closing_auction_waits_for_the_next_open() {
    let (mut h, lot) = parity();
    let exit = adverse(&h, &lot, h.at(0, "15:35:00"));
    let late = h.disclose(&exit, h.at(0, "15:35:00"));
    assert!(plans(&late).is_empty());
    assert_eq!(
        held(&late),
        vec![(
            lot.position_id.clone(),
            Cause::AdverseDisclosure,
            HoldReason::SessionClosed
        )]
    );
    assert!(
        h.disclose(&exit, h.at(0, "15:36:00")).outputs.is_empty(),
        "the hold is recorded once"
    );
    let open = h.disclose(&exit, h.at(1, "09:00:05"));
    assert_eq!(only_plan(&open).0, Cause::AdverseDisclosure);

    let mut h = Harness::new(&CANONICAL);
    let working = h.open(&CANONICAL, Open::parity("WORKING"));
    h.submit(&working.entry, h.at(0, "09:00:02"));
    let filing = adverse(&h, &working, h.at(0, "10:00:00"));
    let batch = h.disclose(&filing, h.at(0, "10:00:00"));
    assert!(batch.outputs.is_empty() && batch.links.is_empty());
}

/// A restored runtime takes the same exit — plan, intent id, links, rows —
/// as one that never stopped.
#[test]
fn a_restored_runtime_takes_the_same_disclosure_exit() {
    let (mut continuous, lot) = parity();
    let (mut restarted, _) = parity();
    restarted.restart();
    let at = continuous.at(0, "11:00:00");
    let filing = adverse(&continuous, &lot, at);
    let a = continuous.disclose(&filing, at);
    let b = restarted.disclose(&filing, at);
    assert_eq!(only_plan(&a).0, Cause::AdverseDisclosure);
    assert_eq!(a, b);
    assert_eq!(continuous.seq, restarted.seq);
    assert_eq!(
        continuous.manage.snapshot().expect("a"),
        restarted.manage.snapshot().expect("b")
    );
}

// ── ⑥.5 pyramiding ──────────────────────────────────────────────────────────

/// The session a strong add reads: VWAP 1,500 (turnover / volume) and an RVOL
/// of 2.5 — structure +0.5 above the VWAP, volume +0.4.
const STRONG: Activity = Activity {
    rvol_bp: 25_000,
    turnover: 1_500_000,
    volume: 1_000,
};

/// Day 7's bar 1 over [`add_geometry`]: the higher low's raise.
const RAISE_BAR: [i64; 4] = [1_538, 1_542, 1_536, 1_540];
/// Day 7's bar 2: the close 1,542 over the 1,535 swing high asks the structural add.
const ADD_BAR: [i64; 4] = [1_540, 1_544, 1_539, 1_542];

/// The lot a machine adds to (K3 retired a `SWING_PM_V1` lot's grid pyramid — the pm table's
/// only machine add of a non-playbook lot is the V4 row's, `strategies/judge/pm.toml` v4): a
/// 1.4.0 ladder lot ([`ladder_lot`]: 100 at 1,500, stop 1,400, 1R 10,000) with every gate an
/// entry passes open ([`open_gates`]: a 1-won book, 10,000,000 free, a 10,000,000 capital base
/// and its 20 % notional cap — which no pyramid add reads, 정민님 2026-10-21 — the lot's 150,000
/// committed), the daily geometry of a structural add
/// ([`add_geometry`]) and the higher low's raise taken on [`RAISE_BAR`]: the stop
/// 1,508 − ⌈0.3 × ATR 20⌉ = 1,502, at or above the 1,500 average. A bar of day 7 closing over the
/// 1,535 swing high then asks the add (§7-1b): half the base, ⌊0.5 × 100⌋ = 50, at the close —
/// on a bar after the raise, since a V4 lot adds nothing on a tick whose raise moved the stop.
fn pyramid_lot(tag: &'static str) -> (Harness, Lot) {
    let (mut h, lot) = ladder_lot(tag);
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let raise = h.bar(7, 1, RAISE_BAR);
    assert_eq!(rung(&raise), Some(Rule::StructureBreakeven));
    assert!(plans(&raise).is_empty(), "no add on the raise's tick");
    assert!(
        !decided(&raise, Cause::Rule(Rule::Pyramid)),
        "no add asked, not one held: {:?}",
        raise.outputs
    );
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    (h, lot)
}

/// Every add gate of `instrument` open: a 1-won book, 10,000,000 free, the
/// 20 % notional cap of a 10,000,000 capital base (an absorption add's; a
/// pyramid add is exempt, 정민님 2026-10-21), the lot's 150,000 committed,
/// no VI.
fn open_gates(h: &mut Harness, instrument: &str) {
    let account = h.account();
    account.cash_available = Some(Money::new(10_000_000, 0).expect("cash"));
    account.buy_commission = Some(Fixed::new(15, 5).expect("rate"));
    account.capital_base = Some(Money::new(10_000_000, 0).expect("base"));
    account.per_instrument_cap_ppm = Some(200_000);
    account
        .exposure_by_instrument
        .insert(instrument.to_owned(), Money::new(150_000, 0).expect("held"));
    h.instrument(instrument).book = Some(book(1_649, 1_650));
}

/// A strictly rising daily history of `instrument` before day 0.
fn rising_history(h: &mut Harness, instrument: &str) {
    let d1 = CapabilityId("OHLCV.D1".to_owned());
    let mut day = day0();
    let mut days = Vec::new();
    while days.len() < 30 {
        day = day.pred_opt().expect("a day before");
        if day.weekday().number_from_monday() <= 5 {
            days.push(day);
        }
    }
    days.reverse();
    for (i, day) in days.into_iter().enumerate() {
        let close = 1_200 + 10 * i64::try_from(i).expect("index");
        let at = kst(day, "15:30:00");
        let bar = fact(
            "KRX",
            "kr-d1",
            instrument,
            (at, at + MINUTE),
            ohlcv([close - 5, close + 5, close - 10, close]),
            Quality::Healthy,
        );
        h.bars.admit(&d1, &bar, at + MINUTE).expect("daily bar");
    }
}

/// The daily history's calendar: every weekday of 2026-07 … 2026-12.
fn history_calendar() -> TradingDaySet {
    history_calendar_of(MarketId::Kr)
}

/// [`history_calendar`] of `market`.
fn history_calendar_of(market: MarketId) -> TradingDaySet {
    let start = NaiveDate::from_ymd_opt(2026, 7, 1).expect("date");
    let end = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
    let open = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| day.weekday().number_from_monday() <= 5)
        .collect();
    TradingDaySet::new(
        market,
        open,
        Default::default(),
        Default::default(),
        (start, end),
        "manage-fixture-v1",
    )
    .expect("calendar")
}

fn book(bid: i64, ask: i64) -> stock_execution::PreflightQuote {
    stock_execution::PreflightQuote::new(
        price(bid),
        price(ask),
        shares(100),
        shares(100),
        0,
        Quality::Healthy,
    )
    .expect("book")
}

/// `(side, qty, limit, purpose)` of a plan's one order.
fn order_of(plan: &ExecutionPlan) -> (Side, i64, Option<i64>, Purpose) {
    let intent = &plan.intents[0];
    (
        intent.side(),
        intent.qty().raw(),
        intent.limit().map(Price::raw),
        plan.purpose,
    )
}

/// The structural add's sizing on its link and its fill's re-anchored R (K3: the grid's
/// strong-bar add after TP1 is retired; [`pyramid_lot`]).
#[test]
fn a_structural_add_records_its_sizing_and_its_fill_reanchors_r() {
    let (mut h, lot) = pyramid_lot("PYR_ANCHOR");
    // Close 1,542 over the 1,535 swing high, the stop 1,502 at or above the average: half the
    // 100 bought, ⌊0.5 × 100⌋ = 50, at the close.
    let add = h.bar(7, 2, ADD_BAR);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(rung(&add), Some(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
    let pm = pm_link(&add).expect("the decision is on the tape");
    for label in [
        "forecast_score",
        "forecast_axes",
        "projected_stop_full_fill",
        "adv_absent",
    ] {
        assert!(
            pm.item.numeric().iter().any(|n| n.label() == label),
            "{label}"
        );
    }
    // The stop a full fill brings: max(1,502, ⌈(150,000 + 50 × 1,542 − 10,000) / 150⌉
    // = ⌈1,447.3⌉ = 1,448) = 1,502 — the raised stop binds.
    assert_eq!(link_number(pm, "projected_stop_full_fill"), Some(1_502));
    let intent = intent_of(&plan);
    let rung_row = h
        .state(&lot)
        .ladder()
        .by_order(&OrderId::new(intent.clone()).expect("order id"))
        .map(|(_, rung)| (rung.kind(), rung.status()));
    assert_eq!(
        rung_row,
        Some((
            stock_position::RungKind::Pyramid,
            stock_position::RungStatus::Working
        ))
    );
    assert_eq!(h.lot(&lot).memory().risk_anchor(), None);

    let at = h.at(7, "09:45:05");
    h.submit(&intent, at);
    let filled = h.fill(&intent, "fill-add-1", 50, 1_542, at);
    // The stop the fill left is on its POSITION_MUTATION link.
    let mutation = filled
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::PositionMutation)
        .expect("the fill's mutation link");
    assert!(
        mutation
            .item
            .numeric()
            .iter()
            .any(|n| n.label() == "stop_after" && n.raw() == 1_502),
        "{:?}",
        mutation.item.numeric()
    );
    // 227,100 for 150 shares (average 1,514): ⌈(227,100 − 10,000) / 150⌉ = 1,448 is under the
    // 1,502 stop, which stays — under the average, it becomes the R the lot is managed in.
    assert_eq!(h.state(&lot).qty(), shares(150));
    assert_eq!(h.state(&lot).avg_price(), price(1_514));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    assert_eq!(h.lot(&lot).memory().risk_anchor(), Some(price(1_502)));
    h.restart();
    assert_eq!(h.lot(&lot).memory().risk_anchor(), Some(price(1_502)));

    // No break-even on the re-anchored R (the V4 stage 1′ went with pm `v3`, 2026-10-29): the
    // later bar raises nothing, the stop stays 1,502. Nothing more is bought: one higher low
    // brings one add (§7-1b) — the grid's second add, half the first, has no V4 counterpart
    // before a new higher low.
    let later = h.bar(7, 3, [1_545, 1_552, 1_544, 1_550]);
    assert_eq!(rung(&later), None, "{:?}", later.outputs);
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    assert!(plans(&later).is_empty(), "{:?}", later.outputs);
    assert!(
        !decided(&later, Cause::Rule(Rule::Pyramid)),
        "no add asked, not one held: {:?}",
        later.outputs
    );
    h.assert_tape();
}

/// OVERHAUL-1103 O-24c (lead 11-04, OMCL · GCT: the stop refused at the close, the lot back to
/// `OPEN`): [`pyramid_lot`]'s stop breaches, the whole lot's protective sell goes and the venue
/// refuses it; the next bar closes over the swing high again — the pyramid add the bar asks is held
/// `EXIT_WORKING`, no buy goes beside a stop that has not sold (AGENTS §2).
#[test]
fn no_pyramid_add_beside_a_stop_that_has_not_sold() {
    let (mut h, _lot) = pyramid_lot("PYR_EXIT_PENDING");
    let at = h.at(7, "09:31:00");
    let breach = h.mark(INSTRUMENT, at, 1_490);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    let sell = intent_of(&plan);
    let refused = h.fact(
        &sell,
        OrderEvent::PreflightDenied {
            reason: r#"{"reason":"SESSION_CLOSED","detail":"x"}"#.to_owned(),
        },
        at + 1,
    );
    h.exec(&[refused]);
    let add = h.bar(7, 2, ADD_BAR);
    assert!(
        plans(&add)
            .iter()
            .all(|(_, _, plan)| plan.intents[0].side() != Side::Buy),
        "no buy beside the refused stop: {:?}",
        add.outputs
    );
    assert!(
        held(&add)
            .iter()
            .any(|(_, c, r)| *c == Cause::Rule(Rule::Pyramid) && *r == HoldReason::ExitWorking),
        "{:?}",
        add.outputs
    );
}

/// [`pyramid_lot`]'s add held by every gate of new risk in turn (the higher low unused while it
/// is held, so each bar asks it again), and the protection held by none.
#[test]
fn every_entry_gate_holds_an_add_and_a_protective_exit_is_never_held_by_them() {
    let (mut h, _lot) = pyramid_lot("PYR_GATES");
    let cause = Cause::Rule(Rule::Pyramid);
    let hold_of = |batch: &ManageBatch| {
        assert!(plans(batch).is_empty(), "held: {:?}", batch.outputs);
        held(batch)
            .into_iter()
            .map(|(_, c, r)| (c, r))
            .collect::<Vec<_>>()
    };
    // Each bar of day 7 closes over the 1,535 swing high: 1,541, 1,543, …; highs two above,
    // far under break-even's 1.5R (1,650).
    let mut close = 1_541;
    let mut index = 2;
    let mut next = |h: &mut Harness| {
        let ohlc = [close - 3, close + 2, close - 4, close];
        let batch = h.bar(7, index, ohlc);
        close += 2;
        index += 1;
        batch
    };

    // A market 15 minutes old: new risk stops (§8), not exits.
    h.market_age = 15 * MINUTE;
    assert_eq!(
        hold_of(&next(&mut h)),
        vec![(cause, HoldReason::StaleEscalation)]
    );
    h.market_age = 0;
    // No book: the add's quote cannot be judged (g15p). The runner's book and the layer's quote
    // are one preflight quote, so none is on record either (4f662043d: the quote's one source).
    h.instrument(INSTRUMENT).book = None;
    h.instrument(INSTRUMENT).quote = QuoteState::Absent;
    assert_eq!(
        hold_of(&next(&mut h)),
        vec![(cause, HoldReason::QuoteUnusable)]
    );
    h.instrument(INSTRUMENT).quote = QuoteState::Usable;
    // A spread wider than 50 bp of the mid holds nothing (정민님 결정 h: the add's link records
    // it), nor do an unknown capital base or the instrument's notional cap already taken (불타기
    // is exempt from the per-instrument cap, 정민님 2026-10-21): the add goes on to the cash —
    // not the add's and its fee.
    h.instrument(INSTRUMENT).book = Some(book(1_600, 1_700));
    h.account().capital_base = None;
    h.account().exposure_by_instrument.insert(
        INSTRUMENT.to_owned(),
        Money::new(2_000_000, 0).expect("held"),
    );
    h.account().cash_available = Some(Money::new(10_000, 0).expect("cash"));
    assert_eq!(hold_of(&next(&mut h)), vec![(cause, HoldReason::CashShort)]);
    h.instrument(INSTRUMENT).book = Some(book(1_699, 1_700));
    h.account().capital_base = Some(Money::new(10_000_000, 0).expect("base"));
    h.account()
        .exposure_by_instrument
        .insert(INSTRUMENT.to_owned(), Money::new(90_000, 0).expect("held"));
    h.account().cash_available = Some(Money::new(10_000_000, 0).expect("cash"));
    // The account refuses new risk (kill, pause, clock, drain).
    h.account().new_risk_block = Some("paused".to_owned());
    assert_eq!(
        hold_of(&next(&mut h)),
        vec![(cause, HoldReason::NewRiskBlocked)]
    );
    // The A11 disclosure gate on the instrument (same hold, recorded once).
    h.account().new_risk_block = None;
    h.disclosures.insert(INSTRUMENT.to_owned(), a11_unread());
    assert!(hold_of(&next(&mut h)).is_empty());
    h.disclosures.remove(INSTRUMENT);

    // Under every one of them the stop still protects: 1,490 breaches the raised 1,502 and the
    // whole lot goes — 100, nothing taken before it (the grid's TP1 left 60).
    h.market_age = 15 * MINUTE;
    h.account().new_risk_block = Some("killed".to_owned());
    let at = h.at(7, "13:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_490);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

/// [`pyramid_lot`]'s lot opened as a setup ladder's (`LadderOrigin::Setup`): `legs`
/// (`(price, shares)`) planned under its entry, the plan's 1R the entry's 100 × (1,500 − 1,400)
/// and each leg's shares down to the 1,400 stop. `arm` is a print of day 0 before the geometry —
/// a leg rests once a print comes within 1 % above it — and the higher low's raise is then taken
/// on [`RAISE_BAR`] as in [`pyramid_lot`] (a bar reads no print, so no leg under the raised stop is
/// written off before the add's bar).
fn pyramid_lot_with_legs(
    tag: &'static str,
    legs: &[(i64, i64)],
    arm: Option<i64>,
) -> (Harness, Lot, Option<String>) {
    use stock_host::composition::manage::{LadderOrigin, PlannedRung, StarterPlan};
    let mut h = Harness::new(&LADDER);
    let mut risk: i64 = 100 * (1_500 - 1_400);
    for (at, qty) in legs {
        risk += qty * (at - 1_400);
    }
    let plan = StarterPlan {
        budget_1r: Money::new(risk, 0).expect("1R"),
        rungs: legs
            .iter()
            .enumerate()
            .map(|(index, &(at, qty))| PlannedRung {
                id: format!("leg{}", index + 2),
                kind: stock_position::RungKind::Ladder,
                price: price(at),
                qty: shares(qty),
            })
            .collect(),
        origin: LadderOrigin::Setup,
    };
    let open = Open {
        structure_lo: Some(1_450),
        ..Open::parity(tag)
    };
    let lot = h
        .try_open_planned(&LADDER, open, Some(&plan))
        .expect("open_entry");
    h.fill_entry(&lot);
    h.bars = ladder_bars();
    open_gates(&mut h, INSTRUMENT);
    let rested = arm.map(|last| {
        let at = h.at(0, "10:05:00");
        let batch = h.mark(INSTRUMENT, at, last);
        let (_, _, plan) = plans(&batch)
            .into_iter()
            .find(|(_, _, plan)| plan.intents[0].side() == Side::Buy)
            .unwrap_or_else(|| panic!("a leg rests: {:?}", batch.outputs));
        plan.intents[0].intent_id().as_str().to_owned()
    });
    add_geometry(&mut h);
    let raise = h.bar(7, 1, RAISE_BAR);
    assert_eq!(rung(&raise), Some(Rule::StructureBreakeven));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    (h, lot, rested)
}

/// 정민님 2026-10-22 (APA US-PAPER-1 10-21: a day-one raise to 49.81 under its 49.85 leg): under
/// the lot's average no automatic raise reaches an armed ladder leg. A setup-ladder lot of 100 at
/// 1,510 with a leg planned at 1,490: the higher low's structural raise to 1,502 (under 1,510, over
/// 1,490) is not taken — the stop stays 1,400, the leg stays planned, the guard is recorded.
#[test]
fn a_raise_under_the_average_never_reaches_an_armed_ladder_leg() {
    use stock_host::composition::manage::{LadderOrigin, PlannedRung, StarterPlan};
    let mut h = Harness::new(&LADDER);
    let plan = StarterPlan {
        budget_1r: Money::new(100 * (1_510 - 1_400) + 50 * (1_490 - 1_400), 0).expect("1R"),
        rungs: vec![PlannedRung {
            id: "leg2".to_owned(),
            kind: stock_position::RungKind::Ladder,
            price: price(1_490),
            qty: shares(50),
        }],
        origin: LadderOrigin::Setup,
    };
    let open = Open {
        entry: 1_510,
        structure_lo: Some(1_450),
        ..Open::parity("RAISE_LEG")
    };
    let lot = h
        .try_open_planned(&LADDER, open, Some(&plan))
        .expect("open_entry");
    h.fill_entry(&lot);
    h.bars = ladder_bars();
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let raise = h.bar(7, 1, RAISE_BAR);
    assert_eq!(rung(&raise), None, "{:?}", raise.outputs);
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    assert_eq!(
        rung_status(&h, &lot, "leg2"),
        stock_position::RungStatus::Planned
    );
    let records: Vec<&str> = raise
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, .. } => Some(code.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        records.contains(&"PM_RAISE_THROUGH_LADDER_LEG"),
        "{:?}",
        raise.outputs
    );
}

/// The status of `lot`'s rung `id`.
fn rung_status(h: &Harness, lot: &Lot, id: &str) -> stock_position::RungStatus {
    h.state(lot)
        .ladder()
        .rungs()
        .iter()
        .find(|rung| rung.id().as_str() == id)
        .unwrap_or_else(|| panic!("rung {id}"))
        .status()
}

/// An armed add withdraws the plan first (ladder `pyramid_armed` p1, preservation map C.8
/// `withdraw_plan`): a setup ladder's lot whose legs are still planned (1,480 × 50, 1,460 × 50 —
/// no print came near them) asks the V4 add on the bar closing 1,542 over the 1,535 swing high.
/// A planned leg holds no order, so the plan is not "open" (g19w passes): the legs are written off
/// on that tick (`LADDER_DISCARD`, nothing released — a planned leg held no claim) and the add
/// goes out on the same tick, ⌊0.5 × 100⌋ = 50 at the close.
#[test]
fn an_armed_add_writes_off_the_planned_legs_and_goes_on_the_same_tick() {
    let (mut h, lot, _) = pyramid_lot_with_legs("PYR_PLAN", &[(1_480, 50), (1_460, 50)], None);
    assert_eq!(
        rung_status(&h, &lot, "leg2"),
        stock_position::RungStatus::Planned
    );
    let add = h.bar(7, 2, ADD_BAR);
    for leg in ["leg2", "leg3"] {
        assert_eq!(
            rung_status(&h, &lot, leg),
            stock_position::RungStatus::Discarded,
            "{leg}: {:?}",
            add.outputs
        );
    }
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
    assert!(held(&add).is_empty(), "{:?}", add.outputs);
    h.assert_tape();
}

/// The same with a leg resting (a print of 1,485 on day 0, within 1 % above leg2's 1,480): the
/// plan is open, so the add's bar holds it `PLAN_WITHDRAWING` (g19w) and asks the resting leg to
/// cancel (p2, `PYRAMID_WITHDRAWS_PLAN`), the planned leg3 written off (p1). The venue's cancel
/// reaps the leg; the next bar closing over the swing high (1,544 — the higher low unused while
/// the add was held) sends the add, 50 at its close.
#[test]
fn an_armed_add_waits_for_a_resting_leg_to_cancel() {
    let (mut h, lot, leg) =
        pyramid_lot_with_legs("PYR_LEG", &[(1_480, 50), (1_460, 50)], Some(1_485));
    let leg = leg.expect("leg2 rests");
    assert_eq!(
        rung_status(&h, &lot, "leg2"),
        stock_position::RungStatus::Working
    );
    let at = h.at(0, "10:05:01");
    h.submit(&leg, at);

    let add = h.bar(7, 2, ADD_BAR);
    assert!(plans(&add).is_empty(), "held: {:?}", add.outputs);
    assert_eq!(
        held(&add)
            .into_iter()
            .map(|(_, cause, reason)| (cause, reason))
            .collect::<Vec<_>>(),
        vec![(Cause::Rule(Rule::Pyramid), HoldReason::PlanWithdrawing)]
    );
    assert_eq!(
        cancels(&add),
        vec![(leg.clone(), CancelReason::PyramidWithdrawsPlan)]
    );
    assert_eq!(
        rung_status(&h, &lot, "leg3"),
        stock_position::RungStatus::Discarded
    );

    let at = h.at(7, "09:40:00");
    let facts = [
        h.fact(&leg, OrderEvent::CancelRequested, at),
        h.fact(
            &leg,
            OrderEvent::CancelAck {
                cancelled_qty: shares(50),
            },
            at,
        ),
    ];
    h.exec(&facts);
    assert_eq!(
        rung_status(&h, &lot, "leg2"),
        stock_position::RungStatus::Reaped
    );

    let next = h.bar(7, 3, [1_542, 1_546, 1_541, 1_544]);
    let (cause, plan) = only_plan(&next);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_544), Purpose::Add));
    h.assert_tape();
}

/// One add at a time (g19l): a person's add still working holds the structural add the higher
/// low asks, `ADD_LIVE` — on a V4 lot one higher low brings one machine add, so the add that
/// works beside it is a person's (K3 retired the grid's second add). A machine add resting when
/// the price falls to the lot's average leaves (l2, `ADD_OUT_OF_PROFIT`), the lot not sold. The
/// stop is at or above the average when the add is asked, so only a part fill lifts the average
/// over a mark above the stop: 20 of the 50 at 1,542 make (150,000 + 20 × 1,542) / 120 = 1,507,
/// the stop staying 1,502 (⌈(180,840 − 10,000) / 120⌉ = 1,424 under it); 1,505 is at or under
/// the 1,507 average, over the 1,502 stop.
#[test]
fn one_add_at_a_time_and_a_resting_add_leaves_when_the_lot_stops_being_a_winner() {
    let (mut h, lot) = pyramid_lot("PYR_ONE");
    let at = h.at(7, "09:31:00");
    h.mark(INSTRUMENT, at, 1_540);
    let (_, outcome) = h.human_add(&person_add(&lot, 20, 1_540), at + NS);
    let persons = sent_add(outcome);
    h.submit(&persons, at + 2 * NS);
    let again = h.bar(7, 2, ADD_BAR);
    assert!(plans(&again).is_empty(), "{:?}", again.outputs);
    assert_eq!(
        held(&again),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::AddLive
        )]
    );

    let (mut h, lot) = pyramid_lot("PYR_FALL");
    let add = h.bar(7, 2, ADD_BAR);
    let resting = intent_of(&only_plan(&add).1);
    let at = h.at(7, "09:45:05");
    h.submit(&resting, at);
    h.fill(&resting, "fill-add-part", 20, 1_542, at);
    assert_eq!(h.state(&lot).avg_price(), price(1_507));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    let fall = h.mark(INSTRUMENT, h.at(7, "10:20:00"), 1_505);
    assert!(plans(&fall).is_empty(), "{:?}", fall.outputs);
    assert_eq!(
        cancels(&fall),
        vec![(resting, CancelReason::AddOutOfProfit)]
    );
}

/// No structural add without a new high: after the raise, a close at the 1,535 swing high, not
/// over it, asks nothing and holds nothing (K3 retired the grid add's conviction lean — the
/// structural add reads none, `propose_structural_add`).
#[test]
fn no_structural_add_without_a_new_high() {
    let (mut h, _lot) = pyramid_lot("PYR_NO_HIGH");
    let below = h.bar(7, 2, [1_538, 1_540, 1_533, 1_535]);
    assert!(plans(&below).is_empty() && held(&below).is_empty());
}

/// 8th audit part B LOW (de 22fbed432, lead 6e 10-15): a machine add is held to the pair's other
/// lots, as a person's add and entry are. [`pyramid_lot`]'s lot with a second lot of the same
/// account and instrument opened beside it, both raised to 1,502 on [`RAISE_BAR`]; at 09:31 a
/// person raises the second lot's stop to 1,542 under the 1,543 mark — the price the structural
/// add would buy at. On [`ADD_BAR`] (judged lot by lot, the adding lot first) the add is asked
/// and held `ADD_REFUSED` naming the second lot, `BELOW_INVALIDATION`: no buy at or under the
/// line that invalidates another lot of the pair. The second lot's breach of its 1,542 on the
/// same bar sells it whole — the protective path meets no pair check.
#[test]
fn a_machine_add_is_held_to_the_other_lots_of_its_pair() {
    let (mut h, adding) = ladder_lot("PYR_PAIR_A");
    let other = h.open(
        &LADDER,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("PYR_PAIR_B")
        },
    );
    h.fill_entry(&other);
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let raise = h.bar(7, 1, RAISE_BAR);
    assert!(plans(&raise).is_empty(), "{:?}", raise.outputs);
    for lot in [&adding, &other] {
        assert_eq!(h.state(lot).stop(), Some(price(1_502)));
    }
    let at = h.at(7, "09:31:00");
    h.mark(INSTRUMENT, at, 1_543);
    let (_, raised) = h.stop_raise(&other, 1_542, at + NS);
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );

    let add = h.bar(7, 2, ADD_BAR);
    assert_eq!(
        held(&add),
        vec![(
            adding.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::AddRefused
        )],
        "{:?}",
        add.outputs
    );
    let [(reason, detail)] = details(&add).try_into().expect("one hold with its detail");
    assert_eq!(reason, HoldReason::AddRefused);
    assert!(
        detail.starts_with("BELOW_INVALIDATION: ")
            && detail.contains(&other.position_id)
            && detail.contains("stop 1542"),
        "{detail}"
    );
    let sold: Vec<_> = plans(&add)
        .into_iter()
        .map(|(position, cause, plan)| (position, cause, sell(&plan)))
        .collect();
    assert_eq!(
        sold,
        vec![(
            other.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            (Purpose::ProtectiveExit, 100, None)
        )],
        "no buy; the other lot's protective sell: {:?}",
        add.outputs
    );
}

/// MUST-FIX 1 (2026-10-04 audit): the calls of one decision instant share the
/// account's free cash. Two lots' adds on the same bar close, cash for one:
/// the first goes out, the second holds `CASH_SHORT` — and the third lot's
/// protective exit on the same bar goes out whatever the buys did.
///
/// The adding lots are [`pyramid_lot`]'s on two instruments (K3 retired the grid's pyramid):
/// each its own daily geometry and its higher low's raise to 1,502 on bar 1 of day 7, both adds
/// asked on bar 2.
#[test]
fn two_adds_on_one_bar_share_the_tick_cash_and_the_exit_still_goes() {
    let mut h = Harness::new(&LADDER);
    h.bars = ladder_bars();
    let structural = |tag: &'static str, instrument: &'static str| Open {
        instrument,
        structure_lo: Some(1_450),
        ..Open::parity(tag)
    };
    let a = h.open(&LADDER, structural("A", INSTRUMENT));
    let b = h.open(&LADDER, structural("B", OTHER));
    let c = h.open(&LADDER, structural("C", THIRD));
    for lot in [&a, &b, &c] {
        h.fill_entry(lot);
    }
    for instrument in [INSTRUMENT, OTHER] {
        open_gates(&mut h, instrument);
        add_geometry_of(&mut h, instrument);
        h.bar_with(BarSpec {
            instrument,
            ..BarSpec::at(7, 1, RAISE_BAR)
        });
    }
    for lot in [&a, &b] {
        assert_eq!(h.state(lot).stop(), Some(price(1_502)));
    }
    // Cash for one add of 50 at 1,542 (77,100 and its fee), not for two.
    h.account().cash_available = Some(Money::new(100_000, 0).expect("cash"));

    let add_a = h.bar(7, 2, ADD_BAR);
    let (cause, plan) = only_plan(&add_a);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));

    let add_b = h.bar_with(BarSpec {
        instrument: OTHER,
        ..BarSpec::at(7, 2, ADD_BAR)
    });
    assert!(plans(&add_b).is_empty(), "{:?}", add_b.outputs);
    assert_eq!(
        held(&add_b),
        vec![(
            b.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::CashShort
        )]
    );
    // The amounts it compared, machine-readable beside the sentence.
    let [evidence] = evidences(&add_b).try_into().expect("one hold");
    let amounts: Vec<(&str, i64)> = evidence
        .amounts
        .iter()
        .map(|(name, money)| (*name, money.raw()))
        .collect();
    let [("needed", needed), ("free", free)] = amounts.as_slice() else {
        panic!("needed and free: {amounts:?}")
    };
    assert!(needed > free, "{amounts:?}");
    assert_eq!(
        details(&add_b),
        vec![(
            HoldReason::CashShort,
            format!("the add needs {needed} with {free} free after this call's buys")
        )]
    );

    let exit_c = h.bar_with(BarSpec {
        instrument: THIRD,
        ..BarSpec::at(7, 2, BREACH_BAR)
    });
    let (cause, plan) = only_plan(&exit_c);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    let _ = c;
}

/// 정민님 결정 h (2026-10-13): the entry's 50 bp spread is recorded on a ⑥.5
/// add, never a hold — over a 1,600 / 1,700 book the add still goes out, its
/// link carrying `spread_bp` (2 × 100 / 3,300 of the mid, floored: 606) and
/// `spread_above_cap` 1. The add is [`pyramid_lot`]'s structural one (K3).
#[test]
fn a_wide_spread_is_recorded_on_the_add_and_holds_nothing() {
    let (mut h, _lot) = pyramid_lot("PYR_SPREAD");
    h.instrument(INSTRUMENT).book = Some(book(1_600, 1_700));
    let add = h.bar(7, 2, ADD_BAR);
    let (cause, _) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    let pm = pm_link(&add).expect("the decision is on the tape");
    let number = |label: &str| {
        pm.item
            .numeric()
            .iter()
            .find(|n| n.label() == label)
            .map(|n| n.raw())
    };
    assert_eq!(number("spread_bp"), Some(606));
    assert_eq!(number("spread_above_cap"), Some(1));
}

/// 정민님 X6 (2026-10-13): a ladder profile lot's capped buys after the entry — a holding
/// revision's legs and the absorption add; a pyramid add is exempt from every instrument cap
/// (정민님 2026-10-21) — are held to the profile's instrument cap — S03S 1.1.0's C3
/// `ladder_profile_notional_cap_pct` 30 % — not the account's per-instrument cap; a package
/// without a profile has none, and its lots keep the account's.
#[test]
fn a_ladder_profile_package_caps_its_revised_legs_at_the_profile_cap() {
    let s03s = verified(
        &include_str!("../../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.1.0/strategy.toml")
            .replace("\r\n", "\n"),
    );
    let manage =
        ManageRuntime::new([&s03s, LazyLock::force(&CANONICAL)]).expect("both packages load");
    assert_eq!(
        manage.profile_cap_ppm(&s03s.compiled.package_hash),
        Some(300_000)
    );
    assert_eq!(
        manage.profile_cap_ppm(&CANONICAL.compiled.package_hash),
        None
    );
}

/// 정민님 2026-10-21 "불타기는 예외 불타기는 30퍼 이상 보유 가능": a pyramid add is not held to
/// the per-instrument notional cap. [`pyramid_lot`]'s instrument already commits all of its
/// 20 % cap (2,000,000 of the 10,000,000 capital base) and the structural add still goes out at
/// its full half of the base, 50 at 1,542 — the instrument past the cap; with the capital base
/// unknown too there is nothing for it to be held to. The cap still holds a new entry and an
/// entry's planned tranches (`tests/plan.rs` `the_notional_cap_is_thirty_percent_to_the_won`,
/// `the_notional_cap_still_clips_after_the_tier`), a holding revision's legs and the absorption
/// add (`AddCap::Held`).
#[test]
fn a_pyramid_add_takes_the_instrument_past_its_notional_cap() {
    let (mut h, _lot) = pyramid_lot("PYR_OVER_CAP");
    h.account().exposure_by_instrument.insert(
        INSTRUMENT.to_owned(),
        Money::new(2_000_000, 0).expect("held"),
    );
    let add = h.bar(7, 2, ADD_BAR);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));

    let (mut h, _lot) = pyramid_lot("PYR_NO_BASE");
    h.account().capital_base = None;
    h.account().per_instrument_cap_ppm = None;
    let add = h.bar(7, 2, ADD_BAR);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
}

/// 정민님 2026-10-21 "미장 불타기 켜라": a US lot that is not a playbook lot (SB-75 had turned
/// ⑥.5 on for a US playbook lot only) — `S04_SWING_BREAKOUT@1.4.0`'s structural ladder — takes
/// the §7-1b add under the same conditions as [`pyramid_lot`]'s KR lot, in cents on the same raw
/// numbers: 100 at $15.00, H $14.00; the daily higher low raises the stop to $15.02 — on a close of
/// $16.10, a dollar of room over it (the entry's D1 ATR $1.00: 2026-10-28, a raise keeps one ATR
/// under the price) — then the close $15.42 over the $15.35 swing high asks half the base, 50 at
/// $15.42, in the New York `REGULAR` session. A US instrument has no VI
/// (`ViState::NotApplicable`, the runner's) and its instrument cap is not read.
#[test]
fn a_us_ladder_lot_takes_the_structural_add_as_a_kr_lot_does() {
    let mut h = Harness::us(&LADDER);
    let lot = h.open(
        &LADDER,
        Open {
            instrument: US_INSTRUMENT,
            structure_lo: Some(1_450),
            atr: Some(1),
            ..Open::parity("US_PYR")
        },
    );
    h.fill_entry(&lot);
    h.bars = ladder_bars_of(MarketId::Us);
    let account = h.account();
    account.cash_available = Some(Money::new(1_000_000_000, 2).expect("cash"));
    account.buy_commission = Some(Fixed::new(15, 5).expect("rate"));
    account.capital_base = Some(Money::new(1_000_000_000, 2).expect("base"));
    account.per_instrument_cap_ppm = Some(300_000);
    account.exposure_by_instrument.insert(
        US_INSTRUMENT.to_owned(),
        Money::new(300_000_000, 2).expect("held: the whole 30 % cap"),
    );
    let gates = h.instrument(US_INSTRUMENT);
    gates.vi = ViState::NotApplicable;
    gates.book = Some(
        stock_execution::PreflightQuote::new(
            Price::new(1_649, 2).expect("bid"),
            Price::new(1_650, 2).expect("ask"),
            shares(100),
            shares(100),
            0,
            Quality::Healthy,
        )
        .expect("book"),
    );
    add_geometry_of(&mut h, US_INSTRUMENT);
    let us_bar = |index, ohlc| BarSpec {
        instrument: US_INSTRUMENT,
        ..BarSpec::at(7, index, ohlc)
    };
    let raise = h.bar_with(us_bar(1, [1_538, 1_612, 1_536, 1_610]));
    assert_eq!(rung(&raise), Some(Rule::StructureBreakeven));
    assert!(plans(&raise).is_empty(), "no add on the raise's tick");
    assert_eq!(
        h.state(&lot).stop(),
        Some(Price::new(1_502, 2).expect("stop"))
    );
    let add = h.bar_with(us_bar(2, ADD_BAR));
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
}

/// MUST-FIX 2 (2026-10-04 audit): a working add is withdrawn a minute before
/// the regular session ends — a `DAY` limit resting into the KR closing call
/// auction could fill at its single price below the average with no print to
/// see it — and not a minute earlier.
#[test]
fn a_working_add_is_withdrawn_before_the_closing_auction() {
    let (mut h, _lot) = pyramid_lot("PYR_WINDOW");
    let add = h.bar(7, 2, ADD_BAR);
    let intent = intent_of(&only_plan(&add).1);
    h.submit(&intent, h.at(7, "09:45:05"));
    let early = h.clock(h.at(7, "15:18:30"));
    assert!(cancels(&early).is_empty(), "{:?}", early.outputs);
    let late = h.clock(h.at(7, "15:19:00"));
    assert_eq!(
        cancels(&late),
        vec![(intent, CancelReason::AddWindowClosed)]
    );
}

/// The VI gate of an add (`STRATEGY.md` §5-1 X-3): no real-time VI state holds
/// it (`VI_UNKNOWN` — the runner's KR state today), a VI in force or ended
/// less than 60 s ago holds it, a clear state lets it out — and a working add
/// is withdrawn once the state is not clear.
#[test]
fn an_unknown_or_active_vi_holds_the_add_and_withdraws_a_working_one() {
    let (mut h, lot) = pyramid_lot("PYR_VI");
    let cause = Cause::Rule(Rule::Pyramid);
    h.instrument(INSTRUMENT).vi = ViState::Unknown {
        why: ViUnknown::NoObservation,
    };
    // Each close over the 1,535 swing high asks the structural add while it is held.
    let unknown = h.bar(7, 2, ADD_BAR);
    assert!(plans(&unknown).is_empty());
    assert_eq!(
        held(&unknown),
        vec![(lot.position_id.clone(), cause, HoldReason::ViUnknown)]
    );
    // A VI that ended 30 s before the next bar's decision: the resume hold.
    let next_decision = h.at(7, "10:00:01");
    h.instrument(INSTRUMENT).vi = ViState::Clear {
        last_active_ns: Some(next_decision - 30 * NS),
    };
    let resuming = h.bar(7, 3, [1_542, 1_547, 1_541, 1_545]);
    assert!(plans(&resuming).is_empty());
    assert_eq!(
        held(&resuming),
        vec![(lot.position_id.clone(), cause, HoldReason::ViActive)]
    );
    h.instrument(INSTRUMENT).vi = ViState::Clear {
        last_active_ns: None,
    };
    let clear = h.bar(7, 4, [1_545, 1_550, 1_544, 1_548]);
    let intent = intent_of(&only_plan(&clear).1);
    h.submit(&intent, h.at(7, "10:15:05"));
    h.instrument(INSTRUMENT).vi = ViState::Active;
    let halted = h.clock(h.at(7, "10:16:00"));
    assert_eq!(cancels(&halted), vec![(intent, CancelReason::AddViHalt)]);
}

// ── the exit forecast's runner inputs (`forecast_inputs.rs`) ────────────────

/// The session's activity of a calm bar: RVOL 1.0 (the volume axis present,
/// contributing nothing) and the 1,500 VWAP.
const MILD: Activity = Activity {
    rvol_bp: 10_000,
    turnover: 1_500_000,
    volume: 1_000,
};

fn mild(day: u32, index: i64, ohlc: [i64; 4]) -> BarSpec {
    BarSpec {
        activity: Some(MILD),
        ..BarSpec::at(day, index, ohlc)
    }
}

/// The scenario's structural level is the lot's: frozen at the entry when it
/// lies below the limit the entry pays (the legacy `structure_lo <
/// entry_px` guard), kept across a restart, and not frozen at the limit.
#[test]
fn the_scenario_structure_floor_is_frozen_below_the_limit_and_survives_a_restart() {
    let (mut h, lot) = filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("FLOOR")
        },
    );
    assert_eq!(
        h.lot(&lot).memory().entry_structure_lo(),
        Some(price(1_450))
    );
    h.restart();
    assert_eq!(
        h.lot(&lot).memory().entry_structure_lo(),
        Some(price(1_450))
    );

    let (h, lot) = filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_500),
            ..Open::parity("FLOOR_AT_LIMIT")
        },
    );
    assert_eq!(h.lot(&lot).memory().entry_structure_lo(), None);
    let (h, lot) = filled(&CANONICAL, Open::parity("NO_FLOOR"));
    assert_eq!(h.lot(&lot).memory().entry_structure_lo(), None);
}

/// §7-1 ① 연속 관측: the streak the forecast reads is the Python
/// `evaluate_anticipatory_exit` transition over the closed bars
/// (`fixtures/forecast_inputs/parity.json`), each decision reading the
/// streak before its own close — and a restart in the middle continues it.
#[test]
fn the_below_structure_streak_follows_the_python_and_survives_a_restart() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/forecast_inputs/parity.json"))
            .expect("fixture");
    let cases = fixture["anticipatory"].as_array().expect("cases");
    assert_eq!(cases.len(), 2);
    let whole = |value: &serde_json::Value| -> i64 {
        let text = value.as_str().expect("repr");
        let parsed: f64 = text.parse().expect("float");
        #[allow(clippy::cast_possible_truncation)]
        let raw = parsed as i64;
        #[allow(clippy::cast_precision_loss)]
        let back = raw as f64;
        assert!((back - parsed).abs() < f64::EPSILON, "{text}");
        raw
    };
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let level = whole(&case["structure_lo"]);
        let (mut h, lot) = filled(
            &CANONICAL,
            Open {
                structure_lo: Some(level),
                ..Open::parity("STREAK")
            },
        );
        let steps = case["steps"].as_array().expect("steps");
        for (index, step) in steps.iter().enumerate() {
            if index == 4 {
                h.restart();
            }
            let before = step["streak_before"].as_u64().expect("before");
            assert_eq!(
                u64::from(h.lot(&lot).memory().below_streak()),
                before,
                "{name} step {index} before"
            );
            let close = whole(&step["price"]);
            let batch = h.bar(
                0,
                i64::try_from(index + 1).expect("index"),
                [close, close + 5, close - 5, close],
            );
            assert!(
                plans(&batch).is_empty() && !decided(&batch, Cause::AnticipatoryStop),
                "{name} step {index}: {:?}",
                batch.outputs
            );
            assert_eq!(
                u64::from(h.lot(&lot).memory().below_streak()),
                step["streak_after"].as_u64().expect("after"),
                "{name} step {index} after"
            );
        }
    }
}

/// ③.42 on the edge (`manage_grid_parity.json` `reverse_signal_edge_*`):
/// above the VWAP and under the frozen 1,450 with a neutral RVOL is a HOLD
/// lean on its own; the next close reads the streak the first one left
/// (thesis −1.5 × 1/3) and leans EXIT. The exit is never held by the gates
/// of new risk (kill, A11, VI), which only an add reads.
#[test]
fn a_close_under_the_frozen_structure_feeds_the_next_lean_and_the_exit_ignores_the_entry_gates() {
    let (mut h, lot) = filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("EDGE")
        },
    );
    let under = Activity {
        rvol_bp: 10_000,
        turnover: 1_430_000,
        volume: 1_000,
    };
    // Structure: above the 1,430 VWAP +0.5, under the level −1.0, in the
    // middle of the day's range — −0.5 with a neutral RVOL on two axes: a
    // HOLD lean, reading no streak yet.
    let first = h.bar_with(BarSpec {
        activity: Some(under),
        ..BarSpec::at(0, 1, [1_446, 1_452, 1_436, 1_445])
    });
    assert!(first.outputs.is_empty(), "{:?}", first.outputs);
    assert_eq!(h.lot(&lot).memory().below_streak(), 1);
    // Every gate of new risk closed: the account killed, the A11 gate, a VI
    // in force.
    h.account().new_risk_block = Some("killed".to_owned());
    h.disclosures.insert(INSTRUMENT.to_owned(), a11_unread());
    h.instrument(INSTRUMENT).vi = ViState::Active;
    // The same structure −0.5, and the streak of one: thesis −0.5, −1.0 — an
    // EXIT lean on a loser under its structure.
    let exit = h.bar_with(BarSpec {
        activity: Some(under),
        ..BarSpec::at(0, 2, [1_446, 1_450, 1_438, 1_442])
    });
    assert_eq!(rung(&exit), Some(Rule::ReverseSignal));
    assert_eq!(sell(&only_plan(&exit).1), (Purpose::Exit, 100, None));
}

// ── §7-1 조기청산 ① 선제손절 · ③ 종가확정 이탈 ─────────────────────────────────

/// Reads a fixture float written as `repr` text.
fn repr(value: &serde_json::Value) -> f64 {
    value.as_str().expect("repr text").parse().expect("a float")
}

/// A whole-won price written as `repr` text (`"1445.0"`).
fn whole_won(value: &serde_json::Value) -> i64 {
    let parsed = repr(value);
    #[allow(clippy::cast_possible_truncation)]
    let raw = parsed as i64;
    #[allow(clippy::cast_precision_loss)]
    let back = raw as f64;
    assert!((back - parsed).abs() < f64::EPSILON, "{parsed} is whole");
    raw
}

/// A lot frozen at the 1,450 level whose first bar reached 1,560 (MFE 0.6R):
/// ③.42 refuses a reverse signal at MFE ≥ 0.5R, the giveback arms at 1R and
/// the break-even fallback at 0.75R, so below 1,450 the lattice is silent and
/// what fires is ① alone.
fn early_exit_lot(tag: &'static str) -> (Harness, Lot) {
    let (mut h, lot) = filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity(tag)
        },
    );
    let first = h.bar_with(mild(0, 1, [1_500, 1_560, 1_495, 1_555]));
    assert!(first.outputs.is_empty(), "{:?}", first.outputs);
    assert_eq!(h.lot(&lot).memory().below_streak(), 0);
    (h, lot)
}

/// One closed bar at `close` carrying `rvol` (none = no activity fact).
fn under(day: u32, index: i64, close: i64, rvol: Option<f64>) -> BarSpec {
    BarSpec {
        activity: rvol.map(|rvol| Activity {
            // The fixture's RVOLs are exact at four decimals.
            #[allow(clippy::cast_possible_truncation)]
            rvol_bp: (rvol * 10_000.0).round() as i64,
            turnover: 1_450_000,
            volume: 1_000,
        }),
        ..BarSpec::at(day, index, [close, close + 3, close - 3, close])
    }
}

/// §7-1 ① 선제손절 against the Python (`fixtures/forecast_inputs/parity.json`
/// `anticipatory_exit`, `evaluate_anticipatory_exit` at `13dc15eb` with the
/// default `AnticipatoryParams` 3 · 1.5): three closes in a row under the
/// level on an RVOL of at least 1.5 sell the whole lot at market,
/// discretionary; an RVOL under 1.5 or unknown holds while the streak grows;
/// a close back at the level resets it.
#[test]
fn the_anticipatory_stop_follows_the_python_close_by_close() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/forecast_inputs/parity.json"))
            .expect("fixture");
    let cases = fixture["anticipatory_exit"].as_array().expect("cases");
    assert_eq!(cases.len(), 4);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        assert_eq!(case["confirm_polls"], 3, "{name}");
        assert!(
            (repr(&case["rvol_min"]) - 1.5).abs() < f64::EPSILON,
            "{name}"
        );
        assert_eq!(whole_won(&case["structure_lo"]), 1_450, "{name}");
        let (mut h, lot) = early_exit_lot("ANTICIPATORY");
        let steps = case["steps"].as_array().expect("steps");
        for (index, step) in steps.iter().enumerate() {
            let close = whole_won(&step["price"]);
            let rvol = step["rvol"].as_str().map(|_| repr(&step["rvol"]));
            let bar = i64::try_from(index + 2).expect("index");
            let batch = h.bar_with(under(0, bar, close, rvol));
            assert_eq!(
                u64::from(h.lot(&lot).memory().below_streak()),
                step["streak_after"].as_u64().expect("after"),
                "{name} step {index}"
            );
            if step["should_exit"].as_bool().expect("bool") {
                let (cause, plan) = only_plan(&batch);
                assert_eq!(cause, Cause::AnticipatoryStop, "{name} step {index}");
                assert_eq!(sell(&plan), (Purpose::Exit, 100, None), "{name}");
                assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
                assert_eq!(index + 1, steps.len(), "{name}: the exit is the last step");
            } else {
                assert!(
                    plans(&batch).is_empty() && !decided(&batch, Cause::AnticipatoryStop),
                    "{name} step {index} ({}): {:?}",
                    step["reason"],
                    batch.outputs
                );
            }
        }
        h.assert_tape();
    }
}

/// ① is a discretionary exit: the gates of new risk (kill, A11, VI) never
/// hold it; broker truth that is not fresh does, and the exit goes on the
/// next close once it is — a held ① sends nothing and moves no stop.
#[test]
fn the_anticipatory_stop_ignores_the_entry_gates_and_waits_for_fresh_truth() {
    let (mut h, lot) = early_exit_lot("ANT_GATES");
    h.bar_with(under(0, 2, 1_445, Some(2.0)));
    h.bar_with(under(0, 3, 1_440, Some(2.0)));
    h.account().new_risk_block = Some("killed".to_owned());
    h.disclosures.insert(INSTRUMENT.to_owned(), a11_unread());
    h.instrument(INSTRUMENT).vi = ViState::Active;
    h.instrument(INSTRUMENT).truth_fresh = false;
    let held_exit = h.bar_with(under(0, 4, 1_438, Some(2.0)));
    assert!(plans(&held_exit).is_empty(), "{:?}", held_exit.outputs);
    assert_eq!(
        held(&held_exit),
        vec![(
            lot.position_id.clone(),
            Cause::AnticipatoryStop,
            HoldReason::TruthNotFresh
        )]
    );
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    h.instrument(INSTRUMENT).truth_fresh = true;
    let exit = h.bar_with(under(0, 5, 1_437, Some(2.0)));
    let (cause, plan) = only_plan(&exit);
    assert_eq!(cause, Cause::AnticipatoryStop);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    assert_eq!(
        intent_of(&plan),
        format!(
            "pm:{}:ANTICIPATORY_STOP:{}",
            lot.lot_id,
            h.at(0, "09:00:00") + 6 * BAR + NS
        )
    );
}

/// Whether `batch` records `cause` going as the protective sell after its wait on the market's
/// data (FIX-1028, `PM_EXIT_QUOTE_FALLBACK`).
fn fell_back(batch: &ManageBatch, cause: Cause) -> bool {
    batch.outputs.iter().any(|output| {
        matches!(
            output,
            ManageOutput::Recorded { cause: recorded, code, .. }
                if *recorded == cause && code == EXIT_QUOTE_FALLBACK
        )
    })
}

/// ① decided on the bar that closes at `open + 5 BAR` (its decision a second later), the quote
/// `quote` and the market `age` old then: the lot and that decision's instant.
fn anticipatory_held(tag: &'static str, quote: QuoteState, age: i64) -> (Harness, Lot, i64) {
    let (mut h, lot) = early_exit_lot(tag);
    h.bar_with(under(0, 2, 1_445, Some(2.0)));
    h.bar_with(under(0, 3, 1_440, Some(2.0)));
    h.instrument(INSTRUMENT).quote = quote;
    h.market_age = age;
    let held_exit = h.bar_with(under(0, 4, 1_438, Some(2.0)));
    assert!(plans(&held_exit).is_empty(), "{:?}", held_exit.outputs);
    let reason = if age > 0 {
        HoldReason::StaleEscalation
    } else {
        HoldReason::QuoteUnusable
    };
    assert!(
        held(&held_exit).contains(&(lot.position_id.clone(), Cause::AnticipatoryStop, reason)),
        "{:?}",
        held_exit.outputs
    );
    let decided = h.open_at(0, 0) + 5 * BAR + NS;
    (h, lot, decided)
}

/// FIX-1028: ① held on the quote (`QUOTE_UNUSABLE`) waits at most `EXIT_QUOTE_WAIT_NS` (60 s). No
/// bar asks it again before the next one, so the engine clock sells it at the minute — the
/// protective `MARKET` sell of the whole lot, recorded once; at 59 s nothing goes. A later bar
/// that does not sell it withdraws the wait: the decision it waited on no longer stands.
#[test]
fn a_held_anticipatory_stop_goes_as_the_protective_sell_after_a_minute() {
    assert_eq!(EXIT_QUOTE_WAIT_NS, MINUTE);
    let (mut h, lot, decided) = anticipatory_held("ANT_QUOTE", QuoteState::Unusable, 0);
    let early = h.clock(decided + EXIT_QUOTE_WAIT_NS - NS);
    assert!(plans(&early).is_empty(), "{:?}", early.outputs);
    let sent = h.clock(decided + EXIT_QUOTE_WAIT_NS);
    let (cause, plan) = only_plan(&sent);
    assert_eq!(cause, Cause::AnticipatoryStop);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert!(
        fell_back(&sent, Cause::AnticipatoryStop),
        "{:?}",
        sent.outputs
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);

    let (mut h, lot, _) = anticipatory_held("ANT_QUOTE_GONE", QuoteState::Unusable, 0);
    let back = h.bar_with(under(0, 5, 1_460, Some(2.0)));
    assert!(plans(&back).is_empty(), "{:?}", back.outputs);
    let after = h.clock(h.open_at(0, 0) + 6 * BAR + 2 * NS);
    assert!(plans(&after).is_empty(), "{:?}", after.outputs);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
}

/// FIX-1028, the market's age: ① held `STALE_ESCALATION` on a market 30 minutes old waits the same
/// minute, then goes as the protective sell while the market stays that old.
#[test]
fn an_anticipatory_stop_held_on_a_stale_market_goes_as_the_protective_sell_after_a_minute() {
    let (mut h, _, decided) = anticipatory_held("ANT_STALE", QuoteState::Usable, 30 * MINUTE);
    let early = h.clock(decided + EXIT_QUOTE_WAIT_NS - NS);
    assert!(plans(&early).is_empty(), "{:?}", early.outputs);
    let sent = h.clock(decided + EXIT_QUOTE_WAIT_NS);
    let (cause, plan) = only_plan(&sent);
    assert_eq!(cause, Cause::AnticipatoryStop);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert!(
        fell_back(&sent, Cause::AnticipatoryStop),
        "{:?}",
        sent.outputs
    );
}

/// A lot without a frozen structural level has no ① (the legacy's
/// `no_structure_level`), and the stop still protects it.
#[test]
fn no_frozen_level_no_anticipatory_stop() {
    let (mut h, lot) = filled(&CANONICAL, Open::parity("NO_LEVEL"));
    h.bar_with(mild(0, 1, [1_500, 1_560, 1_495, 1_555]));
    for bar in 2..6 {
        let batch = h.bar_with(under(0, bar, 1_430, Some(3.0)));
        assert!(
            plans(&batch).is_empty() && !decided(&batch, Cause::AnticipatoryStop),
            "{:?}",
            batch.outputs
        );
    }
    assert_eq!(h.lot(&lot).memory().below_streak(), 0);
}

impl Harness {
    /// `on_close_confirm` with a print of `last` that traded at `traded`.
    fn close_confirm(&mut self, at: i64, last: i64, traded: i64) -> ManageBatch {
        let fact = fact(
            "KIS_WS",
            "kr-s1",
            INSTRUMENT,
            (traded, traded),
            BTreeMap::from([("close".to_owned(), price(last))]),
            self.mark_quality,
        );
        self.delivery += 1;
        self.refresh(at);
        let batch = self
            .manage
            .on_close_confirm(
                &Mark {
                    fact: &fact,
                    price: price(last),
                    session: self.calendar.session_state(at).ok(),
                    delivery_seq: self.delivery,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_close_confirm");
        self.absorb(&batch);
        batch
    }
}

/// `STRATEGY.md` §7-1 ③ 종가확정 이탈 = the §4-1 X confirmation (51f87cd4a; the judgement of a
/// lot without the model went with K3, d61bc613e): an X-model lot (`S04_SWING_BREAKOUT@1.3.0`,
/// [`X_MODEL`]) whose X is 1,450 is judged on the closing call's print against
/// X × (1 − 50 bp) = 1,442.75 — 1,443 and over hold (the judgement recorded, nothing sold), 1,442
/// confirms the break and, under the 1,500 average, sells the whole lot at market
/// `EXIT_BY_AVG_STOP_LOSS`. The window is the closing call auction while orders match: 15:20
/// opens it, 15:19:59 is before it, 15:30 and after decide nothing but the session's hold (the VI
/// extension aside, `invalidation_model` `the_closing_judgement_follows_a_vi_extended_close`).
#[test]
fn an_x_lots_close_break_is_judged_in_the_closing_call_while_orders_match() {
    for (last, breaks) in [
        (1_443, false),
        (1_442, true),
        (1_450, false),
        (1_500, false),
    ] {
        let (mut h, lot) = filled(
            &X_MODEL,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity("X_CLOSE")
            },
        );
        let at = h.at(0, "15:25:00");
        let traded = h.at(0, "15:19:59");
        let batch = h.close_confirm(at, last, traded);
        let judged = h.lot(&lot).memory().x_confirm().expect("judged");
        assert_eq!(judged.broken, breaks, "{last}");
        if breaks {
            let (cause, plan) = only_plan(&batch);
            assert_eq!(cause, Cause::ExitByAvgStopLoss, "{last}");
            assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
            assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
            h.assert_tape();
        } else {
            assert!(batch.outputs.is_empty(), "{last}: {:?}", batch.outputs);
        }
    }
    // The window, on a print under the line.
    for (hms, opens) in [
        ("15:19:59", false),
        ("15:20:00", true),
        ("15:25:00", true),
        ("15:29:59", true),
        ("15:30:00", false),
        ("15:39:59", false),
        ("09:00:00", false),
    ] {
        let (mut h, _lot) = filled(
            &X_MODEL,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity("X_WINDOW")
            },
        );
        let at = h.at(0, hms);
        let traded = at.min(h.at(0, "15:19:59"));
        let batch = h.close_confirm(at, 1_442, traded);
        assert_eq!(!plans(&batch).is_empty(), opens, "{hms}");
        // Not fired: nothing decided, or held by the session alone, never by another gate.
        assert!(
            opens
                || held(&batch)
                    .iter()
                    .all(|(_, _, reason)| *reason == HoldReason::SessionClosed),
            "{hms}: {:?}",
            batch.outputs
        );
    }
}

/// 2026-10-28 (lead decision, the re-entry cooldown): an X-model lot sold `EXIT_BY_AVG_STOP_LOSS`
/// in the closing call (1,442 under X × (1 − 50 bp), under the 1,500 average) and filled closes with
/// a cooldown on its instrument — named by `ManageRuntime::cooldown_gates` the rest of that session
/// (day 0) and the whole next one (day 1), gone the session after (day 2); a restart (the closed
/// lot restored from its `position_state` row) keeps it. A lot still open, or another account,
/// names none.
#[test]
fn a_stop_loss_exit_starts_a_reentry_cooldown_through_the_next_session() {
    let (mut h, lot) = filled(
        &X_MODEL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("X_COOLDOWN")
        },
    );
    let instrument = h.state(&lot).instrument_id().as_str().to_owned();
    let gates = |h: &Harness, at: i64| h.manage.cooldown_gates(ACCOUNT, &h.calendar, at);
    let close = h.at(0, "15:25:00");
    assert!(gates(&h, close).is_empty(), "an open lot names none");
    let batch = h.close_confirm(close, 1_442, h.at(0, "15:19:59"));
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    let exit = intent_of(&plan);
    h.submit(&exit, close + 1);
    let closed = h.fill(&exit, "fill-stop", 100, 1_442, close + 2);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    // Item 7 (2026-10-28): the lot closed by its first exit — its EXIT note names the cause, and so
    // does the closing sell a boot reads off the closed lot (`ManagedLot::closing_exit`).
    assert!(
        closed
            .notes
            .iter()
            .any(|note| note.rule == "EXIT_BY_AVG_STOP_LOSS"),
        "{:?}",
        closed.notes
    );
    assert_eq!(
        h.lot(&lot).closing_exit(),
        Some((exit.clone(), "EXIT_BY_AVG_STOP_LOSS".to_owned()))
    );

    for (day, hms, held) in [
        (0, "15:40:00", true),
        (1, "09:00:00", true),
        (1, "15:30:00", true),
        (2, "09:00:00", false),
    ] {
        assert_eq!(
            gates(&h, h.at(day, hms)).contains_key(&instrument),
            held,
            "day {day} {hms}"
        );
    }
    let gate = gates(&h, h.at(1, "10:00:00"))
        .remove(&instrument)
        .expect("in force");
    assert_eq!(gate.cause, "EXIT_BY_AVG_STOP_LOSS");
    assert!(gate.until_day.is_some_and(|until| until > gate.exit_day));
    assert!(
        h.manage
            .cooldown_gates("KR-ACCT-OTHER", &h.calendar, h.at(1, "10:00:00"))
            .is_empty(),
        "another account's"
    );

    h.restart();
    assert!(
        gates(&h, h.at(1, "10:00:00")).contains_key(&instrument),
        "a restart keeps it"
    );
    assert_eq!(
        h.lot(&lot).closing_exit(),
        Some((exit.clone(), "EXIT_BY_AVG_STOP_LOSS".to_owned())),
        "the closed lot restored keeps its closing sell's cause"
    );
    assert!(!gates(&h, h.at(2, "09:00:00")).contains_key(&instrument));
}

/// ③ = the X confirmation reads only today's print: yesterday's last trade is not this close, so
/// a KR lot waits for the next one. A decided `EXIT_BY_AVG` held (no fresh truth) is tried again on
/// the next tick of the window, and the gates of new risk — the kill, a VI — never hold it (a
/// discretionary exit, gate `g11` alone). Leaving, the next tick decides nothing more.
#[test]
fn an_x_lots_close_break_reads_today_and_retries_while_held() {
    let (mut h, lot) = filled(
        &X_MODEL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("X_CLOSE_DAY")
        },
    );
    let yesterday = h.at(0, "15:19:59");
    let stale = h.close_confirm(h.at(1, "15:25:00"), 1_442, yesterday);
    assert!(stale.outputs.is_empty(), "{:?}", stale.outputs);
    assert_eq!(h.lot(&lot).memory().x_exit(), None);

    h.account().new_risk_block = Some("killed".to_owned());
    h.instrument(INSTRUMENT).vi = ViState::Active;
    h.instrument(INSTRUMENT).truth_fresh = false;
    let traded = h.at(1, "15:19:58");
    let held_exit = h.close_confirm(h.at(1, "15:21:00"), 1_442, traded);
    assert_eq!(
        held(&held_exit),
        vec![(
            lot.position_id.clone(),
            Cause::ExitByAvgStopLoss,
            HoldReason::TruthNotFresh
        )]
    );
    assert_eq!(
        h.lot(&lot).memory().x_exit(),
        Some(Cause::ExitByAvgStopLoss),
        "decided, held"
    );
    h.instrument(INSTRUMENT).truth_fresh = true;
    let exit = h.close_confirm(h.at(1, "15:21:01"), 1_442, traded);
    let (cause, plan) = only_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    // Leaving: the next tick decides nothing more.
    let again = h.close_confirm(h.at(1, "15:21:02"), 1_442, traded);
    assert!(again.outputs.is_empty(), "{:?}", again.outputs);
}

/// `STRATEGY.md` §6 참여율's denominator (`forecast_inputs::indicator_adv`,
/// what the runner hands the planner and a ⑥.5 add): the legacy
/// `average_daily_turnover` over the last 20 sessions of the indicator
/// baseline — here `close × volume` (no reported traded value), closes
/// 1,300…1,490 × 1,000 shares, mean 1,395,000. A baseline whose newest bar
/// is more than six days old sizes nothing (the legacy stale baseline), and
/// fewer than 20 sessions is no average.
#[test]
fn the_participation_denominator_is_the_legacy_twenty_session_average() {
    use stock_host::composition::daily_values::DailyValueBook;
    use stock_host::composition::forecast_inputs::{indicator_adv, indicator_rsi};
    let none = DailyValueBook::default();
    let mut h = Harness::new(&CANONICAL);
    h.bars = BarStore::from_capabilities(&capability::builtin())
        .with_calendar(std::sync::Arc::new(history_calendar()))
        .expect("calendar");
    rising_history(&mut h, INSTRUMENT);
    let now = h.at(0, "09:30:00");
    assert_eq!(
        indicator_adv(&h.bars, &none, INSTRUMENT, MarketId::Kr, 0, now),
        Some(1_395_000.0)
    );
    assert!(indicator_rsi(&h.bars, INSTRUMENT, MarketId::Kr, 0, now).is_some());
    let later = kst(day0() + chrono::Duration::days(10), "09:30:00");
    assert_eq!(
        indicator_adv(&h.bars, &none, INSTRUMENT, MarketId::Kr, 0, later),
        None
    );
    assert_eq!(
        indicator_adv(&h.bars, &none, INSTRUMENT, MarketId::Kr, 2, now),
        None,
        "another price grid"
    );
    assert_eq!(
        indicator_adv(&h.bars, &none, OTHER, MarketId::Kr, 0, now),
        None,
        "no history"
    );
}

/// The same denominator on another price grid, each session carrying its
/// reported traded value on that grid (the lake's `turnover` at
/// `price_scale`, as a US name's at scale 4): money units — closes
/// 13.00 … 14.90 at scale 2 × 1,000 shares, reported as they traded, mean
/// 13,950.00 — never the raw 1,395,000 a sum of grid values gives (the
/// 2026-10-05 defect, which left the US 1 % ceiling 10⁴ times too wide).
#[test]
fn the_participation_denominator_reads_a_reported_value_off_its_price_grid() {
    use stock_host::composition::daily_values::DailyValueBook;
    use stock_host::composition::forecast_inputs::indicator_adv;
    let none = DailyValueBook::default();
    let mut h = Harness::new(&CANONICAL);
    h.bars = BarStore::from_capabilities(&capability::builtin())
        .with_calendar(std::sync::Arc::new(history_calendar()))
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".to_owned());
    let mut day = day0();
    let mut days = Vec::new();
    while days.len() < 30 {
        day = day.pred_opt().expect("a day before");
        if day.weekday().number_from_monday() <= 5 {
            days.push(day);
        }
    }
    days.reverse();
    let cents = |raw: i64| Fixed::new(raw, 2).expect("cents");
    for (i, day) in days.into_iter().enumerate() {
        let close = 1_200 + 10 * i64::try_from(i).expect("index");
        let at = kst(day, "15:30:00");
        let values = BTreeMap::from([
            ("open".into(), cents(close - 5)),
            ("high".into(), cents(close + 5)),
            ("low".into(), cents(close - 10)),
            ("close".into(), cents(close)),
            ("volume".into(), Fixed::new(1_000, 0).expect("volume")),
            ("turnover".into(), cents(close * 1_000)),
        ]);
        let bar = fact(
            "KRX",
            "kr-d1",
            INSTRUMENT,
            (at, at + MINUTE),
            values,
            Quality::Healthy,
        );
        h.bars.admit(&d1, &bar, at + MINUTE).expect("daily bar");
    }
    let now = h.at(0, "09:30:00");
    assert_eq!(
        indicator_adv(&h.bars, &none, INSTRUMENT, MarketId::Kr, 2, now),
        Some(13_950.0)
    );
}

// ── §7-1 US 관리 (TARGET_REACHED retired: a fixed take-profit, owner 10-06) ──────

const US_INSTRUMENT: &str = "NASDAQ:AAPL";

/// A US lot in cents: 100 at $150.00, stop $140.00 (R = $10.00), the
/// scenario's target $180.00 (3R) frozen at the entry.
fn us_lot(tag: &'static str) -> (Harness, Lot) {
    let mut h = Harness::us(&CANONICAL);
    let lot = h.open(
        &CANONICAL,
        Open {
            instrument: US_INSTRUMENT,
            entry: 15_000,
            stop: 14_000,
            ..Open::parity(tag)
        },
    );
    h.fill_entry(&lot);
    assert_eq!(
        h.lot(&lot).memory().target_at_entry(),
        Some(Price::new(18_000, 2).expect("target"))
    );
    (h, lot)
}

/// A KR close over the scenario's 3R target (1,810 over 1,800) sells nothing: `TARGET_REACHED`
/// is retired (a fixed take-profit, owner 10-06; `Cause::TargetReached` only reads old rows) and
/// K3 left no take-profit ladder.
#[test]
fn a_kr_close_over_the_target_takes_neither_the_us_rung_nor_a_take_profit() {
    let (mut h, _lot) = parity();
    let batch = h.bar(0, 1, [1_780, 1_820, 1_770, 1_810]);
    assert!(plans(&batch).is_empty(), "{:?}", batch.outputs);
    assert!(
        held(&batch).is_empty(),
        "nothing decided: {:?}",
        batch.outputs
    );
}

// ── STRATEGY.md §4-1 J · K: SWING_PM_V2 (package-declared ⑥.5, focus, ①) ────

/// The §4-1 keys at the values `S04_SWING_BREAKOUT@1.2.0` declares.
const V2_KEYS: &str = "pyramid_arm_mfe_r = 1.0\npyramid_max_adds = 3\npyramid_size_ratio = 0.5\n\
pyramid_conviction_min = 1.2\nfocus_band_atr = 0.3\nanticipatory_observation_tf = \"M15\"\n\
anticipatory_confirm_bars = 3\nanticipatory_rvol_min = 1.5";

/// The canonical fixture under `SWING_PM_V2` with `keys`.
fn v2_source(keys: &str) -> String {
    let keyed = format!("holding_limit_trading_days = 60\n{keys}");
    substituted(
        canonical_source(),
        &[
            ("version = \"1.0.0\"", "version = \"1.2.0\""),
            (
                "policy_ref = \"SWING_PM_V1\"",
                "policy_ref = \"SWING_PM_V2\"",
            ),
            ("holding_limit_trading_days = 60", &keyed),
        ],
    )
}

static V2: LazyLock<VerifiedPackage> = LazyLock::new(|| verified(&v2_source(V2_KEYS)));
static V2_PYRAMID: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&v2_source(
        &V2_KEYS
            .replace("pyramid_arm_mfe_r = 1.0", "pyramid_arm_mfe_r = 1.5")
            .replace("pyramid_max_adds = 3", "pyramid_max_adds = 2")
            .replace("pyramid_size_ratio = 0.5", "pyramid_size_ratio = 0.4"),
    ))
});

/// `(event, kind, level, price)` of every focus record of a batch.
fn focus_notes(batch: &ManageBatch) -> Vec<(FocusEvent, LevelKind, i64, i64)> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Focus(note) => {
                Some((note.event, note.kind, note.level.raw(), note.price.raw()))
            }
            _ => None,
        })
        .collect()
}

/// A batch's decisions without its focus records: what the lot did.
fn decisions(batch: &ManageBatch) -> Vec<String> {
    batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Focus(_) => None,
            ManageOutput::Plan {
                position_id,
                cause,
                plan,
            } => Some(format!("PLAN {position_id} {cause:?} {:?}", order_of(plan))),
            other => Some(format!("{other:?}")),
        })
        .collect()
}

/// `num / den` of a ratio, as millionths.
fn ppm_of(ratio: Ratio) -> i64 {
    ratio.num() * 1_000_000 / ratio.den()
}

/// J — the package's ⑥.5 values reach the lattice exactly: §7-1's literals
/// under `SWING_PM_V1`, the declared keys under `SWING_PM_V2` (equal to them
/// for 1.2.0's values, different for a package that declares others); every
/// other threshold is the same.
#[test]
fn the_package_pyramid_values_reach_the_lattice() {
    let h = Harness::with(vec![&CANONICAL, &V2, &V2_PYRAMID]);
    let params = |package: &VerifiedPackage| {
        h.manage
            .swing_params(&package.compiled.package_hash)
            .expect("a swing package")
    };
    let pyramid = |package: &VerifiedPackage| {
        let p = params(package).pyramid;
        (ppm_of(p.arm_r), p.max_adds, ppm_of(p.size_ratio))
    };
    assert_eq!(pyramid(&CANONICAL), (1_000_000, 3, 500_000));
    assert_eq!(pyramid(&V2), (1_000_000, 3, 500_000));
    assert_eq!(pyramid(&V2_PYRAMID), (1_500_000, 2, 400_000));
    let literal = PyramidParams::canonical().expect("literals");
    assert_eq!(pyramid(&CANONICAL).1, literal.max_adds);
    let without_pyramid = |package: &VerifiedPackage| {
        let mut p = params(package);
        p.pyramid = literal;
        p
    };
    assert_eq!(without_pyramid(&V2), without_pyramid(&CANONICAL));
    assert_eq!(without_pyramid(&V2_PYRAMID), without_pyramid(&CANONICAL));
}

/// K — a lot that stays far from every level is never in focus and decides
/// exactly what the same lot under `SWING_PM_V1` decides over six stalled
/// sessions. (K3 retired the grid's time stop and its ⑥.5 add: neither lot
/// exits on time or adds.)
#[test]
fn a_lot_far_from_every_level_decides_what_the_v1_lot_decides() {
    let stall = |package: &'static VerifiedPackage| {
        let (mut h, lot) = filled(package, Open::parity("FAR"));
        let mut out = Vec::new();
        let mut notes = Vec::new();
        for day in 0..6 {
            let mark = h.mark(INSTRUMENT, h.at(day, "09:20:00"), 1_520);
            let bar = h.bar(day, 1, STALL_BAR);
            for batch in [&mark, &bar] {
                out.push(decisions(batch));
                notes.extend(focus_notes(batch));
            }
        }
        let state = h.state(&lot);
        (out, notes, state.qty(), state.stop(), state.phase())
    };
    let v1 = stall(&CANONICAL);
    let v2 = stall(&V2);
    assert!(v2.1.is_empty(), "never in focus: {:?}", v2.1);
    assert_eq!(v1, v2);
}

/// K — a print in the stop's zone enters focus; prints never leave it; a
/// closed bar outside every zone does. The zones persist across a restart,
/// and a `SWING_PM_V1` lot has none (its sidecar is the document it was).
#[test]
fn a_print_enters_the_stop_zone_and_only_a_close_outside_leaves_it() {
    let (mut h, lot) = filled(
        &V2,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("FOCUS")
        },
    );
    // Band = ceil(0.3 × ATR 30) = 9: the stop's zone is 1,391 … 1,409.
    let outside = h.mark(INSTRUMENT, h.at(0, "09:04:00"), 1_410);
    assert!(focus_notes(&outside).is_empty());
    let enter = h.mark(INSTRUMENT, h.at(0, "09:05:00"), 1_409);
    assert_eq!(
        focus_notes(&enter),
        vec![(FocusEvent::Enter, LevelKind::HardStop, 1_400, 1_409)]
    );
    assert!(plans(&enter).is_empty(), "focus trades nothing");
    let away = h.mark(INSTRUMENT, h.at(0, "09:06:00"), 1_500);
    assert!(focus_notes(&away).is_empty(), "a print never leaves");
    h.restart();
    assert_eq!(
        h.lot(&lot)
            .memory()
            .focus()
            .iter()
            .map(|mark| (mark.kind, mark.level.raw(), mark.since_ns))
            .collect::<Vec<_>>(),
        vec![(LevelKind::HardStop, 1_400, h.at(0, "09:05:00"))]
    );
    let close = h.bar(0, 0, [1_500, 1_510, 1_495, 1_505]);
    assert_eq!(
        focus_notes(&close),
        vec![(FocusEvent::Exit, LevelKind::HardStop, 1_400, 1_505)]
    );
    assert!(plans(&close).is_empty());
    assert!(h.lot(&lot).memory().focus().is_empty());
    let sidecar = older_sidecar(h.lot(&lot).sidecar().expect("sidecar"));
    assert!(
        sidecar.get("focus").is_none(),
        "an empty focus is not written"
    );

    // A close in X's zone enters it.
    let x = h.bar(0, 1, [1_450, 1_455, 1_440, 1_449]);
    assert_eq!(
        focus_notes(&x),
        vec![(FocusEvent::Enter, LevelKind::Invalidation, 1_450, 1_449)]
    );
    assert!(
        older_sidecar(h.lot(&lot).sidecar().expect("sidecar"))
            .get("focus")
            .is_some()
    );

    let (mut v1, v1_lot) = filled(
        &CANONICAL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("FOCUS_V1")
        },
    );
    let batch = v1.mark(INSTRUMENT, v1.at(0, "09:05:00"), 1_405);
    assert!(focus_notes(&batch).is_empty());
    assert!(
        older_sidecar(v1.lot(&v1_lot).sidecar().expect("sidecar"))
            .get("focus")
            .is_none()
    );
}

/// K — ③ is judged on every print whatever the focus: a print at the stop
/// that also enters its zone exits in the same call, and so does one after
/// the zone was entered; a `SWING_PM_V1` lot exits as before.
#[test]
fn the_protective_stop_fires_on_a_mark_in_either_focus_state() {
    let cases: [(&'static LazyLock<VerifiedPackage>, bool, bool); 3] = [
        (&V2, false, true),
        (&V2, true, true),
        (&CANONICAL, false, false),
    ];
    for (package, pre_focus, watched) in cases {
        let (mut h, lot) = filled(package, Open::parity("STOP_FOCUS"));
        if pre_focus {
            let enter = h.mark(INSTRUMENT, h.at(0, "09:05:00"), 1_405);
            assert_eq!(
                focus_notes(&enter),
                vec![(FocusEvent::Enter, LevelKind::HardStop, 1_400, 1_405)]
            );
            assert!(plans(&enter).is_empty());
        }
        let breach = h.mark(INSTRUMENT, h.at(0, "09:06:00"), 1_398);
        let (cause, plan) = only_plan(&breach);
        assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
        assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
        assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
        let expected = if watched && !pre_focus {
            vec![(FocusEvent::Enter, LevelKind::HardStop, 1_400, 1_398)]
        } else {
            Vec::new()
        };
        assert_eq!(focus_notes(&breach), expected);
    }
}

/// K — ① counts, and is judged, only inside `X`'s zone (§4-1): under
/// `SWING_PM_V2` a close below `X` but outside its zone resets the streak and
/// leaves the zone, so the exit comes three in-zone closes later; the
/// `SWING_PM_V1` lot on the same closes exits on the third close under the
/// level, as before. The streak and the zone survive a restart.
#[test]
fn the_anticipatory_stop_counts_only_inside_the_invalidation_zone() {
    // X = 1,450, band 9: the zone is 1,441 … 1,459; 1,440 is under X and
    // outside it.
    let closes = [1_445, 1_440, 1_444, 1_443, 1_442];
    let run = |package: &'static VerifiedPackage, restart_after: Option<usize>| {
        let (mut h, lot) = filled(
            package,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity("ANT_ZONE")
            },
        );
        let first = h.bar_with(mild(0, 1, [1_500, 1_560, 1_495, 1_555]));
        assert!(plans(&first).is_empty());
        let mut streaks = Vec::new();
        let mut exit_at = None;
        let mut notes = Vec::new();
        for (index, close) in closes.into_iter().enumerate() {
            let bar = i64::try_from(index + 2).expect("index");
            let batch = h.bar_with(under(0, bar, close, Some(2.0)));
            streaks.push(h.lot(&lot).memory().below_streak());
            notes.extend(focus_notes(&batch));
            if let Some((_, cause, plan)) = plans(&batch).into_iter().next() {
                assert_eq!(cause, Cause::AnticipatoryStop);
                assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
                exit_at = Some(close);
                break;
            }
            if restart_after == Some(index) {
                h.restart();
            }
        }
        (streaks, exit_at, notes)
    };
    let (v1, v1_exit, v1_notes) = run(&CANONICAL, None);
    assert_eq!(v1, vec![1, 2, 3]);
    assert_eq!(v1_exit, Some(1_444));
    assert!(v1_notes.is_empty());

    let expected = (
        vec![1, 0, 1, 2, 3],
        Some(1_442),
        vec![
            (FocusEvent::Enter, LevelKind::Invalidation, 1_450, 1_445),
            (FocusEvent::Exit, LevelKind::Invalidation, 1_450, 1_440),
            (FocusEvent::Enter, LevelKind::Invalidation, 1_450, 1_444),
        ],
    );
    assert_eq!(run(&V2, None), expected);
    assert_eq!(run(&V2, Some(3)), expected, "a restart continues the count");
}

// ── STR-27: the §4-1 close windows against the older pins ──────────────────

/// `S04_SWING_BREAKOUT@1.3.0` — the §4-1 X-model package (`SWING_PM_V3`).
static X_MODEL: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml"
    )))
});

/// STR-27 M8: the VI-extended closing span is §4-1's (`SWING_PM_V3`) alone.
/// The older pins — 1.0 (`SWING_PM_V1`) and 1.2 (`SWING_PM_V2`) — have no
/// closing judgement at all since ③ is the X confirmation (51f87cd4a,
/// d61bc613e): at 15:31, after the closing call's dated completion, a print
/// under the level with the instrument's VI in force decides nothing. (Before
/// the fix the span judged every lot.)
#[test]
fn the_vi_extended_close_is_not_judged_for_the_older_pins() {
    for (package, tag) in [(&CANONICAL, "VI_SPAN_V1"), (&V2, "VI_SPAN_V2")] {
        let (mut h, lot) = filled(
            package,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity(tag)
            },
        );
        h.instrument(INSTRUMENT).vi = ViState::Active;
        let traded = h.at(0, "15:19:59");
        let batch = h.close_confirm(h.at(0, "15:31:00"), 1_442, traded);
        assert!(batch.outputs.is_empty(), "{tag}: {:?}", batch.outputs);
        assert_eq!(h.state(&lot).phase(), PositionPhase::Open, "{tag}");
    }
}

impl Harness {
    /// `on_close_confirm` with a US print of `last` (cents) that traded a
    /// second before `at`.
    fn close_confirm_us(&mut self, at: i64, last: i64) -> ManageBatch {
        self.close_confirm_us_traded(at, last, at - NS)
    }

    /// `on_close_confirm` with a US print of `last` (cents) that traded at
    /// `traded`.
    fn close_confirm_us_traded(&mut self, at: i64, last: i64, traded: i64) -> ManageBatch {
        let mut fact = fact(
            "ALPACA",
            "us-s1",
            US_INSTRUMENT,
            (traded, at),
            BTreeMap::from([("close".to_owned(), self.px(last))]),
            self.mark_quality,
        );
        fact.market = MarketId::Us;
        self.delivery += 1;
        self.refresh(at);
        let batch = self
            .manage
            .on_close_confirm(
                &Mark {
                    fact: &fact,
                    price: self.px(last),
                    session: self.calendar.session_state(at).ok(),
                    delivery_seq: self.delivery,
                },
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_close_confirm");
        self.absorb(&batch);
        batch
    }

    /// `on_close_unprinted` for `market`'s instrument of the harness at `at`:
    /// the runner had no print to show.
    fn close_unprinted(&mut self, market: MarketId, at: i64) -> ManageBatch {
        let instrument = match market {
            MarketId::Us => US_INSTRUMENT,
            MarketId::Kr => INSTRUMENT,
        };
        self.refresh(at);
        let batch = self
            .manage
            .on_close_unprinted(
                market,
                instrument,
                self.calendar.session_state(at).ok(),
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
                "no print of the instrument",
            )
            .expect("on_close_unprinted");
        self.absorb(&batch);
        batch
    }
}

/// A US lot of `package` in cents: 100 at $150.00, H (the stop) $140.00, X
/// (the structural level) $145.00.
fn us_x_lot(package: &'static VerifiedPackage, tag: &'static str) -> (Harness, Lot) {
    us_x_lot_in(Harness::us(package), package, tag)
}

/// [`us_x_lot`] in `h` — its calendar already set.
fn us_x_lot_in(
    mut h: Harness,
    package: &'static VerifiedPackage,
    tag: &'static str,
) -> (Harness, Lot) {
    let lot = h.open(
        package,
        Open {
            instrument: US_INSTRUMENT,
            entry: 15_000,
            stop: 14_000,
            structure_lo: Some(14_500),
            ..Open::parity(tag)
        },
    );
    h.fill_entry(&lot);
    (h, lot)
}

/// `STRATEGY.md` §4-1 판정 시점 근사, US (STR-27, 9124998b): an X-model lot's
/// close is judged once, at one fixed instant — the regular session's
/// completion less five minutes, 15:55 New York — on the latest print known
/// then. X × (1 − 50 bp) = $144.275. A dip to $144.00 at 15:51 that recovered
/// to $146.00 by 15:55 decides nothing: 15:51 is not the instant, and the
/// instant's print is above the line. Once judged, a print under the line
/// later in the day (15:57) decides nothing either. (Before the fix the
/// last ten minutes were judged on every print and the 15:51 dip confirmed
/// the break: the lot sold.)
#[test]
fn a_us_dip_that_recovers_by_the_instant_never_invalidates() {
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_DIP");
    let dip = h.close_confirm_us(h.at(0, "15:51:00"), 14_400);
    assert!(dip.outputs.is_empty(), "{:?}", dip.outputs);
    assert_eq!(h.lot(&lot).memory().x_confirm(), None);
    let instant = h.close_confirm_us(h.at(0, "15:55:00"), 14_600);
    assert!(instant.outputs.is_empty(), "{:?}", instant.outputs);
    let judged = h.lot(&lot).memory().x_confirm().expect("judged at 15:55");
    assert!(!judged.broken);
    assert_eq!(judged.price, Some(h.px(14_600)));
    let later = h.close_confirm_us(h.at(0, "15:57:00"), 14_400);
    assert!(later.outputs.is_empty(), "{:?}", later.outputs);
    assert_eq!(h.lot(&lot).memory().x_confirm(), Some(judged));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.lot(&lot).memory().x_exit(), None);
}

/// §4-1 US: the instant's print under the line confirms the break and the
/// whole lot's stop-loss EXIT_BY_AVG (average $150.00) goes out at once —
/// at 15:55, inside the five minutes before the 16:00 close, under the
/// discretionary exit's usual order. 15:54:59 is not yet the instant. The
/// older pins judge no US close (§7-1 ③ is KR's).
#[test]
fn a_us_break_at_the_instant_sells_before_the_close() {
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X");
    let early = h.close_confirm_us(h.at(0, "15:54:59"), 14_400);
    assert!(early.outputs.is_empty(), "{:?}", early.outputs);
    let at = h.at(0, "15:55:00");
    assert!(at < h.at(0, "16:00:00"));
    let exit = h.close_confirm_us(at, 14_400);
    let (cause, plan) = only_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
    let judged = h.lot(&lot).memory().x_confirm().expect("judged");
    assert!(judged.broken);
    assert_eq!(judged.price, Some(h.px(14_400)));

    let (mut h, lot) = us_x_lot(&CANONICAL, "US_V1");
    let quiet = h.close_confirm_us(h.at(0, "15:55:00"), 14_400);
    assert!(quiet.outputs.is_empty(), "{:?}", quiet.outputs);
    let unprinted = h.close_unprinted(MarketId::Us, h.at(0, "15:55:01"));
    assert!(unprinted.outputs.is_empty(), "{:?}", unprinted.outputs);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.lot(&lot).memory().x_confirm(), None);
    assert_eq!(h.lot(&lot).memory().x_not_ready(), None);
}

/// [`X_MODEL`] with `markets = ["KR"]` on its close-break row (OVERHAUL-1103 O-27, as S03S 1.10.0 ·
/// S09 1.11.0 · S12 1.7.0 · S04R 1.9.0 declare it): the X close break judged in KR only.
static X_MODEL_KR_CLOSE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source = lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml"
    ));
    let line = source
        .lines()
        .find(|line| line.starts_with("spec = \"invalidation_line_close_break\""))
        .expect("the close-break row")
        .to_owned();
    let scoped = source
        .replacen("version = \"1.3.0\"", "version = \"1.3.9\"", 1)
        .replacen(&line, &format!("{line}\nmarkets = [\"KR\"]"), 1);
    let ir = &verified(&scoped).compiled.frozen.ir;
    assert!(ir.scenario.judges_close_break_in("KR") && !ir.scenario.judges_close_break_in("US"));
    verified(&scoped)
});

/// OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"; measured 11-04): a
/// US lot of a package whose close break is judged in KR only (100 at $150.00, H $140.00, X
/// $145.00) is never judged on the close — the 15:55 instant's print under X × (1 − 50 bp) decides
/// and records nothing, an instant without a print is no `X_CONFIRM_NOT_READY`, and the next day's
/// close under the line sells nothing either: the lot stays open with its X (the legs' floor). The
/// hard stop still sells on the intraday print at or under H. The same lot under the version
/// before the rule ([`X_MODEL`], the held predecessor's case) sells at the instant as it did.
#[test]
fn a_us_lot_whose_close_break_is_kr_only_leaves_by_its_hard_stop_alone() {
    let (mut h, lot) = us_x_lot(&X_MODEL_KR_CLOSE, "US_X_OFF");
    let instant = h.close_confirm_us(h.at(0, "15:55:00"), 14_400);
    assert!(instant.outputs.is_empty(), "{:?}", instant.outputs);
    assert_eq!(h.lot(&lot).memory().x_confirm(), None, "nothing judged");
    let unprinted = h.close_unprinted(MarketId::Us, h.at(0, "15:55:01"));
    assert!(
        unprinted.outputs.is_empty(),
        "no X_CONFIRM_NOT_READY: {:?}",
        unprinted.outputs
    );
    assert_eq!(h.lot(&lot).memory().x_not_ready(), None);
    let next = h.close_confirm_us(h.at(1, "15:55:00"), 14_300);
    assert!(next.outputs.is_empty(), "{:?}", next.outputs);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.lot(&lot).memory().x_exit(), None);
    assert!(
        h.lot(&lot).memory().entry_structure_lo().is_some(),
        "X stays frozen: the legs' floor"
    );
    let stop = h.mark(US_INSTRUMENT, h.at(2, "10:00:00"), 13_990);
    let (cause, plan) = only_plan(&stop);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));

    // The version before the rule: the same instant's print sells the whole lot.
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_HELD");
    let exit = h.close_confirm_us(h.at(0, "15:55:00"), 14_400);
    assert_eq!(only_plan(&exit).0, Cause::ExitByAvgStopLoss);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
}

/// OVERHAUL-1103 O-27: a KR lot of the same package is judged as before — the closing call's 1,442
/// under X 1,450 × (1 − 50 bp) = 1,442.75 confirms the break and sells the whole lot
/// `EXIT_BY_AVG_STOP_LOSS` under the 1,500 average.
#[test]
fn a_kr_lot_whose_close_break_is_kr_only_is_judged_as_before() {
    let (mut h, lot) = filled(
        &X_MODEL_KR_CLOSE,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("KR_X_ON")
        },
    );
    let batch = h.close_confirm(h.at(0, "15:25:00"), 1_442, h.at(0, "15:19:59"));
    assert!(h.lot(&lot).memory().x_confirm().expect("judged").broken);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
}

/// FIX-1028, US: the `X` stop-loss judged at 15:55 and held on the quote goes as the protective
/// `MARKET` sell at 15:56 — its plan carries the judged print as the reservation price, which the
/// KIS paper US venue states its marketable limit 30 bp under (`kis_venue_us.rs`
/// `a_us_market_sell_is_a_marketable_limit_under_the_plans_reservation_price`) — and only inside
/// the regular session: one judged at 15:59:30 has no minute left before the 16:00 close, and
/// nothing is sent after it.
#[test]
fn a_us_x_stop_loss_held_on_the_quote_goes_protective_inside_the_regular_session_only() {
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_QUOTE");
    h.instrument(US_INSTRUMENT).quote = QuoteState::Unusable;
    let held_exit = h.close_confirm_us(h.at(0, "15:55:00"), 14_400);
    assert!(plans(&held_exit).is_empty(), "{:?}", held_exit.outputs);
    assert!(
        held(&held_exit).contains(&(
            lot.position_id.clone(),
            Cause::ExitByAvgStopLoss,
            HoldReason::QuoteUnusable
        )),
        "{:?}",
        held_exit.outputs
    );
    let early = h.clock(h.at(0, "15:55:59"));
    assert!(plans(&early).is_empty(), "{:?}", early.outputs);
    let sent = h.clock(h.at(0, "15:56:00"));
    let (cause, plan) = only_plan(&sent);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert_eq!(plan.reservation_price, h.px(14_400));
    assert!(
        fell_back(&sent, Cause::ExitByAvgStopLoss),
        "{:?}",
        sent.outputs
    );

    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_QUOTE_LATE");
    h.instrument(US_INSTRUMENT).quote = QuoteState::Unusable;
    let late = h.close_confirm_us(h.at(0, "15:59:30"), 14_400);
    assert!(plans(&late).is_empty(), "{:?}", late.outputs);
    assert_eq!(
        h.lot(&lot).memory().x_exit(),
        Some(Cause::ExitByAvgStopLoss)
    );
    let after = h.clock(h.at(0, "16:00:30"));
    assert!(plans(&after).is_empty(), "{:?}", after.outputs);
    assert!(
        !fell_back(&after, Cause::ExitByAvgStopLoss),
        "{:?}",
        after.outputs
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
}

/// §4-1 US on an early close (the session engine's calendar, 13:00 New York
/// that day): the instant is that close less five minutes, 12:55. 12:54:59
/// judges nothing; 12:55:00 confirms the break and sells. (The ten-minute
/// window before the fix judged — and sold — at 12:54:59.)
#[test]
fn a_us_early_close_is_judged_five_minutes_before_it() {
    let mut h = Harness::us(&X_MODEL);
    let start = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
    let end = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
    let open = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| day.weekday().number_from_monday() <= 5)
        .collect();
    h.calendar = TradingDaySet::new(
        MarketId::Us,
        open,
        [day0()].into(),
        Default::default(),
        (start, end),
        "manage-fixture-early-close-v1",
    )
    .expect("calendar");
    let (mut h, lot) = us_x_lot_in(h, &X_MODEL, "US_X_EARLY");
    assert_eq!(
        h.calendar.session_state(h.at(0, "12:55:00")).ok(),
        Some(SessionState::Regular)
    );
    let early = h.close_confirm_us(h.at(0, "12:54:59"), 14_400);
    assert!(early.outputs.is_empty(), "{:?}", early.outputs);
    assert_eq!(h.lot(&lot).memory().x_confirm(), None);
    let exit = h.close_confirm_us(h.at(0, "12:55:00"), 14_400);
    let (cause, plan) = only_plan(&exit);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);
}

/// §4-1 US: an instant with no print to judge is recorded NOT_READY, never
/// passed in silence — no print at all (the runner's `on_close_unprinted`),
/// the latest print of an earlier day, or one no decision may read. The day
/// counts as judged: a print under the line later that day decides nothing.
/// The next day's instant is judged as usual (the run of closes untouched).
/// Before the instant nothing is recorded; KR keeps its window (nothing
/// recorded, the next print judged).
#[test]
fn a_us_instant_without_a_print_is_not_ready() {
    let not_ready = |batch: &ManageBatch| {
        assert_eq!(
            held(batch)
                .into_iter()
                .map(|(_, cause, reason)| (cause, reason))
                .collect::<Vec<_>>(),
            vec![(Cause::InvalidationJudgement, HoldReason::DataNotActionable)],
            "{:?}",
            batch.outputs
        );
        let said = details(batch);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].1.starts_with("X_CONFIRM_NOT_READY "), "{said:?}");
        said[0].1.clone()
    };

    // No print at all.
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_NONE");
    let before = h.close_unprinted(MarketId::Us, h.at(0, "15:54:59"));
    assert!(before.outputs.is_empty(), "{:?}", before.outputs);
    let missing = h.close_unprinted(MarketId::Us, h.at(0, "15:55:00"));
    let said = not_ready(&missing);
    assert!(said.contains("2026-09-21 15:55 US"), "{said}");
    assert_eq!(h.lot(&lot).memory().x_not_ready(), Some(day0()));
    assert_eq!(h.lot(&lot).memory().x_confirm(), None);
    let again = h.close_unprinted(MarketId::Us, h.at(0, "15:55:01"));
    assert!(again.outputs.is_empty(), "said once: {:?}", again.outputs);
    let late = h.close_confirm_us(h.at(0, "15:56:00"), 14_400);
    assert!(late.outputs.is_empty(), "{:?}", late.outputs);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.lot(&lot).memory().x_confirm(), None);
    // The next day's instant judges, and the break sells.
    let next = h.close_confirm_us(h.at(1, "15:55:00"), 14_400);
    let (cause, _) = only_plan(&next);
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Exiting);

    // The latest print is yesterday's.
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_STALE_DAY");
    let at = h.at(1, "15:55:00");
    let yesterday = h.close_confirm_us_traded(at, 14_400, h.at(0, "15:59:59"));
    let said = not_ready(&yesterday);
    assert!(said.contains("earlier day"), "{said}");
    assert_eq!(
        h.lot(&lot).memory().x_not_ready(),
        add_trading_days(&h.calendar, day0(), 1).expect("calendar")
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);

    // A print no decision may read.
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_STALE");
    h.mark_quality = Quality::Stale;
    let stale = h.close_confirm_us(h.at(0, "15:55:00"), 14_400);
    let said = not_ready(&stale);
    assert!(said.contains("STALE"), "{said}");
    h.mark_quality = Quality::Healthy;
    let late = h.close_confirm_us(h.at(0, "15:56:00"), 14_400);
    assert!(late.outputs.is_empty(), "{:?}", late.outputs);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);

    // KR: no NOT_READY, the window goes on.
    let (mut h, lot) = filled(
        &X_MODEL,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity("KR_X_UNPRINTED")
        },
    );
    let kr = h.close_unprinted(MarketId::Kr, h.at(0, "15:25:00"));
    assert!(kr.outputs.is_empty(), "{:?}", kr.outputs);
    assert_eq!(h.lot(&lot).memory().x_not_ready(), None);
}

// ── STR-28: SWING_PM_V4, the structural ladder ─────────────────────────────

/// `S04_SWING_BREAKOUT@1.4.0` (`SWING_PM_V4`, `STRUCTURE_LADDER_V1`,
/// `STRATEGY.md` §7, owner 2026-10-06).
static LADDER: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml"
    )))
});

/// A 1.4.0 lot (100 at 1,500, H 1,400, X 1,450: R = 100) whose store reads
/// daily bars on the history calendar.
fn ladder_lot(tag: &'static str) -> (Harness, Lot) {
    let (mut h, lot) = filled(
        &LADDER,
        Open {
            structure_lo: Some(1_450),
            ..Open::parity(tag)
        },
    );
    h.bars = ladder_bars();
    (h, lot)
}

/// A ladder lot's bar store: M15 and H1 on the history calendar, its daily bars read.
fn ladder_bars() -> BarStore {
    ladder_bars_of(MarketId::Kr)
}

/// [`ladder_bars`] on `market`'s history calendar.
fn ladder_bars_of(market: MarketId) -> BarStore {
    BarStore::from_capabilities(&capability::builtin())
        .with_capacity(Timeframe::M15, 512)
        .expect("M15 capacity")
        .with_capacity(Timeframe::H1, 70)
        .expect("H1 capacity")
        .with_calendar(std::sync::Arc::new(history_calendar_of(market)))
        .expect("calendar")
}

/// Daily bars of `INSTRUMENT`: `before` flat days (low 1,490, high 1,510,
/// close 1,500) ending the day before day 0, then `after` from day 0 on, each
/// `[low, high, close]` — every true range is 20 by construction, so the D1
/// ATR(14) is exactly 20 and the 0.3 ATR cushion is ⌈6⌉ = 6.
fn ladder_days(h: &mut Harness, before: usize, after: &[[i64; 3]]) {
    ladder_days_of(h, INSTRUMENT, before, after);
}

/// [`ladder_days`] of `instrument`.
fn ladder_days_of(h: &mut Harness, instrument: &str, before: usize, after: &[[i64; 3]]) {
    let d1 = CapabilityId("OHLCV.D1".to_owned());
    let mut day = day0();
    let mut days = Vec::new();
    while days.len() < before {
        day = day.pred_opt().expect("a day before");
        if day.weekday().number_from_monday() <= 5 {
            days.push(day);
        }
    }
    days.reverse();
    // The bar ends at the venue's close (KR 15:30 KST, US 16:00 ET), at the venue's scale.
    let admit = |h: &mut Harness, date: NaiveDate, [low, high, close]: [i64; 3]| {
        let ends = match h.venue.market {
            MarketId::Kr => "15:30:00",
            MarketId::Us => "16:00:00",
        };
        let at = DateTime::parse_from_rfc3339(&format!("{date}T{ends}{}", h.venue.offset))
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("in range");
        let mut values = ohlcv([close, high, low, close]);
        for key in ["open", "high", "low", "close"] {
            let raw = values[key].raw();
            values.insert(key.to_owned(), h.px(raw));
        }
        let mut bar = fact(
            "KRX",
            "kr-d1",
            instrument,
            (at, at + MINUTE),
            values,
            Quality::Healthy,
        );
        bar.market = h.venue.market;
        h.bars.admit(&d1, &bar, at + MINUTE).expect("daily bar");
    };
    for date in days {
        admit(h, date, [1_490, 1_510, 1_500]);
    }
    for (offset, bar) in after.iter().enumerate() {
        let date = add_trading_days(&h.calendar, day0(), u32::try_from(offset).expect("offset"))
            .expect("calendar")
            .expect("in range");
        admit(h, date, *bar);
    }
}

/// §7-1 단계 2: day 1's low 1,482 is confirmed by days 2 and 3 (two bars each
/// side, lows ≥ on the left, > on the right) — the first confirmed low after
/// the entry, so a higher low. The stop goes to 1,482 − ⌈0.3 × 20⌉ = 1,476.
#[test]
fn a_daily_higher_low_raises_the_stop_under_it() {
    let (mut h, lot) = ladder_lot("LADDER_HL");
    ladder_days(
        &mut h,
        16,
        &[
            [1_490, 1_510, 1_500],
            [1_482, 1_502, 1_492],
            [1_490, 1_510, 1_505],
            [1_500, 1_520, 1_515],
        ],
    );
    let batch = h.bar(4, 1, [1_515, 1_520, 1_512, 1_518]);
    assert_eq!(rung(&batch), Some(Rule::StructureBreakeven));
    assert_eq!(moved_stop(&batch), Some(1_476));
    assert!(plans(&batch).is_empty(), "a raise sends no order");
    assert_eq!(h.state(&lot).stop(), Some(price(1_476)));
    // The same structure the next bar raises nothing more.
    let again = h.bar(4, 2, [1_518, 1_522, 1_515, 1_520]);
    assert!(again.outputs.is_empty(), "{:?}", again.outputs);
}

/// §7-1d: no time-stop and no holding limit — a lot that stalls above its stop
/// for 70 trading days is still held.
#[test]
fn time_alone_never_exits_a_ladder_lot() {
    let (mut h, lot) = ladder_lot("LADDER_TIME");
    for day in [1, 5, 6, 30, 59, 60, 61, 70] {
        let batch = h.bar(day, 1, STALL_BAR);
        assert!(plans(&batch).is_empty(), "day {day}: {:?}", plans(&batch));
    }
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(100));
}

/// §7-1d: no take-profit. +1R and +3R sell nothing — and, since 2026-10-29 (the
/// position-management audit's #4: pm `v3` is gone), MFE ≥ 1.5R no longer pins the stop to
/// break-even: with no daily higher low it stays `H` 1,400.
#[test]
fn a_ladder_lot_takes_no_profit_and_no_break_even_lock() {
    let (mut h, lot) = ladder_lot("LADDER_TP");
    let one_r = h.bar(0, 1, [1_590, 1_610, 1_585, 1_600]);
    assert!(plans(&one_r).is_empty(), "+1R sells nothing");
    let three_r = h.bar(0, 2, [1_790, 1_810, 1_780, 1_800]);
    assert!(plans(&three_r).is_empty(), "+3R sells nothing");
    assert_eq!(rung(&three_r), None, "{:?}", three_r.outputs);
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    assert_eq!(h.state(&lot).qty(), shares(100));
}

/// The lattice's daily geometry for the structural add: a rise to 1,535
/// (day 2), a pullback whose low 1,508 (day 4) is confirmed by days 5 and 6
/// above the earlier confirmed low 1,490 (day 0) — a higher low — and day 6
/// closing at 1,538, above the 1,535 swing high before it. Every true range is
/// 20.
fn add_geometry(h: &mut Harness) {
    add_geometry_of(h, INSTRUMENT);
}

/// [`add_geometry`] of `instrument`.
fn add_geometry_of(h: &mut Harness, instrument: &str) {
    ladder_days_of(
        h,
        instrument,
        16,
        &[
            [1_490, 1_510, 1_505],
            [1_505, 1_525, 1_520],
            [1_515, 1_535, 1_530],
            [1_512, 1_532, 1_515],
            [1_508, 1_528, 1_512],
            [1_512, 1_532, 1_525],
            [1_520, 1_540, 1_538],
        ],
    );
}

/// §7-1b: the stop goes under the higher low first (1,508 − 6 = 1,502, at or
/// above the 1,500 average), then the next decision adds half the base at the
/// decision price; one higher low brings one add.
#[test]
fn a_structural_add_follows_a_higher_low_and_a_close_above_the_swing_high() {
    let (mut h, lot) = ladder_lot("LADDER_ADD");
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let raise = h.bar(7, 1, [1_538, 1_542, 1_536, 1_540]);
    assert_eq!(rung(&raise), Some(Rule::StructureBreakeven));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    let add = h.bar(7, 2, [1_540, 1_544, 1_539, 1_542]);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
    let intent = intent_of(&plan);
    let at = h.at(7, "09:45:05");
    h.submit(&intent, at);
    h.fill(&intent, "fill-ladder-add", 50, 1_542, at);
    // The same higher low again: no second add.
    let later = h.bar(7, 4, [1_545, 1_550, 1_544, 1_548]);
    assert!(plans(&later).is_empty(), "{:?}", plans(&later));
    assert!(
        !decided(&later, Cause::Rule(Rule::Pyramid)),
        "no add asked, not one held: {:?}",
        later.outputs
    );
}

/// 1.4.0 declaring `[entry] stock_grades = ["S", "A"]`, as the 10-28 round's versions do: a lot
/// opened under a version that carries the rule (DESK-1101 P0-4b).
static LADDER_GRADED: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(
        &lf(include_str!(
            "../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml"
        ))
        .replacen("[entry]\n", "[entry]\nstock_grades = [\"S\", \"A\"]\n", 1),
    )
});

/// The grade fill's record of `INSTRUMENT` at `grade`, judging the session before day 0 (Friday
/// 09-18): with no story run handed it decides the grade (`StockGradeRecord::supersedes`).
fn grade_record(grade: StockGrade) -> StockGradeRecord {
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
        story_session: NaiveDate::from_ymd_opt(2026, 9, 18),
        as_of_ns: kst(day0(), "08:00:00"),
    }
}

/// 정민님 2026-11-01 (DESK-1101 P0-4b, "아직도 S,A등급만 매수를 하는게 아님"): a lot whose own version
/// declares `stock_grades` adds (§7-1b, the structural pyramid) only on a stock it admits (KR: S·A·B
/// since 정민님 2026-11-01). On a C stock the structural raise still goes (1,502) — management never reads the grade — and the add
/// the next bar asks holds `NEW_RISK_BLOCKED` at g19c6a, its detail the entry's code with the
/// grade, nothing sent; a print under the raised stop then sells the whole lot. On an S stock the
/// same add goes as on the undeclared version (50 at 1,542).
#[test]
fn a_structural_add_on_a_b_stock_holds_and_its_raise_and_stop_still_act() {
    let run = |grade: StockGrade| {
        let (mut h, lot) = filled(
            &LADDER_GRADED,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity("LADDER_GRADED")
            },
        );
        h.bars = ladder_bars();
        h.grades.insert(INSTRUMENT.to_owned(), grade_record(grade));
        open_gates(&mut h, INSTRUMENT);
        add_geometry(&mut h);
        let raise = h.bar(7, 1, [1_538, 1_542, 1_536, 1_540]);
        assert_eq!(rung(&raise), Some(Rule::StructureBreakeven), "{grade:?}");
        assert_eq!(h.state(&lot).stop(), Some(price(1_502)), "{grade:?}");
        let add = h.bar(7, 2, [1_540, 1_544, 1_539, 1_542]);
        (h, lot, add)
    };

    let (mut h, lot, add) = run(StockGrade::C);
    assert!(plans(&add).is_empty(), "{:?}", add.outputs);
    assert_eq!(
        held(&add),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::NewRiskBlocked
        )]
    );
    assert_eq!(
        details(&add),
        vec![(
            HoldReason::NewRiskBlocked,
            format!(
                "GATE_STOCK_GRADE_NOT_ADMITTED: {INSTRUMENT} stock grade C (story_ppm 500000, 1/2 \
                 items, weight_used_ppm 600000, missing es_surprise_pct:NOT_SUPPLIED) is not an \
                 admitted stock grade (S·A·B, S04_SWING_BREAKOUT@1.4.0, rule \
                 stock-grade.2026-11-03.1) - no buy of the held lot; its stop and exits stand"
            )
        )]
    );
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    let breach = h.mark(INSTRUMENT, h.at(7, "10:00:00"), 1_495);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );

    let (_, _, add) = run(StockGrade::S);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
}

/// 2026-10-28 (the position-management audit's #1, coordinator A): a raise keeps the price room
/// — the structural raise to 1,502 of the add geometry above, on a lot whose D1 ATR at entry is 50
/// (no profile: a swing lot's 1.0 ATR), is held at the close 1,540 (1,502 > 1,540 − 50 = 1,490):
/// the stop stays 1,400, recorded `PM_RAISE_HELD_NO_ROOM` once for the episode (the next held bar
/// records nothing new). At the close 1,555 (1,505 ≥ 1,502) it goes.
#[test]
fn a_raise_without_one_atr_of_room_under_the_price_waits() {
    let (mut h, lot) = filled(
        &LADDER,
        Open {
            atr: Some(50),
            structure_lo: Some(1_450),
            ..Open::parity("LADDER_ROOM")
        },
    );
    h.bars = ladder_bars();
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let records = |batch: &ManageBatch| -> Vec<(String, Option<String>)> {
        batch
            .outputs
            .iter()
            .filter_map(|output| match output {
                ManageOutput::Recorded { code, detail, .. } => Some((code.clone(), detail.clone())),
                _ => None,
            })
            .collect()
    };
    let held = h.bar(7, 1, RAISE_BAR);
    assert_eq!(rung(&held), None, "{:?}", held.outputs);
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    let said = records(&held);
    let (_, detail) = said
        .iter()
        .find(|(code, _)| code == "PM_RAISE_HELD_NO_ROOM")
        .unwrap_or_else(|| panic!("{:?}", held.outputs));
    let detail = detail.as_deref().expect("detail");
    assert!(
        detail.contains("1502") && detail.contains("1490") && detail.contains("a swing"),
        "{detail}"
    );
    let again = h.bar(7, 2, [1_540, 1_543, 1_538, 1_541]);
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    assert!(
        !records(&again)
            .iter()
            .any(|(code, _)| code == "PM_RAISE_HELD_NO_ROOM"),
        "once an episode: {:?}",
        again.outputs
    );
    let room = h.bar(7, 3, [1_550, 1_558, 1_548, 1_555]);
    assert_eq!(
        rung(&room),
        Some(Rule::StructureBreakeven),
        "{:?}",
        room.outputs
    );
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
}

/// §7-1b: no add while the stop is under the average — the same geometry with
/// the higher low at 1,500 puts the stop at 1,494.
#[test]
fn no_structural_add_while_the_lot_can_still_lose() {
    let (mut h, _) = ladder_lot("LADDER_NOADD");
    open_gates(&mut h, INSTRUMENT);
    ladder_days(
        &mut h,
        16,
        &[
            [1_490, 1_510, 1_505],
            [1_505, 1_525, 1_520],
            [1_515, 1_535, 1_530],
            [1_510, 1_530, 1_515],
            [1_500, 1_520, 1_505],
            [1_505, 1_525, 1_520],
            [1_520, 1_540, 1_538],
        ],
    );
    let raise = h.bar(7, 1, [1_538, 1_542, 1_536, 1_540]);
    assert_eq!(moved_stop(&raise), Some(1_494));
    let next = h.bar(7, 2, [1_540, 1_544, 1_539, 1_542]);
    assert!(plans(&next).is_empty(), "{:?}", plans(&next));
    assert!(
        !decided(&next, Cause::Rule(Rule::Pyramid)),
        "no add asked, not one held: {:?}",
        next.outputs
    );
}

/// 2026-10-29 (the position-management audit's #4): the V4 intraday break-even stage is gone with
/// pm `v3` — the entry day's H1 low 1,507, confirmed by the two hours after it and over the
/// break-even 1,505, lifts nothing (no daily higher low: no structure raise either), at 1,522 or
/// at 1,540; the stop stays `H` 1,400.
#[test]
fn an_intraday_confirmed_low_above_break_even_lifts_nothing_any_more() {
    let (mut h, lot) = ladder_lot("LADDER_H1");
    let h1 = CapabilityId("OHLCV.H1".to_owned());
    let open = h.open_at(0, 0);
    for (hour, [low, high, close]) in [
        [1_512, 1_525, 1_520],
        [1_510, 1_524, 1_515],
        [1_507, 1_520, 1_512],
        [1_509, 1_522, 1_518],
        [1_511, 1_526, 1_522],
    ]
    .into_iter()
    .enumerate()
    {
        let end = open + (i64::try_from(hour).expect("hour") + 1) * 60 * MINUTE;
        let bar = fact(
            "KIS_WS",
            "kr-h1",
            INSTRUMENT,
            (end, end + NS),
            ohlcv([close, high, low, close]),
            Quality::Healthy,
        );
        h.bars.admit(&h1, &bar, end + NS).expect("H1 bar");
    }
    for (index, bar) in [
        (20, [1_520, 1_526, 1_518, 1_522]),
        (21, [1_522, 1_542, 1_520, 1_540]),
    ] {
        let batch = h.bar(0, index, bar);
        assert_eq!(rung(&batch), None, "{:?}", batch.outputs);
        assert_eq!(moved_stop(&batch), None);
    }
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
}

// ── capital actions on held lots (LIVE-12, plan/LIVE.md) ────────────────────

/// Wednesday 2026-09-23, day 2: the fixture split's ex-date.
fn ex_day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 9, 23).expect("date")
}

/// The ex-date's KST midnight: the lots opened before it are reached.
fn ex_midnight() -> i64 {
    kst(ex_day(), "00:00:00")
}

const CA_IDENTITY: &str = "KR-000000001:2026-09-23:SHARE";

/// The ledger's split of the fixture instrument, `num` new shares for `den` old.
fn split_action(revision: u32, num: i64, den: i64) -> KnownAction {
    KnownAction {
        identity: CA_IDENTITY.into(),
        revision,
        rows: vec![(format!("kis_ksd:fixture:r{revision}"), revision)],
        ex_date: ex_day().to_string(),
        share: ShareAction {
            boundary_ns: ex_midnight(),
            factor: QtyFactor::new(num, den).expect("factor"),
        },
        prior: None,
    }
}

fn known(actions: Vec<KnownAction>) -> ShareActions {
    ShareActions {
        known: actions,
        unresolved: Vec::new(),
    }
}

/// The same action as the ledger states it without a factor.
fn unresolved() -> ShareActions {
    ShareActions {
        known: Vec::new(),
        unresolved: vec![UnresolvedAction {
            identity: CA_IDENTITY.into(),
            date: ex_day().to_string(),
            boundary_ns: ex_midnight(),
            status: "MISSING: issuer share ratio not stated".into(),
            rows: vec![("kis_ksd:fixture:r0".into(), 0)],
        }],
    }
}

/// The broker's answer for the pair: `state`, observed at `at`, holding `qty`.
fn broker(state: &str, at: i64, qty: i64) -> BrokerTruthStamp {
    BrokerTruthStamp {
        market_value: None,
        position_cost: None,
        state: state.into(),
        observed_at_ns: at,
        valid_until_ns: at + 3_600 * NS,
        position_qty: Some(qty),
    }
}

/// What one capital-action step returned.
struct CorporateStep {
    batch: ManageBatch,
    blocks: BTreeMap<(String, String), String>,
    requests: Vec<LotActionRequest>,
}

impl CorporateStep {
    fn block(&self) -> Option<&String> {
        self.blocks
            .get(&(ACCOUNT.to_owned(), INSTRUMENT.to_owned()))
    }
}

impl Harness {
    /// One capital-action step at `at` for the fixture pair: the ledger's `actions`,
    /// the broker's answer, and the execution lots answering `outcome`.
    fn corporate(
        &mut self,
        at: i64,
        actions: ShareActions,
        broker: Option<BrokerTruthStamp>,
        outcome: LotActionOutcome,
    ) -> CorporateStep {
        let facts = BTreeMap::from([(
            (ACCOUNT.to_owned(), INSTRUMENT.to_owned()),
            CorporateFacts {
                actions: Some(actions),
                broker,
            },
        )]);
        let mut requests = Vec::new();
        let mut apply = |request: &LotActionRequest| {
            requests.push(request.clone());
            Ok(outcome.clone())
        };
        let (batch, blocks) = self
            .manage
            .on_corporate_actions(&facts, &mut apply, &mut self.seq, pit(at))
            .expect("on_corporate_actions");
        self.absorb(&batch);
        CorporateStep {
            batch,
            blocks,
            requests,
        }
    }
}

fn applied() -> LotActionOutcome {
    LotActionOutcome::Applied { lots: 1 }
}

/// Before the ex session a 2:1 split re-bases the held lot once — 200 shares, the
/// stop 1,400 → 700, provisional, adds blocked — across a restart too; the
/// protective stop then judges new-basis prints against the new stop: 710 (under
/// the old stop) holds, 695 sells all 200.
#[test]
fn a_split_rebases_the_held_lot_once_and_protects_on_the_new_stop() {
    let (mut h, lot) = parity();
    let before_open = kst(ex_day(), "08:00:00");
    let step = h.corporate(
        before_open,
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert_eq!(step.requests.len(), 1, "the execution lots, once");
    assert_eq!(step.requests[0].action_id, CA_IDENTITY);
    assert_eq!(
        step.requests[0].factor,
        QtyFactor::new(2, 1).expect("factor")
    );
    assert_eq!(h.state(&lot).qty(), shares(200));
    assert_eq!(h.state(&lot).stop(), Some(price(700)));
    assert_eq!(h.state(&lot).initial_stop(), Some(price(700)));
    assert_eq!(h.state(&lot).rebases()[0].status, RebaseStatus::Provisional);
    assert!(
        step.block()
            .is_some_and(|why| why.starts_with(CORPORATE_ACTION_UNRESOLVED)),
        "{:?}",
        step.blocks
    );

    let again = h.corporate(
        before_open + NS,
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert!(again.requests.is_empty(), "never twice");
    assert!(again.block().is_some(), "still provisional");
    h.restart();
    let restored = h.corporate(
        before_open + 2 * NS,
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert!(restored.requests.is_empty(), "the rebase was persisted");
    assert_eq!(h.state(&lot).qty(), shares(200));

    let open = h.at(2, "09:05:00");
    assert!(
        plans(&h.mark(INSTRUMENT, open, 710)).is_empty(),
        "above the new stop"
    );
    let breach = h.mark(INSTRUMENT, open + NS, 695);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 200, None)
    );
}

/// Owner ticket design 2026-10-19 (lead int75 item 4, C): a capital action moves a person's
/// ticket lines with the lot — a 1:10 reverse split moves every line's price ×10 and divides its
/// shares, and the shares the flooring lost (55 → 5, 45 → 4: one of the ten) go to the highest
/// line, the more protective side, never the lowest.
#[test]
fn a_reverse_split_moves_a_persons_ticket_lines_the_shortfall_on_the_highest() {
    let (mut h, lot) = parity();
    let line = |at: i64, qty: i64| TicketLine {
        price: price(at),
        qty: shares(qty),
    };
    let at = h.at(0, "11:00:00");
    h.refresh(at);
    let session = h.calendar.session_state(at).ok();
    let request = LotLinesRequest {
        command_id: "cmd-lines".to_owned(),
        position_id: lot.position_id.clone(),
        stops: Some(vec![line(1_450, 55), line(1_400, 45)]),
        tps: Some(vec![line(1_700, 40), line(1_800, 50)]),
        invalidation: None,
        keep_legs: None,
    };
    let (batch, outcome) = h
        .manage
        .on_human_lot_lines(
            &request,
            session,
            &h.calendar,
            &h.gates,
            &mut h.seq,
            pit(at),
        )
        .expect("on_human_lot_lines");
    h.absorb(&batch);
    assert!(
        matches!(outcome, LotLinesOutcome::Applied { .. }),
        "{outcome:?}"
    );
    h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![split_action(0, 1, 10)]),
        None,
        applied(),
    );
    assert_eq!(h.state(&lot).qty(), shares(10));
    assert_eq!(h.state(&lot).stop(), Some(price(14_000)));
    let ticket = h
        .lot(&lot)
        .memory()
        .ticket()
        .cloned()
        .expect("the ticket moved");
    assert_eq!(
        ticket.stops,
        vec![line(14_500, 6), line(14_000, 4)],
        "the lost share on the highest line"
    );
    assert_eq!(ticket.tps, vec![line(17_000, 4), line(18_000, 5)]);
    assert_eq!(
        stop_lines_in_force(h.lot(&lot).memory(), h.state(&lot)),
        vec![line(14_500, 6), line(14_000, 4)]
    );
}

/// A capital action moves a person's take-profit line with the lot (lead 10-18, after the G2
/// audit): a 1:10 reverse split moves 1,700 to 17,000 — the line is the person's command, so
/// they are told (`HUMAN_TP_REBASED`, the old and the new line).
#[test]
fn a_reverse_split_moves_a_persons_take_profit_line_and_tells_them() {
    let (mut h, lot) = take_profit_line_lot(Open::parity("BASE"));
    let step = h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![split_action(0, 1, 10)]),
        None,
        applied(),
    );
    assert_eq!(h.state(&lot).qty(), shares(10));
    assert_eq!(h.state(&lot).stop(), Some(price(14_000)));
    assert_eq!(h.lot(&lot).memory().human_tp(), Some(price(17_000)));
    let told: Vec<Option<String>> = step
        .batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, detail, .. } if code == "HUMAN_TP_REBASED" => {
                Some(detail.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{:?}", step.batch.outputs);
    let detail = told[0].clone().unwrap_or_default();
    assert!(
        detail.contains("1700") && detail.contains("17000"),
        "{detail}"
    );
}

/// A capital action moves a playbook lot's judgment memories with it (lead 10-18): after bar
/// 1 watches the band 1,560–1,580, a 1:10 reverse split puts the watched band at
/// 15,600–15,800, the zone's cushion 50 at 500, and the core invalidation's level and the
/// breakout's pivot at ten times what they were — none left on the old basis.
#[test]
fn a_reverse_split_moves_a_playbook_lots_zone_invalidation_and_breakout() {
    let (mut h, lot) = zone_lot(&[]);
    h.bar_with(zone_bar(
        1,
        [1_500, 1_557, 1_500, 1_555],
        resistance(Some(STRONG_ZONE_MILLI)),
    ));
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert_eq!(
        zone.watch.map(|band| (band.lo, band.hi)),
        Some((price(1_560), price(1_580)))
    );
    let cushion = zone.cushion;
    let before = h.lot(&lot).sidecar().expect("sidecar");
    h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![split_action(0, 1, 10)]),
        None,
        applied(),
    );
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert_eq!(
        zone.watch.map(|band| (band.lo, band.hi)),
        Some((price(15_600), price(15_800)))
    );
    assert_eq!(zone.cushion, cushion * 10);
    let after = h.lot(&lot).sidecar().expect("sidecar");
    let raw = |doc: &serde_json::Value, path: &[&str]| -> i64 {
        path.iter().fold(doc, |value, key| &value[*key])["raw"]
            .as_i64()
            .unwrap_or_else(|| panic!("{path:?} in {doc}"))
    };
    for path in [
        ["judge", "machines", "invalid", "frozen", "level"].as_slice(),
        ["judge", "machines", "pm", "frozen", "breakout_bar", "pivot"].as_slice(),
    ] {
        assert_eq!(raw(&after, path), raw(&before, path) * 10, "{path:?}");
    }
}

/// The broker's matched answer, observed since the ex-date and holding the lot's 200,
/// confirms the rebase and lifts the add block; one observed before the ex-date, or
/// a diverged one, does not.
#[test]
fn a_matched_broker_holding_since_the_ex_date_confirms_the_rebase() {
    let (mut h, lot) = parity();
    let at = kst(ex_day(), "08:00:00");
    h.corporate(at, known(vec![split_action(0, 2, 1)]), None, applied());
    let early = h.corporate(
        at + NS,
        known(vec![split_action(0, 2, 1)]),
        Some(broker("MATCHED", ex_midnight() - NS, 200)),
        applied(),
    );
    assert_eq!(h.state(&lot).rebases()[0].status, RebaseStatus::Provisional);
    assert!(early.block().is_some());
    h.corporate(
        at + 2 * NS,
        known(vec![split_action(0, 2, 1)]),
        Some(broker("DIVERGED_UNKNOWN", at, 200)),
        applied(),
    );
    assert_eq!(h.state(&lot).rebases()[0].status, RebaseStatus::Provisional);
    let confirmed = h.corporate(
        at + 3 * NS,
        known(vec![split_action(0, 2, 1)]),
        Some(broker("MATCHED", at, 200)),
        applied(),
    );
    assert_eq!(h.state(&lot).rebases()[0].status, RebaseStatus::Confirmed);
    assert_eq!(confirmed.block(), None);
    assert_eq!(h.state(&lot).qty(), shares(200));
}

/// The execution lots refusing the action (a live order of the pair): nothing moves,
/// one escalation, adds blocked, and it is tried again — applied once the lots take it.
#[test]
fn a_refused_action_is_escalated_once_blocks_adds_and_is_tried_again() {
    let (mut h, lot) = parity();
    let at = kst(ex_day(), "08:00:00");
    let refused = LotActionOutcome::Refused("an order of the pair is live".into());
    let first = h.corporate(
        at,
        known(vec![split_action(0, 2, 1)]),
        None,
        refused.clone(),
    );
    assert_eq!(h.state(&lot).qty(), shares(100), "nothing moved");
    assert!(h.state(&lot).rebases().is_empty());
    assert_eq!(
        held(&first.batch),
        vec![(
            lot.position_id.clone(),
            Cause::Reconcile,
            HoldReason::CorporateActionRefused
        )]
    );
    assert!(
        first
            .block()
            .is_some_and(|why| why.contains("an order of the pair is live"))
    );
    let second = h.corporate(at + NS, known(vec![split_action(0, 2, 1)]), None, refused);
    assert!(held(&second.batch).is_empty(), "escalated once per episode");
    assert_eq!(second.requests.len(), 1, "tried again");
    h.corporate(
        at + 2 * NS,
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert_eq!(h.state(&lot).qty(), shares(200));
}

/// A reconciliation of the entry order after the split states its 100 filled shares
/// of the old basis: the lot keeps its 200 on the new one, open.
#[test]
fn a_reconciliation_after_a_split_states_the_holding_on_the_new_basis() {
    let (mut h, lot) = parity();
    let at = kst(ex_day(), "08:00:00");
    h.corporate(at, known(vec![split_action(0, 2, 1)]), None, applied());
    let fill = format!("fill-{}", lot.entry);
    let answer = h.reconcile(
        &lot.entry,
        OrderState::Filled,
        &[(fill.as_str(), 100, 1_500)],
        0,
        at + NS,
    );
    h.exec(&answer);
    assert_eq!(h.state(&lot).qty(), shares(200));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
}

/// While the broker holds fewer shares than a provisional action expects, a sell asks
/// for no more than it holds; holding none, the protective exit waits for them.
#[test]
fn a_provisional_rebase_sells_no_more_than_the_broker_holds() {
    let (mut h, lot) = parity();
    let at = kst(ex_day(), "08:00:00");
    h.corporate(at, known(vec![split_action(0, 2, 1)]), None, applied());
    h.account()
        .sell_ceilings
        .insert(lot.lot_id.clone(), shares(100));
    let breach_at = h.at(2, "09:05:00");
    let breach = h.mark(INSTRUMENT, breach_at, 695);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );

    let (mut h, lot) = parity();
    h.corporate(at, known(vec![split_action(0, 2, 1)]), None, applied());
    h.account()
        .sell_ceilings
        .insert(lot.lot_id.clone(), shares(0));
    let held_at = h.at(2, "09:05:00");
    let held_back = h.mark(INSTRUMENT, held_at, 695);
    assert!(plans(&held_back).is_empty());
    assert!(
        held(&held_back)
            .iter()
            .any(|(_, _, reason)| *reason == HoldReason::CorporateActionPending),
        "{:?}",
        held_back.outputs
    );
}

/// The ledger states no factor and the broker, since the ex-date, holds 200 of the
/// lot's 100: the ratio 2:1 re-bases it as its own action (`BROKER_QTY`), adds blocked
/// until the ledger agrees. The ledger's 2:1 then applies nothing more; a 3:1 is
/// refused and escalated.
#[test]
fn a_broker_holding_ratio_rebases_an_action_without_a_factor() {
    let (mut h, lot) = parity();
    let at = kst(ex_day(), "08:30:00");
    let step = h.corporate(
        at,
        unresolved(),
        Some(broker("DIVERGED_UNKNOWN", at, 200)),
        applied(),
    );
    assert_eq!(step.requests.len(), 1);
    assert_eq!(
        step.requests[0].action_id,
        format!("{CA_IDENTITY}:BROKER_QTY")
    );
    assert_eq!(
        step.requests[0].factor,
        QtyFactor::new(2, 1).expect("factor")
    );
    assert_eq!(h.state(&lot).qty(), shares(200));
    assert!(
        step.block()
            .is_some_and(|why| why.contains("awaits the ledger's factor"))
    );

    let agreed = h.corporate(at + NS, known(vec![split_action(0, 2, 1)]), None, applied());
    assert!(
        agreed.requests.is_empty(),
        "the ledger's action is the one applied"
    );
    assert!(
        agreed
            .block()
            .is_some_and(|why| !why.contains("awaits the ledger's factor"))
    );
    let contradicted = h.corporate(
        at + 2 * NS,
        known(vec![split_action(1, 3, 1)]),
        None,
        applied(),
    );
    assert!(contradicted.requests.is_empty());
    assert_eq!(
        held(&contradicted.batch),
        vec![(
            lot.position_id.clone(),
            Cause::Reconcile,
            HoldReason::CorporateActionRefused
        )]
    );
}

/// Without a factor and without a broker ratio: nothing moves, adds blocked.
#[test]
fn an_action_without_a_factor_blocks_adds_and_moves_nothing() {
    let (mut h, lot) = parity();
    let step = h.corporate(kst(ex_day(), "08:00:00"), unresolved(), None, applied());
    assert!(step.requests.is_empty());
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert!(
        step.block()
            .is_some_and(|why| why.contains("has no factor"))
    );
}

/// A lot whose first fill came after the ex-date's midnight holds new shares: the
/// action does not reach it.
#[test]
fn a_lot_opened_after_the_ex_date_is_not_rebased() {
    let (mut h, lot) = parity();
    let mut action = split_action(0, 2, 1);
    action.share.boundary_ns = kst(day0(), "00:00:00");
    action.ex_date = day0().to_string();
    let step = h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![action]),
        None,
        applied(),
    );
    assert!(step.requests.is_empty());
    assert_eq!(step.block(), None);
    assert_eq!(h.state(&lot).qty(), shares(100));
}

// ── a session the lot's basis cannot explain (LIVE-12 3b) ───────────────────

/// What day `day`'s prices are judged against: the prior close `prior_close` and the
/// broker's answer `(holding, observed at)`.
fn watch_on(h: &mut Harness, lot: &Lot, day: u32, prior_close: i64, broker: Option<(i64, i64)>) {
    let session_start_ns = h.at(day, "00:00:00");
    let session_date = add_trading_days(&h.calendar, day0(), day)
        .expect("calendar")
        .expect("in range");
    let prior_close = h.px(prior_close);
    // The session before `day`: day − 1 of the fixture, or Friday 2026-09-18 for day 0.
    let previous = if day == 0 {
        NaiveDate::from_ymd_opt(2026, 9, 18).expect("date")
    } else {
        add_trading_days(&h.calendar, day0(), day - 1)
            .expect("calendar")
            .expect("in range")
    };
    h.account().corporate_watch.insert(
        lot.lot_id.clone(),
        CorporateWatch {
            prior_close,
            prior_session: previous,
            previous_session: Some(previous),
            session_date,
            session_start_ns,
            broker,
        },
    );
}

fn suspected(batch: &ManageBatch) -> bool {
    held(batch)
        .iter()
        .any(|(_, _, reason)| *reason == HoldReason::CorporateActionSuspected)
}

/// KR: a print outside KRX's daily limit of the prior close (1,500 → 700, −53 %) is no
/// trade on the lot's basis — the ex session of an action the lot has not taken: no
/// stop, held and said once. A print inside the limit under the stop (1,390) sells.
#[test]
fn kr_a_print_outside_the_daily_limit_decides_nothing_on_the_lot() {
    let (mut h, lot) = parity();
    watch_on(&mut h, &lot, 2, 1_500, None);
    let at = h.at(2, "09:05:00");
    let gap = h.mark(INSTRUMENT, at, 700);
    assert!(plans(&gap).is_empty());
    assert_eq!(
        held(&gap),
        vec![(
            lot.position_id.clone(),
            Cause::Lattice,
            HoldReason::CorporateActionSuspected
        )]
    );
    assert!(h.lot(&lot).memory().ca_suspect_since().is_some());
    let again = h.mark(INSTRUMENT, at + NS, 690);
    assert!(plans(&again).is_empty());
    assert!(held(&again).is_empty(), "said once per episode");
    let real = h.mark(INSTRUMENT, at + 60 * NS, 1_390);
    assert_eq!(
        sell(&only_plan(&real).1),
        (Purpose::ProtectiveExit, 100, None)
    );
    assert_eq!(h.lot(&lot).memory().ca_suspect_since(), None);
}

/// KR: a closed bar ten times the prior close (a 1:10 consolidation the lot has not
/// taken) moves nothing — no take-profit, no raise.
#[test]
fn kr_a_bar_outside_the_daily_limit_decides_nothing_on_the_lot() {
    let (mut h, lot) = parity();
    watch_on(&mut h, &lot, 2, 1_500, None);
    let stop = h.state(&lot).stop();
    let batch = h.bar(2, 4, [15_000, 15_100, 14_900, 15_000]);
    assert!(plans(&batch).is_empty());
    assert!(suspected(&batch), "{:?}", batch.outputs);
    assert_eq!(h.state(&lot).stop(), stop, "no raise on that price");
}

/// The broker holding the lot's shares in a 4:3 split's shape since the session began,
/// and the price moved by that split (1,500 → 1,125, inside KRX's daily limit): a split
/// the lot has not taken — a print under the old stop sells nothing.
#[test]
fn a_broker_holding_ratio_since_the_session_holds_the_lots_decisions() {
    let (mut h, lot) = parity();
    let observed = h.at(2, "08:30:00");
    watch_on(&mut h, &lot, 2, 1_500, Some((133, observed)));
    let at = h.at(2, "09:05:00");
    let print = h.mark(INSTRUMENT, at, 1_125);
    assert!(plans(&print).is_empty());
    assert!(suspected(&print));
}

/// 11-03 (008930): a holding no split explains (476 of the lot's 100), or a split's shape
/// with a price that did not move by it (200 at −7 %), is the lot's books — the stop
/// sells, nothing is suspected.
#[test]
fn a_holding_mismatch_no_split_explains_never_holds_the_stop() {
    for (case, broker) in [("no split shape", 476), ("price not moved", 200)] {
        let (mut h, lot) = parity();
        let observed = h.at(2, "08:30:00");
        watch_on(&mut h, &lot, 2, 1_500, Some((broker, observed)));
        let at = h.at(2, "09:05:00");
        let print = h.mark(INSTRUMENT, at, 1_390);
        assert!(!suspected(&print), "{case}: {:?}", print.outputs);
        assert_eq!(
            sell(&only_plan(&print).1),
            (Purpose::ProtectiveExit, 100, None),
            "{case}"
        );
    }
}

/// US: a 2:1-shaped gap ($150.00 → $75.00) with the broker's holding from before the
/// session waits for a fresh one; an unchanged one arrives — the stop sells (a real
/// fall is sold).
#[test]
fn us_a_split_shaped_gap_waits_for_a_fresh_holding_then_sells_a_real_fall() {
    let (mut h, lot) = us_lot("CA-US-1");
    let stale = h.at(1, "16:30:00");
    watch_on(&mut h, &lot, 2, 15_000, Some((100, stale)));
    let t0 = h.at(2, "09:35:00");
    let first = h.mark(US_INSTRUMENT, t0, 7_500);
    assert!(plans(&first).is_empty());
    assert!(suspected(&first));
    let waiting = h.mark(US_INSTRUMENT, t0 + 10 * NS, 7_500);
    assert!(plans(&waiting).is_empty());
    watch_on(&mut h, &lot, 2, 15_000, Some((100, t0 + 5 * NS)));
    let fresh = h.mark(US_INSTRUMENT, t0 + 11 * NS, 7_500);
    assert_eq!(
        sell(&only_plan(&fresh).1),
        (Purpose::ProtectiveExit, 100, None)
    );
    assert_eq!(
        h.lot(&lot).memory().ca_suspect_since(),
        None,
        "the wait answered: no add block lingers"
    );
}

/// US: no fresh holding within the wait — the stop sells at its end.
#[test]
fn us_a_split_shaped_gap_sells_after_the_wait_without_a_fresh_holding() {
    let (mut h, lot) = us_lot("CA-US-2");
    let stale = h.at(1, "16:30:00");
    watch_on(&mut h, &lot, 2, 15_000, Some((100, stale)));
    let t0 = h.at(2, "09:35:00");
    assert!(plans(&h.mark(US_INSTRUMENT, t0, 7_500)).is_empty());
    let before = h.mark(US_INSTRUMENT, t0 + SUSPECT_WAIT_NS - NS, 7_500);
    assert!(plans(&before).is_empty());
    let after = h.mark(US_INSTRUMENT, t0 + SUSPECT_WAIT_NS, 7_500);
    assert_eq!(
        sell(&only_plan(&after).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// US: a fresh holding of twice the shares answers the wait — a split: still held.
#[test]
fn us_a_fresh_holding_of_twice_the_shares_keeps_the_gap_held() {
    let (mut h, lot) = us_lot("CA-US-3");
    let stale = h.at(1, "16:30:00");
    watch_on(&mut h, &lot, 2, 15_000, Some((100, stale)));
    let t0 = h.at(2, "09:35:00");
    assert!(plans(&h.mark(US_INSTRUMENT, t0, 7_500)).is_empty());
    watch_on(&mut h, &lot, 2, 15_000, Some((200, t0 + 5 * NS)));
    let held_on = h.mark(US_INSTRUMENT, t0 + SUSPECT_WAIT_NS + NS, 7_500);
    assert!(plans(&held_on).is_empty());
}

/// US: a gap no split ratio explains ($150.00 → $109.50, −27 %) is a real move — the
/// stop sells at once.
#[test]
fn us_a_gap_no_split_explains_sells_at_once() {
    let (mut h, lot) = us_lot("CA-US-4");
    let stale = h.at(1, "16:30:00");
    watch_on(&mut h, &lot, 2, 15_000, Some((100, stale)));
    let t0 = h.at(2, "09:35:00");
    let fall = h.mark(US_INSTRUMENT, t0, 10_950);
    assert_eq!(
        sell(&only_plan(&fall).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// A lot first filled this session holds this session's shares: yesterday's close is
/// not its basis — a print under its stop sells, whatever the gap.
#[test]
fn a_lot_opened_this_session_is_never_suspected() {
    let (mut h, lot) = parity();
    watch_on(&mut h, &lot, 0, 3_000, None);
    let at = h.at(0, "09:30:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// The last stored close is two sessions old (a lagging daily ingest): a real two-day
/// move (1,500 → 800) is no evidence of a capital action — the stop sells.
#[test]
fn a_prior_close_of_an_older_session_is_not_judged_against() {
    let (mut h, lot) = parity();
    watch_on(&mut h, &lot, 2, 1_500, None);
    let two_back = add_trading_days(&h.calendar, day0(), 0)
        .expect("calendar")
        .expect("in range");
    h.account()
        .corporate_watch
        .get_mut(&lot.lot_id)
        .expect("the watch")
        .prior_session = two_back;
    let at = h.at(2, "09:05:00");
    let fall = h.mark(INSTRUMENT, at, 800);
    assert_eq!(
        sell(&only_plan(&fall).1),
        (Purpose::ProtectiveExit, 100, None)
    );
}

/// After a pre-open rebase, a bar of the session before the ex-date (old basis) moves
/// nothing on the new basis: no take-profit, no high-water, no stop.
#[test]
fn a_bar_from_before_the_ex_date_is_never_read_on_the_new_basis() {
    let (mut h, lot) = parity();
    h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    let high_water = h.lot(&lot).memory().high_water();
    let stop = h.state(&lot).stop();
    let old = h.bar(1, 4, [1_600, 1_700, 1_590, 1_690]);
    assert!(plans(&old).is_empty(), "{:?}", old.outputs);
    assert_eq!(h.lot(&lot).memory().high_water(), high_water);
    assert_eq!(h.state(&lot).stop(), stop);
}

// ── SB-50: an unknown buy does not hold the held shares' exits ──────────────

/// `STRATEGY.md` §14 (SB-50, review D-1): the pyramid add's ack is lost while
/// the lot holds 100 — the lot is not frozen, the breach sells the 100 it is
/// sure of, and no further buy goes while the add is unknown. (An unknown
/// *sell* still freezes: `a_lot_whose_broker_truth_is_unknown_is_frozen`.)
/// The add is [`pyramid_lot`]'s structural one (K3: no TP1 sold 40 first).
#[test]
fn an_unknown_buy_keeps_a_protective_sell_of_the_confirmed_shares() {
    let (mut h, lot) = pyramid_lot("PYR_UNKNOWN");
    let held_before = h.state(&lot).qty().raw();
    assert_eq!(held_before, 100);
    let add = h.bar(7, 2, ADD_BAR);
    let (_, plan) = only_plan(&add);
    assert_eq!(order_of(&plan).0, Side::Buy);
    let add_intent = intent_of(&plan);
    let at = h.at(7, "09:45:05");
    h.submit(&add_intent, at);
    let lost = h.fact(
        &add_intent,
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_owned(),
        },
        at,
    );
    h.exec(&[lost]);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open, "not frozen");
    assert!(h.state(&lot).has_unknown_buy());
    assert_eq!(
        h.state(&lot).qty().raw(),
        held_before,
        "the confirmed shares only"
    );

    // Another close over the swing high: no buy while the add is unknown.
    let again = h.bar(7, 3, [1_545, 1_552, 1_544, 1_550]);
    assert!(
        again
            .outputs
            .iter()
            .all(|output| !matches!(output, ManageOutput::Plan { plan, .. } if order_of(plan).0 == Side::Buy)),
        "{:?}",
        again.outputs
    );

    // The breach of the raised 1,502: every confirmed share goes, protectively.
    let breach = h.bar(7, 4, BREACH_BAR);
    let (_, exit) = only_plan(&breach);
    let (purpose, qty, _) = sell(&exit);
    assert_eq!(purpose, Purpose::ProtectiveExit);
    assert_eq!(qty, held_before);
}

// ── SB-48 D2: a drain withdraws resting buys, never sells ───────────────────

/// `docs/research/2026-10-13-sb48-protection-gap.md` §4 D (lead 46): when the
/// host drains, the account's working entry is asked to cancel — it must not
/// fill while nothing runs to protect it — and a working protective sell keeps
/// working. No kill latch is left: after the restart the lots decide as usual.
#[test]
fn a_drain_cancels_working_paper_entries_and_keeps_protective_exits() {
    let mut h = Harness::new(&CANONICAL);
    let resting = h.open(&CANONICAL, Open::parity("RESTING"));
    let holding = h.open(
        &CANONICAL,
        Open {
            instrument: THIRD,
            ..Open::parity("HELD")
        },
    );
    let at = h.at(0, "09:00:02");
    h.submit(&resting.entry, at);
    h.fill_entry(&holding);
    let breach = h.mark(THIRD, h.at(0, "10:00:00"), 1_390);
    let protect = intent_of(&only_plan(&breach).1);
    h.submit(&protect, h.at(0, "10:00:01"));

    let drained = h.drain(h.at(0, "10:00:02"));
    assert_eq!(
        cancels(&drained),
        vec![(resting.entry.clone(), CancelReason::DrainRestingBuy)],
        "the resting entry only - the protective sell keeps working"
    );
    for lot in [&resting, &holding] {
        assert_eq!(h.state(lot).kill(), KillState::Clear, "no latch");
    }
    assert!(
        h.drain(h.at(0, "10:00:03")).outputs.is_empty(),
        "nothing asked twice"
    );
}

// ── SB-74 B: a held playbook lot's zone machine (TRADING-PIPELINE §12-1) ────

/// `S04_SWING_BREAKOUT@1.6.1`, a STR-32 playbook version (`SETUP_SCENARIO_FACTORY_V2`): its
/// lots are managed by their playbook's PM variant, the zone machine on top.
static PLAYBOOK: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.6.1/strategy.toml"
    )))
});

/// The A2 box breakout on T2, a pair of 1.6.1's `D1_SETUPS_BREAKOUT_V2`: its lot is PB-BRK's,
/// managed by PM-BRK (break-even at 1 R, the M15 swing trail, D1 EMA10 from 3 R).
const BRK_SCOPE: &str = "D1_SETUP_A2_BOX_BREAKOUT_T2";

/// A weak band's strength (scale 3): 2.0, under `ZONE_TP_MIN_STRENGTH_MILLI` (4.159).
const WEAK_ZONE_MILLI: i64 = 2_000;
/// A strong band's strength (scale 3): 5.0.
const STRONG_ZONE_MILLI: i64 = 5_000;

/// The first resistance 1,560–1,580 at `strength_milli`: watched from a close of 1,554 (D1 ATR
/// 20, the approach 0.3 ATR = 6), touched by a price or an M15 high of 1,560, rejected — once
/// touched — by an M15 close under 1,560 × (1 − 50 bp) = 1,552.2, broken by one over 1,580 with
/// the session RVOL.
const fn resistance(strength_milli: Option<i64>) -> ZoneFact {
    ZoneFact {
        lo: 1_560,
        hi: 1_580,
        id: "D1:zone:r1",
        strength_milli,
    }
}

/// Bar `index` of day 0 whose view carries `zone`.
fn zone_bar(index: i64, ohlc: [i64; 4], zone: ZoneFact) -> BarSpec {
    BarSpec {
        zone: Some(zone),
        ..BarSpec::at(0, index, ohlc)
    }
}

/// A filled 1.6.1 PB-BRK lot — 100 at 1,500, `H` 1,400 (R = 100), `X` 1,450 (the cushion
/// `X − H` = 50), entry ATR 30 — with `legs` (`(price, shares)`) planned under its entry as a
/// setup ladder's (none: a single leg). Its store reads the history calendar's daily bars:
/// sixteen flat days before day 0 (D1 ATR 20, EMA10 1,500), none closing over the 1,500 pivot,
/// so no breakout bar is held and neither the failed breakout nor B2 judges the lot.
fn zone_lot(legs: &[(i64, i64)]) -> (Harness, Lot) {
    use stock_host::composition::manage::{LadderOrigin, PlannedRung, StarterPlan};
    let mut h = Harness::new(&PLAYBOOK);
    // The plan's 1R: the entry's 100 × (1,500 − 1,400) and each leg's shares down to `H`.
    let mut risk: i64 = 100 * (1_500 - 1_400);
    for (at, qty) in legs {
        risk += qty * (at - 1_400);
    }
    let rungs: Vec<PlannedRung> = legs
        .iter()
        .enumerate()
        .map(|(index, &(at, qty))| PlannedRung {
            id: format!("leg{}", index + 2),
            kind: stock_position::RungKind::Ladder,
            price: price(at),
            qty: shares(qty),
        })
        .collect();
    let plan = StarterPlan {
        budget_1r: Money::new(risk, 0).expect("1R"),
        rungs,
        origin: LadderOrigin::Setup,
    };
    let open = Open {
        structure_lo: Some(1_450),
        ..Open::parity(BRK_SCOPE)
    };
    let lot = h
        .try_open_planned(&PLAYBOOK, open, (!legs.is_empty()).then_some(&plan))
        .expect("open_entry");
    h.fill_entry(&lot);
    h.bars = BarStore::from_capabilities(&capability::builtin())
        .with_capacity(Timeframe::M15, 512)
        .expect("M15 capacity")
        .with_calendar(std::sync::Arc::new(history_calendar()))
        .expect("calendar");
    ladder_days(&mut h, 16, &[]);
    (h, lot)
}

/// Judgment-layer design §12-1 C: a lot's sidecar is the judgment layer's shape — `judge`, its
/// machines' states and memory (`pm`, `exit` …), beside the effector's and the ledger's fields as
/// they are, and no `legacy` for a lot opened since — and a restart reads it back to the same
/// memory and writes the same document again.
#[test]
fn a_lots_sidecar_is_the_judgment_layers_shape_and_reads_back_the_same() {
    let (mut h, lot) = parity();
    let sidecar = h.lot(&lot).sidecar().expect("sidecar");
    let machines = sidecar["judge"]["machines"]
        .as_object()
        .expect("the machines");
    assert!(
        machines.contains_key("pm") && machines.contains_key("exit"),
        "{sidecar}"
    );
    assert_eq!(sidecar["judge"]["machines"]["exit"]["state"], "Holding");
    for owned in [
        "stage",
        "high_water",
        "sessions_seen",
        "entry_date",
        "entry_structure_lo",
    ] {
        assert!(
            sidecar.get(owned).is_none(),
            "{owned} is the machines' ({sidecar})"
        );
    }
    for kept in ["market", "book", "candidate_id", "entry", "buys", "exits"] {
        assert!(
            sidecar.get(kept).is_some(),
            "{kept} stays as it is ({sidecar})"
        );
    }
    assert!(
        sidecar.get("legacy").is_none(),
        "a lot opened since has no legacy"
    );
    let before = h.lot(&lot).memory().clone();
    h.restart();
    assert_eq!(h.lot(&lot).memory(), &before);
    assert_eq!(h.lot(&lot).sidecar().expect("sidecar"), sidecar);
}

/// Design §14-2 G13: a held lot's `judge_view` rows are its machines', in machine order — the
/// judgment part's (`exit`, `pm`), `extended` and `gate.freeze` — each naming its table's hash,
/// with no last decision and nothing waited for without the effector's traces; the same lot is
/// the same bytes twice and after a restart; a warn freeze is stated with its filing, since its
/// receipt.
#[test]
fn a_held_lots_judge_view_is_its_machines_in_order_and_the_same_bytes_again() {
    use stock_host::composition::manage::{FREEZE_CLEAR, FREEZE_FROZEN, FREEZE_MACHINE, LotFreeze};
    use stock_host::execution::{JudgeEntityKind, JudgeViewRow};

    let (mut h, lot) = parity();
    let tables = h.manage.table_hashes();
    let at = h.at(0, "09:10:00");
    let rows = h
        .lot(&lot)
        .judge_view(&tables, None, None, at)
        .expect("the rows");
    let machines: Vec<&str> = rows.iter().map(|row| row.machine.as_str()).collect();
    let mut sorted = machines.clone();
    sorted.sort_unstable();
    assert_eq!(machines, sorted, "one row a machine, in machine order");
    for machine in ["exit", "extended", FREEZE_MACHINE, "pm"] {
        assert!(machines.contains(&machine), "{machine}: {machines:?}");
    }
    for row in &rows {
        assert_eq!(row.entity_kind, JudgeEntityKind::Lot);
        assert_eq!(row.entity_id, lot.position_id);
        assert_eq!(row.decided_at_ns, at);
        assert!(row.last.is_none(), "no last decision is invented");
        assert_eq!(row.waiting, serde_json::json!([]));
        assert!(row.state_args.is_object() && row.memory.is_object());
        assert_eq!(row.table_hash.len(), 64);
    }
    let row = |rows: &[JudgeViewRow], machine: &str| -> JudgeViewRow {
        rows.iter()
            .find(|row| row.machine == machine)
            .cloned()
            .expect(machine)
    };
    assert_eq!(row(&rows, "extended").state, "Quiet");
    assert_eq!(row(&rows, "exit").state, "Holding");
    assert_eq!(row(&rows, "pm").table_hash, tables["pm"]);
    let clear = row(&rows, FREEZE_MACHINE);
    assert_eq!(clear.state, FREEZE_CLEAR);
    assert_eq!(clear.state_args, serde_json::json!({}));
    assert_eq!(clear.table_hash, tables["gate"]);

    let again = h
        .lot(&lot)
        .judge_view(&tables, None, None, at)
        .expect("again");
    assert_eq!(
        serde_json::to_string(&again).expect("json"),
        serde_json::to_string(&rows).expect("json"),
        "the same lot is the same bytes"
    );
    h.restart();
    assert_eq!(
        h.lot(&lot)
            .judge_view(&h.manage.table_hashes(), None, None, at)
            .expect("after a restart"),
        rows
    );

    let freeze = LotFreeze {
        others: Vec::new(),
        filing: "20261014000123".to_owned(),
        receipt_date: NaiveDate::from_ymd_opt(2026, 10, 14).expect("date"),
        title: "rights issue".to_owned(),
        category: "rights_issue".to_owned(),
        severity: -40,
        source: "dart_list_poll".to_owned(),
    };
    let frozen = h
        .lot(&lot)
        .judge_view(&tables, Some(&freeze), None, at)
        .expect("frozen");
    let frozen = row(&frozen, FREEZE_MACHINE);
    assert_eq!(frozen.state, FREEZE_FROZEN);
    assert_eq!(
        frozen.state_args,
        serde_json::json!({
            "filing": "20261014000123",
            "receipt_date": "2026-10-14",
            "title": "rights issue",
            "category": "rights_issue",
            "severity": -40,
            "source": "dart_list_poll",
        })
    );
}

/// The zone machine's record of `lot` as the sidecar keeps it — with `touched`, `take_profit`
/// and `noted`, which `ZoneView` does not show; each is absent while unset — in the older
/// document's spelling ([`older_sidecar`]).
fn zone_record(h: &Harness, lot: &Lot) -> serde_json::Value {
    older_sidecar(h.lot(lot).sidecar().expect("sidecar"))["zone"].clone()
}

/// A stored sidecar (the judgment layer's shape, judgment-layer design §12-1 C) as the older
/// `ManageMemory` document it rebuilds to (`stock_judge::migrate::to_manage_memory`): what a
/// test of one field reads it in.
fn older_sidecar(mut sidecar: serde_json::Value) -> serde_json::Value {
    let doc = sidecar.as_object_mut().expect("the sidecar is an object");
    doc.remove(stock_host::composition::manage::SIDECAR_LEGACY);
    let judge = doc
        .remove(stock_host::composition::manage::SIDECAR_JUDGE)
        .expect("the judgment part");
    let judge: stock_judge::migrate::JudgeMemory =
        serde_json::from_value(judge).expect("the judgment memory");
    stock_judge::migrate::to_manage_memory(&judge, &sidecar).expect("rebuilds")
}

/// The number `label` of `link`'s item.
fn link_number(link: &TapeLink, label: &str) -> Option<i128> {
    link.item
        .numeric()
        .iter()
        .find(|number| number.label() == label)
        .map(|number| number.raw())
}

/// `(rule, stop)` of each PM decision of `batch` that moved the stop — the zone machine's own
/// record links carry no `stop`, an add's neither.
fn raises(batch: &ManageBatch) -> Vec<(&str, i128)> {
    batch
        .links
        .iter()
        .filter(|link| link.item.kind() == StepKind::EntryPmIntent)
        .filter_map(|link| {
            let stop = link_number(link, "stop")?;
            Some((link.item.id().rsplit(':').nth(1)?, stop))
        })
        .collect()
}

/// Lead 6e D1 (정민님 "저항선 닿고 하락"): a fall from under the watched band that never touched
/// it is no rejection. A strong band, whose rejection over the average would sell the lot: bar
/// 1 closes at 1,555 — within the approach, the band is watched — its high 1,557 short of the
/// band's 1,560; bar 2 (high 1,557) closes at 1,548, under 1,552.2, and bar 3 at 1,530. Nothing
/// is sold, tightened or recorded: the lot is held and the band still watched.
#[test]
fn a_fall_that_never_touched_the_band_is_no_rejection() {
    let (mut h, lot) = zone_lot(&[]);
    let band = resistance(Some(STRONG_ZONE_MILLI));
    let watch = h.bar_with(zone_bar(1, [1_540, 1_557, 1_538, 1_555], band));
    assert!(plans(&watch).is_empty(), "{:?}", watch.outputs);
    assert!(
        !decided(&watch, Cause::ZoneRejectTakeProfit),
        "{:?}",
        watch.outputs
    );
    let zone = h.lot(&lot).memory().zone().expect("the zone machine ran");
    let watched = zone.watch.expect("1,555 is within the approach");
    assert_eq!(
        (watched.lo, watched.hi, watched.id, watched.strength_milli),
        (price(1_560), price(1_580), Some("D1:zone:r1"), Some(5_000))
    );
    for (index, ohlc) in [
        (2, [1_555, 1_557, 1_545, 1_548]),
        (3, [1_548, 1_550, 1_525, 1_530]),
    ] {
        let fall = h.bar_with(zone_bar(index, ohlc, band));
        assert!(plans(&fall).is_empty(), "bar {index}: {:?}", fall.outputs);
        assert!(held(&fall).is_empty(), "bar {index}: {:?}", fall.outputs);
        assert!(raises(&fall).is_empty(), "bar {index}: {:?}", raises(&fall));
    }
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert!(zone.watch.is_some(), "still watched");
    assert_eq!(zone.last, None, "no zone event");
    let record = zone_record(&h, &lot);
    for key in ["touched", "noted"] {
        assert!(record.get(key).is_none(), "{key}: {record}");
    }
}

/// TRADING-PIPELINE §12-1 rejection of a weak band, touched first (lead 6e D1), recorded only —
/// FLOW-1018 §1-7(g): no M15 trail raise any more (G-7: before a true break-even the stop moves
/// on structure). FLOW-1018 §1-6: no 1 R break-even either — bar 1's high 1,620 (1.2 R) raises
/// nothing; FLOW-1018 §1-7 '구현 10-18 — 프로필': nor bar 2's 1,820 (3.2 R) — no live row switches
/// to a D1 average any more (the ungraded lot is swing: its trail is the D1 higher low after TP1 or
/// a true break-even) — and the swing low does not trail. The band 1,860–1,880 (strength 2.0, a
/// weak band: no strong-band judgment) is watched from bar 3's close 1,856 and touched by bar 4's
/// high 1,866; bars 5–7 close over 1,860 × (1 − 50 bp) = 1,850.7, and bar 8 closes at 1,845, under
/// it: the rejection — its record (`ZONE_REJECT`, weak), the watch ended, the stop still `H`
/// 1,400.
#[test]
fn a_touched_weak_band_that_rejects_is_recorded_without_a_raise() {
    let (mut h, lot) = zone_lot(&[]);
    let band = ZoneFact {
        lo: 1_860,
        hi: 1_880,
        id: "D1:zone:r2",
        strength_milli: Some(WEAK_ZONE_MILLI),
    };
    let first = h.bar_with(zone_bar(1, [1_500, 1_620, 1_500, 1_610], band));
    assert!(
        raises(&first).is_empty(),
        "no 1 R break-even: {:?}",
        raises(&first)
    );
    let run = h.bar_with(zone_bar(2, [1_610, 1_820, 1_605, 1_810], band));
    assert!(
        raises(&run).is_empty(),
        "3.2 R: no D1 average switch: {:?}",
        raises(&run)
    );
    for (index, ohlc) in [
        (3, [1_810, 1_858, 1_805, 1_856]),
        (4, [1_856, 1_866, 1_820, 1_858]),
        (5, [1_858, 1_862, 1_790, 1_852]),
        (6, [1_852, 1_864, 1_800, 1_856]),
        (7, [1_856, 1_866, 1_810, 1_858]),
    ] {
        let bar = h.bar_with(zone_bar(index, ohlc, band));
        assert!(plans(&bar).is_empty(), "bar {index}: {:?}", bar.outputs);
        assert!(
            !decided(&bar, Cause::ZoneRejectTakeProfit),
            "bar {index}: {:?}",
            bar.outputs
        );
        assert!(raises(&bar).is_empty(), "bar {index}: {:?}", raises(&bar));
    }
    assert_eq!(
        h.state(&lot).stop(),
        Some(price(1_400)),
        "no swing trail past 3 R"
    );
    let watching = h.lot(&lot).memory().zone().and_then(|zone| zone.watch);
    assert!(watching.is_some(), "1,856 is within the approach");
    assert_eq!(zone_record(&h, &lot)["touched"].as_bool(), Some(true));

    let reject = h.bar_with(zone_bar(8, [1_858, 1_860, 1_835, 1_845], band));
    assert!(plans(&reject).is_empty(), "{:?}", reject.outputs);
    assert!(
        raises(&reject).is_empty(),
        "no trail raise: {:?}",
        raises(&reject)
    );
    let link = zone_record_link(&reject, "ZONE_REJECT");
    for (label, value) in [("zone_strong", 0), ("zone_lo", 1_860), ("zone_hi", 1_880)] {
        assert_eq!(link_number(&link, label), Some(value), "{label}");
    }
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert_eq!(zone.watch, None, "the watch ended");
    assert_eq!(zone.last.map(|last| last.lo), Some(price(1_860)));
    assert!(zone_record(&h, &lot).get("touched").is_none());
}

/// Lead 6e D2 (TRADING-PIPELINE §12-1): before the machine starts — a ladder leg still planned,
/// no band broken — a touched rejection is recorded only (`ZONE_REJECT_BEFORE_START`): the watch
/// ends, nothing is sold and the stop stays. The lot holds a leg at 1,460; bar 5 closes at 1,555
/// — watched — and bar 6 touches 1,566 and closes at 1,545, under 1,552.2 and over the 1,500
/// average (a started machine records `ZONE_REJECT` instead — FLOW-1018 §1-7(g): no sell, no
/// raise either way). Weak or strong, the leg stays planned.
#[test]
fn a_rejection_before_the_machine_starts_is_recorded_only() {
    for strength in [WEAK_ZONE_MILLI, STRONG_ZONE_MILLI] {
        let (mut h, lot) = zone_lot(&[(1_460, 50)]);
        let band = resistance(Some(strength));
        for (index, ohlc) in [
            (1, [1_512, 1_530, 1_510, 1_525]),
            (2, [1_525, 1_540, 1_520, 1_535]),
            (3, [1_535, 1_538, 1_505, 1_512]),
            (4, [1_516, 1_540, 1_515, 1_538]),
            (5, [1_538, 1_557, 1_525, 1_555]),
        ] {
            let bar = h.bar_with(zone_bar(index, ohlc, band));
            assert!(
                plans(&bar).is_empty() && !decided(&bar, Cause::ZoneRejectTakeProfit),
                "{strength} bar {index}: {:?}",
                bar.outputs
            );
        }
        let watching = h.lot(&lot).memory().zone().and_then(|zone| zone.watch);
        assert!(
            watching.is_some(),
            "{strength}: 1,555 is within the approach"
        );
        let reject = h.bar_with(zone_bar(6, [1_555, 1_566, 1_535, 1_545], band));
        assert!(
            plans(&reject).is_empty(),
            "{strength}: {:?}",
            reject.outputs
        );
        assert!(held(&reject).is_empty(), "{strength}: {:?}", reject.outputs);
        assert!(
            raises(&reject).is_empty(),
            "{strength}: {:?}",
            raises(&reject)
        );
        assert_eq!(h.state(&lot).stop(), Some(price(1_400)), "{strength}");
        assert_eq!(h.state(&lot).qty(), shares(100), "{strength}");
        let zone = h.lot(&lot).memory().zone().expect("zone");
        assert_eq!(zone.watch, None, "{strength}: the watch ended");
        assert_eq!(
            zone.last.map(|last| last.lo),
            Some(price(1_560)),
            "{strength}"
        );
        let record = zone_record(&h, &lot);
        assert_eq!(
            record["noted"].as_str(),
            Some("ZONE_REJECT_BEFORE_START"),
            "{record}"
        );
        assert!(record.get("touched").is_none(), "{record}");
        let legs: Vec<_> = h
            .state(&lot)
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.kind() == stock_position::RungKind::Ladder)
            .map(|rung| rung.status())
            .collect();
        assert_eq!(
            legs,
            vec![stock_position::RungStatus::Planned],
            "{strength}"
        );
    }
}

/// FLOW-1018 §1-7(g) (정민님 2026-10-18 #7, changing 10-13 §19 ① 'a strong band's rejection takes
/// the whole profit'): a strong band (5.0 ≥ 4.159) that rejects the price over the lot's average
/// sells nothing — a fall back from the band TP1 stands on is the TP1 line's, and a strong band
/// under TP1 is held through. Bar 1 watches the band (1,555); bar 2 touches it (1,566) and closes
/// at 1,545 — under 1,552.2, over the 1,500 average: the rejection is recorded (`ZONE_REJECT`,
/// strong), nothing planned, held or raised, the lot still whole on its stop.
#[test]
fn a_strong_rejection_over_the_average_is_recorded_and_sells_nothing() {
    let band = resistance(Some(STRONG_ZONE_MILLI));
    let (mut h, lot) = zone_lot(&[]);
    let watch = h.bar_with(zone_bar(1, [1_500, 1_557, 1_500, 1_555], band));
    assert!(plans(&watch).is_empty(), "{:?}", watch.outputs);
    let reject = h.bar_with(zone_bar(2, [1_555, 1_566, 1_540, 1_545], band));
    assert!(plans(&reject).is_empty(), "{:?}", reject.outputs);
    assert!(held(&reject).is_empty(), "{:?}", reject.outputs);
    assert!(raises(&reject).is_empty(), "{:?}", raises(&reject));
    let link = zone_record_link(&reject, "ZONE_REJECT");
    assert_eq!(link_number(&link, "zone_strong"), Some(1));
    assert_eq!(h.state(&lot).phase(), PositionPhase::Open);
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert_eq!(zone.watch, None, "the watch ended");
    assert_eq!(zone.last.map(|last| last.lo), Some(price(1_560)));
}

/// The story run of `session` the M7 tests hand: growth `growth` % · surprise `surprise` % · no
/// filing · no theme · `good` good and `bad` bad headlines.
fn story_run(
    session: NaiveDate,
    (growth, surprise, good, bad): (f64, f64, f64, f64),
) -> stock_features::sources::StoryRun {
    stock_features::sources::StoryRun {
        session,
        columns: BTreeMap::from([
            ("eg_oi_yoy_pct".to_owned(), Ok(growth)),
            ("es_surprise_pct".to_owned(), Ok(surprise)),
            ("cf_count".to_owned(), Ok(0.0)),
            ("tl_themes".to_owned(), Ok(0.0)),
            (
                "ns_tone_rule".to_owned(),
                Ok(stock_strategy::playbook::story::NEWS_TONE_RULE_CODE as f64),
            ),
            ("ns_good_3d".to_owned(), Ok(good)),
            ("ns_bad_3d".to_owned(), Ok(bad)),
        ]),
    }
}

/// FIX-1025 H4(a) (lead 10-25): an undecided lot whose first grade is C is decided day, once
/// (`PM_PROFILE_DECIDED`), and its leg not filled is withdrawn — a C entry enters once without
/// the ladder — planned, so written off (`DISCARDED`); the shares filled stay.
#[test]
fn an_undecided_lot_decided_day_at_c_withdraws_its_ladder_legs() {
    let (mut h, lot) = zone_lot(&[(1_460, 50)]);
    let band = resistance(Some(WEAK_ZONE_MILLI));
    h.bar_with(zone_bar(1, [1_512, 1_530, 1_510, 1_525], band));
    // Every item known, every one at its floor: shrinking earnings, a miss, three bad headlines.
    let friday = NaiveDate::from_ymd_opt(2026, 9, 18).expect("date");
    h.stories.insert(
        INSTRUMENT.to_owned(),
        story_run(friday, (-50.0, -50.0, 0.0, 3.0)),
    );
    h.bar_with(zone_bar(2, [1_525, 1_532, 1_515, 1_520], band));
    let facts = h.lot(&lot).memory().profile_facts();
    let profile = &facts["profile"];
    assert_eq!(profile["profile"], "DAY", "{profile}");
    assert_eq!(profile["grade"], "C", "{profile}");
    assert!(profile.get("legs_due").is_none(), "taken: {profile}");
    let legs: Vec<_> = h
        .state(&lot)
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == stock_position::RungKind::Ladder)
        .map(|rung| rung.status())
        .collect();
    assert_eq!(legs, [stock_position::RungStatus::Discarded]);
    assert_eq!(h.state(&lot).qty(), shares(100), "the shares filled stay");
}

/// G2 strategy audit M7 (lead 10-18): a playbook lot set ungraded (no story run handed:
/// `STORY_NOT_SUPPLIED`) is undecided — managed swing, its ladder leg kept. The first story run
/// that grades the stock B (the grade's own table: growth +10 % · surprise +20 % · no filing · no
/// theme · three good headlines — S = 0.34 / 0.80 = 0.425) decides it day, once
/// (`PM_PROFILE_DECIDED`), and the leg not filled is withdrawn — planned, so written off
/// (`DISCARDED`): this fixture's package pins the V1 ladder, so a B entry waives the ladder as
/// before (FIX-1025 H4(a) keeps the B ladder only on the V2 pin). A later run changes nothing but
/// the grade (no second decision); FIX-1025 H4(c): a later run that grades nothing (no item
/// known) keeps the grade the profile was cut from — no cause written over it.
#[test]
fn an_undecided_lot_decided_day_at_b_withdraws_its_legs_and_keeps_its_grade() {
    use stock_features::sources::StoryRun;
    let (mut h, lot) = zone_lot(&[(1_460, 50)]);
    let band = resistance(Some(WEAK_ZONE_MILLI));
    h.bar_with(zone_bar(1, [1_512, 1_530, 1_510, 1_525], band));
    let facts = h.lot(&lot).memory().profile_facts();
    let profile = &facts["profile"];
    assert_eq!(profile["profile"], "SWING", "{profile}");
    assert_eq!(profile["undecided"], true, "{profile}");
    assert_eq!(profile["grade_cause"], "STORY_NOT_SUPPLIED", "{profile}");
    let legs = |h: &Harness| -> Vec<stock_position::RungStatus> {
        h.state(&lot)
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.kind() == stock_position::RungKind::Ladder)
            .map(|rung| rung.status())
            .collect()
    };
    assert_eq!(legs(&h), [stock_position::RungStatus::Planned]);

    let run = |session: NaiveDate| story_run(session, (10.0, 20.0, 3.0, 0.0));
    // The session before day 0 (Monday 09-21): Friday 09-18.
    let friday = NaiveDate::from_ymd_opt(2026, 9, 18).expect("date");
    h.stories.insert(INSTRUMENT.to_owned(), run(friday));
    let decided = h.bar_with(zone_bar(2, [1_525, 1_532, 1_515, 1_520], band));
    let codes: Vec<String> = decided
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded { code, .. } => Some(code.clone()),
            _ => None,
        })
        .collect();
    assert!(
        codes.iter().any(|code| code == "PM_PROFILE_DECIDED"),
        "{codes:?}"
    );
    let facts = h.lot(&lot).memory().profile_facts();
    let profile = &facts["profile"];
    assert_eq!(profile["profile"], "DAY", "{profile}");
    assert_eq!(profile["grade"], "B", "{profile}");
    assert!(profile.get("undecided").is_none(), "{profile}");
    assert!(profile.get("legs_due").is_none(), "taken: {profile}");
    assert_eq!(legs(&h), [stock_position::RungStatus::Discarded]);
    assert_eq!(h.state(&lot).qty(), shares(100), "the shares filled stay");

    // A newer run (Monday 09-21's, read on day 1) that grades nothing — no item known: no second
    // decision, the grade B stays, no cause written over it.
    h.stories.insert(
        INSTRUMENT.to_owned(),
        StoryRun {
            session: NaiveDate::from_ymd_opt(2026, 9, 21).expect("date"),
            columns: BTreeMap::new(),
        },
    );
    let later = h.bar_with(BarSpec {
        zone: Some(band),
        ..BarSpec::at(1, 0, [1_520, 1_528, 1_512, 1_518])
    });
    assert!(
        later.outputs.iter().all(|output| !matches!(
            output,
            ManageOutput::Recorded { code, .. } if code == "PM_PROFILE_DECIDED"
        )),
        "{:?}",
        later.outputs
    );
    let facts = h.lot(&lot).memory().profile_facts();
    let profile = &facts["profile"];
    assert_eq!(
        profile["story_session"], 20_260_921,
        "the run was read: {profile}"
    );
    assert_eq!(profile["grade"], "B", "{profile}");
    assert!(profile.get("grade_cause").is_none(), "{profile}");
    assert_eq!(profile["profile"], "DAY", "{profile}");
}

impl Harness {
    /// `lot`'s memory as its older document ([`older_sidecar`]) edited by `edit`, the runtime
    /// restored from it — a state this fixture's bars do not reach, planted.
    fn plant_memory(&mut self, lot: &Lot, edit: impl Fn(&mut serde_json::Value)) {
        let snapshot = self.manage.snapshot().expect("snapshot");
        let issued_seq = snapshot.issued_seq;
        let mut lots = snapshot.lots;
        for row in &mut lots {
            if row.position_id == lot.position_id {
                let mut older = older_sidecar(row.sidecar.clone());
                edit(&mut older);
                row.sidecar = older;
            }
        }
        self.manage = ManageRuntime::restore(
            self.packages.iter().copied(),
            ManageSnapshot { issued_seq, lots },
        )
        .expect("the planted document restores");
    }
}

/// G2 safety recheck MED (lead 10-18): a rebuy watch is moved by a capital action once — open →
/// the 2:1 split → closed → the next capital-action tick. The open lot's memory moves the watch
/// (planted: this fixture's lot judges no band — its exit 1,620 → 810, its floor 1,470 → 735),
/// noting the split and counting the support's closes from the ex-date's midnight; the lot sold
/// out on its new stop, the closed lot's carry reads the same split again and moves nothing (no
/// `PM_REBUY_WATCH_REBASED`; a second halving would leave 405).
#[test]
fn a_rebuy_watch_moved_while_its_lot_was_open_is_not_moved_again_once_closed() {
    let (mut h, lot) = parity();
    let px = |raw: i64| serde_json::to_value(price(raw)).expect("price");
    let left = kst(ex_day().pred_opt().expect("date"), "15:00:00");
    h.plant_memory(&lot, |older| {
        older["rebuy"] = serde_json::json!({
            "exit_price": px(1_620),
            "exit_day": 20_260_922,
            "until_day": 20_260_930,
            "support_lo": px(1_480),
            "support_hi": px(1_500),
            "support_source": "SUPPORT_BAND",
            "floor": px(1_470),
            "grade": "A",
            "band_lo": px(1_600),
            "band_hi": px(1_640),
            "armed_at_ns": left,
        });
    });
    let watch = |h: &Harness| h.lot(&lot).memory().profile_facts()["rebuy"].clone();
    let raw = |value: &serde_json::Value| value["raw"].as_i64();
    assert_eq!(raw(&watch(&h)["exit_price"]), Some(1_620), "planted");

    h.corporate(
        kst(ex_day(), "08:00:00"),
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert_eq!(h.state(&lot).qty(), shares(200));
    let moved = watch(&h);
    assert_eq!(raw(&moved["exit_price"]), Some(810), "{moved}");
    assert_eq!(raw(&moved["floor"]), Some(735), "{moved}");
    assert_eq!(
        moved["actions"],
        serde_json::json!([{ "id": CA_IDENTITY, "revision": 0, "num": 2, "den": 1 }]),
        "{moved}"
    );
    assert_eq!(
        moved["basis_from_ns"].as_i64(),
        Some(ex_midnight()),
        "{moved}"
    );

    let open = h.at(2, "09:05:00");
    let (_, plan) = only_plan(&h.mark(INSTRUMENT, open, 695));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 200, None));
    let exit = intent_of(&plan);
    h.submit(&exit, open + NS);
    h.fill(&exit, "fill-out", 200, 695, open + NS);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);

    let next = h.corporate(
        open + MINUTE,
        known(vec![split_action(0, 2, 1)]),
        None,
        applied(),
    );
    assert!(
        next.batch.outputs.iter().all(|output| !matches!(
            output,
            ManageOutput::Recorded { code, .. }
                if code == "PM_REBUY_WATCH_REBASED" || code == "PM_REBUY_WATCH_ENDED"
        )),
        "{:?}",
        next.batch.outputs
    );
    assert_eq!(watch(&h), moved, "the same watch: no second halving");
}

/// A zone lot (100 at 1,500, `H` 1,400) whose band rejection is due (planted as the profile
/// machine leaves it, `band.reject_due`: this fixture's bars confirm none) and whose take-profit
/// sale of the whole lot (x11, bar 2) a person cancelled at 09:50 of day 0 (`cmd-cancel-tp`),
/// the venue acknowledging it: the harness, the lot and the cancel's batch.
fn cancelled_take_profit() -> (Harness, Lot, ManageBatch) {
    let band = resistance(Some(WEAK_ZONE_MILLI));
    let (mut h, lot) = zone_lot(&[]);
    h.bar_with(zone_bar(1, [1_512, 1_530, 1_510, 1_525], band));
    h.plant_memory(&lot, |older| {
        if older["band"].is_null() {
            older["band"] = serde_json::json!({});
        }
        older["band"]["reject_due"] = serde_json::json!(true);
    });
    let sale = h.bar_with(zone_bar(2, [1_525, 1_532, 1_515, 1_520], band));
    let (cause, plan) = only_plan(&sale);
    assert_eq!(cause, Cause::BandRejectTakeProfit, "{:?}", sale.outputs);
    let intent = intent_of(&plan);
    let t = h.at(0, "09:50:00");
    h.submit(&intent, t);
    let (batch, asked) = h.human_cancel("cmd-cancel-tp", &intent, false, t + NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    let facts = [
        h.fact(&intent, OrderEvent::CancelRequested, t + 2 * NS),
        h.fact(
            &intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(100),
            },
            t + 2 * NS,
        ),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).qty(), shares(100));
    (h, lot, batch)
}

/// The `PM_PERSON_CANCELLED_TAKE_PROFIT` records of `batch`.
fn person_holds(batch: &ManageBatch) -> usize {
    batch
        .outputs
        .iter()
        .filter(|output| {
            matches!(
                output,
                ManageOutput::Recorded { code, .. } if code == "PM_PERSON_CANCELLED_TAKE_PROFIT"
            )
        })
        .count()
}

/// Lead decision 10-18 (G2 safety recheck): a person's `ORDER_CANCEL` of the system's take-profit
/// sale ([`cancelled_take_profit`]: a band rejection's whole lot, x11) holds the system's
/// take-profit sales for the rest of the session — recorded once
/// (`PM_PERSON_CANCELLED_TAKE_PROFIT`, kept on the profile as `person_hold`), the sale not asked
/// again on the next bar or mark (x11r) — while the stop sells the whole lot as protection (x3).
/// The next session asks the sale again (x11r).
#[test]
fn a_persons_cancel_of_a_take_profit_holds_those_sales_for_the_session_and_never_the_stop() {
    let band = resistance(Some(WEAK_ZONE_MILLI));
    let (mut h, lot, cancel) = cancelled_take_profit();
    assert_eq!(person_holds(&cancel), 1, "{:?}", cancel.outputs);
    let facts = h.lot(&lot).memory().profile_facts();
    let hold = &facts["profile"]["person_hold"];
    assert_eq!(hold["cause"], "EXIT_BAND_REJECT_TAKE_PROFIT", "{hold}");
    assert_eq!(hold["command_id"], "cmd-cancel-tp", "{hold}");
    assert_eq!(hold["session"].as_i64(), Some(20_260_921), "{hold}");

    let bar = h.bar_with(zone_bar(3, [1_520, 1_528, 1_512, 1_518], band));
    assert!(plans(&bar).is_empty(), "held: {:?}", bar.outputs);
    let (later, breach_at) = (h.at(0, "10:05:00"), h.at(0, "10:10:00"));
    let mark = h.mark(INSTRUMENT, later, 1_515);
    assert!(plans(&mark).is_empty(), "held: {:?}", mark.outputs);
    assert_eq!(person_holds(&bar) + person_holds(&mark), 0, "recorded once");
    let breach = h.mark(INSTRUMENT, breach_at, 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None),
        "the stop stands"
    );

    let (mut h, _, _) = cancelled_take_profit();
    let tomorrow = h.at(1, "09:30:00");
    let next = h.mark(INSTRUMENT, tomorrow, 1_520);
    let (cause, _) = only_plan(&next);
    assert_eq!(
        cause,
        Cause::BandRejectTakeProfit,
        "the next session asks again"
    );
}

/// TRADING-PIPELINE §12-1 breakout (lead 6e A2): bar 2's M15 close 1,585 over the watched band's
/// 1,580 with the session RVOL (2.5 ≥ 1.5) strengthens the scenario (`ZONE_BREAKOUT`, revision 2)
/// — and, since 2026-10-28 (the position-management audit's #2, coordinator C: 000080's second lot
/// had X lifted 15,010 → 15,611 by one M15 close over a 60-won band), moves neither the stop nor
/// X: the stop stays `H` 1,400 and X 1,450 (the band's `X'` 1,552 is its revision's legs' line
/// only), no raise. The add the breakout asks for is a playbook add, held to FLOW-1018 §1-7's
/// pyramid guard: before TP1 (no guard set) it does not go — it stays pending
/// (`PM_ADD_ZONE_BREAKOUT`) until the guard holds.
#[test]
fn a_zone_breakout_lifts_neither_the_stop_nor_x_and_its_add_waits_for_tp1() {
    let (mut h, lot) = zone_lot(&[]);
    open_gates(&mut h, INSTRUMENT);
    h.instrument(INSTRUMENT).book = Some(book(1_584, 1_585));
    let band = resistance(None);
    let watch = h.bar_with(zone_bar(1, [1_500, 1_557, 1_500, 1_555], band));
    assert!(plans(&watch).is_empty(), "{:?}", watch.outputs);
    let breakout = h.bar_with(BarSpec {
        activity: Some(STRONG),
        ..zone_bar(2, [1_555, 1_590, 1_550, 1_585], band)
    });
    assert!(raises(&breakout).is_empty(), "{:?}", raises(&breakout));
    let broke = zone_record_link(&breakout, "ZONE_BREAKOUT");
    for (label, value) in [
        ("zone_rev", 2),
        ("zone_lo", 1_560),
        ("zone_hi", 1_580),
        ("zone_x", 1_450),
        ("zone_h", 1_400),
    ] {
        assert_eq!(link_number(&broke, label), Some(value), "{label}");
    }
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)));
    assert_eq!(
        h.lot(&lot).memory().entry_structure_lo(),
        Some(price(1_450))
    );
    assert!(
        plans(&breakout).is_empty(),
        "no add before TP1: {:?}",
        breakout.outputs
    );
    let zone = h.lot(&lot).memory().zone().expect("zone");
    assert_eq!(zone.rev, 2);
    assert_eq!(zone.watch, None);
    assert_eq!(zone.broken.map(|broken| broken.lo), Some(price(1_560)));
    assert_eq!(zone.pending_add, Some("PM_ADD_ZONE_BREAKOUT"));
}

/// 2026-10-29 (the position-management audit's item 6(b)): at the first fill X is re-anchored to
/// the fill — `min(X, average − 1 D1 ATR at entry)`, recorded `PM_X_REANCHORED_AT_FILL`: a
/// playbook lot (`SWING_PM_V4`, judged on X on the close) filled at 1,500 with X 1,480 and the
/// entry ATR 30 holds X 1,470, its hard stop 1,400 where it was; X 1,450 is an ATR under already
/// and stays, nothing recorded; with the hard stop at 1,465 and the ATR 40 the line 1,460 is at or
/// under the stop — X stays 1,480, recorded. A `SWING_PM_V1` lot (no X model) keeps its 1,480.
#[test]
fn the_first_fill_reanchors_x_an_atr_under_its_average_never_under_the_hard_stop() {
    let x_of = |package: &'static VerifiedPackage, open: Open<'static>| {
        let mut h = Harness::new(package);
        let lot = h.open(package, open);
        let batch = h.fill_entry(&lot);
        let recorded = batch.outputs.iter().any(|output| {
            matches!(output, ManageOutput::Recorded { code, cause: Cause::InvalidationJudgement, .. }
                if code == "PM_X_REANCHORED_AT_FILL")
        });
        let held = h.lot(&lot);
        assert_eq!(
            held.state().initial_stop(),
            Some(price(open.stop)),
            "{}",
            open.tag
        );
        (held.memory().entry_structure_lo(), recorded)
    };
    let x_1480 = Open {
        structure_lo: Some(1_480),
        ..Open::parity("X_REANCHOR")
    };
    assert_eq!(x_of(&PLAYBOOK, x_1480), (Some(price(1_470)), true));
    assert_eq!(
        x_of(
            &PLAYBOOK,
            Open {
                structure_lo: Some(1_450),
                ..Open::parity("X_KEPT")
            }
        ),
        (Some(price(1_450)), false)
    );
    assert_eq!(
        x_of(
            &PLAYBOOK,
            Open {
                structure_lo: Some(1_480),
                stop: 1_465,
                atr: Some(40),
                ..Open::parity("X_OVER_H")
            }
        ),
        (Some(price(1_480)), true)
    );
    assert_eq!(x_of(&CANONICAL, x_1480), (Some(price(1_480)), false));
}

/// 2026-10-29 (the lead's PM-1, the YouTube rulebook): a swing playbook lot — 100 at 1,500, its D1
/// ATR at entry 30, no band and no swing high in the window: TP1 at the cap 1,500 + 3 × 30 = 1,590,
/// drawn on its first bar. A print of 1,592 touches it — the first partial due (`PM_TP1_PART_DUE`),
/// nothing sold on the print; the next bar sells a third (`EXIT_TP1_PART`, 33 shares), once. Once it
/// filled, the rest's stop goes to the average plus the round trip (pm `b2be`, `BREAKEVEN_ARM`),
/// with the room floor's ATR of room under the close 1,595.
#[test]
fn a_tp1_touch_sells_a_third_on_the_next_bar_and_then_the_rest_goes_to_break_even() {
    let (mut h, lot) = zone_lot(&[]);
    open_gates(&mut h, INSTRUMENT);
    h.instrument(INSTRUMENT).book = Some(book(1_589, 1_590));
    let drawn = h.bar_with(BarSpec::at(0, 1, [1_500, 1_520, 1_495, 1_515]));
    assert!(plans(&drawn).is_empty(), "{:?}", drawn.outputs);
    let tp1 = h.lot(&lot).sidecar().expect("sidecar").to_string();
    assert!(tp1.contains("1590"), "TP1 at the cap: {tp1}");
    let touch = h.mark(INSTRUMENT, h.at(0, "09:40:00"), 1_592);
    assert!(
        plans(&touch).is_empty(),
        "nothing sold on the print: {:?}",
        touch.outputs
    );
    assert!(
        touch.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Recorded { code, .. } if code == "PM_TP1_PART_DUE"
        )),
        "{:?}",
        touch.outputs
    );
    let part = h.bar_with(BarSpec::at(0, 2, [1_585, 1_595, 1_580, 1_590]));
    let sold: Vec<_> = plans(&part)
        .into_iter()
        .filter(|(_, cause, _)| *cause == Cause::Tp1Part)
        .collect();
    assert_eq!(sold.len(), 1, "{:?}", part.outputs);
    let (side, qty, _, _) = order_of(&sold[0].2);
    assert_eq!((side, qty), (Side::Sell, 33));
    let intent = intent_of(&sold[0].2);
    let at = h.at(0, "09:45:05");
    h.submit(&intent, at);
    h.fill(&intent, "fill-tp1-part", 33, 1_590, at);
    assert_eq!(h.state(&lot).qty(), shares(67));

    let even = h.bar_with(BarSpec::at(0, 3, [1_590, 1_600, 1_585, 1_595]));
    assert!(
        !plans(&even)
            .iter()
            .any(|(_, cause, _)| *cause == Cause::Tp1Part),
        "once a lot: {:?}",
        even.outputs
    );
    assert_eq!(rung(&even), Some(Rule::BreakevenArm), "{:?}", even.outputs);
    let stop = h.state(&lot).stop().expect("stop").raw();
    assert!(
        (1_500..=1_510).contains(&stop),
        "the average plus the round trip: {stop}"
    );
}

/// 정민님 2026-11-03 (008930: TP1 due, the lot's 37 of the broker's 176): the same swing lot whose
/// entry filled 40 as named fills and 100 by the broker's answer without an average — booked from
/// no fill — takes the broker's holding (100 at 매입금액 150,000), and its TP1 sells a third of
/// those 100 (33), as the lot whose fills booked them all does, never a third of the 40.
#[test]
fn an_adopted_lots_tp1_sells_a_third_of_the_brokers_shares() {
    use stock_host::composition::manage::{BrokerPosition, CostSource};
    let mut h = Harness::new(&PLAYBOOK);
    let open = Open {
        structure_lo: Some(1_450),
        ..Open::parity(BRK_SCOPE)
    };
    let lot = h
        .try_open_planned(&PLAYBOOK, open, None)
        .expect("open_entry");
    let at = h.open_at(0, 2);
    h.submit(&lot.entry, at);
    h.fill(&lot.entry, "fill-entry-40", 40, lot.limit, at);
    assert_eq!(h.state(&lot).qty(), shares(40));
    h.manage.set_broker_positions(BTreeMap::from([(
        lot.position_id.clone(),
        BrokerPosition {
            qty: shares(100),
            cost: Money::new(150_000, 0).expect("cost"),
            observed_at_ns: at,
            shared: None,
        },
    )]));
    let row = h.fact(
        &lot.entry,
        OrderEvent::Unknown {
            reason: "broker daily-order reconciliation: filled".to_owned(),
        },
        at,
    );
    h.exec(&[row]);
    let answer = h.fact(
        &lot.entry,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: Some(OrderId::new(format!("sim:{}", lot.entry)).expect("order id")),
            cumulative_filled: shares(100),
            avg_fill_price: None,
            observed_cancelled: Some(shares(0)),
            counted_fill_ids: None,
        },
        at,
    );
    let adopted = h.exec(&[answer]);
    assert!(
        adopted.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Held {
                reason: HoldReason::LotBrokerAdopted,
                ..
            }
        )),
        "{:?}",
        adopted.outputs
    );
    assert_eq!(h.state(&lot).qty(), shares(100));
    assert_eq!(h.state(&lot).avg_price(), price(1_500));
    assert_eq!(
        h.lot(&lot).memory().cost_source(),
        Some(CostSource::BrokerPositionAvg { observed_at_ns: at })
    );
    h.bars = BarStore::from_capabilities(&capability::builtin())
        .with_capacity(Timeframe::M15, 512)
        .expect("M15 capacity")
        .with_calendar(std::sync::Arc::new(history_calendar()))
        .expect("calendar");
    ladder_days(&mut h, 16, &[]);
    open_gates(&mut h, INSTRUMENT);
    h.instrument(INSTRUMENT).book = Some(book(1_589, 1_590));
    let drawn = h.bar_with(BarSpec::at(0, 1, [1_500, 1_520, 1_495, 1_515]));
    assert!(plans(&drawn).is_empty(), "{:?}", drawn.outputs);
    let touch = h.mark(INSTRUMENT, h.at(0, "09:40:00"), 1_592);
    assert!(plans(&touch).is_empty(), "{:?}", touch.outputs);
    let part = h.bar_with(BarSpec::at(0, 2, [1_585, 1_595, 1_580, 1_590]));
    let sold: Vec<_> = plans(&part)
        .into_iter()
        .filter(|(_, cause, _)| *cause == Cause::Tp1Part)
        .collect();
    assert_eq!(sold.len(), 1, "{:?}", part.outputs);
    let (side, qty, _, _) = order_of(&sold[0].2);
    assert_eq!((side, qty), (Side::Sell, 33));
}

/// One run of the breakout above (`restart`: the runtime restored from its snapshot between the
/// watch and the breakout): the harness, the lot and the two bars' batches.
fn zone_breakout_run(restart: bool) -> (Harness, Lot, ManageBatch, ManageBatch) {
    let (mut h, lot) = zone_lot(&[]);
    open_gates(&mut h, INSTRUMENT);
    h.instrument(INSTRUMENT).book = Some(book(1_584, 1_585));
    let band = resistance(None);
    let watch = h.bar_with(zone_bar(1, [1_500, 1_557, 1_500, 1_555], band));
    if restart {
        h.restart();
    }
    let breakout = h.bar_with(BarSpec {
        activity: Some(STRONG),
        ..zone_bar(2, [1_555, 1_590, 1_550, 1_585], band)
    });
    (h, lot, watch, breakout)
}

/// Each link of `batch` with its causes: `(link_id, parent, after)`.
fn link_ids(batch: &ManageBatch) -> Vec<(String, Option<String>, Option<String>)> {
    batch
        .links
        .iter()
        .map(|link| {
            (
                link.link_id.clone(),
                link.parent.clone(),
                link.after.clone(),
            )
        })
        .collect()
}

/// The one zone record of `batch` under `cause` (`pm:<lot>:<cause>:<at>`).
fn zone_record_link(batch: &ManageBatch, cause: &str) -> TapeLink {
    let found: Vec<&TapeLink> = batch
        .links
        .iter()
        .filter(|link| {
            link.item.kind() == StepKind::EntryPmIntent
                && link.item.id().rsplit(':').nth(1) == Some(cause)
        })
        .collect();
    assert_eq!(found.len(), 1, "{cause}: {:?}", link_ids(batch));
    found[0].clone()
}

/// CODEMAP A5 (lead 6e 2026-10-14): every zone event is a PM record link with no stop, and a
/// breakout is the lot's next scenario revision on the tape — `SCENARIO_REVISION`
/// `zone:<scenario>@2@<at>`, caused by the entry's `CANDIDATE_TRANSITION` (the tape orders a
/// parent's kind first) and following the entry's scenario link — each naming the band's
/// `STRUCTURE.CONFLUENCE` fact, as the raise does; the whole tape assembles. Run again, and run
/// with a restart between the watch and the breakout, the same bars issue the same links.
#[test]
fn a_zone_breakout_is_a_scenario_revision_on_the_tape_and_replays_to_the_same_links() {
    let (h, lot, watch, breakout) = zone_breakout_run(false);
    h.assert_tape();
    let names_the_band = |link: &TapeLink| {
        link.market_fact_ids
            .iter()
            .any(|id| id.as_str().starts_with("fact:kr-confluence:"))
    };

    let watched = zone_record_link(&watch, "ZONE_WATCH");
    for (label, value) in [
        ("zone_event_watch", 1),
        ("zone_rev", 1),
        ("zone_lo", 1_560),
        ("zone_hi", 1_580),
        ("zone_x", 1_450),
        ("zone_h", 1_400),
    ] {
        assert_eq!(link_number(&watched, label), Some(value), "watch {label}");
    }
    assert_eq!(
        link_number(&watched, "stop"),
        None,
        "a record moves no stop"
    );
    assert!(names_the_band(&watched), "{:?}", watched.market_fact_ids);

    let broke = zone_record_link(&breakout, "ZONE_BREAKOUT");
    for (label, value) in [
        ("zone_event_breakout", 1),
        ("zone_rev", 2),
        ("zone_x", 1_450),
        ("zone_h", 1_400),
    ] {
        assert_eq!(link_number(&broke, label), Some(value), "breakout {label}");
    }
    let entry_scenario = h
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::ScenarioRevision)
        .expect("the entry's scenario link")
        .link_id
        .clone();
    let revisions: Vec<&TapeLink> = breakout
        .links
        .iter()
        .filter(|link| link.item.kind() == StepKind::ScenarioRevision)
        .collect();
    assert_eq!(revisions.len(), 1, "{:?}", link_ids(&breakout));
    let revision = revisions[0];
    let id = revision.item.id();
    assert!(id.starts_with("zone:") && id.contains("@2@"), "{id}");
    assert!(
        revision
            .parent
            .as_deref()
            .is_some_and(|parent| parent.starts_with("CANDIDATE_TRANSITION:")),
        "{:?}",
        revision.parent
    );
    assert_eq!(revision.after.as_deref(), Some(entry_scenario.as_str()));
    assert_eq!(
        link_number(revision, "revision_scenario_strengthened"),
        Some(1)
    );
    assert!(names_the_band(revision));
    assert!(raises(&breakout).is_empty(), "the breakout raises nothing");
    assert_eq!(
        h.lot(&lot)
            .memory()
            .zone()
            .and_then(|zone| zone.revision_link),
        Some(revision.link_id.as_str())
    );

    for restart in [false, true] {
        let (again, _, watch_again, breakout_again) = zone_breakout_run(restart);
        again.assert_tape();
        assert_eq!(
            link_ids(&watch_again),
            link_ids(&watch),
            "restart {restart}"
        );
        assert_eq!(
            link_ids(&breakout_again),
            link_ids(&breakout),
            "restart {restart}"
        );
    }
}

// ── a live account's frames while the live outbox is full (§9-5, gate g4l) ──────

/// The live account the §9-5 cases hold the frames of, beside [`ACCOUNT`].
const LIVE: &str = "KR-LIVE-1";

/// What the runner states of the live link while its outbox takes `frames` more this tick
/// (`ManageRuntime::set_live_room`): `accounts` travel it.
fn live_room(accounts: &[&str], frames: u64) -> Option<LiveFrameRoom> {
    Some(LiveFrameRoom {
        accounts: accounts
            .iter()
            .map(|account| (*account).to_owned())
            .collect(),
        frames,
    })
}

/// §9-5 (lead 6e 10-14, gate g4l): a lot of an account whose frames travel the live link while
/// its outbox takes none. Its protective sell on a breach is held `LIVE_OUTBOX_FULL` and sends
/// no frame; the breach's price still arms the protection deadline; the sell goes on the first
/// mark with room.
#[test]
fn a_full_live_outbox_holds_the_protective_sell_until_it_has_room() {
    let (mut h, lot) = parity();
    h.manage.set_live_room(live_room(&[ACCOUNT], 0));
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert!(plans(&breach).is_empty(), "no frame on a full link");
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::LiveOutboxFull
        )]
    );
    assert_eq!(
        h.state(&lot).protection_due_ns(),
        Some(at + NS),
        "the held breach arms the deadline"
    );
    h.manage.set_live_room(None);
    let room = h.mark(INSTRUMENT, at + NS / 2, 1_389);
    assert_eq!(
        sell(&only_plan(&room).1),
        (Purpose::ProtectiveExit, 100, None),
        "the first mark with room"
    );
}

/// §9-5 g4l (audit #3 MED-3): a cancel is a frame. A live account's kill withdraws its resting
/// buy with one; while the live link's outbox takes none (`ManageRuntime::set_live_room`) the
/// cancel waits, still wanted — no frame to refuse the tick with, the lot held `LIVE_OUTBOX_FULL` under
/// `KILL` once, the kill applied all the same — and goes, once, at the first call with room.
#[test]
fn a_full_live_outbox_holds_the_kills_reap_cancel_until_it_has_room() {
    let mut h = Harness::new(&CANONICAL);
    let resting = h.open(&CANONICAL, Open::parity("RESTING"));
    h.submit(&resting.entry, h.at(0, "09:00:02"));
    h.manage.set_live_room(live_room(&[ACCOUNT], 0));
    let killed = h.kill(h.at(0, "10:00:00"));
    assert!(cancels(&killed).is_empty(), "no frame on a full link");
    assert_eq!(
        held(&killed),
        vec![(
            resting.position_id.clone(),
            Cause::Kill,
            HoldReason::LiveOutboxFull
        )]
    );
    assert_eq!(
        h.state(&resting).kill(),
        KillState::Engaged,
        "the kill is applied all the same"
    );
    let full = |batch: &ManageBatch| {
        held(batch)
            .into_iter()
            .any(|(_, _, reason)| reason == HoldReason::LiveOutboxFull)
    };
    let still = h.clock(h.at(0, "10:00:01"));
    assert!(cancels(&still).is_empty(), "still held");
    assert!(!full(&still), "held once: {:?}", still.outputs);
    h.manage.set_live_room(None);
    let room = h.clock(h.at(0, "10:00:02"));
    assert_eq!(
        cancels(&room),
        vec![(resting.entry.clone(), CancelReason::KillRestingBuy)],
        "the first call with room"
    );
    assert!(
        cancels(&h.clock(h.at(0, "10:00:03"))).is_empty(),
        "sent once"
    );
}

/// §9-5 (lead 6e 10-14): the live outbox still full at the protection deadline — the deadline's
/// own sell is held too and escalated, once (a hold with its evidence: the desk's ESCALATION
/// row), never waiting silently; the sell goes on the first clock with room.
#[test]
fn a_protective_sell_the_live_outbox_holds_past_its_deadline_is_escalated() {
    let (mut h, lot) = parity();
    h.manage.set_live_room(live_room(&[ACCOUNT], 0));
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_390);
    assert_eq!(h.state(&lot).protection_due_ns(), Some(at + NS));
    let deadline = h.clock(at + NS + 1);
    assert!(plans(&deadline).is_empty());
    let escalated: Vec<String> = deadline
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                cause: Cause::ProtectionDeadline,
                reason: HoldReason::LiveOutboxFull,
                detail: Some(detail),
                ..
            } => Some(detail.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(escalated.len(), 1, "{:?}", deadline.outputs);
    assert!(
        escalated[0].contains("protection deadline passed")
            && escalated[0].contains("LIVE_OUTBOX_FULL"),
        "{}",
        escalated[0]
    );
    let again = h.clock(at + 2 * NS);
    assert!(plans(&again).is_empty(), "still held");
    assert!(
        !again.outputs.iter().any(|output| matches!(
            output,
            ManageOutput::Held {
                reason: HoldReason::LiveOutboxFull,
                ..
            }
        )),
        "escalated once: {:?}",
        again.outputs
    );
    h.manage.set_live_room(None);
    let room = h.clock(at + 3 * NS);
    let (cause, plan) = only_plan(&room);
    assert_eq!(cause, Cause::ProtectionDeadline);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
}

/// §9-5 (lead 6e 10-14): a full live outbox holds the live account's frames alone. On one mark
/// the Shadow account's lot sells and the live account's lot of the same instrument is held, so
/// the tick the runner commits carries the Shadow sell and no live frame to refuse it with.
///
/// Room 0 is also what the runner states of an open live link whose outbox room reads none
/// (`Runner::rooms`, 8th audit I1-A): no separate rule holds a live account whose execd is down
/// or absent — while its link has room its frames queue in the outbox, and the live execd's
/// preflight judges each one when it is delivered (`drive_live`, at the drive's instant).
#[test]
fn a_full_live_outbox_never_holds_another_accounts_sell() {
    let (mut h, shadow) = parity();
    let live = h.open_in(LIVE, &CANONICAL, Open::parity("LIVE"));
    h.fill_entry(&live);
    h.manage.set_live_room(live_room(&[LIVE], 0));
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let sold: Vec<(String, Purpose)> = plans(&breach)
        .into_iter()
        .map(|(position, _, plan)| (position, sell(&plan).0))
        .collect();
    assert_eq!(
        sold,
        [(shadow.position_id.clone(), Purpose::ProtectiveExit)],
        "the Shadow lot sells on the same mark"
    );
    assert_eq!(
        held(&breach),
        vec![(
            live.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::LiveOutboxFull
        )]
    );
}

/// §9-5 g4l (8th audit I1-A): a protective sell behind a person's resting reduce asks the
/// reduce's cancel first (g17p) — with the sell it makes way for, two frames. A live link with
/// room for one holds the request whole, `LIVE_OUTBOX_FULL`: no cancel, no sell, no half of the
/// pair, the breach still arming the deadline and the room untouched. With room for both, the
/// cancel goes and the sell waits for its answer (`EXIT_WORKING`), the room down by the one
/// frame sent.
#[test]
fn a_live_room_short_of_a_cancel_first_pair_holds_the_protective_sell_whole() {
    let (mut h, lot) = parity();
    let placed_at = h.at(0, "09:30:00");
    let (_, resting) = resting_reduce(&mut h, &lot, placed_at);
    h.manage.set_live_room(live_room(&[ACCOUNT], 1));
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    assert!(plans(&breach).is_empty(), "no sell");
    assert!(
        cancels(&breach).is_empty(),
        "no cancel without the room for the sell it makes way for"
    );
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::LiveOutboxFull
        )]
    );
    assert_eq!(
        h.state(&lot).protection_due_ns(),
        Some(at + NS),
        "the held breach arms the deadline"
    );
    assert_eq!(
        h.manage.live_room().map(|live| live.frames),
        Some(1),
        "nothing taken"
    );

    h.manage.set_live_room(live_room(&[ACCOUNT], 2));
    let room = h.mark(INSTRUMENT, at + NS / 2, 1_389);
    assert!(
        plans(&room).is_empty(),
        "the sell waits for the cancel's answer"
    );
    assert_eq!(
        cancels(&room),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );
    assert_eq!(
        held(&room),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ExitWorking
        )]
    );
    assert_eq!(
        h.manage.live_room().map(|live| live.frames),
        Some(1),
        "the cancel took one frame"
    );
}

/// §9-5 g4l (8th audit I1-A, the runner's tick as management's calls): the live link's room is
/// shared by every call of a tick — what one call sends is gone for the next. With room for one
/// frame (63 of 64 unacknowledged), a live lot's breach on one instrument sells; the other live
/// lot's breach, on another instrument in the next call, is held `LIVE_OUTBOX_FULL` — its breach
/// arming the deadline, the deadline's own sell escalated once — while the Shadow lot of that
/// instrument sells in the same call: the Shadow account's frames are not the live link's, so
/// the tick carries no frame past the live room to be refused with. The held sell goes on the
/// first call with room.
#[test]
fn the_live_room_is_shared_by_a_ticks_calls_and_holds_no_shadow_sell() {
    let mut h = Harness::new(&CANONICAL);
    let first = h.open_in(LIVE, &CANONICAL, Open::parity("LIVE_A"));
    let second = h.open_in(
        LIVE,
        &CANONICAL,
        Open {
            instrument: OTHER,
            ..Open::parity("LIVE_B")
        },
    );
    let shadow = h.open(
        &CANONICAL,
        Open {
            instrument: OTHER,
            ..Open::parity("SHADOW")
        },
    );
    h.fill_entry(&first);
    h.fill_entry(&second);
    h.fill_entry(&shadow);
    h.manage.set_live_room(live_room(&[LIVE], 1));
    let at = h.at(0, "10:00:00");
    let sold = |batch: &ManageBatch| -> Vec<(String, Purpose)> {
        plans(batch)
            .into_iter()
            .map(|(position, _, plan)| (position, sell(&plan).0))
            .collect()
    };

    let one = h.mark(INSTRUMENT, at, 1_390);
    assert_eq!(
        sold(&one),
        [(first.position_id.clone(), Purpose::ProtectiveExit)],
        "the first live breach takes the last frame"
    );
    assert_eq!(
        h.manage.live_room().map(|live| live.frames),
        Some(0),
        "gone for the next call"
    );

    let two = h.mark(OTHER, at, 1_390);
    assert_eq!(
        sold(&two),
        [(shadow.position_id.clone(), Purpose::ProtectiveExit)],
        "the Shadow lot sells in the same call"
    );
    assert_eq!(
        held(&two),
        vec![(
            second.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::LiveOutboxFull
        )]
    );
    assert_eq!(
        h.state(&second).protection_due_ns(),
        Some(at + NS),
        "the held breach arms the deadline"
    );

    let escalations = |batch: &ManageBatch| -> Vec<String> {
        batch
            .outputs
            .iter()
            .filter_map(|output| match output {
                ManageOutput::Held {
                    position_id,
                    cause: Cause::ProtectionDeadline,
                    reason: HoldReason::LiveOutboxFull,
                    detail: Some(detail),
                    ..
                } if *position_id == second.position_id => Some(detail.clone()),
                _ => None,
            })
            .collect()
    };
    let deadline = h.clock(at + NS + 1);
    let escalated = escalations(&deadline);
    assert_eq!(escalated.len(), 1, "{:?}", deadline.outputs);
    assert!(
        escalated[0].contains("protection deadline passed")
            && escalated[0].contains("LIVE_OUTBOX_FULL")
            && escalated[0].contains("takes 0 more frame(s)"),
        "{}",
        escalated[0]
    );
    let again = h.clock(at + 2 * NS);
    assert!(escalations(&again).is_empty(), "escalated once");
    assert!(
        !plans(&again)
            .iter()
            .any(|(position, _, _)| *position == second.position_id),
        "still held"
    );

    h.manage.set_live_room(live_room(&[LIVE], 1));
    let room = h.clock(at + 3 * NS);
    let went: Vec<(Cause, Purpose)> = plans(&room)
        .into_iter()
        .filter(|(position, _, _)| *position == second.position_id)
        .map(|(_, cause, plan)| (cause, sell(&plan).0))
        .collect();
    assert_eq!(
        went,
        [(Cause::ProtectionDeadline, Purpose::ProtectiveExit)],
        "the first call with room"
    );
}

/// §9-5 (8th audit I1-A): a person's add passes no gate table, so management reads the live
/// link's room for it itself — none left, it waits `LIVE_OUTBOX_FULL` (its TTL permitting, as the
/// runner's door holds an order whose link took no frame), nothing sent and the 1R as it was;
/// with room for its frame it goes, and the room is down by one.
#[test]
fn a_persons_add_waits_for_the_live_links_room() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    h.manage.set_live_room(live_room(&[ACCOUNT], 0));
    let (batch, outcome) = h.human_add(&person_add(&lot, 50, 1_560), at + NS);
    assert!(plans(&batch).is_empty(), "nothing sent");
    let HumanAddOutcome::Waits { code, detail } = outcome else {
        panic!("the add waits for the live link's room");
    };
    assert_eq!(code, "LIVE_OUTBOX_FULL");
    assert!(detail.contains("takes 0 more frame(s)"), "{detail}");
    assert_eq!(
        h.state(&lot).initial_risk_1r(),
        won(10_000),
        "nothing raised"
    );

    h.manage.set_live_room(live_room(&[ACCOUNT], 1));
    let (batch, outcome) = h.human_add(&person_add(&lot, 50, 1_560), at + 2 * NS);
    sent_add(outcome);
    assert_eq!(
        order_of(&only_plan(&batch).1),
        (Side::Buy, 50, Some(1_560), Purpose::Add)
    );
    assert_eq!(
        h.manage.live_room().map(|live| live.frames),
        Some(0),
        "the add took its frame"
    );
}

/// §9-1 (lead 6e 10-14): a live account's pyramid is held to its declared caps before it is
/// sized (`pyramid_add`): the per-order cap 46,260 (30 shares at 1,542) takes the structural add
/// of 50 down to 30, recorded on its PM link (`live_cap_shares`, `live_cap_order`); a cap under
/// one share refuses its sizing (g19r, `ADD_REFUSED`) and nothing is sent or withdrawn — the cap's
/// code its evidence's `error` argument (phase B 3), the sentence the log's.
#[test]
fn a_live_accounts_pyramid_is_held_to_its_declared_caps() {
    let caps = |per_order: i64| {
        Some(stock_host::composition::plan::LiveCaps {
            per_order: Money::new(per_order, 0).expect("cap"),
            daily_left: Money::new(10_000_000, 0).expect("room"),
        })
    };
    let (mut h, _) = ladder_lot("LADDER_LIVE_ADD");
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    h.account().live_caps = caps(46_260);
    h.bar(7, 1, [1_538, 1_542, 1_536, 1_540]);
    let add = h.bar(7, 2, [1_540, 1_544, 1_539, 1_542]);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 30, Some(1_542), Purpose::Add));
    let pm = add
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::EntryPmIntent)
        .expect("the add's PM link");
    assert_eq!(link_number(pm, "live_cap_shares"), Some(30));
    assert_eq!(link_number(pm, "live_cap_order"), Some(1));

    let (mut h, lot) = ladder_lot("LADDER_LIVE_NOADD");
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    h.account().live_caps = caps(1_000);
    h.bar(7, 1, [1_538, 1_542, 1_536, 1_540]);
    let refused = h.bar(7, 2, [1_540, 1_544, 1_539, 1_542]);
    assert!(plans(&refused).is_empty(), "{:?}", refused.outputs);
    assert_eq!(
        held(&refused),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::AddRefused
        )]
    );
    assert!(
        details(&refused)
            .iter()
            .any(|(_, detail)| detail.contains("LIVE_ORDER_NOTIONAL_CAP")),
        "{:?}",
        details(&refused)
    );
    let errors: Vec<Option<&str>> = refused
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                reason: HoldReason::AddRefused,
                evidence,
                ..
            } => Some(evidence.error),
            _ => None,
        })
        .collect();
    assert_eq!(
        errors,
        [Some("LIVE_ORDER_NOTIONAL_CAP")],
        "g19r's error, an argument"
    );
}

/// §9-3 (lead 6e 10-14): a person's priced sell — a `REDUCE` at a `LIMIT` — rests as a reduce of
/// its shares at its limit for its time in force: registered a `REDUCE` (the lot `REDUCING`), its
/// plan's purpose the person's protection (lead T2 decision 2026-10-18 — preflight passes it as
/// one), the person's actor on it. A stop breach while it rests cancels it first and holds
/// (`cancel_first`, as a take-profit's) — it never stops the protection.
#[test]
fn a_human_limit_reduce_rests_at_its_price_and_a_breach_cancels_it_first() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let request = ProtectRequest {
        command_id: "cmd-limit".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: Some(price(1_600)),
            tif: TimeInForce::Day,
        }),
    };
    let batch = h.protect(&request, at);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanReduce);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 30, Some(1_600)));
    assert_eq!(plan.tif, TimeInForce::Day);
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(ActionActor::Human)
    );
    assert_eq!(h.state(&lot).phase(), PositionPhase::Reducing);
    let resting = intent_of(&plan);
    h.submit(&resting, at + NS);

    let breach = h.mark(INSTRUMENT, at + MINUTE, 1_385);
    assert!(plans(&breach).is_empty(), "no sell beside the resting one");
    assert_eq!(
        cancels(&breach),
        vec![(resting, CancelReason::ProtectCancelFirst)]
    );
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ExitWorking
        )]
    );
}

// ── a person's ADD and STOP_RAISE (§9-3, U5d / U8) ──────────────────────────────

/// A person's `ADD` of `qty` at `limit` to `lot`, for the day, a `LIMIT` (its reservation the
/// limit), the runner's fresh bid at the limit.
fn person_add(lot: &Lot, qty: i64, limit: i64) -> HumanAddRequest {
    HumanAddRequest {
        command_id: "cmd-add".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(qty),
        limit: price(limit),
        reservation: price(limit),
        tif: TimeInForce::Day,
        confirm_high_value: false,
        legs: Vec::new(),
        mark: price(limit),
        evidence: Vec::new(),
    }
}

impl Harness {
    /// A person's `ADD` at `at` (`ManageRuntime::on_human_add`), its batch absorbed.
    fn human_add(&mut self, request: &HumanAddRequest, at: i64) -> (ManageBatch, HumanAddOutcome) {
        self.refresh(at);
        let session = self.calendar.session_state(at).ok();
        let (batch, outcome) = self
            .manage
            .on_human_add(
                request,
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_human_add");
        self.absorb(&batch);
        (batch, outcome)
    }

    /// A person's `STOP_RAISE` of `lot` to `stop` at `at` (`ManageRuntime::on_human_stop_raise`),
    /// its batch absorbed.
    fn stop_raise(&mut self, lot: &Lot, stop: i64, at: i64) -> (ManageBatch, StopRaiseOutcome) {
        self.refresh(at);
        let session = self.calendar.session_state(at).ok();
        let request = StopRaiseRequest {
            command_id: format!("cmd-stop-{stop}"),
            position_id: lot.position_id.clone(),
            stop: price(stop),
        };
        let (batch, outcome) = self
            .manage
            .on_human_stop_raise(
                &request,
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_human_stop_raise");
        self.absorb(&batch);
        (batch, outcome)
    }

    /// A person's `ORDER_CANCEL` (`modify` false) or `ORDER_MODIFY` of the order `intent` at `at`
    /// (`ManageRuntime::on_human_cancel`), its batch absorbed.
    fn human_cancel(
        &mut self,
        command: &str,
        intent: &str,
        modify: bool,
        at: i64,
    ) -> (ManageBatch, HumanCancelOutcome) {
        self.refresh(at);
        let (batch, outcome) = self
            .manage
            .on_human_cancel(command, intent, modify, &mut self.seq, pit(at))
            .expect("on_human_cancel");
        self.absorb(&batch);
        (batch, outcome)
    }
}

/// A person's resting `REDUCE` of 30 at 1,600 on `lot` at `at` (`cmd-limit`), submitted: the
/// protective request and the sell's intent.
fn resting_reduce(h: &mut Harness, lot: &Lot, at: i64) -> (ProtectRequest, String) {
    let request = ProtectRequest {
        command_id: "cmd-limit".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: Some(price(1_600)),
            tif: TimeInForce::Day,
        }),
    };
    let resting = intent_of(&only_plan(&h.protect(&request, at)).1);
    h.submit(&resting, at + NS);
    (request, resting)
}

/// The code and the detail of a refused add.
fn refused_add(outcome: HumanAddOutcome) -> (String, String) {
    match outcome {
        HumanAddOutcome::Refused { code, detail } => (code, detail),
        HumanAddOutcome::Sent(intent) => panic!("refused, not sent: {intent}"),
        HumanAddOutcome::Waits { code, detail } => panic!("refused, not waiting: {code}: {detail}"),
    }
}

/// The intent a sent add went as.
fn sent_add(outcome: HumanAddOutcome) -> String {
    match outcome {
        HumanAddOutcome::Sent(intent) => intent,
        HumanAddOutcome::Refused { code, detail } => panic!("sent, not refused: {code}: {detail}"),
        HumanAddOutcome::Waits { code, detail } => panic!("sent, not waiting: {code}: {detail}"),
    }
}

/// The "위험 예산 X → Y" a person's add's link records (`risk_budget_from`, `risk_budget_to`).
fn budget_note(batch: &ManageBatch) -> (i128, i128) {
    let link = pm_link(batch).expect("the add is on the tape");
    let value = |label: &str| {
        link.item
            .numeric()
            .iter()
            .find(|n| n.label() == label)
            .map(|n| n.raw())
            .expect(label)
    };
    (value("risk_budget_from"), value("risk_budget_to"))
}

/// Money at the parity lot's scale.
fn won(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

/// §9-3 U5d, owner-decision 9 (lead 6e 10-15): a person's `ADD` is a `PYRAMID` rung of the shares
/// they asked at their limit — a `LIMIT` `BUY` for their time in force, actor `HUMAN`, their amount
/// confirmation on the intent, under `HUMAN_ADD` — and an explicit budget event: 50 more at 1,560
/// on 100 at 1,500 with the stop at 1,400 raises the lot's 1R from 10,000 by 50 × 160 to 18,000,
/// on its link as "위험 예산 10,000 → 18,000". No stop raise is asked first. One add at a time.
#[test]
fn a_persons_add_is_a_pyramid_rung_of_their_shares_and_raises_the_lots_1r() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    let mut request = person_add(&lot, 50, 1_560);
    request.tif = TimeInForce::Opg;
    request.confirm_high_value = true;
    assert_eq!(h.state(&lot).initial_risk_1r(), won(10_000));

    let (batch, outcome) = h.human_add(&request, at + NS);
    let intent = sent_add(outcome);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanAdd);
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_560), Purpose::Add));
    assert_eq!(plan.tif, TimeInForce::Opg);
    let order = &plan.intents[0];
    assert_eq!(order.intent_id().as_str(), intent);
    assert_eq!(
        order.provenance().map(|provenance| provenance.actor),
        Some(ActionActor::Human)
    );
    assert!(order.high_value_confirmed());
    assert_eq!(h.state(&lot).initial_risk_1r(), won(18_000));
    assert_eq!(budget_note(&batch), (10_000, 18_000));
    assert_eq!(h.state(&lot).stop(), Some(price(1_400)), "no stop moved");

    let (batch, again) = h.human_add(&person_add(&lot, 20, 1_560), at + 2 * NS);
    assert!(plans(&batch).is_empty());
    assert_eq!(refused_add(again).0, "ADD_LIVE", "one add at a time");
    assert_eq!(
        h.state(&lot).initial_risk_1r(),
        won(18_000),
        "nothing raised"
    );
}

/// Owner-decision 9 (lead 6e 10-15): a person's adds are held to none of the system's sizing — the
/// second, 100 shares after a 50-share add, is more than half the previous leg, and the fourth is
/// past the system's three — and past the 1R the entry chose: each raises it by its own risk at
/// the stop in force, 10,000 → 18,000 → 38,000 → 63,000 → 78,000, no stop raised first. Their
/// fills move no stop and fit the raised 1R.
#[test]
fn a_persons_adds_are_held_to_no_sizing_and_each_raises_the_1r_by_its_own_risk() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let mut at = h.at(0, "10:00:00");
    // (mark, shares, limit, the 1R after): each add's risk at the stop 1,400.
    for (step, (mark, qty, limit, budget)) in [
        (1_560, 50, 1_560, 18_000),
        (1_600, 100, 1_600, 38_000),
        (1_650, 100, 1_650, 63_000),
        (1_700, 50, 1_700, 78_000),
    ]
    .into_iter()
    .enumerate()
    {
        h.mark(INSTRUMENT, at, mark);
        let (batch, outcome) = h.human_add(&person_add(&lot, qty, limit), at + NS);
        let intent = sent_add(outcome);
        assert_eq!(
            order_of(&only_plan(&batch).1),
            (Side::Buy, qty, Some(limit), Purpose::Add),
            "add {}",
            step + 1
        );
        assert_eq!(
            h.state(&lot).initial_risk_1r(),
            won(budget),
            "add {}",
            step + 1
        );
        h.submit(&intent, at + 2 * NS);
        h.fill(
            &intent,
            &format!("fill-add-{step}"),
            qty,
            limit,
            at + 2 * NS,
        );
        assert_eq!(
            h.state(&lot).stop(),
            Some(price(1_400)),
            "add {}: its fill moved no stop",
            step + 1
        );
        at += 60 * NS;
    }
    assert_eq!(h.state(&lot).qty().raw(), 400);
    assert_eq!(h.state(&lot).initial_risk_1r(), won(78_000));
}

/// Owner-decision 9 (lead 6e 10-15): the 1R follows what a person's add actually bought — 50 at
/// 1,560 with the stop at 1,400 raises it 10,000 → 18,000 at the request, its fill of 20 moves
/// nothing, and its cancel acknowledged gives the 30 unbought shares' risk back: 13,200 = 10,000 +
/// 20 × 160, recorded once as `RISK_BUDGET_SETTLED` `18000->13200`.
#[test]
fn a_persons_add_settles_the_1r_to_what_it_bought() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    let (_, outcome) = h.human_add(&person_add(&lot, 50, 1_560), at + NS);
    let intent = sent_add(outcome);
    assert_eq!(h.state(&lot).initial_risk_1r(), won(18_000));
    h.submit(&intent, at + 2 * NS);
    h.fill(&intent, "fill-add-part", 20, 1_560, at + 3 * NS);
    assert_eq!(
        h.state(&lot).initial_risk_1r(),
        won(18_000),
        "a fill moves no budget"
    );

    let (batch, asked) = h.human_cancel("cmd-add-cancel", &intent, false, at + 4 * NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(intent.clone(), CancelReason::HumanCancel)]
    );
    let t = at + 5 * NS;
    let facts = [
        h.fact(&intent, OrderEvent::CancelRequested, t),
        h.fact(
            &intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(30),
            },
            t,
        ),
    ];
    let settled = h.exec(&facts);
    assert_eq!(h.state(&lot).initial_risk_1r(), won(13_200));
    let recorded: Vec<(Option<String>, Option<String>)> = settled
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Recorded {
                code,
                detail,
                intent_id,
                ..
            } if code == "RISK_BUDGET_SETTLED" => Some((detail.clone(), intent_id.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        recorded,
        [(Some("18000->13200".to_owned()), Some(intent.clone()))],
        "the add it settles, named"
    );
}

/// Owner-decision 9's machine half (lead 6e 10-15): the structural add that follows a person's
/// settled add is the system's own, on the lot that add left. On [`pyramid_lot`]'s 1.4.0
/// geometry a person's add of 50 at 1,480 — under the 1,500 average, over the 1,400 stop — raises
/// the 1R to 10,000 + 50 × 80 = 14,000; 20 fill and the rest is cancelled, so it settles at
/// 10,000 + 20 × 80 = 11,600, the lot 120 at ⌈(150,000 + 20 × 1,480) / 120⌉ = ⌈1,496.7⌉ = 1,497.
/// The higher low's raise (1,502) puts the stop at or above that average and the next close over
/// the swing high asks the add:
///
/// * its size is the system's ×0.5 of its own previous leg, else the base — a person's add sizes
///   nothing of the system's (`PyramidBook::last_add_qty` skips rungs carrying `human_risk`, de
///   63912c25f): ⌊0.5 × base 100⌋ = 50;
/// * its stop requirement reads the settled 1R: ⌈(179,600 + 50 × 1,542 − 11,600) / 170⌉ =
///   ⌈1,441.8⌉ = 1,442 — under the raised 1,502, which binds (`projected_stop_full_fill`), as it
///   would under the unsettled 14,000 (⌈1,427.6⌉ = 1,428): after a raise to the average the 1R
///   term is slack.
#[test]
fn a_persons_settled_add_sizes_the_structural_add_that_follows() {
    let (mut h, lot) = ladder_lot("LADDER_SETTLED");
    open_gates(&mut h, INSTRUMENT);
    add_geometry(&mut h);
    let at = h.at(7, "09:10:00");
    h.mark(INSTRUMENT, at, 1_480);
    let (_, outcome) = h.human_add(&person_add(&lot, 50, 1_480), at + NS);
    let intent = sent_add(outcome);
    assert_eq!(h.state(&lot).initial_risk_1r(), won(14_000));
    h.submit(&intent, at + 2 * NS);
    h.fill(&intent, "fill-add-part", 20, 1_480, at + 3 * NS);
    let (_, asked) = h.human_cancel("cmd-add-cancel", &intent, false, at + 4 * NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    let t = at + 5 * NS;
    let facts = [
        h.fact(&intent, OrderEvent::CancelRequested, t),
        h.fact(
            &intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(30),
            },
            t,
        ),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).initial_risk_1r(), won(11_600));
    assert_eq!(h.state(&lot).qty(), shares(120));
    assert_eq!(h.state(&lot).avg_price(), price(1_497));
    assert_eq!(
        h.state(&lot).stop(),
        Some(price(1_400)),
        "its fill moved no stop"
    );

    let raise = h.bar(7, 1, RAISE_BAR);
    assert_eq!(rung(&raise), Some(Rule::StructureBreakeven));
    assert_eq!(h.state(&lot).stop(), Some(price(1_502)));
    let add = h.bar(7, 2, ADD_BAR);
    let (cause, plan) = only_plan(&add);
    assert_eq!(cause, Cause::Rule(Rule::Pyramid));
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_542), Purpose::Add));
    let pm = pm_link(&add).expect("the add is on the tape");
    assert_eq!(link_number(pm, "projected_stop_full_fill"), Some(1_502));
    assert_eq!(
        h.state(&lot).initial_risk_1r(),
        won(11_600),
        "the machine's add moves no budget"
    );
}

/// `AGENTS.md` §2's line (정민님 10-15, audit #5 MED-2 as the owner corrected it): below the average
/// is the person's to choose — 50 at 1,450 on 100 at 1,500 goes, the 1R raised by 50 × 50 to
/// 12,500 — and at or under the stop never: 50 at the stop 1,400, the bid above it, is refused
/// `BELOW_INVALIDATION`, nothing sent, the 1R as it was.
#[test]
fn a_persons_add_below_the_average_inside_the_invalidation_goes_and_at_the_stop_is_refused() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_450);
    let (batch, outcome) = h.human_add(&person_add(&lot, 50, 1_450), at + NS);
    sent_add(outcome);
    assert_eq!(
        order_of(&only_plan(&batch).1),
        (Side::Buy, 50, Some(1_450), Purpose::Add)
    );
    assert_eq!(h.state(&lot).initial_risk_1r(), won(12_500));
    assert_eq!(budget_note(&batch), (10_000, 12_500));

    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let mut at_stop = person_add(&lot, 50, 1_400);
    at_stop.mark = price(1_410);
    let (batch, refused) = h.human_add(&at_stop, at + NS);
    assert!(plans(&batch).is_empty(), "nothing sent");
    let (code, detail) = refused_add(refused);
    assert_eq!(code, "BELOW_INVALIDATION");
    assert!(detail.contains("1400"), "{detail}");
    assert_eq!(h.state(&lot).initial_risk_1r(), won(10_000));
}

/// §9-3 U5d: a person's `ADD` is refused by the lot's own lines, the lot untouched — never cut down
/// to fit, never cancelling an order for room: a live account's per-order cap the shares do not
/// fit whole, the lot's own entry still working (`PLAN_LIVE` — the person cancels it, an add never
/// does), a lot management does not hold.
#[test]
fn a_persons_add_is_refused_by_the_lots_own_lines_never_cut_or_cancelling() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    // 46,800 per order leaves 30 of the 50 asked at 1,560.
    h.mark(INSTRUMENT, at, 1_560);
    h.account().live_caps = Some(LiveCaps {
        per_order: Money::new(46_800, 0).expect("cap"),
        daily_left: Money::new(10_000_000, 0).expect("room"),
    });
    let (batch, capped) = h.human_add(&person_add(&lot, 50, 1_560), at + NS);
    assert!(plans(&batch).is_empty(), "never cut down to 30");
    assert_eq!(refused_add(capped).0, "LIVE_ORDER_NOTIONAL_CAP");
    h.account().live_caps = None;

    let mut stranger = person_add(&lot, 10, 1_560);
    stranger.position_id = format!("{ACCOUNT}:lot:nobody");
    assert_eq!(
        refused_add(h.human_add(&stranger, at + 2 * NS).1).0,
        "LOT_UNKNOWN"
    );

    // The lot's own entry still working.
    let mut h = Harness::new(&CANONICAL);
    let resting = h.open(&CANONICAL, Open::parity("RESTING"));
    let at = h.at(0, "09:00:02");
    h.submit(&resting.entry, at);
    let (batch, unfilled) = h.human_add(&person_add(&resting, 10, 1_500), at + NS);
    assert!(cancels(&batch).is_empty(), "the person's entry stands");
    assert_eq!(refused_add(unfilled).0, "PLAN_LIVE");
}

/// Audit #4 MED-1 (lead 6e 10-15): a person's `ADD` feeds the runner's fresh bid to the lot first,
/// never judging on a mark an earlier bar left. The bid 1,480 under the 1,500 average and above
/// the 1,400 stop: the add goes (below the average is theirs to choose, owner 10-15) and the bid
/// is the lot's mark. A bid at or below a stop raised above the average has the lot's protection
/// due: `PROTECTION_DUE` — no add into an armed breach, whatever bid comes after.
#[test]
fn a_persons_add_feeds_the_fresh_bid_and_never_adds_into_an_armed_breach() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    let mut request = person_add(&lot, 50, 1_560);
    request.mark = price(1_480);
    let (batch, outcome) = h.human_add(&request, at + NS);
    let intent = sent_add(outcome);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanAdd);
    assert_eq!(order_of(&plan), (Side::Buy, 50, Some(1_560), Purpose::Add));
    assert_eq!(plan.intents[0].intent_id().as_str(), intent);
    assert_eq!(
        h.state(&lot).mark(),
        Some(price(1_480)),
        "the bid is the lot's mark"
    );

    // The stop raised above the average to 1,550 and the bid at 1,540: the stop is breached and
    // the lot's protection due — refused, nothing sent.
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    h.stop_raise(&lot, 1_550, at + NS);
    let mut request = person_add(&lot, 50, 1_560);
    request.mark = price(1_540);
    let (batch, breached) = h.human_add(&request, at + 2 * NS);
    assert!(plans(&batch).is_empty(), "nothing sent");
    assert_eq!(refused_add(breached).0, "PROTECTION_DUE");
    // The protection still due, a bid back above the stop is refused before it is fed.
    request.mark = price(1_560);
    let (batch, still) = h.human_add(&request, at + 3 * NS);
    assert!(plans(&batch).is_empty(), "nothing sent");
    assert_eq!(refused_add(still).0, "PROTECTION_DUE");
    assert_eq!(h.state(&lot).mark(), Some(price(1_540)), "not fed");
}

/// §9-3 U8 (lead 6e 10-15): a person's `STOP_RAISE` moves the lot's stop up to theirs, recorded
/// under `HUMAN_STOP_RAISE` — raise-only: one not above the stop in force is refused
/// `STOP_NOT_ABOVE`, the stop unmoved; a lot management does not hold, `LOT_UNKNOWN`.
#[test]
fn a_persons_stop_raise_only_raises() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (batch, raised) = h.stop_raise(&lot, 1_450, at);
    assert_eq!(
        raised,
        StopRaiseOutcome::Raised {
            from: Some(price(1_400))
        }
    );
    assert_eq!(h.state(&lot).stop(), Some(price(1_450)));
    assert!(plans(&batch).is_empty(), "a raise sends no order");
    for stop in [1_450, 1_420] {
        let (_, refused) = h.stop_raise(&lot, stop, at + NS);
        assert!(
            matches!(&refused, StopRaiseOutcome::Refused { code, .. } if code == "STOP_NOT_ABOVE"),
            "{stop}: {refused:?}"
        );
    }
    assert_eq!(h.state(&lot).stop(), Some(price(1_450)), "unmoved");
    let stranger = Lot {
        position_id: format!("{ACCOUNT}:lot:nobody"),
        ..lot.clone()
    };
    let (_, unknown) = h.stop_raise(&stranger, 1_500, at + 2 * NS);
    assert!(
        matches!(&unknown, StopRaiseOutcome::Refused { code, .. } if code == "LOT_UNKNOWN"),
        "{unknown:?}"
    );
}

/// 2026-10-28 (정민님 21:5x "익절 전에 판단 한 번 하는 거 아닌가?", item 6; the coordinator's F): the
/// stop raised to 1,480 over the lot's hard stop 1,400 and a bar under it (low 1,470, close 1,475):
/// with an entry of the instrument armed or triggered whose `X` 1,450 is under the price
/// (`InstrumentGates::entry_live_x`) the protective exit waits — held `PM_EXIT_HELD_ENTRY_LIVE`,
/// nothing sold — one M15 bar a session: the next bar, still over the hard stop (close 1,468),
/// sells. A bar under the hard stop (close 1,395) is never held; a live signal whose `X` 1,480 is
/// not under the price holds nothing, and neither does no signal.
#[test]
fn a_raised_stop_waits_one_m15_bar_on_a_live_entry_under_its_x_and_the_hard_stop_never_does() {
    let dip = [1_490, 1_495, 1_470, 1_475];
    let raised = |x: Option<i64>| {
        let (mut h, lot) = parity();
        h.stop_raise(&lot, 1_480, h.at(0, "09:10:00"));
        h.instrument(INSTRUMENT).entry_live_x = x.map(price);
        h
    };
    let mut h = raised(Some(1_450));
    let batch = h.bar(0, 2, dip);
    assert!(plans(&batch).is_empty(), "{:?}", batch.outputs);
    assert!(
        held(&batch).iter().any(|(_, cause, reason)| {
            *cause == Cause::Rule(Rule::ProtectiveStop) && *reason == HoldReason::EntryLive
        }),
        "{:?}",
        batch.outputs
    );
    assert_eq!(HoldReason::EntryLive.code(), "PM_EXIT_HELD_ENTRY_LIVE");
    let spent = h.bar(0, 3, [1_475, 1_478, 1_465, 1_468]);
    assert_eq!(only_plan(&spent).0, Cause::Rule(Rule::ProtectiveStop));

    let mut h = raised(Some(1_450));
    let batch = h.bar(0, 2, BREACH_BAR);
    assert_eq!(only_plan(&batch).0, Cause::Rule(Rule::ProtectiveStop));

    for x in [Some(1_480), None] {
        let mut h = raised(x);
        let batch = h.bar(0, 2, dip);
        assert_eq!(
            only_plan(&batch).0,
            Cause::Rule(Rule::ProtectiveStop),
            "{x:?}"
        );
    }
}

/// §9-3 U8 (lead 6e 10-15): a person's `ORDER_CANCEL` of their resting `REDUCE` is wanted under
/// `HUMAN_CANCEL` and marked as their command's, sent at the end of the call. The same command
/// asks nothing twice; another person's command is `Busy`. The venue refusing it, it is asked
/// again as a machine's would be. Once acknowledged, the protective command that sold it stays
/// answered: presented again inside its TTL it sends nothing — what the person withdrew is not
/// sold again. An ended order is `Ended`, nothing asked; an order no lot sent is `Unknown`.
#[test]
fn a_persons_cancel_of_their_resting_sell_is_asked_once_and_never_sold_again_by_its_command() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (request, resting) = resting_reduce(&mut h, &lot, at);

    let (batch, asked) = h.human_cancel("cmd-cancel", &resting, false, at + 2 * NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(resting.clone(), CancelReason::HumanCancel)]
    );
    let view = h.manage.order_cancel(&resting).expect("the order's record");
    assert_eq!(
        view.mark,
        Some(HumanCancelMark {
            command_id: "cmd-cancel".to_owned(),
            modify: false,
            refused: false,
            system: None,
        })
    );
    assert_eq!(view.wanted, Some(CancelReason::HumanCancel));
    assert!(view.sent);

    let (batch, again) = h.human_cancel("cmd-cancel", &resting, false, at + 3 * NS);
    assert_eq!(again, HumanCancelOutcome::Asked);
    assert!(cancels(&batch).is_empty(), "nothing asked twice");
    let (batch, busy) = h.human_cancel("cmd-other", &resting, true, at + 3 * NS);
    assert_eq!(
        busy,
        HumanCancelOutcome::Busy {
            by: "cmd-cancel".to_owned()
        }
    );
    assert!(cancels(&batch).is_empty());

    // The venue refuses it: asked again, as the order's next attempt.
    let t = at + 4 * NS;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(&resting, OrderEvent::CancelRejected, t),
    ];
    assert_eq!(
        cancels(&h.exec(&facts)),
        vec![(resting.clone(), CancelReason::HumanCancel)]
    );

    // Acknowledged: the lot keeps its shares, and the command that sold them stays answered.
    let t = at + 5 * NS;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(
            &resting,
            OrderEvent::CancelAck {
                cancelled_qty: shares(30),
            },
            t,
        ),
    ];
    h.exec(&facts);
    assert_eq!(h.state(&lot).qty().raw(), 100);
    let presented = h.protect(&request, at + 6 * NS);
    assert!(
        plans(&presented).is_empty(),
        "the person's withdrawn sell is not sold again by its command"
    );

    let (batch, ended) = h.human_cancel("cmd-late", &resting, false, at + 7 * NS);
    assert_eq!(
        ended,
        HumanCancelOutcome::Ended {
            state: OrderState::Cancelled
        }
    );
    assert!(cancels(&batch).is_empty());
    assert_eq!(
        h.human_cancel("cmd-none", "sell:nobody", false, at + 8 * NS)
            .1,
        HumanCancelOutcome::Unknown
    );
}

/// §9-3 U8 (lead 6e 10-15): a person's `ORDER_MODIFY` wants its order's cancel under
/// `HUMAN_MODIFY`. The venue refusing it, the order stands: the cancel is no longer wanted and is
/// not asked again, and the mark says it was refused — a later `ORDER_CANCEL` by another command
/// is taken. An order the system's own cancel already withdraws (a breach cancels a resting
/// take-profit first) refuses a correction: `Withdrawing`, with the system's reason, nothing
/// asked — a correction never puts back what the system pulled.
#[test]
fn a_persons_correction_refused_by_the_venue_is_not_asked_again_nor_taken_over_a_systems_cancel() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);

    let (batch, asked) = h.human_cancel("cmd-modify", &resting, true, at + 2 * NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(resting.clone(), CancelReason::HumanModify)]
    );
    let t = at + 3 * NS;
    let facts = [
        h.fact(&resting, OrderEvent::CancelRequested, t),
        h.fact(&resting, OrderEvent::CancelRejected, t),
    ];
    assert!(
        cancels(&h.exec(&facts)).is_empty(),
        "a correction's refused cancel is not asked again"
    );
    let view = h.manage.order_cancel(&resting).expect("the order's record");
    assert_eq!(view.wanted, None);
    assert!(!view.sent);
    assert!(view.mark.as_ref().is_some_and(|mark| mark.refused));
    assert!(
        cancels(&h.clock(at + 4 * NS)).is_empty(),
        "nor on a later call"
    );

    let (batch, cancel) = h.human_cancel("cmd-cancel", &resting, false, at + 5 * NS);
    assert_eq!(cancel, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(resting.clone(), CancelReason::HumanCancel)]
    );

    // The system's own cancel first: a breach cancels the resting sell before the protection.
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);
    let breach = h.mark(INSTRUMENT, at + MINUTE, 1_385);
    assert_eq!(
        cancels(&breach),
        vec![(resting.clone(), CancelReason::ProtectCancelFirst)]
    );
    let (batch, withdrawing) = h.human_cancel("cmd-modify", &resting, true, at + MINUTE + NS);
    assert_eq!(
        withdrawing,
        HumanCancelOutcome::Withdrawing {
            reason: "PROTECT_CANCEL_FIRST".to_owned()
        }
    );
    assert!(cancels(&batch).is_empty(), "nothing asked");
    assert_eq!(
        h.manage.order_cancel(&resting).and_then(|view| view.mark),
        None,
        "no mark"
    );
}

/// Audit #5 MED-1 (lead 6e 10-15): the system's reason to withdraw an order that comes after a
/// person's correction asked its cancel — a breach cancelling the resting sell first here — is
/// kept on the person's mark beside the first reason, so the runner's correction does not replace
/// what the system withdraws (`correct_order`: `<REASON>: the system withdraws the order`); the
/// attempt in flight is not doubled. The lot then leaving, an entry's remainder is not bought
/// beside it (`lot_leaving`).
#[test]
fn a_systems_withdrawal_after_a_persons_correction_is_kept_on_their_mark() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let (_, resting) = resting_reduce(&mut h, &lot, at);
    assert_eq!(h.manage.lot_leaving(&lot.position_id), None);
    let (batch, asked) = h.human_cancel("cmd-modify", &resting, true, at + 2 * NS);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(resting.clone(), CancelReason::HumanModify)]
    );

    let breach = h.mark(INSTRUMENT, at + MINUTE, 1_385);
    assert!(
        cancels(&breach).is_empty(),
        "the attempt in flight is not doubled"
    );
    let view = h.manage.order_cancel(&resting).expect("the order's record");
    assert_eq!(
        view.wanted,
        Some(CancelReason::HumanModify),
        "the first reason"
    );
    assert_eq!(
        view.mark.and_then(|mark| mark.system),
        Some(CancelReason::ProtectCancelFirst),
        "the system's reason, kept on the person's mark"
    );
    assert_eq!(
        h.manage.lot_leaving(&lot.position_id),
        Some("PROTECTION_DUE"),
        "the breach armed the protection"
    );
}

/// Audit #5 LOW-4 (lead 6e 10-15): a protective sell asks a person's timed market sell (KR `OPG`,
/// no limit) to cancel first, as it asks a priced one — never skipping it to wait behind it; and
/// a person's sell the system's cancel-first withdrew keeps its command answered: presented again,
/// the open handoff sends nothing.
#[test]
fn a_breach_cancels_a_persons_timed_sell_first_and_its_command_stays_answered() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let request = ProtectRequest {
        command_id: "cmd-opg".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: None,
            tif: TimeInForce::Opg,
        }),
    };
    let batch = h.protect(&request, at);
    let (cause, plan) = only_plan(&batch);
    // 30 of the lot's 100: a person's command for part of the lot reduces it (`protect_cause`,
    // exit x9p).
    assert_eq!(cause, Cause::HumanReduce);
    assert_eq!(plan.tif, TimeInForce::Opg);
    let timed = intent_of(&plan);
    h.submit(&timed, at + NS);

    let breach_at = at + 2 * NS;
    let breach = h.mark(INSTRUMENT, breach_at, 1_385);
    assert!(plans(&breach).is_empty(), "no sell beside the resting one");
    assert_eq!(
        cancels(&breach),
        vec![(timed.clone(), CancelReason::ProtectCancelFirst)]
    );

    let t = breach_at + NS / 10;
    let facts = [
        h.fact(&timed, OrderEvent::CancelRequested, t),
        h.fact(
            &timed,
            OrderEvent::CancelAck {
                cancelled_qty: shares(30),
            },
            t,
        ),
    ];
    h.exec(&facts);
    assert_eq!(
        h.manage.protect_answer(&lot.position_id, "cmd-opg"),
        Some(timed.as_str()),
        "the command stays answered by the sell the system withdrew"
    );
    let again = h.protect(&request, breach_at + NS / 5);
    assert!(
        plans(&again)
            .iter()
            .all(|(_, cause, _)| *cause != Cause::HumanReduce),
        "the open handoff sends nothing again: {:?}",
        plans(&again)
    );
}

/// Lead 6e 10-15 (the memory unit's containment): a lot whose memory the judgment layer's shape
/// cannot carry — here the retired TP lattice's `TP1_LOCKED` stage, restored from an older
/// document — never refuses a call or a snapshot. On one breach of the instrument the other lot's
/// protective sell goes; the carried-wrong lot, held behind it, is written in the older document
/// (no `judge`, its stage as it was) and escalated `SIDECAR_UNREPRESENTABLE` once — not again on
/// the next call.
#[test]
fn a_lot_the_judgment_shape_cannot_carry_is_written_older_and_escalated_once() {
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("LOTA"));
    let b = h.open(&CANONICAL, Open::parity("LOTB"));
    h.fill_entry(&a);
    h.fill_entry(&b);
    let snapshot = h.manage.snapshot().expect("snapshot");
    let lots = snapshot
        .lots
        .into_iter()
        .map(|mut row| {
            if row.position_id == b.position_id {
                let judge: stock_judge::migrate::JudgeMemory =
                    serde_json::from_value(row.sidecar["judge"].clone()).expect("the judge part");
                let mut rest = row.sidecar.clone();
                let map = rest.as_object_mut().expect("an object");
                map.remove("judge");
                map.remove("legacy");
                let mut older =
                    stock_judge::migrate::to_manage_memory(&judge, &rest).expect("the older");
                older["stage"] = serde_json::json!("TP1_LOCKED");
                row.sidecar = older;
            }
            row
        })
        .collect();
    h.manage = ManageRuntime::restore(
        h.packages.iter().copied(),
        ManageSnapshot {
            issued_seq: snapshot.issued_seq,
            lots,
        },
    )
    .expect("an older document restores");
    assert_eq!(h.lot(&b).memory().stage(), LadderStage::Tp1Locked);

    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let all = plans(&breach);
    assert_eq!(all.len(), 1, "one sell per instrument at a time");
    assert_eq!(all[0].0, a.position_id, "the other lot's protection goes");
    let escalated: Vec<String> = breach
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Held {
                position_id,
                reason: HoldReason::SidecarUnrepresentable,
                ..
            } => Some(position_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        escalated,
        std::slice::from_ref(&b.position_id),
        "once, the carried-wrong lot"
    );

    let snapshot = h.manage.snapshot().expect("a snapshot never refuses");
    let row = |id: &str| {
        snapshot
            .lots
            .iter()
            .find(|row| row.position_id == id)
            .expect("the lot's row")
            .sidecar
            .clone()
    };
    let older = row(&b.position_id);
    assert!(older.get("judge").is_none(), "the older document: {older}");
    assert_eq!(older["stage"], "TP1_LOCKED");
    assert!(
        row(&a.position_id).get("judge").is_some(),
        "the other lot's shape"
    );

    let again = h.mark(INSTRUMENT, at + NS, 1_385);
    assert!(
        again.outputs.iter().all(|output| !matches!(
            output,
            ManageOutput::Held {
                reason: HoldReason::SidecarUnrepresentable,
                ..
            }
        )),
        "escalated once an episode"
    );
}

/// The person's take-profit plans of `batch` (`HUMAN_TP`).
fn take_profits(batch: &ManageBatch) -> Vec<ExecutionPlan> {
    plans(batch)
        .into_iter()
        .filter(|(_, cause, _)| *cause == Cause::HumanTp)
        .map(|(_, _, plan)| plan)
        .collect()
}

/// The instrument's top of book the next call reads: `bid` / `ask`, usable.
fn quote_at(h: &mut Harness, bid: i64, ask: i64) {
    let instrument = h.instrument(INSTRUMENT);
    instrument.quote = QuoteState::Usable;
    instrument.book = Some(book(bid, ask));
}

/// §9-3 (audit #5 HIGH-2, lead 6e 10-15): a person's take-profit line is watched, never an order
/// resting at the broker the whole session. While the bid is under its rest band (T2.5: the lot's
/// entry ATR 30 → `line − TP_ARM` = 1,700 − 7 = 1,693) nothing is sent; on the clock call whose
/// bid reaches the band, one `LIMIT` `DAY` `REDUCE` of the lot's whole quantity at the line goes
/// through the gate, actor `HUMAN`, under `HUMAN_TP` — not while the lot's entry still works, and
/// once while it works. The bid back under the band withdraws it (`HUMAN_TP_UNTOUCHED`);
/// acknowledged, the line is watched again and the next touch sends it again. Refused for what clears by itself (the
/// venue's throttle) it goes on the next touch; refused for what would refuse it again (the day's
/// band at preflight) it is not sent again that session — and the lot's protection is never
/// backed off for it.
#[test]
fn a_persons_take_profit_line_is_watched_and_its_order_rests_only_while_the_bid_touches_it() {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_700);
    let lot = h.open(&CANONICAL, Open::parity("TP"));
    assert_eq!(h.lot(&lot).memory().human_tp(), Some(price(1_700)));
    let at = h.at(0, "10:00:00");
    h.submit(&lot.entry, at);
    quote_at(&mut h, 1_700, 1_701);
    assert!(
        take_profits(&h.clock(at + NS)).is_empty(),
        "no sell beside the working entry"
    );

    h.fill(&lot.entry, "fill-tp-entry", 100, 1_500, at + 2 * NS);
    quote_at(&mut h, 1_690, 1_691);
    let under = h.clock(at + 3 * NS);
    assert!(
        take_profits(&under).is_empty() && cancels(&under).is_empty(),
        "the bid under the line: watched, nothing sent"
    );

    quote_at(&mut h, 1_700, 1_701);
    let placed = take_profits(&h.clock(at + 4 * NS));
    assert_eq!(placed.len(), 1, "{placed:?}");
    let plan = &placed[0];
    assert_eq!(sell(plan), (Purpose::Reduce, 100, Some(1_700)));
    assert_eq!(plan.tif, TimeInForce::Day);
    assert_eq!(
        plan.intents[0]
            .provenance()
            .map(|provenance| provenance.actor),
        Some(ActionActor::Human)
    );
    let touch = intent_of(plan);
    assert!(is_take_profit_intent(&touch), "{touch}");
    h.submit(&touch, at + 5 * NS);
    let still = h.clock(at + 6 * NS);
    assert!(
        take_profits(&still).is_empty() && cancels(&still).is_empty(),
        "one at a time, resting while the bid touches the line"
    );

    // The bid leaves the line: the touch order is withdrawn and the line watched again.
    quote_at(&mut h, 1_690, 1_691);
    let left = h.clock(at + 7 * NS);
    assert_eq!(
        cancels(&left),
        vec![(touch.clone(), CancelReason::HumanTpUntouched)]
    );
    take_profit_cancelled(&mut h, &touch, at + 8 * NS);
    assert!(take_profits(&h.clock(at + 9 * NS)).is_empty());
    quote_at(&mut h, 1_710, 1_711);
    let again = take_profits(&h.clock(at + 10 * NS));
    assert_eq!(again.len(), 1, "touched again: {again:?}");
    assert_eq!(sell(&again[0]), (Purpose::Reduce, 100, Some(1_700)));

    // Throttled by the venue: it clears by itself, so the next touch sends it again.
    let throttled = intent_of(&again[0]);
    h.submit(&throttled, at + 11 * NS);
    let facts = [h.fact(
        &throttled,
        OrderEvent::Rejected {
            reason: r#"{"venue":"TOSS","class":"RATE_LIMIT","refusal":"RATE_LIMIT","code":"HTTP429","msg":"too many"}"#
                .to_owned(),
        },
        at + 12 * NS,
    )];
    h.exec(&facts);
    let retried = take_profits(&h.clock(at + 13 * NS));
    assert_eq!(retried.len(), 1, "a throttle locks nothing: {retried:?}");

    // Denied at preflight outside the day's band: not again this session, and no backoff for the
    // lot's protection.
    let refused = intent_of(&retried[0]);
    let facts = [h.fact(
        &refused,
        OrderEvent::PreflightDenied {
            reason: r#"{"reason":"PRICE_OUTSIDE_DAILY_LIMIT"}"#.to_owned(),
        },
        at + 14 * NS,
    )];
    h.exec(&facts);
    assert!(
        take_profits(&h.clock(at + 15 * NS)).is_empty(),
        "refused for its band: not again this session"
    );
    let breach = h.mark(INSTRUMENT, at + 16 * NS, 1_390);
    assert_eq!(
        sell(&only_plan(&breach).1),
        (Purpose::ProtectiveExit, 100, None),
        "the protection goes at once"
    );
}

/// T2.5 (lead decisions 2026-10-18): a take-profit's rest band, one declaration
/// (`manage::tp_window`): on the lot's D1 ATR14 at entry (30 here) the limit rests from
/// `line − ⌊0.25 × 30⌋` = 1,693 and is withdrawn — not placed — at or under the nearer stop
/// line + `⌈0.5 × 30⌉` = 1,415; without an entry ATR (or one on another grid) band 0, the touch
/// rule, and no near-stop disarm.
#[test]
fn a_take_profits_rest_band_stands_on_the_entry_atr_or_the_touch_rule() {
    assert_eq!(
        tp_window(price(1_700), Some(price(1_400)), Some(price(30))),
        TpWindow {
            rest_from: price(1_693),
            near_stop: Some(price(1_415)),
            basis: BandBasis::EntryAtr,
        }
    );
    let touch = TpWindow {
        rest_from: price(1_700),
        near_stop: None,
        basis: BandBasis::TouchFallback,
    };
    assert_eq!(tp_window(price(1_700), Some(price(1_400)), None), touch);
    assert_eq!(
        tp_window(
            price(1_700),
            Some(price(1_400)),
            Some(Price::new(300, 1).unwrap())
        ),
        touch,
        "an ATR on another grid is none"
    );
    assert_eq!(
        tp_window(price(1_700), Some(price(1_400)), Some(price(0))),
        touch
    );
    assert_eq!(
        tp_window(price(1_700), None, Some(price(30))).near_stop,
        None,
        "no stop, no disarm"
    );
    assert_eq!(BandBasis::EntryAtr.code(), "ENTRY_ATR");
    assert_eq!(BandBasis::TouchFallback.code(), "TOUCH_FALLBACK");
}

/// T2.5: on the entry ATR a person's take-profit rests before the bid reaches the line — from
/// 1,693 (`line − TP_ARM`) — and stays while the bid moves inside that band; one tick under it the
/// touch order is withdrawn (`HUMAN_TP_UNTOUCHED`).
#[test]
fn a_persons_take_profit_rests_within_tp_arm_of_its_line() {
    let (mut h, _lot) = take_profit_line_lot(Open::parity("TP_ARM"));
    let at = h.open_at(0, 60);
    quote_at(&mut h, 1_692, 1_693);
    assert!(
        take_profits(&h.clock(at)).is_empty(),
        "one tick under the band: watched, nothing sent"
    );
    quote_at(&mut h, 1_693, 1_694);
    let placed = take_profits(&h.clock(at + NS));
    assert_eq!(placed.len(), 1, "{placed:?}");
    assert_eq!(sell(&placed[0]), (Purpose::Reduce, 100, Some(1_700)));
    let touch = intent_of(&placed[0]);
    h.submit(&touch, at + 2 * NS);
    quote_at(&mut h, 1_695, 1_696);
    let inside = h.clock(at + 3 * NS);
    assert!(
        take_profits(&inside).is_empty() && cancels(&inside).is_empty(),
        "inside the band it rests"
    );
    quote_at(&mut h, 1_692, 1_693);
    assert_eq!(
        cancels(&h.clock(at + 4 * NS)),
        vec![(touch, CancelReason::HumanTpUntouched)]
    );
}

/// T2.5 (lead decision 1): a lot with no saved entry ATR still gets its take-profit — band 0, the
/// touch rule: placed when the bid reaches the line, withdrawn one tick under it; no near-stop
/// disarm for that lot.
#[test]
fn a_take_profit_without_an_entry_atr_keeps_the_touch_rule() {
    let (mut h, lot) = take_profit_line_lot(Open {
        atr: None,
        ..Open::parity("TP_TOUCH")
    });
    assert_eq!(h.lot(&lot).memory().atr_at_entry(), None);
    let at = h.open_at(0, 60);
    quote_at(&mut h, 1_699, 1_700);
    assert!(
        take_profits(&h.clock(at)).is_empty(),
        "one tick under the line: nothing sent"
    );
    quote_at(&mut h, 1_700, 1_701);
    let placed = take_profits(&h.clock(at + NS));
    assert_eq!(placed.len(), 1, "touched: {placed:?}");
    let touch = intent_of(&placed[0]);
    h.submit(&touch, at + 2 * NS);
    quote_at(&mut h, 1_699, 1_700);
    assert_eq!(
        cancels(&h.clock(at + 3 * NS)),
        vec![(touch, CancelReason::HumanTpUntouched)]
    );
}

/// T2.5 (lead decision 2): a resting take-profit is withdrawn early when the bid comes within
/// `NEAR_STOP_DISARM` of the stop — 1,410 is at or under 1,400 + 15 — under its own reason
/// (`HUMAN_TP_NEAR_STOP`, before the band's), so its shares go back to the broker-side backup
/// stop and the protective sell at the breach is never queued behind it; while the bid stays there
/// it is not placed again.
#[test]
fn a_resting_take_profit_is_withdrawn_near_the_stop() {
    let (mut h, _lot, touch) = touching_take_profit("TP_NEAR_STOP");
    let at = h.open_at(0, 120);
    quote_at(&mut h, 1_410, 1_411);
    assert_eq!(
        cancels(&h.clock(at)),
        vec![(touch.clone(), CancelReason::HumanTpNearStop)]
    );
    take_profit_cancelled(&mut h, &touch, at + NS);
    let near = h.clock(at + 2 * NS);
    assert!(
        take_profits(&near).is_empty() && cancels(&near).is_empty(),
        "near the stop: not placed again"
    );
}

/// §9-3: a take-profit line at or under what the lot pays is refused at the opening.
#[test]
fn a_take_profit_line_not_above_the_entry_is_refused_at_the_opening() {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_500);
    assert!(h.try_open(&CANONICAL, Open::parity("TP_LOW")).is_err());
}

/// The code a waiting add waits on.
fn waiting_add(outcome: &HumanAddOutcome) -> &str {
    match outcome {
        HumanAddOutcome::Waits { code, .. } => code,
        other => panic!("waiting, not {other:?}"),
    }
}

/// A lot with a person's take-profit at 1,700, its entry of 100 at 1,500 filled at 09:00:02, the
/// bid touching the line at 09:01 and the touch order resting from then — the harness, the lot
/// and the touch order's intent.
fn touching_take_profit(tag: &'static str) -> (Harness, Lot, String) {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_700);
    let lot = h.open(&CANONICAL, Open::parity(tag));
    h.fill_entry(&lot);
    quote_at(&mut h, 1_700, 1_701);
    let at = h.open_at(0, 60);
    let placed = take_profits(&h.clock(at));
    assert_eq!(placed.len(), 1, "{placed:?}");
    let touch = intent_of(&placed[0]);
    h.submit(&touch, at + NS);
    (h, lot, touch)
}

/// §9-3 (audit #5 HIGH-2): a person's add beside their own resting sell — the take-profit's touch
/// order here — waits `HUMAN_SELL_RESTING`: nothing bought, nothing cancelled (Toss refuses a buy
/// beside a resting sell, and the system never cancels a person's sell for one). Once the sell
/// ended the add goes.
#[test]
fn a_persons_add_waits_for_their_resting_sell_and_never_cancels_it() {
    let (mut h, lot, touch) = touching_take_profit("TP_ADD");
    open_gates(&mut h, INSTRUMENT);
    quote_at(&mut h, 1_700, 1_701);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_560);
    h.stop_raise(&lot, 1_460, at + NS);
    let add = person_add(&lot, 50, 1_560);

    let (batch, waits) = h.human_add(&add, at + 2 * NS);
    assert_eq!(waiting_add(&waits), "HUMAN_SELL_RESTING");
    assert!(plans(&batch).is_empty(), "no buy beside the resting sell");
    assert!(
        cancels(&batch).is_empty(),
        "a person's sell is never cancelled for a buy"
    );

    quote_at(&mut h, 1_690, 1_691);
    let left = h.clock(at + 3 * NS);
    assert_eq!(
        cancels(&left),
        vec![(touch.clone(), CancelReason::HumanTpUntouched)]
    );
    take_profit_cancelled(&mut h, &touch, at + 4 * NS);
    let (batch, sent) = h.human_add(&add, at + 5 * NS);
    sent_add(sent);
    assert_eq!(
        order_of(&only_plan(&batch).1),
        (Side::Buy, 50, Some(1_560), Purpose::Add)
    );
}

/// §9-3 (audit #5 HIGH-2, gate `g17h`): the system's buy of a pair a person's sell rests on holds
/// `HUMAN_SELL_RESTING` — here a pyramid add of a machine lot whose person set a take-profit line
/// (`TP_LINE`) the bid touches — and nothing of the person's is cancelled. The add is
/// [`pyramid_lot`]'s structural one, the touch order the lot's whole 100 (K3: no TP1 sold 40
/// first).
#[test]
fn the_systems_buy_holds_beside_a_persons_resting_sell() {
    let (mut h, lot) = pyramid_lot("PYR_TP_LINE");
    let at = h.at(7, "09:31:00");
    let (_, set) = tp_line(&mut h, &lot, Some(1_700), at);
    assert_eq!(set, TpLineOutcome::Set { to: price(1_700) });
    quote_at(&mut h, 1_700, 1_701);
    let placed = take_profits(&h.clock(at + NS));
    assert_eq!(placed.len(), 1, "{placed:?}");
    assert_eq!(sell(&placed[0]), (Purpose::Reduce, 100, Some(1_700)));
    h.submit(&intent_of(&placed[0]), at + 2 * NS);

    let add = h.bar(7, 2, ADD_BAR);
    assert!(plans(&add).is_empty(), "no buy beside the person's sell");
    assert!(
        cancels(&add).is_empty(),
        "nothing of the person's is cancelled"
    );
    assert!(
        held(&add).contains(&(
            lot.position_id.clone(),
            Cause::Rule(Rule::Pyramid),
            HoldReason::HumanSellResting
        )),
        "{:?}",
        add.outputs
    );
}

/// §9-3 (audit #5 HIGH-2): a protective sell asks a person's resting take-profit touch order to
/// cancel first, as any working reduce (`g17p`), and waits for the acknowledgement.
#[test]
fn a_breach_cancels_a_persons_take_profit_touch_order_first() {
    let (mut h, lot, touch) = touching_take_profit("TP_BREACH");
    let breach = h.mark(INSTRUMENT, h.at(0, "10:00:00"), 1_390);
    assert!(plans(&breach).is_empty(), "no sell beside the resting one");
    assert_eq!(
        cancels(&breach),
        vec![(touch, CancelReason::ProtectCancelFirst)]
    );
    assert_eq!(
        held(&breach),
        vec![(
            lot.position_id.clone(),
            Cause::Rule(Rule::ProtectiveStop),
            HoldReason::ExitWorking
        )]
    );
}

/// The take-profit's cancel acknowledged at `at`: its 100 shares back to the lot.
fn take_profit_cancelled(h: &mut Harness, intent: &str, at: i64) {
    let facts = [
        h.fact(intent, OrderEvent::CancelRequested, at),
        h.fact(
            intent,
            OrderEvent::CancelAck {
                cancelled_qty: shares(100),
            },
            at,
        ),
    ];
    h.exec(&facts);
}

/// A person's `TP_LINE` on `lot` at `at` (`ManageRuntime::on_human_tp_line`), its batch absorbed.
fn tp_line(h: &mut Harness, lot: &Lot, line: Option<i64>, at: i64) -> (ManageBatch, TpLineOutcome) {
    h.refresh(at);
    let (batch, outcome) = h
        .manage
        .on_human_tp_line(&lot.position_id, line.map(price), &mut h.seq, pit(at))
        .expect("on_human_tp_line");
    h.absorb(&batch);
    (batch, outcome)
}

/// §9-3 (audit #5 HIGH-2): a person's `ORDER_CANCEL` of their take-profit's touch order withdraws
/// that order alone — the line stays, and the bid still touching it sends a new touch order.
#[test]
fn a_persons_cancel_of_their_take_profits_touch_order_leaves_the_line_watched() {
    let (mut h, lot, touch) = touching_take_profit("TP_CANCEL");
    let at = h.at(0, "10:00:00");
    let (batch, asked) = h.human_cancel("cmd-tp-cancel", &touch, false, at);
    assert_eq!(asked, HumanCancelOutcome::Asked);
    assert_eq!(
        cancels(&batch),
        vec![(touch.clone(), CancelReason::HumanCancel)]
    );
    assert_eq!(h.lot(&lot).memory().human_tp(), Some(price(1_700)));
    take_profit_cancelled(&mut h, &touch, at + NS);
    let again = take_profits(&h.clock(at + 2 * NS));
    assert_eq!(again.len(), 1, "the line is still watched: {again:?}");
    assert_ne!(intent_of(&again[0]), touch, "a new touch order");
}

/// §9-3 (audit #5 HIGH-2): a person's `TP_LINE` sets, moves and retires their line. Moving it
/// withdraws the touch order at the old line (`HUMAN_TP_MOVED`) and the new line is watched; the
/// line it already is is refused `TP_UNCHANGED`, nothing asked; retiring it withdraws its touch
/// order (`HUMAN_TP_RETIRED`) and nothing is watched any more — retiring none is refused
/// `TP_NONE`, and a lot management does not hold `LOT_UNKNOWN`.
#[test]
fn a_persons_tp_line_sets_moves_and_retires_their_take_profit() {
    let (mut h, lot, touch) = touching_take_profit("TP_LINE");
    let at = h.at(0, "10:00:00");
    let (batch, moved) = tp_line(&mut h, &lot, Some(1_750), at);
    assert_eq!(
        moved,
        TpLineOutcome::Moved {
            from: price(1_700),
            to: price(1_750)
        }
    );
    assert_eq!(
        cancels(&batch),
        vec![(touch.clone(), CancelReason::HumanTpMoved)]
    );
    assert_eq!(h.lot(&lot).memory().human_tp(), Some(price(1_750)));
    take_profit_cancelled(&mut h, &touch, at + NS);
    assert!(
        take_profits(&h.clock(at + 2 * NS)).is_empty(),
        "the bid 1,700 under the new line"
    );
    quote_at(&mut h, 1_750, 1_751);
    let placed = take_profits(&h.clock(at + 3 * NS));
    assert_eq!(placed.len(), 1, "{placed:?}");
    assert_eq!(sell(&placed[0]), (Purpose::Reduce, 100, Some(1_750)));
    let touch = intent_of(&placed[0]);
    h.submit(&touch, at + 4 * NS);

    let (batch, unchanged) = tp_line(&mut h, &lot, Some(1_750), at + 5 * NS);
    assert!(
        matches!(&unchanged, TpLineOutcome::Refused { code, .. } if code == "TP_UNCHANGED"),
        "{unchanged:?}"
    );
    assert!(cancels(&batch).is_empty(), "nothing asked");

    let (batch, retired) = tp_line(&mut h, &lot, None, at + 6 * NS);
    assert_eq!(retired, TpLineOutcome::Retired { from: price(1_750) });
    assert_eq!(
        cancels(&batch),
        vec![(touch.clone(), CancelReason::HumanTpRetired)]
    );
    assert_eq!(h.lot(&lot).memory().human_tp(), None);
    take_profit_cancelled(&mut h, &touch, at + 7 * NS);
    quote_at(&mut h, 1_800, 1_801);
    assert!(
        take_profits(&h.clock(at + 8 * NS)).is_empty(),
        "nothing is watched any more"
    );
    let (_, none) = tp_line(&mut h, &lot, None, at + 9 * NS);
    assert!(
        matches!(&none, TpLineOutcome::Refused { code, .. } if code == "TP_NONE"),
        "{none:?}"
    );
    let (_, unknown) = h
        .manage
        .on_human_tp_line(
            "KR-1:nobody",
            Some(price(1_800)),
            &mut h.seq,
            pit(at + 10 * NS),
        )
        .expect("on_human_tp_line");
    assert!(
        matches!(&unknown, TpLineOutcome::Refused { code, .. } if code == "LOT_UNKNOWN"),
        "{unknown:?}"
    );
}

/// The venue refusing the take-profit's touch order `intent` at its submission at `at` — no
/// acknowledgement — with Toss's `OPPOSITE_ORDER_PENDING`, a refusal that clears by itself.
fn touch_refused(h: &mut Harness, intent: &str, at: i64) {
    let facts = [
        h.fact(intent, OrderEvent::PreflightPassed, at),
        h.fact(intent, Harness::submitted(intent), at),
        h.fact(
            intent,
            OrderEvent::Rejected {
                reason: r#"{"venue":"TOSS","class":"REJECTED","refusal":"OPPOSITE_ORDER_PENDING","code":"HTTP409","msg":"opposite order pending"}"#
                    .to_owned(),
            },
            at,
        ),
    ];
    h.exec(&facts);
}

/// The one take-profit `batch` plans, by its intent.
fn one_touch(batch: &ManageBatch) -> String {
    let placed = take_profits(batch);
    assert_eq!(placed.len(), 1, "{placed:?}");
    intent_of(&placed[0])
}

/// Safety audit #6 MED-1 (lead 6e 10-15): a take-profit's touch order states the lot's whole
/// quantity, so a durable lot ledger behind the lot holds it (`g20r`) and escalates it
/// `LEDGER_BEHIND` (`g20x`) — never a sell the ledger cannot back, never the lot frozen for it:
/// once the ledger catches up the touch goes.
#[test]
fn a_take_profits_touch_waits_for_the_durable_ledger_and_never_freezes_the_lot() {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_700);
    let lot = h.open(&CANONICAL, Open::parity("TP_LEDGER"));
    h.fill_entry(&lot);
    h.pin_ledger(&lot, 60);
    quote_at(&mut h, 1_700, 1_701);
    let at = h.open_at(0, 60);
    let behind = h.clock(at);
    assert!(
        take_profits(&behind).is_empty(),
        "no sell the ledger cannot back"
    );
    assert!(
        held(&behind).contains(&(
            lot.position_id.clone(),
            Cause::HumanTp,
            HoldReason::LedgerBehind
        )),
        "{:?}",
        behind.outputs
    );

    h.pin_ledger(&lot, 100);
    let caught_up = take_profits(&h.clock(at + NS));
    assert_eq!(caught_up.len(), 1, "the lot not frozen: {caught_up:?}");
    assert_eq!(sell(&caught_up[0]), (Purpose::Reduce, 100, Some(1_700)));
}

/// Safety audit #6 MED-2 (lead 6e 10-15): a take-profit's touch order working while no usable bid
/// is known — the quote unusable, or no book — is withdrawn fail-closed (`HUMAN_TP_UNQUOTED`), so
/// the broker-side backup stop gets its shares back; nothing is sent while the bid is unknown, and
/// the line is watched again once a bid is known.
#[test]
fn a_take_profits_touch_order_is_withdrawn_while_no_bid_is_known() {
    let (mut h, lot, touch) = touching_take_profit("TP_UNQUOTED");
    let at = h.at(0, "10:00:00");
    h.instrument(INSTRUMENT).quote = QuoteState::Unusable;
    assert_eq!(
        cancels(&h.clock(at)),
        vec![(touch.clone(), CancelReason::HumanTpUnquoted)]
    );
    take_profit_cancelled(&mut h, &touch, at + NS);
    h.instrument(INSTRUMENT).book = None;
    assert!(
        take_profits(&h.clock(at + 2 * NS)).is_empty(),
        "no bid: nothing sent"
    );
    quote_at(&mut h, 1_700, 1_701);
    assert_ne!(
        one_touch(&h.clock(at + 3 * NS)),
        touch,
        "the bid back at the line: a new touch order"
    );
    assert_eq!(h.lot(&lot).memory().human_tp(), Some(price(1_700)));
}

/// Safety audit #6 MED-3 (lead 6e 10-15): a person's add is held to every lot of its pair, as
/// their entry is — at or under another lot's stop it is refused `BELOW_INVALIDATION` naming that
/// lot, and beside another lot that is leaving — here its breach's protective sell working, which
/// the reducer keeps no deadline beside (`settle_protection`) — `LOT_EXITING` naming that lot and
/// the sell's cause (lead 6e 10-18); nothing is sent. A market add is read at its ask as well as
/// its ceiling (safety audit #7 F4): a ceiling above the stop does not let an ask at it through.
#[test]
fn a_persons_add_is_held_to_the_other_lots_of_its_pair() {
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("PAIR_A"));
    let b = h.open(&CANONICAL, Open::parity("PAIR_B"));
    h.fill_entry(&a);
    h.fill_entry(&b);
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_490);
    let (_, raised) = h.stop_raise(&a, 1_480, at + NS);
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );

    // 1,470: above B's own stop 1,400, not above A's 1,480.
    let (batch, refused) = h.human_add(&person_add(&b, 50, 1_470), at + 2 * NS);
    assert!(plans(&batch).is_empty(), "nothing sent");
    let (code, detail) = refused_add(refused);
    assert_eq!(code, "BELOW_INVALIDATION");
    assert!(
        detail.contains(&a.position_id) && detail.contains("1480"),
        "{detail}"
    );

    // A market add: its ceiling 1,520 above A's stop, its ask 1,480 — where it would fill — at
    // it, the bid under.
    let mut market = person_add(&b, 50, 1_520);
    market.reservation = price(1_480);
    market.mark = price(1_475);
    let (batch, refused) = h.human_add(&market, at + 2 * NS + NS / 2);
    assert!(plans(&batch).is_empty(), "nothing sent");
    let (code, detail) = refused_add(refused);
    assert_eq!(code, "BELOW_INVALIDATION");
    assert!(
        detail.contains(&a.position_id) && detail.contains("1480"),
        "{detail}"
    );

    // A's stop breached: its protective sell goes at once and A is leaving (a full exit in
    // force keeps no deadline) — no buy of the pair beside it.
    let breach = h.mark(INSTRUMENT, at + 3 * NS, 1_475);
    assert_eq!(only_plan(&breach).0, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(h.state(&a).phase(), PositionPhase::Exiting);
    assert_eq!(h.state(&a).protection_due_ns(), None);
    let (batch, refused) = h.human_add(&person_add(&b, 50, 1_490), at + 4 * NS);
    assert!(plans(&batch).is_empty(), "nothing bought");
    let (code, detail) = refused_add(refused);
    assert_eq!(code, "LOT_EXITING");
    assert!(
        detail.contains(&a.position_id) && detail.contains("PROTECTIVE_STOP"),
        "{detail}"
    );
}

/// Lead 6e 10-18 (`pair_buy_refusal_of`, `LOT_EXITING`): a person's add beside a lot of its pair
/// whose protective sell works is refused `LOT_EXITING`, naming that lot and the sell's cause, and
/// nothing is sent; the sell filled and that lot closed, the same add goes.
#[test]
fn a_persons_add_beside_a_pair_lot_whose_protective_sell_works_goes_once_that_lot_closes() {
    let mut h = Harness::new(&CANONICAL);
    let a = h.open(&CANONICAL, Open::parity("LEAVE_A"));
    let b = h.open(&CANONICAL, Open::parity("LEAVE_B"));
    h.fill_entry(&a);
    h.fill_entry(&b);
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_490);
    let (_, raised) = h.stop_raise(&a, 1_480, at + NS);
    assert!(
        matches!(raised, StopRaiseOutcome::Raised { .. }),
        "{raised:?}"
    );
    // 1,475 breaches A's 1,480, not B's 1,400: A's protective sell goes at once.
    let breach = h.mark(INSTRUMENT, at + 2 * NS, 1_475);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(h.state(&a).phase(), PositionPhase::Exiting);
    let sell = intent_of(&plan);

    let (batch, refused) = h.human_add(&person_add(&b, 50, 1_490), at + 3 * NS);
    assert!(plans(&batch).is_empty(), "nothing bought beside the sell");
    let (code, detail) = refused_add(refused);
    assert_eq!(code, "LOT_EXITING");
    assert!(
        detail.contains(&a.position_id) && detail.contains("PROTECTIVE_STOP"),
        "{detail}"
    );

    // The sell fills: A closes, and the same add of B goes.
    let t = at + 4 * NS;
    h.submit(&sell, t);
    h.fill(&sell, "fill-leave-a", 100, 1_475, t);
    assert!(h.state(&a).phase().is_terminal(), "A closed");
    let (batch, sent) = h.human_add(&person_add(&b, 50, 1_490), at + 5 * NS);
    let intent = sent_add(sent);
    let (cause, plan) = only_plan(&batch);
    assert_eq!(cause, Cause::HumanAdd);
    assert_eq!(intent_of(&plan), intent);
}

/// Safety audit #6 LOW-1 (lead 6e 10-15): a protective sell waiting behind a take-profit's touch
/// order keeps the line from sending it again until the sell goes. A person's market `EXIT`
/// cancels the touch order first; the cancel acknowledged, the next clock call — the bid still at
/// the line, the clock before the command is presented again — sends no touch order, and the
/// command presented again sells the lot. A command no longer presented holds the line at most
/// `PROTECT_WAITING_NS`, never locks it.
#[test]
fn a_persons_exit_waiting_behind_a_take_profit_is_not_starved_by_the_line() {
    let exit_of = |lot: &Lot, at: i64| ProtectRequest {
        command_id: "cmd-exit".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at + MINUTE,
        sell: None,
    };
    let (mut h, lot, touch) = touching_take_profit("TP_EXIT");
    let at = h.at(0, "10:00:00");
    let exit = exit_of(&lot, at);
    let waiting = h.protect(&exit, at);
    assert!(plans(&waiting).is_empty(), "no sell beside the resting one");
    assert_eq!(
        cancels(&waiting),
        vec![(touch.clone(), CancelReason::ProtectCancelFirst)]
    );
    take_profit_cancelled(&mut h, &touch, at + NS);
    assert!(
        take_profits(&h.clock(at + 2 * NS)).is_empty(),
        "the bid still at the line: the touch waits for the exit"
    );
    let (cause, plan) = only_plan(&h.protect(&exit, at + 2 * NS));
    assert_eq!(cause, Cause::HumanProtect);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));

    let (mut h, lot, touch) = touching_take_profit("TP_EXIT_GONE");
    h.protect(&exit_of(&lot, at), at);
    take_profit_cancelled(&mut h, &touch, at + NS);
    assert!(take_profits(&h.clock(at + PROTECT_WAITING_NS - 1)).is_empty());
    assert_ne!(
        one_touch(&h.clock(at + PROTECT_WAITING_NS)),
        touch,
        "the command gone: the line watched again"
    );
}

/// Safety audit #6 LOW-3 (lead 6e 10-15): a take-profit's touch order is not sent while the
/// account's venue takes no orders. Refused for what clears by itself (Toss's
/// `OPPOSITE_ORDER_PENDING` at submission) it is sent again after the protective re-issue's
/// doubling wait — 1 s, then 2 s — never on every touch and never locking the line; the venue
/// taking one ends the count, so the next refusal waits 1 s again.
#[test]
fn a_take_profits_touch_order_backs_off_what_clears_by_itself() {
    let mut h = Harness::new(&CANONICAL);
    h.take_profit = Some(1_700);
    let lot = h.open(&CANONICAL, Open::parity("TP_BACKOFF"));
    h.fill_entry(&lot);
    quote_at(&mut h, 1_700, 1_701);
    let at = h.open_at(0, 60);
    h.account().order_capable = false;
    assert!(
        take_profits(&h.clock(at)).is_empty(),
        "the venue takes no orders"
    );
    h.account().order_capable = true;

    let first = one_touch(&h.clock(at + NS));
    touch_refused(&mut h, &first, at + 2 * NS);
    assert!(
        take_profits(&h.clock(at + 2 * NS + NS / 2)).is_empty(),
        "inside the first wait (1 s)"
    );
    let second = one_touch(&h.clock(at + 3 * NS));
    touch_refused(&mut h, &second, at + 4 * NS);
    assert!(
        take_profits(&h.clock(at + 5 * NS)).is_empty(),
        "the wait doubled (2 s)"
    );
    let third = one_touch(&h.clock(at + 6 * NS));
    h.submit(&third, at + 7 * NS);

    quote_at(&mut h, 1_690, 1_691);
    assert_eq!(
        cancels(&h.clock(at + 8 * NS)),
        vec![(third.clone(), CancelReason::HumanTpUntouched)]
    );
    take_profit_cancelled(&mut h, &third, at + 9 * NS);
    quote_at(&mut h, 1_700, 1_701);
    let fourth = one_touch(&h.clock(at + 10 * NS));
    touch_refused(&mut h, &fourth, at + 11 * NS);
    assert_eq!(
        take_profits(&h.clock(at + 12 * NS)).len(),
        1,
        "acknowledged before: the count started again (1 s)"
    );
}

/// A take-profit's intent is the decision's own spelling, `pm:<lot>:HUMAN_TP:<ns>`: what the host's
/// order read marks and the desk shows; a person's other priced sell and an entry are not one.
#[test]
fn a_take_profits_intent_is_spelled_by_its_cause() {
    assert!(is_take_profit_intent(
        "pm:lot:KRX:005930:HUMAN_MANUAL@1.0.0:CMD-x:DAYS:1@1#KR-1:HUMAN_TP:1760000000000000000"
    ));
    for other in [
        "pm:lot:KRX:005930:HUMAN_MANUAL@1.0.0:CMD-x:DAYS:1@1#KR-1:HUMAN_REDUCE:1760000000000000000",
        "buy:KRX:005930:HUMAN_MANUAL@1.0.0:CMD-x:DAYS:1@1#KR-1",
        "pm:lot:x:HUMAN_TP:",
    ] {
        assert!(!is_take_profit_intent(other), "{other}");
    }
}

/// §9-3 (STAGE-BOUNDARIES "lot 에 origin HUMAN|AUTO"): a lot's origin is its entry's actor — the
/// system's lot `AUTO`, its sidecar as before (no key); a person's `HUMAN`, its sidecar
/// `"origin": "HUMAN"` for the desk.
#[test]
fn a_lots_origin_is_its_entrys_actor() {
    let (h, lot) = parity();
    assert_eq!(h.lot(&lot).memory().origin(), LotOrigin::Auto);
    let sidecar = serde_json::to_value(h.lot(&lot).memory()).expect("the sidecar");
    assert!(sidecar.get("origin").is_none(), "{sidecar}");

    let mut h = Harness::new(&CANONICAL);
    h.opening_actor = ActionActor::Human;
    let person = h.open(&CANONICAL, Open::parity("PERSON"));
    assert_eq!(h.lot(&person).memory().origin(), LotOrigin::Human);
    let sidecar = serde_json::to_value(h.lot(&person).memory()).expect("the sidecar");
    assert_eq!(sidecar["origin"], "HUMAN");
}

/// Lead 6e 10-15 (the TP sweep, finding 2): the ladder's `l2` withdraws the system's own add once
/// the print is at or under the average (`ADD_OUT_OF_PROFIT`), never a person's — 50 at 1,450 on
/// 100 at 1,500 is theirs below the average (owner 10-15): a print at 1,445, above the stop 1,400,
/// leaves it working.
#[test]
fn a_persons_add_below_the_average_is_not_withdrawn_out_of_profit() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_450);
    let (_, outcome) = h.human_add(&person_add(&lot, 50, 1_450), at + NS);
    let add = sent_add(outcome);
    h.submit(&add, at + 2 * NS);
    let under = h.mark(INSTRUMENT, at + 3 * NS, 1_445);
    assert!(
        cancels(&under).is_empty(),
        "the person's add stays: {:?}",
        under.outputs
    );
}

/// Lead 6e 10-15: a person's add is none of the system's adds — out of the 3-add cap and of the
/// x0.5's previous leg (`PyramidBook`). 50 at 1,450 filled on 100 at 1,500: the book still counts
/// no add and no last add, the base the entry's 100.
#[test]
fn a_persons_filled_add_is_out_of_the_systems_add_count() {
    let (mut h, lot) = parity();
    open_gates(&mut h, INSTRUMENT);
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_450);
    let (_, outcome) = h.human_add(&person_add(&lot, 50, 1_450), at + NS);
    let add = sent_add(outcome);
    h.submit(&add, at + 2 * NS);
    h.fill(&add, "fill-person-add", 50, 1_450, at + 3 * NS);
    assert_eq!(h.state(&lot).qty(), shares(150));
    let book = h.state(&lot).pyramid_book().expect("the book");
    assert_eq!(
        (book.adds_taken, book.last_add_qty, book.base_qty),
        (0, None, 100)
    );
}

/// Design §14-2 G13 (lead 6e 10-15): the effector keeps each machine's last decision and what its
/// rows wait for, and the lot's `judge_view` rows state them. A print under the stop chooses the
/// exit machine's `x3` (`PROTECTIVE_STOP`): the `exit` row states it as the last decision — owner
/// `exit`, the print's instant, its atoms' truth — and the row the print left false waits
/// (`x2`, `PROTECTION_DEADLINE`, on `deadline_passed`); a later call that chooses nothing keeps
/// that last decision.
#[test]
fn the_effector_states_each_machines_last_decision_and_what_its_rows_wait_for() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    h.mark(INSTRUMENT, at, 1_390);
    let stated = |h: &Harness| -> stock_host::execution::JudgeViewRow {
        h.lot(&lot)
            .judge_view(
                &h.manage.table_hashes(),
                None,
                h.manage.traces(&lot.position_id),
                at + NS,
            )
            .expect("the rows")
            .into_iter()
            .find(|row| row.machine == "exit")
            .expect("the exit row")
    };
    let exit = stated(&h);
    let last = exit
        .last
        .as_ref()
        .expect("the breach is the exit's last decision");
    assert_eq!(
        (
            last.row.as_str(),
            last.owner.as_str(),
            last.code.as_str(),
            last.at_ns
        ),
        ("x3", "exit", "PROTECTIVE_STOP", at)
    );
    assert_eq!(last.truth["price_le_stop_raw"]["truth"], "T");
    let waits: Vec<&serde_json::Value> = exit
        .waiting
        .as_array()
        .expect("an array")
        .iter()
        .filter(|waits| waits["row"] == "x2")
        .collect();
    assert_eq!(waits.len(), 1, "{}", exit.waiting);
    assert_eq!(waits[0]["code"], "PROTECTION_DEADLINE");
    assert_eq!(waits[0]["owner"], "exit");
    assert_eq!(
        waits[0]["blocking"],
        serde_json::json!([{ "atom": "deadline_passed", "truth": "F" }])
    );

    h.mark(INSTRUMENT, at + NS / 2, 1_395);
    assert_eq!(
        stated(&h)
            .last
            .as_ref()
            .map(|last| (last.row.clone(), last.at_ns)),
        Some(("x3".to_owned(), at)),
        "nothing chosen since: the last decision stays"
    );
}

/// Lead 6e 10-15 S1: no refusal of a person's command holds the system's protective stop. A
/// person's market `EXIT` refused `OPPOSITE_BUY_KEPT` (a `BUY` a person placed works on the pair,
/// which only the system's protective exit cancels — `toss_venue`) waits on its own: presented
/// again inside its wait it sells nothing (`REISSUE_BACKOFF`); the lot's protection is not backed
/// off, so a stop breach the same second sells the lot protectively at once, held by nothing.
#[test]
fn a_persons_refused_exit_never_holds_the_systems_protective_stop() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let exit = ProtectRequest {
        command_id: "cmd-kept".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at + MINUTE,
        sell: None,
    };
    let first = intent_of(&only_plan(&h.protect(&exit, at)).1);
    reject_as(&mut h, &first, TOSS_BUY_KEPT, at + 1);
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Open,
        "the shares are back"
    );
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        None,
        "the lot's protection is not backed off"
    );
    assert_eq!(
        h.manage.protect_refusal(&lot.position_id, "cmd-kept"),
        Some((first.as_str(), TOSS_BUY_KEPT))
    );
    let again = h.protect(&exit, at + NS / 2);
    assert!(
        plans(&again).is_empty(),
        "inside its own wait: {:?}",
        again.outputs
    );
    assert_eq!(
        held(&again),
        vec![(
            lot.position_id.clone(),
            Cause::HumanProtect,
            HoldReason::ReissueBackoff
        )]
    );

    let breach = h.mark(INSTRUMENT, at + NS / 2 + 1, 1_390);
    let (cause, plan) = only_plan(&breach);
    assert_eq!(cause, Cause::Rule(Rule::ProtectiveStop));
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 100, None));
    assert!(
        held(&breach)
            .iter()
            .all(|(_, _, reason)| *reason != HoldReason::ReissueBackoff),
        "{:?}",
        breach.outputs
    );
}

/// Lead 6e 10-15 L1: a person's priced sell the venue refused for what clears by itself is acted on
/// again after its command's own doubling wait, never on every presentation. Refused
/// `OPPOSITE_BUY_KEPT`, the command presented again inside the first second issues nothing
/// (`REISSUE_BACKOFF`); after it, the same sell at its limit, a new intent; refused again, the
/// repeat is escalated once and the wait doubles (2 s); the venue taking the next ends the count.
#[test]
fn a_persons_refused_priced_sell_waits_out_its_own_doubling_wait() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let request = ProtectRequest {
        command_id: "cmd-priced".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(30),
        expires_at_ns: at + MINUTE,
        sell: Some(HumanSell {
            limit: Some(price(1_600)),
            tif: TimeInForce::Day,
        }),
    };
    let first = intent_of(&only_plan(&h.protect(&request, at)).1);
    reject_as(&mut h, &first, TOSS_BUY_KEPT, at + 1);
    assert_eq!(
        h.state(&lot).phase(),
        PositionPhase::Open,
        "the shares are back"
    );
    let inside = h.protect(&request, at + NS / 2);
    assert!(
        plans(&inside).is_empty(),
        "inside the first second: {:?}",
        inside.outputs
    );
    assert_eq!(
        held(&inside),
        vec![(
            lot.position_id.clone(),
            Cause::HumanReduce,
            HoldReason::ReissueBackoff
        )]
    );
    let (cause, plan) = only_plan(&h.protect(&request, at + 1 + NS));
    assert_eq!(cause, Cause::HumanReduce);
    assert_eq!(sell(&plan), (Purpose::ProtectiveExit, 30, Some(1_600)));
    let second = intent_of(&plan);
    assert_ne!(second, first, "a new sell");

    let refused = reject_as(&mut h, &second, TOSS_BUY_KEPT, at + 2 * NS);
    assert_escalated(&refused, "OPPOSITE_ORDER_PENDING", 2);
    assert!(
        plans(&h.protect(&request, at + 3 * NS)).is_empty(),
        "the wait doubled (2 s)"
    );
    let third = intent_of(&only_plan(&h.protect(&request, at + 4 * NS)).1);
    h.submit(&third, at + 5 * NS);
    assert_eq!(
        h.manage.protect_refusal(&lot.position_id, "cmd-priced"),
        None,
        "the venue took it: the count ended"
    );
}

/// Lead 6e 10-15 L2: a refusal the same exit would meet again parks a person's command on its own,
/// and presented again it lifts no park of the lot's. The system's protective sell over the
/// venue's per-order maximum parks the lot; a person's `EXIT` lifts that park and goes (as
/// designed: a person acting); refused the same way, the command is parked
/// (`FAILED_TO_EXECUTE_PROTECTION`, once). The system's next breach sells once more and is parked
/// again; the same command presented again then sells nothing and leaves that park standing.
#[test]
fn a_parked_persons_command_presented_again_neither_sells_nor_lifts_the_lots_park() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let system = intent_of(&only_plan(&h.mark(INSTRUMENT, at, 1_390)).1);
    reject_as(&mut h, &system, TOSS_MAX_AMOUNT, at + 1);
    let request = ProtectRequest {
        command_id: "cmd-max".to_owned(),
        position_id: lot.position_id.clone(),
        quantity: shares(100),
        expires_at_ns: at + 10 * MINUTE,
        sell: None,
    };
    let person = intent_of(&only_plan(&h.protect(&request, at + NS)).1);
    let refused = reject_as(&mut h, &person, TOSS_MAX_AMOUNT, at + 2 * NS);
    let parked: Vec<(HoldReason, String)> = details(&refused)
        .into_iter()
        .filter(|(reason, _)| *reason == HoldReason::FailedToExecuteProtection)
        .collect();
    assert_eq!(parked.len(), 1, "{:?}", refused.outputs);
    assert!(
        parked[0].1.starts_with("MAX_ORDER_AMOUNT_EXCEEDED: ") && parked[0].1.contains("cmd-max"),
        "{}",
        parked[0].1
    );
    assert_eq!(
        h.manage.protect_refusal(&lot.position_id, "cmd-max"),
        Some((person.as_str(), TOSS_MAX_AMOUNT))
    );

    let again = intent_of(&only_plan(&h.mark(INSTRUMENT, at + 3 * NS, 1_388)).1);
    reject_as(&mut h, &again, TOSS_MAX_AMOUNT, at + 4 * NS);
    for later in [at + 5 * NS, at + 120 * NS, at + 5 * MINUTE] {
        let presented = h.protect(&request, later);
        assert!(
            plans(&presented).is_empty(),
            "parked: {:?}",
            presented.outputs
        );
        assert!(
            details(&presented)
                .iter()
                .all(|(reason, _)| *reason != HoldReason::FailedToExecuteProtection),
            "escalated once"
        );
        assert!(
            plans(&h.mark(INSTRUMENT, later + 1, 1_385)).is_empty(),
            "the lot's park stands"
        );
    }
}

/// Lead 6e 10-15 (the discretionary half): the system's discretionary exit the venue did not send
/// beside a `BUY` a person placed (`OPPOSITE_BUY_KEPT`) waits on its own cause and is escalated once,
/// at the refusal — a person acts. The §4-1 US break's `EXIT_BY_AVG` refused at 15:55, the rows that
/// keep it wanted sell again on every print: the next print inside the first second sells nothing,
/// the one after it the same exit, a new intent; refused again it waits twice as long and is not
/// escalated again. The protective column is never held for it.
#[test]
fn a_systems_discretionary_exit_refused_beside_a_persons_buy_waits_on_its_cause() {
    let (mut h, lot) = us_x_lot(&X_MODEL, "US_X_KEPT");
    let at = h.at(0, "15:55:00");
    let (cause, plan) = only_plan(&h.close_confirm_us(at, 14_400));
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    assert_eq!(sell(&plan), (Purpose::Exit, 100, None));
    let first = intent_of(&plan);
    let refused = reject_as(&mut h, &first, TOSS_BUY_KEPT, at + 1);
    let escalated = details(&refused);
    assert!(
        escalated.len() == 1
            && escalated[0].0 == HoldReason::ReissueBackoff
            && escalated[0]
                .1
                .starts_with("OPPOSITE_ORDER_PENDING 1 times in a row")
            && escalated[0].1.contains("a BUY a person placed"),
        "{escalated:?}"
    );
    assert_eq!(
        h.lot(&lot).memory().reissue_after_ns(),
        None,
        "the protective column is not held"
    );

    let inside = h.close_confirm_us(at + NS / 2, 14_390);
    assert!(
        plans(&inside).is_empty(),
        "inside the first second: {:?}",
        inside.outputs
    );
    // Its hold is the backoff's, recorded once at the escalation: no other gate holds it.
    assert!(held(&inside).is_empty(), "{:?}", inside.outputs);
    let (cause, plan) = only_plan(&h.close_confirm_us(at + 1 + NS, 14_390));
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
    let second = intent_of(&plan);
    assert_ne!(second, first, "a new sell");

    let again = reject_as(&mut h, &second, TOSS_BUY_KEPT, at + 2 * NS);
    assert!(
        details(&again).is_empty(),
        "escalated once: {:?}",
        again.outputs
    );
    assert!(
        plans(&h.close_confirm_us(at + 3 * NS, 14_390)).is_empty(),
        "the wait doubled (2 s)"
    );
    let (cause, _) = only_plan(&h.close_confirm_us(at + 4 * NS, 14_390));
    assert_eq!(cause, Cause::ExitByAvgStopLoss);
}

/// Lead decision 10 (safety audit #7 F6): the system's discretionary exit is held while a person's
/// buy of the pair works — only the system's protective exit cancels a person's buy. A person's add
/// of 50 at 1,450 works; three closes under the level on a high RVOL want the anticipatory stop,
/// which holds `HUMAN_BUY_WORKING` naming the add: no sell, the add not cancelled. A breach of the
/// stop then sells the lot protectively and cancels the add with the lot's other buys.
#[test]
fn a_systems_discretionary_exit_waits_for_a_persons_buy_a_protective_one_does_not() {
    let (mut h, lot) = early_exit_lot("DISC_PERSON_BUY");
    open_gates(&mut h, INSTRUMENT);
    let at = h.open_at(0, 0) + 2 * BAR + 2 * NS;
    h.mark(INSTRUMENT, at, 1_450);
    let (_, outcome) = h.human_add(&person_add(&lot, 50, 1_450), at + NS);
    let add = sent_add(outcome);
    h.submit(&add, at + 2 * NS);

    h.bar_with(under(0, 2, 1_445, Some(2.0)));
    h.bar_with(under(0, 3, 1_440, Some(2.0)));
    let wanted = h.bar_with(under(0, 4, 1_438, Some(2.0)));
    assert!(plans(&wanted).is_empty(), "{:?}", wanted.outputs);
    assert!(
        cancels(&wanted).is_empty(),
        "the person's add stays: {:?}",
        wanted.outputs
    );
    assert_eq!(
        held(&wanted),
        vec![(
            lot.position_id.clone(),
            Cause::AnticipatoryStop,
            HoldReason::HumanBuyWorking
        )]
    );
    assert!(
        details(&wanted)
            .iter()
            .any(|(reason, detail)| *reason == HoldReason::HumanBuyWorking
                && detail.contains(&add)),
        "{:?}",
        details(&wanted)
    );

    let breach = h.mark(INSTRUMENT, h.open_at(0, 0) + 5 * BAR + 2 * NS, 1_390);
    assert!(
        plans(&breach)
            .iter()
            .any(|(_, cause, _)| *cause == Cause::Rule(Rule::ProtectiveStop)),
        "{:?}",
        breach.outputs
    );
    assert!(
        cancels(&breach).iter().any(|(intent, _)| *intent == add),
        "the protective exit cancels the person's add: {:?}",
        breach.outputs
    );
}

// ---- FIX-1025 B4/B10: the lots' notes and dropping a closed lot ----

fn notes_of(batch: &ManageBatch, kind: NoteKind) -> Vec<&LotNoteDraft> {
    batch
        .notes
        .iter()
        .filter(|note| note.kind == kind)
        .collect()
}

/// The entry's first fill states its ENTRY note once; a raise of the stop states a STOP_RAISE
/// note with its level; the lot's close states its EXIT note with the exit's cause.
#[test]
fn a_lot_states_its_entry_stop_raise_and_exit_notes() {
    let mut h = Harness::new(&CANONICAL);
    let lot = h.open(&CANONICAL, Open::parity("BASE"));
    let entered = h.fill_entry(&lot);
    let entry = notes_of(&entered, NoteKind::Entry);
    assert_eq!(entry.len(), 1, "one ENTRY note: {:?}", entered.notes);
    let lot_id = h.lot(&lot).lot_id().as_str().to_owned();
    assert_eq!(entry[0].lot_id, lot_id);
    assert_eq!(entry[0].position_id, lot.position_id);
    assert_eq!(entry[0].market, MarketId::Kr);
    assert!(!entry[0].text.is_empty() && !entry[0].rule.is_empty());

    let at = h.at(0, "09:40:00");
    let (raised, _) = h.stop_raise(&lot, 1_450, at);
    let raise = notes_of(&raised, NoteKind::StopRaise);
    assert_eq!(raise.len(), 1, "one STOP_RAISE note: {:?}", raised.notes);
    let text = |key: &str| raise[0].values.get(key).and_then(|value| value.as_str());
    assert_eq!(
        text("level"),
        Some("1450"),
        "the desk reads the raised level as a decimal string: {:?}",
        raise[0].values
    );
    assert_eq!(text("from"), Some("1400"));
    assert!(notes_of(&raised, NoteKind::Exit).is_empty());

    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_440);
    let intent = intent_of(&only_plan(&breach).1);
    h.submit(&intent, at + 1);
    let out = h.fill(&intent, "fill-out", 100, 1_440, at + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    let exit = notes_of(&out, NoteKind::Exit);
    assert_eq!(exit.len(), 1, "one EXIT note: {:?}", out.notes);
    assert_eq!(exit[0].at_ns, at + 1);
    assert!(
        intent.contains(&format!(":{}:", exit[0].rule)),
        "the EXIT note's rule is the exit's cause: {} of {intent}",
        exit[0].rule
    );
    assert!(
        notes_of(&out, NoteKind::Entry).is_empty(),
        "ENTRY is stated once"
    );
}

/// A broker that holds none of a lot closes it, noted so (`POSITION_BROKER_RESTATED`).
#[test]
fn a_broker_holding_of_none_closes_the_lot_with_its_exit_note() {
    let (mut h, lot) = parity();
    let at = h.at(0, "10:00:00");
    let scale = h.state(&lot).cost_basis().scale();
    let (batch, refused) = h
        .manage
        .restate_from_broker(
            &[(
                lot.position_id.clone(),
                shares(0),
                Money::new(0, scale).expect("money"),
            )],
            &mut h.seq,
            at,
        )
        .expect("restate");
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    let exit = notes_of(&batch, NoteKind::Exit);
    assert_eq!(exit.len(), 1, "{:?}", batch.notes);
    assert_eq!(exit[0].rule, "POSITION_BROKER_RESTATED");
}

/// `forget_closed` keeps an open lot and drops a closed one; a later fact of its order is then
/// no lot's.
#[test]
fn a_forgotten_closed_lot_leaves_its_late_facts_unowned() {
    let (mut h, lot) = parity();
    assert!(
        h.manage
            .forget_closed(std::slice::from_ref(&lot.position_id))
            .is_empty(),
        "an open lot is kept"
    );
    let at = h.at(0, "10:00:00");
    let breach = h.mark(INSTRUMENT, at, 1_390);
    let intent = intent_of(&only_plan(&breach).1);
    h.submit(&intent, at + 1);
    h.fill(&intent, "fill-out", 100, 1_390, at + 1);
    assert_eq!(h.state(&lot).phase(), PositionPhase::Closed);
    assert_eq!(
        h.manage
            .forget_closed(&[lot.position_id.clone(), "absent".to_owned()]),
        [lot.position_id.as_str()]
    );
    assert!(
        h.manage
            .lots()
            .all(|held| held.position_id() != lot.position_id)
    );
    let late = h.fill(&intent, "fill-late", 1, 1_390, at + 2);
    assert_eq!(late.unowned, [intent.as_str()]);
}
