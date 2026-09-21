//! Service lifecycle: readiness, degradation and graceful shutdown
//! (`plan/impl/IMP-60-HUMAN-OPS.md` §8~§10, `aibrain/intake/IN-0041.md`,
//! `plan/OPS.md` OPS-17).
//!
//! §9 states the rule this module exists to make structural:
//!
//! > "프로세스 떴음"을 Ready로 간주 금지.
//!
//! So [`ServiceFsm`] has no "mark ready" call. The only way into
//! [`ServiceState::Ready`] is [`ServiceFsm::observe`] finding a *statement with
//! evidence* for every condition its [`ServiceKind`] requires — five for the
//! runtime, four for execd (§8). Statements may arrive in any order, and until
//! the last one lands the service is [`ServiceState::Recovering`], which is what
//! `IMP-60`'s "service start random order no premature Ready" acceptance asks
//! for.
//!
//! A condition is not a `bool`. [`ConditionStatement`] carries what was
//! observed, the evidence it can be checked against and when it was observed, so
//! "state recovered" is an assertion somebody can audit rather than a flag
//! somebody set. Losing a condition after readiness produces
//! [`ServiceState::Degraded`] **with the list of what was lost**, never a silent
//! stay at `Ready`.
//!
//! Shutdown is §10's fixed sequence, in [`ShutdownPlan`]. Steps complete in
//! order — no skipping, no repeating, no going back — and the two that matter
//! are guarded by the outstanding work itself:
//!
//! * the step that clears pending broker work cannot be *completed* while
//!   pending orders remain, and
//! * `ReleaseLease` is refused while any pending order or capital reservation is
//!   outstanding (`IMP-60` "graceful shutdown pending order safety", OPS-17
//!   "graceful shutdown 이 pending order/capital reservation 을 깨뜨리지 않음").
//!
//! [`ServiceState::Stopped`] is therefore reachable only after the lease has
//! been released, because `Stop` is the step after `ReleaseLease` in every plan.
//!
//! Purity: no clock, no I/O, no process API, no floating point. `now_ns` is an
//! argument, and an instant that runs backwards is
//! [`RuntimeError::ClockRegression`] rather than a negative duration — the rule
//! `stock_domain::sqlite::LeasePolicy::age_ns` already applies to the writer
//! lease this module releases.

use std::collections::BTreeMap;

use stock_domain::sqlite::WriterId;

use crate::alert::EvidenceRef;
use crate::error::RuntimeError;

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

/// The three services of `IMP-60` §1.
///
/// The contract strings are `stock_domain::sqlite::WriterId`'s, because a
/// service and the writer lease it holds are the same identity seen from two
/// sides: `stock-runtime.exe` is the process that owns `runtime.sqlite`'s lease.
/// [`ServiceKind::writer_id`] is the conversion, and it exists so the lease this
/// module's shutdown sequence releases is provably the one `stock-domain`
/// fences writes with, rather than a second spelling of the same name.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ServiceKind {
    /// `stock-runtime.exe` — the decision engine.
    #[serde(rename = "STOCK_RUNTIME")]
    Runtime,
    /// `stock-execd.exe` — the only process that writes to the broker.
    #[serde(rename = "STOCK_EXECD")]
    Execd,
    /// `stock-surface.exe` — the human read model. No broker client (§2).
    #[serde(rename = "STOCK_SURFACE")]
    Surface,
}

impl ServiceKind {
    /// Every service, in §1 order.
    pub const ALL: [ServiceKind; 3] = [
        ServiceKind::Runtime,
        ServiceKind::Execd,
        ServiceKind::Surface,
    ];

    /// Stable contract string, identical to the writer id's.
    pub const fn code(self) -> &'static str {
        match self {
            ServiceKind::Runtime => "STOCK_RUNTIME",
            ServiceKind::Execd => "STOCK_EXECD",
            ServiceKind::Surface => "STOCK_SURFACE",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no service.
    pub fn from_code(code: &str) -> Result<ServiceKind, RuntimeError> {
        ServiceKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// The writer lease this service holds.
    pub const fn writer_id(self) -> WriterId {
        match self {
            ServiceKind::Runtime => WriterId::StockRuntime,
            ServiceKind::Execd => WriterId::StockExecd,
            ServiceKind::Surface => WriterId::StockSurface,
        }
    }

    /// The conditions §8 requires before this service may be called ready.
    ///
    /// Empty for [`ServiceKind::Surface`]: §8 declares readiness for the runtime
    /// and execd only. An empty list is not "ready immediately" — see
    /// [`ServiceFsm::observe`], which refuses rather than guessing, because
    /// "프로세스 떴음을 Ready 로 간주 금지" applies hardest to the service
    /// nobody wrote conditions for.
    pub const fn required_conditions(self) -> &'static [ReadyCondition] {
        match self {
            ServiceKind::Runtime => &RUNTIME_READY_CONDITIONS,
            ServiceKind::Execd => &EXECD_READY_CONDITIONS,
            ServiceKind::Surface => &[],
        }
    }

    /// The §10 shutdown sequence for this service.
    ///
    /// | service | steps |
    /// |---|---|
    /// | runtime | stop new risk → flush durable → handoff/reconcile pending execution → release lease → stop |
    /// | execd | stop new intents → reconcile pending broker state → persist → release lease → stop |
    /// | surface | release lease → stop |
    ///
    /// §10's runtime list also names "enter Draining" between the first and
    /// second line; that is the state [`ServiceFsm::begin_drain`] moves into,
    /// not a unit of work, so it is not a step here. §10 ends execd at "release
    /// lease" and says nothing about surface; `Stop` closes every sequence
    /// because [`ServiceState::Stopped`] is a §8 state that has to be reachable,
    /// and surface releases the `human.sqlite` lease it holds
    /// ([`ServiceKind::writer_id`]) before it goes.
    pub const fn shutdown_steps(self) -> &'static [ShutdownStep] {
        match self {
            ServiceKind::Runtime => &RUNTIME_SHUTDOWN_STEPS,
            ServiceKind::Execd => &EXECD_SHUTDOWN_STEPS,
            ServiceKind::Surface => &SURFACE_SHUTDOWN_STEPS,
        }
    }
}

impl core::fmt::Display for ServiceKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The runtime's five §8 readiness conditions.
pub const RUNTIME_READY_CONDITIONS: [ReadyCondition; 5] = [
    ReadyCondition::SchemaMigrationDone,
    ReadyCondition::StateRecovered,
    ReadyCondition::CalendarLoaded,
    ReadyCondition::CommonTruthHealth,
    ReadyCondition::ExecdHandshake,
];

/// Execd's four §8 readiness conditions.
pub const EXECD_READY_CONDITIONS: [ReadyCondition; 4] = [
    ReadyCondition::CredentialHealth,
    ReadyCondition::BrokerRead,
    ReadyCondition::Reconcile,
    ReadyCondition::ExecutionModeLoaded,
];

/// The runtime's §10 shutdown sequence.
pub const RUNTIME_SHUTDOWN_STEPS: [ShutdownStep; 5] = [
    ShutdownStep::StopNewRisk,
    ShutdownStep::FlushDurable,
    ShutdownStep::HandoffPendingExecution,
    ShutdownStep::ReleaseLease,
    ShutdownStep::Stop,
];

/// Execd's §10 shutdown sequence.
pub const EXECD_SHUTDOWN_STEPS: [ShutdownStep; 5] = [
    ShutdownStep::StopNewIntents,
    ShutdownStep::ReconcilePendingBroker,
    ShutdownStep::PersistState,
    ShutdownStep::ReleaseLease,
    ShutdownStep::Stop,
];

/// Surface's shutdown sequence: release the lease it holds, then stop.
pub const SURFACE_SHUTDOWN_STEPS: [ShutdownStep; 2] =
    [ShutdownStep::ReleaseLease, ShutdownStep::Stop];

/// One thing that must be true before a service is ready (§8).
///
/// Nine conditions, five belonging to the runtime and four to execd. They are
/// one enum rather than two because [`ReadyEvidence`] has to be able to refuse a
/// statement made about the wrong service — an execd `BROKER_READ` statement
/// recorded against the runtime would be a readiness the runtime never checked.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ReadyCondition {
    /// Runtime: every schema migration has been applied
    /// (`PRAGMA user_version` at the build's expected generation).
    #[serde(rename = "SCHEMA_MIGRATION_DONE")]
    SchemaMigrationDone,
    /// Runtime: durable state has been replayed and is consistent.
    #[serde(rename = "STATE_RECOVERED")]
    StateRecovered,
    /// Runtime: the trading calendar revision in force has been loaded.
    #[serde(rename = "CALENDAR_LOADED")]
    CalendarLoaded,
    /// Runtime: the common truth every decision reads is healthy.
    #[serde(rename = "COMMON_TRUTH_HEALTH")]
    CommonTruthHealth,
    /// Runtime: execd answered the handshake.
    #[serde(rename = "EXECD_HANDSHAKE")]
    ExecdHandshake,
    /// Execd: broker credentials are present and valid.
    #[serde(rename = "CREDENTIAL_HEALTH")]
    CredentialHealth,
    /// Execd: a read from the broker succeeded.
    #[serde(rename = "BROKER_READ")]
    BrokerRead,
    /// Execd: reconciliation against broker truth completed.
    #[serde(rename = "RECONCILE")]
    Reconcile,
    /// Execd: the execution mode in force has been loaded.
    #[serde(rename = "EXECUTION_MODE_LOADED")]
    ExecutionModeLoaded,
}

impl ReadyCondition {
    /// Every condition, runtime's five then execd's four.
    pub const ALL: [ReadyCondition; 9] = [
        ReadyCondition::SchemaMigrationDone,
        ReadyCondition::StateRecovered,
        ReadyCondition::CalendarLoaded,
        ReadyCondition::CommonTruthHealth,
        ReadyCondition::ExecdHandshake,
        ReadyCondition::CredentialHealth,
        ReadyCondition::BrokerRead,
        ReadyCondition::Reconcile,
        ReadyCondition::ExecutionModeLoaded,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ReadyCondition::SchemaMigrationDone => "SCHEMA_MIGRATION_DONE",
            ReadyCondition::StateRecovered => "STATE_RECOVERED",
            ReadyCondition::CalendarLoaded => "CALENDAR_LOADED",
            ReadyCondition::CommonTruthHealth => "COMMON_TRUTH_HEALTH",
            ReadyCondition::ExecdHandshake => "EXECD_HANDSHAKE",
            ReadyCondition::CredentialHealth => "CREDENTIAL_HEALTH",
            ReadyCondition::BrokerRead => "BROKER_READ",
            ReadyCondition::Reconcile => "RECONCILE",
            ReadyCondition::ExecutionModeLoaded => "EXECUTION_MODE_LOADED",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no condition.
    pub fn from_code(code: &str) -> Result<ReadyCondition, RuntimeError> {
        ReadyCondition::ALL
            .into_iter()
            .find(|condition| condition.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for ReadyCondition {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The six §8 service states.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ServiceState {
    /// The process is up and has observed nothing yet.
    #[serde(rename = "STARTING")]
    Starting,
    /// Conditions are being brought up; some are already stated.
    #[serde(rename = "RECOVERING")]
    Recovering,
    /// Every required condition holds.
    #[serde(rename = "READY")]
    Ready,
    /// The service was ready and has since lost a condition.
    #[serde(rename = "DEGRADED")]
    Degraded,
    /// Shutting down along the §10 sequence.
    #[serde(rename = "DRAINING")]
    Draining,
    /// The sequence finished. The lease has been released.
    #[serde(rename = "STOPPED")]
    Stopped,
}

impl ServiceState {
    /// Every state, in §8 order.
    pub const ALL: [ServiceState; 6] = [
        ServiceState::Starting,
        ServiceState::Recovering,
        ServiceState::Ready,
        ServiceState::Degraded,
        ServiceState::Draining,
        ServiceState::Stopped,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ServiceState::Starting => "STARTING",
            ServiceState::Recovering => "RECOVERING",
            ServiceState::Ready => "READY",
            ServiceState::Degraded => "DEGRADED",
            ServiceState::Draining => "DRAINING",
            ServiceState::Stopped => "STOPPED",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no state.
    pub fn from_code(code: &str) -> Result<ServiceState, RuntimeError> {
        ServiceState::ALL
            .into_iter()
            .find(|state| state.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// Whether readiness observations still apply in this state.
    ///
    /// False once draining has begun: evidence cannot un-drain a service, and
    /// accepting a `Ready` observation mid-shutdown would put a service that has
    /// already stopped taking new risk back into the pool.
    pub const fn accepts_readiness_observation(self) -> bool {
        matches!(
            self,
            ServiceState::Starting
                | ServiceState::Recovering
                | ServiceState::Ready
                | ServiceState::Degraded
        )
    }
}

impl core::fmt::Display for ServiceState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What an observer says about one condition.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ConditionStatus {
    /// The condition holds, and the evidence says so.
    #[serde(rename = "MET")]
    Met,
    /// The condition does not hold, and the evidence says so. This is not the
    /// same as having said nothing — see [`MissingReason`].
    #[serde(rename = "NOT_MET")]
    NotMet,
}

impl ConditionStatus {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ConditionStatus::Met => "MET",
            ConditionStatus::NotMet => "NOT_MET",
        }
    }
}

impl core::fmt::Display for ConditionStatus {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Serde form of [`ConditionStatement`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionStatementWire {
    /// Which condition is being stated.
    pub condition: ReadyCondition,
    /// What the observer found.
    pub status: ConditionStatus,
    /// Where the finding can be checked.
    pub evidence: String,
    /// When it was observed.
    pub observed_at_ns: i64,
}

/// One statement about one condition: what was found, where to check it and
/// when.
///
/// The reason this is not a `bool`: a readiness flag answers "is it ready?" and
/// nothing else, while §9 forbids exactly the readiness nobody can check. A
/// statement answers "who says so, against what, and how old is that?" — which
/// is what an operator needs at 09:00 when the runtime says `RECOVERING` and the
/// answer has to be found without reading logs (`IMP-60` §5).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ConditionStatementWire", into = "ConditionStatementWire")]
pub struct ConditionStatement {
    condition: ReadyCondition,
    status: ConditionStatus,
    evidence: EvidenceRef,
    observed_at_ns: i64,
}

impl ConditionStatement {
    /// Builds a statement.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a negative instant.
    pub fn new(
        condition: ReadyCondition,
        status: ConditionStatus,
        evidence: EvidenceRef,
        observed_at_ns: i64,
    ) -> Result<ConditionStatement, RuntimeError> {
        Ok(ConditionStatement {
            condition,
            status,
            evidence,
            observed_at_ns: unix_ns("ConditionStatement.observed_at_ns", observed_at_ns)?,
        })
    }

    /// Which condition this statement is about.
    pub const fn condition(&self) -> ReadyCondition {
        self.condition
    }

    /// What the observer found.
    pub const fn status(&self) -> ConditionStatus {
        self.status
    }

    /// Where the finding can be checked.
    pub const fn evidence(&self) -> &EvidenceRef {
        &self.evidence
    }

    /// When it was observed.
    pub const fn observed_at_ns(&self) -> i64 {
        self.observed_at_ns
    }
}

impl TryFrom<ConditionStatementWire> for ConditionStatement {
    type Error = RuntimeError;

    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a blank evidence reference or a
    /// negative instant.
    fn try_from(wire: ConditionStatementWire) -> Result<Self, Self::Error> {
        ConditionStatement::new(
            wire.condition,
            wire.status,
            EvidenceRef::new(wire.evidence)?,
            wire.observed_at_ns,
        )
    }
}

impl From<ConditionStatement> for ConditionStatementWire {
    fn from(statement: ConditionStatement) -> Self {
        ConditionStatementWire {
            condition: statement.condition,
            status: statement.status,
            evidence: statement.evidence.as_str().to_string(),
            observed_at_ns: statement.observed_at_ns,
        }
    }
}

/// Why a required condition is not counted as holding.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MissingReason {
    /// Nobody has said anything about it yet.
    ///
    /// Distinct from [`MissingReason::Refuted`] on purpose: "not checked" and
    /// "checked and false" are different operational situations, and collapsing
    /// them is how a service that was never wired to a calendar looks like a
    /// service whose calendar is stale.
    #[serde(rename = "NO_STATEMENT")]
    NoStatement,
    /// An observer stated it does not hold.
    #[serde(rename = "REFUTED")]
    Refuted,
}

impl MissingReason {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            MissingReason::NoStatement => "NO_STATEMENT",
            MissingReason::Refuted => "REFUTED",
        }
    }
}

impl core::fmt::Display for MissingReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One required condition that does not hold, and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MissingCondition {
    /// The condition.
    pub condition: ReadyCondition,
    /// Whether it was never stated or stated false.
    pub reason: MissingReason,
    /// The refuting statement's evidence, when there is one.
    pub evidence: Option<EvidenceRef>,
}

/// Every readiness statement gathered for one service.
///
/// Order of arrival is irrelevant — the map is keyed by condition and readiness
/// is decided by what the set contains, which is what makes `IMP-60`'s "service
/// start random order no premature Ready" true by construction rather than by
/// careful sequencing in the supervisor.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadyEvidence {
    kind: ServiceKind,
    statements: BTreeMap<ReadyCondition, ConditionStatement>,
}

impl ReadyEvidence {
    /// An empty set for one service.
    pub fn new(kind: ServiceKind) -> ReadyEvidence {
        ReadyEvidence {
            kind,
            statements: BTreeMap::new(),
        }
    }

    /// Which service these statements are about.
    pub const fn kind(&self) -> ServiceKind {
        self.kind
    }

    /// Records a statement, replacing any earlier one about the same condition.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ConditionNotRequired`] when the condition is not one this
    /// service kind has (§8 assigns each condition to exactly one service);
    /// [`RuntimeError::ClockRegression`] when an older observation would replace
    /// a newer one — a stale reading must not overwrite a fresh one just because
    /// it arrived late. The set is unchanged in both cases.
    pub fn record(&mut self, statement: ConditionStatement) -> Result<(), RuntimeError> {
        if !self
            .kind
            .required_conditions()
            .contains(&statement.condition())
        {
            return Err(RuntimeError::ConditionNotRequired {
                kind: self.kind.code(),
                condition: statement.condition().code(),
            });
        }
        if let Some(previous) = self.statements.get(&statement.condition())
            && statement.observed_at_ns() < previous.observed_at_ns()
        {
            return Err(RuntimeError::ClockRegression {
                field: "ConditionStatement.observed_at_ns",
                now_ns: statement.observed_at_ns(),
                previous_ns: previous.observed_at_ns(),
            });
        }
        self.statements.insert(statement.condition(), statement);
        Ok(())
    }

    /// The statement about one condition, if any.
    pub fn statement(&self, condition: ReadyCondition) -> Option<&ConditionStatement> {
        self.statements.get(&condition)
    }

    /// Every statement, in condition order.
    pub fn statements(&self) -> impl Iterator<Item = &ConditionStatement> {
        self.statements.values()
    }

    /// How many statements have been recorded.
    pub fn len(&self) -> usize {
        self.statements.len()
    }

    /// Whether nothing has been stated yet.
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }

    /// The required conditions that do not hold, in condition order.
    pub fn missing(&self) -> Vec<MissingCondition> {
        self.kind
            .required_conditions()
            .iter()
            .filter_map(|condition| match self.statements.get(condition) {
                None => Some(MissingCondition {
                    condition: *condition,
                    reason: MissingReason::NoStatement,
                    evidence: None,
                }),
                Some(statement) if statement.status() == ConditionStatus::NotMet => {
                    Some(MissingCondition {
                        condition: *condition,
                        reason: MissingReason::Refuted,
                        evidence: Some(statement.evidence().clone()),
                    })
                }
                Some(_) => None,
            })
            .collect()
    }
}

/// The result of one [`ServiceFsm::observe`] call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecycleStep {
    /// State in force after the observation.
    pub state: ServiceState,
    /// State before it.
    pub previous: ServiceState,
    /// Required conditions that do not hold, in condition order. Empty exactly
    /// when `state == Ready`.
    pub missing: Vec<MissingCondition>,
}

impl LifecycleStep {
    /// Whether this observation moved the service.
    pub const fn changed(&self) -> bool {
        !matches!(
            (self.previous, self.state),
            (ServiceState::Starting, ServiceState::Starting)
                | (ServiceState::Recovering, ServiceState::Recovering)
                | (ServiceState::Ready, ServiceState::Ready)
                | (ServiceState::Degraded, ServiceState::Degraded)
        )
    }
}

/// One step of the §10 shutdown sequence.
///
/// Which steps a service has is [`ServiceKind::shutdown_steps`]; the enum is
/// shared so the plan can name a step that belongs to another service in a
/// refusal ("expected `RECONCILE_PENDING_BROKER`, attempted `RELEASE_LEASE`")
/// instead of an index.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum ShutdownStep {
    /// Runtime: stop authorizing new risk.
    #[serde(rename = "STOP_NEW_RISK")]
    StopNewRisk,
    /// Execd: stop accepting new order intents.
    #[serde(rename = "STOP_NEW_INTENTS")]
    StopNewIntents,
    /// Runtime: flush durable transitions.
    #[serde(rename = "FLUSH_DURABLE")]
    FlushDurable,
    /// Runtime: hand off / reconcile pending execution.
    #[serde(rename = "HANDOFF_PENDING_EXECUTION")]
    HandoffPendingExecution,
    /// Execd: reconcile pending broker state.
    #[serde(rename = "RECONCILE_PENDING_BROKER")]
    ReconcilePendingBroker,
    /// Execd: persist.
    #[serde(rename = "PERSIST_STATE")]
    PersistState,
    /// Release the writer lease.
    #[serde(rename = "RELEASE_LEASE")]
    ReleaseLease,
    /// Stop. Only reachable after the lease is released.
    #[serde(rename = "STOP")]
    Stop,
}

impl ShutdownStep {
    /// Every step, in declaration order.
    pub const ALL: [ShutdownStep; 8] = [
        ShutdownStep::StopNewRisk,
        ShutdownStep::StopNewIntents,
        ShutdownStep::FlushDurable,
        ShutdownStep::HandoffPendingExecution,
        ShutdownStep::ReconcilePendingBroker,
        ShutdownStep::PersistState,
        ShutdownStep::ReleaseLease,
        ShutdownStep::Stop,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ShutdownStep::StopNewRisk => "STOP_NEW_RISK",
            ShutdownStep::StopNewIntents => "STOP_NEW_INTENTS",
            ShutdownStep::FlushDurable => "FLUSH_DURABLE",
            ShutdownStep::HandoffPendingExecution => "HANDOFF_PENDING_EXECUTION",
            ShutdownStep::ReconcilePendingBroker => "RECONCILE_PENDING_BROKER",
            ShutdownStep::PersistState => "PERSIST_STATE",
            ShutdownStep::ReleaseLease => "RELEASE_LEASE",
            ShutdownStep::Stop => "STOP",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no step.
    pub fn from_code(code: &str) -> Result<ShutdownStep, RuntimeError> {
        ShutdownStep::ALL
            .into_iter()
            .find(|step| step.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// Whether this is the step that clears pending broker work.
    ///
    /// Completing it while orders are still pending would be a claim the
    /// handoff/reconcile finished when it did not, which is precisely the
    /// failure "graceful shutdown pending order safety" names.
    pub const fn clears_pending_orders(self) -> bool {
        matches!(
            self,
            ShutdownStep::HandoffPendingExecution | ShutdownStep::ReconcilePendingBroker
        )
    }
}

impl core::fmt::Display for ShutdownStep {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What is still outstanding at the moment a shutdown step is completed.
///
/// Supplied by the caller for the same reason `PressureInput` is: this kernel
/// cannot count open orders, and answering "zero" for an unknown count would be
/// the "missing data ⇒ healthy" downgrade `IMP-CODE-RULES` §12 forbids.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingWork {
    /// Orders that are live at the broker or awaiting an answer from it.
    pub pending_orders: u32,
    /// Capital reservations that have not been released or deployed.
    pub capital_reservations: u32,
}

impl PendingWork {
    /// Nothing outstanding.
    pub const NONE: PendingWork = PendingWork {
        pending_orders: 0,
        capital_reservations: 0,
    };

    /// Builds an observation.
    pub const fn new(pending_orders: u32, capital_reservations: u32) -> PendingWork {
        PendingWork {
            pending_orders,
            capital_reservations,
        }
    }

    /// Whether both counts are zero.
    pub const fn is_clear(self) -> bool {
        self.pending_orders == 0 && self.capital_reservations == 0
    }
}

/// How far along the §10 sequence a shutdown is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShutdownProgress {
    /// The step just completed.
    pub completed: ShutdownStep,
    /// The next step, or `None` when the sequence is finished.
    pub next: Option<ShutdownStep>,
    /// How many steps remain after this one.
    pub remaining: usize,
}

/// The §10 shutdown sequence of one service, and how far it has run.
///
/// Steps are fixed at construction from [`ServiceKind::shutdown_steps`] and
/// complete strictly in order. There is no "skip", no "redo" and no "back":
/// [`ShutdownPlan::complete`] compares the attempted step against the one step
/// that is next, so skipping ahead and repeating a finished step are the same
/// refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShutdownPlan {
    kind: ServiceKind,
    steps: &'static [ShutdownStep],
    completed: usize,
    started_at_ns: i64,
    last_step_at_ns: i64,
}

impl ShutdownPlan {
    /// The plan for one service, with nothing completed yet.
    fn new(kind: ServiceKind, now_ns: i64) -> ShutdownPlan {
        ShutdownPlan {
            kind,
            steps: kind.shutdown_steps(),
            completed: 0,
            started_at_ns: now_ns,
            last_step_at_ns: now_ns,
        }
    }

    /// Which service this plan belongs to.
    pub const fn kind(&self) -> ServiceKind {
        self.kind
    }

    /// Every step of the sequence, in order.
    pub const fn steps(&self) -> &'static [ShutdownStep] {
        self.steps
    }

    /// Steps completed so far, in order.
    pub fn completed_steps(&self) -> &[ShutdownStep] {
        &self.steps[..self.completed]
    }

    /// The step that must be completed next, or `None` when finished.
    pub fn next_step(&self) -> Option<ShutdownStep> {
        self.steps.get(self.completed).copied()
    }

    /// Steps not yet completed, in order.
    pub fn remaining_steps(&self) -> &[ShutdownStep] {
        &self.steps[self.completed..]
    }

    /// Whether every step has completed.
    pub const fn is_finished(&self) -> bool {
        self.completed == self.steps.len()
    }

    /// When the drain began.
    pub const fn started_at_ns(&self) -> i64 {
        self.started_at_ns
    }

    /// When the last step completed.
    pub const fn last_step_at_ns(&self) -> i64 {
        self.last_step_at_ns
    }

    /// Completes the next step.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ShutdownOrder`] when `step` is not the next one — which
    /// covers skipping ahead, repeating a completed step and completing
    /// anything after the sequence is finished;
    /// [`RuntimeError::PendingWork`] when a step that must clear pending broker
    /// work is completed with orders still outstanding, or when
    /// [`ShutdownStep::ReleaseLease`] is attempted with any pending order or
    /// capital reservation outstanding; [`RuntimeError::ClockRegression`] for an
    /// instant before the previous step; [`RuntimeError::InvalidField`] for a
    /// negative instant. The plan is unchanged in every case.
    pub fn complete(
        &mut self,
        step: ShutdownStep,
        outstanding: PendingWork,
        now_ns: i64,
    ) -> Result<ShutdownProgress, RuntimeError> {
        let now_ns = unix_ns("ShutdownPlan.last_step_at_ns", now_ns)?;
        let Some(expected) = self.next_step() else {
            return Err(RuntimeError::ShutdownOrder {
                expected: "NONE",
                attempted: step.code(),
            });
        };
        if step != expected {
            return Err(RuntimeError::ShutdownOrder {
                expected: expected.code(),
                attempted: step.code(),
            });
        }
        if step.clears_pending_orders() && outstanding.pending_orders > 0 {
            return Err(RuntimeError::PendingWork {
                step: step.code(),
                pending_orders: outstanding.pending_orders,
                capital_reservations: outstanding.capital_reservations,
            });
        }
        if step == ShutdownStep::ReleaseLease && !outstanding.is_clear() {
            return Err(RuntimeError::PendingWork {
                step: step.code(),
                pending_orders: outstanding.pending_orders,
                capital_reservations: outstanding.capital_reservations,
            });
        }
        if now_ns < self.last_step_at_ns {
            return Err(RuntimeError::ClockRegression {
                field: "ShutdownPlan.last_step_at_ns",
                now_ns,
                previous_ns: self.last_step_at_ns,
            });
        }
        self.completed += 1;
        self.last_step_at_ns = now_ns;
        Ok(ShutdownProgress {
            completed: step,
            next: self.next_step(),
            remaining: self.steps.len() - self.completed,
        })
    }
}

/// One service's lifecycle state machine (§8~§10).
///
/// It owns nothing but its own state: no thread, no socket, no lease. The
/// executable that holds those calls [`ServiceFsm::observe`] with what it found
/// and acts on the answer, which is what keeps this testable at the instant a
/// condition is lost rather than only under a live system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceFsm {
    kind: ServiceKind,
    state: ServiceState,
    ever_ready: bool,
    last_event_ns: Option<i64>,
    plan: Option<ShutdownPlan>,
}

impl ServiceFsm {
    /// A service in [`ServiceState::Starting`].
    pub const fn new(kind: ServiceKind) -> ServiceFsm {
        ServiceFsm {
            kind,
            state: ServiceState::Starting,
            ever_ready: false,
            last_event_ns: None,
            plan: None,
        }
    }

    /// Which service this is.
    pub const fn kind(&self) -> ServiceKind {
        self.kind
    }

    /// State in force.
    pub const fn state(&self) -> ServiceState {
        self.state
    }

    /// Whether the service has ever been ready.
    pub const fn ever_ready(&self) -> bool {
        self.ever_ready
    }

    /// Instant of the last accepted observation or step, if any.
    pub const fn last_event_ns(&self) -> Option<i64> {
        self.last_event_ns
    }

    /// The shutdown plan, once draining has begun.
    pub const fn plan(&self) -> Option<&ShutdownPlan> {
        self.plan.as_ref()
    }

    /// Folds one set of readiness statements into the state.
    ///
    /// * Every required condition met → [`ServiceState::Ready`], whatever order
    ///   the statements arrived in.
    /// * Something missing and the service has been ready before →
    ///   [`ServiceState::Degraded`], with [`LifecycleStep::missing`] naming what
    ///   was lost and whether it was refuted or never stated.
    /// * Something missing and the service has never been ready → still
    ///   [`ServiceState::Starting`] if nothing has been stated at all, otherwise
    ///   [`ServiceState::Recovering`].
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a negative `now_ns` or evidence about
    /// another service; [`RuntimeError::ReadinessUndeclared`] for a service kind
    /// §8 declares no conditions for (surface) — readiness there is a question
    /// this kernel refuses to answer rather than answer by default;
    /// [`RuntimeError::IllegalTransition`] once the service is draining or
    /// stopped; [`RuntimeError::ClockRegression`] for an instant before the last
    /// accepted event. The state is unchanged in every case.
    pub fn observe(
        &mut self,
        evidence: &ReadyEvidence,
        now_ns: i64,
    ) -> Result<LifecycleStep, RuntimeError> {
        let now_ns = unix_ns("ServiceFsm.observe.now_ns", now_ns)?;
        if evidence.kind() != self.kind {
            return Err(RuntimeError::invalid(
                "ReadyEvidence.kind",
                "must be the evidence of this service",
            ));
        }
        if self.kind.required_conditions().is_empty() {
            return Err(RuntimeError::ReadinessUndeclared(self.kind.code()));
        }
        if !self.state.accepts_readiness_observation() {
            return Err(RuntimeError::IllegalTransition {
                machine: "ServiceFsm",
                from: self.state.code(),
                to: ServiceState::Ready.code(),
            });
        }
        if let Some(previous) = self.last_event_ns
            && now_ns < previous
        {
            return Err(RuntimeError::ClockRegression {
                field: "ServiceFsm.last_event_ns",
                now_ns,
                previous_ns: previous,
            });
        }
        let missing = evidence.missing();
        let previous = self.state;
        let next = if missing.is_empty() {
            ServiceState::Ready
        } else if self.ever_ready {
            ServiceState::Degraded
        } else if evidence.is_empty() {
            ServiceState::Starting
        } else {
            ServiceState::Recovering
        };
        self.state = next;
        self.ever_ready = self.ever_ready || next == ServiceState::Ready;
        self.last_event_ns = Some(now_ns);
        Ok(LifecycleStep {
            state: next,
            previous,
            missing,
        })
    }

    /// Enters [`ServiceState::Draining`] and returns the §10 plan.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::IllegalTransition`] when the service is already draining
    /// or stopped; [`RuntimeError::ClockRegression`] for an instant before the
    /// last accepted event; [`RuntimeError::InvalidField`] for a negative
    /// instant. The state is unchanged in every case.
    pub fn begin_drain(&mut self, now_ns: i64) -> Result<&ShutdownPlan, RuntimeError> {
        let now_ns = unix_ns("ServiceFsm.begin_drain.now_ns", now_ns)?;
        if matches!(self.state, ServiceState::Draining | ServiceState::Stopped) {
            return Err(RuntimeError::IllegalTransition {
                machine: "ServiceFsm",
                from: self.state.code(),
                to: ServiceState::Draining.code(),
            });
        }
        if let Some(previous) = self.last_event_ns
            && now_ns < previous
        {
            return Err(RuntimeError::ClockRegression {
                field: "ServiceFsm.last_event_ns",
                now_ns,
                previous_ns: previous,
            });
        }
        self.state = ServiceState::Draining;
        self.last_event_ns = Some(now_ns);
        self.plan = Some(ShutdownPlan::new(self.kind, now_ns));
        self.plan
            .as_ref()
            .ok_or_else(|| RuntimeError::invalid("ServiceFsm.plan", "was just set"))
    }

    /// Completes the next shutdown step.
    ///
    /// The service reaches [`ServiceState::Stopped`] when the last step
    /// ([`ShutdownStep::Stop`]) completes, which the plan's fixed order puts
    /// after [`ShutdownStep::ReleaseLease`] — so a stopped service has always
    /// released its lease.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::IllegalTransition`] when the service is not draining;
    /// everything [`ShutdownPlan::complete`] refuses. The state and the plan are
    /// unchanged in every case.
    pub fn complete_step(
        &mut self,
        step: ShutdownStep,
        outstanding: PendingWork,
        now_ns: i64,
    ) -> Result<ShutdownProgress, RuntimeError> {
        if self.state != ServiceState::Draining {
            return Err(RuntimeError::IllegalTransition {
                machine: "ServiceFsm",
                from: self.state.code(),
                to: ServiceState::Stopped.code(),
            });
        }
        let plan = self
            .plan
            .as_mut()
            .ok_or_else(|| RuntimeError::invalid("ServiceFsm.plan", "draining without a plan"))?;
        let progress = plan.complete(step, outstanding, now_ns)?;
        let finished = plan.is_finished();
        self.last_event_ns = Some(plan.last_step_at_ns());
        if finished {
            self.state = ServiceState::Stopped;
        }
        Ok(progress)
    }
}
