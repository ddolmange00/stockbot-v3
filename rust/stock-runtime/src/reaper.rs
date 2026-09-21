//! The orphan reaper's decision rule (`plan/impl/IMP-60-HUMAN-OPS.md` §11,
//! `plan/OPS.md` OPS-17).
//!
//! §11 is two sentences, and both are structural here:
//!
//! > supervisor 가 관리하는 child 만 종료. 무조건 python/node kill 금지.
//!
//! There is no process name in this module. [`ChildRecord`] carries §11's six
//! metadata axes — owner service, pid, start time, lease id, heartbeat, command
//! hash — and nothing else, so "kill every `python.exe`" cannot be expressed:
//! the decision function has no axis to express it with. A developer-machine
//! sweep that kills by image name is exactly what OPS-17 says is *not*
//! production.
//!
//! > lease expiry + parent gone + ownership 일치할 때만 reap.
//!
//! [`decide`] returns [`ReapDecision::Reap`] for one combination of three facts
//! and [`ReapDecision::Keep`] with a named reason for the other seven
//! (`IMP-60` Acceptance "orphan reaper ownership test").
//!
//! # Lease vocabulary
//!
//! The lease is `stock-domain`'s writer lease seen from the supervisor's side:
//! the same `_ns` axes, the same TTL default
//! ([`stock_domain::sqlite::LEASE_TTL_NS`], 30.000s) and the same inclusive
//! boundary — an age of exactly the TTL is **still held**, only a strictly
//! greater age has expired
//! (`stock_domain::sqlite::LeasePolicy::is_live`). A heartbeat in the future is
//! a clock incident rather than a negative age, and this module answers it with
//! [`KeepReason::ClockIncident`]: a supervisor that cannot trust the clock must
//! not use that clock to justify killing a process.
//!
//! # PID reuse
//!
//! [`decide`] judges a *record*. Matching that record against the process the
//! executable is about to signal is [`ChildRecord::matches_observed`], and it
//! compares pid **and** start time, because a pid alone is reused by the OS and
//! a stale record plus a reused pid is how a reaper kills an innocent process.
//!
//! Purity: no clock, no process API, no I/O, no floating point.

use crate::error::RuntimeError;
use crate::lifecycle::ServiceKind;

/// The six axes of §11's child metadata, as they are serialized.
///
/// Exported so a golden can assert the record is exactly this list — the
/// guarantee being that no name-, image- or command-line-shaped axis exists for
/// a reaper to judge by.
pub const CHILD_RECORD_AXES: [&str; 6] = [
    "owner_service",
    "pid",
    "start_time_ns",
    "lease_id",
    "heartbeat_ns",
    "command_hash",
];

/// Rejects a blank or whitespace-only value.
fn non_blank(field: &str, value: String) -> Result<String, RuntimeError> {
    if value.trim().is_empty() {
        return Err(RuntimeError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Rejects a negative instant.
fn unix_ns(field: &str, value: i64) -> Result<i64, RuntimeError> {
    if value < 0 {
        return Err(RuntimeError::invalid(
            field,
            "must be a unix instant at or after the epoch",
        ));
    }
    Ok(value)
}

/// An operating-system process id.
///
/// `0` is refused: on Windows it is the System Idle Process and on POSIX it
/// names a process group rather than a process, so a record carrying it is a
/// record that cannot be matched to anything the supervisor started.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "u32")]
pub struct Pid(u32);

impl Pid {
    /// Rejects pid `0`.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for `0`.
    pub fn new(pid: u32) -> Result<Pid, RuntimeError> {
        if pid == 0 {
            return Err(RuntimeError::invalid("ChildRecord.pid", "must not be zero"));
        }
        Ok(Pid(pid))
    }

    /// The validated pid.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for Pid {
    type Error = RuntimeError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Pid::new(value)
    }
}

impl core::fmt::Display for Pid {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Identity of the lease a child holds.
///
/// The supervisor issues it; this module only compares ages against it. A blank
/// id is refused because an unnamed lease cannot be revoked, renewed or audited.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct LeaseId(String);

impl LeaseId {
    /// Rejects a blank id.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a blank id.
    pub fn new(value: impl Into<String>) -> Result<LeaseId, RuntimeError> {
        Ok(LeaseId(non_blank("ChildRecord.lease_id", value.into())?))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LeaseId {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        LeaseId::new(value)
    }
}

impl core::fmt::Display for LeaseId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Digest of the command line the supervisor started the child with.
///
/// A digest and not the command line: `IMP-CODE-RULES` §9 keeps credentials out
/// of anything that can reach a log or an operator surface, and a child's
/// argument vector is exactly where a token ends up. The supervisor chooses the
/// digest function; this module compares, it does not compute.
///
/// It takes **no** part in [`decide`]. It is how an operator answers "is this
/// still the process I started?" after a config change, not a reason to kill
/// anything.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct CommandHash(String);

impl CommandHash {
    /// Rejects a blank digest.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a blank digest.
    pub fn new(value: impl Into<String>) -> Result<CommandHash, RuntimeError> {
        Ok(CommandHash(non_blank(
            "ChildRecord.command_hash",
            value.into(),
        )?))
    }

    /// The validated digest.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CommandHash {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        CommandHash::new(value)
    }
}

impl core::fmt::Display for CommandHash {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Serde form of [`ChildRecord`]. Every field is re-validated on the way in.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChildRecordWire {
    /// Which service started and owns this child.
    pub owner_service: ServiceKind,
    /// Operating-system process id.
    pub pid: u32,
    /// When the process started.
    pub start_time_ns: i64,
    /// Lease the child holds.
    pub lease_id: String,
    /// Last heartbeat the supervisor accepted from it.
    pub heartbeat_ns: i64,
    /// Digest of the command line it was started with.
    pub command_hash: String,
}

/// One child process as the supervisor knows it — §11's six metadata axes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ChildRecordWire", into = "ChildRecordWire")]
pub struct ChildRecord {
    owner_service: ServiceKind,
    pid: Pid,
    start_time_ns: i64,
    lease_id: LeaseId,
    heartbeat_ns: i64,
    command_hash: CommandHash,
}

impl ChildRecord {
    /// Builds a record.
    ///
    /// `heartbeat_ns` must not precede `start_time_ns`: a child that has not
    /// heartbeat yet is registered with its start time as its first heartbeat,
    /// which is what makes a freshly started child hold a live lease instead of
    /// an infinitely old one.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for pid `0`, a blank lease id or command
    /// hash, a negative instant, or a heartbeat before the start time.
    pub fn new(
        owner_service: ServiceKind,
        pid: Pid,
        start_time_ns: i64,
        lease_id: LeaseId,
        heartbeat_ns: i64,
        command_hash: CommandHash,
    ) -> Result<ChildRecord, RuntimeError> {
        let start_time_ns = unix_ns("ChildRecord.start_time_ns", start_time_ns)?;
        let heartbeat_ns = unix_ns("ChildRecord.heartbeat_ns", heartbeat_ns)?;
        if heartbeat_ns < start_time_ns {
            return Err(RuntimeError::invalid(
                "ChildRecord.heartbeat_ns",
                "must not be before start_time_ns",
            ));
        }
        Ok(ChildRecord {
            owner_service,
            pid,
            start_time_ns,
            lease_id,
            heartbeat_ns,
            command_hash,
        })
    }

    /// Which service started and owns this child.
    pub const fn owner_service(&self) -> ServiceKind {
        self.owner_service
    }

    /// Operating-system process id.
    pub const fn pid(&self) -> Pid {
        self.pid
    }

    /// When the process started.
    pub const fn start_time_ns(&self) -> i64 {
        self.start_time_ns
    }

    /// Lease the child holds.
    pub const fn lease_id(&self) -> &LeaseId {
        &self.lease_id
    }

    /// Last heartbeat the supervisor accepted.
    pub const fn heartbeat_ns(&self) -> i64 {
        self.heartbeat_ns
    }

    /// Digest of the command line it was started with.
    pub const fn command_hash(&self) -> &CommandHash {
        &self.command_hash
    }

    /// Records a fresh heartbeat.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ClockRegression`] when the new heartbeat precedes the one
    /// on record; [`RuntimeError::InvalidField`] for a negative instant. The
    /// record is unchanged in both cases.
    pub fn heartbeat(&mut self, at_ns: i64) -> Result<(), RuntimeError> {
        let at_ns = unix_ns("ChildRecord.heartbeat_ns", at_ns)?;
        if at_ns < self.heartbeat_ns {
            return Err(RuntimeError::ClockRegression {
                field: "ChildRecord.heartbeat_ns",
                now_ns: at_ns,
                previous_ns: self.heartbeat_ns,
            });
        }
        self.heartbeat_ns = at_ns;
        Ok(())
    }

    /// Whether the live process the executable is looking at is this record's
    /// child.
    ///
    /// Both axes, always: pids are reused, so a matching pid with a different
    /// start time is a **different process** wearing a dead child's number. This
    /// is the check that has to run between [`decide`] returning
    /// [`ReapDecision::Reap`] and any signal being sent.
    pub const fn matches_observed(&self, pid: Pid, start_time_ns: i64) -> bool {
        self.pid.get() == pid.get() && self.start_time_ns == start_time_ns
    }

    /// Age of the heartbeat at `now_ns`, refusing a clock that went backwards.
    ///
    /// Mirrors `stock_domain::sqlite::LeasePolicy::age_ns`.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ClockRegression`] when `now_ns` precedes the heartbeat;
    /// [`RuntimeError::InvalidField`] for a negative instant.
    pub fn lease_age_ns(&self, now_ns: i64) -> Result<i64, RuntimeError> {
        let now_ns = unix_ns("reaper.now_ns", now_ns)?;
        if now_ns < self.heartbeat_ns {
            return Err(RuntimeError::ClockRegression {
                field: "ChildRecord.heartbeat_ns",
                now_ns,
                previous_ns: self.heartbeat_ns,
            });
        }
        Ok(now_ns - self.heartbeat_ns)
    }
}

impl TryFrom<ChildRecordWire> for ChildRecord {
    type Error = RuntimeError;

    /// # Errors
    ///
    /// Everything [`ChildRecord::new`] refuses.
    fn try_from(wire: ChildRecordWire) -> Result<Self, Self::Error> {
        ChildRecord::new(
            wire.owner_service,
            Pid::new(wire.pid)?,
            wire.start_time_ns,
            LeaseId::new(wire.lease_id)?,
            wire.heartbeat_ns,
            CommandHash::new(wire.command_hash)?,
        )
    }
}

impl From<ChildRecord> for ChildRecordWire {
    fn from(record: ChildRecord) -> Self {
        ChildRecordWire {
            owner_service: record.owner_service,
            pid: record.pid.get(),
            start_time_ns: record.start_time_ns,
            lease_id: record.lease_id.as_str().to_string(),
            heartbeat_ns: record.heartbeat_ns,
            command_hash: record.command_hash.as_str().to_string(),
        }
    }
}

/// Why a child was **not** reaped.
///
/// One reason rather than a list, reported in a fixed precedence:
///
/// 1. [`KeepReason::ClockIncident`] — the clock cannot be used to judge
///    anything, so nothing else is even evaluated;
/// 2. [`KeepReason::NotOwned`] — the child is not this supervisor's to judge
///    (§11's "supervisor 가 관리하는 child 만 종료");
/// 3. [`KeepReason::ParentAlive`] — it is not an orphan;
/// 4. [`KeepReason::LeaseLive`] — it still holds its lease.
///
/// The order is from "we must not act" to "there is nothing to act on", so the
/// reported reason is always the strongest objection.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum KeepReason {
    /// An axis of the record is in the future relative to `now_ns`.
    ///
    /// `IN-0014` P0-6 calls this a clock-health failure; `stock-domain` calls a
    /// future heartbeat a clock incident. Either way it is never evidence for a
    /// takeover — or for a kill.
    #[serde(rename = "CLOCK_INCIDENT")]
    ClockIncident {
        /// How far the heartbeat is ahead of `now_ns`, in nanoseconds.
        ahead_ns: i64,
    },
    /// The record names another service as the owner.
    #[serde(rename = "NOT_OWNED")]
    NotOwned {
        /// Owner on the record.
        owner: ServiceKind,
        /// Supervisor that asked.
        supervisor: ServiceKind,
    },
    /// The parent is still running, so the child is not an orphan.
    #[serde(rename = "PARENT_ALIVE")]
    ParentAlive,
    /// The lease has not expired.
    #[serde(rename = "LEASE_LIVE")]
    LeaseLive {
        /// Age of the heartbeat.
        age_ns: i64,
        /// TTL it was compared against.
        ttl_ns: i64,
    },
}

impl KeepReason {
    /// Stable contract string.
    pub const fn code(&self) -> &'static str {
        match self {
            KeepReason::ClockIncident { .. } => "CLOCK_INCIDENT",
            KeepReason::NotOwned { .. } => "NOT_OWNED",
            KeepReason::ParentAlive => "PARENT_ALIVE",
            KeepReason::LeaseLive { .. } => "LEASE_LIVE",
        }
    }
}

impl core::fmt::Display for KeepReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What the reaper decided about one child.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ReapDecision {
    /// All three §11 conditions hold. The executable must still confirm
    /// identity with [`ChildRecord::matches_observed`] before signalling.
    #[serde(rename = "REAP")]
    Reap,
    /// At least one condition does not hold, and this is the strongest
    /// objection.
    #[serde(rename = "KEEP")]
    Keep(KeepReason),
}

impl ReapDecision {
    /// Whether the child may be reaped.
    pub const fn is_reap(&self) -> bool {
        matches!(self, ReapDecision::Reap)
    }

    /// The reason a child is kept, if it is.
    pub const fn keep_reason(&self) -> Option<&KeepReason> {
        match self {
            ReapDecision::Reap => None,
            ReapDecision::Keep(reason) => Some(reason),
        }
    }
}

/// §11's rule: reap **only** when the lease has expired, the parent is gone and
/// the ownership matches.
///
/// All three, or the child is kept with the reason named. There is no fourth
/// condition, no process name, no "it looks like a stray interpreter" — the
/// three facts arrive as arguments, and two of them
/// (`parent_alive`, `now_ns`) are things only the executable can observe.
///
/// The heartbeat is the only axis a clock incident is read from:
/// [`ChildRecord::new`] refuses a heartbeat that precedes the start time, so a
/// start time ahead of `now_ns` carries a heartbeat ahead of it as well.
///
/// The TTL boundary is inclusive, matching
/// `stock_domain::sqlite::LeasePolicy::is_live`: an age of exactly `lease_ttl_ns`
/// is still held, and only a strictly greater age is expired.
///
/// # Errors
///
/// [`RuntimeError::InvalidField`] for a negative `now_ns` or a `lease_ttl_ns`
/// that is not positive — a non-positive TTL would expire every lease the
/// instant it was issued, turning the reaper into the unconditional kill §11
/// forbids.
pub fn decide(
    child: &ChildRecord,
    supervisor_owner: ServiceKind,
    parent_alive: bool,
    now_ns: i64,
    lease_ttl_ns: i64,
) -> Result<ReapDecision, RuntimeError> {
    let now_ns = unix_ns("reaper.now_ns", now_ns)?;
    if lease_ttl_ns <= 0 {
        return Err(RuntimeError::invalid(
            "reaper.lease_ttl_ns",
            "must be greater than zero",
        ));
    }
    if child.heartbeat_ns() > now_ns {
        return Ok(ReapDecision::Keep(KeepReason::ClockIncident {
            ahead_ns: child.heartbeat_ns() - now_ns,
        }));
    }
    if child.owner_service() != supervisor_owner {
        return Ok(ReapDecision::Keep(KeepReason::NotOwned {
            owner: child.owner_service(),
            supervisor: supervisor_owner,
        }));
    }
    if parent_alive {
        return Ok(ReapDecision::Keep(KeepReason::ParentAlive));
    }
    let age_ns = now_ns - child.heartbeat_ns();
    if age_ns <= lease_ttl_ns {
        return Ok(ReapDecision::Keep(KeepReason::LeaseLive {
            age_ns,
            ttl_ns: lease_ttl_ns,
        }));
    }
    Ok(ReapDecision::Reap)
}
