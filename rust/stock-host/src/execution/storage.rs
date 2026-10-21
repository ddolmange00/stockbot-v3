use std::collections::BTreeMap;

use super::*;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use stock_domain::numeric::{Money, Price, Qty};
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
    /// The fills that move lots, in effect order, each with the price it moves
    /// them at ([`lot_fills`]).
    pub lot_fills: Vec<(FillId, Price)>,
}

/// One share enters a lot exactly once (IN-0053, lead D1/D2 2026-10-21):
///
/// | effect | lots |
/// |---|---|
/// | `SettleFill` | the named fill, at its own price |
/// | `UnattributedFill` | the order's unnamed step ([`unnamed_step`]): a broker row that names this order counted shares no fill id named, and they are this order's (`STRATEGY.md` §14 attributes by broker order id) |
/// | `AttributeFill` | none — a fill id now names shares a step already booked; provenance only |
///
/// Before 2026-10-21 the unnamed step booked nothing and `AttributeFill`
/// opened the lot instead, so shares a broker row alone counted (the KIS
/// paper daily-order restatement, which never names a fill) had no lot at
/// all: no protective sell could be admitted against them.
fn lot_fill(
    request: &IntentHandoff,
    before: &OrderRecord,
    after: &OrderRecord,
    effect: &ExecutionEffect,
) -> Result<Option<BrokerFill>> {
    match effect {
        ExecutionEffect::SettleFill { fill_id, .. } => Ok(Some(broker_fill(after, fill_id)?)),
        ExecutionEffect::UnattributedFill { qty } => unnamed_step(request, before, after, *qty),
        _ => Ok(None),
    }
}

/// The unnamed step `qty` that brought `after`'s cumulative up from
/// `before`'s, as a [`BrokerFill`] under its deterministic id
/// ([`stock_execution::unnamed_fill_id`]): `None` while the order has no
/// broker id (nothing names it, so nothing attributes it — the pair's truth
/// stays divergent and says so).
///
/// * price — the step's own cost from the broker's average: the order's
///   notional after the step less the one before (`adopt_broker_average`
///   states `avg × cumulative`), over the step's shares, rounded **against**
///   the account (up for a buy, down for a sell). Without both notionals —
///   an answer with no average — the order's own bound: its limit, else the
///   plan's reservation price. A bound, not a fill price; the step's id says
///   it is unnamed.
/// * fee — the plan's fee budget, pro rata over the order's cumulative
///   ([`budget_fee`]): the broker states no fee for a row's cumulative.
pub(crate) fn unnamed_step(
    request: &IntentHandoff,
    before: &OrderRecord,
    after: &OrderRecord,
    qty: Qty,
) -> Result<Option<BrokerFill>> {
    let Some(order_id) = after.order_id().cloned() else {
        return Ok(None);
    };
    if qty.scale() != 0 || qty.raw() <= 0 {
        return Err(invalid("an unnamed step must be whole, positive shares"));
    }
    let cumulative = after.cumulative_filled();
    let fill_id = stock_execution::unnamed_fill_id(&order_id, cumulative).map_err(invalid)?;
    let before_notional = if before.cumulative_filled().raw() == 0 {
        Some(0)
    } else {
        before.filled_notional().map(|money| money.raw())
    };
    let side = request.order.side();
    let price = step_price(
        request,
        before_notional,
        after.filled_notional(),
        qty.raw(),
        side,
    )?;
    let fee = budget_fee(request, cumulative.raw() - qty.raw(), cumulative.raw())?;
    Ok(Some(BrokerFill {
        fill_id,
        order_id,
        side,
        qty,
        price,
        fee,
    }))
}

/// A step's per-share price from the notional it added (module rule in
/// [`unnamed_step`]), or the order's bound.
pub(crate) fn step_price(
    request: &IntentHandoff,
    before: Option<i64>,
    after: Option<Money>,
    qty: i64,
    side: stock_position::Side,
) -> Result<Price> {
    let scale = request.plan.reservation_price.scale();
    if let (Some(before), Some(after)) = (before, after)
        && after.scale() == scale
        && let Some(added) = after.raw().checked_sub(before)
        && added > 0
    {
        let per_share = match side {
            stock_position::Side::Buy => (added + qty - 1) / qty,
            stock_position::Side::Sell => added / qty,
        };
        if per_share > 0 {
            return Price::new(per_share, scale);
        }
    }
    Ok(request
        .order
        .limit_price()
        .unwrap_or(request.plan.reservation_price))
}

/// The plan's fee budget for the order's shares `from..to` of its
/// cumulative: `ceil(budget × to / qty) − ceil(budget × from / qty)`, so the
/// steps of one order sum to at most the budget and never drift.
pub(crate) fn budget_fee(request: &IntentHandoff, from: i64, to: i64) -> Result<Money> {
    let budget = request.plan.fee_budget;
    let total = i128::from(request.order.qty().raw());
    if total <= 0 || from < 0 || to < from || i128::from(to) > total {
        return Err(invalid("an unnamed step outside its order"));
    }
    let at = |shares: i64| -> i128 {
        let scaled = i128::from(budget.raw()) * i128::from(shares);
        (scaled + total - 1) / total
    };
    let fee = i64::try_from(at(to) - at(from)).map_err(|_| invalid("fee overflow"))?;
    Money::new(fee, budget.scale())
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
    let mut lot_fills = Vec::new();
    for effect in &next.effects {
        let Some(fill) = lot_fill(&request, &record, &next.next, effect)? else {
            continue;
        };
        allocator
            .as_mut()
            .ok_or_else(|| invalid("fill before order identity"))?
            .allocate(&fill, request.order.limit_price(), AllocationRule::ProRata)
            .map_err(invalid)?;
        lot_fills.push((fill.fill_id, fill.price));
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
        lot_fills,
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

// ───────────────────────────── the paper send ledger (`execution_broker_submits`)

/// One row of `execution_broker_submits` (execution.sqlite generation 8, the
/// live venue since 9): the one send attempt of one `PAPER` or live intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerAttempt {
    /// The intent the attempt sent.
    pub intent_id: String,
    /// The internal account label (never the broker account number).
    pub account_id: String,
    /// The venue (`KIS_PAPER`, or the live `TOSS`).
    pub venue: String,
    /// sha256 of the masked would-submit payload — the same hash
    /// `execution_would_submits.payload_hash` holds.
    pub payload_hash: String,
    /// When the attempt was recorded, before the request left the process.
    pub attempt_at_ns: i64,
    /// `PENDING`, `ACCEPTED`, `REJECTED` or `UNKNOWN`.
    pub outcome: String,
    /// The broker's order identity, once known.
    pub broker_order_id: Option<String>,
    /// The broker's (or execd's) code for the outcome.
    pub msg_cd: Option<String>,
    /// The broker's message, bounded, without account identity (every run
    /// of eight or more digits masked, [`mask_digit_runs`]).
    pub msg: Option<String>,
    /// When the outcome was recorded; `None` while `PENDING`.
    pub resolved_at_ns: Option<i64>,
    /// The branch the broker forwarded the order to (`KRX_FWDG_ORD_ORGNO`),
    /// when the answer that named the order stated it — what a cancel after
    /// a restart names.
    pub broker_org_no: Option<String>,
}

const ATTEMPT_COLUMNS: &str = "intent_id,account_id,venue,payload_hash,attempt_at_ns,outcome,\
     broker_order_id,msg_cd,msg,resolved_at_ns,broker_org_no";

fn attempt_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BrokerAttempt> {
    Ok(BrokerAttempt {
        intent_id: r.get(0)?,
        account_id: r.get(1)?,
        venue: r.get(2)?,
        payload_hash: r.get(3)?,
        attempt_at_ns: r.get(4)?,
        outcome: r.get(5)?,
        broker_order_id: r.get(6)?,
        msg_cd: r.get(7)?,
        msg: r.get(8)?,
        resolved_at_ns: r.get(9)?,
        broker_org_no: r.get(10)?,
    })
}

/// The instant `intent_id`'s order left for the venue, by its execution journal: the
/// `occurred_at_ns` of its first `Submitted` (the broker named it) or `Unknown` (the send may
/// have left: an ambiguous answer, a send whose answer was never recorded) event; `None` while no
/// event says it left (not sent, withdrawn unsent, refused, or not sent yet).
///
/// The one definition of a live `BUY`'s send instant for the daily new-risk cap (G3 8th A-2,
/// carry-over 4): the runtime's `live_new_risk_today` reads it on `runtime.sqlite`, the Toss
/// venue's seat on `execution.sqlite` — both journals hold the same events with the same
/// instants (execd writes each, the runtime receives each as it was) — and the venue's own
/// tally at its send counts the same instant (the send's `now`, the instant that send's
/// `Submitted` / `Unknown` event is stamped at).
pub(crate) fn sent_at(conn: &Connection, intent_id: &str) -> Result<Option<i64>> {
    let mut stmt = conn.prepare(
        "SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq",
    )?;
    let bodies = stmt
        .query_map([intent_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for body in bodies {
        let update: ExecutionUpdate = decode(&body)?;
        if matches!(
            update.event,
            OrderEvent::Submitted { .. } | OrderEvent::Unknown { .. }
        ) {
            return Ok(Some(update.occurred_at_ns));
        }
    }
    Ok(None)
}

/// The send attempt of `intent_id`, when one was recorded.
pub(crate) fn broker_attempt(conn: &Connection, intent_id: &str) -> Result<Option<BrokerAttempt>> {
    Ok(conn
        .query_row(
            &format!("SELECT {ATTEMPT_COLUMNS} FROM execution_broker_submits WHERE intent_id=?1"),
            [intent_id],
            attempt_row,
        )
        .optional()?)
}

/// Every attempt of `account_id` whose outcome is `PENDING` or `UNKNOWN`, in
/// attempt order — what reconciliation still has to name.
pub(crate) fn open_broker_attempts(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<BrokerAttempt>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {ATTEMPT_COLUMNS} FROM execution_broker_submits \
         WHERE account_id=?1 AND outcome IN ('PENDING','UNKNOWN') ORDER BY attempt_at_ns, intent_id"
    ))?;
    let rows = stmt
        .query_map([account_id], attempt_row)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Why a `PAPER` or live intent with no send attempt on file cannot record one
/// now: its would-submit row is missing, was written in another mode than the
/// intent's (`mode`, its `ExecutionMode` code), already counts a send, or holds
/// another payload than `payload_hash`. `None` when the attempt may be
/// recorded.
///
/// Judged before the write, so the refusal is the intent's alone (it is
/// `REJECTED` with this code, nothing having left the process) rather than a
/// failed transaction that fences execd. [`insert_broker_pending`] keeps the
/// same guard inside its transaction.
pub(crate) fn pending_refusal(
    conn: &Connection,
    intent_id: &str,
    payload_hash: &str,
    mode: &str,
) -> Result<Option<&'static str>> {
    let row: Option<(String, i64, String)> = conn
        .query_row(
            "SELECT mode, real_submit_count, payload_hash FROM execution_would_submits \
             WHERE intent_id=?1",
            [intent_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match row {
        None => Some("WOULD_SUBMIT_MISSING"),
        Some((held, _, _)) if held != mode && mode == "PAPER" => Some("WOULD_SUBMIT_NOT_PAPER"),
        Some((held, _, _)) if held != mode => Some("WOULD_SUBMIT_NOT_LIVE"),
        Some((_, count, _)) if count != 0 => Some("WOULD_SUBMIT_ALREADY_COUNTED"),
        Some((_, _, hash)) if hash != payload_hash => Some("WOULD_SUBMIT_PAYLOAD_CHANGED"),
        Some(_) => None,
    })
}

/// `text` with every run of eight or more ASCII digits masked, digit for
/// digit (`stock_broker_kis::error::mask_digit_runs`): what execd writes of a
/// broker's free-text message, so an account number the broker echoed never
/// lands in a file.
pub fn mask_digit_runs(text: &str) -> String {
    stock_broker_kis::error::mask_digit_runs(text)
}

/// Records the attempt `PENDING` before the request leaves the process, and
/// counts the send on the would-submit row (written in the intent's `mode`,
/// its `ExecutionMode` code) in the same transaction: from this commit on, a
/// restart that finds the row does not know whether the broker took the order
/// and never sends it again.
pub(crate) fn insert_broker_pending(
    tx: &Transaction<'_>,
    intent_id: &str,
    account_id: &str,
    venue: &str,
    payload_hash: &str,
    at_ns: i64,
    mode: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO execution_broker_submits \
           (intent_id,account_id,venue,payload_hash,attempt_at_ns,outcome) \
         VALUES (?1,?2,?3,?4,?5,'PENDING')",
        params![intent_id, account_id, venue, payload_hash, at_ns],
    )?;
    let counted = tx.execute(
        "UPDATE execution_would_submits SET real_submit_count=1 \
         WHERE intent_id=?1 AND mode=?3 AND real_submit_count=0 AND payload_hash=?2",
        params![intent_id, payload_hash, mode],
    )?;
    if counted != 1 {
        return Err(invalid(if mode == "PAPER" {
            "a paper send needs its would-submit row, uncounted and with the same payload"
        } else {
            "a live send needs its would-submit row, uncounted and with the same payload"
        }));
    }
    Ok(())
}

/// What an attempt became. Only these columns move: the attempt itself
/// (intent, account, venue, payload, instant) is immutable by trigger, and a
/// `SET` naming one of them would trip it even with the same value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttemptResolution {
    pub outcome: &'static str,
    pub broker_order_id: Option<String>,
    pub msg_cd: Option<String>,
    pub msg: Option<String>,
    /// The branch the answer stated (written on `ACCEPTED` only).
    pub broker_org_no: Option<String>,
}

/// Moves an open attempt (`PENDING`, or `UNKNOWN` once reconciliation names
/// it) to `resolution`. An attempt already answered is not answered again.
/// The message is written masked ([`mask_digit_runs`]).
pub(crate) fn resolve_broker_attempt(
    tx: &Transaction<'_>,
    intent_id: &str,
    resolution: &AttemptResolution,
    at_ns: i64,
) -> Result<()> {
    let moved = tx.execute(
        "UPDATE execution_broker_submits \
         SET outcome=?2, broker_order_id=?3, msg_cd=?4, msg=?5, resolved_at_ns=?6, \
             broker_org_no=?7 \
         WHERE intent_id=?1 AND outcome IN ('PENDING','UNKNOWN')",
        params![
            intent_id,
            resolution.outcome,
            resolution.broker_order_id,
            resolution.msg_cd,
            resolution.msg.as_deref().map(mask_digit_runs),
            at_ns,
            resolution
                .broker_org_no
                .as_deref()
                .map(str::trim)
                .filter(|org| !org.is_empty() && resolution.outcome == "ACCEPTED"),
        ],
    )?;
    if moved != 1 {
        return Err(invalid("no open broker send attempt to resolve"));
    }
    Ok(())
}
