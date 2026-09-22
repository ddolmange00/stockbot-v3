//! `ShadowExecutionAdapter` goldens — `plan/impl/IMP-80-SHADOW.md` §2, §3, §5,
//! §6, §7, §9, §10 exercised through the public `HostService` seam.
//!
//! Every assertion below is about the *real* adapter, not a script: the market
//! tape, the capital answer and the venue symbol are injected, and everything
//! after that (preflight projection, payload, three arms, events) is the
//! adapter's own work.
//!
//! The harness is a trimmed sibling of `execution_persistence.rs`'s `World`
//! rather than a shared module: Rust integration tests are separate binaries, a
//! `tests/common` module would have to be imported by both, and these goldens
//! read a different set of rows (`execution_would_submits`, `execution_events`)
//! than the lifecycle ones do. What is shared is the seam, not the helper.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use rusqlite::Connection;
use stock_data::cost::KrCostModel;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::sqlite::LeasePolicy;
use stock_domain::time::OrderingKey;
use stock_execution::{
    AccountKey, Arm, CapitalAccountSnapshot, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, FeeSchedule,
    IntentId, LotId, MarketPoint, ModelVersions, Ppm, PrecisionTier, QuoteSnapshot, SessionPhase,
    StaleThresholds, StrategyId, StrategyIntent, StressProfile, TimeInForce, Trade, TradeOrigin,
    WARN_TIER_NS,
};
use stock_host::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use stock_host::execution::{
    AccountObservation, CrashPoint, ExecutionPlan, KIS_ORD_DVSN_LIMIT, KIS_ORD_DVSN_MARKET,
    KIS_ORDER_CASH_PATH, KrOrderRouting, MarketSnapshot, ObservationScope, ShadowExecutionAdapter,
    ShadowVenue,
};
use stock_host::service::{HostError, HostService, Time};
use stock_position::{Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};

// ── fixtures ────────────────────────────────────────────────────────────────

const BASE_NS: i64 = 1_700_000_000_000_000_000;
const ACCOUNT: &str = "KR-ACCT-1";
const OPENING: i64 = 10_000_000;
/// Reservation ceiling and the ask this tape quotes.
const PRICE: i64 = 1_000;
const BID: i64 = 990;
const FEE_BUDGET: i64 = 500;
const SHARES: i64 = 10;
/// Far enough past every tape this file writes that only the goldens that mean
/// to reach it do.
const SESSION_END_NS: i64 = BASE_NS + 1_000_000_000;

fn at(step: i64) -> Time {
    Time {
        monotonic_ns: step,
        unix_ns: BASE_NS + step,
    }
}

fn clock_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec!["127.0.0.1:123".to_string()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

fn synchronized(now: Time) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: "127.0.0.1:123".to_string(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now.monotonic_ns,
        measured_unix_ns: now.unix_ns,
    }
}

fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000_000, 100_000, 5_000).unwrap()
}

fn kr() -> AccountKey {
    AccountKey::new(ACCOUNT, MarketId::Kr).unwrap()
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KR:005930").unwrap()
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).unwrap()
}

fn qty(raw: i64) -> Qty {
    Qty::new(raw, 0).unwrap()
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).unwrap()
}

fn ordering(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

fn pin(strategy: &str) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        "b".repeat(64),
        "1.0.0".to_string(),
        format!("scn-{strategy}"),
        3,
        "pm.v1".to_string(),
        format!("dec-{strategy}"),
        strategy.to_string(),
    )
    .unwrap()
}

fn decision(tag: &str) -> DecisionStep {
    let item = |kind: StepKind, seq: u64| {
        StepItem::new(
            kind,
            format!("{tag}-{}", kind.code()),
            "c".repeat(64),
            ordering(seq),
            Vec::new(),
        )
        .unwrap()
    };
    DecisionStep::new(
        vec![EventId::new(format!("fact-{tag}")).unwrap()],
        vec![
            item(StepKind::CandidateTransition, 1),
            item(StepKind::ScenarioRevision, 2),
            item(StepKind::EntryPmIntent, 3),
        ],
    )
    .unwrap()
}

/// One BUY plan, market when `limit` is `None`.
fn plan(
    intent_id: &str,
    shares: i64,
    limit: Option<Price>,
    account_revision: u64,
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(format!("lot-{intent_id}")).unwrap()),
        kr(),
        instrument(),
        Side::Buy,
        qty(shares),
        limit,
        ordering(1),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: account_revision,
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE_BUDGET),
        decision: decision(intent_id),
    }
}

// ── the venue ───────────────────────────────────────────────────────────────

/// The stress profile these goldens declare. Stated, never defaulted
/// (`STRATEGY.md` §15): spread x2, displayed size /2, latency x2, and a 10 bp
/// assumed adverse move that the arm reports rather than prices.
fn stress() -> StressProfile {
    StressProfile::new(
        Ppm::new(2_000_000).unwrap(),
        Ppm::new(2_000_000).unwrap(),
        Ppm::new(2_000_000).unwrap(),
        Ppm::new(1_000).unwrap(),
    )
    .unwrap()
}

fn venue() -> ShadowVenue {
    let fees = KrCostModel::default_2026().unwrap();
    let versions = ModelVersions::new("fill_model.shadow.v1", fees.version().as_str()).unwrap();
    ShadowVenue::new(
        FeeSchedule::Kr(fees),
        stress(),
        versions,
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            60_000_000_000,
        )
        .unwrap(),
        KrOrderRouting::new("SHADOW-BOOK", "01", "TTTC0802U", "TTTC0801U").unwrap(),
        0,
        0,
        SESSION_END_NS,
        1,
    )
    .unwrap()
}

/// An adapter that knows the account, the ticker and nothing about the market
/// yet. Latency is zero so a golden states the instant a fill happened rather
/// than deriving it.
fn shadow_adapter() -> ShadowExecutionAdapter {
    let mut adapter = ShadowExecutionAdapter::new(venue());
    adapter.observe_account(AccountObservation::new(
        CapitalAccountSnapshot::new(ACCOUNT, MarketId::Kr, money(OPENING), money(0), 0, 0).unwrap(),
        Quality::Healthy,
    ));
    adapter
        .declare_symbol(
            &instrument(),
            VenueSymbol::new(MarketId::Kr, "005930", 0, None).unwrap(),
        )
        .unwrap();
    adapter
}

/// A continuous point with a two-sided book and the impact hints a MARKET order
/// needs, plus a print at the bid so a resting limit has something to fill on.
fn regular(at_ns: i64, bid: i64, ask: i64, size: i64, quality: Quality) -> MarketSnapshot {
    MarketSnapshot::new(
        MarketPoint::new(
            at_ns,
            Some(
                QuoteSnapshot::new(
                    price(bid),
                    price(ask),
                    qty(size),
                    qty(size),
                    Quality::Healthy,
                )
                .unwrap(),
            ),
            Some(Trade::new(price(bid), qty(size), TradeOrigin::Tick).unwrap()),
            SessionPhase::Regular,
            None,
            Some(qty(1_000_000)),
            Some(Ppm::new(20_000).unwrap()),
        )
        .unwrap(),
        quality,
    )
}

/// A point at which the exchange is not matching continuously.
fn phase(at_ns: i64, session: SessionPhase, auction: Option<i64>) -> MarketSnapshot {
    MarketSnapshot::new(
        MarketPoint::new(at_ns, None, None, session, auction.map(price), None, None).unwrap(),
        Quality::Healthy,
    )
}

// ── the two-process world ───────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-shadow-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("LEAK {:?}: {error}", self.0);
        }
    }
}

/// Field order is load-bearing: the two hosts must drop before `Temp` removes
/// the directory they hold open.
struct World {
    runtime: Option<HostService>,
    execd: Option<HostService>,
    step: i64,
    dir: Temp,
}

impl World {
    fn new() -> Self {
        let dir = Temp::new();
        let mut world = Self {
            runtime: None,
            execd: None,
            step: 0,
            dir,
        };
        let now = world.tick();
        let mut runtime =
            HostService::open(&world.dir.0, K::Runtime, "shadow", now, policy(), 8_000).unwrap();
        runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
        world.runtime = Some(runtime);
        let now = world.tick();
        world.execd = Some(
            HostService::open(&world.dir.0, K::Execd, "shadow", now, policy(), 8_000).unwrap(),
        );
        let now = world.tick();
        let hello_runtime = world.runtime().begin_connection(now).unwrap();
        let hello_execd = world.execd().begin_connection(now).unwrap();
        world.runtime().receive_frame(hello_execd, now).unwrap();
        world.execd().receive_frame(hello_runtime, now).unwrap();
        let now = world.tick();
        world
            .runtime()
            .initialize_execution_account(&kr(), money(OPENING), now)
            .unwrap();
        world
    }

    fn tick(&mut self) -> Time {
        self.step += 1;
        at(self.step)
    }

    fn now(&self) -> Time {
        at(self.step)
    }

    fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().unwrap()
    }

    fn execd(&mut self) -> &mut HostService {
        self.execd.as_mut().unwrap()
    }

    fn pump(&mut self) {
        for _ in 0..64 {
            let now = self.tick();
            let mut moved = false;
            for frame in self.runtime().replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.execd().receive_frame(frame, now).unwrap() {
                    self.runtime().receive_frame(ack, now).unwrap();
                }
            }
            for frame in self.execd().replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.runtime().receive_frame(frame, now).unwrap() {
                    self.execd().receive_frame(ack, now).unwrap();
                }
            }
            if !moved {
                return;
            }
        }
        panic!("execution frames never settled");
    }

    fn db(&self, kind: K) -> Connection {
        Connection::open(self.dir.0.join(if kind == K::Runtime {
            "runtime.sqlite"
        } else {
            "execution.sqlite"
        }))
        .unwrap()
    }

    /// Hands the adapter's own broker truth to execd, then on to the runtime —
    /// the only way a new-risk reservation becomes admissible.
    fn reconcile(&mut self, adapter: &mut ShadowExecutionAdapter) {
        let now = self.now();
        let observation = adapter
            .observe(ACCOUNT, &instrument(), now.unix_ns, 1_000_000_000)
            .unwrap();
        assert_eq!(observation.scope, ObservationScope::AllOrders);
        let now = self.tick();
        self.execd().reconcile_execution(observation, now).unwrap();
        self.pump();
    }

    fn account_revision(&self) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT revision FROM execution_accounts WHERE account_id=?1",
                [ACCOUNT],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
    }

    fn submit(&mut self, plan: ExecutionPlan) -> String {
        let now = self.tick();
        let id = self
            .runtime()
            .submit_execution_plan(plan, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
        self.pump();
        id
    }

    /// Reserves the instant the drive will happen at, so a golden can lay its
    /// tape down around a known "now" instead of guessing one.
    fn reserve(&mut self) -> Time {
        self.tick()
    }

    fn drive(
        &mut self,
        id: &str,
        adapter: &mut ShadowExecutionAdapter,
        now: Time,
    ) -> Result<(), HostError> {
        let result = self
            .execd()
            .drive_execution(id, adapter, now, CrashPoint::None);
        self.pump();
        result
    }

    fn order_state(&self, id: &str) -> String {
        self.db(K::Execd)
            .query_row("SELECT state FROM orders WHERE order_id=?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn fills(&self, id: &str) -> Vec<(String, i64, i64, i64)> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare(
                "SELECT broker_fill_id,qty_raw,price_raw,fee_raw FROM fills \
                 WHERE order_id=?1 ORDER BY broker_fill_id",
            )
            .unwrap();
        stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn payload(&self, id: &str) -> Option<(String, String)> {
        self.db(K::Execd)
            .query_row(
                "SELECT payload_json,payload_hash FROM execution_would_submits WHERE intent_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
    }

    fn events(&self, id: &str) -> Vec<String> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY event_id")
            .unwrap();
        stmt.query_map([id], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn lots(&self) -> Vec<(String, i64, i64)> {
        let db = self.db(K::Runtime);
        let mut stmt = db
            .prepare(
                "SELECT position_id,qty_raw,avg_price_raw FROM open_positions ORDER BY position_id",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn count(&self, kind: K, sql: &str) -> i64 {
        self.db(kind).query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// Reconcile, submit and drive one BUY against a tape laid around the drive
/// instant by `tape`.
fn run_buy(
    world: &mut World,
    adapter: &mut ShadowExecutionAdapter,
    intent: &str,
    shares: i64,
    limit: Option<Price>,
    tape: impl Fn(i64) -> Vec<MarketSnapshot>,
) -> (String, Result<(), HostError>) {
    world.reconcile(adapter);
    let revision = world.account_revision();
    let id = world.submit(plan(intent, shares, limit, revision));
    let now = world.reserve();
    for snapshot in tape(now.unix_ns) {
        adapter.observe_market(&instrument(), snapshot).unwrap();
    }
    let result = world.drive(&id, adapter, now);
    (id, result)
}

// ── goldens ─────────────────────────────────────────────────────────────────

/// `IMP-80` §4, §9: the order books at the REALISTIC price — the offer plus a
/// size-aware impact term, ticked against us — and the three arms come out
/// strictly ordered by cost and identical on a second run.
#[test]
fn market_order_fills_at_realistic_cost_and_the_three_arms_diverge_deterministically() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(&mut world, &mut adapter, "int-market", SHARES, None, |at| {
        vec![
            regular(at, BID, PRICE, 10_000, Quality::Healthy),
            regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
        ]
    });
    result.unwrap();

    assert_eq!(world.order_state(&id), "FILLED");
    let fills = world.fills(&id);
    assert_eq!(fills.len(), 1, "one point, one fill");
    let (_, filled_qty, filled_price, fee) = fills[0].clone();
    assert_eq!(filled_qty, SHARES);

    let arms = adapter.arms(&id).expect("three arms are recorded");
    let ideal = arms.get(Arm::Ideal);
    let realistic = arms.get(Arm::Realistic);
    let stressed = arms.get(Arm::Stressed);

    // The event carries the headline arm, not a fourth number.
    assert_eq!(
        realistic.avg_fill().map(|p| p.raw()),
        Some(filled_price),
        "the persisted fill is the REALISTIC price"
    );
    assert_eq!(arms.headline().arm(), Arm::Realistic);

    // Cost monotonicity for a BUY: ideal <= realistic <= stressed, strictly at
    // both steps on this tape (mid < offer < widened offer).
    let paid = |result: &stock_execution::ShadowTradeResult| result.avg_fill().unwrap().raw();
    assert!(
        paid(ideal) < paid(realistic) && paid(realistic) < paid(stressed),
        "arms did not diverge: {} / {} / {}",
        paid(ideal),
        paid(realistic),
        paid(stressed)
    );
    assert_eq!(ideal.filled_qty(), qty(SHARES));
    assert_eq!(stressed.filled_qty(), qty(SHARES));
    assert_eq!(realistic.precision_tier(), PrecisionTier::Quote);
    assert!(!ideal.promotion_eligible() && realistic.promotion_eligible());

    // The fee is charged, rounded up to the account's money scale, and is not
    // silently zero.
    assert!(fee > 0, "a simulated fill still pays the §10 schedule");

    // A second, independent run of the same inputs reproduces every number.
    let mut twin_world = World::new();
    let mut twin = shadow_adapter();
    let (twin_id, twin_result) = run_buy(
        &mut twin_world,
        &mut twin,
        "int-market",
        SHARES,
        None,
        |at| {
            vec![
                regular(at, BID, PRICE, 10_000, Quality::Healthy),
                regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    twin_result.unwrap();
    assert_eq!(twin_world.fills(&twin_id), fills);
    assert_eq!(
        twin.arms(&twin_id).unwrap().get(Arm::Stressed),
        arms.get(Arm::Stressed)
    );
}

/// `IMP-80` §5: `touch = fill` is banned. A limit below the whole tape rests,
/// and a limit that a print reaches takes only its modelled queue share, so the
/// runtime books a **partial** lot rather than the whole order.
#[test]
fn limit_order_no_touch_stays_open_and_partial_fill_allocates_lots() {
    // (a) the price never comes to the limit, and the tape ends before the
    //     session does: OPEN, no fill, no invented no-fill verdict.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (resting, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-resting",
        SHARES,
        Some(price(900)),
        |at| {
            vec![
                regular(at, BID, PRICE, 10_000, Quality::Healthy),
                regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    result.unwrap();
    assert_eq!(
        world.order_state(&resting),
        "ACK",
        "a resting order is live"
    );
    assert!(world.fills(&resting).is_empty());
    assert_eq!(
        adapter.arms(&resting).unwrap().headline().filled_qty(),
        qty(0)
    );

    // (b) a print at the limit fills only QUEUE_SHARE_PPM of it. The print is
    //     40 shares against a 100-share order, so the queue share is 10 and the
    //     lot the runtime opens holds exactly that.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (partial, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-partial",
        100,
        Some(price(BID)),
        |at| {
            vec![
                MarketSnapshot::new(
                    MarketPoint::new(
                        at,
                        Some(
                            QuoteSnapshot::new(
                                price(BID),
                                price(PRICE),
                                qty(10_000),
                                qty(10_000),
                                Quality::Healthy,
                            )
                            .unwrap(),
                        ),
                        Some(Trade::new(price(BID), qty(40), TradeOrigin::Tick).unwrap()),
                        SessionPhase::Regular,
                        None,
                        Some(qty(1_000_000)),
                        Some(Ppm::new(20_000).unwrap()),
                    )
                    .unwrap(),
                    Quality::Healthy,
                ),
                // The book moves away and the only print is above the limit,
                // so the remainder finds no further evidence of a fill.
                MarketSnapshot::new(
                    MarketPoint::new(
                        at + 1,
                        Some(
                            QuoteSnapshot::new(
                                price(PRICE),
                                price(PRICE + 10),
                                qty(10_000),
                                qty(10_000),
                                Quality::Healthy,
                            )
                            .unwrap(),
                        ),
                        Some(Trade::new(price(PRICE + 10), qty(40), TradeOrigin::Tick).unwrap()),
                        SessionPhase::Regular,
                        None,
                        Some(qty(1_000_000)),
                        Some(Ppm::new(20_000).unwrap()),
                    )
                    .unwrap(),
                    Quality::Healthy,
                ),
            ]
        },
    );
    result.unwrap();
    assert_eq!(world.order_state(&partial), "PARTIAL");
    let fills = world.fills(&partial);
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].1, 10, "25% of a 40-share print");
    let lots = world.lots();
    assert_eq!(lots.len(), 1, "one lot, attributed to the filled quantity");
    assert_eq!(lots[0].1, 10);
    assert_eq!(
        adapter.arms(&partial).unwrap().headline().filled_qty(),
        qty(10)
    );
}

/// `IMP-80` §6: an auction call and a halted instrument are not a regular book.
/// Both are refused **at the gate**, each naming the datum that refused, and no
/// would-submit payload is ever written for a denied order.
#[test]
fn auction_or_halt_session_denies_at_preflight_with_data_reason() {
    for (session, auction, reason) in [
        (SessionPhase::OpeningAuction, Some(PRICE), "SESSION_CLOSED"),
        (SessionPhase::Halt, None, "INSTRUMENT_HALTED"),
        (SessionPhase::Vi, None, "INSTRUMENT_HALTED"),
        (SessionPhase::Closed, None, "SESSION_CLOSED"),
    ] {
        let mut world = World::new();
        let mut adapter = shadow_adapter();
        let (id, result) = run_buy(
            &mut world,
            &mut adapter,
            "int-session",
            SHARES,
            None,
            |at| vec![phase(at, session, auction)],
        );
        result.unwrap();
        assert_eq!(
            world.order_state(&id),
            "REJECTED",
            "{} should not reach the book",
            session.code()
        );
        assert!(
            world.events(&id).iter().any(|event| event.contains(reason)),
            "{} did not deny with {reason}: {:?}",
            session.code(),
            world.events(&id)
        );
        assert!(
            world.payload(&id).is_none(),
            "a denied order has no would-submit payload"
        );
        assert!(
            adapter.arms(&id).is_none(),
            "a denied order is never priced"
        );
    }
}

/// `IMP-80` §7: a `DAY` order still resting when the session ends dies. The
/// order ledger has no `EXPIRED` state, so the expiry is stated as the venue
/// killing the remainder — and never as a fill nobody saw.
#[test]
fn tif_expiry_emits_expire_not_fill() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-expiry",
        SHARES,
        Some(price(900)),
        |at| {
            vec![
                regular(at, BID, PRICE, 10_000, Quality::Healthy),
                // Past the declared session end: the tape covers the deadline,
                // so the remainder is disposed of rather than left open.
                regular(SESSION_END_NS + 1, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    result.unwrap();

    assert_eq!(world.order_state(&id), "CANCELLED");
    assert!(world.fills(&id).is_empty(), "an expiry is not a fill");
    let events = world.events(&id);
    assert!(events.iter().any(|event| event.contains("CancelRequested")));
    assert!(events.iter().any(|event| event.contains("CancelAck")));
    assert!(!events.iter().any(|event| event.contains("\"Fill\"")));
    assert_eq!(
        adapter.arms(&id).unwrap().headline().filled_qty(),
        qty(0),
        "every arm agrees nothing filled"
    );
    // The reservation is released by the acknowledged cancel, not by the
    // request: the order's whole quantity is back.
    assert_eq!(
        world.count(K::Runtime, "SELECT reserved_raw FROM execution_accounts"),
        0
    );
}

/// `IMP-80` §10: the payload is the KIS `order-cash` request, field for field,
/// and two identical runs produce one payload hash and one event stream.
#[test]
fn same_inputs_produce_identical_events_and_payload_hash() {
    let run = |intent: &str, limit: Option<Price>| {
        let mut world = World::new();
        let mut adapter = shadow_adapter();
        let (id, result) = run_buy(&mut world, &mut adapter, intent, SHARES, limit, |at| {
            vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)]
        });
        result.unwrap();
        let payload = world.payload(&id).expect("a shadow order builds a payload");
        (payload, world.events(&id), world.fills(&id))
    };

    let (payload, events, fills) = run("int-parity", None);
    let (twin_payload, twin_events, twin_fills) = run("int-parity", None);
    assert_eq!(payload, twin_payload, "payload bytes and hash are stable");
    assert_eq!(events, twin_events);
    assert_eq!(fills, twin_fills);

    let body: serde_json::Value = serde_json::from_str(&payload.0).unwrap();
    assert_eq!(body["path"], KIS_ORDER_CASH_PATH);
    assert_eq!(body["method"], "POST");
    assert_eq!(body["tr_id"], "TTTC0802U");
    assert_eq!(body["body"]["CANO"], "SHADOW-BOOK");
    assert_eq!(body["body"]["ACNT_PRDT_CD"], "01");
    assert_eq!(body["body"]["PDNO"], "005930");
    assert_eq!(body["body"]["ORD_DVSN"], KIS_ORD_DVSN_MARKET);
    assert_eq!(body["body"]["ORD_QTY"], SHARES.to_string());
    assert_eq!(body["body"]["ORD_UNPR"], "0", "a market order prices at 0");
    assert_eq!(
        body["body"].as_object().unwrap().len(),
        6,
        "the canon body has exactly six fields"
    );

    // A limit order states its price and its division, on the same envelope.
    let ((limit_payload, _), _, _) = run("int-parity-limit", Some(price(995)));
    let limit_body: serde_json::Value = serde_json::from_str(&limit_payload).unwrap();
    assert_eq!(limit_body["body"]["ORD_DVSN"], KIS_ORD_DVSN_LIMIT);
    assert_eq!(limit_body["body"]["ORD_UNPR"], "995");
}

/// The adapter's own broker answer is `ALL_ORDERS` — the simulated ledger is the
/// whole truth for this instrument — and it agrees with execd's book order for
/// order and fill for fill, so reconciliation lands `MATCHED`.
#[test]
fn shadow_adapter_reconcile_observation_is_all_orders_and_matches_the_book() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(&mut world, &mut adapter, "int-mirror", SHARES, None, |at| {
        vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)]
    });
    result.unwrap();
    assert_eq!(world.order_state(&id), "FILLED");

    let now = world.now();
    let observation = adapter
        .observe(ACCOUNT, &instrument(), now.unix_ns, 1_000_000_000)
        .unwrap();
    assert_eq!(observation.scope, ObservationScope::AllOrders);
    assert_eq!(observation.position_qty, Some(qty(SHARES)));
    assert_eq!(observation.orders.len(), 1);

    // The adapter answers from execd's own record replayed through the same
    // reducer, so every axis the chain compares agrees.
    let book: BTreeMap<String, (String, i64, i64)> = world
        .db(K::Execd)
        .prepare("SELECT order_id,broker_order_id,state,filled_qty_raw FROM orders")
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get(1)?, r.get::<_, String>(2)?.len() as i64, r.get(3)?),
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let observed = &observation.orders[0];
    assert_eq!(observed.intent_id, id);
    assert_eq!(
        observed.broker_order_id.as_str(),
        book[&id].0,
        "the venue names the id execd assigned"
    );
    assert_eq!(observed.cumulative_filled, qty(SHARES));
    assert_eq!(observed.fills.len(), 1);
    assert_eq!(observed.fills[0].qty, qty(SHARES));

    let now = world.tick();
    world.execd().reconcile_execution(observation, now).unwrap();
    world.pump();
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'",
        ),
        1,
        "the venue and the book agree"
    );
}

/// Principle D: a quality below contract and a tape with nothing to say are
/// both refusals. Neither is turned into a healthy book.
#[test]
fn stale_or_missing_quote_is_denied_never_guessed() {
    // (a) a stale lane is carried into MarketState unchanged and the gate says
    //     so by name.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (stale, result) = run_buy(&mut world, &mut adapter, "int-stale", SHARES, None, |at| {
        vec![regular(at, BID, PRICE, 10_000, Quality::Stale)]
    });
    result.unwrap();
    assert_eq!(world.order_state(&stale), "REJECTED");
    assert!(
        world
            .events(&stale)
            .iter()
            .any(|event| event.contains("MARKET_QUALITY_NOT_HEALTHY")),
        "{:?}",
        world.events(&stale)
    );
    assert!(world.payload(&stale).is_none());

    // (b) a continuous point with no book at all is a refusal from the arm that
    //     has no size model without one: the order never leaves INTENT and no
    //     fill is invented.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (missing, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-missing",
        SHARES,
        None,
        |at| {
            vec![MarketSnapshot::new(
                MarketPoint::new(
                    at,
                    None,
                    Some(Trade::new(price(PRICE), qty(10), TradeOrigin::Tick).unwrap()),
                    SessionPhase::Regular,
                    None,
                    Some(qty(1_000_000)),
                    Some(Ppm::new(20_000).unwrap()),
                )
                .unwrap(),
                Quality::Healthy,
            )]
        },
    );
    // A MARKET order with no quote cannot be sized, so the gate refuses before
    // the fill model is ever asked.
    result.unwrap();
    assert_eq!(world.order_state(&missing), "REJECTED");
    assert!(
        world
            .events(&missing)
            .iter()
            .any(|event| event.contains("QUOTE_REQUIRED")),
        "{:?}",
        world.events(&missing)
    );
    assert!(adapter.arms(&missing).is_none());

    // (c) no observation at all: the adapter refuses to answer and the order
    //     stays exactly where it was.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    world.reconcile(&mut adapter);
    let revision = world.account_revision();
    let id = world.submit(plan("int-blind", SHARES, None, revision));
    let now = world.reserve();
    let error = world.drive(&id, &mut adapter, now).unwrap_err();
    assert!(
        matches!(error, HostError::Contract(_)),
        "an unobserved market is a refusal, not an empty book: {error:?}"
    );
    assert_eq!(world.order_state(&id), "INTENT");
    assert!(world.payload(&id).is_none());
}

/// The whole point of the seam: nothing here can submit. `ExecutionAdapter` has
/// no submit method, and every would-submit row records a zero count.
#[test]
fn shadow_never_submits() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (_, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-nosubmit",
        SHARES,
        None,
        |at| vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)],
    );
    result.unwrap();
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_would_submits WHERE real_submit_count=0",
        ),
        1
    );
}
