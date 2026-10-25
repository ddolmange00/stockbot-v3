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
    /// The account's market (`LiveVenueDecl::market`): the desk's alert centre shows its ON and
    /// OFF there (F25 LIVE-5, `alert_event` `LIVE_APPROVAL_CHANGED`).
    pub market: stock_domain::market::MarketId,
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

/// One leg or line of a person's ticket (owner ticket design 2026-10-19): a `NEW_ENTRY`'s or an
/// `ADD`'s leg — a `LIMIT` `BUY` of `qty` at `price` — or a lot's stop or take-profit line —
/// `qty` of its shares at `price`. The price at the market's price scale, the shares whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanLine {
    /// The leg's limit, or the line's price.
    pub price: Fixed,
    /// Whole shares.
    pub qty: Fixed,
}

/// Most legs a `NEW_ENTRY` or an `ADD` buys in, its first leg — the order itself — included.
pub const MAX_LEGS: usize = 5;
/// Most stop lines a lot keeps.
pub const MAX_STOP_LINES: usize = 3;
/// Most take-profit lines a lot keeps.
pub const MAX_TP_LINES: usize = 3;

/// What a `LOT_LINES` does to the lot's close-confirmed invalidation line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvalidationEdit {
    /// Set it, or move it, to this price.
    #[serde(rename = "SET")]
    Set(Fixed),
    /// Clear it: no close is judged against a line of the person's any more.
    #[serde(rename = "CLEAR")]
    Clear,
}

/// A ticket's stop lines as every reader takes them: the lines its command stated, or — the
/// single-line form (`stop_line`) — that one line for every one of `total` shares.
pub fn stop_lines_or_one(lines: &[HumanLine], single: Fixed, total: Fixed) -> Vec<HumanLine> {
    if lines.is_empty() {
        vec![HumanLine {
            price: single,
            qty: total,
        }]
    } else {
        lines.to_vec()
    }
}

/// A ticket's take-profit lines as every reader takes them: the lines its command stated, or —
/// the single-line form (`tp_line`) — that one line for every one of `total` shares, or none.
pub fn tp_lines_or_one(lines: &[HumanLine], single: Option<Fixed>, total: Fixed) -> Vec<HumanLine> {
    match (lines.is_empty(), single) {
        (false, _) => lines.to_vec(),
        (true, Some(price)) => vec![HumanLine { price, qty: total }],
        (true, None) => Vec::new(),
    }
}

/// What a correction of a ticket's first leg keeps of the ticket ([`refit_entry`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefitTicket {
    /// The later legs kept.
    pub legs: Vec<HumanLine>,
    /// The lowest stop line: the lot's stop.
    pub stop_line: Fixed,
    /// The stop lines fitted to the replacement's shares (empty = the single-line form).
    pub stop_lines: Vec<HumanLine>,
    /// The take-profit lines fitted to at most those shares.
    pub tp_lines: Vec<HumanLine>,
}

/// A ticket after an `ORDER_MODIFY` of its first leg (owner ticket design 2026-10-19): the
/// replacement buys `quantity` at `limit`. The later legs stay only when `keep_legs` — nothing of
/// the original filled: a partly filled entry's remainder is a lot beside the original, which
/// keeps its legs — and then only those strictly below the new limit. The stop lines are fitted
/// to the replacement's shares, the difference on the lowest line (a line left with none is
/// dropped — every share's stop stays where it was or rises); the take-profit lines keep their
/// prices with at most those shares, the farthest giving way first.
pub fn refit_entry(
    quantity: Fixed,
    limit: Option<Fixed>,
    keep_legs: bool,
    legs: &[HumanLine],
    stop_line: Fixed,
    stop_lines: &[HumanLine],
    tp_lines: &[HumanLine],
) -> RefitTicket {
    let legs: Vec<HumanLine> = if keep_legs {
        legs.iter()
            .copied()
            .filter(|leg| limit.is_some_and(|limit| leg.price.raw() < limit.raw()))
            .collect()
    } else {
        Vec::new()
    };
    let total = legs
        .iter()
        .fold(quantity.raw(), |sum, leg| sum.saturating_add(leg.qty.raw()));
    let stop_lines = fit_from_last(stop_lines, total, true);
    let tp_lines = fit_from_last(tp_lines, total, false);
    RefitTicket {
        stop_line: stop_lines.last().map_or(stop_line, |line| line.price),
        legs,
        stop_lines,
        tp_lines,
    }
}

/// `lines` with their shares brought to `total` (`exact`) or to at most it, the last line taking
/// the difference first: growing it, or cutting it — and the one before it once it has none.
fn fit_from_last(lines: &[HumanLine], total: i64, exact: bool) -> Vec<HumanLine> {
    let mut lines = lines.to_vec();
    let sum = lines
        .iter()
        .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
    if sum < total {
        if exact && let Some(last) = lines.last_mut() {
            let grown = last.qty.raw().saturating_add(total - sum);
            if let Ok(qty) = Fixed::new(grown, last.qty.scale()) {
                last.qty = qty;
            }
        }
        return lines;
    }
    let mut cut = sum - total;
    while cut > 0 {
        let Some(last) = lines.last_mut() else {
            break;
        };
        if last.qty.raw() > cut {
            if let Ok(qty) = Fixed::new(last.qty.raw() - cut, last.qty.scale()) {
                last.qty = qty;
            }
            break;
        }
        cut -= last.qty.raw();
        lines.pop();
    }
    lines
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
        /// Shares to buy (whole): the first leg's.
        quantity: Fixed,
        /// How it is priced: the first leg's.
        order: HumanOrder,
        /// The lot's initial stop (`H = X`), below the entry: the lowest of its stop lines.
        stop_line: Fixed,
        /// The person's take-profit, the single-line form: a sell of the lot at it once filled
        /// (`HUMAN_TP`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp_line: Option<Fixed>,
        /// The legs after the first (owner ticket design 2026-10-19): each a `LIMIT` `BUY` of
        /// its shares at its price, strictly below the leg before it and above every stop line —
        /// the lot's planned rungs. Empty = the order alone.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        legs: Vec<HumanLine>,
        /// The stop lines, highest first, their shares summing to every leg's
        /// ([`stop_lines_or_one`]: empty = the one line `stop_line` for every share).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stop_lines: Vec<HumanLine>,
        /// The take-profit lines, lowest first, their shares at most every leg's
        /// ([`tp_lines_or_one`]: empty = `tp_line` for every share, or none).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tp_lines: Vec<HumanLine>,
        /// The close-confirmed invalidation line — below the first leg, above the lowest stop
        /// line; absent = none (the stop lines alone).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invalidation: Option<Fixed>,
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
        /// Shares to buy (the lot's scale): the first leg's.
        quantity: Fixed,
        /// How it is priced: the first leg's.
        order: HumanOrder,
        /// The legs after the first (owner ticket design 2026-10-19), as an entry's: each
        /// strictly below the leg before it — and above every stop line of the lot, the
        /// runner's to judge. Their shares join the lot's lowest stop line. Empty = the order
        /// alone.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        legs: Vec<HumanLine>,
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
    /// Replace a held lot's ticket lines in one batch (`LOT_LINES`, owner ticket design
    /// 2026-10-19): a section absent is unchanged; the runner takes all of it or none —
    /// every share's stop only rises, the stop lines' shares are the lot's, the take-profit
    /// lines' at most that.
    LotLines {
        /// Command that asked for it.
        command_id: CommandId,
        /// Account of the lot.
        account: AccountId,
        /// The lot as it was read when the command was evaluated.
        position: PositionControl,
        /// The new stop lines, highest first; absent = unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stop_lines: Option<Vec<HumanLine>>,
        /// The new take-profit lines, lowest first (empty = none); absent = unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tp_lines: Option<Vec<HumanLine>>,
        /// The invalidation line set or cleared; absent = unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invalidation: Option<InvalidationEdit>,
        /// The lot's unfilled legs the person keeps (lead decision 2, 10-19): every other one is
        /// withdrawn; absent = unchanged. A kept leg names one of the lot's own — a `LOT_LINES`
        /// lays none (an `ADD` does).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_legs: Option<Vec<HumanLine>>,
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
            | Self::TpLine { command_id, .. }
            | Self::LotLines { command_id, .. } => command_id,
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
            | Self::TpLine { account, .. }
            | Self::LotLines { account, .. } => account,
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
        // Owner ticket design 2026-10-19: a held lot's lines in one batch. A moved revision is
        // waived (the agreed brake contract: the desk sends its sell-now first, then the lines on
        // the moved revision); the stop section is re-checked by the runner against the live lot
        // (raise-only per share, its shares); the take-profit and invalidation sections apply as
        // sent (the runner checks their shape against the lot only: shares, grid, range).
        HumanCommandKind::RiskReducing(RiskReducing::LotLines) => {
            return lot_lines(request, held(request, position)?);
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
        RiskReducing::LotLines => return Err("lot lines reached the account arm"),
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
    let mut keys = vec![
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
        "legs",
        "stop_lines",
        "tp_lines",
        "invalidation",
    ];
    keys.extend(LEG_KEYS);
    keys.extend(STOP_KEYS);
    keys.extend(TP_KEYS);
    only_keys(request, &keys)?;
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
    let legs = later_legs(request, order, 0)?;
    let total = ticket_total(quantity, &legs)?;
    // The stop: one line for every share (`stop_line`), or the lines (`stop_lines`) — never both.
    let (stop_line, stop_lines) = match (
        amount(request, "stop_line")?,
        section(request, "stop_lines", &STOP_KEYS, 1, MAX_STOP_LINES, 0)?,
    ) {
        (Some(_), Some(_)) => {
            return Err("a new entry states its stop as one line or as lines, not both");
        }
        (Some(line), None) => (line, Vec::new()),
        (None, Some(lines)) => {
            let lines = stop_set(lines)?;
            let lowest = lines
                .last()
                .map(|line| line.price)
                .ok_or("a new entry states its stop line")?;
            (lowest, lines)
        }
        (None, None) => return Err("a new entry states its stop line"),
    };
    let tp_line = amount(request, "tp_line")?;
    let tp_lines = match section(request, "tp_lines", &TP_KEYS, 1, MAX_TP_LINES, 0)? {
        Some(_) if tp_line.is_some() => {
            return Err("a new entry states its take-profit as one line or as lines, not both");
        }
        Some(lines) => tp_set(lines)?,
        None => Vec::new(),
    };
    lines(order, stop_line, tp_line)?;
    let invalidation = amount(request, "invalidation")?;
    let playbook = match text(request, "playbook")? {
        None => None,
        Some(code) => {
            Some(HumanPlaybook::from_code(code).ok_or("playbook must be PB_PULL or PB_BRK")?)
        }
    };
    ticket(
        order,
        &legs,
        total,
        &stop_lines_or_one(&stop_lines, stop_line, total),
        &tp_lines_or_one(&tp_lines, tp_line, total),
        invalidation,
        playbook.is_some(),
    )?;
    Ok(HumanEffect::Handoff(HumanHandoff::Entry {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        instrument_id: instrument_id.to_owned(),
        quantity,
        order,
        stop_line,
        tp_line,
        legs,
        stop_lines,
        tp_lines,
        invalidation,
        playbook,
        confirm_high_value: confirmed(request)?,
        expires_at_ns: command.expires_at_ns(),
    }))
}

// ── a person's ticket (owner ticket design 2026-10-19) ───────────────────────

/// Ledger keys of a ticket's later legs, price then shares, legs 2 to [`MAX_LEGS`] — the first
/// leg is the order's own `limit_price` and `qty`.
const LEG_KEYS: [&str; 8] = [
    "leg_2_price",
    "leg_2_qty",
    "leg_3_price",
    "leg_3_qty",
    "leg_4_price",
    "leg_4_qty",
    "leg_5_price",
    "leg_5_qty",
];

/// Ledger keys of the unfilled legs a `LOT_LINES` keeps, price then shares, 1 to [`MAX_LEGS`].
const KEEP_KEYS: [&str; 10] = [
    "keep_1_price",
    "keep_1_qty",
    "keep_2_price",
    "keep_2_qty",
    "keep_3_price",
    "keep_3_qty",
    "keep_4_price",
    "keep_4_qty",
    "keep_5_price",
    "keep_5_qty",
];

/// Ledger keys of a ticket's stop lines, price then shares, lines 1 to [`MAX_STOP_LINES`].
const STOP_KEYS: [&str; 6] = [
    "stop_1_price",
    "stop_1_qty",
    "stop_2_price",
    "stop_2_qty",
    "stop_3_price",
    "stop_3_qty",
];

/// Ledger keys of a ticket's take-profit lines, price then shares, lines 1 to [`MAX_TP_LINES`].
const TP_KEYS: [&str; 6] = [
    "tp_1_price",
    "tp_1_qty",
    "tp_2_price",
    "tp_2_qty",
    "tp_3_price",
    "tp_3_qty",
];

/// The payload's count under `key`; `None` when absent.
fn count(request: &HumanRequest, key: &str) -> Result<Option<i64>, &'static str> {
    match request.command.payload().get(key) {
        None => Ok(None),
        Some(PayloadValue::Count(count)) => Ok(Some(*count)),
        Some(_) => Err("a ticket's count is a count"),
    }
}

/// The first `count` lines `keys` names (price and shares, pair by pair) — each a positive price
/// and whole shares at `qty_scale` — and no later one.
fn indexed(
    request: &HumanRequest,
    keys: &[&'static str],
    count: usize,
    qty_scale: u8,
) -> Result<Vec<HumanLine>, &'static str> {
    let mut lines = Vec::with_capacity(count);
    for (index, pair) in keys.chunks_exact(2).enumerate() {
        let &[price_key, qty_key] = pair else {
            return Err("a ticket's keys come in pairs");
        };
        let price = amount(request, price_key)?;
        let qty = amount(request, qty_key)?;
        match (index < count, price, qty) {
            (true, Some(price), Some(qty)) if qty.scale() == qty_scale => {
                lines.push(HumanLine { price, qty });
            }
            (true, _, _) => {
                return Err("each line of a ticket states its price and its whole shares");
            }
            (false, None, None) => {}
            (false, _, _) => return Err("a ticket names a line past its count"),
        }
    }
    if lines.len() == count {
        Ok(lines)
    } else {
        Err("a ticket counts more lines than it may name")
    }
}

/// The lines of a ticket's section (`stop_lines`, `tp_lines`): its count in `least..=most` and
/// its lines ([`indexed`]); `None` when the count is absent — and then no line of it either.
fn section(
    request: &HumanRequest,
    count_key: &str,
    keys: &[&'static str],
    least: usize,
    most: usize,
    qty_scale: u8,
) -> Result<Option<Vec<HumanLine>>, &'static str> {
    match count(request, count_key)? {
        None => {
            indexed(request, keys, 0, qty_scale)?;
            Ok(None)
        }
        Some(count) => {
            let count = usize::try_from(count)
                .ok()
                .filter(|count| (least..=most).contains(count))
                .ok_or("a ticket's line count is outside what it may hold")?;
            indexed(request, keys, count, qty_scale).map(Some)
        }
    }
}

/// A `NEW_ENTRY`'s or an `ADD`'s legs after its first: `legs` counts every leg, the first being
/// the order itself (absent = one, at most [`MAX_LEGS`]); each later leg buys its whole shares at
/// `qty_scale`, at the order's price scale, strictly below the leg before it.
fn later_legs(
    request: &HumanRequest,
    order: HumanOrder,
    qty_scale: u8,
) -> Result<Vec<HumanLine>, &'static str> {
    let legs = match count(request, "legs")? {
        None => 1,
        Some(count) => usize::try_from(count)
            .ok()
            .filter(|count| (1..=MAX_LEGS).contains(count))
            .ok_or("a ticket buys in one to five legs")?,
    };
    let later = indexed(request, &LEG_KEYS, legs.saturating_sub(1), qty_scale)?;
    if later.is_empty() {
        return Ok(later);
    }
    let limit = order
        .limit_price
        .ok_or("a ticket's legs are LIMIT orders")?;
    descending(limit, &later)?;
    Ok(later)
}

/// A ticket's later legs at the first leg's (`limit`'s) price scale, each strictly below the leg
/// before it.
fn descending(limit: Fixed, later: &[HumanLine]) -> Result<(), &'static str> {
    let mut above = limit;
    for leg in later {
        if leg.price.scale() != limit.scale() {
            return Err("a ticket's legs are at the order's price scale");
        }
        if leg.price.raw() >= above.raw() {
            return Err("EXEC_LEGS_NOT_DESCENDING: each leg is strictly below the leg before it");
        }
        above = leg.price;
    }
    Ok(())
}

/// A new entry's ticket judged as the runtime judges its `NEW_ENTRY` (owner ticket design
/// 2026-10-19 — the order preview's door verdict on a draft reads this, never a copy): the first
/// leg `limit` × `quantity`, the later legs descending, one to three stop lines, at most three
/// take-profit lines, the optional invalidation line, a playbook's one stop line. `Err` is the
/// runtime's refusal sentence (`<CODE>: …` where it names a registered code).
///
/// # Errors
///
/// What the runtime refuses the ticket for.
pub fn ticket_verdict(
    limit: Fixed,
    quantity: Fixed,
    later: &[HumanLine],
    stop_lines: Vec<HumanLine>,
    tp_lines: Vec<HumanLine>,
    invalidation: Option<Fixed>,
    playbook: bool,
) -> Result<(), &'static str> {
    if later.len() + 1 > MAX_LEGS {
        return Err("a ticket buys in one to five legs");
    }
    descending(limit, later)?;
    let total = ticket_total(quantity, later)?;
    let stops = stop_set(stop_lines)?;
    let tps = tp_set(tp_lines)?;
    let order = HumanOrder {
        order_type: HumanOrderType::Limit,
        limit_price: Some(limit),
        tif: HumanTif::Day,
    };
    ticket(order, later, total, &stops, &tps, invalidation, playbook)
}

/// Every share a ticket buys: the first leg's and the later legs'.
fn ticket_total(first: Fixed, later: &[HumanLine]) -> Result<Fixed, &'static str> {
    let mut raw = first.raw();
    for leg in later {
        if leg.qty.scale() != first.scale() {
            return Err("a ticket's legs are in whole shares at one scale");
        }
        raw = raw
            .checked_add(leg.qty.raw())
            .ok_or("a ticket's shares overflow")?;
    }
    Fixed::new(raw, first.scale()).map_err(|_| "a ticket's shares overflow")
}

/// A ticket's stop lines: one to [`MAX_STOP_LINES`], at one price scale, each at its own price —
/// highest first (line 1 is the nearest to the price).
fn stop_set(mut lines: Vec<HumanLine>) -> Result<Vec<HumanLine>, &'static str> {
    if lines.is_empty() || lines.len() > MAX_STOP_LINES {
        return Err("a lot keeps one to three stop lines");
    }
    lines.sort_by_key(|line| std::cmp::Reverse(line.price.raw()));
    distinct(
        &lines,
        "each stop line is at its own price, at one price scale",
    )?;
    Ok(lines)
}

/// A ticket's take-profit lines: at most [`MAX_TP_LINES`], at one price scale, each at its own
/// price — lowest first (line 1 is the nearest to the price).
fn tp_set(mut lines: Vec<HumanLine>) -> Result<Vec<HumanLine>, &'static str> {
    if lines.len() > MAX_TP_LINES {
        return Err("a lot keeps at most three take-profit lines");
    }
    lines.sort_by_key(|line| line.price.raw());
    distinct(
        &lines,
        "each take-profit line is at its own price, at one price scale",
    )?;
    Ok(lines)
}

/// `lines` (sorted) are at one price scale and no two at one price.
fn distinct(lines: &[HumanLine], why: &'static str) -> Result<(), &'static str> {
    let scale = lines.first().map(|line| line.price.scale());
    if lines.iter().any(|line| Some(line.price.scale()) != scale)
        || lines
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a.price.raw() == b.price.raw()))
    {
        return Err(why);
    }
    Ok(())
}

/// Σ shares of `lines`; `None` past `i64`.
fn shares(lines: &[HumanLine]) -> Option<i64> {
    lines
        .iter()
        .try_fold(0_i64, |sum, line| sum.checked_add(line.qty.raw()))
}

/// A new entry's ticket as a whole (owner ticket design 2026-10-19, lead 10-19): the stop lines'
/// shares are every leg's (`total`), every leg above the highest stop line (`AGENTS.md` §2's line
/// — `BELOW_INVALIDATION`), the take-profit lines above the first leg with at most every leg's
/// shares, the invalidation line below the first leg and above the lowest stop line, every price
/// at the first leg's scale; a playbook lot keeps one stop line — its zone machine raises it.
fn ticket(
    order: HumanOrder,
    legs: &[HumanLine],
    total: Fixed,
    stops: &[HumanLine],
    tps: &[HumanLine],
    invalidation: Option<Fixed>,
    playbook: bool,
) -> Result<(), &'static str> {
    let limit = order
        .limit_price
        .ok_or("a person's entry is a LIMIT order")?;
    let scale = limit.scale();
    if stops
        .iter()
        .chain(tps)
        .any(|line| line.price.scale() != scale || line.qty.scale() != total.scale())
        || invalidation.is_some_and(|line| line.scale() != scale)
    {
        return Err("a ticket's lines are at the first leg's price scale, in its whole shares");
    }
    if playbook && stops.len() > 1 {
        return Err(
            "EXEC_PLAYBOOK_ONE_STOP_LINE: a playbook lot keeps one stop line — its zone machine \
             raises it",
        );
    }
    if shares(stops) != Some(total.raw()) {
        return Err("EXEC_LINE_QTY_MISMATCH: the stop lines' shares are every leg's shares");
    }
    let highest = stops.first().map(|line| line.price.raw());
    let lowest_leg = legs.last().map_or(limit.raw(), |leg| leg.price.raw());
    if highest.is_some_and(|highest| lowest_leg <= highest) {
        return Err("BELOW_INVALIDATION: every leg is above the highest stop line");
    }
    if tps.iter().any(|line| line.price.raw() <= limit.raw()) {
        return Err("TP_NOT_ABOVE_ENTRY: a take-profit line is above the first leg");
    }
    if shares(tps).is_none_or(|sum| sum > total.raw()) {
        return Err("EXEC_TP_QTY_OVER: the take-profit lines' shares are at most every leg's");
    }
    let lowest_stop = stops.last().map(|line| line.price.raw());
    if let Some(line) = invalidation
        && (line.raw() >= limit.raw() || lowest_stop.is_none_or(|stop| line.raw() <= stop))
    {
        return Err(
            "EXEC_INVALIDATION_OUT_OF_RANGE: the invalidation line is below the first leg and \
             above the lowest stop line",
        );
    }
    Ok(())
}

/// `LOT_LINES` (owner ticket design 2026-10-19): a held lot's stop lines (`stop_lines`, one to
/// three), take-profit lines (`tp_lines`, none to three) and invalidation line (`invalidation` set,
/// `invalidation_clear` the count 1) — at least one section, nothing else. Each section's own
/// shape is judged here; what it does to the lot — every share's stop only rising, the shares the
/// lot's, the lines on its grid — is the runner's to judge against the lot as it is.
fn lot_lines(
    request: &HumanRequest,
    position: &PositionControl,
) -> Result<HumanEffect, &'static str> {
    let mut keys = vec![
        "stop_lines",
        "tp_lines",
        "invalidation",
        "invalidation_clear",
        "keep_legs",
    ];
    keys.extend(STOP_KEYS);
    keys.extend(TP_KEYS);
    keys.extend(KEEP_KEYS);
    only_keys(request, &keys)?;
    let qty_scale = position.quantity.scale();
    let stop_lines = section(
        request,
        "stop_lines",
        &STOP_KEYS,
        1,
        MAX_STOP_LINES,
        qty_scale,
    )?
    .map(stop_set)
    .transpose()?;
    let tp_lines = section(request, "tp_lines", &TP_KEYS, 0, MAX_TP_LINES, qty_scale)?
        .map(tp_set)
        .transpose()?;
    let invalidation = match (
        amount(request, "invalidation")?,
        count(request, "invalidation_clear")?,
    ) {
        (None, None) => None,
        (Some(line), None) => Some(InvalidationEdit::Set(line)),
        (None, Some(1)) => Some(InvalidationEdit::Clear),
        _ => {
            return Err(
                "an invalidation line is set to a price or cleared (the count 1), not both",
            );
        }
    };
    let keep_legs = section(request, "keep_legs", &KEEP_KEYS, 0, MAX_LEGS, qty_scale)?;
    if stop_lines.is_none() && tp_lines.is_none() && invalidation.is_none() && keep_legs.is_none() {
        return Err(
            "a LOT_LINES command changes its stop lines, take-profit lines, invalidation line or \
             legs",
        );
    }
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::LotLines {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        stop_lines,
        tp_lines,
        invalidation,
        keep_legs,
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
    let mut keys = vec![
        "order_type",
        "qty",
        "limit_price",
        "tif",
        "confirm_high_value",
        "legs",
    ];
    keys.extend(LEG_KEYS);
    only_keys(request, &keys)?;
    let order = order_fields(request)?.ok_or("an add states its order type")?;
    let quantity = amount(request, "qty")?
        .filter(|qty| qty.scale() == position.quantity.scale())
        .ok_or("an add's quantity is whole shares at the lot's scale")?;
    // Owner ticket design 2026-10-19: an add buys in legs as an entry does.
    let legs = later_legs(request, order, position.quantity.scale())?;
    ticket_total(quantity, &legs)?;
    let command = &request.command;
    Ok(HumanEffect::Handoff(HumanHandoff::Add {
        command_id: command.command_id().clone(),
        account: request.account.clone(),
        position: position.clone(),
        quantity,
        order,
        legs,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(raw: i64) -> Fixed {
        Fixed::new(raw, 0).unwrap()
    }

    fn line(price: i64, qty: i64) -> HumanLine {
        HumanLine {
            price: fixed(price),
            qty: fixed(qty),
        }
    }

    /// Owner ticket design 2026-10-19: a correction of a ticket's first leg keeps the later legs
    /// strictly below the new limit while nothing filled (none for a part-filled entry's
    /// remainder, a lot beside the original), fits the stop lines to the replacement's shares on
    /// the lowest line — dropping a line left with none, so the lot's stop is the lowest line
    /// left — and gives the farthest take-profit line's shares up first.
    #[test]
    fn a_corrected_first_leg_refits_the_ticket() {
        let legs = [line(69_000, 10), line(68_000, 20)];
        let stops = [line(67_000, 15), line(65_000, 25)];
        let tps = [line(75_000, 20), line(80_000, 10)];
        // 10 -> 4 shares, nothing filled: 4 + 30 = 34 shares, the lowest stop line gives 6.
        let refit = refit_entry(
            fixed(4),
            Some(fixed(70_000)),
            true,
            &legs,
            fixed(65_000),
            &stops,
            &tps,
        );
        assert_eq!(refit.legs, legs.to_vec());
        assert_eq!(refit.stop_lines, vec![line(67_000, 15), line(65_000, 19)]);
        assert_eq!(refit.stop_line, fixed(65_000));
        assert_eq!(refit.tp_lines, tps.to_vec());
        // The limit under the second leg: it goes; 4 + 20 = 24 shares.
        let refit = refit_entry(
            fixed(4),
            Some(fixed(68_500)),
            true,
            &legs,
            fixed(65_000),
            &stops,
            &tps,
        );
        assert_eq!(refit.legs, vec![line(68_000, 20)]);
        assert_eq!(refit.stop_lines, vec![line(67_000, 15), line(65_000, 9)]);
        assert_eq!(refit.tp_lines, vec![line(75_000, 20), line(80_000, 4)]);
        // A part-filled entry's remainder: no legs, 4 shares — the lowest line goes.
        let refit = refit_entry(
            fixed(4),
            Some(fixed(70_000)),
            false,
            &legs,
            fixed(65_000),
            &stops,
            &tps,
        );
        assert!(refit.legs.is_empty());
        assert_eq!(refit.stop_lines, vec![line(67_000, 4)]);
        assert_eq!(
            refit.stop_line,
            fixed(67_000),
            "the stop is the lowest line left"
        );
        assert_eq!(refit.tp_lines, vec![line(75_000, 4)]);
        // More shares: the lowest line takes them.
        let refit = refit_entry(
            fixed(20),
            Some(fixed(70_000)),
            true,
            &legs,
            fixed(65_000),
            &stops,
            &[],
        );
        assert_eq!(refit.stop_lines, vec![line(67_000, 15), line(65_000, 35)]);
        // The single-line form stays one line for every share.
        let refit = refit_entry(
            fixed(4),
            Some(fixed(70_000)),
            false,
            &[],
            fixed(65_000),
            &[],
            &[],
        );
        assert_eq!(
            (refit.stop_line, refit.stop_lines.is_empty()),
            (fixed(65_000), true)
        );
    }

    /// The single-line forms read as one line for every share; the lines, as stated.
    #[test]
    fn a_single_line_form_is_one_line_for_every_share() {
        assert_eq!(
            stop_lines_or_one(&[], fixed(65_000), fixed(40)),
            vec![line(65_000, 40)]
        );
        assert_eq!(
            stop_lines_or_one(&[line(67_000, 15)], fixed(65_000), fixed(40)),
            vec![line(67_000, 15)]
        );
        assert_eq!(tp_lines_or_one(&[], None, fixed(40)), Vec::new());
        assert_eq!(
            tp_lines_or_one(&[], Some(fixed(80_000)), fixed(40)),
            vec![line(80_000, 40)]
        );
    }

    /// The order preview's door verdict on a draft (owner ticket design 2026-10-19) is the
    /// runtime's own: a sound ticket passes; legs out of order, stop shares that are not every
    /// leg's, take-profit shares over them, a leg at the highest stop line, an invalidation line
    /// outside its range and a playbook's second stop line are each refused by their code.
    #[test]
    fn a_drafts_ticket_is_judged_as_the_runtime_judges_its_entry() {
        let verdict = |later: &[HumanLine], stops: Vec<HumanLine>, tps: Vec<HumanLine>| {
            ticket_verdict(fixed(70_000), fixed(10), later, stops, tps, None, false)
        };
        let code = |result: Result<(), &'static str>| {
            result
                .err()
                .and_then(|why| why.split(':').next())
                .map(str::to_owned)
        };
        let legs = [line(69_000, 10), line(68_000, 10)];
        assert_eq!(
            verdict(
                &legs,
                vec![line(66_000, 20), line(67_000, 10)],
                vec![line(72_000, 15)]
            ),
            Ok(())
        );
        assert_eq!(
            code(verdict(
                &[line(68_000, 10), line(69_000, 10)],
                vec![line(66_000, 30)],
                Vec::new()
            )),
            Some("EXEC_LEGS_NOT_DESCENDING".to_owned())
        );
        assert_eq!(
            code(verdict(&legs, vec![line(66_000, 29)], Vec::new())),
            Some("EXEC_LINE_QTY_MISMATCH".to_owned())
        );
        assert_eq!(
            code(verdict(
                &legs,
                vec![line(66_000, 30)],
                vec![line(72_000, 31)]
            )),
            Some("EXEC_TP_QTY_OVER".to_owned())
        );
        assert_eq!(
            code(verdict(
                &legs,
                vec![line(68_000, 10), line(66_000, 20)],
                Vec::new()
            )),
            Some("BELOW_INVALIDATION".to_owned())
        );
        assert_eq!(
            code(ticket_verdict(
                fixed(70_000),
                fixed(10),
                &legs,
                vec![line(66_000, 30)],
                Vec::new(),
                Some(fixed(65_000)),
                false
            )),
            Some("EXEC_INVALIDATION_OUT_OF_RANGE".to_owned())
        );
        assert_eq!(
            code(ticket_verdict(
                fixed(70_000),
                fixed(10),
                &legs,
                vec![line(67_000, 10), line(66_000, 20)],
                Vec::new(),
                None,
                true
            )),
            Some("EXEC_PLAYBOOK_ONE_STOP_LINE".to_owned())
        );
    }
}
