//! `ShadowExecutionAdapter` goldens — `plan/impl/IMP-80-SHADOW.md` §2, §3, §5,
//! §6, §7, §9, §10 exercised through the public `HostService` seam.
//!
//! Every assertion below is about the *real* adapter, not a script: the market
//! tape and the venue symbol are injected and the account opened with its cash,
//! and everything after that (the account book, preflight projection, payload,
//! three arms, events) is the adapter's own work.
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
use serde_json::{Value, json};
use stock_data::cost::{KrCostModel, UsCostModel};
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
    AccountKey, Arm, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, FeeSchedule, IntentId, LotId,
    MarketPoint, ModelVersions, Ppm, PrecisionTier, QuoteSnapshot, SessionPhase, StaleThresholds,
    StrategyId, StrategyIntent, StressProfile, TimeInForce, Trade, TradeOrigin, WARN_TIER_NS,
};
use stock_host::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use stock_host::execution::{
    CancelRequest, CrashPoint, ExecutionPlan, KrOrderRouting, MarketSnapshot, ObservationScope,
    RunLink, RunOpening, ShadowExecutionAdapter, ShadowVenue, TickCommit, UsExchange,
    UsOrderRouting,
};
use stock_host::service::{HostError, HostService, Time};
use stock_position::{Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::replay::ReplayMode;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};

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

/// The run this file's plans are recorded on.
const RUN: &str = "run-shadow";

/// A tick of `plans` and `cancels` as the runner commits one: numbered after
/// the last recorded tick, carrying the engine cursor, and each plan paired on
/// the decision tape with the `ORDER_INTENT` link of its decision (candidate
/// root, scenario, entry intent, order intent) — the pairing
/// `HostService::commit_tick` requires.
fn tick_of(
    world: &mut World,
    plans: Vec<ExecutionPlan>,
    cancels: Vec<CancelRequest>,
) -> TickCommit {
    tick_on(world, plans, cancels, (RUN, ACCOUNT))
}

/// [`tick_of`] on the decision run `run` of `account`.
fn tick_on(
    world: &mut World,
    plans: Vec<ExecutionPlan>,
    cancels: Vec<CancelRequest>,
    (run, account): (&str, &str),
) -> TickCommit {
    let state = world.runtime().runner_state().unwrap();
    let mut seq = state.issued_seq;
    let mut links = Vec::new();
    for plan in &plans {
        let intent = plan.intents[0].intent_id().as_str().to_string();
        let mut parent: Option<String> = None;
        for (kind, item) in [
            (StepKind::CandidateTransition, format!("cand-{intent}")),
            (StepKind::ScenarioRevision, format!("scn-{intent}")),
            (StepKind::EntryPmIntent, format!("epi-{intent}")),
            (StepKind::OrderIntent, intent.clone()),
        ] {
            seq += 1;
            let facts = if parent.is_none() {
                vec![EventId::new(format!("fact-{item}")).unwrap()]
            } else {
                Vec::new()
            };
            let link = TapeLink::new(
                parent.clone(),
                facts,
                StepItem::new(kind, item, "c".repeat(64), ordering(seq), Vec::new()).unwrap(),
            );
            parent = Some(link.link_id.clone());
            links.push(RunLink {
                run_id: run.into(),
                link,
            });
        }
    }
    TickCommit {
        tick_seq: state.last_tick_seq + 1,
        issued_seq: seq,
        runs: vec![RunOpening {
            run_id: run.into(),
            account_id: account.into(),
            replay_mode: ReplayMode::Shadow,
            release_identity: "a".repeat(64),
        }],
        links,
        plans,
        cancels,
        ..TickCommit::default()
    }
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
        price_band: None,
        session: Default::default(),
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
    venue_with_quote_tolerance(60_000_000_000)
}

/// The venue with a declared quote tolerance — the age past which preflight
/// calls a quote stale (check 13).
fn venue_with_quote_tolerance(quote_ns: i64) -> ShadowVenue {
    let fees = KrCostModel::default_2026().unwrap();
    let versions = ModelVersions::new(
        stock_execution::fill_model::REALISTIC_FILL_RULE_ID,
        fees.version().as_str(),
    )
    .unwrap();
    ShadowVenue::new(
        FeeSchedule::Kr(fees),
        stress(),
        versions,
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            quote_ns,
        )
        .unwrap(),
        KrOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
        0,
        0,
        SESSION_END_NS,
        1,
    )
    .unwrap()
}

/// An adapter that books the account, knows the ticker and nothing about the
/// market yet. Latency is zero so a golden states the instant a fill happened
/// rather than deriving it.
fn shadow_adapter() -> ShadowExecutionAdapter {
    adapter_on(venue())
}

fn adapter_on(venue: ShadowVenue) -> ShadowExecutionAdapter {
    adapter_with_cash(venue, OPENING)
}

fn adapter_with_cash(venue: ShadowVenue, cash: i64) -> ShadowExecutionAdapter {
    let mut adapter = ShadowExecutionAdapter::new(venue);
    adapter.open_account(ACCOUNT, money(cash)).unwrap();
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
        self.reconcile_on(adapter, ACCOUNT, &instrument());
    }

    /// [`World::reconcile`] for any account and instrument the adapter books.
    fn reconcile_on(
        &mut self,
        adapter: &mut ShadowExecutionAdapter,
        account: &str,
        instrument: &InstrumentId,
    ) {
        let now = self.now();
        let observation = adapter
            .observe(account, instrument, now.unix_ns, 1_000_000_000)
            .unwrap();
        assert_eq!(observation.scope, ObservationScope::AllOrders);
        let now = self.tick();
        self.execd().reconcile_execution(observation, now).unwrap();
        self.pump();
    }

    fn account_revision(&self) -> u64 {
        self.account_revision_of(ACCOUNT)
    }

    fn account_revision_of(&self, account: &str) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT revision FROM execution_accounts WHERE account_id=?1",
                [account],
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

    /// Drops execd and opens the same file again. A real restart: the adapter's
    /// in-memory triple goes with the process, and only the rows remain.
    fn restart_execd(&mut self) {
        drop(self.execd.take());
        let now = self.tick();
        self.execd =
            Some(HostService::open(&self.dir.0, K::Execd, "shadow", now, policy(), 8_000).unwrap());
        let now = self.tick();
        let hello_runtime = self.runtime().begin_connection(now).unwrap();
        let hello_execd = self.execd().begin_connection(now).unwrap();
        self.runtime().receive_frame(hello_execd, now).unwrap();
        self.execd().receive_frame(hello_runtime, now).unwrap();
    }

    /// The `(arm, headline, result_json)` rows for one intent, in arm order.
    fn shadow_rows(&self, id: &str) -> Vec<(String, i64, String)> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare(
                "SELECT arm,headline,result_json FROM execution_shadow_results \
                 WHERE intent_id=?1 ORDER BY arm",
            )
            .unwrap();
        stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The mirrored measurement columns of one arm.
    fn shadow_mirror(&self, id: &str, arm: Arm) -> (i64, Option<i64>, i64, i64, i64, i64, String) {
        self.db(K::Execd)
            .query_row(
                "SELECT filled_qty_raw,avg_fill_raw,fees_raw,pnl_raw,mfe_raw,mae_raw,\
                        precision_tier \
                 FROM execution_shadow_results WHERE intent_id=?1 AND arm=?2",
                rusqlite::params![id, arm.code()],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .unwrap()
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

    /// The revision the runtime's book holds lot `lot` at
    /// (`open_positions.state_revision`).
    fn lot_revision(&self, lot: &str) -> u64 {
        self.lot_revision_of(ACCOUNT, lot)
    }

    fn lot_revision_of(&self, account: &str, lot: &str) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT state_revision FROM open_positions WHERE position_id=?1",
                [format!("{account}:{lot}")],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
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
/// and a limit that a print reaches takes only what the print leaves after the
/// queue ahead of it, so the runtime books a **partial** lot rather than the
/// whole order.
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
    assert!(
        adapter.arms(&resting).is_none(),
        "a working order has no three-arm result yet"
    );

    // (b) the order joins behind 30 shares shown at the bid; a later 40-share
    //     print at the limit goes to that queue first and the order takes the
    //     10 left over, so the lot the runtime opens holds exactly that.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (partial, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-partial",
        100,
        Some(price(BID)),
        partial_tape,
    );
    result.unwrap();
    assert_eq!(world.order_state(&partial), "PARTIAL");
    let fills = world.fills(&partial);
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].1, 10, "a 40-share print less the 30 queued ahead");
    let lots = world.lots();
    assert_eq!(lots.len(), 1, "one lot, attributed to the filled quantity");
    assert_eq!(lots[0].1, 10);
    assert!(adapter.arms(&partial).is_none(), "still working");
    assert!(world.shadow_rows(&partial).is_empty());
}

/// A BUY limited at the bid joins behind the 30 shares shown there; a 40-share
/// print at the limit then goes to that queue first and leaves the order 10
/// (`realistic_fill.v3`: price-time priority off an L1 tape); the book then
/// moves away and its only print is above the limit, so nothing more fills.
fn partial_tape(at: i64) -> Vec<MarketSnapshot> {
    let point = |at_ns: i64, bid: i64, ask: i64, bid_size: i64, print: Option<i64>| {
        MarketSnapshot::new(
            MarketPoint::new(
                at_ns,
                Some(
                    QuoteSnapshot::new(
                        price(bid),
                        price(ask),
                        qty(bid_size),
                        qty(10_000),
                        Quality::Healthy,
                    )
                    .unwrap(),
                ),
                print.map(|p| Trade::new(price(p), qty(40), TradeOrigin::Tick).unwrap()),
                SessionPhase::Regular,
                None,
                Some(qty(1_000_000)),
                Some(Ppm::new(20_000).unwrap()),
            )
            .unwrap(),
            Quality::Healthy,
        )
    };
    vec![
        point(at, BID, PRICE, 30, None),
        point(at + 1, BID, PRICE, 30, Some(BID)),
        point(at + 2, PRICE, PRICE + 10, 10_000, Some(PRICE + 10)),
    ]
}

/// `IMP-40` §13 on the real venue: a cancel of a resting limit acknowledges its
/// whole remainder, a cancel of a partially filled one acknowledges only what
/// is still working, and in both cases the venue's own broker answer afterwards
/// still lists the order with every fill behind its cumulative — so the book
/// and the venue reconcile `MATCHED` after the cancel.
#[test]
fn a_cancel_releases_exactly_the_remainder_and_the_venue_still_reconciles() {
    for (intent, shares, limit, filled) in [
        ("int-cancel-rest", SHARES, 900, 0_i64),
        ("int-cancel-part", 100, BID, 10),
    ] {
        let mut world = World::new();
        let mut adapter = shadow_adapter();
        let tape: fn(i64) -> Vec<MarketSnapshot> = if filled == 0 {
            |at| {
                vec![
                    regular(at, BID, PRICE, 10_000, Quality::Healthy),
                    regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
                ]
            }
        } else {
            partial_tape
        };
        let (id, result) = run_buy(
            &mut world,
            &mut adapter,
            intent,
            shares,
            Some(price(limit)),
            tape,
        );
        result.unwrap();
        assert_eq!(
            world.order_state(&id),
            if filled == 0 { "ACK" } else { "PARTIAL" }
        );

        let tick = tick_of(
            &mut world,
            Vec::new(),
            vec![CancelRequest {
                intent_id: id.clone(),
                reason: "operator cancel".into(),
            }],
        );
        let now = world.tick();
        world
            .runtime()
            .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
        world.pump();
        assert_eq!(world.order_state(&id), "PENDING_CANCEL");
        assert!(adapter.arms(&id).is_none(), "{intent}: working, no triple");
        let now = world.tick();
        world.drive(&id, &mut adapter, now).unwrap();
        assert_eq!(world.order_state(&id), "CANCELLED", "{intent}");
        // Sealed by the cancel: the triple is written with it, and its
        // REALISTIC row restates the ledger — the fill it kept, if any, and
        // nothing for the remainder the cancel took back.
        let arms = adapter.arms(&id).expect("sealed: three arms");
        assert_eq!(world.shadow_rows(&id).len(), 3, "{intent}");
        assert_eq!(arms.headline().filled_qty(), qty(filled), "{intent}");
        let (mirror_qty, mirror_avg, ..) = world.shadow_mirror(&id, Arm::Realistic);
        assert_eq!(
            (mirror_qty, mirror_avg),
            (filled, (filled > 0).then_some(BID)),
            "{intent}"
        );
        let (kept, fills): (i64, i64) = world
            .db(K::Execd)
            .query_row(
                "SELECT (SELECT sum(qty_raw) FROM fills WHERE order_id=?1), \
                        (SELECT count(*) FROM fills WHERE order_id=?1)",
                [&id],
                |r| Ok((r.get::<_, Option<i64>>(0)?.unwrap_or(0), r.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, filled, "the fill keeps its shares");
        assert_eq!(fills, i64::from(filled > 0));
        assert_eq!(
            world.count(K::Runtime, "SELECT reserved_raw FROM execution_accounts"),
            0,
            "{intent}: the acknowledged remainder is released"
        );

        world.reconcile(&mut adapter);
        assert_eq!(
            world.count(
                K::Runtime,
                "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
            ),
            1,
            "{intent}: the venue still lists the order with its fills"
        );
    }
}

/// A protective MARKET SELL of `shares` from lot `lot`, against the account
/// revision the runtime holds now and decided on the lot at `position_revision`.
fn protective_exit(
    world: &World,
    intent_id: &str,
    lot: &str,
    shares: i64,
    position_revision: u64,
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(lot).unwrap()),
        kr(),
        instrument(),
        Side::Sell,
        qty(shares),
        None,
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
        expected_account_revision: world.account_revision(),
        expected_position_revision: position_revision,
        purpose: Purpose::ProtectiveExit,
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE_BUDGET),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    }
}

/// A point with an optional book, an optional print and optional impact hints.
fn point(at_ns: i64, quote: Option<Quality>, print: bool, hints: bool) -> MarketSnapshot {
    MarketSnapshot::new(
        MarketPoint::new(
            at_ns,
            quote.map(|quality| {
                QuoteSnapshot::new(price(BID), price(PRICE), qty(10_000), qty(10_000), quality)
                    .unwrap()
            }),
            print.then(|| Trade::new(price(BID), qty(10_000), TradeOrigin::Tick).unwrap()),
            SessionPhase::Regular,
            None,
            hints.then(|| qty(1_000_000)),
            hints.then(|| Ppm::new(20_000).unwrap()),
        )
        .unwrap(),
        Quality::Healthy,
    )
}

/// What preflight recorded on the order's `PreflightPassed` event.
fn preflight_warnings(world: &World, id: &str) -> Vec<String> {
    let event: String = world
        .db(K::Execd)
        .query_row(
            "SELECT event_json FROM execution_events WHERE event_id=?1",
            [format!("{id}:preflight")],
            |r| r.get(0),
        )
        .unwrap();
    let event: serde_json::Value = serde_json::from_str(&event).unwrap();
    event["preflight"]["warnings"]
        .as_array()
        .expect("a passed preflight records its permit")
        .iter()
        .map(|warning| warning.as_str().unwrap().to_string())
        .collect()
}

/// Safety-audit finding B, end to end on the real venue: a protective MARKET
/// SELL that preflight lets past a quote it cannot use never lands in
/// `UNKNOWN_RECOVERY`. Each shape ends as a fill or as an open order that a
/// cancel or the session end closes, the permit's warnings are durable on its
/// `PreflightPassed` event, and afterwards the same lot takes a new protective
/// exit.
///
/// | book at the exit | preflight warnings | venue |
/// |---|---|---|
/// | no quote, a print | `QUOTE_ABSENT` | fills off the print |
/// | no quote, no print | `QUOTE_ABSENT` | rests; cancelled |
/// | no quote, no print, session over | `QUOTE_ABSENT` | expires |
/// | a `DEGRADED` quote and a print | `QUOTE_UNHEALTHY` | fills off the print |
/// | a quote past tolerance, a fresh one next | `QUOTE_PAST_TOLERANCE` | fills at the bid |
/// | a healthy book with no impact hints | none | rests; cancelled |
#[test]
fn a_protective_market_sell_without_a_usable_quote_fills_or_closes_and_never_goes_unknown() {
    enum End {
        Filled,
        Cancelled,
        Expired,
    }
    type Tape = fn(i64) -> Vec<MarketSnapshot>;
    let cases: [(&str, i64, Tape, &[&str], End); 6] = [
        (
            "print-only",
            60_000_000_000,
            |at| vec![point(at, None, true, true)],
            &["QUOTE_ABSENT", "PROTECTIVE_OVERRIDE"],
            End::Filled,
        ),
        (
            "empty",
            60_000_000_000,
            |at| vec![point(at, None, false, true)],
            &["QUOTE_ABSENT", "PROTECTIVE_OVERRIDE"],
            End::Cancelled,
        ),
        (
            "empty-to-close",
            60_000_000_000,
            |at| {
                vec![
                    point(at, None, false, true),
                    point(SESSION_END_NS + 1, None, false, true),
                ]
            },
            &["QUOTE_ABSENT", "PROTECTIVE_OVERRIDE"],
            End::Expired,
        ),
        (
            "degraded",
            60_000_000_000,
            |at| vec![point(at, Some(Quality::Degraded), true, true)],
            &["QUOTE_UNHEALTHY", "PROTECTIVE_OVERRIDE"],
            End::Filled,
        ),
        (
            "past-tolerance",
            1,
            |at| {
                vec![
                    point(at - 2, Some(Quality::Healthy), false, true),
                    point(at + 1, Some(Quality::Healthy), true, true),
                ]
            },
            &["QUOTE_PAST_TOLERANCE", "PROTECTIVE_OVERRIDE"],
            End::Filled,
        ),
        (
            "hintless",
            60_000_000_000,
            |at| vec![point(at, Some(Quality::Healthy), true, false)],
            &[],
            End::Cancelled,
        ),
    ];
    for (name, tolerance, tape, warnings, end) in cases {
        let mut world = World::new();
        let mut adapter = adapter_on(venue_with_quote_tolerance(tolerance));
        let (open, result) = run_buy(&mut world, &mut adapter, "int-lot", SHARES, None, |at| {
            vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)]
        });
        result.unwrap();
        assert_eq!(world.order_state(&open), "FILLED", "{name}");
        // Broker truth matched, so the only override the exit's permit records
        // is check 13's: the book it went without.
        world.reconcile(&mut adapter);

        // Decided on the revision the runtime's book holds the lot at: one fill.
        let lot = world.lot_revision("lot-int-lot");
        assert_eq!(lot, 1, "{name}");
        let exit = protective_exit(&world, "int-exit", "lot-int-lot", 4, lot);
        let tick = tick_of(&mut world, vec![exit], Vec::new());
        let now = world.tick();
        let receipt = world
            .runtime()
            .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
        assert_eq!(receipt.admitted, vec!["int-exit".to_string()], "{name}");
        world.pump();
        let now = world.reserve();
        for snapshot in tape(now.unix_ns) {
            adapter.observe_market(&instrument(), snapshot).unwrap();
        }
        world.drive("int-exit", &mut adapter, now).unwrap();
        assert_eq!(preflight_warnings(&world, "int-exit"), warnings, "{name}");

        let held = match end {
            End::Filled => {
                assert_eq!(world.order_state("int-exit"), "FILLED", "{name}");
                SHARES - 4
            }
            End::Expired => {
                assert_eq!(world.order_state("int-exit"), "CANCELLED", "{name}");
                SHARES
            }
            End::Cancelled => {
                assert_eq!(
                    world.order_state("int-exit"),
                    "ACK",
                    "{name}: it rests: {:?}",
                    world.events("int-exit")
                );
                let tick = tick_of(
                    &mut world,
                    Vec::new(),
                    vec![CancelRequest {
                        intent_id: "int-exit".into(),
                        reason: "replace the protective exit".into(),
                    }],
                );
                let now = world.tick();
                world
                    .runtime()
                    .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
                    .unwrap();
                world.pump();
                let now = world.tick();
                world.drive("int-exit", &mut adapter, now).unwrap();
                assert_eq!(world.order_state("int-exit"), "CANCELLED", "{name}");
                SHARES
            }
        };
        assert!(
            world
                .events("int-exit")
                .iter()
                .all(|event| !event.contains("\"Unknown\"")),
            "{name}: never UNKNOWN_RECOVERY: {:?}",
            world.events("int-exit")
        );

        // The lot takes a new protective exit: nothing is left pending on it.
        let lot = world.lot_revision("lot-int-lot");
        let again = protective_exit(&world, "int-exit-2", "lot-int-lot", held, lot);
        let tick = tick_of(&mut world, vec![again], Vec::new());
        let now = world.tick();
        let receipt = world
            .runtime()
            .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
        assert_eq!(receipt.admitted, vec!["int-exit-2".to_string()], "{name}");
    }
}

/// `IMP-80` §6: an auction call and a halted instrument are not a regular book.
/// Both are refused **at the gate**, each naming the datum that refused, and no
/// would-submit payload is ever written for a denied order. A KRX VI call is
/// neither: [`a_vi_call_takes_the_order_and_fills_it_at_the_calls_match`].
#[test]
fn auction_or_halt_session_denies_at_preflight_with_data_reason() {
    for (session, auction, reason) in [
        (SessionPhase::OpeningAuction, Some(PRICE), "SESSION_CLOSED"),
        (SessionPhase::Halt, None, "INSTRUMENT_HALTED"),
        (SessionPhase::PriceLock, None, "INSTRUMENT_HALTED"),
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

/// A VI call point: no book, the impact hints, and a print when given.
fn vi_call(at_ns: i64, print: Option<i64>) -> MarketSnapshot {
    MarketSnapshot::new(
        MarketPoint::new(
            at_ns,
            None,
            print.map(|raw| Trade::new(price(raw), qty(40), TradeOrigin::Tick).unwrap()),
            SessionPhase::Vi,
            None,
            Some(qty(1_000_000)),
            Some(Ppm::new(20_000).unwrap()),
        )
        .unwrap(),
        Quality::Healthy,
    )
}

/// The exchange keeps taking orders through a KRX VI call and matches them
/// when it ends: an order sent inside one passes preflight (neither
/// `SESSION_CLOSED` nor `INSTRUMENT_HALTED`), a would-submit payload is
/// written, and it fills nothing while the call is in force and all of it at
/// the call's match — the first print at or after the call began, 995 (a
/// LIMIT at 1,000 fills at the single price, not at its limit), though the
/// print showed 40 shares and the book after it shows more.
#[test]
fn a_vi_call_takes_the_order_and_fills_it_at_the_calls_match() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-vi",
        SHARES,
        Some(price(PRICE)),
        |at| {
            vec![
                vi_call(at, None),
                vi_call(at + 1, Some(995)),
                regular(at + 2, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    result.unwrap();
    let events = world.events(&id);
    assert!(
        events
            .iter()
            .all(|event| !event.contains("PreflightDenied")),
        "{events:?}"
    );
    assert!(world.payload(&id).is_some(), "the order reached the venue");
    assert_eq!(world.order_state(&id), "FILLED");
    let fills = world.fills(&id);
    assert_eq!(
        fills
            .iter()
            .map(|fill| (fill.1, fill.2))
            .collect::<Vec<_>>(),
        [(SHARES, 995)]
    );
    let arms = adapter.arms(&id).expect("three arms");
    for arm in [Arm::Ideal, Arm::Realistic, Arm::Stressed] {
        assert_eq!(
            arms.get(arm).avg_fill().map(|p| p.raw()),
            Some(995),
            "{arm}"
        );
    }
}

/// FIX-1021 A3 (정민님 2026-10-21 "시나리오 세우고 주문 걸어두는거"): a regular-session `DAY` limit
/// sent in the pre-open order window the feed states (`note_pre_open_window`) passes the gate —
/// the tape's last point is the pre-open's, which alone is no open session — rests, and fills at
/// the opening auction's single price when the open is at or under its limit, its whole quantity
/// at the open (not its limit). A limit under the open rests on past the auction; the same send
/// with no window stated is refused `SESSION_CLOSED`.
#[test]
fn a_limit_sent_before_the_open_rests_and_fills_at_the_opening_auction() {
    use stock_host::execution::extended_hours::ExtendedWindow;
    use stock_execution::OrderSession;
    let window = ExtendedWindow {
        session: OrderSession::Regular,
        date: chrono::NaiveDate::from_ymd_opt(2023, 11, 14).unwrap(),
        open_ns: i64::MIN / 2,
        close_ns: i64::MAX / 2,
    };
    let auction = |at: i64| {
        vec![
            phase(at, SessionPhase::PreOpen, None),
            phase(at + 1, SessionPhase::OpeningAuction, Some(995)),
            regular(at + 2, 1_000, 1_010, 10_000, Quality::Healthy),
        ]
    };

    let mut world = World::new();
    let mut adapter = shadow_adapter();
    adapter.note_pre_open_window(Some(window));
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-pre-open",
        SHARES,
        Some(price(PRICE)),
        auction,
    );
    result.unwrap();
    let events = world.events(&id);
    assert!(
        events.iter().all(|event| !event.contains("PreflightDenied")),
        "{events:?}"
    );
    assert_eq!(world.order_state(&id), "FILLED", "{events:?}");
    assert_eq!(
        world
            .fills(&id)
            .iter()
            .map(|fill| (fill.1, fill.2))
            .collect::<Vec<_>>(),
        [(SHARES, 995)],
        "the whole order at the open"
    );

    let mut world = World::new();
    let mut adapter = shadow_adapter();
    adapter.note_pre_open_window(Some(window));
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-under-open",
        SHARES,
        Some(price(990)),
        auction,
    );
    result.unwrap();
    assert!(world.fills(&id).is_empty(), "under the open: no auction fill");
    assert!(
        !world
            .events(&id)
            .iter()
            .any(|event| event.contains("PreflightDenied")),
        "it rests"
    );

    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-no-window",
        SHARES,
        Some(price(PRICE)),
        auction,
    );
    result.unwrap();
    assert_eq!(world.order_state(&id), "REJECTED");
    assert!(
        world
            .events(&id)
            .iter()
            .any(|event| event.contains("SESSION_CLOSED")),
        "{:?}",
        world.events(&id)
    );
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

/// The KR `order-cash` request KIS documents today (`koreainvestment/open-trading-api`
/// `examples_llm/domestic_stock/order_cash/order_cash.py`, commit `b4e62497`):
/// the path (line 22), the real-environment TR id of the side (103-107) and the
/// nine body keys, every one present (120-130) — routed to `KRX` (62), an
/// ordinary sell `SLL_TYPE` `01` and a buy's empty (63), no condition price (64).
fn order_cash(tr_id: &str, division: &str, qty: i64, price: &str, sell_type: &str) -> Value {
    json!({
        "path": "/uapi/domestic-stock/v1/trading/order-cash",
        "method": "POST",
        "tr_id": tr_id,
        "body": {
            "CANO": "SHADOW-BOOK",
            "ACNT_PRDT_CD": "01",
            "PDNO": "005930",
            "ORD_DVSN": division,
            "ORD_QTY": qty.to_string(),
            "ORD_UNPR": price,
            "EXCG_ID_DVSN_CD": "KRX",
            "SLL_TYPE": sell_type,
            "CNDT_PRIC": "",
        },
    })
}

/// 정민님 결정 ⑦ D7: NXT's pre- and after-market take limit orders only, so an NXT market
/// sell is stated 30 bp under the price the decision read, floored to the 원 and rounded up
/// onto the KRX tick grid: 10,000 → 9,970 (tick 10); 52,300 → 52,143 → 52,200 (tick 100);
/// 1,999 → 1,993 (tick 1). A non-positive or fractional reference is refused.
#[test]
fn an_nxt_market_sell_is_stated_as_its_marketable_limit() {
    use stock_host::execution::{NXT_MARKET_SELL_AGGRESSION_BP, nxt_marketable_sell_limit};
    assert_eq!(NXT_MARKET_SELL_AGGRESSION_BP, 30);
    for (reference, limit) in [(10_000, 9_970), (52_300, 52_200), (1_999, 1_993)] {
        assert_eq!(
            nxt_marketable_sell_limit(price(reference)).expect("a limit"),
            price(limit),
            "{reference}"
        );
    }
    assert!(nxt_marketable_sell_limit(price(0)).is_err());
    assert!(nxt_marketable_sell_limit(Price::new(1_000_000, 2).expect("price")).is_err());
}

/// `IMP-80` §10, `plan/LIVE.md` LIVE-1: the would-submit payload is the KIS
/// `order-cash` request, key for key — a buy on `TTTC0012U`, a sell on
/// `TTTC0011U` (never the superseded `TTTC0802U`/`TTTC0801U`), `00` with its
/// price for a limit, `01` at `0` for a market order — and two identical runs
/// produce one payload hash and one event stream.
#[test]
fn same_inputs_produce_identical_events_and_payload_hash() {
    let book = |at| vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)];
    let run = |intent: &str, limit: Option<Price>| {
        let mut world = World::new();
        let mut adapter = shadow_adapter();
        let (id, result) = run_buy(&mut world, &mut adapter, intent, SHARES, limit, book);
        result.unwrap();
        let payload = world.payload(&id).expect("a shadow order builds a payload");
        (payload, world.events(&id), world.fills(&id))
    };
    let request = |payload: &str| serde_json::from_str::<Value>(payload).unwrap();

    let (payload, events, fills) = run("int-parity", None);
    let (twin_payload, twin_events, twin_fills) = run("int-parity", None);
    assert_eq!(payload, twin_payload, "payload bytes and hash are stable");
    assert_eq!(events, twin_events);
    assert_eq!(fills, twin_fills);
    assert_eq!(
        request(&payload.0),
        order_cash("TTTC0012U", "01", SHARES, "0", "")
    );

    let ((limit, _), _, _) = run("int-parity-limit", Some(price(995)));
    assert_eq!(
        request(&limit),
        order_cash("TTTC0012U", "00", SHARES, "995", "")
    );

    // A sell of the lot a buy opened.
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (bought, result) = run_buy(&mut world, &mut adapter, "int-lot", SHARES, None, book);
    result.unwrap();
    assert_eq!(world.order_state(&bought), "FILLED");
    world.reconcile(&mut adapter);
    let revision = world.lot_revision("lot-int-lot");
    let exit = protective_exit(&world, "int-sell", "lot-int-lot", SHARES, revision);
    let tick = tick_of(&mut world, vec![exit], Vec::new());
    let now = world.tick();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    world.pump();
    let now = world.reserve();
    for snapshot in book(now.unix_ns) {
        adapter.observe_market(&instrument(), snapshot).unwrap();
    }
    world.drive("int-sell", &mut adapter, now).unwrap();
    let (sell, _) = world.payload("int-sell").expect("a sell builds a payload");
    assert_eq!(
        request(&sell),
        order_cash("TTTC0011U", "01", SHARES, "0", "01")
    );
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

/// `IMP-80` §9/§13, execution generation 5: all three arms are durable, and a
/// restarted execd hands them back byte-identically.
///
/// Before this table only the REALISTIC arm reached the ledger, and only as the
/// fills it produced — `OrderEvent` carries no arm — so IDEAL and STRESSED died
/// with the process and §8 calibration had nothing to read. The assertion that
/// matters is the second half: the fresh adapter starts with **no** triple, and
/// what it gets back from `HostService::shadow_results` equals what the first
/// process held, field for field and byte for byte.
#[test]
fn three_arm_results_are_durable_and_survive_execd_restart() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-durable",
        SHARES,
        None,
        |at| {
            vec![
                regular(at, BID, PRICE, 10_000, Quality::Healthy),
                regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    result.unwrap();

    let before = adapter.arms(&id).expect("three arms are recorded").clone();
    let rows = world.shadow_rows(&id);
    assert_eq!(
        rows.iter()
            .map(|(arm, _, _)| arm.clone())
            .collect::<Vec<_>>(),
        vec!["IDEAL", "REALISTIC", "STRESSED"],
        "all three arms are stored, not only the headline"
    );
    assert_eq!(
        rows.iter()
            .map(|(arm, headline, _)| (arm.as_str(), *headline))
            .collect::<Vec<_>>(),
        vec![("IDEAL", 0), ("REALISTIC", 1), ("STRESSED", 0)]
    );
    // The stored bytes are the serialized result, not a re-rendering of it.
    for (arm_code, _, body) in &rows {
        let arm = Arm::ALL
            .into_iter()
            .find(|candidate| candidate.code() == arm_code)
            .expect("a stored arm names one of the three");
        assert_eq!(body, &serde_json::to_string(before.get(arm)).unwrap());
    }

    world.restart_execd();
    let mut restarted = shadow_adapter();
    assert!(
        restarted.arms(&id).is_none(),
        "a fresh process holds no triple until the rows are seated back"
    );

    let sets = world.execd().shadow_results().unwrap();
    assert_eq!(sets.len(), 1, "one driven intent, one result set");
    restarted.restore(sets[0].clone()).unwrap();

    let after = restarted.arms(&id).expect("the triple is restored");
    assert_eq!(after, &before, "the restored triple is not the stored one");
    for arm in Arm::ALL {
        assert_eq!(
            serde_json::to_string(after.get(arm)).unwrap(),
            serde_json::to_string(before.get(arm)).unwrap(),
            "{} is not byte-identical across the restart",
            arm.code()
        );
    }
    assert_eq!(after.simulated_at_ns(), before.simulated_at_ns());
    assert_eq!(after.market_path_hash(), before.market_path_hash());
    assert_eq!(after.market_path_hash().len(), 64);

    // Restoring the same set twice is the same fact; a contradicting one is not.
    restarted.restore(sets[0].clone()).unwrap();
    let other = {
        let mut twin_world = World::new();
        let mut twin = shadow_adapter();
        let (_, twin_result) = run_buy(
            &mut twin_world,
            &mut twin,
            "int-durable",
            SHARES,
            None,
            |at| {
                vec![
                    regular(at, BID, PRICE, 9_000, Quality::Healthy),
                    regular(at + 1, BID, PRICE, 9_000, Quality::Healthy),
                ]
            },
        );
        twin_result.unwrap();
        twin_world.execd().shadow_results().unwrap()[0].clone()
    };
    assert_ne!(
        other.market_path_hash(),
        before.market_path_hash(),
        "a different tape must digest differently"
    );
    assert!(
        restarted.restore(other).is_err(),
        "two different triples for one intent is a refusal, not an overwrite"
    );
}

/// Only a sealed order's triple is read back. Rows beside an order that is
/// still working — what a writer that priced the arms at submission left — are
/// not a result of the order's life, and `HostService::shadow_results` does not
/// hand them to a restarted venue.
#[test]
fn only_a_sealed_orders_triple_is_read_back() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let book = |at| vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)];
    let (sealed, result) = run_buy(&mut world, &mut adapter, "int-sealed", SHARES, None, book);
    result.unwrap();
    let (working, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-working",
        SHARES,
        Some(price(900)),
        book,
    );
    result.unwrap();
    assert_eq!(world.order_state(&working), "ACK");
    assert!(world.shadow_rows(&working).is_empty());
    world
        .db(K::Execd)
        .execute(
            "INSERT INTO execution_shadow_results \
             SELECT ?2,arm,headline,decision_id,fill_model_version,cost_model_version,\
                    filled_qty_raw,avg_fill_raw,price_scale,fees_raw,pnl_raw,mfe_raw,mae_raw,\
                    money_scale,precision_tier,result_json,simulated_at_ns,market_path_hash,\
                    payload_hash \
             FROM execution_shadow_results WHERE intent_id=?1",
            rusqlite::params![sealed, working],
        )
        .unwrap();
    assert_eq!(world.shadow_rows(&working).len(), 3);
    let sets = world.execd().shadow_results().unwrap();
    assert_eq!(
        sets.iter().map(|arms| arms.intent_id()).collect::<Vec<_>>(),
        vec![sealed.as_str()]
    );
}

/// `execution_shadow_results` is append-only, like `execution_events`: an arm
/// result is a measurement, and a measurement is not edited. A re-drive on the
/// same evidence adds nothing rather than rewriting the rows.
#[test]
fn shadow_results_are_append_only() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(&mut world, &mut adapter, "int-append", SHARES, None, |at| {
        vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)]
    });
    result.unwrap();
    assert_eq!(world.shadow_rows(&id).len(), 3);

    let db = world.db(K::Execd);
    db.pragma_update(None, "foreign_keys", "ON").unwrap();
    for statement in [
        "UPDATE execution_shadow_results SET pnl_raw = 0",
        "UPDATE execution_shadow_results SET market_path_hash = 'x'",
        "DELETE FROM execution_shadow_results",
    ] {
        let refused = db.execute(statement, []).expect_err("must be refused");
        assert!(
            refused.to_string().contains("append-only"),
            "{statement} must be refused by the trigger, not by chance: {refused}"
        );
    }
    // A foreign key, not a loose column: an arm result needs the would-submit
    // payload the same chain wrote before `simulate` was reached.
    let digest = "e".repeat(64);
    let orphan = db.execute(
        "INSERT INTO execution_shadow_results \
           (intent_id,arm,headline,decision_id,fill_model_version,cost_model_version,\
            filled_qty_raw,avg_fill_raw,price_scale,fees_raw,pnl_raw,mfe_raw,mae_raw,\
            money_scale,precision_tier,result_json,simulated_at_ns,market_path_hash,payload_hash) \
         VALUES ('int-missing','IDEAL',0,'dec','f','c',0,NULL,NULL,0,0,0,0,0,'QUOTE','{}',1,?1,?1)",
        [&digest],
    );
    let orphan = orphan.expect_err("an arm result without a payload must be refused");
    assert!(
        orphan.to_string().contains("FOREIGN KEY"),
        "the refusal must be the foreign key, not a CHECK: {orphan}"
    );
    drop(db);

    // Driving the same, already terminal order again writes no fourth row.
    let now = world.now();
    world.drive(&id, &mut adapter, now).unwrap();
    assert_eq!(world.shadow_rows(&id).len(), 3);
}

/// The REALISTIC row and the fill ledger describe one execution: the arm whose
/// `headline` flag is set is the arm whose fills became `OrderEvent`s, so its
/// quantity and average price are the ledger's, and the mirrored columns are the
/// ones inside `result_json`.
#[test]
fn headline_arm_matches_the_persisted_fill_events() {
    let mut world = World::new();
    let mut adapter = shadow_adapter();
    let (id, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-headline",
        SHARES,
        None,
        |at| {
            vec![
                regular(at, BID, PRICE, 10_000, Quality::Healthy),
                regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
            ]
        },
    );
    result.unwrap();

    let fills = world.fills(&id);
    assert_eq!(fills.len(), 1, "one point, one fill");
    let (_, ledger_qty, ledger_price, ledger_fee) = fills[0].clone();

    let (filled, avg, fees, pnl, mfe, mae, tier) = world.shadow_mirror(&id, Arm::Realistic);
    assert_eq!(filled, ledger_qty, "the headline quantity is the ledger's");
    assert_eq!(
        avg,
        Some(ledger_price),
        "the headline price is the ledger's"
    );
    // The same charge at two scales: the arm keeps the exact figure at the fee
    // rate scale and the ledger event carries it rounded **up** to the account's
    // money scale, so neither is the other's raw integer and only the sign and
    // the presence of a charge are comparable here.
    assert!(
        fees > 0 && ledger_fee > 0,
        "a simulated fill still pays the §10 schedule on both ledgers"
    );

    // The mirror is the JSON, not a second computation of it.
    let arms = adapter.arms(&id).expect("three arms are recorded");
    let realistic = arms.get(Arm::Realistic);
    assert_eq!(
        (filled, avg, fees, pnl, mfe, mae, tier.as_str()),
        (
            realistic.filled_qty().raw(),
            realistic.avg_fill().map(|price| price.raw()),
            realistic.fees().raw(),
            realistic.pnl().raw(),
            realistic.mfe().raw(),
            realistic.mae().raw(),
            realistic.precision_tier().code(),
        )
    );

    // And only that arm claims the ledger: the other two are counterfactuals.
    for arm in [Arm::Ideal, Arm::Stressed] {
        let (_, other, _, _, _, _, _) = world.shadow_mirror(&id, arm);
        assert_ne!(
            other,
            Some(ledger_price),
            "{} must not price at the headline",
            arm.code()
        );
    }
}

// ── the venue's own account book ────────────────────────────────────────────

/// The venue is the broker in Shadow and books the account itself: it opens
/// one with declared cash (the same cash again changes nothing; other cash, a
/// blank id or negative cash is refused), answers for no account it never
/// opened, and moves the account with its own fills — a working BUY holds its
/// notional at its limit, a fill takes its notional and fee from the cash,
/// puts the shares in the position and opens its lot at revision 1, while a
/// lot with no fill is at 0.
#[test]
fn the_venue_books_its_own_account_from_its_own_fills() {
    let mut adapter = shadow_adapter();
    adapter.open_account(ACCOUNT, money(OPENING)).unwrap();
    assert!(adapter.open_account(ACCOUNT, money(OPENING + 1)).is_err());
    assert!(adapter.open_account(" ", money(1)).is_err());
    assert!(adapter.open_account("KR-ACCT-2", money(-1)).is_err());
    assert!(adapter.account("KR-ACCT-2").is_err(), "never opened");
    let figures = |adapter: &ShadowExecutionAdapter| {
        let book = adapter.account(ACCOUNT).unwrap();
        assert_eq!(book.truth(), Quality::Healthy);
        let snapshot = book.snapshot().clone();
        (
            snapshot.cash_available().raw(),
            snapshot.cash_reserved().raw(),
            snapshot.revision(),
            snapshot.position_revision_of(&LotId::new("lot-int-resting").unwrap()),
            snapshot.position_revision_of(&LotId::new("lot-int-market").unwrap()),
        )
    };
    assert_eq!(figures(&adapter), (OPENING, 0, 0, 0, 0));

    let mut world = World::new();
    let book = |at| vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)];
    let (resting, result) = run_buy(
        &mut world,
        &mut adapter,
        "int-resting",
        SHARES,
        Some(price(900)),
        book,
    );
    result.unwrap();
    assert_eq!(world.order_state(&resting), "ACK");
    assert_eq!(figures(&adapter), (OPENING, SHARES * 900, 0, 0, 0));

    let (market, result) = run_buy(&mut world, &mut adapter, "int-market", SHARES, None, book);
    result.unwrap();
    assert_eq!(world.order_state(&market), "FILLED");
    let (_, filled, paid, fee) = world.fills(&market)[0].clone();
    assert_eq!(
        figures(&adapter),
        (OPENING - filled * paid - fee, SHARES * 900, 1, 0, 1)
    );
    assert_eq!(
        adapter.position(ACCOUNT, &instrument()).unwrap(),
        qty(SHARES)
    );
}

/// A buy that fills above the balance — its notional at the ask was exactly
/// the cash, and the fill paid a fee on top — leaves the account owing: the
/// answer states nothing available and the debt as held, so the next buy is
/// refused at the gate (`INSUFFICIENT_BUYING_POWER`) while the lot still
/// sells.
#[test]
fn an_overdrawn_account_refuses_a_buy_and_still_sells() {
    let mut world = World::new();
    let mut adapter = adapter_with_cash(venue(), SHARES * PRICE);
    let book = |at| vec![regular(at, BID, PRICE, 10_000, Quality::Healthy)];
    let (bought, result) = run_buy(&mut world, &mut adapter, "int-all-in", SHARES, None, book);
    result.unwrap();
    assert_eq!(world.order_state(&bought), "FILLED", "at the boundary");
    let (_, filled, paid, fee) = world.fills(&bought)[0].clone();
    let owed = filled * paid + fee - SHARES * PRICE;
    assert!(owed > 0, "the fill cost more than the cash");
    let answer = adapter.account(ACCOUNT).unwrap();
    assert_eq!(
        (
            answer.snapshot().cash_available().raw(),
            answer.snapshot().cash_reserved().raw()
        ),
        (0, owed)
    );

    let (refused, result) = run_buy(&mut world, &mut adapter, "int-more", 1, None, book);
    result.unwrap();
    assert_eq!(world.order_state(&refused), "REJECTED");
    assert!(
        world
            .events(&refused)
            .iter()
            .any(|event| event.contains("INSUFFICIENT_BUYING_POWER")),
        "{:?}",
        world.events(&refused)
    );

    world.reconcile(&mut adapter);
    // Decided on the lot's one fill, as the venue's book states it.
    let lot = adapter
        .account(ACCOUNT)
        .unwrap()
        .snapshot()
        .position_revision_of(&LotId::new("lot-int-all-in").unwrap());
    assert_eq!(lot, 1);
    let exit = protective_exit(&world, "int-out", "lot-int-all-in", SHARES, lot);
    let tick = tick_of(&mut world, vec![exit], Vec::new());
    let now = world.tick();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    world.pump();
    let now = world.reserve();
    for snapshot in book(now.unix_ns) {
        adapter.observe_market(&instrument(), snapshot).unwrap();
    }
    world.drive("int-out", &mut adapter, now).unwrap();
    assert_eq!(world.order_state("int-out"), "FILLED");
    assert!(
        adapter
            .account(ACCOUNT)
            .unwrap()
            .snapshot()
            .cash_available()
            .raw()
            > 0
    );
}

/// An order the venue filled while execd was down — the answer was given, the
/// process died before recording it — is re-derived by the restarted venue
/// from execd's book, three arms included, exactly as the uninterrupted venue
/// priced them; the reconcile that seals it at execd writes that triple in its
/// own transaction when it goes through the venue (`reconcile_venue`). The
/// plain reconcile, which has no venue to ask, seals the order and writes none.
#[test]
fn an_order_sealed_while_execd_was_down_takes_the_venues_triple_at_its_reconcile() {
    let tape = |at| {
        vec![
            regular(at, BID, PRICE, 10_000, Quality::Healthy),
            regular(at + 1, BID, PRICE, 10_000, Quality::Healthy),
        ]
    };
    let mut twin_world = World::new();
    let mut twin = shadow_adapter();
    let (_, twin_result) = run_buy(&mut twin_world, &mut twin, "int-crash", SHARES, None, tape);
    twin_result.unwrap();
    let expected = twin.arms("int-crash").cloned().unwrap();

    for through_venue in [true, false] {
        let mut world = World::new();
        let mut adapter = shadow_adapter();
        world.reconcile(&mut adapter);
        let revision = world.account_revision();
        let id = world.submit(plan("int-crash", SHARES, None, revision));
        let now = world.reserve();
        for snapshot in tape(now.unix_ns) {
            adapter.observe_market(&instrument(), snapshot).unwrap();
        }
        assert!(
            world
                .execd()
                .drive_execution(&id, &mut adapter, now, CrashPoint::AfterAdapter)
                .is_err()
        );
        assert_eq!(adapter.arms(&id), Some(&expected), "the venue answered");
        world.restart_execd();
        assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
        assert!(world.shadow_rows(&id).is_empty());

        let mut restarted = shadow_adapter();
        for snapshot in tape(now.unix_ns) {
            restarted.observe_market(&instrument(), snapshot).unwrap();
        }
        let at = world.tick();
        for order in world.execd().execution_book().unwrap() {
            restarted.restore_order(&order, at.unix_ns).unwrap();
        }
        assert_eq!(restarted.submitted_at_ns(&id), Some(now.unix_ns));
        assert_eq!(restarted.arms(&id), Some(&expected), "re-derived alike");

        let mut observation = restarted
            .observe(ACCOUNT, &instrument(), at.unix_ns, 1_000_000_000)
            .unwrap();
        observation.observation_id = format!("after-restart:{through_venue}");
        let at = world.tick();
        if through_venue {
            world
                .execd()
                .reconcile_venue(observation, &restarted, at)
                .unwrap();
        } else {
            world.execd().reconcile_execution(observation, at).unwrap();
        }
        world.pump();
        assert_eq!(world.order_state(&id), "FILLED", "{through_venue}");
        if through_venue {
            assert_eq!(world.shadow_rows(&id).len(), 3);
            assert_eq!(
                world.execd().shadow_results().unwrap(),
                vec![expected.clone()]
            );
        } else {
            assert!(world.shadow_rows(&id).is_empty());
        }
    }
}

// ── the US venue ────────────────────────────────────────────────────────────

const US_ACCOUNT: &str = "US-ACCT-1";

fn us() -> AccountKey {
    AccountKey::new(US_ACCOUNT, MarketId::Us).unwrap()
}

fn aapl() -> InstrumentId {
    InstrumentId::new("US:AAPL").unwrap()
}

/// Dollars at cents: the US account's money scale and its prices'.
fn usd(raw: i64) -> Price {
    Price::new(raw, 2).unwrap()
}

/// A US venue on the 2026 US schedule, routing the overseas `order` body.
fn us_venue() -> ShadowVenue {
    let fees = UsCostModel::default_2026().unwrap();
    let versions = ModelVersions::new(
        stock_execution::fill_model::REALISTIC_FILL_RULE_ID,
        fees.version().as_str(),
    )
    .unwrap();
    ShadowVenue::new(
        FeeSchedule::Us(fees),
        stress(),
        versions,
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            60_000_000_000,
        )
        .unwrap(),
        UsOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
        0,
        0,
        SESSION_END_NS,
        1,
    )
    .unwrap()
}

/// The US venue booking the $15,000.00 account, knowing `AAPL` and — when
/// `exchange` — its exchange.
fn us_adapter(exchange: bool) -> ShadowExecutionAdapter {
    let mut adapter = ShadowExecutionAdapter::new(us_venue());
    adapter
        .open_account(US_ACCOUNT, Money::new(1_500_000, 2).unwrap())
        .unwrap();
    adapter
        .declare_symbol(
            &aapl(),
            VenueSymbol::new(MarketId::Us, "AAPL", 0, None).unwrap(),
        )
        .unwrap();
    if exchange {
        adapter.declare_exchange(&aapl(), UsExchange::Nasd).unwrap();
    }
    adapter
}

/// A continuous US point: bid $150.00, ask $150.04, a print at the bid, the
/// impact hints a MARKET order needs.
fn us_regular(at_ns: i64) -> MarketSnapshot {
    MarketSnapshot::new(
        MarketPoint::new(
            at_ns,
            Some(
                QuoteSnapshot::new(
                    usd(15_000),
                    usd(15_004),
                    qty(10_000),
                    qty(10_000),
                    Quality::Healthy,
                )
                .unwrap(),
            ),
            Some(Trade::new(usd(15_000), qty(10_000), TradeOrigin::Tick).unwrap()),
            SessionPhase::Regular,
            None,
            Some(qty(1_000_000)),
            Some(Ppm::new(20_000).unwrap()),
        )
        .unwrap(),
        Quality::Healthy,
    )
}

/// One US plan of `side` on lot `lot`: `limit` `None` is a MARKET order.
fn us_plan(
    intent_id: &str,
    lot: &str,
    side: Side,
    shares: i64,
    limit: Option<Price>,
    reservation: Price,
    revisions: (u64, u64),
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S04").unwrap(),
        pin("S04"),
        Some(LotId::new(lot).unwrap()),
        us(),
        aapl(),
        side,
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
        expected_account_revision: revisions.0,
        expected_position_revision: revisions.1,
        purpose: match side {
            Side::Buy => Purpose::Add,
            Side::Sell => Purpose::ProtectiveExit,
        },
        tif: TimeInForce::Day,
        reservation_price: reservation,
        fee_budget: Money::new(1_000, 2).unwrap(),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    }
}

/// The KIS overseas `order` request (`koreainvestment/open-trading-api`
/// `examples_llm/overseas_stock/order/order.py`, commit `b4e62497`): the path
/// (line 25), the real-environment US TR id of the side (113 buy, 130 sell)
/// and the eleven body keys, every one present (156-168) — `ORD_DVSN` `00`
/// (58), `ORD_SVR_DVSN_CD` `0` (57), a sell's `SLL_TYPE` `00` and a buy's
/// empty (127, 144).
fn overseas_order(tr_id: &str, qty: i64, price: &str, sell_type: &str) -> Value {
    json!({
        "path": "/uapi/overseas-stock/v1/trading/order",
        "method": "POST",
        "tr_id": tr_id,
        "body": {
            "CANO": "SHADOW-BOOK",
            "ACNT_PRDT_CD": "01",
            "OVRS_EXCG_CD": "NASD",
            "PDNO": "AAPL",
            "ORD_QTY": qty.to_string(),
            "OVRS_ORD_UNPR": price,
            "CTAC_TLNO": "",
            "MGCO_APTM_ODNO": "",
            "SLL_TYPE": sell_type,
            "ORD_SVR_DVSN_CD": "0",
            "ORD_DVSN": "00",
        },
    })
}

/// `plan/LIVE.md` LIVE-1, US: the would-submit payload of a US order is the
/// KIS overseas `order` request, key for key — a LIMIT buy on `TTTT1002U` at
/// its limit ($150.10), and a protective MARKET sell on `TTTT1006U` stated as the
/// marketable limit the legacy US runner sends (30 bp below the decision's
/// price, up onto the cent grid: $151.00 → $150.55), since the overseas body
/// has no regular-session market code — while the venue still fills it as
/// the MARKET it is. The US account is its own book, beside the KR one the
/// world opened.
#[test]
fn a_us_order_builds_the_overseas_order_request() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let mut adapter = us_adapter(true);
    world.reconcile_on(&mut adapter, US_ACCOUNT, &aapl());

    let revision = world.account_revision_of(US_ACCOUNT);
    let buy = world.submit(us_plan(
        "us-buy",
        "lot-us",
        Side::Buy,
        SHARES,
        Some(usd(15_010)),
        usd(15_010),
        (revision, 0),
    ));
    let at = world.reserve();
    adapter
        .observe_market(&aapl(), us_regular(at.unix_ns))
        .unwrap();
    world.drive(&buy, &mut adapter, at).unwrap();
    let request = |payload: &str| serde_json::from_str::<Value>(payload).unwrap();
    let (payload, _) = world.payload(&buy).expect("a US buy builds a payload");
    assert_eq!(
        request(&payload),
        overseas_order("TTTT1002U", SHARES, "150.10", "")
    );
    assert_eq!(world.order_state(&buy), "FILLED");

    // The lot the buy opened, sold by a protective MARKET exit.
    world.reconcile_on(&mut adapter, US_ACCOUNT, &aapl());
    let exit = us_plan(
        "us-sell",
        "lot-us",
        Side::Sell,
        SHARES,
        None,
        usd(15_100),
        (
            world.account_revision_of(US_ACCOUNT),
            world.lot_revision_of(US_ACCOUNT, "lot-us"),
        ),
    );
    let tick = tick_on(
        &mut world,
        vec![exit],
        Vec::new(),
        ("run-shadow-us", US_ACCOUNT),
    );
    let now = world.tick();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    world.pump();
    let at = world.reserve();
    adapter
        .observe_market(&aapl(), us_regular(at.unix_ns))
        .unwrap();
    world.drive("us-sell", &mut adapter, at).unwrap();
    let (sell, _) = world
        .payload("us-sell")
        .expect("a US sell builds a payload");
    assert_eq!(
        request(&sell),
        overseas_order("TTTT1006U", SHARES, "150.55", "00")
    );
    assert_eq!(
        world.order_state("us-sell"),
        "FILLED",
        "the venue fills a MARKET"
    );
    // The KR account was never touched: two books.
    assert_eq!(
        adapter.account(US_ACCOUNT).unwrap().snapshot().market(),
        MarketId::Us
    );
}

/// A class share's order body spells its ticker as KIS does: the declared
/// venue symbol `BRK.B` is `PDNO` `BRK/B` (`stock_provider::kis::symbols`,
/// the 2026-10-05 quote probe), on its declared exchange.
#[test]
fn a_us_class_share_order_spells_its_ticker_as_kis_does() {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let mut adapter = ShadowExecutionAdapter::new(us_venue());
    adapter
        .open_account(US_ACCOUNT, Money::new(1_500_000, 2).unwrap())
        .unwrap();
    adapter
        .declare_symbol(
            &aapl(),
            VenueSymbol::new(MarketId::Us, "BRK.B", 0, None).unwrap(),
        )
        .unwrap();
    adapter.declare_exchange(&aapl(), UsExchange::Nyse).unwrap();
    world.reconcile_on(&mut adapter, US_ACCOUNT, &aapl());

    let revision = world.account_revision_of(US_ACCOUNT);
    let buy = world.submit(us_plan(
        "us-brk",
        "lot-brk",
        Side::Buy,
        SHARES,
        Some(usd(15_010)),
        usd(15_010),
        (revision, 0),
    ));
    let at = world.reserve();
    adapter
        .observe_market(&aapl(), us_regular(at.unix_ns))
        .unwrap();
    world.drive(&buy, &mut adapter, at).unwrap();
    let (payload, _) = world.payload(&buy).expect("a US buy builds a payload");
    let request: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(request["body"]["PDNO"], "BRK/B");
    assert_eq!(request["body"]["OVRS_EXCG_CD"], "NYSE");
}

/// What a US payload cannot state is refused, never guessed: a MARKET buy
/// (no regular-session market code), an instrument whose exchange was never
/// declared (no `OVRS_EXCG_CD` from a ticker); a KR venue takes no US
/// exchange, and a venue's routing is its fee schedule's market's. A refused
/// payload writes no would-submit row and leaves the intent to be driven
/// again.
#[test]
fn a_us_payload_that_cannot_be_sourced_is_refused() {
    let open = |world: &mut World| {
        let now = world.tick();
        world
            .runtime()
            .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
            .unwrap();
    };
    let refused = |exchange: bool, limit: Option<Price>| {
        let mut world = World::new();
        open(&mut world);
        let mut adapter = us_adapter(exchange);
        world.reconcile_on(&mut adapter, US_ACCOUNT, &aapl());
        let revision = world.account_revision_of(US_ACCOUNT);
        let id = world.submit(us_plan(
            "us-refused",
            "lot-refused",
            Side::Buy,
            SHARES,
            limit,
            usd(15_004),
            (revision, 0),
        ));
        let at = world.reserve();
        adapter
            .observe_market(&aapl(), us_regular(at.unix_ns))
            .unwrap();
        let result = world.drive(&id, &mut adapter, at);
        assert!(
            matches!(result, Err(HostError::Contract(reason)) if reason.contains("payload")),
            "{result:?}"
        );
        assert!(world.payload(&id).is_none());
        assert_eq!(world.order_state(&id), "PREFLIGHT");
    };
    refused(true, None);
    refused(false, Some(usd(15_004)));

    assert!(
        shadow_adapter()
            .declare_exchange(&aapl(), UsExchange::Nasd)
            .is_err(),
        "a KR venue routes KRX"
    );
    let fees = UsCostModel::default_2026().unwrap();
    let versions = ModelVersions::new(
        stock_execution::fill_model::REALISTIC_FILL_RULE_ID,
        fees.version().as_str(),
    )
    .unwrap();
    assert!(
        ShadowVenue::new(
            FeeSchedule::Us(fees),
            stress(),
            versions,
            StaleThresholds::new(
                WARN_TIER_NS,
                ENTRY_BLOCK_TIER_NS,
                ESCALATE_TIER_NS,
                60_000_000_000,
            )
            .unwrap(),
            KrOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
            0,
            0,
            SESSION_END_NS,
            1,
        )
        .is_err(),
        "a US venue cannot route the KR body"
    );
}
