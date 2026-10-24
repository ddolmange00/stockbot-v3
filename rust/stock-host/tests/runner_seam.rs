//! Runner seam goldens (Shadow runner wave 2): the read seam the runner plans
//! from, the one transaction a tick commits, the runtime → execd cancel, the
//! runner's recovery statement and research registration — each through the
//! public `HostService` API of the two in-process services in
//! `support/world.rs`.
//!
//! Every behaviour is pinned at its success boundary and at the very next
//! failure boundary, and every refusal is checked for the two things the tick
//! contract promises about it: nothing was written, and the writer is not
//! fenced (`WAVE2_CONTRACT` §3). The generation-9 rows (`lifecycle.sql`) are
//! pinned the same way: each rule the table's triggers hold is found by the
//! read-only pass first.

#[path = "support/world.rs"]
mod world;

use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::family::Family;
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::sqlite::research::Recorded;
use stock_domain::time::Pit4;
use stock_execution::{AccountKey, LotId, OrderEvent};
use stock_host::composition::scan::FamilyFact;
use stock_host::execution::{
    AllocationCommit, CancelRequest, CandidateCommit, CapitalView, CrashPoint, ExecutionPlan,
    HoldRecord, HumanResolution, HumanResolutionKind, HumanWait, KillView, ObservedOrder,
    PositionCommit, RunLink, RunOpening, RunnerState, StoredCandidate, TickCommit, TickReceipt,
};
use stock_host::human::HumanStore;
use stock_host::service::{HostError, Request};
use stock_position::{
    AccountId as ArbitrationAccount, AllocationRecord, FillId, PlannedLadder, PositionOpen,
    PositionState, Purpose, Reservation, ReservationClass, Side, Sleeve,
};
use stock_runtime::event::EventId;
use stock_runtime::human::{HumanHandoff, HumanReceipt, HumanRequest, PositionControl};
use stock_runtime::lifecycle::{ReadyCondition, ServiceKind as K, ServiceState};
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft};
use stock_runtime::replay::ReplayMode;
use stock_runtime::tape::{
    CapitalOpening, DecisionTape, StepItem, StepKind, TapeLink, TerminalAccounting,
};
use stock_runtime::trial::PackagePin;
use stock_runtime::{ReproCapsule, TrialSpec, TrialSpecHash};
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DiscoverySignal};
use stock_surface::{
    AccountId, ActorAuth, ActorId, ApprovalEvent, ApprovalId, AuthMethod, CommandId, EntityId,
    EntityKind, EntityRef, ExplicitConfirm, HumanCommand, HumanCommandKind, HumanPayload,
    RiskApproval, RiskClass, RiskIncreasing, RiskReducing, StateRefresh,
};
use world::*;

// ── helpers ─────────────────────────────────────────────────────────────────

/// Commits one tick at the world's next instant. A tick that issued no engine
/// number (`issued_seq` 0) carries the cursor as it stands, and a tick the
/// test did not number is numbered with that instant, so every tick of a test
/// is numbered above the ones before it; a test that hands one tick in twice
/// numbers it itself ([`number`]).
fn commit(world: &mut World, mut tick: TickCommit) -> Result<TickReceipt, HostError> {
    if tick.issued_seq == 0 {
        tick.issued_seq = world.runtime().runner_state().unwrap().issued_seq;
    }
    raw_commit(world, tick)
}

/// [`commit`] with `issued_seq` exactly as given.
fn raw_commit(world: &mut World, mut tick: TickCommit) -> Result<TickReceipt, HostError> {
    let now = world.tick();
    if tick.tick_seq == 0 {
        tick.tick_seq = u64::try_from(now.monotonic_ns).unwrap();
    }
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
}

/// The number [`commit`] would give the world's next tick.
fn number(world: &World) -> u64 {
    u64::try_from(world.now().monotonic_ns + 1).unwrap()
}

/// The run every plan of this file is recorded on.
const EXEC_RUN: &str = "run-exec";

/// The decision a plan for `intent` came from, as the tape records it on
/// `run_id`: a candidate root reading one market fact, its scenario, the entry
/// intent and the `ORDER_INTENT` link whose item id is the intent id — the
/// link `commit_tick` pairs the plan with. Numbered from `*seq + 1`.
fn decision_links(run_id: &str, intent: &str, seq: &mut u64) -> Vec<RunLink> {
    let mut parent: Option<String> = None;
    let mut links = Vec::new();
    for (kind, item) in [
        (StepKind::CandidateTransition, format!("cand-{intent}")),
        (StepKind::ScenarioRevision, format!("scn-{intent}")),
        (StepKind::EntryPmIntent, format!("epi-{intent}")),
        (StepKind::OrderIntent, intent.to_string()),
    ] {
        *seq += 1;
        let next = link(run_id, kind, &item, *seq, parent.as_deref());
        parent = Some(next.link.link_id.clone());
        links.push(next);
    }
    links
}

/// A tick carrying `plans`, each paired with its decision on the tape
/// ([`decision_links`]), numbered past the engine sequence the runtime holds.
fn plans(world: &mut World, plans: Vec<ExecutionPlan>) -> TickCommit {
    let mut seq = world.runtime().runner_state().unwrap().issued_seq;
    let mut links = Vec::new();
    for plan in &plans {
        if let Some(intent) = plan.intents.first() {
            links.extend(decision_links(
                EXEC_RUN,
                intent.intent_id().as_str(),
                &mut seq,
            ));
        }
    }
    TickCommit {
        issued_seq: seq,
        runs: vec![run(EXEC_RUN)],
        links,
        plans,
        ..TickCommit::default()
    }
}

/// [`plans`], committed.
fn submit_tick(world: &mut World, list: Vec<ExecutionPlan>) -> Result<TickReceipt, HostError> {
    let tick = plans(world, list);
    commit(world, tick)
}

fn cancel(intent: &str) -> TickCommit {
    TickCommit {
        cancels: vec![CancelRequest {
            intent_id: intent.to_string(),
            reason: "kill: resting BUY".to_string(),
        }],
        ..TickCommit::default()
    }
}

/// The capital view at the world's current instant.
fn view(world: &mut World) -> CapitalView {
    let now = world.now();
    world.runtime().capital_view(&kr(), now).unwrap()
}

/// A BUY of `shares` against the account revision the view reports now.
fn buy_plan(world: &mut World, intent: &str, lot: &str, shares: i64, seq: u64) -> ExecutionPlan {
    let revision = view(world).account_revision;
    plan(
        "W01",
        intent,
        lot,
        &kr(),
        Side::Buy,
        shares,
        Purpose::Add,
        revision,
        0,
        seq,
    )
}

/// A SELL of a lot this account holds, for `purpose`.
fn sell_plan(
    world: &mut World,
    intent: &str,
    lot: &str,
    shares: i64,
    purpose: Purpose,
    seq: u64,
) -> ExecutionPlan {
    let revision = view(world).account_revision;
    plan(
        "W01",
        intent,
        lot,
        &kr(),
        Side::Sell,
        shares,
        purpose,
        revision,
        0,
        seq,
    )
}

/// Row counts of every table a tick writes, the outbox and the account row —
/// "nothing was written" is this value unchanged.
fn footprint(world: &World) -> Vec<String> {
    let mut rows: Vec<String> = [
        "execution_intents",
        "execution_reservations",
        "capital_reservations",
        "pending_buys",
        "open_orders",
        "ipc_outbox",
        "idempotency_keys",
        "runner_journal",
        "candidate_record",
        "decision_tape_link",
    ]
    .iter()
    .map(|table| {
        format!(
            "{table}={}",
            world.count(K::Runtime, &format!("SELECT count(*) FROM {table}"))
        )
    })
    .collect();
    rows.push(format!("{:?}", world.account(ACCOUNT_KR)));
    rows
}

/// The conservation identity and the two sums the view promises.
fn balanced(view: &CapitalView) {
    assert_eq!(
        view.opening.raw(),
        view.cash_available.raw()
            + view.hard_reserved.raw()
            + view.deployed.raw()
            + view.open_fee_basis.raw()
            - view.realized_pnl.raw(),
        "{view:?}"
    );
    assert_eq!(
        view.pending_buy_by_instrument
            .values()
            .map(|m| m.raw())
            .sum::<i64>(),
        view.hard_reserved.raw(),
        "every live reservation is a BUY: {view:?}"
    );
    assert_eq!(
        view.deployed_by_instrument
            .values()
            .map(|m| m.raw())
            .sum::<i64>(),
        view.deployed.raw(),
        "{view:?}"
    );
}

fn refused(result: Result<TickReceipt, HostError>, reason: &str) {
    match result {
        Err(HostError::Contract(got)) => assert_eq!(got, reason),
        other => panic!("expected the refusal {reason:?}, got {other:?}"),
    }
}

/// The runtime's copy of an order's state.
fn runtime_state(world: &World, intent: &str) -> String {
    world
        .db(K::Runtime)
        .query_row(
            "SELECT state FROM open_orders WHERE intent_id=?1",
            [intent],
            |r| r.get(0),
        )
        .unwrap()
}

/// Execd's receipt of cancel attempt `attempt` of `intent`:
/// `(outcome, settled)`.
fn cancel_receipt(world: &World, intent: &str, attempt: u32) -> (String, bool) {
    world
        .db(K::Execd)
        .query_row(
            "SELECT outcome, settled_at_ns IS NOT NULL FROM idempotency_keys \
             WHERE idempotency_key=?1",
            [format!("stock-host.reconcile.v1:cancel:{intent}:{attempt}")],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

/// What the execd loop would drive now.
fn queue(world: &mut World) -> Vec<String> {
    let now = world.now();
    world.execd().drive_queue(now).unwrap()
}

/// Reconciles against execd's own book, then commits a resting (acknowledged,
/// unfilled) BUY of ten shares and drives it.
fn resting_buy(world: &mut World, intent: &str, lot: &str, adapter: &mut ScriptAdapter) {
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let plan = buy_plan(world, intent, lot, 10, 10);
    submit_tick(world, vec![plan]).unwrap();
    world.pump();
    world.drive(intent, adapter).unwrap();
    world.pump();
}

// ── H1: the capital view ────────────────────────────────────────────────────

/// FIX-1025 D2 (정민님 2026-10-25): no pair's broker row admits or refuses new risk. An
/// instrument of the account (here: one with a working buy) is in the view's fresh set at every
/// instant — a minute behind, or past five minutes — and its stamp admits at that instant (`stock_features::truth_admits_new_risk`, the planner's truth column). Once
/// execd states the account's broker reads (`Wire::BrokerCash`), they decide for the whole
/// account: fresh, every instrument; stale, none.
#[test]
fn the_accounts_broker_reads_and_no_rows_age_decide_the_fresh_set() {
    let mut world = World::new();
    world.initialize(&kr());
    let plan = buy_plan(&mut world, "i-fresh", "lot-1", 10, 10);
    submit_tick(&mut world, vec![plan]).unwrap();
    let observed = world.now();
    let key = instrument().as_str().to_string();
    let at = |unix_ns: i64| stock_host::service::Time {
        monotonic_ns: observed.monotonic_ns,
        unix_ns,
    };
    let fresh_at = |world: &mut World, unix_ns: i64| {
        let view = world.runtime().capital_view(&kr(), at(unix_ns)).unwrap();
        let stamp = view
            .broker_truth
            .as_ref()
            .and_then(|rows| rows.get(&key))
            .cloned();
        let stamped = stamp.is_some_and(|stamp| {
            stock_features::truth_admits_new_risk(&stamp.state, stamp.observed_at_ns, unix_ns)
        });
        (view.fresh_instruments.contains(&key), stamped)
    };
    for unix_ns in [
        observed.unix_ns,
        observed.unix_ns - 61_000_000_000,
        observed.unix_ns + stock_features::TRUTH_MAX_AGE_NS + 1_000_000_000,
    ] {
        assert_eq!(fresh_at(&mut world, unix_ns), (true, true), "{unix_ns}");
    }

    let now = world.tick();
    let reads = |read_at: i64| {
        stock_host::execution::BrokerReadStatus::new(
            Some(read_at),
            Some(read_at),
            true,
            30_000_000_000,
        )
    };
    let cash = |at_ns: i64, read_at: i64| stock_host::execution::BrokerCashObservation {
        account_id: ACCOUNT_KR.to_owned(),
        market: stock_domain::market::MarketId::Kr,
        venue: "KIS_PAPER".to_owned(),
        orderable_cash: None,
        deposit: None,
        as_of_ns: None,
        observed_at_ns: at_ns,
        valid_until_ns: at_ns,
        source_tr: "VTTC8908R".to_owned(),
        quality: Quality::Missing,
        reason: Some("no buying-power answer".to_owned()),
        balance: None,
        reads: Some(reads(read_at)),
    };
    assert!(
        world
            .execd()
            .publish_broker_cash(cash(now.unix_ns, now.unix_ns - 31_000_000_000), now)
            .unwrap()
    );
    world.pump();
    let decided = world.now().unix_ns;
    assert!(
        !fresh_at(&mut world, decided).0,
        "stale reads: no instrument of the account"
    );
    let now = world.tick();
    assert!(
        world
            .execd()
            .publish_broker_cash(cash(now.unix_ns, now.unix_ns), now)
            .unwrap()
    );
    world.pump();
    let decided = world.now().unix_ns;
    assert_eq!(fresh_at(&mut world, decided), (true, true), "fresh reads");
}

/// FIX-1025 A10 (정민님 2026-10-25: the broker's holding is the answer): a broker account's
/// stamps state the holding of execd's last balance answer — the instrument's rows summed, zero
/// when a whole answer has none of it — observed at the answer's instant, and the file's own
/// `execution_truth` rows are not read for it. No quantity is claimed when the answer cannot
/// say: a row without a quantity, a row naming no single instrument, execd's send or fill since
/// (`active_after`), or the runtime's order on it working or moved at or after the answer.
#[test]
fn a_broker_accounts_stamps_carry_the_balance_holding_only_when_settled() {
    use stock_host::execution::{BrokerBalanceFacts, BrokerHoldingFacts};
    let mut world = World::new();
    world.initialize(&kr());
    let key = instrument().as_str().to_string();
    let before_fill = world.now().unix_ns;
    let mut filled = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut filled, 10);
    let row = |qty: Option<u64>, instrument: Option<&str>| BrokerHoldingFacts {
        symbol: "005930".to_owned(),
        instrument_id: instrument.map(str::to_owned),
        qty,
        orderable_qty: qty,
        avg_price: Some("70000".to_owned()),
        price: None,
        purchase_amount: None,
        eval_amount: qty.map(|qty| format!("{}.00", qty * 71_000)),
        pnl: None,
        pnl_rate_pct: None,
    };
    // (the stamp's quantity, whether it is observed at the answer's instant, its value)
    let publish = |world: &mut World,
                   as_of: Option<i64>,
                   holdings: Vec<BrokerHoldingFacts>,
                   held: Option<u32>,
                   active_after: Vec<String>| {
        let now = world.tick();
        let as_of = as_of.unwrap_or(now.unix_ns);
        let cash = stock_host::execution::BrokerCashObservation {
            account_id: ACCOUNT_KR.to_owned(),
            market: stock_domain::market::MarketId::Kr,
            venue: "KIS_PAPER".to_owned(),
            orderable_cash: None,
            deposit: None,
            as_of_ns: None,
            observed_at_ns: now.unix_ns,
            valid_until_ns: now.unix_ns,
            source_tr: "VTTC8908R".to_owned(),
            quality: Quality::Missing,
            reason: Some("no buying-power answer".to_owned()),
            balance: Some(BrokerBalanceFacts {
                source_tr: "VTTC8434R".to_owned(),
                as_of_ns: as_of,
                held_instruments: held,
                total_eval: None,
                fees_today: None,
                buy_amount_today: None,
                sell_amount_today: None,
                account_totals: std::collections::BTreeMap::new(),
                holdings,
                active_after,
            }),
            reads: Some(stock_host::execution::BrokerReadStatus::new(
                Some(as_of),
                Some(as_of),
                true,
                30_000_000_000,
            )),
        };
        assert!(world.execd().publish_broker_cash(cash, now).unwrap());
        world.pump();
        let decided = world.now();
        let stamp = world
            .runtime()
            .capital_view(&kr(), decided)
            .unwrap()
            .broker_truth
            .and_then(|rows| rows.get(&key).cloned())
            .expect("an open lot's instrument is stamped");
        assert_eq!(stamp.state, "MATCHED");
        (
            stamp.position_qty,
            stamp.observed_at_ns == as_of,
            stamp.market_value.map(|value| value.raw()),
        )
    };
    let mine = Some(key.as_str());
    assert_eq!(
        publish(
            &mut world,
            Some(before_fill),
            vec![row(Some(10), mine)],
            Some(1),
            Vec::new()
        )
        .0,
        None,
        "the fill moved the order after the answer"
    );
    assert_eq!(
        publish(
            &mut world,
            None,
            vec![row(Some(7), mine), row(Some(3), mine)],
            Some(2),
            Vec::new()
        ),
        (Some(10), true, Some(710_000)),
        "the instrument's rows summed — shares and the broker's value — at the answer's instant"
    );
    assert_eq!(
        publish(&mut world, None, Vec::new(), Some(0), Vec::new()),
        (Some(0), true, Some(0)),
        "a whole answer holding none of it"
    );
    assert_eq!(
        publish(
            &mut world,
            None,
            vec![row(Some(5), None)],
            Some(1),
            Vec::new()
        )
        .0,
        None,
        "a row naming no single instrument: the answer cannot say none"
    );
    assert_eq!(
        publish(&mut world, None, Vec::new(), Some(1), Vec::new()).0,
        None,
        "a holding not restated as a row"
    );
    assert_eq!(
        publish(&mut world, None, vec![row(None, mine)], None, Vec::new()).0,
        None,
        "a row without a quantity is not zero"
    );
    assert_eq!(
        publish(
            &mut world,
            None,
            vec![row(Some(10), mine)],
            Some(1),
            vec![key.clone()]
        )
        .0,
        None,
        "execd sent or filled on it since the answer"
    );
    let mut resting = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    resting_buy(&mut world, "i-rest", "lot-2", &mut resting);
    assert_eq!(
        publish(
            &mut world,
            None,
            vec![row(Some(10), mine)],
            Some(1),
            Vec::new()
        )
        .0,
        None,
        "an order of it still working"
    );
}

/// The view is the reserve arithmetic: what a BUY reserves shows up as
/// `hard_reserved` and as that instrument's pending BUY, a fill moves its shares
/// to `deployed`, and the identity holds throughout. An account nobody opened is
/// an error, not an empty account, and reading never fences.
#[test]
fn capital_view_matches_the_reserve_arithmetic_including_live_buys() {
    let mut world = World::new();
    let now = world.now();
    match world.runtime().capital_view(&kr(), now) {
        Err(HostError::Contract(reason)) => {
            assert_eq!(reason, "capital account is not initialized")
        }
        other => panic!("an unopened account must be refused, got {other:?}"),
    }
    let foreign = AccountKey::new(ACCOUNT_KR, stock_domain::market::MarketId::Us).unwrap();
    world.initialize(&kr());
    let now = world.now();
    assert!(world.runtime().capital_view(&foreign, now).is_err());
    assert!(!world.runtime().snapshot().fenced, "a read never fences");

    let opened = view(&mut world);
    assert_eq!(opened.cash_available, money(OPENING));
    assert_eq!(opened.opening, money(OPENING));
    assert_eq!(opened.hard_reserved, money(0));
    assert_eq!(opened.kill, KillView::Absent, "no control row is no kill");
    assert!(!opened.paused && !opened.clock_blocks_new_risk && !opened.draining);
    assert!(!opened.blocks_new_risk());
    assert!(
        opened.fresh_instruments.is_empty(),
        "nothing of the account names the instrument yet"
    );
    assert!(opened.registered_intents.is_empty());
    assert_eq!(opened.account_revision, world.account_revision(ACCOUNT_KR));
    balanced(&opened);

    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let fresh = view(&mut world);
    let key = instrument().as_str().to_string();
    assert!(
        !fresh.fresh_instruments.contains(&key),
        "execd's answer names no instrument at the runtime (FIX-1025 A11)"
    );
    assert!(fresh.occupied_instruments.is_empty());

    let plan = buy_plan(&mut world, "i-view", "lot-1", 10, 10);
    let receipt = submit_tick(&mut world, vec![plan]).unwrap();
    assert_eq!(receipt.admitted, vec!["i-view".to_string()]);
    let reserved = view(&mut world);
    assert_eq!(reserved.hard_reserved, money(10 * PRICE + FEE));
    assert_eq!(
        reserved.pending_buy_by_instrument.get(&key),
        Some(&money(10 * PRICE + FEE))
    );
    assert_eq!(reserved.cash_available, money(OPENING - 10 * PRICE - FEE));
    assert!(reserved.registered_intents.contains("i-view"));
    assert!(reserved.occupied_instruments.contains(&key));
    assert!(
        reserved.fresh_instruments.contains(&key),
        "a working buy names it"
    );
    assert_eq!(reserved.account_revision, fresh.account_revision + 1);
    let row = world.account(ACCOUNT_KR);
    assert_eq!(
        (row.cash, row.reserved),
        (reserved.cash_available.raw(), reserved.hard_reserved.raw())
    );
    balanced(&reserved);

    // Four of ten shares fill: 4 000 is deployed, six shares and the fee budget
    // stay reserved, and the fill re-opens the question of broker truth.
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
    world.drive("i-view", &mut adapter).unwrap();
    world.pump();
    let partial = view(&mut world);
    assert_eq!(
        partial.deployed_by_instrument.get(&key),
        Some(&money(4 * PRICE))
    );
    assert_eq!(
        partial.pending_buy_by_instrument.get(&key),
        Some(&money(6 * PRICE + FEE))
    );
    assert_eq!(partial.open_fee_basis, money(20));
    assert_eq!(
        partial.cash_available,
        money(OPENING - 4 * PRICE - 20 - (6 * PRICE + FEE))
    );
    assert!(
        partial.fresh_instruments.contains(&key),
        "a fill no longer lapses the instrument's new risk (FIX-1025 D2)"
    );
    balanced(&partial);

    let lots = world.runtime().open_lots(&kr()).unwrap();
    assert_eq!(lots.len(), 1);
    assert_eq!(lots[0].lot_id.as_str(), "lot-1");
    assert_eq!(lots[0].qty, qty(4));
    assert_eq!(lots[0].cost_basis, money(4 * PRICE));
    assert_eq!(lots[0].entry_fee_basis, money(20));
    assert_eq!(lots[0].pin.management_owner_strategy(), "W01");
    let working = world.runtime().working_orders(&kr()).unwrap();
    assert_eq!(working.len(), 1);
    assert_eq!(working[0].state, OrderState::Partial);
    assert_eq!((working[0].filled, working[0].remaining), (qty(4), qty(6)));
    assert_eq!(working[0].purpose, Purpose::Add);
    assert!(!working[0].cancel_requested);
}

// ── H2: the tick transaction ────────────────────────────────────────────────

/// `CrashPoint::BeforeCommit` leaves no row, no frame and no mark. After a
/// commit whose answer is lost (`CrashPoint::AfterCommit`) the whole tick is
/// durable, and the identical tick handed in again — journal entries, a new
/// candidate, a cancel and a plan — is answered with its original receipt and
/// writes nothing at all: no second journal entry, no second cancel, no second
/// intent. The same number with other content, a number below the last
/// recorded one and the number 0 are refused.
#[test]
fn a_tick_commits_whole_or_not_at_all() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = view(&mut world).account_revision;
    let pair = [("i-a", 10), ("i-b", 5)].map(|(intent, shares)| {
        plan(
            "W01",
            intent,
            &format!("lot-{intent}"),
            &kr(),
            Side::Buy,
            shares,
            Purpose::Add,
            revision,
            0,
            10,
        )
    });
    let mut first = plans(&mut world, pair.to_vec());
    first.tick_seq = number(&world);

    let before = footprint(&world);
    let now = world.tick();
    assert!(
        world
            .runtime()
            .commit_tick(
                first.clone(),
                ExecutionMode::Shadow,
                now,
                CrashPoint::BeforeCommit
            )
            .is_err()
    );
    assert_eq!(
        footprint(&world),
        before,
        "a tick that dies before its commit leaves nothing"
    );

    // The successor process re-establishes broker truth and commits the tick.
    world.restart_runtime();
    assert_eq!(world.runtime().runner_state().unwrap().last_tick_seq, 0);
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let receipt = commit(&mut world, first.clone()).unwrap();
    assert!(!receipt.replayed);
    assert_eq!(receipt.tick_seq, first.tick_seq);
    assert_eq!(receipt.admitted, vec!["i-a".to_string(), "i-b".to_string()]);
    assert_eq!(
        world.account_revision(ACCOUNT_KR),
        revision + 2,
        "both plans carried one snapshot's revision and were applied in order"
    );
    assert_eq!(world.runtime().snapshot().unacked_frames, 2);
    assert_eq!(world.account(ACCOUNT_KR).reserved, 15 * PRICE + 2 * FEE);
    assert_eq!(
        world.runtime().runner_state().unwrap().last_tick_seq,
        first.tick_seq
    );

    // i-a rests at the venue, so the next tick can cancel it.
    world.pump();
    let mut resting = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    world.drive("i-a", &mut resting).unwrap();
    world.pump();
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);

    // The commit happens; the process dies before returning.
    let (registry, id) = discovered(100);
    let c = buy_plan(&mut world, "i-c", "lot-c", 1, 10);
    let mut late = plans(&mut world, vec![c]);
    late.journal = vec![
        json!({ "tick": "late", "inputs": ["fact-1"] }),
        json!({ "tick": "late", "step": 2 }),
    ];
    late.candidates = vec![candidate(record_of(&registry, &id), None)];
    late.cancels = cancel("i-a").cancels;
    late.tick_seq = number(&world);
    let now = world.tick();
    assert!(
        world
            .runtime()
            .commit_tick(
                late.clone(),
                ExecutionMode::Shadow,
                now,
                CrashPoint::AfterCommit
            )
            .is_err()
    );
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_intents WHERE intent_id='i-c'"
        ),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM runner_journal"),
        2
    );

    // The same tick again, from the successor: its receipt, and not a row.
    world.restart_runtime();
    let unchanged = footprint(&world);
    let retry = commit(&mut world, late.clone()).unwrap();
    assert!(retry.replayed);
    assert_eq!(retry.tick_seq, late.tick_seq);
    assert_eq!(
        retry.admitted,
        vec!["i-c".to_string()],
        "the original receipt"
    );
    assert_eq!(retry.cancels, vec!["i-a".to_string()]);
    assert_eq!(retry.journal_seqs, vec![1, 2]);
    assert_eq!(retry.candidate_versions[id.as_str()], 1);
    assert_eq!(
        footprint(&world),
        unchanged,
        "the retry wrote nothing: no journal entry, no candidate, no cancel, no intent"
    );

    // Another tick under that number, an older number, and no number at all.
    let mut other = late.clone();
    other.journal.push(json!({ "tick": "late", "step": 3 }));
    refused(
        commit(&mut world, other),
        "the tick number already names another tick",
    );
    let mut stale = late.clone();
    stale.tick_seq -= 1;
    refused(
        commit(&mut world, stale),
        "the tick number is below the last recorded tick",
    );
    let now = world.tick();
    assert!(matches!(
        world.runtime().commit_tick(
            TickCommit::default(),
            ExecutionMode::Shadow,
            now,
            CrashPoint::None
        ),
        Err(HostError::Contract("ticks are numbered from 1"))
    ));
    assert_eq!(footprint(&world), unchanged);
    assert!(!world.runtime().snapshot().fenced);

    world.pump();
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM orders"),
        3,
        "three intents reached execd once each"
    );
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM idempotency_keys WHERE idempotency_key LIKE '%:cancel:i-a:%'"
        ),
        1,
        "one cancel request"
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM runner_journal"),
        2
    );
}

/// One tick is judged against one account snapshot, cumulatively: the second
/// BUY sees the cash the first one reserves. A batch that does not fit is
/// refused whole — nothing written, nothing fenced — and the batch one share
/// smaller commits.
#[test]
fn a_batch_is_judged_cumulatively_against_one_account_snapshot() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    // 9 000 shares hold 9 000 050; 999 950 is left, and a second BUY needs
    // shares * 1 000 + 50 of it.
    let first = buy_plan(&mut world, "i-big", "lot-big", 9_000, 10);
    let too_much = buy_plan(&mut world, "i-next", "lot-next", 1_000, 20);
    let before = footprint(&world);
    refused(
        submit_tick(&mut world, vec![first.clone(), too_much.clone()]),
        "insufficient available capital",
    );
    assert_eq!(footprint(&world), before);
    assert!(!world.runtime().snapshot().fenced);
    // Each plan alone fits the account; the refusal is the batch's.
    const {
        assert!(9_000 * PRICE + FEE <= OPENING && 1_000 * PRICE + FEE <= OPENING);
        assert!(10_000 * PRICE + 2 * FEE > OPENING);
    }

    let mut twice = plans(&mut world, vec![first.clone()]);
    twice.plans.push(first.clone());
    refused(
        commit(&mut world, twice),
        "an intent appears twice in one tick",
    );

    let fits = buy_plan(&mut world, "i-next", "lot-next", 999, 20);
    let receipt = submit_tick(&mut world, vec![first, fits]).unwrap();
    assert_eq!(receipt.admitted.len(), 2);
    let after = view(&mut world);
    assert_eq!(
        after.cash_available,
        money(OPENING - 9_999 * PRICE - 2 * FEE)
    );
    balanced(&after);
}

/// `plan/LIVE.md` LIVE-13 U4: a plan's hand-off mode is its account's, so a
/// plan whose intents name two accounts is refused before any write — with
/// or without an account in another mode, and whichever account comes first
/// (else it would go out in its first account's mode). A one-account plan
/// commits as it always did, and `commit_tick_with_modes` with no account
/// named is `commit_tick` exactly: the same tick handed in again through it
/// is recognised as the one recorded.
#[test]
fn a_plan_of_two_accounts_is_refused_before_any_write() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let before = footprint(&world);
    let paper = AccountKey::new("KR-PAPER-1", stock_domain::market::MarketId::Kr).unwrap();
    let paper_modes =
        std::collections::BTreeMap::from([("KR-PAPER-1".to_owned(), ExecutionMode::Paper)]);

    let single = buy_plan(&mut world, "i-1", "lot-1", 10, 10);
    let revision = view(&mut world).account_revision;
    let other = plan(
        "W01",
        "i-1-paper",
        "lot-1-paper",
        &paper,
        Side::Buy,
        10,
        Purpose::Add,
        revision,
        0,
        10,
    );
    let mut shadow_first = single.clone();
    shadow_first.intents.push(other.intents[0].clone());
    let mut paper_first = other.clone();
    paper_first.intents.push(single.intents[0].clone());
    for mixed in [shadow_first, paper_first] {
        for modes in [std::collections::BTreeMap::new(), paper_modes.clone()] {
            let tick = plans(&mut world, vec![mixed.clone()]);
            let now = world.tick();
            let mut tick = tick;
            tick.tick_seq = u64::try_from(now.monotonic_ns).unwrap();
            refused(
                world.runtime().commit_tick_with_modes(
                    tick,
                    ExecutionMode::Shadow,
                    &modes,
                    now,
                    CrashPoint::None,
                ),
                "an execution plan's intents name more than one account",
            );
        }
    }
    assert_eq!(footprint(&world), before, "a refusal writes nothing");
    assert!(!world.runtime().snapshot().fenced);

    let mut tick = plans(&mut world, vec![single]);
    tick.tick_seq = number(&world);
    let now = world.tick();
    let receipt = world
        .runtime()
        .commit_tick(tick.clone(), ExecutionMode::Shadow, now, CrashPoint::None)
        .expect("a one-account plan commits");
    assert_eq!(receipt.admitted, vec!["i-1".to_string()]);
    let again = world
        .runtime()
        .commit_tick_with_modes(
            tick,
            ExecutionMode::Shadow,
            &std::collections::BTreeMap::new(),
            now,
            CrashPoint::None,
        )
        .expect("the recorded tick");
    assert!(
        again.replayed,
        "no account named: the digest commit_tick recorded"
    );
    assert_eq!(again.admitted, receipt.admitted);
}

/// Every refusal the runner is supposed to pre-judge is found before the
/// transaction (a pair's broker truth is none of them since FIX-1025 D2): a
/// stale account revision, a plan that
/// forms no order, a reservation the plan's own figures overflow, a mode that
/// could submit, a plan the decision tape does not show and a degraded clock.
/// Each costs nothing, and the same plan is admitted once its cause is gone —
/// paired with an `ORDER_INTENT` link of this tick or of an earlier one.
#[test]
fn refusals_before_the_transaction_write_nothing_and_never_fence() {
    let mut world = World::new();
    world.initialize(&kr());
    let before = footprint(&world);

    let stale_truth = buy_plan(&mut world, "i-1", "lot-1", 10, 10);
    world.reconcile(ACCOUNT_KR, 0, Vec::new());

    let mut stale_revision = stale_truth.clone();
    stale_revision.expected_account_revision += 1;
    refused(
        submit_tick(&mut world, vec![stale_revision]),
        "capital account scope, scale or revision mismatch",
    );

    let mut empty = stale_truth.clone();
    empty.intents.clear();
    refused(
        submit_tick(&mut world, vec![empty]),
        "execution plan does not form a valid order",
    );

    // Ten shares at half of i64::MAX: the notional does not exist.
    let mut overflowing = stale_truth.clone();
    overflowing.reservation_price = price(i64::MAX / 2);
    refused(
        submit_tick(&mut world, vec![overflowing]),
        "the reservation does not form: its notional or fee budget overflows",
    );

    let mut live = plans(&mut world, vec![stale_truth.clone()]);
    live.tick_seq = number(&world);
    let now = world.tick();
    assert!(matches!(
        world
            .runtime()
            .commit_tick(live, ExecutionMode::LimitedLive, now, CrashPoint::None),
        Err(HostError::Contract(
            "execution mode may not submit to a broker"
        ))
    ));

    // The tape must show the plan: no ORDER_INTENT link at all, or one on a
    // run of another account, pairs nothing.
    refused(
        commit(
            &mut world,
            TickCommit {
                plans: vec![stale_truth.clone()],
                ..TickCommit::default()
            },
        ),
        "an execution plan has no ORDER_INTENT link on its account's decision tape",
    );
    let mut foreign = plans(&mut world, vec![stale_truth.clone()]);
    for entry in &mut foreign.links {
        entry.run_id = "run-us".into();
    }
    foreign.runs = vec![RunOpening {
        account_id: ACCOUNT_US.into(),
        ..run("run-us")
    }];
    refused(
        commit(&mut world, foreign),
        "an execution plan has no ORDER_INTENT link on its account's decision tape",
    );

    let tight = stock_host::clock_sync::ClockSyncPolicy {
        max_age_ns: 1,
        ..clock_policy()
    };
    let now = world.now();
    world
        .runtime()
        .note_clock_sync(Err("CLOCK_SYNC_NO_REPLY"), &tight, now);
    refused(
        submit_tick(&mut world, vec![stale_truth.clone()]),
        "clock health degraded: new risk is blocked",
    );
    assert!(view(&mut world).clock_blocks_new_risk);

    assert_eq!(footprint(&world)[..6], before[..6], "no row, no frame");
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM decision_tape_link"),
        0
    );
    assert!(!world.runtime().snapshot().fenced);

    let now = world.now();
    world
        .runtime()
        .note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
    let receipt = submit_tick(&mut world, vec![stale_truth]).unwrap();
    assert_eq!(receipt.admitted, vec!["i-1".to_string()]);

    // A link an earlier tick recorded pairs a plan of a later one.
    let mut seq = world.runtime().runner_state().unwrap().issued_seq;
    let early = decision_links(EXEC_RUN, "i-2", &mut seq);
    commit(
        &mut world,
        TickCommit {
            issued_seq: seq,
            links: early,
            ..TickCommit::default()
        },
    )
    .unwrap();
    let later = buy_plan(&mut world, "i-2", "lot-2", 1, 20);
    let receipt = commit(
        &mut world,
        TickCommit {
            plans: vec![later],
            ..TickCommit::default()
        },
    )
    .unwrap();
    assert_eq!(receipt.admitted, vec!["i-2".to_string()]);
}

/// While draining, a new-risk plan and a discretionary reduce are refused and a
/// protective exit and the cancel of a resting BUY are admitted in one tick.
#[test]
fn a_draining_runtime_admits_protective_exits_and_cancels_only() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut filled = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut filled, 10);
    let mut resting = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    resting_buy(&mut world, "i-rest", "lot-2", &mut resting);
    assert_eq!(world.order_state("i-rest"), "ACK");

    let now = world.tick();
    world.runtime().request(Request::Drain, now).unwrap();
    assert_eq!(
        world.runtime().snapshot().lifecycle_state,
        ServiceState::Draining
    );
    assert!(view(&mut world).draining && view(&mut world).blocks_new_risk());
    let before = footprint(&world);
    let add = buy_plan(&mut world, "i-add", "lot-3", 1, 30);
    refused(
        submit_tick(&mut world, vec![add]),
        "service is draining: only protective exits are admitted",
    );
    let reduce = sell_plan(&mut world, "i-reduce", "lot-1", 5, Purpose::Reduce, 40);
    refused(
        submit_tick(&mut world, vec![reduce]),
        "service is draining: only protective exits are admitted",
    );
    assert_eq!(footprint(&world), before);

    let protect = sell_plan(
        &mut world,
        "i-protect",
        "lot-1",
        10,
        Purpose::ProtectiveExit,
        50,
    );
    let mut tick = plans(&mut world, vec![protect]);
    tick.cancels = cancel("i-rest").cancels;
    let receipt = commit(&mut world, tick).unwrap();
    assert_eq!(receipt.admitted, vec!["i-protect".to_string()]);
    assert_eq!(receipt.cancels, vec!["i-rest".to_string()]);
}

// ── H4 / H8: kill and pause ─────────────────────────────────────────────────

fn auth(at_ns: i64) -> ActorAuth {
    ActorAuth::new(
        ActorId::new("test-os-principal").unwrap(),
        AuthMethod::WindowsSid,
        "test-os-principal",
        at_ns,
    )
    .unwrap()
}

/// Applies one authenticated account control to `ACCOUNT_KR` through the human
/// store, exactly as the surface → runtime path does. `revision` is the control
/// revision the operator's screen showed; a brake release (risk-increasing)
/// carries all five `IMP-60` §4 axes bound to it.
fn control(world: &mut World, id: &str, kind: HumanCommandKind, revision: u64) -> HumanReceipt {
    let now = world.tick();
    let mut store = HumanStore::open(&world.dir.0, now.unix_ns, policy()).unwrap();
    let actor = auth(now.unix_ns);
    let mut evidence = RiskApproval::none().with_actor_auth(actor.clone());
    if kind.risk_class() == RiskClass::Increasing {
        evidence = evidence
            .with_state_refresh(StateRefresh::new(revision, now.unix_ns).unwrap())
            .with_expected_revision(revision)
            .with_confirm(ExplicitConfirm::new(actor.actor().clone(), now.unix_ns).unwrap())
            .with_approval(
                ApprovalEvent::new(
                    ApprovalId::new(format!("approval-{id}")).unwrap(),
                    actor.actor().clone(),
                    now.unix_ns,
                )
                .unwrap(),
            );
    }
    let request = HumanRequest {
        account: AccountId::new(ACCOUNT_KR).unwrap(),
        command: HumanCommand::new(
            CommandId::new(id).unwrap(),
            actor.actor().clone(),
            kind,
            EntityRef::new(EntityKind::System, EntityId::new(ACCOUNT_KR).unwrap()).unwrap(),
            revision,
            now.unix_ns,
            now.unix_ns + 1_000_000_000_000,
            HumanPayload::empty(),
        )
        .unwrap(),
        evidence,
        received_at_ns: now.unix_ns,
        intake_revision: revision,
    };
    assert!(
        store
            .receive(request.clone(), &actor, now.unix_ns)
            .unwrap()
            .is_first()
    );
    let now = world.tick();
    let dispatched = store
        .prepare(request.command.command_id(), now.unix_ns, revision)
        .unwrap()
        .unwrap();
    let receipt = world
        .runtime()
        .apply_human(&dispatched, &auth(now.unix_ns), now)
        .unwrap();
    store.finish(&receipt).unwrap();
    store.release().unwrap();
    receipt
}

fn reducing(kind: RiskReducing) -> HumanCommandKind {
    HumanCommandKind::RiskReducing(kind)
}

fn increasing(kind: RiskIncreasing) -> HumanCommandKind {
    HumanCommandKind::RiskIncreasing(kind)
}

/// `STRATEGY.md` §8: an absent kill is inactive, an unreadable one is active,
/// and a pause blocks new risk on its own. The view shows each; `reserve`
/// refuses a paused account itself (defence in depth: the runner refuses it
/// first), and `account_control` still refuses to read an absent pair.
#[test]
fn kill_and_pause_are_visible_and_a_paused_account_is_refused_by_reserve() {
    // Absent: no control, no kill. account_control keeps failing closed on it.
    let mut world = World::new();
    world.initialize(&kr());
    assert_eq!(view(&mut world).kill, KillView::Absent);
    let now = world.tick();
    assert!(
        world
            .runtime()
            .account_control(&AccountId::new(ACCOUNT_KR).unwrap(), now)
            .is_err()
    );

    // Paused by a human. The account's first control starts from its open
    // state (부재=inactive), so the pause is the only brake: the kill is off.
    assert!(
        control(
            &mut world,
            "cmd-pause",
            reducing(RiskReducing::PauseNewRisk),
            0
        )
        .result
        .is_ok()
    );
    let only_paused = view(&mut world);
    assert_eq!(
        (only_paused.kill, only_paused.paused),
        (KillView::Clear, true)
    );
    assert!(only_paused.blocks_new_risk());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let add = buy_plan(&mut world, "i-paused", "lot-1", 1, 10);
    let before = footprint(&world);
    refused(
        submit_tick(&mut world, vec![add.clone()]),
        "new risk is paused for this account",
    );
    assert_eq!(footprint(&world), before);
    assert!(!world.runtime().snapshot().fenced);
    // The single-plan seam judges it before its write as well: a contract
    // refusal, nothing written, the writer not fenced.
    assert!(matches!(
        world.submit(add),
        Err(HostError::Contract("new risk is paused for this account"))
    ));
    assert_eq!(footprint(&world), before);
    assert!(!world.runtime().snapshot().fenced);

    // Unreadable: a kill row without its control row is ACTIVE.
    let mut world = World::new();
    world.initialize(&kr());
    world.engage_kill();
    let unreadable = view(&mut world);
    assert_eq!(
        (unreadable.kill, unreadable.paused),
        (KillView::Unreadable, true)
    );
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let add = buy_plan(&mut world, "i-killed", "lot-1", 1, 10);
    refused(
        submit_tick(&mut world, vec![add.clone()]),
        "new risk requires a disengaged kill",
    );
    assert!(matches!(
        world.submit(add),
        Err(HostError::Contract("new risk requires a disengaged kill"))
    ));
    assert!(!world.runtime().snapshot().fenced);
}

/// `STRATEGY.md` §8 해제 수동, through the order gate: a released kill leaves
/// its pause and still refuses new risk; a resume under a kill, or a release
/// naming a revision that has moved, changes nothing; only the release and the
/// resume, each naming the current revision, open the account to a BUY again.
#[test]
fn a_kill_comes_off_only_by_release_and_resume_at_the_current_revision() {
    let mut world = World::new();
    world.initialize(&kr());
    assert!(
        control(
            &mut world,
            "cmd-kill",
            reducing(RiskReducing::KillActivate),
            0
        )
        .result
        .is_ok()
    );
    assert_eq!(
        (view(&mut world).kill, view(&mut world).paused),
        (KillView::Engaged, true)
    );

    let early = control(
        &mut world,
        "cmd-resume-early",
        increasing(RiskIncreasing::ResumeNewRisk),
        1,
    );
    assert!(early.result.is_err());
    let stale = control(
        &mut world,
        "cmd-release-stale",
        increasing(RiskIncreasing::KillRelease),
        0,
    );
    assert!(stale.result.is_err(), "revision 0 is not the current 1");
    assert_eq!(view(&mut world).kill, KillView::Engaged);

    assert!(
        control(
            &mut world,
            "cmd-release",
            increasing(RiskIncreasing::KillRelease),
            1
        )
        .result
        .is_ok()
    );
    assert_eq!(
        (view(&mut world).kill, view(&mut world).paused),
        (KillView::Clear, true)
    );
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let add = buy_plan(&mut world, "i-released", "lot-1", 1, 10);
    refused(
        submit_tick(&mut world, vec![add]),
        "new risk is paused for this account",
    );

    assert!(
        control(
            &mut world,
            "cmd-resume",
            increasing(RiskIncreasing::ResumeNewRisk),
            2
        )
        .result
        .is_ok()
    );
    let open = view(&mut world);
    assert_eq!((open.kill, open.paused), (KillView::Clear, false));
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let add = buy_plan(&mut world, "i-resumed", "lot-1", 1, 20);
    let receipt = submit_tick(&mut world, vec![add]).unwrap();
    assert_eq!(receipt.admitted, vec!["i-resumed".to_string()]);
}

/// AGENTS §2 / `STRATEGY.md` §8: neither brake blocks a protective exit. The
/// order gate (`execution/runtime.rs` admission) judges kill and pause for a
/// BUY only; a SELL of an owned lot is admitted under either.
#[test]
fn a_kill_or_a_pause_never_refuses_a_protective_exit() {
    for (brake, kind, kill) in [
        ("cmd-kill", RiskReducing::KillActivate, KillView::Engaged),
        ("cmd-pause", RiskReducing::PauseNewRisk, KillView::Clear),
    ] {
        let mut world = World::new();
        world.initialize(&kr());
        let mut filled = ScriptAdapter::filling("F-1");
        world.buy("W01", "i-open", "lot-1", 10, &mut filled, 10);
        assert!(control(&mut world, brake, reducing(kind), 0).result.is_ok());
        let brakes = view(&mut world);
        assert_eq!((brakes.kill, brakes.paused), (kill, true), "{brake}");

        let held = world.local_qty();
        let orders = world.mirror();
        world.reconcile(ACCOUNT_KR, held, orders);
        let add = buy_plan(&mut world, "i-add", "lot-2", 1, 30);
        assert!(submit_tick(&mut world, vec![add]).is_err(), "{brake}");

        let protect = sell_plan(
            &mut world,
            "i-protect",
            "lot-1",
            10,
            Purpose::ProtectiveExit,
            40,
        );
        let receipt = submit_tick(&mut world, vec![protect]).unwrap();
        assert_eq!(receipt.admitted, vec!["i-protect".to_string()], "{brake}");
    }
}

/// 판독불가=ACTIVE: control rows that contradict the receipt that wrote them,
/// or that are gone although a receipt says a control was written, read as
/// an unreadable kill — never as an account at its open state.
#[test]
fn contradicted_or_lost_control_rows_read_as_an_active_kill() {
    for tamper in [
        "UPDATE kill_switch SET engaged=1",
        "DELETE FROM kill_switch; DELETE FROM human_account_control;",
    ] {
        let mut world = World::new();
        world.initialize(&kr());
        assert!(
            control(
                &mut world,
                "cmd-pause",
                reducing(RiskReducing::PauseNewRisk),
                0
            )
            .result
            .is_ok()
        );
        assert_eq!(view(&mut world).kill, KillView::Clear);
        world.db(K::Runtime).execute_batch(tamper).unwrap();
        assert_eq!(view(&mut world).kill, KillView::Unreadable, "{tamper}");
        world.reconcile(ACCOUNT_KR, 0, Vec::new());
        let add = buy_plan(&mut world, "i-tampered", "lot-1", 1, 10);
        refused(
            submit_tick(&mut world, vec![add]),
            "new risk requires a disengaged kill",
        );
    }
}

// ── H3: runtime → execd cancel ──────────────────────────────────────────────

/// `IMP-40` §13/§17: a resting BUY is cancelled by request, and only the
/// broker's acknowledgement releases its capital. The request itself moves the
/// order to `PENDING_CANCEL` on both sides and releases nothing.
#[test]
fn a_resting_buy_is_released_only_by_the_brokers_cancel_ack() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    resting_buy(&mut world, "i-rest", "lot-1", &mut adapter);
    assert_eq!(world.order_state("i-rest"), "ACK");
    let held = world.account(ACCOUNT_KR).reserved;
    assert_eq!(held, 10 * PRICE + FEE);

    let receipt = commit(&mut world, cancel("i-rest")).unwrap();
    assert_eq!(receipt.cancels, vec!["i-rest".to_string()]);
    // One attempt in flight at a time, even before the first is answered.
    refused(
        commit(&mut world, cancel("i-rest")),
        "a cancel of this order is still in flight",
    );

    world.pump();
    assert_eq!(world.order_state("i-rest"), "PENDING_CANCEL");
    assert_eq!(runtime_state(&world, "i-rest"), "PENDING_CANCEL");
    assert_eq!(
        world.account(ACCOUNT_KR).reserved,
        held,
        "a cancel request is not a broker confirmation"
    );
    let working = world.runtime().working_orders(&kr()).unwrap();
    assert!(working[0].cancel_requested);
    assert_eq!(working[0].state, OrderState::PendingCancel);
    assert_eq!(
        cancel_receipt(&world, "i-rest", 1),
        ("CANCEL_REQUESTED".into(), false)
    );
    assert_eq!(queue(&mut world), vec!["i-rest".to_string()]);

    world.drive("i-rest", &mut adapter).unwrap();
    world.pump();
    assert_eq!(adapter.cancel_calls, 1);
    assert_eq!(world.order_state("i-rest"), "CANCELLED");
    let account = world.account(ACCOUNT_KR);
    assert_eq!(account.reserved, 0);
    assert_eq!(account.cash, OPENING);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE reservation_id='i-rest' AND state='RELEASED'"
        ),
        1
    );
    assert_eq!(
        cancel_receipt(&world, "i-rest", 1),
        ("CANCEL_ACKNOWLEDGED".into(), true)
    );
    assert!(queue(&mut world).is_empty());
    assert!(world.runtime().working_orders(&kr()).unwrap().is_empty());
    refused(
        commit(&mut world, cancel("i-rest")),
        "only an order working at the venue can be cancelled",
    );
    refused(
        commit(&mut world, cancel("i-unknown")),
        "a cancel names an intent this runtime never registered",
    );
}

/// A cancel that meets a filled order releases nothing. Three shapes: the
/// runtime already knows the order is filled (refused before it is sent); execd
/// has the fill the runtime has not heard of yet (the request is settled moot on
/// arrival); and the venue states the fill in answer to the cancel.
#[test]
fn a_cancel_that_meets_a_filled_order_is_refused_and_releases_nothing() {
    // (a) The runtime's own view is terminal.
    let mut world = World::new();
    world.initialize(&kr());
    let mut filled = ScriptAdapter::filling("F-1");
    let id = world.buy("W01", "i-filled", "lot-1", 10, &mut filled, 10);
    let before = footprint(&world);
    refused(
        commit(&mut world, cancel(&id)),
        "only an order working at the venue can be cancelled",
    );
    assert_eq!(footprint(&world), before);

    // (b) The fill is at execd and still on its way to the runtime.
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    resting_buy(&mut world, "i-race", "lot-1", &mut adapter);
    let now = world.tick();
    world
        .execd()
        .intake_execution(
            "late-fill",
            "i-race",
            OrderEvent::Fill {
                fill_id: FillId::new("F-late").unwrap(),
                qty: qty(10),
                price: price(PRICE),
                fee: money(FEE),
            },
            now,
            CrashPoint::None,
        )
        .unwrap();
    assert_eq!(world.order_state("i-race"), "FILLED");
    assert_eq!(runtime_state(&world, "i-race"), "ACK");
    commit(&mut world, cancel("i-race")).unwrap();
    world.pump();
    assert_eq!(
        cancel_receipt(&world, "i-race", 1),
        ("CANCEL_MOOT".into(), true)
    );
    assert_eq!(runtime_state(&world, "i-race"), "FILLED");
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_events WHERE event_json LIKE '%CancelRequested%'"
        ),
        0,
        "a sealed order never takes the request"
    );
    let account = world.account(ACCOUNT_KR);
    assert_eq!((account.deployed, account.reserved), (10 * PRICE, 0));
    assert!(account.conserved(), "{account:?}");
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE state='RELEASED'"
        ),
        0,
        "the fill consumed the reservation; nothing was released"
    );
    assert!(queue(&mut world).is_empty());

    // (c) The venue answers the cancel with the fill that beat it.
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    adapter.cancels = vec![Ok(vec![OrderEvent::Fill {
        fill_id: FillId::new("F-venue").unwrap(),
        qty: qty(0),
        price: price(PRICE),
        fee: money(FEE),
    }])];
    resting_buy(&mut world, "i-venue", "lot-1", &mut adapter);
    commit(&mut world, cancel("i-venue")).unwrap();
    world.pump();
    world.drive("i-venue", &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state("i-venue"), "FILLED");
    assert_eq!(
        cancel_receipt(&world, "i-venue", 1),
        ("CANCEL_MOOT".into(), true)
    );
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_events WHERE event_json LIKE '%CancelAck%'"
        ),
        0
    );
    let account = world.account(ACCOUNT_KR);
    assert_eq!((account.deployed, account.reserved), (10 * PRICE, 0));
    assert!(account.conserved(), "{account:?}");
}

/// `IMP-40` §13: 100 ordered, 40 filled, the remainder cancelled — the fill
/// keeps its lot and only the remainder's reservation is released. The runner
/// reads the whole sequence back through `execution_events_after`, each event
/// with the order as it stood after it and a fill with the lots it moved.
#[test]
fn a_cancel_after_a_partial_fill_keeps_the_fill_and_releases_only_the_rest() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
    ])]);
    resting_buy(&mut world, "i-part", "lot-1", &mut adapter);
    assert_eq!(world.order_state("i-part"), "PARTIAL");
    let partial = world.account(ACCOUNT_KR);
    assert_eq!(partial.reserved, 6 * PRICE + FEE);

    commit(&mut world, cancel("i-part")).unwrap();
    world.pump();
    assert_eq!(runtime_state(&world, "i-part"), "PENDING_CANCEL");
    assert_eq!(world.account(ACCOUNT_KR).reserved, partial.reserved);

    world.drive("i-part", &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state("i-part"), "CANCELLED");
    let settled = world.account(ACCOUNT_KR);
    assert_eq!(settled.reserved, 0);
    assert_eq!(settled.deployed, 4 * PRICE);
    assert_eq!(settled.open_fee_basis, 20);
    assert_eq!(settled.cash, OPENING - 4 * PRICE - 20);
    assert!(settled.conserved(), "{settled:?}");
    let lots = world.runtime().open_lots(&kr()).unwrap();
    assert_eq!(lots.len(), 1);
    assert_eq!((lots[0].lot_id.as_str(), lots[0].qty), ("lot-1", qty(4)));

    let events = world.runtime().execution_events_after(0, 1024).unwrap();
    assert!(
        events.windows(2).all(|w| w[0].causal_seq < w[1].causal_seq),
        "commit order"
    );
    let mine: Vec<_> = events.iter().filter(|e| e.intent_id == "i-part").collect();
    let fill = mine
        .iter()
        .find(|e| matches!(e.event, OrderEvent::Fill { .. }))
        .expect("the fill is read back");
    assert_eq!(fill.state, OrderState::Partial);
    assert_eq!((fill.cumulative_filled, fill.remaining), (qty(4), qty(6)));
    assert_eq!(fill.allocations.len(), 1);
    assert_eq!(fill.allocations[0].lot_id.as_str(), "lot-1");
    assert_eq!(
        (
            fill.allocations[0].side,
            fill.allocations[0].qty,
            fill.allocations[0].fee
        ),
        (Side::Buy, qty(4), money(20))
    );
    let requested = mine
        .iter()
        .find(|e| e.event == OrderEvent::CancelRequested)
        .expect("the request is an execution event");
    assert_eq!(requested.state, OrderState::PendingCancel);
    assert!(requested.allocations.is_empty());
    let acknowledged = mine
        .iter()
        .find(|e| matches!(e.event, OrderEvent::CancelAck { .. }))
        .expect("the acknowledgement is an execution event");
    assert_eq!(acknowledged.state, OrderState::Cancelled);
    assert_eq!(
        (acknowledged.remaining, acknowledged.cancelled),
        (qty(0), qty(6))
    );
    assert_eq!(acknowledged.lots.len(), 1);
}

/// A cancel whose answer never arrives is `UNKNOWN_RECOVERY`: the capital stays
/// locked and the request stays open. Reconciliation finds the order still
/// working, the request is applied again, and the acknowledgement that follows
/// releases the capital.
#[test]
fn an_unanswered_cancel_holds_capital_until_reconciliation_and_retry() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    adapter.cancels = vec![
        Err("cancel response lost".into()),
        Ok(vec![OrderEvent::CancelAck {
            cancelled_qty: qty(10),
        }]),
    ];
    resting_buy(&mut world, "i-lost", "lot-1", &mut adapter);
    let held = world.account(ACCOUNT_KR).reserved;
    commit(&mut world, cancel("i-lost")).unwrap();
    world.pump();
    world.drive("i-lost", &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state("i-lost"), "UNKNOWN_RECOVERY");
    assert_eq!(world.account(ACCOUNT_KR).reserved, held);
    assert_eq!(
        cancel_receipt(&world, "i-lost", 1),
        ("CANCEL_REQUESTED".into(), false)
    );
    assert!(queue(&mut world).is_empty(), "broker truth first");

    let observed = ObservedOrder {
        intent_id: "i-lost".into(),
        broker_order_id: world.broker_order_id("i-lost"),
        state: OrderState::Ack,
        cumulative_filled: qty(0),
        cancelled: qty(0),
        avg_fill_price: None,
        fills: Vec::new(),
    };
    world.reconcile(ACCOUNT_KR, 0, vec![observed]);
    assert_eq!(world.order_state("i-lost"), "ACK");
    assert_eq!(world.account(ACCOUNT_KR).reserved, held);
    assert_eq!(queue(&mut world), vec!["i-lost".to_string()]);

    world.drive("i-lost", &mut adapter).unwrap();
    world.pump();
    assert_eq!(adapter.cancel_calls, 2);
    assert_eq!(world.order_state("i-lost"), "CANCELLED");
    assert_eq!(
        cancel_receipt(&world, "i-lost", 1),
        ("CANCEL_ACKNOWLEDGED".into(), true)
    );
    let account = world.account(ACCOUNT_KR);
    assert_eq!(account.reserved, 0);
    assert!(account.conserved(), "{account:?}");
}

/// How one refused-then-acknowledged cancel ended, to compare the run that
/// never stopped with the one whose execd died right after committing the
/// venue's refusal.
#[derive(Debug, PartialEq, Eq)]
struct CancelEnd {
    state: String,
    runtime_state: String,
    receipts: Vec<(String, bool)>,
    reserved: i64,
    cancel_calls: usize,
    cancel_requests: i64,
}

/// A resting order of `side` whose venue refuses the first cancel and
/// acknowledges the second; `crash` kills execd right after the refusal is
/// committed (`CrashPoint::AfterEvent`) and restarts it.
fn refused_then_acknowledged(side: Side, crash: bool) -> CancelEnd {
    // A lease that outlives the one-second step before the second attempt.
    let lease = stock_domain::sqlite::LeasePolicy::new(10_000_000_000, 2_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    let intent = if side == Side::Buy {
        resting_buy(&mut world, "i-rest", "lot-1", &mut adapter);
        "i-rest"
    } else {
        // A take-profit SELL resting on a lot the account holds.
        let mut entry = ScriptAdapter::filling("F-IN");
        world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
        let held = world.local_qty();
        let orders = world.mirror();
        world.reconcile(ACCOUNT_KR, held, orders);
        let take_profit = sell_plan(&mut world, "i-tp", "lot-1", 10, Purpose::Reduce, 20);
        submit_tick(&mut world, vec![take_profit]).unwrap();
        world.pump();
        world.drive("i-tp", &mut adapter).unwrap();
        world.pump();
        "i-tp"
    };
    assert_eq!(world.order_state(intent), "ACK");
    let held = world.account(ACCOUNT_KR).reserved;
    adapter.cancels = vec![
        Ok(vec![OrderEvent::CancelRejected]),
        Ok(vec![OrderEvent::CancelAck {
            cancelled_qty: qty(10),
        }]),
    ];

    // Attempt 1: the venue refuses, and the refusal closes the attempt in the
    // same transaction that records it.
    commit(&mut world, cancel(intent)).unwrap();
    world.pump();
    assert_eq!(world.order_state(intent), "PENDING_CANCEL");
    if crash {
        assert!(
            world
                .drive_with(intent, &mut adapter, CrashPoint::AfterEvent)
                .is_err()
        );
        world.restart_execd();
    } else {
        world.drive(intent, &mut adapter).unwrap();
    }
    world.pump();
    assert_eq!(world.order_state(intent), "ACK", "the order works again");
    assert_eq!(runtime_state(&world, intent), "ACK");
    assert_eq!(
        cancel_receipt(&world, intent, 1),
        ("CANCEL_REFUSED".into(), true)
    );
    assert!(
        queue(&mut world).is_empty(),
        "nothing asks the venue again on its own"
    );
    assert_eq!(
        world.account(ACCOUNT_KR).reserved,
        held,
        "a refused cancel releases nothing"
    );
    assert!(
        !world.runtime().working_orders(&kr()).unwrap()[0].cancel_requested,
        "the refusal closed the attempt"
    );

    // Attempt 2: admitted because the venue refused the first; acknowledged.
    // Sent no sooner than a second after the refused one (FIX-1025 A7).
    world.step += 1_000_000_000;
    let receipt = commit(&mut world, cancel(intent)).unwrap();
    assert_eq!(receipt.cancels, vec![intent.to_string()]);
    refused(
        commit(&mut world, cancel(intent)),
        "a cancel of this order is still in flight",
    );
    world.pump();
    world.drive(intent, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state(intent), "CANCELLED");
    assert_eq!(
        cancel_receipt(&world, intent, 2),
        ("CANCEL_ACKNOWLEDGED".into(), true)
    );

    if side == Side::Sell {
        // The lot is free: the protective exit that replaces the take-profit is
        // admitted.
        let held = world.local_qty();
        let orders = world.mirror();
        world.reconcile(ACCOUNT_KR, held, orders);
        let protect = sell_plan(
            &mut world,
            "i-protect",
            "lot-1",
            10,
            Purpose::ProtectiveExit,
            30,
        );
        let receipt = submit_tick(&mut world, vec![protect]).unwrap();
        assert_eq!(receipt.admitted, vec!["i-protect".to_string()]);
    }
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert!(!world.runtime().snapshot().fenced && !world.execd().snapshot().fenced);
    CancelEnd {
        state: world.order_state(intent),
        runtime_state: runtime_state(&world, intent),
        receipts: vec![
            cancel_receipt(&world, intent, 1),
            cancel_receipt(&world, intent, 2),
        ],
        reserved: account.reserved,
        cancel_calls: adapter.cancel_calls,
        cancel_requests: world.count(
            K::Execd,
            &format!(
                "SELECT count(*) FROM execution_events WHERE intent_id='{intent}' \
                 AND event_json LIKE '%CancelRequested%'"
            ),
        ),
    }
}

/// `IMP-40` §17 with a venue that refuses: a resting order's first cancel comes
/// back `CancelRejected` — the order works again and the attempt is closed as
/// refused — and a second attempt, which the runtime admits only after it has
/// seen the refusal, is acknowledged. For a resting BUY the acknowledgement
/// releases its capital; for a resting take-profit SELL it frees the lot for
/// the protective exit that replaces it. An execd that dies right after
/// committing the refusal ends exactly where the uninterrupted one does.
#[test]
fn a_refused_cancel_is_asked_again_and_a_crash_changes_nothing() {
    for side in [Side::Buy, Side::Sell] {
        let straight = refused_then_acknowledged(side, false);
        let crashed = refused_then_acknowledged(side, true);
        assert_eq!(straight, crashed, "{side:?}");
        assert_eq!(straight.cancel_calls, 2, "{side:?}");
        assert_eq!(straight.cancel_requests, 2, "{side:?}");
    }
}

/// A venue that has not answered a cancel is asked again no sooner than the
/// re-drive interval after it was last asked: until then the order is not in
/// the execd loop's queue, and a drive does not reach the venue.
#[test]
fn an_unanswered_cancel_is_asked_again_only_after_the_redrive_interval() {
    // A lease that outlives the one-second step below.
    let lease = stock_domain::sqlite::LeasePolicy::new(10_000_000_000, 2_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    // The venue takes the request and says nothing yet.
    adapter.cancels = vec![Ok(Vec::new())];
    resting_buy(&mut world, "i-slow", "lot-1", &mut adapter);
    commit(&mut world, cancel("i-slow")).unwrap();
    world.pump();
    assert_eq!(
        queue(&mut world),
        vec!["i-slow".to_string()],
        "asked at once"
    );
    world.drive("i-slow", &mut adapter).unwrap();
    assert_eq!(adapter.cancel_calls, 1);
    assert_eq!(world.order_state("i-slow"), "PENDING_CANCEL");
    assert!(
        queue(&mut world).is_empty(),
        "not again inside the interval"
    );
    world.drive("i-slow", &mut adapter).unwrap();
    assert_eq!(
        adapter.cancel_calls, 1,
        "a drive inside the interval does not reach the venue"
    );

    world.step += 1_000_000_000;
    assert_eq!(queue(&mut world), vec!["i-slow".to_string()]);
    world.drive("i-slow", &mut adapter).unwrap();
    assert_eq!(adapter.cancel_calls, 2);
    assert!(queue(&mut world).is_empty());
}

// ── H1: the execution event page and protective handoffs ────────────────────

/// The page is bounded (`1..=1024`) and a walk of pages of one event each is
/// the whole page, in the same order.
#[test]
fn execution_events_page_in_commit_order_within_bounds() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-page", "lot-1", 10, &mut adapter, 10);
    for limit in [0, 1_025] {
        assert!(matches!(
            world.runtime().execution_events_after(0, limit),
            Err(HostError::Contract(_))
        ));
    }
    let all = world.runtime().execution_events_after(0, 1_024).unwrap();
    assert!(all.len() >= 4, "{all:?}");
    let mut walked = Vec::new();
    let mut cursor = 0;
    loop {
        let page = world.runtime().execution_events_after(cursor, 1).unwrap();
        let Some(event) = page.into_iter().next() else {
            break;
        };
        cursor = event.causal_seq;
        walked.push(event);
    }
    assert_eq!(walked, all);
    assert!(
        world
            .runtime()
            .execution_events_after(cursor, 1_024)
            .unwrap()
            .is_empty()
    );
    let last = all.last().unwrap();
    assert_eq!(last.state, OrderState::Filled);
}

/// A protective handoff is listed until the fill that carries it out discharges
/// it.
#[test]
fn unresolved_protect_handoffs_are_listed_until_discharged() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    assert!(
        world
            .runtime()
            .unresolved_protect_handoffs()
            .unwrap()
            .is_empty()
    );
    let lot = &world.runtime().open_lots(&kr()).unwrap()[0];
    let handoff = HumanHandoff::Protect {
        command_id: CommandId::new("cmd-protect").unwrap(),
        account: AccountId::new(ACCOUNT_KR).unwrap(),
        position: PositionControl {
            position_id: lot.position_id.clone(),
            account: AccountId::new(ACCOUNT_KR).unwrap(),
            instrument_id: instrument().as_str().to_string(),
            quantity: lot.qty,
            revision: lot.position_revision,
            management_owner: "W01".into(),
            entry_decision_id: "dec-W01".into(),
        },
        quantity: qty(4),
        expires_at_ns: i64::MAX,
        order: None,
    };
    {
        let db = world.db(K::Runtime);
        db.execute(
            "INSERT INTO human_runtime_receipts VALUES ('cmd-protect',?1,'{}','{}')",
            [ACCOUNT_KR],
        )
        .unwrap();
        db.execute(
            "INSERT INTO human_execution_handoffs(command_id,account_id,handoff_json) \
             VALUES ('cmd-protect',?1,?2)",
            rusqlite::params![ACCOUNT_KR, serde_json::to_string(&handoff).unwrap()],
        )
        .unwrap();
    }
    let listed = world.runtime().unresolved_protect_handoffs().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].command_id, "cmd-protect");
    assert_eq!(listed[0].quantity, qty(4));
    assert_eq!(listed[0].position.position_id, lot.position_id);

    let mut trim = ScriptAdapter::filling_at("F-TRIM", PRICE, 24);
    world.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut trim, 20);
    assert!(
        world
            .runtime()
            .unresolved_protect_handoffs()
            .unwrap()
            .is_empty()
    );
}

// ── H5: the runner's recovery statement ─────────────────────────────────────

fn state_recovered_missing(world: &mut World) -> bool {
    let now = world.tick();
    world
        .runtime()
        .tick(now, Vec::new(), false)
        .unwrap()
        .missing
        .iter()
        .any(|m| m.condition == ReadyCondition::StateRecovered)
}

/// With positions on the book, only the runner's statement makes the state
/// recovered; the statement is the runtime's alone, and it is a fact of one
/// process's life — a restarted runtime has recovered nothing yet.
#[test]
fn the_runner_states_recovery_and_a_restart_forgets_it() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut adapter, 10);
    assert!(state_recovered_missing(&mut world), "a non-empty domain");

    let now = world.tick();
    assert!(matches!(
        world.execd().note_state_recovered(now),
        Err(HostError::Contract(
            "only the runtime recovers runner state"
        ))
    ));
    let now = world.tick();
    world.runtime().note_state_recovered(now).unwrap();
    assert!(!state_recovered_missing(&mut world));
    let statement = world
        .runtime()
        .snapshot()
        .readiness
        .into_iter()
        .find(|s| s.condition() == ReadyCondition::StateRecovered)
        .expect("stated");
    assert_eq!(
        statement.evidence().as_str(),
        "runner state rebuilt from runtime.sqlite"
    );

    world.restart_runtime();
    assert!(state_recovered_missing(&mut world));
}

// ── H6: research evidence through the runtime writer ────────────────────────

const LAKE_PIN_EVIDENCE: &str =
    include_str!("../../stock-runtime/tests/fixtures/lake_pin_evidence.json");

fn trial() -> TrialSpec {
    let fixture: Value = serde_json::from_str(LAKE_PIN_EVIDENCE).unwrap();
    serde_json::from_value(fixture["trials"][0].clone()).unwrap()
}

fn capsule(spec: &TrialSpec) -> ReproCapsule {
    capsule_on_tape(spec, 'd')
}

/// The capsule of `spec` whose decision tape hash is `tape` repeated.
fn capsule_on_tape(spec: &TrialSpec, tape: char) -> ReproCapsule {
    let fixture: Value = serde_json::from_str(LAKE_PIN_EVIDENCE).unwrap();
    let trial = fixture["trials"][0].clone();
    serde_json::from_value(json!({
        "release_bundle_id": "release-1",
        "trial_spec_hash": TrialSpecHash::derive(spec).as_str(),
        "package_set_hash": "b".repeat(64),
        "config_hash": "c".repeat(64),
        "dataset_generation_ids": trial["data_generations"],
        "dataset_restores": [],
        "input_snapshot": "FIXED",
        "universe_snapshot_id": trial["universe_snapshot"],
        "calendar_revision": trial["calendar_revision"],
        "corporate_action_revision": trial["corporate_action_revision"],
        "fill_model_version": "fill-1",
        "cost_model_version": trial["cost_model_version"],
        "seed": 42,
        "rng_algorithm_version": "chacha20.v1",
        "stream_partition_version": "stream.v1",
        "replay_mode": "SHADOW_REPLAY",
        "decision_tape_hash": tape.to_string().repeat(64),
        "terminal_accounting_hash": "e".repeat(64),
    }))
    .unwrap()
}

/// A trial and its capsule register on the runtime's own writer, idempotently —
/// a retry later repeats the registration instant and is a no-op; execd has no
/// research tables and is refused by name. What the stored rows refuse — the
/// same hash under another instant, a capsule whose trial was never
/// registered — is a contract refusal that writes nothing and leaves the
/// writer unfenced.
#[test]
fn research_evidence_registers_through_the_runtime_writer() {
    let mut world = World::new();
    let spec = trial();
    let now = world.tick();
    let recorded_at = now.unix_ns;
    assert!(matches!(
        world.execd().record_trial(&spec, recorded_at, now),
        Err(HostError::Contract(
            "research evidence is owned by the runtime writer"
        ))
    ));
    assert_eq!(
        world
            .runtime()
            .record_trial(&spec, recorded_at, now)
            .unwrap(),
        Recorded::Inserted
    );
    let now = world.tick();
    assert_eq!(
        world
            .runtime()
            .record_trial(&spec, recorded_at, now)
            .unwrap(),
        Recorded::AlreadyRecorded,
        "a retry at a later instant repeats the first registration's instant"
    );
    assert_eq!(
        world
            .runtime()
            .record_capsule(&capsule(&spec), recorded_at, now)
            .unwrap(),
        Recorded::Inserted
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM trial_registry"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM repro_capsules"),
        1
    );
    let now = world.tick();
    assert!(
        matches!(
            world.runtime().record_trial(&spec, now.unix_ns, now),
            Err(HostError::Contract(
                "this hash already records a different specification"
            ))
        ),
        "the same hash under another instant is another specification"
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM trial_registry"),
        1
    );
    assert!(!world.runtime().snapshot().fenced);

    let mut orphan = World::new();
    let now = orphan.tick();
    assert!(matches!(
        orphan
            .runtime()
            .record_capsule(&capsule(&spec), now.unix_ns, now),
        Err(HostError::Contract(
            "a capsule needs its trial registered first"
        ))
    ));
    assert_eq!(
        orphan.count(K::Runtime, "SELECT count(*) FROM repro_capsules"),
        0
    );
    assert!(!orphan.runtime().snapshot().fenced);
}

/// S2-3: the research writer is the trading writer, and a registration it
/// refuses must not stop trading. After a conflicting trial and a conflicting
/// capsule the same runtime still commits a tick with a protective exit.
#[test]
fn a_refused_research_registration_leaves_the_trading_writer_working() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);

    let spec = trial();
    let now = world.tick();
    let recorded_at = now.unix_ns;
    world
        .runtime()
        .record_trial(&spec, recorded_at, now)
        .unwrap();
    world
        .runtime()
        .record_capsule(&capsule(&spec), recorded_at, now)
        .unwrap();
    let now = world.tick();
    assert!(matches!(
        world.runtime().record_trial(&spec, now.unix_ns, now),
        Err(HostError::Contract(
            "this hash already records a different specification"
        ))
    ));
    assert!(matches!(
        world
            .runtime()
            .record_capsule(&capsule_on_tape(&spec, 'f'), recorded_at, now),
        Err(HostError::Contract(
            "this trial and replay mode already record a different capsule"
        ))
    ));
    assert!(!world.runtime().snapshot().fenced);

    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let protect = sell_plan(
        &mut world,
        "i-protect",
        "lot-1",
        10,
        Purpose::ProtectiveExit,
        20,
    );
    let receipt = submit_tick(&mut world, vec![protect]).unwrap();
    assert_eq!(receipt.admitted, vec!["i-protect".to_string()]);
}

// ── H2: the generation-9 rows of a tick ─────────────────────────────────────

/// A Pit4 whose four clocks are one instant.
fn pit(at_ns: i64) -> Pit4 {
    Pit4::new(at_ns, at_ns, at_ns, at_ns).unwrap()
}

fn identity() -> RawIdentity {
    RawIdentity {
        strategy_id: "W01".into(),
        version: "1.0.0".into(),
    }
}

fn signal(at_ns: i64) -> DiscoverySignal {
    DiscoverySignal::new(instrument(), "base-1", Horizon::Days, pit(at_ns)).unwrap()
}

/// A registry that discovered one candidate at `at_ns`, and its id.
fn discovered(at_ns: i64) -> (CandidateRegistry, CandidateId) {
    let mut registry = CandidateRegistry::new();
    let id = registry
        .discover(&signal(at_ns), &identity(), DiscoveryAxis::Structural)
        .unwrap()
        .candidate_id;
    (registry, id)
}

fn record_of(registry: &CandidateRegistry, id: &CandidateId) -> CandidateRecordWire {
    registry
        .records()
        .into_iter()
        .find(|record| &record.id == id)
        .unwrap()
}

fn candidate(record: CandidateRecordWire, expected: Option<u64>) -> CandidateCommit {
    CandidateCommit {
        record,
        expected_row_version: expected,
    }
}

/// A POLICY refusal of `id` at `at_ns` for `reason`.
fn no_trade(id: &CandidateId, at_ns: i64, reason: NoTradeReason) -> NoTradeRecord {
    NoTradeRecord::new(NoTradeRecordDraft {
        candidate_id: id.clone(),
        instrument_id: instrument(),
        decided_at: pit(at_ns),
        counterfactual: Counterfactual::Policy,
        reasons: vec![reason],
        evidence_refs: vec![format!("read_set:{at_ns}")],
        data_quality: Quality::Healthy,
        strategy_package: PackagePin::new("W01", "b".repeat(64), "1.0.0").unwrap(),
        missing_condition: Some("can_trigger".into()),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    })
    .unwrap()
}

/// A 100-share lot at 10 000 with its stop at 9 500, pinned to `strategy`.
fn position_state(strategy: &str) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(strategy),
        instrument_id: instrument(),
        qty: qty(100),
        avg_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: money(60_000),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(100), price(10_000))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn position(state: PositionState, applied_cursor: u64, expected: Option<u64>) -> PositionCommit {
    PositionCommit {
        position_id: format!("{ACCOUNT_KR}:lot-1"),
        account_id: ACCOUNT_KR.into(),
        lot_id: LotId::new("lot-1").unwrap(),
        state,
        sidecar: json!({ "stage": 0, "sessions_seen": applied_cursor }),
        applied_cursor,
        expected_row_version: expected,
    }
}

fn family(family: Family, at_ns: i64) -> FamilyFact {
    FamilyFact {
        instrument: instrument(),
        family,
        at: pit(at_ns),
    }
}

fn allocation(allocation_id: &str, digest: char, at_ns: i64) -> AllocationCommit {
    AllocationCommit {
        allocation_id: allocation_id.into(),
        decided_at_ns: at_ns,
        record: AllocationRecord {
            account_id: ArbitrationAccount::new(ACCOUNT_KR).unwrap(),
            snapshot_revision: 1,
            grants: Vec::new(),
            allocation_hash: "a".repeat(64),
            input_digest: digest.to_string().repeat(64),
        },
    }
}

fn run(run_id: &str) -> RunOpening {
    RunOpening {
        run_id: run_id.into(),
        account_id: ACCOUNT_KR.into(),
        replay_mode: ReplayMode::Shadow,
        release_identity: "a".repeat(64),
    }
}

/// A link of `run_id` naming `item` as a `kind`, at engine sequence `seq`. A
/// root reads one market fact; a child reads none of its own.
fn link(run_id: &str, kind: StepKind, item: &str, seq: u64, parent: Option<&str>) -> RunLink {
    let facts = if parent.is_none() {
        vec![EventId::new(format!("fact-{item}")).unwrap()]
    } else {
        Vec::new()
    };
    RunLink {
        run_id: run_id.into(),
        link: TapeLink::new(
            parent.map(str::to_string),
            facts,
            StepItem::new(kind, item, "c".repeat(64), ordering(seq), Vec::new()).unwrap(),
        ),
    }
}

const ROOT: &str = "CANDIDATE_TRANSITION:cand-1";

fn root(seq: u64) -> RunLink {
    link("run-1", StepKind::CandidateTransition, "cand-1", seq, None)
}

fn scenario(seq: u64) -> RunLink {
    link(
        "run-1",
        StepKind::ScenarioRevision,
        "scn-1",
        seq,
        Some(ROOT),
    )
}

fn links(issued_seq: u64, links: Vec<RunLink>) -> TickCommit {
    TickCommit {
        issued_seq,
        links,
        ..TickCommit::default()
    }
}

/// Row counts of every generation-9 table a tick writes.
fn lifecycle_rows(world: &World) -> Vec<(String, i64)> {
    [
        "engine_sequence",
        "runner_journal",
        "candidate_record",
        "instrument_family",
        "no_trade_record",
        "no_trade_reason",
        "capital_allocation",
        "decision_run",
        "decision_tape_link",
        "position_state",
        "manage_hold_record",
    ]
    .iter()
    .map(|table| {
        (
            (*table).to_string(),
            world.count(K::Runtime, &format!("SELECT count(*) FROM {table}")),
        )
    })
    .collect()
}

/// `refused`, and the two promises a refusal keeps: no row, no fence.
fn refused_cleanly(world: &mut World, tick: TickCommit, reason: &str) {
    let before = lifecycle_rows(world);
    refused(raw_commit(world, tick), reason);
    assert_eq!(lifecycle_rows(world), before, "{reason}: nothing written");
    assert!(!world.runtime().snapshot().fenced, "{reason}: not fenced");
}

/// `WAVE2_CONTRACT` §1: one sequence cursor. It never goes back; a tick that
/// issued no number leaves it alone and carries no new link; a new link's
/// number lies above the stored mark and at or below the tick's. A link handed
/// in again byte for byte is a retry, and its id under other content is not.
#[test]
fn the_engine_sequence_only_moves_forward_and_new_links_carry_numbers_the_tick_issued() {
    let mut world = World::new();
    let receipt = commit(&mut world, TickCommit::default()).unwrap();
    assert_eq!(receipt.issued_seq, 0);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM engine_sequence"),
        0,
        "no row is the fact 'nothing issued yet'"
    );

    let mut first = links(1, vec![root(1)]);
    first.runs = vec![run("run-1")];
    let receipt = commit(&mut world, first).unwrap();
    assert_eq!((receipt.issued_seq, receipt.links_written), (1, 1));
    assert_eq!(world.runtime().runner_state().unwrap().issued_seq, 1);

    refused_cleanly(
        &mut world,
        TickCommit::default(),
        "the engine sequence regressed",
    );
    refused_cleanly(
        &mut world,
        links(1, vec![scenario(2)]),
        "a tape link carries a sequence number this tick did not issue",
    );
    refused_cleanly(
        &mut world,
        links(5, vec![scenario(6)]),
        "a tape link carries a sequence number this tick did not issue",
    );

    let receipt = commit(&mut world, links(3, vec![scenario(2)])).unwrap();
    assert_eq!((receipt.issued_seq, receipt.links_written), (3, 1));
    let receipt = commit(&mut world, links(3, vec![scenario(2)])).unwrap();
    assert_eq!(
        (receipt.links_written, receipt.links_already_recorded),
        (0, 1),
        "the same link again is a retry, not a second link"
    );
    let mut changed = scenario(2);
    changed.link.market_fact_ids = vec![EventId::new("fact-other").unwrap()];
    refused_cleanly(
        &mut world,
        links(3, vec![changed]),
        "a tape link id already records another link",
    );
    assert_eq!(world.runtime().runner_state().unwrap().issued_seq, 3);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM decision_tape_link"),
        2
    );
}

/// A link is held to the rules the decision tape proves when it records one
/// (`DecisionTape::push_link`) before it is written: a stored link is never
/// removed, and a run holding a link its tape refuses could never be sealed.
/// The order the tick lists its links in is not one of those rules — they are
/// recorded in `OrderingKey` order.
#[test]
fn tape_links_are_held_to_the_tapes_own_rules_before_they_are_written() {
    let mut world = World::new();
    let mut opening = links(2, vec![root(1)]);
    opening.runs = vec![run("run-1")];
    commit(&mut world, opening).unwrap();

    refused_cleanly(
        &mut world,
        links(
            3,
            vec![link(
                "run-2",
                StepKind::CandidateTransition,
                "cand-2",
                3,
                None,
            )],
        ),
        "a tape link names a run that was never opened",
    );
    let mut bare = link("run-1", StepKind::CandidateTransition, "cand-2", 3, None);
    bare.link.market_fact_ids.clear();
    refused_cleanly(
        &mut world,
        links(3, vec![bare]),
        "a root tape link names no market fact",
    );
    let mut misspelled = scenario(3);
    misspelled.link.link_id = "SCENARIO_REVISION:scn-x".into();
    refused_cleanly(
        &mut world,
        links(3, vec![misspelled]),
        "a tape link id must be <KIND_CODE>:<item id> of its own item",
    );
    refused_cleanly(
        &mut world,
        links(
            3,
            vec![link(
                "run-1",
                StepKind::ScenarioRevision,
                "scn-1",
                3,
                Some("CANDIDATE_TRANSITION:cand-9"),
            )],
        ),
        "a tape link names a parent its run never recorded",
    );
    // A scenario revision may not cause a candidate transition.
    refused_cleanly(
        &mut world,
        links(
            4,
            vec![
                scenario(3),
                link(
                    "run-1",
                    StepKind::CandidateTransition,
                    "cand-2",
                    4,
                    Some("SCENARIO_REVISION:scn-1"),
                ),
            ],
        ),
        "a tape link must come after its parent in StepKind order",
    );
    // A fill straight under the candidate skips the scenario, the intent and
    // the order a fill's path requires.
    refused_cleanly(
        &mut world,
        links(
            3,
            vec![link("run-1", StepKind::Fill, "fill-1", 3, Some(ROOT))],
        ),
        "a tape link's path is not a decision step",
    );
    // A second root on the scenario's key.
    refused_cleanly(
        &mut world,
        links(
            3,
            vec![
                scenario(3),
                link("run-1", StepKind::CandidateTransition, "cand-2", 3, None),
            ],
        ),
        "two tape links at one causal position of a run",
    );
    refused_cleanly(
        &mut world,
        links(3, vec![scenario(3), scenario(3)]),
        "a tape link appears twice in one tick",
    );
    // `after` names a link recorded before it, off its own path.
    let mut unknown = scenario(3);
    unknown.link = unknown.link.with_after("POSITION_MUTATION:pm-9");
    refused_cleanly(
        &mut world,
        links(3, vec![unknown]),
        "a tape link follows a link its run never recorded",
    );
    let mut ancestor = scenario(3);
    ancestor.link = ancestor.link.with_after(ROOT);
    refused_cleanly(
        &mut world,
        links(3, vec![ancestor]),
        "a tape link follows one of its own ancestors",
    );

    // A child listed before its new parent: recorded in key order, it commits.
    let receipt = commit(
        &mut world,
        links(
            4,
            vec![
                link(
                    "run-1",
                    StepKind::ScenarioRevision,
                    "scn-2",
                    4,
                    Some("CANDIDATE_TRANSITION:cand-2"),
                ),
                link("run-1", StepKind::CandidateTransition, "cand-2", 3, None),
            ],
        ),
    )
    .unwrap();
    assert_eq!(receipt.links_written, 2);
    assert!(!world.runtime().snapshot().fenced);
}

/// Tape v2.1 `after`: a management decision follows the latest position
/// mutation of its position, which is not on its own path. The edge is stored
/// beside the parent, is part of the link's identity, and is read back into
/// the tape a fresh process replays from storage before judging its next link.
#[test]
fn a_link_follows_its_after_link_and_a_restarted_writer_replays_the_log() {
    let mut world = World::new();
    let mut opening = links(
        6,
        vec![
            root(1),
            scenario(2),
            link(
                "run-1",
                StepKind::EntryPmIntent,
                "epi-1",
                3,
                Some("SCENARIO_REVISION:scn-1"),
            ),
            link(
                "run-1",
                StepKind::OrderIntent,
                "oi-1",
                4,
                Some("ENTRY_PM_INTENT:epi-1"),
            ),
            link(
                "run-1",
                StepKind::Fill,
                "fill-1",
                5,
                Some("ORDER_INTENT:oi-1"),
            ),
            link(
                "run-1",
                StepKind::PositionMutation,
                "pm-1",
                6,
                Some("FILL:fill-1"),
            ),
        ],
    );
    opening.runs = vec![run("run-1")];
    assert_eq!(commit(&mut world, opening).unwrap().links_written, 6);

    let manage = || {
        let mut manage = link(
            "run-1",
            StepKind::EntryPmIntent,
            "epi-2",
            7,
            Some("SCENARIO_REVISION:scn-1"),
        );
        manage.link = manage.link.with_after("POSITION_MUTATION:pm-1");
        manage
    };
    world.restart_runtime();
    let receipt = commit(&mut world, links(7, vec![manage()])).unwrap();
    assert_eq!(receipt.links_written, 1);
    let after: Option<String> = world
        .db(K::Runtime)
        .query_row(
            "SELECT after_link_id FROM decision_tape_link WHERE link_id='ENTRY_PM_INTENT:epi-2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after.as_deref(), Some("POSITION_MUTATION:pm-1"));

    let mut forgotten = manage();
    forgotten.link.after = None;
    refused_cleanly(
        &mut world,
        links(7, vec![forgotten]),
        "a tape link id already records another link",
    );
    let receipt = commit(&mut world, links(7, vec![manage()])).unwrap();
    assert_eq!(
        (receipt.links_written, receipt.links_already_recorded),
        (0, 1)
    );
}

/// The run account's scale, which a seal's opening must share.
fn account_scale(world: &World) -> u8 {
    world
        .db(K::Runtime)
        .query_row(
            "SELECT scale FROM execution_accounts WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap()
}

/// H7 (`IMP-70` §10): sealing replays the run's stored log into its tape and
/// proves `IMP-40` §8 conservation of the run account's books against the
/// opening, with `fees = open_fee_basis` and `realized_pnl = −realized_pnl`;
/// the two digests are the kernel's own over the same log and books. An
/// opening the books do not balance against is refused with nothing written,
/// and a sealed run is final and takes no link.
#[test]
fn sealing_a_run_proves_conservation_and_closes_its_tape() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut exit = ScriptAdapter::filling_at("F-OUT", PRICE + 100, 24);
    world.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut exit, 20);
    let books = world.account(ACCOUNT_KR);
    assert!(books.realized_pnl != 0, "{books:?}");
    assert!(books.conserved(), "{books:?}");

    let mut opening_tick = links(2, vec![root(1), scenario(2)]);
    opening_tick.runs = vec![run("run-1")];
    commit(&mut world, opening_tick).unwrap();
    let scale = account_scale(&world);
    let opening = |cash: i64| CapitalOpening::new(i128::from(cash), 0, 0, scale).unwrap();

    let now = world.tick();
    assert!(matches!(
        world.runtime().seal_run("run-9", opening(OPENING), now),
        Err(HostError::Contract("no such decision run"))
    ));
    let now = world.tick();
    assert!(matches!(
        world.runtime().seal_run("run-1", opening(OPENING + 1), now),
        Err(HostError::Composition(_))
    ));
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM decision_tape_seal"),
        0
    );
    assert!(!world.runtime().snapshot().fenced);

    let now = world.tick();
    let (causal, accounting) = world
        .runtime()
        .seal_run("run-1", opening(OPENING), now)
        .unwrap();
    let mut tape = DecisionTape::from_links(vec![root(1).link, scenario(2).link]).unwrap();
    let terminal = TerminalAccounting::new(
        i128::from(books.cash),
        i128::from(books.reserved),
        i128::from(books.deployed),
        0,
        i128::from(books.open_fee_basis),
        -i128::from(books.realized_pnl),
        scale,
    )
    .unwrap();
    tape.seal(terminal, &opening(OPENING)).unwrap();
    assert_eq!(
        (causal, accounting),
        (tape.causal_hash(), terminal.accounting_hash())
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM decision_tape_seal"),
        1
    );

    let now = world.tick();
    assert!(matches!(
        world.runtime().seal_run("run-1", opening(OPENING), now),
        Err(HostError::Contract("the decision run is already sealed"))
    ));
    refused_cleanly(
        &mut world,
        links(
            3,
            vec![link(
                "run-1",
                StepKind::CandidateTransition,
                "cand-2",
                3,
                None,
            )],
        ),
        "a sealed run takes no more links",
    );
    assert!(world.runtime().runner_state().unwrap().open_runs.is_empty());
}

/// Everything a restarted runner continues from reads back exactly as it was
/// committed — through a restart — and the candidate registry restores from
/// it. The snapshot is state to recover, so a runtime holding it is not an
/// empty domain.
#[test]
fn runner_state_round_trips_the_generation_nine_snapshot() {
    let mut world = World::new();
    assert_eq!(
        world.runtime().runner_state().unwrap(),
        RunnerState::default()
    );

    let (registry, id) = discovered(100);
    let wire = record_of(&registry, &id);
    let fact = family(Family::F02BreakoutContinuation, 100);
    let state = position_state("W01");
    let tick = TickCommit {
        issued_seq: 2,
        journal: vec![json!({ "tick": 1, "inputs": ["fact-1"] })],
        candidates: vec![candidate(wire.clone(), None)],
        families: vec![fact.clone()],
        no_trades: vec![no_trade(&id, 150, NoTradeReason::EntryNotTriggered)],
        allocations: vec![allocation("alloc-1", 'd', 150)],
        runs: vec![run("run-1")],
        positions: vec![position(state.clone(), 0, None)],
        ..TickCommit::default()
    };
    let receipt = commit(&mut world, tick).unwrap();
    assert_eq!(receipt.candidate_versions[id.as_str()], 1);
    assert_eq!(receipt.position_versions[&format!("{ACCOUNT_KR}:lot-1")], 1);
    assert_eq!(receipt.journal_seqs, vec![1]);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM no_trade_reason"),
        1
    );

    let snapshot = world.runtime().runner_state().unwrap();
    assert_eq!(snapshot.issued_seq, 2);
    assert_eq!(
        snapshot.candidates,
        vec![StoredCandidate {
            record: wire,
            row_version: 1
        }]
    );
    assert_eq!(snapshot.families, vec![fact]);
    assert_eq!(snapshot.positions.len(), 1);
    assert_eq!(snapshot.positions[0].state, state);
    assert_eq!(
        (
            snapshot.positions[0].applied_cursor,
            snapshot.positions[0].row_version
        ),
        (0, 1)
    );
    assert_eq!(snapshot.open_runs.len(), 1);
    assert_eq!(snapshot.open_runs[0].replay_mode, ReplayMode::Shadow);
    assert_eq!(snapshot.last_journal_seq, Some(1));
    CandidateRegistry::restore(
        snapshot
            .candidates
            .iter()
            .map(|stored| stored.record.clone())
            .collect(),
    )
    .expect("the registry restores from the stored records");

    world.restart_runtime();
    assert_eq!(world.runtime().runner_state().unwrap(), snapshot);
    assert!(state_recovered_missing(&mut world));
}

/// `id`'s scenario `scenario_id` at `revision`, entering at `entry`, alive
/// until 10 000.
fn envelope(
    id: &CandidateId,
    scenario_id: &str,
    revision: u32,
    entry: i64,
) -> stock_domain::scenario::ScenarioEnvelope {
    use stock_domain::numeric::Price;
    use stock_domain::scenario::{Invalidation, InvalidationKind, ScenarioCoordinates};
    let coordinates = ScenarioCoordinates::new(
        Price::new(entry, 0).unwrap(),
        Some(Price::new(entry - 500, 0).unwrap()),
        None,
        "await_break_accept".to_string(),
        10_000,
    )
    .unwrap();
    stock_domain::scenario::ScenarioEnvelope::new(
        scenario_id.to_string(),
        revision,
        id.clone(),
        id.horizon(),
        String::new(),
        Vec::new(),
        coordinates,
        vec![Invalidation {
            kind: InvalidationKind::Thesis,
            spec: "rvol_collapse".to_string(),
        }],
        "1.0.0".to_string(),
        Vec::new(),
    )
    .unwrap()
}

/// Runtime generation 25 (TRADING-PIPELINE §7-3, `CandidateRegistry::revise_scenario`): a
/// `SCENARIO_READY` candidate's scenario moves only to its next revision of the same
/// scenario. The commit keeps refusing a rewrite of the revision it holds, a skipped
/// revision and another scenario's — and admits revision 2, the replaced one kept in
/// `candidate_scenario_history` (Mac n15: the commit's own history rule still refused
/// every revision the trigger admits, so a revision was rolled back each tick).
#[test]
fn a_ready_candidates_scenario_moves_only_to_its_next_revision() {
    let mut world = World::new();
    let (mut registry, id) = discovered(100);
    registry
        .advance(&id, CandidateState::Observing, 200)
        .unwrap();
    registry
        .attach_scenario(&id, envelope(&id, "SCN-1", 1, 9_900), 300)
        .unwrap();
    let ready = record_of(&registry, &id);
    commit(
        &mut world,
        TickCommit {
            candidates: vec![candidate(ready.clone(), None)],
            ..TickCommit::default()
        },
    )
    .unwrap();
    let only = |record: CandidateRecordWire| TickCommit {
        candidates: vec![candidate(record, Some(1))],
        ..TickCommit::default()
    };
    for (scenario_id, revision, what) in [
        ("SCN-1", 1, "the revision it holds, rewritten"),
        ("SCN-1", 3, "a skipped revision"),
        ("SCN-2", 2, "another scenario's"),
    ] {
        let mut forged = ready.clone();
        forged.scenario = Some(envelope(&id, scenario_id, revision, 9_200));
        forged.revision += 1;
        assert!(forged.scenario != ready.scenario, "{what}");
        refused_cleanly(
            &mut world,
            only(forged),
            "a candidate record may not rewrite its history",
        );
    }

    registry
        .revise_scenario(&id, envelope(&id, "SCN-1", 2, 9_200), 400)
        .unwrap();
    let revised = record_of(&registry, &id);
    let receipt = commit(&mut world, only(revised)).unwrap();
    assert_eq!(receipt.candidate_versions[id.as_str()], 2);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM candidate_scenario_history WHERE revision = 1"
        ),
        1,
        "the replaced revision is kept"
    );
}

/// Every rewritable row moves by compare-and-swap and only forward; every
/// append-only row is written once and recognised when handed in again. Each
/// refusal writes nothing and leaves the writer alone.
#[test]
fn every_generation_nine_row_is_compare_and_swapped_or_written_once() {
    let mut world = World::new();
    let (mut registry, id) = discovered(100);
    let first = record_of(&registry, &id);
    commit(
        &mut world,
        TickCommit {
            candidates: vec![candidate(first.clone(), None)],
            families: vec![family(Family::F02BreakoutContinuation, 100)],
            no_trades: vec![no_trade(&id, 150, NoTradeReason::EntryNotTriggered)],
            allocations: vec![allocation("alloc-1", 'd', 150)],
            runs: vec![run("run-1")],
            positions: vec![position(position_state("W01"), 3, None)],
            ..TickCommit::default()
        },
    )
    .unwrap();
    let before = lifecycle_rows(&world);
    let only = |edit: &dyn Fn(&mut TickCommit)| {
        let mut tick = TickCommit::default();
        edit(&mut tick);
        tick
    };

    // Candidates: new means new, and a row moves from the version it was read
    // at, forward only, without rewriting what it already said.
    refused_cleanly(
        &mut world,
        only(&|t| t.candidates = vec![candidate(first.clone(), None)]),
        "candidate_record row_version does not match the tick's read",
    );
    registry
        .advance(&id, CandidateState::Observing, 200)
        .unwrap();
    let observing = record_of(&registry, &id);
    let mut forged = observing.clone();
    forged.discovery_axis = DiscoveryAxis::Quality;
    refused_cleanly(
        &mut world,
        only(&|t| t.candidates = vec![candidate(forged.clone(), Some(1))]),
        "a candidate record may not rewrite its history",
    );
    let receipt = commit(
        &mut world,
        only(&|t| t.candidates = vec![candidate(observing.clone(), Some(1))]),
    )
    .unwrap();
    assert_eq!(receipt.candidate_versions[id.as_str()], 2);
    refused_cleanly(
        &mut world,
        only(&|t| t.candidates = vec![candidate(observing.clone(), Some(1))]),
        "candidate_record row_version does not match the tick's read",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.candidates = vec![candidate(first.clone(), Some(2))]),
        "a candidate record may not move backwards",
    );

    // Families: never back in time, one Family per instant, and the same
    // decision again is a no-op.
    refused_cleanly(
        &mut world,
        only(&|t| t.families = vec![family(Family::F02BreakoutContinuation, 99)]),
        "a Family decision may not rewind",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.families = vec![family(Family::F03BreakoutFailure, 100)]),
        "an instrument's Family at one instant may not change",
    );
    // What the tables CHECK of a runner's input refuses instead of fencing.
    refused_cleanly(
        &mut world,
        only(&|t| t.families = vec![family(Family::F02BreakoutContinuation, -1)]),
        "a Family decision instant may not be negative",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.no_trades = vec![no_trade(&id, -1, NoTradeReason::EntryNotTriggered)]),
        "a no-trade decision instant may not be negative",
    );
    commit(
        &mut world,
        only(&|t| t.families = vec![family(Family::F02BreakoutContinuation, 100)]),
    )
    .unwrap();

    // No-trade memory: written once; the identical record is a retry.
    commit(
        &mut world,
        only(&|t| t.no_trades = vec![no_trade(&id, 150, NoTradeReason::EntryNotTriggered)]),
    )
    .unwrap();
    refused_cleanly(
        &mut world,
        only(&|t| t.no_trades = vec![no_trade(&id, 150, NoTradeReason::FamilyMismatch)]),
        "a no-trade record conflicts with the one on record",
    );

    // Allocations: one arbitration, one commit.
    commit(
        &mut world,
        only(&|t| t.allocations = vec![allocation("alloc-1", 'd', 150)]),
    )
    .unwrap();
    refused_cleanly(
        &mut world,
        only(&|t| t.allocations = vec![allocation("alloc-2", 'd', 150)]),
        "these arbitration inputs were already committed under another id",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.allocations = vec![allocation("alloc-1", 'e', 150)]),
        "an allocation id already records another arbitration",
    );

    // Runs: the same run again is a no-op, another run under its id is not.
    commit(&mut world, only(&|t| t.runs = vec![run("run-1")])).unwrap();
    let mut other = run("run-1");
    other.release_identity = "b".repeat(64);
    refused_cleanly(
        &mut world,
        only(&|t| t.runs = vec![other.clone()]),
        "a run id already names another run",
    );

    // Positions: compare-and-swap, the cursor never rewinds, the pin is frozen.
    refused_cleanly(
        &mut world,
        only(&|t| t.positions = vec![position(position_state("W01"), 4, None)]),
        "position_state row_version does not match the tick's read",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.positions = vec![position(position_state("W01"), 2, Some(1))]),
        "a position's applied cursor may not rewind",
    );
    refused_cleanly(
        &mut world,
        only(&|t| t.positions = vec![position(position_state("W02"), 4, Some(1))]),
        "a position's pin is frozen",
    );
    let receipt = commit(
        &mut world,
        only(&|t| t.positions = vec![position(position_state("W01"), 4, Some(1))]),
    )
    .unwrap();
    assert_eq!(receipt.position_versions[&format!("{ACCOUNT_KR}:lot-1")], 2);

    assert_eq!(
        lifecycle_rows(&world),
        before,
        "the accepted moves rewrote their rows; no refused or repeated row was added"
    );
    let stored = world.runtime().runner_state().unwrap();
    assert_eq!(stored.candidates[0].record, observing);
    assert_eq!(stored.positions[0].applied_cursor, 4);
}

/// Schema review (a): closing epoch N and discovering epoch N + 1 of one
/// identity in one tick commits whichever order the tick lists them in, and
/// the new epoch alone — its predecessor still open — is refused before any
/// write.
#[test]
fn closing_one_epoch_and_discovering_the_next_commits_in_either_order() {
    for close_first in [true, false] {
        let mut world = World::new();
        let (mut registry, first) = discovered(100);
        commit(
            &mut world,
            TickCommit {
                candidates: vec![candidate(record_of(&registry, &first), None)],
                ..TickCommit::default()
            },
        )
        .unwrap();
        registry
            .close(&first, CandidateTerminalReason::StructureLost, 200)
            .unwrap();
        let next = registry
            .discover(&signal(300), &identity(), DiscoveryAxis::Structural)
            .unwrap()
            .candidate_id;
        assert_eq!(next.discovery_epoch(), 2);
        let closing = candidate(record_of(&registry, &first), Some(1));
        let opening = candidate(record_of(&registry, &next), None);

        refused_cleanly(
            &mut world,
            TickCommit {
                candidates: vec![opening.clone()],
                ..TickCommit::default()
            },
            "another candidate of this identity is still open",
        );

        let candidates = if close_first {
            vec![closing, opening]
        } else {
            vec![opening, closing]
        };
        let receipt = commit(
            &mut world,
            TickCommit {
                candidates,
                ..TickCommit::default()
            },
        )
        .unwrap();
        assert_eq!(receipt.candidate_versions[first.as_str()], 2);
        assert_eq!(receipt.candidate_versions[next.as_str()], 1);
        assert!(
            !world.runtime().snapshot().fenced,
            "close_first={close_first}"
        );
        let stored = world.runtime().runner_state().unwrap().candidates;
        assert_eq!(stored.len(), 2);
        CandidateRegistry::restore(stored.into_iter().map(|s| s.record).collect()).unwrap();
    }
}

/// A candidate the kernel's snapshot rule refuses — an open epoch discovered
/// no later than its identity's last close — is refused before the
/// transaction, not by the table's trigger inside it.
#[test]
fn a_candidate_that_contradicts_its_identity_is_refused_before_any_write() {
    let mut world = World::new();
    let (mut registry, first) = discovered(100);
    registry
        .close(&first, CandidateTerminalReason::HorizonExpired, 400)
        .unwrap();
    commit(
        &mut world,
        TickCommit {
            candidates: vec![candidate(record_of(&registry, &first), None)],
            ..TickCommit::default()
        },
    )
    .unwrap();

    // Epoch 2, discovered at 350: before the close at 400.
    let (early, id) = discovered(350);
    let mut record = record_of(&early, &id);
    record.id = CandidateId::new(
        id.instrument_id(),
        id.strategy_id(),
        id.strategy_version(),
        id.structural_scope(),
        id.horizon(),
        2,
    )
    .unwrap();
    refused_cleanly(
        &mut world,
        TickCommit {
            candidates: vec![candidate(record, None)],
            ..TickCommit::default()
        },
        "a candidate contradicts the history of its identity",
    );
}

/// One tick is one transaction across every table: `BeforeCommit` leaves no
/// generation-9 row, no reservation and no frame; the tick handed in by the
/// successor process writes all of them, its plan paired with the
/// `ORDER_INTENT` link of its decision on the tape.
#[test]
fn a_full_tick_commits_every_table_or_none() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    resting_buy(&mut world, "i-rest", "lot-rest", &mut adapter);
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);

    let (registry, id) = discovered(100);
    let plan = buy_plan(&mut world, "i-new", "lot-new", 5, 3);
    let mut tick = plans(&mut world, vec![plan]);
    tick.tick_seq = number(&world);
    tick.journal = vec![json!({ "tick": 7 })];
    tick.candidates = vec![candidate(record_of(&registry, &id), None)];
    tick.families = vec![family(Family::F02BreakoutContinuation, 100)];
    tick.no_trades = vec![no_trade(&id, 150, NoTradeReason::EntryNotTriggered)];
    tick.allocations = vec![allocation("alloc-1", 'd', 150)];
    tick.positions = vec![position(position_state("W01"), 0, None)];
    tick.cancels = cancel("i-rest").cancels;
    tick.holds = vec![hold_row(0, "CASH_SHORT", json!({ "text": "a held leg" }))];
    let lifecycle = lifecycle_rows(&world);
    let orders = footprint(&world);
    let now = world.tick();
    assert!(
        world
            .runtime()
            .commit_tick(
                tick.clone(),
                ExecutionMode::Shadow,
                now,
                CrashPoint::BeforeCommit
            )
            .is_err()
    );
    assert_eq!(lifecycle_rows(&world), lifecycle, "no lifecycle row");
    assert_eq!(footprint(&world), orders, "no reservation, intent or frame");

    // The successor re-establishes broker truth and plans the BUY again against
    // the capital view it reads now: reconciling the working BUY moved the
    // account revision the first plan carried.
    world.restart_runtime();
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    tick.plans = vec![buy_plan(&mut world, "i-new", "lot-new", 5, 3)];
    let receipt = commit(&mut world, tick).unwrap();
    assert_eq!(receipt.admitted, vec!["i-new".to_string()]);
    assert_eq!(receipt.cancels, vec!["i-rest".to_string()]);
    assert_eq!(receipt.journal_seqs, vec![1]);
    for ((table, rows), (_, was)) in lifecycle_rows(&world).iter().zip(&lifecycle) {
        // The resting BUY's tick already opened the run and the sequence row.
        let added = match table.as_str() {
            "decision_tape_link" => 4,
            "engine_sequence" | "decision_run" => 0,
            _ => 1,
        };
        assert_eq!(rows - was, added, "{table}");
    }
    assert_eq!(
        world.runtime().snapshot().unacked_frames,
        2,
        "the intent and the cancel"
    );
}

/// A management hold the runner decided, as a tick carries it.
fn hold_row(ordinal: u32, reason: &str, detail: serde_json::Value) -> HoldRecord {
    HoldRecord {
        position_id: format!("{ACCOUNT_KR}:lot-1"),
        account_id: ACCOUNT_KR.to_owned(),
        instrument_id: "KRX:005930".to_owned(),
        candidate_id: "KRX:005930:S04_SWING_BREAKOUT@1.1.0:D1_BREAKOUT:DAYS:1@100".to_owned(),
        decided_at_ns: 150,
        ordinal,
        cause: "LADDER_LEG".to_owned(),
        reason: reason.to_owned(),
        detail,
    }
}

/// Generation 19: a tick's management holds are written once, lot-level, with
/// their evidence as an object — the amounts machine-readable. The identical
/// row handed in again is a retry; the same key with other content, a key
/// twice in one tick, a negative instant or a detail that is not an object is
/// refused and writes nothing. A tick that carries no hold keeps the bytes it
/// had before the generation.
#[test]
fn management_holds_are_written_once_with_their_evidence() {
    let mut world = World::new();
    let short = json!({
        "text": "rung leg3 needs 1307128 with 51692 free after this call's buys",
        "leg": "leg3",
        "intent_id": "pm:lot-1:LADDER_LEG:150",
        "currency": "KRW",
        "amounts": { "needed": "1307128", "free": "51692" },
    });
    let tick = |holds: Vec<HoldRecord>| TickCommit {
        holds,
        ..TickCommit::default()
    };
    commit(
        &mut world,
        tick(vec![hold_row(0, "CASH_SHORT", short.clone())]),
    )
    .unwrap();
    let recorded = |world: &World| {
        world.count(
            K::Runtime,
            &format!(
                "SELECT count(*) FROM manage_hold_record WHERE account_id = '{ACCOUNT_KR}' \
                 AND instrument_id = 'KRX:005930' AND cause = 'LADDER_LEG' \
                 AND reason = 'CASH_SHORT' \
                 AND json_extract(detail_json, '$.amounts.needed') = '1307128' \
                 AND json_extract(detail_json, '$.amounts.free') = '51692' \
                 AND json_extract(detail_json, '$.currency') = 'KRW' \
                 AND json_extract(detail_json, '$.leg') = 'leg3'"
            ),
        )
    };
    let all = |world: &World| world.count(K::Runtime, "SELECT count(*) FROM manage_hold_record");
    assert_eq!((recorded(&world), all(&world)), (1, 1));

    // The identical row again: a retry, nothing new.
    commit(
        &mut world,
        tick(vec![hold_row(0, "CASH_SHORT", short.clone())]),
    )
    .unwrap();
    assert_eq!(all(&world), 1);

    refused_cleanly(
        &mut world,
        tick(vec![hold_row(0, "NOTIONAL_CAP", short.clone())]),
        "a management hold conflicts with the one on record",
    );
    refused_cleanly(
        &mut world,
        tick(vec![
            hold_row(1, "CASH_SHORT", short.clone()),
            hold_row(1, "VI_ACTIVE", json!({})),
        ]),
        "a management hold appears twice in one tick",
    );
    refused_cleanly(
        &mut world,
        tick(vec![HoldRecord {
            decided_at_ns: -1,
            ..hold_row(1, "CASH_SHORT", short.clone())
        }]),
        "a management hold's instant may not be negative",
    );
    refused_cleanly(
        &mut world,
        tick(vec![hold_row(1, "CASH_SHORT", json!("not an object"))]),
        "a management hold's detail is not an object",
    );
    commit(&mut world, tick(vec![hold_row(1, "VI_ACTIVE", json!({}))])).unwrap();
    assert_eq!((recorded(&world), all(&world)), (1, 2));

    // A tick without holds serializes as it did before generation 19.
    let bare = serde_json::to_value(TickCommit::default()).unwrap();
    assert!(bare.get("holds").is_none());
}

// ── §9-3 a person's order handoffs resolved with the tick ───────────────────

/// A person's handoff of `kind` (`Entry`, `Add`, `Protect`, …) for command `id`, as the runtime's
/// evaluate records one: its receipt and its handoff row (the tick reads only the kind).
fn person_handoff(world: &World, id: &str, kind: &str) {
    let db = world.db(K::Runtime);
    db.execute(
        "INSERT INTO human_runtime_receipts VALUES (?1, ?2, '{}', '{}')",
        rusqlite::params![id, ACCOUNT_KR],
    )
    .unwrap();
    db.execute(
        "INSERT INTO human_execution_handoffs (command_id, account_id, handoff_json) \
         VALUES (?1, ?2, ?3)",
        rusqlite::params![id, ACCOUNT_KR, json!({"kind": kind}).to_string()],
    )
    .unwrap();
}

fn resolved(
    command: &str,
    resolution: HumanResolutionKind,
    cause: &str,
    code: Option<&str>,
) -> HumanResolution {
    HumanResolution {
        command_id: command.to_owned(),
        position_id: format!("{ACCOUNT_KR}:lot-{command}"),
        resolution,
        cause: cause.to_owned(),
        code: code.map(str::to_owned),
    }
}

/// §9-3 (lead 6e X5, 2026-10-14): a tick resolves a person's order handoffs in its own
/// transaction — an `ISSUED` one beside the order it names, a `REFUSED` one with its code — so an
/// issued order and its handoff's resolution are one fact. A resolution of no handoff, of a
/// protective handoff (the host's), of one resolved already, twice in a tick, without its code, or
/// `ISSUED` for an intent the tick neither issues nor holds refuses the whole tick: nothing written.
#[test]
fn a_tick_resolves_a_persons_order_handoffs_with_the_order_it_issues() {
    let mut world = World::new();
    world.initialize(&kr());
    // Fresh broker truth, so the issued buy is admitted and each refusal below is the handoff's.
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    person_handoff(&world, "cmd-entry", "Entry");
    person_handoff(&world, "cmd-refused", "Add");
    person_handoff(&world, "cmd-protect", "Protect");
    let rows = |world: &World| -> i64 {
        world.count(K::Runtime, "SELECT count(*) FROM human_handoff_resolutions")
    };
    let tick = |world: &mut World, human: Vec<HumanResolution>| {
        let plan = buy_plan(world, "i-human", "lot-human", 10, 1);
        let mut tick = plans(world, vec![plan]);
        tick.human = human;
        tick
    };
    let issued = || {
        resolved(
            "cmd-entry",
            HumanResolutionKind::Issued,
            "i-human",
            Some("HUMAN_ORDER_ISSUED"),
        )
    };
    let refused = || {
        resolved(
            "cmd-refused",
            HumanResolutionKind::Refused,
            "KILL_ENGAGED",
            Some("HUMAN_ORDER_BLOCKED"),
        )
    };

    for (why, human) in [
        (
            "no handoff",
            vec![resolved(
                "cmd-nobody",
                HumanResolutionKind::Expiry,
                "cmd-nobody",
                None,
            )],
        ),
        (
            "the host's",
            vec![resolved(
                "cmd-protect",
                HumanResolutionKind::Expiry,
                "cmd-protect",
                None,
            )],
        ),
        ("twice", vec![issued(), issued()]),
        (
            "no code",
            vec![resolved(
                "cmd-refused",
                HumanResolutionKind::Refused,
                "KILL_ENGAGED",
                None,
            )],
        ),
        (
            "an intent the tick does not carry",
            vec![resolved(
                "cmd-entry",
                HumanResolutionKind::Issued,
                "i-elsewhere",
                Some("HUMAN_ORDER_ISSUED"),
            )],
        ),
    ] {
        let attempt = tick(&mut world, human);
        let refusal = commit(&mut world, attempt).expect_err(why);
        assert!(
            matches!(refusal, HostError::Contract(_)),
            "{why}: {refusal:?}"
        );
        assert_eq!(rows(&world), 0, "{why}: nothing written");
    }

    let good = tick(&mut world, vec![issued(), refused()]);
    commit(&mut world, good).expect("the tick and its resolutions");
    assert_eq!(rows(&world), 2);
    let issued_row: (String, String, Option<String>) = world
        .db(K::Runtime)
        .query_row(
            "SELECT resolution, cause, code FROM human_handoff_resolutions \
              WHERE command_id = 'cmd-entry'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        issued_row,
        (
            "ISSUED".to_owned(),
            "i-human".to_owned(),
            Some("HUMAN_ORDER_ISSUED".to_owned())
        )
    );
    assert!(
        world
            .runtime()
            .unresolved_order_handoffs()
            .unwrap()
            .is_empty(),
        "both resolved; the protective one is the host's"
    );

    let again = TickCommit {
        human: vec![refused()],
        ..TickCommit::default()
    };
    assert!(
        commit(&mut world, again).is_err(),
        "a resolved handoff is resolved once"
    );
}

/// Lead 6e 10-15: a tick states what a person's held-back handoff waits on (`human_handoff_waits`)
/// — restated when it changes, its first instant kept — and the tick that resolves the handoff
/// deletes it, in its own transaction. A wait of no handoff, of the host's (a reconcile), twice in
/// a tick, of one the same tick resolves, or without its code refuses the whole tick: nothing
/// written.
#[test]
fn a_tick_states_what_a_persons_handoff_waits_on_until_one_resolves_it() {
    let mut world = World::new();
    world.initialize(&kr());
    person_handoff(&world, "cmd-wait", "Entry");
    person_handoff(&world, "cmd-reconcile", "Reconcile");
    let wait = |command: &str, code: &str, cause: &str| HumanWait {
        command_id: command.to_owned(),
        code: code.to_owned(),
        cause: cause.to_owned(),
    };
    let clock = || wait("cmd-wait", "HUMAN_ORDER_BLOCKED", "CLOCK_BLOCKS_NEW_RISK");
    let stated = |world: &World| -> Vec<(String, String, i64, i64)> {
        let db = world.db(K::Runtime);
        let mut stmt = db
            .prepare("SELECT code, cause, since_ns, updated_at_ns FROM human_handoff_waits")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let tick = |human: Vec<HumanResolution>, human_waits: Vec<HumanWait>| TickCommit {
        human,
        human_waits,
        ..TickCommit::default()
    };

    for (why, attempt) in [
        (
            "no handoff",
            tick(Vec::new(), vec![wait("cmd-nobody", "X", "Y")]),
        ),
        (
            "the host's",
            tick(
                Vec::new(),
                vec![wait("cmd-reconcile", "HUMAN_ORDER_BLOCKED", "Y")],
            ),
        ),
        ("twice", tick(Vec::new(), vec![clock(), clock()])),
        (
            "no code",
            tick(
                Vec::new(),
                vec![wait("cmd-wait", " ", "CLOCK_BLOCKS_NEW_RISK")],
            ),
        ),
        (
            "resolved in the same tick",
            tick(
                vec![resolved(
                    "cmd-wait",
                    HumanResolutionKind::Expiry,
                    "cmd-wait",
                    None,
                )],
                vec![clock()],
            ),
        ),
    ] {
        let refusal = commit(&mut world, attempt).expect_err(why);
        assert!(
            matches!(refusal, HostError::Contract(_)),
            "{why}: {refusal:?}"
        );
        assert!(stated(&world).is_empty(), "{why}: nothing written");
    }

    commit(&mut world, tick(Vec::new(), vec![clock()])).expect("the wait");
    let first = stated(&world);
    assert_eq!(first.len(), 1);
    assert_eq!(
        (first[0].0.as_str(), first[0].1.as_str()),
        ("HUMAN_ORDER_BLOCKED", "CLOCK_BLOCKS_NEW_RISK")
    );
    let read = world.runtime().human_handoff_waits().unwrap();
    assert_eq!(read.get("cmd-wait"), Some(&clock()));

    let cash = wait(
        "cmd-wait",
        "HUMAN_ORDER_BLOCKED",
        "NEW_RISK_NOT_READY: BROKER_CASH_ABSENT: execd has sent no broker cash for the account",
    );
    commit(&mut world, tick(Vec::new(), vec![cash.clone()])).expect("restated");
    let second = stated(&world);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].1, cash.cause);
    assert_eq!(second[0].2, first[0].2, "its first instant kept");
    assert!(second[0].3 >= first[0].3);

    commit(
        &mut world,
        tick(
            vec![resolved(
                "cmd-wait",
                HumanResolutionKind::Refused,
                &cash.cause,
                Some("HUMAN_ORDER_BLOCKED"),
            )],
            Vec::new(),
        ),
    )
    .expect("resolved with the brake's refusal");
    assert!(
        stated(&world).is_empty(),
        "a resolved handoff waits on nothing"
    );
    assert!(world.runtime().human_handoff_waits().unwrap().is_empty());
}

/// Lead 6e 10-15 (the receipt gap, 84): a person's protective handoff (`REDUCE` · `EXIT`) whose
/// sell was refused waits too — `code` the refusal's head, `cause` `"<detail>: <intent>"`. One
/// resolved outside the tick meanwhile (a fill or a reconcile as execd's events land, a later
/// command's intake expiring it) waits on nothing: its wait is left out of the commit, the tick
/// never refused for it.
#[test]
fn a_tick_states_a_protective_handoffs_wait_and_leaves_out_one_resolved_meanwhile() {
    let mut world = World::new();
    world.initialize(&kr());
    person_handoff(&world, "cmd-protect", "Protect");
    let kept = HumanWait {
        command_id: "cmd-protect".to_owned(),
        code: "OPPOSITE_ORDER_PENDING".to_owned(),
        cause: "OPPOSITE_BUY_KEPT: pm:lot:HUMAN_PROTECT:1".to_owned(),
    };
    let tick = |human_waits: Vec<HumanWait>| TickCommit {
        human_waits,
        ..TickCommit::default()
    };
    commit(&mut world, tick(vec![kept.clone()])).expect("a protective handoff's wait");
    assert_eq!(
        world
            .runtime()
            .human_handoff_waits()
            .unwrap()
            .get("cmd-protect"),
        Some(&kept)
    );

    world
        .db(K::Runtime)
        .execute(
            "INSERT INTO human_handoff_resolutions \
             (command_id, account_id, position_id, resolution, cause, resolved_at_ns) \
             VALUES ('cmd-protect', ?1, ?2, 'FILL', 'fill-1', 1)",
            rusqlite::params![ACCOUNT_KR, format!("{ACCOUNT_KR}:lot")],
        )
        .unwrap();
    let later = HumanWait {
        code: "NOT_SENT".to_owned(),
        cause: "NOT_SENT: pm:lot:HUMAN_PROTECT:2".to_owned(),
        ..kept.clone()
    };
    commit(&mut world, tick(vec![later])).expect("resolved meanwhile: left out, not refused");
    let cause: String = world
        .db(K::Runtime)
        .query_row(
            "SELECT cause FROM human_handoff_waits WHERE command_id = 'cmd-protect'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cause, kept.cause, "nothing written for it");
    assert!(world.runtime().human_handoff_waits().unwrap().is_empty());
}

/// Audit #5 HIGH-2 (lead 6e 10-15): a person's `TP_LINE` resolves `APPLIED` with its code in the
/// tick's commit — `TP_RETIRED` for a retired line — and `APPLIED` of it without its code refuses
/// the whole tick.
#[test]
fn a_tp_line_resolves_applied_with_its_code() {
    let mut world = World::new();
    world.initialize(&kr());
    person_handoff(&world, "cmd-tp", "TpLine");
    let tick = |human: Vec<HumanResolution>| TickCommit {
        human,
        ..TickCommit::default()
    };
    let refusal = commit(
        &mut world,
        tick(vec![resolved(
            "cmd-tp",
            HumanResolutionKind::Applied,
            "11000->-",
            None,
        )]),
    )
    .expect_err("APPLIED without its code");
    assert!(matches!(refusal, HostError::Contract(_)), "{refusal:?}");
    commit(
        &mut world,
        tick(vec![resolved(
            "cmd-tp",
            HumanResolutionKind::Applied,
            "11000->-",
            Some("TP_RETIRED"),
        )]),
    )
    .expect("the line retired");
    let row: (String, Option<String>) = world
        .db(K::Runtime)
        .query_row(
            "SELECT resolution, code FROM human_handoff_resolutions WHERE command_id = 'cmd-tp'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(row, ("APPLIED".to_owned(), Some("TP_RETIRED".to_owned())));
}

/// Lead 6e 10-15: a person's stop raise resolves `APPLIED` with its code in the tick's commit —
/// the resolution of a command that sends no order — and only a stop raise does: `APPLIED` of an
/// entry's handoff, `ISSUED` of a stop raise's, or `APPLIED` without its code refuses the whole
/// tick.
#[test]
fn a_stop_raise_resolves_applied_and_nothing_else_does() {
    let mut world = World::new();
    world.initialize(&kr());
    person_handoff(&world, "cmd-raise", "StopRaise");
    person_handoff(&world, "cmd-entry", "Entry");
    let rows = |world: &World| -> i64 {
        world.count(K::Runtime, "SELECT count(*) FROM human_handoff_resolutions")
    };
    let tick = |human: Vec<HumanResolution>| TickCommit {
        human,
        ..TickCommit::default()
    };
    for (why, human) in [
        (
            "APPLIED of an entry",
            vec![resolved(
                "cmd-entry",
                HumanResolutionKind::Applied,
                "x",
                Some("HUMAN_STOP_RAISED"),
            )],
        ),
        (
            "ISSUED of a stop raise",
            vec![resolved(
                "cmd-raise",
                HumanResolutionKind::Issued,
                "x",
                Some("HUMAN_ORDER_ISSUED"),
            )],
        ),
        (
            "APPLIED without its code",
            vec![resolved(
                "cmd-raise",
                HumanResolutionKind::Applied,
                "1400->1460",
                None,
            )],
        ),
    ] {
        let refusal = commit(&mut world, tick(human)).expect_err(why);
        assert!(
            matches!(refusal, HostError::Contract(_)),
            "{why}: {refusal:?}"
        );
        assert_eq!(rows(&world), 0, "{why}: nothing written");
    }
    commit(
        &mut world,
        tick(vec![resolved(
            "cmd-raise",
            HumanResolutionKind::Applied,
            "1400->1460",
            Some("HUMAN_STOP_RAISED"),
        )]),
    )
    .expect("the stop raise applied");
    let row: (String, String, Option<String>) = world
        .db(K::Runtime)
        .query_row(
            "SELECT resolution, cause, code FROM human_handoff_resolutions \
              WHERE command_id = 'cmd-raise'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "APPLIED".to_owned(),
            "1400->1460".to_owned(),
            Some("HUMAN_STOP_RAISED".to_owned())
        )
    );
}
