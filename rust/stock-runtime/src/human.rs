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

// ── human orders (`plan/impl/STAGE-BOUNDARIES.md` §9-3) ──────────────────────

/// How a human order is priced (payload `order_type`). A person's new order is a `LIMIT` (T2.6,
/// owner decision 2026-10-18 #8 — the payload reader refuses `MARKET`); `Market` stays the type an
/// order already placed may have (a system protective sell, or an order placed before T2.6) as
/// the host reads it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanOrderType {
    /// At the market.
    #[serde(rename = "MARKET")]
    Market,
    /// At its limit price or better.
    #[serde(rename = "LIMIT")]
    Limit,
}

/// How long a human order lives (payload `tif`; `DAY` when absent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanTif {
    /// Until the regular session ends.
    #[serde(rename = "DAY")]
    Day,
    /// KR: the opening single-price auction only.
    #[serde(rename = "OPG")]
    Opg,
    /// US: the closing auction — a `LIMIT` order only.
    #[serde(rename = "CLS")]
    Cls,
}

/// A human order's pricing as its command states it: its type, its limit price exactly when
/// `LIMIT` (the market's price scale), its time in force. Which market takes `OPG` or `CLS`, the
/// tick, the price band and the buying power are the runner's and the preflight's to judge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanOrder {
    /// `MARKET` or `LIMIT`.
    pub order_type: HumanOrderType,
    /// The limit price; present exactly when `LIMIT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_price: Option<Fixed>,
    /// Its time in force.
    pub tif: HumanTif,
}

/// The playbook a human entry's lot is managed by (`NEW_ENTRY` payload `playbook`, lead 6e
/// 10-14): that playbook's zone machine on the scan's zones of the instrument. Absent = no
/// playbook — the non-playbook management of the converted lots, no zone machine. The system
/// never infers one for a person's trade (`AGENTS.md` §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanPlaybook {
    /// `PB_PULL` (`stock_strategy::playbook::Playbook::Pull`).
    #[serde(rename = "PB_PULL")]
    Pull,
    /// `PB_BRK` (`stock_strategy::playbook::Playbook::Brk`).
    #[serde(rename = "PB_BRK")]
    Brk,
}

impl HumanPlaybook {
    /// The playbook's code — `stock_strategy::playbook::Playbook::code`'s spelling.
    pub const fn code(self) -> &'static str {
        match self {
            HumanPlaybook::Pull => "PB_PULL",
            HumanPlaybook::Brk => "PB_BRK",
        }
    }

    /// The playbook `code` names; `None` for any other word.
    pub fn from_code(code: &str) -> Option<HumanPlaybook> {
        [HumanPlaybook::Pull, HumanPlaybook::Brk]
            .into_iter()
            .find(|playbook| playbook.code() == code)
    }
}

/// Buy or sell, as an order the host read states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HumanSide {
    /// A `BUY`.
    #[serde(rename = "BUY")]
    Buy,
    /// A `SELL`.
    #[serde(rename = "SELL")]
    Sell,
}

/// An order as the host read it in the transaction that evaluates an `ORDER` command
/// (`ORDER_CANCEL`, `ORDER_MODIFY`): enough to refuse one that is not a working human order of
/// the command's account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderControl {
    /// The order's intent id — the command's target.
    pub intent_id: String,
    /// Account of the order.
    pub account: AccountId,
    /// Instrument of the order.
    pub instrument_id: String,
    /// The lot it was placed for (`<account>:<lot id>`).
    pub position_id: String,
    /// Its side.
    pub side: HumanSide,
    /// Its type as placed.
    pub order_type: HumanOrderType,
    /// Its limit price as placed; present exactly when `LIMIT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_price: Option<Fixed>,
    /// Ordered quantity.
    pub quantity: Fixed,
    /// Filled so far, at the quantity's scale.
    pub filled: Fixed,
    /// Working at the venue: not ended and no cancel pending (nor its state unknown).
    pub working: bool,
    /// Its plan's actor is a human (`ActionActor::Human`): only a human order is cancelled or
    /// corrected by a command (§9-3).
    pub human: bool,
    /// A person's take-profit (`HUMAN_TP`, §9-3 U9): its correction moves its limit price alone —
    /// its size is the lot's — and its cancel retires the line.
    #[serde(default, skip_serializing_if = "is_false")]
    pub take_profit: bool,
}

const fn is_false(value: &bool) -> bool {
    !*value
}

/// An execution request, never permission to submit a live order. Execd records
/// it as durable evidence (dry handoff, or expired past its TTL); the runner acts on
/// it — its orders go out through the tick commit and execd's preflight like every
/// other (§9-3, no bypass) — and no mode can be enabled by it.
// A record written once per command; an order handoff carries the order or lot it
// was validated against, so the size gap is the evidence itself.
#[allow(clippy::large_enum_variant)]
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
        /// How the sell is priced (§9-3 `order_type`, `limit_price`, `tif`); absent = a
        /// marketable protective sell, as before the order fields.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        order: Option<HumanOrder>,
    },
    /// Open a lot by a human order (`NEW_ENTRY`, §9-3): a `BUY` of the instrument the runner
    /// issues under the built-in `HUMAN_MANUAL` package, managed from its fill with
    /// `stop_line` as its initial stop.
    Entry {
        /// Command that asked for the entry.
        command_id: CommandId,
        /// Account the lot opens in.
        account: AccountId,
        /// The runner's instrument id.
        instrument_id: String,
        /// Shares to buy (whole).
        quantity: Fixed,
        /// How it is priced.
        order: HumanOrder,
        /// The lot's initial stop (`H = X`), below the entry.
        stop_line: Fixed,
        /// The person's take-profit: a resting `LIMIT` sell of the lot once filled
        /// (`HUMAN_TP`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp_line: Option<Fixed>,
        /// The playbook the lot is managed by; absent = none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        playbook: Option<HumanPlaybook>,
        /// The popup's second amount confirmation (the order's `confirm_high_value`).
        #[serde(default, skip_serializing_if = "is_false")]
        confirm_high_value: bool,
        /// Command expiry (ns): not issued by then, never issued.
        expires_at_ns: i64,
    },
    /// Add to an open lot by a human order (`ADD`, §9-3): a `BUY` of the lot's instrument.
    Add {
        /// Command that asked for the add.
        command_id: CommandId,
        /// Account that owns the lot.
        account: AccountId,
        /// Lot snapshot the add was validated against.
        position: PositionControl,
        /// Shares to buy (the lot's scale).
        quantity: Fixed,
        /// How it is priced.
        order: HumanOrder,
        /// The popup's second amount confirmation.
        #[serde(default, skip_serializing_if = "is_false")]
        confirm_high_value: bool,
        /// Command expiry (ns): not issued by then, never issued.
        expires_at_ns: i64,
    },
    /// Cancel a working human order (`ORDER_CANCEL`, §9-3).
    Cancel {
        /// Command that asked for the cancel.
        command_id: CommandId,
        /// Account of the order.
        account: AccountId,
        /// The order as it was read when the command was evaluated.
        order: OrderControl,
        /// Command expiry (ns): not sent by then, never sent.
        expires_at_ns: i64,
    },
    /// Correct a working human order (`ORDER_MODIFY`, §9-3): cancelled, then — once the cancel
    /// is acknowledged — replaced by an order for the new total less what filled meanwhile
    /// (none when that is not above zero), at the new limit price.
    Modify {
        /// Command that asked for the correction.
        command_id: CommandId,
        /// Account of the order.
        account: AccountId,
        /// The order as it was read when the command was evaluated.
        order: OrderControl,
        /// The new total quantity; absent = the order's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quantity: Option<Fixed>,
        /// The new limit price; absent = the order's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit_price: Option<Fixed>,
        /// The popup's second amount confirmation of the corrected amount (lead 6e 10-15): the
        /// replacement carries this, never the original command's.
        #[serde(default, skip_serializing_if = "is_false")]
        confirm_high_value: bool,
        /// Command expiry (ns): its cancel not asked by then, never asked.
        expires_at_ns: i64,
    },
    /// Raise a held lot's stop (`STOP_RAISE`, §9-3, lead 6e 2026-10-15) to the person's line:
    /// raise-only — the runner refuses one not above the stop in force.
    StopRaise {
        /// Command that asked for the raise.
        command_id: CommandId,
        /// Account of the lot.
        account: AccountId,
        /// The lot as it was read when the command was evaluated.
        position: PositionControl,
        /// The new stop, at the lot's price scale.
        stop: Fixed,
        /// Command expiry (ns): not applied by then, never applied.
        expires_at_ns: i64,
    },
    /// Set, move or retire a held lot's take-profit line (`TP_LINE`, §9-3, audit #5 HIGH-2,
    /// lead 6e 2026-10-15): a line management watches, never an order resting at the broker.
    TpLine {
        /// Command that asked for it.
        command_id: CommandId,
        /// Account of the lot.
        account: AccountId,
        /// The lot as it was read when the command was evaluated.
        position: PositionControl,
        /// The line, at the lot's price scale; absent = retire it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<Fixed>,
        /// Command expiry (ns): not applied by then, never applied.
        expires_at_ns: i64,
    },
}
impl HumanHandoff {
    /// Command that produced this handoff.
    pub fn command_id(&self) -> &CommandId {
        match self {
            Self::Reconcile { command_id, .. }
            | Self::Protect { command_id, .. }
            | Self::Entry { command_id, .. }
            | Self::Add { command_id, .. }
            | Self::Cancel { command_id, .. }
            | Self::Modify { command_id, .. }
            | Self::StopRaise { command_id, .. }
            | Self::TpLine { command_id, .. } => command_id,
        }
    }
    /// Account the handoff applies to.
    pub fn account(&self) -> &AccountId {
        match self {
            Self::Reconcile { account, .. }
            | Self::Protect { account, .. }
            | Self::Entry { account, .. }
            | Self::Add { account, .. }
            | Self::Cancel { account, .. }
            | Self::Modify { account, .. }
            | Self::StopRaise { account, .. }
            | Self::TpLine { account, .. } => account,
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
/// `position` and `order` are what the host read of a `POSITION` or `ORDER` target
/// in the evaluating transaction; `live` is the host's statement of the account's
/// live declaration ([`LiveOn`]), read by a `LIVE_ENABLE` and a `LIVE_DISABLE` alone.
pub fn evaluate(
    request: &HumanRequest,
    peer: &ActorAuth,
    now_ns: i64,
    revision: u64,
    position: Option<&PositionControl>,
    order: Option<&OrderControl>,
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
        match effect(request, position, order, live) {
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
    order: Option<&OrderControl>,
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
        // §9-3 (lead 6e 10-15): a brake on one held lot, waived a moved revision as every
        // reduction is; raise-only is the runner's to judge against the stop in force.
        HumanCommandKind::RiskReducing(RiskReducing::StopRaise) => {
            return stop_raise(request, held(request, position)?);
        }
        // §9-3 (audit #5 HIGH-2): a held lot's take-profit line, waived a moved revision as
        // every reduction is; what it moves is the runner's to judge against the line in force.
        HumanCommandKind::RiskReducing(RiskReducing::TpLine) => {
            return tp_line(request, held(request, position)?);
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
        // a declared live account and nothing the host read refusing it (`live_refusal`).
        HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable) => {
            account_target(request)?;
            let live = live.ok_or("live enable without the account's live declaration")?;
            return Ok(HumanEffect::LiveEnable {
                venue: live.venue.clone(),
                declaration_sha256: live.declaration_sha256.clone(),
            });
        }
        // §9-3: a person's orders, with all five axes bound and the revision unmoved. What
        // the runner and the preflight judge — the instrument, the tick, the band, the buying
        // power, the venue and its ON — stays theirs: the order goes out through the tick
        // commit and execd's checks like every other.
        HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry) => return new_entry(request),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::Add) => {
            return add(request, held(request, position)?);
        }
        HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderCancel) => {
            let order = human_order(request, order)?;
            if !command.payload().is_empty() {
                return Err("an order cancel carries no payload");
            }
            return Ok(HumanEffect::Handoff(HumanHandoff::Cancel {
                command_id: command.command_id().clone(),
                account: request.account.clone(),
                order: order.clone(),
                expires_at_ns: command.expires_at_ns(),
            }));
        }
        HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderModify) => {
            return modify(request, human_order(request, order)?);
        }
        HumanCommandKind::Neutral(_) => {
            return Err("neutral commands have no runtime effect");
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
        RiskReducing::StopRaise => return Err("stop raise reached the account arm"),
        RiskReducing::TpLine => return Err("take-profit line reached the account arm"),
    };
    if let Some(effect) = account_scoped {
        account_target(request)?;
        return Ok(effect);
    }
    let position = held(request, position)?;
    let quantity = match kind {
        RiskReducing::Exit => {
            only_keys(
                request,
                &["order_type", "limit_price", "tif", "confirm_high_value"],
            )?;
            position.quantity
        }
        RiskReducing::Reduce => {
            only_keys(
                request,
                &[
                    "qty",
                    "order_type",
                    "limit_price",
                    "tif",
                    "confirm_high_value",
                ],
            )?;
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
    let order = order_fields(request)?;
    // A sell is always sent confirmed (the venue's rule); the key is only checked here.
    confirmed(request)?;
    Ok(HumanEffect::Handoff(HumanHandoff::Protect {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        quantity,
        expires_at_ns: command.expires_at_ns(),
        order,
    }))
}

/// The open long lot a `POSITION` command names: its target, of the command's account.
fn held<'p>(
    request: &HumanRequest,
    position: Option<&'p PositionControl>,
) -> Result<&'p PositionControl, &'static str> {
    let position = position.ok_or("the target is not an open long position")?;
    let command = &request.command;
    if command.target().kind() != EntityKind::Position
        || command.target().id().as_str() != position.position_id
        || position.account != request.account
        || position.quantity.raw() <= 0
    {
        return Err("position target/account mismatch or non-long position");
    }
    Ok(position)
}

/// The working human order an `ORDER` command names (§9-3: human-origin orders only).
fn human_order<'o>(
    request: &HumanRequest,
    order: Option<&'o OrderControl>,
) -> Result<&'o OrderControl, &'static str> {
    let order = order.ok_or("the target is no order of this runtime")?;
    let command = &request.command;
    if command.target().kind() != EntityKind::Order
        || command.target().id().as_str() != order.intent_id
        || order.account != request.account
    {
        return Err("order target/account mismatch");
    }
    if !order.human {
        return Err("only a human order is cancelled or corrected by a command");
    }
    if !order.working {
        return Err("the order is not working: ended, a cancel pending, or its state unknown");
    }
    Ok(order)
}

/// Refuses a payload key `request`'s kind does not take: nothing is reinterpreted.
fn only_keys(request: &HumanRequest, keys: &[&str]) -> Result<(), &'static str> {
    if request
        .command
        .payload()
        .iter()
        .all(|(key, _)| keys.contains(&key.as_str()))
    {
        Ok(())
    } else {
        Err("the payload carries a key this command does not take")
    }
}

/// The payload's text under `key`, trimmed; `None` when absent.
fn text<'r>(request: &'r HumanRequest, key: &str) -> Result<Option<&'r str>, &'static str> {
    match request.command.payload().get(key) {
        None => Ok(None),
        Some(PayloadValue::Text(text)) => Ok(Some(text.trim())),
        Some(_) => Err("an order word is not text"),
    }
}

/// The payload's positive amount under `key`; `None` when absent.
fn amount(request: &HumanRequest, key: &str) -> Result<Option<Fixed>, &'static str> {
    match request.command.payload().get(key) {
        None => Ok(None),
        Some(PayloadValue::Amount(value)) if value.raw() > 0 => Ok(Some(*value)),
        Some(_) => Err("an order amount must be a positive amount"),
    }
}

/// The popup's second amount confirmation (`confirm_high_value`: the count 1, or absent).
fn confirmed(request: &HumanRequest) -> Result<bool, &'static str> {
    match request.command.payload().get("confirm_high_value") {
        None => Ok(false),
        Some(PayloadValue::Count(1)) => Ok(true),
        Some(_) => Err("confirm_high_value is the count 1 or absent"),
    }
}

/// The order fields of `request` (§9-3): `order_type` — `LIMIT` only (T2.6, owner decision
/// 2026-10-18 #8: a person's orders are limit orders; `MARKET` is refused whoever sends it) —
/// with its `limit_price`, `tif` (`DAY` when absent). `None` when it states no `order_type` and
/// no other order field — a sell's marketable default, the protective sell the runtime prices
/// itself (the desk door sends none since T2.6; the break-glass console may).
fn order_fields(request: &HumanRequest) -> Result<Option<HumanOrder>, &'static str> {
    let order_type = match text(request, "order_type")? {
        None => {
            return if amount(request, "limit_price")?.is_some() || text(request, "tif")?.is_some() {
                Err("a limit price or a time in force needs its order type")
            } else {
                Ok(None)
            };
        }
        Some("MARKET") => {
            return Err("a person's order is a LIMIT order: MARKET is no longer taken (T2.6)");
        }
        Some("LIMIT") => HumanOrderType::Limit,
        Some(_) => return Err("order_type must be LIMIT"),
    };
    let limit_price = amount(request, "limit_price")?;
    match (order_type, limit_price) {
        (HumanOrderType::Limit, None) => return Err("a LIMIT order needs its limit price"),
        (HumanOrderType::Market, Some(_)) => return Err("a MARKET order carries no limit price"),
        _ => {}
    }
    let tif = match text(request, "tif")? {
        None | Some("DAY") => HumanTif::Day,
        Some("OPG") => HumanTif::Opg,
        Some("CLS") if order_type == HumanOrderType::Limit => HumanTif::Cls,
        Some("CLS") => return Err("a close order (CLS) is a LIMIT order"),
        Some(_) => return Err("tif must be DAY, OPG or CLS"),
    };
    Ok(Some(HumanOrder {
        order_type,
        limit_price,
        tif,
    }))
}

/// `NEW_ENTRY` (§9-3): a `BUY` of an instrument with its stop line, targeting its account.
fn new_entry(request: &HumanRequest) -> Result<HumanEffect, &'static str> {
    let command = &request.command;
    if command.target().kind() != EntityKind::System
        || command.target().id().as_str() != request.account.as_str()
    {
        return Err("a new entry targets its account (SYSTEM)");
    }
    only_keys(
        request,
        &[
            "instrument_id",
            "side",
            "order_type",
            "qty",
            "limit_price",
            "tif",
            "stop_line",
            "tp_line",
            "confirm_high_value",
            "playbook",
        ],
    )?;
    let instrument_id = text(request, "instrument_id")?
        .filter(|id| !id.is_empty() && id.len() <= 32)
        .ok_or("a new entry names its instrument")?;
    if text(request, "side")? != Some("BUY") {
        return Err("a new entry is a BUY");
    }
    let order = order_fields(request)?.ok_or("a new entry states its order type")?;
    let quantity = amount(request, "qty")?
        .filter(|qty| qty.scale() == 0)
        .ok_or("a new entry's quantity is whole shares")?;
    let stop_line = amount(request, "stop_line")?.ok_or("a new entry states its stop line")?;
    let tp_line = amount(request, "tp_line")?;
    lines(order, stop_line, tp_line)?;
    let playbook = match text(request, "playbook")? {
        None => None,
        Some(code) => {
            Some(HumanPlaybook::from_code(code).ok_or("playbook must be PB_PULL or PB_BRK")?)
        }
    };
    Ok(HumanEffect::Handoff(HumanHandoff::Entry {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        instrument_id: instrument_id.to_owned(),
        quantity,
        order,
        stop_line,
        tp_line,
        playbook,
        confirm_high_value: confirmed(request)?,
        expires_at_ns: command.expires_at_ns(),
    }))
}

/// A `BUY`'s lines (§9-3): the take-profit above the stop, at its scale, and — for a `LIMIT` —
/// the stop below and the take-profit above the limit, at the limit's scale. A `MARKET` entry's
/// lines are judged against the price the runner reserves for it (lead 6e D2).
fn lines(order: HumanOrder, stop_line: Fixed, tp_line: Option<Fixed>) -> Result<(), &'static str> {
    if let Some(tp) = tp_line
        && (tp.scale() != stop_line.scale() || tp.raw() <= stop_line.raw())
    {
        return Err("the take-profit line is above the stop line, at its scale");
    }
    if let Some(limit) = order.limit_price
        && (limit.scale() != stop_line.scale()
            || stop_line.raw() >= limit.raw()
            || tp_line.is_some_and(|tp| tp.raw() <= limit.raw()))
    {
        return Err(
            "a LIMIT entry's stop line is below its limit and its take-profit above it, at the \
             limit's scale",
        );
    }
    Ok(())
}

/// `ADD` (§9-3): a `BUY` of the lot's instrument for the lot.
fn add(request: &HumanRequest, position: &PositionControl) -> Result<HumanEffect, &'static str> {
    only_keys(
        request,
        &[
            "order_type",
            "qty",
            "limit_price",
            "tif",
            "confirm_high_value",
        ],
    )?;
    let order = order_fields(request)?.ok_or("an add states its order type")?;
    let quantity = amount(request, "qty")?
        .filter(|qty| qty.scale() == position.quantity.scale())
        .ok_or("an add's quantity is whole shares at the lot's scale")?;
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::Add {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        quantity,
        order,
        confirm_high_value: confirmed(request)?,
        expires_at_ns: command.expires_at_ns(),
    }))
}

/// `STOP_RAISE` (§9-3, lead 6e 10-15): the held lot's new stop, a positive amount and nothing
/// else; whether it is above the stop in force is the runner's to judge.
fn stop_raise(
    request: &HumanRequest,
    position: &PositionControl,
) -> Result<HumanEffect, &'static str> {
    only_keys(request, &["stop"])?;
    let stop = amount(request, "stop")?
        .filter(|stop| stop.raw() > 0)
        .ok_or("a stop raise states a positive stop")?;
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::StopRaise {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        stop,
        expires_at_ns: command.expires_at_ns(),
    }))
}

/// `TP_LINE` (§9-3, audit #5 HIGH-2, lead 6e 10-15): the held lot's take-profit line — `tp`, a
/// positive amount — or, without `tp`, its retirement; nothing else. Whether it moves anything is
/// the runner's to judge against the line in force.
fn tp_line(
    request: &HumanRequest,
    position: &PositionControl,
) -> Result<HumanEffect, &'static str> {
    only_keys(request, &["tp"])?;
    let line = amount(request, "tp")?;
    if line.is_some_and(|line| line.raw() <= 0) {
        return Err("a take-profit line is a positive amount, or absent to retire it");
    }
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::TpLine {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        line,
        expires_at_ns: command.expires_at_ns(),
    }))
}

/// `ORDER_MODIFY` (§9-3): a new total above what has filled and/or a new limit price of a
/// `LIMIT` order, at the order's scales — and something must change — with the popup's amount
/// confirmation of the corrected amount (`confirm_high_value`, lead 6e 10-15). A `MARKET` order
/// is not corrected at all (T2.6, lead): a correction is a cancel and a new order of the same
/// type, so it would make a new `MARKET` order — the person cancels it and places a limit.
fn modify(request: &HumanRequest, order: &OrderControl) -> Result<HumanEffect, &'static str> {
    only_keys(request, &["qty", "limit_price", "confirm_high_value"])?;
    if order.order_type == HumanOrderType::Market {
        return Err("a MARKET order is not corrected since T2.6: cancel it and place a limit");
    }
    let quantity = amount(request, "qty")?;
    if order.take_profit && quantity.is_some() {
        return Err(
            "a take-profit's correction moves its limit price alone: its size is the lot's \
             (a REDUCE changes it)",
        );
    }
    let limit_price = amount(request, "limit_price")?;
    if let Some(qty) = quantity
        && (qty.scale() != order.quantity.scale() || qty.raw() <= order.filled.raw())
    {
        return Err(
            "a corrected quantity is the order's new total, above what has filled, at its scale",
        );
    }
    if let Some(limit) = limit_price {
        match order.limit_price {
            None => return Err("a MARKET order has no limit price to correct"),
            Some(placed) if placed.scale() != limit.scale() => {
                return Err("a corrected limit price is at the order's scale");
            }
            Some(_) => {}
        }
    }
    if quantity.is_none_or(|qty| qty == order.quantity)
        && limit_price.is_none_or(|limit| Some(limit) == order.limit_price)
    {
        return Err("a correction changes the quantity or the limit price");
    }
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::Modify {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        order: order.clone(),
        quantity,
        limit_price,
        confirm_high_value: confirmed(request)?,
        expires_at_ns: command.expires_at_ns(),
    }))
}
