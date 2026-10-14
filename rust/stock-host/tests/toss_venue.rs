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
use stock_host::execution::toss_venue::{
    BackupOutcome, LiveLotProtection, ReaskGate, TossAccountCache, TossBackupStop, TossBrokerIo,
    TossChannel, TossDec, TossListStatus, TossLiveVenue, TossLiveVenueConfig, TossMatch,
    TossNewOrder, TossOrderRow, TossOrderStatus, TossOrderType, TossSend, TossTif,
};
use stock_host::execution::{
    BrokerAdapter, BrokerRefusal, BrokerSubmitOutcome, CrashPoint, ExecutionPlan,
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
    conditional_creates: Vec<TossBackupStop>,
    conditional_modifies: Vec<(String, TossBackupStop)>,
    conditional_cancels: Vec<String>,
    rows: Vec<TossOrderRow>,
    lists_asked: Vec<TossListStatus>,
    orders_asked: Vec<String>,
    lists_at: Option<i64>,
    channel: TossChannel,
    idempotent: bool,
    matched: Option<TossMatch>,
    account: TossAccountCache,
    next_conditional: u32,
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

    fn create(&mut self, order: &TossNewOrder, _wait: Duration) -> TossSend<String> {
        self.with(|s| {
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
            s.cancels.push(order_id.to_string());
            TossSend::Accepted(format!("{order_id}-cancel"))
        })
    }

    fn create_conditional(&mut self, stop: &TossBackupStop, _wait: Duration) -> TossSend<String> {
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
            s.next_conditional += 1;
            TossSend::Accepted(format!("cond-{}", s.next_conditional))
        })
    }

    fn cancel_conditional(&mut self, conditional_id: &str, _wait: Duration) -> TossSend<()> {
        self.with(|s| {
            s.conditional_cancels.push(conditional_id.to_string());
            TossSend::Accepted(())
        })
    }

    fn account(&self) -> TossAccountCache {
        self.with(|s| s.account.clone())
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

    fn channel(&self) -> TossChannel {
        self.with(|s| s.channel)
    }

    fn resend_is_idempotent(&self, _first_sent_ns: i64, _now_ns: i64) -> bool {
        self.with(|s| s.idempotent)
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
            }
        }
    }
}

const SYMBOL: &str = "005930";

fn venue(io: &ScriptIo, cap: i64) -> TossLiveVenue {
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
        order_notional_cap: Money::new(cap, 0).unwrap(),
        daily_new_risk_cap: Money::new(cap * 5, 0).unwrap(),
        fees: PaperCostSchedule::kis_contest_2026("2026-01-01")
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
}

// ── UNKNOWN: the key inside the window, the lists past it, never a resend ──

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
    let mut venue = venue(&io, 10_000_000);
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

// ── the broker-side backup stop ─────────────────────────────────────────────

#[test]
fn the_backup_stop_follows_its_lot_and_a_late_fire_is_recorded_refused() {
    let io = ScriptIo::new();
    let mut venue = venue(&io, 10_000_000);
    let lot = |stop: i64| LiveLotProtection {
        lot_key: "pos-1".to_string(),
        instrument: instrument(),
        qty: Qty::new(10, 0).unwrap(),
        stop: Price::new(stop, 0).unwrap(),
    };
    // Placed below the stop by the buffer, on the tick grid.
    let outcomes = venue.sync_backup_stops(&[lot(1_000)], 1_000);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Placed { trigger, .. }] if trigger.raw() == 970)
    );
    let placed = io.with(|s| s.conditional_creates[0].clone());
    assert_eq!(
        (placed.symbol.as_str(), placed.quantity.raw()),
        (SYMBOL, 10)
    );
    // Nothing moved: nothing written.
    assert!(venue.sync_backup_stops(&[lot(1_000)], 2_000).is_empty());
    // The stop rose: the conditional is moved up (a new id).
    let outcomes = venue.sync_backup_stops(&[lot(1_100)], 3_000);
    assert!(
        matches!(&outcomes[..], [BackupOutcome::Moved { from, to, .. }]
        if from.raw() == 970 && to.raw() == 1_067)
    );
    assert_eq!(io.with(|s| s.conditional_modifies[0].0.clone()), "cond-1");
    // A lower stop never lowers it.
    assert!(venue.sync_backup_stops(&[lot(1_000)], 4_000).is_empty());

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

    // The lot closed: its conditional is cancelled.
    let outcomes = venue.sync_backup_stops(&[], 7_000);
    assert!(matches!(&outcomes[..], [BackupOutcome::Cancelled { .. }]));
    assert_eq!(
        io.with(|s| s.conditional_cancels.clone()),
        vec!["cond-2".to_string()]
    );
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
    assert!(venue.sync_backup_stops(&[], 1).is_empty());
    let status = venue.status(&[], 1);
    assert!(status.on_blockers.contains(&"LIVE_ORDER_FEATURE_ABSENT"));
    assert!(!status.order_capability);
}
