//! The runner's read seam over `runtime.sqlite` (Shadow runner wave 2, S-6/S-7).
//!
//! Every value here is a **projection**, never written back, and reading it
//! never fences the writer. Each call reads the runtime writer's own file on
//! that writer's connection — the file's only writer, so no write of this
//! process lands between the statements of one call; two calls are two reads,
//! and a write may land between them. [`CapitalView`] adds the clock and drain
//! gates from the service's own state at the instant it was asked for. The
//! runner (`composition/runner.rs`) takes these values as plain inputs for its
//! pure planners (`WAVE2_CONTRACT` §4) and hands its decisions back through
//! `HostService::commit_tick`, which judges again what durable admission owns
//! — the reserve preconditions, the kill, pause and freshness gates, the drain
//! and clock gates, the tick's row and link rules — before it writes anything.
//! The planner's own gates (duplicate position, concentration, sessions, rr
//! and liquidity floors) are not re-judged there: they are the planner's.
//!
//! Nothing is filled in: an account that was never initialized is an error, not
//! an empty account, and a kill switch that cannot be read is
//! [`KillView::Unreadable`] — which blocks new risk — rather than "off"
//! (`STRATEGY.md` §8, project principle D).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_execution::{LotId, OrderEvent, OrderKind};
use stock_position::{FillId, OrderId, Purpose, Side};
use stock_runtime::human::PositionControl;

use super::PreflightRecord;

/// The account's kill switch as the runtime's durable controls state it.
///
/// `STRATEGY.md` §8: *부재 = inactive, 판독불가 = ACTIVE*. Four states rather
/// than a boolean because "never engaged by anyone" and "cannot be read" must
/// not collapse into one value — the first admits new risk, the second never
/// does. The reader is `human_account_control` + `kill_switch` + the receipt the
/// control row names, exactly as `HostService::account_control` reads them; the
/// only difference is that an absent pair is [`KillView::Absent`] here instead
/// of an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum KillView {
    /// Neither a control row nor a kill row exists: nobody ever engaged it.
    Absent,
    /// Both rows exist, agree with their receipt, and the switch is off.
    Clear,
    /// Both rows exist, agree with their receipt, and the switch is on.
    Engaged,
    /// A row is missing, contradicts its partner or its receipt, or the read
    /// itself failed. Treated as engaged.
    Unreadable,
}

impl KillView {
    /// Whether this state refuses new risk: [`KillView::Engaged`] and
    /// [`KillView::Unreadable`]. Risk reduction is never refused by it.
    pub const fn blocks_new_risk(self) -> bool {
        matches!(self, KillView::Engaged | KillView::Unreadable)
    }
}

/// One account's capital as durable admission sees it, plus every gate the
/// planner must pre-judge before it proposes new risk (`WAVE2_CONTRACT` §3).
///
/// Money is at [`CapitalView::scale`], the account's own minor-unit scale — the
/// scale `reserve` compares against — and every per-instrument map is keyed by
/// `InstrumentId::as_str` (the id has no ordering of its own).
///
/// The arithmetic is the one `reserve` and the account identity use:
///
/// ```text
/// opening = cash_available + hard_reserved + deployed + open_fee_basis - realized_pnl
/// hard_reserved = Σ pending_buy_by_instrument            (every live reservation is a BUY)
/// deployed      = Σ deployed_by_instrument               (cost basis of open lots)
/// ```
///
/// A new BUY is admissible only when `notional + fee_budget <= cash_available`
/// minus what earlier BUYs of the same tick reserve, the kill is neither engaged
/// nor unreadable, the account is not paused, the clock is healthy, the host is
/// not draining, and the instrument is in [`CapitalView::fresh_instruments`] —
/// every instrument of the account while its broker reads are fresh, none while
/// they are not (FIX-1025 D2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapitalView {
    /// Account id.
    pub account_id: String,
    /// The account's market; KR and US accounts never share capital.
    pub market: MarketId,
    /// Decimal scale of every amount below.
    pub scale: u8,
    /// Cash the account was opened with (immutable).
    pub opening: Money,
    /// Cash not reserved, not deployed and not held as open fee basis.
    pub cash_available: Money,
    /// `HARD_RESERVED` capital held by live BUY reservations, fee budgets
    /// included.
    pub hard_reserved: Money,
    /// Cost basis of every open lot.
    pub deployed: Money,
    /// Entry fees still attached to open inventory.
    pub open_fee_basis: Money,
    /// Realized P&L, net of every settled fee.
    pub realized_pnl: Money,
    /// Cost basis of the open lots of each instrument. Instruments with no open
    /// lot are absent.
    pub deployed_by_instrument: BTreeMap<String, Money>,
    /// Capital held for each instrument's live BUY orders — reserved notional
    /// plus fee budget, i.e. exactly what their reservations still lock. This is
    /// the *pending* term capital arbitration adds to `deployed` when it checks
    /// concentration. Instruments with no live BUY are absent.
    pub pending_buy_by_instrument: BTreeMap<String, Money>,
    /// The account revision a plan must carry as
    /// `ExecutionPlan::expected_account_revision`. Every plan of one tick for
    /// this account carries this same value; `commit_tick` compares it once and
    /// applies the plans in order.
    pub account_revision: u64,
    /// Kill switch.
    pub kill: KillView,
    /// New risk paused by a durable control (`PauseNewRisk`). `true` when the
    /// controls are unreadable: a pause that cannot be read is in force.
    pub paused: bool,
    /// OPS-17 clock health at the instant the view was taken refuses new risk.
    pub clock_blocks_new_risk: bool,
    /// The host is draining or stopped: only protective exits are admitted.
    pub draining: bool,
    /// The instruments new risk may be taken in at the view's instant
    /// (FIX-1025 D2, 정민님 2026-10-25): every instrument the account may be
    /// asked about — a candidate not closed, an open lot, a working order, a
    /// pair with a broker row — while the account's broker reads (balance and
    /// open orders) are fresh, and none while they are not
    /// (`HostService::capital_view`). No instrument's own broker row admits or
    /// refuses it.
    pub fresh_instruments: BTreeSet<String>,
    /// The account's broker truth row of every instrument it has one for,
    /// valid or not, as `execution_truth` stamps it — only the wording of a
    /// refusal of new risk on an instrument outside
    /// [`CapitalView::fresh_instruments`] (missing, lapsed, diverged,
    /// recovering); what is admitted is decided by `fresh_instruments` alone.
    /// `None` when the view was not read with the rows (it is not part of the
    /// view's wire shape): a refusal then keeps the plain wording and never
    /// claims an answer is missing.
    #[serde(skip)]
    pub broker_truth: Option<BTreeMap<String, BrokerTruthStamp>>,
    /// The broker's own account total (총평가금액, KR `tot_evlu_amt` of a fresh
    /// balance answer; FIX-1025 A9) at the account's money scale, when execd
    /// stated one (`Wire::BrokerCash`): the sizing denominator in place of the
    /// ledger's composition. `None` for a Shadow account, before a fresh
    /// balance, and for the US account (no total of a verified currency is read
    /// yet, A4). Not part of the view's wire shape.
    #[serde(skip)]
    pub broker_equity: Option<Money>,
    /// Instruments this account already holds an open lot in or has a live
    /// BUY order for (the duplicate-position gate).
    pub occupied_instruments: BTreeSet<String>,
    /// Every intent id ever registered for this account, whatever its state.
    /// A candidate that is `TRIGGERED` without its intent here reverts to WATCH
    /// on restart (`WAVE2_CONTRACT` §6).
    pub registered_intents: BTreeSet<String>,
    /// The account's engaged scoped kills, `<kind>:<id>` (`STRATEGY:S04`,
    /// `INSTRUMENT:005930`; lead 46 2026-10-13): new risk of a scope is refused,
    /// exits never. Unreadable makes [`CapitalView::kill`] unreadable instead.
    pub kill_scopes: BTreeSet<String>,
}

/// One `execution_truth` row as stamped: its state and the window its answer
/// is valid in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerTruthStamp {
    /// `MATCHED`, `DIVERGED_UNKNOWN` or `RECOVERING`.
    pub state: String,
    /// When the broker's answer was observed.
    pub observed_at_ns: i64,
    /// Until when it counts.
    pub valid_until_ns: i64,
    /// The whole-share holding the broker stated in that answer (`None` = not stated
    /// or not whole shares) — what confirms a capital action (`plan/LIVE.md` LIVE-12).
    pub position_qty: Option<i64>,
    /// The broker's own market value of that holding (평가금액) at the account's money
    /// scale, from the same answer (FIX-1025 A10): the planner's exposure of the
    /// instrument (`PlanAccount::from_view_marked`). `None` when not stated.
    pub market_value: Option<Money>,
    /// What the broker states that holding cost (매입금액) at the account's money scale,
    /// from the same answer and under the same guard as `position_qty` (FIX-1025 A10):
    /// the lot's restated cost basis. `None` when not stated.
    pub position_cost: Option<Money>,
}

impl CapitalView {
    /// Whether any account-level gate refuses new risk right now: kill,
    /// pause, clock or drain. Per-instrument freshness and capital are the
    /// planner's to check against the maps above.
    pub const fn blocks_new_risk(&self) -> bool {
        self.kill.blocks_new_risk() || self.paused || self.clock_blocks_new_risk || self.draining
    }
}

/// One open lot, as the lot journal and `open_positions` state it.
///
/// Closed lots (zero shares) are not listed. `position_revision` is the
/// monotone `open_positions.state_revision` — the identity an operator card and
/// a protective command are judged against.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpenLot {
    /// `open_positions.position_id` (`<account>:<lot>`).
    pub position_id: String,
    /// The lot.
    pub lot_id: LotId,
    /// The instrument it is in.
    pub instrument_id: InstrumentId,
    /// Shares held.
    pub qty: Qty,
    /// `ceil(cost_basis / qty)`.
    pub avg_cost: Price,
    /// Exact cost of the shares held.
    pub cost_basis: Money,
    /// Entry fee still attached to the shares held.
    pub entry_fee_basis: Money,
    /// The pin fixed at entry; never re-pointed.
    pub pin: PositionPin,
    /// `open_positions.state_revision`.
    pub position_revision: u64,
    /// When the lot was opened (`open_positions.opened_at_ns`).
    pub opened_at_ns: i64,
    /// Broker fills that built the lot, in application order.
    pub opened_by_fill_ids: Vec<FillId>,
}

/// One order the runtime registered that has not reached a terminal state.
///
/// The state is the runtime's replay of execd's events, so it can lag execd by
/// the frames still in flight: a working order here may already be filled at
/// execd, which is why a cancel of it is a request execd may answer with a fill.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WorkingOrder {
    /// Intent id (also the runtime's order key).
    pub intent_id: String,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// Side.
    pub side: Side,
    /// What the plan was for.
    pub purpose: Purpose,
    /// Market or limit.
    pub kind: OrderKind,
    /// Shares ordered.
    pub qty: Qty,
    /// Shares still working.
    pub remaining: Qty,
    /// Shares filled so far.
    pub filled: Qty,
    /// Order state.
    pub state: OrderState,
    /// Limit price, when the order has one.
    pub limit_price: Option<Price>,
    /// Broker order id, once the venue assigned one.
    pub order_id: Option<OrderId>,
    /// The lots the plan's intents name, in plan order.
    pub lots: Vec<LotId>,
    /// A cancel attempt is in flight: sent, and not yet refused by the venue.
    /// `commit_tick` refuses another attempt until the venue answers this one
    /// with `CancelRejected`; any other answer ends the order.
    pub cancel_requested: bool,
    /// The order record's revision.
    pub revision: u64,
}

/// Shares of one fill attributed to one lot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LotAttribution {
    /// The lot the shares went to (or came from, for a sell).
    pub lot_id: LotId,
    /// Side as executed.
    pub side: Side,
    /// Shares attributed.
    pub qty: Qty,
    /// Fee attributed.
    pub fee: Money,
    /// The pin the allocation carried.
    pub pin: PositionPin,
}

/// One execution event the runtime applied, in the runtime's commit order.
///
/// `causal_seq` is `runtime.sqlite`'s `execution_events.causal_seq`, the cursor
/// the runner persists as its applied position. The order fields are the
/// record **after** this event, replayed through the same reducer the runtime
/// applied it with, so a runner can build `PositionEvent`s without a second
/// state machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExecutionEventRecord {
    /// Runtime commit order.
    pub causal_seq: u64,
    /// Execd's event id.
    pub event_id: String,
    /// Intent the event belongs to.
    pub intent_id: String,
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// Side of the order.
    pub side: Side,
    /// Purpose of the plan that registered the order.
    pub purpose: Purpose,
    /// The event exactly as execd produced it.
    pub event: OrderEvent,
    /// Execd's instant for it.
    pub occurred_at_ns: i64,
    /// Broker order id after the event.
    pub order_id: Option<OrderId>,
    /// Order state after the event.
    pub state: OrderState,
    /// Cumulative filled shares after the event.
    pub cumulative_filled: Qty,
    /// Shares still working after the event.
    pub remaining: Qty,
    /// Cumulative cancelled shares after the event.
    pub cancelled: Qty,
    /// For a fill the runtime settled or attributed: the lots it moved, as the
    /// durable lot journal recorded them. Empty for every other event.
    pub allocations: Vec<LotAttribution>,
    /// The lots the plan's intents name, in plan order.
    pub lots: Vec<LotId>,
    /// The permit the order went on, on `PreflightPassed` and `Submitted`.
    pub preflight: Option<PreflightRecord>,
}

/// A human protective handoff no fill, reconcile or expiry has discharged yet.
///
/// Expiry is judged by the reader at its own instant: the durable `EXPIRY`
/// resolution is written by the runner's sweep at its tick and by the account's next
/// protective command, so a handoff past `expires_at_ns` can still be listed here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProtectHandoff {
    /// The command that asked for the protection.
    pub command_id: String,
    /// Account that owns the lot.
    pub account_id: String,
    /// The lot snapshot the command was validated against.
    pub position: PositionControl,
    /// Shares to reduce; the lot quantity for a full exit.
    pub quantity: Fixed,
    /// Command expiry (ns).
    pub expires_at_ns: i64,
    /// How the person priced and timed the sell (§9-3); `None` = the marketable protective
    /// sell.
    pub order: Option<stock_runtime::human::HumanOrder>,
}
