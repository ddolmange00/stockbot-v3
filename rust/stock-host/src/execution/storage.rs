use super::*;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use stock_execution::{
    AllocationRule, BrokerFill, ExecutionEffect, FillAllocator, OrderRecord, reduce_order,
};
use stock_position::{FillId, OrderId};

pub(crate) fn insert_intent(
    tx: &Transaction<'_>,
    request: &IntentHandoff,
    now: i64,
) -> Result<bool> {
    request.validate()?;
    let body = json(request)?;
    let old: Option<String> = tx
        .query_row(
            "SELECT request_json FROM execution_intents WHERE intent_id=?1",
            [request.order.intent_id()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = old {
        if old != body {
            return Err(invalid("intent identity reused with different request"));
        }
        return Ok(false);
    }
    let record = OrderRecord::new(request.order.clone()).map_err(invalid)?;
    tx.execute(
        "INSERT INTO execution_intents VALUES (?1,?2,?3,?4,?5,NULL,?6)",
        params![
            request.order.intent_id(),
            request.order.account_id(),
            request.order.instrument_id().as_str(),
            body,
            json(&record)?,
            now
        ],
    )?;
    Ok(true)
}

pub(crate) fn allocator(
    conn: &Connection,
    request: &IntentHandoff,
    record: &OrderRecord,
) -> Result<Option<FillAllocator>> {
    let saved: Option<String> = conn.query_row(
        "SELECT allocator_json FROM execution_intents WHERE intent_id=?1",
        [request.order.intent_id()],
        |r| r.get(0),
    )?;
    if let Some(saved) = saved {
        return Ok(Some(decode(&saved)?));
    }
    let Some(order_id) = record.order_id() else {
        return Ok(None);
    };
    let first = &request.plan.intents[0];
    let net = net_intents(
        first.account(),
        first.instrument_id(),
        &request.plan.intents,
    )
    .map_err(invalid)?;
    Ok(Some(
        FillAllocator::new(net.executed_allocation(), order_id.clone()).map_err(invalid)?,
    ))
}

pub(crate) struct Applied {
    pub handoff: IntentHandoff,
    pub record: OrderRecord,
    pub allocator: Option<FillAllocator>,
    pub effects: Vec<ExecutionEffect>,
}

pub(crate) fn apply_event(
    tx: &Transaction<'_>,
    update: &ExecutionUpdate,
) -> Result<Option<Applied>> {
    if update.event_id.trim().is_empty() || update.occurred_at_ns < 0 {
        return Err(invalid("invalid execution event identity/time"));
    }
    let body = json(update)?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT event_json FROM execution_events WHERE event_id=?1",
            [&update.event_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(previous) = previous {
        if previous != body {
            return Err(invalid("execution event id conflict"));
        }
        return Ok(None);
    }
    let (request, record) = load(tx, &update.intent_id)?;
    if record.revision() != update.expected_revision {
        return Err(invalid("execution revision conflict"));
    }
    let next = reduce_order(&record, &update.event).map_err(invalid)?;
    let mut allocator = allocator(tx, &request, &next.next)?;
    for effect in &next.effects {
        let fill_id = match effect {
            ExecutionEffect::SettleFill { fill_id, .. }
            | ExecutionEffect::AttributeFill { fill_id, .. } => fill_id,
            _ => continue,
        };
        let fill = broker_fill(&next.next, fill_id)?;
        allocator
            .as_mut()
            .ok_or_else(|| invalid("fill before order identity"))?
            .allocate(&fill, request.order.limit_price(), AllocationRule::ProRata)
            .map_err(invalid)?;
    }
    tx.execute("INSERT INTO execution_events(event_id,intent_id,event_json,occurred_at_ns) VALUES (?1,?2,?3,?4)",
        params![update.event_id,update.intent_id,body,update.occurred_at_ns])?;
    tx.execute("UPDATE execution_intents SET record_json=?2,allocator_json=?3,updated_at_ns=?4 WHERE intent_id=?1",
        params![update.intent_id,json(&next.next)?,allocator.as_ref().map(json).transpose()?,update.occurred_at_ns])?;
    Ok(Some(Applied {
        handoff: request,
        record: next.next,
        allocator,
        effects: next.effects,
    }))
}

pub(crate) fn broker_fill(record: &OrderRecord, id: &FillId) -> Result<BrokerFill> {
    let facts = record
        .fills()
        .get(id)
        .ok_or_else(|| invalid("missing fill facts"))?;
    Ok(BrokerFill {
        fill_id: id.clone(),
        order_id: record
            .order_id()
            .cloned()
            .ok_or_else(|| invalid("missing broker order id"))?,
        side: facts.side(),
        qty: facts.qty(),
        price: facts.price(),
        fee: facts.fee().ok_or_else(|| invalid("unknown fill fee"))?,
    })
}

pub(crate) fn assigned_id(request: &IntentHandoff) -> Result<OrderId> {
    // Counterfactual adapter identity, explicitly never a real broker id.
    OrderId::new(format!("sim:{}", request.order.idempotency_key().as_str())).map_err(invalid)
}

pub(crate) fn validate_truth(observation: &ReconcileObservation, now: i64) -> Result<()> {
    if observation.observation_id.trim().is_empty()
        || observation.account_id.trim().is_empty()
        || observation.observed_at_ns < 0
        || observation.observed_at_ns > now
        || observation.valid_until_ns < observation.observed_at_ns
        || observation.orders.len() > 64
        || observation.orders.iter().any(|o| o.fills.len() > 4096)
    {
        return Err(invalid("invalid reconcile evidence"));
    }
    Ok(())
}

pub(crate) fn store_truth(
    tx: &Transaction<'_>,
    observation: &ReconcileObservation,
    matched: bool,
) -> Result<()> {
    let old: Option<(i64,String,String)> = tx.query_row("SELECT observed_at_ns,observation_id,evidence_json FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
        params![observation.account_id,observation.instrument_id.as_str()],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let body = json(observation)?;
    if let Some((at, id, previous)) = old {
        if id == observation.observation_id && previous != body {
            return Err(invalid("reconcile identity conflict"));
        }
        if at > observation.observed_at_ns {
            return Err(invalid("stale reconcile cannot overwrite truth"));
        }
    }
    tx.execute("INSERT INTO execution_truth VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(account_id,instrument_id) DO UPDATE SET observation_id=excluded.observation_id,state=excluded.state,observed_at_ns=excluded.observed_at_ns,valid_until_ns=excluded.valid_until_ns,evidence_json=excluded.evidence_json",
        params![observation.account_id,observation.instrument_id.as_str(),observation.observation_id,
            if matched {"MATCHED"} else {"DIVERGED_UNKNOWN"},observation.observed_at_ns,observation.valid_until_ns,body])?;
    Ok(())
}

pub(crate) fn invalidate_truth(
    tx: &Transaction<'_>,
    account: &str,
    instrument: &str,
) -> Result<()> {
    tx.execute(
        "UPDATE execution_truth SET state='RECOVERING' WHERE account_id=?1 AND instrument_id=?2",
        params![account, instrument],
    )?;
    Ok(())
}
