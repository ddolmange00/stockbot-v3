//! Pure HumanCommand runtime contract. Storage and verified peer identity are
//! supplied by stock-host; stock-surface remains the only TTL/auth/revision kernel.
use serde::{Deserialize, Serialize};
use stock_domain::numeric::Fixed;
use stock_surface::{
    AccountId, ActorAuth, CommandId, CommandLedger, CommandOutcome, EntityKind, HumanCommand,
    HumanCommandKind, PayloadValue, RejectReason, Rejection, RiskApproval, RiskIncreasing,
    RiskReducing,
};

/// Immutable durable intake plus the evidence supplied by the trusted boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanRequest {
    /// Account the command was issued against.
    pub account: AccountId,
    /// The command exactly as it was durably taken in.
    pub command: HumanCommand,
    /// Approval evidence carrying the actor provenance verified at intake.
    pub evidence: RiskApproval,
    /// Wall-clock intake instant (ns) used by the TTL kernel.
    pub received_at_ns: i64,
    /// Runtime revision observed at intake, revalidated at apply time.
    pub intake_revision: u64,
}

/// The one live venue (`plan/impl/STAGE-BOUNDARIES.md` §9-4): what an OFF of an
/// account the deployment no longer declares is recorded against.
pub const LIVE_VENUE: &str = "TOSS";

/// What the host states of the command's account when it evaluates a
/// `LIVE_ENABLE` or a `LIVE_DISABLE` (§9-2): the live declaration the ON is
/// given for, and why the account may not be turned on now. `None` given to
/// [`evaluate`] = the account is not a declared live account with the live
/// link open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveOn {
    /// The venue it is declared on (`[[live]]`).
    pub venue: String,
    /// The sha256 of its declaration (`LiveVenueDecl::declaration_sha256`): an ON
    /// is ON for this declaration only.
    pub declaration_sha256: String,
    /// `CODE: detail` of the first reason the account may not be turned on —
    /// the live execd's status as the host read it, deny-only (lead 6e
    /// decision 1); `None` = nothing the host read refuses it. Never read for an
    /// OFF.
    pub refused: Option<String>,
}

/// Binds the actual peer credential, never a caller-provided issued_by field.
/// The transport verifies the principal; actor ids in this host are OS SIDs.
pub fn bind_peer(request: &HumanRequest, peer: &ActorAuth) -> bool {
    request.evidence.actor_auth().is_some_and(|auth| {
        auth.actor() == peer.actor()
            && auth.principal() == peer.principal()
            && auth.method() == peer.method()
            && auth.actor().as_str() == auth.principal()
    })
}

/// The authoritative per-account control snapshot. An invalid or contradicted
/// SQL row is an error, never this value with false flags filled in; an
/// account no control command ever reached has no row and is at its open
/// state — kill off, no pause (`STRATEGY.md` §8 부재=inactive).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountControl {
    /// Account this control row belongs to.
    pub account: AccountId,
    /// Monotonic revision of the control row.
    pub revision: u64,
    /// Kill switch engaged; only a human can release it, never this runtime.
    pub kill_engaged: bool,
    /// New risk is paused (`PauseNewRisk`).
    pub paused: bool,
    /// A reconcile handoff has been requested and not yet consumed.
    pub reconcile_requested: bool,
    /// Human-supplied reason for the current state.
    pub reason: String,
    /// Verified actor (OS SID) who produced the current state.
    pub actor: String,
    /// Unix seconds at which the kill switch was engaged (0 when not engaged).
    pub engaged_at_unix_s: i64,
    /// Instant (ns) of the last update to this row.
    pub updated_at_ns: i64,
}

/// Runtime-owned long lot. The supplied revision and quantity come from the
/// same locked snapshot that will persist the command receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PositionControl {
    /// Runtime position identifier targeted by protective commands.
    pub position_id: String,
    /// Account that owns the lot.
    pub account: AccountId,
    /// Instrument of the lot.
    pub instrument_id: String,
    /// Currently held long quantity from the locked snapshot.
    pub quantity: Fixed,
    /// Position revision from the same locked snapshot.
    pub revision: u64,
    /// Owner of management authority over the lot.
    pub management_owner: String,
    /// Entry decision that opened the lot.
    pub entry_decision_id: String,
}

/// An execution request, never permission to submit a live order. Execd records
/// it as durable evidence (dry handoff, or expired past its TTL); acting on it is
/// the remaining execd adapter slice, and no mode can be enabled by it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum HumanHandoff {
    /// Ask execd to reconcile the account against broker truth.
    Reconcile {
        /// Command that requested the reconcile.
        command_id: CommandId,
        /// Account to reconcile.
        account: AccountId,
    },
    /// Ask execd to reduce or exit an open long lot (risk-reducing only).
    Protect {
        /// Command that requested the protection.
        command_id: CommandId,
        /// Account that owns the lot.
        account: AccountId,
        /// Lot snapshot the quantity was validated against.
        position: PositionControl,
        /// Quantity to reduce; equals the lot quantity for an exit.
        quantity: Fixed,
        /// Command expiry (ns) the execd consumer must re-check.
        expires_at_ns: i64,
    },
}
impl HumanHandoff {
    /// Command that produced this handoff.
    pub fn command_id(&self) -> &CommandId {
        match self {
            Self::Reconcile { command_id, .. } | Self::Protect { command_id, .. } => command_id,
        }
    }
    /// Account the handoff applies to.
    pub fn account(&self) -> &AccountId {
        match self {
            Self::Reconcile { account, .. } | Self::Protect { account, .. } => account,
        }
    }
}

/// What a scoped kill covers (lead 46 2026-10-13): one strategy or one
/// instrument of the command's account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum KillScopeKind {
    /// Every position and entry of one strategy (`StrategyId`).
    #[serde(rename = "STRATEGY")]
    Strategy,
    /// Every position and entry of one instrument.
    #[serde(rename = "INSTRUMENT")]
    Instrument,
}

impl KillScopeKind {
    /// Stable contract string (`kill_scopes.scope_kind`).
    pub const fn code(self) -> &'static str {
        match self {
            KillScopeKind::Strategy => "STRATEGY",
            KillScopeKind::Instrument => "INSTRUMENT",
        }
    }

    /// The kind named by `code`.
    pub fn from_code(code: &str) -> Option<KillScopeKind> {
        match code {
            "STRATEGY" => Some(KillScopeKind::Strategy),
            "INSTRUMENT" => Some(KillScopeKind::Instrument),
            _ => None,
        }
    }
}

/// One scoped kill's scope: its kind and the strategy or instrument id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KillScope {
    /// Strategy or instrument.
    pub kind: KillScopeKind,
    /// The strategy id or the instrument id, verbatim.
    pub id: String,
}

/// Effect of an accepted command. Account controls are applied by the host in
/// the same transaction as the receipt; handoffs travel to execd as evidence;
/// lifecycle effects are carried out by the host after that receipt is durable.
// A receipt value built once per command; the protective handoff carries the
// lot snapshot it was validated against, so the size gap is the evidence itself.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", deny_unknown_fields)]
pub enum HumanEffect {
    /// Engage the account kill switch.
    KillActivate,
    /// Pause new risk for the account.
    PauseNewRisk,
    /// Release the account's engaged kill switch (`STRATEGY.md` §8: 해제
    /// 수동). The pause the kill carried stays; lifting it is
    /// [`HumanEffect::ResumeNewRisk`]. The host refuses it when no kill is
    /// engaged, so a release never writes a row for nothing.
    KillRelease,
    /// Lift the account's new-risk pause. The host refuses it while the kill
    /// switch is engaged or when no pause is in force.
    ResumeNewRisk,
    /// Engage a scoped kill (lead 46 2026-10-13): new risk of the scope
    /// refused, its resting buys withdrawn, exits never held.
    KillScopeActivate {
        /// The scope.
        scope: KillScope,
    },
    /// Release an engaged scoped kill (manual, as [`HumanEffect::KillRelease`]).
    /// The host refuses it when the scope is not engaged.
    KillScopeRelease {
        /// The scope.
        scope: KillScope,
    },
    /// Take this runtime out of service through its own shutdown plan. Not a
    /// handoff: the host that persisted this receipt is the process that drains.
    Drain,
    /// Drain and complete the shutdown (IN-0093 controlled shutdown).
    Stop,
    /// Execution request recorded for execd; never a live-order permission.
    Handoff(HumanHandoff),
    /// Turn the account's ON on (§9-2): the approval row human.sqlite's
    /// writer appends with this receipt (`live_account_approvals`), for this
    /// declaration. No account control row moves.
    LiveEnable {
        /// The venue the account is declared on.
        venue: String,
        /// Its declaration's sha256 (lowercase hex).
        declaration_sha256: String,
    },
    /// Turn the account's ON off (§9-2): its new risk stops, its protection
    /// goes on. No account control row moves.
    LiveDisable {
        /// The venue the account is declared on, or [`LIVE_VENUE`] for one the
        /// deployment no longer declares (an ON of it could come back with it).
        venue: String,
    },
}

/// Stored atomically with the effect. Returning an existing receipt precedes
/// any time check: an ACK lost yesterday must not undo yesterday's action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanReceipt {
    /// The intake this receipt answers.
    pub request: HumanRequest,
    /// Instant (ns) at which the command was evaluated.
    pub evaluated_at_ns: i64,
    /// Runtime revision the command was evaluated against.
    pub revision: u64,
    /// Kernel dispatch outcome (TTL/auth/revision verdict).
    pub dispatch: CommandOutcome,
    /// Effect to apply, or the rejection that stopped it.
    pub result: Result<HumanEffect, Rejection>,
    /// Control row after the effect was applied, when the host persisted one.
    pub control_after: Option<AccountControl>,
}

/// Build a `RuntimeRefused` rejection with the given detail.
pub fn refusal(detail: &str) -> Result<Rejection, stock_surface::SurfaceError> {
    Rejection::new(RejectReason::RuntimeRefused, detail)
}

/// Apply-time revalidation uses the original intake and the actual runtime
/// revision. Protection may waive a stale revision, but never expiry or auth.
/// `live` is the host's statement of the account's live declaration
/// ([`LiveOn`]), read by a `LIVE_ENABLE` and a `LIVE_DISABLE` alone.
pub fn evaluate(
    request: &HumanRequest,
    peer: &ActorAuth,
    now_ns: i64,
    revision: u64,
    position: Option<&PositionControl>,
    live: Option<&LiveOn>,
) -> Result<HumanReceipt, stock_surface::SurfaceError> {
    let mut kernel = CommandLedger::new();
    let intake = kernel.intake(
        request.command.clone(),
        request.received_at_ns,
        request.intake_revision,
    )?;
    let dispatch = if intake.state() == stock_domain::human::HumanCommandState::Rejected {
        intake.outcome().clone()
    } else {
        kernel.dispatch(
            request.command.command_id(),
            &request.evidence,
            now_ns,
            revision,
        )?
    };
    let result = if !bind_peer(request, peer) {
        Err(Rejection::new(
            RejectReason::ActorMismatch,
            "verified IPC peer does not own stored actor provenance",
        )?)
    } else if let Some(rejected) = dispatch.rejection() {
        Err(rejected.clone())
    } else if let Some(refused) = live_refusal(request, live) {
        Err(refusal(&refused)?)
    } else {
        match effect(request, position, live) {
            Ok(effect) => Ok(effect),
            Err(why) => Err(refusal(why)?),
        }
    };
    Ok(HumanReceipt {
        request: request.clone(),
        evaluated_at_ns: now_ns,
        revision,
        dispatch,
        result,
        control_after: None,
    })
}

/// An account-scoped command names its account as the SYSTEM target and
/// carries nothing else: no payload can be reinterpreted as a scope.
fn account_target(request: &HumanRequest) -> Result<(), &'static str> {
    let command = &request.command;
    if command.target().kind() != EntityKind::System
        || command.target().id().as_str() != request.account.as_str()
        || !command.payload().is_empty()
    {
        return Err("account controls require SYSTEM target equal to account and an empty payload");
    }
    Ok(())
}

/// The scope a scoped-kill command names: a SYSTEM target equal to the
/// account, and exactly the payload `scope_kind` (`STRATEGY` | `INSTRUMENT`)
/// and a non-blank `scope_id`.
fn scope_target(request: &HumanRequest) -> Result<KillScope, &'static str> {
    let command = &request.command;
    if command.target().kind() != EntityKind::System
        || command.target().id().as_str() != request.account.as_str()
        || command.payload().iter().count() != 2
    {
        return Err(
            "scoped kills require SYSTEM target equal to account and a payload of scope_kind and scope_id",
        );
    }
    let text = |key: &str| match command.payload().get(key) {
        Some(PayloadValue::Text(text)) => Some(text.trim().to_owned()),
        _ => None,
    };
    let kind = text("scope_kind")
        .as_deref()
        .and_then(KillScopeKind::from_code)
        .ok_or("scope_kind must be STRATEGY or INSTRUMENT")?;
    let id = text("scope_id")
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .ok_or("scope_id must be a non-blank id of at most 256 bytes")?;
    Ok(KillScope { kind, id })
}

/// Why a `LIVE_ENABLE` may not turn its account on (§9-2, lead 6e decision 1):
/// the account is no declared live account with the live link open
/// (`LIVE_ACCOUNT_UNDECLARED`), or the host read a reason in the live execd's
/// status ([`LiveOn::refused`], its code passed through). Every other command
/// — a `LIVE_DISABLE` included — is never refused here.
fn live_refusal(request: &HumanRequest, live: Option<&LiveOn>) -> Option<String> {
    if request.command.kind() != HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable) {
        return None;
    }
    match live {
        None => Some(format!(
            "LIVE_ACCOUNT_UNDECLARED: {} is not a live account the deployment declares with \
             the live link open",
            request.account.as_str()
        )),
        Some(live) => live.refused.clone(),
    }
}

fn effect(
    request: &HumanRequest,
    position: Option<&PositionControl>,
    live: Option<&LiveOn>,
) -> Result<HumanEffect, &'static str> {
    let command = &request.command;
    let kind = match command.kind() {
        HumanCommandKind::RiskReducing(RiskReducing::KillScopeActivate) => {
            return Ok(HumanEffect::KillScopeActivate {
                scope: scope_target(request)?,
            });
        }
        // §9-2: OFF never reads the live execd's status — a brake.
        HumanCommandKind::RiskReducing(RiskReducing::LiveDisable) => {
            account_target(request)?;
            return Ok(HumanEffect::LiveDisable {
                venue: live.map_or_else(|| LIVE_VENUE.to_owned(), |live| live.venue.clone()),
            });
        }
        HumanCommandKind::RiskReducing(kind) => kind,
        // The two manual brake releases `STRATEGY.md` §8 asks for. They reach
        // this point only with all five `IMP-60` §4 axes bound to this command
        // and its revision unmoved (the kernel refuses a stale risk increase).
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease) => {
            account_target(request)?;
            return Ok(HumanEffect::KillRelease);
        }
        HumanCommandKind::RiskIncreasing(RiskIncreasing::ResumeNewRisk) => {
            account_target(request)?;
            return Ok(HumanEffect::ResumeNewRisk);
        }
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillScopeRelease) => {
            return Ok(HumanEffect::KillScopeRelease {
                scope: scope_target(request)?,
            });
        }
        // §9-2: all five axes bound and the revision unmoved (the kernel's), the account
        // a declared live one and nothing the host read refusing it (`live_refusal`).
        HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable) => {
            account_target(request)?;
            let live = live.ok_or("live enable without the account's live declaration")?;
            return Ok(HumanEffect::LiveEnable {
                venue: live.venue.clone(),
                declaration_sha256: live.declaration_sha256.clone(),
            });
        }
        HumanCommandKind::RiskIncreasing(
            RiskIncreasing::Add
            | RiskIncreasing::NewEntry
            | RiskIncreasing::OrderCancel
            | RiskIncreasing::OrderModify,
        )
        | HumanCommandKind::Neutral(_) => {
            return Err("risk-increasing and unsupported commands are disabled");
        }
    };
    // Account-scoped commands, matched exhaustively: a new brake cannot inherit
    // another one's effect by falling into a catch-all arm.
    let account_scoped = match kind {
        RiskReducing::KillActivate => Some(HumanEffect::KillActivate),
        RiskReducing::PauseNewRisk => Some(HumanEffect::PauseNewRisk),
        RiskReducing::Drain => Some(HumanEffect::Drain),
        RiskReducing::Stop => Some(HumanEffect::Stop),
        RiskReducing::RequestReconcile => Some(HumanEffect::Handoff(HumanHandoff::Reconcile {
            command_id: command.command_id().clone(),
            account: request.account.clone(),
        })),
        RiskReducing::Reduce | RiskReducing::Exit => None,
        // Answered above, with its scope.
        RiskReducing::KillScopeActivate => {
            return Err("scoped kill reached the account arm");
        }
        // Answered above.
        RiskReducing::LiveDisable => return Err("live disable reached the account arm"),
    };
    if let Some(effect) = account_scoped {
        account_target(request)?;
        return Ok(effect);
    }
    let position = position.ok_or("protective target is not an open long position")?;
    if command.target().kind() != EntityKind::Position
        || command.target().id().as_str() != position.position_id
        || position.account != request.account
        || position.quantity.raw() <= 0
    {
        return Err("protective target/account mismatch or non-long position");
    }
    let quantity = match kind {
        RiskReducing::Exit if command.payload().is_empty() => position.quantity,
        RiskReducing::Reduce if command.payload().iter().count() == 1 => {
            match command.payload().get("qty") {
                Some(PayloadValue::Amount(qty))
                    if qty.raw() > 0
                        && qty.scale() == position.quantity.scale()
                        && qty.raw() <= position.quantity.raw() =>
                {
                    *qty
                }
                _ => {
                    return Err(
                        "reduce qty must be positive, exact-scale and bounded by the current lot",
                    );
                }
            }
        }
        _ => return Err("invalid protective payload; no automatic reinterpretation"),
    };
    Ok(HumanEffect::Handoff(HumanHandoff::Protect {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        quantity,
        expires_at_ns: command.expires_at_ns(),
    }))
}
