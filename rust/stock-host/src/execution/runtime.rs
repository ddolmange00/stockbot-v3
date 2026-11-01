use super::*;
use crate::execution::ObservationScope;
use crate::human::parse;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::{BTreeMap, BTreeSet};
use stock_domain::error::DomainError;
use stock_domain::numeric::Qty;
use stock_execution::{CorporateActionApplied, FillAllocator, LotError, LotId, LotLedger};
use stock_position::capital::{Reservation, ReservationClass, SagaState};
use stock_position::{FillId, QtyFactor, Side};
use stock_runtime::human::HumanHandoff;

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
        "INSERT INTO execution_accounts (account_id,market,currency,scale,opening_raw,cash_raw,         reserved_raw,deployed_raw,open_fee_basis_raw,accrued_fee_raw,realized_pnl_raw,revision,         restated_raw) VALUES (?1,?2,?3,?4,?5,?5,0,0,0,0,0,0,0)",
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

/// What durable admission does with one plan, decided without writing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    /// The identical request is already registered: an idempotent retry that
    /// writes nothing.
    Registered,
    /// Admissible. `amount` is the cash a BUY reserves (notional plus fee
    /// budget); zero for a SELL.
    Admit { amount: i64 },
    /// Refused, with the reason `reserve` fails with.
    Refuse(&'static str),
}

/// What earlier plans of the same tick hold that the stored rows do not show
/// yet. Empty inside the tick's transaction, where the rows already show it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Consumed {
    /// Cash reserved per account by earlier BUYs of the batch.
    pub cash: BTreeMap<String, i64>,
    /// `(account, instrument)` pairs an earlier SELL of the batch opens an
    /// order in.
    pub selling: BTreeSet<(String, String)>,
}

/// The reserve preconditions, read-only.
///
/// `commit_tick` and `submit_plan` run this for every plan *before* their
/// transaction, so a refusal writes nothing and does not fence the writer;
/// `reserve` runs it again inside the transaction, where a refusal is a defect
/// and fences. The two can only disagree if the stored rows changed in
/// between, which the single writer rules out. Arithmetic the plan's own
/// figures can overflow (its revision, its reservation) is a refusal too, not
/// a storage error.
///
/// `revision_offset` is how many plans of this account the transaction already
/// applied — each advances the account revision by one — so every plan of one
/// batch carries the revision the batch was decided against.
/// The admission's refusal of a buy while the kill blocks new risk.
pub(crate) const NEW_RISK_KILLED: &str = "new risk requires a disengaged kill";

pub(crate) fn admission(
    conn: &Connection,
    handoff: &IntentHandoff,
    _now: i64,
    revision_offset: u64,
    consumed: &Consumed,
) -> Result<Admission> {
    let order = &handoff.order;
    let stored: Option<String> = conn
        .query_row(
            "SELECT request_json FROM execution_intents WHERE intent_id=?1",
            [order.intent_id()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(stored) = stored {
        return Ok(if stored == json(handoff)? {
            Admission::Registered
        } else {
            Admission::Refuse("intent identity reused with different request")
        });
    }
    let account: Option<(String, u8, i64, i64)> = conn
        .query_row(
            "SELECT market,scale,cash_raw,revision FROM execution_accounts WHERE account_id=?1",
            [order.account_id()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((market, scale, cash, revision)) = account else {
        return Ok(Admission::Refuse("capital account is not initialized"));
    };
    let revision = u64::try_from(revision).map_err(|_| invalid("account revision is negative"))?;
    let expected = handoff
        .plan
        .expected_account_revision
        .checked_add(revision_offset);
    if market != handoff.account().market().code()
        || scale != handoff.plan.reservation_price.scale()
        || expected != Some(revision)
    {
        return Ok(Admission::Refuse(
            "capital account scope, scale or revision mismatch",
        ));
    }
    if order.side() == Side::Buy {
        let (kill, paused) = crate::service::durable::control::kill_view(conn, order.account_id());
        // An adopted order (`IntentHandoff::adopted`) is no new risk: the broker already holds
        // what it bought, so no kill or pause stands before its record. No per-instrument broker
        // truth is judged here (FIX-1025 D2): the account's broker reads admit its new risk, at
        // the runner (`paper_cash`, `BROKER_READ_STALE`) and at execd's preflight check 2.
        let adopted = handoff.adopted.is_some();
        if !adopted && kill.blocks_new_risk() {
            return Ok(Admission::Refuse(NEW_RISK_KILLED));
        }
        // Defence in depth (`WAVE2_CONTRACT` §6): the runner refuses a paused
        // account's automatic entries first, so the normal path never reaches
        // this. A pause is the account's 자동매매 OFF (owner 2026-10-21): a
        // person's own buy (`HUMAN_MANUAL`) is admitted through it; a kill
        // still refuses it above.
        let person = order.package_pin().strategy_package_id().split('@').next()
            == Some(stock_domain::package::HUMAN_MANUAL_STRATEGY_ID);
        if paused && !person && !adopted {
            return Ok(Admission::Refuse("new risk is paused for this account"));
        }
        let Ok((_, amount)) = buy_reservation(handoff) else {
            return Ok(Admission::Refuse(
                "the reservation does not form: its notional or fee budget overflows",
            ));
        };
        let held = consumed.cash.get(order.account_id()).copied().unwrap_or(0);
        if cash
            .checked_sub(held)
            .is_none_or(|available| amount > available)
        {
            return Ok(Admission::Refuse("insufficient available capital"));
        }
        return Ok(Admission::Admit { amount });
    }
    // A second reduce cannot promise shares already committed to an open
    // sell. Match lot, pin, account and instrument, not only the net balance.
    let books = books(conn, order.account_id(), order.instrument_id())?;
    for intent in &handoff.plan.intents {
        if intent.side() != Side::Sell {
            continue;
        }
        let Some(lot_id) = intent.lot_id() else {
            return Ok(Admission::Refuse("sell without lot"));
        };
        let Some(lot) = books.values().find_map(|b| b.lot(lot_id)) else {
            return Ok(Admission::Refuse("sell without owned position"));
        };
        if lot.management_owner() != intent.pin() || lot.qty().raw() < intent.qty().raw() {
            return Ok(Admission::Refuse("sell pin or quantity mismatch"));
        }
    }
    let pending:i64=conn.query_row("SELECT count(*) FROM open_orders WHERE account_id=?1 AND instrument_id=?2 AND side='SELL' AND state NOT IN ('FILLED','CANCELLED','REJECTED')",params![order.account_id(),order.instrument_id().as_str()],|r|r.get(0))?;
    if pending != 0
        || consumed.selling.contains(&(
            order.account_id().to_owned(),
            order.instrument_id().as_str().to_owned(),
        ))
    {
        return Ok(Admission::Refuse(
            "pending sell must settle before replacement",
        ));
    }
    Ok(Admission::Admit { amount: 0 })
}

/// The `HARD_RESERVED` reservation a BUY takes and the cash it locks: the
/// reserved notional plus the fee budget.
fn buy_reservation(handoff: &IntentHandoff) -> Result<(Reservation, i64)> {
    let reservation = Reservation::new(
        ReservationClass::HardReserved,
        handoff.order.qty(),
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
    Ok((reservation, amount))
}

/// Reserves capital and registers the intent, inside the caller's transaction.
///
/// The preconditions are [`admission`]'s; a refusal here is a defect — the
/// caller either pre-judged it (`commit_tick`) or accepts that it fences
/// (`submit_execution_plan`). `revision_offset` is [`admission`]'s.
pub(crate) fn reserve(
    tx: &Transaction<'_>,
    handoff: &IntentHandoff,
    now: i64,
    fault: CrashPoint,
    revision_offset: u64,
) -> Result<()> {
    handoff.validate()?;
    let amount = match admission(tx, handoff, now, revision_offset, &Consumed::default())? {
        Admission::Registered => return Ok(()),
        Admission::Refuse(reason) => return Err(invalid(reason)),
        Admission::Admit { amount } => amount,
    };
    if !insert_intent(tx, handoff, now)? {
        return Err(invalid("intent registered between admission and reserve"));
    }
    let order = &handoff.order;
    let scale = handoff.plan.reservation_price.scale();
    if order.side() == Side::Buy {
        let (reservation, _) = buy_reservation(handoff)?;
        tx.execute(
            "INSERT INTO execution_reservations VALUES (?1,?2,?3)",
            params![
                order.intent_id(),
                json(&reservation)?,
                handoff.plan.fee_budget.raw()
            ],
        )?;
        tx.execute("INSERT INTO capital_reservations VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'HARD_RESERVED','PREPARED',?9,?10)",params![order.intent_id(),order.account_id(),handoff.plan.intents[0].strategy_id().as_str(),order.scenario_pin().scenario_id(),order.scenario_pin().scenario_revision(),amount,scale,if handoff.account().market()==stock_domain::market::MarketId::Kr {"KRW"} else {"USD"},now,i64::MAX])?;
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
    books_skipping(conn, account, instrument, &BTreeSet::new())
}

/// The instrument's realized P&L, raw at the widest scale its lots carry (with that scale), as
/// its books replay without the `execution_restatements` rows `skip` names (by
/// `restatement_seq`) — what a session close counted, when `skip` is the rows applied after it
/// (`paper_restate`). An empty `skip` is the books as they are.
pub(crate) fn realized_skipping(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    skip: &BTreeSet<i64>,
) -> Result<(i128, u8)> {
    let books = books_skipping(conn, account, instrument, skip)?;
    let scale = lot_scale(&books);
    Ok((lot_realized(&books, scale), scale))
}

/// [`books`] without the restatement rows `skip` names ([`realized_skipping`]).
fn books_skipping(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    skip: &BTreeSet<i64>,
) -> Result<Books> {
    let mut books = BTreeMap::new();
    let actions = lot_steps(conn, account, instrument, skip)?;
    let prices = restated_prices_skipping(conn, account, skip)?;
    let mut next = 0;
    let mut stmt=conn.prepare("SELECT causal_seq,fill_id,allocator_json,price_raw,price_scale FROM execution_lot_events WHERE account_id=?1 AND instrument_id=?2 ORDER BY causal_seq")?;
    let mut rows = stmt.query(params![account, instrument.as_str()])?;
    while let Some(row) = rows.next()? {
        apply_actions_before(&mut books, &actions, &mut next, Some(row.get(0)?))?;
        let id = FillId::new(row.get::<_, String>(1)?).map_err(invalid)?;
        let allocator: FillAllocator = decode(&row.get::<_, String>(2)?)?;
        let price = match prices.get(id.as_str()) {
            Some(restated) => *restated,
            None => Price::new(row.get(3)?, row.get(4)?)?,
        };
        apply_lots(&mut books, instrument, &allocator, &id, price)?;
    }
    apply_actions_before(&mut books, &actions, &mut next, None)?;
    Ok(books)
}

/// What a pair's lot book replays between its lot events: a capital action
/// (`execution_lot_actions`, LIVE-12) or a broker restatement of a lot
/// (`execution_restatements` `LOT_BOOK` · `LOT_FEE`, generation 29, FIX-1025 A10).
#[derive(Clone, Debug)]
enum LotStep {
    /// A capital action.
    Action(LotAction),
    /// A lot's book set to the broker's: `qty` shares at `cost` (raw, the lot's money scale).
    Book { lot_id: LotId, qty: i64, cost: i64 },
    /// One fill's fee on one lot moved by `delta` (raw, at `scale`).
    Fee {
        lot_id: LotId,
        fill_id: FillId,
        delta: i64,
        scale: u8,
    },
}

/// A [`LotStep`] and where it falls: after lot event `after`, applied at `applied_at_ns`, the
/// table's own order last.
#[derive(Clone, Debug)]
struct PlacedStep {
    after: i64,
    applied_at_ns: i64,
    /// Capital actions before restatements of the same instant (`Runner::tick` applies
    /// them first), then each table's own sequence.
    rank: (u8, i64),
    step: LotStep,
}

/// Every step one pair's book replays between its lot events, in the order they were
/// applied ([`PlacedStep`]): its capital actions and its broker restatements, but those `skip`
/// names. Either table absent (an older generation, `revalue_account` as a migration repair)
/// reads as empty.
fn lot_steps(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    skip: &BTreeSet<i64>,
) -> Result<Vec<PlacedStep>> {
    let mut steps: Vec<PlacedStep> = lot_actions(conn, account, instrument)?
        .into_iter()
        .map(|(seq, applied_at_ns, action)| PlacedStep {
            after: action.after,
            applied_at_ns,
            rank: (0, seq),
            step: LotStep::Action(action),
        })
        .collect();
    if table_exists(conn, "execution_restatements")? {
        let mut stmt = conn.prepare(
            "SELECT restatement_seq,kind,lot_id,fill_id,qty_after,before_raw,after_raw,scale,\
                    after_causal_seq,applied_at_ns FROM execution_restatements \
             WHERE account_id=?1 AND instrument_id=?2 AND kind IN ('LOT_BOOK','LOT_FEE') \
             ORDER BY restatement_seq",
        )?;
        let rows = stmt
            .query_map(params![account, instrument.as_str()], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (seq, kind, lot, fill, qty, before, after_raw, scale, after, applied_at_ns) in rows {
            if skip.contains(&seq) {
                continue;
            }
            let lot_id = LotId::new(lot).map_err(invalid)?;
            let step = match (kind.as_str(), fill, qty) {
                ("LOT_BOOK", None, Some(qty)) => LotStep::Book {
                    lot_id,
                    qty,
                    cost: after_raw,
                },
                ("LOT_FEE", Some(fill), None) => LotStep::Fee {
                    lot_id,
                    fill_id: FillId::new(fill).map_err(invalid)?,
                    delta: after_raw
                        .checked_sub(before)
                        .ok_or_else(|| invalid("restatement overflow"))?,
                    scale: u8::try_from(scale).map_err(|_| invalid("restatement scale"))?,
                },
                _ => return Err(invalid("a lot restatement row of no known shape")),
            };
            steps.push(PlacedStep {
                after,
                applied_at_ns,
                rank: (1, seq),
                step,
            });
        }
    }
    steps.sort_by_key(|placed| (placed.after, placed.applied_at_ns, placed.rank));
    Ok(steps)
}

/// Whether `table` exists in the file.
fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let exists: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |r| r.get(0),
    )?;
    Ok(exists > 0)
}

/// One `execution_lot_actions` row (runtime generation 21, `plan/LIVE.md` LIVE-12).
#[derive(Clone, Debug)]
struct LotAction {
    /// The last lot event the lots had absorbed when it was applied.
    after: i64,
    action_id: String,
    revision: u32,
    factor: QtyFactor,
}

/// The capital actions of one pair, in the order they were applied, each with its row's
/// sequence and its instant. Empty when the table does not exist: `revalue_account` also runs
/// as a migration repair at generation 7, before generation 21 created it.
fn lot_actions(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
) -> Result<Vec<(i64, i64, LotAction)>> {
    if !table_exists(conn, "execution_lot_actions")? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT after_causal_seq,action_id,revision,qty_num,qty_den,action_seq,applied_at_ns \
         FROM execution_lot_actions WHERE account_id=?1 AND instrument_id=?2 ORDER BY action_seq",
    )?;
    let rows = stmt
        .query_map(params![account, instrument.as_str()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(
            |(after, action_id, revision, num, den, seq, applied_at_ns)| {
                Ok((
                    seq,
                    applied_at_ns,
                    LotAction {
                        after,
                        action_id,
                        revision: u32::try_from(revision)
                            .map_err(|_| invalid("lot action revision"))?,
                        factor: QtyFactor::new(num, den).map_err(invalid)?,
                    },
                ))
            },
        )
        .collect()
}

/// Applies, to the pair's books, the steps recorded before the lot event `before` (every
/// remaining one when `None`) — a replay in the order they happened: a capital action to every
/// book, a restatement to the book holding its lot.
fn apply_actions_before(
    books: &mut Books,
    actions: &[PlacedStep],
    next: &mut usize,
    before: Option<i64>,
) -> Result<()> {
    while let Some(placed) = actions.get(*next) {
        if before.is_some_and(|seq| placed.after >= seq) {
            break;
        }
        match &placed.step {
            LotStep::Action(action) => {
                for ledger in books.values_mut() {
                    ledger
                        .apply_corporate_action(&action.action_id, action.revision, action.factor)
                        .map_err(invalid)?;
                }
            }
            LotStep::Book { lot_id, qty, cost } => {
                let ledger = ledger_of(books, lot_id)?;
                let scale = ledger
                    .lot(lot_id)
                    .map(|lot| lot.cost_basis().scale())
                    .ok_or_else(|| invalid("a restated lot is in no book"))?;
                ledger
                    .restate_lot(lot_id, Qty::new(*qty, 0)?, Money::new(*cost, scale)?)
                    .map_err(invalid)?;
            }
            LotStep::Fee {
                lot_id,
                fill_id,
                delta,
                scale,
            } => {
                ledger_of(books, lot_id)?
                    .restate_fee(lot_id, fill_id, Money::new(*delta, *scale)?)
                    .map_err(invalid)?;
            }
        }
        *next += 1;
    }
    Ok(())
}

/// The book of the pair that holds `lot_id`.
fn ledger_of<'b>(books: &'b mut Books, lot_id: &LotId) -> Result<&'b mut LotLedger> {
    books
        .values_mut()
        .find(|ledger| ledger.lot(lot_id).is_some())
        .ok_or_else(|| invalid("a restated lot is in no book"))
}

/// What [`apply_corporate_action`] did (`plan/LIVE.md` LIVE-12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LotActionOutcome {
    /// Applied (or, a later revision, re-applied) to this many open lots.
    Applied {
        /// Open lots re-based.
        lots: usize,
    },
    /// This action at this revision was already applied: nothing written.
    Replayed,
    /// Not applied, nothing written: why, in words the operator surface shows. The
    /// caller blocks adds on the pair and reconciles; protective exits are not touched.
    Refused(String),
}

/// Applies one capital action to every lot of `account` × `instrument`
/// (`plan/LIVE.md` LIVE-12): the lot book re-bases (fills untouched,
/// [`LotLedger::apply_corporate_action`]), the action is recorded
/// (`execution_lot_actions`, after the last lot event), every open position row takes
/// its new quantity and average (`state_revision + 1`), capital is restated (the cost
/// of a fraction stays deployed as in-lieu pending) and the pair's truth is
/// invalidated until the broker confirms. Refused, writing nothing, while an order of
/// the pair is live or a protective handoff on it is unresolved (an order or a
/// protective target stated in the old shares would straddle the ex-date), or when
/// the lots cannot attribute every share the broker keeps.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_corporate_action(
    tx: &Transaction<'_>,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    action_id: &str,
    revision: u32,
    ex_date: &str,
    factor: QtyFactor,
    now_ns: i64,
) -> Result<LotActionOutcome> {
    let live: i64 = tx.query_row(
        "SELECT count(*) FROM open_orders WHERE account_id=?1 AND instrument_id=?2 \
         AND state NOT IN ('FILLED','CANCELLED','REJECTED','EXPIRED')",
        params![account, instrument.as_str()],
        |r| r.get(0),
    )?;
    if live > 0 {
        return Ok(LotActionOutcome::Refused(format!(
            "주문 {live}건이 살아 있음 — 주문이 효력일을 넘기면 한 단위로 셀 수 없다(대조 후 다시)"
        )));
    }
    let protecting: i64 = tx.query_row(
        "SELECT count(*) FROM human_execution_handoffs h \
         LEFT JOIN human_handoff_resolutions r ON r.command_id=h.command_id \
         JOIN open_positions p ON p.position_id=json_extract(h.handoff_json,'$.Protect.position.position_id') \
         WHERE h.account_id=?1 AND r.command_id IS NULL AND p.instrument_id=?2",
        params![account, instrument.as_str()],
        |r| r.get(0),
    )?;
    if protecting > 0 {
        return Ok(LotActionOutcome::Refused(format!(
            "보호 명령 {protecting}건이 미해결 — 목표 수량이 옛 주식 수라 해결된 뒤 적용"
        )));
    }
    let mut books = books(tx, account, instrument)?;
    let mut lots = 0;
    let mut replayed = true;
    for ledger in books.values_mut() {
        match ledger.apply_corporate_action(action_id, revision, factor) {
            Ok(CorporateActionApplied::Replayed) => {}
            Ok(
                CorporateActionApplied::Applied { lots: n }
                | CorporateActionApplied::Corrected { lots: n },
            ) => {
                replayed = false;
                lots += n;
            }
            Err(
                error @ (LotError::CorporateActionLeftover { .. } | LotError::InvalidField { .. }),
            ) => {
                return Ok(LotActionOutcome::Refused(error.to_string()));
            }
            Err(error) => return Err(invalid(error)),
        }
    }
    if replayed {
        return Ok(LotActionOutcome::Replayed);
    }
    let after: i64 = tx.query_row(
        "SELECT COALESCE(max(causal_seq),0) FROM execution_lot_events WHERE account_id=?1 AND instrument_id=?2",
        params![account, instrument.as_str()],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO execution_lot_actions (account_id,instrument_id,action_id,revision,ex_date,qty_num,qty_den,after_causal_seq,applied_at_ns) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![account, instrument.as_str(), action_id, revision, ex_date, factor.num(), factor.den(), after, now_ns],
    )?;
    for ledger in books.values() {
        for lot in ledger.lots().iter().filter(|lot| lot.qty().raw() > 0) {
            let id = format!("{account}:{}", lot.lot_id().as_str());
            let changed = tx.execute(
                "UPDATE open_positions SET qty_raw=?2,avg_price_raw=?3,updated_at_ns=?4,state_revision=state_revision+1 WHERE position_id=?1",
                params![id, lot.qty().raw(), lot.avg_cost().raw(), now_ns],
            )?;
            if changed != 1 {
                return Err(invalid("an open lot has no open position row"));
            }
        }
    }
    revalue_account(tx, account)?;
    invalidate_truth(tx, account, instrument.as_str())?;
    Ok(LotActionOutcome::Applied { lots })
}

/// What one `execution_lot_events` row moved: the realized P&L its
/// application added across every lot of the instrument's books — the
/// ledger's own `reduce_lot` arithmetic (net of the exit fee and the entry fee
/// released with the sold shares), zero for an open — at `scale`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FillRealized {
    /// The broker fill the event names.
    pub(crate) fill_id: String,
    /// Whether the fill's allocations sell (`reduce_lot`): only a sell realizes.
    pub(crate) sell: bool,
    /// Realized P&L the fill added when it was applied, raw.
    pub(crate) realized: i128,
    /// What the shares the fill closed had cost, as the ledger carried them, raw: the cost basis
    /// `reduce_lot` removed plus the entry fee it released with them (the decrease of
    /// `Σ cost_basis + entry_fee_basis` over the instrument's lots); 0 for an open.
    pub(crate) basis: i128,
    /// The realized P&L later broker restatements of this fill's fee on its lots moved
    /// (`execution_restatements` `LOT_FEE` naming the fill, replayed after it), raw — a sell's
    /// exit fee restated after the sell. 0 when none; never counted in `realized`.
    pub(crate) restated: i128,
    /// The scale of `realized`, `basis` and `restated`.
    pub(crate) scale: u8,
    /// A sell's figures lot by lot (the lots it moved, by lot id) — each lot's own `reduce_lot`
    /// result, so `Σ lots[].realized = realized` and the same for `basis` and `restated`. Empty
    /// for an open.
    pub(crate) lots: Vec<LotRealized>,
}

/// One lot's share of a sell ([`FillRealized::lots`]): what the sell moved on that lot, at the
/// row's scale, and the pin the lot was opened under — its attribution, carried from the fill
/// that opened it (`IMP-40` §14), never inferred from a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LotRealized {
    /// The lot.
    pub(crate) lot_id: String,
    /// The pin's managing strategy (`management_owner_strategy`).
    pub(crate) strategy: String,
    /// The pin's package version.
    pub(crate) package_version: String,
    /// The pin's originating scenario.
    pub(crate) scenario_id: String,
    /// Whether the pin is a person's lot (`HUMAN_MANUAL`).
    pub(crate) human: bool,
    /// The fill that opened the lot.
    pub(crate) opened_by: Option<String>,
    /// Realized P&L the sell added on this lot, raw.
    pub(crate) realized: i128,
    /// The cost the sell closed on this lot (cost basis and the entry fee released), raw.
    pub(crate) basis: i128,
    /// What later `LOT_FEE` restatements of the sell's fee moved this lot's realized P&L, raw.
    pub(crate) restated: i128,
}

/// Each lot's realized P&L and carried cost (cost basis plus entry fee) at `scale`, by lot id.
fn lot_marks(books: &Books, scale: u8) -> BTreeMap<String, (i128, i128)> {
    let at = |money: Money| widen(i128::from(money.raw()), money.scale(), scale);
    books
        .values()
        .flat_map(|ledger| ledger.lots())
        .map(|lot| {
            (
                lot.lot_id().as_str().to_string(),
                (
                    at(lot.realized_pnl()),
                    at(lot.cost_basis()) + at(lot.entry_fee_basis()),
                ),
            )
        })
        .collect()
}

/// `lot_id`'s share with nothing moved yet, its pin read from the books.
fn lot_share(books: &Books, lot_id: &str) -> Option<LotRealized> {
    let lot = books
        .values()
        .flat_map(|ledger| ledger.lots())
        .find(|lot| lot.lot_id().as_str() == lot_id)?;
    let pin = lot.management_owner();
    Some(LotRealized {
        lot_id: lot_id.to_string(),
        strategy: pin.management_owner_strategy().to_string(),
        package_version: pin.package_version().to_string(),
        scenario_id: pin.scenario_id().to_string(),
        human: pin.is_human_manual(),
        opened_by: lot
            .opened_by_fill_ids()
            .first()
            .map(|fill| fill.as_str().to_string()),
        realized: 0,
        basis: 0,
        restated: 0,
    })
}

/// The lots whose marks moved from `before` (at `from`) to the books now (at `scale`): each one's
/// realized change and the carried cost it closed.
fn lot_moves(
    books: &Books,
    before: &BTreeMap<String, (i128, i128)>,
    from: u8,
    scale: u8,
) -> Vec<(String, i128, i128)> {
    lot_marks(books, scale)
        .into_iter()
        .filter_map(|(lot_id, (realized, carried))| {
            let (was, had) = before.get(&lot_id).map_or((0, 0), |(r, c)| {
                (widen(*r, from, scale), widen(*c, from, scale))
            });
            let (moved, closed) = (realized - was, had - carried);
            (moved != 0 || closed != 0).then_some((lot_id, moved, closed))
        })
        .collect()
}

/// The widest money scale the ledger's lots carry (realized P&L, cost basis, entry fee).
fn lot_scale(books: &Books) -> u8 {
    books
        .values()
        .flat_map(|ledger| ledger.lots())
        .flat_map(|lot| {
            [
                lot.realized_pnl().scale(),
                lot.cost_basis().scale(),
                lot.entry_fee_basis().scale(),
            ]
        })
        .max()
        .unwrap_or(0)
}

/// `Σ pick(lot)` over every lot of the instrument's books, at `scale` (at least each lot's own).
fn lot_sum(
    books: &Books,
    scale: u8,
    pick: impl Fn(&stock_execution::PositionLot) -> Money,
) -> i128 {
    books
        .values()
        .flat_map(|ledger| ledger.lots())
        .map(|lot| {
            let money = pick(lot);
            widen(i128::from(money.raw()), money.scale(), scale)
        })
        .sum()
}

/// The books' realized P&L, at `scale`.
fn lot_realized(books: &Books, scale: u8) -> i128 {
    lot_sum(books, scale, stock_execution::PositionLot::realized_pnl)
}

/// What the books' open shares cost as the ledger carries them — cost basis plus the entry fee
/// still on them — at `scale`.
fn lot_carried(books: &Books, scale: u8) -> i128 {
    lot_sum(books, scale, stock_execution::PositionLot::cost_basis)
        + lot_sum(books, scale, stock_execution::PositionLot::entry_fee_basis)
}

/// `raw` at `from` restated at `to` (`to ≥ from`).
fn widen(raw: i128, from: u8, to: u8) -> i128 {
    raw * 10_i128.pow(u32::from(to.saturating_sub(from)))
}

/// [`apply_actions_before`] one step at a time, for [`realized_by_fill`]: a fee restatement of
/// a sell already replayed (`out`) moves that sell's `restated` by what it moved the realized P&L.
fn replay_steps(
    books: &mut Books,
    out: &mut [FillRealized],
    steps: &[PlacedStep],
    next: &mut usize,
    before: Option<i64>,
) -> Result<()> {
    while let Some(placed) = steps.get(*next) {
        if before.is_some_and(|seq| placed.after >= seq) {
            break;
        }
        let scale_before = lot_scale(books);
        let was = lot_realized(books, scale_before);
        let marks =
            matches!(placed.step, LotStep::Fee { .. }).then(|| lot_marks(books, scale_before));
        apply_actions_before(books, std::slice::from_ref(placed), &mut 0, None)?;
        *next += 1;
        let LotStep::Fee { fill_id, .. } = &placed.step else {
            continue;
        };
        let Some(row) = out
            .iter_mut()
            .rev()
            .find(|row| row.sell && row.fill_id == fill_id.as_str())
        else {
            continue;
        };
        let scale = lot_scale(books).max(scale_before).max(row.scale);
        let moved = lot_realized(books, scale) - widen(was, scale_before, scale);
        for value in [&mut row.realized, &mut row.basis, &mut row.restated] {
            *value = widen(*value, row.scale, scale);
        }
        for lot in &mut row.lots {
            for value in [&mut lot.realized, &mut lot.basis, &mut lot.restated] {
                *value = widen(*value, row.scale, scale);
            }
        }
        row.scale = scale;
        row.restated += moved;
        // The move lot by lot (the lot the restatement names), so the shares still add up.
        let before = marks.unwrap_or_default();
        for (lot_id, lot_moved, _) in lot_moves(books, &before, scale_before, scale) {
            if lot_moved == 0 {
                continue;
            }
            if !row.lots.iter().any(|lot| lot.lot_id == lot_id)
                && let Some(share) = lot_share(books, &lot_id)
            {
                row.lots.push(share);
            }
            if let Some(lot) = row.lots.iter_mut().find(|lot| lot.lot_id == lot_id) {
                lot.restated += lot_moved;
            }
        }
    }
    Ok(())
}

/// [`books`], replayed one event at a time, returning what each event added to
/// the instruments' realized P&L and the cost basis it closed, and what later
/// restatements of each fill's fee moved. The replay is the same: the ledger refuses
/// what [`books`] refuses.
pub(crate) fn realized_by_fill(
    conn: &Connection,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
) -> Result<Vec<FillRealized>> {
    let mut books = BTreeMap::new();
    let mut out: Vec<FillRealized> = Vec::new();
    // A capital action realizes nothing (the cash in lieu is not known yet): it is
    // replayed in order, and adds no row (`plan/LIVE.md` LIVE-12); a broker restatement is
    // replayed in order too (FIX-1025 A10), its realized move no fill's `realized` — a
    // restatement of a sell's fee is that sell's `restated`.
    let steps = lot_steps(conn, account, instrument, &BTreeSet::new())?;
    let prices = restated_prices(conn, account)?;
    let mut next = 0;
    let mut stmt=conn.prepare("SELECT causal_seq,fill_id,allocator_json,price_raw,price_scale FROM execution_lot_events WHERE account_id=?1 AND instrument_id=?2 ORDER BY causal_seq")?;
    let mut rows = stmt.query(params![account, instrument.as_str()])?;
    while let Some(row) = rows.next()? {
        replay_steps(&mut books, &mut out, &steps, &mut next, Some(row.get(0)?))?;
        let id = FillId::new(row.get::<_, String>(1)?).map_err(invalid)?;
        let allocator: FillAllocator = decode(&row.get::<_, String>(2)?)?;
        let price = match prices.get(id.as_str()) {
            Some(restated) => *restated,
            None => Price::new(row.get(3)?, row.get(4)?)?,
        };
        let sell = allocator
            .applied(&id)
            .is_some_and(|allocations| allocations.iter().any(|a| a.side() == Side::Sell));
        let from = lot_scale(&books);
        let (was, had) = (lot_realized(&books, from), lot_carried(&books, from));
        let marks = sell.then(|| lot_marks(&books, from));
        apply_lots(&mut books, instrument, &allocator, &id, price)?;
        let scale = lot_scale(&books).max(from);
        let lots = marks.map_or_else(Vec::new, |before| {
            lot_moves(&books, &before, from, scale)
                .into_iter()
                .filter_map(|(lot_id, realized, basis)| {
                    let mut share = lot_share(&books, &lot_id)?;
                    share.realized = realized;
                    share.basis = basis;
                    Some(share)
                })
                .collect()
        });
        out.push(FillRealized {
            fill_id: id.as_str().to_string(),
            sell,
            realized: lot_realized(&books, scale) - widen(was, from, scale),
            basis: widen(had, from, scale) - lot_carried(&books, scale),
            restated: 0,
            scale,
            lots,
        });
    }
    replay_steps(&mut books, &mut out, &steps, &mut next, None)?;
    Ok(out)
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

/// The fact that ends a protective handoff's claim on its lot.
///
/// A claim is not ended by an acknowledgement, a status or an elapsed retry: it
/// ends when the reduction the operator asked for has happened, or when the
/// command can no longer be acted on at all.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Resolution<'a> {
    /// An execution fill reduced the lot to the quantity the command asked to
    /// be left standing. Carries the broker fill id.
    Fill(&'a str),
    /// A matched broker observation confirmed that same reduction. Carries the
    /// observation id.
    Reconcile(&'a str),
    /// The command's own `expires_at_ns` passed, so nobody can act on the
    /// handoff any more. Caused by the command itself.
    Expiry,
}

impl Resolution<'_> {
    const fn code(self) -> &'static str {
        match self {
            Self::Fill(_) => "FILL",
            Self::Reconcile(_) => "RECONCILE",
            Self::Expiry => "EXPIRY",
        }
    }
}

/// Writes the terminal fact for every unresolved protective handoff of
/// `account` that `resolution` has just ended.
///
/// `human_execution_handoffs` is append-only history and records only whether a
/// row reached the transport, so on its own "this lot already has a handoff" is
/// true for the rest of the file's life and the first protective command a lot
/// receives is the last one it can receive (`GPT-AUTO-CHECK-0056` P0-2). This
/// is the missing half: the handoff stays in history, and the fact that ended
/// it is recorded once, immutably, beside it.
///
/// The target is the quantity the command asked to leave standing —
/// `position.quantity − quantity`, which is zero for an exit. A lot at or below
/// it has been protected; a lot that is simply gone counts as well. A scale
/// that no longer matches the snapshot is left unresolved: the claim is only
/// released by a comparison that is actually decidable.
pub(crate) fn resolve_protect_handoffs(
    tx: &Transaction<'_>,
    account: &str,
    resolution: Resolution<'_>,
    at: i64,
) -> std::result::Result<(), DomainError> {
    let pending: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT h.command_id,h.handoff_json FROM human_execution_handoffs h \
             LEFT JOIN human_handoff_resolutions r ON r.command_id=h.command_id \
             WHERE h.account_id=?1 AND r.command_id IS NULL ORDER BY h.rowid",
        )?;
        stmt.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?
    };
    for (command_id, stored) in pending {
        let HumanHandoff::Protect {
            position,
            quantity,
            expires_at_ns,
            ..
        } = parse::<HumanHandoff>(&stored)?
        else {
            // A reconcile handoff serializes nothing, so there is nothing to
            // release.
            continue;
        };
        let ended = match resolution {
            Resolution::Expiry => at > expires_at_ns,
            Resolution::Fill(_) | Resolution::Reconcile(_) => {
                let held: Option<(i64, u8)> = tx
                    .query_row(
                        "SELECT qty_raw,qty_scale FROM open_positions WHERE position_id=?1",
                        [position.position_id.as_str()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let target = position
                    .quantity
                    .raw()
                    .checked_sub(quantity.raw())
                    .ok_or_else(|| invalid("protective target underflow"))?;
                match held {
                    None => true,
                    Some((raw, scale)) => scale == position.quantity.scale() && raw <= target,
                }
            }
        };
        if !ended {
            continue;
        }
        let cause = match resolution {
            Resolution::Fill(id) | Resolution::Reconcile(id) => id,
            Resolution::Expiry => command_id.as_str(),
        };
        tx.execute(
            "INSERT INTO human_handoff_resolutions \
             (command_id,account_id,position_id,resolution,cause,resolved_at_ns) \
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                command_id,
                account,
                position.position_id,
                resolution.code(),
                cause,
                at
            ],
        )?;
        // A resolved handoff waits on nothing any more (`human_handoff_waits`, lead 6e 10-15).
        tx.execute(
            "DELETE FROM human_handoff_waits WHERE command_id=?1",
            [&command_id],
        )?;
    }
    Ok(())
}

/// What [`book_unnamed_backlog`] did at one open: the intents whose unnamed
/// shares it booked, and the ones it could not (with why) — left exactly as
/// they were, their pair's truth divergent and saying so.
#[derive(Debug, Default)]
pub(crate) struct UnnamedBacklog {
    pub booked: Vec<String>,
    pub refused: Vec<String>,
}

/// Books the lots of shares a broker row counted before 2026-10-21 — when
/// an unnamed step booked nothing (lead D3): every order whose record holds
/// `unattributed_filled` and whose allocator booked no unnamed step gets one
/// step for its whole unnamed quantity, under the deterministic id
/// `unnamed:<order>:<cumulative>` ([`stock_execution::unnamed_fill_id`]),
/// priced from what the record's notional holds beyond its named fills
/// (`storage::step_price`) and charged as `storage::unnamed_step` charges a step
/// (`storage::step_fee`), at the instant of the order's last event. The
/// reservation, the account and the pair's truth are restated as an
/// execution event would restate them.
///
/// Idempotent: a booked order's allocator carries the step, so a second open
/// finds nothing to do and writes nothing. Each order runs inside its own
/// savepoint, and one that cannot be booked (its allocator, its lots or its
/// reservation refuse the step) is rolled back alone and reported — the open
/// goes on. Runs at every open of either file (`DurableExecution::open`),
/// before the chain is recovered: on execd's (`lots = false`) only the
/// allocator takes the step — execd states lot revisions from it
/// (`lot_revisions`), and the two files must count the step alike or the
/// lot's next exit is refused `STALE_POSITION_REVISION`.
pub(crate) fn book_unnamed_backlog(tx: &Transaction<'_>, lots: bool) -> Result<UnnamedBacklog> {
    let ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT intent_id FROM execution_intents              WHERE CAST(json_extract(record_json,'$.unattributed_filled.raw') AS INTEGER) > 0              ORDER BY intent_id",
        )?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?
    };
    let mut backlog = UnnamedBacklog::default();
    for id in ids {
        tx.execute_batch("SAVEPOINT unnamed_backlog")?;
        match book_unnamed_order(tx, &id, lots) {
            Ok(true) => {
                tx.execute_batch("RELEASE unnamed_backlog")?;
                backlog.booked.push(id);
            }
            Ok(false) => tx.execute_batch("RELEASE unnamed_backlog")?,
            Err(error) => {
                tx.execute_batch("ROLLBACK TO unnamed_backlog; RELEASE unnamed_backlog")?;
                backlog.refused.push(format!("{id}: {error}"));
            }
        }
    }
    Ok(backlog)
}

/// One order of [`book_unnamed_backlog`]: `Ok(false)` when there is nothing
/// to book.
fn book_unnamed_order(tx: &Transaction<'_>, id: &str, lots: bool) -> Result<bool> {
    let (request, record) = load(tx, id)?;
    let unnamed = record.unattributed_filled();
    if unnamed.raw() <= 0 {
        return Ok(false);
    }
    let Some(order_id) = record.order_id().cloned() else {
        return Err(invalid("no broker order id names the unnamed shares"));
    };
    let Some(mut allocator) = allocator(tx, &request, &record)? else {
        return Err(invalid("no allocator for the order"));
    };
    if allocator.unnamed_booked_raw() > 0 {
        return Ok(false);
    }
    let order = &request.order;
    let cumulative = record.cumulative_filled();
    let mut named_notional: i64 = 0;
    for fill_id in record.fills().ids() {
        let facts = record
            .fills()
            .get(fill_id)
            .ok_or_else(|| invalid("a named fill lost its facts"))?;
        named_notional = facts
            .qty()
            .raw()
            .checked_mul(facts.price().raw())
            .and_then(|added| named_notional.checked_add(added))
            .ok_or_else(|| invalid("notional overflow"))?;
    }
    let price = step_price(
        &request,
        Some(named_notional),
        record.filled_notional(),
        unnamed.raw(),
        order.side(),
    )?;
    let fee = step_fee(
        &request,
        price,
        unnamed,
        cumulative.raw() - unnamed.raw(),
        cumulative.raw(),
    )?;
    let fill = stock_execution::BrokerFill {
        fill_id: stock_execution::unnamed_fill_id(&order_id, cumulative).map_err(invalid)?,
        order_id,
        side: order.side(),
        qty: unnamed,
        price,
        fee,
    };
    allocator
        .allocate(
            &fill,
            order.limit_price(),
            stock_execution::AllocationRule::ProRata,
        )
        .map_err(invalid)?;
    let at_ns: i64 = tx.query_row(
        "SELECT COALESCE(max(occurred_at_ns),0) FROM execution_events WHERE intent_id=?1",
        [id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE execution_intents SET allocator_json=?2 WHERE intent_id=?1",
        params![id, json(&allocator)?],
    )?;
    if !lots {
        return Ok(true);
    }
    book_lot_fills(
        tx,
        &request,
        &allocator,
        &[(fill.fill_id, fill.price)],
        at_ns,
    )?;
    if order.side() == Side::Buy {
        update_reservation(tx, &request, &record)?;
    }
    revalue_account(tx, order.account_id())?;
    invalidate_truth(tx, order.account_id(), order.instrument_id().as_str())?;
    Ok(true)
}

/// `unnamed:<order>:<cumulative>` → the instant of the execution event that
/// booked that unnamed step, for every unnamed step `account`'s lot journal
/// holds.
///
/// An unnamed step has no broker fill row (execd's `fills` holds named fills
/// only, and a step must not sit beside the named fill that may later name
/// its shares — IN-0053). Its instant is the `occurred_at_ns` of the event
/// whose `UnattributedFill` effect produced it: the instant execd observed the
/// broker's order row that counted the shares (`chain::resolve_broker_row`).
/// That row states the order's date and time (`ord_dt`/`ord_tmd`), never a
/// fill time, so the instant says when the fill was **seen**, not when it
/// happened. The link is found the way it was made: each order's events are
/// replayed through the order reducer in commit order and every
/// `UnattributedFill` lands on [`stock_execution::unnamed_fill_id`] of the
/// cumulative after it — the id `storage::unnamed_step` booked, the one
/// `replay_intent` (runner) reads. A step `book_unnamed_backlog` booked
/// for an order's whole unnamed quantity (its final cumulative) that no
/// single effect reached takes the last `UnattributedFill`'s instant — when
/// the last of those shares was seen.
///
/// # Errors
///
/// A read, decode or replay of the account's durable execution rows that
/// fails (the order reducer refusing an event it once took).
pub fn unnamed_step_instants(
    conn: &Connection,
    account: &str,
) -> std::result::Result<BTreeMap<String, i64>, DomainError> {
    unnamed_replay(conn, account).map(|(instants, _)| instants)
}

/// What the broker's own rows say an order filled: the replayed record's cumulative, its
/// notional and its average ([`stock_execution::OrderRecord`] after every event of the order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderFillTotals {
    /// `BUY` / `SELL`.
    pub side: &'static str,
    /// Shares the broker counted filled.
    pub cumulative: Qty,
    /// `Σ qty × price` — the exact named sum once every share is named, else the broker's
    /// reported average × the cumulative (`adopt_broker_average`); `None` while the broker
    /// reported no average for shares nobody named.
    pub notional: Option<Money>,
    /// The average that notional is read with.
    pub average: Option<Price>,
    /// The broker's average a sealed order's answer was restated with afterwards
    /// (`DurableExecution::restate_sealed_average`, the event `<intent>:broker-average:<rev>`):
    /// the reducer takes it attribute-only, so it never reaches `notional`; the last one.
    pub restated_average: Option<Price>,
}

/// The event-id marker of a sealed order's average restatement
/// (`service::durable::chain` `restate_sealed_average`: `{id}:broker-average:{revision}`).
const RESTATED_AVERAGE_EVENT: &str = ":broker-average:";

/// `order id → OrderFillTotals` of every order `account`'s lot journal holds an unnamed step
/// of, replayed as [`unnamed_step_instants`] replays them (the same pass): the broker
/// daily-order rows' cumulative and average, which price the shares no fill notice named.
///
/// # Errors
///
/// As [`unnamed_step_instants`].
pub fn unnamed_order_totals(
    conn: &Connection,
    account: &str,
) -> std::result::Result<BTreeMap<String, OrderFillTotals>, DomainError> {
    unnamed_replay(conn, account).map(|(_, totals)| totals)
}

type UnnamedReplay = (BTreeMap<String, i64>, BTreeMap<String, OrderFillTotals>);

fn unnamed_replay(
    conn: &Connection,
    account: &str,
) -> std::result::Result<UnnamedReplay, DomainError> {
    // The orders the journal's unnamed steps name.
    let orders: BTreeSet<String> = {
        let mut stmt = conn.prepare(
            "SELECT fill_id FROM execution_lot_events WHERE account_id=?1 AND fill_id LIKE 'unnamed:%'",
        )?;
        stmt.query_map([account], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|id| {
                id.strip_prefix(stock_execution::UNNAMED_FILL_PREFIX)
                    .and_then(|rest| rest.rsplit_once(':'))
                    .map(|(order, _)| order.to_string())
            })
            .collect()
    };
    let mut out = BTreeMap::new();
    let mut totals = BTreeMap::new();
    if orders.is_empty() {
        return Ok((out, totals));
    }
    let intents: Vec<(String, Option<String>)> = {
        let mut stmt = conn.prepare(
            "SELECT intent_id, json_extract(record_json,'$.order_id') FROM execution_intents \
             WHERE account_id=?1 ORDER BY intent_id",
        )?;
        stmt.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?
    };
    let mut events = conn.prepare(
        "SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq",
    )?;
    for (intent, order_id) in intents {
        if !order_id.is_some_and(|order| orders.contains(&order)) {
            continue;
        }
        let (request, _) = load(conn, &intent)?;
        let mut record =
            stock_execution::OrderRecord::new(request.order.clone()).map_err(invalid)?;
        let bodies = events
            .query_map([&intent], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut last_seen: Option<i64> = None;
        let mut restated_average: Option<Price> = None;
        for body in bodies {
            let update: ExecutionUpdate = decode(&body)?;
            let next = stock_execution::reduce_order(&record, &update.event).map_err(invalid)?;
            record = next.next;
            if let stock_execution::OrderEvent::ReconcileResolved {
                avg_fill_price: Some(average),
                cumulative_filled,
                ..
            } = &update.event
                && update.event_id.contains(RESTATED_AVERAGE_EVENT)
                && *cumulative_filled == record.cumulative_filled()
            {
                restated_average = Some(*average);
            }
            let unnamed = next.effects.iter().any(|effect| {
                matches!(
                    effect,
                    stock_execution::ExecutionEffect::UnattributedFill { .. }
                )
            });
            if !unnamed {
                continue;
            }
            let Some(order) = record.order_id() else {
                continue;
            };
            let step = stock_execution::unnamed_fill_id(order, record.cumulative_filled())
                .map_err(invalid)?;
            out.entry(step.as_str().to_string())
                .or_insert(update.occurred_at_ns);
            last_seen = Some(update.occurred_at_ns);
        }
        if let (Some(at), Some(order)) = (last_seen, record.order_id()) {
            let whole = stock_execution::unnamed_fill_id(order, record.cumulative_filled())
                .map_err(invalid)?;
            out.entry(whole.as_str().to_string()).or_insert(at);
        }
        if let Some(order) = record.order_id() {
            totals.insert(
                order.as_str().to_string(),
                OrderFillTotals {
                    side: request.order.side().code(),
                    cumulative: record.cumulative_filled(),
                    notional: record.filled_notional(),
                    average: record.avg_fill_price(),
                    restated_average,
                },
            );
        }
    }
    Ok((out, totals))
}

/// Books `lot_fills` (`storage::Applied::lot_fills`: named fills and unnamed
/// steps, each once) into the pair's lots through `allocator`, journals each in
/// `execution_lot_events`, and restates the `open_positions` row of every lot
/// they moved at `at_ns`.
pub(crate) fn book_lot_fills(
    tx: &Transaction<'_>,
    request: &IntentHandoff,
    allocator: &FillAllocator,
    lot_fills: &[(FillId, Price)],
    at_ns: i64,
) -> Result<()> {
    if lot_fills.is_empty() {
        return Ok(());
    }
    let order = &request.order;
    let mut books = books(tx, order.account_id(), order.instrument_id())?;
    // How many of this event's fills each lot took. A lot's `state_revision`
    // counts the fills applied to it, entries and exits alike — the revision a
    // plan decided on the lot names, and the one the venue's own book counts —
    // so an event that fills nothing, or fills another lot, leaves the row
    // exactly as it was.
    let mut touched: BTreeMap<LotId, i64> = BTreeMap::new();
    for (fill_id, price) in lot_fills {
        apply_lots(
            &mut books,
            order.instrument_id(),
            allocator,
            fill_id,
            *price,
        )?;
        for lot in allocator
            .applied(fill_id)
            .ok_or_else(|| invalid("missing durable allocation"))?
            .iter()
            .filter_map(|allocation| allocation.lot_id())
        {
            *touched.entry(lot.clone()).or_default() += 1;
        }
        tx.execute("INSERT INTO execution_lot_events(account_id,instrument_id,fill_id,allocator_json,price_raw,price_scale) VALUES (?1,?2,?3,?4,?5,?6)",params![order.account_id(),order.instrument_id().as_str(),fill_id.as_str(),json(allocator)?,price.raw(),price.scale()])?;
    }
    for ledger in books.values() {
        for lot in ledger.lots() {
            let Some(fills) = touched.get(lot.lot_id()) else {
                continue;
            };
            let pin = lot.management_owner();
            let id = format!("{}:{}", order.account_id(), lot.lot_id().as_str());
            // `state_revision` advances in the same statement as the state it
            // names — by the fills this event applied to the lot — so no two
            // position states share an identity even when they carry the same
            // `updated_at_ns` or the wall clock steps back
            // (`GPT-AUTO-CHECK-0056` P0-3). The unqualified name on the right
            // of the upsert is the stored row; `excluded` is the new one.
            tx.execute("INSERT INTO open_positions VALUES (?1,?2,?3,?4,?5,0,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?16,?17) ON CONFLICT(position_id) DO UPDATE SET qty_raw=excluded.qty_raw,avg_price_raw=excluded.avg_price_raw,updated_at_ns=excluded.updated_at_ns,state_revision=open_positions.state_revision+?17",
                params![id,order.account_id(),request.account().market().code(),order.instrument_id().as_str(),lot.qty().raw(),lot.avg_cost().raw(),lot.avg_cost().scale(),pin.management_owner_strategy(),pin.strategy_package_id(),pin.package_hash(),pin.package_version(),pin.scenario_id(),pin.originating_scenario_revision(),pin.position_policy_version(),pin.entry_decision_id(),at_ns,fills])?;
            tx.execute("INSERT INTO strategy_instance_ownership VALUES (?1,?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(lot_id) DO NOTHING",params![id,order.account_id(),order.instrument_id().as_str(),pin.management_owner_strategy(),pin.scenario_id(),pin.originating_scenario_revision(),at_ns])?;
        }
    }
    Ok(())
}

pub(crate) fn runtime_event(tx: &Transaction<'_>, update: &ExecutionUpdate) -> Result<()> {
    let Some(applied) = apply_event(tx, update)? else {
        return Ok(());
    };
    let request = &applied.handoff;
    let order = &request.order;
    if let Some(allocator) = applied.allocator.as_ref() {
        book_lot_fills(
            tx,
            request,
            allocator,
            &applied.lot_fills,
            update.occurred_at_ns,
        )?;
    } else if !applied.lot_fills.is_empty() {
        return Err(invalid("allocation missing"));
    }
    if order.side() == Side::Buy {
        update_reservation(tx, &applied.handoff, &applied.record)?;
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
    // A lot only shrinks on a fill — a named one, or an unnamed step a broker
    // row counted — so those are the only execution events that can discharge
    // a protective handoff. The handoff that asked for this reduction stops
    // holding the lot before any later protective command is judged
    // (`GPT-AUTO-CHECK-0056` P0-2).
    if let Some((fill_id, _)) = applied.lot_fills.first() {
        resolve_protect_handoffs(
            tx,
            order.account_id(),
            Resolution::Fill(fill_id.as_str()),
            update.occurred_at_ns,
        )?;
    }
    revalue_account(tx, order.account_id())?;
    invalidate_truth(tx, order.account_id(), order.instrument_id().as_str())
}

/// Moves the BUY reservation of `handoff`'s order to what `record` says.
///
/// Every share the order's cumulative counts is committed — a named fill and
/// an unnamed step a broker row counted alike, since both are booked in the
/// order's lots (`storage::lot_fill`) — and only the working remainder stays
/// reserved. Before 2026-10-21 unnamed shares stayed reserved (and lot-less)
/// until a fill id named them, which on a venue whose rows never name a fill
/// was forever. While the order is in `UNKNOWN_RECOVERY` the reservation is
/// held in its recovery lock at the same split.
fn update_reservation(
    tx: &Transaction<'_>,
    handoff: &IntentHandoff,
    record: &OrderRecord,
) -> Result<()> {
    let order = &handoff.order;
    let mut reservation: Reservation = decode(&tx.query_row(
        "SELECT reservation_json FROM execution_reservations WHERE intent_id=?1",
        [order.intent_id()],
        |r| r.get::<_, String>(0),
    )?)?;
    use stock_domain::execution::OrderState as S;
    let named = record.cumulative_filled().raw();
    let locked = record.remaining().raw();
    if matches!(record.state(), S::UnknownRecovery) {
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
    // A sealed order's fees are in its lots: each named fill's own, and each
    // unnamed step's share of the budget (`storage::budget_fee`).
    let fee = if record.state().is_terminal() {
        0
    } else {
        handoff.plan.fee_budget.raw()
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

/// Recomputes the account's derived capital columns from the lot journal.
///
/// The conservation identity is
/// `cash = opening + realized_net_pnl − deployed − reserved − open_fee_basis`
/// (`IMP-40` §8). The fee term is the entry fee still attached to open
/// inventory and nothing else: `LotLedger::reduce_lot` subtracts the released
/// entry fee and the exit fee when it computes realized P&L, so the fees of
/// settled exits are already inside `realized_pnl` and charging the cumulative
/// `accrued_fee` here would deduct every one of them twice
/// (`GPT-AUTO-CHECK-0056` P1-1). The cumulative total is still written, as
/// reporting evidence, to a column the identity does not read.
fn revalue_account(tx: &Transaction<'_>, account: &str) -> Result<()> {
    let terms = account_terms(tx, account)?;
    write_terms(tx, account, &terms)
}

/// The account's capital terms as its lot journal, its live reservations and (generation 29)
/// its broker restatements state them — read-only ([`revalue_account`] writes them).
#[derive(Clone, Copy)]
struct Terms {
    deployed: i64,
    reserved: i64,
    pnl: i64,
    open_fee_basis: i64,
    accrued_fee: i64,
    /// The restatements' term; `None` on a file without the column (before generation 29).
    restated: Option<i64>,
}

impl Terms {
    /// The free cash the identity leaves of `opening`.
    fn cash(&self, opening: i64) -> Result<i64> {
        opening
            .checked_add(self.restated.unwrap_or(0))
            .and_then(|cash| cash.checked_add(self.pnl))
            .and_then(|cash| cash.checked_sub(self.deployed))
            .and_then(|cash| cash.checked_sub(self.reserved))
            .and_then(|cash| cash.checked_sub(self.open_fee_basis))
            .ok_or_else(|| invalid("cash overflow"))
    }
}

fn account_terms(tx: &Transaction<'_>, account: &str) -> Result<Terms> {
    let mut deployed = 0_i64;
    let mut open_fee_basis = 0_i64;
    let mut accrued_fee = 0_i64;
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
                // The cost of a share fraction a capital action left stays deployed until
                // its cash in lieu arrives (`plan/LIVE.md` LIVE-12).
                deployed = deployed
                    .checked_add(lot.cost_basis().raw())
                    .and_then(|d| d.checked_add(lot.in_lieu_pending().raw()))
                    .ok_or_else(|| invalid("deployed overflow"))?;
                open_fee_basis = open_fee_basis
                    .checked_add(lot.entry_fee_basis().raw())
                    .ok_or_else(|| invalid("fee basis overflow"))?;
                accrued_fee = accrued_fee
                    .checked_add(lot.accrued_fee().raw())
                    .ok_or_else(|| invalid("fee overflow"))?;
                pnl = pnl
                    .checked_add(lot.realized_pnl().raw())
                    .ok_or_else(|| invalid("pnl overflow"))?;
            }
        }
    }
    let reserved:i64=tx.query_row("SELECT COALESCE(sum(amount_raw),0) FROM capital_reservations WHERE account_id=?1 AND state NOT IN ('REJECT','COMMITTED','RELEASED','EXPIRED')",[account],|r|r.get(0))?;
    // Generation 29 (FIX-1025 A9/A10): the broker's restatements are the identity's own term,
    // `opening + restated = cash + reserved + deployed + fee basis − realized`. The
    // generation-7 repair (`revalue_migrated_accounts`) runs on a file without the column.
    let column: i64 = tx.query_row(
        "SELECT count(*) FROM pragma_table_info('execution_accounts') WHERE name='restated_raw'",
        [],
        |r| r.get(0),
    )?;
    // The term is the restatements' own sum (FIX-1025 A10): a lot book's cost change and a
    // cash restatement's change each move it; a fee restatement moves cash by the fee terms.
    let restated = if column == 0 {
        None
    } else {
        Some(tx.query_row(
            "SELECT COALESCE(SUM(after_raw-before_raw),0) FROM execution_restatements \
             WHERE account_id=?1 AND kind IN ('LOT_BOOK','CASH')",
            [account],
            |r| r.get::<_, i64>(0),
        )?)
    };
    Ok(Terms {
        deployed,
        reserved,
        pnl,
        open_fee_basis,
        accrued_fee,
        restated,
    })
}

/// Writes `terms` as `account`'s capital columns (`revision + 1`).
fn write_terms(tx: &Transaction<'_>, account: &str, terms: &Terms) -> Result<()> {
    let Terms {
        deployed,
        reserved,
        pnl,
        open_fee_basis,
        accrued_fee,
        restated,
    } = *terms;
    match restated {
        None => tx.execute("UPDATE execution_accounts SET cash_raw=opening_raw+?4-?2-?3-?5,deployed_raw=?2,reserved_raw=?3,realized_pnl_raw=?4,open_fee_basis_raw=?5,accrued_fee_raw=?6,revision=revision+1 WHERE account_id=?1",params![account,deployed,reserved,pnl,open_fee_basis,accrued_fee])?,
        Some(term) => tx.execute("UPDATE execution_accounts SET restated_raw=?7,cash_raw=opening_raw+?7+?4-?2-?3-?5,deployed_raw=?2,reserved_raw=?3,realized_pnl_raw=?4,open_fee_basis_raw=?5,accrued_fee_raw=?6,revision=revision+1 WHERE account_id=?1",params![account,deployed,reserved,pnl,open_fee_basis,accrued_fee,term])?,
    };
    Ok(())
}

/// One broker statement the runtime's ledger takes (`execution_restatements`, generation 29,
/// FIX-1025 A9/A10; 정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Restatement {
    /// A lot's book set to the broker's holding of its pair ([`LotLedger::restate_lot`]).
    LotBook {
        /// The pair's instrument.
        instrument: stock_domain::instrument::InstrumentId,
        /// The lot.
        lot_id: LotId,
        /// The shares the broker holds for it.
        qty: Qty,
        /// What the broker states they cost (매입금액), at the lot's money scale.
        cost_basis: Money,
    },
    /// One fill's fee on one lot set to its share of the broker's day of fees and tax
    /// ([`LotLedger::restate_fee`]).
    LotFee {
        /// The pair's instrument.
        instrument: stock_domain::instrument::InstrumentId,
        /// The lot.
        lot_id: LotId,
        /// The fill.
        fill_id: FillId,
        /// Its fee on the lot after the restatement, at the lot's money scale.
        fee: Money,
    },
    /// The broker's fees and tax of the account's day (KIS 잔고 `thdt_tlex_amt`) from `from_ns`
    /// (the market's local midnight) to the answer: divided over the lots' parts of that span's
    /// fills by notional, each a fee restatement of its fill on its lot (lead decision (c)).
    DayFees {
        /// The day's first instant (wall ns).
        from_ns: i64,
        /// The broker's total, at the account's money scale.
        fees: Money,
    },
    /// The account's free cash set to the broker's orderable cash less the buys sent since
    /// that answer.
    Cash {
        /// The free cash, at the account's money scale.
        cash: Money,
    },
    /// One fill's price set to the one the broker's own record states, where the ledger took a
    /// wrong one (generation 30, 정민님 2026-10-27): a `FILL_PRICE` row; every rebuild of the
    /// lot book replays the fill at `price` ([`restated_prices`]). The lot event and execd's
    /// fill row keep what was received.
    FillPrice {
        /// The pair's instrument.
        instrument: stock_domain::instrument::InstrumentId,
        /// The lot event's fill.
        fill_id: FillId,
        /// The price, at the lot event's price scale.
        price: Price,
    },
}

/// What [`restate`] did with each statement handed to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restated {
    /// Rows written.
    pub written: usize,
    /// Statements the ledger already agreed with: nothing written.
    pub unchanged: usize,
    /// Statements refused, with why: nothing written for them.
    pub refused: Vec<String>,
    /// Statements that wait for a later answer: the account moved since this one (a fill, or
    /// for the cash any event), the cash was already restated from it or a later one, or a
    /// fill of the day is not on a lot yet. Nothing written; not a refusal.
    pub waited: usize,
}

/// Writes `account`'s broker statements (`execution_restatements`, append-only, one row each,
/// in order), inside the caller's transaction: a lot's book (its `open_positions` row takes the
/// shares and the average, `state_revision + 1`), a fill's fee, the free cash — each only where
/// the ledger states otherwise — then the account's capital columns once. `observed_at_ns` is
/// the broker answer's own instant, `source` the answer.
///
/// A statement the ledger refuses (an unknown or closed lot, a fill the lot never applied, a
/// fee or a cost the lot cannot take, a figure off the account's scale) is reported and
/// skipped, the others written.
pub(crate) fn restate(
    tx: &Transaction<'_>,
    account: &str,
    statements: &[Restatement],
    observed_at_ns: i64,
    source: &str,
    now_ns: i64,
) -> Result<Restated> {
    let mut out = Restated::default();
    let scale: Option<(u8, i64)> = tx
        .query_row(
            "SELECT scale,cash_raw FROM execution_accounts WHERE account_id=?1",
            [account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((scale, _)) = scale else {
        return Err(invalid("capital account is not initialized"));
    };
    // The terms a cash statement left, while no later statement moved them.
    let mut settled: Option<Terms> = None;
    for statement in statements {
        let written_before = out.written;
        match statement {
            Restatement::LotBook {
                instrument,
                lot_id,
                qty,
                cost_basis,
            } => {
                let mut books = books(tx, account, instrument)?;
                let Ok(ledger) = ledger_of(&mut books, lot_id) else {
                    out.refused
                        .push(format!("{lot_id}: no book of {instrument} holds the lot"));
                    continue;
                };
                match ledger.restate_lot(lot_id, *qty, *cost_basis) {
                    Ok(stock_execution::LotRestated::Unchanged) => out.unchanged += 1,
                    Ok(stock_execution::LotRestated::Restated {
                        qty_before,
                        cost_before,
                    }) => {
                        let after = last_lot_event(tx, account, instrument.as_str())?;
                        tx.execute(
                            "INSERT INTO execution_restatements (account_id,kind,instrument_id,lot_id,\
                             qty_before,qty_after,before_raw,after_raw,scale,after_causal_seq,\
                             observed_at_ns,applied_at_ns,source) \
                             VALUES (?1,'LOT_BOOK',?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                            params![
                                account,
                                instrument.as_str(),
                                lot_id.as_str(),
                                qty_before.raw(),
                                qty.raw(),
                                cost_before.raw(),
                                cost_basis.raw(),
                                cost_basis.scale(),
                                after,
                                observed_at_ns,
                                now_ns,
                                source
                            ],
                        )?;
                        let lot = ledger
                            .lot(lot_id)
                            .ok_or_else(|| invalid("a restated lot left its book"))?;
                        let changed = tx.execute(
                            "UPDATE open_positions SET qty_raw=?2,avg_price_raw=?3,updated_at_ns=?4,\
                             state_revision=state_revision+1 WHERE position_id=?1",
                            params![
                                format!("{account}:{}", lot_id.as_str()),
                                lot.qty().raw(),
                                lot.avg_cost().raw(),
                                now_ns
                            ],
                        )?;
                        if changed != 1 {
                            return Err(invalid("a restated lot has no open position row"));
                        }
                        out.written += 1;
                    }
                    Err(error) => out.refused.push(format!("{lot_id}: {error}")),
                }
            }
            Restatement::LotFee {
                instrument,
                lot_id,
                fill_id,
                fee,
            } => {
                let at = Stated {
                    observed_at_ns,
                    source,
                    now_ns,
                };
                restate_fee(
                    tx, account, instrument, lot_id, fill_id, *fee, &at, &mut out,
                )?;
            }
            Restatement::DayFees { from_ns, fees } => {
                if fees.scale() != scale || fees.raw() < 0 {
                    out.refused
                        .push("the day's fees off the account's scale or below zero".to_owned());
                    continue;
                }
                // A fill since the answer is not in its total yet.
                if moved_since(tx, account, observed_at_ns, true)? {
                    out.waited += 1;
                    continue;
                }
                let at = Stated {
                    observed_at_ns,
                    source,
                    now_ns,
                };
                match day_fee_shares(tx, account, *from_ns, observed_at_ns, *fees)? {
                    DayShares::Shares(shares) => {
                        for (instrument, lot_id, fill_id, fee) in shares {
                            restate_fee(
                                tx,
                                account,
                                &instrument,
                                &lot_id,
                                &fill_id,
                                fee,
                                &at,
                                &mut out,
                            )?;
                        }
                    }
                    DayShares::Wait => out.waited += 1,
                    DayShares::Refused(why) => out.refused.push(why),
                }
            }
            Restatement::Cash { cash } => {
                if cash.scale() != scale || cash.raw() < 0 {
                    out.refused
                        .push("cash off the account's scale or below zero".to_owned());
                    continue;
                }
                // One answer restates the cash once, and only while nothing has moved the
                // account's cash or reservations since it: an answer that old would undo a
                // fill, a release or a send the ledger already holds.
                let last: Option<i64> = tx.query_row(
                    "SELECT max(observed_at_ns) FROM execution_restatements \
                     WHERE account_id=?1 AND kind='CASH'",
                    [account],
                    |r| r.get(0),
                )?;
                if last.is_some_and(|last| last >= observed_at_ns)
                    || moved_since(tx, account, observed_at_ns, false)?
                {
                    out.waited += 1;
                    continue;
                }
                // The free cash now, this transaction's earlier statements included — read, not
                // written: an answer that agrees moves no revision.
                let terms = account_terms(tx, account)?;
                let Some(term) = terms.restated else {
                    out.refused
                        .push("the ledger has no restated term (before generation 29)".to_owned());
                    continue;
                };
                let opening: i64 = tx.query_row(
                    "SELECT opening_raw FROM execution_accounts WHERE account_id=?1",
                    [account],
                    |r| r.get(0),
                )?;
                let current = terms.cash(opening)?;
                if current == cash.raw() {
                    out.unchanged += 1;
                    continue;
                }
                let Some(delta) = cash.raw().checked_sub(current) else {
                    out.refused
                        .push("the cash restatement overflows".to_owned());
                    continue;
                };
                let after: i64 = tx.query_row(
                    "SELECT COALESCE(max(causal_seq),0) FROM execution_lot_events WHERE account_id=?1",
                    [account],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO execution_restatements (account_id,kind,before_raw,after_raw,\
                     scale,after_causal_seq,observed_at_ns,applied_at_ns,source) \
                     VALUES (?1,'CASH',?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        account,
                        current,
                        cash.raw(),
                        scale,
                        after,
                        observed_at_ns,
                        now_ns,
                        source
                    ],
                )?;
                out.written += 1;
                // The terms just read, with the cash's own term: the columns without a second
                // replay of the books.
                settled = Some(Terms {
                    restated: Some(
                        term.checked_add(delta)
                            .ok_or_else(|| invalid("restated term overflow"))?,
                    ),
                    ..terms
                });
                continue;
            }
            Restatement::FillPrice {
                instrument,
                fill_id,
                price,
            } => {
                let at = Stated {
                    observed_at_ns,
                    source,
                    now_ns,
                };
                restate_fill_price(tx, account, instrument, fill_id, *price, &at, &mut out)?;
            }
        }
        // A lot, fee or price statement this call wrote moves the terms: replayed at the end.
        if out.written > written_before {
            settled = None;
        }
    }
    match settled {
        Some(terms) if out.written > 0 => write_terms(tx, account, &terms)?,
        _ if out.written > 0 => revalue_account(tx, account)?,
        _ => {}
    }
    Ok(out)
}

/// The broker answer a restatement row records: its instant, its source, and when it is written.
struct Stated<'a> {
    observed_at_ns: i64,
    source: &'a str,
    now_ns: i64,
}

/// Sets `lot_id`'s fee of `fill_id` to `fee` ([`LotLedger::restate_fee`], one `LOT_FEE` row) —
/// unless it already is, or the lot refuses it (named in `out`).
#[allow(clippy::too_many_arguments)]
fn restate_fee(
    tx: &Transaction<'_>,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    lot_id: &LotId,
    fill_id: &FillId,
    fee: Money,
    at: &Stated<'_>,
    out: &mut Restated,
) -> Result<()> {
    let mut books = books(tx, account, instrument)?;
    let Ok(ledger) = ledger_of(&mut books, lot_id) else {
        out.refused
            .push(format!("{lot_id}: no book of {instrument} holds the lot"));
        return Ok(());
    };
    let Some(before) = fill_fee(tx, account, ledger, lot_id, fill_id)? else {
        out.refused
            .push(format!("{lot_id}: the lot never applied fill {fill_id}"));
        return Ok(());
    };
    if fee.scale() != before.scale() {
        out.refused
            .push(format!("{lot_id}: fee of {fill_id} off the lot's scale"));
        return Ok(());
    }
    if fee == before {
        out.unchanged += 1;
        return Ok(());
    }
    if fee.raw() < 0 {
        out.refused
            .push(format!("{lot_id}: negative fee of {fill_id}"));
        return Ok(());
    }
    let Some(delta) = fee.raw().checked_sub(before.raw()) else {
        out.refused
            .push(format!("{lot_id}: fee of {fill_id} overflows"));
        return Ok(());
    };
    if let Err(error) = ledger.restate_fee(lot_id, fill_id, Money::new(delta, fee.scale())?) {
        out.refused.push(format!("{lot_id}: {error}"));
        return Ok(());
    }
    let after = last_lot_event(tx, account, instrument.as_str())?;
    tx.execute(
        "INSERT INTO execution_restatements (account_id,kind,instrument_id,lot_id,\
         fill_id,before_raw,after_raw,scale,after_causal_seq,observed_at_ns,\
         applied_at_ns,source) \
         VALUES (?1,'LOT_FEE',?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            account,
            instrument.as_str(),
            lot_id.as_str(),
            fill_id.as_str(),
            before.raw(),
            fee.raw(),
            fee.scale(),
            after,
            at.observed_at_ns,
            at.now_ns,
            at.source
        ],
    )?;
    out.written += 1;
    Ok(())
}

/// Sets the price `account`'s lot book replays `fill_id` at to `price` (one `FILL_PRICE` row,
/// generation 30): what it replays at now — the lot event's price as received, or the latest
/// restatement's — is the row's before. The same price again is unchanged. Refused, nothing
/// written (named in `out`): no lot event of `instrument` names the fill, a price off the
/// event's scale or not positive, an allocation that names no lot, or a price the pair's lot
/// book cannot replay.
fn restate_fill_price(
    tx: &Transaction<'_>,
    account: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    fill_id: &FillId,
    price: Price,
    at: &Stated<'_>,
    out: &mut Restated,
) -> Result<()> {
    let event: Option<(String, i64, u8)> = tx
        .query_row(
            "SELECT allocator_json,price_raw,price_scale FROM execution_lot_events \
             WHERE account_id=?1 AND instrument_id=?2 AND fill_id=?3",
            params![account, instrument.as_str(), fill_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((allocator, recorded_raw, recorded_scale)) = event else {
        out.refused.push(format!(
            "{fill_id}: no lot event of {instrument} names the fill"
        ));
        return Ok(());
    };
    if price.scale() != recorded_scale || price.raw() <= 0 {
        out.refused.push(format!(
            "{fill_id}: price {}·10^-{} off the lot event's scale {recorded_scale} or not positive",
            price.raw(),
            price.scale()
        ));
        return Ok(());
    }
    let before = match restated_prices(tx, account)?.remove(fill_id.as_str()) {
        Some(restated) => restated,
        None => Price::new(recorded_raw, recorded_scale)?,
    };
    if before == price {
        out.unchanged += 1;
        return Ok(());
    }
    let allocator: FillAllocator = decode(&allocator)?;
    let Some(lot_id) = allocator
        .applied(fill_id)
        .and_then(|allocations| allocations.iter().find_map(|row| row.lot_id().cloned()))
    else {
        out.refused
            .push(format!("{fill_id}: its allocation names no lot"));
        return Ok(());
    };
    let after = last_lot_event(tx, account, instrument.as_str())?;
    // The row and the pair's replay at the new price stand or fall together.
    tx.execute_batch("SAVEPOINT fill_price")?;
    tx.execute(
        "INSERT INTO execution_restatements (account_id,kind,instrument_id,lot_id,\
         fill_id,before_raw,after_raw,scale,after_causal_seq,observed_at_ns,\
         applied_at_ns,source) \
         VALUES (?1,'FILL_PRICE',?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
        params![
            account,
            instrument.as_str(),
            lot_id.as_str(),
            fill_id.as_str(),
            before.raw(),
            price.raw(),
            price.scale(),
            after,
            at.observed_at_ns,
            at.now_ns,
            at.source
        ],
    )?;
    if let Err(error) = books(tx, account, instrument) {
        tx.execute_batch("ROLLBACK TO fill_price; RELEASE fill_price")?;
        out.refused.push(format!(
            "{fill_id}: the lot book cannot replay {}·10^-{}: {error}",
            price.raw(),
            price.scale()
        ));
        return Ok(());
    }
    tx.execute_batch("RELEASE fill_price")?;
    out.written += 1;
    Ok(())
}

/// The prices `account`'s fills replay at where a `FILL_PRICE` row restated them (generation
/// 30), by the lot event's fill id — the latest row's. Empty for a file without the table
/// (`revalue_account` as a migration repair runs before generation 29 created it).
pub(crate) fn restated_prices(conn: &Connection, account: &str) -> Result<BTreeMap<String, Price>> {
    restated_prices_skipping(conn, account, &BTreeSet::new())
}

/// [`restated_prices`] without the rows `skip` names (by `restatement_seq`).
fn restated_prices_skipping(
    conn: &Connection,
    account: &str,
    skip: &BTreeSet<i64>,
) -> Result<BTreeMap<String, Price>> {
    let mut prices = BTreeMap::new();
    if !table_exists(conn, "execution_restatements")? {
        return Ok(prices);
    }
    let mut stmt = conn.prepare(
        "SELECT restatement_seq, fill_id, after_raw, scale FROM execution_restatements \
         WHERE account_id=?1 AND kind='FILL_PRICE' ORDER BY restatement_seq",
    )?;
    let rows = stmt.query_map([account], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, u8>(3)?,
        ))
    })?;
    for row in rows {
        let (seq, fill, raw, scale) = row?;
        if skip.contains(&seq) {
            continue;
        }
        prices.insert(fill, Price::new(raw, scale)?);
    }
    Ok(prices)
}

/// Whether an execution event of `account` occurred at or after `at_ns` — a fill or a
/// reconciliation only when `fills_only`, any event otherwise (a send, a release, a cancel move
/// the cash and the reservations too).
fn moved_since(tx: &Transaction<'_>, account: &str, at_ns: i64, fills_only: bool) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_events e \
         JOIN execution_intents i ON i.intent_id=e.intent_id \
         WHERE i.account_id=?1 AND e.occurred_at_ns >= ?2 \
         AND (?3 = 0 OR json_type(e.event_json,'$.event.Fill') IS NOT NULL \
              OR json_type(e.event_json,'$.event.ReconcileResolved') IS NOT NULL))",
        params![account, at_ns, i64::from(fills_only)],
        |r| r.get(0),
    )?)
}

/// What the broker's day of fees and tax comes to on each lot's part of each fill
/// ([`Restatement::DayFees`]).
enum DayShares {
    /// Each lot's fee of each fill of the day: `(instrument, lot, fill, fee)`, summing to the
    /// broker's total.
    Shares(Vec<(stock_domain::instrument::InstrumentId, LotId, FillId, Money)>),
    /// A fill of the day is not on a lot yet: its share has nowhere to go until it is.
    Wait,
    /// The total cannot be divided over the fills here, and why.
    Refused(String),
}

/// `fees` — the broker's fees and tax of `account`'s day from `from_ns` to its answer at
/// `until_ns` — divided over every lot's part of every fill of that span by notional (the
/// fill's price × the lot's shares of it), largest remainder (earliest fill, then fill id, then
/// lot id, first on a tie), so the parts sum to `fees` exactly (FIX-1025 A10 lead decision (c):
/// a sell's estimated fee of 0 takes its share). The fills are the named fills execd reported
/// (`execution_events` `Fill`, when it reported them) and the unnamed steps
/// ([`unnamed_step_instants`], when they were seen).
fn day_fee_shares(
    tx: &Transaction<'_>,
    account: &str,
    from_ns: i64,
    until_ns: i64,
    fees: Money,
) -> Result<DayShares> {
    let mut instants: BTreeMap<String, i64> = BTreeMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT e.event_json FROM execution_events e \
             JOIN execution_intents i ON i.intent_id=e.intent_id \
             WHERE i.account_id=?1 AND e.occurred_at_ns >= ?2 AND e.occurred_at_ns <= ?3 \
             AND json_type(e.event_json,'$.event.Fill') IS NOT NULL ORDER BY e.causal_seq",
        )?;
        let bodies = stmt
            .query_map(params![account, from_ns, until_ns], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for body in bodies {
            let update: ExecutionUpdate = decode(&body)?;
            if let stock_execution::OrderEvent::Fill { fill_id, .. } = &update.event {
                instants
                    .entry(fill_id.as_str().to_owned())
                    .or_insert(update.occurred_at_ns);
            }
        }
    }
    for (id, at) in unnamed_step_instants(tx, account)? {
        if (from_ns..=until_ns).contains(&at) {
            instants.entry(id).or_insert(at);
        }
    }
    // (instant, fill, lot) → (instrument, price raw, price scale, the lot's shares of it)
    type Part = (String, i64, u8, i64);
    let mut parts: BTreeMap<(i64, String, String), Part> = BTreeMap::new();
    let mut lot_event = tx.prepare(
        "SELECT instrument_id, allocator_json, price_raw, price_scale FROM execution_lot_events \
         WHERE account_id=?1 AND fill_id=?2",
    )?;
    // A fill's notional at the price the book replays it at.
    let prices = restated_prices(tx, account)?;
    for (fill, at) in &instants {
        let row: Option<(String, String, i64, u8)> = lot_event
            .query_row(params![account, fill], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        let Some((instrument, allocator, recorded_raw, recorded_scale)) = row else {
            return Ok(DayShares::Wait);
        };
        let (price_raw, price_scale) = match prices.get(fill.as_str()) {
            Some(restated) => (restated.raw(), restated.scale()),
            None => (recorded_raw, recorded_scale),
        };
        let allocator: FillAllocator = decode(&allocator)?;
        let fill_id = FillId::new(fill.clone()).map_err(invalid)?;
        let Some(allocations) = allocator.applied(&fill_id) else {
            return Ok(DayShares::Wait);
        };
        for allocation in allocations {
            let Some(lot) = allocation.lot_id() else {
                return Ok(DayShares::Wait);
            };
            let part = parts
                .entry((*at, fill.clone(), lot.as_str().to_owned()))
                .or_insert((instrument.clone(), price_raw, price_scale, 0));
            part.3 = part
                .3
                .checked_add(allocation.allocated_qty().raw())
                .ok_or_else(|| invalid("a fill's shares overflow"))?;
        }
    }
    if parts.is_empty() {
        return Ok(if fees.raw() == 0 {
            DayShares::Shares(Vec::new())
        } else {
            DayShares::Refused(format!(
                "the broker states {} of fees and tax for the day, and no fill of the day is here",
                fees.raw()
            ))
        });
    }
    let top = parts.values().map(|part| part.2).max().unwrap_or(0);
    let mut weights: Vec<i128> = Vec::with_capacity(parts.len());
    for (_, price_raw, price_scale, qty) in parts.values() {
        let weight = 10_i128
            .checked_pow(u32::from(top - price_scale))
            .and_then(|lift| i128::from(*price_raw).checked_mul(lift))
            .and_then(|price| price.checked_mul(i128::from(*qty)))
            .filter(|weight| *weight >= 0)
            .ok_or_else(|| invalid("a fill's notional overflows"))?;
        weights.push(weight);
    }
    let total = weights
        .iter()
        .try_fold(0_i128, |sum, weight| sum.checked_add(*weight))
        .ok_or_else(|| invalid("the day's notional overflows"))?;
    if total <= 0 {
        return Ok(DayShares::Refused(
            "the day's fills here carry no notional to divide the fees by".to_owned(),
        ));
    }
    let f = i128::from(fees.raw());
    let mut shares: Vec<i128> = Vec::with_capacity(weights.len());
    let mut remainders: Vec<(i128, usize)> = Vec::with_capacity(weights.len());
    for (index, weight) in weights.iter().enumerate() {
        let product = f
            .checked_mul(*weight)
            .ok_or_else(|| invalid("the fee division overflows"))?;
        shares.push(product / total);
        remainders.push((product % total, index));
    }
    let given: i128 = shares.iter().sum();
    let left = usize::try_from(f - given).map_err(|_| invalid("the fee remainder"))?;
    // Largest remainder first; on a tie, the part's own order (earliest fill, fill id, lot id).
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, index) in remainders.into_iter().take(left) {
        shares[index] += 1;
    }
    let mut out = Vec::with_capacity(parts.len());
    for (((_, fill, lot), (instrument, ..)), share) in parts.into_iter().zip(shares) {
        out.push((
            stock_domain::instrument::InstrumentId::new(instrument)?,
            LotId::new(lot).map_err(invalid)?,
            FillId::new(fill).map_err(invalid)?,
            Money::new(
                i64::try_from(share).map_err(|_| invalid("a fee share overflows"))?,
                fees.scale(),
            )?,
        ));
    }
    Ok(DayShares::Shares(out))
}

/// The pair's last lot event (`0` for none): where a restatement of it falls on a rebuild.
fn last_lot_event(tx: &Transaction<'_>, account: &str, instrument: &str) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT COALESCE(max(causal_seq),0) FROM execution_lot_events WHERE account_id=?1 AND instrument_id=?2",
        params![account, instrument],
        |r| r.get(0),
    )?)
}

/// The fee `lot_id` carries for `fill_id` now: its last `LOT_FEE` restatement's, else the
/// allocation's own; `None` for a fill the lot never applied.
fn fill_fee(
    tx: &Transaction<'_>,
    account: &str,
    ledger: &LotLedger,
    lot_id: &LotId,
    fill_id: &FillId,
) -> Result<Option<Money>> {
    let Some(own) = ledger.lot(lot_id).and_then(|lot| {
        lot.actions()
            .iter()
            .find(|action| action.fill_id() == fill_id)
            .map(stock_execution::VirtualFillAllocation::allocated_fee)
    }) else {
        return Ok(None);
    };
    let restated: Option<(i64, i64)> = tx
        .query_row(
            "SELECT after_raw,scale FROM execution_restatements WHERE account_id=?1 \
             AND kind='LOT_FEE' AND lot_id=?2 AND fill_id=?3 ORDER BY restatement_seq DESC LIMIT 1",
            params![account, lot_id.as_str(), fill_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(Some(match restated {
        Some((raw, scale)) => Money::new(
            raw,
            u8::try_from(scale).map_err(|_| invalid("restatement scale"))?,
        )?,
        None => own,
    }))
}

/// Restates every account's derived capital columns from the lot journal.
///
/// The generation-7 fee split (`stock_domain::sqlite::migrate`'s
/// `RUNTIME_ACCOUNT_FEES_6_TO_7`) has only the single generation-6 `fees_raw` to carry
/// into both fee terms, so it over-states `open_fee_basis_raw` — and therefore
/// under-states `cash_raw` — for every account that has already reduced a lot.
/// `execution_lot_events` crosses that step intact and is the authority for both terms,
/// so `DurableExecution::open` hands this function to the migration as its
/// `stock_domain::sqlite::migrate::MigrationRepair`: it runs inside the migration
/// transaction, after the fee-split step and before `PRAGMA user_version = 7`. The
/// restated rows and the generation that needs them therefore commit once — an
/// interrupted boot rolls both back and the next one repeats both, so no run can find a
/// current file still holding the basis the migration guessed (GPT-AUTO-CHECK-0063 P0-2,
/// IN-0023 restart parity).
///
/// Accounts with no lots restate to their own values, minus the fee basis a migration
/// invented; the revision advances exactly once, as for any other authoritative write.
pub(crate) fn revalue_migrated_accounts(tx: &Transaction<'_>) -> Result<()> {
    let accounts = {
        let mut stmt = tx.prepare("SELECT account_id FROM execution_accounts")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for account in &accounts {
        revalue_account(tx, account)?;
    }
    Ok(())
}

/// Most renewed answers one renewal frame carries.
pub(crate) const MAX_RENEWED_TRUTHS: usize = 256;

/// The runtime's receipt of a renewal (`TruthRenewal`): each entry's full
/// observation is rebuilt from the answer this file holds for its pair and
/// judged by [`runtime_truth`], exactly as the full frame would have been — the
/// same position check against the local book, the same handoff resolution,
/// the same stored truth. An entry whose pair holds no answer, or another
/// answer than the one it renews, is refused with the whole frame: a renewal
/// is never applied to evidence it was not made from.
pub(crate) fn runtime_renewal(
    tx: &Transaction<'_>,
    renewal: &TruthRenewal,
    now: i64,
) -> Result<()> {
    validate_renewal(renewal)?;
    for entry in &renewal.entries {
        let held: Option<String> = tx
            .query_row(
                "SELECT evidence_json FROM execution_truth WHERE account_id=?1 AND instrument_id=?2",
                params![entry.account_id, entry.instrument_id.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(held) = held else {
            return Err(invalid("truth renewal without a held answer"));
        };
        let held: ReconcileObservation = serde_json::from_str(&held).map_err(invalid)?;
        let Some(observation) = entry.renew(&held).map_err(invalid)? else {
            return Err(invalid(
                "truth renewal of an answer the runtime does not hold",
            ));
        };
        runtime_truth(tx, &observation, now)?;
    }
    Ok(())
}

/// A renewal names at least one and at most [`MAX_RENEWED_TRUTHS`] answers,
/// each pair once.
pub(crate) fn validate_renewal(renewal: &TruthRenewal) -> Result<()> {
    let mut pairs = BTreeSet::new();
    if renewal.entries.is_empty()
        || renewal.entries.len() > MAX_RENEWED_TRUTHS
        || !renewal.entries.iter().all(|entry| {
            !entry.observation_id.trim().is_empty()
                && pairs.insert((entry.account_id.as_str(), entry.instrument_id.as_str()))
        })
    {
        return Err(invalid("invalid truth renewal"));
    }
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
        // Shares a broker row counted without a fill id are the order's own
        // and sit in its lots (`storage::lot_fill`), so they agree with the
        // broker like any other; a fill held for attribution, or an order in
        // recovery, does not.
        matched &= record.pending_attribution().is_empty()
            && record.state() != stock_domain::execution::OrderState::UnknownRecovery;
        // An order preflight refused never reached the venue (no broker order
        // id, nothing filled): no listing names it, so it is judged like one
        // that was never submitted — execd's rule.
        let never_submitted = record.order_id().is_none()
            && record.state().is_terminal()
            && record.cumulative_filled().raw() == 0;
        if !never_submitted
            && !matches!(
                record.state(),
                stock_domain::execution::OrderState::Intent
                    | stock_domain::execution::OrderState::Preflight
            )
        {
            let present = observation.orders.iter().any(|o| {
                o.intent_id == *id
                    && Some(&o.broker_order_id) == record.order_id()
                    && o.cumulative_filled == record.cumulative_filled()
                    && o.state == record.state()
                    && o.cancelled == record.cancelled()
            });
            // Same rule as execd: a sealed order is expected to be absent from an
            // open-order listing and only from that listing.
            let sealed = record.state().is_terminal() && record.pending_attribution().is_empty();
            matched &= present || (sealed && observation.scope == ObservationScope::OpenOrders);
        }
    }
    matched &= observation
        .orders
        .iter()
        .all(|o| ids.contains(&o.intent_id));
    // Broker truth that agrees with the local book is the second way a
    // protective handoff can be discharged: the reduction it asked for is
    // confirmed by the counterparty, not only by our own journal. A
    // disagreeing observation resolves nothing.
    if matched {
        resolve_protect_handoffs(
            tx,
            &observation.account_id,
            Resolution::Reconcile(&observation.observation_id),
            observation.observed_at_ns,
        )?;
    }
    store_truth(tx, observation, matched)
}
