use super::*;
use crate::execution::driver::BookedOrder;
use crate::execution::{
    self as chain, ArmResults, CrashPoint, ExecutionAdapter, ExecutionPlan, ExecutionUpdate,
    IntentHandoff, ObservationScope, ReconcileObservation,
};
use rusqlite::{OptionalExtension, Transaction, params};
use stock_domain::{
    error::DomainError,
    exec_mode::ExecutionMode,
    execution::OrderState,
    numeric::{Money, Qty},
    sqlite::ipc,
};
use stock_execution::{
    ApprovalEvidence, BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress, LagBudget,
    OrderEvent, OrderKey, PositionTruth, PreflightClock, PreflightIntent, classify, preflight,
};
use stock_runtime::lifecycle::ServiceKind;

/// Longest reason a cancel request may carry.
const MAX_CANCEL_REASON_BYTES: usize = 256;

/// How long execd leaves a cancel the venue has not answered before it asks
/// the venue again (`PENDING_CANCEL` re-drive). `[U]` prior: one second — the
/// REACTION p95 budget (`WAVE2_CONTRACT` §6, S-9), so an unanswered cancel is
/// re-asked at most once per reaction budget instead of on every loop of the
/// execd driver; to be replaced by measured venue cancel latency from Shadow.
pub(super) const CANCEL_REDRIVE_INTERVAL_NS: i64 = 1_000_000_000;

/// How long execd leaves a working order before it asks the venue again what
/// became of it (`ExecutionAdapter::progress`). `[U]` prior: one second — the
/// S1 bar cadence the Shadow tape advances by, so a poll sooner than that
/// cannot find new evidence; a venue that pushes its fills instead answers
/// every poll with nothing.
pub(super) const PROGRESS_INTERVAL_NS: i64 = 1_000_000_000;

/// How long execd holds a renewal before it sends it with the others pending
/// (`DurableExecution::flush_renewals`). `[U]` prior: one second. It is what a
/// renewal costs the runtime's freshness: on the 2026-10-01 copy a pair was
/// answered every 5.05 s (median; p90 9.6 s) under a 15 s validity
/// (`RECONCILE_VALIDITY_NS`), so the runtime's answer is at most ~1 s older at
/// its arrival than a full frame's would have been, and ~13 answers a second
/// (≈100 pairs) go out as one frame instead of thirteen.
pub(super) const RENEWAL_FLUSH_NS: i64 = 1_000_000_000;

/// A cancel names a valid intent and says why, briefly.
pub(super) fn validate_cancel(intent_id: &str, reason: &str) -> Result<()> {
    stock_execution::IntentId::new(intent_id)
        .map_err(|_| HostError::Contract("invalid cancel intent id"))?;
    if reason.trim().is_empty() || reason.len() > MAX_CANCEL_REASON_BYTES {
        return Err(HostError::Contract(
            "cancel reason must be non-blank and at most 256 bytes",
        ));
    }
    Ok(())
}

/// The durable identity of attempt `attempt` to cancel `intent_id`. The
/// attempt is the text after the last `:` and is digits only, so no two
/// `(intent, attempt)` pairs spell one identity whatever an intent id holds.
pub(super) fn cancel_identity(intent_id: &str, attempt: u32) -> String {
    format!("cancel:{intent_id}:{attempt}")
}

/// One cancel attempt's receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CancelAttempt {
    /// Its number, from 1.
    pub attempt: u32,
    /// Recorded and not yet answered.
    pub open: bool,
}

/// Every cancel attempt recorded for `intent`, in attempt order. Attempts are
/// numbered from 1 without gaps (execd refuses one out of order), so their
/// receipts are read by exact identity until the first that is missing.
pub(super) fn cancel_attempts(
    conn: &Connection,
    intent: &str,
) -> std::result::Result<Vec<CancelAttempt>, DomainError> {
    let mut attempts = Vec::new();
    for attempt in 1..=u32::MAX {
        let row: Option<(Option<String>, Option<i64>)> = conn
            .query_row(
                "SELECT outcome, settled_at_ns FROM idempotency_keys WHERE idempotency_key=?1",
                [key(&cancel_identity(intent, attempt))],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((outcome, settled)) = row else {
            break;
        };
        attempts.push(CancelAttempt {
            attempt,
            open: outcome.as_deref() == Some("CANCEL_REQUESTED") && settled.is_none(),
        });
    }
    Ok(attempts)
}

/// How many times the venue refused to cancel `intent`, as the execution
/// events this file applied state it: each `CancelRejected` answers — and
/// closes — one attempt.
pub(super) fn refused_cancels(
    conn: &Connection,
    intent: &str,
) -> std::result::Result<u32, DomainError> {
    let mut stmt = conn.prepare_cached(
        "SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq",
    )?;
    let mut rows = stmt.query([intent])?;
    let mut refused = 0_u32;
    while let Some(row) = rows.next()? {
        let update: ExecutionUpdate = chain::decode(&row.get::<_, String>(0)?)?;
        if update.event == OrderEvent::CancelRejected {
            refused = refused
                .checked_add(1)
                .ok_or_else(|| chain::invalid("cancel refusals exceed u32"))?;
        }
    }
    Ok(refused)
}

/// Records what answered the open cancel attempt of `intent` on its receipt:
/// the outcome and the instant. The receipt's scope and request hash never
/// change, so a replay of the original frame is still recognised as the same
/// request. No open attempt: nothing to settle.
fn settle_cancel(
    tx: &Transaction<'_>,
    intent: &str,
    outcome: &str,
    now: i64,
) -> std::result::Result<(), DomainError> {
    let Some(open) = cancel_attempts(tx, intent)?.into_iter().find(|a| a.open) else {
        return Ok(());
    };
    tx.execute(
        "UPDATE idempotency_keys SET outcome=?2, settled_at_ns=?3 \
         WHERE idempotency_key=?1 AND outcome='CANCEL_REQUESTED' AND settled_at_ns IS NULL",
        params![key(&cancel_identity(intent, open.attempt)), outcome, now],
    )?;
    Ok(())
}

/// How a sealed order answered a cancel request: cancelled, or already filled
/// or rejected so that there was nothing left to cancel.
const fn sealed_cancel_outcome(state: OrderState) -> &'static str {
    match state {
        OrderState::Cancelled => "CANCEL_ACKNOWLEDGED",
        _ => "CANCEL_MOOT",
    }
}

/// What an execd event did to its order's open cancel attempt, inside the
/// event's own transaction — so a crash after the event leaves the attempt
/// exactly where the uninterrupted run leaves it. A sealed order answers the
/// attempt; a `CancelRejected` that leaves the order working refuses it; an
/// order waiting at the venue or for broker truth leaves it open, to be
/// applied again once the order works again.
fn settle_after_event(
    tx: &Transaction<'_>,
    update: &ExecutionUpdate,
    now: i64,
) -> std::result::Result<(), DomainError> {
    let (_, record) = chain::load(tx, &update.intent_id)?;
    match record.state() {
        OrderState::Filled | OrderState::Cancelled | OrderState::Rejected => settle_cancel(
            tx,
            &update.intent_id,
            sealed_cancel_outcome(record.state()),
            now,
        ),
        OrderState::Submitted | OrderState::Ack | OrderState::Partial
            if update.event == OrderEvent::CancelRejected =>
        {
            settle_cancel(tx, &update.intent_id, "CANCEL_REFUSED", now)
        }
        _ => Ok(()),
    }
}

/// Writes the `IMP-80` §13 triple the venue priced for `intent`, when the event
/// just applied in this transaction sealed the order — so a sealed order and
/// its three arms commit together, once (`insert_shadow_results` keeps an
/// identical triple and refuses a different one). An order the event left
/// working writes nothing: the venue offers its triple with every event of the
/// answer that seals it, and the sealing one is the event that writes it.
fn seal_shadow_results(
    tx: &Transaction<'_>,
    intent: &str,
    arms: &ArmResults,
) -> std::result::Result<(), DomainError> {
    let (_, record) = chain::load(tx, intent)?;
    if !record.state().is_terminal() {
        return Ok(());
    }
    let payload_hash: Option<String> = tx
        .query_row(
            "SELECT payload_hash FROM execution_would_submits WHERE intent_id=?1",
            [intent],
            |r| r.get(0),
        )
        .optional()?;
    let payload_hash =
        payload_hash.ok_or_else(|| chain::invalid("a priced order has no would-submit payload"))?;
    chain::insert_shadow_results(tx, intent, arms, &payload_hash)
}

/// Execd's receipt of cancel attempt `attempt` of `intent`, in the
/// transaction that recorded it. The order must be one this execd holds — its
/// intent frame precedes its cancels on the one ordered stream — and attempts
/// arrive in order with every earlier one answered, because the runtime sends
/// the next only after the venue refused the last. A replayed frame of an
/// answered attempt changes nothing. An order already sealed answers the
/// attempt at once.
fn receive_cancel(
    tx: &Transaction<'_>,
    intent: &str,
    attempt: u32,
    now: i64,
) -> std::result::Result<(), DomainError> {
    let (_, record) = chain::load(tx, intent)?;
    let attempts = cancel_attempts(tx, intent)?;
    let Some(this) = attempts.iter().find(|a| a.attempt == attempt) else {
        return Err(chain::invalid("cancel attempt out of order"));
    };
    if !this.open {
        return Ok(());
    }
    if u32::try_from(attempts.len()).ok() != Some(attempt)
        || attempts.iter().any(|a| a.open && a.attempt != attempt)
    {
        return Err(chain::invalid("cancel attempt out of order"));
    }
    if record.state().is_terminal() {
        settle_cancel(tx, intent, sealed_cancel_outcome(record.state()), now)?;
    }
    Ok(())
}

impl DurableExecution {
    fn owner(&self, kind: ServiceKind) -> Result<()> {
        if self.kind != kind {
            return Err(HostError::Contract("execution write ownership violation"));
        }
        Ok(())
    }
    pub(super) fn wire_identity(wire: &Wire) -> Result<String> {
        Ok(match wire {
            Wire::Reconcile { request_id } => {
                validate_id(request_id)?;
                request_id.clone()
            }
            Wire::Intent { handoff } => format!("intent:{}", handoff.order.intent_id()),
            Wire::ExecutionUpdate { update } => format!("event:{}", update.event_id),
            Wire::ExecutionTruth { observation } => format!("truth:{}", observation.observation_id),
            // Every observation is renewed at most once, so the first entry's
            // name names the frame.
            Wire::ExecutionTruthRenewal { renewal } => {
                chain::validate_renewal(renewal)?;
                format!("renewal:{}", renewal.entries[0].observation_id)
            }
            Wire::HumanHandoff { handoff } => format!("human:{}", handoff.command_id()),
            // One identity per attempt: a replayed frame is the same attempt, and
            // the runtime numbers a new attempt only after the venue refused
            // the last one.
            Wire::Cancel {
                intent_id,
                reason,
                attempt,
            } => {
                validate_cancel(intent_id, reason)?;
                if *attempt == 0 {
                    return Err(HostError::Contract("cancel attempts are numbered from 1"));
                }
                cancel_identity(intent_id, *attempt)
            }
            _ => return Err(HostError::Contract("not a durable execution message")),
        })
    }

    pub(super) fn consume_wire(
        tx: &Transaction<'_>,
        kind: ServiceKind,
        wire: &Wire,
        now: Time,
    ) -> std::result::Result<(), DomainError> {
        match (kind, wire) {
            (ServiceKind::Execd, Wire::Reconcile { .. }) => Ok(()),
            // Human handoffs are durable evidence only: `record` classifies them in
            // execd's idempotency_keys (dry handoff / expired). A protective or
            // reconcile adapter that acts on them is the remaining execd slice.
            (ServiceKind::Execd, Wire::HumanHandoff { .. }) => Ok(()),
            (ServiceKind::Execd, Wire::Intent { handoff }) => {
                chain::accept(tx, handoff, now.unix_ns)
            }
            // The request itself is the receipt `record` just wrote. An order
            // still working moves to PENDING_CANCEL after this transaction
            // (`DurableExecution::advance_cancel`).
            (
                ServiceKind::Execd,
                Wire::Cancel {
                    intent_id, attempt, ..
                },
            ) => receive_cancel(tx, intent_id, *attempt, now.unix_ns),
            (ServiceKind::Runtime, Wire::ExecutionUpdate { update }) => {
                if update.occurred_at_ns > now.unix_ns {
                    return Err(chain::invalid("future execution event"));
                }
                chain::runtime_event(tx, update)
            }
            (ServiceKind::Runtime, Wire::ExecutionTruth { observation }) => {
                chain::runtime_truth(tx, observation, now.unix_ns)
            }
            (ServiceKind::Runtime, Wire::ExecutionTruthRenewal { renewal }) => {
                chain::runtime_renewal(tx, renewal, now.unix_ns)
            }
            _ => Err(chain::invalid(
                "execution producer/consumer ownership violation",
            )),
        }
    }

    /// Commits `effect`, `wire`'s receipt and its frame together. Renewals
    /// still pending go out first, in their own frame: an answer renewed
    /// before this frame was made reaches the runtime before it, as a full
    /// restatement would have.
    fn enqueue_chain(
        &mut self,
        wire: &Wire,
        now: Time,
        fault: CrashPoint,
        effect: impl FnOnce(&Transaction<'_>) -> std::result::Result<(), DomainError>,
    ) -> Result<()> {
        self.flush_renewals(now, true)?;
        self.enqueue_frame(wire, now, fault, effect)
    }

    /// Queues the renewal of `observation`, an answer the runtime already
    /// holds for its pair (`reconcile_with`, a confirmation), replacing an
    /// older renewal of the same pair still pending, and sends what is due.
    fn renew(&mut self, observation: &ReconcileObservation, now: Time) -> Result<()> {
        let entry = chain::RenewedTruth::of(observation)?;
        self.renewals.insert(
            (
                observation.account_id.clone(),
                observation.instrument_id.as_str().to_owned(),
            ),
            entry,
        );
        self.renewals_since_mono.get_or_insert(now.monotonic_ns);
        self.flush_renewals(now, false)
    }

    /// Sends pending renewals, at most [`chain::MAX_RENEWED_TRUTHS`] to a
    /// frame, once the oldest has waited [`RENEWAL_FLUSH_NS`] or that many are
    /// pending (one frame a call; the rest stay pending), or all of them at
    /// once when `force`d by another frame about to be enqueued — nothing
    /// renewed before that frame may reach the runtime after it.
    ///
    /// A renewal never takes either of the outbox's last two slots, which stay
    /// with frames a peer has to act on. A forced flush that would need one
    /// drops what is still pending instead: renewals are restatements, the
    /// runtime's answer only ages until the next, and nothing older than the
    /// forcing frame is left to arrive after it.
    pub fn flush_renewals(&mut self, now: Time, force: bool) -> Result<()> {
        while !self.renewals.is_empty() {
            let due = force
                || self.renewals.len() >= chain::MAX_RENEWED_TRUTHS
                || self.renewals_since_mono.is_some_and(|since| {
                    now.monotonic_ns.saturating_sub(since) >= RENEWAL_FLUSH_NS
                });
            if !due {
                return Ok(());
            }
            if self.counts()?.1.saturating_add(2) >= MAX_UNACKED {
                if force {
                    self.renewals.clear();
                    self.renewals_since_mono = None;
                }
                return Ok(());
            }
            let keys: Vec<(String, String)> = self
                .renewals
                .keys()
                .take(chain::MAX_RENEWED_TRUTHS)
                .cloned()
                .collect();
            let entries = keys
                .iter()
                .filter_map(|key| self.renewals.get(key).cloned())
                .collect();
            let wire = Wire::ExecutionTruthRenewal {
                renewal: Box::new(chain::TruthRenewal { entries }),
            };
            self.enqueue_frame(&wire, now, CrashPoint::None, |_| Ok(()))?;
            for key in keys {
                self.renewals.remove(&key);
            }
            self.renewals_since_mono = (!self.renewals.is_empty()).then_some(now.monotonic_ns);
            if !force {
                return Ok(());
            }
        }
        self.renewals_since_mono = None;
        Ok(())
    }

    fn enqueue_frame(
        &mut self,
        wire: &Wire,
        now: Time,
        fault: CrashPoint,
        effect: impl FnOnce(&Transaction<'_>) -> std::result::Result<(), DomainError>,
    ) -> Result<()> {
        let id = Self::wire_identity(wire)?;
        let body = serde_json::to_vec(wire)?;
        if self
            .writer
            .read(|conn| already_recorded(conn, &id, &body))?
        {
            return Ok(());
        }
        if self.counts()?.1 >= MAX_UNACKED {
            return Err(HostError::Contract("execution outbox backpressure"));
        }
        let mut staged = self.session.clone();
        let frame = stage(&mut staged, &body)?;
        self.writer.write_transaction(|tx| {
            effect(tx)?;
            record(tx, &id, &body, now.unix_ns)?;
            ipc::enqueue(
                tx,
                CHANNEL,
                staged.session_id(),
                frame.header().seq,
                &stock_ipc::encode(&frame),
                now.unix_ns,
            )?;
            chain::crash(fault, CrashPoint::BeforeCommit)
        })?;
        self.session = staged;
        chain::crash(fault, CrashPoint::AfterEvent)?;
        Ok(())
    }

    pub fn initialize_account(
        &mut self,
        account: &stock_execution::AccountKey,
        opening: Money,
    ) -> Result<()> {
        self.owner(ServiceKind::Runtime)?;
        Ok(self
            .writer
            .write_transaction(|tx| chain::initialize_account(tx, account, opening))?)
    }

    pub fn submit_plan(
        &mut self,
        plan: ExecutionPlan,
        mode: ExecutionMode,
        now: Time,
        fault: CrashPoint,
    ) -> Result<String> {
        self.owner(ServiceKind::Runtime)?;
        let request = IntentHandoff {
            order: plan.order()?,
            plan,
            mode,
        };
        request.validate()?;
        // The reserve preconditions are judged before the write: a refused
        // plan is the caller's contract, not a failure of the durable layer —
        // no row, no frame, no fence. `reserve` judges them again inside the
        // transaction, where a refusal is a defect.
        if let chain::Admission::Refuse(reason) = self.writer.read(|conn| {
            chain::admission(conn, &request, now.unix_ns, 0, &chain::Consumed::default())
        })? {
            return Err(HostError::Contract(reason));
        }
        let id = request.order.intent_id().to_owned();
        self.enqueue_chain(
            &Wire::Intent {
                handoff: Box::new(request.clone()),
            },
            now,
            fault,
            |tx| chain::reserve(tx, &request, now.unix_ns, fault, 0),
        )?;
        Ok(id)
    }

    fn event(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.event_with(id, intent, event, None, None, now, fault)
    }

    /// [`Self::event`] for an event of a venue's answer, carrying the three-arm
    /// result the venue priced for the order, if any: it is written in the
    /// transaction of the event that seals the order (`seal_shadow_results`).
    fn event_sealing(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        seal: Option<&ArmResults>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.event_with(id, intent, event, None, seal, now, fault)
    }

    /// [`Self::event`] carrying the permit the order went on — the
    /// `PreflightPassed` and `Submitted` events. A semantic retry keeps the
    /// permit the first attempt recorded.
    #[allow(clippy::too_many_arguments)]
    fn event_with(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        preflight: Option<crate::execution::PreflightRecord>,
        seal: Option<&ArmResults>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        // Semantic retries use the original revision/time, not the state now
        // reached by this event. Changed facts under that id are a conflict.
        let saved = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT event_json FROM execution_events WHERE event_id=?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        })?;
        if let Some(saved) = saved {
            let saved: ExecutionUpdate = chain::decode(&saved)?;
            if saved.event != event || saved.intent_id != intent {
                return Err(HostError::Contract("execution event identity conflict"));
            }
            return Ok(());
        }
        let (_, record) = self.writer.read(|conn| chain::load(conn, intent))?;
        let update = ExecutionUpdate {
            event_id: id.into(),
            intent_id: intent.into(),
            expected_revision: record.revision(),
            event,
            occurred_at_ns: now.unix_ns,
            preflight,
        };
        self.enqueue_chain(
            &Wire::ExecutionUpdate {
                update: Box::new(update.clone()),
            },
            now,
            fault,
            |tx| {
                chain::execd_event(tx, &update)?;
                settle_after_event(tx, &update, now.unix_ns)?;
                match seal {
                    Some(arms) => seal_shadow_results(tx, &update.intent_id, arms),
                    None => Ok(()),
                }
            },
        )
    }

    pub fn intake(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.intake_sealing(id, intent, event, None, now, fault)
    }

    /// [`Self::intake`] for an event of a venue's answer, with the three-arm
    /// result the venue priced for the order ([`Self::event_sealing`]).
    fn intake_sealing(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        seal: Option<&ArmResults>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        if !matches!(
            event,
            OrderEvent::Ack
                | OrderEvent::Fill { .. }
                | OrderEvent::CancelRequested
                | OrderEvent::CancelAck { .. }
                | OrderEvent::CancelRejected
                | OrderEvent::Rejected { .. }
                | OrderEvent::Unknown { .. }
        ) {
            return Err(HostError::Contract(
                "adapter cannot assert preflight/submission/reconcile",
            ));
        }
        let (request, record) = self.writer.read(|conn| chain::load(conn, intent))?;
        if request.mode == ExecutionMode::LiveDryRun {
            return Err(HostError::Contract("live-dry order was not submitted"));
        }
        if record.state() == OrderState::UnknownRecovery {
            if let OrderEvent::Fill {
                fill_id,
                qty,
                price,
                fee,
            } = event
            {
                let fill = chain::ObservedFill {
                    fill_id,
                    qty,
                    price,
                    fee,
                };
                self.writer.write_transaction(|tx| {
                    chain::persist_fill(tx, &request, &fill, now.unix_ns, false)
                })?;
                return Ok(());
            }
            return Err(HostError::Contract("unknown order requires reconciliation"));
        }
        self.event_sealing(id, intent, event, seal, now, fault)
    }

    pub fn drive(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        self.advance_cancel(id, now)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        match record.state() {
            OrderState::Intent | OrderState::Preflight => {}
            OrderState::PendingCancel => return self.drive_cancel(id, adapter, now, fault),
            OrderState::Ack | OrderState::Partial => {
                self.cancel_asked.remove(id);
                return self.drive_progress(id, adapter, now, fault);
            }
            _ => {
                self.cancel_asked.remove(id);
                self.progress_asked.remove(id);
                return Ok(());
            }
        }
        let prepared = adapter
            .preflight(&request, now.unix_ns)
            .map_err(|_| HostError::Contract("adapter preflight observation unavailable"))?;
        let fresh = self.writer.read(|conn| {
            chain::fresh(
                conn,
                request.order.account_id(),
                request.order.instrument_id().as_str(),
                now.unix_ns,
            )
        })?;
        let truth = PositionTruth::new(
            !fresh,
            true,
            Some(if fresh {
                stock_domain::reconcile::ReconcileState::Matched
            } else {
                stock_domain::reconcile::ReconcileState::Recovering
            }),
            now.unix_ns,
        )
        .map_err(|_| HostError::Contract("invalid position truth"))?;
        // Check 12 holds the order to the revision of the lots it trades
        // (`PreflightIntent::with_lots`), not the account's.
        let intent = PreflightIntent::from_order_intent(
            &request.order,
            request.account().market(),
            request.plan.purpose,
            request.mode,
        )
        .map_err(chain::invalid)?
        .with_lots(
            request
                .plan
                .intents
                .iter()
                .filter_map(|intent| intent.lot_id().cloned()),
        );
        let permit = preflight(
            &intent,
            &prepared.broker,
            &prepared.market,
            prepared.quote.as_ref(),
            &prepared.account,
            Some(&truth),
            &ApprovalEvidence::none(),
            PreflightClock::new(now.unix_ns),
        );
        let permit = match permit {
            Ok(permit) => crate::execution::PreflightRecord::from(&permit),
            Err(deny) => {
                return self.event(
                    &format!("{id}:preflight-denied"),
                    id,
                    OrderEvent::PreflightDenied {
                        reason: chain::json(&deny)?,
                    },
                    now,
                    fault,
                );
            }
        };
        if record.state() == OrderState::Intent {
            self.event_with(
                &format!("{id}:preflight"),
                id,
                OrderEvent::PreflightPassed,
                Some(permit.clone()),
                None,
                now,
                CrashPoint::None,
            )?;
        }
        let payload = adapter
            .build_payload(&request.order)
            .map_err(|_| HostError::Contract("adapter payload build failed"))?;
        let payload_hash = chain::digest(&payload)?;
        self.writer.write_transaction(|tx| {
            let old: Option<String> = tx
                .query_row(
                    "SELECT payload_json FROM execution_would_submits WHERE intent_id=?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(old) = old {
                if old != chain::json(&payload)? {
                    return Err(chain::invalid("would-submit payload changed on retry"));
                }
            } else {
                tx.execute(
                    "INSERT INTO execution_would_submits VALUES (?1,?2,?3,?4,?5,0)",
                    params![
                        id,
                        chain::json(&payload)?,
                        payload_hash,
                        request.mode.code(),
                        now.unix_ns
                    ],
                )?;
            }
            Ok(())
        })?;
        if request.mode == ExecutionMode::LiveDryRun {
            return Ok(());
        }
        // The permit this submission stood on: after a crash between
        // PreflightPassed and here, preflight ran again and this is its answer.
        self.event_with(
            &format!("{id}:submit"),
            id,
            OrderEvent::Submitted {
                order_id: chain::assigned_id(&request)?,
            },
            Some(permit),
            None,
            now,
            CrashPoint::None,
        )?;
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
        let response = adapter.simulate(&record);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        match response {
            Err(error) => self.event(
                &format!("{id}:ambiguous"),
                id,
                OrderEvent::Unknown { reason: error },
                now,
                CrashPoint::None,
            ),
            Ok(events) => {
                if events.len() > 16 {
                    return self.event(
                        &format!("{id}:response-overflow"),
                        id,
                        OrderEvent::Unknown {
                            reason: "adapter response exceeds bounded batch".into(),
                        },
                        now,
                        CrashPoint::None,
                    );
                }
                // The `IMP-80` §13 triple is written with the event that seals
                // the order, whichever answer that is; an adapter that prices
                // no arms writes nothing.
                let seal = adapter.shadow_results(id).cloned();
                for (index, event) in events.into_iter().enumerate() {
                    self.intake_sealing(
                        &format!("{id}:response:{index}"),
                        id,
                        event,
                        seal.as_ref(),
                        now,
                        fault,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// Turns execd's open cancel attempt for `id` into order events, as far as
    /// the order's state admits (`IMP-40` §13, §17).
    ///
    /// A working order (`SUBMITTED`/`ACK`/`PARTIAL`) takes `CancelRequested`
    /// and moves to `PENDING_CANCEL` — which releases nothing; the runtime hears
    /// of it as an ordinary execution update. An order in `PENDING_CANCEL` is
    /// waiting for the venue, and one in `UNKNOWN_RECOVERY` for broker truth:
    /// the attempt stays open and is applied again once reconciliation puts the
    /// order back to working. The event id carries the attempt and the record
    /// revision, so an attempt applied again after a reconcile is a new event
    /// rather than a replay of the first. A sealed order was answered when it
    /// sealed (`settle_after_event`, `receive_cancel`); settling it here only
    /// repeats that.
    ///
    /// Called on receipt of the `Cancel` frame and again at every drive, so a
    /// failure or a crash between the receipt and this step only delays it.
    pub fn advance_cancel(&mut self, id: &str, now: Time) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let open = self.writer.read(|conn| {
            Ok(cancel_attempts(conn, id)?
                .into_iter()
                .find(|attempt| attempt.open))
        })?;
        let Some(open) = open else {
            return Ok(());
        };
        let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
        match record.state() {
            OrderState::Submitted | OrderState::Ack | OrderState::Partial => {
                // A new PENDING_CANCEL episode: the venue is asked at once.
                self.cancel_asked.remove(id);
                self.event(
                    &format!(
                        "{id}:cancel-requested:{}:{}",
                        open.attempt,
                        record.revision()
                    ),
                    id,
                    OrderEvent::CancelRequested,
                    now,
                    CrashPoint::None,
                )
            }
            OrderState::Filled | OrderState::Cancelled | OrderState::Rejected => {
                let outcome = sealed_cancel_outcome(record.state());
                Ok(self
                    .writer
                    .write_transaction(|tx| settle_cancel(tx, id, outcome, now.unix_ns))?)
            }
            OrderState::Intent
            | OrderState::Preflight
            | OrderState::PendingCancel
            | OrderState::UnknownRecovery => Ok(()),
        }
    }

    /// Asks the venue to cancel an order in `PENDING_CANCEL` and applies its
    /// answer, exactly as `drive` applies a submission's.
    ///
    /// The answer's events are broker truth (fills, `CancelAck`,
    /// `CancelRejected`), and each one settles the attempt in its own
    /// transaction when it answers it; an answer that never arrives is
    /// `UNKNOWN_RECOVERY` and holds every reservation. A venue that has not
    /// answered is asked again no sooner than [`CANCEL_REDRIVE_INTERVAL_NS`]
    /// after the last ask.
    fn drive_cancel(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        if self.cancel_asked.get(id).is_some_and(|asked| {
            now.monotonic_ns.saturating_sub(*asked) < CANCEL_REDRIVE_INTERVAL_NS
        }) {
            return Ok(());
        }
        let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
        let attempt = record.revision();
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        self.cancel_asked.insert(id.to_owned(), now.monotonic_ns);
        let response = adapter.cancel(&record);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        match response {
            Err(error) => self.event(
                &format!("{id}:cancel-ambiguous:{attempt}"),
                id,
                OrderEvent::Unknown { reason: error },
                now,
                CrashPoint::None,
            ),
            Ok(events) if events.len() > 16 => self.event(
                &format!("{id}:cancel-overflow:{attempt}"),
                id,
                OrderEvent::Unknown {
                    reason: "adapter cancel response exceeds bounded batch".into(),
                },
                now,
                CrashPoint::None,
            ),
            Ok(events) => {
                let seal = adapter.shadow_results(id).cloned();
                for (index, event) in events.into_iter().enumerate() {
                    self.intake_sealing(
                        &format!("{id}:cancel-response:{attempt}:{index}"),
                        id,
                        event,
                        seal.as_ref(),
                        now,
                        fault,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// Asks the venue what became of a working order (`ACK`/`PARTIAL`, no
    /// cancel in flight) and applies its answer, exactly as `drive_cancel`
    /// applies a cancel's: fills, then — past the order's deadline — the
    /// venue's `CancelRequested` and `CancelAck` for the remainder, each event
    /// in its own transaction under an id that carries the record revision the
    /// venue was asked about, so a poll after a crash half way through asks
    /// about the new revision instead of replaying the old answer.
    ///
    /// Asked no sooner than [`PROGRESS_INTERVAL_NS`] after the last poll. A poll
    /// the venue does not answer changes nothing and is a contract refusal —
    /// nothing was sent, so there is nothing ambiguous to recover.
    fn drive_progress(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        if self
            .progress_asked
            .get(id)
            .is_some_and(|asked| now.monotonic_ns.saturating_sub(*asked) < PROGRESS_INTERVAL_NS)
        {
            return Ok(());
        }
        let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
        let revision = record.revision();
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        self.progress_asked.insert(id.to_owned(), now.monotonic_ns);
        let response = adapter.progress(&record, now.unix_ns);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        match response {
            Err(_) => Err(HostError::Contract("adapter progress unavailable")),
            Ok(events) if events.len() > 16 => self.event(
                &format!("{id}:progress-overflow:{revision}"),
                id,
                OrderEvent::Unknown {
                    reason: "adapter progress exceeds bounded batch".into(),
                },
                now,
                CrashPoint::None,
            ),
            Ok(events) => {
                let seal = adapter.shadow_results(id).cloned();
                for (index, event) in events.into_iter().enumerate() {
                    self.intake_sealing(
                        &format!("{id}:progress:{revision}:{index}"),
                        id,
                        event,
                        seal.as_ref(),
                        now,
                        fault,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// Working orders (`ACK`/`PARTIAL`) the venue is due to be asked about, in
    /// id order: never polled by this process, or last polled at least
    /// [`PROGRESS_INTERVAL_NS`] ago. Apart from `drive_queue` so a driver can
    /// put new intents and cancels first.
    pub fn progress_queue(&self, now: Time) -> Result<Vec<String>> {
        self.owner(ServiceKind::Execd)?;
        let working = self.writer.read(|conn| {
            let mut stmt =
                conn.prepare("SELECT order_id FROM orders WHERE state IN ('ACK','PARTIAL')")?;
            Ok(stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<std::collections::BTreeSet<_>, _>>()?)
        })?;
        Ok(working
            .into_iter()
            .filter(|id| {
                self.progress_asked.get(id).is_none_or(|asked| {
                    now.monotonic_ns.saturating_sub(*asked) >= PROGRESS_INTERVAL_NS
                })
            })
            .collect())
    }

    /// Every order execd holds, in intent order, as a restarted venue seats it
    /// back (`ShadowExecutionAdapter::restore_order`): the handoff with its
    /// plan, the record, execd's attribution of the fills to the plan's lots,
    /// and the instant the order was submitted (`orders.submitted_at_ns`).
    pub fn execution_book(&self) -> Result<Vec<BookedOrder>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.intent_id, o.submitted_at_ns FROM execution_intents i \
                 LEFT JOIN orders o ON o.order_id=i.intent_id ORDER BY i.intent_id",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows.into_iter()
                .map(|(id, submitted_at_ns)| {
                    let (handoff, record) = chain::load(conn, &id)?;
                    let allocator = chain::allocator(conn, &handoff, &record)?;
                    Ok(BookedOrder {
                        handoff,
                        record,
                        allocator,
                        submitted_at_ns,
                    })
                })
                .collect()
        })?)
    }

    /// Execd: the account and instrument of `intent_id`, when execd holds it.
    pub fn execution_pair(
        &self,
        intent_id: &str,
    ) -> Result<Option<(String, stock_domain::instrument::InstrumentId)>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let held: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM execution_intents WHERE intent_id=?1)",
                [intent_id],
                |r| r.get(0),
            )?;
            if !held {
                return Ok(None);
            }
            let (handoff, _) = chain::load(conn, intent_id)?;
            Ok(Some((
                handoff.order.account_id().to_owned(),
                handoff.order.instrument_id().clone(),
            )))
        })?)
    }

    /// Execd: `chain::fresh` for one pair at `now`.
    pub fn truth_fresh(&self, account: &str, instrument: &str, now: Time) -> Result<bool> {
        self.owner(ServiceKind::Execd)?;
        Ok(self
            .writer
            .read(|conn| chain::fresh(conn, account, instrument, now.unix_ns))?)
    }

    /// Intents execd still owes a drive, in id order: never submitted
    /// (`INTENT`/`PREFLIGHT` — except a live-dry order whose would-submit is
    /// already recorded, which is never submitted), waiting for the venue's
    /// answer to a cancel (`PENDING_CANCEL`, once [`CANCEL_REDRIVE_INTERVAL_NS`]
    /// has passed since the venue was last asked), or holding an open cancel
    /// attempt the order's state now admits or has made moot. The execd loop
    /// drives these; an order waiting for reconciliation is not among them.
    pub fn drive_queue(&self, now: Time) -> Result<Vec<String>> {
        self.owner(ServiceKind::Execd)?;
        let (mut queue, pending) = self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT o.order_id FROM orders o WHERE o.state IN ('INTENT','PREFLIGHT') \
                 AND NOT (o.execution_mode='LIVE_DRY_RUN' \
                          AND EXISTS(SELECT 1 FROM execution_would_submits w WHERE w.intent_id=o.order_id))",
            )?;
            let mut queue = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<std::collections::BTreeSet<_>, _>>()?;
            let mut stmt = conn.prepare("SELECT order_id FROM orders WHERE state='PENDING_CANCEL'")?;
            let pending = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            // Open attempts, named by their receipts: a range of the key index
            // (every cancel receipt and nothing else sorts between the prefix
            // and the prefix with its final `:` stepped to `;`). The intent is
            // everything between the prefix and the attempt number
            // (`cancel_identity`).
            let prefix = key("cancel:");
            let end = key("cancel;");
            let mut stmt = conn.prepare(
                "SELECT idempotency_key FROM idempotency_keys \
                 WHERE idempotency_key >= ?1 AND idempotency_key < ?2 \
                 AND outcome='CANCEL_REQUESTED' AND settled_at_ns IS NULL",
            )?;
            let open = stmt
                .query_map(params![prefix, end], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for receipt in open {
                let Some((intent, _)) = receipt[prefix.len()..].rsplit_once(':') else {
                    return Err(chain::invalid("cancel receipt without an attempt number"));
                };
                let state: Option<String> = conn
                    .query_row(
                        "SELECT state FROM orders WHERE order_id=?1",
                        [intent],
                        |r| r.get(0),
                    )
                    .optional()?;
                if state.as_deref().is_some_and(|state| {
                    matches!(
                        state,
                        "SUBMITTED" | "ACK" | "PARTIAL" | "FILLED" | "CANCELLED" | "REJECTED"
                    )
                }) {
                    queue.insert(intent.to_owned());
                }
            }
            Ok((queue, pending))
        })?;
        for id in pending {
            let due = self.cancel_asked.get(&id).is_none_or(|asked| {
                now.monotonic_ns.saturating_sub(*asked) >= CANCEL_REDRIVE_INTERVAL_NS
            });
            if due {
                queue.insert(id);
            }
        }
        Ok(queue.into_iter().collect())
    }

    /// Every durable `IMP-80` §13 three-arm result this file holds — one per
    /// sealed order, written by the event that sealed it.
    ///
    /// `execution_shadow_results` is the authority for the two non-headline arms —
    /// `OrderEvent` carries no arm, so the ledger holds the REALISTIC fills and
    /// nothing else — and this is how a restarted execd hands the triples back to
    /// an adapter's projection (`ShadowExecutionAdapter::restore`).
    pub fn shadow_results(&self) -> Result<Vec<ArmResults>> {
        Ok(self.writer.read(chain::shadow_results)?)
    }

    pub fn recover_chain(&mut self, now: Time) -> Result<()> {
        let ids = self.writer.read(|conn| {
            let mut stmt =
                conn.prepare("SELECT intent_id FROM execution_intents ORDER BY intent_id")?;
            Ok(stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?)
        })?;
        for id in ids {
            let (_, record) = self.writer.read(|conn| chain::load(conn, &id))?;
            if self.kind == ServiceKind::Execd
                && matches!(
                    record.state(),
                    OrderState::Submitted | OrderState::PendingCancel
                )
            {
                self.event(
                    &format!("{id}:restart:{}", record.revision()),
                    &id,
                    OrderEvent::Unknown {
                        reason: "restart at unresolved adapter boundary".into(),
                    },
                    now,
                    CrashPoint::None,
                )?;
            }
        }
        self.writer.write_transaction(|tx| {
            tx.execute("UPDATE execution_truth SET state='RECOVERING'", [])?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn reconcile_observation(
        &mut self,
        observation: ReconcileObservation,
        now: Time,
    ) -> Result<()> {
        self.reconcile_with(observation, None, now)
    }

    /// [`Self::reconcile_observation`], with the venue that answered at hand:
    /// an order this answer seals takes the three-arm result the venue priced
    /// for it, in the transaction of the event that seals it — the one way an
    /// order sealed while execd was not listening (a restart at an unresolved
    /// adapter boundary) gets its triple.
    pub(crate) fn reconcile_with(
        &mut self,
        observation: ReconcileObservation,
        venue: Option<&dyn ExecutionAdapter>,
        now: Time,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        chain::validate_truth(&observation, now.unix_ns)?;
        let wire = Wire::ExecutionTruth {
            observation: Box::new(observation.clone()),
        };
        let identity = Self::wire_identity(&wire)?;
        let body = serde_json::to_vec(&wire)?;
        if self
            .writer
            .read(|conn| already_recorded(conn, &identity, &body))?
        {
            return Ok(());
        }
        // A confirmation (module doc on `DurableExecution::recorded`): this
        // process already wrote the rows of the pair's current MATCHED
        // episode, execd's truth still holds it (every execution event on the
        // pair sets it back to RECOVERING), and the broker answers exactly as
        // it did then — only the answer's name and instants moved — with no
        // working order the chain would replay. Every judgement below still
        // runs; a confirmation only leaves out the copies of MATCHED rows
        // already on file, and goes to the runtime as a renewal of the answer
        // it holds (`renew`) instead of a full frame of its own.
        let pair = (
            observation.account_id.clone(),
            observation.instrument_id.as_str().to_owned(),
        );
        let confirming = self.recorded.contains(&pair)
            && observation
                .orders
                .iter()
                .all(|order| order.state.is_terminal())
            && self
                .writer
                .read(|conn| chain::repeats_matched_truth(conn, &observation))?;
        let ids=self.writer.read(|conn|{
            let mut stmt=conn.prepare("SELECT intent_id FROM execution_intents WHERE account_id=?1 AND instrument_id=?2 ORDER BY intent_id")?;
            Ok(stmt.query_map(params![observation.account_id,observation.instrument_id.as_str()],|r|r.get::<_,String>(0))?.collect::<std::result::Result<Vec<_>,_>>()?)
        })?;
        let mut matched = observation.scope != ObservationScope::Partial
            && observation.valid_until_ns >= now.unix_ns
            && observation.position_qty.is_some();
        let mut expected_qty = 0_i64;
        let mut seen = std::collections::BTreeSet::new();
        if observation
            .orders
            .iter()
            .any(|o| !seen.insert(o.intent_id.clone()))
        {
            return Err(HostError::Contract("duplicate reconcile order"));
        }
        for id in &ids {
            let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
            let observed = observation.orders.iter().find(|o| &o.intent_id == id);
            if matches!(record.state(), OrderState::Intent | OrderState::Preflight) {
                matched &= observed.is_none();
                continue;
            }
            let Some(observed) = observed else {
                // An order preflight refused never reached the venue: no broker
                // order id, nothing filled. No listing names it, whatever its scope,
                // so its absence is agreement, not divergence.
                if record.order_id().is_none()
                    && record.state().is_terminal()
                    && record.cumulative_filled().raw() == 0
                {
                    continue;
                }
                // A sealed order is expected to be absent from an open-order listing;
                // its absence from a complete listing, or any working order's absence,
                // is the broker disagreeing with the book.
                let sealed = record.state().is_terminal()
                    && record.unattributed_filled().raw() == 0
                    && record.pending_attribution().is_empty();
                if sealed && observation.scope == ObservationScope::OpenOrders {
                    // Its durable fills are still part of what the broker's position
                    // must add up to (GPT-0055): absence from the listing is not
                    // absence from the book.
                    expected_qty = expected_qty
                        .checked_add(if request.order.side() == stock_position::Side::Buy {
                            record.cumulative_filled().raw()
                        } else {
                            -record.cumulative_filled().raw()
                        })
                        .ok_or(HostError::Contract("position overflow"))?;
                    let prefix = format!("{}:{id}", observation.observation_id);
                    if !confirming {
                        self.writer.write_transaction(|tx| {
                            chain::finding(
                                tx,
                                &prefix,
                                &request,
                                &record,
                                None,
                                "MATCHED",
                                "sealed order absent from an open-order listing, as expected",
                                now.unix_ns,
                                true,
                            )
                        })?;
                    }
                    continue;
                }
                self.writer.write_transaction(|tx| {
                    chain::missing_order(tx, &request, &record, &observation)
                })?;
                matched = false;
                continue;
            };
            if observed.state == OrderState::UnknownRecovery {
                matched = false;
                continue;
            }
            let mut fill_ids = std::collections::BTreeSet::new();
            let mut filled = 0_i64;
            for fill in &observed.fills {
                if !fill_ids.insert(fill.fill_id.clone()) || fill.qty.scale() != 0 {
                    return Err(HostError::Contract("duplicate/fractional reconcile fill"));
                }
                filled = filled
                    .checked_add(fill.qty.raw())
                    .ok_or(HostError::Contract("reconcile overflow"))?;
            }
            if filled != observed.cumulative_filled.raw() {
                matched = false;
                continue;
            }
            let remaining = request.order.qty().raw() - observed.cumulative_filled.raw();
            let view = BrokerOrderView::new(
                OrderKey::new(
                    Some(stock_execution::IntentId::new(id).map_err(chain::invalid)?),
                    Some(observed.broker_order_id.clone()),
                    request.order.instrument_id().clone(),
                    request.order.side(),
                ),
                observed.state,
                if observed.state == OrderState::Cancelled {
                    Some(BrokerTermination::CancelReported)
                } else {
                    None
                },
                FillProgress::new(observed.cumulative_filled, Qty::new(remaining, 0)?)
                    .map_err(chain::invalid)?,
                observed.avg_fill_price,
                stock_domain::time::Pit4::new(
                    observation.observed_at_ns,
                    observation.observed_at_ns,
                    now.unix_ns,
                    now.unix_ns,
                )?,
            )
            .map_err(chain::invalid)?;
            let expected =
                ExpectedOrder::from_record(&record, request.plan.intent_revision, now.unix_ns)
                    .map_err(chain::invalid)?;
            let classified = classify(
                Some(&expected),
                Some(&view),
                LagBudget {
                    now_ns: now.unix_ns,
                    query_attempts: 0,
                    max_query_attempts: 1,
                    max_missing_lag_ns: 0,
                },
            )
            .map_err(chain::invalid)?;
            let prefix = format!("{}:{id}", observation.observation_id);
            // A sealed order with nothing unnamed has no transition left: once
            // `unattributed_filled` is zero, the reducer refuses every event a
            // terminal record is handed, including a reconciliation restating
            // its own truth. Every routine broker order list restates exactly
            // that, and omitting the order instead is the divergence branch
            // above — so an answer that agrees is recorded as already
            // reconciled rather than replayed into the reducer.
            let settled = record.state().is_terminal()
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty()
                && record.order_id() == Some(&observed.broker_order_id)
                && observed.state == record.state()
                && observed.cumulative_filled == record.cumulative_filled()
                && observed.cancelled == record.cancelled();
            if !settled {
                let seal = venue.and_then(|venue| venue.shadow_results(id)).cloned();
                let seal = seal.as_ref();
                if !record.state().is_terminal() && record.state() != OrderState::UnknownRecovery {
                    self.event(
                        &format!("{prefix}:query"),
                        id,
                        OrderEvent::Unknown {
                            reason: "broker reconciliation".into(),
                        },
                        now,
                        CrashPoint::None,
                    )?;
                }
                let resolved = OrderEvent::ReconcileResolved {
                    observed: observed.state,
                    order_id: Some(observed.broker_order_id.clone()),
                    cumulative_filled: observed.cumulative_filled,
                    avg_fill_price: observed.avg_fill_price,
                    observed_cancelled: Some(observed.cancelled),
                    counted_fill_ids: Some(fill_ids.iter().cloned().collect()),
                };
                self.event_sealing(
                    &format!("{prefix}:resolve"),
                    id,
                    resolved.clone(),
                    seal,
                    now,
                    CrashPoint::None,
                )?;
                for fill in &observed.fills {
                    self.event_sealing(
                        &format!("{prefix}:fill:{}", fill.fill_id.as_str()),
                        id,
                        OrderEvent::Fill {
                            fill_id: fill.fill_id.clone(),
                            qty: fill.qty,
                            price: fill.price,
                            fee: fill.fee,
                        },
                        seal,
                        now,
                        CrashPoint::None,
                    )?;
                }
                let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
                if !record.pending_attribution().is_empty() {
                    if !record.state().is_terminal() {
                        self.event(
                            &format!("{prefix}:attribute-query"),
                            id,
                            OrderEvent::Unknown {
                                reason: "resolve named fill attribution".into(),
                            },
                            now,
                            CrashPoint::None,
                        )?;
                    }
                    self.event_sealing(
                        &format!("{prefix}:attribute"),
                        id,
                        resolved,
                        seal,
                        now,
                        CrashPoint::None,
                    )?;
                }
            }
            let (_, record) = self.writer.read(|conn| chain::load(conn, id))?;
            // The classifier's verdict is part of "clean": a restated order whose
            // identity or fill decomposition disagrees is a divergence even when
            // the reducer had nothing left to replay.
            let clean = record.state() == observed.state
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty()
                && classified.state == stock_domain::reconcile::ReconcileState::Matched;
            matched &= clean;
            expected_qty = expected_qty
                .checked_add(if request.order.side() == stock_position::Side::Buy {
                    record.cumulative_filled().raw()
                } else {
                    -record.cumulative_filled().raw()
                })
                .ok_or(HostError::Contract("position overflow"))?;
            // A settled order that agrees again, in a confirmation, has its
            // MATCHED finding on file already.
            let repeat = confirming && settled && clean;
            self.writer.write_transaction(|tx|{
                if !repeat {chain::finding(tx,&prefix,&request,&record,Some(observed),if clean {"MATCHED"} else {classified.state.code()},&classified.evidence.detail,now.unix_ns,clean)?;}
                if clean {tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?2 WHERE order_id=?1 AND resolved_at_ns IS NULL",params![id,now.unix_ns])?;}
                Ok(())
            })?;
        }
        matched &= observation
            .orders
            .iter()
            .all(|o| ids.contains(&o.intent_id))
            && observation
                .position_qty
                .is_some_and(|q| q.scale() == 0 && q.raw() == expected_qty);
        let repeat = confirming && matched;
        if repeat && self.held.contains(&pair) {
            // A confirmation the runtime can take as a renewal: execd's truth
            // for the pair is this very answer, and so is the runtime's — the
            // last frame for the pair since the handshake carried it, in full
            // or renewed, on the one ordered stream. Execd's own truth moves
            // now, exactly as the full restatement would move it; the
            // runtime's moves with the renewal frame (`renew`), rebuilt from
            // the answer it holds.
            self.writer.write_transaction(|tx| {
                chain::store_truth(tx, &observation, true)?;
                tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?3 WHERE account_id=?1 AND instrument_id=?2 AND order_id IS NULL AND resolved_at_ns IS NULL",params![observation.account_id,observation.instrument_id.as_str(),now.unix_ns])?;
                Ok(())
            })?;
            self.renew(&observation, now)?;
            self.recorded.insert(pair);
            return Ok(());
        }
        self.enqueue_chain(&wire,now,CrashPoint::None,|tx|{
            chain::store_truth(tx,&observation,matched)?;
            if !repeat {tx.execute("INSERT INTO execution_reconcile VALUES (?1,?2,?3,NULL,?4,?5,?6,?7,?8,?9)",params![observation.observation_id,observation.account_id,observation.instrument_id.as_str(),if matched {"MATCHED"} else {"DIVERGED_UNKNOWN"},chain::json(&expected_qty)?,chain::json(&observation)?,"account/instrument reconcile",now.unix_ns,if matched {Some(now.unix_ns)} else {None}])?;}
            if matched {tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?3 WHERE account_id=?1 AND instrument_id=?2 AND order_id IS NULL AND resolved_at_ns IS NULL",params![observation.account_id,observation.instrument_id.as_str(),now.unix_ns])?;}
            Ok(())
        })?;
        // `enqueue_chain` also returns early, writing nothing, for an answer
        // it already holds: the episode is then whatever it was.
        self.held.insert(pair.clone());
        if matched {
            self.recorded.insert(pair);
        } else {
            self.recorded.remove(&pair);
        }
        Ok(())
    }
}

// Execd's Shadow-venue seam on `HostService`, beside the durable code it
// wraps: `HostService` keeps `DurableExecution` private, and these two read and
// write only through it, under the same guard and fencing rule as every other
// execution call.
impl crate::service::HostService {
    /// Execd only: every order it holds, in intent order, as a restarted venue
    /// seats it back (`ShadowExecutionAdapter::restore_order`) — the handoff
    /// with its plan, the record, the attribution of its fills to the lots and
    /// its submission instant. Read-only.
    pub fn execution_book(&self) -> Result<Vec<BookedOrder>> {
        self.durable.execution_book()
    }

    /// Execd only: the account and instrument of the intent `intent_id`
    /// execd holds, `None` for one it does not. Read-only.
    pub fn execution_pair(
        &self,
        intent_id: &str,
    ) -> Result<Option<(String, stock_domain::instrument::InstrumentId)>> {
        self.durable.execution_pair(intent_id)
    }

    /// Execd only: whether execd's broker truth for `(account, instrument)`
    /// is `MATCHED` and valid at `now` — the rule preflight holds a new-risk
    /// order to (`chain::fresh`). Read-only.
    pub fn execution_truth_fresh(
        &self,
        account: &str,
        instrument: &str,
        now: Time,
    ) -> Result<bool> {
        self.durable.truth_fresh(account, instrument, now)
    }

    /// Execd only: `reconcile_execution` with the venue that answered at hand,
    /// so an order the answer seals takes the three-arm result the venue priced
    /// for it in the same transaction. A durable failure fences, exactly as
    /// `reconcile_execution`'s does.
    pub fn reconcile_venue(
        &mut self,
        observation: ReconcileObservation,
        venue: &dyn ExecutionAdapter,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.reconcile_with(observation, Some(venue), now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd: sends the truth renewals that are due
    /// (`DurableExecution::flush_renewals`) — the driver's last step of every
    /// tick, so a renewal waits its flush interval and no longer when no other
    /// frame or renewal comes after it. Nothing pending, nothing done.
    pub fn flush_truth_renewals(&mut self, now: Time) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.flush_renewals(now, false);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }
}
