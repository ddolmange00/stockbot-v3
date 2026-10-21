//! One runner tick in one `runtime.sqlite` transaction, and the seal that
//! closes a run's decision tape (Shadow runner wave 2: `WAVE2_CONTRACT` §0 step
//! 7, §1, §2, §3; the tables are `stock-domain/migrations/lifecycle.sql`).
//!
//! **A tick is judged before it is written.** Every refusal — a plan that forms
//! no order, a reserve precondition that fails against the batch, a cancel of
//! an order that is not working, a row whose compare-and-swap version the
//! stored row contradicts, a link that runs backwards — is found by a read-only
//! pass and returned as [`HostError::Contract`] with nothing written and the
//! writer untouched. Only a failure *inside* the transaction reaches the
//! durable layer, and that is a defect the host fences on like every other
//! durable write.
//!
//! **A retried tick is recognised, not re-applied.** After a crash that
//! committed, a runner may hand in rows it already wrote: an intent already
//! registered, a no-trade record, a run, a tape link, an allocation. Each is
//! compared with the stored row byte for byte and skipped when identical; one
//! that reuses an identity for different content is refused. The tick as a
//! whole is recognised too: the last tick that wrote something leaves its
//! number, digest and receipt in `idempotency_keys`, so the same tick handed
//! in again after its commit writes nothing at all — not a second journal
//! entry, not a second cancel — and returns its receipt. Nothing here uses
//! `INSERT OR IGNORE` (a `BEFORE INSERT` trigger aborts even that) or
//! `INSERT OR REPLACE` (it resolves a conflict by deleting the row, which the
//! table's delete trigger refuses).

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::package::PositionPin;
use stock_domain::sqlite::ipc;
use stock_ipc::Frame;
use stock_position::Side;
use stock_runtime::error::TapeError;
use stock_runtime::event::EventId;
use stock_runtime::tape::{
    CapitalOpening, DecisionTape, StepItem, StepKind, TapeLink, TerminalAccounting,
};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, FIRST_EPOCH};

use super::chain::{cancel_attempts, refused_cancels, validate_cancel};
use super::judge_view;
use super::{DurableExecution, Link, MAX_UNACKED, record, stage};
use crate::composition::scan::FamilyFact;
use crate::execution::{
    self as chain, Admission, AllocationCommit, CancelRequest, CandidateCommit, Consumed,
    CrashPoint, HumanResolution, HumanResolutionKind, IntentHandoff, JudgeEntityKind,
    JudgeViewSubject, PositionCommit, RunLink, RunOpening, TickCommit, TickReceipt,
};
use crate::service::{HostError, Result, Time, Wire};

/// Most rows of any one kind a single tick may carry: a bound on the batch
/// (`IMP-CODE-RULES` §8), not a tuned figure. A tick past it is a producer
/// that lost its own bound.
pub(crate) const MAX_TICK_ROWS: usize = 65_536;

/// `idempotency_keys` row of the last recorded tick: its `request_hash` is the
/// tick's digest and its `outcome` the receipt, rewritten by every tick that
/// writes something. One row, not one per tick — a tick is only ever retried
/// right after its own commit, and anything older is refused by its number.
const TICK_SCOPE: &str = "stock-host.runner.v1";
const TICK_MARK: &str = "stock-host.runner.v1:last-tick";

/// A read-only verdict: `Ok(Err(reason))` refuses the tick, `Err` is a storage
/// failure.
type Verdict<T> = std::result::Result<std::result::Result<T, &'static str>, DomainError>;

macro_rules! refuse {
    ($reason:expr) => {
        return Ok(Err($reason))
    };
}

macro_rules! judged {
    ($verdict:expr) => {
        match $verdict? {
            Ok(value) => value,
            Err(reason) => return Ok(Err(reason)),
        }
    };
}

/// `engine_sequence.issued`; `None` = no row = nothing issued yet.
pub(super) fn stored_issued(conn: &Connection) -> std::result::Result<Option<u64>, DomainError> {
    conn.query_row("SELECT issued FROM engine_sequence WHERE id=1", [], |r| {
        r.get::<_, i64>(0)
    })
    .optional()?
    .map(|issued| u64::try_from(issued).map_err(|_| chain::invalid("engine sequence is negative")))
    .transpose()
}

fn sql_u64(value: u64, what: &str) -> std::result::Result<i64, DomainError> {
    i64::try_from(value).map_err(|_| chain::invalid(format!("{what} exceeds i64")))
}

fn text(value: &impl serde::Serialize) -> std::result::Result<String, DomainError> {
    serde_json::to_string(value).map_err(chain::invalid)
}

/// The tick's content address: its canonical JSON with the mode it is
/// committed under — and, when any account's plans go out in another mode,
/// those accounts' modes. Without one it is the digest every tick before them
/// was recorded under.
fn tick_digest(
    tick: &TickCommit,
    mode: ExecutionMode,
    account_modes: &BTreeMap<String, ExecutionMode>,
) -> Result<String> {
    let bytes = if account_modes.is_empty() {
        serde_json::to_vec(&(tick, mode))?
    } else {
        serde_json::to_vec(&(tick, mode, account_modes))?
    };
    Ok(hex::encode(Sha256::digest(bytes)))
}

/// The mode `plan` is handed off in: its account's in `account_modes`, else
/// the tick's. Only a `PAPER` account (`plan/LIVE.md` LIVE-13 U4) or a declared
/// live account in `LIMITED_LIVE` (`STAGE-BOUNDARIES.md` §9-1: mode = account)
/// beside a `SHADOW` tick may differ; any other naming is refused. A live
/// account's plan is sent only under its account's ON evidence (execd
/// preflight check 5).
fn plan_mode(
    plan: &crate::execution::ExecutionPlan,
    mode: ExecutionMode,
    account_modes: &BTreeMap<String, ExecutionMode>,
) -> Result<ExecutionMode> {
    let Some(account) = plan
        .intents
        .first()
        .map(|intent| intent.account().account_id())
    else {
        return Ok(mode);
    };
    // The mode is the account's, so a plan is one account's: a plan whose
    // intents name two accounts would go out in its first account's mode.
    // Refused here, on its own, before any write — whatever netting later
    // says of the batch.
    if plan
        .intents
        .iter()
        .any(|intent| intent.account().account_id() != account)
    {
        return Err(HostError::Contract(
            "an execution plan's intents name more than one account",
        ));
    }
    match account_modes.get(account) {
        None => Ok(mode),
        Some(ExecutionMode::Paper) if mode == ExecutionMode::Shadow => Ok(ExecutionMode::Paper),
        Some(ExecutionMode::LimitedLive) if mode == ExecutionMode::Shadow => {
            Ok(ExecutionMode::LimitedLive)
        }
        Some(_) => Err(HostError::Contract(
            "only a paper or live account's plans may go out beside a Shadow tick in another mode",
        )),
    }
}

/// The last recorded tick: `(digest, receipt)`.
pub(super) fn last_tick(
    conn: &Connection,
) -> std::result::Result<Option<(String, TickReceipt)>, DomainError> {
    conn.query_row(
        "SELECT request_hash, outcome FROM idempotency_keys WHERE idempotency_key=?1 AND scope=?2",
        params![TICK_MARK, TICK_SCOPE],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
    )
    .optional()?
    .map(|(digest, receipt)| {
        let receipt = receipt.ok_or_else(|| chain::invalid("recorded tick has no receipt"))?;
        Ok((digest, chain::decode::<TickReceipt>(&receipt)?))
    })
    .transpose()
}

/// Records `receipt` as the last tick, inside the tick's own transaction.
fn mark_tick(
    tx: &Transaction<'_>,
    digest: &str,
    receipt: &TickReceipt,
    now: i64,
) -> std::result::Result<(), DomainError> {
    tx.execute(
        "INSERT INTO idempotency_keys \
         (idempotency_key, scope, request_hash, outcome, created_at_ns, settled_at_ns) \
         VALUES (?1,?2,?3,?4,?5,?5) ON CONFLICT(idempotency_key) DO UPDATE SET \
         request_hash=excluded.request_hash, outcome=excluded.outcome, \
         settled_at_ns=excluded.settled_at_ns",
        params![TICK_MARK, TICK_SCOPE, digest, text(receipt)?, now],
    )?;
    Ok(())
}

/// Rank of a `candidate_record.state`, the order the lifecycle only moves in.
fn state_rank(state: &str) -> u8 {
    match state {
        "DISCOVERED" => 0,
        "OBSERVING" => 1,
        "SCENARIO_READY" => 2,
        _ => 3,
    }
}

/// What the transaction writes, decided by the read-only pass.
#[derive(Default)]
struct Writes<'a> {
    receipt: TickReceipt,
    /// The new high-water mark, and whether the row already exists.
    issued: Option<(i64, bool)>,
    candidates: Vec<(&'a CandidateCommit, String, Option<u64>)>,
    families: Vec<(&'a FamilyFact, String)>,
    no_trades: Vec<(&'a stock_runtime::no_trade::NoTradeRecord, String)>,
    allocations: Vec<(&'a AllocationCommit, String)>,
    runs: Vec<&'a RunOpening>,
    /// New links, run by run in `OrderingKey` order, so a parent or an
    /// `after` is inserted before the link that names it.
    links: Vec<(&'a RunLink, String, String)>,
    /// The tape of every run this tick adds links to, as it stands after the
    /// tick; it replaces the committed-tape cache once the tick commits.
    tapes: BTreeMap<String, DecisionTape>,
    positions: Vec<(&'a PositionCommit, String, String, Option<u64>)>,
    admit: Vec<&'a IntentHandoff>,
    /// Cancels to send, each with the attempt number it goes out as.
    cancels: Vec<(&'a CancelRequest, u32)>,
    holds: Vec<(&'a crate::execution::HoldRecord, String)>,
    /// A person's order handoffs resolved, each with its account.
    human: Vec<(&'a HumanResolution, String)>,
    /// A person's order handoffs held back, each with its account.
    human_waits: Vec<(&'a crate::execution::HumanWait, String)>,
    /// Entities whose `judge_view` rows the tick replaces, each with its rows encoded.
    judge_view: Vec<(&'a JudgeViewSubject, Vec<judge_view::Encoded<'a>>)>,
}

impl Writes<'_> {
    fn is_empty(&self) -> bool {
        self.issued.is_none()
            && self.candidates.is_empty()
            && self.families.is_empty()
            && self.no_trades.is_empty()
            && self.allocations.is_empty()
            && self.runs.is_empty()
            && self.links.is_empty()
            && self.positions.is_empty()
            && self.admit.is_empty()
            && self.cancels.is_empty()
            && self.holds.is_empty()
            && self.human.is_empty()
            && self.human_waits.is_empty()
            && self.judge_view.is_empty()
    }
}

impl DurableExecution {
    /// The receipt of `tick` when it is the last recorded tick handed in again
    /// byte for byte (`replayed` set); `None` for a tick not recorded yet.
    /// Refuses tick number 0, a number already recorded for other content and
    /// a number below the last recorded one — before any other judgement, so a
    /// committed tick's retry is answered whatever changed since.
    pub fn replayed_tick(
        &self,
        tick: &TickCommit,
        mode: ExecutionMode,
        account_modes: &BTreeMap<String, ExecutionMode>,
    ) -> Result<Option<TickReceipt>> {
        self.runtime_seam()?;
        if tick.tick_seq == 0 {
            return Err(HostError::Contract("ticks are numbered from 1"));
        }
        let Some((digest, receipt)) = self.writer.read(last_tick)? else {
            return Ok(None);
        };
        if tick.tick_seq > receipt.tick_seq {
            return Ok(None);
        }
        if tick.tick_seq < receipt.tick_seq {
            return Err(HostError::Contract(
                "the tick number is below the last recorded tick",
            ));
        }
        if digest != tick_digest(tick, mode, account_modes)? {
            return Err(HostError::Contract(
                "the tick number already names another tick",
            ));
        }
        Ok(Some(TickReceipt {
            replayed: true,
            ..receipt
        }))
    }

    /// Commits one runner tick ([`TickCommit`]) in one transaction.
    ///
    /// The read-only pass is cumulative — the second BUY of an account is
    /// judged against the cash the first reserves, a second SELL of an
    /// instrument against the order the first opens, a link against the tape
    /// the links before it make — so a tick that passes it commits whole.
    /// `CrashPoint::BeforeCommit` (or a reserve crash point) rolls the whole
    /// tick back; `CrashPoint::AfterCommit` keeps it and returns `Err`.
    ///
    /// Each plan is handed off in `mode`, or in its account's mode when
    /// `account_modes` names the account (`plan_mode`: a paper account's
    /// `PAPER` beside a Shadow tick).
    pub fn commit_tick(
        &mut self,
        tick: &TickCommit,
        mode: ExecutionMode,
        account_modes: &BTreeMap<String, ExecutionMode>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<TickReceipt> {
        if let Some(receipt) = self.replayed_tick(tick, mode, account_modes)? {
            return Ok(receipt);
        }
        if let Some(checkpoint) = &tick.truth_checkpoint {
            if tick.journal.is_empty() {
                return Err(HostError::Contract(
                    "truth checkpoint requires its tick journal anchor",
                ));
            }
            self.writer.read(|conn| {
                // Contract refusals are returned outside the writer's transaction.
                Ok(super::truth_checkpoint::judge(
                    conn,
                    checkpoint,
                    tick.tick_seq,
                    now.unix_ns,
                ))
            })??;
        }
        let digest = tick_digest(tick, mode, account_modes)?;
        let mut handoffs = Vec::with_capacity(tick.plans.len());
        for plan in &tick.plans {
            // The plan's mode first: a plan of two accounts is refused as
            // such, before netting judges its order.
            let plan_mode = plan_mode(plan, mode, account_modes)?;
            // A live mode is an account's (`account_modes`) and only a declared
            // live account's (`declare_live_accounts`), never a whole tick's: a
            // tick committed live is refused as it always was.
            let declared = plan
                .intents
                .first()
                .is_some_and(|intent| self.is_live_account(intent.account().account_id()));
            if plan_mode.is_real_money() && (mode.is_real_money() || !declared) {
                return Err(HostError::Contract(
                    "execution mode may not submit to a broker",
                ));
            }
            let handoff = IntentHandoff {
                order: plan.order().map_err(|_| {
                    HostError::Contract("execution plan does not form a valid order")
                })?,
                plan: plan.clone(),
                mode: plan_mode,
                adopted: None,
            };
            handoff
                .validate()
                .map_err(|_| HostError::Contract("execution mode may not submit to a broker"))?;
            handoffs.push(handoff);
        }
        let mut writes = self
            .writer
            .read(|conn| judge(conn, tick, &handoffs, now.unix_ns, &self.tapes))?
            .map_err(HostError::Contract)?;
        let frames = writes.admit.len() + writes.cancels.len();
        // Each frame's link (§9-5): a declared live account's intents and
        // cancels go to the live execd, everything else as before; each
        // link's outbox is held to its own bound.
        let mut links: Vec<Link> = Vec::with_capacity(frames);
        for handoff in &writes.admit {
            links.push(self.link_of(&Wire::Intent {
                handoff: Box::new((*handoff).clone()),
            })?);
        }
        for (cancel, attempt) in &writes.cancels {
            links.push(self.link_of(&Wire::Cancel {
                intent_id: cancel.intent_id.clone(),
                reason: cancel.reason.clone(),
                attempt: *attempt,
            })?);
        }
        // The live link's is a backstop (8th audit I1-A): the runner holds every live frame
        // management, a person's order and the planner would send past its room (gate g4l,
        // `ManageRuntime::set_live_room`, the runner's `Rooms`), so a live refusal here is a
        // defect of that budget — never a full live link's ordinary state.
        for link in [Link::Primary, Link::Live] {
            let count = links.iter().filter(|held| **held == link).count();
            if link == Link::Live && count == 0 {
                continue;
            }
            if self
                .unacked_on(link)?
                .checked_add(
                    u64::try_from(count).map_err(|_| HostError::Contract("tick too large"))?,
                )
                .is_none_or(|total| total > MAX_UNACKED)
            {
                return Err(HostError::Contract("execution outbox backpressure"));
            }
        }
        let receipt = TickReceipt {
            tick_seq: tick.tick_seq,
            ..writes.receipt.clone()
        };
        // Nothing to write: nothing to recognise on a retry either.
        if writes.is_empty() && tick.journal.is_empty() {
            return Ok(receipt);
        }
        let mut staged = self.session.clone();
        let mut staged_live = self.live.clone();
        let mut outbox: Vec<(Link, String, Vec<u8>, Frame)> = Vec::with_capacity(frames);
        let mut on = links.into_iter();
        for handoff in &writes.admit {
            let wire = Wire::Intent {
                handoff: Box::new((*handoff).clone()),
            };
            let body = serde_json::to_vec(&wire)?;
            let link = on.next().unwrap_or(Link::Primary);
            let frame = match link {
                Link::Primary => stage(&mut staged, &body)?,
                Link::Live => stage(
                    staged_live
                        .as_mut()
                        .ok_or(HostError::Contract("no live execution link"))?,
                    &body,
                )?,
            };
            outbox.push((link, Self::wire_identity(&wire)?, body, frame));
        }
        for (cancel, attempt) in &writes.cancels {
            let wire = Wire::Cancel {
                intent_id: cancel.intent_id.clone(),
                reason: cancel.reason.clone(),
                attempt: *attempt,
            };
            let body = serde_json::to_vec(&wire)?;
            let link = on.next().unwrap_or(Link::Primary);
            let frame = match link {
                Link::Primary => stage(&mut staged, &body)?,
                Link::Live => stage(
                    staged_live
                        .as_mut()
                        .ok_or(HostError::Contract("no live execution link"))?,
                    &body,
                )?,
            };
            outbox.push((link, Self::wire_identity(&wire)?, body, frame));
        }
        let primary_id = staged.session_id().to_owned();
        let live_id = staged_live
            .as_ref()
            .map(|session| session.session_id().to_owned());
        let tapes = std::mem::take(&mut writes.tapes);
        let receipt = self.writer.write_transaction(|tx| {
            let receipt = TickReceipt {
                journal_seqs: write_lifecycle(tx, tick, &writes, now.unix_ns)?,
                ..receipt.clone()
            };
            let mut offsets: BTreeMap<&str, u64> = BTreeMap::new();
            for handoff in &writes.admit {
                let offset = offsets.entry(handoff.order.account_id()).or_insert(0);
                chain::reserve(tx, handoff, now.unix_ns, fault, *offset)?;
                *offset += 1;
            }
            for (link, id, body, frame) in &outbox {
                record(tx, id, body, now.unix_ns)?;
                let session_id = match link {
                    Link::Primary => primary_id.as_str(),
                    Link::Live => live_id
                        .as_deref()
                        .ok_or_else(|| DomainError::InvalidField {
                            field: "durable execution".into(),
                            reason: "no live execution link".into(),
                        })?,
                };
                ipc::enqueue(
                    tx,
                    link.channel(),
                    session_id,
                    frame.header().seq,
                    &stock_ipc::encode(frame),
                    now.unix_ns,
                )?;
            }
            // A person's order handoffs resolved with the orders the tick issues (§9-3).
            for (resolution, account) in &writes.human {
                tx.execute(
                    "INSERT INTO human_handoff_resolutions \
                     (command_id,account_id,position_id,resolution,cause,resolved_at_ns,code) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        resolution.command_id,
                        account,
                        resolution.position_id,
                        resolution.resolution.code(),
                        resolution.cause,
                        now.unix_ns,
                        resolution.code,
                    ],
                )?;
                // A resolved handoff waits on nothing any more.
                tx.execute(
                    "DELETE FROM human_handoff_waits WHERE command_id=?1",
                    [&resolution.command_id],
                )?;
            }
            // What a person's held-back handoffs wait on: stated, or restated, since its first.
            for (wait, account) in &writes.human_waits {
                tx.execute(
                    "INSERT INTO human_handoff_waits \
                     (command_id,account_id,code,cause,since_ns,updated_at_ns) \
                     VALUES (?1,?2,?3,?4,?5,?5) \
                     ON CONFLICT(command_id) DO UPDATE SET code=excluded.code, \
                     cause=excluded.cause, updated_at_ns=excluded.updated_at_ns",
                    params![wait.command_id, account, wait.code, wait.cause, now.unix_ns],
                )?;
            }
            mark_tick(tx, &digest, &receipt, now.unix_ns)?;
            chain::crash(fault, CrashPoint::BeforeCommit)?;
            Ok(receipt)
        })?;
        self.session = staged;
        if staged_live.is_some() {
            self.live = staged_live;
        }
        self.tapes.extend(tapes);
        // OPS-15: what this commit decided, counted only now it is durable.
        self.tally.note_committed(
            writes.admit.iter().map(|handoff| &handoff.plan),
            tick.no_trades.len(),
            writes.admit.iter().map(|handoff| handoff.order.intent_id()),
            now.monotonic_ns,
        );
        chain::crash(fault, CrashPoint::AfterCommit)?;
        Ok(receipt)
    }

    /// Closes the decision tape of `run_id` (`IMP-70` §10) and returns its
    /// `(causal_hash, accounting_hash)` — the two digests a `ReproCapsule`
    /// carries.
    ///
    /// The run's stored log is replayed into its tape in `OrderingKey` order
    /// (`DecisionTape::from_links`, the proof every link already passed when
    /// its tick was judged), and the tape is sealed against `opening` with the
    /// run account's terminal accounting read from `execution_accounts`, which
    /// proves `IMP-40` §8 conservation (`DecisionTape::seal`). The account row
    /// keeps the identity
    /// `opening = cash + reserved + deployed + open_fee_basis − realized_pnl`,
    /// so the accounting is
    ///
    /// ```text
    /// cash = cash_raw  reserved = reserved_raw  deployed = deployed_raw  unsettled = 0
    /// fees = open_fee_basis_raw  realized_pnl = −realized_pnl_raw
    /// ```
    ///
    /// and `opening` must be the account's immutable opening with its declared
    /// flows. A log that does not replay, and an opening the books do not
    /// balance against, are refused with nothing written; a sealed run is final.
    pub fn seal_run(
        &mut self,
        run_id: &str,
        opening: &CapitalOpening,
        now: Time,
    ) -> Result<(String, String)> {
        self.runtime_seam()?;
        let found: Option<(String, bool)> = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT account_id, EXISTS(SELECT 1 FROM decision_tape_seal s WHERE s.run_id=r.run_id) \
                     FROM decision_run r WHERE run_id=?1",
                    [run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })?;
        let Some((account, sealed)) = found else {
            return Err(HostError::Contract("no such decision run"));
        };
        if sealed {
            return Err(HostError::Contract("the decision run is already sealed"));
        }
        let links = self.writer.read(|conn| run_links(conn, run_id))?;
        let tape_error = |error: TapeError| {
            HostError::Composition(format!("decision tape of {run_id}: {error}"))
        };
        let mut tape = DecisionTape::from_links(links).map_err(tape_error)?;
        let books: Option<(u8, i64, i64, i64, i64, i64)> = self.writer.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT scale,cash_raw,reserved_raw,deployed_raw,open_fee_basis_raw,realized_pnl_raw \
                     FROM execution_accounts WHERE account_id=?1",
                    [&account],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?)
        })?;
        let Some((scale, cash, reserved, deployed, fee_basis, pnl)) = books else {
            return Err(HostError::Contract("the run's account has no capital row"));
        };
        let terminal = TerminalAccounting::new(
            i128::from(cash),
            i128::from(reserved),
            i128::from(deployed),
            0,
            i128::from(fee_basis),
            -i128::from(pnl),
            scale,
        )
        .map_err(tape_error)?;
        tape.seal(terminal, opening).map_err(tape_error)?;
        let causal_hash = tape.causal_hash();
        let accounting_hash = terminal.accounting_hash();
        self.writer.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO decision_tape_seal \
                 (run_id, causal_hash, accounting_hash, sealed_at_ns, opening_json, terminal_json) \
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![
                    run_id,
                    causal_hash,
                    accounting_hash,
                    now.unix_ns,
                    text(opening)?,
                    text(&terminal)?
                ],
            )?;
            Ok(())
        })?;
        // A sealed run takes no link: its tape leaves the cache of open runs.
        self.tapes.remove(run_id);
        Ok((causal_hash, accounting_hash))
    }
}

/// Every link of one run, as stored, in `OrderingKey` order — the order the
/// links were issued in, and the order `DecisionTape::from_links` replays.
fn run_links(conn: &Connection, run_id: &str) -> std::result::Result<Vec<TapeLink>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT link_id, parent_link_id, after_link_id, item_json, market_fact_ids_json \
         FROM decision_tape_link WHERE run_id=?1 \
         ORDER BY engine_delivery_seq, priority_class, source_seq, stable_id",
    )?;
    stmt.query_map([run_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?
    .map(|row| {
        let (link_id, parent, after, item, facts) = row?;
        Ok(TapeLink {
            link_id,
            parent,
            after,
            market_fact_ids: chain::decode::<Vec<EventId>>(&facts)?,
            item: chain::decode::<StepItem>(&item)?,
        })
    })
    .collect()
}

/// The read-only pass of [`DurableExecution::commit_tick`].
fn judge<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    handoffs: &'a [IntentHandoff],
    now: i64,
    tapes: &BTreeMap<String, DecisionTape>,
) -> Verdict<Writes<'a>> {
    for len in [
        tick.journal.len(),
        tick.candidates.len(),
        tick.families.len(),
        tick.no_trades.len(),
        tick.allocations.len(),
        tick.runs.len(),
        tick.links.len(),
        tick.positions.len(),
        tick.plans.len(),
        tick.cancels.len(),
        tick.human.len(),
        tick.human_waits.len(),
        tick.judge_view.len(),
    ] {
        if len > MAX_TICK_ROWS {
            refuse!("a tick exceeds its bounded batch");
        }
    }
    let mut writes = Writes::default();

    // One sequence cursor (`WAVE2_CONTRACT` §1): it never goes back, and it
    // moves exactly when the tick issued a number.
    let stored = stored_issued(conn)?;
    let floor = stored.unwrap_or(0);
    let Ok(issued) = i64::try_from(tick.issued_seq) else {
        refuse!("the engine sequence exceeds the storable range");
    };
    if tick.issued_seq < floor {
        refuse!("the engine sequence regressed");
    }
    if tick.issued_seq > floor {
        writes.issued = Some((issued, stored.is_some()));
    }
    writes.receipt.issued_seq = tick.issued_seq;

    judged!(judge_candidates(conn, tick, &mut writes));
    judged!(judge_families(conn, tick, &mut writes));
    judged!(judge_no_trades(conn, tick, &mut writes));
    judged!(judge_holds(conn, tick, &mut writes));
    judged!(judge_allocations(conn, tick, &mut writes));
    let opened = judged!(judge_runs(conn, tick, &mut writes));
    judged!(judge_links(conn, tick, floor, &opened, tapes, &mut writes));
    judged!(judge_positions(conn, tick, &mut writes));
    judged!(judge_judge_view(conn, tick, &mut writes));
    judged!(judge_orders(conn, tick, handoffs, now, &mut writes));
    judged!(judge_human(conn, tick, &mut writes));
    judged!(judge_human_waits(conn, tick, &mut writes));
    Ok(Ok(writes))
}

/// The judgment layer's display the tick states (generation 26 `judge_view`, design §14-2):
/// each entity once, its rows its own and one per machine, each of the table's contract
/// (`judge_view::encode` — a row the CHECKs would refuse is the tick's refusal, before its
/// transaction); a lot's rows name a position stored or committed by this tick, with its account
/// and instrument. An entity with no row is deleted (terminal, or no longer held).
fn judge_judge_view<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    let mut rows_total: usize = 0;
    for subject in &tick.judge_view {
        if !seen.insert((subject.entity_kind, subject.entity_id.as_str())) {
            refuse!("an entity's judge_view rows appear twice in one tick");
        }
        rows_total = rows_total.saturating_add(subject.rows.len());
        if rows_total > MAX_TICK_ROWS {
            refuse!("a tick exceeds its bounded batch");
        }
        let held: Option<(String, String)> = if subject.entity_kind == JudgeEntityKind::Lot {
            match tick
                .positions
                .iter()
                .find(|commit| commit.position_id == subject.entity_id)
            {
                Some(commit) => Some((
                    commit.account_id.clone(),
                    commit.state.instrument_id().as_str().to_owned(),
                )),
                None => conn
                    .query_row(
                        "SELECT account_id, instrument_id FROM position_state WHERE position_id=?1",
                        [&subject.entity_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?,
            }
        } else {
            None
        };
        if subject.entity_kind == JudgeEntityKind::Lot && held.is_none() && !subject.rows.is_empty()
        {
            refuse!("a lot's judge_view rows name no position");
        }
        let mut machines = BTreeSet::new();
        let mut encoded = Vec::with_capacity(subject.rows.len());
        for row in &subject.rows {
            if row.entity_kind != subject.entity_kind || row.entity_id != subject.entity_id {
                refuse!("a judge_view row is another entity's");
            }
            if !machines.insert(row.machine.as_str()) {
                refuse!("an entity's machine has two judge_view rows in one tick");
            }
            if let Some((account, instrument)) = &held
                && (row.account_id != *account || row.instrument_id != *instrument)
            {
                refuse!("a lot's judge_view row names another account or instrument");
            }
            match judge_view::encode(row) {
                Ok(row) => encoded.push(row),
                Err(reason) => refuse!(reason),
            }
        }
        writes.judge_view.push((subject, encoded));
    }
    Ok(Ok(()))
}

/// A person's order handoffs the tick holds back (lead 6e 10-15, generation 26
/// `human_handoff_waits`): each the handoff of an order command not resolved yet, nor by this
/// tick, once, with the code and the cause it waits on — or of a protective command (`Protect`,
/// `REDUCE` · `EXIT`) whose sell was refused. A protective handoff resolves outside the tick (a
/// fill or a reconcile as execd's events land, a later command's intake expiring it —
/// `execution::resolve_protect_handoffs`, which deletes its wait): one resolved before this
/// commit waits on nothing, and its wait is left out, not refused.
fn judge_human_waits<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for wait in &tick.human_waits {
        if !seen.insert(wait.command_id.as_str()) {
            refuse!("a person's handoff waits twice in one tick");
        }
        if wait.code.trim().is_empty() || wait.cause.trim().is_empty() {
            refuse!("a person's handoff waits on a code and a cause");
        }
        if tick
            .human
            .iter()
            .any(|resolution| resolution.command_id == wait.command_id)
        {
            refuse!("a person's handoff both waits and resolves in one tick");
        }
        let row: Option<(String, Option<String>, bool)> = conn
            .query_row(
                "SELECT h.account_id, json_extract(h.handoff_json, '$.kind'), \
                        EXISTS(SELECT 1 FROM human_handoff_resolutions r \
                                WHERE r.command_id = h.command_id) \
                 FROM human_execution_handoffs h WHERE h.command_id = ?1",
                [&wait.command_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((account, kind, resolved)) = row else {
            refuse!("a wait names no person's handoff");
        };
        if !matches!(
            kind.as_deref(),
            Some(
                "Entry"
                    | "Add"
                    | "Cancel"
                    | "Modify"
                    | "StopRaise"
                    | "TpLine"
                    | "LotLines"
                    | "Protect"
            )
        ) {
            refuse!("a tick holds back a person's order and protective handoffs only");
        }
        if resolved {
            if kind.as_deref() == Some("Protect") {
                continue;
            }
            refuse!("a person's handoff is resolved already");
        }
        writes.human_waits.push((wait, account));
    }
    Ok(Ok(()))
}

/// A person's order handoffs the tick resolves (`plan/impl/STAGE-BOUNDARIES.md` §9-3,
/// generation 26): each the handoff of an order command — `Entry`, `Add`, `Cancel`, `Modify`; the
/// host resolves the protective and reconcile ones — not resolved yet, once; an `ISSUED` or
/// `REFUSED` one names its code; an `ISSUED` one names an intent this tick admits or cancels,
/// or one already registered. Judged after the orders, so the intents it names are known.
fn judge_human<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for resolution in &tick.human {
        if !seen.insert(resolution.command_id.as_str()) {
            refuse!("a person's handoff is resolved twice in one tick");
        }
        if resolution.position_id.trim().is_empty() || resolution.cause.trim().is_empty() {
            refuse!("a person's handoff resolution names its lot and its cause");
        }
        let coded = matches!(
            resolution.resolution,
            HumanResolutionKind::Issued
                | HumanResolutionKind::Refused
                | HumanResolutionKind::Applied
        );
        match resolution.code.as_deref() {
            None if coded => refuse!("an ISSUED, REFUSED or APPLIED resolution names its code"),
            Some(code) if code.trim().is_empty() => refuse!("a resolution's code is blank"),
            _ => {}
        }
        let row: Option<(String, Option<String>, bool)> = conn
            .query_row(
                "SELECT h.account_id, json_extract(h.handoff_json, '$.kind'), \
                        EXISTS(SELECT 1 FROM human_handoff_resolutions r \
                                WHERE r.command_id = h.command_id) \
                 FROM human_execution_handoffs h WHERE h.command_id = ?1",
                [&resolution.command_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((account, kind, resolved)) = row else {
            refuse!("a resolution names no person's handoff");
        };
        if !matches!(
            kind.as_deref(),
            Some("Entry" | "Add" | "Cancel" | "Modify" | "StopRaise" | "TpLine" | "LotLines")
        ) {
            refuse!("a tick resolves a person's order handoffs only");
        }
        // APPLIED is what a command that sends no order resolves as — a stop raise, a
        // take-profit line, a lot's ticket lines (owner ticket design 2026-10-19), and a person's
        // correction of their take-profit's touch order that moved its line (§9-3, audit #5
        // HIGH-2).
        let applies = match kind.as_deref() {
            Some("StopRaise" | "TpLine" | "LotLines") => !matches!(
                resolution.resolution,
                HumanResolutionKind::Refused | HumanResolutionKind::Expiry
            ),
            Some("Modify") => {
                resolution.code.as_deref() == Some(crate::composition::human::HUMAN_TP_MOVED)
            }
            _ => false,
        };
        if (resolution.resolution == HumanResolutionKind::Applied) != applies {
            refuse!(
                "a stop raise and a take-profit line resolve APPLIED, REFUSED or EXPIRY, a \
                 take-profit's correction APPLIED HUMAN_TP_MOVED, and nothing else does APPLIED"
            );
        }
        if resolved {
            refuse!("a person's handoff is resolved already");
        }
        if resolution.resolution == HumanResolutionKind::Issued {
            let cause = resolution.cause.as_str();
            let in_tick = writes
                .admit
                .iter()
                .any(|handoff| handoff.order.intent_id() == cause)
                || writes
                    .receipt
                    .already_registered
                    .iter()
                    .any(|id| id == cause)
                || writes
                    .cancels
                    .iter()
                    .any(|(cancel, _)| cancel.intent_id == cause);
            let held: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM execution_intents WHERE intent_id=?1)",
                [cause],
                |r| r.get(0),
            )?;
            if !in_tick && !held {
                refuse!("an ISSUED resolution names an intent the tick neither issues nor holds");
            }
        }
        writes.human.push((resolution, account));
    }
    Ok(Ok(()))
}

fn judge_candidates<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let closing: BTreeSet<&str> = tick
        .candidates
        .iter()
        .filter(|commit| commit.record.state.code() == "CLOSED")
        .map(|commit| commit.record.id.as_str())
        .collect();
    let mut seen = BTreeSet::new();
    let mut open = BTreeSet::new();
    for commit in &tick.candidates {
        let record = &commit.record;
        let id = &record.id;
        if !seen.insert(id.as_str()) {
            refuse!("a candidate appears twice in one tick");
        }
        // The kernel's own well-formedness rules: a record it would refuse on
        // restore is not written. The table's own CHECKs on what the runner
        // supplies (an epoch from FIRST_EPOCH, a non-negative creation instant)
        // are judged here too, so they refuse instead of fencing.
        if CandidateRegistry::restore(vec![record.clone()]).is_err()
            || id.discovery_epoch() < FIRST_EPOCH
            || record.created.decision_at_ns() < 0
        {
            refuse!("the lifecycle kernel refuses this candidate record");
        }
        let stored: Option<(i64, String, i64, String)> = conn
            .query_row(
                "SELECT row_version, state, revision, record_json FROM candidate_record \
                 WHERE candidate_id=?1",
                [id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let update_from = match (stored, commit.expected_row_version) {
            (None, None) => None,
            (Some((version, state, revision, before)), Some(expected))
                if u64::try_from(version).ok() == Some(expected) =>
            {
                if state == "CLOSED" {
                    refuse!("a closed candidate is final");
                }
                if state_rank(record.state.code()) < state_rank(&state)
                    || i64::from(record.revision) < revision
                {
                    refuse!("a candidate record may not move backwards");
                }
                if !keeps_history(&chain::decode(&before)?, record) {
                    refuse!("a candidate record may not rewrite its history");
                }
                Some(expected)
            }
            _ => refuse!("candidate_record row_version does not match the tick's read"),
        };
        let version = update_from
            .map_or(Some(1), |version| version.checked_add(1))
            .ok_or_else(|| chain::invalid("candidate row version overflow"))?;
        writes
            .receipt
            .candidate_versions
            .insert(id.as_str().to_owned(), version);
        // At most one open candidate per identity (`ALREADY_OPEN`): another open
        // row is admissible only when this same tick closes it.
        if record.state.code() != "CLOSED" {
            let identity = (
                id.instrument_id(),
                id.strategy_id(),
                id.strategy_version(),
                id.structural_scope(),
                id.horizon().code(),
            );
            if !open.insert(identity) {
                refuse!("two open candidates of one identity in one tick");
            }
            let mut stmt = conn.prepare(
                "SELECT candidate_id FROM candidate_record WHERE instrument_id=?1 AND strategy_id=?2 \
                 AND strategy_version=?3 AND structural_scope=?4 AND horizon=?5 \
                 AND state <> 'CLOSED' AND candidate_id <> ?6",
            )?;
            let others = stmt
                .query_map(
                    params![
                        identity.0,
                        identity.1,
                        identity.2,
                        identity.3,
                        identity.4,
                        id.as_str()
                    ],
                    |r| r.get::<_, String>(0),
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            if others.iter().any(|other| !closing.contains(other.as_str())) {
                refuse!("another candidate of this identity is still open");
            }
        }
        writes.candidates.push((commit, text(record)?, update_from));
    }
    // The rest of the kernel's snapshot rule, identity by identity: after this
    // tick, the rows of every identity it touches must still be a snapshot
    // `CandidateRegistry::restore` accepts — the open candidate is the newest
    // epoch and was discovered after the last close, the relations the INSERT
    // triggers of `candidate_record` hold row by row.
    let mut touched: BTreeMap<_, BTreeMap<&str, &CandidateRecordWire>> = BTreeMap::new();
    for commit in &tick.candidates {
        let id = &commit.record.id;
        touched
            .entry((
                id.instrument_id(),
                id.strategy_id(),
                id.strategy_version(),
                id.structural_scope(),
                id.horizon().code(),
            ))
            .or_default()
            .insert(id.as_str(), &commit.record);
    }
    for (identity, records) in touched {
        let mut stmt = conn.prepare_cached(
            "SELECT candidate_id, record_json FROM candidate_record WHERE instrument_id=?1 \
             AND strategy_id=?2 AND strategy_version=?3 AND structural_scope=?4 AND horizon=?5",
        )?;
        let stored = stmt
            .query_map(
                params![identity.0, identity.1, identity.2, identity.3, identity.4],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut snapshot = Vec::with_capacity(stored.len() + records.len());
        for (id, json) in stored {
            if !records.contains_key(id.as_str()) {
                snapshot.push(chain::decode::<CandidateRecordWire>(&json)?);
            }
        }
        snapshot.extend(records.into_values().cloned());
        if CandidateRegistry::restore(snapshot).is_err() {
            refuse!("a candidate contradicts the history of its identity");
        }
    }
    Ok(Ok(()))
}

/// What `candidate_record`'s history triggers keep: the discovery axis and
/// clocks, and each instant or scenario from the write that set it on — save,
/// since runtime generation 25 (`candidate_scenario_history.sql`,
/// TRADING-PIPELINE §7-3), the scenario's next revision: the same
/// `scenario_id`, the revision one more (`CandidateRegistry::revise_scenario`;
/// the trigger keeps the replaced one in `candidate_scenario_history`).
fn keeps_history(before: &CandidateRecordWire, after: &CandidateRecordWire) -> bool {
    fn set_once<T: PartialEq>(before: Option<T>, after: Option<T>) -> bool {
        before.is_none() || before == after
    }
    let revised = match (before.scenario.as_ref(), after.scenario.as_ref()) {
        (Some(was), Some(now)) => {
            now.scenario_id() == was.scenario_id()
                && Some(now.revision()) == was.revision().checked_add(1)
        }
        _ => false,
    };
    before.discovery_axis == after.discovery_axis
        && before.created == after.created
        && set_once(before.observing_at_ns, after.observing_at_ns)
        && set_once(before.ready_at_ns, after.ready_at_ns)
        && (revised || set_once(before.scenario.as_ref(), after.scenario.as_ref()))
}

fn judge_families<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for fact in &tick.families {
        if !seen.insert(fact.instrument.as_str()) {
            refuse!("an instrument's Family is decided twice in one tick");
        }
        if fact.at.decision_at_ns() < 0 {
            refuse!("a Family decision instant may not be negative");
        }
        let json = text(fact)?;
        let stored: Option<(i64, String, String)> = conn
            .query_row(
                "SELECT decision_at_ns, family, fact_json FROM instrument_family \
                 WHERE instrument_id=?1",
                [fact.instrument.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((at, family, stored_json)) = stored {
            if at > fact.at.decision_at_ns() {
                refuse!("a Family decision may not rewind");
            }
            // One instant has one Family: the same decision again is a no-op,
            // a different one at that instant is a contradiction.
            if at == fact.at.decision_at_ns() {
                if stored_json == json {
                    continue;
                }
                if family != fact.family.code() {
                    refuse!("an instrument's Family at one instant may not change");
                }
            }
        }
        writes.families.push((fact, json));
    }
    Ok(Ok(()))
}

fn judge_no_trades<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for record in &tick.no_trades {
        if !seen.insert((record.candidate_id().as_str(), record.decided_at_ns())) {
            refuse!("a no-trade record appears twice in one tick");
        }
        // STRATEGY.md §11: the label is generated later and separately.
        if record.decided_at_ns() < 0 {
            refuse!("a no-trade decision instant may not be negative");
        }
        if record.forward_outcome().is_some() {
            refuse!("a no-trade record is written before its forward outcome exists");
        }
        let json = text(record)?;
        let stored: Option<String> = conn
            .query_row(
                "SELECT record_json FROM no_trade_record WHERE candidate_id=?1 AND decided_at_ns=?2",
                params![record.candidate_id().as_str(), record.decided_at_ns()],
                |r| r.get(0),
            )
            .optional()?;
        match stored {
            Some(stored) if stored == json => continue,
            Some(_) => refuse!("a no-trade record conflicts with the one on record"),
            None => writes.no_trades.push((record, json)),
        }
    }
    Ok(Ok(()))
}

/// The tick's management holds: each new, or byte for byte the row on record
/// (a retried tick); one key twice, or a key on record with other content, is
/// refused.
fn judge_holds<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for hold in &tick.holds {
        if !seen.insert((hold.position_id.as_str(), hold.decided_at_ns, hold.ordinal)) {
            refuse!("a management hold appears twice in one tick");
        }
        if hold.decided_at_ns < 0 {
            refuse!("a management hold's instant may not be negative");
        }
        if !hold.detail.is_object() {
            refuse!("a management hold's detail is not an object");
        }
        let detail = text(&hold.detail)?;
        let stored: Option<(String, String, String, String, String, String)> = conn
            .query_row(
                "SELECT account_id, instrument_id, candidate_id, cause, reason, detail_json \
                 FROM manage_hold_record \
                 WHERE position_id=?1 AND decided_at_ns=?2 AND ordinal=?3",
                params![hold.position_id, hold.decided_at_ns, hold.ordinal],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;
        match stored {
            Some(stored)
                if stored
                    == (
                        hold.account_id.clone(),
                        hold.instrument_id.clone(),
                        hold.candidate_id.clone(),
                        hold.cause.clone(),
                        hold.reason.clone(),
                        detail.clone(),
                    ) =>
            {
                continue;
            }
            Some(_) => refuse!("a management hold conflicts with the one on record"),
            None => writes.holds.push((hold, detail)),
        }
    }
    Ok(Ok(()))
}

fn judge_allocations<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut ids = BTreeSet::new();
    let mut digests = BTreeSet::new();
    for commit in &tick.allocations {
        if commit.allocation_id.trim().is_empty() || commit.decided_at_ns < 0 {
            refuse!("an allocation needs an id and a decision instant");
        }
        if commit.record.validate().is_err() {
            refuse!("the allocation document is malformed");
        }
        if !ids.insert(commit.allocation_id.as_str())
            || !digests.insert(commit.record.input_digest.as_str())
        {
            refuse!("an allocation appears twice in one tick");
        }
        let json = text(&commit.record)?;
        let stored: Option<(i64, String)> = conn
            .query_row(
                "SELECT decided_at_ns, record_json FROM capital_allocation WHERE allocation_id=?1",
                [&commit.allocation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match stored {
            Some((at, stored)) if at == commit.decided_at_ns && stored == json => continue,
            Some(_) => refuse!("an allocation id already records another arbitration"),
            None => {}
        }
        let spent: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM capital_allocation WHERE input_digest=?1)",
            [&commit.record.input_digest],
            |r| r.get(0),
        )?;
        if spent {
            refuse!("these arbitration inputs were already committed under another id");
        }
        writes.allocations.push((commit, json));
    }
    Ok(Ok(()))
}

/// Runs opened by this tick (new or re-stated), for the links that follow.
fn judge_runs<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<BTreeSet<&'a str>> {
    let mut opened = BTreeSet::new();
    for run in &tick.runs {
        if run.run_id.trim().is_empty()
            || run.account_id.trim().is_empty()
            || run.release_identity.trim().is_empty()
        {
            refuse!("a run needs an id, an account and a release identity");
        }
        if !opened.insert(run.run_id.as_str()) {
            refuse!("a run is opened twice in one tick");
        }
        let stored: Option<(String, String, String)> = conn
            .query_row(
                "SELECT account_id, replay_mode, release_identity FROM decision_run WHERE run_id=?1",
                [&run.run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match stored {
            Some((account, mode, release))
                if account == run.account_id
                    && mode == run.replay_mode.code()
                    && release == run.release_identity => {}
            Some(_) => refuse!("a run id already names another run"),
            None => writes.runs.push(run),
        }
    }
    Ok(Ok(opened))
}

/// The sentence a link the tape refuses is returned with — the kernel's
/// verdict named, not re-derived. A refusal this list does not name is the
/// path proof's (`DecisionStep::new`: a path that skips a required link, such
/// as a fill whose parent is not an order).
fn link_refusal(error: &TapeError) -> &'static str {
    match error {
        TapeError::Sealed => "a sealed run takes no more links",
        TapeError::DuplicateLinkId(_) => "a tape link appears twice in one tick",
        TapeError::OrderingRegression { previous, pushed } if previous == pushed => {
            "two tape links at one causal position of a run"
        }
        TapeError::OrderingRegression { .. } => {
            "a tape link does not come after the last link of its run"
        }
        TapeError::UnknownParent { .. } => "a tape link names a parent its run never recorded",
        TapeError::LinkKindOrder { .. } => {
            "a tape link must come after its parent in StepKind order"
        }
        TapeError::UnknownAfter { .. } => "a tape link follows a link its run never recorded",
        TapeError::InvalidField { field, .. } if field == "tape_link.link_id" => {
            "a tape link id must be <KIND_CODE>:<item id> of its own item"
        }
        TapeError::InvalidField { field, .. } if field == "tape_link.market_fact_ids" => {
            "a root tape link names no market fact"
        }
        TapeError::InvalidField { field, .. } if field == "tape_link.after" => {
            "a tape link follows one of its own ancestors"
        }
        _ => "a tape link's path is not a decision step",
    }
}

/// Tape links. Each is checked against the run it names and the one sequence
/// (`WAVE2_CONTRACT` §1: a new link's number was issued by this tick), and a
/// link already stored byte for byte is a retry. The new links are then
/// recorded by the kernel itself: pushed onto the run's committed tape in
/// `OrderingKey` order — the order its stored log replays in, whatever order
/// the tick listed them in — so every rule `DecisionTape::push_link` holds is
/// its own verdict here, not a restatement of it. The committed tape comes
/// from the cache of open runs, or is replayed from `decision_tape_link`
/// (`DecisionTape::from_links`) the first time a process touches the run; a
/// stored log that does not replay is a storage defect.
fn judge_links<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    floor: u64,
    opened: &BTreeSet<&'a str>,
    tapes: &BTreeMap<String, DecisionTape>,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut fresh: BTreeMap<&'a str, Vec<&'a RunLink>> = BTreeMap::new();
    for entry in &tick.links {
        let run = entry.run_id.as_str();
        let link = &entry.link;
        let known = opened.contains(run)
            || conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM decision_run WHERE run_id=?1)",
                [run],
                |r| r.get::<_, bool>(0),
            )?;
        if !known {
            refuse!("a tape link names a run that was never opened");
        }
        let sealed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM decision_tape_seal WHERE run_id=?1)",
            [run],
            |r| r.get(0),
        )?;
        if sealed {
            refuse!("a sealed run takes no more links");
        }
        let ordering = link.item.ordering();
        if ordering.priority_class > 5
            || i64::try_from(ordering.engine_delivery_seq).is_err()
            || i64::try_from(ordering.source_seq).is_err()
        {
            refuse!("a tape link's ordering key is outside its storable range");
        }
        let stored: Option<(Option<String>, Option<String>, String, String)> = conn
            .query_row(
                "SELECT parent_link_id, after_link_id, item_json, market_fact_ids_json \
                 FROM decision_tape_link WHERE run_id=?1 AND link_id=?2",
                params![run, link.link_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((parent, after, item, facts)) = stored {
            if parent == link.parent
                && after == link.after
                && item == text(&link.item)?
                && facts == text(&link.market_fact_ids)?
            {
                writes.receipt.links_already_recorded += 1;
                continue;
            }
            refuse!("a tape link id already records another link");
        }
        if ordering.engine_delivery_seq <= floor || ordering.engine_delivery_seq > tick.issued_seq {
            refuse!("a tape link carries a sequence number this tick did not issue");
        }
        fresh.entry(run).or_default().push(entry);
    }
    for (run, mut new) in fresh {
        new.sort_by(|left, right| {
            left.link
                .item
                .ordering()
                .cmp(right.link.item.ordering())
                .then_with(|| left.link.link_id.cmp(&right.link.link_id))
        });
        let mut tape = match tapes.get(run) {
            Some(tape) => tape.clone(),
            None => DecisionTape::from_links(run_links(conn, run)?).map_err(|error| {
                chain::invalid(format!(
                    "the stored decision tape of {run} does not replay: {error}"
                ))
            })?,
        };
        for entry in new {
            if let Err(error) = tape.push_link(entry.link.clone()) {
                refuse!(link_refusal(&error));
            }
            writes.links.push((
                entry,
                text(&entry.link.item)?,
                text(&entry.link.market_fact_ids)?,
            ));
        }
        writes.tapes.insert(run.to_owned(), tape);
    }
    writes.receipt.links_written = writes.links.len();
    Ok(Ok(()))
}

fn judge_positions<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut seen = BTreeSet::new();
    for commit in &tick.positions {
        if commit.position_id.trim().is_empty() || commit.account_id.trim().is_empty() {
            refuse!("a position needs an id and an account");
        }
        if !seen.insert(commit.position_id.as_str()) {
            refuse!("a position appears twice in one tick");
        }
        let Ok(cursor) = i64::try_from(commit.applied_cursor) else {
            refuse!("a position's applied cursor exceeds the storable range");
        };
        let stored: Option<(String, String, String, i64, i64, String)> = conn
            .query_row(
                "SELECT account_id, instrument_id, lot_id, applied_cursor, row_version, \
                 json_extract(state_json, '$.pin') FROM position_state WHERE position_id=?1",
                [&commit.position_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;
        let update_from = match (stored, commit.expected_row_version) {
            (None, None) => None,
            (Some((account, instrument, lot, applied, version, pin)), Some(expected))
                if u64::try_from(version).ok() == Some(expected) =>
            {
                if account != commit.account_id
                    || instrument != commit.state.instrument_id().as_str()
                    || lot != commit.lot_id.as_str()
                {
                    refuse!("a position's identity is frozen");
                }
                // plan/impl/README.md §2: an open position keeps the pin it
                // entered under.
                if &chain::decode::<PositionPin>(&pin)? != commit.state.pin() {
                    refuse!("a position's pin is frozen");
                }
                if cursor < applied {
                    refuse!("a position's applied cursor may not rewind");
                }
                Some(expected)
            }
            _ => refuse!("position_state row_version does not match the tick's read"),
        };
        let version = update_from
            .map_or(Some(1), |version| version.checked_add(1))
            .ok_or_else(|| chain::invalid("position row version overflow"))?;
        writes
            .receipt
            .position_versions
            .insert(commit.position_id.clone(), version);
        writes.positions.push((
            commit,
            text(&commit.state)?,
            text(&commit.sidecar)?,
            update_from,
        ));
    }
    Ok(Ok(()))
}

/// Whether the decision tape shows `order`: an `ORDER_INTENT` link whose item
/// id is the intent id, in a run of the order's account — new in this tick or
/// already recorded in a run that is still open.
fn paired(
    conn: &Connection,
    tick: &TickCommit,
    order: &stock_execution::OrderIntent,
) -> std::result::Result<bool, DomainError> {
    let link_id = TapeLink::link_id_for(StepKind::OrderIntent, order.intent_id());
    for entry in &tick.links {
        if entry.link.link_id != link_id || entry.link.item.kind() != StepKind::OrderIntent {
            continue;
        }
        let account = match tick.runs.iter().find(|run| run.run_id == entry.run_id) {
            Some(run) => Some(run.account_id.clone()),
            None => conn
                .query_row(
                    "SELECT account_id FROM decision_run WHERE run_id=?1",
                    [&entry.run_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?,
        };
        if account.as_deref() == Some(order.account_id()) {
            return Ok(true);
        }
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM decision_run r JOIN decision_tape_link l \
         ON l.run_id=r.run_id AND l.link_id=?2 WHERE r.account_id=?1 \
         AND NOT EXISTS(SELECT 1 FROM decision_tape_seal s WHERE s.run_id=r.run_id))",
        params![order.account_id(), link_id],
        |r| r.get(0),
    )?)
}

/// Plans and cancels. A plan must be paired with its `ORDER_INTENT` link and
/// pass the reserve preconditions against the batch so far. A cancel names an
/// order working at the venue with no cancel attempt in flight: its attempt
/// number is one past the attempts already sent, and a new attempt is
/// admitted only once every earlier one came back `CancelRejected`.
fn judge_orders<'a>(
    conn: &Connection,
    tick: &'a TickCommit,
    handoffs: &'a [IntentHandoff],
    now: i64,
    writes: &mut Writes<'a>,
) -> Verdict<()> {
    let mut consumed = Consumed::default();
    let mut intents = BTreeSet::new();
    for handoff in handoffs {
        let order = &handoff.order;
        if !intents.insert(order.intent_id()) {
            refuse!("an intent appears twice in one tick");
        }
        if !paired(conn, tick, order)? {
            refuse!("an execution plan has no ORDER_INTENT link on its account's decision tape");
        }
        match chain::admission(conn, handoff, now, 0, &consumed)? {
            Admission::Registered => writes
                .receipt
                .already_registered
                .push(order.intent_id().to_owned()),
            Admission::Refuse(reason) => refuse!(reason),
            Admission::Admit { amount } => {
                let held = consumed
                    .cash
                    .entry(order.account_id().to_owned())
                    .or_insert(0);
                let Some(total) = held.checked_add(amount) else {
                    refuse!("the batch's reservations overflow");
                };
                *held = total;
                if order.side() == Side::Sell {
                    consumed.selling.insert((
                        order.account_id().to_owned(),
                        order.instrument_id().as_str().to_owned(),
                    ));
                }
                writes.receipt.admitted.push(order.intent_id().to_owned());
                writes.admit.push(handoff);
            }
        }
    }
    let mut cancelled = BTreeSet::new();
    for cancel in &tick.cancels {
        if validate_cancel(&cancel.intent_id, &cancel.reason).is_err() {
            refuse!("a cancel names an invalid intent or reason");
        }
        if intents.contains(cancel.intent_id.as_str()) {
            refuse!("a tick cannot both submit and cancel one intent");
        }
        if !cancelled.insert(cancel.intent_id.as_str()) {
            refuse!("an intent is cancelled twice in one tick");
        }
        let known: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM execution_intents WHERE intent_id=?1)",
            [&cancel.intent_id],
            |r| r.get(0),
        )?;
        if !known {
            refuse!("a cancel names an intent this runtime never registered");
        }
        let (_, record) = chain::load(conn, &cancel.intent_id)?;
        // SB-50-CXL: an order whose answer was lost may still work at the
        // venue — its cancel is asked too (execd sends it once and applies
        // nothing it answers).
        if !matches!(
            record.state(),
            OrderState::Submitted
                | OrderState::Ack
                | OrderState::Partial
                | OrderState::UnknownRecovery
        ) {
            refuse!("only an order working at the venue can be cancelled");
        }
        let sent = u32::try_from(cancel_attempts(conn, &cancel.intent_id)?.len())
            .map_err(|_| chain::invalid("cancel attempts exceed u32"))?;
        if sent > refused_cancels(conn, &cancel.intent_id)? {
            refuse!("a cancel of this order is still in flight");
        }
        let Some(attempt) = sent.checked_add(1) else {
            refuse!("cancel attempts exhausted");
        };
        writes.receipt.cancels.push(cancel.intent_id.clone());
        writes.cancels.push((cancel, attempt));
    }
    Ok(Ok(()))
}

/// The lifecycle rows of one tick, inside its transaction; returns the journal
/// numbers in entry order. Every row was judged; a failure here is a defect.
fn write_lifecycle(
    tx: &Transaction<'_>,
    tick: &TickCommit,
    writes: &Writes<'_>,
    now: i64,
) -> std::result::Result<Vec<u64>, DomainError> {
    match writes.issued {
        Some((issued, true)) => {
            tx.execute("UPDATE engine_sequence SET issued=?1 WHERE id=1", [issued])?;
        }
        Some((issued, false)) => {
            tx.execute(
                "INSERT INTO engine_sequence (id, issued) VALUES (1, ?1)",
                [issued],
            )?;
        }
        None => {}
    }
    let mut journal = Vec::with_capacity(tick.journal.len());
    for entry in &tick.journal {
        tx.execute(
            "INSERT INTO runner_journal (recorded_at_ns, recorded_json) VALUES (?1, ?2)",
            params![now, entry.to_string()],
        )?;
        journal.push(
            u64::try_from(tx.last_insert_rowid())
                .map_err(|_| chain::invalid("journal number is negative"))?,
        );
    }
    if let Some(checkpoint) = &tick.truth_checkpoint {
        let anchor = journal
            .last()
            .copied()
            .ok_or_else(|| chain::invalid("truth checkpoint lost its journal anchor"))?;
        super::truth_checkpoint::write(tx, checkpoint, tick.tick_seq, anchor)?;
    }
    // Every UPDATE before any INSERT: a tick that closes epoch N and discovers
    // epoch N + 1 of one identity must retire the open row before the new one
    // meets `ix_candidate_record_open_identity`. No UPDATE re-opens a row, so
    // the order is safe whichever way the tick listed them.
    let (updates, inserts): (Vec<_>, Vec<_>) = writes
        .candidates
        .iter()
        .partition(|(_, _, update_from)| update_from.is_some());
    for (commit, json, update_from) in updates.into_iter().chain(inserts) {
        let record = &commit.record;
        let id = &record.id;
        let terminal_reason = record.terminal.as_ref().map(|t| t.reason.code());
        let ended_at_ns = record.terminal.as_ref().map(|t| t.at_ns);
        let entry = record.entry.map(|state| state.code());
        match update_from {
            None => {
                tx.execute(
                    "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, \
                     strategy_version, structural_scope, horizon, discovery_epoch, state, \
                     entry_state, discovery_axis, created_at_ns, revision, row_version, \
                     terminal_reason, ended_at_ns, record_json) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?14,?15)",
                    params![
                        id.as_str(),
                        id.instrument_id(),
                        id.strategy_id(),
                        id.strategy_version(),
                        id.structural_scope(),
                        id.horizon().code(),
                        id.discovery_epoch(),
                        record.state.code(),
                        entry,
                        record.discovery_axis.code(),
                        record.created.decision_at_ns(),
                        record.revision,
                        terminal_reason,
                        ended_at_ns,
                        json
                    ],
                )?;
            }
            Some(version) => {
                let changed = tx.execute(
                    "UPDATE candidate_record SET state=?2, entry_state=?3, revision=?4, \
                     row_version=?5, terminal_reason=?6, ended_at_ns=?7, record_json=?8 \
                     WHERE candidate_id=?1 AND row_version=?9",
                    params![
                        id.as_str(),
                        record.state.code(),
                        entry,
                        record.revision,
                        sql_u64(version + 1, "candidate row version")?,
                        terminal_reason,
                        ended_at_ns,
                        json,
                        sql_u64(*version, "candidate row version")?
                    ],
                )?;
                if changed != 1 {
                    return Err(chain::invalid("candidate row moved under its tick"));
                }
            }
        }
    }
    for (fact, json) in &writes.families {
        tx.execute(
            "INSERT INTO instrument_family (instrument_id, family, decision_at_ns, fact_json) \
             VALUES (?1,?2,?3,?4) ON CONFLICT(instrument_id) DO UPDATE SET \
             family=excluded.family, decision_at_ns=excluded.decision_at_ns, \
             fact_json=excluded.fact_json",
            params![
                fact.instrument.as_str(),
                fact.family.code(),
                fact.at.decision_at_ns(),
                json
            ],
        )?;
    }
    for (record, json) in &writes.no_trades {
        tx.execute(
            "INSERT INTO no_trade_record (candidate_id, decided_at_ns, counterfactual, \
             data_quality, record_json) VALUES (?1,?2,?3,?4,?5)",
            params![
                record.candidate_id().as_str(),
                record.decided_at_ns(),
                record.counterfactual().code(),
                record.data_quality().code(),
                json
            ],
        )?;
        for (ordinal, reason) in record.reasons().iter().enumerate() {
            tx.execute(
                "INSERT INTO no_trade_reason (candidate_id, decided_at_ns, ordinal, reason) \
                 VALUES (?1,?2,?3,?4)",
                params![
                    record.candidate_id().as_str(),
                    record.decided_at_ns(),
                    i64::try_from(ordinal).map_err(|_| chain::invalid("reason ordinal"))?,
                    reason.code()
                ],
            )?;
        }
    }
    for (hold, detail) in &writes.holds {
        tx.execute(
            "INSERT INTO manage_hold_record (position_id, account_id, instrument_id, \
             candidate_id, decided_at_ns, ordinal, cause, reason, detail_json) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                hold.position_id,
                hold.account_id,
                hold.instrument_id,
                hold.candidate_id,
                hold.decided_at_ns,
                hold.ordinal,
                hold.cause,
                hold.reason,
                detail
            ],
        )?;
    }
    for (commit, json) in &writes.allocations {
        tx.execute(
            "INSERT INTO capital_allocation (allocation_id, account_id, decided_at_ns, \
             input_digest, allocation_hash, record_json) VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                commit.allocation_id,
                commit.record.account_id.as_str(),
                commit.decided_at_ns,
                commit.record.input_digest,
                commit.record.allocation_hash,
                json
            ],
        )?;
    }
    for run in &writes.runs {
        tx.execute(
            "INSERT INTO decision_run (run_id, account_id, replay_mode, release_identity, \
             opened_at_ns) VALUES (?1,?2,?3,?4,?5)",
            params![
                run.run_id,
                run.account_id,
                run.replay_mode.code(),
                run.release_identity,
                now
            ],
        )?;
    }
    for (entry, item_json, facts_json) in &writes.links {
        let item = &entry.link.item;
        let ordering = item.ordering();
        tx.execute(
            "INSERT INTO decision_tape_link (run_id, link_id, parent_link_id, after_link_id, \
             kind, engine_delivery_seq, priority_class, source_seq, stable_id, \
             semantic_fingerprint, item_json, market_fact_ids_json) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                entry.run_id,
                entry.link.link_id,
                entry.link.parent,
                entry.link.after,
                item.kind().code(),
                sql_u64(ordering.engine_delivery_seq, "link sequence")?,
                ordering.priority_class,
                sql_u64(ordering.source_seq, "link source sequence")?,
                ordering.stable_id,
                item.semantic_fingerprint(),
                item_json,
                facts_json
            ],
        )?;
    }
    for (commit, state_json, sidecar_json, update_from) in &writes.positions {
        let cursor = sql_u64(commit.applied_cursor, "applied cursor")?;
        match update_from {
            None => {
                tx.execute(
                    "INSERT INTO position_state (position_id, account_id, instrument_id, lot_id, \
                     applied_cursor, row_version, updated_at_ns, state_json, sidecar_json) \
                     VALUES (?1,?2,?3,?4,?5,1,?6,?7,?8)",
                    params![
                        commit.position_id,
                        commit.account_id,
                        commit.state.instrument_id().as_str(),
                        commit.lot_id.as_str(),
                        cursor,
                        now,
                        state_json,
                        sidecar_json
                    ],
                )?;
            }
            Some(version) => {
                let changed = tx.execute(
                    "UPDATE position_state SET applied_cursor=?2, row_version=?3, \
                     updated_at_ns=?4, state_json=?5, sidecar_json=?6 \
                     WHERE position_id=?1 AND row_version=?7",
                    params![
                        commit.position_id,
                        cursor,
                        sql_u64(version + 1, "position row version")?,
                        now,
                        state_json,
                        sidecar_json,
                        sql_u64(*version, "position row version")?
                    ],
                )?;
                if changed != 1 {
                    return Err(chain::invalid("position row moved under its tick"));
                }
            }
        }
    }
    // The judgment layer's display of what the tick changed, replaced entity by entity with it.
    for (subject, rows) in &writes.judge_view {
        judge_view::replace(tx, subject, rows)?;
    }
    Ok(journal)
}
