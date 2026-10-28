//! The Toss live venue against execd's own book (`execution::toss_venue`,
//! `plan/impl/STAGE-BOUNDARIES.md` §9-4): the broker is a scripted
//! [`TossBrokerIo`] — no network, no credential — and execd is the real
//! `HostService` of the two-process world.
//!
//! What these pin: fills are the exact cumulative steps of the broker's order
//! rows against execd's record (with the declared schedule's fee, a repeated row
//! no news); an order the steps cannot speak for — a `DAY` order the broker
//! ended, a channel gap — is restated from its `GET` row; an UNKNOWN create is
//! asked again under its own key inside the window only, and past it named by a
//! unique list match or handed to an operator, never resent; the venue's caps
//! hold new risk and never a protective exit; the backup stop is placed, raised
//! and cancelled with its lot, and a conditional that fires after our own sale
//! is recorded refused.

#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::VenueSymbol;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_execution::{
    ApprovalEvidence, BrokerVenue, IntentId, LotId, OrderEvent, StrategyId, StrategyIntent,
    TimeInForce,
};
use stock_host::execution::kis_venue::{PaperCostSchedule, UnknownVerdict, WorkingVerdict};
use stock_host::execution::live_approval::{LiveApprovalRead, LiveApprovalSource};
use stock_host::execution::live_caps::{
    CapRule, LIVE_CAP_BASIS_ABSENT, LIVE_CAP_BASIS_STALE, LIVE_CAP_BASIS_UNPRICED,
};
use stock_host::execution::toss_venue::{
    BackupLedger, BackupState, BackupStop, LedgerAction, LotRebase, NoBackupLedger, Stamped,
    TossConditional, TossConditionalRead, TossEvaluation, TossHolding,
};
use stock_host::execution::toss_venue::{
    BackupOutcome, LiveLotProtection, ReaskGate, TossAccountCache, TossBackupStop, TossBrokerIo,
    TossChannel, TossDec, TossListStatus, TossLiveVenue, TossLiveVenueConfig, TossMatch,
    TossNewOrder, TossOrderRow, TossOrderStatus, TossOrderType, TossSend, TossTif,
};
use stock_host::execution::{
    BrokerAdapter, BrokerRefusal, BrokerSubmitOutcome, CrashPoint, ExecutionPlan, KillRead,
    KillSource,
};
use stock_position::{Purpose, Side};
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

// ── the scripted broker ─────────────────────────────────────────────────────

#[derive(Default)]
struct Script {
    capable: bool,
    creates: Vec<TossNewOrder>,
    create_answers: Vec<TossSend<String>>,
    cancels: Vec<String>,
    /// What each order cancel answers, in order, before the default (accepted
    /// under a new id).
    cancel_answers: std::collections::VecDeque<TossSend<String>>,
    conditional_creates: Vec<TossBackupStop>,
    conditional_modifies: Vec<(String, TossBackupStop)>,
    conditional_cancels: Vec<String>,
    rows: Vec<TossOrderRow>,
    lists_asked: Vec<TossListStatus>,
    orders_asked: Vec<String>,
    lists_at: Option<i64>,
    /// The newest whole `OPEN` list the scripted broker answers with (C1).
    open_list: Option<Stamped<Vec<TossOrderRow>>>,
    /// The orders of the newest `OPEN` answer that are no row (C1).
    open_unstated: Option<Stamped<Vec<String>>>,
    channel: TossChannel,
    idempotent: bool,
    matched: Option<TossMatch>,
    account: TossAccountCache,
    next_conditional: u32,
    /// The `OPEN` conditional list the scripted broker answers with.
    conditional_list: Option<Stamped<Vec<TossConditional>>>,
    conditional_lists_asked: usize,
    /// What a conditional modify answers (default: accepted).
    modify_answer: Option<TossSend<String>>,
    /// What a conditional cancel answers (default: accepted).
    conditional_cancel_answer: Option<TossSend<()>>,
    /// The `key_window` of every create, in order.
    key_windows: Vec<Option<Duration>>,
    /// What each conditional's own read answers, by id (MED-2).
    conditional_reads: std::collections::BTreeMap<String, Stamped<TossConditionalRead>>,
    /// Every conditional own read asked for, in order.
    conditional_reads_asked: Vec<String>,
    /// The resolved account's fingerprint the scripted I/O states.
    account_fingerprint: Option<String>,
}

#[derive(Clone, Default)]
struct ScriptIo(Arc<Mutex<Script>>);

impl ScriptIo {
    fn new() -> ScriptIo {
        let io = ScriptIo::default();
        {
            let mut script = io.0.lock().unwrap();
            script.capable = true;
            script.idempotent = true;
            script.channel = TossChannel {
                connected: true,
                continuous_since_ns: Some(1),
            };
        }
        io
    }

    fn with<R>(&self, f: impl FnOnce(&mut Script) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }
}

impl TossBrokerIo for ScriptIo {
    fn order_capable(&self) -> Result<(), String> {
        if self.with(|s| s.capable) {
            Ok(())
        } else {
            Err("scripted: no order sender".to_string())
        }
    }

    fn create(
        &mut self,
        order: &TossNewOrder,
        _wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String> {
        self.with(|s| {
            s.key_windows.push(key_window);
            s.creates.push(order.clone());
            let index = (s.creates.len() - 1).min(s.create_answers.len().saturating_sub(1));
            s.create_answers
                .get(index)
                .cloned()
                .unwrap_or(TossSend::NotSent {
                    reason: "unscripted".to_string(),
                })
        })
    }

    fn cancel(&mut self, order_id: &str, _wait: Duration) -> TossSend<String> {
        self.with(|s| {
            // Toss answers each cancel with a new order id.
            let before = s.cancels.iter().filter(|sent| *sent == order_id).count();
            s.cancels.push(order_id.to_string());
            if let Some(answer) = s.cancel_answers.pop_front() {
                return answer;
            }
            TossSend::Accepted(if before == 0 {
                format!("{order_id}-cancel")
            } else {
                format!("{order_id}-cancel-{}", before + 1)
            })
        })
    }

    fn create_conditional(
        &mut self,
        stop: &TossBackupStop,
        _wait: Duration,
        _key_window: Option<Duration>,
    ) -> TossSend<String> {
        self.with(|s| {
            s.conditional_creates.push(stop.clone());
            s.next_conditional += 1;
            TossSend::Accepted(format!("cond-{}", s.next_conditional))
        })
    }

    fn modify_conditional(
        &mut self,
        conditional_id: &str,
        stop: &TossBackupStop,
        _wait: Duration,
    ) -> TossSend<String> {
        self.with(|s| {
            s.conditional_modifies
                .push((conditional_id.to_string(), stop.clone()));
            if let Some(answer) = s.modify_answer.clone() {
                return answer;
            }
            s.next_conditional += 1;
            TossSend::Accepted(format!("cond-{}", s.next_conditional))
        })
    }

    fn cancel_conditional(&mut self, conditional_id: &str, _wait: Duration) -> TossSend<()> {
        self.with(|s| {
            s.conditional_cancels.push(conditional_id.to_string());
            s.conditional_cancel_answer
                .clone()
                .unwrap_or(TossSend::Accepted(()))
        })
    }

    fn request_conditional_orders(&mut self) {
        self.with(|s| s.conditional_lists_asked += 1);
    }

    fn conditional_orders(&self) -> Option<Stamped<Vec<TossConditional>>> {
        self.with(|s| s.conditional_list.clone())
    }

    fn request_conditional_order(&mut self, conditional_id: &str) {
        self.with(|s| s.conditional_reads_asked.push(conditional_id.to_string()));
    }

    fn conditional_order(&self, conditional_id: &str) -> Option<Stamped<TossConditionalRead>> {
        self.with(|s| s.conditional_reads.get(conditional_id).cloned())
    }

    fn account(&self) -> TossAccountCache {
        self.with(|s| s.account.clone())
    }

    fn account_fingerprint(&self) -> Option<String> {
        self.with(|s| s.account_fingerprint.clone())
    }

    fn drain_rows(&mut self) -> Vec<TossOrderRow> {
        self.with(|s| std::mem::take(&mut s.rows))
    }

    fn request_orders(&mut self, status: TossListStatus) {
        self.with(|s| s.lists_asked.push(status));
    }

    fn request_order(&mut self, order_id: &str) {
        self.with(|s| s.orders_asked.push(order_id.to_string()));
    }

    fn lists_received_at(&self) -> Option<i64> {
        self.with(|s| s.lists_at)
    }

    fn open_orders(&self) -> Option<Stamped<Vec<TossOrderRow>>> {
        self.with(|s| s.open_list.clone())
    }

    fn open_orders_unstated(&self) -> Option<Stamped<Vec<String>>> {
        self.with(|s| s.open_unstated.clone())
    }

    fn channel(&self) -> TossChannel {
        self.with(|s| s.channel)
    }

    fn resend_is_idempotent(&self, _first_sent_ns: i64, _now_ns: i64) -> bool {
        self.with(|s| s.idempotent)
    }

    fn resend_remaining(&self, _first_sent_ns: i64, _now_ns: i64) -> Option<Duration> {
        self.with(|s| s.idempotent.then_some(Duration::from_secs(60)))
    }

    fn match_order(
        &self,
        _order: &TossNewOrder,
        _first_sent_ns: i64,
        _last_sent_ns: i64,
        _rows: &[TossOrderRow],
    ) -> TossMatch {
        self.with(|s| s.matched.clone().unwrap_or(TossMatch::None))
    }
}

/// The account ON, or OFF.
struct Approval(bool);

impl LiveApprovalSource for Approval {
    fn approval(&self, _account_id: &str, _venue: BrokerVenue) -> LiveApprovalRead {
        if self.0 {
            LiveApprovalRead::On {
                command_id: "CMD-ON".to_string(),
                actor: "owner".to_string(),
                approved_at_ns: 1,
            }
        } else {
            LiveApprovalRead::Off {
                command_id: None,
                revoked_at_ns: None,
                code: None,
            }
        }
    }
}

const SYMBOL: &str = "005930";

fn venue(io: &ScriptIo, cap: i64) -> TossLiveVenue {
    venue_caps(io, cap, cap * 5)
}

/// A venue with its per-order and daily new-risk caps.
fn venue_caps(io: &ScriptIo, cap: i64, daily: i64) -> TossLiveVenue {
    venue_with(io, cap, daily, Arc::new(Approval(true)))
}

/// The account ON while the switch is on, OFF (a `LIVE_DISABLE`) after.
struct Switch(Arc<std::sync::atomic::AtomicBool>);

impl LiveApprovalSource for Switch {
    fn approval(&self, account_id: &str, venue: BrokerVenue) -> LiveApprovalRead {
        Approval(self.0.load(std::sync::atomic::Ordering::SeqCst)).approval(account_id, venue)
    }
}

/// A venue with its caps, its ON read from `approval`.
fn venue_with(
    io: &ScriptIo,
    cap: i64,
    daily: i64,
    approval: Arc<dyn LiveApprovalSource>,
) -> TossLiveVenue {
    venue_rules(
        io,
        CapRule::Fixed(Money::new(cap, 0).unwrap()),
        CapRule::Fixed(Money::new(daily, 0).unwrap()),
        approval,
    )
}

/// A venue with caps in either form, its ON read from `approval`.
fn venue_rules(
    io: &ScriptIo,
    cap: CapRule,
    daily: CapRule,
    approval: Arc<dyn LiveApprovalSource>,
) -> TossLiveVenue {
    let config = TossLiveVenueConfig {
        account_id: ACCOUNT_KR.to_string(),
        market: MarketId::Kr,
        money_scale: 0,
        lot_size: 1,
        declared: true,
        submit_wait: Duration::from_millis(10),
        cash_max_age_ns: 60_000_000_000,
        cash_validity_ns: 60_000_000_000,
        unknown_escalate_after_ns: 60_000_000_000,
        order_notional_cap: cap,
        daily_new_risk_cap: daily,
        fees: PaperCostSchedule::kis_contest_2026("2026-01-01")
            .unwrap()
            .schedule()
            .clone(),
        backup_stop_buffer_bp: 300,
    };
    let mut venue = TossLiveVenue::new(config, Box::new(io.clone()), approval)
        .unwrap()
        .with_ownership(true);
    venue
        .declare_symbol(
            &instrument(),
            VenueSymbol::new(MarketId::Kr, SYMBOL, 0, None).unwrap(),
        )
        .unwrap();
    venue
}

/// A `LIMIT` plan at `PRICE` (the world's plans are `MARKET`).
#[allow(clippy::too_many_arguments)]
fn limit_plan(
    intent_id: &str,
    lot: &str,
    side: Side,
    shares: i64,
    purpose: Purpose,
    account_revision: u64,
    seq: u64,
) -> ExecutionPlan {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("W01").unwrap(),
        pin("W01"),
        Some(LotId::new(lot).unwrap()),
        kr(),
        instrument(),
        side,
        qty(shares),
        Some(price(PRICE)),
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
        expected_position_revision: 0,
        purpose,
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    }
}

/// Reconciles flat, declares the account live, hands off one `LIMIT` BUY.
fn live_buy(world: &mut World, intent: &str, shares: i64) -> String {
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit_as(
            limit_plan(
                intent,
                "lot-1",
                Side::Buy,
                shares,
                Purpose::Add,
                revision,
                10,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    id
}

fn on() -> ApprovalEvidence {
    ApprovalEvidence::new(true, true, Some("owner")).for_account(ACCOUNT_KR)
}

fn drive(world: &mut World, intent: &str, venue: &mut TossLiveVenue) {
    // As the driver does before a drive (finding 7): the plan's origin.
    let booked = current(world, intent);
    venue.note_origin(
        intent,
        stock_host::execution::toss_venue::order_origin(&booked),
    );
    let mut preflight = ScriptAdapter::new(vec![Err("never simulated".into())]);
    let now = world.tick();
    world
        .execd()
        .drive_live_execution(intent, &mut preflight, venue, &on(), now, CrashPoint::None)
        .unwrap();
    world.pump();
}

fn row(
    order_id: &str,
    status: TossOrderStatus,
    filled: i64,
    at: i64,
    realtime: bool,
) -> TossOrderRow {
    TossOrderRow {
        order_id: order_id.to_string(),
        symbol: SYMBOL.to_string(),
        side: Side::Buy,
        order_type: TossOrderType::Limit,
        tif: TossTif::Day,
        status,
        quantity: TossDec::new(10, 0),
        price: Some(TossDec::new(PRICE.into(), 0)),
        filled_quantity: TossDec::new(filled.into(), 0),
        average_filled_price: (filled > 0).then(|| TossDec::new(PRICE.into(), 0)),
        filled_amount: (filled > 0).then(|| TossDec::new(i128::from(filled * PRICE), 0)),
        commission: None,
        tax: None,
        ordered_at_ns: Some(at),
        received_at_ns: at,
        realtime,
    }
}

fn book(world: &mut World) -> Vec<stock_host::execution::driver::BookedOrder> {
    world.execd().account_book(ACCOUNT_KR, 0).unwrap()
}

/// Execd's journal send instant of every order of `seated` (`HostService::sent_at`), what the
/// live driver hands a seating venue.
fn sent_of(
    world: &mut World,
    seated: &[stock_host::execution::driver::BookedOrder],
) -> std::collections::BTreeMap<String, i64> {
    seated
        .iter()
        .filter_map(|booked| {
            let intent = booked.handoff.order.intent_id();
            world
                .execd()
                .sent_at(intent)
                .unwrap()
                .map(|at| (intent.to_string(), at))
        })
        .collect()
}

fn current(world: &mut World, intent: &str) -> stock_host::execution::driver::BookedOrder {
    world.execd().execution_order(intent).unwrap().unwrap()
}

/// The accepted live buy `intent` of 10, named `ord-1` at the broker.
fn accepted_buy(
    world: &mut World,
    io: &ScriptIo,
    venue: &mut TossLiveVenue,
    intent: &str,
) -> String {
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-1".to_string())]);
    let id = live_buy(world, intent, 10);
    drive(world, &id, venue);
    assert_eq!(world.order_state(&id), "ACK");
    id
}

// ── fills: exact cumulative steps against execd's record ────────────────────

#[test]
fn a_live_buy_fills_by_its_rows_cumulative_steps_with_the_schedules_fee() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-fill");
    assert_eq!(world.broker_order_id(&id).as_str(), "toss:ord-1");
    assert_eq!(io.with(|s| s.creates.len()), 1);
    let sent = io.with(|s| s.creates[0].clone());
    assert_eq!(sent.symbol, SYMBOL);
    assert_eq!(sent.client_order_id.len(), 36);

    let at = world.now().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::PartialFilled, 4, at, true))
    });
    let polled = venue.poll(&book(&mut world), at);
    assert_eq!(polled.fills.len(), 1, "{polled:?}");
    let fee = PaperCostSchedule::kis_contest_2026("2026-01-01")
        .unwrap()
        .fill_fee(Side::Buy, price(PRICE), qty(4), 0)
        .unwrap();
    match &polled.fills[0].event {
        OrderEvent::Fill {
            fill_id,
            qty: shares,
            price: at_price,
            fee: charged,
        } => {
            assert_eq!(fill_id.as_str(), "toss:ord-1:4");
            assert_eq!(*shares, qty(4));
            assert_eq!(*at_price, price(PRICE));
            assert_eq!(*charged, fee);
        }
        other => panic!("{other:?}"),
    }
    let fill = polled.fills[0].clone();
    world.intake(&fill.intent_id, &fill.event_id, fill.event);
    assert_eq!(world.order_state(&id), "PARTIAL");

    // The same row again: no news.
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::PartialFilled, 4, at, true))
    });
    assert!(venue.poll(&book(&mut world), at).fills.is_empty());

    // The rest: one step of 6, the order sealed FILLED.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Filled, 10, at, true))
    });
    let polled = venue.poll(&book(&mut world), at);
    assert_eq!(polled.fills.len(), 1);
    let fill = polled.fills[0].clone();
    assert!(
        matches!(&fill.event, OrderEvent::Fill { fill_id, qty: q, .. }
        if fill_id.as_str() == "toss:ord-1:10" && *q == qty(6))
    );
    world.intake(&fill.intent_id, &fill.event_id, fill.event);
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"), 10);
    assert!(world.account(ACCOUNT_KR).conserved());
}

// ── the row path: what the steps cannot say ─────────────────────────────────

#[test]
fn a_day_order_the_broker_ended_is_restated_from_its_get_row() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-expire");

    // The realtime row says the broker ended it; no cancel of ours is in flight.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Canceled, 0, at, true))
    });
    let polled = venue.poll(&book(&mut world), at);
    assert!(polled.fills.is_empty() && polled.refusals.is_empty());
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.check_working(&order, at),
        WorkingVerdict::Waiting(_)
    ));
    assert!(io.with(|s| s.orders_asked.contains(&"ord-1".to_string())));

    // Its GET row since the question restates it: CANCELLED, nothing filled.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Canceled, 0, at, false))
    });
    venue.poll(&book(&mut world), at);
    let order = current(&mut world, &id);
    let WorkingVerdict::Resolve(resolution) = venue.check_working(&order, at) else {
        panic!("expected a restatement");
    };
    assert_eq!(resolution.cancelled, Some(qty(10)));
    let now = world.tick();
    world
        .execd()
        .resolve_broker_row(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "CANCELLED");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);
}

#[test]
fn a_channel_gap_never_steps_fills_from_a_row_that_may_have_skipped_some() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-gap");
    let at = world.now().unix_ns;
    venue.poll(&book(&mut world), at);
    // The channel reconnects: the order worked through a gap.
    io.with(|s| {
        s.channel = TossChannel {
            connected: true,
            continuous_since_ns: Some(at),
        };
        s.rows
            .push(row("ord-1", TossOrderStatus::PartialFilled, 4, at, true));
    });
    let polled = venue.poll(&book(&mut world), at);
    assert!(polled.fills.is_empty(), "a gap's fills are never stepped");
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.check_working(&order, at),
        WorkingVerdict::Waiting(_)
    ));
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::PartialFilled, 4, at, false))
    });
    venue.poll(&book(&mut world), at);
    let order = current(&mut world, &id);
    let WorkingVerdict::Resolve(resolution) = venue.check_working(&order, at) else {
        panic!("expected a restatement from the row");
    };
    assert_eq!(resolution.cumulative_filled, qty(4));
    // Lead D4 (2026-10-21): the row names this order, so the 4 shares it
    // counted are the order's and enter its lots — once, as an unnamed step —
    // where a protective sell can find them.
    let now = world.tick();
    world
        .execd()
        .resolve_broker_row(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "PARTIAL");
    let held: i64 = world
        .db(K::Runtime)
        .query_row(
            "SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(held, 4);
    let steps = world.count(
        K::Runtime,
        "SELECT count(*) FROM execution_lot_events WHERE fill_id LIKE 'unnamed:%:4'",
    );
    assert_eq!(steps, 1);
}

// ── UNKNOWN: the key inside the window, the lists past it, never a resend ──

/// Safety audit LOW (e): an UNKNOWN create is asked again under its key at
/// most `MAX_UNKNOWN_REASKS` times, however long the window lasts; past them
/// the broker's lists decide.
#[test]
fn unknown_reasks_under_the_key_are_bounded() {
    use stock_host::execution::toss_venue::{MAX_UNKNOWN_REASKS, RESEND_PACE_NS};
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![TossSend::Unknown {
            stage: "timeout".to_string(),
        }]
    });
    let id = live_buy(&mut world, "t-bounded", 10);
    drive(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = current(&mut world, &id);
    for _ in 0..(MAX_UNKNOWN_REASKS + 3) {
        world.step += RESEND_PACE_NS;
        let at = world.now().unix_ns;
        let _ = venue.match_unknown(&attempt, &order, ReaskGate::Open, at);
    }
    assert_eq!(
        io.with(|s| s.creates.len()),
        1 + MAX_UNKNOWN_REASKS as usize,
        "the first send and the bounded re-asks"
    );
    assert!(
        io.with(|s| !s.lists_asked.is_empty()),
        "past the bound the lists decide"
    );
}

#[test]
fn an_unknown_create_is_named_by_its_own_key_inside_the_window() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![
            TossSend::Unknown {
                stage: "timeout".to_string(),
            },
            TossSend::Accepted("ord-9".to_string()),
        ];
    });
    let id = live_buy(&mut world, "t-unknown", 10);
    drive(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    assert_eq!(attempt.outcome, "UNKNOWN");

    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at),
        UnknownVerdict::Pending(_)
    ));
    let creates = io.with(|s| s.creates.clone());
    assert_eq!(creates.len(), 2, "asked again under the key once");
    assert_eq!(creates[0], creates[1], "the same body under the same key");
    // HIGH-2: the first send has no window; the re-ask carries what is left of
    // its key's, to be judged when it leaves.
    assert_eq!(
        io.with(|s| s.key_windows.clone()),
        [None, Some(Duration::from_secs(60))]
    );

    // The named order's GET row says what it became.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-9", TossOrderStatus::Pending, 0, at, false))
    });
    venue.poll(&book(&mut world), at);
    let order = current(&mut world, &id);
    let UnknownVerdict::Resolved(resolution) =
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at)
    else {
        panic!("expected a resolution");
    };
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    assert_eq!(
        (attempt.outcome.as_str(), attempt.broker_order_id.as_deref()),
        ("ACCEPTED", Some("toss:ord-9"))
    );
    assert_eq!(io.with(|s| s.creates.len()), 2, "nothing more was sent");
}

/// CRIT-2: a 401 on the re-ask's own token is not the key's first result —
/// the order may stand — so the attempt stays UNKNOWN; a 400 is the first
/// result and nothing was placed.
#[test]
fn a_reask_refused_for_its_own_token_keeps_the_attempt_unknown() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![
            TossSend::Unknown {
                stage: "timeout".to_string(),
            },
            TossSend::Refused {
                status: 401,
                code: "invalid-token".to_string(),
                message: String::new(),
            },
        ];
    });
    let id = live_buy(&mut world, "t-reask-401", 10);
    drive(&mut world, &id, &mut venue);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at),
        UnknownVerdict::Pending(_)
    ));
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");

    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = crate::venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![
            TossSend::Unknown {
                stage: "timeout".to_string(),
            },
            TossSend::Refused {
                status: 400,
                code: "invalid-request".to_string(),
                message: String::new(),
            },
        ];
    });
    let id = live_buy(&mut world, "t-reask-400", 10);
    drive(&mut world, &id, &mut venue);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    let UnknownVerdict::Resolved(resolution) =
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at)
    else {
        panic!("a business refusal is the first result");
    };
    assert_eq!(
        resolution.observed,
        stock_domain::execution::OrderState::Rejected
    );
}

/// CRIT-3: a new-risk create whose answer was lost is not asked again under
/// its key while the kill or the ON blocks it — the order lists decide, and
/// nothing more is sent.
#[test]
fn a_blocked_reask_sends_nothing_and_asks_the_lists() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![TossSend::Unknown {
            stage: "timeout".to_string(),
        }];
    });
    let id = live_buy(&mut world, "t-reask-blocked", 10);
    drive(&mut world, &id, &mut venue);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.match_unknown(
            &attempt,
            &order,
            ReaskGate::Blocked("the kill switch is engaged".to_string()),
            at
        ),
        UnknownVerdict::Pending(_)
    ));
    assert_eq!(io.with(|s| s.creates.len()), 1, "no re-ask under the key");
    assert!(io.with(|s| s.lists_asked.contains(&TossListStatus::Open)));
}

#[test]
fn past_the_window_only_a_unique_list_match_resolves_and_nothing_is_resent() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| {
        s.create_answers = vec![TossSend::Unknown {
            stage: "timeout".to_string(),
        }];
        s.idempotent = false;
    });
    let id = live_buy(&mut world, "t-lists", 10);
    drive(&mut world, &id, &mut venue);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at),
        UnknownVerdict::Pending(_)
    ));
    assert!(io.with(|s| s.lists_asked.contains(&TossListStatus::Closed)));
    // The lists answer; no order matches yet: still not proof, still no resend.
    io.with(|s| {
        s.lists_at = Some(at);
        s.matched = Some(TossMatch::None);
    });
    assert!(matches!(
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at),
        UnknownVerdict::Pending(_)
    ));
    // Two could be the attempt's: an operator decides.
    io.with(|s| s.matched = Some(TossMatch::Ambiguous(vec!["a".into(), "b".into()])));
    assert!(matches!(
        venue.match_unknown(&attempt, &order, ReaskGate::Open, at),
        UnknownVerdict::ManualIntervention(_)
    ));
    assert_eq!(
        io.with(|s| s.creates.len()),
        1,
        "never sent again past the window"
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
}

// ── caps: new risk only ─────────────────────────────────────────────────────

/// The broker order of `plan`, as execd builds it (`ExecutionPlan::order`).
fn order_of(plan: &ExecutionPlan, tif: TimeInForce) -> stock_execution::OrderIntent {
    let first = &plan.intents[0];
    let net = stock_execution::net_intents(first.account(), first.instrument_id(), &plan.intents)
        .unwrap();
    stock_execution::OrderIntent::from_broker_order(
        net.broker_delta().unwrap(),
        &net,
        net.submit_identity().unwrap(),
        plan.intent_revision,
        plan.expected_position_revision,
        tif,
    )
    .unwrap()
}

#[test]
fn the_caps_hold_new_risk_and_never_a_protective_exit() {
    let io = ScriptIo::new();
    let venue = venue(&io, 5_000);
    // 10 × 1000 = 10000, over the 5000 per-order cap.
    let buy = limit_plan("t-cap-buy", "lot-1", Side::Buy, 10, Purpose::Add, 0, 1);
    let refused = venue
        .admit(&order_of(&buy, TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_ORDER_NOTIONAL_CAP");
    // The same shares sold to protect a lot: never held to the caps.
    let sell = limit_plan(
        "t-cap-sell",
        "lot-1",
        Side::Sell,
        10,
        Purpose::ProtectiveExit,
        0,
        2,
    );
    assert!(
        venue
            .admit(&order_of(&sell, TimeInForce::Day), Purpose::ProtectiveExit)
            .is_ok()
    );
    // An `IOC` has no Toss counterpart: refused by its own code — and for a
    // protective exit an operator is told.
    let refused = venue
        .admit(&order_of(&sell, TimeInForce::Ioc), Purpose::ProtectiveExit)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_TIF_UNSUPPORTED");
    assert!(refused.escalate);
    // `OPG` is KR's opening auction: this KR venue takes it; `CLS` is a US
    // `LIMIT`'s and is refused here, by the same code.
    assert!(
        venue
            .admit(&order_of(&sell, TimeInForce::Opg), Purpose::ProtectiveExit)
            .is_ok()
    );
    let refused = venue
        .admit(&order_of(&buy, TimeInForce::Cls), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_TIF_UNSUPPORTED");
    assert!(!refused.escalate, "new risk refused, nobody asked");
    // Safety audit LOW (d): a BUY is new risk whatever purpose it carries —
    // no label takes it past the caps.
    let relabelled = limit_plan(
        "t-cap-buy-exit",
        "lot-1",
        Side::Buy,
        10,
        Purpose::ProtectiveExit,
        0,
        3,
    );
    let refused = venue
        .admit(
            &order_of(&relabelled, TimeInForce::Day),
            Purpose::ProtectiveExit,
        )
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_ORDER_NOTIONAL_CAP");
    assert!(!refused.escalate);
}

/// The caps as a share of the broker evaluation (정민님 2026-10-25: 30% per
/// order, 100% a day, of buying power plus the holdings' value), taken of this
/// venue's own account answers at admit: no answer, an answer older than the
/// cash age, or a negative evaluation holds every new-risk order with its own
/// code (never 0, never unlimited); an account with nothing in it has caps of 0
/// — every BUY over them, not an error; a protective exit is never held.
#[test]
fn share_caps_are_taken_of_the_venues_fresh_broker_evaluation() {
    let io = ScriptIo::new();
    let mut venue = venue_rules(
        &io,
        CapRule::Ratio(300_000),
        CapRule::Ratio(1_000_000),
        Arc::new(Approval(true)),
    );
    let buy = |shares: i64, seq: u64| {
        limit_plan(
            &format!("t-share-{seq}"),
            "lot-1",
            Side::Buy,
            shares,
            Purpose::Add,
            0,
            seq,
        )
    };
    let sell = limit_plan(
        "t-share-exit",
        "lot-1",
        Side::Sell,
        10,
        Purpose::ProtectiveExit,
        0,
        99,
    );
    let exit_ok = |venue: &TossLiveVenue| {
        venue
            .admit(&order_of(&sell, TimeInForce::Day), Purpose::ProtectiveExit)
            .is_ok()
    };
    // No account answer yet: held by its code, the exit not.
    let refused = venue
        .admit(&order_of(&buy(1, 1), TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_BASIS_ABSENT);
    assert!(!refused.escalate);
    assert!(exit_ok(&venue));
    assert_eq!(venue.caps_now().unwrap_err().code, LIVE_CAP_BASIS_ABSENT);

    // 20,000 buying power + 13,334 held = 33,334: 30% = 10,000 per order.
    let at = 1_800_000_000_000_000_000;
    let answer = |power: i128, held: i128, at_ns: i64| {
        io.with(|s| {
            s.account.buying_power = Some(Stamped {
                value: TossDec::new(power, 0),
                at_ns,
            });
            s.account.evaluation = Some(Stamped {
                value: krw_evaluation(power, held),
                at_ns,
            });
        })
    };
    answer(20_000, 13_334, at);
    assert_eq!(venue.caps_now().unwrap(), (10_000, 33_334));
    assert!(
        venue
            .admit(&order_of(&buy(10, 2), TimeInForce::Day), Purpose::Add)
            .is_ok(),
        "10 × 1,000 is the cap"
    );
    let refused = venue
        .admit(&order_of(&buy(11, 3), TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_ORDER_NOTIONAL_CAP");
    assert!(refused.detail.contains("30 %"), "{}", refused.detail);

    // Past the cash age (60 s) at the venue's instant: stale, never the old cap.
    let _ = venue.poll(&[], at + 61_000_000_000);
    let refused = venue
        .admit(&order_of(&buy(1, 4), TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_BASIS_STALE);
    assert!(exit_ok(&venue));

    // Nothing deposited: caps of 0, every BUY over them, the exit not held.
    let later = at + 120_000_000_000;
    answer(0, 0, later);
    let _ = venue.poll(&[], later);
    assert_eq!(venue.caps_now().unwrap(), (0, 0));
    let refused = venue
        .admit(&order_of(&buy(1, 5), TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_ORDER_NOTIONAL_CAP");
    assert!(exit_ok(&venue));

    // A negative evaluation states no cap.
    answer(-5_000, 1_000, later);
    let refused = venue
        .admit(&order_of(&buy(1, 6), TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_BASIS_UNPRICED);
    assert!(exit_ok(&venue));
}

/// Safety audit HIGH-3: the day's new risk is execd's book's, not one
/// process's memory. A BUY whose answer was lost counts (it may stand), and a
/// restarted venue counts every BUY of the day that left — once.
#[test]
fn the_daily_new_risk_counts_unknown_buys_and_survives_a_restart() {
    let mut world = World::new();
    let io = ScriptIo::new();
    // One 10-share BUY at 1000 is the whole day.
    let mut venue = venue_caps(&io, 10_000, 10_000);
    io.with(|s| {
        s.create_answers = vec![TossSend::Unknown {
            stage: "timeout".to_string(),
        }]
    });
    let id = live_buy(&mut world, "t-day-1", 10);
    drive(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let next = limit_plan("t-day-2", "lot-2", Side::Buy, 1, Purpose::Add, 0, 11);
    let refused = venue
        .admit(&order_of(&next, TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(
        refused.reason, "VENUE_DAILY_NEW_RISK_CAP",
        "the UNKNOWN BUY counts"
    );

    // A restarted venue reads the day from execd's book and send attempts.
    let at = world.now().unix_ns;
    let seated = book(&mut world);
    let attempts = vec![world.execd().broker_attempt(&id).unwrap().unwrap()];
    assert_eq!(attempts[0].outcome, "UNKNOWN");
    let mut restarted = venue_caps(&io, 10_000, 10_000);
    let sent = sent_of(&mut world, &seated);
    restarted.seat(&seated, &attempts, &sent, at);
    let _ = restarted.poll(&seated, at);
    let refused = restarted
        .admit(&order_of(&next, TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(
        refused.reason, "VENUE_DAILY_NEW_RISK_CAP",
        "rebuilt at seat"
    );
    // A protective exit is never held to it.
    let sell = limit_plan(
        "t-day-3",
        "lot-1",
        Side::Sell,
        10,
        Purpose::ProtectiveExit,
        0,
        12,
    );
    assert!(
        restarted
            .admit(&order_of(&sell, TimeInForce::Day), Purpose::ProtectiveExit)
            .is_ok()
    );

    // Seated twice, counted once: room for exactly one more 10-share BUY.
    let mut again = venue_caps(&io, 10_000, 20_000);
    again.seat(&seated, &attempts, &sent, at);
    again.seat(&seated, &attempts, &sent, at);
    let _ = again.poll(&seated, at);
    let another = limit_plan("t-day-4", "lot-3", Side::Buy, 10, Purpose::Add, 0, 13);
    assert!(
        again
            .admit(&order_of(&another, TimeInForce::Day), Purpose::Add)
            .is_ok()
    );
}

/// G3 8th A-2 carry-over 4: a seated venue dates a `BUY` by execd's journal
/// send instant (`HostService::sent_at` — the date the runtime's
/// `live_new_risk_today` counts the same send on), not by its attempt. Sent
/// on day D it is D's: the next KST day has room for another. A send the
/// journal dates on D+1 — an attempt on D whose send left after midnight — is
/// D+1's: the next `BUY` of D+1 meets the cap, as it does on the runtime's
/// book; dated by the attempt it would have been D's, and the venue's D+1
/// would have taken a `BUY` the runtime's had no room for.
#[test]
fn a_seated_venue_dates_a_buy_by_its_journal_send() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue_caps(&io, 10_000, 10_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-journal");
    let seated = book(&mut world);
    let attempts = vec![world.execd().broker_attempt(&id).unwrap().unwrap()];
    let sent = sent_of(&mut world, &seated);
    let sent_ns = *sent.get(&id).expect("the accepted BUY left");
    assert!(
        sent_ns >= attempts[0].attempt_at_ns,
        "the journal's send is the attempt's or later"
    );
    let next_day = sent_ns + 86_400 * 1_000_000_000;
    let next = limit_plan("t-journal-2", "lot-2", Side::Buy, 10, Purpose::Add, 0, 11);

    let mut restarted = venue_caps(&io, 10_000, 10_000);
    restarted.seat(&seated, &attempts, &sent, next_day);
    restate_seated(&mut world, &io, &mut restarted, &id, next_day);
    assert!(
        restarted
            .admit(&order_of(&next, TimeInForce::Day), Purpose::Add)
            .is_ok(),
        "sent on D: D+1 has room"
    );

    let mut after_midnight = std::collections::BTreeMap::new();
    after_midnight.insert(id.clone(), next_day);
    let mut restarted = venue_caps(&io, 10_000, 10_000);
    restarted.seat(&seated, &attempts, &after_midnight, next_day);
    restate_seated(&mut world, &io, &mut restarted, &id, next_day);
    let refused = restarted
        .admit(&order_of(&next, TimeInForce::Day), Purpose::Add)
        .unwrap_err();
    assert_eq!(
        refused.reason, "VENUE_DAILY_NEW_RISK_CAP",
        "the journal dates it on D+1, not its attempt on D"
    );
}

/// A seated venue holds new risk while the working order `intent` (`ord-1`) awaits its row
/// (M2, `LIVE_ROWS_GAP_OPEN`): its `GET` row at `at` restates it and the gap closes.
fn restate_seated(
    world: &mut World,
    io: &ScriptIo,
    venue: &mut TossLiveVenue,
    intent: &str,
    at: i64,
) {
    let order = current(world, intent);
    assert!(matches!(
        venue.check_working(&order, at),
        WorkingVerdict::Waiting(_)
    ));
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Pending, 0, at, false))
    });
    venue.poll(&book(world), at);
    assert!(matches!(
        venue.check_working(&current(world, intent), at),
        WorkingVerdict::Fine
    ));
}

/// Safety audit LOW (c): a venue seated over an order execd holds in
/// `PENDING_CANCEL` does not send its cancel again on a guess — the
/// original's row decides: `PENDING_CANCEL` is the cancel that left before the
/// restart (adopted, its `CANCELED` row confirms it); an order still at work is
/// cancelled now, once.
#[test]
fn a_restarted_venue_never_sends_a_pending_cancel_twice() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-cancel");
    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");

    // The restart: a new venue over execd's book.
    let at = world.tick().unix_ns;
    let seated = book(&mut world);
    let mut restarted = venue_caps(&io, 10_000_000, 50_000_000);
    let sent = sent_of(&mut world, &seated);
    restarted.seat(&seated, &[], &sent, at);
    let record = current(&mut world, &id).record;
    let quiet = |outcome: &stock_host::execution::BrokerCancelOutcome| {
        matches!(outcome, stock_host::execution::BrokerCancelOutcome::Answered(events)
            if events.is_empty())
    };
    assert!(
        quiet(&restarted.cancel(&record, at)),
        "the row is asked first"
    );
    assert!(io.with(|s| s.cancels.is_empty()), "nothing sent on a guess");
    assert!(io.with(|s| s.orders_asked.contains(&"ord-1".to_string())));

    // The original's row says a cancel is pending: adopted, never sent.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::PendingCancel, 0, at, false))
    });
    let _ = restarted.poll(&seated, at);
    assert!(quiet(&restarted.cancel(&record, at)));
    assert!(io.with(|s| s.cancels.is_empty()), "adopted, not sent again");

    // Its CANCELED row ends it.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Canceled, 0, at, false))
    });
    let _ = restarted.poll(&seated, at);
    match restarted.cancel(&record, at) {
        stock_host::execution::BrokerCancelOutcome::Answered(events) => assert_eq!(
            events,
            vec![OrderEvent::CancelAck {
                cancelled_qty: qty(10)
            }]
        ),
        other => panic!("{other:?}"),
    }
    assert!(io.with(|s| s.cancels.is_empty()));

    // Another restart where the row shows the order still at work: the
    // cancel never left, and is sent now — once.
    let mut again = venue_caps(&io, 10_000_000, 50_000_000);
    again.seat(&seated, &[], &sent, at);
    assert!(quiet(&again.cancel(&record, at)));
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Pending, 0, at, false))
    });
    let _ = again.poll(&seated, at);
    assert!(quiet(&again.cancel(&record, at)));
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1"]);
}

/// Safety audit MED: an account turned OFF keeps no working new risk — its
/// working BUY is cancelled once at the next poll, and the cancel's row
/// restates it in execd's book; while ON nothing is cancelled.
#[test]
fn an_account_turned_off_cancels_its_working_buys_once() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut venue = venue_with(
        &io,
        10_000_000,
        50_000_000,
        Arc::new(Switch(Arc::clone(&on))),
    );
    let _id = accepted_buy(&mut world, &io, &mut venue, "t-off");
    let at = world.tick().unix_ns;
    let _ = venue.poll(&book(&mut world), at);
    assert!(io.with(|s| s.cancels.is_empty()), "ON: nothing cancelled");

    on.store(false, std::sync::atomic::Ordering::SeqCst);
    let at = world.tick().unix_ns;
    let polled = venue.poll(&book(&mut world), at);
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1"]);
    assert!(
        polled
            .anomalies
            .iter()
            .any(|line| line.contains("reads OFF")),
        "{:?}",
        polled.anomalies
    );
    let at = world.tick().unix_ns;
    let _ = venue.poll(&book(&mut world), at);
    assert_eq!(io.with(|s| s.cancels.len()), 1, "once");
}

/// Re-audit 4: a draining live execd cancels its account's working BUYs at
/// the next poll, whatever the ON; the status states every BUY that may still
/// work and whether its cancel is in flight — what a stop waits on.
#[test]
fn a_draining_venue_cancels_its_working_buys_first_and_states_them() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-drain");
    let at = world.tick().unix_ns;
    let status = venue.status(&book(&mut world), at);
    assert!(
        matches!(&status.working_buys[..], [buy] if buy.intent_id == id && !buy.cancel_sent),
        "{:?}",
        status.working_buys
    );
    let _ = venue.poll(&book(&mut world), at);
    assert!(
        io.with(|s| s.cancels.is_empty()),
        "ON and not draining: nothing cancelled"
    );
    venue.begin_drain();
    let at = world.tick().unix_ns;
    let polled = venue.poll(&book(&mut world), at);
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1"]);
    assert!(
        polled.anomalies.iter().any(|line| line.contains("drains")),
        "{:?}",
        polled.anomalies
    );
    let status = venue.status(&book(&mut world), at);
    assert!(
        matches!(&status.working_buys[..], [buy] if buy.cancel_sent),
        "{:?}",
        status.working_buys
    );
    let at = world.tick().unix_ns;
    let _ = venue.poll(&book(&mut world), at);
    assert_eq!(io.with(|s| s.cancels.len()), 1, "once");
}

/// The live account's kill as a test sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kill {
    /// Nobody engaged it.
    Clear,
    /// The account's own switch is engaged.
    Account,
    /// A kill scoped to the world's instrument is engaged.
    Instrument,
    /// The switch does not read.
    Unreadable,
}

/// A kill source the test turns ([`Kill`]).
struct KillSwitch(Arc<Mutex<Kill>>);

impl KillSource for KillSwitch {
    fn kill(&self, _account_id: &str) -> KillRead {
        match *self.0.lock().unwrap() {
            Kill::Account => KillRead::Engaged,
            Kill::Unreadable => KillRead::Unreadable("a lock past the busy wait".to_string()),
            Kill::Clear | Kill::Instrument => KillRead::Clear,
        }
    }

    fn kill_scoped(&self, account_id: &str, _strategy: Option<&str>, instrument: &str) -> KillRead {
        if *self.0.lock().unwrap() == Kill::Instrument && instrument == world::instrument().as_str()
        {
            return KillRead::Engaged;
        }
        self.kill(account_id)
    }
}

/// Safety audit 3 MED-3: a kill that covers the live account — its own
/// switch, or one scoped to the working BUY's instrument — cancels the
/// account's working BUYs at the broker at the next poll, once each, as an
/// OFF does. While it is clear, and while it does not read, nothing is
/// cancelled; the symbol's backup conditional is never touched.
#[test]
fn a_kill_cancels_the_accounts_working_buys_and_never_its_backup() {
    for scope in [Kill::Account, Kill::Instrument] {
        let mut world = World::new();
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        let switch = Arc::new(Mutex::new(Kill::Clear));
        venue.set_kill_source(Arc::new(KillSwitch(Arc::clone(&switch))));
        let _id = accepted_buy(&mut world, &io, &mut venue, "t-kill");
        // A backup conditional stands on the symbol.
        let mut ledger = MemLedger::default();
        let at = world.tick().unix_ns;
        venue.seat_backups(Vec::new(), at);
        broker_state(&io, 10, Vec::new(), at);
        let outcomes = venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, at + 1);
        assert!(
            matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
            "{outcomes:?}"
        );
        // Clear, then a switch that does not read: nothing cancelled.
        for state in [Kill::Clear, Kill::Unreadable] {
            *switch.lock().unwrap() = state;
            let at = world.tick().unix_ns;
            let _ = venue.poll(&book(&mut world), at);
            assert!(
                io.with(|s| s.cancels.is_empty()),
                "{state:?}: nothing cancelled"
            );
        }
        // Engaged: the working BUY is cancelled, once.
        *switch.lock().unwrap() = scope;
        let at = world.tick().unix_ns;
        let polled = venue.poll(&book(&mut world), at);
        assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1"], "{scope:?}");
        assert!(
            polled
                .anomalies
                .iter()
                .any(|line| line.contains("a kill covers the account")),
            "{:?}",
            polled.anomalies
        );
        let at = world.tick().unix_ns;
        let _ = venue.poll(&book(&mut world), at);
        assert_eq!(io.with(|s| s.cancels.len()), 1, "{scope:?}: once");
        assert!(
            io.with(|s| s.conditional_cancels.is_empty() && s.conditional_modifies.is_empty()),
            "{scope:?}: the backup conditional is never touched"
        );
    }
}

/// Re-audit 4: an order that worked while the live execd was down (a stop
/// that ended its task, a crash) may have filled unseen — a filled order is on
/// no OPEN list — so a restarted venue restates it from its own GET row
/// before a fill is stepped.
#[test]
fn a_restarted_venue_restates_working_orders_from_their_rows() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-down");
    let at = world.tick().unix_ns;
    let seated = book(&mut world);
    let mut restarted = venue_caps(&io, 10_000_000, 50_000_000);
    let sent = sent_of(&mut world, &seated);
    restarted.seat(&seated, &[], &sent, at);
    let order = current(&mut world, &id);
    assert!(matches!(
        restarted.check_working(&order, at),
        WorkingVerdict::Waiting(_)
    ));
    assert!(
        io.with(|s| s.orders_asked.contains(&"ord-1".to_string())),
        "its row is asked for"
    );
    // Its GET row: it filled while nothing watched.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Filled, 10, at, false))
    });
    let polled = restarted.poll(&seated, at);
    assert!(polled.fills.is_empty(), "no step from a row across the gap");
    let WorkingVerdict::Resolve(resolution) = restarted.check_working(&order, at) else {
        panic!("the row restates the order");
    };
    assert_eq!(resolution.cumulative_filled, qty(10));
}

// ── a SELL while a BUY works on the symbol (safety audit CRIT-4) ─────────────

/// Toss refuses a SELL while a BUY of the account works on the symbol. The
/// SELL waits, never sent, while the venue cancels the working BUY once; when
/// the BUY's row says it ended the SELL goes. A `409` that still comes is
/// refused under its own class and handed to an operator — never a silent
/// reject.
#[test]
fn a_sell_cancels_the_accounts_working_buy_on_its_symbol_first() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let _buy = accepted_buy(&mut world, &io, &mut venue, "t-buy-working");
    let sell = limit_plan(
        "t-sell-protect",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        20,
    );
    let order = order_of(&sell, TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-sell".to_string())]);
    let sent_before = io.with(|s| s.creates.len());
    let at = world.tick().unix_ns;
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1".to_string()]);
    assert_eq!(io.with(|s| s.creates.len()), sent_before, "the SELL waits");
    let at = world.tick().unix_ns;
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.len()), 1, "the BUY is cancelled once");
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Canceled, 0, at, false))
    });
    venue.poll(&book(&mut world), at);
    let at = world.tick().unix_ns;
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));

    // A 409 all the same: its own class, an operator told.
    io.with(|s| {
        s.create_answers = vec![TossSend::Refused {
            status: 409,
            code: "opposite-pending-order-exists".to_string(),
            message: String::new(),
        }]
    });
    let late = limit_plan(
        "t-sell-409",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        21,
    );
    let at = world.tick().unix_ns;
    match venue.submit(&order_of(&late, TimeInForce::Day), at) {
        BrokerSubmitOutcome::Refused { refusal, .. } => {
            assert_eq!(refusal, BrokerRefusal::OppositeOrderPending);
        }
        other => panic!("expected the 409's own refusal, got {other:?}"),
    }
    assert!(
        venue
            .status(&[], at)
            .manual_intervention
            .iter()
            .any(|line| line.contains("OPPOSITE_ORDER_PENDING")),
        "an operator is told"
    );
}

/// Re-audit 6b: a SELL withheld behind the account's BUY cancels has no time
/// limit in the venue; past the chain's resend window an operator is told —
/// once, in the status file — while the chain settles the attempt and the
/// runtime plans the exit again.
#[test]
fn a_sell_withheld_past_the_resend_window_is_told_once() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let _buy = accepted_buy(&mut world, &io, &mut venue, "t-buy-held");
    let sell = limit_plan(
        "t-sell-held",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        20,
    );
    let order = order_of(&sell, TimeInForce::Day);
    let at = world.tick().unix_ns;
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    // Within the window: nothing said.
    venue.poll(&book(&mut world), at + 1);
    assert!(venue.status(&[], at + 1).operator_notices.is_empty());
    // Past it: said, once.
    let past = at + 31_000_000_000;
    venue.poll(&book(&mut world), past);
    let notices = venue.status(&[], past).operator_notices;
    assert_eq!(
        notices
            .iter()
            .filter(|line| line.contains("PROTECTIVE_SELL_WITHHELD") && line.contains("t-sell-held"))
            .count(),
        1,
        "{notices:?}"
    );
    venue.poll(&book(&mut world), past + 1);
    assert_eq!(
        venue.status(&[], past + 1).operator_notices.len(),
        notices.len()
    );
}

/// Finding 7: Toss refuses an order of ₩1억 or more without
/// `confirmHighValueOrder`, whatever its side. An automatic BUY within the
/// owner's per-order cap carries it, a protective SELL always does (by its side,
/// whatever origin was noted), a BUY whose plan states no origin does not; an
/// order over Toss's ₩30억 maximum is refused under its own non-retryable code
/// and told to an operator, never split.
#[test]
fn exits_and_automatic_buys_confirm_their_amount_and_the_broker_maximum_is_told() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let _buy = accepted_buy(&mut world, &io, &mut venue, "t-confirm-buy");
    let sent = io.with(|s| s.creates[0].clone());
    assert_eq!(sent.confirm_high_value, Some(true), "an automatic BUY");
    assert_eq!(sent.body()["confirmHighValueOrder"], true);

    // A protective SELL on a venue that noted no origin: confirmed by its side.
    let io = ScriptIo::new();
    let mut fresh = self::venue(&io, 10_000_000);
    let sell = limit_plan(
        "t-confirm-sell",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        20,
    );
    let order = order_of(&sell, TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-s".to_string())]);
    let at = world.tick().unix_ns;
    assert!(matches!(
        fresh.submit(&order, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    let sent = io.with(|s| s.creates[0].clone());
    assert_eq!(sent.confirm_high_value, Some(true), "a protective SELL");
    assert_eq!(sent.body()["confirmHighValueOrder"], true);
    // A BUY whose plan states no origin: not confirmed on a guess.
    let unnoted = limit_plan("t-unnoted", "lot-2", Side::Buy, 1, Purpose::Add, 0, 21);
    let unnoted = order_of(&unnoted, TimeInForce::Day);
    assert_eq!(fresh.new_order(&unnoted).unwrap().confirm_high_value, None);

    // Over Toss's per-order maximum: its own refusal, never retried, told.
    io.with(|s| {
        s.create_answers = vec![TossSend::Refused {
            status: 422,
            code: "max-order-amount-exceeded".to_string(),
            message: String::new(),
        }]
    });
    let big = limit_plan(
        "t-confirm-big",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        22,
    );
    let at = world.tick().unix_ns;
    match fresh.submit(&order_of(&big, TimeInForce::Day), at) {
        BrokerSubmitOutcome::Refused { refusal, code, .. } => {
            assert_eq!(refusal, BrokerRefusal::PermanentReject);
            assert_eq!(code, "MAX_ORDER_AMOUNT_EXCEEDED");
        }
        other => panic!("expected its own refusal, got {other:?}"),
    }
    assert!(
        fresh
            .status(&[], at)
            .manual_intervention
            .iter()
            .any(|line| line.contains("MAX_ORDER_AMOUNT_EXCEEDED")),
        "an operator is told"
    );
}

/// Finding 7: a backup stop is a risk-reducing SELL — its conditional carries
/// `confirmHighValueOrder: true`, created and modified.
#[test]
fn a_backup_stop_confirms_its_amount_created_and_modified() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, WALL_NS + 2);
    assert_eq!(
        io.with(|s| s.conditional_creates[0].confirm_high_value),
        Some(true)
    );
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_100)], &mut ledger, WALL_NS + 3);
    assert_eq!(
        io.with(|s| s.conditional_modifies[0].1.confirm_high_value),
        Some(true)
    );
}

// ── the broker-side backup stop ─────────────────────────────────────────────

/// The ledger as the goldens keep it: every write in order.
#[derive(Default)]
struct MemLedger {
    writes: Vec<(String, Option<BackupState>)>,
}

impl BackupLedger for MemLedger {
    fn put(&mut self, _account_id: &str, stop: &BackupStop) -> Result<(), String> {
        self.writes.push((stop.symbol.clone(), Some(stop.state)));
        Ok(())
    }

    fn remove(&mut self, _account_id: &str, symbol: &str) -> Result<(), String> {
        self.writes.push((symbol.to_string(), None));
        Ok(())
    }
}

/// The scripted broker holds `shares` of the symbol and answers an `OPEN`
/// conditional list of `standing`, both at `at`.
fn broker_state(io: &ScriptIo, shares: i64, standing: Vec<TossConditional>, at: i64) {
    io.with(|s| {
        s.account.holdings = Some(Stamped {
            value: vec![holding(
                SYMBOL,
                MarketId::Kr,
                TossDec::new(shares.into(), 0),
            )],
            at_ns: at,
        });
        s.conditional_list = Some(Stamped {
            value: standing,
            at_ns: at,
        });
    });
}

fn conditional_of_ours(id: &str, shares: i64, trigger: i64) -> TossConditional {
    TossConditional {
        conditional_id: id.to_string(),
        symbol: SYMBOL.to_string(),
        active: true,
        ours_shape: true,
        shape_certain: true,
        quantity: TossDec::new(shares.into(), 0),
        trigger: Some(TossDec::new(trigger.into(), 0)),
        expire_date: Some("2027-09-01".to_string()),
    }
}

fn lot(key: &str, shares: i64, stop: i64) -> LiveLotProtection {
    LiveLotProtection {
        lot_key: key.to_string(),
        instrument: instrument(),
        qty: Qty::new(shares, 0).unwrap(),
        stop: Price::new(stop, 0).unwrap(),
        rebases: Vec::new(),
        tp1_guard: None,
    }
}

/// CRIT-1: one conditional per symbol, every state in the ledger before the
/// write it precedes; nothing written before the list read after the seat.
#[test]
fn the_backup_stop_follows_its_symbol_through_the_ledger_and_a_late_fire_is_recorded_refused() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    // Not seated: nothing.
    assert!(
        venue
            .sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, 500)
            .is_empty()
    );
    venue.seat_backups(Vec::new(), 600);
    // Seated, no list read after the seat: nothing, the list asked for.
    assert!(
        venue
            .sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, 700)
            .is_empty()
    );
    assert!(io.with(|s| s.conditional_lists_asked) >= 1);
    assert!(ledger.writes.is_empty());
    broker_state(&io, 10, Vec::new(), 800);
    // Two lots of one symbol: one conditional of their sum, the higher stop's
    // trigger, below it by the buffer on the tick grid.
    let outcomes = venue.sync_backup_stops(
        &[lot("pos-1", 6, 1_000), lot("pos-2", 4, 900)],
        &mut ledger,
        1_000,
    );
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { trigger, .. }] if trigger.raw() == 970),
        "{outcomes:?}"
    );
    let placed = io.with(|s| s.conditional_creates[0].clone());
    assert_eq!(
        (placed.symbol.as_str(), placed.quantity.raw()),
        (SYMBOL, 10)
    );
    assert_eq!(
        ledger.writes,
        [
            (SYMBOL.to_string(), Some(BackupState::PendingCreate)),
            (SYMBOL.to_string(), Some(BackupState::Watching)),
        ],
        "written before the create, then its answer"
    );
    let both = [lot("pos-1", 6, 1_000), lot("pos-2", 4, 900)];
    // Nothing moved: nothing written.
    assert!(
        venue
            .sync_backup_stops(&both, &mut ledger, 2_000)
            .is_empty()
    );
    // The stop rose: the conditional is moved up (a new id).
    let raised = [lot("pos-1", 6, 1_100), lot("pos-2", 4, 900)];
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, 3_000);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { from, to, .. }]
        if from.raw() == 970 && to.raw() == 1_067),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_modifies[0].0.clone()), "cond-1");
    // A lower stop never lowers it.
    assert!(
        venue
            .sync_backup_stops(&both, &mut ledger, 4_000)
            .is_empty()
    );

    // The conditional fired after our own sale: its order refused by sellable
    // quantity — recorded, nothing escalated.
    let mut refused = row("cond-order-1", TossOrderStatus::Rejected, 0, 5_000, true);
    refused.side = Side::Sell;
    refused.order_type = TossOrderType::Market;
    refused.price = None;
    io.with(|s| s.rows.push(refused));
    venue.poll(&[], 5_000);
    let status = venue.status(&[], 5_000);
    assert!(status.backup_outcomes.iter().any(|outcome| matches!(
        outcome,
        BackupOutcome::FiredAfterSaleRefused { order_id, .. } if order_id == "cond-order-1"
    )));
    assert!(status.manual_intervention.is_empty());

    // One that sold outside execd's book is an operator's.
    let mut sold = row("cond-order-2", TossOrderStatus::Filled, 10, 6_000, true);
    sold.side = Side::Sell;
    io.with(|s| s.rows.push(sold));
    venue.poll(&[], 6_000);
    let status = venue.status(&[], 6_000);
    assert!(
        status
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_SOLD")),
        "{:?}",
        status.manual_intervention
    );

    // No lot left: the conditional is cancelled and its row removed.
    let outcomes = venue.sync_backup_stops(&[], &mut ledger, 7_000);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Cancelled { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        vec!["cond-2".to_string()]
    );
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), None)),
        "the row goes with the conditional"
    );
}

/// CRIT-1 at a restart: a WATCHING row whose conditional the list read after
/// the seat does not show is settled from the list — the one of our kind
/// standing there is adopted, never a second created; a conditional of our
/// kind the ledger does not know is an operator's, and nothing is created
/// beside it.
#[test]
fn a_restart_adopts_from_the_list_and_never_creates_beside_an_orphan() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let seated = BackupStop {
        symbol: SYMBOL.to_string(),
        instrument: instrument().as_str().to_string(),
        state: BackupState::Watching,
        conditional_id: Some("cond-old".to_string()),
        client_order_id: stock_host::execution::toss_venue::client_order_id("k"),
        qty: Qty::new(10, 0).unwrap(),
        trigger: Price::new(970, 0).unwrap(),
        expire_date: "2026-11-13".to_string(),
        sent_at_ns: 1,
        at_ns: 1,
    };
    venue.seat_backups(vec![seated], 100);
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-new", 10, 970)],
        40_000_000_200,
    );
    let outcomes = venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, 40_000_000_300);
    assert!(
        outcomes.iter().any(|outcome| matches!(
            outcome,
            BackupOutcome::Adopted { conditional_id, .. } if conditional_id == "cond-new"
        )),
        "{outcomes:?}"
    );
    assert!(
        io.with(|s| s.conditional_creates.is_empty()),
        "never a second"
    );

    // A fresh venue, an empty ledger, and one of our kind standing at Toss.
    // (Its own name: a local `venue` shadows the `venue` helper.)
    let io = ScriptIo::new();
    let mut fresh = self::venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    fresh.seat_backups(Vec::new(), 100);
    broker_state(&io, 10, vec![conditional_of_ours("cond-x", 10, 970)], 200);
    fresh.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, 300);
    assert!(io.with(|s| s.conditional_creates.is_empty()));
    assert!(
        fresh
            .status(&[], 300)
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_ORPHAN"))
    );
}

/// The scripted broker's own read of `conditional_id` answers
/// `404 conditional-order-not-found`, received at `at`.
fn read_not_found(io: &ScriptIo, conditional_id: &str, at: i64) {
    io.with(|s| {
        s.conditional_reads.insert(
            conditional_id.to_string(),
            Stamped {
                value: TossConditionalRead::NotFound,
                at_ns: at,
            },
        )
    });
}

/// The scripted broker's own read of `item` answers it as it stands,
/// received at `at`.
fn read_standing(io: &ScriptIo, item: TossConditional, at: i64) {
    io.with(|s| {
        s.conditional_reads.insert(
            item.conditional_id.clone(),
            Stamped {
                value: TossConditionalRead::Found(item),
                at_ns: at,
            },
        )
    });
}

/// CRIT-1: a modify whose answer was lost (or answered 404) is not "gone": an
/// operator is told, the row is UNKNOWN, and only Toss decides after the write
/// settled — the list, then (safety audit 3 MED-2) the conditional's own read:
/// here nothing stands, so the row clears and the next sync places a new one.
#[test]
fn a_lost_modify_is_settled_from_the_list() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), 100);
    broker_state(&io, 10, Vec::new(), 200);
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, 300);
    io.with(|s| {
        s.modify_answer = Some(TossSend::Refused {
            status: 404,
            code: "conditional-order-not-found".to_string(),
            message: String::new(),
        })
    });
    let outcomes = venue.sync_backup_stops(&[lot("pos-1", 10, 1_100)], &mut ledger, 400);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Failed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), Some(BackupState::Unknown)))
    );
    assert!(
        venue
            .status(&[], 400)
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_UNKNOWN"))
    );
    // A list read too early decides nothing.
    assert!(
        venue
            .sync_backup_stops(&[lot("pos-1", 10, 1_100)], &mut ledger, 500)
            .is_empty()
    );
    // A list read after the write settled shows nothing: not proof — the
    // conditional's own read is asked (MED-2).
    broker_state(&io, 10, Vec::new(), 400 + 31_000_000_000);
    assert!(
        venue
            .sync_backup_stops(
                &[lot("pos-1", 10, 1_100)],
                &mut ledger,
                400 + 31_000_000_100,
            )
            .is_empty()
    );
    assert_eq!(io.with(|s| s.conditional_reads_asked.clone()), ["cond-1"]);
    // Its own read: not found — cleared.
    read_not_found(&io, "cond-1", 400 + 31_000_000_200);
    let outcomes = venue.sync_backup_stops(
        &[lot("pos-1", 10, 1_100)],
        &mut ledger,
        400 + 31_000_000_300,
    );
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Cleared { .. }]),
        "{outcomes:?}"
    );
}

/// Safety audit 3 MED-1: a modify Toss refused `422` (or whose answer was
/// lost) leaves our own conditional standing as it was. The list read after
/// the write settled shows it under the row's id at the old trigger: it is ours
/// by identity — adopted as Toss states it, never stated as foreign — and the
/// next sync moves it with a fresh modify.
#[test]
fn a_refused_modify_adopts_our_own_conditional_by_its_id_and_moves_it_again() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, WALL_NS + 2);
    io.with(|s| {
        s.modify_answer = Some(TossSend::Refused {
            status: 422,
            code: "invalid-request".to_string(),
            message: String::new(),
        })
    });
    let raised = [lot("pos-1", 10, 1_100)];
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, WALL_NS + 3);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Failed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), Some(BackupState::Unknown)))
    );
    // The list after the write settled: cond-1 as it was, 10 at 970.
    let settled = WALL_NS + 31_000_000_000;
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-1", 10, 970)],
        settled,
    );
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, settled + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Adopted { conditional_id, .. }]
            if conditional_id == "cond-1"),
        "{outcomes:?}"
    );
    let status = venue.status(&[], settled + 1);
    assert!(
        status
            .operator_notices
            .iter()
            .all(|line| !line.contains("BACKUP_STOP_FOREIGN")),
        "{:?}",
        status.operator_notices
    );
    assert!(
        status.backup_stops.iter().any(|stop| {
            stop.conditional_id.as_deref() == Some("cond-1")
                && stop.state == BackupState::Watching
                && stop.trigger.raw() == 970
        }),
        "{:?}",
        status.backup_stops
    );
    // The next sync moves it to the raised trigger.
    io.with(|s| s.modify_answer = None);
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, settled + 2);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { from, to, .. }]
            if from.raw() == 970 && to.raw() == 1_067),
        "{outcomes:?}"
    );
    let (modified, stop) = io.with(|s| s.conditional_modifies.last().cloned().unwrap());
    assert_eq!((modified.as_str(), stop.trigger.raw()), ("cond-1", 1_067));
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        1,
        "never a second"
    );
}

/// CRIT-4 / MED: our own SELL waits while the symbol's conditional holds more
/// than the SELL leaves; the next sync reduces it, and the SELL goes.
#[test]
fn a_sell_waits_for_its_symbols_conditional_to_be_reduced() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), 1);
    broker_state(&io, 10, Vec::new(), 2);
    let lots = [lot("pos-1", 10, 1_000)];
    venue.sync_backup_stops(&lots, &mut ledger, 3);
    let sell = limit_plan(
        "t-sell-backup",
        "lot-1",
        Side::Sell,
        4,
        Purpose::ProtectiveExit,
        0,
        30,
    );
    let order = order_of(&sell, TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-s".to_string())]);
    let at = world.tick().unix_ns;
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_modifies[0].1.quantity.raw()),
        6,
        "reduced to what the SELL leaves"
    );
    assert!(matches!(
        venue.submit(&order, at + 2),
        BrokerSubmitOutcome::Accepted { .. }
    ));
}

/// A protective `SELL` of `shares` of lot-1, its intent `tag`.
fn exit_order(tag: &str, shares: i64, seq: u64) -> stock_execution::OrderIntent {
    order_of(
        &limit_plan(
            tag,
            "lot-1",
            Side::Sell,
            shares,
            Purpose::ProtectiveExit,
            0,
            seq,
        ),
        TimeInForce::Day,
    )
}

/// Toss's row of our own `SELL` `order_id` (`shares` ordered, `filled` of them
/// filled) in `status`, received at `at`.
fn sell_row(
    order_id: &str,
    status: TossOrderStatus,
    shares: i64,
    filled: i64,
    at: i64,
) -> TossOrderRow {
    let mut sold = row(order_id, status, filled, at, true);
    sold.side = Side::Sell;
    sold.quantity = TossDec::new(shares.into(), 0);
    sold
}

/// Safety audit 3 HIGH-1: a full exit waits while its symbol's conditional is
/// cancelled for it; at its next send the symbol has no conditional, so the
/// SELL goes and its hold goes with it. Once it fills and the lot closes, a
/// re-entry on the symbol a moment later — inside the old hold's 5 s — is
/// backed in full: no hold of the old exit is left to eat its shares.
#[test]
fn a_full_exit_that_fills_leaves_no_hold_and_a_reentry_is_backed_in_full() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1);
    let exit = exit_order("t-exit-fill", 10, 50);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-exit".to_string())]);
    // Drive 1: the conditional holds all 10 — the SELL waits.
    assert!(matches!(
        venue.submit(&exit, WALL_NS + 3),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 4);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Cancelled { .. }]),
        "{outcomes:?}"
    );
    // Drive 2: no conditional on the symbol — the SELL goes, unheld.
    assert!(matches!(
        venue.submit(&exit, WALL_NS + 5),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    // It fills; the lot closes and the broker holds none.
    io.with(|s| {
        s.rows.push(sell_row(
            "ord-exit",
            TossOrderStatus::Filled,
            10,
            10,
            WALL_NS + 6,
        ))
    });
    venue.poll(&[], WALL_NS + 6);
    broker_state(&io, 0, Vec::new(), WALL_NS + 7);
    assert!(
        venue
            .sync_backup_stops(&[], &mut ledger, WALL_NS + 8)
            .is_empty()
    );
    // A re-entry of 10: backed in full.
    broker_state(&io, 10, Vec::new(), WALL_NS + 9);
    let outcomes = venue.sync_backup_stops(&[lot("pos-2", 10, 1_000)], &mut ledger, WALL_NS + 10);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates[1].quantity.raw()), 10);
}

/// Safety audit 3 HIGH-1: a full exit Toss refuses `409` (a BUY the owner
/// placed in the app works on the symbol) — again and again, each time a new
/// intent. Each one's conditional is cancelled for it, and each refused SELL
/// commits nothing, so the next sync places the backup again: the lot is never
/// left with neither a SELL nor a backup.
#[test]
fn a_full_exit_refused_409_every_time_restores_its_backup() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    io.with(|s| {
        s.create_answers = vec![TossSend::Refused {
            status: 409,
            code: "opposite-pending-order-exists".to_string(),
            message: String::new(),
        }]
    });
    let mut at = WALL_NS + 10;
    for attempt in 0..3_u64 {
        let exit = exit_order(&format!("t-exit-409-{attempt}"), 10, 60 + attempt);
        assert!(matches!(
            venue.submit(&exit, at),
            BrokerSubmitOutcome::Withdrawn { .. }
        ));
        let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 1);
        assert!(
            matches!(&outcomes[..], [BackupOutcome::Cancelled { .. }]),
            "{outcomes:?}"
        );
        match venue.submit(&exit, at + 2) {
            BrokerSubmitOutcome::Refused { refusal, .. } => {
                assert_eq!(refusal, BrokerRefusal::OppositeOrderPending);
            }
            other => panic!("expected the 409's own refusal, got {other:?}"),
        }
        // The refused SELL commits nothing: the backup stands again.
        broker_state(&io, 10, Vec::new(), at + 3);
        let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 4);
        assert!(
            matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
            "{outcomes:?}"
        );
        assert_eq!(
            io.with(|s| s.conditional_creates.last().map(|stop| stop.quantity.raw())),
            Some(10)
        );
        at += 1_000;
    }
    assert_eq!(io.with(|s| s.conditional_creates.len()), 4);
}

/// G3 8th A-2, carry-over 5 (`[U]`): a `BUY` Toss refuses `409
/// opposite-pending-order-exists` on a symbol where no `SELL` of ours works but
/// this venue's backup stop stands is stated for an operator once per account,
/// symbol and session (`BACKUP_BLOCKS_BUY`) — a notice that holds nothing:
/// nothing is escalated, the `BUY` stays the broker's refusal and the backup
/// is untouched. The same `409` on a symbol without a backup is not this.
#[test]
fn a_buy_refused_409_beside_only_the_backup_stop_is_stated_once() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    let placed = venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    assert!(
        matches!(&placed[..], [BackupOutcome::Placed { .. }]),
        "{placed:?}"
    );
    let refuse_409 = |io: &ScriptIo| {
        io.with(|s| {
            s.create_answers = vec![TossSend::Refused {
                status: 409,
                code: "opposite-pending-order-exists".to_string(),
                message: String::new(),
            }]
        })
    };
    refuse_409(&io);
    let conditionals = io.with(|s| s.conditional_creates.len());
    let mut at = WALL_NS + 10;
    for (n, intent) in ["t-add-409-1", "t-add-409-2"].into_iter().enumerate() {
        let buy = limit_plan(
            intent,
            "pos-1",
            Side::Buy,
            1,
            Purpose::Add,
            0,
            80 + n as u64,
        );
        match venue.submit(&order_of(&buy, TimeInForce::Day), at) {
            BrokerSubmitOutcome::Refused { refusal, .. } => {
                assert_eq!(refusal, BrokerRefusal::OppositeOrderPending);
            }
            other => panic!("expected the 409's own refusal, got {other:?}"),
        }
        at += 1_000;
    }
    let status = venue.status(&[], at);
    let stated: Vec<&String> = status
        .operator_notices
        .iter()
        .filter(|line| line.starts_with("BACKUP_BLOCKS_BUY"))
        .collect();
    assert_eq!(stated.len(), 1, "once a session: {stated:?}");
    assert!(stated[0].contains(SYMBOL), "{stated:?}");
    assert!(stated[0].contains("t-add-409-1"), "{stated:?}");
    assert!(
        !status
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_BLOCKS_BUY")),
        "a notice: it holds nothing"
    );
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        conditionals,
        "the backup is untouched"
    );
    assert!(io.with(|s| s.conditional_cancels.is_empty()));

    // The same 409 on a symbol with no backup stop is not this.
    let io = ScriptIo::new();
    let mut bare = self::venue(&io, 10_000_000);
    bare.seat_backups(Vec::new(), WALL_NS);
    refuse_409(&io);
    let buy = limit_plan("t-add-409-bare", "pos-1", Side::Buy, 1, Purpose::Add, 0, 90);
    let _ = bare.submit(&order_of(&buy, TimeInForce::Day), WALL_NS + 10);
    assert!(
        !bare
            .status(&[], WALL_NS + 10)
            .operator_notices
            .iter()
            .any(|line| line.starts_with("BACKUP_BLOCKS_BUY"))
    );
}

/// Safety audit 3 HIGH-1: a partial exit waits and its symbol's conditional
/// is reduced for it — and the chain never sends it again (a runner cancel, a
/// refusal before the send, the resend window closed). Its hold counts only
/// `BACKUP_SELL_HOLD_NS`; past that the conditional is modified back to the
/// whole lot.
#[test]
fn a_hold_never_sent_again_expires_and_the_backup_returns_to_full() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    let partial = exit_order("t-exit-never", 4, 70);
    let held_at = WALL_NS + 3;
    assert!(matches!(
        venue.submit(&partial, held_at),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, held_at + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_modifies[0].1.quantity.raw()), 6);
    // Inside the hold: nothing moves.
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, held_at + 2)
            .is_empty()
    );
    // Never sent again: past the hold it counts no more — back to 10.
    let expired = held_at + stock_host::execution::toss_venue::backup::BACKUP_SELL_HOLD_NS;
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, expired);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_modifies[1].1.quantity.raw()), 10);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, expired + 1)
            .is_empty()
    );
}

/// Safety audit 3 HIGH-1: lots that hold shares the broker's holdings do not
/// show, with nothing of ours selling them, are never a silent zero: whatever
/// stands is kept as it is, and once the mismatch outlasts the venue's
/// escalation age on a holdings answer received after it began, an operator is
/// told. A moment's lag of the holdings behind a fill tells nobody.
#[test]
fn lots_the_broker_does_not_show_are_kept_and_told_never_silent() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    let standing = vec![conditional_of_ours("cond-1", 10, 970)];
    // The holdings show none of the lot: nothing written, nobody told yet.
    broker_state(&io, 0, standing.clone(), WALL_NS + 10);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, WALL_NS + 11)
            .is_empty()
    );
    assert!(
        venue
            .status(&[], WALL_NS + 11)
            .manual_intervention
            .is_empty()
    );
    // Still so a minute later, on a fresh holdings answer: told, still kept.
    let later = WALL_NS + 11 + 61_000_000_000;
    broker_state(&io, 0, standing, later - 1);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, later)
            .is_empty()
    );
    assert!(
        venue
            .status(&[], later)
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_UNCOVERED")),
        "an operator is told"
    );
    assert!(io.with(|s| s.conditional_cancels.is_empty() && s.conditional_modifies.is_empty()));
    // T2.2 item 3: the broker shows the shares again — covered, observed: the
    // escalation is withdrawn and holds `LIVE_ENABLE` back no more.
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-1", 10, 970)],
        later + 1,
    );
    venue.sync_backup_stops(&lots, &mut ledger, later + 2);
    let status = venue.status(&[], later + 2);
    assert!(
        !status
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_UNCOVERED")),
        "{:?}",
        status.manual_intervention
    );
    assert!(
        !status.on_blockers.contains(&"LIVE_RECONCILE_OPEN"),
        "{:?}",
        status.on_blockers
    );
}

/// A human take-profit as de's H2 books it (`HUMAN_TP`): a resting `LIMIT`
/// `SELL` of `shares` at `PRICE`, purpose `REDUCE`, actor human, its intent
/// `tp:<lot>:<session>`.
fn human_take_profit(lot: &str, shares: i64, seq: u64) -> ExecutionPlan {
    let mut plan = limit_plan(
        &format!("tp:{lot}:20261014"),
        lot,
        Side::Sell,
        shares,
        Purpose::Reduce,
        0,
        seq,
    );
    plan.intents = plan
        .intents
        .into_iter()
        .map(|intent| {
            intent.with_provenance(ActionProvenance {
                book: EconomicBook::ManualLive,
                actor: ActionActor::Human,
            })
        })
        .collect();
    plan
}

/// Toss's row of the take-profit `ord-tp` (`shares` ordered, `filled` of them
/// filled) in `status`, received at `at`.
fn take_profit_row(status: TossOrderStatus, shares: i64, filled: i64, at: i64) -> TossOrderRow {
    let mut row = row("ord-tp", status, filled, at, true);
    row.side = Side::Sell;
    row.quantity = TossDec::new(shares.into(), 0);
    row
}

/// Item H (lead 6e 2026-10-14): a working `SELL` of the account on the symbol
/// commits its shares at Toss whatever its purpose, actor or order type, so
/// the backup stop is `min(lots, broker)` less its open remainder
/// (`toss_venue/backup.rs` `committed_sells`, read by `wanted` and
/// `backup_holds_sell`): a lot of 100 under a working human take-profit of 40
/// is backed by 60; while its cancel is not acknowledged (`PENDING_CANCEL`) the
/// 40 stay committed; once Toss's row says `CANCELED` the backup is modified
/// back to the whole lot.
#[test]
fn a_working_human_take_profit_is_left_out_of_the_backup_stop_until_its_cancel_is_acknowledged() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), 1);
    broker_state(&io, 100, Vec::new(), 2);
    let lots = [lot("pos-1", 100, 1_000)];
    // The take-profit rests at Toss before any conditional stands.
    let order = order_of(&human_take_profit("lot-1", 40, 40), TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    let at = world.tick().unix_ns;
    // A create needs a conditional list read within the last minute (never
    // beside one that may stand, backup.rs): the broker answers as of `at`.
    broker_state(&io, 100, Vec::new(), at);
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    io.with(|s| {
        s.rows
            .push(take_profit_row(TossOrderStatus::Pending, 40, 0, at + 1))
    });
    venue.poll(&[], at + 1);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 2);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_creates[0].quantity.raw()),
        60,
        "100 less the take-profit's 40"
    );
    // Its cancel asked, not acknowledged: the 40 stay committed, nothing moves.
    io.with(|s| {
        s.rows.push(take_profit_row(
            TossOrderStatus::PendingCancel,
            40,
            0,
            at + 3,
        ))
    });
    venue.poll(&[], at + 3);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, at + 4)
            .is_empty()
    );
    assert!(io.with(|s| s.conditional_modifies.is_empty()));
    // Acknowledged: the backup covers the whole lot again.
    io.with(|s| {
        s.rows
            .push(take_profit_row(TossOrderStatus::Canceled, 40, 0, at + 5))
    });
    venue.poll(&[], at + 5);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 6);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_modifies[0].1.quantity.raw()),
        100,
        "modified back to the whole lot"
    );
}

/// Item H: a partly filled take-profit commits its open remainder — 10 of 40
/// filled leaves 30 committed against a lot of 90 the broker holds, so the
/// backup of 60 stands as it is.
#[test]
fn a_partly_filled_take_profit_commits_its_open_remainder() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), 1);
    broker_state(&io, 100, Vec::new(), 2);
    let order = order_of(&human_take_profit("lot-1", 40, 41), TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    let at = world.tick().unix_ns;
    // A create needs a conditional list read within the last minute.
    broker_state(&io, 100, Vec::new(), at);
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    venue.sync_backup_stops(&[lot("pos-1", 100, 1_000)], &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_creates[0].quantity.raw()), 60);
    io.with(|s| {
        s.rows.push(take_profit_row(
            TossOrderStatus::PartialFilled,
            40,
            10,
            at + 2,
        ))
    });
    venue.poll(&[], at + 2);
    broker_state(
        &io,
        90,
        vec![conditional_of_ours("cond-1", 60, 970)],
        at + 3,
    );
    assert!(
        venue
            .sync_backup_stops(&[lot("pos-1", 90, 1_000)], &mut ledger, at + 4)
            .is_empty(),
        "90 less the 30 still open is the 60 standing"
    );
    assert!(io.with(|s| s.conditional_modifies.is_empty()));
}

/// A person's priced `REDUCE` / `EXIT` of `lot` as the runtime books it
/// (`STAGE-BOUNDARIES.md` §9-3): a resting `LIMIT` `SELL` of `shares` at
/// `PRICE`, purpose `REDUCE`, actor human, its intent `intent`.
fn person_sell(intent: &str, lot: &str, shares: i64, seq: u64) -> stock_execution::OrderIntent {
    order_of(&person_plan(intent, lot, shares, seq), TimeInForce::Day)
}

/// [`person_sell`]'s plan.
fn person_plan(intent: &str, lot: &str, shares: i64, seq: u64) -> ExecutionPlan {
    let mut plan = limit_plan(intent, lot, Side::Sell, shares, Purpose::Reduce, 0, seq);
    plan.intents = plan
        .intents
        .into_iter()
        .map(|each| {
            each.with_provenance(ActionProvenance {
                book: EconomicBook::ManualLive,
                actor: ActionActor::Human,
            })
        })
        .collect();
    plan
}

/// A person's take-profit touch order as management sends it (`HUMAN_TP`,
/// §9-3, audit #5 HIGH-2): the lot's whole `shares` as one `LIMIT` `DAY` reduce
/// at the line, actor human, its intent the decision's own spelling
/// `pm:<lot>:HUMAN_TP:<ns>` (`composition::manage::is_take_profit_intent`).
fn touch_order(lot: &str, shares: i64, seq: u64) -> stock_execution::OrderIntent {
    order_of(&touch_plan(lot, shares, seq), TimeInForce::Day)
}

/// [`touch_order`]'s plan.
fn touch_plan(lot: &str, shares: i64, seq: u64) -> ExecutionPlan {
    person_plan(&format!("pm:{lot}:HUMAN_TP:{seq}"), lot, shares, seq)
}

/// Safety audit #6 MED-2, #7 F3: a person's take-profit touch order is leased
/// to management's renewals. With none from the venue's first word (a
/// restarted execd that found no runtime), the order works on through the
/// lease; past it the venue cancels it itself — once — and tells an operator
/// (`TP_LEASE_EXPIRED`), and once Toss's row says it ended the backup stop
/// takes the whole lot back.
#[test]
fn a_take_profit_touch_order_past_its_lease_is_cancelled_once_and_its_backup_restored() {
    use stock_host::execution::toss_venue::{OrderOrigin, TP_LEASE_EXPIRED, TP_LEASE_NS};
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 100, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 100, Vec::new(), WALL_NS + 1);
    let down = WALL_NS + 2;
    venue.note_runtime_renewal(None, down);
    let touch = touch_order("lot-1", 100, 90);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    assert!(matches!(
        venue.submit(&touch, down),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    io.with(|s| {
        s.rows
            .push(take_profit_row(TossOrderStatus::Pending, 100, 0, down + 1))
    });
    venue.poll(&[], down + 1);
    // The touch order commits the whole lot: no backup stands meanwhile.
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, down + 2)
            .is_empty()
    );
    assert!(io.with(|s| s.conditional_creates.is_empty()));
    // Through the lease: nothing cancelled, nobody told.
    let lease_end = down + TP_LEASE_NS;
    venue.note_runtime_renewal(None, lease_end);
    venue.poll(&[], lease_end);
    assert!(io.with(|s| s.cancels.is_empty()));
    assert!(venue.status(&[], lease_end).operator_notices.is_empty());
    // Past it: cancelled once, an operator told once.
    let past = lease_end + 1;
    venue.note_runtime_renewal(None, past);
    venue.poll(&[], past);
    let later = past + 10_000_000_000;
    venue.note_runtime_renewal(None, later);
    venue.poll(&[], later);
    assert_eq!(
        io.with(|s| s.cancels.clone()),
        ["ord-tp".to_string()],
        "sent once"
    );
    let notices = venue.status(&[], later).operator_notices;
    assert_eq!(
        notices
            .iter()
            .filter(|line| line.starts_with(TP_LEASE_EXPIRED) && line.contains(touch.intent_id()))
            .count(),
        1,
        "{notices:?}"
    );
    // Toss says it ended: the backup stop covers the whole lot again.
    let ended = later + 1_000_000_000;
    io.with(|s| {
        s.rows
            .push(take_profit_row(TossOrderStatus::Canceled, 100, 0, ended))
    });
    venue.poll(&[], ended);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, ended + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_creates[0].quantity.raw()),
        100,
        "the whole lot backed again"
    );
    assert_eq!(io.with(|s| s.cancels.len()), 1, "never a second");
}

/// Safety audit #6 MED-2, #7 F3: a renewal inside the lease ends its episode —
/// the touch order is left working, and the lease runs again from the
/// renewal — while a renewal the driver keeps stating unchanged (pings that
/// arrive with no newly steered tick: the pipe up, management not steering)
/// renews nothing, and the lease runs out from it. The lease never touches
/// another `SELL`: a person's priced `EXIT` and a protective exit beside the
/// touch order work on when it is cancelled.
#[test]
fn a_renewal_inside_the_lease_leaves_the_touch_order_and_no_other_sell_is_leased() {
    use stock_host::execution::toss_venue::{OrderOrigin, TP_LEASE_NS};
    const SECOND: i64 = 1_000_000_000;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let t0 = WALL_NS;
    venue.note_runtime_renewal(Some(t0), t0);
    io.with(|s| {
        s.create_answers = vec![
            TossSend::Accepted("ord-tp".to_string()),
            TossSend::Accepted("ord-exit".to_string()),
            TossSend::Accepted("ord-protect".to_string()),
        ]
    });
    let touch = touch_order("lot-1", 40, 91);
    let exit = person_sell("t-person-exit", "lot-1", 30, 92);
    let protect = exit_order("t-protect", 30, 93);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    venue.note_origin(exit.intent_id(), OrderOrigin::Human);
    venue.note_origin(protect.intent_id(), OrderOrigin::Auto);
    for order in [&touch, &exit, &protect] {
        assert!(matches!(
            venue.submit(order, t0),
            BrokerSubmitOutcome::Accepted { .. }
        ));
    }
    // No new renewal from 0 s to 20 s, one at 25 s: never past the lease.
    venue.note_runtime_renewal(Some(t0), t0 + 20 * SECOND);
    venue.poll(&[], t0 + 20 * SECOND);
    venue.note_runtime_renewal(Some(t0 + 25 * SECOND), t0 + 40 * SECOND);
    venue.poll(&[], t0 + 40 * SECOND);
    // The last renewal at 50 s, then the same one stated on and on: its own
    // lease, from 50 s.
    let last = Some(t0 + 50 * SECOND);
    venue.note_runtime_renewal(last, t0 + 50 * SECOND);
    venue.poll(&[], t0 + 50 * SECOND);
    venue.note_runtime_renewal(last, t0 + 50 * SECOND + TP_LEASE_NS);
    venue.poll(&[], t0 + 50 * SECOND + TP_LEASE_NS);
    assert!(
        io.with(|s| s.cancels.is_empty()),
        "a renewal inside the lease cancels nothing"
    );
    assert!(
        venue
            .status(&[], t0 + 50 * SECOND + TP_LEASE_NS)
            .operator_notices
            .is_empty()
    );
    // Past the new lease, still the same renewal: the touch order alone is
    // cancelled.
    venue.note_runtime_renewal(last, t0 + 50 * SECOND + TP_LEASE_NS + 1);
    venue.poll(&[], t0 + 50 * SECOND + TP_LEASE_NS + 1);
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-tp".to_string()]);
}

/// A `LIMIT` `BUY` of 5 (`intent`) sent straight to the venue and accepted as
/// `order_id`, its plan's origin noted `origin` as the driver notes it before
/// a drive.
fn working_buy(
    venue: &mut TossLiveVenue,
    io: &ScriptIo,
    intent: &str,
    order_id: &str,
    origin: stock_host::execution::toss_venue::OrderOrigin,
    seq: u64,
) {
    let buy = order_of(
        &limit_plan(intent, "lot-2", Side::Buy, 5, Purpose::Add, 0, seq),
        TimeInForce::Day,
    );
    venue.note_origin(intent, origin);
    io.with(|s| s.create_answers = vec![TossSend::Accepted(order_id.to_string())]);
    assert!(matches!(
        venue.submit(&buy, WALL_NS),
        BrokerSubmitOutcome::Accepted { .. }
    ));
}

/// The refusal a `SELL` beside a `BUY` it must not cancel meets (safety audit
/// #6 LOW-2): `OPPOSITE_ORDER_PENDING` under `OPPOSITE_BUY_KEPT`, its message
/// the reason.
fn refused_beside_a_kept_buy(outcome: BrokerSubmitOutcome) -> String {
    match outcome {
        BrokerSubmitOutcome::Refused { refusal, code, msg } => {
            assert_eq!(refusal, BrokerRefusal::OppositeOrderPending);
            assert_eq!(code, stock_host::execution::toss_venue::OPPOSITE_BUY_KEPT);
            msg
        }
        other => panic!("expected OPPOSITE_BUY_KEPT, got {other:?}"),
    }
}

/// Safety audit #6 LOW-2 (§9-3: a person's order never cancels another order):
/// a person's priced `EXIT` — or their market one, admitted as a protective
/// exit — beside a `BUY` a person placed, or one whose plan states no origin,
/// is not sent and cancels nothing: refused `OPPOSITE_ORDER_PENDING` under
/// `OPPOSITE_BUY_KEPT`, naming the `BUY`. The system's protective exit beside
/// the same `BUY` still cancels it first.
#[test]
fn a_persons_sell_never_cancels_a_persons_buy_and_a_protective_exit_still_does() {
    use stock_host::execution::toss_venue::OrderOrigin;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-person",
        "ord-1",
        OrderOrigin::Human,
        40,
    );
    let sent = io.with(|s| s.creates.len());
    for (tag, origin, purpose, seq) in [
        ("t-exit-person", OrderOrigin::Human, Purpose::Reduce, 41),
        (
            "t-exit-person-market",
            OrderOrigin::Human,
            Purpose::ProtectiveExit,
            42,
        ),
        (
            "t-exit-unstated",
            OrderOrigin::Unstated,
            Purpose::Reduce,
            43,
        ),
    ] {
        venue.note_origin("t-buy-person", origin);
        let exit = person_sell(tag, "lot-1", 5, seq);
        venue.note_origin(exit.intent_id(), OrderOrigin::Human);
        venue.admit_planned(&exit, purpose, None).unwrap();
        let why = refused_beside_a_kept_buy(venue.submit(&exit, WALL_NS + 1));
        assert!(
            why.contains("t-buy-person") && why.contains("ord-1"),
            "{tag}: {why}"
        );
    }
    assert!(io.with(|s| s.cancels.is_empty()), "nothing cancelled");
    assert_eq!(io.with(|s| s.creates.len()), sent, "nothing sent");
    // The system's protective exit beside the person's BUY: cancelled first.
    venue.note_origin("t-buy-person", OrderOrigin::Human);
    let protect = exit_order("t-protect-beside", 5, 44);
    venue.note_origin(protect.intent_id(), OrderOrigin::Auto);
    venue
        .admit_planned(&protect, Purpose::ProtectiveExit, None)
        .unwrap();
    assert!(matches!(
        venue.submit(&protect, WALL_NS + 2),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1".to_string()]);
}

/// Safety audit #6 LOW-2 (lead 2026-10-15): only the system's protective exit
/// cancels a `BUY` a person placed (AGENTS §2). The system's discretionary
/// `EXIT` or `REDUCE` beside one is refused `OPPOSITE_BUY_KEPT` and cancels
/// nothing — the runtime's back-off and escalation then put the conflict to
/// the owner — while beside the system's own `BUY` it cancels that first and
/// waits, as a person's sell does.
#[test]
fn an_automatic_discretionary_exit_never_cancels_a_persons_buy() {
    use stock_host::execution::toss_venue::OrderOrigin;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-person-beside",
        "ord-1",
        OrderOrigin::Human,
        70,
    );
    let sent = io.with(|s| s.creates.len());
    for (tag, purpose, seq) in [
        ("t-exit-auto", Purpose::Exit, 71),
        ("t-trim-auto", Purpose::Reduce, 72),
    ] {
        let exit = order_of(
            &limit_plan(tag, "lot-1", Side::Sell, 5, purpose, 0, seq),
            TimeInForce::Day,
        );
        venue.note_origin(exit.intent_id(), OrderOrigin::Auto);
        venue.admit_planned(&exit, purpose, None).unwrap();
        let why = refused_beside_a_kept_buy(venue.submit(&exit, WALL_NS + 1));
        assert!(
            why.contains("t-buy-person-beside") && why.contains("discretionary"),
            "{tag}: {why}"
        );
    }
    assert!(io.with(|s| s.cancels.is_empty()), "nothing cancelled");
    assert_eq!(io.with(|s| s.creates.len()), sent, "nothing sent");
    // Beside the system's own BUY only: that BUY is cancelled first.
    venue.note_origin("t-buy-person-beside", OrderOrigin::Auto);
    let exit = order_of(
        &limit_plan(
            "t-exit-auto-2",
            "lot-1",
            Side::Sell,
            5,
            Purpose::Exit,
            0,
            73,
        ),
        TimeInForce::Day,
    );
    venue.note_origin(exit.intent_id(), OrderOrigin::Auto);
    venue.admit_planned(&exit, Purpose::Exit, None).unwrap();
    assert!(matches!(
        venue.submit(&exit, WALL_NS + 2),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1".to_string()]);
}

/// Safety audit #6 LOW-2: a system `BUY` found beside a person's `SELL` (the
/// runtime holds one there, `HUMAN_SELL_RESTING`) is cancelled for it — the
/// person's `SELL` waits for its row, then goes. With a person's `BUY` there
/// as well, the `SELL` is refused and neither `BUY` is cancelled.
#[test]
fn a_persons_sell_cancels_only_a_system_buy_found_beside_it() {
    use stock_host::execution::toss_venue::OrderOrigin;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-system",
        "ord-1",
        OrderOrigin::Auto,
        50,
    );
    let exit = person_sell("t-exit-beside-system", "lot-1", 5, 51);
    venue.note_origin(exit.intent_id(), OrderOrigin::Human);
    assert!(matches!(
        venue.submit(&exit, WALL_NS + 1),
        BrokerSubmitOutcome::Withdrawn { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-1".to_string()]);
    io.with(|s| {
        s.rows.push(row(
            "ord-1",
            TossOrderStatus::Canceled,
            0,
            WALL_NS + 2,
            false,
        ))
    });
    venue.poll(&[], WALL_NS + 2);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-exit".to_string())]);
    assert!(matches!(
        venue.submit(&exit, WALL_NS + 3),
        BrokerSubmitOutcome::Accepted { .. }
    ));

    // A system BUY and a person's BUY: refused, neither cancelled.
    working_buy(
        &mut venue,
        &io,
        "t-buy-system-2",
        "ord-2",
        OrderOrigin::Auto,
        52,
    );
    working_buy(
        &mut venue,
        &io,
        "t-buy-person-2",
        "ord-3",
        OrderOrigin::Human,
        53,
    );
    let both = person_sell("t-exit-beside-both", "lot-1", 5, 54);
    venue.note_origin(both.intent_id(), OrderOrigin::Human);
    let why = refused_beside_a_kept_buy(venue.submit(&both, WALL_NS + 4));
    assert!(
        why.contains("t-buy-person-2") && !why.contains("t-buy-system-2"),
        "{why}"
    );
    assert_eq!(io.with(|s| s.cancels.len()), 1, "nothing more cancelled");
}

/// Safety audit #6 LOW-2: a take-profit touch order never cancels a `BUY` —
/// not even the system's. Management never sends one beside a working `BUY`;
/// found so anyway, it is refused under `OPPOSITE_BUY_KEPT`, and nothing is
/// cancelled or sent.
#[test]
fn a_take_profit_touch_order_never_cancels_a_buy() {
    use stock_host::execution::toss_venue::OrderOrigin;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-beside-tp",
        "ord-1",
        OrderOrigin::Auto,
        60,
    );
    let sent = io.with(|s| s.creates.len());
    let touch = touch_order("lot-1", 5, 61);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    let why = refused_beside_a_kept_buy(venue.submit(&touch, WALL_NS + 1));
    assert!(why.contains("t-buy-beside-tp"), "{why}");
    assert!(io.with(|s| s.cancels.is_empty()), "nothing cancelled");
    assert_eq!(io.with(|s| s.creates.len()), sent, "nothing sent");
}

/// Toss's refusal of a cancel under `code` (`status`).
fn cancel_refused(status: u16, code: &str) -> TossSend<String> {
    TossSend::Refused {
        status,
        code: code.to_string(),
        message: "-".to_string(),
    }
}

/// The system's protective exit `protect` sent at `at`, which waits behind
/// the account's BUY (`Withdrawn`); the cancels sent so far.
fn exit_waits(
    venue: &mut TossLiveVenue,
    io: &ScriptIo,
    protect: &stock_execution::OrderIntent,
    at: i64,
) -> usize {
    assert!(
        matches!(
            venue.submit(protect, at),
            BrokerSubmitOutcome::Withdrawn { .. }
        ),
        "the exit waits for the BUY"
    );
    io.with(|s| s.cancels.len())
}

/// Safety audit #7 follow-up 1 (AGENTS §2): when Toss refuses the venue's
/// cancel of a BUY the system's protective exit waits on, the BUY is asked
/// again — after a pause that doubles from 1 s, never on every send — for as
/// long as the exit waits; once a cancel is taken nothing more is sent, and
/// the exit goes when the BUY's row says it ended.
#[test]
fn a_refused_buy_cancel_is_asked_again_with_a_doubling_backoff_while_a_protective_exit_waits() {
    use stock_host::execution::toss_venue::{BUY_CANCEL_RETRY_BASE_NS, OrderOrigin};
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-held",
        "ord-1",
        OrderOrigin::Auto,
        80,
    );
    io.with(|s| {
        s.cancel_answers = vec![
            cancel_refused(422, "cancel-restricted"),
            cancel_refused(409, "already-processing"),
        ]
        .into()
    });
    let protect = exit_order("t-protect-held", 5, 81);
    let base = BUY_CANCEL_RETRY_BASE_NS;
    let t0 = WALL_NS + 1;
    assert_eq!(exit_waits(&mut venue, &io, &protect, t0), 1, "first try");
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + base / 2),
        1,
        "inside the first pause: nothing sent"
    );
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + base),
        2,
        "after 1 s: asked again"
    );
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + base + 2 * base - 1),
        2,
        "the pause doubled to 2 s"
    );
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + 3 * base),
        3,
        "asked again, and taken"
    );
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + 60 * base),
        3,
        "a cancel taken is never sent again"
    );
    // The BUY's row says it ended: the exit goes.
    let ended = t0 + 61 * base;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Canceled, 0, ended, false));
        s.create_answers = vec![TossSend::Accepted("ord-exit".to_string())];
    });
    venue.poll(&[], ended);
    assert!(matches!(
        venue.submit(&protect, ended + 1),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    assert_eq!(io.with(|s| s.cancels.len()), 3);
}

/// Safety audit #7 follow-up 1: a cancel Toss took and then refused (its
/// `CANCEL_REJECTED` row) leaves the BUY working — it is asked again after
/// the backoff, never left behind the refusal.
#[test]
fn a_buy_cancel_toss_took_and_then_refused_is_asked_again_after_the_backoff() {
    use stock_host::execution::toss_venue::{BUY_CANCEL_RETRY_BASE_NS, OrderOrigin};
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    working_buy(
        &mut venue,
        &io,
        "t-buy-refused",
        "ord-1",
        OrderOrigin::Auto,
        82,
    );
    let protect = exit_order("t-protect-refused", 5, 83);
    let t0 = WALL_NS + 1;
    assert_eq!(exit_waits(&mut venue, &io, &protect, t0), 1, "taken");
    io.with(|s| {
        s.rows.push(row(
            "ord-1-cancel",
            TossOrderStatus::CancelRejected,
            0,
            t0 + 1,
            false,
        ))
    });
    venue.poll(&[], t0 + 1);
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + 2),
        1,
        "the refusal starts the pause"
    );
    assert_eq!(
        exit_waits(&mut venue, &io, &protect, t0 + 2 + BUY_CANCEL_RETRY_BASE_NS),
        2,
        "asked again after it"
    );
    assert_eq!(
        io.with(|s| s.cancels.clone()),
        ["ord-1".to_string(), "ord-1".to_string()]
    );
}

/// Safety audit #7 follow-up 1: a refusal Toss marks final (`already-filled`,
/// `already-canceled`, …) is not asked again — the order's row settles it,
/// and the exit goes once that row says the BUY ended. A row read after the
/// refusal that still shows the BUY working resumes the tries.
#[test]
fn a_final_buy_cancel_refusal_settles_from_the_rows() {
    use stock_host::execution::toss_venue::OrderOrigin;
    let protect = exit_order("t-protect-final", 5, 85);
    let t0 = WALL_NS + 1;
    // Filled: never asked again; its row lets the exit go.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        working_buy(
            &mut venue,
            &io,
            "t-buy-final",
            "ord-1",
            OrderOrigin::Auto,
            84,
        );
        io.with(|s| s.cancel_answers = vec![cancel_refused(409, "already-filled")].into());
        assert_eq!(exit_waits(&mut venue, &io, &protect, t0), 1);
        assert_eq!(
            exit_waits(&mut venue, &io, &protect, t0 + 60_000_000_000),
            1,
            "a final refusal is not asked again"
        );
        assert!(io.with(|s| s.orders_asked.contains(&"ord-1".to_string())));
        let filled = t0 + 61_000_000_000;
        io.with(|s| {
            s.rows
                .push(row("ord-1", TossOrderStatus::Filled, 5, filled, false));
            s.create_answers = vec![TossSend::Accepted("ord-exit".to_string())];
        });
        venue.poll(&[], filled);
        assert!(matches!(
            venue.submit(&protect, filled + 1),
            BrokerSubmitOutcome::Accepted { .. }
        ));
        assert_eq!(io.with(|s| s.cancels.len()), 1);
    }
    // Final in name only: a row read after it still shows the BUY working.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        working_buy(
            &mut venue,
            &io,
            "t-buy-final",
            "ord-1",
            OrderOrigin::Auto,
            84,
        );
        io.with(|s| s.cancel_answers = vec![cancel_refused(409, "already-canceled")].into());
        assert_eq!(exit_waits(&mut venue, &io, &protect, t0), 1);
        assert_eq!(
            exit_waits(&mut venue, &io, &protect, t0 + 1),
            1,
            "no row since the refusal: nothing sent"
        );
        io.with(|s| {
            s.rows
                .push(row("ord-1", TossOrderStatus::Pending, 0, t0 + 2, false))
        });
        venue.poll(&[], t0 + 2);
        assert_eq!(
            exit_waits(&mut venue, &io, &protect, t0 + 3),
            2,
            "the row says it works on: asked again"
        );
    }
}

/// Safety audit #7 follow-up 1 (AGENTS §2): the system's protective exit
/// still waiting behind a working BUY `PROTECTIVE_BUY_CANCEL_OVERDUE_NS`
/// after it was first withheld is put to an operator — once, naming the BUY —
/// while the tries go on. A person's SELL waiting behind a system BUY is not
/// escalated this way.
#[test]
fn a_protective_exit_stuck_behind_a_buy_is_escalated_once() {
    use stock_host::execution::toss_venue::{
        OrderOrigin, PROTECTIVE_BUY_CANCEL_OVERDUE_NS, PROTECTIVE_SELL_BLOCKED,
    };
    let blocked = |venue: &TossLiveVenue, at: i64| -> Vec<String> {
        venue
            .status(&[], at)
            .manual_intervention
            .into_iter()
            .filter(|line| line.contains(PROTECTIVE_SELL_BLOCKED))
            .collect()
    };
    let t0 = WALL_NS + 1;
    let due = t0 + PROTECTIVE_BUY_CANCEL_OVERDUE_NS;
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        working_buy(
            &mut venue,
            &io,
            "t-buy-stuck",
            "ord-1",
            OrderOrigin::Auto,
            86,
        );
        io.with(|s| {
            s.cancel_answers = std::iter::repeat_with(|| cancel_refused(422, "cancel-restricted"))
                .take(64)
                .collect()
        });
        let protect = exit_order("t-protect-stuck", 5, 87);
        exit_waits(&mut venue, &io, &protect, t0);
        venue.poll(&[], due - 1);
        assert!(blocked(&venue, due - 1).is_empty(), "not before its time");
        venue.poll(&[], due);
        let lines = blocked(&venue, due);
        assert!(
            matches!(&lines[..], [line]
                if line.starts_with("t-buy-stuck:") && line.contains("ord-1")),
            "{lines:?}"
        );
        exit_waits(&mut venue, &io, &protect, due + 5_000_000_000);
        venue.poll(&[], due + 5_000_000_000);
        assert_eq!(blocked(&venue, due + 5_000_000_000).len(), 1, "once");
        assert!(
            io.with(|s| s.cancels.len()) > 1,
            "the tries go on meanwhile"
        );
    }
    // A person's SELL waiting behind a system BUY: no such escalation.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        working_buy(
            &mut venue,
            &io,
            "t-buy-beside-person",
            "ord-1",
            OrderOrigin::Auto,
            88,
        );
        io.with(|s| s.cancel_answers = vec![cancel_refused(422, "cancel-restricted")].into());
        let person = person_sell("t-person-waits", "lot-1", 5, 89);
        venue.note_origin(person.intent_id(), OrderOrigin::Human);
        exit_waits(&mut venue, &io, &person, t0);
        venue.poll(&[], due + 1);
        assert!(blocked(&venue, due + 1).is_empty());
    }
}

/// Execd's record of `plan`'s order as the live venue sent it: `ACK` under
/// `toss:<order_id>`, `LIMITED_LIVE`.
fn booked_ack(plan: &ExecutionPlan, order_id: &str) -> stock_host::execution::driver::BookedOrder {
    let order = order_of(plan, TimeInForce::Day);
    let mut record = stock_execution::OrderRecord::new(order.clone()).unwrap();
    for event in [
        OrderEvent::PreflightPassed,
        OrderEvent::Submitted {
            order_id: stock_position::OrderId::new(format!("toss:{order_id}")).unwrap(),
        },
        OrderEvent::Ack,
    ] {
        record = stock_execution::reduce_order(&record, &event).unwrap().next;
    }
    stock_host::execution::driver::BookedOrder {
        handoff: stock_host::execution::IntentHandoff {
            plan: plan.clone(),
            order,
            mode: ExecutionMode::LimitedLive,
            adopted: None,
            fees: None,
        },
        record,
        allocator: None,
        submitted_at_ns: Some(WALL_NS),
    }
}

/// Execd's record of `plan`'s order once the runtime asked to cancel it:
/// [`booked_ack`] then `CancelRequested` (`PENDING_CANCEL`).
fn booked_pending_cancel(
    plan: &ExecutionPlan,
    order_id: &str,
) -> stock_host::execution::driver::BookedOrder {
    let mut booked = booked_ack(plan, order_id);
    booked.record = stock_execution::reduce_order(&booked.record, &OrderEvent::CancelRequested)
        .unwrap()
        .next;
    booked
}

/// Safety audit #6 MED-2, #7 F1 (lead 2026-10-15): a draining venue cancels its
/// take-profit touch orders with its BUYs — at once, whatever the runtime's
/// link, once, with no lease notice. Toss's row of the order's end is restated
/// in execd's book as it is — nothing withholds it, the backup not standing
/// yet included — and the wait for the symbol's backup stop to stand again is
/// the venue's own flag ([`TossLiveVenue::backup_restore_waits`], naming the
/// symbol's lots), which execd's drain holds on, bounded, until a sync places
/// the backup. Each wait is said on the drain's own lines.
#[test]
fn a_draining_venue_restates_its_touch_orders_end_at_once_and_flags_the_backup_restore() {
    use stock_host::execution::toss_venue::{
        BackupRestoreLot, BackupRestoreWait, DRAIN_BACKUP_RESTORE_PENDING,
        DRAIN_TOUCH_ORDER_PENDING, OrderOrigin, TP_LEASE_EXPIRED,
    };
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 100, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 100, Vec::new(), WALL_NS + 1);
    venue.note_runtime_renewal(Some(WALL_NS + 1), WALL_NS + 1);
    let plan = touch_plan("lot-1", 100, 95);
    let touch = order_of(&plan, TimeInForce::Day);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    assert!(matches!(
        venue.submit(&touch, WALL_NS + 2),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    let book = [booked_ack(&plan, "ord-tp")];
    io.with(|s| {
        s.rows.push(take_profit_row(
            TossOrderStatus::Pending,
            100,
            0,
            WALL_NS + 3,
        ))
    });
    venue.poll(&book, WALL_NS + 3);
    // The touch order commits the whole lot: no backup stands meanwhile.
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, WALL_NS + 3)
            .is_empty()
    );
    assert!(io.with(|s| s.cancels.is_empty()), "renewed: no lease");
    // The drain: cancelled at once, once, said on the drain's own line.
    venue.begin_drain();
    let drained = venue.poll(&book, WALL_NS + 4);
    assert!(
        drained.anomalies.iter().any(|line| {
            line.starts_with(DRAIN_TOUCH_ORDER_PENDING)
                && line.contains("1 take-profit touch order(s) are being cancelled")
        }),
        "{:?}",
        drained.anomalies
    );
    venue.poll(&book, WALL_NS + 5);
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-tp".to_string()]);
    let status = venue.status(&book, WALL_NS + 5);
    assert!(
        matches!(&status.working_touch_orders[..], [order]
            if order.intent_id == touch.intent_id() && order.cancel_sent),
        "{:?}",
        status.working_touch_orders
    );
    assert!(
        status
            .operator_notices
            .iter()
            .all(|line| !line.starts_with(TP_LEASE_EXPIRED)),
        "the drain is no lease"
    );
    assert!(venue.backup_restore_waits().is_empty(), "nothing ended yet");
    // Toss's row ends it: its symbol's backup stop is to be placed again.
    let canceled = |at: i64| {
        let mut row = take_profit_row(TossOrderStatus::Canceled, 100, 0, at);
        row.realtime = false;
        row
    };
    io.with(|s| s.rows.push(canceled(WALL_NS + 6)));
    let polled = venue.poll(&book, WALL_NS + 6);
    assert!(
        polled
            .anomalies
            .iter()
            .any(|line| line.starts_with(DRAIN_BACKUP_RESTORE_PENDING) && line.contains(SYMBOL)),
        "{:?}",
        polled.anomalies
    );
    assert_eq!(
        venue.status(&book, WALL_NS + 6).backup_restore_pending,
        venue.backup_restore_waits(),
        "the status states each with its lots and backup row (safety audit #7 follow-up 3)"
    );
    assert_eq!(
        venue.backup_restore_waits(),
        [BackupRestoreWait {
            account_id: ACCOUNT_KR.to_string(),
            symbol: SYMBOL.to_string(),
            since_ns: WALL_NS + 6,
            lots: vec![BackupRestoreLot {
                lot_key: "pos-1".to_string(),
                qty: "100".to_string(),
                stop: "1000".to_string(),
            }],
            backup: None,
        }],
        "the venue-side flag names the symbol, its lots and that no backup stands"
    );
    // Its end is asked of Toss by GET, and the GET row's answer is restated
    // at once — the backup still not placed again.
    assert!(matches!(
        venue.check_working(&book[0], WALL_NS + 7),
        WorkingVerdict::Waiting(_)
    ));
    io.with(|s| s.rows.push(canceled(WALL_NS + 8)));
    venue.poll(&book, WALL_NS + 8);
    match venue.check_working(&book[0], WALL_NS + 9) {
        WorkingVerdict::Resolve(resolution) => {
            assert_eq!(
                resolution.observed,
                stock_domain::execution::OrderState::Cancelled
            );
        }
        other => panic!("expected the end restated at once, got {other:?}"),
    }
    assert_eq!(
        venue
            .status(&book, WALL_NS + 9)
            .backup_restore_pending
            .iter()
            .map(|wait| wait.symbol.as_str())
            .collect::<Vec<_>>(),
        [SYMBOL],
        "the flag stands apart from the order's end"
    );
    // A sync places the backup: the flag clears.
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 10);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates[0].quantity.raw()), 100);
    assert!(
        venue
            .status(&book, WALL_NS + 10)
            .backup_restore_pending
            .is_empty()
    );
    assert!(venue.backup_restore_waits().is_empty());
    assert_eq!(io.with(|s| s.cancels.len()), 1, "never a second");
}

/// Safety audit #7 F1: a cancel the runtime asks for a touch order the
/// drain (or its lease) already cancelled adopts that cancel in flight — no
/// second `cancelOrder` — and is answered from Toss's rows: nothing until the
/// order has ended, then its `CancelAck`. Once adopted, the order's end is the
/// cancel's to answer, not a row restatement's.
#[test]
fn a_runtime_cancel_adopts_the_drains_own_cancel_of_a_touch_order() {
    use stock_host::execution::BrokerCancelOutcome;
    use stock_host::execution::toss_venue::OrderOrigin;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    venue.note_runtime_renewal(Some(WALL_NS + 1), WALL_NS + 1);
    let plan = touch_plan("lot-1", 100, 96);
    let touch = order_of(&plan, TimeInForce::Day);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    assert!(matches!(
        venue.submit(&touch, WALL_NS + 2),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    let book = [booked_ack(&plan, "ord-tp")];
    venue.begin_drain();
    venue.poll(&book, WALL_NS + 3);
    assert_eq!(io.with(|s| s.cancels.clone()), ["ord-tp".to_string()]);
    // The stop breaches: management asks the touch order to cancel first.
    let asked = booked_pending_cancel(&plan, "ord-tp");
    let asked_book = [asked.clone()];
    venue.poll(&asked_book, WALL_NS + 4);
    match venue.cancel(&asked.record, WALL_NS + 4) {
        BrokerCancelOutcome::Answered(events) => assert!(events.is_empty(), "{events:?}"),
        other => panic!("expected the adopted cancel pending, got {other:?}"),
    }
    assert_eq!(
        io.with(|s| s.cancels.len()),
        1,
        "the drain's cancel is adopted, never a second cancelOrder"
    );
    // Toss ends it: the runtime's cancel is answered from the row.
    io.with(|s| {
        let mut row = take_profit_row(TossOrderStatus::Canceled, 100, 0, WALL_NS + 5);
        row.realtime = false;
        s.rows.push(row);
    });
    venue.poll(&asked_book, WALL_NS + 5);
    assert!(
        matches!(
            venue.check_working(&asked, WALL_NS + 5),
            WorkingVerdict::Fine
        ),
        "an adopted cancel answers the end itself"
    );
    match venue.cancel(&asked.record, WALL_NS + 6) {
        BrokerCancelOutcome::Answered(events) => assert!(
            matches!(&events[..], [OrderEvent::CancelAck { cancelled_qty }]
                if cancelled_qty.raw() == 100),
            "{events:?}"
        ),
        other => panic!("expected the CancelAck, got {other:?}"),
    }
    assert_eq!(io.with(|s| s.cancels.len()), 1, "never a second");
}

/// Safety audit #7 F1: a cancel of the venue's own that Toss refused is
/// settled — never left to answer a later cancel with a stale refusal or to
/// block the lease's next try. The drain tries its touch order's cancel again
/// (paced), and a runtime cancel after that adopts the new one.
#[test]
fn a_refused_own_cancel_is_settled_and_tried_again_without_a_stale_episode() {
    use stock_host::execution::BrokerCancelOutcome;
    use stock_host::execution::toss_venue::{OrderOrigin, RESEND_PACE_NS};
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    venue.note_runtime_renewal(Some(WALL_NS + 1), WALL_NS + 1);
    let plan = touch_plan("lot-1", 100, 97);
    let touch = order_of(&plan, TimeInForce::Day);
    venue.note_origin(touch.intent_id(), OrderOrigin::Human);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    assert!(matches!(
        venue.submit(&touch, WALL_NS + 2),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    let book = [booked_ack(&plan, "ord-tp")];
    venue.begin_drain();
    venue.poll(&book, WALL_NS + 3);
    assert_eq!(io.with(|s| s.cancels.len()), 1);
    // Toss refuses the drain's cancel: the order works on.
    io.with(|s| {
        s.rows.push(row(
            "ord-tp-cancel",
            TossOrderStatus::CancelRejected,
            0,
            WALL_NS + 4,
            false,
        ))
    });
    venue.poll(&book, WALL_NS + 4);
    // Paced, then tried again: the refused episode no longer blocks it.
    let retry = WALL_NS + 3 + RESEND_PACE_NS;
    venue.poll(&book, retry);
    assert_eq!(
        io.with(|s| s.cancels.clone()),
        ["ord-tp".to_string(), "ord-tp".to_string()],
        "tried again once the refusal settled"
    );
    // A runtime cancel now adopts the second, in flight: nothing more sent,
    // and no stale refusal answered.
    let asked = booked_pending_cancel(&plan, "ord-tp");
    match venue.cancel(&asked.record, retry + 1) {
        BrokerCancelOutcome::Answered(events) => assert!(events.is_empty(), "{events:?}"),
        other => panic!("expected the adopted cancel pending, got {other:?}"),
    }
    assert_eq!(io.with(|s| s.cancels.len()), 2, "no third cancelOrder");
}

/// One day, ns.
const DAY_NS: i64 = 86_400 * 1_000_000_000;
/// 2026-09-20 00:00 UTC, a wall instant the expiry dates are judged from.
const WALL_NS: i64 = 1_789_862_400 * 1_000_000_000;

/// Re-audit 2: a backup stop unchanged for months does not lapse — its
/// expiry is set well inside the spec's year, and once it is within the
/// renewal window a modify restates it with a fresh one, its shares and
/// trigger as they were.
#[test]
fn a_backup_stop_near_its_expiry_is_renewed_by_a_modify() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    let placed = io.with(|s| s.conditional_creates[0].clone());
    assert!(
        placed.expire_date.as_str() > "2027-09-01",
        "set far inside the spec's year: {}",
        placed.expire_date
    );
    // Months later, still outside the window: nothing written.
    let later = WALL_NS
        + (stock_host::execution::toss_venue::BACKUP_STOP_LIFETIME_DAYS
            - stock_host::execution::toss_venue::BACKUP_STOP_RENEW_WITHIN_DAYS
            - 2)
            * DAY_NS;
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, later)
            .is_empty()
    );
    assert!(io.with(|s| s.conditional_modifies.is_empty()));
    // Inside the window: renewed — the same shares and trigger, a later expiry.
    let due = later + 3 * DAY_NS;
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, due);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Renewed { expire_date, .. }]
            if expire_date.as_str() > placed.expire_date.as_str()),
        "{outcomes:?}"
    );
    let (modified, renewed) = io.with(|s| s.conditional_modifies[0].clone());
    assert_eq!(modified, "cond-1");
    assert_eq!(
        (renewed.quantity, renewed.trigger),
        (placed.quantity, placed.trigger)
    );
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), Some(BackupState::Watching)))
    );
    // Renewed: nothing more to write.
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, due + 1)
            .is_empty()
    );
}

/// Re-audit 2: a `WATCHING` backup stop a later conditional list no longer
/// shows (it fired, expired, or was cancelled in the app) is `UNKNOWN`; its
/// own read confirms it gone (safety audit 3 MED-2), then an operator is told,
/// the row is cleared, and while its lot is open a new one is placed — never
/// two at once.
#[test]
fn a_vanished_backup_stop_is_settled_from_the_list_and_placed_again() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1);
    // A list read before the create settled says nothing of it.
    broker_state(&io, 10, Vec::new(), WALL_NS + 3);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, WALL_NS + 4)
            .is_empty()
    );
    // The next whole list, well after: it shows the conditional — fine.
    let shown = WALL_NS + 61_000_000_000;
    broker_state(&io, 10, vec![conditional_of_ours("cond-1", 10, 970)], shown);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, shown + 1)
            .is_empty()
    );
    // A later one does not: UNKNOWN, and its own read is asked.
    let gone = shown + 61_000_000_000;
    broker_state(&io, 10, Vec::new(), gone);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, gone + 1)
            .is_empty()
    );
    assert!(
        ledger
            .writes
            .contains(&(SYMBOL.to_string(), Some(BackupState::Unknown))),
        "UNKNOWN in the ledger first"
    );
    assert_eq!(io.with(|s| s.conditional_reads_asked.clone()), ["cond-1"]);
    assert!(
        venue.status(&[], gone + 1).manual_intervention.is_empty(),
        "nobody told on a list alone"
    );
    // Its own read: not found — it vanished.
    read_not_found(&io, "cond-1", gone + 2);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, gone + 3);
    assert!(
        matches!(&outcomes[..], [
            BackupOutcome::Vanished { conditional_id, .. },
            BackupOutcome::Cleared { .. },
        ] if conditional_id == "cond-1"),
        "{outcomes:?}"
    );
    assert!(
        venue
            .status(&[], gone + 3)
            .manual_intervention
            .iter()
            .any(|line| line.contains("BACKUP_STOP_VANISHED")),
        "an operator is told"
    );
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        1,
        "nothing placed beside it while it was unsettled"
    );
    // The lot is still open: the next sync places a new one.
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, gone + 4);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates.len()), 2);
}

/// Safety audit 3 MED-2: one list that omits our `WATCHING` conditional is not
/// proof it is gone. Its own read decides: here it still stands (the list
/// lagged) — the row is ours again as Toss states it, nothing is created beside
/// it and nobody is told.
#[test]
fn a_lagging_list_is_settled_by_the_conditionals_own_read_and_keeps_the_row() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    let standing = conditional_of_ours("cond-1", 10, 970);
    let shown = WALL_NS + 61_000_000_000;
    broker_state(&io, 10, vec![standing.clone()], shown);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, shown + 1)
            .is_empty()
    );
    // A lagging list omits it: UNKNOWN, its own read asked.
    let lagging = shown + 61_000_000_000;
    broker_state(&io, 10, Vec::new(), lagging);
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, lagging + 1)
            .is_empty()
    );
    assert_eq!(io.with(|s| s.conditional_reads_asked.clone()), ["cond-1"]);
    // Still nothing until the read answers.
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, lagging + 2)
            .is_empty()
    );
    // It answers: standing. The row is ours again — never cleared.
    read_standing(&io, standing, lagging + 3);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, lagging + 4);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Adopted { conditional_id, .. }]
            if conditional_id == "cond-1"),
        "{outcomes:?}"
    );
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), Some(BackupState::Watching)))
    );
    assert!(
        venue
            .sync_backup_stops(&lots, &mut ledger, lagging + 5)
            .is_empty()
    );
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        1,
        "never a second"
    );
    let status = venue.status(&[], lagging + 5);
    assert!(
        status.manual_intervention.is_empty(),
        "{:?}",
        status.manual_intervention
    );
}

/// A venue whose backup on the symbol was raised once: cond-1 (10 at 970)
/// superseded by cond-2 (10 at 1067), the ledger's.
fn raised_once(io: &ScriptIo, ledger: &mut MemLedger) -> TossLiveVenue {
    let mut venue = venue(io, 10_000_000);
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], ledger, WALL_NS + 2);
    let outcomes = venue.sync_backup_stops(&[lot("pos-1", 10, 1_100)], ledger, WALL_NS + 3);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    venue
}

/// Safety audit 3 MED-2 (lead 2026-10-15): every routine list is held against
/// each settled `WATCHING` row. A conditional of our kind on its symbol whose
/// id this venue superseded, standing exactly as it was, is ours: it is
/// cancelled, and with the cancel taken nobody is told. One it cannot prove its
/// own — even with the row's very figures, as the owner's own stop set in the
/// app may have — is a notice that blocks nothing: never touched, never
/// escalated, no `LIVE_ENABLE` held back.
#[test]
fn a_superseded_duplicate_is_cancelled_and_one_not_provably_ours_is_only_a_notice() {
    let io = ScriptIo::new();
    let mut ledger = MemLedger::default();
    let mut venue = raised_once(&io, &mut ledger);
    let raised = [lot("pos-1", 10, 1_100)];
    // A routine list well after: the ledger's cond-2, our superseded cond-1
    // standing as it was, and cond-x — the row's figures, not provably ours.
    let owners = conditional_of_ours("cond-x", 10, 1_067);
    let later = WALL_NS + 61_000_000_000;
    broker_state(
        &io,
        10,
        vec![
            conditional_of_ours("cond-2", 10, 1_067),
            conditional_of_ours("cond-1", 10, 970),
            owners.clone(),
        ],
        later,
    );
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, later + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::DuplicateCancelled { conditional_id, .. }]
            if conditional_id == "cond-1"),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    let status = venue.status(&[], later + 1);
    assert!(
        status.manual_intervention.is_empty(),
        "nobody escalated: {:?}",
        status.manual_intervention
    );
    assert!(
        !status.on_blockers.contains(&"LIVE_RECONCILE_OPEN"),
        "{:?}",
        status.on_blockers
    );
    assert!(
        status
            .operator_notices
            .iter()
            .any(|line| line.contains("BACKUP_STOP_FOREIGN") && line.contains("cond-x")),
        "{:?}",
        status.operator_notices
    );
    // The next list, cond-x still standing: stated once, still never touched.
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-2", 10, 1_067), owners],
        later + 2,
    );
    assert!(
        venue
            .sync_backup_stops(&raised, &mut ledger, later + 3)
            .is_empty()
    );
    assert_eq!(
        venue.status(&[], later + 3).operator_notices,
        status.operator_notices
    );
    assert!(
        io.with(|s| !s.conditional_cancels.contains(&"cond-x".to_string())
            && !s.conditional_modifies.iter().any(|(id, _)| id == "cond-x")),
        "one not provably ours is never touched"
    );
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1);
}

/// Safety audit 3 MED-2 (lead 2026-10-15): a duplicate of ours whose cancel
/// does not take — refused, lost or not sent — is escalated
/// (`BACKUP_STOP_DUPLICATE`), and while it stands it is tried again past the
/// retry pace.
#[test]
fn a_superseded_duplicate_whose_cancel_does_not_take_is_escalated_and_tried_again() {
    let io = ScriptIo::new();
    let mut ledger = MemLedger::default();
    let mut venue = raised_once(&io, &mut ledger);
    let raised = [lot("pos-1", 10, 1_100)];
    let both = vec![
        conditional_of_ours("cond-2", 10, 1_067),
        conditional_of_ours("cond-1", 10, 970),
    ];
    io.with(|s| {
        s.conditional_cancel_answer = Some(TossSend::Unknown {
            stage: "timeout".to_string(),
        })
    });
    let later = WALL_NS + 61_000_000_000;
    broker_state(&io, 10, both.clone(), later);
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, later + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Failed { .. }]),
        "{outcomes:?}"
    );
    let told = venue.status(&[], later + 1).manual_intervention;
    assert!(
        told.iter()
            .any(|line| line.contains("BACKUP_STOP_DUPLICATE") && line.contains("cond-1")),
        "{told:?}"
    );
    // Within the retry pace: not asked again.
    broker_state(&io, 10, both.clone(), later + 2);
    assert!(
        venue
            .sync_backup_stops(&raised, &mut ledger, later + 3)
            .is_empty()
    );
    assert_eq!(io.with(|s| s.conditional_cancels.len()), 1);
    // Past it, still standing: asked again, and taken.
    io.with(|s| s.conditional_cancel_answer = None);
    let again = later + 62_000_000_000;
    broker_state(&io, 10, both, again);
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, again + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::DuplicateCancelled { conditional_id, .. }]
            if conditional_id == "cond-1"),
        "{outcomes:?}"
    );
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        ["cond-1", "cond-1"]
    );
}

/// Re-audit 5: a lost answer adopts only the conditional that is exactly the
/// ledger row — our shape, its shares, its trigger. The owner's own manual
/// conditional on the symbol is stated for an operator and never adopted,
/// modified or cancelled, and nothing is created beside it.
#[test]
fn a_lost_answer_adopts_only_the_exact_conditional_never_the_owners() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, WALL_NS + 2);
    // The stop rises and the modify's answer is lost: the row (10 at 1067)
    // waits for the list.
    io.with(|s| {
        s.modify_answer = Some(TossSend::Unknown {
            stage: "timeout".to_string(),
        })
    });
    let raised = [lot("pos-1", 10, 1_100)];
    venue.sync_backup_stops(&raised, &mut ledger, WALL_NS + 3);
    assert_eq!(
        ledger.writes.last(),
        Some(&(SYMBOL.to_string(), Some(BackupState::Unknown)))
    );
    // The list after the write settled shows the owner's own conditional on
    // the symbol (5 shares at 900) and nothing like the row: not adopted.
    let owners = conditional_of_ours("cond-owner", 5, 900);
    let settled = WALL_NS + 31_000_000_000;
    broker_state(&io, 10, vec![owners.clone()], settled);
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, settled + 1);
    assert!(
        !outcomes
            .iter()
            .any(|outcome| matches!(outcome, BackupOutcome::Adopted { .. })),
        "{outcomes:?}"
    );
    // The old conditional's own read (safety audit 3 MED-2): not found —
    // cleared, the owner's never adopted.
    read_not_found(&io, "cond-1", settled + 2);
    let outcomes = venue.sync_backup_stops(&raised, &mut ledger, settled + 3);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Cleared { .. }]),
        "{outcomes:?}"
    );
    let status = venue.status(&[], settled + 3);
    assert!(
        status
            .operator_notices
            .iter()
            .any(|line| line.contains("BACKUP_STOP_FOREIGN") && line.contains("cond-owner")),
        "{:?}",
        status.operator_notices
    );
    // Nothing created beside it, and once the lot is gone it is not cancelled.
    venue.sync_backup_stops(&raised, &mut ledger, settled + 4);
    venue.sync_backup_stops(&[], &mut ledger, settled + 5);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1);
    assert!(
        io.with(
            |s| !s.conditional_cancels.contains(&"cond-owner".to_string())
                && !s
                    .conditional_modifies
                    .iter()
                    .any(|(id, _)| id == "cond-owner")
        ),
        "an order this venue did not place is never touched"
    );

    // The exact one beside the owner's: adopted; the owner's is stated.
    let io = ScriptIo::new();
    let mut second = self::venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    second.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 10, Vec::new(), WALL_NS + 1);
    second.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, WALL_NS + 2);
    io.with(|s| {
        s.modify_answer = Some(TossSend::Unknown {
            stage: "timeout".to_string(),
        })
    });
    second.sync_backup_stops(&raised, &mut ledger, WALL_NS + 3);
    broker_state(
        &io,
        10,
        vec![owners, conditional_of_ours("cond-new", 10, 1_067)],
        settled,
    );
    let outcomes = second.sync_backup_stops(&raised, &mut ledger, settled + 1);
    assert!(
        outcomes.iter().any(|outcome| matches!(
            outcome,
            BackupOutcome::Adopted { conditional_id, .. } if conditional_id == "cond-new"
        )),
        "{outcomes:?}"
    );
    assert!(
        second
            .status(&[], settled + 1)
            .operator_notices
            .iter()
            .any(|line| line.contains("cond-owner"))
    );
}

/// Re-audit 5: at the boot's reconcile the whole conditional list is read; one
/// of our kind on a symbol with no ledger row and no live lot is stated for an
/// operator — a notice that holds nothing — and never touched.
#[test]
fn a_foreign_conditional_found_at_boot_is_stated_and_never_touched() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), WALL_NS);
    let mut foreign = conditional_of_ours("cond-z", 3, 50_000);
    foreign.symbol = "000660".to_string();
    broker_state(&io, 10, vec![foreign], WALL_NS + 1);
    assert!(
        venue
            .sync_backup_stops(&[], &mut ledger, WALL_NS + 2)
            .is_empty()
    );
    let status = venue.status(&[], WALL_NS + 2);
    assert!(
        status
            .operator_notices
            .iter()
            .any(|line| line.contains("BACKUP_STOP_FOREIGN") && line.contains("cond-z")),
        "{:?}",
        status.operator_notices
    );
    assert!(status.backup_outcomes.iter().any(|outcome| matches!(
        outcome,
        BackupOutcome::Foreign { conditional_id, .. } if conditional_id == "cond-z"
    )));
    assert!(status.manual_intervention.is_empty(), "it holds nothing");
    assert!(ledger.writes.is_empty());
    assert!(io.with(|s| s.conditional_cancels.is_empty() && s.conditional_modifies.is_empty()));
}

/// Lead 2026-10-15: the status states the Toss account the venue trades as
/// the I/O's non-secret fingerprint (what the desk holds against the broker
/// view's), none before the account resolved; a venue execd did not open
/// states none.
#[test]
fn the_status_states_the_accounts_fingerprint_never_its_number() {
    let io = ScriptIo::new();
    let venue = venue(&io, 10_000_000);
    assert_eq!(venue.status(&[], 1).account_fingerprint, None);
    io.with(|s| s.account_fingerprint = Some("6b86b273ff34fce1".to_string()));
    let status = venue.status(&[], 2);
    assert_eq!(
        status.account_fingerprint.as_deref(),
        Some("6b86b273ff34fce1")
    );
    assert_eq!(
        serde_json::to_value(&status).unwrap()["account_fingerprint"],
        "6b86b273ff34fce1"
    );
    let disabled = stock_host::execution::toss_venue::LiveVenueStatus::disabled(
        ACCOUNT_KR,
        "LIVE_CLIENT_ABSENT",
        "built without toss-live",
    );
    assert_eq!(disabled.account_fingerprint, None);
}

/// Without the order sender (a build without `toss-live-order`) nothing is
/// sent and the venue says so: the deployment's half of the lock is off.
#[test]
fn a_venue_without_the_order_sender_sends_nothing_and_states_it() {
    let io = ScriptIo::new();
    io.with(|s| s.capable = false);
    let mut venue = venue(&io, 10_000_000);
    let (evidence, _) = venue.approval_evidence();
    assert!(
        !evidence.enable_trading(),
        "no sender: not a declared live account"
    );
    assert!(
        venue
            .sync_backup_stops(&[], &mut NoBackupLedger, 1)
            .is_empty()
    );
    let status = venue.status(&[], 1);
    assert!(status.on_blockers.contains(&"LIVE_ORDER_FEATURE_ABSENT"));
    assert!(!status.order_capability);
}

// ── capital actions and the backup stop (8th audit part B) ───────────────────

/// A lot of the world's instrument on the basis `rebases` leave it on.
fn lot_on(key: &str, shares: i64, stop: i64, rebases: Vec<LotRebase>) -> LiveLotProtection {
    LiveLotProtection {
        rebases,
        ..lot(key, shares, stop)
    }
}

/// `action` applied to a lot: ex `ex_date` (`Date32`), prices divided by
/// `num / den`.
fn rebase(action: &str, ex_date: i32, num: i64, den: i64) -> LotRebase {
    LotRebase {
        action_id: action.to_string(),
        ex_date,
        price_factor: stock_position::QtyFactor::new(num, den).unwrap(),
    }
}

/// 2026-09-21, the ex-date of these tests (`Date32`), and its KST midnight.
const EX_DATE: i32 = 20_717;

fn ex_midnight() -> i64 {
    stock_host::execution::share_actions::midnight_of(MarketId::Kr, EX_DATE)
        .unwrap()
        .1
}

/// The ledger states `CA-1` begun at the ex-date's midnight, seen at `at`.
fn ledger_states_ca1(venue: &mut TossLiveVenue, at: i64) {
    venue.note_ledger_actions(
        instrument().as_str(),
        Ok(vec![LedgerAction {
            identity: "CA-1".to_string(),
            boundary_ns: ex_midnight(),
        }]),
        at,
    );
}

/// A backup stop of 100 at 9,700 placed for a lot of 100 stopped at 10,000
/// before the ex-date (`cond-1`).
fn placed_before_the_ex_date(io: &ScriptIo, venue: &mut TossLiveVenue, ledger: &mut MemLedger) {
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(io, 100, Vec::new(), WALL_NS + 1);
    let outcomes = venue.sync_backup_stops(&[lot("pos-1", 100, 10_000)], ledger, WALL_NS + 2);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates[0].trigger.raw()), 9_700);
}

/// 8th audit part B: a 2:1 split applied to a live lot (its stop 10,000 →
/// 5,000, its 100 shares → 200) puts the standing backup on the new basis
/// before the ex-date's session — cancelled and placed again (never a modify:
/// Toss may have adjusted the conditional itself) at the stored trigger
/// divided by the split, raise-only against the lots' own — never left at the
/// old 9,700, which would sell the whole position at the relisting.
#[test]
fn a_split_on_a_live_lot_replaces_the_backup_stop_on_the_new_basis() {
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_REBASED;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    // The ex-date's midnight: the runtime re-bases the lot, the broker shows 200.
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    ledger_states_ca1(&mut venue, at);
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert!(
        io.with(|s| s.conditional_modifies.is_empty()),
        "replaced, never modified"
    );
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 4_850, "9,700 / 2 on the tick grid");
    assert_eq!(placed.quantity.raw(), 200);
    assert!(placed.trigger.raw() < 5_000, "never above the new stop");
    assert!(
        venue
            .status(&[], at + 1)
            .operator_notices
            .iter()
            .any(|line| line.starts_with(BACKUP_STOP_REBASED)),
        "said once"
    );
    // On the new basis now: the next sync writes nothing.
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-2", 200, 4_850)],
        at + 2,
    );
    venue.sync_backup_stops(&lots, &mut ledger, at + 3);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 2);
    assert_eq!(io.with(|s| s.conditional_cancels.len()), 1);
}

/// 8th audit part B: a ledger correction of an applied action (its price
/// factor 2:1 → 4:1 on the same action) re-bases the backup by `new / old` —
/// the step `stock_position::check_invariants` applies to the lot's stop.
#[test]
fn a_corrected_factor_rebases_the_backup_by_the_correction_alone() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    let split = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    venue.sync_backup_stops(&split, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_creates[1].trigger.raw()), 4_850);
    // The correction: 4:1, the lot at 400 shares stopped at 2,500.
    broker_state(
        &io,
        400,
        vec![conditional_of_ours("cond-2", 200, 4_850)],
        at + 2,
    );
    let corrected = [lot_on(
        "pos-1",
        400,
        2_500,
        vec![rebase("CA-1", EX_DATE, 4, 1)],
    )];
    venue.sync_backup_stops(&corrected, &mut ledger, at + 3);
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        ["cond-1", "cond-2"]
    );
    let placed = io.with(|s| s.conditional_creates[2].clone());
    assert_eq!(placed.trigger.raw(), 2_425, "4,850 × 2/4");
    assert_eq!(placed.quantity.raw(), 400);
}

/// A backup row the ledger seats at a restart: 100 at `trigger`, last written
/// at `sent_at_ns`.
fn seated_row(trigger: i64, qty: i64, sent_at_ns: i64) -> BackupStop {
    BackupStop {
        symbol: SYMBOL.to_string(),
        instrument: instrument().as_str().to_string(),
        state: BackupState::Watching,
        conditional_id: Some("cond-9".to_string()),
        client_order_id: stock_host::execution::toss_venue::client_order_id("seated"),
        qty: Qty::new(qty, 0).unwrap(),
        trigger: Price::new(trigger, 0).unwrap(),
        expire_date: "2027-09-01".to_string(),
        sent_at_ns,
        at_ns: sent_at_ns,
    }
}

/// 8th audit part B, at a restart (the row's basis is not in memory): an
/// action whose ex-date began after the row was last written is in the step
/// for certain — re-based as in process; one that began before is ambiguous,
/// and the row is placed again from the lots' own stops only when its trigger
/// stands above theirs — a row already on the new basis is left alone. No
/// escalation either way.
#[test]
fn a_seated_backup_is_rebased_when_it_predates_the_action_and_kept_when_it_is_on_the_basis() {
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    let after = ex_midnight() + 1_000_000_000;
    // Written the day before the ex-date: re-based for certain.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        let mut ledger = MemLedger::default();
        venue.seat_backups(vec![seated_row(9_700, 100, ex_midnight() - 1)], after);
        broker_state(
            &io,
            200,
            vec![conditional_of_ours("cond-9", 100, 9_700)],
            after + 1,
        );
        venue.sync_backup_stops(&lots, &mut ledger, after + 2);
        assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-9"]);
        assert_eq!(io.with(|s| s.conditional_creates[0].trigger.raw()), 4_850);
        assert!(venue.status(&[], after + 2).manual_intervention.is_empty());
    }
    // Written after the ex-date began, at the old 9,700: above the lots' own.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        let mut ledger = MemLedger::default();
        venue.seat_backups(vec![seated_row(9_700, 100, ex_midnight() + 1)], after);
        broker_state(
            &io,
            200,
            vec![conditional_of_ours("cond-9", 100, 9_700)],
            after + 1,
        );
        venue.sync_backup_stops(&lots, &mut ledger, after + 2);
        assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-9"]);
        assert_eq!(io.with(|s| s.conditional_creates[0].trigger.raw()), 4_850);
        assert!(venue.status(&[], after + 2).manual_intervention.is_empty());
    }
    // Written after the ex-date began, on the new basis: left alone.
    {
        let io = ScriptIo::new();
        let mut venue = venue(&io, 10_000_000);
        let mut ledger = MemLedger::default();
        venue.seat_backups(vec![seated_row(4_850, 200, ex_midnight() + 1)], after);
        broker_state(
            &io,
            200,
            vec![conditional_of_ours("cond-9", 200, 4_850)],
            after + 1,
        );
        venue.sync_backup_stops(&lots, &mut ledger, after + 2);
        assert!(io.with(|s| s.conditional_cancels.is_empty()));
        assert!(io.with(|s| s.conditional_creates.is_empty()));
        assert!(io.with(|s| s.conditional_modifies.is_empty()));
    }
}

/// 8th audit part B: the ledger states a split begun since the backup stop was
/// placed, and no lot of the symbol carries it a grace after the venue saw it
/// — the runtime did not apply it, so the lots' stops (and any trigger from
/// them) are on the old basis. The backup is cancelled and escalated, none is
/// placed while it holds, and once the lots carry the action one is placed on
/// the new basis.
#[test]
fn a_ledger_action_the_lots_do_not_carry_cancels_and_escalates_the_backup() {
    use stock_host::execution::toss_venue::backup::{
        BACKUP_STOP_REBASE_UNKNOWN, REBASE_APPLY_GRACE_NS,
    };
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let seen = ex_midnight() + 1_000_000_000;
    let stale = [lot("pos-1", 100, 10_000)];
    broker_state(
        &io,
        100,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        seen,
    );
    ledger_states_ca1(&mut venue, seen);
    // Inside the grace: nothing written, nobody told.
    venue.sync_backup_stops(&stale, &mut ledger, seen + 1);
    assert!(io.with(|s| s.conditional_cancels.is_empty()));
    assert!(venue.status(&[], seen + 1).manual_intervention.is_empty());
    // Past it: cancelled and escalated.
    let past = seen + REBASE_APPLY_GRACE_NS + 1;
    ledger_states_ca1(&mut venue, past);
    venue.sync_backup_stops(&stale, &mut ledger, past);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    let escalated = venue.status(&[], past).manual_intervention;
    assert!(
        escalated
            .iter()
            .any(|line| line.contains(BACKUP_STOP_REBASE_UNKNOWN) && line.contains("CA-1")),
        "{escalated:?}"
    );
    // Held off: nothing placed while the lots do not carry it.
    broker_state(&io, 100, Vec::new(), past + 1);
    venue.sync_backup_stops(&stale, &mut ledger, past + 2);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
    // The runtime applies it: placed on the new basis.
    broker_state(&io, 200, Vec::new(), past + 3);
    ledger_states_ca1(&mut venue, past + 4);
    let rebased = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    venue.sync_backup_stops(&rebased, &mut ledger, past + 4);
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 4_850);
    assert_eq!(placed.quantity.raw(), 200);
}

/// 8th audit part B: two lots of one symbol stating two factors for one
/// action cannot be read as one basis — the backup is cancelled and
/// escalated rather than kept or re-placed on a guess.
#[test]
fn lots_disagreeing_on_an_actions_factor_cancel_and_escalate_the_backup() {
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_REBASE_UNKNOWN;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        300,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    let lots = [
        lot_on("pos-1", 200, 5_000, vec![rebase("CA-1", EX_DATE, 2, 1)]),
        lot_on("pos-2", 100, 3_400, vec![rebase("CA-1", EX_DATE, 3, 1)]),
    ];
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
    assert!(
        venue
            .status(&[], at + 1)
            .manual_intervention
            .iter()
            .any(|line| line.contains(BACKUP_STOP_REBASE_UNKNOWN))
    );
}

// ── capital actions and the backup stop: T2.2 (review 10-18 of ec25865d7) ───

/// The operator lines of `venue` at `at` that start with `code`.
fn notices_of(venue: &TossLiveVenue, at: i64, code: &str) -> Vec<String> {
    venue
        .status(&[], at)
        .operator_notices
        .into_iter()
        .filter(|line| line.starts_with(code))
        .collect()
}

/// Whether an escalation of `code` stands on `venue` at `at`.
fn escalated(venue: &TossLiveVenue, at: i64, code: &str) -> bool {
    venue
        .status(&[], at)
        .manual_intervention
        .iter()
        .any(|line| line.contains(code))
}

/// T2.2 item 1: with no backup row standing — here after the one placed
/// before the ex-date vanished past its midnight (fired, expired or cancelled
/// in the app; its own read says gone) — a lot this venue saw open before the
/// ledger's split began, that does not carry it, has its stop on the old
/// basis: nothing is placed from it inside the grace (the old code placed
/// 9,700 again at once), past it the symbol is held off and escalated, and
/// once the lot carries the split one is placed on the new basis and the
/// escalation is withdrawn (item 3) — the vanished one's stays an operator's.
#[test]
fn a_backup_placed_with_no_row_standing_waits_for_the_lots_to_carry_a_begun_action() {
    use stock_host::execution::toss_venue::BACKUP_STOP_VANISHED;
    use stock_host::execution::toss_venue::backup::{
        BACKUP_STOP_REBASE_UNKNOWN, REBASE_APPLY_GRACE_NS,
    };
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let stale = [lot("pos-1", 100, 10_000)];
    let seen = ex_midnight() + 1_000_000_000;
    ledger_states_ca1(&mut venue, seen);
    broker_state(&io, 100, Vec::new(), seen);
    venue.sync_backup_stops(&stale, &mut ledger, seen + 1);
    read_not_found(&io, "cond-1", seen + 2);
    let outcomes = venue.sync_backup_stops(&stale, &mut ledger, seen + 3);
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, BackupOutcome::Cleared { .. })),
        "{outcomes:?}"
    );
    assert!(venue.status(&[], seen + 3).backup_stops.is_empty());
    // No row: inside the grace nothing is placed from the old-basis stop.
    broker_state(&io, 100, Vec::new(), seen + 4);
    venue.sync_backup_stops(&stale, &mut ledger, seen + 5);
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        1,
        "none at 9,700 again"
    );
    assert!(!escalated(&venue, seen + 5, BACKUP_STOP_REBASE_UNKNOWN));
    // Past it: held off and escalated, still nothing placed.
    let past = seen + REBASE_APPLY_GRACE_NS + 1;
    ledger_states_ca1(&mut venue, past);
    broker_state(&io, 100, Vec::new(), past);
    venue.sync_backup_stops(&stale, &mut ledger, past + 1);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
    let told = venue.status(&[], past + 1).manual_intervention;
    assert!(
        told.iter()
            .any(|line| line.contains(BACKUP_STOP_REBASE_UNKNOWN)
                && line.contains("CA-1")
                && line.contains("pos-1")),
        "{told:?}"
    );
    // The runtime applies it: placed on the new basis, the hold withdrawn.
    broker_state(&io, 200, Vec::new(), past + 2);
    ledger_states_ca1(&mut venue, past + 3);
    let rebased = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    let outcomes = venue.sync_backup_stops(&rebased, &mut ledger, past + 3);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 4_850);
    assert_eq!(placed.quantity.raw(), 200);
    assert!(!escalated(&venue, past + 3, BACKUP_STOP_REBASE_UNKNOWN));
    assert!(escalated(&venue, past + 3, BACKUP_STOP_VANISHED));
}

/// T2.2 item 1, the return from no shares to back (and a first placement
/// deferred past the boundary): our own working `SELL` commits every share of
/// the lot, so no backup is placed; it is cancelled after a share action of
/// the ledger began, and the lot — seen open here before the boundary — does
/// not carry it: nothing is placed from its old-basis stop inside the grace,
/// and past it the symbol is held off and escalated.
#[test]
fn a_lot_back_from_a_sell_after_a_begun_action_is_not_backed_from_its_old_stop() {
    use stock_host::execution::toss_venue::backup::{
        BACKUP_STOP_REBASE_UNKNOWN, REBASE_APPLY_GRACE_NS,
    };
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), 1);
    let at = world.tick().unix_ns;
    broker_state(&io, 100, Vec::new(), at);
    let lots = [lot("pos-1", 100, 1_000)];
    let order = order_of(&human_take_profit("lot-1", 100, 40), TimeInForce::Day);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-tp".to_string())]);
    assert!(matches!(
        venue.submit(&order, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert!(
        io.with(|s| s.conditional_creates.is_empty()),
        "every share committed"
    );
    // A share action begins; then the SELL is cancelled.
    let boundary = at + 10;
    let seen = at + 11;
    let begun = |venue: &mut TossLiveVenue, now: i64| {
        venue.note_ledger_actions(
            instrument().as_str(),
            Ok(vec![LedgerAction {
                identity: "CA-9".to_string(),
                boundary_ns: boundary,
            }]),
            now,
        );
    };
    begun(&mut venue, seen);
    io.with(|s| {
        s.rows
            .push(take_profit_row(TossOrderStatus::Canceled, 100, 0, seen))
    });
    venue.poll(&[], seen);
    broker_state(&io, 100, Vec::new(), seen + 1);
    venue.sync_backup_stops(&lots, &mut ledger, seen + 2);
    assert!(
        io.with(|s| s.conditional_creates.is_empty()),
        "none from the old-basis stop inside the grace"
    );
    let past = seen + REBASE_APPLY_GRACE_NS + 1;
    begun(&mut venue, past);
    broker_state(&io, 100, Vec::new(), past);
    venue.sync_backup_stops(&lots, &mut ledger, past + 1);
    assert!(io.with(|s| s.conditional_creates.is_empty()), "held off");
    let told = venue.status(&[], past + 1).manual_intervention;
    assert!(
        told.iter()
            .any(|line| line.contains(BACKUP_STOP_REBASE_UNKNOWN)
                && line.contains("CA-9")
                && line.contains("pos-1")),
        "{told:?}"
    );
}

/// T2.2 item 1, the other side: a lot first seen after a ledger action began
/// (opened since — the runtime never re-bases it for the action — or seen
/// first by a process started since) is not held to it: its backup is placed
/// from its own stop, past the grace too, and nobody is told.
#[test]
fn a_lot_first_seen_after_a_ledger_action_began_is_backed_from_its_own_stop() {
    use stock_host::execution::toss_venue::backup::REBASE_APPLY_GRACE_NS;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let after = ex_midnight() + 1_000_000_000;
    venue.seat_backups(Vec::new(), after);
    ledger_states_ca1(&mut venue, after);
    let past = after + REBASE_APPLY_GRACE_NS + 1;
    broker_state(&io, 100, Vec::new(), past);
    let outcomes = venue.sync_backup_stops(&[lot("pos-1", 100, 10_000)], &mut ledger, past + 1);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates[0].trigger.raw()), 9_700);
    assert!(venue.status(&[], past + 1).manual_intervention.is_empty());
}

/// T2.2 item 6: a reverse split (1:5 — the lot's 100 shares → 20, its prices
/// × 5) re-bases the backup up by the same factor: 9,700 → 48,500 on the KR
/// tick grid, never above the new 50,000 stop.
#[test]
fn a_reverse_split_replaces_the_backup_stop_on_the_new_basis() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(&io, 20, vec![conditional_of_ours("cond-1", 100, 9_700)], at);
    ledger_states_ca1(&mut venue, at);
    let lots = [lot_on(
        "pos-1",
        20,
        50_000,
        vec![rebase("CA-1", EX_DATE, 1, 5)],
    )];
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 48_500, "9,700 × 5");
    assert_eq!(placed.quantity.raw(), 20);
    assert!(placed.trigger.raw() <= 50_000, "never above the new stop");
}

/// T2.2 item 6: a 6:5 bonus issue the ledger states no factor for, which the
/// runtime derived from the broker's holding (`CA-1:BROKER_QTY`: 100 → 120
/// shares, the stop 10,000 → 8,340): the derived action is the ledger's — it
/// holds nothing off, past the grace too — and the backup is re-based by 5/6:
/// 9,700 → 8,083 → 8,080 on the tick grid, raise-only against the lot's own
/// 8,080.
#[test]
fn a_broker_derived_six_for_five_rebases_the_backup_by_its_factor() {
    use stock_host::execution::toss_venue::backup::{BACKUP_STOP_REBASED, REBASE_APPLY_GRACE_NS};
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    ledger_states_ca1(&mut venue, at);
    let past = at + REBASE_APPLY_GRACE_NS + 1;
    broker_state(
        &io,
        120,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        past - 1,
    );
    let lots = [lot_on(
        "pos-1",
        120,
        8_340,
        vec![rebase("CA-1:BROKER_QTY", EX_DATE, 6, 5)],
    )];
    venue.sync_backup_stops(&lots, &mut ledger, past);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 8_080);
    assert_eq!(placed.quantity.raw(), 120);
    assert!(venue.status(&[], past).manual_intervention.is_empty());
    let rebased = notices_of(&venue, past, BACKUP_STOP_REBASED);
    assert!(
        rebased.len() == 1 && rebased[0].contains("price step 6:5"),
        "{rebased:?}"
    );
}

/// T2.2 item 6: a row seated after the ex-date began (ambiguous) is judged
/// only once the lots can be sized — no holdings answer yet defers it:
/// nothing written, nobody told. Once the broker answers, its 9,700 above
/// every lot's stop (5,000) is placed again from the lots' stops.
#[test]
fn an_ambiguous_seated_backup_waits_for_the_lots_to_be_sized() {
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    let after = ex_midnight() + 1_000_000_000;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(vec![seated_row(9_700, 100, ex_midnight() + 1)], after);
    io.with(|s| {
        s.conditional_list = Some(Stamped {
            value: vec![conditional_of_ours("cond-9", 100, 9_700)],
            at_ns: after + 1,
        });
    });
    venue.sync_backup_stops(&lots, &mut ledger, after + 2);
    assert!(io.with(|s| s.conditional_cancels.is_empty()
        && s.conditional_creates.is_empty()
        && s.conditional_modifies.is_empty()));
    assert!(ledger.writes.is_empty(), "{:?}", ledger.writes);
    assert!(venue.status(&[], after + 2).manual_intervention.is_empty());
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-9", 100, 9_700)],
        after + 3,
    );
    venue.sync_backup_stops(&lots, &mut ledger, after + 4);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-9"]);
    assert_eq!(io.with(|s| s.conditional_creates[0].trigger.raw()), 4_850);
}

/// T2.2 item 5: an ambiguous seated row at or under every lot's stop is on the
/// lots' basis as far as anything shows — above the lots' own trigger only by
/// the raise (here 4,900 against 4,850 under a 5,000 stop) — and is left
/// alone: no cancel and create after every restart.
#[test]
fn an_ambiguous_seated_backup_under_the_stop_is_not_placed_again() {
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    let after = ex_midnight() + 1_000_000_000;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(vec![seated_row(4_900, 200, ex_midnight() + 1)], after);
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-9", 200, 4_900)],
        after + 1,
    );
    venue.sync_backup_stops(&lots, &mut ledger, after + 2);
    assert!(io.with(|s| s.conditional_cancels.is_empty()
        && s.conditional_creates.is_empty()
        && s.conditional_modifies.is_empty()));
}

/// T2.2 items 6 and 4: a ledger of share actions that does not read cancels
/// nothing — no evidence of an action — and says so in one notice per
/// instrument, however its error's text moves (the latest kept); the lots' own
/// rebases are still judged.
#[test]
fn an_unread_ledger_cancels_nothing_and_is_told_once_per_instrument() {
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_REBASE_UNCHECKED;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        100,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    venue.note_ledger_actions(
        instrument().as_str(),
        Err("generation 7 of the lake did not open".to_string()),
        at,
    );
    venue.sync_backup_stops(&[lot("pos-1", 100, 10_000)], &mut ledger, at + 1);
    assert!(io.with(|s| s.conditional_cancels.is_empty()));
    assert!(venue.status(&[], at + 1).manual_intervention.is_empty());
    venue.note_ledger_actions(
        instrument().as_str(),
        Err("generation 8 of the lake did not open".to_string()),
        at + 2,
    );
    let unchecked = notices_of(&venue, at + 2, BACKUP_STOP_REBASE_UNCHECKED);
    assert!(
        unchecked.len() == 1 && unchecked[0].contains("generation 8"),
        "{unchecked:?}"
    );
    // The lots' own rebase still re-bases it.
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at + 3,
    );
    let split = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    venue.sync_backup_stops(&split, &mut ledger, at + 4);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert_eq!(io.with(|s| s.conditional_creates[1].trigger.raw()), 4_850);
}

/// T2.2 item 6: a re-based trigger that is no price (a factor so large the
/// trigger rounds to nothing) cancels and escalates the backup. The block
/// names no action, so the next sync judges again — no row stands, and the
/// lots' own stop is on their basis — and places one from it, the escalation
/// withdrawn (item 3).
#[test]
fn a_rebased_trigger_that_is_no_price_blocks_and_the_next_sync_releases_it() {
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_REBASE_UNKNOWN;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        100,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    let lots = [lot_on(
        "pos-1",
        100,
        1_000,
        vec![rebase("CA-1", EX_DATE, 100_000, 1)],
    )];
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
    assert!(escalated(&venue, at + 1, BACKUP_STOP_REBASE_UNKNOWN));
    broker_state(&io, 100, Vec::new(), at + 2);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, at + 3);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert_eq!(io.with(|s| s.conditional_creates[1].trigger.raw()), 970);
    assert!(!escalated(&venue, at + 3, BACKUP_STOP_REBASE_UNKNOWN));
}

/// T2.2 item 6: a replace whose cancel Toss refuses places nothing — never two
/// conditionals at once — and keeps the old row as it stood; inside the retry
/// pace the next sync asks nothing, and past it the replace is made.
#[test]
fn a_replace_whose_cancel_is_refused_places_nothing_and_is_asked_again_at_the_pace() {
    use stock_host::execution::toss_venue::BACKUP_RETRY_NS;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    ledger_states_ca1(&mut venue, at);
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    io.with(|s| {
        s.conditional_cancel_answer = Some(TossSend::Refused {
            status: 500,
            code: "internal-error".to_string(),
            message: String::new(),
        })
    });
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert_eq!(
        io.with(|s| s.conditional_creates.len()),
        1,
        "nothing beside it"
    );
    let standing = venue.status(&[], at + 1).backup_stops;
    assert!(
        matches!(&standing[..], [row]
            if row.state == BackupState::Watching && row.trigger.raw() == 9_700),
        "{standing:?}"
    );
    // Inside the pace: not asked again.
    venue.sync_backup_stops(&lots, &mut ledger, at + 2);
    assert_eq!(io.with(|s| s.conditional_cancels.len()), 1);
    // Past it, taken: replaced on the new basis.
    io.with(|s| s.conditional_cancel_answer = None);
    let later = at + BACKUP_RETRY_NS + 1;
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        later,
    );
    venue.sync_backup_stops(&lots, &mut ledger, later + 1);
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        ["cond-1", "cond-1"]
    );
    assert_eq!(io.with(|s| s.conditional_creates[1].trigger.raw()), 4_850);
}

/// T2.2 item 6: a held-off symbol whose cancel Toss refused keeps asking it at
/// the retry pace — a backup on the old basis never stays standing because one
/// cancel did not take — and nothing is placed while the block holds.
#[test]
fn a_held_off_backup_whose_cancel_is_refused_is_cancelled_again_at_the_pace() {
    use stock_host::execution::toss_venue::BACKUP_RETRY_NS;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        300,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    let lots = [
        lot_on("pos-1", 200, 5_000, vec![rebase("CA-1", EX_DATE, 2, 1)]),
        lot_on("pos-2", 100, 3_400, vec![rebase("CA-1", EX_DATE, 3, 1)]),
    ];
    io.with(|s| {
        s.conditional_cancel_answer = Some(TossSend::Refused {
            status: 500,
            code: "internal-error".to_string(),
            message: String::new(),
        })
    });
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.len()), 1);
    venue.sync_backup_stops(&lots, &mut ledger, at + 2);
    assert_eq!(io.with(|s| s.conditional_cancels.len()), 1, "paced");
    io.with(|s| s.conditional_cancel_answer = None);
    let later = at + BACKUP_RETRY_NS + 1;
    broker_state(
        &io,
        300,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        later,
    );
    venue.sync_backup_stops(&lots, &mut ledger, later + 1);
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        ["cond-1", "cond-1"]
    );
    assert!(venue.status(&[], later + 1).backup_stops.is_empty());
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
}

/// T2.2 item 6: a replace while the lots cannot be sized (the holdings answer
/// gone) cancels the old-basis backup and places none — a wrong backup is
/// worse than none; the next sync that can size the lots places it from their
/// stops.
#[test]
fn a_replace_while_the_lots_cannot_be_sized_cancels_only() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    placed_before_the_ex_date(&io, &mut venue, &mut ledger);
    let at = ex_midnight() + 1_000_000_000;
    broker_state(
        &io,
        200,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        at,
    );
    io.with(|s| s.account.holdings = None);
    ledger_states_ca1(&mut venue, at);
    let lots = [lot_on(
        "pos-1",
        200,
        5_000,
        vec![rebase("CA-1", EX_DATE, 2, 1)],
    )];
    venue.sync_backup_stops(&lots, &mut ledger, at + 1);
    assert_eq!(io.with(|s| s.conditional_cancels.clone()), ["cond-1"]);
    assert_eq!(io.with(|s| s.conditional_creates.len()), 1, "none placed");
    assert!(venue.status(&[], at + 1).backup_stops.is_empty());
    broker_state(&io, 200, Vec::new(), at + 2);
    venue.sync_backup_stops(&lots, &mut ledger, at + 3);
    let placed = io.with(|s| s.conditional_creates[1].clone());
    assert_eq!(placed.trigger.raw(), 4_850);
    assert_eq!(placed.quantity.raw(), 200);
}

/// T2.2 item 6, the driver's wiring (`driver::sync_live_backups`, the step
/// `ExecdDriver::tick` takes for a live venue's lots): the lake ledger's begun
/// share actions are read through execd's `HostService` and stated to the
/// venue in the same step, ahead of the backup sync. A host with no lake named
/// states nothing; one whose `corporate_actions` partition does not read
/// (`CURRENT` is no generation) is told (`BACKUP_STOP_REBASE_UNCHECKED`).
#[test]
fn the_driver_states_the_ledgers_share_actions_to_the_venue_with_the_backup_sync() {
    use stock_host::execution::driver::sync_live_backups;
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_REBASE_UNCHECKED;
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let lots = [lot("pos-1", 100, 10_000)];
    let now = world.tick();
    sync_live_backups(&mut venue, world.execd(), ACCOUNT_KR, &lots, now);
    assert!(notices_of(&venue, now.unix_ns, BACKUP_STOP_REBASE_UNCHECKED).is_empty());
    let lake = world.dir.0.join("lake");
    let partition = lake
        .join("corporate_actions")
        .join("market=KR")
        .join("period=2023");
    std::fs::create_dir_all(&partition).unwrap();
    std::fs::write(partition.join("CURRENT"), b"not a generation").unwrap();
    world
        .execd()
        .enable_share_actions(lake, std::collections::BTreeMap::new());
    let now = world.tick();
    sync_live_backups(&mut venue, world.execd(), ACCOUNT_KR, &lots, now);
    let unchecked = notices_of(&venue, now.unix_ns, BACKUP_STOP_REBASE_UNCHECKED);
    assert!(
        unchecked.len() == 1 && unchecked[0].contains(instrument().as_str()),
        "{unchecked:?}"
    );
}

// ── the backup stop and the TP1 guard: T2.2 item 4 (lead 10-18) ─────────────

/// A lot of `shares` stopped at `stop` whose TP1 guard holds `guarded` of them
/// at `line`.
fn guarded_lot(shares: i64, stop: i64, guarded: i64, line: i64) -> LiveLotProtection {
    LiveLotProtection {
        tp1_guard: Some(stock_host::execution::toss_venue::LotGuard {
            qty: Qty::new(guarded, 0).unwrap(),
            line: Price::new(line, 0).unwrap(),
        }),
        ..lot("pos-1", shares, stop)
    }
}

/// T2.2 item 4, both modes of the lead's rule (decision 10-18): one
/// conditional for the whole quantity at the lot's lowest stop — its
/// structural stop, the loss limit, never the guard's line, the lot down to
/// its guarded shares included — or, were Toss to take several on one symbol
/// (measure at ON), one per line: the guarded shares at the guard's line, the
/// rest at the structural stop. A line at or under the lot's stop leaves the
/// lot's stop every share's. The venue places one (`PLACED_BACKUP_LINES`).
#[test]
fn the_backup_legs_follow_the_tp1_guard_as_one_conditional_or_one_per_line() {
    use stock_host::execution::toss_venue::backup::{
        BackupLeg, BackupLines, PLACED_BACKUP_LINES, backup_legs,
    };
    let leg = |qty: i64, stop: i64| BackupLeg {
        qty: Qty::new(qty, 0).unwrap(),
        stop: Price::new(stop, 0).unwrap(),
    };
    assert_eq!(PLACED_BACKUP_LINES, BackupLines::Single);
    let both = [BackupLines::Single, BackupLines::PerLine];
    for lines in both {
        assert_eq!(
            backup_legs(&lot("pos-1", 100, 10_000), lines),
            [leg(100, 10_000)],
            "no guard: {lines:?}"
        );
    }
    let half = guarded_lot(100, 10_000, 50, 12_000);
    assert_eq!(
        backup_legs(&half, BackupLines::Single),
        [leg(100, 10_000)],
        "the whole quantity at the lowest stop"
    );
    assert_eq!(
        backup_legs(&half, BackupLines::PerLine),
        [leg(50, 12_000), leg(50, 10_000)],
        "the guarded shares at the line, the rest at the stop"
    );
    let down = guarded_lot(50, 10_000, 50, 12_000);
    assert_eq!(
        backup_legs(&down, BackupLines::Single),
        [leg(50, 10_000)],
        "down to the guard, still the loss limit"
    );
    assert_eq!(
        backup_legs(&down, BackupLines::PerLine),
        [leg(50, 12_000)],
        "down to the guard, its line"
    );
    for lines in both {
        assert_eq!(
            backup_legs(&guarded_lot(100, 12_500, 50, 12_000), lines),
            [leg(100, 12_500)],
            "a line under the stop: {lines:?}"
        );
    }
}

/// T2.2 item 4 at the venue (one conditional per symbol, the lead's 10-18
/// decision): a lot half guarded above its stop is backed whole at its
/// structural stop (9,700 under 10,000), never at the guard's line; once the
/// structural shares are sold and the lot is down to the guarded 50, the
/// backup follows the shares to 50 and stays at the structural stop's
/// trigger — the loss limit, not the profit protection.
#[test]
fn the_backup_stop_stays_at_the_structural_stop_whatever_the_tp1_guard() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(&io, 100, Vec::new(), WALL_NS + 1);
    let outcomes = venue.sync_backup_stops(
        &[guarded_lot(100, 10_000, 50, 12_000)],
        &mut ledger,
        WALL_NS + 2,
    );
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    let placed = io.with(|s| s.conditional_creates[0].clone());
    assert_eq!(placed.trigger.raw(), 9_700);
    assert_eq!(placed.quantity.raw(), 100);
    broker_state(
        &io,
        50,
        vec![conditional_of_ours("cond-1", 100, 9_700)],
        WALL_NS + 3,
    );
    let outcomes = venue.sync_backup_stops(
        &[guarded_lot(50, 10_000, 50, 12_000)],
        &mut ledger,
        WALL_NS + 4,
    );
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { .. }]),
        "{outcomes:?}"
    );
    let moved = io.with(|s| s.conditional_modifies[0].1.clone());
    assert_eq!(moved.trigger.raw(), 9_700, "the structural stop's trigger");
    assert_eq!(moved.quantity.raw(), 50);
}

// ── T2.4: a live execd reset, OFF, and the protective sell (lead 10-18) ────

/// The account's OFF evidence (declared, its ON off) as the venue reads it.
fn off_evidence() -> stock_execution::ApprovalEvidence {
    stock_execution::ApprovalEvidence::new(true, false, None).for_account(ACCOUNT_KR)
}

/// The protective SELL of `shares` of the world's instrument (purpose
/// `PROTECTIVE_EXIT`), not yet sent.
fn protective_sell(shares: i64) -> stock_execution::OrderIntent {
    order_of(
        &limit_plan(
            "t24-protect",
            "lot-1",
            Side::Sell,
            shares,
            Purpose::ProtectiveExit,
            0,
            1,
        ),
        TimeInForce::Day,
    )
}

/// T2.4: after a reset of `state\live-execd` (execd's own live orders never
/// filled on the pair) a protective SELL while the account is OFF takes the
/// holding from the venue's fresh broker answer bounded by the runtime's
/// protection lots — `min(broker 100, lots 80)` = 80 as the carve-out's open
/// quantity; a stale answer, or lots not read yet, is the named refusal
/// `LIVE_HOLDING_UNPROVEN`. Risk-reducing only: a BUY, the ON holding, a
/// pair whose own fills speak, or an order already sent go on the evidence
/// unchanged.
#[test]
fn after_a_live_execd_reset_a_protective_sell_proves_its_holding_from_a_fresh_broker_answer() {
    use stock_host::execution::driver::{LIVE_HOLDING_UNPROVEN, live_holding_evidence};
    const VALID: i64 = 30_000_000_000;
    let io = ScriptIo::new();
    let venue = venue(&io, 10_000_000);
    let now = WALL_NS + 1_000_000_000;
    broker_state(&io, 100, Vec::new(), now - 1);
    let lots = [lot("pos-1", 50, 1_000), lot("pos-2", 30, 1_000)];
    let sell = protective_sell(80);
    let evidence = |protection: Option<&[LiveLotProtection]>,
                    order: &stock_execution::OrderIntent,
                    purpose: Purpose,
                    unsent: bool,
                    own_filled: bool,
                    approval: stock_execution::ApprovalEvidence,
                    at: i64| {
        live_holding_evidence(
            &venue, protection, order, purpose, unsent, own_filled, approval, at, VALID,
        )
    };
    // A fresh broker answer: the carve-out's open quantity is min(100, 80).
    let proved = evidence(
        Some(&lots),
        &sell,
        Purpose::ProtectiveExit,
        true,
        false,
        off_evidence(),
        now,
    )
    .expect("a fresh holding");
    assert_eq!(proved.live_open_qty(), Some(qty(80)));
    assert!(proved.live_holding());
    // Stale: refused by name, nothing proved.
    let stale = evidence(
        Some(&lots),
        &sell,
        Purpose::ProtectiveExit,
        true,
        false,
        off_evidence(),
        now + VALID + 1,
    )
    .expect_err("stale");
    assert_eq!(stale.reason, LIVE_HOLDING_UNPROVEN);
    assert!(stale.escalate, "an operator is told");
    // Lots not read yet: refused too.
    let unread = evidence(
        None,
        &sell,
        Purpose::ProtectiveExit,
        true,
        false,
        off_evidence(),
        now,
    )
    .expect_err("no lots");
    assert_eq!(unread.reason, LIVE_HOLDING_UNPROVEN);
    // Untouched: own fills speak, the order already went, the ON holds, a BUY.
    for (order, purpose, unsent, own_filled, approval) in [
        (&sell, Purpose::ProtectiveExit, true, true, off_evidence()),
        (&sell, Purpose::ProtectiveExit, false, false, off_evidence()),
        (
            &sell,
            Purpose::ProtectiveExit,
            true,
            false,
            stock_execution::ApprovalEvidence::new(true, true, Some("owner"))
                .for_account(ACCOUNT_KR),
        ),
    ] {
        let kept = evidence(
            Some(&lots),
            order,
            purpose,
            unsent,
            own_filled,
            approval,
            now,
        )
        .expect("unchanged");
        assert_eq!(kept.live_open_qty(), None, "no evidence added");
    }
    let buy = order_of(
        &limit_plan("t24-buy", "lot-1", Side::Buy, 10, Purpose::Add, 0, 2),
        TimeInForce::Day,
    );
    let kept = evidence(
        Some(&lots),
        &buy,
        Purpose::Add,
        true,
        false,
        off_evidence(),
        now,
    )
    .expect("new risk is not this path's");
    assert_eq!(kept.live_open_qty(), None, "never new risk");
}

/// T2.4: the backup-stop ledger (`toss_backup_stops`) outlives a restart of
/// the live execd — the scripted reset of `state\live-execd`
/// (`deploy-20261006.ps1 -Rollback`) refuses while a row stands, so no backup
/// row is ever discarded — and the rows seat the restarted venue, which
/// adopts its own conditional instead of calling it an orphan.
#[test]
fn a_live_execd_restart_keeps_the_backup_rows_and_seats_them() {
    let mut world = World::new();
    let now = world.tick();
    let row = seated_row(970, 10, now.unix_ns);
    world
        .execd()
        .put_backup_stop(ACCOUNT_KR, &row, now)
        .expect("the ledger takes the row");
    world.restart_execd();
    let rows = world.execd().backup_stops(ACCOUNT_KR).expect("reads");
    let [kept] = rows.as_slice() else {
        panic!("kept across the restart: {rows:?}")
    };
    assert_eq!(
        (
            &kept.symbol,
            &kept.conditional_id,
            kept.state,
            kept.qty,
            kept.trigger
        ),
        (
            &row.symbol,
            &row.conditional_id,
            row.state,
            row.qty,
            row.trigger
        )
    );
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let at = world.tick().unix_ns;
    venue.seat_backups(rows, at);
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-9", 10, 970)],
        at + 1,
    );
    venue.sync_backup_stops(&[lot("pos-1", 10, 1_000)], &mut ledger, at + 2);
    assert!(
        io.with(|s| s.conditional_creates.is_empty() && s.conditional_cancels.is_empty()),
        "its own conditional, kept"
    );
    assert!(venue.status(&[], at + 2).manual_intervention.is_empty());
}

/// T2.4, the orphan path (lead 10-18: no new operator command): a venue whose
/// ledger lost its rows finds our conditional standing on a symbol a live lot
/// holds — `BACKUP_STOP_ORPHAN`, nothing created beside it. The operator
/// cancels it in the Toss app; the next fresh list shows none, the
/// escalation is withdrawn and a backup is placed from the lot's stop.
#[test]
fn an_orphan_cancelled_in_the_app_is_cleared_and_a_backup_placed_again() {
    use stock_host::execution::toss_venue::backup::BACKUP_STOP_ORPHAN;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let mut ledger = MemLedger::default();
    let lots = [lot("pos-1", 10, 1_000)];
    venue.seat_backups(Vec::new(), WALL_NS);
    broker_state(
        &io,
        10,
        vec![conditional_of_ours("cond-old", 10, 970)],
        WALL_NS + 1,
    );
    venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 2);
    assert!(io.with(|s| s.conditional_creates.is_empty()));
    assert!(escalated(&venue, WALL_NS + 2, BACKUP_STOP_ORPHAN));
    // The operator cancels it in the app.
    broker_state(&io, 10, Vec::new(), WALL_NS + 3);
    let outcomes = venue.sync_backup_stops(&lots, &mut ledger, WALL_NS + 4);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { .. }]),
        "{outcomes:?}"
    );
    assert!(!escalated(&venue, WALL_NS + 4, BACKUP_STOP_ORPHAN));
    let status = venue.status(&[], WALL_NS + 4);
    assert!(
        !status.on_blockers.contains(&"LIVE_RECONCILE_OPEN"),
        "{:?}",
        status.on_blockers
    );
}

// ── LIVE-3: the holdings rows (FIX-1025 A10 on the live account) ────────────

/// One `HoldingsItem` of `symbol` in `market`: `quantity` shares bought at 70,000, now 72,000,
/// up 10.77 % (Toss states the rate as a decimal ratio).
fn holding(symbol: &str, market: MarketId, quantity: TossDec) -> TossHolding {
    TossHolding {
        symbol: symbol.to_string(),
        market: Some(market),
        quantity,
        average_purchase_price: TossDec::new(70_000, 0),
        last_price: TossDec::new(72_000, 0),
        purchase_amount: TossDec::new(210_000, 0),
        market_value: TossDec::new(216_000, 0),
        profit_loss: TossDec::new(6_000, 0),
        profit_loss_rate: TossDec::new(1077, 4),
    }
}

/// `GET /api/v1/holdings` lists the whole brokerage account: the KR account's answer counts and
/// restates only its own market's rows (the owner's US ATOM is not a KR holding), each naming
/// its declared instrument (a symbol of none names none), Toss's figures as stated and the
/// rate in percent; a fractional quantity is no whole-share quantity, never truncated.
#[test]
fn the_kr_answer_states_its_own_markets_rows_and_names_their_instrument() {
    let io = ScriptIo::new();
    let venue = venue(&io, 10_000_000);
    let at = 1_000_000_000;
    io.with(|s| {
        s.account.buying_power = Some(Stamped {
            value: TossDec::new(0, 0),
            at_ns: at,
        });
        s.account.holdings = Some(Stamped {
            value: vec![
                holding(SYMBOL, MarketId::Kr, TossDec::new(3, 0)),
                holding("000660", MarketId::Kr, TossDec::new(2, 0)),
                holding("ATOM", MarketId::Us, TossDec::new(4, 0)),
            ],
            at_ns: at,
        });
    });
    let balance = venue
        .cash_observation(at + 1)
        .balance
        .expect("a fresh answer");
    assert_eq!(
        balance.held_instruments,
        Some(2),
        "ATOM is the US account's"
    );
    let named: Vec<_> = balance
        .holdings
        .iter()
        .map(|row| (row.symbol.as_str(), row.instrument_id.as_deref(), row.qty))
        .collect();
    assert_eq!(
        named,
        vec![
            (SYMBOL, Some(instrument().as_str()), Some(3)),
            ("000660", None, Some(2))
        ]
    );
    let row = &balance.holdings[0];
    assert_eq!(row.avg_price.as_deref(), Some("70000"));
    assert_eq!(row.purchase_amount.as_deref(), Some("210000"));
    assert_eq!(row.eval_amount.as_deref(), Some("216000"));
    assert_eq!(row.pnl_rate_pct.as_deref(), Some("10.77"));
    assert_eq!(
        row.orderable_qty, None,
        "the holdings state no orderable quantity"
    );
    assert_eq!(balance.holding_qty(instrument().as_str()), Some(3));
    assert_eq!(
        balance
            .holding_cost(instrument().as_str(), 0)
            .map(|cost| cost.raw()),
        Some(210_000)
    );
    assert_eq!(
        balance.holding_qty("KR:000001"),
        None,
        "a row of no declared instrument: the answer cannot say another holds none"
    );

    io.with(|s| {
        s.account.holdings = Some(Stamped {
            value: vec![holding(SYMBOL, MarketId::Kr, TossDec::new(35, 1))],
            at_ns: at,
        });
    });
    let balance = venue.cash_observation(at + 1).balance.unwrap();
    assert_eq!(
        balance.holdings[0].qty, None,
        "3.5 shares are no whole quantity"
    );
    assert_eq!(balance.holding_qty(instrument().as_str()), None);
}

/// A send since the holdings answer moves no holding (lead 2026-10-25, as on the paper venue);
/// a fill received at or after it lists the instrument `active_after`, so no holding of it is
/// claimed from that answer until a newer one.
#[test]
fn a_fill_since_the_holdings_answer_claims_no_holding_a_send_does_not() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let answered = world.now().unix_ns;
    io.with(|s| {
        s.account.holdings = Some(Stamped {
            value: vec![holding(SYMBOL, MarketId::Kr, TossDec::new(3, 0))],
            at_ns: answered,
        });
    });
    let id = accepted_buy(&mut world, &io, &mut venue, "t-a10");
    let now = world.now().unix_ns;
    let balance = venue.cash_observation(now).balance.expect("fresh");
    assert!(
        balance.active_after.is_empty(),
        "{:?}",
        balance.active_after
    );
    assert_eq!(balance.holding_qty(instrument().as_str()), Some(3));

    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::PartialFilled, 4, at, true))
    });
    let polled = venue.poll(&book(&mut world), at);
    assert_eq!(polled.fills.len(), 1, "{polled:?}");
    let fill = polled.fills[0].clone();
    world.intake(&fill.intent_id, &fill.event_id, fill.event);
    assert_eq!(world.order_state(&id), "PARTIAL");
    let balance = venue.cash_observation(at).balance.expect("fresh");
    assert_eq!(
        balance.active_after,
        vec![instrument().as_str().to_string()]
    );
    assert_eq!(balance.holding_qty(instrument().as_str()), None);
}

// ── C1: the broker's open orders before a send (AGENTS §2, FIX-1025 A8/D2) ──

/// The account's broker reads answered at `at`: buying power and holdings (none held), and the
/// `OPEN` list `rows`.
fn reads_at(io: &ScriptIo, rows: Vec<TossOrderRow>, at: i64) {
    io.with(|s| {
        s.account.buying_power = Some(Stamped {
            value: TossDec::new(OPENING.into(), 0),
            at_ns: at,
        });
        s.account.holdings = Some(Stamped {
            value: Vec::new(),
            at_ns: at,
        });
        s.account.evaluation = Some(Stamped {
            value: krw_evaluation(OPENING.into(), 0),
            at_ns: at,
        });
        s.open_list = Some(Stamped {
            value: rows,
            at_ns: at,
        });
    });
}

/// The `reason` code of the `PreflightDenied` the runtime applied for `intent` — the JSON
/// execd records (`chain::json(&deny)`), never the bare code.
fn denied_code(world: &mut World, intent: &str) -> Option<String> {
    world
        .runtime()
        .execution_events_after(0, 1_024)
        .unwrap()
        .into_iter()
        .filter(|record| record.intent_id == intent)
        .find_map(|record| match record.event {
            OrderEvent::PreflightDenied { reason } => {
                let value: serde_json::Value = serde_json::from_str(&reason).ok()?;
                value["reason"].as_str().map(str::to_owned)
            }
            _ => None,
        })
}

/// C1: a `BUY` working at Toss that this venue holds no order id for — placed in the Toss app,
/// or sent by an execd whose state was reset — holds our `BUY` of the same symbol and side
/// before anything leaves; our own working `BUY` does not, and a row read after the list that
/// says it ended releases it.
#[test]
fn an_app_placed_working_buy_holds_our_same_side_buy() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-1".to_string())]);
    let id = live_buy(&mut world, "t-dup-app", 10);
    let at = world.now().unix_ns;
    reads_at(
        &io,
        vec![row("app-1", TossOrderStatus::Pending, 0, at, false)],
        at,
    );
    let order = current(&mut world, &id).handoff.order;
    assert!(venue.working_unheld(&order, at));
    let now = world.tick();
    let mut preflight = ScriptAdapter::new(vec![Err("never simulated".into())]);
    let held = world.execd().drive_live_execution(
        &id,
        &mut preflight,
        &mut venue,
        &on(),
        now,
        CrashPoint::None,
    );
    assert!(
        matches!(&held, Err(error) if error.to_string().contains("DUPLICATE_HOLD")),
        "{held:?}"
    );
    assert!(io.with(|s| s.creates.is_empty()), "nothing left");
    // A SELL is never asked: the duplicate check holds new risk only.
    let sell = limit_plan(
        "t-dup-sell",
        "lot-1",
        Side::Sell,
        5,
        Purpose::ProtectiveExit,
        0,
        30,
    );
    assert!(!venue.working_unheld(&order_of(&sell, TimeInForce::Day), at));
    // The app order is cancelled, as a realtime row after the list says: released.
    let at = world.tick().unix_ns;
    io.with(|s| {
        s.rows
            .push(row("app-1", TossOrderStatus::Canceled, 0, at, true))
    });
    venue.poll(&book(&mut world), at);
    assert!(!venue.working_unheld(&order, at));
    drive(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "ACK");
    assert_eq!(io.with(|s| s.creates.len()), 1);
    // Our own working BUY on the newest list holds no second BUY of ours.
    let at = world.tick().unix_ns;
    reads_at(
        &io,
        vec![row("ord-1", TossOrderStatus::Pending, 0, at, false)],
        at,
    );
    assert!(!venue.working_unheld(&order, at));
    // A status this build does not know counts as working.
    reads_at(
        &io,
        vec![row(
            "app-2",
            TossOrderStatus::Unknown("NEW_CODE".to_string()),
            0,
            at,
            false,
        )],
        at,
    );
    assert!(venue.working_unheld(&order, at));
}

/// C1: the `OPEN` list is asked for on a fixed period whether or not an order of ours works,
/// apart from the `OPEN` + `CLOSED` pair an UNKNOWN waits on.
#[test]
fn the_open_list_is_asked_for_on_a_fixed_period_with_nothing_working() {
    use stock_host::execution::toss_venue::OPEN_LIST_REFRESH_NS;
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    venue.poll(&[], WALL_NS);
    venue.poll(&[], WALL_NS + 1);
    assert_eq!(io.with(|s| s.lists_asked.clone()), [TossListStatus::Open]);
    venue.poll(&[], WALL_NS + OPEN_LIST_REFRESH_NS);
    assert_eq!(
        io.with(|s| s.lists_asked.clone()),
        [TossListStatus::Open, TossListStatus::Open]
    );
}

/// C1, D2 ("잔고·미체결 모두 T_fresh"): an `OPEN` list older than the account's freshness refuses
/// new risk `BROKER_READ_STALE` at preflight's check 2 — published to the runner as the
/// account's reads too — while a protective `SELL` still goes.
#[test]
fn a_stale_open_list_refuses_new_risk_and_never_a_protective_sell() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = live_buy(&mut world, "t-stale-open", 10);
    let at = world.now().unix_ns;
    // Fresh reads: the account truth is HEALTHY.
    reads_at(&io, Vec::new(), at);
    let book_now = book(&mut world);
    let fresh = venue
        .account_snapshot(&book_now, Default::default(), at)
        .unwrap();
    assert_eq!(fresh.truth(), stock_domain::quality::Quality::Healthy);
    // The balance answers again; the OPEN list stays 61 s old (T_fresh is 60 s here).
    let at = world.tick().unix_ns;
    reads_at(&io, Vec::new(), at - 61_000_000_000);
    io.with(|s| {
        s.account.buying_power.as_mut().unwrap().at_ns = at;
        s.account.holdings.as_mut().unwrap().at_ns = at;
        s.account.evaluation.as_mut().unwrap().at_ns = at;
    });
    let stale = venue
        .account_snapshot(&book_now, Default::default(), at)
        .unwrap();
    assert_eq!(stale.truth(), stock_domain::quality::Quality::Stale);
    let cash = venue.cash_observation(at);
    let reads = cash.reads.expect("the venue publishes its reads");
    assert!(!reads.fresh_at(at));
    assert!(
        reads
            .refusal_at(at)
            .is_some_and(|why| why.starts_with("BROKER_READ_STALE")),
        "{reads:?}"
    );
    // The BUY: refused by check 2 with the stale code, nothing sent.
    let mut preflight = ScriptAdapter::new(vec![Err("never simulated".into())]);
    preflight.account_truth = stale.truth();
    let now = world.tick();
    world
        .execd()
        .drive_live_execution(
            &id,
            &mut preflight,
            &mut venue,
            &on(),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "REJECTED");
    assert_eq!(
        denied_code(&mut world, &id).as_deref(),
        Some("BROKER_READ_STALE")
    );
    assert!(io.with(|s| s.creates.is_empty()));
    // A protective SELL: admitted and sent on the same stale list.
    let sell = order_of(
        &limit_plan(
            "t-stale-exit",
            "lot-1",
            Side::Sell,
            5,
            Purpose::ProtectiveExit,
            0,
            40,
        ),
        TimeInForce::Day,
    );
    assert!(
        venue
            .admit_planned(&sell, Purpose::ProtectiveExit, None)
            .is_ok()
    );
    assert!(!venue.working_unheld(&sell, at));
    io.with(|s| s.create_answers = vec![TossSend::Accepted("ord-exit".to_string())]);
    assert!(matches!(
        venue.submit(&sell, at),
        BrokerSubmitOutcome::Accepted { .. }
    ));
}

// ── M2: what the live venue's own bookkeeping cannot vouch for holds new risk ──

/// M2: working orders awaiting their row after a channel gap hold new risk by their own code
/// (`LIVE_ROWS_GAP_OPEN`) — never a protective exit — until the row restates them.
#[test]
fn a_channel_gap_holds_new_risk_by_its_code_and_never_an_exit() {
    use stock_host::execution::toss_venue::LIVE_ROWS_GAP_OPEN;
    let mut world = World::new();
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let id = accepted_buy(&mut world, &io, &mut venue, "t-gap-hold");
    let at = world.now().unix_ns;
    venue.poll(&book(&mut world), at);
    io.with(|s| {
        s.channel = TossChannel {
            connected: true,
            continuous_since_ns: Some(at),
        }
    });
    venue.poll(&book(&mut world), at);
    let buy = order_of(
        &limit_plan("t-gap-buy", "lot-2", Side::Buy, 1, Purpose::Add, 0, 50),
        TimeInForce::Day,
    );
    let sell = order_of(
        &limit_plan(
            "t-gap-exit",
            "lot-1",
            Side::Sell,
            5,
            Purpose::ProtectiveExit,
            0,
            51,
        ),
        TimeInForce::Day,
    );
    let refused = venue.admit(&buy, Purpose::Add).unwrap_err();
    assert_eq!(refused.reason, LIVE_ROWS_GAP_OPEN);
    assert!(refused.detail.contains("t-gap-hold"), "{}", refused.detail);
    assert!(venue.admit(&sell, Purpose::ProtectiveExit).is_ok());
    assert!(!venue.status(&book(&mut world), at).new_risk_ready);
    // The order's GET row restates it: the gap closes, new risk goes again.
    let at = world.tick().unix_ns;
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.check_working(&order, at),
        WorkingVerdict::Waiting(_)
    ));
    io.with(|s| {
        s.rows
            .push(row("ord-1", TossOrderStatus::Pending, 0, at, false))
    });
    venue.poll(&book(&mut world), at);
    let order = current(&mut world, &id);
    assert!(matches!(
        venue.check_working(&order, at),
        WorkingVerdict::Fine
    ));
    assert!(venue.admit(&buy, Purpose::Add).is_ok());
}

/// M2: a cash observation execd refused and an account answer that cannot be stated each hold
/// new risk by their own code; a protective exit passes both. A closed tally's fault is shown
/// only: the daily check holds that day (`LIVE_NEW_RISK_TALLY_CLOSED`, `live_caps` goldens).
#[test]
fn venue_faults_hold_new_risk_by_their_codes_and_never_an_exit() {
    use stock_host::execution::toss_venue::{
        FAULT_ACCOUNT, FAULT_CASH, FAULT_NEW_RISK_TALLY, LIVE_ACCOUNT_UNSTATABLE,
        LIVE_CASH_UNPUBLISHED,
    };
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let buy = order_of(
        &limit_plan("t-fault-buy", "lot-2", Side::Buy, 1, Purpose::Add, 0, 60),
        TimeInForce::Day,
    );
    let sell = order_of(
        &limit_plan(
            "t-fault-exit",
            "lot-1",
            Side::Sell,
            5,
            Purpose::ProtectiveExit,
            0,
            61,
        ),
        TimeInForce::Day,
    );
    assert!(venue.admit(&buy, Purpose::Add).is_ok());
    for (kind, code) in [
        (FAULT_CASH, LIVE_CASH_UNPUBLISHED),
        (FAULT_ACCOUNT, LIVE_ACCOUNT_UNSTATABLE),
    ] {
        venue.note_fault(kind, "scripted");
        let refused = venue.admit(&buy, Purpose::Add).unwrap_err();
        assert_eq!(refused.reason, code, "{kind}");
        assert!(
            venue.admit(&sell, Purpose::ProtectiveExit).is_ok(),
            "{kind}"
        );
        venue.clear_fault(kind);
        assert!(venue.admit(&buy, Purpose::Add).is_ok(), "{kind}");
    }
    // A fault of another kind (the backup ledger's, a closed tally's) is shown, not a hold.
    venue.note_fault("backup_ledger", "scripted");
    venue.note_fault(FAULT_NEW_RISK_TALLY, "scripted");
    assert!(venue.admit(&buy, Purpose::Add).is_ok());
}

/// M2: the realtime-order channel down alone admits new risk once a fresh `OPEN` list stands —
/// `DEGRADED`, shown, never a refusal; without a fresh list it is the stale reads' refusal.
#[test]
fn the_channel_down_alone_passes_on_a_fresh_open_list() {
    let mut world = World::new();
    let io = ScriptIo::new();
    let venue = venue(&io, 10_000_000);
    world.tick();
    let at = world.now().unix_ns;
    io.with(|s| s.channel = TossChannel::default());
    reads_at(&io, Vec::new(), at);
    let observed = venue.account_snapshot(&[], Default::default(), at).unwrap();
    assert_eq!(observed.truth(), stock_domain::quality::Quality::Degraded);
    let status = venue.status(&[], at);
    assert!(status.new_risk_ready, "{:?}", status.degraded);
    let buy = order_of(
        &limit_plan("t-down-buy", "lot-2", Side::Buy, 1, Purpose::Add, 0, 70),
        TimeInForce::Day,
    );
    assert!(venue.admit(&buy, Purpose::Add).is_ok());
    // The OPEN list ages past T_fresh: STALE, new risk refused at check 2.
    let later = at + 61_000_000_000;
    io.with(|s| {
        s.account.buying_power.as_mut().unwrap().at_ns = later;
        s.account.holdings.as_mut().unwrap().at_ns = later;
    });
    let observed = venue
        .account_snapshot(&[], Default::default(), later)
        .unwrap();
    assert_eq!(observed.truth(), stock_domain::quality::Quality::Stale);
    assert!(!venue.status(&[], later).new_risk_ready);
}

// ── M3: one Toss account, one base, one shared daily tally ──────────────────

/// A whole-account evaluation in won only (`cash` buying power, `held` holdings, nothing USD).
fn krw_evaluation(cash: i128, held: i128) -> TossEvaluation {
    TossEvaluation {
        cash_krw: TossDec::new(cash, 0),
        cash_usd: TossDec::new(0, 2),
        held_krw: TossDec::new(held, 0),
        held_usd: TossDec::new(0, 2),
    }
}

/// The whole account answered at `at`: `evaluation`, its own currency's buying power `power`,
/// no holdings, and Toss's USD/KRW at ₩1,400.00 when `fx`.
fn account_at(io: &ScriptIo, evaluation: TossEvaluation, power: TossDec, fx: bool, at: i64) {
    io.with(|s| {
        s.account.evaluation = Some(Stamped {
            value: evaluation,
            at_ns: at,
        });
        s.account.buying_power = Some(Stamped {
            value: power,
            at_ns: at,
        });
        s.account.holdings = Some(Stamped {
            value: Vec::new(),
            at_ns: at,
        });
        s.account.usd_krw = fx.then_some(Stamped {
            value: TossDec::new(140_000, 2),
            at_ns: at,
        });
        s.open_list = Some(Stamped {
            value: Vec::new(),
            at_ns: at,
        });
    });
}

const US_SYMBOL: &str = "AAPL";

fn us_instrument() -> stock_domain::instrument::InstrumentId {
    stock_domain::instrument::InstrumentId::new("US:AAPL").unwrap()
}

/// The 30 % / 100 % share caps of 정민님 2026-10-25, on a KR venue.
fn share_venue_kr(io: &ScriptIo) -> TossLiveVenue {
    venue_rules(
        io,
        CapRule::Ratio(300_000),
        CapRule::Ratio(1_000_000),
        Arc::new(Approval(true)),
    )
}

/// The same share caps on a US venue (`ACCOUNT_US`, money scale 4).
fn share_venue_us(io: &ScriptIo) -> TossLiveVenue {
    let config = TossLiveVenueConfig {
        account_id: ACCOUNT_US.to_string(),
        market: MarketId::Us,
        money_scale: 4,
        lot_size: 1,
        declared: true,
        submit_wait: Duration::from_millis(10),
        cash_max_age_ns: 60_000_000_000,
        cash_validity_ns: 60_000_000_000,
        unknown_escalate_after_ns: 60_000_000_000,
        order_notional_cap: CapRule::Ratio(300_000),
        daily_new_risk_cap: CapRule::Ratio(1_000_000),
        fees: PaperCostSchedule::kis_paper_us_2026("2026-01-01")
            .unwrap()
            .schedule()
            .clone(),
        backup_stop_buffer_bp: 300,
    };
    let mut venue = TossLiveVenue::new(config, Box::new(io.clone()), Arc::new(Approval(true)))
        .unwrap()
        .with_ownership(true);
    venue
        .declare_symbol(
            &us_instrument(),
            VenueSymbol::new(MarketId::Us, US_SYMBOL, 0, None).unwrap(),
        )
        .unwrap();
    venue
}

/// A US `LIMIT` `BUY` of `shares` at $100.00.
fn us_buy(intent_id: &str, shares: i64, seq: u64) -> stock_execution::OrderIntent {
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("W01").unwrap(),
        pin("W01"),
        Some(LotId::new("lot-us").unwrap()),
        us(),
        us_instrument(),
        Side::Buy,
        qty(shares),
        Some(Price::new(10_000, 2).unwrap()),
        ordering(seq),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: 0,
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: Price::new(10_000, 2).unwrap(),
        fee_budget: money(FEE),
        decision: decision(intent_id),
        price_band: None,
        session: Default::default(),
    };
    order_of(&plan, TimeInForce::Day)
}

/// A KR `LIMIT` `BUY` of `shares` at 1,000.
fn kr_buy(intent_id: &str, shares: i64, seq: u64) -> stock_execution::OrderIntent {
    order_of(
        &limit_plan(intent_id, "lot-kr", Side::Buy, shares, Purpose::Add, 0, seq),
        TimeInForce::Day,
    )
}

/// M3: a KRW-only deposit is the whole base of the KR caps, no rate taken; a USD term counts
/// at Toss's USD/KRW, and while it needs a rate that is missing or old, new risk is refused by
/// its own code — the protective exit never.
#[test]
fn a_krw_only_deposit_caps_kr_from_the_whole_toss_account() {
    use stock_host::execution::live_caps::{LIVE_CAP_FX_ABSENT, LIVE_CAP_FX_STALE};
    let io = ScriptIo::new();
    let mut venue = share_venue_kr(&io);
    account_at(
        &io,
        krw_evaluation(10_000_000, 0),
        TossDec::new(10_000_000, 0),
        false,
        WALL_NS,
    );
    venue.poll(&[], WALL_NS);
    assert_eq!(venue.caps_now().unwrap(), (3_000_000, 10_000_000));
    // $1,000.00 of US holdings beside it: ₩1,400,000 more at ₩1,400.
    let with_usd = TossEvaluation {
        held_usd: TossDec::new(100_000, 2),
        ..krw_evaluation(10_000_000, 0)
    };
    account_at(&io, with_usd, TossDec::new(10_000_000, 0), true, WALL_NS);
    assert_eq!(venue.caps_now().unwrap(), (3_420_000, 11_400_000));
    let status = venue.status(&[], WALL_NS);
    let caps = status.caps.expect("the caps are stated");
    assert_eq!(caps.basis_raw, Some(11_400_000));
    assert_eq!(caps.usd_krw.as_deref(), Some("1400"));
    // The rate missing: refused by its code, the exit not.
    account_at(&io, with_usd, TossDec::new(10_000_000, 0), false, WALL_NS);
    let buy = kr_buy("t-fx-kr", 1, 80);
    let refused = venue.admit(&buy, Purpose::Add).unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_FX_ABSENT);
    let exit = order_of(
        &limit_plan(
            "t-fx-exit",
            "lot-1",
            Side::Sell,
            5,
            Purpose::ProtectiveExit,
            0,
            81,
        ),
        TimeInForce::Day,
    );
    assert!(venue.admit(&exit, Purpose::ProtectiveExit).is_ok());
    // The rate 61 s old beside a fresh round: stale, never the old rate.
    account_at(&io, with_usd, TossDec::new(10_000_000, 0), true, WALL_NS);
    let later = WALL_NS + 61_000_000_000;
    io.with(|s| s.account.evaluation.as_mut().unwrap().at_ns = later);
    venue.poll(&[], later);
    let refused = venue.admit(&buy, Purpose::Add).unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_FX_STALE);
    assert!(venue.admit(&exit, Purpose::ProtectiveExit).is_ok());
}

/// M3: the US account's per-order cap is 30 % of the same whole base, in dollars at Toss's
/// USD/KRW; with USD 0 to spend the cap still admits it — the cash check (preflight 11) is
/// what refuses, on the USD buying power alone.
#[test]
fn a_us_cap_is_the_whole_base_in_dollars_at_the_rate() {
    use stock_host::execution::live_caps::LIVE_CAP_FX_ABSENT;
    let io = ScriptIo::new();
    let mut venue = share_venue_us(&io);
    account_at(
        &io,
        krw_evaluation(10_000_000, 0),
        TossDec::new(0, 2),
        true,
        WALL_NS,
    );
    venue.poll(&[], WALL_NS);
    // ₩10,000,000 / 1400 = $7,142.8571 (money scale 4); 30 % = $2,142.8571.
    assert_eq!(venue.caps_now().unwrap(), (21_428_571, 71_428_571));
    let buy = us_buy("t-us-cap", 10, 90);
    assert!(
        venue.admit(&buy, Purpose::Add).is_ok(),
        "$1,000 is under it"
    );
    let observed = venue
        .account_snapshot(&[], Default::default(), WALL_NS)
        .unwrap();
    assert_eq!(observed.snapshot().cash_available().raw(), 0);
    // $3,000: over the per-order cap.
    let refused = venue
        .admit(&us_buy("t-us-over", 30, 91), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_ORDER_NOTIONAL_CAP");
    // A US cap with no rate: refused by its code.
    account_at(
        &io,
        krw_evaluation(10_000_000, 0),
        TossDec::new(0, 2),
        false,
        WALL_NS,
    );
    let refused = venue.admit(&buy, Purpose::Add).unwrap_err();
    assert_eq!(refused.reason, LIVE_CAP_FX_ABSENT);
}

/// M3: KR-LIVE-1 and US-LIVE-1 of one credential share one daily tally at 100 % of the whole
/// base, in won — once KR's sends take ₩9,000,000 of ₩10,000,000, a US $1,000 (₩1,400,000) is
/// refused and a $500 goes; what the US sent then holds KR's next.
#[test]
fn the_combined_daily_tally_stops_the_second_market() {
    let kr_io = ScriptIo::new();
    let us_io = ScriptIo::new();
    let mut kr = share_venue_kr(&kr_io);
    let mut us = share_venue_us(&us_io);
    let shared = stock_host::execution::live_caps::SharedNewRisk::default();
    kr.share_new_risk(shared.clone());
    us.share_new_risk(shared.clone());
    for io in [&kr_io, &us_io] {
        account_at(
            io,
            krw_evaluation(10_000_000, 0),
            TossDec::new(10_000_000, 0),
            true,
            WALL_NS,
        );
    }
    us_io.with(|s| {
        s.account.buying_power = Some(Stamped {
            value: TossDec::new(500_000, 2),
            at_ns: WALL_NS,
        })
    });
    kr.poll(&[], WALL_NS);
    us.poll(&[], WALL_NS);
    kr_io.with(|s| {
        s.create_answers = vec![
            TossSend::Accepted("kr-1".to_string()),
            TossSend::Accepted("kr-2".to_string()),
            TossSend::Accepted("kr-3".to_string()),
        ]
    });
    // Three KR BUYs of ₩3,000,000 (each at the 30 % per-order cap).
    for seq in 0..3_u64 {
        let buy = kr_buy(&format!("t-kr-{seq}"), 3_000, 100 + seq);
        kr.admit(&buy, Purpose::Add).unwrap();
        assert!(matches!(
            kr.submit(&buy, WALL_NS + 1),
            BrokerSubmitOutcome::Accepted { .. }
        ));
    }
    // A US $1,000 BUY: ₩9,000,000 + ₩1,400,000 is over the shared ₩10,000,000.
    let refused = us
        .admit(&us_buy("t-us-1", 10, 110), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_DAILY_NEW_RISK_CAP");
    assert!(refused.detail.contains(ACCOUNT_KR), "{}", refused.detail);
    // $500 (₩700,000) fits, and goes.
    let half = us_buy("t-us-2", 5, 111);
    us.admit(&half, Purpose::Add).unwrap();
    us_io.with(|s| s.create_answers = vec![TossSend::Accepted("us-1".to_string())]);
    assert!(matches!(
        us.submit(&half, WALL_NS + 2),
        BrokerSubmitOutcome::Accepted { .. }
    ));
    // KR's next ₩1,000,000: ₩9,700,000 sent, over the day.
    let refused = kr
        .admit(&kr_buy("t-kr-9", 1_000, 120), Purpose::Add)
        .unwrap_err();
    assert_eq!(refused.reason, "VENUE_DAILY_NEW_RISK_CAP");
    // ₩300,000 still fits.
    assert!(kr.admit(&kr_buy("t-kr-10", 300, 121), Purpose::Add).is_ok());
    let caps = kr
        .status(&[], WALL_NS + 2)
        .caps
        .expect("the caps are stated");
    assert_eq!(caps.daily_sent_raw, Some(9_700_000));
    assert_eq!(caps.daily_shared_with, vec![ACCOUNT_US.to_string()]);
}

/// C1: an `OPEN` answer holding an order this build cannot state is not kept — the read ages
/// and new risk is refused `BROKER_READ_STALE` — and the status names the orders that are why,
/// not only the read's age.
#[test]
fn an_open_answer_with_an_unstated_order_is_named_not_only_aged() {
    let io = ScriptIo::new();
    let venue = venue(&io, 10_000_000);
    let at = WALL_NS;
    reads_at(&io, Vec::new(), at - 61_000_000_000);
    io.with(|s| {
        s.account.buying_power.as_mut().unwrap().at_ns = at;
        s.account.holdings.as_mut().unwrap().at_ns = at;
        s.open_unstated = Some(Stamped {
            value: vec!["app-ext-1".to_string()],
            at_ns: at,
        });
    });
    let status = venue.status(&[], at);
    assert!(!status.new_risk_ready);
    assert!(
        status
            .degraded
            .iter()
            .any(|line| line.contains("app-ext-1") && line.contains("does not know")),
        "{:?}",
        status.degraded
    );
    assert!(
        status
            .degraded
            .iter()
            .any(|line| line.starts_with("BROKER_READ_STALE")),
        "{:?}",
        status.degraded
    );
}
