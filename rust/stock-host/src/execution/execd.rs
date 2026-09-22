use super::*;
use rusqlite::{OptionalExtension, Transaction, params};
use stock_domain::execution::OrderState;
use stock_execution::{ExecutionEffect, ExpectedOrder, LagBudget, ReconcileAction, classify};

pub(crate) fn accept(tx: &Transaction<'_>, request: &IntentHandoff, now: i64) -> Result<()> {
    if !insert_intent(tx, request, now)? {
        return Ok(());
    }
    let order = &request.order;
    tx.execute("INSERT INTO orders VALUES (?1,NULL,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,0,'INTENT',?12,?13,?14,NULL,NULL,?15)",params![order.intent_id(),order.idempotency_key().as_str(),order.account_id(),request.account().market().code(),order.instrument_id().as_str(),order.side().code(),order.kind().code(),order.qty().raw(),order.qty().scale(),order.limit_price().map(|p|p.raw()),request.plan.reservation_price.scale(),request.mode.code(),order.scenario_pin().scenario_id(),order.scenario_pin().scenario_revision(),now])?;
    tx.execute("INSERT INTO idempotency_keys(idempotency_key,scope,request_hash,order_id,outcome,created_at_ns) VALUES (?1,'ORDER',?2,?3,'INTENT',?4)",params![order.idempotency_key().as_str(),digest(request)?,order.intent_id(),now])?;
    Ok(())
}

pub(crate) fn execd_event(tx: &Transaction<'_>, update: &ExecutionUpdate) -> Result<()> {
    let Some(applied) = apply_event(tx, update)? else {
        return Ok(());
    };
    let order = &applied.handoff.order;
    let record = &applied.record;
    tx.execute("UPDATE orders SET broker_order_id=?2,state=?3,filled_qty_raw=?4,submitted_at_ns=CASE WHEN submitted_at_ns IS NULL AND ?2 IS NOT NULL THEN ?5 ELSE submitted_at_ns END,updated_at_ns=?5 WHERE order_id=?1",params![order.intent_id(),record.order_id().map(|id|id.as_str()),record.state().code(),record.cumulative_filled().raw(),update.occurred_at_ns])?;
    tx.execute("UPDATE idempotency_keys SET outcome=?2,settled_at_ns=CASE WHEN ?3 THEN ?4 ELSE NULL END WHERE idempotency_key=?1",params![order.idempotency_key().as_str(),record.state().code(),record.state().is_terminal(),update.occurred_at_ns])?;
    if let OrderEvent::Fill {
        fill_id,
        qty,
        price,
        fee,
    } = &update.event
    {
        persist_fill(
            tx,
            &applied.handoff,
            &ObservedFill {
                fill_id: fill_id.clone(),
                qty: *qty,
                price: *price,
                fee: *fee,
            },
            update.occurred_at_ns,
            record.fills().contains(fill_id),
        )?;
    }
    for effect in &applied.effects {
        match effect {
            ExecutionEffect::RequestReconcile { reason } => {
                finding(
                    tx,
                    &update.event_id,
                    &applied.handoff,
                    record,
                    None,
                    "RECOVERING",
                    reason,
                    update.occurred_at_ns,
                    false,
                )?;
            }
            ExecutionEffect::AttributeFill { fill_id, .. } => {
                tx.execute("UPDATE fills SET attribution='ORDER_ID' WHERE account_id=?1 AND broker_fill_id=?2",params![order.account_id(),fill_id.as_str()])?;
            }
            _ => {}
        }
    }
    invalidate_truth(tx, order.account_id(), order.instrument_id().as_str())
}

pub(crate) fn persist_fill(
    tx: &Transaction<'_>,
    request: &IntentHandoff,
    fill: &ObservedFill,
    at: i64,
    attributed: bool,
) -> Result<()> {
    stock_execution::FillFacts::new(request.order.side(), fill.qty, fill.price, fill.fee)
        .map_err(|e| invalid(stock_execution::ExecutionError::from(e)))?;
    let old:Option<(String,i64,i64,i64,u8,u8,u8)>=tx.query_row("SELECT order_id,qty_raw,price_raw,fee_raw,qty_scale,price_scale,fee_scale FROM fills WHERE account_id=?1 AND broker_fill_id=?2",params![request.order.account_id(),fill.fill_id.as_str()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).optional()?;
    if let Some(old) = old {
        if old
            != (
                request.order.intent_id().into(),
                fill.qty.raw(),
                fill.price.raw(),
                fill.fee.raw(),
                fill.qty.scale(),
                fill.price.scale(),
                fill.fee.scale(),
            )
        {
            return Err(invalid("broker fill identity conflicts with durable facts"));
        }
        return Ok(());
    }
    tx.execute(
        "INSERT INTO fills VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?14)",
        params![
            digest(&(request.order.account_id(), fill.fill_id.as_str()))?,
            request.order.intent_id(),
            fill.fill_id.as_str(),
            request.order.account_id(),
            request.order.instrument_id().as_str(),
            request.order.side().code(),
            fill.qty.raw(),
            fill.qty.scale(),
            fill.price.raw(),
            fill.price.scale(),
            fill.fee.raw(),
            fill.fee.scale(),
            if attributed {
                "ORDER_ID"
            } else {
                "UNKNOWN_RECONCILED"
            },
            at
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finding(
    tx: &Transaction<'_>,
    id: &str,
    request: &IntentHandoff,
    record: &OrderRecord,
    observed: Option<&ObservedOrder>,
    state: &str,
    detail: &str,
    at: i64,
    resolved: bool,
) -> Result<()> {
    tx.execute(
        "INSERT INTO execution_reconcile VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            id,
            request.order.account_id(),
            request.order.instrument_id().as_str(),
            request.order.intent_id(),
            state,
            json(record)?,
            json(&observed)?,
            detail,
            at,
            if resolved { Some(at) } else { None }
        ],
    )?;
    Ok(())
}

/// Missing broker orders go through the canonical classifier. Even an expired
/// query budget never creates a new order or releases capital.
pub(crate) fn missing_order(
    tx: &Transaction<'_>,
    request: &IntentHandoff,
    record: &OrderRecord,
    observation: &ReconcileObservation,
) -> Result<()> {
    let expected = ExpectedOrder::from_record(
        record,
        request.plan.intent_revision,
        observation.observed_at_ns,
    )
    .map_err(invalid)?;
    let result = classify(
        Some(&expected),
        None,
        LagBudget {
            now_ns: observation.observed_at_ns,
            query_attempts: 1,
            max_query_attempts: 1,
            max_missing_lag_ns: 0,
        },
    )
    .map_err(invalid)?;
    if result
        .actions
        .iter()
        .any(|a| matches!(a, ReconcileAction::Freeze))
        || record.state() == OrderState::UnknownRecovery
    {
        finding(
            tx,
            &format!(
                "{}:{}",
                observation.observation_id,
                request.order.intent_id()
            ),
            request,
            record,
            None,
            result.state.code(),
            &result.evidence.detail,
            observation.observed_at_ns,
            false,
        )?;
    }
    Ok(())
}
