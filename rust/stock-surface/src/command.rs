//! `HumanCommand` intake, authorisation evidence and the durable command book
//! (`plan/impl/IMP-60-HUMAN-OPS.md` §3, §4, `plan/OPS.md` IN-0037/IN-0093).
//!
//! # The intake order is the contract
//!
//! `IMP-60` §3 fixes it, and [`CommandLedger::intake`] runs it in exactly that
//! sequence:
//!
//! ```text
//! now > expires_at             -> reject(EXPIRED)
//! current_revision != expected -> risk-increasing / neutral: reject(STALE_COMMAND)
//!                                 risk-reducing: proceed, record StaleObserved
//! persist(command, RECEIVED)
//! runtime.evaluate(command)      <- CommandLedger::dispatch
//! persist(final_state, reason)   <- CommandLedger::apply / ::reject
//! ```
//!
//! The order matters on its own: an expired command that also names a stale
//! revision is `EXPIRED`, not `STALE_COMMAND`, so an operator reading the
//! ledger sees the first thing that was wrong rather than whichever check a
//! later refactor happened to run first. A dead TTL refuses every class:
//! IN-0037 grants its fail-safe waiver to *stale* state and names no command
//! that may still run after its own window closed.
//!
//! # A moved revision is not one answer for every command
//!
//! IN-0037: *"보호/축소 명령은 stale 상황에서도 가능한 범위에서 fail-safe
//! 처리하되 결과를 명확히 기록한다"*; `IMP-60` §4: *"위험 축소/kill activate는
//! 더 fail-safe하게 허용 가능하되 audit 필수"*. The revision check therefore
//! asks [`HumanCommandKind::fail_safe_when_stale`] before it refuses: a kill
//! switch, a new-risk pause, a reconcile request, an exit or a trim still goes
//! through when the target moved under the operator's screen, and the waiver
//! is written down — a [`StaleObserved`] on the row and on the append-only
//! entry, carrying both revisions and the instant they disagreed.
//!
//! Nothing is re-interpreted here, which is the IN-0037 prohibition this
//! waiver has to survive: the payload the operator sent is the payload the
//! runtime receives. What the waiver buys is that the runtime gets to judge it
//! against the state as it *now* is — outside this crate, in
//! `runtime.evaluate` — and a brake can only ever be applied to the present
//! state. A runtime that cannot carry the command out says so through
//! [`CommandLedger::reject`], and that refusal lands on the same row.
//!
//! Risk-increasing commands keep the flat refusal. So do neutral ones: a note
//! or an acknowledgement protects nothing, so it has no claim on a waiver
//! granted to brakes.
//!
//! Refusals and waivers are both *recorded*: `human.sql` keeps `REJECTED` rows
//! with a `reject_reason`, and "nothing happened" is not an answer to a click.
//!
//! # The same two checks run again at the handoff
//!
//! Durable-before-action puts a persisted `RECEIVED` row between the checks and
//! the act, so the checks alone decide nothing: the TTL can elapse and the
//! target can move while the row waits. [`CommandLedger::dispatch`] therefore
//! re-runs expiry and the class-aware revision check in the same order,
//! against the instant and the revision at the handoff (IN-0037: expected
//! entity revision + TTL, `REJECT_STALE_COMMAND` with no automatic
//! re-interpretation, fail-safe handling for protection commands, the result
//! recorded either way). Intake keeps its own copy of the checks — a command
//! that is already dead should never cost a runtime evaluation — and neither
//! check substitutes for the other.
//!
//! `apply` needs no third copy: it can only follow a `DISPATCHED` row, and the
//! runtime has acted by then. Withdrawing a command that is already in flight
//! is [`CommandLedger::reject`], not a re-check.
//!
//! # Idempotency
//!
//! `IMP-60` §3: *"더블클릭/reconnect 재전송은 command_id idempotent."* Resending
//! the same command returns the first verdict with
//! [`IntakeVerdict::is_first`] `false` and appends no entry. Resending a
//! *different* command under an id already used is
//! [`SurfaceError::CommandConflict`] — not a retry, and not silently dropped.
//!
//! # Authority
//!
//! `IMP-60` 금지: *"UI string issued_by를 인증으로 사용"*. [`HumanCommand::actor`]
//! is a claim the UI made. [`ActorAuth`] is the credential, and
//! [`CommandLedger::dispatch`] refuses when the authenticated principal is not
//! bound to the claimed actor. The three risk classes differ in how much
//! evidence they need, never in whether an authenticated actor is one of them.

use std::collections::BTreeMap;

use stock_domain::human::HumanCommandState;
use stock_domain::numeric::Fixed;

use crate::error::{SurfaceError, non_blank, positive_ns};

surface_id!(
    /// Client-generated identity of one command. The idempotency key: a double
    /// click or a reconnect resend carries the same one.
    CommandId,
    "human_command.command_id"
);
surface_id!(
    /// Who the UI says issued the command. A claim, not a credential — see
    /// [`ActorAuth`].
    ActorId,
    "human_command.actor"
);
surface_id!(
    /// Identity of the entity a command targets, inside its [`EntityKind`].
    EntityId,
    "entity_ref.id"
);
surface_id!(
    /// Identity of one append-only approval audit event.
    ApprovalId,
    "risk_approval.approval.approval_id"
);

// ── target ───────────────────────────────────────────────────────────────────

code_enum! {
    /// What kind of thing a command points at.
    ///
    /// [`EntityKind::System`] is the process-wide scope the switches act on:
    /// the kill switch and the live-enable flag belong to no single position.
    pub enum EntityKind {
        /// An open position / lot.
        Position => "POSITION",
        /// A broker order.
        Order => "ORDER",
        /// A queued scenario.
        Scenario => "SCENARIO",
        /// A scan candidate.
        Candidate => "CANDIDATE",
        /// The running system itself (kill switch, new-risk pause, live enable).
        System => "SYSTEM",
    }
}

/// A typed reference to the entity a command targets.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "EntityRefWire")]
pub struct EntityRef {
    kind: EntityKind,
    id: EntityId,
}

/// Untrusted wire shape of [`EntityRef`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EntityRefWire {
    kind: EntityKind,
    id: String,
}

impl TryFrom<EntityRefWire> for EntityRef {
    type Error = SurfaceError;

    fn try_from(wire: EntityRefWire) -> Result<EntityRef, SurfaceError> {
        EntityRef::new(wire.kind, EntityId::new(wire.id)?)
    }
}

impl EntityRef {
    /// Builds a reference.
    ///
    /// # Errors
    ///
    /// Never fails today; the signature keeps the constructor the single
    /// construction path so a future kind-specific rule has somewhere to live.
    pub fn new(kind: EntityKind, id: EntityId) -> Result<EntityRef, SurfaceError> {
        Ok(EntityRef { kind, id })
    }

    /// Which kind of entity.
    pub const fn kind(&self) -> EntityKind {
        self.kind
    }

    /// The entity id.
    pub const fn id(&self) -> &EntityId {
        &self.id
    }
}

// ── command vocabulary ───────────────────────────────────────────────────────

code_enum! {
    /// Which side of the risk ledger a command moves, and therefore how much
    /// evidence [`authorize`] demands (`IMP-60` §4).
    pub enum RiskClass {
        /// Adds exposure or removes a brake: all five §4 axes required.
        Increasing => "RISK_INCREASING",
        /// Removes exposure or applies a brake: allowed more readily, audit
        /// still mandatory.
        Reducing => "RISK_REDUCING",
        /// Moves no risk at all.
        Neutral => "NEUTRAL",
    }
}

code_enum! {
    /// Commands that increase exposure (`IMP-60` §4: *"ADD / new entry / kill
    /// release / live enable"*).
    ///
    /// Releasing the kill switch, resuming new risk after a pause and enabling
    /// live trading add risk by removing a brake, which is why they sit beside
    /// `ADD` rather than beside their activating counterparts in
    /// [`RiskReducing`]: all five `IMP-60` §4 axes, and a revision that moved
    /// under the operator is `STALE_COMMAND`, never waived. Cancelling or
    /// correcting a human order sits here too (`STAGE-BOUNDARIES.md` §9-3): it
    /// can take a protective sell away.
    pub enum RiskIncreasing {
        /// Take a planned rung on an open position.
        Add => "ADD",
        /// Open a position that does not exist yet.
        NewEntry => "NEW_ENTRY",
        /// Clear the kill switch (`STRATEGY.md` §8: 해제 수동). The new-risk
        /// pause the kill carried stays until [`RiskIncreasing::ResumeNewRisk`].
        KillRelease => "KILL_RELEASE",
        /// Lift a [`RiskReducing::PauseNewRisk`]: new entries may be admitted
        /// again. Never automatic; refused while the kill switch is engaged.
        ResumeNewRisk => "RESUME_NEW_RISK",
        /// Enable live order submission.
        LiveEnable => "LIVE_ENABLE",
        /// Clear a scoped kill — one strategy or one instrument of the account
        /// (payload `scope_kind`, `scope_id`; lead 46 2026-10-13). Manual, as
        /// [`RiskIncreasing::KillRelease`].
        KillScopeRelease => "KILL_SCOPE_RELEASE",
        /// Cancel a working human-origin order (target `ORDER` = its intent id;
        /// `STAGE-BOUNDARIES.md` §9-3). A risk increase: it may withdraw a sell.
        OrderCancel => "ORDER_CANCEL",
        /// Correct a working human-origin order's quantity or limit price (target
        /// `ORDER`, payload `qty` and/or `limit_price`): cancel, then a replacement
        /// for the new total less what filled meanwhile (§9-3, cancel-and-replace).
        OrderModify => "ORDER_MODIFY",
    }
}

code_enum! {
    /// Commands that reduce exposure or apply a brake (`IMP-60` §4, §16
    /// break-glass console).
    pub enum RiskReducing {
        /// Trim part of a position.
        Reduce => "REDUCE",
        /// Close a position.
        Exit => "EXIT",
        /// Engage the kill switch.
        KillActivate => "KILL_ACTIVATE",
        /// Stop taking new risk, leaving protection running.
        PauseNewRisk => "PAUSE_NEW_RISK",
        /// Ask execution to reconcile against broker truth.
        RequestReconcile => "REQUEST_RECONCILE",
        /// Take the account's runtime out of service: stop new risk and settle
        /// the work already outstanding through the canonical shutdown plan.
        Drain => "DRAIN",
        /// Drain and complete the shutdown: lease released, process down.
        ///
        /// IN-0093 puts a controlled shutdown on the same authenticated
        /// command ledger as every other operator action, which is why it is a
        /// command here rather than a file an operator drops somewhere.
        Stop => "STOP",
        /// Engage a scoped kill: the kill switch's contract on one strategy or
        /// one instrument of the account (payload `scope_kind` = `STRATEGY` or
        /// `INSTRUMENT`, `scope_id`; lead 46 2026-10-13).
        KillScopeActivate => "KILL_SCOPE_ACTIVATE",
        /// Turn a live account's ON off (`plan/impl/STAGE-BOUNDARIES.md` §9-2):
        /// its new risk stops at once, the protection of a lot it holds goes on
        /// (`AGENTS.md` §2). A brake, so a moved revision never refuses it.
        LiveDisable => "LIVE_DISABLE",
        /// Raise a held lot's stop to the person's line (`plan/impl/STAGE-BOUNDARIES.md` §9-3,
        /// lead 6e 2026-10-15; target `POSITION`, payload `stop`): a stop only rises, so a moved
        /// revision never refuses it — whichever revision it lands on, it cannot make the
        /// position riskier than the operator's screen showed.
        StopRaise => "STOP_RAISE",
        /// Set, move or retire a held lot's take-profit line (`plan/impl/STAGE-BOUNDARIES.md`
        /// §9-3, audit #5 HIGH-2, lead 6e 2026-10-15; target `POSITION`, payload `tp`, absent =
        /// retire): a line management watches, never an order resting at the broker. It sells
        /// nothing by itself and adds no exposure, so a moved revision never refuses it.
        TpLine => "TP_LINE",
        /// Replace a held lot's ticket lines in one batch (owner ticket design 2026-10-19; target
        /// `POSITION`): its stop lines (each share's stop only rises), its take-profit lines and
        /// its close-confirmed invalidation line — a section absent is unchanged, and the runtime
        /// takes the whole batch or none of it. Stops rise, take-profits sell, and clearing the
        /// invalidation line leaves every stop where it was, so whatever revision it lands on it
        /// cannot make the position larger or its worst loss deeper than the operator's screen
        /// showed: a moved revision never refuses it.
        LotLines => "LOT_LINES",
    }
}

code_enum! {
    /// Commands that move no risk in either direction.
    pub enum NeutralCommand {
        /// Attach an operator note to the target.
        Note => "NOTE",
        /// Acknowledge an alert or a state.
        Acknowledge => "ACKNOWLEDGE",
    }
}

/// What the human asked for, classified by what it does to risk.
///
/// The class is carried by the type rather than by a lookup table, so a new
/// command cannot be added without deciding which evidence [`authorize`]
/// requires for it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HumanCommandKind {
    /// Adds exposure or removes a brake.
    RiskIncreasing(RiskIncreasing),
    /// Reduces exposure or applies a brake.
    RiskReducing(RiskReducing),
    /// Moves no risk.
    Neutral(NeutralCommand),
}

impl HumanCommandKind {
    /// Every command, in declaration order.
    pub const ALL: [HumanCommandKind; 22] = [
        HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::ResumeNewRisk),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillScopeRelease),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderCancel),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderModify),
        HumanCommandKind::RiskReducing(RiskReducing::Reduce),
        HumanCommandKind::RiskReducing(RiskReducing::Exit),
        HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
        HumanCommandKind::RiskReducing(RiskReducing::PauseNewRisk),
        HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile),
        HumanCommandKind::RiskReducing(RiskReducing::Drain),
        HumanCommandKind::RiskReducing(RiskReducing::Stop),
        HumanCommandKind::RiskReducing(RiskReducing::KillScopeActivate),
        HumanCommandKind::RiskReducing(RiskReducing::LiveDisable),
        HumanCommandKind::RiskReducing(RiskReducing::StopRaise),
        HumanCommandKind::RiskReducing(RiskReducing::TpLine),
        HumanCommandKind::RiskReducing(RiskReducing::LotLines),
        HumanCommandKind::Neutral(NeutralCommand::Note),
        HumanCommandKind::Neutral(NeutralCommand::Acknowledge),
    ];

    /// Stable contract string — one flat code per command, which is what the
    /// `human_commands.kind` column stores.
    pub const fn code(self) -> &'static str {
        match self {
            HumanCommandKind::RiskIncreasing(kind) => kind.code(),
            HumanCommandKind::RiskReducing(kind) => kind.code(),
            HumanCommandKind::Neutral(kind) => kind.code(),
        }
    }

    /// Which side of the risk ledger this command moves.
    pub const fn risk_class(self) -> RiskClass {
        match self {
            HumanCommandKind::RiskIncreasing(_) => RiskClass::Increasing,
            HumanCommandKind::RiskReducing(_) => RiskClass::Reducing,
            HumanCommandKind::Neutral(_) => RiskClass::Neutral,
        }
    }

    /// Whether a target revision that moved under the operator still lets this
    /// command through, with the mismatch recorded as a [`StaleObserved`].
    ///
    /// IN-0037: *"보호/축소 명령은 stale 상황에서도 가능한 범위에서 fail-safe
    /// 처리하되 결과를 명확히 기록한다"*. The waived set is exactly
    /// [`RiskClass::Reducing`] — every command in it either removes exposure
    /// ([`RiskReducing::Reduce`], [`RiskReducing::Exit`]) or engages a
    /// monotone brake ([`RiskReducing::KillActivate`], [`RiskReducing::KillScopeActivate`],
    /// [`RiskReducing::PauseNewRisk`], [`RiskReducing::LiveDisable`]) or takes the runtime out of service
    /// ([`RiskReducing::Drain`], [`RiskReducing::Stop`]) or asks for broker
    /// truth ([`RiskReducing::RequestReconcile`]) or raises a stop
    /// ([`RiskReducing::StopRaise`]) or sets a take-profit line ([`RiskReducing::TpLine`]) or
    /// replaces a lot's ticket lines, stops only rising ([`RiskReducing::LotLines`]), and
    /// none of them can make
    /// the position larger than the operator's stale screen showed, whichever
    /// revision the runtime applies it to. "가능한 범위" is the runtime's half:
    /// a trim for more than is still held is not silently re-interpreted here,
    /// it is a command the runtime refuses when it evaluates it.
    ///
    /// Risk-increasing and neutral commands are refused — `REJECT_STALE_COMMAND`
    /// in IN-0037's own words for the first, and nothing to protect for the
    /// second.
    pub const fn fail_safe_when_stale(self) -> bool {
        matches!(self.risk_class(), RiskClass::Reducing)
    }

    /// Parses a command code.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::UnknownCode`] for anything outside the three vocabularies.
    pub fn from_code(code: &str) -> Result<HumanCommandKind, SurfaceError> {
        HumanCommandKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
            .ok_or_else(|| SurfaceError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for HumanCommandKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

impl serde::Serialize for HumanCommandKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> serde::Deserialize<'de> for HumanCommandKind {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HumanCommandKind, D::Error> {
        let code = String::deserialize(deserializer)?;
        HumanCommandKind::from_code(&code).map_err(serde::de::Error::custom)
    }
}

// ── payload ──────────────────────────────────────────────────────────────────

/// One payload value.
///
/// Quantities and money are [`Fixed`] integer ticks, never `f64`
/// (`IMP-CODE-RULES` §3): a reduce command that says "sell 12.30 shares" must
/// cross this boundary as the same integer the order will carry.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PayloadValue {
    /// Free text an operator typed (a note, a reason).
    Text(String),
    /// A plain count (rung index, retry budget).
    Count(i64),
    /// A price, quantity or money amount in integer ticks.
    Amount(Fixed),
}

/// The command's arguments, keyed by a non-blank field name.
///
/// `IMP-60` §3 names the field and nothing else, so nothing else is invented
/// here: the payload is a validated, deterministically ordered bag that the
/// runtime interprets per command kind. What this type *does* guarantee is
/// that it carries no blank keys, no blank text and no floating-point money.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(
    into = "BTreeMap<String, PayloadValue>",
    try_from = "BTreeMap<String, PayloadValue>"
)]
pub struct HumanPayload {
    entries: BTreeMap<String, PayloadValue>,
}

impl From<HumanPayload> for BTreeMap<String, PayloadValue> {
    fn from(payload: HumanPayload) -> BTreeMap<String, PayloadValue> {
        payload.entries
    }
}

impl TryFrom<BTreeMap<String, PayloadValue>> for HumanPayload {
    type Error = SurfaceError;

    fn try_from(entries: BTreeMap<String, PayloadValue>) -> Result<HumanPayload, SurfaceError> {
        HumanPayload::new(entries)
    }
}

impl HumanPayload {
    /// A command with no arguments (a kill activate, an acknowledge).
    pub fn empty() -> HumanPayload {
        HumanPayload::default()
    }

    /// Builds a payload.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank key or blank text: a note
    /// whose text is whitespace is an empty click, not an operator statement.
    pub fn new(entries: BTreeMap<String, PayloadValue>) -> Result<HumanPayload, SurfaceError> {
        for (key, value) in &entries {
            if key.trim().is_empty() {
                return Err(SurfaceError::invalid_field(
                    "human_command.payload",
                    "keys must not be blank",
                ));
            }
            if let PayloadValue::Text(text) = value
                && text.trim().is_empty()
            {
                return Err(SurfaceError::invalid_field(
                    &format!("human_command.payload.{key}"),
                    "text must not be blank",
                ));
            }
        }
        Ok(HumanPayload { entries })
    }

    /// The value under `key`, if any.
    pub fn get(&self, key: &str) -> Option<&PayloadValue> {
        self.entries.get(key)
    }

    /// Every entry, ordered by key.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &PayloadValue)> {
        self.entries.iter()
    }

    /// Whether the payload carries no arguments.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

// ── the command ──────────────────────────────────────────────────────────────

/// One thing a human asked the system to do (`IMP-60` §3).
///
/// The eight fields are the §3 struct verbatim. Fields are private and serde
/// routes through [`HumanCommand::new`], so a command with an expiry before
/// its issue time cannot arrive from a socket any more than from a call site.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "HumanCommandWire")]
pub struct HumanCommand {
    command_id: CommandId,
    actor: ActorId,
    kind: HumanCommandKind,
    target: EntityRef,
    expected_revision: u64,
    issued_at_ns: i64,
    expires_at_ns: i64,
    payload: HumanPayload,
}

/// Untrusted wire shape of [`HumanCommand`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HumanCommandWire {
    command_id: CommandId,
    actor: ActorId,
    kind: HumanCommandKind,
    target: EntityRef,
    expected_revision: u64,
    issued_at_ns: i64,
    expires_at_ns: i64,
    payload: HumanPayload,
}

impl TryFrom<HumanCommandWire> for HumanCommand {
    type Error = SurfaceError;

    fn try_from(wire: HumanCommandWire) -> Result<HumanCommand, SurfaceError> {
        HumanCommand::new(
            wire.command_id,
            wire.actor,
            wire.kind,
            wire.target,
            wire.expected_revision,
            wire.issued_at_ns,
            wire.expires_at_ns,
            wire.payload,
        )
    }
}

impl HumanCommand {
    /// Builds a command.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] when a timestamp is not positive or the
    /// TTL does not extend past issue. A command whose `expires_at_ns` equals
    /// its `issued_at_ns` has no live window at all — every intake would
    /// reject it as `EXPIRED`, which is a malformed request rather than a
    /// judgement worth persisting.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        command_id: CommandId,
        actor: ActorId,
        kind: HumanCommandKind,
        target: EntityRef,
        expected_revision: u64,
        issued_at_ns: i64,
        expires_at_ns: i64,
        payload: HumanPayload,
    ) -> Result<HumanCommand, SurfaceError> {
        let issued_at_ns = positive_ns("human_command.issued_at_ns", issued_at_ns)?;
        let expires_at_ns = positive_ns("human_command.expires_at_ns", expires_at_ns)?;
        if expires_at_ns <= issued_at_ns {
            return Err(SurfaceError::invalid_field(
                "human_command.expires_at_ns",
                "must be after issued_at_ns",
            ));
        }
        Ok(HumanCommand {
            command_id,
            actor,
            kind,
            target,
            expected_revision,
            issued_at_ns,
            expires_at_ns,
            payload,
        })
    }

    /// Idempotency key.
    pub const fn command_id(&self) -> &CommandId {
        &self.command_id
    }

    /// Actor the UI claims issued this. Not a credential ([`ActorAuth`]).
    pub const fn actor(&self) -> &ActorId {
        &self.actor
    }

    /// What was asked for.
    pub const fn kind(&self) -> HumanCommandKind {
        self.kind
    }

    /// What it points at.
    pub const fn target(&self) -> &EntityRef {
        &self.target
    }

    /// Revision of the target the operator was looking at (IN-0037).
    pub const fn expected_revision(&self) -> u64 {
        self.expected_revision
    }

    /// When it was issued.
    pub const fn issued_at_ns(&self) -> i64 {
        self.issued_at_ns
    }

    /// When it stops being actionable.
    pub const fn expires_at_ns(&self) -> i64 {
        self.expires_at_ns
    }

    /// Its arguments.
    pub const fn payload(&self) -> &HumanPayload {
        &self.payload
    }
}

// ── refusal reasons ──────────────────────────────────────────────────────────

code_enum! {
    /// Why a command was refused, as stored in `human_commands.reject_reason`.
    ///
    /// These are *judgements*, not contract errors: the command was
    /// well-formed and the system declined it. Each one is a durable row.
    pub enum RejectReason {
        /// `now_ns` is past `expires_at_ns` at intake or at the runtime
        /// handoff (`IMP-60` §3).
        Expired => "EXPIRED",
        /// The target moved since the operator looked at it — at intake or
        /// between intake and the handoff — and the command is not one of the
        /// protection commands IN-0037 waives the check for (`IMP-60` §3,
        /// IN-0037: no automatic re-interpretation). The waived ones carry a
        /// [`StaleObserved`] instead of this reason; see
        /// [`HumanCommandKind::fail_safe_when_stale`].
        StaleCommand => "STALE_COMMAND",
        /// A risk-increasing command arrived without the latest read-model
        /// refresh (`IMP-60` §4).
        MissingStateRefresh => "MISSING_STATE_REFRESH",
        /// The refresh the operator acted on names a different revision than
        /// the command does.
        StateRefreshRevisionMismatch => "STATE_REFRESH_REVISION_MISMATCH",
        /// The approval evidence does not state which revision it approved.
        MissingExpectedRevision => "MISSING_EXPECTED_REVISION",
        /// The approved revision is not the one the command carries.
        ExpectedRevisionMismatch => "EXPECTED_REVISION_MISMATCH",
        /// No explicit confirmation accompanied a risk-increasing command.
        MissingConfirm => "MISSING_CONFIRM",
        /// No authenticated actor. Required for every class — the audit trail
        /// of a risk-reducing command is exactly this.
        MissingActorAuth => "MISSING_ACTOR_AUTH",
        /// The authenticated principal is bound to a different actor than the
        /// command claims (`IMP-60` 금지: `issued_by` is not authentication).
        ActorMismatch => "ACTOR_MISMATCH",
        /// No append-only approval event backs a risk-increasing command.
        MissingApproval => "MISSING_APPROVAL",
        /// An evidence timestamp is later than the dispatch instant. Nothing
        /// that has not happened yet can authorise an action now (IN-0014
        /// clock health: a clock incident is fail-safe, not a pass).
        FutureEvidence => "FUTURE_EVIDENCE",
        /// Evidence that must be *about this command* — the refresh the
        /// operator read, the confirmation they clicked — is stamped before the
        /// command was issued, so it was gathered for something else.
        EvidencePrecedesCommand => "EVIDENCE_PRECEDES_COMMAND",
        /// The host cannot safely perform this command in its current mode.
        RuntimeRefused => "RUNTIME_REFUSED",
    }
}

/// A refusal: the reason code that goes in the ledger plus the detail an
/// operator needs to act on it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "RejectionWire")]
pub struct Rejection {
    reason: RejectReason,
    detail: String,
}

/// Untrusted wire shape of [`Rejection`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RejectionWire {
    reason: RejectReason,
    detail: String,
}

impl TryFrom<RejectionWire> for Rejection {
    type Error = SurfaceError;

    fn try_from(wire: RejectionWire) -> Result<Rejection, SurfaceError> {
        Rejection::new(wire.reason, wire.detail)
    }
}

impl Rejection {
    /// Builds a refusal.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank detail: a rejected row whose
    /// reason text is empty is the failure mode this whole ledger exists to
    /// prevent.
    pub fn new(reason: RejectReason, detail: impl Into<String>) -> Result<Rejection, SurfaceError> {
        Ok(Rejection {
            reason,
            detail: non_blank("rejection.detail", detail.into())?,
        })
    }

    /// The stored reason code.
    pub const fn reason(&self) -> RejectReason {
        self.reason
    }

    /// Why, in words.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl core::fmt::Display for Rejection {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.reason, self.detail)
    }
}

// ── the waived revision ──────────────────────────────────────────────────────

code_enum! {
    /// Which of the two revision checks waived a mismatch.
    ///
    /// Both can fire on the same command: the target may already have moved
    /// when the operator clicked, and move again while the `RECEIVED` row waits
    /// for the handoff.
    pub enum StaleStage {
        /// [`CommandLedger::intake`].
        Intake => "INTAKE",
        /// [`CommandLedger::dispatch`], the runtime handoff.
        Dispatch => "DISPATCH",
    }
}

/// A revision mismatch that was **waived rather than refused**, with the two
/// revisions that disagreed.
///
/// This is the *"결과를 명확히 기록"* half of IN-0037's fail-safe clause. It is
/// recorded only where the check was waived — a command refused with
/// [`RejectReason::StaleCommand`] carries its refusal instead — so a non-empty
/// [`CommandRecord::stale_observed`] means exactly one thing: this command was
/// handed on against a revision the operator never saw, because refusing a
/// brake was the more dangerous answer.
///
/// It is not a re-interpretation and it is not an approval. The runtime
/// evaluates the waived command against the state as it is *at evaluation
/// time* — outside this crate — and remains free to refuse it there
/// ([`CommandLedger::reject`]), which is where "가능한 범위" is decided.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "StaleObservedWire")]
pub struct StaleObserved {
    stage: StaleStage,
    expected_revision: u64,
    current_revision: u64,
    at_ns: i64,
}

/// Untrusted wire shape of [`StaleObserved`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StaleObservedWire {
    stage: StaleStage,
    expected_revision: u64,
    current_revision: u64,
    at_ns: i64,
}

impl TryFrom<StaleObservedWire> for StaleObserved {
    type Error = SurfaceError;

    fn try_from(wire: StaleObservedWire) -> Result<StaleObserved, SurfaceError> {
        StaleObserved::new(
            wire.stage,
            wire.expected_revision,
            wire.current_revision,
            wire.at_ns,
        )
    }
}

impl StaleObserved {
    /// Records a waived mismatch.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] when the two revisions are equal — a
    /// stored row claiming a command ran "despite" the revision it expected
    /// would put a waiver in the audit trail where none happened — or when the
    /// instant is not a positive epoch-nanosecond timestamp.
    pub fn new(
        stage: StaleStage,
        expected_revision: u64,
        current_revision: u64,
        at_ns: i64,
    ) -> Result<StaleObserved, SurfaceError> {
        if expected_revision == current_revision {
            return Err(SurfaceError::invalid_field(
                "stale_observed.current_revision",
                "must differ from expected_revision; nothing was waived otherwise",
            ));
        }
        Ok(StaleObserved {
            stage,
            expected_revision,
            current_revision,
            at_ns: positive_ns("stale_observed.at_ns", at_ns)?,
        })
    }

    /// Which check waived it.
    pub const fn stage(&self) -> StaleStage {
        self.stage
    }

    /// The revision the operator's screen showed.
    pub const fn expected_revision(&self) -> u64 {
        self.expected_revision
    }

    /// The revision the target actually carried at that moment.
    pub const fn current_revision(&self) -> u64 {
        self.current_revision
    }

    /// When the two were compared.
    pub const fn at_ns(&self) -> i64 {
        self.at_ns
    }
}

impl core::fmt::Display for StaleObserved {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "{} waived stale revision: expected {}, current {} at {}ns",
            self.stage, self.expected_revision, self.current_revision, self.at_ns
        )
    }
}

// ── §4 evidence ──────────────────────────────────────────────────────────────

/// The read-model refresh an operator acted on (`IMP-60` §4 "latest state
/// refresh").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "StateRefreshWire")]
pub struct StateRefresh {
    read_model_revision: u64,
    observed_at_ns: i64,
}

/// Untrusted wire shape of [`StateRefresh`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StateRefreshWire {
    read_model_revision: u64,
    observed_at_ns: i64,
}

impl TryFrom<StateRefreshWire> for StateRefresh {
    type Error = SurfaceError;

    fn try_from(wire: StateRefreshWire) -> Result<StateRefresh, SurfaceError> {
        StateRefresh::new(wire.read_model_revision, wire.observed_at_ns)
    }
}

impl StateRefresh {
    /// Records which revision was on screen and when it was read.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a non-positive timestamp.
    pub fn new(
        read_model_revision: u64,
        observed_at_ns: i64,
    ) -> Result<StateRefresh, SurfaceError> {
        Ok(StateRefresh {
            read_model_revision,
            observed_at_ns: positive_ns("state_refresh.observed_at_ns", observed_at_ns)?,
        })
    }

    /// Revision the operator saw.
    pub const fn read_model_revision(&self) -> u64 {
        self.read_model_revision
    }

    /// When they saw it.
    pub const fn observed_at_ns(&self) -> i64 {
        self.observed_at_ns
    }
}

/// A deliberate second action by the operator (`IMP-60` §4 "explicit confirm").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ExplicitConfirmWire")]
pub struct ExplicitConfirm {
    actor: ActorId,
    confirmed_at_ns: i64,
}

/// Untrusted wire shape of [`ExplicitConfirm`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExplicitConfirmWire {
    actor: ActorId,
    confirmed_at_ns: i64,
}

impl TryFrom<ExplicitConfirmWire> for ExplicitConfirm {
    type Error = SurfaceError;

    fn try_from(wire: ExplicitConfirmWire) -> Result<ExplicitConfirm, SurfaceError> {
        ExplicitConfirm::new(wire.actor, wire.confirmed_at_ns)
    }
}

impl ExplicitConfirm {
    /// Records the confirmation.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a non-positive timestamp.
    pub fn new(actor: ActorId, confirmed_at_ns: i64) -> Result<ExplicitConfirm, SurfaceError> {
        Ok(ExplicitConfirm {
            actor,
            confirmed_at_ns: positive_ns("explicit_confirm.confirmed_at_ns", confirmed_at_ns)?,
        })
    }

    /// Who confirmed.
    pub const fn actor(&self) -> &ActorId {
        &self.actor
    }

    /// When.
    pub const fn confirmed_at_ns(&self) -> i64 {
        self.confirmed_at_ns
    }
}

code_enum! {
    /// How an actor was authenticated (`plan/OPS.md` IN-0014 P1/IN-0019: local
    /// bind plus authenticated actor provenance).
    pub enum AuthMethod {
        /// Windows SID read off the named pipe / local socket peer.
        WindowsSid => "WINDOWS_SID",
        /// Physical break-glass console session (`IMP-60` §16).
        LocalConsole => "LOCAL_CONSOLE",
        /// A verified session token issued by the surface itself.
        SessionToken => "SESSION_TOKEN",
    }
}

/// Proof that an actor is who the command says they are (`IMP-60` §4 "actor
/// auth").
///
/// `principal` is what the *verifier* saw — the peer SID, the console session
/// owner, the subject the token was minted for. It is deliberately a different
/// field from [`HumanCommand::actor`]: a UI that can type a name into
/// `issued_by` cannot type one into a peer credential, and
/// [`CommandLedger::dispatch`] refuses when the two do not belong together.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ActorAuthWire")]
pub struct ActorAuth {
    actor: ActorId,
    method: AuthMethod,
    principal: String,
    verified_at_ns: i64,
}

/// Untrusted wire shape of [`ActorAuth`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActorAuthWire {
    actor: ActorId,
    method: AuthMethod,
    principal: String,
    verified_at_ns: i64,
}

impl TryFrom<ActorAuthWire> for ActorAuth {
    type Error = SurfaceError;

    fn try_from(wire: ActorAuthWire) -> Result<ActorAuth, SurfaceError> {
        ActorAuth::new(wire.actor, wire.method, wire.principal, wire.verified_at_ns)
    }
}

impl ActorAuth {
    /// Records a verified authentication.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a blank principal or a non-positive
    /// verification time. A blank principal is an unauthenticated session
    /// wearing the shape of an authenticated one.
    pub fn new(
        actor: ActorId,
        method: AuthMethod,
        principal: impl Into<String>,
        verified_at_ns: i64,
    ) -> Result<ActorAuth, SurfaceError> {
        Ok(ActorAuth {
            actor,
            method,
            principal: non_blank("actor_auth.principal", principal.into())?,
            verified_at_ns: positive_ns("actor_auth.verified_at_ns", verified_at_ns)?,
        })
    }

    /// The actor this credential authenticates.
    pub const fn actor(&self) -> &ActorId {
        &self.actor
    }

    /// How it was verified.
    pub const fn method(&self) -> AuthMethod {
        self.method
    }

    /// The verified principal.
    pub fn principal(&self) -> &str {
        &self.principal
    }

    /// When verification happened.
    pub const fn verified_at_ns(&self) -> i64 {
        self.verified_at_ns
    }
}

/// An append-only approval audit event (`IMP-60` §4 "approval event",
/// `plan/OPS.md`: approval/kill/package activation are append-only audit
/// events).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ApprovalEventWire")]
pub struct ApprovalEvent {
    approval_id: ApprovalId,
    approver: ActorId,
    granted_at_ns: i64,
}

/// Untrusted wire shape of [`ApprovalEvent`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalEventWire {
    approval_id: ApprovalId,
    approver: ActorId,
    granted_at_ns: i64,
}

impl TryFrom<ApprovalEventWire> for ApprovalEvent {
    type Error = SurfaceError;

    fn try_from(wire: ApprovalEventWire) -> Result<ApprovalEvent, SurfaceError> {
        ApprovalEvent::new(wire.approval_id, wire.approver, wire.granted_at_ns)
    }
}

impl ApprovalEvent {
    /// Records an approval.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::InvalidField`] for a non-positive grant time.
    pub fn new(
        approval_id: ApprovalId,
        approver: ActorId,
        granted_at_ns: i64,
    ) -> Result<ApprovalEvent, SurfaceError> {
        Ok(ApprovalEvent {
            approval_id,
            approver,
            granted_at_ns: positive_ns("approval_event.granted_at_ns", granted_at_ns)?,
        })
    }

    /// Identity of the audit row.
    pub const fn approval_id(&self) -> &ApprovalId {
        &self.approval_id
    }

    /// Who approved.
    pub const fn approver(&self) -> &ActorId {
        &self.approver
    }

    /// When.
    pub const fn granted_at_ns(&self) -> i64 {
        self.granted_at_ns
    }
}

/// The five axes of evidence `IMP-60` §4 requires for a risk-increasing
/// command, each present or explicitly absent.
///
/// Absence is `None` rather than a default-shaped value: there is no "empty
/// approval" that could be mistaken for one that was granted.
#[derive(Clone, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RiskApproval {
    state_refresh: Option<StateRefresh>,
    expected_revision: Option<u64>,
    confirm: Option<ExplicitConfirm>,
    actor_auth: Option<ActorAuth>,
    approval: Option<ApprovalEvent>,
}

impl RiskApproval {
    /// Evidence with nothing in it yet.
    pub fn none() -> RiskApproval {
        RiskApproval::default()
    }

    /// Adds the read-model refresh the operator acted on.
    #[must_use]
    pub fn with_state_refresh(mut self, refresh: StateRefresh) -> RiskApproval {
        self.state_refresh = Some(refresh);
        self
    }

    /// Adds the revision the evidence was gathered against.
    #[must_use]
    pub fn with_expected_revision(mut self, revision: u64) -> RiskApproval {
        self.expected_revision = Some(revision);
        self
    }

    /// Adds the operator's explicit confirmation.
    #[must_use]
    pub fn with_confirm(mut self, confirm: ExplicitConfirm) -> RiskApproval {
        self.confirm = Some(confirm);
        self
    }

    /// Adds the authenticated actor.
    #[must_use]
    pub fn with_actor_auth(mut self, auth: ActorAuth) -> RiskApproval {
        self.actor_auth = Some(auth);
        self
    }

    /// Adds the append-only approval event.
    #[must_use]
    pub fn with_approval(mut self, approval: ApprovalEvent) -> RiskApproval {
        self.approval = Some(approval);
        self
    }

    /// The read-model refresh, if any.
    pub const fn state_refresh(&self) -> Option<&StateRefresh> {
        self.state_refresh.as_ref()
    }

    /// The revision the evidence was gathered against, if stated.
    pub const fn expected_revision(&self) -> Option<u64> {
        self.expected_revision
    }

    /// The explicit confirmation, if any.
    pub const fn confirm(&self) -> Option<&ExplicitConfirm> {
        self.confirm.as_ref()
    }

    /// The authenticated actor, if any.
    pub const fn actor_auth(&self) -> Option<&ActorAuth> {
        self.actor_auth.as_ref()
    }

    /// The approval event, if any.
    pub const fn approval(&self) -> Option<&ApprovalEvent> {
        self.approval.as_ref()
    }
}

/// Checks that `evidence` carries what `kind`'s risk class requires
/// (`IMP-60` §4).
///
/// Risk-increasing commands need all five axes. Risk-reducing and neutral
/// commands need an authenticated actor and nothing more: §4 allows them
/// *"더 fail-safe하게"* — a kill must not be blocked for want of a
/// countersignature — but keeps `audit 필수`, and the authenticated actor is
/// what an audit row is made of.
///
/// This function deliberately sees only the class and the evidence. Whether
/// the evidence is *about this command* — same actor, same revision — is a
/// second question, answered by [`CommandLedger::dispatch`], which has the
/// command in hand.
///
/// # Errors
///
/// A [`Rejection`] naming the first missing axis, in §4's order.
pub fn authorize(kind: HumanCommandKind, evidence: &RiskApproval) -> Result<(), Rejection> {
    match kind.risk_class() {
        RiskClass::Increasing => {
            if evidence.state_refresh().is_none() {
                return Err(rejection(
                    RejectReason::MissingStateRefresh,
                    "risk-increasing commands require the read model refresh the operator acted on",
                ));
            }
            if evidence.expected_revision().is_none() {
                return Err(rejection(
                    RejectReason::MissingExpectedRevision,
                    "risk-increasing commands require the approved entity revision",
                ));
            }
            if evidence.confirm().is_none() {
                return Err(rejection(
                    RejectReason::MissingConfirm,
                    "risk-increasing commands require an explicit operator confirmation",
                ));
            }
            if evidence.actor_auth().is_none() {
                return Err(rejection(
                    RejectReason::MissingActorAuth,
                    "risk-increasing commands require an authenticated actor",
                ));
            }
            if evidence.approval().is_none() {
                return Err(rejection(
                    RejectReason::MissingApproval,
                    "risk-increasing commands require an append-only approval event",
                ));
            }
            Ok(())
        }
        RiskClass::Reducing => {
            if evidence.actor_auth().is_none() {
                return Err(rejection(
                    RejectReason::MissingActorAuth,
                    "risk-reducing commands still require an authenticated actor for the audit record",
                ));
            }
            Ok(())
        }
        RiskClass::Neutral => {
            if evidence.actor_auth().is_none() {
                return Err(rejection(
                    RejectReason::MissingActorAuth,
                    "every command is recorded against an authenticated actor",
                ));
            }
            Ok(())
        }
    }
}

/// Builds a [`Rejection`] from a static detail.
///
/// The detail is a literal in this crate, so [`Rejection::new`]'s blank check
/// cannot fail; matching on the result rather than unwrapping keeps the `src`
/// tree free of `unwrap`/`expect` (`IMP-CODE-RULES` §10).
fn rejection(reason: RejectReason, detail: &'static str) -> Rejection {
    match Rejection::new(reason, detail) {
        Ok(rejection) => rejection,
        Err(_) => Rejection {
            reason,
            detail: detail.to_string(),
        },
    }
}

// ── verdicts ─────────────────────────────────────────────────────────────────

/// What the ledger did with a command.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CommandOutcome {
    /// The command moved to this state, against the revision it expected.
    Accepted(HumanCommandState),
    /// The command moved to this state although the target had moved: one of
    /// the protection commands IN-0037 waives the revision check for.
    ///
    /// A separate variant rather than a flag, because the waiver is part of
    /// the answer: a caller that matched [`CommandOutcome::Accepted`] alone
    /// would carry a brake out on a moved target and log it as an ordinary
    /// success, which is the "결과를 명확히 기록" this clause exists for.
    AcceptedStale {
        /// The state the command moved to.
        state: HumanCommandState,
        /// The mismatch that was waived.
        stale: StaleObserved,
    },
    /// The command was refused and the reason persisted.
    Rejected(Rejection),
}

impl CommandOutcome {
    /// The lifecycle state the command is now in.
    pub const fn state(&self) -> HumanCommandState {
        match self {
            CommandOutcome::Accepted(state) | CommandOutcome::AcceptedStale { state, .. } => *state,
            CommandOutcome::Rejected(_) => HumanCommandState::Rejected,
        }
    }

    /// The refusal, if this outcome is one.
    pub const fn rejection(&self) -> Option<&Rejection> {
        match self {
            CommandOutcome::Accepted(_) | CommandOutcome::AcceptedStale { .. } => None,
            CommandOutcome::Rejected(rejection) => Some(rejection),
        }
    }

    /// The waived mismatch, if this outcome was reached on a stale revision.
    pub const fn stale(&self) -> Option<&StaleObserved> {
        match self {
            CommandOutcome::AcceptedStale { stale, .. } => Some(stale),
            CommandOutcome::Accepted(_) | CommandOutcome::Rejected(_) => None,
        }
    }
}

/// The answer to one intake call.
///
/// [`IntakeVerdict::is_first`] is how a caller tells a click from its own
/// double: the outcome is identical either way, and only the first one added a
/// row.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IntakeVerdict {
    outcome: CommandOutcome,
    first: bool,
}

impl IntakeVerdict {
    /// What was decided.
    pub const fn outcome(&self) -> &CommandOutcome {
        &self.outcome
    }

    /// The state the command was persisted in.
    pub const fn state(&self) -> HumanCommandState {
        self.outcome.state()
    }

    /// The mismatch intake waived, if it let a protection command through on a
    /// revision that had already moved.
    pub const fn stale(&self) -> Option<&StaleObserved> {
        self.outcome.stale()
    }

    /// Whether this call is the one that wrote the row.
    pub const fn is_first(&self) -> bool {
        self.first
    }
}

// ── the ledger ───────────────────────────────────────────────────────────────

/// One append-only entry: a command changed state at a point in time.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandEntry {
    /// Which command.
    pub command_id: CommandId,
    /// State it left, `None` for the intake row.
    pub from: Option<HumanCommandState>,
    /// State it entered.
    pub to: HumanCommandState,
    /// Why, for a refusal.
    pub reason: Option<RejectReason>,
    /// The revision mismatch waived at this transition, if any.
    ///
    /// Present whenever the check was waived — including when the same call
    /// went on to refuse the command for a different reason, because the
    /// waiver still happened and the audit trail says so.
    pub stale: Option<StaleObserved>,
    /// When the transition was recorded.
    pub at_ns: i64,
}

/// The current row for one command — the `human_commands` columns, in memory.
///
/// `intake` is kept beside `state` on purpose: the row may have moved on to
/// `DISPATCHED` or `APPLIED`, but a resend of the same `command_id` must get
/// back the judgement intake made, not the state the command reached
/// afterwards.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandRecord {
    command: HumanCommand,
    intake: CommandOutcome,
    state: HumanCommandState,
    rejection: Option<Rejection>,
    stale_observed: Vec<StaleObserved>,
    received_at_ns: i64,
    applied_at_ns: Option<i64>,
}

impl CommandRecord {
    /// The command as it was received.
    pub const fn command(&self) -> &HumanCommand {
        &self.command
    }

    /// The intake judgement, replayed for every resend.
    pub const fn intake(&self) -> &CommandOutcome {
        &self.intake
    }

    /// Current lifecycle state (`human_commands.state`).
    pub const fn state(&self) -> HumanCommandState {
        self.state
    }

    /// Current refusal, if the row is `REJECTED`
    /// (`human_commands.reject_reason`).
    pub const fn rejection(&self) -> Option<&Rejection> {
        self.rejection.as_ref()
    }

    /// Every revision mismatch this command was waived through, in the order
    /// they were observed (IN-0037 *"결과를 명확히 기록"*).
    ///
    /// Kept beside the final `APPLIED`/`REJECTED` state rather than consumed by
    /// it: a brake that ran against a target the operator had not seen is
    /// exactly the row someone has to be able to find afterwards. Empty for
    /// every command that matched the revision it expected.
    pub fn stale_observed(&self) -> &[StaleObserved] {
        &self.stale_observed
    }

    /// When the row was first written.
    pub const fn received_at_ns(&self) -> i64 {
        self.received_at_ns
    }

    /// When it was applied (`human_commands.applied_at_ns`), if it was.
    pub const fn applied_at_ns(&self) -> Option<i64> {
        self.applied_at_ns
    }
}

/// Whether the lifecycle allows `from -> to`.
///
/// `stock-domain` declares the four states but no transition table, so the
/// table lives here, next to the only code that moves a row.
/// `RECEIVED -> DISPATCHED -> APPLIED` is the happy path; `REJECTED` is
/// reachable from either non-terminal state; terminal rows never move again,
/// which is what makes a replayed broker-side retry or a second click harmless.
const fn can_transition(from: HumanCommandState, to: HumanCommandState) -> bool {
    matches!(
        (from, to),
        (HumanCommandState::Received, HumanCommandState::Dispatched)
            | (HumanCommandState::Received, HumanCommandState::Rejected)
            | (HumanCommandState::Dispatched, HumanCommandState::Applied)
            | (HumanCommandState::Dispatched, HumanCommandState::Rejected)
    )
}

/// The durable command book: one row per `command_id`, plus the append-only
/// list of everything that happened to it.
///
/// This is the in-memory shape of `human_commands`
/// (`stock-domain/migrations/human.sql`). It holds no connection and performs
/// no I/O — the executable slice persists these rows; the rules about which
/// rows may exist live here so they can be tested without a file.
#[derive(Clone, Debug, Default)]
pub struct CommandLedger {
    records: BTreeMap<CommandId, CommandRecord>,
    entries: Vec<CommandEntry>,
}

impl CommandLedger {
    /// An empty book.
    pub fn new() -> CommandLedger {
        CommandLedger::default()
    }

    /// Runs `IMP-60` §3 intake: expiry, then the class-aware revision check,
    /// then persist.
    ///
    /// A moved revision refuses a risk-increasing or neutral command
    /// (`STALE_COMMAND`) and is *waived* for a protection command, which is
    /// persisted `RECEIVED` with a [`StaleObserved`] on its row and on its
    /// entry ([`HumanCommandKind::fail_safe_when_stale`], IN-0037).
    ///
    /// Resending the same command returns the first verdict with
    /// [`IntakeVerdict::is_first`] `false` and appends nothing.
    ///
    /// # Errors
    ///
    /// * [`SurfaceError::CommandConflict`] — the id is taken by a different
    ///   command.
    /// * [`SurfaceError::InvalidField`] — `now_ns` is not positive, or it is
    ///   before the command claims to have been issued. A command from the
    ///   future is a clock incident, not an expiry judgement, and it is
    ///   refused without touching the book rather than recorded as a decision.
    pub fn intake(
        &mut self,
        command: HumanCommand,
        now_ns: i64,
        current_revision: u64,
    ) -> Result<IntakeVerdict, SurfaceError> {
        let now_ns = positive_ns("intake.now_ns", now_ns)?;
        if now_ns < command.issued_at_ns() {
            return Err(SurfaceError::invalid_field(
                "intake.now_ns",
                "must not be before the command's issued_at_ns",
            ));
        }
        if let Some(existing) = self.records.get(command.command_id()) {
            if existing.command() != &command {
                return Err(SurfaceError::CommandConflict {
                    command_id: command.command_id().to_string(),
                });
            }
            return Ok(IntakeVerdict {
                outcome: existing.intake().clone(),
                first: false,
            });
        }

        let outcome = if now_ns > command.expires_at_ns() {
            CommandOutcome::Rejected(rejection(
                RejectReason::Expired,
                "command TTL elapsed before intake",
            ))
        } else if current_revision == command.expected_revision() {
            CommandOutcome::Accepted(HumanCommandState::Received)
        } else if command.kind().fail_safe_when_stale() {
            CommandOutcome::AcceptedStale {
                state: HumanCommandState::Received,
                stale: Self::waived(
                    StaleStage::Intake,
                    command.expected_revision(),
                    current_revision,
                    now_ns,
                ),
            }
        } else {
            CommandOutcome::Rejected(rejection(
                RejectReason::StaleCommand,
                "target revision moved since the operator read it",
            ))
        };

        let stale = outcome.stale().cloned();
        let command_id = command.command_id().clone();
        self.entries.push(CommandEntry {
            command_id: command_id.clone(),
            from: None,
            to: outcome.state(),
            reason: outcome.rejection().map(Rejection::reason),
            stale: stale.clone(),
            at_ns: now_ns,
        });
        self.records.insert(
            command_id,
            CommandRecord {
                command,
                intake: outcome.clone(),
                state: outcome.state(),
                rejection: outcome.rejection().cloned(),
                stale_observed: stale.into_iter().collect(),
                received_at_ns: now_ns,
                applied_at_ns: None,
            },
        );
        Ok(IntakeVerdict {
            outcome,
            first: true,
        })
    }

    /// Hands a received command to the runtime, against the world as it is at
    /// `now_ns` and §4 evidence.
    ///
    /// The handoff, not intake, is the moment that matters, so §3's two checks
    /// run here again in §3's order against `now_ns` and `current_revision` —
    /// the *current* revision of the target, read at the handoff, not the one
    /// intake saw. A command whose TTL elapsed while it sat in `RECEIVED` is
    /// refused here whatever it asks for; one whose target moved in the
    /// meantime is refused unless it is a protection command, which is handed
    /// over with the mismatch recorded as a [`StaleObserved`] (IN-0037
    /// fail-safe clause, [`HumanCommandKind::fail_safe_when_stale`]). Then the
    /// class has the axes it needs ([`authorize`]) and the evidence is checked
    /// to be about this command — the same actor, the same revision, and
    /// gathered at a time that had already happened.
    ///
    /// A waived command is handed over exactly as the operator sent it. What it
    /// means against the state as it now is belongs to `runtime.evaluate`,
    /// outside this crate; a runtime that cannot carry it out records that
    /// through [`CommandLedger::reject`] on the same row. The waiver relaxes
    /// the revision check and nothing else — §4 evidence, the authenticated
    /// actor included, is still required in full.
    ///
    /// Every one of those failures is a durable `REJECTED` row on the same
    /// command and the same audit ledger (IN-0093: *"모든 명령은 동일
    /// HumanCommand/audit 원장 통과"*), returned as the
    /// [`CommandOutcome::Rejected`] intake would have returned rather than as
    /// an error — the operator clicked, and the ledger has to say what
    /// happened. A [`SurfaceError`] is reserved for calls the lifecycle never
    /// allows, which leave the book untouched.
    ///
    /// # Errors
    ///
    /// * [`SurfaceError::UnknownCommand`] — nothing was received under this id
    ///   (durable-before-action).
    /// * [`SurfaceError::IllegalTransition`] — the row is not `RECEIVED`.
    /// * [`SurfaceError::InvalidField`] — `now_ns` is not positive.
    pub fn dispatch(
        &mut self,
        command_id: &CommandId,
        evidence: &RiskApproval,
        now_ns: i64,
        current_revision: u64,
    ) -> Result<CommandOutcome, SurfaceError> {
        let now_ns = positive_ns("dispatch.now_ns", now_ns)?;
        let record = self
            .records
            .get(command_id)
            .ok_or_else(|| SurfaceError::UnknownCommand(command_id.to_string()))?;
        if !can_transition(record.state(), HumanCommandState::Dispatched) {
            return Err(SurfaceError::IllegalTransition {
                from: record.state(),
                to: HumanCommandState::Dispatched,
            });
        }

        let command = record.command();
        let moved = current_revision != command.expected_revision();
        let mut stale = None;
        let refusal = if now_ns > command.expires_at_ns() {
            Some(rejection(
                RejectReason::Expired,
                "command TTL elapsed before the runtime handoff",
            ))
        } else if moved && !command.kind().fail_safe_when_stale() {
            Some(rejection(
                RejectReason::StaleCommand,
                "target revision moved between intake and the runtime handoff",
            ))
        } else {
            if moved {
                stale = Some(Self::waived(
                    StaleStage::Dispatch,
                    command.expected_revision(),
                    current_revision,
                    now_ns,
                ));
            }
            match authorize(command.kind(), evidence) {
                Err(rejection) => Some(rejection),
                Ok(()) => Self::evidence_binding(command, evidence, now_ns),
            }
        };
        let outcome = match (refusal, stale.clone()) {
            (Some(rejection), _) => CommandOutcome::Rejected(rejection),
            (None, Some(stale)) => CommandOutcome::AcceptedStale {
                state: HumanCommandState::Dispatched,
                stale,
            },
            (None, None) => CommandOutcome::Accepted(HumanCommandState::Dispatched),
        };
        self.record_transition(command_id, &outcome, stale, now_ns);
        Ok(outcome)
    }

    /// Builds the record of a mismatch this ledger has just waived.
    ///
    /// Both [`StaleObserved`] invariants are established by the call sites: the
    /// two revisions were compared unequal one line earlier, and `now_ns` was
    /// validated positive on entry. Building the value from its parts rather
    /// than calling the fallible constructor keeps an impossible `Err` from
    /// turning into either an `unwrap` or a silently dropped audit record
    /// (`IMP-CODE-RULES` §10).
    const fn waived(
        stage: StaleStage,
        expected_revision: u64,
        current_revision: u64,
        at_ns: i64,
    ) -> StaleObserved {
        StaleObserved {
            stage,
            expected_revision,
            current_revision,
            at_ns,
        }
    }

    /// Checks that the evidence is about *this* command, at a time that had
    /// already happened when the command was dispatched.
    ///
    /// [`authorize`] proves the axes exist; this proves they belong together.
    /// Without it, a genuine approval for one position would authorise a
    /// command against another, and an authenticated session would authorise
    /// commands issued under someone else's name — which is exactly the
    /// "`issued_by` as authentication" failure in a different coat.
    ///
    /// # Who
    ///
    /// Both the authenticated session and the explicit confirmation are bound
    /// to [`HumanCommand::actor`], which makes them each other's: the person
    /// who clicked confirm is the person whose credential the surface verified.
    /// A confirmation collected from somebody else is not a second signature,
    /// it is somebody else's click; dual control, where it is wanted, is the
    /// separate [`ApprovalEvent::approver`] axis, which is deliberately *not*
    /// bound to the command actor.
    ///
    /// # When
    ///
    /// Every timestamp that authorises this dispatch must be at or before
    /// `now_ns`: future-dated evidence would let a wrong clock — or a forged
    /// field — satisfy §4 with something that has not happened (IN-0014 clock
    /// health, fail-safe on skew). The two axes that exist only for this
    /// command, the refresh the operator read and the confirmation they
    /// clicked, must additionally be at or after
    /// [`HumanCommand::issued_at_ns`]: a screen read before the command was
    /// issued is not "latest state refresh" for it.
    ///
    /// [`ActorAuth`] and [`ApprovalEvent`] carry no such lower bound on
    /// purpose — a session is authenticated before the click, and a standing
    /// approval is granted before the command it authorises. No freshness TTL
    /// is invented for either; §4 names none.
    fn evidence_binding(
        command: &HumanCommand,
        evidence: &RiskApproval,
        now_ns: i64,
    ) -> Option<Rejection> {
        if let Some(auth) = evidence.actor_auth()
            && auth.actor() != command.actor()
        {
            return Some(rejection(
                RejectReason::ActorMismatch,
                "actor_auth.actor is not the actor the command claims",
            ));
        }
        if let Some(confirm) = evidence.confirm()
            && confirm.actor() != command.actor()
        {
            return Some(rejection(
                RejectReason::ActorMismatch,
                "explicit_confirm.actor is not the actor the command claims; \
                 a separate approver belongs in approval_event.approver",
            ));
        }
        if let Some(refresh) = evidence.state_refresh()
            && refresh.read_model_revision() != command.expected_revision()
        {
            return Some(rejection(
                RejectReason::StateRefreshRevisionMismatch,
                "the read model refresh names a different revision than the command",
            ));
        }
        if let Some(revision) = evidence.expected_revision()
            && revision != command.expected_revision()
        {
            return Some(rejection(
                RejectReason::ExpectedRevisionMismatch,
                "the approved revision is not the revision the command carries",
            ));
        }

        let refresh_at_ns = evidence.state_refresh().map(StateRefresh::observed_at_ns);
        let confirm_at_ns = evidence.confirm().map(ExplicitConfirm::confirmed_at_ns);
        let not_yet: [(Option<i64>, &'static str); 4] = [
            (
                refresh_at_ns,
                "state_refresh.observed_at_ns is after the dispatch instant",
            ),
            (
                confirm_at_ns,
                "explicit_confirm.confirmed_at_ns is after the dispatch instant",
            ),
            (
                evidence.actor_auth().map(ActorAuth::verified_at_ns),
                "actor_auth.verified_at_ns is after the dispatch instant",
            ),
            (
                evidence.approval().map(ApprovalEvent::granted_at_ns),
                "approval_event.granted_at_ns is after the dispatch instant",
            ),
        ];
        for (at_ns, detail) in not_yet {
            if let Some(at_ns) = at_ns
                && at_ns > now_ns
            {
                return Some(rejection(RejectReason::FutureEvidence, detail));
            }
        }

        let before_the_command: [(Option<i64>, &'static str); 2] = [
            (
                refresh_at_ns,
                "state_refresh.observed_at_ns predates the command it is offered for",
            ),
            (
                confirm_at_ns,
                "explicit_confirm.confirmed_at_ns predates the command it is offered for",
            ),
        ];
        for (at_ns, detail) in before_the_command {
            if let Some(at_ns) = at_ns
                && at_ns < command.issued_at_ns()
            {
                return Some(rejection(RejectReason::EvidencePrecedesCommand, detail));
            }
        }
        None
    }

    /// Records that the runtime applied a dispatched command.
    ///
    /// # Errors
    ///
    /// * [`SurfaceError::UnknownCommand`] — no row under this id.
    /// * [`SurfaceError::IllegalTransition`] — the row is not `DISPATCHED`; a
    ///   command that was never handed over cannot have been carried out.
    /// * [`SurfaceError::InvalidField`] — the apply time precedes the row.
    pub fn apply(&mut self, command_id: &CommandId, now_ns: i64) -> Result<(), SurfaceError> {
        let now_ns = positive_ns("apply.now_ns", now_ns)?;
        let record = self
            .records
            .get(command_id)
            .ok_or_else(|| SurfaceError::UnknownCommand(command_id.to_string()))?;
        if !can_transition(record.state(), HumanCommandState::Applied) {
            return Err(SurfaceError::IllegalTransition {
                from: record.state(),
                to: HumanCommandState::Applied,
            });
        }
        if now_ns < record.received_at_ns() {
            return Err(SurfaceError::invalid_field(
                "apply.now_ns",
                "must not be before the command was received",
            ));
        }
        self.record_transition(
            command_id,
            &CommandOutcome::Accepted(HumanCommandState::Applied),
            None,
            now_ns,
        );
        Ok(())
    }

    /// Records a refusal decided outside intake — the runtime declined, or an
    /// operator withdrew the command.
    ///
    /// # Errors
    ///
    /// * [`SurfaceError::UnknownCommand`] — no row under this id.
    /// * [`SurfaceError::IllegalTransition`] — the row is already terminal.
    pub fn reject(
        &mut self,
        command_id: &CommandId,
        rejection: Rejection,
        now_ns: i64,
    ) -> Result<(), SurfaceError> {
        let now_ns = positive_ns("reject.now_ns", now_ns)?;
        let record = self
            .records
            .get(command_id)
            .ok_or_else(|| SurfaceError::UnknownCommand(command_id.to_string()))?;
        if !can_transition(record.state(), HumanCommandState::Rejected) {
            return Err(SurfaceError::IllegalTransition {
                from: record.state(),
                to: HumanCommandState::Rejected,
            });
        }
        self.record_transition(
            command_id,
            &CommandOutcome::Rejected(rejection),
            None,
            now_ns,
        );
        Ok(())
    }

    /// Writes one transition: the row's new state, any waived mismatch, and the
    /// append-only entry.
    ///
    /// `stale` is passed in rather than read off `outcome` because the two can
    /// differ: a protection command waived through the revision check and then
    /// refused by §4 ends as [`CommandOutcome::Rejected`], and the waiver it
    /// was granted on the way there is still part of what happened.
    ///
    /// Only called after the transition has been checked, so a missing record
    /// here would be a bug in this module rather than bad input; the `if let`
    /// keeps that impossible case from becoming a panic
    /// (`IMP-CODE-RULES` §10).
    fn record_transition(
        &mut self,
        command_id: &CommandId,
        outcome: &CommandOutcome,
        stale: Option<StaleObserved>,
        now_ns: i64,
    ) {
        if let Some(record) = self.records.get_mut(command_id) {
            let from = record.state;
            record.state = outcome.state();
            record.rejection = outcome.rejection().cloned();
            if let Some(stale) = stale.clone() {
                record.stale_observed.push(stale);
            }
            if outcome.state() == HumanCommandState::Applied {
                record.applied_at_ns = Some(now_ns);
            }
            self.entries.push(CommandEntry {
                command_id: command_id.clone(),
                from: Some(from),
                to: outcome.state(),
                reason: outcome.rejection().map(Rejection::reason),
                stale,
                at_ns: now_ns,
            });
        }
    }

    /// The row for one command.
    pub fn record(&self, command_id: &CommandId) -> Option<&CommandRecord> {
        self.records.get(command_id)
    }

    /// Every row, ordered by `command_id`.
    pub fn records(&self) -> impl Iterator<Item = (&CommandId, &CommandRecord)> {
        self.records.iter()
    }

    /// The append-only transition log, in the order it happened.
    pub fn entries(&self) -> &[CommandEntry] {
        &self.entries
    }

    /// How many rows the book holds.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the book is empty.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}
