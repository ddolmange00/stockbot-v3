use rusqlite::{Connection, OptionalExtension, params};
use stock_domain::execution::OrderState;
use stock_domain::human::ActionActor;
use stock_domain::{error::DomainError, numeric::Fixed};
use stock_execution::{OrderKind, TimeInForce};
use stock_position::Side;
use stock_runtime::human::{
    AccountControl, HumanEffect, HumanHandoff, HumanOrderType, HumanReceipt, HumanRequest,
    HumanSide, OrderControl, PositionControl, bind_peer, evaluate, refusal,
};
use stock_runtime::lifecycle::ServiceKind;
use stock_surface::{AccountId, ActorAuth, EntityKind};

use super::DurableExecution;
use super::chain::{cancel_attempts, refused_cancels};
use crate::execution::{KillView, Resolution, resolve_protect_handoffs};
use crate::human::{invalid, json, parse};
use crate::service::{HostError, Result, Time, Wire};

/// The account's durable controls as every new-risk gate reads them.
///
/// `STRATEGY.md` §8: an account nobody ever put a control on is
/// [`KillView::Absent`] — inactive — while rows that cannot be read, contradict
/// each other or contradict the receipt that produced them are
/// [`KillView::Unreadable`], which the gates treat as engaged. The pause follows
/// the same rule: no control row is no pause, an unreadable one is a pause in
/// force. The reader is [`account`], the one `HostService::account_control`
/// uses; only its "absent" answer is interpreted differently here.
pub(crate) fn kill_view(conn: &Connection, account_id: &str) -> (KillView, bool) {
    match AccountId::new(account_id)
        .map_err(invalid)
        .and_then(|id| account(conn, &id))
    {
        Ok(None) => (KillView::Absent, false),
        Ok(Some(control)) => (
            if control.kill_engaged {
                KillView::Engaged
            } else {
                KillView::Clear
            },
            control.paused,
        ),
        Err(_) => (KillView::Unreadable, true),
    }
}

/// The account's engaged scoped kills (`kill_scopes`, lead 46 2026-10-13), each as
/// `<kind>:<id>` (`STRATEGY:S04`, `INSTRUMENT:005930`). A read that fails is an error:
/// the gates then treat the account as killed (fail-closed, as [`kill_view`]).
pub(crate) fn engaged_scopes(
    conn: &Connection,
    account_id: &str,
) -> rusqlite::Result<std::collections::BTreeSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT scope_kind, scope_id FROM kill_scopes WHERE account_id=?1 AND engaged=1",
    )?;
    stmt.query_map([account_id], |r| {
        Ok(format!(
            "{}:{}",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?
        ))
    })?
    .collect()
}

/// The same reader as [`kill_view`], with the control row it read — for the
/// read-only desk (plan/UI.md §22): `Ok(None)` = absent (the open state),
/// `Ok(Some)` = the authoritative control, `Err` = unreadable, which every gate
/// treats as engaged. Read-only: it only queries.
pub(crate) fn account_control(
    conn: &Connection,
    account_id: &str,
) -> std::result::Result<Option<AccountControl>, DomainError> {
    let id = AccountId::new(account_id).map_err(invalid)?;
    account(conn, &id)
}

/// The alert row of an accepted `LIVE_ENABLE` / `LIVE_DISABLE` (F25 LIVE-5,
/// `alert_event` [`ALERT_LIVE_APPROVAL_KIND`]): subject the account, code `ON` / `OFF`, at the
/// receipt's instant, in the account's market — for an OFF of an account this runtime declares
/// no longer, the market of that account's last such row (KR when it has none: one row, as the
/// table's key is `(kind, subject, at_ns)`; `market_declared` false says so) — and its provenance
/// in `detail_json`: the command id, the
/// operator SID the OS stated (`actor_auth`), the command's actor, the sha256 of the request as
/// stored beside this receipt (`human_runtime_receipts.request_json`), the venue and, for an ON,
/// the declaration it was given for. Any other receipt writes nothing.
fn live_approval_alert(
    tx: &rusqlite::Transaction<'_>,
    request: &HumanRequest,
    receipt: &HumanReceipt,
    live: Option<&stock_runtime::human::LiveOn>,
) -> std::result::Result<(), DomainError> {
    use sha2::{Digest, Sha256};
    use stock_domain::sqlite::day_records::{self, ALERT_LIVE_APPROVAL_KIND, AlertEvent};
    let (code, venue, declaration) = match &receipt.result {
        Ok(HumanEffect::LiveEnable {
            venue,
            declaration_sha256,
        }) => ("ON", venue, Some(declaration_sha256)),
        Ok(HumanEffect::LiveDisable { venue }) => ("OFF", venue, None),
        _ => return Ok(()),
    };
    let detail = serde_json::json!({
        "command_id": request.command.command_id().as_str(),
        "operator_sid": request.evidence.actor_auth().map(|auth| auth.principal()),
        "actor": request.command.actor().as_str(),
        "request_sha256": hex::encode(Sha256::digest(json(request)?.as_bytes())),
        "venue": venue,
        "declaration_sha256": declaration,
        "market_declared": live.is_some(),
    })
    .to_string();
    let market = match live {
        Some(live) => live.market.code().to_owned(),
        None => {
            let last: Option<String> = tx
                .query_row(
                    "SELECT market FROM alert_event WHERE kind = ?1 AND subject = ?2                      ORDER BY at_ns DESC LIMIT 1",
                    rusqlite::params![ALERT_LIVE_APPROVAL_KIND, request.account.as_str()],
                    |row| row.get(0),
                )
                .optional()?;
            last.unwrap_or_else(|| stock_domain::market::MarketId::Kr.code().to_owned())
        }
    };
    let session = crate::surface_http::runtime::local_date(&market, receipt.evaluated_at_ns)
        .ok_or_else(|| invalid("the receipt's instant has no market-local date"))?;
    day_records::write_alert_event(
        tx,
        &AlertEvent {
            market,
            kind: ALERT_LIVE_APPROVAL_KIND.to_owned(),
            subject: request.account.as_str().to_owned(),
            symbol: None,
            session,
            at_ns: receipt.evaluated_at_ns,
            code: code.to_owned(),
            detail_json: detail,
        },
    )?;
    Ok(())
}

fn account(
    conn: &Connection,
    id: &AccountId,
) -> std::result::Result<Option<AccountControl>, DomainError> {
    let control:Option<(i64,bool,bool,String,i64)>=conn.query_row("SELECT revision,paused,reconcile_requested,last_command_id,updated_at_ns FROM human_account_control WHERE account_id=?1",[id.as_str()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
    let kill: Option<(i64, String, String, i64)> = conn
        .query_row(
            "SELECT engaged,reason,actor,engaged_at_unix_s FROM kill_switch WHERE account_id=?1",
            [id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let (
        revision,
        paused,
        reconcile_requested,
        last,
        updated_at_ns,
        engaged,
        reason,
        actor,
        engaged_at_unix_s,
    ) = match (control, kill) {
        // Absent means "nobody ever put a control on this account" only while
        // no receipt says otherwise: a control row that some applied command
        // wrote and that is now gone is a lost row, not an account at its
        // open state, and reads as unreadable (STRATEGY.md §8 판독불가=ACTIVE).
        (None, None) => {
            let written: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM human_runtime_receipts WHERE account_id=?1 \
                 AND json_extract(receipt_json,'$.control_after') IS NOT NULL)",
                [id.as_str()],
                |r| r.get(0),
            )?;
            if written {
                return Err(invalid("control rows missing behind an applied receipt"));
            }
            return Ok(None);
        }
        (Some((rev, pause, reconcile, last, at)), Some((engaged, reason, actor, seconds))) => (
            u64::try_from(rev).map_err(|_| invalid("negative control revision"))?,
            pause,
            reconcile,
            last,
            at,
            engaged,
            reason,
            actor,
            seconds,
        ),
        _ => return Err(invalid("missing/contradictory authoritative kill state")),
    };
    if !matches!(engaged, 0 | 1)
        || (engaged == 1 && !paused)
        || reason.trim().is_empty()
        || actor.trim().is_empty()
        || engaged_at_unix_s < 0
        || updated_at_ns <= 0
    {
        return Err(invalid("invalid authoritative kill state"));
    }
    let result = AccountControl {
        account: id.clone(),
        revision,
        kill_engaged: engaged == 1,
        paused,
        reconcile_requested,
        reason,
        actor,
        engaged_at_unix_s,
        updated_at_ns,
    };
    let stored: String = conn.query_row(
        "SELECT receipt_json FROM human_runtime_receipts WHERE command_id=?1 AND account_id=?2",
        params![last, id.as_str()],
        |r| r.get(0),
    )?;
    let receipt: HumanReceipt = parse(&stored)?;
    if receipt.control_after.as_ref() != Some(&result) || receipt.result.is_err() {
        return Err(invalid("kill/control state contradicts atomic receipt"));
    }
    Ok(Some(result))
}

/// The order an `ORDER` command targets (§9-3 `ORDER_CANCEL`, `ORDER_MODIFY`) as this
/// transaction reads it ([`order_of`]). `None` for another target, or an id this runtime holds
/// no order of.
fn order(
    conn: &Connection,
    request: &HumanRequest,
) -> std::result::Result<Option<OrderControl>, DomainError> {
    if request.command.target().kind() != EntityKind::Order {
        return Ok(None);
    }
    Ok(order_of(conn, request.command.target().id().as_str())?.map(|row| row.order))
}

/// The order of intent `id` as this transaction reads it: its intent and record, whether a
/// cancel of it is in flight (an attempt the venue has not refused,
/// `DurableExecution::working_orders`' rule), whether its plan is a person's
/// (`ActionActor::Human` on every intent), its time in force. `None` for an id this
/// runtime holds no order of. The desk's order door reads it too (read-only), to refuse a
/// correction of an order that is no `LIMIT` one before it is sent.
pub(crate) fn order_of(
    conn: &Connection,
    id: &str,
) -> std::result::Result<Option<HumanOrderRow>, DomainError> {
    let held: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_intents WHERE intent_id=?1)",
        [id],
        |r| r.get(0),
    )?;
    if !held {
        return Ok(None);
    }
    let (handoff, record) = crate::execution::load(conn, id)?;
    let order = &handoff.order;
    let attempts = u32::try_from(cancel_attempts(conn, id)?.len())
        .map_err(|_| invalid("cancel attempts exceed u32"))?;
    let cancelling = attempts > refused_cancels(conn, id)?;
    let working = !cancelling
        && matches!(
            record.state(),
            OrderState::Intent
                | OrderState::Preflight
                | OrderState::Submitted
                | OrderState::Ack
                | OrderState::Partial
        );
    let intents = &handoff.plan.intents;
    let human = !intents.is_empty()
        && intents.iter().all(|intent| {
            intent
                .provenance()
                .is_some_and(|provenance| provenance.actor == ActionActor::Human)
        });
    let lot = intents
        .first()
        .and_then(|intent| intent.lot_id())
        .ok_or_else(|| invalid("an order's plan names no lot"))?;
    let filled = record.cumulative_filled();
    Ok(Some(HumanOrderRow {
        order: OrderControl {
            intent_id: id.to_owned(),
            account: AccountId::new(order.account_id()).map_err(invalid)?,
            instrument_id: order.instrument_id().as_str().to_owned(),
            position_id: format!("{}:{}", order.account_id(), lot.as_str()),
            side: match order.side() {
                Side::Buy => HumanSide::Buy,
                Side::Sell => HumanSide::Sell,
            },
            order_type: match order.kind() {
                OrderKind::Market => HumanOrderType::Market,
                OrderKind::Limit => HumanOrderType::Limit,
            },
            limit_price: order
                .limit_price()
                .map(|limit| Fixed::new(limit.raw(), limit.scale()))
                .transpose()?,
            quantity: Fixed::new(order.qty().raw(), order.qty().scale())?,
            filled: Fixed::new(filled.raw(), filled.scale())?,
            working,
            human,
            take_profit: crate::composition::manage::is_take_profit_intent(id),
        },
        cancelling,
        tif: order.tif(),
    }))
}

/// One order of [`human_orders`].
#[derive(Clone, Debug)]
pub(crate) struct HumanOrderRow {
    /// The order as an `ORDER` command is evaluated against ([`order_of`]).
    pub(crate) order: OrderControl,
    /// A cancel of it is in flight: an attempt the venue has not refused.
    pub(crate) cancelling: bool,
    /// Its time in force as placed: a correction's replacement keeps it.
    pub(crate) tif: TimeInForce,
}

/// The orders of `account_id` on `instrument_id` not ended — not `FILLED`, `CANCELLED` or
/// `REJECTED` — in intent order, each read by the rule an `ORDER_CANCEL` / `ORDER_MODIFY` is
/// evaluated by ([`order_of`]): for the desk's cancel / modify popup (84, §9-3 U8), which offers
/// one that is a person's (`human`), `working` and not `cancelling`. Read-only.
pub(crate) fn human_orders(
    conn: &Connection,
    account_id: &str,
    instrument_id: &str,
) -> std::result::Result<Vec<HumanOrderRow>, DomainError> {
    let ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT intent_id FROM execution_intents \
             WHERE account_id=?1 AND instrument_id=?2 ORDER BY intent_id",
        )?;
        stmt.query_map(params![account_id, instrument_id], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?
    };
    let mut rows = Vec::new();
    for id in ids {
        let (_, record) = crate::execution::load(conn, &id)?;
        if matches!(
            record.state(),
            OrderState::Filled | OrderState::Cancelled | OrderState::Rejected
        ) {
            continue;
        }
        if let Some(row) = order_of(conn, &id)? {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// The lot a protective command targets, at the revision it is being judged
/// against.
///
/// `revision` is `state_revision`, the counter the writer advances with every
/// authoritative mutation — not `updated_at_ns`. Wall time repeats and steps
/// backwards, and an operator card holding a repeated or superseded instant
/// would read as current again (`GPT-AUTO-CHECK-0056` P0-3).
fn position(
    conn: &Connection,
    request: &HumanRequest,
) -> std::result::Result<Option<PositionControl>, DomainError> {
    if request.command.target().kind() != EntityKind::Position {
        return Ok(None);
    }
    let row:Option<(String,String,i64,u8,i64,String,String)>=conn.query_row("SELECT account_id,instrument_id,qty_raw,qty_scale,state_revision,management_owner_strategy,entry_decision_id FROM open_positions WHERE position_id=?1",[request.command.target().id().as_str()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).optional()?;
    row.map(
        |(account, instrument_id, raw, scale, revision, management_owner, entry_decision_id)| {
            Ok(PositionControl {
                position_id: request.command.target().id().to_string(),
                account: AccountId::new(account).map_err(invalid)?,
                instrument_id,
                quantity: Fixed::new(raw, scale)?,
                revision: u64::try_from(revision)
                    .map_err(|_| invalid("negative position revision"))?,
                management_owner,
                entry_decision_id,
            })
        },
    )
    .transpose()
}

impl DurableExecution {
    pub fn control(&self, id: &AccountId) -> Result<AccountControl> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract("only runtime owns account controls"));
        }
        Ok(self.writer.read(|conn| {
            account(conn, id)?
                .ok_or_else(|| invalid("missing authoritative kill state; fail closed"))
        })?)
    }
    /// Whether the account's kill switch has never engaged: no control row at all, or the
    /// opening row unchanged by a kill (not engaged, reason `ACCOUNT_OPEN` — a kill and its release
    /// both write `HUMAN_COMMAND:<id>`). Unreadable = `false`.
    pub fn kill_never_engaged(&self, account_id: &str) -> Result<bool> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract("only runtime owns account controls"));
        }
        let Ok(id) = AccountId::new(account_id) else {
            return Ok(false);
        };
        Ok(self.writer.read(|conn| {
            Ok(match account(conn, &id) {
                Ok(None) => true,
                Ok(Some(control)) => !control.kill_engaged && control.reason == "ACCOUNT_OPEN",
                Err(_) => false,
            })
        })?)
    }
    pub fn human_revision(&self, request: &HumanRequest) -> Result<u64> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract("only runtime evaluates humans"));
        }
        let (state, position) = self
            .writer
            .read(|conn| Ok((account(conn, &request.account)?, position(conn, request)?)))?;
        // A fact about the command, not a storage fault: the console may end
        // it (`human_ipc::answer`).
        if position
            .as_ref()
            .is_some_and(|p| p.account != request.account)
        {
            return Err(HostError::Contract("position belongs to another account"));
        }
        Ok(if request.command.target().kind() == EntityKind::Position {
            position.map_or(0, |p| p.revision)
        } else {
            state.map_or(0, |s| s.revision)
        })
    }
    /// The receipt already stored for `request`'s command id, checked against
    /// the stored intake exactly as a replay in [`Self::apply_human`] is.
    pub fn human_receipt(&self, request: &HumanRequest) -> Result<Option<HumanReceipt>> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract("only runtime evaluates humans"));
        }
        Ok(self.writer.read(|conn| {
            let old: Option<(String, String)> = conn
                .query_row(
                    "SELECT request_json,receipt_json FROM human_runtime_receipts WHERE command_id=?1",
                    [request.command.command_id().as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((original, receipt)) = old else {
                return Ok(None);
            };
            if original != json(request)? {
                return Err(invalid("runtime command id conflict"));
            }
            let receipt: HumanReceipt = parse(&receipt)?;
            if receipt.request != *request {
                return Err(invalid("runtime receipt identity conflict"));
            }
            Ok(Some(receipt))
        })?)
    }
    pub fn apply_human(
        &mut self,
        request: &HumanRequest,
        peer: &ActorAuth,
        live: Option<&stock_runtime::human::LiveOn>,
        bands: &std::collections::BTreeMap<String, crate::composition::human::PlaybookBand>,
        now: Time,
    ) -> Result<HumanReceipt> {
        if self.kind != ServiceKind::Runtime || !bind_peer(request, peer) {
            return Err(HostError::Contract(
                "unauthenticated human runtime dispatch",
            ));
        }
        Ok(self.writer.write_transaction(|tx|{
            let id=request.command.command_id().as_str();
            let old:Option<(String,String)>=tx.query_row("SELECT request_json,receipt_json FROM human_runtime_receipts WHERE command_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            if let Some((original,receipt))=old {
                if original!=json(request)? {return Err(invalid("runtime command id conflict"));}
                let receipt:HumanReceipt=parse(&receipt)?;
                if receipt.request!=*request {return Err(invalid("runtime receipt identity conflict"));}
                return Ok(receipt);
            }
            if now.unix_ns<request.received_at_ns {return Err(invalid("runtime clock precedes intake"));}
            let existing=account(tx,&request.account)?;
            let target=position(tx,request)?;
            let order=order(tx,request)?;
            let revision=if request.command.target().kind()==EntityKind::Position {target.as_ref().map_or(0,|p|p.revision)} else {existing.as_ref().map_or(0,|s|s.revision)};
            let mut receipt=evaluate(request,peer,now.unix_ns,revision,target.as_ref(),order.as_ref(),live).map_err(invalid)?;
            // §9-3 X3: a playbook the person chose runs on the zone the runner states of the
            // instrument, its X above the stop line: refused now, not after the handoff waits.
            if let Ok(HumanEffect::Handoff(HumanHandoff::Entry{instrument_id,stop_line,playbook:Some(playbook),..}))=&receipt.result
                && let Err(why)=crate::composition::human::playbook_x(bands.get(instrument_id.as_str()),*playbook,instrument_id,*stop_line) {
                receipt.result=Err(refusal(&why.to_string()).map_err(invalid)?);
            }
            if let Ok(HumanEffect::Handoff(HumanHandoff::Protect {position,..}))=&receipt.result {
                // A handoff whose TTL has run out can no longer be acted on by
                // anyone, so it stops holding its lot here, in this
                // transaction, as a durable terminal fact.
                resolve_protect_handoffs(tx,request.account.as_str(),Resolution::Expiry,now.unix_ns)?;
                // No second reduction may reserve the same *still-open* lot.
                // Fills and reconciliation, not an IPC ACK, resolve the first
                // handoff; history alone never refuses a later protection
                // (GPT-AUTO-CHECK-0056 P0-2).
                let unresolved:Vec<String>={
                    let mut stmt=tx.prepare("SELECT h.handoff_json FROM human_execution_handoffs h LEFT JOIN human_handoff_resolutions r ON r.command_id=h.command_id WHERE h.account_id=?1 AND r.command_id IS NULL")?;
                    stmt.query_map([request.account.as_str()],|r|r.get::<_,String>(0))?.collect::<std::result::Result<_,_>>()?
                };
                for row in unresolved {
                    if let HumanHandoff::Protect {position:old,..}=parse(&row)? && old.position_id==position.position_id {
                        receipt.result=Err(refusal("position already has a controlled handoff awaiting reconciliation").map_err(invalid)?);
                        break;
                    }
                }
            }
            // A manual release lifts a brake that is actually on, and nothing
            // else (STRATEGY.md §8: 해제 수동). A release of nothing is refused
            // and recorded, not written as a new control revision. A resume
            // under an engaged kill is refused: the kill carries the pause.
            // A resume while not paused is the desk's 자동매매 ON (owner 2026-10-21): it writes a
            // new revision, which acknowledges a daily loss hold (runner `daily_loss_hold`).
            let kill_engaged=existing.as_ref().is_some_and(|c|c.kill_engaged);
            // A scoped kill's own state (lead 46 2026-10-13): released only when engaged.
            let scope_engaged=match &receipt.result {
                Ok(HumanEffect::KillScopeActivate{scope}|HumanEffect::KillScopeRelease{scope})=>tx.query_row("SELECT engaged FROM kill_scopes WHERE account_id=?1 AND scope_kind=?2 AND scope_id=?3",params![request.account.as_str(),scope.kind.code(),scope.id.as_str()],|r|r.get::<_,bool>(0)).optional()?.unwrap_or(false),
                _=>false,
            };
            let refused=match &receipt.result {
                Ok(HumanEffect::KillRelease) if !kill_engaged => Some("kill switch is not engaged; nothing to release"),
                Ok(HumanEffect::ResumeNewRisk) if kill_engaged => Some("kill switch is engaged; release it before resuming new risk"),
                Ok(HumanEffect::KillScopeRelease{..}) if !scope_engaged => Some("scoped kill is not engaged; nothing to release"),
                _ => None,
            };
            if let Some(why)=refused {
                receipt.result=Err(refusal(why).map_err(invalid)?);
            }
            // An ON or OFF (§9-2) is human.sqlite's approval row, written with the receipt by its
            // own writer (stock-human): it moves no account control state either.
            // A lifecycle command changes no account control state: DRAIN/STOP
            // are carried out by this process now, and latching them into the
            // control row would make a later boot inherit a shutdown nobody
            // asked it for. The receipt is the whole durable record.
            // A person's order (§9-3) moves no account control state either: the runner places
            // it, and the account's brakes stay what they were.
            let order_handoff=matches!(&receipt.result,Ok(HumanEffect::Handoff(HumanHandoff::Entry{..}|HumanHandoff::Add{..}|HumanHandoff::Cancel{..}|HumanHandoff::Modify{..}|HumanHandoff::StopRaise{..}|HumanHandoff::TpLine{..}|HumanHandoff::LotLines{..})));
            if let Ok(effect)=&receipt.result && !order_handoff && !matches!(effect,HumanEffect::Drain|HumanEffect::Stop|HumanEffect::LiveEnable{..}|HumanEffect::LiveDisable{..}) {
                // STRATEGY.md §8 부재=inactive: an account nobody ever put a
                // control on is at its open state — kill off, no pause — and
                // the first control command starts from exactly that, not from
                // an engaged kill. An unreadable row never reaches this point:
                // `account` refused it above and the whole command with it.
                let mut control=existing.unwrap_or(AccountControl {
                    account:request.account.clone(),revision:0,kill_engaged:false,paused:false,reconcile_requested:false,
                    reason:"ACCOUNT_OPEN".into(),actor:peer.principal().into(),engaged_at_unix_s:0,updated_at_ns:now.unix_ns,
                });
                match effect {
                    HumanEffect::KillActivate=>{control.kill_engaged=true;control.paused=true;control.reason=format!("HUMAN_COMMAND:{id}");control.actor=peer.principal().into();control.engaged_at_unix_s=now.unix_ns/1_000_000_000;}
                    HumanEffect::PauseNewRisk=>control.paused=true,
                    // The kill goes off; the pause it carried stays until a
                    // separate RESUME_NEW_RISK names the revision this writes.
                    HumanEffect::KillRelease=>{control.kill_engaged=false;control.reason=format!("HUMAN_COMMAND:{id}");control.actor=peer.principal().into();control.engaged_at_unix_s=0;}
                    HumanEffect::ResumeNewRisk=>control.paused=false,
                    // The scope's row moves with the account's control revision below.
                    HumanEffect::KillScopeActivate{scope}=>{tx.execute("INSERT INTO kill_scopes(account_id,scope_kind,scope_id,engaged,reason,engaged_at_unix_s,actor,updated_at_ns) VALUES (?1,?2,?3,1,?4,?5,?6,?7) ON CONFLICT(account_id,scope_kind,scope_id) DO UPDATE SET engaged=1,reason=excluded.reason,engaged_at_unix_s=excluded.engaged_at_unix_s,actor=excluded.actor,updated_at_ns=excluded.updated_at_ns",params![request.account.as_str(),scope.kind.code(),scope.id.as_str(),format!("HUMAN_COMMAND:{id}"),now.unix_ns/1_000_000_000,peer.principal(),now.unix_ns])?;}
                    HumanEffect::KillScopeRelease{scope}=>{tx.execute("UPDATE kill_scopes SET engaged=0,reason=?4,engaged_at_unix_s=0,actor=?5,updated_at_ns=?6 WHERE account_id=?1 AND scope_kind=?2 AND scope_id=?3",params![request.account.as_str(),scope.kind.code(),scope.id.as_str(),format!("HUMAN_COMMAND:{id}"),peer.principal(),now.unix_ns])?;}
                    HumanEffect::Handoff(HumanHandoff::Reconcile {..})=>control.reconcile_requested=true,
                    HumanEffect::Handoff(HumanHandoff::Protect {..})=>{}
                    // Excluded above (`order_handoff`); no control row is written.
                    HumanEffect::Handoff(HumanHandoff::Entry{..}|HumanHandoff::Add{..}|HumanHandoff::Cancel{..}|HumanHandoff::Modify{..}|HumanHandoff::StopRaise{..}|HumanHandoff::TpLine{..}|HumanHandoff::LotLines{..})=>{}
                    // Excluded by the guard above; no control row is written.
                    HumanEffect::Drain|HumanEffect::Stop|HumanEffect::LiveEnable{..}|HumanEffect::LiveDisable{..}=>{}
                }
                control.revision=control.revision.checked_add(1).ok_or_else(||invalid("account revision overflow"))?;
                control.updated_at_ns=now.unix_ns;
                tx.execute("INSERT INTO kill_switch(account_id,engaged,reason,engaged_at_unix_s,actor) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(account_id) DO UPDATE SET engaged=excluded.engaged,reason=excluded.reason,engaged_at_unix_s=excluded.engaged_at_unix_s,actor=excluded.actor",params![control.account.as_str(),control.kill_engaged,control.reason,control.engaged_at_unix_s,control.actor])?;
                tx.execute("INSERT INTO human_account_control VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(account_id) DO UPDATE SET revision=excluded.revision,paused=excluded.paused,reconcile_requested=excluded.reconcile_requested,last_command_id=excluded.last_command_id,updated_at_ns=excluded.updated_at_ns",params![control.account.as_str(),i64::try_from(control.revision).map_err(|_|invalid("account revision exceeds i64"))?,control.paused,control.reconcile_requested,id,now.unix_ns])?;
                receipt.control_after=Some(control);
            }
            tx.execute("INSERT INTO human_runtime_receipts VALUES (?1,?2,?3,?4)",params![id,request.account.as_str(),json(request)?,json(&receipt)?])?;
            // F25 LIVE-5: an accepted ON or OFF is an alert row, in the transaction of the receipt
            // the live execd's approval reader requires of an ON.
            live_approval_alert(tx,request,&receipt,live)?;
            if let Ok(HumanEffect::Handoff(handoff))=&receipt.result {
                tx.execute("INSERT INTO human_execution_handoffs(command_id,account_id,handoff_json) VALUES (?1,?2,?3)",params![id,request.account.as_str(),json(handoff)?])?;
            }
            Ok(receipt)
        })?)
    }
    /// Resume committed effects that crashed before transport enqueue. Logical
    /// handoff keys are also idempotent inside the existing execution outbox.
    pub fn pump_human(&mut self, now: Time) -> Result<()> {
        if self.kind != ServiceKind::Runtime || !self.connected() {
            return Ok(());
        }
        let pending:Vec<HumanHandoff>=self.writer.read(|conn|{
            let mut stmt=conn.prepare("SELECT handoff_json FROM human_execution_handoffs WHERE enqueued=0 ORDER BY rowid LIMIT 8")?;
            stmt.query_map([],|r|r.get::<_,String>(0))?.map(|r|parse(&r?)).collect()
        })?;
        for handoff in pending {
            // A live account's handoff goes on the live link (§9-5).
            let link = self.link_for_account(handoff.account().as_str());
            if self.unacked_on(link)? >= super::MAX_UNACKED {
                break;
            }
            self.enqueue_handoff(&handoff, link, now)?;
            self.writer.write_transaction(|tx| {
                tx.execute(
                    "UPDATE human_execution_handoffs SET enqueued=1 WHERE command_id=?1",
                    [handoff.command_id().as_str()],
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }
    fn enqueue_handoff(
        &mut self,
        handoff: &HumanHandoff,
        link: super::Link,
        now: Time,
    ) -> Result<()> {
        let id = format!("human:{}", handoff.command_id());
        let body = serde_json::to_vec(&Wire::HumanHandoff {
            handoff: handoff.clone(),
        })?;
        if self
            .writer
            .read(|conn| super::already_recorded(conn, &id, &body))?
        {
            return Ok(());
        }
        if self.unacked_on(link)? >= super::MAX_UNACKED {
            return Err(HostError::Contract("execution outbox backpressure"));
        }
        let mut staged = self.session_on(link)?.clone();
        let frame = super::stage(&mut staged, &body)?;
        self.writer.write_transaction(|tx| {
            super::record(tx, &id, &body, now.unix_ns)?;
            stock_domain::sqlite::ipc::enqueue(
                tx,
                link.channel(),
                staged.session_id(),
                frame.header().seq,
                &stock_ipc::encode(&frame),
                now.unix_ns,
            )
        })?;
        self.adopt_on(link, staged);
        Ok(())
    }
}
