//! Non-UI durable HumanCommand adapter. All semantic transitions are replayed
//! through stock-surface; SQLite commits precede dispatch and acknowledgements.
use std::fs::{File, OpenOptions};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use stock_domain::error::DomainError;
use stock_domain::human::HumanCommandState as State;
use stock_domain::sqlite::{self, LeasePolicy, WriterConnection, WriterId};
use stock_runtime::human::{HumanEffect, HumanReceipt, HumanRequest, bind_peer};
use stock_surface::{
    AccountId, ActorAuth, ActorId, ApprovalEvent, ApprovalId, CommandId, CommandLedger,
    CommandRecord, ExplicitConfirm, HumanCommand, HumanDecisionEvent, HumanDecisionRow,
    IntakeVerdict, RejectReason, Rejection, RiskApproval, StateRefresh,
};

use crate::human_ipc::{HumanMessage, HumanResponse};
use crate::service::{HostError, Result};

pub(crate) fn invalid(error: impl std::fmt::Display) -> DomainError {
    DomainError::InvalidField {
        field: "human control persistence".into(),
        reason: error.to_string(),
    }
}
pub(crate) fn json<T: Serialize>(value: &T) -> std::result::Result<String, DomainError> {
    serde_json::to_string(value).map_err(invalid)
}
pub(crate) fn parse<T: serde::de::DeserializeOwned>(
    value: &str,
) -> std::result::Result<T, DomainError> {
    serde_json::from_str(value).map_err(invalid)
}

/// Read-only proof at the runtime boundary. Even an authenticated local client
/// cannot skip human.sqlite and submit an unaudited raw Apply packet.
pub fn read_dispatched(path: &Path, request: &HumanRequest) -> Result<()> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(DomainError::from)?;
    let (stored, kernel) = load(&conn, request.command.command_id())?.ok_or(
        HostError::Contract("human command was not durably received"),
    )?;
    if stored != *request
        || kernel
            .record(request.command.command_id())
            .is_none_or(|r| r.state() != State::Dispatched)
    {
        return Err(HostError::Contract(
            "human command lacks matching durable DISPATCHED evidence",
        ));
    }
    Ok(())
}

/// The request and the runtime's receipt of an APPLIED command, replayed from `conn`'s journal
/// exactly as the writer verifies it ([`load`]: every entry re-derived through the stock-surface
/// kernel, the `human_commands` projection checked against it) — what an ON row's command must
/// carry before execd reads it ON (`execution::live_approval`, F25 LIVE-5). `None` when the
/// command is absent or not APPLIED.
///
/// # Errors
///
/// A row or journal that contradicts the replay, or an APPLIED command whose last journal entry is
/// not the runtime's receipt of that very request.
pub(crate) fn applied_receipt(
    conn: &Connection,
    id: &CommandId,
) -> std::result::Result<Option<(HumanRequest, HumanReceipt)>, DomainError> {
    let Some((request, kernel)) = load(conn, id)? else {
        return Ok(None);
    };
    if kernel
        .record(id)
        .is_none_or(|r| r.state() != State::Applied)
    {
        return Ok(None);
    }
    let last: String = conn.query_row(
        "SELECT operation_json FROM human_command_journal WHERE command_id=?1 ORDER BY sequence DESC LIMIT 1",
        [id.as_str()],
        |r| r.get(0),
    )?;
    match parse::<Operation>(&last)? {
        Operation::Finish { receipt } if receipt.request == request => {
            Ok(Some((request, *receipt)))
        }
        _ => Err(invalid(
            "an APPLIED command whose last journal entry is not the runtime's receipt of it",
        )),
    }
}

/// `human.sqlite` opened read-only (never created), or `None` when it does not
/// exist yet. The desk's receipts read the ledger through this and [`load`] —
/// the same replay the writer verifies — and never hold its lease.
fn open_read_only(path: &Path) -> Result<Option<Connection>> {
    if !path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(DomainError::from)?;
    conn.busy_timeout(std::time::Duration::from_millis(250))
        .map_err(DomainError::from)?;
    conn.pragma_update(None, "query_only", true)
        .map_err(DomainError::from)?;
    Ok(Some(conn))
}

/// One command as the durable ledger holds it, replayed and checked exactly as
/// the writer does, read-only (plan/UI.md §22 — the desk's receipt).
pub fn read_record(path: &Path, id: &CommandId) -> Result<Option<CommandRecord>> {
    let Some(conn) = open_read_only(path)? else {
        return Ok(None);
    };
    // One read snapshot: the row and its journal must come from one commit.
    let tx = conn.unchecked_transaction().map_err(DomainError::from)?;
    let record = load(&tx, id)?.and_then(|(_, kernel)| kernel.record(id).cloned());
    Ok(record)
}

/// The newest `limit` commands (by issue time), each replayed as
/// [`read_record`] does, read-only.
pub fn read_recent(path: &Path, limit: usize) -> Result<Vec<CommandRecord>> {
    let Some(conn) = open_read_only(path)? else {
        return Ok(Vec::new());
    };
    let tx = conn.unchecked_transaction().map_err(DomainError::from)?;
    let ids: Vec<String> = {
        let mut stmt = tx
            .prepare("SELECT command_id FROM human_commands ORDER BY issued_at_ns DESC, command_id DESC LIMIT ?1")
            .map_err(DomainError::from)?;
        stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
            r.get::<_, String>(0)
        })
        .map_err(DomainError::from)?
        .collect::<std::result::Result<_, _>>()
        .map_err(DomainError::from)?
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let id = CommandId::new(id).map_err(invalid)?;
        if let Some((_, kernel)) = load(&tx, &id)?
            && let Some(record) = kernel.record(&id)
        {
            out.push(record.clone());
        }
    }
    Ok(out)
}

// Journal envelope written once per state change; the intake carries the whole
// durable request on purpose, so the variant size gap is the audit record.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", deny_unknown_fields)]
enum Operation {
    Intake {
        request: HumanRequest,
    },
    Dispatch {
        at_ns: i64,
        revision: u64,
    },
    Finish {
        receipt: Box<HumanReceipt>,
    },
    /// The runtime answered that it holds no receipt for this command and
    /// will not take it (`HumanResponse::Refused { terminal: true }`), so the
    /// console ends it here with the runtime's reason.
    Refuse {
        at_ns: i64,
        rejection: Rejection,
    },
}

fn replay(
    kernel: &mut CommandLedger,
    request: &HumanRequest,
    operation: &Operation,
) -> std::result::Result<(), DomainError> {
    let id = request.command.command_id();
    match operation {
        Operation::Intake { request: stored } => {
            if stored != request || !kernel.is_empty() {
                return Err(invalid("invalid initial journal operation"));
            }
            kernel
                .intake(
                    request.command.clone(),
                    request.received_at_ns,
                    request.intake_revision,
                )
                .map_err(invalid)?;
        }
        Operation::Dispatch { at_ns, revision } => {
            if *at_ns < request.received_at_ns {
                return Err(invalid("dispatch predates durable intake"));
            }
            kernel
                .dispatch(id, &request.evidence, *at_ns, *revision)
                .map_err(invalid)?;
        }
        Operation::Finish { receipt } => {
            if receipt.request != *request {
                return Err(invalid("receipt belongs to a different request"));
            }
            match &receipt.result {
                Ok(_) => kernel.apply(id, receipt.evaluated_at_ns).map_err(invalid)?,
                Err(reason) => kernel
                    .reject(id, reason.clone(), receipt.evaluated_at_ns)
                    .map_err(invalid)?,
            }
        }
        Operation::Refuse { at_ns, rejection } => {
            if rejection.reason() != RejectReason::RuntimeRefused {
                return Err(invalid("a console refusal is always RUNTIME_REFUSED"));
            }
            kernel
                .reject(id, rejection.clone(), *at_ns)
                .map_err(invalid)?;
        }
    }
    Ok(())
}

/// `payload_json, kind, issued_by, state, reject_reason, issued_at_ns, applied_at_ns`.
type CommandRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    i64,
    Option<i64>,
);

fn load(
    conn: &Connection,
    id: &CommandId,
) -> std::result::Result<Option<(HumanRequest, CommandLedger)>, DomainError> {
    let row: Option<CommandRow> = conn.query_row(
        "SELECT payload_json,kind,issued_by,state,reject_reason,issued_at_ns,applied_at_ns FROM human_commands WHERE command_id=?1", [id.as_str()],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).optional()?;
    let Some((payload, kind, actor, state, reason, issued, applied)) = row else {
        return Ok(None);
    };
    let request: HumanRequest = parse(&payload)?;
    if request.command.command_id() != id {
        return Err(invalid("command row identity conflict"));
    }
    let mut kernel = CommandLedger::new();
    let mut stmt = conn.prepare("SELECT operation_json,entry_json FROM human_command_journal WHERE command_id=?1 ORDER BY sequence")?;
    let rows = stmt.query_map([id.as_str()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (operation, entry) = row?;
        let operation: Operation = parse(&operation)?;
        let before = kernel.entries().len();
        replay(&mut kernel, &request, &operation)?;
        if kernel.entries().len() != before + 1 || json(&kernel.entries()[before])? != entry {
            return Err(invalid("journal entry contradicts stock-surface replay"));
        }
    }
    let record = kernel
        .record(id)
        .ok_or_else(|| invalid("command has no durable provenance/journal"))?;
    if kind != request.command.kind().code()
        || actor != request.command.actor().as_str()
        || state != record.state().code()
        || reason.as_deref() != record.rejection().map(|r| r.reason().code())
        || issued != request.command.issued_at_ns()
        || applied != record.applied_at_ns()
    {
        return Err(invalid("human_commands projection contradicts journal"));
    }
    Ok(Some((request, kernel)))
}

fn append(
    tx: &Transaction<'_>,
    request: &HumanRequest,
    kernel: &CommandLedger,
    operation: &Operation,
) -> std::result::Result<(), DomainError> {
    let id = request.command.command_id();
    let record = kernel
        .record(id)
        .ok_or_else(|| invalid("missing kernel record"))?;
    tx.execute(
        "UPDATE human_commands SET state=?2,reject_reason=?3,applied_at_ns=?4 WHERE command_id=?1",
        params![
            id.as_str(),
            record.state().code(),
            record.rejection().map(|r| r.reason().code()),
            record.applied_at_ns()
        ],
    )?;
    let entry = kernel
        .entries()
        .last()
        .ok_or_else(|| invalid("missing kernel transition"))?;
    tx.execute(
        "INSERT INTO human_command_journal(command_id,operation_json,entry_json) VALUES (?1,?2,?3)",
        params![id.as_str(), json(operation)?, json(entry)?],
    )?;
    Ok(())
}

/// The live approval row an accepted `LIVE_ENABLE` or `LIVE_DISABLE` is the effect of
/// (`live_account_approvals`, human generation 4; `plan/impl/STAGE-BOUNDARIES.md` §9-2), in the
/// transaction that records its APPLIED receipt: ON for the declaration the runtime evaluated it
/// against, or OFF, at the receipt's instant. Any other receipt — a refused ON among them —
/// writes nothing.
fn approve(
    tx: &Transaction<'_>,
    request: &HumanRequest,
    receipt: &HumanReceipt,
) -> std::result::Result<(), DomainError> {
    let at = receipt.evaluated_at_ns;
    let (event, venue, approved, revoked, digest) = match &receipt.result {
        Ok(HumanEffect::LiveEnable {
            venue,
            declaration_sha256,
        }) => (
            "LIVE_ENABLE",
            venue,
            Some(at),
            None,
            Some(declaration_sha256.as_str()),
        ),
        Ok(HumanEffect::LiveDisable { venue }) => ("LIVE_DISABLE", venue, None, Some(at), None),
        _ => return Ok(()),
    };
    tx.execute(
        "INSERT INTO live_account_approvals(account_id,venue,event,command_id,actor,\
         approved_at_ns,revoked_at_ns,recorded_at_ns,declaration_sha256) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            request.account.as_str(),
            venue,
            event,
            request.command.command_id().as_str(),
            request.command.actor().as_str(),
            approved,
            revoked,
            at,
            digest
        ],
    )?;
    Ok(())
}

/// Only this adapter holds the STOCK_SURFACE lease. Runtime and execution DBs
/// are never opened for writing here. Reconnects reuse the stored provenance.
pub struct HumanStore {
    writer: WriterConnection,
    _lock: File,
}
impl HumanStore {
    pub fn open(directory: &Path, now_ns: i64, policy: LeasePolicy) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("STOCK_SURFACE.lock"))?;
        lock.try_lock()
            .map_err(|_| HostError::Contract("human store already owned"))?;
        let writer = sqlite::open_with_wal_at(
            &directory.join("human.sqlite"),
            WriterId::StockSurface,
            sqlite::HUMAN_DDL,
            sqlite::HUMAN_SCHEMA_VERSION,
            sqlite::Durability::Full,
            now_ns,
            policy,
        )?;
        writer.read(|conn| {
            let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if check != "ok" {
                return Err(invalid("human SQLite quick_check failed"));
            }
            let mut stmt = conn.prepare("SELECT command_id FROM human_commands")?;
            for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
                load(conn, &CommandId::new(id?).map_err(invalid)?)?;
            }
            Ok(())
        })?;
        Ok(Self {
            writer,
            _lock: lock,
        })
    }
    pub fn renew(&self, now_ns: i64) -> Result<()> {
        Ok(self.writer.renew_lease_at(now_ns)?)
    }
    pub fn release(&mut self) -> Result<()> {
        Ok(self.writer.release_lease()?)
    }

    pub fn receive(
        &mut self,
        request: HumanRequest,
        peer: &ActorAuth,
        now_ns: i64,
    ) -> Result<IntakeVerdict> {
        // Evidence may claim an actor different from the command: preserve that
        // claim and let the kernel durably reject it at dispatch.
        if !bind_peer(&request, peer) {
            return Err(HostError::Contract("unverified human provenance"));
        }
        Ok(self.writer.write_transaction(|tx| {
            if let Some((old, mut kernel)) = load(tx, request.command.command_id())? {
                if old.account != request.account || old.evidence != request.evidence { return Err(invalid("command provenance conflict")); }
                return kernel.intake(request.command, now_ns, request.intake_revision).map_err(invalid);
            }
            if request.received_at_ns != now_ns { return Err(invalid("intake time must be the host observation")); }
            let mut kernel = CommandLedger::new();
            let verdict = kernel.intake(request.command.clone(), now_ns, request.intake_revision).map_err(invalid)?;
            tx.execute("INSERT INTO human_commands(command_id,kind,issued_by,payload_json,state,reject_reason,issued_at_ns) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![request.command.command_id().as_str(),request.command.kind().code(),request.command.actor().as_str(),json(&request)?,verdict.state().code(),verdict.outcome().rejection().map(|r|r.reason().code()),request.command.issued_at_ns()])?;
            append(tx,&request,&kernel,&Operation::Intake{request:request.clone()})?;
            Ok(verdict)
        })?)
    }

    /// Commits DISPATCHED before returning any bytes eligible for IPC. A
    /// recovered DISPATCHED command is resent verbatim, even after its TTL;
    /// runtime receipts distinguish an old action from an unperformed expiry.
    pub fn prepare(
        &mut self,
        id: &CommandId,
        now_ns: i64,
        revision: u64,
    ) -> Result<Option<HumanRequest>> {
        Ok(self.writer.write_transaction(|tx| {
            let (request, mut kernel) = load(tx, id)?.ok_or_else(|| invalid("unknown command"))?;
            match kernel
                .record(id)
                .ok_or_else(|| invalid("missing command"))?
                .state()
            {
                State::Received => {
                    let operation = Operation::Dispatch {
                        at_ns: now_ns,
                        revision,
                    };
                    replay(&mut kernel, &request, &operation)?;
                    append(tx, &request, &kernel, &operation)?;
                }
                State::Dispatched => {}
                State::Applied | State::Rejected => return Ok(None),
            }
            Ok((kernel
                .record(id)
                .ok_or_else(|| invalid("missing command"))?
                .state()
                == State::Dispatched)
                .then_some(request))
        })?)
    }
    pub fn finish(&mut self, receipt: &HumanReceipt) -> Result<()> {
        Ok(self.writer.write_transaction(|tx| {
            let id = receipt.request.command.command_id();
            let (request,mut kernel) = load(tx,id)?.ok_or_else(||invalid("unknown receipt"))?;
            if matches!(kernel.record(id).ok_or_else(||invalid("missing record"))?.state(), State::Applied | State::Rejected) {
                let previous: String = tx.query_row("SELECT operation_json FROM human_command_journal WHERE command_id=?1 ORDER BY sequence DESC LIMIT 1",[id.as_str()],|r|r.get(0))?;
                if previous != json(&Operation::Finish {receipt:Box::new(receipt.clone())})? { return Err(invalid("terminal receipt conflict")); }
                return Ok(());
            }
            let operation=Operation::Finish { receipt:Box::new(receipt.clone()) };
            replay(&mut kernel,&request,&operation)?;
            append(tx,&request,&kernel,&operation)?;
            approve(tx,&request,receipt)
        })?)
    }
    /// Ends a RECEIVED or DISPATCHED command REJECTED (`RUNTIME_REFUSED`,
    /// `detail`) because the runtime answered that it holds no receipt for it
    /// and will not take it. A command that is already terminal is left as it
    /// is: this never overwrites an answer.
    pub fn refuse(&mut self, id: &CommandId, detail: &str, now_ns: i64) -> Result<()> {
        let rejection = Rejection::new(RejectReason::RuntimeRefused, detail)?;
        Ok(self.writer.write_transaction(|tx| {
            let (request, mut kernel) = load(tx, id)?.ok_or_else(|| invalid("unknown command"))?;
            if matches!(
                kernel
                    .record(id)
                    .ok_or_else(|| invalid("missing record"))?
                    .state(),
                State::Applied | State::Rejected
            ) {
                return Ok(());
            }
            let operation = Operation::Refuse {
                at_ns: now_ns,
                rejection,
            };
            replay(&mut kernel, &request, &operation)?;
            append(tx, &request, &kernel, &operation)
        })?)
    }
    pub fn record(&self, id: &CommandId) -> Result<Option<CommandRecord>> {
        Ok(self
            .writer
            .read(|conn| Ok(load(conn, id)?.and_then(|(_, k)| k.record(id).cloned())))?)
    }
    pub fn request(&self, id: &CommandId) -> Result<Option<HumanRequest>> {
        Ok(self
            .writer
            .read(|conn| Ok(load(conn, id)?.map(|(r, _)| r)))?)
    }
    pub fn pending(&self) -> Result<Vec<CommandId>> {
        Ok(self.writer.read(|conn|{
            let mut stmt=conn.prepare("SELECT command_id FROM human_commands WHERE state IN ('RECEIVED','DISPATCHED') ORDER BY issued_at_ns,command_id LIMIT 64")?;
            stmt.query_map([],|r|r.get::<_,String>(0))?.map(|r|CommandId::new(r?).map_err(invalid)).collect()
        })?)
    }
    pub fn audit(&self, id: &CommandId) -> Result<Vec<serde_json::Value>> {
        Ok(self.writer.read(|conn|{
            load(conn,id)?;
            let mut stmt=conn.prepare("SELECT operation_json FROM human_command_journal WHERE command_id=?1 ORDER BY sequence")?;
            stmt.query_map([id.as_str()],|r|r.get::<_,String>(0))?.map(|r|parse(&r?)).collect()
        })?)
    }
    pub fn append_decision(&mut self, event: &HumanDecisionEvent) -> Result<bool> {
        Ok(self.writer.write_transaction(|tx|{
            if let Some(old)=read_decision(tx,event.event_id().as_str())? {
                if old!=*event { return Err(invalid("decision id conflict")); }
                return Ok(false);
            }
            let r=event.to_row();
            tx.execute("INSERT INTO human_decision_events VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",params![r.event_id,r.account_id,r.instrument_id,r.human_action.code(),r.brain_intent.code(),r.divergence,r.qty_raw,r.qty_scale,r.price_raw,r.price_scale,r.scenario_id,r.scenario_revision,r.brain_context_json,r.note,r.occurred_at_ns,r.ingested_at_ns])?;
            Ok(true)
        })?)
    }
    pub fn decision(&self, id: &str) -> Result<Option<HumanDecisionEvent>> {
        Ok(self.writer.read(|conn| read_decision(conn, id))?)
    }
}

fn read_decision(
    conn: &Connection,
    id: &str,
) -> std::result::Result<Option<HumanDecisionEvent>, DomainError> {
    let row=conn.query_row("SELECT event_id,account_id,instrument_id,human_action,brain_intent,divergence,qty_raw,qty_scale,price_raw,price_scale,scenario_id,scenario_revision,brain_context_json,note,occurred_at_ns,ingested_at_ns FROM human_decision_events WHERE event_id=?1",[id],|r| {
        Ok((r.get::<_,String>(3)?,r.get::<_,String>(4)?,HumanDecisionRow {
            event_id:r.get(0)?,account_id:r.get(1)?,instrument_id:r.get(2)?,human_action:stock_surface::HumanAction::Override,brain_intent:stock_surface::BrainIntent::Hold,divergence:r.get(5)?,qty_raw:r.get(6)?,qty_scale:r.get(7)?,price_raw:r.get(8)?,price_scale:r.get(9)?,scenario_id:r.get(10)?,scenario_revision:r.get(11)?,brain_context_json:r.get(12)?,note:r.get(13)?,occurred_at_ns:r.get(14)?,ingested_at_ns:r.get(15)?,
        }))
    }).optional()?;
    row.map(|(action, intent, mut row)| {
        row.human_action = stock_surface::HumanAction::from_code(&action).map_err(invalid)?;
        row.brain_intent = stock_surface::BrainIntent::from_code(&intent).map_err(invalid)?;
        HumanDecisionEvent::from_row(row).map_err(invalid)
    })
    .transpose()
}

/// Console/API request excludes actor_auth: only the OS boundary creates it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanSubmission {
    pub account: AccountId,
    pub command: HumanCommand,
    pub approval: RiskApproval,
}

/// The `IMP-60` §4 evidence a manual release (`KILL_RELEASE`,
/// `RESUME_NEW_RISK`) carries, all stated at `at_ns` — also the command's
/// issue time — by both doors that send one (the desk's command route and
/// `stockctl release|resume`):
///
/// * `state_refresh` — the operator's read of the target's control revision,
///   `revision`;
/// * `expected_revision` — that same revision;
/// * `confirm` — the operator's confirmation, by the command's actor;
/// * `approval` — the operator's own approval of this command (id =
///   `<command id>-approval`, approver = the actor): one operator, so this is
///   not dual control, and the id says so;
/// * `actor_auth` is not set here — `stock-human` attaches it from the OS.
///
/// The ledger binds all of them to the command (same actor, same revision,
/// none after the dispatch instant, the refresh and the confirmation not
/// before the command was issued) and refuses a release whose revision moved.
/// The refresh is a read the caller made: `stockctl` reads the revision
/// ([`read_control_revision`]) and refuses to send when it is not the one the
/// operator stated.
///
/// # Errors
///
/// A field the `stock-surface` kernel refuses.
pub fn release_evidence(
    id: &CommandId,
    actor: &ActorId,
    revision: u64,
    at_ns: i64,
) -> std::result::Result<RiskApproval, stock_surface::SurfaceError> {
    Ok(RiskApproval::none()
        .with_state_refresh(StateRefresh::new(revision, at_ns)?)
        .with_expected_revision(revision)
        .with_confirm(ExplicitConfirm::new(actor.clone(), at_ns)?)
        .with_approval(ApprovalEvent::new(
            ApprovalId::new(format!("{}-approval", id.as_str()))?,
            actor.clone(),
            at_ns,
        )?))
}

/// The control revision of `account` as the runtime's own rows state it in
/// `runtime_db` — the state refresh a release names ([`release_evidence`]) —
/// read only, through the reader every new-risk gate uses
/// (`service::durable::control`): `Ok(0)` when nobody ever put a control on
/// the account. Nothing is created or written.
///
/// # Errors
///
/// The database does not open, or its control rows do not read (missing,
/// contradicting each other or their receipt) — a release must not be sent
/// against a state nobody could read.
pub fn read_control_revision(runtime_db: &Path, account: &str) -> std::result::Result<u64, String> {
    if !runtime_db.is_file() {
        return Err(format!("{} does not exist", runtime_db.display()));
    }
    let conn = Connection::open_with_flags(runtime_db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("{}: {error}", runtime_db.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(|error| error.to_string())?;
    conn.pragma_update(None, "query_only", true)
        .map_err(|error| error.to_string())?;
    crate::service::durable::control::account_control(&conn, account)
        .map(|control| control.map_or(0, |control| control.revision))
        .map_err(|error| format!("the control rows of {account} do not read: {error}"))
}

// ── recovery: every pending command is settled on its own ─────────────────────

/// One request/response exchange with the runtime's human pipe. `Err` means
/// the exchange produced no answer (pipe unavailable, timeout, bad frame): the
/// command it carried stays where the ledger has it.
pub trait HumanTransport {
    fn exchange(&mut self, message: &HumanMessage) -> Result<HumanResponse>;
}

/// Where one pending command stands after [`settle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settled {
    /// APPLIED or REJECTED in the ledger (possibly already before this run).
    Terminal,
    /// Still RECEIVED/DISPATCHED: the runtime gave no answer or could not
    /// evaluate it now. The next console run tries again; nothing else waits.
    Retry(String),
    /// Taken in under another OS principal; only that principal may resend it.
    Foreign,
}

/// Settles one RECEIVED/DISPATCHED command against the runtime.
///
/// * RECEIVED past its TTL: expired here by the kernel's own dispatch check,
///   without contacting the runtime (a command nobody handed on cannot have
///   been acted on).
/// * RECEIVED: the runtime's current revision, then DISPATCHED, then applied.
/// * DISPATCHED: resent verbatim, even past its TTL — the runtime's receipt
///   says whether it acted before the TTL ran out.
/// * A terminal refusal (the runtime holds no receipt and will not take it)
///   ends the command REJECTED with the runtime's reason.
/// * Anything else (no answer, a runtime that cannot evaluate now) is
///   [`Settled::Retry`].
///
/// `Err` is reserved for the ledger itself — a `human.sqlite` read or write
/// that failed or contradicted its journal — and is the only outcome after
/// which a caller must stop.
pub fn settle(
    store: &mut HumanStore,
    id: &CommandId,
    principal: &str,
    runtime: &mut impl HumanTransport,
    clock: &mut impl FnMut() -> Result<i64>,
) -> Result<Settled> {
    let request = store
        .request(id)?
        .ok_or(HostError::Contract("missing durable command"))?;
    if request
        .evidence
        .actor_auth()
        .is_none_or(|auth| auth.principal() != principal)
    {
        return Ok(Settled::Foreign);
    }
    let state = store
        .record(id)?
        .ok_or(HostError::Contract("missing record"))?
        .state();
    let now = clock()?;
    store.renew(now)?;
    let dispatched = match state {
        State::Applied | State::Rejected => return Ok(Settled::Terminal),
        State::Dispatched => request,
        State::Received if now > request.command.expires_at_ns() => {
            // The kernel's dispatch refuses an expired command before it looks
            // at any revision, so the revision passed is the command's own and
            // nothing about the runtime is recorded or invented.
            let revision = request.command.expected_revision();
            if store.prepare(id, now, revision)?.is_some() {
                return Err(HostError::Contract(
                    "an expired command was dispatched instead of expired",
                ));
            }
            return Ok(Settled::Terminal);
        }
        State::Received => {
            let revision = match runtime.exchange(&HumanMessage::Inspect { request }) {
                Ok(HumanResponse::Revision { revision }) => revision,
                Ok(response) => return refused(store, id, response, clock),
                Err(error) => return Ok(Settled::Retry(error.to_string())),
            };
            match store.prepare(id, clock()?, revision)? {
                Some(request) => request,
                // Expired or stale at the handoff: REJECTED by the kernel.
                None => return Ok(Settled::Terminal),
            }
        }
    };
    match runtime.exchange(&HumanMessage::Apply {
        request: dispatched,
    }) {
        Ok(HumanResponse::Receipt { receipt }) => {
            store.finish(&receipt)?;
            Ok(Settled::Terminal)
        }
        Ok(response) => refused(store, id, response, clock),
        Err(error) => Ok(Settled::Retry(error.to_string())),
    }
}

fn refused(
    store: &mut HumanStore,
    id: &CommandId,
    response: HumanResponse,
    clock: &mut impl FnMut() -> Result<i64>,
) -> Result<Settled> {
    match response {
        HumanResponse::Refused {
            reason,
            terminal: true,
        } => {
            let detail = reason.unwrap_or_else(|| "runtime refused the command".to_owned());
            store.refuse(id, &detail, clock()?)?;
            Ok(Settled::Terminal)
        }
        HumanResponse::Refused { reason, .. } => {
            Ok(Settled::Retry(reason.unwrap_or_else(|| {
                "runtime could not evaluate the command now".to_owned()
            })))
        }
        _ => Ok(Settled::Retry(
            "the runtime answered with a response of another kind".to_owned(),
        )),
    }
}

/// A `human.sqlite` failure met during recovery and the command it was met on
/// (`None`: the pending list itself).
pub type LedgerFailure = (Option<CommandId>, HostError);

/// Settles every pending command once, oldest first, each on its own: one
/// command the runtime refuses or cannot reach is recorded or left for the
/// next run, and the rest are still settled.
///
/// # Errors
///
/// The ledger failure of the first command whose settlement hit one, with that
/// command's id (`None` when the pending list itself could not be read) — the
/// only case in which a caller must not go on.
pub fn recover_pending(
    store: &mut HumanStore,
    principal: &str,
    runtime: &mut impl HumanTransport,
    clock: &mut impl FnMut() -> Result<i64>,
) -> std::result::Result<Vec<(CommandId, Settled)>, LedgerFailure> {
    let mut outcomes: Vec<(CommandId, Settled)> = Vec::new();
    loop {
        let next: Vec<CommandId> = store
            .pending()
            .map_err(|error| (None, error))?
            .into_iter()
            .filter(|id| outcomes.iter().all(|(done, _)| done != id))
            .collect();
        if next.is_empty() {
            return Ok(outcomes);
        }
        for id in next {
            match settle(store, &id, principal, runtime, clock) {
                Ok(settled) => outcomes.push((id, settled)),
                Err(error) => return Err((Some(id), error)),
            }
        }
    }
}
