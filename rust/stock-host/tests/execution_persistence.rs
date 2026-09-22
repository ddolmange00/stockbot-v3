//! Durable execution composition — the eight Acceptance invariants of
//! `plan/impl/IMP-40-LIFECYCLE.md`, exercised through the public `HostService`
//! seam only.
//!
//! The two processes are in-process `HostService` instances over one directory:
//! the runtime owns `runtime.sqlite` (capital, reservations, lots) and execd
//! owns `execution.sqlite` (orders, fills, broker reconciliation). Frames move
//! between them exactly as the transport would, so a test never reaches into a
//! writer that does not own the row it is asserting on.
//!
//! The adapter is scripted rather than networked: `ExecutionAdapter` has no
//! submit method at all, so a test states the broker's answers (fills, lost
//! acks, duplicate responses) as data.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use rusqlite::Connection;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::sqlite::LeasePolicy;
use stock_domain::time::OrderingKey;
use stock_execution::{
    AccountKey, BrokerSnapshot, CapitalAccountSnapshot, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS,
    InstrumentStatus, IntentId, LotId, MarketState, OrderEvent, OrderIntent, OrderRecord,
    PreflightQuote, StaleThresholds, StrategyId, StrategyIntent, TimeInForce, WARN_TIER_NS,
};
use stock_host::execution::{
    CrashPoint, ExecutionAdapter, ExecutionPlan, IntentHandoff, ObservationScope, ObservedFill,
    ObservedOrder, PreflightInput, ReconcileObservation,
};
use stock_host::service::{HostError, HostService, Request, Time};
use stock_position::OrderId;
use stock_position::{FillId, KillState, Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};

// ── fixtures ────────────────────────────────────────────────────────────────

const BASE_NS: i64 = 1_700_000_000_000_000_000;
const ACCOUNT_KR: &str = "KR-ACCT-1";
const ACCOUNT_US: &str = "US-ACCT-1";
const OPENING: i64 = 10_000_000;
const PRICE: i64 = 1_000;
const FEE: i64 = 50;

fn at(step: i64) -> Time {
    Time {
        monotonic_ns: step,
        unix_ns: BASE_NS + step,
    }
}

fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000_000, 100_000, 5_000).unwrap()
}

fn kr() -> AccountKey {
    AccountKey::new(ACCOUNT_KR, MarketId::Kr).unwrap()
}

fn us() -> AccountKey {
    AccountKey::new(ACCOUNT_US, MarketId::Us).unwrap()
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

/// The upstream decision prefix an execution plan must carry: facts, candidate,
/// scenario and the entry/PM intent, and deliberately nothing after it.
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

/// One strategy intent, one broker order. Every axis a durable row later quotes
/// (lot, pin, provenance, ordering) enters here and is never re-supplied.
#[allow(clippy::too_many_arguments)]
fn plan(
    strategy: &str,
    intent_id: &str,
    lot: &str,
    account: &AccountKey,
    side: Side,
    shares: i64,
    purpose: Purpose,
    account_revision: u64,
    position_revision: u64,
    seq: u64,
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new(strategy).unwrap(),
        pin(strategy),
        Some(LotId::new(lot).unwrap()),
        account.clone(),
        instrument(),
        side,
        qty(shares),
        None,
        ordering(seq),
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
        expected_position_revision: position_revision,
        purpose,
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE),
        decision: decision(intent_id),
    }
}

// ── scripted adapter ────────────────────────────────────────────────────────

/// Broker answers as data. `simulate` returns the scripted response for this
/// call, so a lost ack, an ambiguous submit and a duplicate response are all
/// stated rather than timed.
struct ScriptAdapter {
    position_revision: u64,
    kill: KillState,
    account_truth: Quality,
    responses: Vec<Result<Vec<OrderEvent>, String>>,
    calls: usize,
    payloads: usize,
}

impl ScriptAdapter {
    fn new(responses: Vec<Result<Vec<OrderEvent>, String>>) -> Self {
        Self {
            position_revision: 0,
            kill: KillState::Clear,
            account_truth: Quality::Healthy,
            responses,
            calls: 0,
            payloads: 0,
        }
    }

    /// A single full fill of the whole order.
    fn filling(fill: &str) -> Self {
        Self::new(vec![Ok(vec![
            OrderEvent::Ack,
            OrderEvent::Fill {
                fill_id: FillId::new(fill).unwrap(),
                qty: qty(0),
                price: price(PRICE),
                fee: money(FEE),
            },
        ])])
    }
}

impl ExecutionAdapter for ScriptAdapter {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> Result<PreflightInput, String> {
        // `IntentHandoff::account` is crate-private, so the market comes from
        // the plan's own first intent — the same value the handoff quotes.
        let account = CapitalAccountSnapshot::new(
            handoff.order.account_id(),
            handoff.plan.intents[0].account().market(),
            money(OPENING),
            money(0),
            0,
            self.position_revision,
        )
        .map_err(|deny| deny.to_string())?;
        Ok(PreflightInput {
            broker: BrokerSnapshot::new(
                self.account_truth,
                true,
                true,
                InstrumentStatus::Tradable,
                1,
                now_ns,
            )
            .map_err(|deny| deny.to_string())?,
            market: MarketState::new(
                Quality::Healthy,
                now_ns,
                self.kill,
                StaleThresholds::new(
                    WARN_TIER_NS,
                    ENTRY_BLOCK_TIER_NS,
                    ESCALATE_TIER_NS,
                    60_000_000_000,
                )
                .map_err(|deny| deny.to_string())?,
            ),
            quote: Some(
                PreflightQuote::new(
                    price(PRICE - 1),
                    price(PRICE),
                    qty(10_000),
                    qty(10_000),
                    now_ns,
                    Quality::Healthy,
                )
                .map_err(|deny| deny.to_string())?,
            ),
            account,
        })
    }

    fn build_payload(&mut self, order: &OrderIntent) -> Result<serde_json::Value, String> {
        self.payloads += 1;
        Ok(serde_json::json!({
            "intent_id": order.intent_id(),
            "side": order.side().code(),
            "qty_raw": order.qty().raw(),
        }))
    }

    fn simulate(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        let index = self.calls.min(self.responses.len() - 1);
        self.calls += 1;
        let response = self.responses[index].clone();
        response.map(|events| {
            events
                .into_iter()
                .map(|event| match event {
                    // A zero quantity means "the whole submitted order".
                    OrderEvent::Fill {
                        fill_id,
                        qty: shares,
                        price,
                        fee,
                    } if shares.raw() == 0 => OrderEvent::Fill {
                        fill_id,
                        qty: order.remaining(),
                        price,
                        fee,
                    },
                    other => other,
                })
                .collect()
        })
    }
}

// ── the two-process world ───────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-exec-{}-{}",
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

/// Field order is load-bearing: struct fields drop in declaration order, so the
/// two hosts must release their SQLite files and directory lock before `Temp`
/// removes the directory.
struct World {
    runtime: Option<HostService>,
    execd: Option<HostService>,
    step: i64,
    observations: u32,
    dir: Temp,
}

impl World {
    fn new() -> Self {
        let dir = Temp::new();
        let mut world = Self {
            runtime: None,
            execd: None,
            step: 0,
            observations: 0,
            dir,
        };
        world.open_runtime();
        world.open_execd();
        world.connect();
        world
    }

    fn tick(&mut self) -> Time {
        self.step += 1;
        at(self.step)
    }

    fn now(&self) -> Time {
        at(self.step)
    }

    fn open_runtime(&mut self) {
        assert!(self.runtime.is_none());
        let now = self.tick();
        self.runtime = Some(
            HostService::open(
                &self.dir.0,
                K::Runtime,
                "exec-session",
                now,
                policy(),
                8_000,
            )
            .unwrap(),
        );
    }

    fn open_execd(&mut self) {
        assert!(self.execd.is_none());
        let now = self.tick();
        self.execd = Some(
            HostService::open(&self.dir.0, K::Execd, "exec-session", now, policy(), 8_000).unwrap(),
        );
    }

    fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().unwrap()
    }

    fn execd(&mut self) -> &mut HostService {
        self.execd.as_mut().unwrap()
    }

    fn connect(&mut self) {
        let now = self.tick();
        let hello_runtime = self.runtime().begin_connection(now).unwrap();
        let hello_execd = self.execd().begin_connection(now).unwrap();
        self.runtime().receive_frame(hello_execd, now).unwrap();
        self.execd().receive_frame(hello_runtime, now).unwrap();
    }

    /// Moves every committed frame in both directions until both outboxes are
    /// empty, acknowledging exactly what the consumer committed.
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

    fn initialize(&mut self, account: &AccountKey) {
        let now = self.tick();
        self.runtime()
            .initialize_execution_account(account, money(OPENING), now)
            .unwrap();
    }

    fn restart_runtime(&mut self) {
        drop(self.runtime.take());
        self.open_runtime();
        self.connect();
    }

    fn restart_execd(&mut self) {
        drop(self.execd.take());
        self.open_execd();
        self.connect();
    }

    /// Broker truth for one account/instrument, as execd observed it.
    fn observation(
        &mut self,
        account: &str,
        held: i64,
        orders: Vec<ObservedOrder>,
    ) -> ReconcileObservation {
        let now = self.now();
        self.observations += 1;
        ReconcileObservation {
            observation_id: format!("obs-{:04}", self.observations),
            account_id: account.to_string(),
            instrument_id: instrument(),
            observed_at_ns: now.unix_ns,
            valid_until_ns: now.unix_ns + 1_000_000_000,
            position_qty: Some(qty(held)),
            orders,
            scope: ObservationScope::AllOrders,
        }
    }

    /// Reconciles, then hands the resulting truth to the runtime — the only way
    /// a new-risk reservation ever becomes admissible.
    fn reconcile(&mut self, account: &str, held: i64, orders: Vec<ObservedOrder>) {
        self.reconcile_scoped(account, held, orders, ObservationScope::AllOrders);
    }

    /// Same handoff, with the broker stating what its listing enumerated.
    fn reconcile_scoped(
        &mut self,
        account: &str,
        held: i64,
        orders: Vec<ObservedOrder>,
        scope: ObservationScope,
    ) {
        let mut observation = self.observation(account, held, orders);
        observation.scope = scope;
        let now = self.tick();
        self.execd().reconcile_execution(observation, now).unwrap();
        self.pump();
    }

    /// The broker agreeing with execd's own durable record, order for order and
    /// fill for fill. Anything the local book does not yet know is stated by a
    /// hand-built observation instead.
    fn mirror(&self) -> Vec<ObservedOrder> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare("SELECT intent_id,record_json FROM execution_intents ORDER BY intent_id")
            .unwrap();
        let records: Vec<(String, OrderRecord)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    serde_json::from_str(&r.get::<_, String>(1)?).unwrap(),
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        records
            .into_iter()
            .filter(|(_, record)| {
                !matches!(record.state(), OrderState::Intent | OrderState::Preflight)
            })
            .map(|(intent, record)| ObservedOrder {
                intent_id: intent.clone(),
                broker_order_id: record.order_id().cloned().unwrap(),
                state: record.state(),
                cumulative_filled: record.cumulative_filled(),
                cancelled: record.cancelled(),
                avg_fill_price: record.avg_fill_price(),
                fills: self.persisted_fills(&intent),
            })
            .collect()
    }

    fn persisted_fills(&self, intent: &str) -> Vec<ObservedFill> {
        let db = self.db(K::Execd);
        let mut stmt = db
            .prepare(
                "SELECT broker_fill_id,qty_raw,price_raw,fee_raw FROM fills \
                 WHERE order_id=?1 ORDER BY broker_fill_id",
            )
            .unwrap();
        stmt.query_map([intent], |r| {
            Ok(ObservedFill {
                fill_id: FillId::new(r.get::<_, String>(0)?).unwrap(),
                qty: qty(r.get(1)?),
                price: price(r.get(2)?),
                fee: money(r.get(3)?),
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn broker_order_id(&self, intent: &str) -> OrderId {
        OrderId::new(
            self.db(K::Execd)
                .query_row(
                    "SELECT broker_order_id FROM orders WHERE order_id=?1",
                    [intent],
                    |r| r.get::<_, String>(0),
                )
                .unwrap(),
        )
        .unwrap()
    }

    fn account_revision(&self, account: &str) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT revision FROM execution_accounts WHERE account_id=?1",
                [account],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
    }

    fn submit(&mut self, plan: ExecutionPlan) -> Result<String, HostError> {
        let now = self.tick();
        self.runtime()
            .submit_execution_plan(plan, ExecutionMode::Shadow, now, CrashPoint::None)
    }

    fn drive(&mut self, intent: &str, adapter: &mut ScriptAdapter) -> Result<(), HostError> {
        let now = self.tick();
        self.execd()
            .drive_execution(intent, adapter, now, CrashPoint::None)
    }

    /// The whole happy path for one BUY: reconcile, reserve, hand off, drive,
    /// deliver every execution event back to the runtime.
    fn buy(
        &mut self,
        strategy: &str,
        intent: &str,
        lot: &str,
        shares: i64,
        adapter: &mut ScriptAdapter,
        seq: u64,
    ) -> String {
        let held = self.local_qty();
        let orders = self.mirror();
        self.reconcile(ACCOUNT_KR, held, orders);
        let revision = self.account_revision(ACCOUNT_KR);
        let plan = plan(
            strategy,
            intent,
            lot,
            &kr(),
            Side::Buy,
            shares,
            Purpose::Add,
            revision,
            adapter.position_revision,
            seq,
        );
        let id = self.submit(plan).unwrap();
        self.pump();
        self.drive(&id, adapter).unwrap();
        self.pump();
        id
    }

    fn local_qty(&self) -> i64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1",
                [ACCOUNT_KR],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Everything conservation reads, straight from the runtime's account row.
    fn account(&self, account: &str) -> Accounting {
        self.db(K::Runtime)
            .query_row(
                "SELECT opening_raw,cash_raw,reserved_raw,deployed_raw,fees_raw,realized_pnl_raw \
                 FROM execution_accounts WHERE account_id=?1",
                [account],
                |r| {
                    Ok(Accounting {
                        opening: r.get(0)?,
                        cash: r.get(1)?,
                        reserved: r.get(2)?,
                        deployed: r.get(3)?,
                        fees: r.get(4)?,
                        realized_pnl: r.get(5)?,
                    })
                },
            )
            .unwrap()
    }

    /// The economic projection two runs must agree on. Deliberately excludes
    /// revisions and saga labels: a crash run reaches the same book through
    /// more transitions, and it is the book that must be identical.
    fn projection(&self) -> BTreeMap<String, String> {
        let mut rows = BTreeMap::new();
        let runtime = self.db(K::Runtime);
        let execd = self.db(K::Execd);
        let account = self.account(ACCOUNT_KR);
        rows.insert("account".into(), format!("{account:?}"));
        let mut positions = runtime
            .prepare(
                "SELECT position_id,qty_raw,avg_price_raw,management_owner_strategy,\
                 strategy_package_id,package_hash,package_version,originating_scenario_id,\
                 originating_scenario_revision,position_policy_version,entry_decision_id \
                 FROM open_positions ORDER BY position_id",
            )
            .unwrap();
        let positions: Vec<String> = positions
            .query_map([], |r| {
                Ok(format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.insert("positions".into(), positions.join("\n"));
        let mut fills = execd
            .prepare(
                "SELECT broker_fill_id,order_id,side,qty_raw,price_raw,fee_raw \
                 FROM fills ORDER BY broker_fill_id",
            )
            .unwrap();
        let fills: Vec<String> = fills
            .query_map([], |r| {
                Ok(format!(
                    "{}|{}|{}|{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.insert("fills".into(), fills.join("\n"));
        let mut orders = execd
            .prepare("SELECT order_id,state,filled_qty_raw FROM orders ORDER BY order_id")
            .unwrap();
        let orders: Vec<String> = orders
            .query_map([], |r| {
                Ok(format!(
                    "{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.insert("orders".into(), orders.join("\n"));
        rows
    }

    fn count(&self, kind: K, sql: &str) -> i64 {
        self.db(kind).query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// The eight frozen pin axes of every open lot, lot by lot.
    fn pins(&self) -> Vec<String> {
        let db = self.db(K::Runtime);
        let mut stmt = db
            .prepare(
                "SELECT position_id,management_owner_strategy,strategy_package_id,package_hash,\
                 package_version,originating_scenario_id,originating_scenario_revision,\
                 position_policy_version,entry_decision_id FROM open_positions ORDER BY position_id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok(format!(
                "{}|{}|{}|{}|{}|{}|{}|{}|{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn order_state(&self, intent: &str) -> String {
        self.db(K::Execd)
            .query_row(
                "SELECT state FROM orders WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn intake(&mut self, intent: &str, event_id: &str, event: OrderEvent) {
        let now = self.tick();
        self.execd()
            .intake_execution(event_id, intent, event, now, CrashPoint::None)
            .unwrap();
        self.pump();
    }

    /// The account-scoped kill latch the runtime reads before any new risk.
    fn engage_kill(&mut self) {
        self.db(K::Runtime)
            .execute(
                "INSERT INTO kill_switch VALUES (?1,1,'test kill',0,'test')",
                [ACCOUNT_KR],
            )
            .unwrap();
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Accounting {
    opening: i64,
    cash: i64,
    reserved: i64,
    deployed: i64,
    fees: i64,
    realized_pnl: i64,
}

impl Accounting {
    /// `IMP-40` §8: nothing is created or destroyed by an execution event.
    fn conserved(&self) -> bool {
        self.opening == self.cash + self.reserved + self.deployed + self.fees - self.realized_pnl
    }
}

// ── 1. conservation ─────────────────────────────────────────────────────────

#[test]
fn reserve_fill_and_release_conserve_account_capital_end_to_end() {
    let mut world = World::new();
    world.initialize(&kr());
    let opening = world.account(ACCOUNT_KR);
    assert_eq!(opening.cash, OPENING);
    assert!(opening.conserved());

    let mut adapter = ScriptAdapter::filling("F-1");
    let intent = world.buy("W01", "i-buy-1", "lot-1", 10, &mut adapter, 10);
    assert_eq!(adapter.payloads, 1);

    let after = world.account(ACCOUNT_KR);
    assert!(after.conserved(), "{after:?}");
    // Ten shares at 1_000 with a 50 fee budget: the deployed cost basis and the
    // accrued fee are exactly what left cash, and nothing stays reserved.
    assert_eq!(after.deployed, 10 * PRICE);
    assert_eq!(after.fees, FEE);
    assert_eq!(after.reserved, 0);
    assert_eq!(after.cash, OPENING - 10 * PRICE - FEE);

    let state: String = world
        .db(K::Execd)
        .query_row(
            "SELECT state FROM orders WHERE order_id=?1",
            [&intent],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "FILLED");
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE state NOT IN \
             ('REJECT','COMMITTED','RELEASED','EXPIRED')"
        ),
        0
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM pending_buys"),
        0
    );
}

// ── 2. duplicate order 0 ────────────────────────────────────────────────────

#[test]
fn a_repeated_intent_and_a_replayed_frame_never_become_a_second_order() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let request = plan(
        "W01",
        "i-dup",
        "lot-1",
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        revision,
        0,
        10,
    );

    let first = world.submit(request.clone()).unwrap();
    let reserved = world.account(ACCOUNT_KR).reserved;
    assert_eq!(reserved, 10 * PRICE + FEE);
    // The same intent submitted again is the same durable request, not a second
    // reservation and not a second outbox frame.
    let second = world.submit(request).unwrap();
    assert_eq!(first, second);
    assert_eq!(world.account(ACCOUNT_KR).reserved, reserved);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_intents"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM capital_reservations"),
        1
    );

    let now = world.tick();
    let frames = world.runtime().replay(now).unwrap();
    assert_eq!(frames.len(), 1);
    let frame = frames[0].clone();
    let ack = world
        .execd()
        .receive_frame(frame.clone(), now)
        .unwrap()
        .unwrap();
    // An ack-loss retry of the very same frame must not admit the intent twice.
    world.execd().receive_frame(frame, now).unwrap();
    world.runtime().receive_frame(ack, now).unwrap();
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM idempotency_keys WHERE scope='ORDER'"
        ),
        1
    );

    // Reusing the intent id for different facts is refused, not merged.
    let conflicting = plan(
        "W01",
        "i-dup",
        "lot-1",
        &kr(),
        Side::Buy,
        11,
        Purpose::Add,
        revision,
        0,
        10,
    );
    assert!(world.submit(conflicting).is_err());
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        1
    );
}

// ── 3. duplicate fill accounting 0 ──────────────────────────────────────────

#[test]
fn a_replayed_broker_fill_moves_nothing_and_a_contradicting_one_is_refused() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-fill",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();

    let after_first = world.account(ACCOUNT_KR);
    assert_eq!(after_first.deployed, 4 * PRICE);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_events"),
        1
    );

    // Same fill id, same facts, a different event id: one accounting.
    let now = world.tick();
    world
        .execd()
        .intake_execution(
            "replayed-fill",
            &id,
            OrderEvent::Fill {
                fill_id: FillId::new("F-1").unwrap(),
                qty: qty(4),
                price: price(PRICE),
                fee: money(20),
            },
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.account(ACCOUNT_KR), after_first);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_events"),
        1
    );
    assert_eq!(world.local_qty(), 4);

    // Same fill id, different facts: refused outright, with the durable fill
    // untouched. A fill identity that contradicts the ledger is not a retry.
    let now = world.tick();
    let conflict = world.execd().intake_execution(
        "conflicting-fill",
        &id,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(9),
            price: price(PRICE),
            fee: money(20),
        },
        now,
        CrashPoint::None,
    );
    assert!(conflict.is_err());
    assert!(world.execd().snapshot().fenced);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"),
        4,
        "the stored fill facts must stay the ones the broker first reported"
    );
    assert_eq!(world.account(ACCOUNT_KR), after_first);
}

// ── 4. restart continuous semantics ─────────────────────────────────────────

/// Drives one BUY to convergence with `fault` injected, restarting whichever
/// process the injection killed, and returns the economic projection.
fn converge(fault: CrashPoint) -> (bool, BTreeMap<String, String>) {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    // One request, retried verbatim. A retry that rebuilt the plan against the
    // revision it finds after the crash would be a *different* durable request,
    // and the receipt guard refuses that rather than reserving twice.
    let request = plan(
        "W01",
        "i-crash",
        "lot-1",
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        world.account_revision(ACCOUNT_KR),
        0,
        10,
    );
    let now = world.tick();
    let submitted =
        world
            .runtime()
            .submit_execution_plan(request.clone(), ExecutionMode::Shadow, now, fault);
    let mut crashed = submitted.is_err();
    if submitted.is_err() {
        // A rolled-back admission leaves no reservation and no handoff, and a
        // restarted runtime must re-establish broker truth before new risk.
        world.restart_runtime();
        world.reconcile(ACCOUNT_KR, 0, Vec::new());
        let now = world.tick();
        world
            .runtime()
            .submit_execution_plan(request, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
    }
    world.pump();

    let mut adapter = ScriptAdapter::filling("F-1");
    let now = world.tick();
    if world
        .execd()
        .drive_execution("i-crash", &mut adapter, now, fault)
        .is_err()
    {
        crashed = true;
        world.restart_execd();
        let now = world.tick();
        // Never a blind re-fire: a restarted order at an unresolved adapter
        // boundary only leaves UNKNOWN_RECOVERY through reconciliation.
        world
            .execd()
            .drive_execution("i-crash", &mut adapter, now, CrashPoint::None)
            .unwrap();
    }
    world.pump();

    // Broker truth: one order, received once, filled once.
    let observed = ObservedOrder {
        intent_id: "i-crash".into(),
        broker_order_id: world.broker_order_id("i-crash"),
        state: OrderState::Filled,
        cumulative_filled: qty(10),
        cancelled: qty(0),
        avg_fill_price: Some(price(PRICE)),
        fills: vec![ObservedFill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        }],
    };
    world.reconcile(ACCOUNT_KR, 10, vec![observed]);

    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{fault:?}: {account:?}");
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM orders"),
        1,
        "{fault:?}"
    );
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM fills"),
        1,
        "{fault:?}"
    );
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM execution_would_submits"),
        1,
        "{fault:?}"
    );
    assert_eq!(world.local_qty(), 10, "{fault:?}");
    let projection = world.projection();
    // The comparison below is only worth making if the projection is populated.
    assert!(projection["positions"].contains("lot-1"), "{fault:?}");
    assert!(projection["fills"].contains("F-1"), "{fault:?}");
    assert!(projection["orders"].contains("FILLED"), "{fault:?}");
    (crashed, projection)
}

#[test]
fn a_crash_at_every_injected_boundary_replays_into_the_same_book() {
    let (crashed, baseline) = converge(CrashPoint::None);
    assert!(!crashed, "the uninjected run must not fault");
    for fault in [
        CrashPoint::BeforeCommit,
        CrashPoint::AfterReservation,
        CrashPoint::AfterIntent,
        CrashPoint::BeforeAdapter,
        CrashPoint::AfterAdapter,
        CrashPoint::AfterEvent,
    ] {
        let (crashed, projection) = converge(fault);
        assert!(crashed, "{fault:?} never fired");
        assert_eq!(projection, baseline, "{fault:?} diverged from a clean run");
    }
}

// ── 5. position pin stable ──────────────────────────────────────────────────

#[test]
fn a_lots_pin_survives_partial_fills_and_a_restart_of_both_processes() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-pin",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let first = world.pins();
    assert_eq!(first.len(), 1);
    assert!(first[0].contains("W01"), "{first:?}");

    world.restart_runtime();
    world.restart_execd();
    world.intake(
        &id,
        "second-fill",
        OrderEvent::Fill {
            fill_id: FillId::new("F-2").unwrap(),
            qty: qty(6),
            price: price(PRICE + 100),
            fee: money(30),
        },
    );

    assert_eq!(world.local_qty(), 10);
    // Quantity and average cost move; the eight pin axes do not.
    assert_eq!(world.pins(), first);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM strategy_instance_ownership \
             WHERE management_owner_strategy='W01'"
        ),
        1
    );
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
}

// ── 6. KR/US account cross-reference 0 ──────────────────────────────────────

#[test]
fn a_kr_intent_can_never_touch_the_us_accounts_capital() {
    let mut world = World::new();
    world.initialize(&kr());
    world.initialize(&us());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let before = world.account(ACCOUNT_US);
    let revision = world.account_revision(ACCOUNT_KR);

    // The US account id carried on a KR-market key: durable admission reads the
    // row the id names and refuses the scope instead of reserving there.
    let foreign = AccountKey::new(ACCOUNT_US, MarketId::Kr).unwrap();
    let error = world
        .submit(plan(
            "W01",
            "i-cross",
            "lot-1",
            &foreign,
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("capital account scope, scale or revision mismatch"),
        "{error}"
    );
    assert_eq!(world.account(ACCOUNT_US), before);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE account_id='US-ACCT-1'"
        ),
        0
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        0
    );
    assert!(world.account(ACCOUNT_KR).conserved());

    // The same fence catches a stale account revision.
    world.restart_runtime();
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let stale = world.account_revision(ACCOUNT_KR) + 1;
    let error = world
        .submit(plan(
            "W01",
            "i-stale-rev",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            stale,
            0,
            10,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("capital account scope, scale or revision mismatch"),
        "{error}"
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        0
    );
}

// ── 7. broker write import in runtime 0 ─────────────────────────────────────

#[test]
fn neither_service_consumes_the_other_sides_execution_messages() {
    // A donor pair produces real, committed frames of each class; each frame is
    // then offered to the service that must never consume it.
    let mut donor = World::new();
    donor.initialize(&kr());
    donor.reconcile(ACCOUNT_KR, 0, Vec::new());
    let now = donor.tick();
    donor
        .runtime()
        .request(
            Request::Reconcile {
                request_id: "donor-request".into(),
            },
            now,
        )
        .unwrap();
    let revision = donor.account_revision(ACCOUNT_KR);
    let id = donor
        .submit(plan(
            "W01",
            "i-owner",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    let now = donor.tick();
    let runtime_frames = donor.runtime().replay(now).unwrap();
    assert_eq!(runtime_frames.len(), 2, "reconcile request and intent");
    donor.pump();
    let mut adapter = ScriptAdapter::filling("F-1");
    let now = donor.tick();
    donor
        .execd()
        .drive_execution(&id, &mut adapter, now, CrashPoint::None)
        .unwrap();
    let now = donor.tick();
    let execd_frames = donor.execd().replay(now).unwrap();
    assert!(execd_frames.len() > 1, "broker truth and execution updates");

    for frame in runtime_frames {
        let mut world = World::new();
        let now = world.tick();
        let error = world
            .runtime()
            .receive_frame(frame, now)
            .expect_err("the runtime consumed a reconcile request or an intent");
        assert!(
            format!("{error}").contains("addressed to the other service"),
            "{error}"
        );
        assert_eq!(
            world.count(K::Runtime, "SELECT count(*) FROM execution_intents"),
            0
        );
        assert_eq!(
            world.count(K::Runtime, "SELECT count(*) FROM idempotency_keys"),
            0
        );
    }
    for frame in execd_frames {
        let mut world = World::new();
        let now = world.tick();
        let error = world
            .execd()
            .receive_frame(frame, now)
            .expect_err("execd consumed an execution update or broker truth");
        assert!(
            format!("{error}").contains("addressed to the other service"),
            "{error}"
        );
        assert_eq!(
            world.count(K::Execd, "SELECT count(*) FROM execution_events"),
            0
        );
        assert_eq!(
            world.count(K::Execd, "SELECT count(*) FROM execution_truth"),
            0
        );
    }
}

// ── 8. UnknownRecovery blind retry 0 ────────────────────────────────────────

#[test]
fn an_ambiguous_submit_never_fires_again_and_only_reconcile_resolves_it() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-unknown",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();

    // The broker's answer never arrived.
    let mut adapter = ScriptAdapter::new(vec![Err("connection reset before ack".into())]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let broker_order = world.broker_order_id(&id);

    // Every retry shape: driving again, and a plain ack from a reconnected
    // stream. Neither may build a payload, submit, or move the order.
    world.drive(&id, &mut adapter).unwrap();
    assert_eq!(
        adapter.payloads, 1,
        "a second would-submit payload was built"
    );
    assert_eq!(adapter.calls, 1, "the adapter was asked to act again");
    let now = world.tick();
    assert!(
        world
            .execd()
            .intake_execution("late-ack", &id, OrderEvent::Ack, now, CrashPoint::None)
            .is_err()
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_would_submits WHERE real_submit_count=0"
        ),
        1
    );
    assert_eq!(world.broker_order_id(&id), broker_order);
    assert!(world.account(ACCOUNT_KR).conserved());

    // Broker truth — and only broker truth — resolves it.
    let observed = ObservedOrder {
        intent_id: id.clone(),
        broker_order_id: broker_order,
        state: OrderState::Filled,
        cumulative_filled: qty(10),
        cancelled: qty(0),
        avg_fill_price: Some(price(PRICE)),
        fills: vec![ObservedFill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        }],
    };
    world.reconcile(ACCOUNT_KR, 10, vec![observed]);
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(world.local_qty(), 10);
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(account.reserved, 0);
    assert_eq!(account.deployed, 10 * PRICE);
}

// ── §13 cancel semantics ────────────────────────────────────────────────────

#[test]
fn a_cancel_request_releases_nothing_until_the_broker_confirms_it() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-cancel",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let partial = world.account(ACCOUNT_KR);
    assert_eq!(partial.deployed, 4 * PRICE);
    // Six unfilled shares plus the fee budget stay locked.
    assert_eq!(partial.reserved, 6 * PRICE + FEE);

    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    assert_eq!(
        world.account(ACCOUNT_KR).reserved,
        partial.reserved,
        "a cancel request is not a broker confirmation"
    );

    world.intake(
        &id,
        "cancel-ack",
        OrderEvent::CancelAck {
            cancelled_qty: qty(6),
        },
    );
    assert_eq!(world.order_state(&id), "CANCELLED");
    let settled = world.account(ACCOUNT_KR);
    assert_eq!(settled.reserved, 0);
    assert_eq!(settled.deployed, 4 * PRICE);
    assert_eq!(settled.fees, 20);
    assert_eq!(settled.cash, OPENING - 4 * PRICE - 20);
    assert!(settled.conserved(), "{settled:?}");
}

// ── §17 kill and staleness ──────────────────────────────────────────────────

#[test]
fn a_kill_or_stale_truth_blocks_new_risk_while_a_protective_exit_still_reserves() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);

    // Execution events invalidate broker truth, so the next entry is refused on
    // staleness alone — before any kill is engaged.
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-stale",
            "lot-2",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            20,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );

    world.restart_runtime();
    world.engage_kill();
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-killed",
            "lot-3",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            30,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM open_orders WHERE state='INTENT'"
        ),
        0
    );

    // The protective exit of the lot we do own is blocked by neither gate.
    world.restart_runtime();
    let revision = world.account_revision(ACCOUNT_KR);
    let exit = world
        .submit(plan(
            "W01",
            "i-protect",
            "lot-1",
            &kr(),
            Side::Sell,
            10,
            Purpose::ProtectiveExit,
            revision,
            0,
            40,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::filling("F-2");
    adapter.kill = KillState::Engaged;
    adapter.account_truth = Quality::Degraded;
    world.drive(&exit, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state(&exit), "FILLED");
    assert_eq!(world.local_qty(), 0);
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(account.deployed, 0);
}

#[test]
fn a_broker_answer_that_contradicts_a_settled_order_is_never_adopted() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    let id = world.buy("W01", "i-sealed", "lot-1", 10, &mut adapter, 10);
    let before = world.account(ACCOUNT_KR);

    // The order is FILLED with every share named. An answer that restates it
    // is already reconciled; an answer that says something else is a divergence
    // and may not be written over broker facts we hold.
    let contradiction = world.observation(
        ACCOUNT_KR,
        7,
        vec![ObservedOrder {
            intent_id: id.clone(),
            broker_order_id: world.broker_order_id(&id),
            state: OrderState::Filled,
            cumulative_filled: qty(7),
            cancelled: qty(0),
            avg_fill_price: Some(price(PRICE)),
            fills: vec![ObservedFill {
                fill_id: FillId::new("F-9").unwrap(),
                qty: qty(7),
                price: price(PRICE),
                fee: money(FEE),
            }],
        }],
    );
    let now = world.tick();
    assert!(
        world
            .execd()
            .reconcile_execution(contradiction, now)
            .is_err(),
        "a contradicting restatement was accepted"
    );
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"), 10);
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        0,
        "a divergent observation must not leave broker truth matched"
    );
    assert_eq!(world.account(ACCOUNT_KR), before);
    assert_eq!(world.local_qty(), 10);
}

// ── observation scope: absence is judged by what the broker enumerated ──────

/// A routine KIS open-order listing never shows a filled order again. Under
/// `OpenOrders` that absence is the expected truth and new risk stays
/// admissible; under `AllOrders` the same absence is the broker forgetting an
/// order and blocks new risk; under `Partial` nothing is ever judged matched.
#[test]
fn a_sealed_orders_absence_is_matched_only_under_an_open_order_listing() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);
    let held = world.local_qty();

    // The broker lists working orders only: the sealed fill is absent, and that
    // is exactly what a sealed order looks like there.
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, vec![], ObservationScope::OpenOrders);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_reconcile WHERE state='MATCHED' AND resolved_at_ns IS NOT NULL AND detail LIKE '%absent from an open-order listing%'"
        ),
        1,
        "the absence is recorded as an expected, resolved match"
    );
    // Both ledgers must agree on the aggregate truth (GPT-0055): execd's
    // account-level verdict and the runtime's stored truth are one answer.
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_reconcile WHERE order_id IS NULL AND state='DIVERGED_UNKNOWN'"
        ),
        0,
        "execd must not call the broker position divergent when the sealed fill explains it"
    );
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        1
    );
    let revision = world.account_revision(ACCOUNT_KR);
    world
        .submit(plan(
            "W01",
            "i-next",
            "lot-2",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            adapter.position_revision,
            20,
        ))
        .expect("fresh truth from an open-order listing admits new risk");

    // A listing that claims to be complete and still omits the sealed order is
    // a divergence: the broker forgot an order the book has settled.
    let held = world.local_qty();
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, vec![], ObservationScope::AllOrders);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        0,
        "a complete listing that forgets a sealed order diverges in the runtime too"
    );
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-blocked",
            "lot-3",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            30,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );

    // A partial listing, even one that restates every order, proves nothing.
    let orders = world.mirror();
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, orders, ObservationScope::Partial);
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-partial",
            "lot-4",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            40,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );
}
