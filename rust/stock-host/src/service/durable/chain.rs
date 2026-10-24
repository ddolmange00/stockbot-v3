use super::*;
use crate::execution::driver::{BookHolding, BookedOrder};
use crate::execution::{
    self as chain, ArmResults, AttemptResolution, BrokerAdapter, BrokerAttempt,
    BrokerCancelOutcome, BrokerResolution, BrokerSubmitOutcome, CrashPoint, ExecutionAdapter,
    ExecutionPlan, ExecutionUpdate, IntentHandoff, ObservationScope, ReconcileObservation,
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
    LotId, OrderEvent, OrderKey, PaperVenueAuthority, PositionTruth, PreflightClock, PreflightDeny,
    PreflightIntent, PreflightPermit, Route, classify, preflight_with_paper,
};
use stock_position::OrderId;
use stock_runtime::lifecycle::ServiceKind;

/// Longest reason a cancel request may carry.
const MAX_CANCEL_REASON_BYTES: usize = 256;

/// Most frames one renewal send tries ([`DurableExecution::send_renewals`]):
/// enough to split a full batch of [`chain::MAX_RENEWED_TRUTHS`] down to the
/// one renewal that cannot go (2 x 8 halvings + 1).
const MAX_RENEWAL_ATTEMPTS: usize = 17;

/// The pending renewals the next renewal frame carries, in key order: at most
/// [`chain::MAX_RENEWED_TRUTHS`], and no more than the execution channel's
/// frame takes (`MAX_FRAME_BYTES`, 64 KiB) — one entry at the least.
///
/// 2026-10-13: a full frame of 256 entries is ~72 KB (an entry is ~280 bytes:
/// two ids, the observation name that repeats them, two instants and the
/// answer digest), so staging it failed `Oversized` as
/// `EXECUTION_TRANSPORT_FAILED`. The renewals stayed pending and every later
/// reconcile tried the same frame again: execd's driver failed every tick from
/// 08:16 to 14:48, no truth was restated, and the planner refused every KR
/// entry `TRUTH_LAPSED` the whole session.
fn renewal_batch(
    renewals: &BTreeMap<(String, String), chain::RenewedTruth>,
) -> Result<Vec<(String, String)>> {
    let budget = usize::try_from(Channel::Execution.max_frame_bytes()).unwrap_or(usize::MAX);
    // The frame with no entry: what every entry is added to, `[]` included.
    let mut used = serde_json::to_vec(&Wire::ExecutionTruthRenewal {
        renewal: Box::new(chain::TruthRenewal {
            entries: Vec::new(),
        }),
    })?
    .len();
    let mut keys = Vec::new();
    for (key, entry) in renewals.iter().take(chain::MAX_RENEWED_TRUTHS) {
        // An entry after the first is preceded by its comma.
        let added = serde_json::to_vec(entry)?.len() + usize::from(!keys.is_empty());
        if !keys.is_empty() && used.saturating_add(added) > budget {
            break;
        }
        used = used.saturating_add(added);
        keys.push(key.clone());
    }
    Ok(keys)
}

/// How long execd leaves a cancel the venue has not answered before it asks
/// the venue again (`PENDING_CANCEL` re-drive). `[U]` prior: one second — the
/// REACTION p95 budget (`WAVE2_CONTRACT` §6, S-9), so an unanswered cancel is
/// re-asked at most once per reaction budget instead of on every loop of the
/// execd driver; to be replaced by measured venue cancel latency from Shadow.
pub(super) const CANCEL_REDRIVE_INTERVAL_NS: i64 = 1_000_000_000;

/// The hold of a new order adding risk while another send of its account,
/// instrument and side has no broker answer (FIX-1025 A8).
pub(super) const DUPLICATE_SEND_UNRESOLVED: &str = "DUPLICATE_HOLD: a send of this account, \
     instrument and side has no broker answer yet - the new order waits for a read that names \
     or clears it";

/// The hold of a new order adding risk while the broker's open orders show one
/// of its account, instrument and side working that execd does not hold
/// (FIX-1025 A8).
pub(super) const DUPLICATE_WORKING_UNHELD: &str = "DUPLICATE_HOLD: the broker's open orders \
     show an order of this account, instrument and side working that execd does not hold - the \
     new order waits until it is named or gone";

/// The longest pause between two cancels of one order the broker keeps
/// refusing (FIX-1025 A7).
pub(super) const CANCEL_BACKOFF_CAP_NS: i64 = 60_000_000_000;

/// How long after the last ask an order's cancel may be asked of the venue
/// again, once the venue refused it `refused` times (FIX-1025 A7, 2026-10-24:
/// 184 refusals of four US buys in 29 minutes, one a second): one second
/// while none was refused ([`CANCEL_REDRIVE_INTERVAL_NS`]), then 1 s, 2 s,
/// 4 s ... doubling per refusal up to [`CANCEL_BACKOFF_CAP_NS`].
pub(super) fn cancel_interval_ns(refused: u32) -> i64 {
    let doublings = refused.saturating_sub(1).min(16);
    CANCEL_REDRIVE_INTERVAL_NS
        .saturating_mul(1_i64 << doublings)
        .min(CANCEL_BACKOFF_CAP_NS)
}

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

/// The marker of attempt `attempt`'s one send while its order is in
/// `UNKNOWN_RECOVERY` (SB-50-CXL): `SENDING` before the venue is asked, then
/// `NOT_SENT` (it did not leave: it may go again), `ANSWERED` or `AMBIGUOUS`
/// (never again). Outside the `cancel:` receipt range [`DurableExecution::drive_queue`]
/// scans (`-` sorts before `:`).
pub(super) fn unknown_cancel_identity(intent_id: &str, attempt: u32) -> String {
    format!("cancel-unknown:{intent_id}:{attempt}")
}

/// The marker's outcome, when one is on file.
fn unknown_cancel_marker(
    conn: &Connection,
    intent_id: &str,
    attempt: u32,
) -> std::result::Result<Option<String>, DomainError> {
    Ok(conn
        .query_row(
            "SELECT outcome FROM idempotency_keys WHERE idempotency_key=?1",
            [key(&unknown_cancel_identity(intent_id, attempt))],
            |r| r.get(0),
        )
        .optional()?)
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

/// Whether a `PAPER` order in `state` works at the broker: sent, its fate
/// known, and not sealed.
const fn broker_working(state: OrderState) -> bool {
    matches!(
        state,
        OrderState::Submitted | OrderState::Ack | OrderState::Partial | OrderState::PendingCancel
    )
}

/// Whether execd holds `intent` as an order a broker takes
/// (`orders.execution_mode`): `PAPER`, or a live mode (`STAGE-BOUNDARIES.md`
/// §9-1). Such an order is driven only through its broker adapter.
fn broker_order(conn: &Connection, intent: &str) -> std::result::Result<bool, DomainError> {
    Ok(conn
        .query_row(
            "SELECT execution_mode IN ('PAPER','LIMITED_LIVE','PRODUCTION_LIVE') \
             FROM orders WHERE order_id=?1",
            [intent],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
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
            // The first entry's name and a digest of every entry: one answer can
            // lead two frames. A KIS paper answer is named by its balance
            // answer's instant (`reconcile_paper`), so a pair answered again
            // before the next balance repeats one observation and is renewed
            // again; named by its first entry alone, the next frame it led took
            // the last one's receipt with another body, and execd fenced
            // DURABLE_STATE_FAILED about once a minute in the KR session
            // (2026-10-20 10:37, 12:04–12:19; 2026-10-21 11:08–11:23) until
            // stockctl's restart budget took the stack down. The same frame
            // replayed is the same name.
            Wire::ExecutionTruthRenewal { renewal } => {
                chain::validate_renewal(renewal)?;
                let entries = serde_json::to_vec(&renewal.entries)?;
                let digest = <sha2::Sha256 as sha2::Digest>::digest(&entries);
                format!(
                    "renewal:{}:{}",
                    renewal.entries[0].observation_id,
                    hex::encode(&digest[..8])
                )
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
            // One account's answer at one instant: execd states it once.
            Wire::BrokerCash { observation } => {
                observation.validate()?;
                format!(
                    "cash:{}:{}",
                    observation.account_id, observation.observed_at_ns
                )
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
            // The receipt is the whole durable effect; the runtime keeps the
            // newest per account in memory (`HostService::broker_cash`).
            (ServiceKind::Runtime, Wire::BrokerCash { observation }) => {
                if observation.observed_at_ns > now.unix_ns {
                    return Err(chain::invalid("future broker cash observation"));
                }
                Ok(())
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
    /// frame and no more than fit one execution frame ([`renewal_batch`]),
    /// once the oldest has waited [`RENEWAL_FLUSH_NS`] or that many are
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
            let keys = renewal_batch(&self.renewals)?;
            self.send_renewals(keys, now)?;
            self.renewals_since_mono = (!self.renewals.is_empty()).then_some(now.monotonic_ns);
            if !force {
                return Ok(());
            }
        }
        self.renewals_since_mono = None;
        Ok(())
    }

    /// Sends the renewals of `keys` in one frame and takes them off the
    /// pending set. A frame refused for itself — the transport's own refusal
    /// (`HostError::Ipc`, an oversized frame) or a contract one — is split in
    /// two and each half tried again, at most [`MAX_RENEWAL_ATTEMPTS`] frames
    /// in all; a renewal that still cannot go (alone, or past that bound) is
    /// dropped and reported (`renewal_drops`). Never left pending: a renewal
    /// is a restatement, the runtime's answer only ages until the next one,
    /// and a renewal that cannot be sent must not hold up the next tick's
    /// drives (2026-10-13: one unsendable frame failed execd's every tick for
    /// six hours, protective exits included). A durable failure still ends the
    /// call.
    fn send_renewals(&mut self, keys: Vec<(String, String)>, now: Time) -> Result<()> {
        let mut batches = vec![keys];
        let mut attempts = 0_usize;
        while let Some(batch) = batches.pop() {
            attempts += 1;
            let entries = batch
                .iter()
                .filter_map(|key| self.renewals.get(key).cloned())
                .collect();
            let wire = Wire::ExecutionTruthRenewal {
                renewal: Box::new(chain::TruthRenewal { entries }),
            };
            let sent = if self.renewal_faults > 0 {
                self.renewal_faults -= 1;
                Err(HostError::Contract("injected renewal fault"))
            } else {
                self.enqueue_frame(&wire, now, CrashPoint::None, |_| Ok(()))
            };
            match sent {
                Ok(()) => {
                    for key in batch {
                        self.renewals.remove(&key);
                    }
                }
                Err(error @ (HostError::Ipc(_) | HostError::Contract(_))) => {
                    if batch.len() == 1 || attempts >= MAX_RENEWAL_ATTEMPTS {
                        let why = format!("TRUTH_RENEWAL_DROPPED: {error}");
                        for key in batch {
                            self.renewals.remove(&key);
                            self.renewal_drops.push((key.0, key.1, why.clone()));
                        }
                    } else {
                        let mut first = batch;
                        let second = first.split_off(first.len() / 2);
                        // Key order kept: the first half goes first.
                        batches.push(second);
                        batches.push(first);
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The renewals dropped since the last call (`send_renewals`), `(account,
    /// instrument, why)`.
    pub fn take_renewal_drops(&mut self) -> Vec<(String, String, String)> {
        std::mem::take(&mut self.renewal_drops)
    }

    /// The next `frames` renewal frames are refused as unsendable: the test
    /// seam of [`Self::send_renewals`]'s split and drop.
    pub fn inject_renewal_faults(&mut self, frames: u32) {
        self.renewal_faults = frames;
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
        // The runtime's live account goes on the live link (§9-5); every
        // other frame, and every frame of an execd, on the primary.
        let link = self.link_of(wire)?;
        if self.unacked_on(link)? >= MAX_UNACKED {
            return Err(HostError::Contract("execution outbox backpressure"));
        }
        let mut staged = self.session_on(link)?.clone();
        let frame = stage(&mut staged, &body)?;
        self.writer.write_transaction(|tx| {
            effect(tx)?;
            record(tx, &id, &body, now.unix_ns)?;
            ipc::enqueue(
                tx,
                link.channel(),
                staged.session_id(),
                frame.header().seq,
                &stock_ipc::encode(&frame),
                now.unix_ns,
            )?;
            chain::crash(fault, CrashPoint::BeforeCommit)
        })?;
        self.adopt_on(link, staged);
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
        self.submit_handoff(plan, mode, None, now, fault)
    }

    /// [`Self::submit_plan`] of a plan whose order the broker already holds
    /// (`IntentHandoff::adopted`, `crate::paper_adopt`).
    pub fn submit_adopted(
        &mut self,
        plan: ExecutionPlan,
        mode: ExecutionMode,
        adopted: crate::execution::AdoptedOrder,
        now: Time,
    ) -> Result<String> {
        self.submit_handoff(plan, mode, Some(adopted), now, CrashPoint::None)
    }

    fn submit_handoff(
        &mut self,
        plan: ExecutionPlan,
        mode: ExecutionMode,
        adopted: Option<crate::execution::AdoptedOrder>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<String> {
        self.owner(ServiceKind::Runtime)?;
        let request = IntentHandoff {
            order: plan.order()?,
            plan,
            mode,
            adopted,
        };
        // A live mode goes out only in `LIMITED_LIVE` for an account the
        // deployment declares live (`declare_live_accounts`, STAGE-BOUNDARIES
        // §9-1); any other live plan is refused exactly as before live existed.
        if request.mode.is_real_money()
            && !(request.mode == ExecutionMode::LimitedLive
                && self.is_live_account(request.account().account_id()))
        {
            return Err(chain::invalid("handoff mismatch or broker write mode disabled").into());
        }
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
        // OPS-15: one decision, one intent, durable from here on.
        self.tally.note_committed(
            std::iter::once(&request.plan),
            0,
            std::iter::once(id.as_str()),
            now.monotonic_ns,
        );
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
        self.event_full(id, intent, event, preflight, seal, None, now, fault)
    }

    /// [`Self::event_with`], resolving the intent's broker send attempt
    /// (`execution_broker_submits`) in the event's own transaction — so the
    /// ledger's answer and the order's state never disagree after a crash.
    #[allow(clippy::too_many_arguments)]
    fn event_full(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        preflight: Option<crate::execution::PreflightRecord>,
        seal: Option<&ArmResults>,
        settle: Option<&BrokerSettle>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.event_full_at(
            id,
            intent,
            event,
            preflight,
            seal,
            settle,
            now.unix_ns,
            now,
            fault,
        )
    }

    /// [`Self::event_full`] of an event that happened at `occurred_at_ns` — not
    /// at `now`, the instant it is recorded: an adopted order's broker events
    /// ([`Self::apply_adopted`]).
    #[allow(clippy::too_many_arguments)]
    fn event_full_at(
        &mut self,
        id: &str,
        intent: &str,
        event: OrderEvent,
        preflight: Option<crate::execution::PreflightRecord>,
        seal: Option<&ArmResults>,
        settle: Option<&BrokerSettle>,
        occurred_at_ns: i64,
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
        // OPS-15: a second broker order id for this intent is counted here,
        // before the reducer refuses it inside the write below — the refusal
        // is unchanged, and the event never reaches the book.
        self.tally
            .note_broker_identity(intent, record.order_id(), &event);
        let update = ExecutionUpdate {
            event_id: id.into(),
            intent_id: intent.into(),
            expected_revision: record.revision(),
            event,
            occurred_at_ns,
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
                if let Some(settle) = settle {
                    settle.apply(tx, &update.intent_id, now.unix_ns)?;
                }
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
        let named_fill = matches!(event, OrderEvent::Fill { .. });
        self.event_sealing(id, intent, event, seal, now, fault)?;
        if named_fill {
            self.attribute_sealed(intent, now)?;
        }
        Ok(())
    }

    /// A named fill that reached a **sealed** order over shares its broker
    /// row counted without a name is held (`OrderRecord::pending_attribution`)
    /// and nothing else answers for it: no venue restates a sealed order. Its
    /// cumulative is final — nothing of it works at the broker any more — so
    /// every fill of the order, this late one included, is among the shares
    /// that cumulative counts. The order is restated to itself with those fills
    /// named (`counted_fill_ids` = applied ∪ held): the reducer's
    /// attribution-only rule promotes them (`AttributeFill`, provenance only —
    /// the shares already sit in the order's lots), and the pair's truth can
    /// match again. Evidence the reducer refuses is left held, as before.
    fn attribute_sealed(&mut self, intent: &str, now: Time) -> Result<()> {
        let (_, record) = self.writer.read(|conn| chain::load(conn, intent))?;
        if !record.state().is_terminal() || record.pending_attribution().is_empty() {
            return Ok(());
        }
        let event = OrderEvent::ReconcileResolved {
            observed: record.state(),
            order_id: record.order_id().cloned(),
            cumulative_filled: record.cumulative_filled(),
            avg_fill_price: record.avg_fill_price(),
            observed_cancelled: Some(record.cancelled()),
            counted_fill_ids: Some(Self::counted_with_held(&record)),
        };
        if stock_execution::reduce_order(&record, &event).is_err() {
            return Ok(());
        }
        self.event(
            &format!("{intent}:attribute-sealed:{}", record.revision()),
            intent,
            event,
            now,
            CrashPoint::None,
        )
    }

    /// A listing that names fills the record does not hold yet (a venue that
    /// got ahead of execd's book) delivers them **as named fills first**, so
    /// each moves its lots at its own price, counted once per fill as the
    /// venue counts its lot revisions (`ShadowExecutionAdapter::account`).
    /// Resolving the listing first would put their quantity in an unnamed step
    /// (`storage::lot_fill`) and rename them after: right in quantity, but
    /// priced at the listing's average and one revision for the whole step —
    /// the lot's next exit would be refused `STALE_POSITION_REVISION` by the
    /// venue's count. An order in `UNKNOWN_RECOVERY` is first restated to
    /// what its own book already says (`ACK`/`PARTIAL` at its cumulative,
    /// nothing new counted), which is past truth of the same listing.
    ///
    /// Only for a working order with nothing unnamed or held, whose listing
    /// names its broker id; every event is judged before it is written, and the
    /// first one the reducer refuses ends the step — the listing's ordinary
    /// resolution follows. `Ok(true)` when anything was written.
    fn name_observed_fills(
        &mut self,
        id: &str,
        prefix: &str,
        record: &stock_execution::OrderRecord,
        observed: &crate::execution::ObservedOrder,
        seal: Option<&ArmResults>,
        now: Time,
    ) -> Result<bool> {
        if record.state().is_terminal()
            || record.unattributed_filled().raw() != 0
            || !record.pending_attribution().is_empty()
            || record
                .order_id()
                .is_some_and(|known| known != &observed.broker_order_id)
        {
            return Ok(false);
        }
        let fresh: Vec<_> = observed
            .fills
            .iter()
            .filter(|fill| !record.fills().contains(&fill.fill_id))
            .collect();
        if fresh.is_empty() {
            return Ok(false);
        }
        let mut current = record.clone();
        let mut wrote = false;
        if current.state() == OrderState::UnknownRecovery {
            let restate = OrderEvent::ReconcileResolved {
                observed: if current.cumulative_filled().raw() == 0 {
                    OrderState::Ack
                } else {
                    OrderState::Partial
                },
                order_id: Some(observed.broker_order_id.clone()),
                cumulative_filled: current.cumulative_filled(),
                avg_fill_price: current.avg_fill_price(),
                observed_cancelled: Some(current.cancelled()),
                counted_fill_ids: Some(current.fills().ids().cloned().collect()),
            };
            let Ok(next) = stock_execution::reduce_order(&current, &restate) else {
                return Ok(false);
            };
            if !next.effects.is_empty() {
                // A restatement to the book's own truth moves nothing; one
                // that would is not this step's to write.
                return Ok(false);
            }
            self.event_sealing(
                &format!("{prefix}:restate"),
                id,
                restate,
                seal,
                now,
                CrashPoint::None,
            )?;
            current = next.next;
            wrote = true;
        }
        for fill in fresh {
            let event = OrderEvent::Fill {
                fill_id: fill.fill_id.clone(),
                qty: fill.qty,
                price: fill.price,
                fee: fill.fee,
            };
            let Ok(next) = stock_execution::reduce_order(&current, &event) else {
                break;
            };
            self.event_sealing(
                &format!("{prefix}:named:{}", fill.fill_id.as_str()),
                id,
                event,
                seal,
                now,
                CrashPoint::None,
            )?;
            current = next.next;
            wrote = true;
        }
        Ok(wrote)
    }

    /// Every fill id `record` applied or holds: what a broker answer received
    /// after the record's last revision counts (module rule on
    /// [`Self::broker_resolved`]).
    fn counted_with_held(record: &stock_execution::OrderRecord) -> Vec<stock_position::FillId> {
        record
            .fills()
            .ids()
            .chain(record.pending_attribution().ids())
            .cloned()
            .collect()
    }

    pub fn drive(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        // A PAPER or live order goes to a broker only through `drive_broker`
        // / `drive_live`, its send ledger and its own authority. Here it would
        // be "submitted" to a counterfactual venue, so it is refused before
        // anything moves.
        if self.writer.read(|conn| broker_order(conn, id))? {
            return Err(HostError::Contract(
                "a PAPER or live order is driven only through its broker adapter",
            ));
        }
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
        // The Shadow venue's would-submit is the KIS order body, which states
        // `DAY` alone: any other time in force is refused by name here, before
        // preflight — never a payload build that fails on every drive.
        if request.order.tif() != stock_execution::TimeInForce::Day {
            let deny = crate::execution::VenueDeny::new(
                crate::execution::VENUE_TIF_UNSUPPORTED,
                format!(
                    "the Shadow venue's would-submit is the KIS order body, which states no {}",
                    request.order.tif().code()
                ),
                !request.plan.purpose.is_new_risk(),
            );
            return self.event(
                &format!("{id}:venue-denied"),
                id,
                OrderEvent::PreflightDenied {
                    reason: chain::json(&deny)?,
                },
                now,
                fault,
            );
        }
        let prepared = adapter
            .preflight(&request, now.unix_ns)
            .map_err(|_| HostError::Contract("adapter preflight observation unavailable"))?;
        let permit =
            self.preflight_answer(&request, &prepared, None, &ApprovalEvidence::none(), now)?;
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

    /// The thirteen checks of `IMP-40` §10 for `request` on the venue's
    /// observations: the position truth of a bot-owned holding with no per-instrument reconcile
    /// state, judged at `now` (FIX-1025 D2 — the account's broker reads admit new risk at check 2,
    /// `BROKER_READ_STALE`; a pair's row and its age no longer do), the lots the order trades for
    /// check 12, `paper` —
    /// the paper-venue authority, read for a `PAPER` intent only — and
    /// `approval`, the live evidence of the intent's account, read for a live
    /// intent only (`preflight_with_paper`; with `None` and
    /// `ApprovalEvidence::none()` this is exactly `stock_execution::preflight`).
    ///
    /// For a live intent the evidence is completed here with what execd's own
    /// book says of the pair (`chain::live_fills` across the pair's share
    /// actions, [`Self::live_open`]: what live orders filled, buys less sells —
    /// the carve-out reaches at most that), the one ground on which an order
    /// adding no risk passes check 5 while the account is OFF or its ON does not
    /// read (`AGENTS.md` §2) — or, when the pair has no own live fill (a reset
    /// execd state), the open quantity `approval` already carries: the broker
    /// holding the driver proved fresh, bounded by the runtime's lots (T2.4,
    /// `driver::live_holding_evidence`).
    fn preflight_answer(
        &mut self,
        request: &IntentHandoff,
        prepared: &crate::execution::PreflightInput,
        paper: Option<&PaperVenueAuthority>,
        approval: &ApprovalEvidence,
        now: Time,
    ) -> Result<std::result::Result<PreflightPermit, PreflightDeny>> {
        let account = request.order.account_id();
        let instrument = request.order.instrument_id().as_str();
        let live_fills = if request.mode.is_real_money() {
            self.writer
                .read(|conn| chain::live_fills(conn, account, instrument))?
        } else {
            None
        };
        let approval = if request.mode.is_real_money() {
            match live_fills {
                Some((scale, fills)) => {
                    let market = request.account().market();
                    let open = self.live_open(account, market, instrument, &fills, now)?;
                    let open = stock_domain::numeric::Qty::new(open, scale).map_err(|_| {
                        HostError::Contract("the live open quantity is out of range")
                    })?;
                    approval.clone().with_live_open_qty(open)
                }
                // T2.4: no own live fill of the pair (a reset execd state) —
                // the holding the driver proved from the venue's fresh broker
                // answer, bounded by the runtime's lots
                // (`driver::live_holding_evidence`), when it did; else none.
                None if approval.live_open_qty().is_some() => approval.clone(),
                None => approval.clone().with_live_holding(false),
            }
        } else {
            approval.clone()
        };
        // The holding is execd's own (bot-owned), judged at `now` with no per-instrument
        // reconcile state (FIX-1025 D2, 정민님 2026-10-25): what admits new risk is the account's
        // broker reads (check 2, `BROKER_READ_STALE`), never a pair's MATCHED row or its age.
        let truth = PositionTruth::new(false, true, None, now.unix_ns)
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
        )
        // Check 10's band (D-5-BAND): the session's daily limits the plan
        // was made under, when the planner knew them.
        .with_price_band(request.plan.price_band);
        // `stock_execution::preflight` is this call with no paper authority.
        Ok(preflight_with_paper(
            &intent,
            &prepared.broker,
            &prepared.market,
            prepared.quote.as_ref(),
            &prepared.account,
            Some(&truth),
            &approval,
            paper,
            PreflightClock::new(now.unix_ns),
        ))
    }

    /// What a live pair's `fills` (`chain::live_fills`) hold now: their signed
    /// sum across the pair's share actions, by the rule the reconcile judges the
    /// broker's holding by (LIVE-12, `expected_holding`) — a lot a 2:1 split
    /// doubled is held doubled — or, when the actions cannot be stated (no
    /// ledger read, a settlement the calendar cannot place, an unreadable
    /// ledger), their bare sum: the bound as it was, never a looser one. Never
    /// below zero.
    fn live_open(
        &mut self,
        account: &str,
        market: stock_domain::market::MarketId,
        instrument: &str,
        fills: &[(i64, i64)],
        now: Time,
    ) -> Result<i64> {
        let bare = fills
            .iter()
            .try_fold(0_i64, |held, (_, qty)| held.checked_add(*qty))
            .ok_or(HostError::Contract("position overflow"))?;
        let rebased = self.share_actions.as_mut().and_then(|book| {
            let actions = book
                .actions(account, market, instrument, now.unix_ns)
                .ok()?;
            let shares: Vec<_> = actions.iter().map(|action| action.share).collect();
            stock_execution::corporate::expected_holding(fills, &shares).ok()
        });
        Ok(rebased.unwrap_or(bare).max(0))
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
        let (record, refused) = self
            .writer
            .read(|conn| Ok((chain::load(conn, id)?.1, refused_cancels(conn, id)?)))?;
        match record.state() {
            OrderState::Submitted | OrderState::Ack | OrderState::Partial => {
                // A new PENDING_CANCEL episode: the venue is asked at once —
                // unless it refused this order's cancel before: then no sooner
                // than the backoff after the last ask (FIX-1025 A7).
                if refused == 0 {
                    self.cancel_asked.remove(id);
                }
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
            // A PAPER or live order's news comes from its broker (execution
            // notices, order events, `HostService::intake_execution`); a poll
            // would ask the counterfactual venue about a real order.
            let mut stmt = conn.prepare(
                "SELECT order_id FROM orders WHERE state IN ('ACK','PARTIAL') \
                 AND execution_mode NOT IN ('PAPER','LIMITED_LIVE','PRODUCTION_LIVE')",
            )?;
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

    /// Execd (T2.4): whether a live order of execd's own filled on the pair
    /// (`chain::live_fills`) — the ground preflight's carve-out takes first; a
    /// reset execd state holds none.
    pub fn live_pair_filled(&self, account: &str, instrument: &str) -> Result<bool> {
        self.owner(ServiceKind::Execd)?;
        Ok(self
            .writer
            .read(|conn| Ok(chain::live_fills(conn, account, instrument)?.is_some()))?)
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
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut pending = Vec::with_capacity(ids.len());
            for id in ids {
                let refused = refused_cancels(conn, &id)?;
                pending.push((id, refused));
            }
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
                // SB-50-CXL: an order in UNKNOWN_RECOVERY whose cancel has not
                // left yet (no marker, `NOT_SENT`, or a `SENDING` a restart
                // left to settle) is driven; one that left is not, until
                // reconciliation settles the order.
                if state.as_deref() == Some("UNKNOWN_RECOVERY") && broker_order(conn, intent)? {
                    let attempt = receipt[prefix.len()..]
                        .rsplit_once(':')
                        .and_then(|(_, n)| n.parse::<u32>().ok())
                        .ok_or_else(|| chain::invalid("cancel receipt without an attempt number"))?;
                    let marker = unknown_cancel_marker(conn, intent, attempt)?;
                    if matches!(marker.as_deref(), None | Some("NOT_SENT" | "SENDING")) {
                        queue.insert(intent.to_owned());
                    }
                }
            }
            Ok((queue, pending))
        })?;
        for (id, refused) in pending {
            let due = self.cancel_asked.get(&id).is_none_or(|asked| {
                now.monotonic_ns.saturating_sub(*asked) >= cancel_interval_ns(refused)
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
            let (request, record) = self.writer.read(|conn| chain::load(conn, &id))?;
            // A PAPER or live order's broker held it while execd was down.
            if self.kind == ServiceKind::Execd && request.mode.submits_to_broker() {
                self.recover_paper(&id, &record, now)?;
                continue;
            }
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
        // Each order's signed fills at its submission instant, for the capital-action
        // rule (LIVE-12, `stock_execution::corporate::expected_holding`); the market of
        // the pair from its orders' account.
        let mut timed: Vec<(i64, i64)> = Vec::new();
        let mut pair_market: Option<stock_domain::market::MarketId> = None;
        let submitted: std::collections::BTreeMap<String, i64> = self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.intent_id, o.submitted_at_ns FROM execution_intents i \
                 JOIN orders o ON o.order_id=i.intent_id \
                 WHERE i.account_id=?1 AND i.instrument_id=?2 AND o.submitted_at_ns IS NOT NULL",
            )?;
            Ok(stmt
                .query_map(
                    params![observation.account_id, observation.instrument_id.as_str()],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )?
                .collect::<std::result::Result<_, _>>()?)
        })?;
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
                // is the broker disagreeing with the book. Shares its broker row
                // counted without a fill id are its own (they sit in its lots), so
                // they seal it like named ones; a fill still held for attribution
                // does not.
                let sealed =
                    record.state().is_terminal() && record.pending_attribution().is_empty();
                if sealed && observation.scope == ObservationScope::OpenOrders {
                    // Its durable fills are still part of what the broker's position
                    // must add up to (GPT-0055): absence from the listing is not
                    // absence from the book.
                    let signed = if request.order.side() == stock_position::Side::Buy {
                        record.cumulative_filled().raw()
                    } else {
                        -record.cumulative_filled().raw()
                    };
                    expected_qty = expected_qty
                        .checked_add(signed)
                        .ok_or(HostError::Contract("position overflow"))?;
                    timed.push((submitted.get(id).copied().unwrap_or(i64::MAX), signed));
                    pair_market.get_or_insert(request.account().market());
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
            let mut settled = record.state().is_terminal()
                && record.unattributed_filled().raw() == 0
                && record.pending_attribution().is_empty()
                && record.order_id() == Some(&observed.broker_order_id)
                && observed.state == record.state()
                && observed.cumulative_filled == record.cumulative_filled()
                && observed.cancelled == record.cancelled();
            let mut record = record;
            if !settled {
                let seal = venue.and_then(|venue| venue.shadow_results(id)).cloned();
                if self.name_observed_fills(id, &prefix, &record, observed, seal.as_ref(), now)? {
                    record = self.writer.read(|conn| chain::load(conn, id))?.1;
                    settled = record.unattributed_filled().raw() == 0
                        && record.pending_attribution().is_empty()
                        && record.order_id() == Some(&observed.broker_order_id)
                        && observed.state == record.state()
                        && observed.cumulative_filled == record.cumulative_filled()
                        && observed.cancelled == record.cancelled();
                }
            }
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
            let signed = if request.order.side() == stock_position::Side::Buy {
                record.cumulative_filled().raw()
            } else {
                -record.cumulative_filled().raw()
            };
            expected_qty = expected_qty
                .checked_add(signed)
                .ok_or(HostError::Contract("position overflow"))?;
            timed.push((submitted.get(id).copied().unwrap_or(i64::MAX), signed));
            pair_market.get_or_insert(request.account().market());
            // A settled order that agrees again, in a confirmation, has its
            // MATCHED finding on file already.
            let repeat = confirming && settled && clean;
            self.writer.write_transaction(|tx|{
                if !repeat {chain::finding(tx,&prefix,&request,&record,Some(observed),if clean {"MATCHED"} else {classified.state.code()},&classified.evidence.detail,now.unix_ns,clean)?;}
                if clean {tx.execute("UPDATE execution_reconcile SET resolved_at_ns=?2 WHERE order_id=?1 AND resolved_at_ns IS NULL",params![id,now.unix_ns])?;}
                Ok(())
            })?;
        }
        // Capital actions (LIVE-12): the holding a broker shows across a split is
        // floor(held before the ex-date × q) + later fills — the one rule the runtime's
        // lot book applies too, from the same committed ledger row. When the broker still
        // shows the holding without the newest action, the divergence says so
        // (`CA_NOT_YET_REBASED`) instead of reading as an unexplained one; fail-closed.
        let mut divergence_note: Option<String> = None;
        // The ledger rows the holding was judged across (action row id, revision) — the
        // evidence a later revision skew is read against.
        let mut applied_note: Option<String> = None;
        if let (Some(book), Some(market)) = (self.share_actions.as_mut(), pair_market) {
            // A paper contest account takes some actions the session before their
            // ex-date (`share_actions::AccountSettlement`); its findings name the profile.
            let settled = book
                .profile(&observation.account_id)
                .map(|profile| format!("; settlement {}", profile.code()))
                .unwrap_or_default();
            match book.actions(
                &observation.account_id,
                market,
                observation.instrument_id.as_str(),
                now.unix_ns,
            ) {
                Ok(actions) if !actions.is_empty() => {
                    let shares: Vec<_> = actions.iter().map(|a| a.share).collect();
                    let with = stock_execution::corporate::expected_holding(&timed, &shares)
                        .map_err(|_| HostError::Contract("position overflow"))?;
                    let without = stock_execution::corporate::expected_holding(
                        &timed,
                        &shares[..shares.len() - 1],
                    )
                    .map_err(|_| HostError::Contract("position overflow"))?;
                    let newest = &actions[actions.len() - 1];
                    if observation.position_qty.is_some_and(|q| q.raw() == without)
                        && without != with
                    {
                        divergence_note = Some(format!(
                            "CA_NOT_YET_REBASED: the broker shows {without} shares, the capital action ex {} ({:?}) makes {with}{settled} — the broker has not re-based yet",
                            newest.ex_date, newest.rows
                        ));
                    }
                    // A revision of the newest action's factor after it was first known:
                    // a broker holding on the earlier factor is a skew between the ledger
                    // revisions, not an unexplained divergence (`CA_REVISION_SKEW`).
                    if let Some(prior) = newest.prior {
                        let mut stated = shares.clone();
                        if let Some(last) = stated.last_mut() {
                            last.factor = prior;
                        }
                        let earlier = stock_execution::corporate::expected_holding(&timed, &stated)
                            .map_err(|_| HostError::Contract("position overflow"))?;
                        if observation.position_qty.is_some_and(|q| q.raw() == earlier)
                            && earlier != with
                        {
                            divergence_note = Some(format!(
                                "CA_REVISION_SKEW: the broker shows {earlier} shares — the capital action ex {} on the factor the ledger stated before its revision ({prior:?}); the ledger now states {:?} ({:?}), making {with}{settled}",
                                newest.ex_date, newest.share.factor, newest.rows
                            ));
                        }
                    }
                    applied_note = Some(format!(
                        "account/instrument reconcile; capital actions {}{settled}",
                        actions
                            .iter()
                            .map(|a| format!("ex {} {:?}", a.ex_date, a.rows))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    expected_qty = with;
                }
                Ok(_) => {}
                Err(crate::execution::share_actions::ShareActionsError::Unplaced(reason)) => {
                    divergence_note = Some(format!(
                        "CA_SETTLEMENT_UNPLACED: {reason}{settled} — the holding is judged without capital actions"
                    ));
                }
                Err(crate::execution::share_actions::ShareActionsError::Ledger(reason)) => {
                    divergence_note = Some(format!(
                        "CA_LEDGER_UNREADABLE: {reason} — the holding is judged without capital actions"
                    ));
                }
            }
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
            if !repeat {tx.execute("INSERT INTO execution_reconcile VALUES (?1,?2,?3,NULL,?4,?5,?6,?7,?8,?9)",params![observation.observation_id,observation.account_id,observation.instrument_id.as_str(),if matched {"MATCHED"} else {"DIVERGED_UNKNOWN"},chain::json(&expected_qty)?,chain::json(&observation)?,divergence_note.as_deref().filter(|_| !matched).or(applied_note.as_deref()).unwrap_or("account/instrument reconcile"),now.unix_ns,if matched {Some(now.unix_ns)} else {None}])?;}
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

// ───────────────────────────────────────────── PAPER: the broker send path

/// What a broker-side event also settles in its own transaction: the intent's
/// send attempt (`execution_broker_submits`), and — when reconciliation named
/// the order — the open reconcile findings its `Unknown` left.
#[derive(Debug, Default)]
pub(super) struct BrokerSettle {
    attempt: Option<AttemptResolution>,
    close_findings: bool,
}

impl BrokerSettle {
    fn attempt(resolution: AttemptResolution) -> BrokerSettle {
        BrokerSettle {
            attempt: Some(resolution),
            close_findings: false,
        }
    }

    fn apply(
        &self,
        tx: &Transaction<'_>,
        intent: &str,
        now: i64,
    ) -> std::result::Result<(), DomainError> {
        if let Some(resolution) = &self.attempt {
            chain::resolve_broker_attempt(tx, intent, resolution, now)?;
        }
        if self.close_findings {
            tx.execute(
                "UPDATE execution_reconcile SET resolved_at_ns=?2 \
                 WHERE order_id=?1 AND resolved_at_ns IS NULL",
                params![intent, now],
            )?;
        }
        Ok(())
    }
}

/// The reason a `PAPER` order's `Rejected` event carries: the venue, the
/// `IN-0058` class, the refusal and the broker's own code and message — the
/// message masked (`chain::mask_digit_runs`), so an account number the broker
/// echoed never lands in a file.
fn broker_rejection(
    venue: &str,
    class: &str,
    refusal: &str,
    code: &str,
    msg: &str,
) -> Result<String> {
    Ok(serde_json::to_string(&serde_json::json!({
        "venue": venue,
        "class": class,
        "refusal": refusal,
        "code": code,
        "msg": chain::mask_digit_runs(msg),
    }))?)
}

/// How long after a `PENDING` attempt was recorded execd may still send it
/// again on proof that every earlier send was withdrawn before it left
/// (`BrokerSubmitOutcome::Withdrawn`). `[U]` prior: thirty seconds — half the
/// paper venue's evidence window (`kis_venue::UNKNOWN_MATCH_WINDOW_NS`, which
/// is anchored on the attempt's instant), so a send made under the attempt is
/// still matched to it if its own answer is lost. Past it the attempt is
/// `REJECTED` (`NOT_SENT`), nothing having left, and a new decision is the
/// runner's.
pub const BROKER_RESEND_WINDOW_NS: i64 = 30 * 1_000_000_000;

impl DurableExecution {
    /// Execd: drives a `PAPER` intent to the broker's simulated venue — the
    /// one path on which an order leaves the process (`IMP-40` §10, owner
    /// approval 2026-10-04).
    ///
    /// The order of what becomes durable is the contract:
    ///
    /// 1. a cancel the runner asked for before anything left: the order is
    ///    cancelled here (`CancelAck` of its whole quantity), never sent;
    /// 2. the venue's capability (`BrokerAdapter::admit`, the contest's
    ///    tradable list) and the thirteen checks with the paper authority
    ///    (`preflight_with_paper`), which must route to the broker — a refusal
    ///    is `PreflightDenied`, terminal;
    /// 3. `PreflightPassed`, with the permit;
    /// 4. the would-submit row: the request with every account field masked
    ///    (an order the venue cannot express is `PreflightDenied`
    ///    `VENUE_PAYLOAD_UNBUILDABLE`, an operator's to hear of);
    /// 5. **in its own committed transaction**, the send attempt `PENDING` and
    ///    the would-submit's send count — before the request leaves;
    /// 6. one send (`BrokerAdapter::submit`), never retried;
    /// 7. the answer, in the transaction of the event it becomes: `Accepted`
    ///    → `Submitted` with the broker's order id (and its branch on the
    ///    attempt), then `Ack`; a refusal or a request that never left →
    ///    `Rejected` with its class and code (a rate refusal too: the next
    ///    decision is the runner's, as a new intent); an ambiguous send →
    ///    `UNKNOWN_RECOVERY`, the attempt `UNKNOWN`; a send withdrawn before
    ///    it left → nothing yet (the attempt stays `PENDING`).
    ///
    /// An intent with a recorded attempt is never sent again, whatever the
    /// attempt says — with one exception: a `PENDING` attempt whose every send
    /// this adapter withdrew before it left (`BrokerAdapter::unsent_since`,
    /// proof held in this process only) is sent again under the same attempt,
    /// within [`BROKER_RESEND_WINDOW_NS`] and after admit and preflight are
    /// judged again. Without that proof a `PENDING` attempt (a crash between
    /// 5 and 7) becomes `UNKNOWN`; an answered one is applied from the row.
    /// A working order takes its cancel here too
    /// ([`Self::drive_broker_cancel`]); its fills arrive pushed (`intake`),
    /// never polled.
    ///
    /// No refusal of one intent fences execd: a would-submit row that holds
    /// another payload, or one that cannot take the attempt, `REJECT`s the
    /// intent with its code — nothing having left — instead of failing a
    /// transaction.
    ///
    /// `adapter` supplies the preflight observations only — nothing else of
    /// it is called.
    #[allow(clippy::too_many_arguments)]
    pub fn drive_broker(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        broker: &mut dyn BrokerAdapter,
        authority: Option<&PaperVenueAuthority>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.drive_broker_with(
            id,
            adapter,
            broker,
            authority,
            &ApprovalEvidence::none(),
            now,
            fault,
        )
    }

    /// Execd: drives a live intent (`LIMITED_LIVE` / `PRODUCTION_LIVE`) to its
    /// live venue — [`Self::drive_broker`]'s path, step for step, under the
    /// account's live `approval` instead of a paper authority
    /// (`STAGE-BOUNDARIES.md` §9-2, §9-4): check 5 routes it to the broker
    /// only on complete evidence for its own account, or — an order adding no
    /// risk — on a declared live account whose book holds a live-filled lot of
    /// the pair. `approval` is what the live venue's approval source read
    /// (`execution::live_approval`), never a value of this process's own.
    #[allow(clippy::too_many_arguments)]
    pub fn drive_live(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        broker: &mut dyn BrokerAdapter,
        approval: &ApprovalEvidence,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.drive_broker_with(id, adapter, broker, None, approval, now, fault)
    }

    /// The one broker send path of [`Self::drive_broker`] and
    /// [`Self::drive_live`]: the venue must take the order's mode
    /// (`BrokerVenue::takes` — a paper venue `PAPER` only, a live venue the
    /// live modes only), so a live intent can never reach the paper venue nor
    /// a paper intent a live one.
    #[allow(clippy::too_many_arguments)]
    fn drive_broker_with(
        &mut self,
        id: &str,
        adapter: &mut impl ExecutionAdapter,
        broker: &mut dyn BrokerAdapter,
        authority: Option<&PaperVenueAuthority>,
        approval: &ApprovalEvidence,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        if !self.writer.read(|conn| broker_order(conn, id))? {
            return Err(HostError::Contract(
                "only a PAPER or live order is driven to a broker",
            ));
        }
        self.advance_cancel(id, now)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        // An adopted order is never sent: the broker's declared record is its answer.
        if request.adopted.is_some() {
            return self.apply_adopted(id, now);
        }
        if !broker.venue().takes(request.mode) {
            return Err(HostError::Contract(
                "the broker venue does not take this order's mode",
            ));
        }
        match record.state() {
            OrderState::Intent | OrderState::Preflight => {}
            OrderState::PendingCancel => return self.drive_broker_cancel(id, broker, now, fault),
            OrderState::UnknownRecovery => {
                return self.drive_broker_cancel_unknown(id, broker, now, fault);
            }
            _ => {
                self.cancel_asked.remove(id);
                return Ok(());
            }
        }
        let venue = broker.venue().code();
        // One request that leaves per intent, ever: an attempt on file is
        // settled from the file — unless every send under it was withdrawn
        // before it left, and this process still holds that proof.
        let attempt = self.writer.read(|conn| chain::broker_attempt(conn, id))?;
        let resend = match &attempt {
            None => false,
            Some(open) if open.outcome == "PENDING" && broker.unsent_since(id).is_some() => true,
            Some(answered) => return self.settle_attempt(id, answered, now),
        };
        // While a proven-unsent attempt is open, every refusal below answers
        // it: nothing left, so `REJECTED` (`NOT_SENT`) is the truth.
        let unsent = |code: &str, detail: &str| -> Option<BrokerSettle> {
            resend.then(|| {
                BrokerSettle::attempt(AttemptResolution {
                    outcome: "REJECTED",
                    broker_order_id: None,
                    msg_cd: Some(code.to_owned()),
                    msg: Some(format!("[NOT_SENT] {detail}")),
                    broker_org_no: None,
                })
            })
        };
        // A cancel the runner asked for before anything left: cancelled here,
        // never sent (a cancel can never override an order that may have
        // left — an attempt without proof was settled above).
        let cancel_open = self.writer.read(|conn| {
            Ok(cancel_attempts(conn, id)?
                .iter()
                .any(|attempt| attempt.open))
        })?;
        if cancel_open {
            let settle = unsent(
                "CANCELLED_BEFORE_SEND",
                "the runner cancelled the order before it was sent",
            );
            return self.event_full(
                &format!("{id}:cancel-unsent"),
                id,
                OrderEvent::CancelAck {
                    cancelled_qty: record.remaining(),
                },
                None,
                None,
                settle.as_ref(),
                now,
                CrashPoint::None,
            );
        }
        // FIX-1025 A8, one order per account, instrument and side in doubt:
        // a new order adding risk waits while another send of the same key
        // has no broker answer (`PENDING` / `UNKNOWN`, its order not sealed)
        // or the account's newest open-orders read shows one working that
        // execd holds no broker identity for — until a read names it or shows
        // it gone. Held, not refused: the intent stays and is driven again.
        // A sell is never held here (the broker caps it at its 주문가능수량, and
        // a protective exit is never blocked).
        if attempt.is_none() && request.plan.purpose.is_new_risk() {
            let order = &request.order;
            let unresolved = self.writer.read(|conn| {
                Ok(conn
                    .query_row(
                        "SELECT 1 FROM orders o JOIN execution_broker_submits s \
                         ON s.intent_id=o.order_id WHERE o.account_id=?1 AND o.instrument_id=?2 \
                         AND o.side=?3 AND o.order_id<>?4 AND s.outcome IN ('PENDING','UNKNOWN') \
                         AND o.state NOT IN ('FILLED','CANCELLED','REJECTED') LIMIT 1",
                        params![
                            order.account_id(),
                            order.instrument_id().as_str(),
                            order.side().code(),
                            id
                        ],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some())
            })?;
            if unresolved {
                return Err(HostError::Contract(DUPLICATE_SEND_UNRESOLVED));
            }
            if broker.working_unheld(order, now.unix_ns) {
                return Err(HostError::Contract(DUPLICATE_WORKING_UNHELD));
            }
        }
        if let Some(open) = &attempt
            && now.unix_ns.saturating_sub(open.attempt_at_ns) > BROKER_RESEND_WINDOW_NS
        {
            return self.apply_submit(
                id,
                venue,
                BrokerSubmitOutcome::NotSent {
                    reason: "every send was withdrawn before it left, until the resend window \
                             closed"
                        .to_owned(),
                },
                None,
                now,
            );
        }
        if let Err(deny) = broker.admit_planned(
            &request.order,
            request.plan.purpose,
            Some(request.plan.reservation_price),
        ) {
            let settle = unsent(deny.reason, &deny.detail);
            return self.event_full(
                &format!("{id}:venue-denied"),
                id,
                OrderEvent::PreflightDenied {
                    reason: chain::json(&deny)?,
                },
                None,
                None,
                settle.as_ref(),
                now,
                fault,
            );
        }
        let prepared = adapter
            .preflight(&request, now.unix_ns)
            .map_err(|_| HostError::Contract("adapter preflight observation unavailable"))?;
        let permit = match self.preflight_answer(&request, &prepared, authority, approval, now)? {
            Ok(permit) => permit,
            Err(deny) => {
                let settle = unsent("PREFLIGHT_DENIED", "preflight refused the send");
                return self.event_full(
                    &format!("{id}:preflight-denied"),
                    id,
                    OrderEvent::PreflightDenied {
                        reason: chain::json(&deny)?,
                    },
                    None,
                    None,
                    settle.as_ref(),
                    now,
                    fault,
                );
            }
        };
        if permit.route != Route::Broker {
            return Err(HostError::Contract(
                "a PAPER or live permit must route the order to the broker",
            ));
        }
        let permit = crate::execution::PreflightRecord::from(&permit);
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
        // The request is a function of the intent alone: one the venue cannot
        // express now never can, so it is refused for good — and named, so an
        // operator hears of a protective exit that cannot go.
        let payload = match broker.payload(&request.order) {
            Ok(payload) => payload,
            Err(reason) => {
                let deny = crate::execution::VenueDeny::new(
                    "VENUE_PAYLOAD_UNBUILDABLE",
                    reason.clone(),
                    true,
                );
                let settle = unsent("VENUE_PAYLOAD_UNBUILDABLE", &reason);
                return self.event_full(
                    &format!("{id}:payload-denied"),
                    id,
                    OrderEvent::PreflightDenied {
                        reason: chain::json(&deny)?,
                    },
                    None,
                    None,
                    settle.as_ref(),
                    now,
                    fault,
                );
            }
        };
        let payload_json = chain::json(&payload)?;
        let payload_hash = chain::digest(&payload)?;
        let recorded: Option<String> = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT payload_json FROM execution_would_submits WHERE intent_id=?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?)
        })?;
        let refusal = match &recorded {
            // Another request than the one on file: nothing is sent under it.
            Some(old) if *old != payload_json => Some("WOULD_SUBMIT_PAYLOAD_CHANGED"),
            Some(_) if resend => None,
            Some(_) => self.writer.read(|conn| {
                chain::pending_refusal(conn, id, &payload_hash, request.mode.code())
            })?,
            None if resend => Some("WOULD_SUBMIT_MISSING"),
            None => None,
        };
        if let Some(code) = refusal {
            let rejection = broker_rejection(
                venue,
                "NOT_SENT",
                code,
                code,
                "the would-submit evidence cannot take this send",
            )?;
            let settle = unsent(code, "the would-submit evidence cannot take this send");
            return self.event_full(
                &format!("{id}:not-sent:{code}"),
                id,
                OrderEvent::Rejected { reason: rejection },
                None,
                None,
                settle.as_ref(),
                now,
                CrashPoint::None,
            );
        }
        if recorded.is_none() {
            self.writer.write_transaction(|tx| {
                tx.execute(
                    "INSERT INTO execution_would_submits VALUES (?1,?2,?3,?4,?5,0)",
                    params![
                        id,
                        payload_json,
                        payload_hash,
                        request.mode.code(),
                        now.unix_ns
                    ],
                )?;
                Ok(())
            })?;
        }
        if !resend {
            self.writer.write_transaction(|tx| {
                chain::insert_broker_pending(
                    tx,
                    id,
                    request.order.account_id(),
                    venue,
                    &payload_hash,
                    now.unix_ns,
                    request.mode.code(),
                )
            })?;
        }
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        let outcome = broker.submit(&request.order, now.unix_ns);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        self.apply_submit(id, venue, outcome, Some(permit), now)
    }

    /// Execd: an adopted order's events (`IntentHandoff::adopted`,
    /// `crate::paper_adopt`) in place of a send — `PreflightPassed` (warning
    /// [`crate::execution::ADOPTED_BROKER_ORDER`]), `Submitted` with the
    /// broker's order id and `Ack` at the broker's instant, then each `Fill` at
    /// its own. Each event has a fixed id, so a second call — after a stop
    /// half way, or on a sealed order — records only what is missing. Nothing
    /// is sent and no venue is asked.
    pub fn apply_adopted(&mut self, id: &str, now: Time) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, _) = self.writer.read(|conn| chain::load(conn, id))?;
        let Some(adopted) = request.adopted.clone() else {
            return Err(HostError::Contract("the order is not an adopted one"));
        };
        let at = adopted.submitted_at_ns;
        let permit = crate::execution::PreflightRecord {
            warnings: vec![crate::execution::ADOPTED_BROKER_ORDER.to_owned()],
            needs_operator: false,
        };
        let mut events = vec![
            (
                format!("{id}:adopted:preflight"),
                OrderEvent::PreflightPassed,
                Some(permit.clone()),
                at,
            ),
            (
                format!("{id}:adopted:submit"),
                OrderEvent::Submitted {
                    order_id: adopted.broker_order_id.clone(),
                },
                Some(permit),
                at,
            ),
            (format!("{id}:adopted:ack"), OrderEvent::Ack, None, at),
        ];
        for fill in &adopted.fills {
            events.push((
                format!("{id}:adopted:fill:{}", fill.fill_id.as_str()),
                OrderEvent::Fill {
                    fill_id: fill.fill_id.clone(),
                    qty: fill.qty,
                    price: fill.price,
                    fee: fill.fee,
                },
                None,
                fill.at_ns,
            ));
        }
        for (event_id, event, preflight, occurred_at_ns) in events {
            self.event_full_at(
                &event_id,
                id,
                event,
                preflight,
                None,
                None,
                occurred_at_ns,
                now,
                CrashPoint::None,
            )?;
        }
        Ok(())
    }

    /// Turns the one send's answer into the order's next event, resolving the
    /// attempt in that event's transaction ([`Self::drive_broker`] step 6).
    fn apply_submit(
        &mut self,
        id: &str,
        venue: &str,
        outcome: BrokerSubmitOutcome,
        permit: Option<crate::execution::PreflightRecord>,
        now: Time,
    ) -> Result<()> {
        match outcome {
            BrokerSubmitOutcome::Accepted {
                broker_order_id,
                msg_cd,
                broker_org_no,
            } => {
                let settle = BrokerSettle::attempt(AttemptResolution {
                    outcome: "ACCEPTED",
                    broker_order_id: Some(broker_order_id.as_str().to_owned()),
                    msg_cd: (!msg_cd.is_empty()).then_some(msg_cd),
                    msg: None,
                    broker_org_no,
                });
                self.event_full(
                    &format!("{id}:submit"),
                    id,
                    OrderEvent::Submitted {
                        order_id: broker_order_id,
                    },
                    permit,
                    None,
                    Some(&settle),
                    now,
                    CrashPoint::None,
                )?;
                // The broker took the order: it rests at the venue.
                self.event(
                    &format!("{id}:ack"),
                    id,
                    OrderEvent::Ack,
                    now,
                    CrashPoint::None,
                )
            }
            BrokerSubmitOutcome::Refused { refusal, code, msg } => {
                let reason =
                    broker_rejection(venue, refusal.class().code(), refusal.code(), &code, &msg)?;
                let settle = BrokerSettle::attempt(AttemptResolution {
                    outcome: "REJECTED",
                    broker_order_id: None,
                    msg_cd: Some(code),
                    msg: Some(format!("[{}] {msg}", refusal.code())),
                    broker_org_no: None,
                });
                self.event_full(
                    &format!("{id}:broker-rejected"),
                    id,
                    OrderEvent::Rejected { reason },
                    None,
                    None,
                    Some(&settle),
                    now,
                    CrashPoint::None,
                )
            }
            BrokerSubmitOutcome::NotSent { reason } => {
                let rejection =
                    broker_rejection(venue, "NOT_SENT", "NOT_SENT", "NOT_SENT", &reason)?;
                let settle = BrokerSettle::attempt(AttemptResolution {
                    outcome: "REJECTED",
                    broker_order_id: None,
                    msg_cd: Some("NOT_SENT".to_owned()),
                    msg: Some(format!("[NOT_SENT] {reason}")),
                    broker_org_no: None,
                });
                self.event_full(
                    &format!("{id}:broker-rejected"),
                    id,
                    OrderEvent::Rejected { reason: rejection },
                    None,
                    None,
                    Some(&settle),
                    now,
                    CrashPoint::None,
                )
            }
            // Proven unsent, nothing decided: the attempt stays `PENDING` and
            // the order `PREFLIGHT`, its reservation held; the next drive
            // sends it again while the adapter holds the proof
            // (`drive_broker`), and a restart makes it `UNKNOWN`.
            BrokerSubmitOutcome::Withdrawn { .. } => Ok(()),
            BrokerSubmitOutcome::Ambiguous { stage, code } => {
                let settle = BrokerSettle::attempt(AttemptResolution {
                    outcome: "UNKNOWN",
                    broker_order_id: None,
                    msg_cd: code,
                    msg: Some(format!("[AMBIGUOUS_SUBMIT] {stage}")),
                    broker_org_no: None,
                });
                self.event_full(
                    &format!("{id}:ambiguous"),
                    id,
                    OrderEvent::Unknown {
                        reason: format!(
                            "AMBIGUOUS_SUBMIT at {stage}: the broker may hold the order"
                        ),
                    },
                    None,
                    None,
                    Some(&settle),
                    now,
                    CrashPoint::None,
                )
            }
        }
    }

    /// An intent still `INTENT`/`PREFLIGHT` with a send attempt on file:
    /// settled from the file, never sent again. `PENDING` — the attempt's
    /// answer was never recorded, so the broker may hold the order — becomes
    /// `UNKNOWN_RECOVERY` and the attempt `UNKNOWN`; an answered attempt is
    /// applied as it was answered.
    fn settle_attempt(&mut self, id: &str, attempt: &BrokerAttempt, now: Time) -> Result<()> {
        match attempt.outcome.as_str() {
            "PENDING" => {
                let settle = BrokerSettle::attempt(AttemptResolution {
                    outcome: "UNKNOWN",
                    broker_order_id: None,
                    msg_cd: Some("NO_ANSWER_RECORDED".to_owned()),
                    msg: Some("[AMBIGUOUS_SUBMIT] the send's answer was never recorded".to_owned()),
                    broker_org_no: None,
                });
                self.event_full(
                    &format!("{id}:attempt-pending"),
                    id,
                    OrderEvent::Unknown {
                        reason: "a send attempt with no recorded answer: the broker may hold the \
                                 order, and it is never sent again"
                            .into(),
                    },
                    None,
                    None,
                    Some(&settle),
                    now,
                    CrashPoint::None,
                )
            }
            "ACCEPTED" => {
                let order_id = attempt
                    .broker_order_id
                    .clone()
                    .ok_or(HostError::Contract(
                        "an accepted attempt without an order id",
                    ))
                    .and_then(|id| {
                        OrderId::new(id).map_err(|_| HostError::Contract("invalid broker order id"))
                    })?;
                self.event(
                    &format!("{id}:attempt-accepted"),
                    id,
                    OrderEvent::Submitted { order_id },
                    now,
                    CrashPoint::None,
                )?;
                self.event(
                    &format!("{id}:ack"),
                    id,
                    OrderEvent::Ack,
                    now,
                    CrashPoint::None,
                )
            }
            "REJECTED" => self.event(
                &format!("{id}:attempt-rejected"),
                id,
                OrderEvent::Rejected {
                    reason: broker_rejection(
                        &attempt.venue,
                        "RECORDED",
                        "RECORDED",
                        attempt.msg_cd.as_deref().unwrap_or("-"),
                        attempt.msg.as_deref().unwrap_or(""),
                    )?,
                },
                now,
                CrashPoint::None,
            ),
            "UNKNOWN" => self.event(
                &format!("{id}:attempt-unknown"),
                id,
                OrderEvent::Unknown {
                    reason: "the send attempt's outcome is UNKNOWN".into(),
                },
                now,
                CrashPoint::None,
            ),
            _ => Err(HostError::Contract("unknown broker attempt outcome")),
        }
    }

    /// A restarted execd's step for a `PAPER` order (`recover_chain`): an
    /// attempt left `PENDING` becomes `UNKNOWN` — the broker may hold the
    /// order, and it is not sent again (`LIVE-5` "restart during pending
    /// order"); an answered attempt of an order still `INTENT`/`PREFLIGHT` is
    /// applied from the file.
    ///
    /// Every order working at the broker (`SUBMITTED`, `ACK`, `PARTIAL`,
    /// `PENDING_CANCEL`) becomes `UNKNOWN_RECOVERY` too. Unlike the Shadow
    /// venue, which re-derives a working order from the tape, the broker
    /// pushed its news as notices while execd was down and nobody heard them:
    /// the order may have filled or been cancelled. Only reconciliation — the
    /// broker's daily-order row of its order number, or an operator — says
    /// what it became, and meanwhile every reservation stays held.
    fn recover_paper(
        &mut self,
        id: &str,
        record: &stock_execution::OrderRecord,
        now: Time,
    ) -> Result<()> {
        let attempt = self.writer.read(|conn| chain::broker_attempt(conn, id))?;
        match (record.state(), attempt) {
            (OrderState::Intent | OrderState::Preflight, Some(attempt)) => {
                self.settle_attempt(id, &attempt, now)
            }
            (
                OrderState::Submitted
                | OrderState::Ack
                | OrderState::Partial
                | OrderState::PendingCancel,
                _,
            ) => self.event(
                &format!("{id}:restart:{}", record.revision()),
                id,
                OrderEvent::Unknown {
                    reason: "restart at unresolved broker boundary: the broker's notices \
                             while execd was down were not heard"
                        .into(),
                },
                now,
                CrashPoint::None,
            ),
            _ => Ok(()),
        }
    }

    /// Asks the broker to cancel a `PAPER` order in `PENDING_CANCEL` and
    /// applies its answer (`BrokerAdapter::cancel`): broker truth events in
    /// order, nothing yet (the cancel is in flight and is not sent again), a
    /// request that did not go out (asked again after
    /// [`CANCEL_REDRIVE_INTERVAL_NS`]), or a lost answer —
    /// `UNKNOWN_RECOVERY`, every reservation held.
    /// SB-50-CXL (lead 46 2026-10-13): the cancel of a `PAPER` order execd
    /// holds in `UNKNOWN_RECOVERY` — its answer was lost — goes to the broker
    /// once per attempt, so a buy whose fate is unknown is withdrawn on the
    /// print its lot's exit sells (else it may fill after the sale). A cancel
    /// lowers risk, so no kill or drain gate holds it.
    ///
    /// Nothing the broker answers is applied: the record leaves
    /// `UNKNOWN_RECOVERY` only by reconciliation, and the reservation moves
    /// only with the record. The answer — accepted, refused ("no order",
    /// "already filled"), ambiguous — is kept as an unresolved finding, the
    /// evidence the reconciliation reads; it closes with the order's clean
    /// reconcile. The attempt stays open: a terminal reconciled order settles
    /// it, a working one takes the `PENDING_CANCEL` path ([`Self::advance_cancel`]).
    ///
    /// One send ever per attempt: the marker ([`unknown_cancel_identity`]) is
    /// written `SENDING` before the venue is asked. A marker still `SENDING`
    /// here was left by a stop between the marker and the answer — whether
    /// the cancel left is unknown — and is settled `AMBIGUOUS` with a finding,
    /// never sent again (lead 46).
    ///
    /// One more send is possible, and accepted (lead 46): an order that went
    /// `UNKNOWN_RECOVERY` because its **cancel's** answer was lost
    /// (`PENDING_CANCEL` → ambiguous) still has that attempt open and no
    /// marker, so this path sends its cancel once more — the broker refuses a
    /// cancel of a cancelled or filled order, and it only lowers risk.
    fn drive_broker_cancel_unknown(
        &mut self,
        id: &str,
        broker: &mut dyn BrokerAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        let open = self.writer.read(|conn| {
            Ok(cancel_attempts(conn, id)?
                .into_iter()
                .find(|attempt| attempt.open))
        })?;
        let Some(open) = open else {
            return Ok(());
        };
        // A cancel that did not leave is tried again no sooner than a
        // PENDING_CANCEL one is re-driven.
        if self.cancel_asked.get(id).is_some_and(|asked| {
            now.monotonic_ns.saturating_sub(*asked) < CANCEL_REDRIVE_INTERVAL_NS
        }) {
            return Ok(());
        }
        let marker = key(&unknown_cancel_identity(id, open.attempt));
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        let finding_id = format!("{id}:cancel-unknown:{}", open.attempt);
        match self
            .writer
            .read(|conn| unknown_cancel_marker(conn, id, open.attempt))?
            .as_deref()
        {
            None | Some("NOT_SENT") => {}
            Some("SENDING") => {
                self.writer.write_transaction(|tx| {
                    tx.execute(
                        "UPDATE idempotency_keys SET outcome='AMBIGUOUS', settled_at_ns=?2 \
                         WHERE idempotency_key=?1",
                        params![marker, now.unix_ns],
                    )?;
                    chain::finding(
                        tx,
                        &finding_id,
                        &request,
                        &record,
                        None,
                        "RECOVERING",
                        "CANCEL_UNDER_UNKNOWN_AMBIGUOUS: the cancel was being sent when execd \
                         stopped - whether it left is unknown; not sent again",
                        now.unix_ns,
                        false,
                    )
                })?;
                return Ok(());
            }
            Some(_) => return Ok(()),
        }
        self.writer.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO idempotency_keys \
                 (idempotency_key,scope,request_hash,outcome,created_at_ns) \
                 VALUES (?1,?2,?3,'SENDING',?4) \
                 ON CONFLICT(idempotency_key) DO UPDATE SET outcome='SENDING', settled_at_ns=NULL",
                params![
                    marker,
                    SCOPE,
                    hex::encode(Sha256::digest(marker.as_bytes())),
                    now.unix_ns
                ],
            )?;
            Ok(())
        })?;
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        self.cancel_asked.insert(id.to_owned(), now.monotonic_ns);
        let outcome = broker.cancel(&record, now.unix_ns);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        let (settled, detail) = match outcome {
            // It did not leave (the venue's own backoff and escalation hold
            // its retries): it may go on a later drive.
            BrokerCancelOutcome::NotSent { .. } => {
                self.writer.write_transaction(|tx| {
                    tx.execute(
                        "UPDATE idempotency_keys SET outcome='NOT_SENT', settled_at_ns=?2 \
                         WHERE idempotency_key=?1",
                        params![marker, now.unix_ns],
                    )?;
                    Ok(())
                })?;
                return Ok(());
            }
            BrokerCancelOutcome::Ambiguous { reason } => (
                "AMBIGUOUS",
                format!(
                    "CANCEL_UNDER_UNKNOWN_AMBIGUOUS: {reason}; not sent again - \
                     reconciliation decides"
                ),
            ),
            BrokerCancelOutcome::Answered(events) => (
                "ANSWERED",
                format!(
                    "CANCEL_UNDER_UNKNOWN_ANSWERED: {events:?} - evidence only, the order \
                     stays UNKNOWN_RECOVERY until reconciliation"
                ),
            ),
        };
        self.writer.write_transaction(|tx| {
            tx.execute(
                "UPDATE idempotency_keys SET outcome=?2, settled_at_ns=?3 WHERE idempotency_key=?1",
                params![marker, settled, now.unix_ns],
            )?;
            chain::finding(
                tx,
                &finding_id,
                &request,
                &record,
                None,
                "RECOVERING",
                &detail,
                now.unix_ns,
                false,
            )
        })?;
        Ok(())
    }

    fn drive_broker_cancel(
        &mut self,
        id: &str,
        broker: &mut dyn BrokerAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        let (record, refused) = self
            .writer
            .read(|conn| Ok((chain::load(conn, id)?.1, refused_cancels(conn, id)?)))?;
        // One cancel, then on a refusal spaced out (FIX-1025 A7): the venue
        // reads the order first and sends nothing when it is gone.
        if self.cancel_asked.get(id).is_some_and(|asked| {
            now.monotonic_ns.saturating_sub(*asked) < cancel_interval_ns(refused)
        }) {
            return Ok(());
        }
        let attempt = record.revision();
        chain::crash(fault, CrashPoint::BeforeAdapter)?;
        self.cancel_asked.insert(id.to_owned(), now.monotonic_ns);
        let outcome = broker.cancel(&record, now.unix_ns);
        chain::crash(fault, CrashPoint::AfterAdapter)?;
        match outcome {
            BrokerCancelOutcome::NotSent { .. } => Ok(()),
            BrokerCancelOutcome::Ambiguous { reason } => self.event(
                &format!("{id}:cancel-ambiguous:{attempt}"),
                id,
                OrderEvent::Unknown { reason },
                now,
                CrashPoint::None,
            ),
            BrokerCancelOutcome::Answered(events) if events.len() > 16 => self.event(
                &format!("{id}:cancel-overflow:{attempt}"),
                id,
                OrderEvent::Unknown {
                    reason: "broker cancel answer exceeds bounded batch".into(),
                },
                now,
                CrashPoint::None,
            ),
            BrokerCancelOutcome::Answered(events) => {
                for (index, event) in events.into_iter().enumerate() {
                    self.intake_sealing(
                        &format!("{id}:cancel-response:{attempt}:{index}"),
                        id,
                        event,
                        None,
                        now,
                        fault,
                    )?;
                }
                Ok(())
            }
        }
    }

    /// The attempt settlement a broker resolution of `id` carries, or the
    /// contract refusal when the evidence contradicts the attempt on file.
    ///
    /// * `UNKNOWN`, the broker refused → `REJECTED` (a refused order holds no
    ///   broker id there; the event may still name it);
    /// * `UNKNOWN`, an order named → `ACCEPTED` with that id and the branch,
    ///   when the evidence stated it;
    /// * `ACCEPTED` under the same id, whatever became of the order since
    ///   (filled, cancelled, expired, or refused after the broker took it —
    ///   a refusal notice or a daily-order row) → the attempt stays as it was
    ///   answered (it is final) and only the findings close.
    fn broker_settle(&self, id: &str, resolution: &BrokerResolution) -> Result<BrokerSettle> {
        let attempt = self
            .writer
            .read(|conn| chain::broker_attempt(conn, id))?
            .ok_or(HostError::Contract("a PAPER order without a send attempt"))?;
        let refused = resolution.observed == OrderState::Rejected;
        let named = resolution
            .broker_order_id
            .as_ref()
            .map(|order_id| order_id.as_str().to_owned());
        Ok(match (attempt.outcome.as_str(), refused, &named) {
            ("UNKNOWN", true, _) => BrokerSettle {
                attempt: Some(AttemptResolution {
                    outcome: "REJECTED",
                    broker_order_id: None,
                    msg_cd: Some("RECONCILED".to_owned()),
                    msg: Some(format!("[RECONCILED] {}", resolution.evidence)),
                    broker_org_no: None,
                }),
                close_findings: true,
            },
            ("UNKNOWN", false, Some(_)) => BrokerSettle {
                attempt: Some(AttemptResolution {
                    outcome: "ACCEPTED",
                    broker_order_id: named.clone(),
                    msg_cd: Some("RECONCILED".to_owned()),
                    msg: Some(format!("[RECONCILED] {}", resolution.evidence)),
                    broker_org_no: resolution.broker_org_no.clone(),
                }),
                close_findings: true,
            },
            ("ACCEPTED", _, Some(order_id))
                if attempt.broker_order_id.as_deref() == Some(order_id.as_str()) =>
            {
                BrokerSettle {
                    attempt: None,
                    close_findings: true,
                }
            }
            _ => {
                return Err(HostError::Contract(
                    "the broker evidence contradicts the send attempt on file",
                ));
            }
        })
    }

    /// The `ReconcileResolved` a broker resolution states: what the broker
    /// says became of the order.
    ///
    /// A REST cumulative or a refusal notice never names a fill
    /// (`plan/S8.md` D ④-c), so with nothing held the answer carries no fill
    /// identity (`counted_fill_ids: None`). With fills **held** for
    /// attribution it names them with the applied ones: every venue
    /// resolution is built from evidence received after the question the
    /// venue registered at the record's current revision (`kis_venue`
    /// `need`/`rows_after`, `toss_venue` `need`), so after every held fill
    /// arrived, and a broker's cumulative counts every execution before its
    /// own snapshot — a fill whose notice we already held among them. Without
    /// this a fill held over shares a row counted (a notice late behind a gap)
    /// stayed held for good, and the pair's truth with it.
    fn broker_resolved(
        resolution: &BrokerResolution,
        record: &stock_execution::OrderRecord,
    ) -> OrderEvent {
        OrderEvent::ReconcileResolved {
            observed: resolution.observed,
            order_id: resolution.broker_order_id.clone(),
            cumulative_filled: resolution.cumulative_filled,
            avg_fill_price: resolution.avg_fill_price,
            observed_cancelled: resolution.cancelled,
            counted_fill_ids: (!record.pending_attribution().is_empty())
                .then(|| Self::counted_with_held(record)),
        }
    }

    /// Execd: names a `PAPER` order held in `UNKNOWN_RECOVERY` from
    /// reconciliation's unique match (`BrokerResolution`): one
    /// `ReconcileResolved` carrying the broker's order id and what it says
    /// became of the order ([`Self::broker_resolved`]), the attempt settled
    /// ([`Self::broker_settle`]), and the reconcile findings the `Unknown`
    /// left closed — all in one transaction.
    pub fn resolve_broker_unknown(
        &mut self,
        id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        if !request.mode.submits_to_broker() || record.state() != OrderState::UnknownRecovery {
            return Err(HostError::Contract(
                "only a PAPER or live order in UNKNOWN_RECOVERY is resolved from broker evidence",
            ));
        }
        let event = Self::broker_resolved(resolution, &record);
        // OPS-15: counted before either refusal below can return — broker
        // evidence naming another order than the one on record is a
        // duplicate order whatever happens to the evidence next.
        self.tally
            .note_broker_identity(id, record.order_id(), &event);
        let settle = self.broker_settle(id, resolution)?;
        // Judged before the write: evidence the reducer refuses is the
        // caller's contract, not a durable failure that fences execd.
        stock_execution::reduce_order(&record, &event).map_err(|_| {
            HostError::Contract("the broker evidence is not a transition of this order")
        })?;
        self.event_full(
            &format!("{id}:broker-resolve:{}", record.revision()),
            id,
            event,
            None,
            None,
            Some(&settle),
            now,
            CrashPoint::None,
        )
    }

    /// Execd: restates a **working** `PAPER` order (`SUBMITTED`, `ACK`,
    /// `PARTIAL`, `PENDING_CANCEL`) from the broker's own row of it — fills
    /// the notice channel did not deliver (a gap in it, shares a held fill
    /// waits on), a remainder the broker cancelled, refused or let expire at
    /// the session's end. The order goes through `UNKNOWN_RECOVERY` exactly
    /// as a reconciliation does (`Unknown`, then `ReconcileResolved`), the
    /// attempt — `ACCEPTED` under the same broker id — untouched.
    ///
    /// Both events are judged before either is written, so evidence the
    /// reducer refuses is a contract refusal that leaves the order as it was;
    /// a crash between the two leaves it in `UNKNOWN_RECOVERY` with its
    /// accepted attempt, which reconciliation names again.
    pub fn resolve_broker_row(
        &mut self,
        id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        if !request.mode.submits_to_broker() || !broker_working(record.state()) {
            return Err(HostError::Contract(
                "only a working PAPER or live order is restated from its broker row",
            ));
        }
        let settle = self.broker_settle(id, resolution)?;
        if settle.attempt.is_some() {
            return Err(HostError::Contract(
                "a working PAPER order's attempt is answered already",
            ));
        }
        let query = OrderEvent::Unknown {
            reason: format!("broker daily-order reconciliation: {}", resolution.evidence),
        };
        let event = Self::broker_resolved(resolution, &record);
        let held = stock_execution::reduce_order(&record, &query)
            .map_err(|_| HostError::Contract("the order cannot await broker reconciliation"))?;
        stock_execution::reduce_order(&held.next, &event).map_err(|_| {
            HostError::Contract("the broker evidence is not a transition of this order")
        })?;
        let revision = record.revision();
        self.event(
            &format!("{id}:broker-row:{revision}"),
            id,
            query,
            now,
            CrashPoint::None,
        )?;
        self.event_full(
            &format!("{id}:broker-row-resolve:{revision}"),
            id,
            event,
            None,
            None,
            Some(&settle),
            now,
            CrashPoint::None,
        )
    }

    /// Execd: restates a **sealed** `PAPER` BUY's own answer with the broker's average —
    /// the recovery of an order whose broker row counted its shares with no average
    /// (US-PAPER-1 TNL/KBR/MPC/GFL 2026-10-21: an off-grid `ft_ccld_unpr3` read as none). The
    /// runner's lot could not take that answer (`manage::reconciled_truth` prices the shares
    /// it did not count by the broker's average, `IMP-CODE-RULES` §10) and stayed in
    /// `UNKNOWN_RECOVERY` with no shares, outside stop and exit management, while the lot
    /// journal held them.
    ///
    /// One `ReconcileResolved` restating the record's own state, broker id, cumulative and
    /// cancelled — only the average is the evidence's. A sealed order with shares nobody named
    /// takes exactly that answer and moves nothing (`stock_execution` `attribute_only`: no
    /// `SettleFill`/`UnattributedFill`, so no lot step and no second booking on either file);
    /// the runner reads the average off the event and prices the lot as it would have.
    /// Judged before the write, as [`Self::resolve_broker_row`] is.
    pub fn restate_sealed_average(
        &mut self,
        id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        if !request.mode.submits_to_broker()
            || !record.state().is_terminal()
            || record.unattributed_filled().raw() <= 0
            || request.order.side() != stock_position::Side::Buy
        {
            return Err(HostError::Contract(
                "only a sealed PAPER or live BUY with shares a broker row counted is restated \
                 with an average",
            ));
        }
        let Some(average) = resolution.avg_fill_price else {
            return Err(HostError::Contract("a restatement without an average"));
        };
        if resolution.observed != record.state()
            || resolution.cumulative_filled != record.cumulative_filled()
            || resolution
                .broker_order_id
                .as_ref()
                .is_some_and(|named| Some(named) != record.order_id())
        {
            return Err(HostError::Contract(
                "the evidence restates another order than the sealed one",
            ));
        }
        let event = OrderEvent::ReconcileResolved {
            observed: record.state(),
            order_id: record.order_id().cloned(),
            cumulative_filled: record.cumulative_filled(),
            avg_fill_price: Some(average),
            observed_cancelled: Some(record.cancelled()),
            counted_fill_ids: None,
        };
        let next = stock_execution::reduce_order(&record, &event)
            .map_err(|_| HostError::Contract("the sealed order does not take the restatement"))?;
        if next.effects.iter().any(|effect| {
            matches!(
                effect,
                stock_execution::ExecutionEffect::SettleFill { .. }
                    | stock_execution::ExecutionEffect::UnattributedFill { .. }
            )
        }) {
            return Err(HostError::Contract(
                "a restatement must move no share of a sealed order",
            ));
        }
        self.event(
            &format!("{id}:broker-average:{}", record.revision()),
            id,
            event,
            now,
            CrashPoint::None,
        )
    }

    /// Execd: holds a working `PAPER` order in `UNKNOWN_RECOVERY` because
    /// what became of it at the broker cannot be established (a `DAY` order
    /// past its session whose broker row never came): every reservation stays
    /// held, nothing is sent, and reconciliation — or an operator — names it.
    /// Never a resolution: an order nobody can see is not cancelled here.
    pub fn hold_broker_unknown(&mut self, id: &str, reason: &str, now: Time) -> Result<()> {
        self.owner(ServiceKind::Execd)?;
        let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
        if !request.mode.submits_to_broker() || !broker_working(record.state()) {
            return Err(HostError::Contract(
                "only a working PAPER or live order is held for broker reconciliation",
            ));
        }
        self.event(
            &format!("{id}:broker-hold:{}", record.revision()),
            id,
            OrderEvent::Unknown {
                reason: reason.to_owned(),
            },
            now,
            CrashPoint::None,
        )
    }

    /// Execd: sends one broker cash observation to the runtime
    /// (`Wire::BrokerCash`). A restatement, so it never takes either of the
    /// outbox's last two slots (they stay with frames a peer has to act on):
    /// `Ok(false)` when it had no room and was not sent — the runtime's copy
    /// then only ages toward its `valid_until_ns`.
    pub fn publish_broker_cash(
        &mut self,
        observation: crate::execution::BrokerCashObservation,
        now: Time,
    ) -> Result<bool> {
        self.owner(ServiceKind::Execd)?;
        observation.validate()?;
        if observation.observed_at_ns > now.unix_ns {
            return Err(HostError::Contract("future broker cash observation"));
        }
        if self.counts()?.1.saturating_add(2) >= MAX_UNACKED {
            return Ok(false);
        }
        let wire = Wire::BrokerCash {
            observation: Box::new(observation),
        };
        self.enqueue_chain(&wire, now, CrashPoint::None, |_| Ok(()))?;
        Ok(true)
    }

    /// Execd: the send attempt of `intent`, when one is on file.
    pub fn broker_attempt(&self, intent: &str) -> Result<Option<BrokerAttempt>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self
            .writer
            .read(|conn| chain::broker_attempt(conn, intent))?)
    }

    /// Execd: the instant `intent`'s order left for the venue by execd's execution journal
    /// ([`chain::sent_at`] — the runtime's `live_new_risk_today` dates the same send by the same
    /// event in its own copy of the journal), `None` while no event says it left.
    pub fn sent_at(&self, intent: &str) -> Result<Option<i64>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| chain::sent_at(conn, intent))?)
    }

    /// Execd: every attempt of `account` still `PENDING` or `UNKNOWN`.
    pub fn open_broker_attempts(&self, account: &str) -> Result<Vec<BrokerAttempt>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self
            .writer
            .read(|conn| chain::open_broker_attempts(conn, account))?)
    }

    /// Execd: the intent whose order the broker names `broker_order_id` on
    /// `account`, when execd holds one.
    pub fn intent_of_broker_order(
        &self,
        account: &str,
        broker_order_id: &str,
    ) -> Result<Option<String>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT order_id FROM orders WHERE account_id=?1 AND broker_order_id=?2",
                    params![account, broker_order_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        })?)
    }

    /// Execd: the orders of `account` a venue seats — every order still
    /// working (not `FILLED`/`CANCELLED`/`REJECTED`) and every one updated at
    /// or after `since_ns` — as [`Self::execution_book`] states them.
    pub fn account_book(&self, account: &str, since_ns: i64) -> Result<Vec<BookedOrder>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.intent_id, o.submitted_at_ns FROM execution_intents i \
                 JOIN orders o ON o.order_id=i.intent_id \
                 WHERE i.account_id=?1 \
                   AND (o.state NOT IN ('FILLED','CANCELLED','REJECTED') OR o.updated_at_ns >= ?2) \
                 ORDER BY i.intent_id",
            )?;
            let rows = stmt
                .query_map(params![account, since_ns], |r| {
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

    /// Runtime: the new risk of `account`'s live `BUY`s on the KST trade date of `now`, at
    /// `money_scale` (`execution::live_caps`, the Toss venue's measure) — what the planner holds
    /// the account's daily cap to (`plan::LiveCaps`). One measure with the venue's (G3 8th A-2,
    /// carry-over 4), one date — the send's:
    ///
    /// * a live `BUY` whose execution journal says it left ([`chain::sent_at`]: its first
    ///   `Submitted` or `Unknown` event) counts on the day it left — working, filled, cancelled
    ///   after it left and `UNKNOWN` alike, as the venue counts the sends that left at the same
    ///   instant: a send at 23:59 KST is that day's on both books, never the next day's on the
    ///   venue's alone;
    /// * one not ended that has not left yet (handed off, its send to come) counts today: it can
    ///   only leave today or later, so the planner never hands off past what the venue will take
    ///   (no intent burned on its refusal) — once it leaves it is dated by its send;
    /// * one that ended without leaving — refused at preflight or by the broker, never sent,
    ///   cancelled before its send — counts on neither side.
    ///
    /// A cancelled remainder is not subtracted (the product's rule, unchanged). Rows last moved
    /// two days before `now` or earlier are not read: a send of today moved its row today.
    pub fn live_new_risk_today(&self, account: &str, money_scale: u8, now: Time) -> Result<i128> {
        const DAY_NS: i64 = 86_400_000_000_000;
        let day = crate::execution::live_caps::trade_date(now.unix_ns);
        let handoffs: Vec<(IntentHandoff, i64)> = self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT intent_id FROM open_orders WHERE account_id=?1 AND side='BUY' \
                 AND (state NOT IN ('FILLED','CANCELLED','REJECTED') OR updated_at_ns >= ?2)",
            )?;
            let rows: Vec<String> = stmt
                .query_map(
                    params![account, now.unix_ns.saturating_sub(2 * DAY_NS)],
                    |r| r.get(0),
                )?
                .collect::<std::result::Result<_, _>>()?;
            let mut handoffs = Vec::new();
            for id in rows {
                let (handoff, record) = chain::load(conn, &id)?;
                if !handoff.mode.is_real_money() {
                    continue;
                }
                let at_ns = match chain::sent_at(conn, &id)? {
                    Some(sent_ns) => sent_ns,
                    None if !record.state().is_terminal() => now.unix_ns,
                    None => continue,
                };
                if crate::execution::live_caps::trade_date(at_ns) == day {
                    handoffs.push((handoff, at_ns));
                }
            }
            Ok(handoffs)
        })?;
        Ok(crate::execution::live_caps::day_new_risk(
            handoffs.iter().map(|(handoff, at_ns)| {
                (&handoff.order, Some(handoff.plan.reservation_price), *at_ns)
            }),
            &day,
            money_scale,
        ))
    }

    /// Execd (SB-48 3(b), lead 46 2026-10-13): what execd's book says
    /// `account` holds of `instrument` — each order's signed cumulative fills,
    /// across the share actions on file (LIVE-12, the reconcile's own rule) —
    /// beside the pair's orders still working at the broker, and whether
    /// `intent` has a cancel attempt still open. The holding is `None` when a
    /// share action cannot be placed or read. Read-only (the share-action
    /// ledger is cached).
    pub fn book_holding(
        &mut self,
        account: &str,
        instrument: &str,
        intent: &str,
        now: Time,
    ) -> Result<BookHolding> {
        self.owner(ServiceKind::Execd)?;
        let rows: Vec<(String, Option<i64>)> = self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.intent_id, o.submitted_at_ns FROM execution_intents i \
                 LEFT JOIN orders o ON o.order_id=i.intent_id \
                 WHERE i.account_id=?1 AND i.instrument_id=?2 ORDER BY i.intent_id",
            )?;
            Ok(stmt
                .query_map(params![account, instrument], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<std::result::Result<_, _>>()?)
        })?;
        let mut held = 0_i64;
        let mut timed: Vec<(i64, i64)> = Vec::with_capacity(rows.len());
        let mut working = Vec::new();
        let mut filled_orders = Vec::new();
        let mut market = None;
        for (id, submitted) in &rows {
            let (request, record) = self.writer.read(|conn| chain::load(conn, id))?;
            let state = record.state();
            if !state.is_terminal() && !matches!(state, OrderState::Intent | OrderState::Preflight)
            {
                working.push(id.clone());
            }
            let filled = record.cumulative_filled().raw();
            if filled > 0 {
                filled_orders.push(id.clone());
            }
            let signed = if request.order.side() == stock_position::Side::Buy {
                filled
            } else {
                -filled
            };
            held = held
                .checked_add(signed)
                .ok_or(HostError::Contract("position overflow"))?;
            timed.push((submitted.unwrap_or(i64::MAX), signed));
            market.get_or_insert(request.account().market());
        }
        let qty = match (self.share_actions.as_mut(), market) {
            (Some(book), Some(market)) => {
                match book.actions(account, market, instrument, now.unix_ns) {
                    Ok(actions) if actions.is_empty() => Some(held),
                    Ok(actions) => {
                        let shares: Vec<_> = actions.iter().map(|action| action.share).collect();
                        stock_execution::corporate::expected_holding(&timed, &shares).ok()
                    }
                    Err(_) => None,
                }
            }
            _ => Some(held),
        };
        let cancel_open = self.writer.read(|conn| {
            Ok(cancel_attempts(conn, intent)?
                .into_iter()
                .any(|attempt| attempt.open))
        })?;
        Ok(BookHolding {
            qty,
            working,
            cancel_open,
            filled: filled_orders,
        })
    }

    /// Execd: `account`'s sealed BUYs that wait for an average — terminal, with shares a broker
    /// row counted that no fill id named (`unattributed_filled`), whose **latest**
    /// `ReconcileResolved` stated a cumulative and no average
    /// ([`Self::restate_sealed_average`]). Derived from the durable rows alone, so the question
    /// ends with its answer: once a restatement with an average is written it is the latest, and
    /// the order is not listed again — by any process, after any restart.
    pub fn sealed_without_average(&self, account: &str) -> Result<Vec<BookedOrder>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.intent_id, o.submitted_at_ns FROM execution_intents i \
                 JOIN orders o ON o.order_id=i.intent_id \
                 WHERE i.account_id=?1 AND o.side='BUY' \
                   AND o.state IN ('FILLED','CANCELLED') \
                   AND CAST(json_extract(i.record_json,'$.unattributed_filled.raw') AS INTEGER) > 0 \
                   AND IFNULL((SELECT json_type(e.event_json, \
                                 '$.event.ReconcileResolved.avg_fill_price') \
                               FROM execution_events e WHERE e.intent_id=i.intent_id \
                                 AND json_type(e.event_json,'$.event.ReconcileResolved') \
                                     IS 'object' \
                               ORDER BY e.causal_seq DESC LIMIT 1), 'null') = 'null' \
                 ORDER BY i.intent_id",
            )?;
            let rows = stmt
                .query_map(params![account], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for (id, submitted_at_ns) in rows {
                let latest: Option<String> = conn
                    .query_row(
                        "SELECT event_json FROM execution_events WHERE intent_id=?1 \
                         AND json_type(event_json,'$.event.ReconcileResolved') IS 'object' \
                         ORDER BY causal_seq DESC LIMIT 1",
                        [&id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(latest) = latest else {
                    continue;
                };
                let update: ExecutionUpdate = chain::decode(&latest)?;
                let OrderEvent::ReconcileResolved {
                    avg_fill_price: None,
                    cumulative_filled,
                    ..
                } = update.event
                else {
                    continue;
                };
                if cumulative_filled.raw() <= 0 {
                    continue;
                }
                let (handoff, record) = chain::load(conn, &id)?;
                if !handoff.mode.submits_to_broker() {
                    continue;
                }
                let allocator = chain::allocator(conn, &handoff, &record)?;
                out.push(BookedOrder {
                    handoff,
                    record,
                    allocator,
                    submitted_at_ns,
                });
            }
            Ok(out)
        })?)
    }

    /// Execd: one order as [`Self::execution_book`] states it, when execd holds it.
    pub fn execution_order(&self, intent: &str) -> Result<Option<BookedOrder>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let submitted: Option<Option<i64>> = conn
                .query_row(
                    "SELECT submitted_at_ns FROM orders WHERE order_id=?1",
                    [intent],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(submitted_at_ns) = submitted else {
                return Ok(None);
            };
            let (handoff, record) = chain::load(conn, intent)?;
            let allocator = chain::allocator(conn, &handoff, &record)?;
            Ok(Some(BookedOrder {
                handoff,
                record,
                allocator,
                submitted_at_ns,
            }))
        })?)
    }

    /// Execd: the newest execution event's sequence number (`causal_seq`),
    /// `0` before any. Every change of a record or its lot attribution is an
    /// event, so an answer computed from the records ([`Self::lot_revisions`])
    /// holds while this number does not move.
    pub fn execution_event_seq(&self) -> Result<i64> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            Ok(conn.query_row(
                "SELECT coalesce(max(causal_seq), 0) FROM execution_events",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })?)
    }

    /// Execd: how many fills execd's own attribution applied to each lot of
    /// `account` — the lot revisions a paper venue's account answer states
    /// (`stock_execution::CapitalAccountSnapshot::with_lot_revisions`). The
    /// broker knows no lots, so on a paper account this is execd's own book,
    /// not the broker's. A fill counts when it moved the lot: every fill id the
    /// allocator divided — a named fill or an unnamed step a broker row
    /// counted — the runtime's `state_revision` rule (`book_lot_fills`); a
    /// fill only named later (`AttributeFill`) moved nothing.
    pub fn lot_revisions(&self, account: &str) -> Result<BTreeMap<LotId, u64>> {
        self.owner(ServiceKind::Execd)?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT intent_id FROM execution_intents \
                 WHERE account_id=?1 AND allocator_json IS NOT NULL ORDER BY intent_id",
            )?;
            let ids = stmt
                .query_map([account], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut lots: BTreeMap<LotId, u64> = BTreeMap::new();
            for id in ids {
                let (handoff, record) = chain::load(conn, &id)?;
                let Some(allocator) = chain::allocator(conn, &handoff, &record)? else {
                    continue;
                };
                for fill_id in allocator.applied_fill_ids() {
                    for row in allocator.applied(fill_id).unwrap_or_default() {
                        if let Some(lot) = row.lot_id() {
                            *lots.entry(lot.clone()).or_default() += 1;
                        }
                    }
                }
            }
            Ok(lots)
        })?)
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

    /// Execd only (T2.4): whether a live order of execd's own filled on
    /// `(account, instrument)` — none after a reset of `state\live-execd`.
    /// Read-only.
    pub fn live_pair_filled(&self, account: &str, instrument: &str) -> Result<bool> {
        self.durable.live_pair_filled(account, instrument)
    }

    /// Execd only: whether execd's broker truth for `(account, instrument)`
    /// is `MATCHED` and valid at `now` (`chain::fresh`) — the driver asks the
    /// pair's answer first when it is not; preflight no longer reads it
    /// (FIX-1025 D2). Read-only.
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

    /// Execd: the truth renewals dropped since the last call, unsendable even
    /// split (`DurableExecution::send_renewals`), `(account, instrument, why)`.
    pub fn take_renewal_drops(&mut self) -> Vec<(String, String, String)> {
        self.durable.take_renewal_drops()
    }

    /// Execd: the next `frames` renewal frames are refused as if unsendable —
    /// a test seam for the split and drop of a renewal frame that cannot go
    /// (2026-10-13), never set by the service itself.
    #[doc(hidden)]
    pub fn inject_renewal_faults(&mut self, frames: u32) {
        self.durable.inject_renewal_faults(frames);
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

// Execd's broker seam on `HostService` (`PAPER`), under the same guard and
// fencing rule as every other execution call.
impl crate::service::HostService {
    /// Execd only: drives one `PAPER` intent to the broker's simulated venue
    /// (`DurableExecution::drive_broker`). `adapter` supplies the preflight
    /// observations; `broker` is the one send; `authority` is the paper-venue
    /// authority the deployment's environment loader made — never read from
    /// the environment here.
    #[allow(clippy::too_many_arguments)]
    pub fn drive_broker_execution(
        &mut self,
        intent_id: &str,
        adapter: &mut impl ExecutionAdapter,
        broker: &mut dyn BrokerAdapter,
        authority: Option<&PaperVenueAuthority>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self
            .durable
            .drive_broker(intent_id, adapter, broker, authority, now, fault);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: drives one live intent to its live venue
    /// (`DurableExecution::drive_live`) under the account's live `approval`
    /// (`execution::live_approval`) — never read from the environment here.
    #[allow(clippy::too_many_arguments)]
    pub fn drive_live_execution(
        &mut self,
        intent_id: &str,
        adapter: &mut impl ExecutionAdapter,
        broker: &mut dyn BrokerAdapter,
        approval: &ApprovalEvidence,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self
            .durable
            .drive_live(intent_id, adapter, broker, approval, now, fault);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: names a `PAPER` order in `UNKNOWN_RECOVERY` from a unique
    /// match of the broker's evidence (`DurableExecution::resolve_broker_unknown`).
    pub fn resolve_broker_unknown(
        &mut self,
        intent_id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self
            .durable
            .resolve_broker_unknown(intent_id, resolution, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: restates a working `PAPER` order from the broker's row of
    /// it (`DurableExecution::resolve_broker_row`).
    pub fn resolve_broker_row(
        &mut self,
        intent_id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.resolve_broker_row(intent_id, resolution, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: restates a sealed `PAPER` BUY's answer with the broker's average
    /// (`DurableExecution::restate_sealed_average`).
    pub fn restate_sealed_average(
        &mut self,
        intent_id: &str,
        resolution: &BrokerResolution,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self
            .durable
            .restate_sealed_average(intent_id, resolution, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: the sealed BUYs of `account` that wait for an average
    /// (`DurableExecution::sealed_without_average`). Read-only.
    pub fn sealed_without_average(&self, account: &str) -> Result<Vec<BookedOrder>> {
        self.durable.sealed_without_average(account)
    }

    /// Execd only: holds a working `PAPER` order in `UNKNOWN_RECOVERY`
    /// (`DurableExecution::hold_broker_unknown`).
    pub fn hold_broker_unknown(&mut self, intent_id: &str, reason: &str, now: Time) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.hold_broker_unknown(intent_id, reason, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: sends one broker cash observation to the runtime
    /// (`DurableExecution::publish_broker_cash`); `Ok(false)` when the outbox
    /// had no room for a restatement.
    pub fn publish_broker_cash(
        &mut self,
        observation: crate::execution::BrokerCashObservation,
        now: Time,
    ) -> Result<bool> {
        self.guard(now)?;
        let result = self.durable.publish_broker_cash(observation.clone(), now);
        let sent = self.storage_result(result)?;
        self.refresh_counts_or_fence()?;
        // Execd keeps what it last told the runner per account: the drain's
        // record names the age of each account's broker reads (FIX-1025 A2).
        if sent {
            self.note_broker_cash(observation);
        }
        Ok(sent)
    }

    /// Execd only: the send attempt of `intent_id`, when one is on file. Read-only.
    pub fn broker_attempt(&self, intent_id: &str) -> Result<Option<BrokerAttempt>> {
        self.durable.broker_attempt(intent_id)
    }

    /// Execd only: the instant `intent_id`'s order left for the venue by execd's execution
    /// journal (its first `Submitted` or `Unknown` event), `None` while none says it left — the
    /// date a live `BUY` counts against its account's daily new-risk cap on both sides. Read-only.
    pub fn sent_at(&self, intent_id: &str) -> Result<Option<i64>> {
        self.durable.sent_at(intent_id)
    }

    /// Execd only: the attempts of `account` still `PENDING` or `UNKNOWN`. Read-only.
    pub fn open_broker_attempts(&self, account: &str) -> Result<Vec<BrokerAttempt>> {
        self.durable.open_broker_attempts(account)
    }

    /// Execd only: the intent whose broker order is `broker_order_id` on
    /// `account`, when execd holds one. Read-only.
    pub fn intent_of_broker_order(
        &self,
        account: &str,
        broker_order_id: &str,
    ) -> Result<Option<String>> {
        self.durable
            .intent_of_broker_order(account, broker_order_id)
    }

    /// Execd only: `account`'s working orders and those updated at or after
    /// `since_ns`, as a venue seats them. Read-only.
    pub fn account_book(&self, account: &str, since_ns: i64) -> Result<Vec<BookedOrder>> {
        self.durable.account_book(account, since_ns)
    }

    /// Execd only: one order as `execution_book` states it. Read-only.
    pub fn execution_order(&self, intent_id: &str) -> Result<Option<BookedOrder>> {
        self.durable.execution_order(intent_id)
    }

    /// Execd only: what execd's book says `account` holds of `instrument`
    /// (`DurableExecution::book_holding`, SB-48 3(b)). Read-only.
    pub fn book_holding(
        &mut self,
        account: &str,
        instrument: &str,
        intent_id: &str,
        now: Time,
    ) -> Result<BookHolding> {
        self.durable
            .book_holding(account, instrument, intent_id, now)
    }

    /// Execd only: fills execd applied to each lot of `account`. Read-only.
    pub fn lot_revisions(&self, account: &str) -> Result<BTreeMap<LotId, u64>> {
        self.durable.lot_revisions(account)
    }

    /// Execd only: the newest execution event's sequence number — what a
    /// cached [`Self::lot_revisions`] answer is keyed on. Read-only.
    pub fn execution_event_seq(&self) -> Result<i64> {
        self.durable.execution_event_seq()
    }
}

#[cfg(test)]
mod renewal_tests {
    use super::*;

    fn entry(account: &str, instrument: &str, index: u32) -> chain::RenewedTruth {
        let at = 1_791_846_977_616_226_700_i64;
        chain::RenewedTruth {
            account_id: account.to_owned(),
            instrument_id: stock_domain::instrument::InstrumentId::new(instrument).unwrap(),
            observation_id: format!("shadow-reconcile:{account}:{instrument}:{at}:{index}"),
            observed_at_ns: at,
            valid_until_ns: at + 15_000_000_000,
            answer: "a".repeat(64),
        }
    }

    /// 2026-10-13: 256 pending renewals, ~72 KB in one frame, failed to stage
    /// every tick. Each batch now fits the execution frame, and the batches
    /// together carry every pending renewal once, in key order.
    #[test]
    fn a_renewal_frame_never_exceeds_the_execution_frame() {
        let mut pending = BTreeMap::new();
        for (account, n) in [("KR-SHADOW-1", 700_u32), ("KIS-PAPER-KR-1", 700)] {
            for i in 0..n {
                let instrument = format!("{:06}", 100_000 + i);
                pending.insert(
                    (account.to_owned(), instrument.clone()),
                    entry(account, &instrument, i),
                );
            }
        }
        let all: Vec<(String, String)> = pending.keys().cloned().collect();
        let full = Wire::ExecutionTruthRenewal {
            renewal: Box::new(chain::TruthRenewal {
                entries: pending
                    .values()
                    .take(chain::MAX_RENEWED_TRUTHS)
                    .cloned()
                    .collect(),
            }),
        };
        let cap = usize::try_from(Channel::Execution.max_frame_bytes()).unwrap();
        assert!(
            serde_json::to_vec(&full).unwrap().len() > cap,
            "the case of 2026-10-13: a frame of 256 entries is over the cap"
        );
        let mut sent = Vec::new();
        while !pending.is_empty() {
            let keys = renewal_batch(&pending).unwrap();
            assert!(!keys.is_empty() && keys.len() <= chain::MAX_RENEWED_TRUTHS);
            let wire = Wire::ExecutionTruthRenewal {
                renewal: Box::new(chain::TruthRenewal {
                    entries: keys.iter().map(|key| pending[key].clone()).collect(),
                }),
            };
            let body = serde_json::to_vec(&wire).unwrap();
            assert!(body.len() <= cap, "{} > {cap}", body.len());
            Frame::new(Channel::Execution, 1, &body).unwrap();
            // Packed: one more entry would not have fit, or none was left.
            if let Some(next) = pending.keys().nth(keys.len()) {
                let mut more = keys.clone();
                more.push(next.clone());
                let over = Wire::ExecutionTruthRenewal {
                    renewal: Box::new(chain::TruthRenewal {
                        entries: more.iter().map(|key| pending[key].clone()).collect(),
                    }),
                };
                assert!(
                    keys.len() == chain::MAX_RENEWED_TRUTHS
                        || serde_json::to_vec(&over).unwrap().len() > cap
                );
            }
            for key in &keys {
                pending.remove(key);
            }
            sent.extend(keys);
        }
        assert_eq!(sent, all);
    }
}
