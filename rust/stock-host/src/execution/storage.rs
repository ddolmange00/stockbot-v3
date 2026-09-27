use std::collections::BTreeMap;

use super::*;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use stock_execution::{
    AllocationRule, Arm, BrokerFill, ExecutionEffect, FillAllocator, OrderRecord,
    ShadowTradeResult, reduce_order,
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

/// Writes the `IMP-80` §13 three-arm result set for one intent — once, in the
/// transaction of the execution event that sealed the order.
///
/// All three rows commit in the caller's one transaction: a triple missing an arm
/// is not a three-arm result, and a crash between two `INSERT`s must leave none
/// rather than a headline with no counterfactual beside it.
///
/// `execution_shadow_results` is append-only, so a second write is resolved by
/// comparison, not by an `UPDATE`: byte-identical rows are kept and a differing
/// triple is refused. That is the same rule the would-submit payload follows,
/// and for the same reason — the adapter is deterministic, so a second answer for
/// one order's life means the evidence underneath it moved.
pub(crate) fn insert_shadow_results(
    tx: &Transaction<'_>,
    intent_id: &str,
    arms: &ArmResults,
    payload_hash: &str,
) -> Result<()> {
    if arms.intent_id() != intent_id {
        return Err(invalid("shadow result set belongs to another intent"));
    }
    for result in arms.all() {
        let body = json(result)?;
        let previous: Option<(String, i64, String)> = tx
            .query_row(
                "SELECT result_json,simulated_at_ns,market_path_hash \
                 FROM execution_shadow_results WHERE intent_id=?1 AND arm=?2",
                params![intent_id, result.arm().code()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((stored, at_ns, path_hash)) = previous {
            if stored != body
                || at_ns != arms.simulated_at_ns()
                || path_hash != arms.market_path_hash()
            {
                return Err(invalid("shadow arm result changed on re-drive"));
            }
            continue;
        }
        tx.execute(
            "INSERT INTO execution_shadow_results \
               (intent_id,arm,headline,decision_id,fill_model_version,cost_model_version,\
                filled_qty_raw,avg_fill_raw,price_scale,fees_raw,pnl_raw,mfe_raw,mae_raw,\
                money_scale,precision_tier,result_json,simulated_at_ns,market_path_hash,\
                payload_hash) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            params![
                intent_id,
                result.arm().code(),
                i64::from(result.arm() == arms.headline().arm()),
                result.decision_id(),
                result.fill_model_version(),
                result.cost_model_version(),
                result.filled_qty().raw(),
                result.avg_fill().map(|price| price.raw()),
                result.avg_fill().map(|price| i64::from(price.scale())),
                result.fees().raw(),
                result.pnl().raw(),
                result.mfe().raw(),
                result.mae().raw(),
                i64::from(result.fees().scale()),
                result.precision_tier().code(),
                body,
                arms.simulated_at_ns(),
                arms.market_path_hash(),
                payload_hash,
            ],
        )?;
    }
    Ok(())
}

/// Every durable three-arm result of a sealed order this file holds, in intent
/// order.
///
/// The rows are the authority; an adapter's in-memory triple is a projection that
/// a restart drops. A triple is written when its order seals, so only a sealed
/// order's rows are read back — a row beside an order still working was not
/// priced on the order's whole life. Each intent must present all three arms at
/// one instant and one tape digest, and a set that does not is a refusal rather
/// than a partial answer: two arms of a triple cannot be compared to each
/// other's costs.
pub(crate) fn shadow_results(conn: &Connection) -> Result<Vec<ArmResults>> {
    let mut stmt = conn.prepare(
        "SELECT r.intent_id,r.arm,r.result_json,r.simulated_at_ns,r.market_path_hash \
         FROM execution_shadow_results r JOIN orders o ON o.order_id=r.intent_id \
         WHERE o.state IN ('FILLED','CANCELLED','REJECTED') ORDER BY r.intent_id",
    )?;
    let mut grouped: BTreeMap<String, BTreeMap<String, (String, i64, String)>> = BTreeMap::new();
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    for row in rows {
        let (intent_id, arm, body, at_ns, path_hash) = row?;
        grouped
            .entry(intent_id)
            .or_default()
            .insert(arm, (body, at_ns, path_hash));
    }

    let mut sets = Vec::with_capacity(grouped.len());
    for (intent_id, rows) in grouped {
        let mut triple = Vec::with_capacity(Arm::ALL.len());
        let mut evidence: Option<(i64, String)> = None;
        for arm in Arm::ALL {
            let (body, at_ns, path_hash) = rows
                .get(arm.code())
                .ok_or_else(|| invalid(format!("{intent_id} has no {} arm result", arm.code())))?;
            match &evidence {
                None => evidence = Some((*at_ns, path_hash.clone())),
                Some((seen_ns, seen_hash)) => {
                    if seen_ns != at_ns || seen_hash != path_hash {
                        return Err(invalid(format!(
                            "{intent_id} arms were priced on different evidence"
                        )));
                    }
                }
            }
            triple.push(decode::<ShadowTradeResult>(body)?);
        }
        let triple: [ShadowTradeResult; 3] = triple
            .try_into()
            .map_err(|_| invalid("a shadow result set must carry all three arms"))?;
        let (at_ns, path_hash) =
            evidence.ok_or_else(|| invalid("a shadow result set carries no evidence"))?;
        sets.push(ArmResults::restore(triple, at_ns, path_hash)?);
    }
    Ok(sets)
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

/// Whether execd's truth for `observation`'s pair is `MATCHED` on an answer
/// the broker now gives again: the same account, instrument, scope, position
/// and orders, only the observation's name and instants moved. Stored
/// evidence that no longer reads as an observation is no repeat.
pub(crate) fn repeats_matched_truth(
    conn: &Connection,
    observation: &ReconcileObservation,
) -> Result<bool> {
    let stored: Option<(String, String)> = conn
        .query_row(
            "SELECT state,evidence_json FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
            params![observation.account_id, observation.instrument_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((state, evidence)) = stored else {
        return Ok(false);
    };
    if state != "MATCHED" {
        return Ok(false);
    }
    let Ok(prior) = serde_json::from_str::<ReconcileObservation>(&evidence) else {
        return Ok(false);
    };
    Ok(prior.account_id == observation.account_id
        && prior.instrument_id == observation.instrument_id
        && prior.scope == observation.scope
        && prior.position_qty == observation.position_qty
        && prior.orders == observation.orders)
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
