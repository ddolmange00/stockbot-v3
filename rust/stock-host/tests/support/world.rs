//! The two-process world the durable execution goldens run in, shared by
//! `execution_persistence.rs` and `runner_seam.rs`.
//!
//! The two processes are in-process `HostService` instances over one directory:
//! the runtime owns `runtime.sqlite` (capital, reservations, lots) and execd
//! owns `execution.sqlite` (orders, fills, broker reconciliation). Frames move
//! between them exactly as the transport would, so a test never reaches into a
//! writer that does not own the row it is asserting on.
//!
//! The adapter is scripted rather than networked: `ExecutionAdapter` has no
//! submit method at all, so a test states the broker's answers (fills, lost
//! acks, duplicate responses, cancel answers) as data.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use rusqlite::Connection;
use stock_domain::candidate::CandidateId;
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
use stock_host::clock_sync::{ClockSyncPolicy, ClockSyncVerdict};
use stock_host::execution::{
    CancelRequest, CrashPoint, ExecutionAdapter, ExecutionPlan, IntentHandoff, ObservationScope,
    ObservedFill, ObservedOrder, PreflightInput, ReconcileObservation, TickCommit,
};
use stock_host::safety::{
    AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use stock_host::service::{HostError, HostService, Time};
use stock_position::OrderId;
use stock_position::{FillId, KillState, LadderStage, Purpose, Side};
use stock_runtime::alert::EvidenceRef;
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::ServiceKind as K;
use stock_runtime::lifecycle::{ConditionStatement, ConditionStatus, ReadyCondition, ServiceState};
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};

// ── fixtures ────────────────────────────────────────────────────────────────

pub const BASE_NS: i64 = 1_700_000_000_000_000_000;
pub const ACCOUNT_KR: &str = "KR-ACCT-1";
pub const ACCOUNT_US: &str = "US-ACCT-1";
pub const OPENING: i64 = 10_000_000;
pub const PRICE: i64 = 1_000;
pub const FEE: i64 = 50;

pub fn at(step: i64) -> Time {
    Time {
        monotonic_ns: step,
        unix_ns: BASE_NS + step,
    }
}

/// The world's declared time source. No address is ever dialled: the verdict is
/// supplied directly, which is what `HostService` consumes in production too.
pub fn clock_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec!["127.0.0.1:123".to_string()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: i64::MAX,
    }
}

/// An external measurement taken now, agreeing with this host.
pub fn synchronized(now: Time) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: "127.0.0.1:123".to_string(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now.monotonic_ns,
        measured_unix_ns: now.unix_ns,
    }
}

pub fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000_000, 100_000, 5_000).unwrap()
}

pub fn kr() -> AccountKey {
    AccountKey::new(ACCOUNT_KR, MarketId::Kr).unwrap()
}

pub fn us() -> AccountKey {
    AccountKey::new(ACCOUNT_US, MarketId::Us).unwrap()
}

pub fn instrument() -> InstrumentId {
    InstrumentId::new("KR:005930").unwrap()
}

pub fn money(raw: i64) -> Money {
    Money::new(raw, 0).unwrap()
}

pub fn qty(raw: i64) -> Qty {
    Qty::new(raw, 0).unwrap()
}

pub fn price(raw: i64) -> Price {
    Price::new(raw, 0).unwrap()
}

pub fn ordering(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

pub fn pin(strategy: &str) -> PositionPin {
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

/// The runner's `ManageMemory` sidecar of a held lot (`composition::manage`), built from the
/// owners' own serialized types: the position surfaces decode it (the scenario revision now,
/// the zone machine), so a placeholder would publish their decode error instead. `sessions` =
/// the entry's trading date, the last session counted and how many were (`note_session`).
pub fn manage_sidecar(
    market: MarketId,
    candidate: &CandidateId,
    intent: &str,
    stage: LadderStage,
    sessions: (&str, &str, u32),
) -> serde_json::Value {
    let (entry_date, last_session, sessions_seen) = sessions;
    let item = |kind: StepKind, seq: u64| {
        StepItem::new(
            kind,
            format!("{intent}-{}", kind.code()),
            "c".repeat(64),
            ordering(seq),
            Vec::new(),
        )
        .unwrap()
    };
    serde_json::json!({
        "market": market,
        "book": EconomicBook::Shadow,
        "candidate_id": candidate,
        "entry": {
            "intent_id": intent,
            "candidate_item": item(StepKind::CandidateTransition, 1),
            "scenario_item": item(StepKind::ScenarioRevision, 2),
            "scenario_link": format!("{intent}-scenario"),
            "root_facts": [EventId::new(format!("fact-{intent}")).unwrap()],
            "filled": true,
        },
        "buys": {},
        "exits": {},
        "stage": stage,
        "high_water": null,
        "first_fill_ns": BASE_NS,
        "sessions_seen": sessions_seen,
        "last_session": last_session,
        "entry_date": entry_date,
        "atr_at_entry": null,
        "target_at_entry": null,
        "entry_structure_lo": null,
        "last_bar_end_ns": null,
        "last_mutation_link": null,
        "breach_facts": [],
        "last_hold": null,
        "protect_commands": {},
        "deferred": [],
        "backoff": null,
        "ledger_behind": false,
        "reconcile_stuck": false,
        "contradicted": false,
        "closed": false,
    })
}

/// The upstream decision prefix an execution plan must carry: facts, candidate,
/// scenario and the entry/PM intent, and deliberately nothing after it.
pub fn decision(tag: &str) -> DecisionStep {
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
pub fn plan(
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
        price_band: None,
        session: Default::default(),
    }
}

// ── scripted adapter ────────────────────────────────────────────────────────

/// Broker answers as data. `simulate` returns the scripted response for this
/// call, so a lost ack, an ambiguous submit and a duplicate response are all
/// stated rather than timed. `cancel` answers the same way from `cancels`.
pub struct ScriptAdapter {
    pub position_revision: u64,
    pub kill: KillState,
    pub account_truth: Quality,
    /// How old the book preflight reads is at the drive (`0` = fresh): past the deployment's
    /// 60 s quote tolerance a discretionary `MARKET` sell is refused `QUOTE_STALE`.
    pub quote_age_ns: i64,
    pub responses: Vec<Result<Vec<OrderEvent>, String>>,
    pub calls: usize,
    pub payloads: usize,
    /// Scripted answers to `cancel`, in call order. Empty is the ordinary
    /// answer: the whole remainder acknowledged.
    pub cancels: Vec<Result<Vec<OrderEvent>, String>>,
    pub cancel_calls: usize,
}

impl ScriptAdapter {
    pub fn new(responses: Vec<Result<Vec<OrderEvent>, String>>) -> Self {
        Self {
            position_revision: 0,
            kill: KillState::Clear,
            account_truth: Quality::Healthy,
            quote_age_ns: 0,
            responses,
            calls: 0,
            payloads: 0,
            cancels: Vec::new(),
            cancel_calls: 0,
        }
    }

    /// A single full fill of the whole order.
    pub fn filling(fill: &str) -> Self {
        Self::filling_at(fill, PRICE, FEE)
    }

    /// The same, at a stated price and fee — what an exit needs to state so the
    /// realized outcome is something other than zero.
    pub fn filling_at(fill: &str, at: i64, fee: i64) -> Self {
        Self::new(vec![Ok(vec![
            OrderEvent::Ack,
            OrderEvent::Fill {
                fill_id: FillId::new(fill).unwrap(),
                qty: qty(0),
                price: price(at),
                fee: money(fee),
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
                    now_ns - self.quote_age_ns,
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
        self.responses[index]
            .clone()
            .map(|events| whole_remainder(events, order))
    }

    fn cancel(&mut self, order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        self.cancel_calls += 1;
        if self.cancels.is_empty() {
            return Ok(vec![OrderEvent::CancelAck {
                cancelled_qty: order.remaining(),
            }]);
        }
        let index = (self.cancel_calls - 1).min(self.cancels.len() - 1);
        self.cancels[index]
            .clone()
            .map(|events| whole_remainder(events, order))
    }
}

/// A scripted fill of zero shares means "whatever is still working".
fn whole_remainder(events: Vec<OrderEvent>, order: &OrderRecord) -> Vec<OrderEvent> {
    events
        .into_iter()
        .map(|event| match event {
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
}

// ── the two-process world ───────────────────────────────────────────────────

pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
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
pub struct World {
    pub runtime: Option<HostService>,
    pub execd: Option<HostService>,
    pub step: i64,
    pub observations: u32,
    /// The writer lease both services open with.
    pub lease: LeasePolicy,
    pub dir: Temp,
}

impl World {
    pub fn new() -> Self {
        Self::with_lease(policy())
    }

    /// A world whose writers hold `lease` — for a test that moves the clock
    /// further in one step than `policy()`'s lease survives.
    pub fn with_lease(lease: LeasePolicy) -> Self {
        let dir = Temp::new();
        let mut world = Self {
            runtime: None,
            execd: None,
            step: 0,
            observations: 0,
            lease,
            dir,
        };
        world.open_runtime();
        world.open_execd();
        world.connect();
        world
    }

    pub fn tick(&mut self) -> Time {
        self.step += 1;
        at(self.step)
    }

    pub fn now(&self) -> Time {
        at(self.step)
    }

    pub fn open_runtime(&mut self) {
        assert!(self.runtime.is_none());
        let now = self.tick();
        let mut runtime = HostService::open(
            &self.dir.0,
            K::Runtime,
            "exec-session",
            now,
            self.lease,
            8_000,
        )
        .unwrap();
        // OPS-17: new risk is admitted only while an authoritative time source
        // says this host's wall clock is right. This world runs a deployed
        // runtime, so it has one; `service.rs` owns the goldens for what happens
        // when it does not.
        runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
        self.runtime = Some(runtime);
    }

    pub fn open_execd(&mut self) {
        assert!(self.execd.is_none());
        let now = self.tick();
        self.execd = Some(
            HostService::open(
                &self.dir.0,
                K::Execd,
                "exec-session",
                now,
                self.lease,
                8_000,
            )
            .unwrap(),
        );
    }

    pub fn runtime(&mut self) -> &mut HostService {
        self.runtime.as_mut().unwrap()
    }

    pub fn execd(&mut self) -> &mut HostService {
        self.execd.as_mut().unwrap()
    }

    pub fn connect(&mut self) {
        let now = self.tick();
        let hello_runtime = self.runtime().begin_connection(now).unwrap();
        let hello_execd = self.execd().begin_connection(now).unwrap();
        self.runtime().receive_frame(hello_execd, now).unwrap();
        self.execd().receive_frame(hello_runtime, now).unwrap();
    }

    /// Moves every committed frame in both directions until both outboxes are
    /// empty, acknowledging exactly what the consumer committed.
    pub fn pump(&mut self) {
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

    pub fn db(&self, kind: K) -> Connection {
        Connection::open(self.dir.0.join(if kind == K::Runtime {
            "runtime.sqlite"
        } else {
            "execution.sqlite"
        }))
        .unwrap()
    }

    pub fn initialize(&mut self, account: &AccountKey) {
        let now = self.tick();
        self.runtime()
            .initialize_execution_account(account, money(OPENING), now)
            .unwrap();
    }

    pub fn restart_runtime(&mut self) {
        drop(self.runtime.take());
        self.open_runtime();
        self.connect();
    }

    /// Drains execd to a stop as the stack's drain does: every tick asks to
    /// stop, states execd's three broker conditions met, and hands execd's
    /// frames to the runtime (and the acks back) — no new intent crosses.
    pub fn drain_execd(&mut self) {
        // Execd's own reconcile step waits for the host's verification beside
        // the producers' statements (`CREDENTIAL_HEALTH` is overridden while
        // the host is unverified): the deployment adapter's selection and a
        // passing host sample, as `tests/service.rs` opens every host.
        let at = self.now();
        self.execd().select_release(world_compatibility()).unwrap();
        self.execd()
            .observe_host(world_host_observation(at.unix_ns), at, 1_000_000)
            .unwrap();
        for _ in 0..64 {
            let now = self.tick();
            let met: Vec<ConditionStatement> = [
                ReadyCondition::CredentialHealth,
                ReadyCondition::BrokerRead,
                ReadyCondition::Reconcile,
            ]
            .into_iter()
            .map(|condition| {
                ConditionStatement::new(
                    condition,
                    ConditionStatus::Met,
                    EvidenceRef::new("test-only observed evidence").unwrap(),
                    now.unix_ns,
                )
                .unwrap()
            })
            .collect();
            self.execd().tick(now, met, true).unwrap();
            if self.execd().snapshot().lifecycle_state == ServiceState::Stopped {
                return;
            }
            for frame in self.execd().replay(now).unwrap() {
                if let Some(ack) = self.runtime().receive_frame(frame, now).unwrap() {
                    self.execd().receive_frame(ack, now).unwrap();
                }
            }
        }
        // What the drain still counts, named, so a failure says which row holds.
        let db = self.db(K::Execd);
        let rows = |sql: &str| -> Vec<String> {
            let mut stmt = db.prepare(sql).unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let orders = rows(
            "SELECT order_id||' '||side||' '||state FROM orders \
             WHERE state NOT IN ('FILLED','CANCELLED','REJECTED') ORDER BY order_id",
        );
        let findings = rows(
            "SELECT reconcile_id||' '||coalesce(order_id,'-')||' '||state||' '||detail \
             FROM execution_reconcile WHERE resolved_at_ns IS NULL ORDER BY reconcile_id",
        );
        panic!(
            "execd did not stop: {:?}; live orders {orders:?}; unresolved findings {findings:?}",
            self.execd().snapshot().shutdown_hold
        );
    }

    /// A runtime tick that only cancels `intent`, as the runner asks one; the
    /// intents the receipt says a cancel was sent for.
    pub fn cancel(&mut self, intent: &str, reason: &str) -> Vec<String> {
        let state = self.runtime().runner_state().unwrap();
        let tick = TickCommit {
            tick_seq: state.last_tick_seq + 1,
            issued_seq: state.issued_seq,
            cancels: vec![CancelRequest {
                intent_id: intent.to_string(),
                reason: reason.to_string(),
            }],
            ..TickCommit::default()
        };
        let now = self.tick();
        let receipt = self
            .runtime()
            .commit_tick(tick, ExecutionMode::Paper, now, CrashPoint::None)
            .unwrap();
        self.pump();
        receipt.cancels
    }

    pub fn restart_execd(&mut self) {
        drop(self.execd.take());
        self.open_execd();
        self.connect();
    }

    /// Broker truth for one account/instrument, as execd observed it.
    pub fn observation(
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
    pub fn reconcile(&mut self, account: &str, held: i64, orders: Vec<ObservedOrder>) {
        self.reconcile_scoped(account, held, orders, ObservationScope::AllOrders);
    }

    /// Same handoff, with the broker stating what its listing enumerated.
    pub fn reconcile_scoped(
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
    pub fn mirror(&self) -> Vec<ObservedOrder> {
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
            // An order the broker never received (refused at preflight, REJECTED with no
            // broker id) is not in the broker's listing.
            .filter(|(_, record)| record.order_id().is_some())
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

    pub fn persisted_fills(&self, intent: &str) -> Vec<ObservedFill> {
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

    pub fn broker_order_id(&self, intent: &str) -> OrderId {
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

    pub fn account_revision(&self, account: &str) -> u64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT revision FROM execution_accounts WHERE account_id=?1",
                [account],
                |r| r.get::<_, i64>(0),
            )
            .map(|value| u64::try_from(value).unwrap())
            .unwrap()
    }

    pub fn submit(&mut self, plan: ExecutionPlan) -> Result<String, HostError> {
        self.submit_as(plan, ExecutionMode::Shadow)
    }

    /// `submit` in another execution mode (`PAPER` for the broker-send goldens).
    pub fn submit_as(
        &mut self,
        plan: ExecutionPlan,
        mode: ExecutionMode,
    ) -> Result<String, HostError> {
        let now = self.tick();
        self.runtime()
            .submit_execution_plan(plan, mode, now, CrashPoint::None)
    }

    pub fn drive(&mut self, intent: &str, adapter: &mut ScriptAdapter) -> Result<(), HostError> {
        self.drive_with(intent, adapter, CrashPoint::None)
    }

    /// `drive`, dying at `fault`.
    pub fn drive_with(
        &mut self,
        intent: &str,
        adapter: &mut ScriptAdapter,
        fault: CrashPoint,
    ) -> Result<(), HostError> {
        let now = self.tick();
        self.execd().drive_execution(intent, adapter, now, fault)
    }

    /// The whole happy path for one BUY: reconcile, reserve, hand off, drive,
    /// deliver every execution event back to the runtime.
    pub fn buy(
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

    /// The whole happy path for one SELL of a lot this account owns. It
    /// reconciles first for the same reason `buy` does: preflight refuses any
    /// broker order whose position ownership was never classified.
    #[allow(clippy::too_many_arguments)]
    pub fn sell(
        &mut self,
        strategy: &str,
        intent: &str,
        lot: &str,
        shares: i64,
        purpose: Purpose,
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
            Side::Sell,
            shares,
            purpose,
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

    pub fn local_qty(&self) -> i64 {
        self.db(K::Runtime)
            .query_row(
                "SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1",
                [ACCOUNT_KR],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Everything conservation reads, straight from the runtime's account row.
    pub fn account(&self, account: &str) -> Accounting {
        self.db(K::Runtime)
            .query_row(
                "SELECT opening_raw,cash_raw,reserved_raw,deployed_raw,open_fee_basis_raw,\
                 accrued_fee_raw,realized_pnl_raw \
                 FROM execution_accounts WHERE account_id=?1",
                [account],
                |r| {
                    Ok(Accounting {
                        opening: r.get(0)?,
                        cash: r.get(1)?,
                        reserved: r.get(2)?,
                        deployed: r.get(3)?,
                        open_fee_basis: r.get(4)?,
                        accrued_fee: r.get(5)?,
                        realized_pnl: r.get(6)?,
                    })
                },
            )
            .unwrap()
    }

    /// The economic projection two runs must agree on. Deliberately excludes
    /// revisions and saga labels: a crash run reaches the same book through
    /// more transitions, and it is the book that must be identical.
    pub fn projection(&self) -> BTreeMap<String, String> {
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

    pub fn count(&self, kind: K, sql: &str) -> i64 {
        self.db(kind).query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// The eight frozen pin axes of every open lot, lot by lot.
    pub fn pins(&self) -> Vec<String> {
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

    pub fn order_state(&self, intent: &str) -> String {
        self.db(K::Execd)
            .query_row(
                "SELECT state FROM orders WHERE order_id=?1",
                [intent],
                |r| r.get(0),
            )
            .unwrap()
    }

    pub fn intake(&mut self, intent: &str, event_id: &str, event: OrderEvent) {
        let now = self.tick();
        self.execd()
            .intake_execution(event_id, intent, event, now, CrashPoint::None)
            .unwrap();
        self.pump();
    }

    /// The account-scoped kill latch the runtime reads before any new risk.
    pub fn engage_kill(&mut self) {
        self.db(K::Runtime)
            .execute(
                "INSERT INTO kill_switch VALUES (?1,1,'test kill',0,'test')",
                [ACCOUNT_KR],
            )
            .unwrap();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Accounting {
    pub opening: i64,
    pub cash: i64,
    pub reserved: i64,
    pub deployed: i64,
    /// Entry fee still attached to open inventory: the one fee term that is
    /// still a claim on cash.
    pub open_fee_basis: i64,
    /// Every fee ever attributed to this account's lots, entry and exit.
    /// Reporting evidence; the settled part is already inside `realized_pnl`.
    pub accrued_fee: i64,
    pub realized_pnl: i64,
}

impl Accounting {
    /// `IMP-40` §8: nothing is created or destroyed by an execution event.
    pub fn conserved(&self) -> bool {
        self.opening
            == self.cash + self.reserved + self.deployed + self.open_fee_basis - self.realized_pnl
    }

    /// What a broker statement would show: opening cash plus every settled
    /// outcome, with open inventory and its entry-fee basis still deducted.
    pub fn broker_cash(&self) -> i64 {
        self.opening + self.realized_pnl - self.deployed - self.reserved - self.open_fee_basis
    }
}

/// The release this world's host runs (`tests/service.rs`'s `compatibility`).
fn world_compatibility() -> Compatibility {
    Compatibility {
        release_identity: "a".repeat(64),
        runtime_schema: stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        execution_schema: stock_domain::sqlite::EXECUTION_SCHEMA_VERSION,
        protocol: stock_ipc::PROTOCOL_VERSION,
    }
}

/// A passing host sample at `at_ns` (`tests/service.rs`'s `host_observation`).
fn world_host_observation(at_ns: i64) -> HostObservation {
    HostObservation {
        inventory: ColdBootInventory {
            observed_at_ns: at_ns,
            complete: true,
            old_autostart_enabled: Some(false),
            processes: vec![
                AuthorityProcess {
                    pid: 101,
                    role: AuthorityRole::Runtime,
                },
                AuthorityProcess {
                    pid: 102,
                    role: AuthorityRole::Execd,
                },
            ],
        },
        compatibility: world_compatibility(),
        credentials: CredentialOwnership {
            broker_owner: K::Execd,
            runtime_has_broker_credentials: false,
            surface_has_broker_credentials: false,
            execd_has_broker_credentials: true,
            isolated_service_identity: true,
            paper_identity_exemption: None,
            live_same_principal: None,
            execd_paper_credentials: false,
            execd_live_credentials: false,
        },
        available_disk_bytes: Some(2_000),
        minimum_disk_bytes: 1_000,
        database_integrity_ok: true,
        execution_service_healthy: true,
    }
}
