use super::*;
use crate::execution::ObservationScope;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::BTreeMap;
use stock_domain::numeric::Qty;
use stock_execution::{ExecutionEffect, FillAllocator, LotLedger};
use stock_position::capital::{Reservation, ReservationClass, SagaState};
use stock_position::{FillId, Side};

pub(crate) fn initialize_account(
    tx: &Transaction<'_>,
    account: &stock_execution::AccountKey,
    opening: Money,
) -> Result<()> {
    if opening.raw() < 0 {
        return Err(invalid("negative opening cash"));
    }
    let existing: Option<(String, i64, u8)> = tx
        .query_row(
            "SELECT market,opening_raw,scale FROM execution_accounts WHERE account_id=?1",
            [account.account_id()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some(existing) = existing {
        if existing
            != (
                account.market().code().into(),
                opening.raw(),
                opening.scale(),
            )
        {
            return Err(invalid("account opening is immutable"));
        }
        return Ok(());
    }
    tx.execute(
        "INSERT INTO execution_accounts VALUES (?1,?2,?3,?4,?5,?5,0,0,0,0,0)",
        params![
            account.account_id(),
            account.market().code(),
            if account.market() == stock_domain::market::MarketId::Kr {
                "KRW"
            } else {
                "USD"
            },
            opening.scale(),
            opening.raw()
        ],
    )?;
    Ok(())
}

pub(crate) fn reserve(
    tx: &Transaction<'_>,
    handoff: &IntentHandoff,
    now: i64,
    fault: CrashPoint,
) -> Result<()> {
    if !insert_intent(tx, handoff, now)? {
        return Ok(());
    }
    let order = &handoff.order;
    let (market, scale, cash, revision): (String, u8, i64, i64) = tx.query_row(
        "SELECT market,scale,cash_raw,revision FROM execution_accounts WHERE account_id=?1",
        [order.account_id()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let revision = u64::try_from(revision).map_err(|_| invalid("account revision is negative"))?;
    if market != handoff.account().market().code()
        || scale != handoff.plan.reservation_price.scale()
        || revision != handoff.plan.expected_account_revision
    {
        return Err(invalid("capital account scope, scale or revision mismatch"));
    }
    if order.side() == Side::Buy {
        let killed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM kill_switch WHERE account_id=?1 AND engaged=1)",
            [order.account_id()],
            |r| r.get(0),
        )?;
        if killed || !fresh(tx, order.account_id(), order.instrument_id().as_str(), now)? {
            return Err(invalid(
                "new risk requires fresh reconcile and disengaged kill",
            ));
        }
        let reservation = Reservation::new(
            ReservationClass::HardReserved,
            order.qty(),
            handoff.plan.reservation_price,
        )
        .map_err(invalid)?
        .transition(SagaState::Prepared)
        .map_err(invalid)?;
        let amount = reservation
            .hard_reserved_notional()
            .map_err(invalid)?
            .raw()
            .checked_add(handoff.plan.fee_budget.raw())
            .ok_or_else(|| invalid("reservation overflow"))?;
        if amount > cash {
            return Err(invalid("insufficient available capital"));
        }
        tx.execute(
            "INSERT INTO execution_reservations VALUES (?1,?2,?3)",
            params![
                order.intent_id(),
                json(&reservation)?,
                handoff.plan.fee_budget.raw()
            ],
        )?;
        tx.execute("INSERT INTO capital_reservations VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'HARD_RESERVED','PREPARED',?9,?10)",params![order.intent_id(),order.account_id(),handoff.plan.intents[0].strategy_id().as_str(),order.scenario_pin().scenario_id(),order.scenario_pin().scenario_revision(),amount,scale,if market=="KR" {"KRW"} else {"USD"},now,i64::MAX])?;
        tx.execute(
            "INSERT INTO pending_buys VALUES (?1,?2,?3,?1,?1,?4,?5,NULL,?6)",
            params![
                order.intent_id(),
                order.account_id(),
                order.instrument_id().as_str(),
                order.qty().raw(),
                order.qty().scale(),
                now
            ],
        )?;
        tx.execute("UPDATE execution_accounts SET cash_raw=cash_raw-?2,reserved_raw=reserved_raw+?2,revision=revision+1 WHERE account_id=?1",params![order.account_id(),amount])?;
    } else {
        // A second reduce cannot promise shares already committed to an open
        // sell. Match lot, pin, account and instrument, not only the net balance.
        let books = books(tx, order.account_id(), order.instrument_id())?;
        for intent in &handoff.plan.intents {
            if intent.side() != Side::Sell {
                continue;
            }
            let lot_id = intent.lot_id().ok_or_else(|| invalid("sell without lot"))?;
            let lot = books
                .values()
                .find_map(|b| b.lot(lot_id))
                .ok_or_else(|| invalid("sell without owned position"))?;
            if lot.management_owner() != intent.pin() || lot.qty().raw() < intent.qty().raw() {
                return Err(invalid("sell pin or quantity mismatch"));
            }
        }
        let pending:i64=tx.query_row("SELECT count(*) FROM open_orders WHERE account_id=?1 AND instrument_id=?2 AND side='SELL' AND state NOT IN ('FILLED','CANCELLED','REJECTED')",params![order.account_id(),order.instrument_id().as_str()],|r|r.get(0))?;
        if pending != 0 {
            return Err(invalid("pending sell must settle before replacement"));
        }
        tx.execute(
            "UPDATE execution_accounts SET revision=revision+1 WHERE account_id=?1",
            [order.account_id()],
        )?;
    }
    crash(fault, CrashPoint::AfterReservation)?;
    tx.execute("INSERT INTO open_orders VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'INTENT',?11,?12,NULL,?13,?13)",params![order.intent_id(),order.idempotency_key().as_str(),order.account_id(),order.instrument_id().as_str(),order.side().code(),order.kind().code(),order.qty().raw(),order.qty().scale(),order.limit_price().map(|p|p.raw()),scale,order.scenario_pin().scenario_id(),order.scenario_pin().scenario_revision(),now])?;
    crash(fault, CrashPoint::AfterIntent)
}

type Books = BTreeMap<&'static str, LotLedger>;
pub(crate) fn books(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
) -> Result<Books> {
    let mut books = BTreeMap::new();
    let mut stmt=conn.prepare("SELECT fill_id,allocator_json,price_raw,price_scale FROM execution_lot_events WHERE account_id=?1 AND instrument_id=?2 ORDER BY causal_seq")?;
    let mut rows = stmt.query(params![account, instrument.as_str()])?;
    while let Some(row) = rows.next()? {
        let id = FillId::new(row.get::<_, String>(0)?).map_err(invalid)?;
        let allocator: FillAllocator = decode(&row.get::<_, String>(1)?)?;
        let price = Price::new(row.get(2)?, row.get(3)?)?;
        apply_lots(&mut books, instrument, &allocator, &id, price)?;
    }
    Ok(books)
}
fn apply_lots(
    books: &mut Books,
    instrument: &stock_domain::instrument::InstrumentId,
    allocator: &FillAllocator,
    fill_id: &FillId,
    price: Price,
) -> Result<()> {
    for allocation in allocator
        .applied(fill_id)
        .ok_or_else(|| invalid("missing durable allocation"))?
    {
        let book = allocation
            .provenance()
            .ok_or_else(|| invalid("missing action provenance"))?
            .book;
        let ledger = books
            .entry(book.code())
            .or_insert_with(|| LotLedger::for_book(instrument.clone(), book));
        match allocation.side() {
            Side::Buy => ledger.open_lot(allocation, price),
            Side::Sell => ledger.reduce_lot(allocation, price),
        }
        .map_err(invalid)?;
    }
    Ok(())
}

pub(crate) fn runtime_event(tx: &Transaction<'_>, update: &ExecutionUpdate) -> Result<()> {
    let Some(applied) = apply_event(tx, update)? else {
        return Ok(());
    };
    let request = &applied.handoff;
    let order = &request.order;
    let mut books = books(tx, order.account_id(), order.instrument_id())?;
    for effect in &applied.effects {
        if let ExecutionEffect::SettleFill { fill_id, .. }
        | ExecutionEffect::AttributeFill { fill_id, .. } = effect
        {
            let fill = broker_fill(&applied.record, fill_id)?;
            let allocator = applied
                .allocator
                .as_ref()
                .ok_or_else(|| invalid("allocation missing"))?;
            apply_lots(
                &mut books,
                order.instrument_id(),
                allocator,
                fill_id,
                fill.price,
            )?;
            tx.execute("INSERT INTO execution_lot_events(account_id,instrument_id,fill_id,allocator_json,price_raw,price_scale) VALUES (?1,?2,?3,?4,?5,?6)",params![order.account_id(),order.instrument_id().as_str(),fill_id.as_str(),json(allocator)?,fill.price.raw(),fill.price.scale()])?;
        }
    }
    for ledger in books.values() {
        for lot in ledger.lots() {
            let pin = lot.management_owner();
            let id = format!("{}:{}", order.account_id(), lot.lot_id().as_str());
            tx.execute("INSERT INTO open_positions VALUES (?1,?2,?3,?4,?5,0,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?16) ON CONFLICT(position_id) DO UPDATE SET qty_raw=excluded.qty_raw,avg_price_raw=excluded.avg_price_raw,updated_at_ns=excluded.updated_at_ns",
                params![id,order.account_id(),request.account().market().code(),order.instrument_id().as_str(),lot.qty().raw(),lot.avg_cost().raw(),lot.avg_cost().scale(),pin.management_owner_strategy(),pin.strategy_package_id(),pin.package_hash(),pin.package_version(),pin.scenario_id(),pin.originating_scenario_revision(),pin.position_policy_version(),pin.entry_decision_id(),update.occurred_at_ns])?;
            tx.execute("INSERT INTO strategy_instance_ownership VALUES (?1,?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(lot_id) DO NOTHING",params![id,order.account_id(),order.instrument_id().as_str(),pin.management_owner_strategy(),pin.scenario_id(),pin.originating_scenario_revision(),update.occurred_at_ns])?;
        }
    }
    if order.side() == Side::Buy {
        update_reservation(tx, &applied)?;
    }
    tx.execute(
        "UPDATE open_orders SET state=?2,updated_at_ns=?3 WHERE intent_id=?1",
        params![
            order.intent_id(),
            applied.record.state().code(),
            update.occurred_at_ns
        ],
    )?;
    tx.execute(
        "DELETE FROM pending_buys WHERE intent_id=?1",
        [order.intent_id()],
    )?;
    revalue_account(tx, order.account_id())?;
    invalidate_truth(tx, order.account_id(), order.instrument_id().as_str())
}

fn update_reservation(tx: &Transaction<'_>, applied: &Applied) -> Result<()> {
    let order = &applied.handoff.order;
    let mut reservation: Reservation = decode(&tx.query_row(
        "SELECT reservation_json FROM execution_reservations WHERE intent_id=?1",
        [order.intent_id()],
        |r| r.get::<_, String>(0),
    )?)?;
    let record = &applied.record;
    use stock_domain::execution::OrderState as S;
    let named = record.fills().total_qty_raw().map_err(invalid)?;
    let locked = record
        .remaining()
        .raw()
        .checked_add(record.unattributed_filled().raw())
        .ok_or_else(|| invalid("reservation overflow"))?;
    if matches!(record.state(), S::UnknownRecovery) || record.unattributed_filled().raw() > 0 {
        if reservation.saga() == SagaState::Prepared {
            reservation = reservation
                .transition(SagaState::Submitting)
                .map_err(invalid)?;
        }
        if !matches!(
            reservation.saga(),
            SagaState::Unknown | SagaState::RecoveryLock
        ) {
            reservation = reservation
                .transition(SagaState::Unknown)
                .map_err(invalid)?;
        }
        if reservation.saga() == SagaState::Unknown {
            reservation = reservation
                .transition(SagaState::RecoveryLock)
                .map_err(invalid)?;
        }
        reservation = reservation
            .retain_locked(Qty::new(locked, 0)?, Qty::new(named, 0)?)
            .map_err(invalid)?;
    } else if matches!(
        reservation.saga(),
        SagaState::Unknown | SagaState::RecoveryLock
    ) {
        if reservation.saga() == SagaState::Unknown {
            reservation = reservation
                .transition(SagaState::RecoveryLock)
                .map_err(invalid)?;
        }
        reservation = reservation
            .settle(record.remaining(), Qty::new(named, 0)?)
            .map_err(invalid)?;
    } else {
        if record.state() == S::Submitted && reservation.saga() == SagaState::Prepared {
            reservation = reservation
                .transition(SagaState::Submitting)
                .map_err(invalid)?;
        }
        if record.state() == S::Ack && reservation.saga() == SagaState::Submitting {
            reservation = reservation
                .transition(SagaState::BrokerAck)
                .map_err(invalid)?;
        }
        let delta = named - reservation.committed_qty().raw();
        if delta > 0 {
            reservation = reservation
                .commit_filled(Qty::new(delta, 0)?)
                .map_err(invalid)?;
        }
        let release = reservation.reserved_qty().raw() - locked;
        if release > 0 {
            reservation = reservation
                .release_remainder(Qty::new(release, 0)?)
                .map_err(invalid)?;
        }
    }
    let fee = if record.state().is_terminal() && record.unattributed_filled().raw() == 0 {
        0
    } else {
        applied.handoff.plan.fee_budget.raw()
    };
    let amount = reservation
        .hard_reserved_notional()
        .map_err(invalid)?
        .raw()
        .checked_add(fee)
        .ok_or_else(|| invalid("reservation overflow"))?;
    tx.execute("UPDATE execution_reservations SET reservation_json=?2,fee_reserved_raw=?3 WHERE intent_id=?1",params![order.intent_id(),json(&reservation)?,fee])?;
    tx.execute(
        "UPDATE capital_reservations SET amount_raw=?2,state=?3 WHERE reservation_id=?1",
        params![order.intent_id(), amount, reservation.saga().code()],
    )?;
    Ok(())
}

fn revalue_account(tx: &Transaction<'_>, account: &str) -> Result<()> {
    let mut deployed = 0_i64;
    let mut fees = 0_i64;
    let mut pnl = 0_i64;
    let mut stmt =
        tx.prepare("SELECT DISTINCT instrument_id FROM execution_intents WHERE account_id=?1")?;
    let instruments = stmt
        .query_map([account], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for instrument in instruments {
        for ledger in books(
            tx,
            account,
            &stock_domain::instrument::InstrumentId::new(instrument)?,
        )?
        .values()
        {
            for lot in ledger.lots() {
                deployed = deployed
                    .checked_add(lot.cost_basis().raw())
                    .ok_or_else(|| invalid("deployed overflow"))?;
                fees = fees
                    .checked_add(lot.accrued_fee().raw())
                    .ok_or_else(|| invalid("fee overflow"))?;
                // Lot realized P&L is net of fees; account keeps fees separately.
                pnl = pnl
                    .checked_add(lot.realized_pnl().raw())
                    .ok_or_else(|| invalid("pnl overflow"))?;
            }
        }
    }
    let reserved:i64=tx.query_row("SELECT COALESCE(sum(amount_raw),0) FROM capital_reservations WHERE account_id=?1 AND state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')",[account],|r|r.get(0))?;
    tx.execute("UPDATE execution_accounts SET cash_raw=opening_raw+?4-?2-?3-?5,deployed_raw=?2,reserved_raw=?3,realized_pnl_raw=?4,fees_raw=?5,revision=revision+1 WHERE account_id=?1",params![account,deployed,reserved,pnl,fees])?;
    Ok(())
}

pub(crate) fn runtime_truth(
    tx: &Transaction<'_>,
    observation: &ReconcileObservation,
    now: i64,
) -> Result<()> {
    validate_truth(observation, now)?;
    let local:i64=tx.query_row("SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1 AND instrument_id=?2",params![observation.account_id,observation.instrument_id.as_str()],|r|r.get(0))?;
    let mut matched = observation.scope != ObservationScope::Partial
        && observation
            .position_qty
            .is_some_and(|q| q.scale() == 0 && q.raw() == local);
    let mut stmt = tx.prepare(
        "SELECT intent_id FROM execution_intents WHERE account_id=?1 AND instrument_id=?2",
    )?;
    let ids = stmt
        .query_map(
            params![observation.account_id, observation.instrument_id.as_str()],
            |r| r.get::<_, String>(0),
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for id in &ids {
        let (_, record) = load(tx, id)?;
        matched &= record.unattributed_filled().raw() == 0
            && record.pending_attribution().is_empty()
            && record.state() != stock_domain::execution::OrderState::UnknownRecovery;
        if !matches!(
            record.state(),
            stock_domain::execution::OrderState::Intent
                | stock_domain::execution::OrderState::Preflight
        ) {
            let present = observation.orders.iter().any(|o| {
                o.intent_id == *id
                    && Some(&o.broker_order_id) == record.order_id()
                    && o.cumulative_filled == record.cumulative_filled()
                    && o.state == record.state()
                    && o.cancelled == record.cancelled()
            });
            // Same rule as execd: a sealed order is expected to be absent from an
            // open-order listing and only from that listing.
            let sealed = record.state().is_terminal()
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty();
            matched &= present || (sealed && observation.scope == ObservationScope::OpenOrders);
        }
    }
    matched &= observation
        .orders
        .iter()
        .all(|o| ids.contains(&o.intent_id));
    store_truth(tx, observation, matched)
}
