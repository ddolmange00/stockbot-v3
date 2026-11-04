//! The Toss live venue: the broker side of a live account (`KR-LIVE-1`,
//! `US-LIVE-1`) — orders sent to 토스증권 Open API, real money, only under the
//! account's ON (`plan/impl/STAGE-BOUNDARIES.md` §9-1, §9-2, §9-4; the spec
//! facts are `docs/research/2026-10-14-toss-openapi/SOURCE.md`).
//!
//! # What lives here, and what does not
//!
//! [`TossLiveVenue`] is the [`BrokerAdapter`] `DurableExecution::drive_live`
//! sends through, and everything the execd driver asks of a live account. It
//! mirrors `kis_venue::KisPaperVenue` question for question:
//!
//! | question | answer |
//! |---|---|
//! | may this order go at all ([`BrokerAdapter::admit`]) | the venue's capabilities (symbol, `LIMIT`/`MARKET`, TIF, whole shares, price grid) for every order; the `[[live]]` per-order and daily new-risk caps for new risk only — a protective exit is refused only when it cannot be expressed at all |
//! | what would be sent ([`BrokerAdapter::payload`]) | the `POST /api/v1/orders` body, the account header masked — a function of the intent alone |
//! | send it ([`BrokerAdapter::submit`]) | one `createOrder` through [`TossBrokerIo`], answered within the venue's wait; `clientOrderId` = the intent's deterministic key ([`client_order_id`]) |
//! | cancel ([`BrokerAdapter::cancel`]) | one `cancelOrder` per episode; Toss answers with a **new** order id, chained to the original |
//! | what filled ([`TossLiveVenue::poll`]) | `realtime-order` rows (and `GET` rows at [`ROW_REFRESH_NS`]) against execd's record: each cumulative step a fill |
//! | what an ambiguous send became ([`TossLiveVenue::match_unknown`]) | inside the idempotency window the same request under the same key (Toss answers the first result); past it the order lists, a **unique** match only |
//! | what the account can spend ([`TossLiveVenue::cash_observation`]) | the cached `cashBuyingPower`, never a zero for a missing one |
//! | what the account holds ([`TossLiveVenue::observe`]) | the cached holdings, for a pair with no order working |
//! | the broker-side backup stop ([`TossLiveVenue::sync_backup_stops`]) | one conditional SINGLE per symbol below its lots' stops, every state in execd's ledger before the write ([`backup`]) |
//!
//! Every call into `stock-broker-toss` is behind [`TossBrokerIo`], and its one
//! production implementation is `toss_venue::api` (feature `toss-live`): this
//! module and its tests never name the client crate, so a change of its names
//! touches that one file. The account number and `accountSeq` never reach this
//! module: the I/O holds them; nothing here returns, stores or logs them.
//!
//! # Fill identity
//!
//! A Toss order row (`realtime-order` `data.order`, `GET /api/v1/orders/{id}`)
//! carries no fill id and no per-execution record: it states the order's
//! cumulative `filledQuantity`, `filledAmount`, `averageFilledPrice`. The
//! venue therefore emits one fill per **cumulative step against execd's own
//! record** ([`fill_step`]): `qty = row.filled − record.cumulative_filled`,
//! `fill_id = toss:<orderId>:<cumulative after>`, the price the step's amount
//! (`Δ filledAmount`, against the record's exact `filled_notional`) over its
//! quantity, and the fee the account's declared [`FeeSchedule`] of that fill —
//! the broker's commission and tax are kept on the row as evidence. A row
//! delivered twice, before or after a restart, lands on the same id with the
//! same facts; a row at or below the record's cumulative is no news.
//!
//! A step is used only when it is **exact**: the step's price divides out at
//! the plan's price scale, and the realtime channel was continuous while the
//! order worked (the channel is lossless only within a connected session;
//! Toss asks clients to re-sync with `GET` after a reconnect). Otherwise — a
//! coalesced multi-price jump after a gap, a record holding unattributed
//! shares — the order is restated from its row through
//! `HostService::resolve_broker_row` ([`TossLiveVenue::check_working`]), which
//! names no fill: the row names the order, so its shares are the order's and
//! enter its lots as an unnamed step (`storage::lot_fill`, lead D1/D4
//! 2026-10-21) — a protective sell finds them — and a fill id that names them
//! later moves no lot. That is the honest cost of a gap (the step's price is
//! the row's average), never the normal path.
//!
//! # UNKNOWN (§9-4)
//!
//! A create whose answer was lost is never sent blind. Inside the
//! `clientOrderId` window ([`TossBrokerIo::resend_is_idempotent`]: ten minutes
//! less the client's safety margin, from the attempt's durable instant) the
//! **same** body under the **same** key is asked again — Toss answers the
//! first request's result, or `409` while it is still being processed — and the
//! answer names the order, whose row then says what it became. Past the
//! window only the broker's records answer: the `OPEN` and `CLOSED` order lists,
//! matched by the client's rule ([`TossBrokerIo::match_order`]); a unique match
//! resolves, none waits and then goes to an operator, several go to an operator
//! at once. Nothing is ever resent past the window: the same key would then be
//! a second order.
//!
//! # `[U]` — to be confirmed against the broker
//!
//! [`BACKUP_STOP_BUFFER_BP`] (how far below the lot's stop the broker's backup
//! trigger sits); whether a `WATCHING` conditional order reserves sellable
//! quantity (taken as yes, the worst case: our own `SELL` reduces it first,
//! waiting at most `backup::BACKUP_SELL_HOLD_NS`);
//! whether a `DAY` order's end at the regular close arrives as a
//! `realtime-order` row; extended-session orders (the body has no session
//! field: a protective exit there is sent and Toss's answer recorded).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_execution::{
    ApprovalEvidence, BrokerSnapshot, BrokerVenue, CapitalAccountSnapshot, FeeSchedule, LotId,
    OrderEvent, OrderIntent, OrderKind, OrderRecord, TimeInForce,
};
use stock_position::{FillId, OrderId, Purpose, Side};

use super::driver::BookedOrder;
use super::kis_venue::{UnknownVerdict, WorkingVerdict, kst_date};
use super::live_approval::{LiveApprovalRead, LiveApprovalSource, LiveOnBlocker};
use super::live_caps;
use super::shadow_adapter::{AccountObservation, ShadowExecutionAdapter};
use super::{
    BrokerAdapter, BrokerBalanceFacts, BrokerCancelOutcome, BrokerCashObservation, BrokerRefusal,
    BrokerResolution, BrokerSubmitOutcome, ExecutionAdapter, IntentHandoff, KillRead, KillSource,
    NoKillSource, ObservationScope, PreflightInput, ReconcileObservation, VenueDeny, fee_at_scale,
};
use crate::execution::BrokerAttempt;

/// The production [`TossBrokerIo`]: the one place `stock-broker-toss` is named.
#[cfg(feature = "toss-live")]
pub mod api;
/// The broker-side backup stops and their ledger (safety audit CRIT-1).
pub mod backup;

// ───────────────────────────────────────────────────────────── constants

/// The prefix of every broker order id and fill id this venue names
/// (`toss:<orderId>`, `toss:<orderId>:<cumulative>`).
pub const BROKER_ORDER_PREFIX: &str = "toss";
/// The prefix of a `clientOrderId` this venue makes ([`client_order_id`]).
pub const CLIENT_ORDER_ID_PREFIX: &str = "sb";
/// `clientOrderId` `maxLength` (spec).
pub const CLIENT_ORDER_ID_LEN: usize = 36;
/// The create path.
pub const ORDERS_PATH: &str = "/api/v1/orders";
/// What a would-submit payload carries for the `X-Tossinvest-Account` header.
pub const MASKED_ACCOUNT: &str = "********";
/// How often working orders are re-read with `GET` (`OPEN` list) while any
/// works, and how often a row an order needs is asked for again (§9-4 "GET
/// 대조(5 s)").
pub const ROW_REFRESH_NS: i64 = 5 * 1_000_000_000;
/// How often the account's `OPEN` order list is asked for whether or not an
/// order of ours works (C1, FIX-1025 A8/D2): the open-orders read new risk
/// stands on. Six reads inside the deployed 30 s `T_fresh`
/// (`cash_max_age_ms`), one `ORDER_HISTORY` request each — far under the
/// group's paced rate (`stock_broker_toss::pacing`).
pub const OPEN_LIST_REFRESH_NS: i64 = 5 * 1_000_000_000;
/// How often an UNKNOWN create is asked again under its key inside the window.
pub const RESEND_PACE_NS: i64 = 5 * 1_000_000_000;
/// Most same-key re-asks of one UNKNOWN create (an order, or a backup
/// conditional) — safety audit LOW (e): past them the broker's lists decide,
/// as they do past the window. `[U]` prior: 6 (about 30 s at the pace).
pub const MAX_UNKNOWN_REASKS: u32 = 6;
/// How far below a lot's stop the broker-side backup trigger sits, in basis
/// points. `[U]` prior: 300 (3 %) — far enough that our own stop (the primary)
/// always acts first while the stack is up, close enough to cap a gap-down while
/// it is not.
pub const BACKUP_STOP_BUFFER_BP: u32 = 300;
/// How long a backup stop's conditional order is set to live, from the KST date
/// it is written on. Spec (`openapi.json` `ConditionalOrderCreateRequest.expireDate`,
/// `ConditionalOrderModifyRequest.expireDate`): "조건주문 만료일 (YYYY-MM-DD, 필수).
/// 오늘로부터 최대 1년까지 지정할 수 있습니다. 만료일까지 조건이 충족되지 않으면 자동
/// 만료됩니다." — a date, inclusive, at most one year from today. 360 days stays
/// inside that whatever the year's length and the KST/UTC edge (re-audit 2: there
/// is no holding-time limit, so a stop unchanged for a month is normal and must
/// not lapse). Renewed by a modify within [`BACKUP_STOP_RENEW_WITHIN_DAYS`].
pub const BACKUP_STOP_LIFETIME_DAYS: i64 = 360;
/// A standing backup conditional whose expiry is this many days away or fewer
/// (by KST date) is renewed by a modify that restates it with a fresh expiry
/// (re-audit 2); a renewal that does not take is tried again every
/// [`BACKUP_RETRY_NS`] for the month left.
pub const BACKUP_STOP_RENEW_WITHIN_DAYS: i64 = 30;
/// Most backup-stop writes one sync makes (each may wait on the broker).
pub const MAX_BACKUP_WRITES_PER_SYNC: usize = 1;
/// How long after a backup-stop write that did not take the same lot is tried
/// again. `[U]` prior: one minute.
pub const BACKUP_RETRY_NS: i64 = 60 * 1_000_000_000;
/// The prefix of an escalation for a backup stop whose create or modify answer
/// was lost past its key's window: whether a conditional order stands, and
/// which, is an operator's to establish (`GET /api/v1/conditional-orders`).
pub const BACKUP_STOP_UNKNOWN: &str = "BACKUP_STOP_UNKNOWN";
/// The prefix of an escalation for a `WATCHING` backup stop a later `OPEN`
/// conditional list no longer shows (re-audit 2): it fired, expired or was
/// cancelled outside this venue — the list settles it, and a new one is placed
/// while its lot is open.
pub const BACKUP_STOP_VANISHED: &str = "BACKUP_STOP_VANISHED";
/// Consecutive cancels of one order that did not leave before an operator is
/// told; past it the cancel is tried again only every
/// [`CANCEL_RETRY_BACKOFF_NS`]. `[U]` prior: ten (as the paper venue).
pub const CANCEL_NOT_SENT_LIMIT: u32 = 10;
/// The pause between cancel tries once [`CANCEL_NOT_SENT_LIMIT`] is reached.
pub const CANCEL_RETRY_BACKOFF_NS: i64 = 60 * 1_000_000_000;
/// Evidence rows kept for matching an UNKNOWN create past the window.
pub const MAX_EVIDENCE: usize = 5_000;
/// [`LiveVenueStatus::state`] of an opened venue.
pub const LIVE_VENUE_ENABLED: &str = "ENABLED";
/// [`LiveVenueStatus::state`] of a declared venue execd did not open.
pub const LIVE_VENUE_DISABLED: &str = "DISABLED";
/// The prefix of an escalation for an order a broker-side backup stop sold
/// outside execd's book.
pub const BACKUP_STOP_SOLD: &str = "BACKUP_STOP_SOLD";

/// Toss's `error.code` of a write refused because an order of the opposite
/// side works on the symbol (`409`).
pub const OPPOSITE_PENDING_ORDER_EXISTS: &str = "opposite-pending-order-exists";
/// The prefix of an escalation for a `SELL` Toss refused while a `BUY` of the
/// account worked on the symbol (safety audit CRIT-4).
pub const OPPOSITE_ORDER_PENDING: &str = "OPPOSITE_ORDER_PENDING";
/// The prefix of an operator notice (G3 8th A-2, carry-over 5, `[U]`): Toss
/// refused a `BUY` as `opposite-pending-order-exists` on a symbol where no
/// `SELL` of ours works but this venue's backup stop may stand — the
/// conditional counts as a pending opposite order. Once per account, symbol
/// and session; it holds nothing ([`TossLiveVenue::notice`]).
pub const BACKUP_BLOCKS_BUY: &str = "BACKUP_BLOCKS_BUY";
/// The code of a `SELL` this venue did not send because a `BUY` it must not
/// cancel works on the symbol (safety audit #6 LOW-2, `STAGE-BOUNDARIES.md`
/// §9-3): a person's `REDUCE` / `EXIT`, or the system's discretionary one,
/// beside a `BUY` a person placed (or one whose plan states no origin) — a
/// person's order never cancels another order, and only the system's
/// protective exit cancels a person's `BUY` (AGENTS §2) — or a person's
/// take-profit touch order beside any `BUY`. Refused under
/// [`BrokerRefusal::OppositeOrderPending`], the refusal Toss itself answers
/// there (`409`), its message naming the `BUY`; nothing is sent.
pub const OPPOSITE_BUY_KEPT: &str = "OPPOSITE_BUY_KEPT";
/// Toss's `error.code` of an order over its per-order maximum (`422`; spec,
/// `OrderModifyRequest.confirmHighValueOrder`: "30억원 이상의 주문은 본 플래그와
/// 무관하게 `422 max-order-amount-exceeded`").
pub const TOSS_MAX_ORDER_AMOUNT_CODE: &str = "max-order-amount-exceeded";
/// Toss's per-order maximum, KRW (the same spec line): refused whatever the
/// `confirmHighValueOrder` flag. A KR `[[live]]` per-order cap stays below it
/// (`live_config::validated_live`), so only a risk-reducing order (an exit, a
/// backup stop) can reach it.
pub const TOSS_MAX_ORDER_AMOUNT_KRW: i64 = 3_000_000_000;
/// The refusal code — and operator escalation prefix — of an order Toss
/// refused over its per-order maximum (finding 7): non-retryable
/// (`BrokerRefusal::PermanentReject`), and never a silent one. An exit that
/// large is not cut into several orders here: one broker order per intent is
/// an invariant (the chain's one attempt per intent, the idempotency key, fill
/// attribution and UNKNOWN recovery all key on it), so an operator decides.
pub const MAX_ORDER_AMOUNT_EXCEEDED: &str = "MAX_ORDER_AMOUNT_EXCEEDED";

/// The prefix of an operator notice for a `SELL` this venue withheld behind
/// the account's `BUY` cancels past the chain's resend window
/// (`service::durable::BROKER_RESEND_WINDOW_NS`, re-audit 6b): the chain then
/// settles the attempt `NOT_SENT` and the runtime plans the exit again — the
/// venue holds no time limit of its own, so it says so.
pub const PROTECTIVE_SELL_WITHHELD: &str = "PROTECTIVE_SELL_WITHHELD";

/// The first pause before a venue-own cancel of a `BUY` that did not take is
/// tried again (safety audit #7 follow-up 1): each further miss doubles it, up
/// to [`BUY_CANCEL_RETRY_CAP_NS`] — a protective exit waiting on the `BUY` is
/// never left behind one refusal, and Toss is never hammered every tick.
pub const BUY_CANCEL_RETRY_BASE_NS: i64 = 1_000_000_000;
/// The longest pause between tries of a venue-own `BUY` cancel.
pub const BUY_CANCEL_RETRY_CAP_NS: i64 = 30 * 1_000_000_000;
/// Toss's `error.code`s of a cancel refusal that is final for the order
/// (spec, `409` on modify/cancel; `404`): it filled, was cancelled, rejected or
/// replaced, or does not exist. Never asked again — the order's row settles
/// it ([`TossLiveVenue::check_working`]); a row read after the refusal that
/// still shows it working resumes the tries.
pub const FINAL_CANCEL_REFUSALS: [&str; 5] = [
    "already-filled",
    "already-canceled",
    "already-rejected",
    "already-modified",
    "order-not-found",
];
/// How long the system's protective exit may wait behind a `BUY` it cancels
/// before an operator is told, once ([`PROTECTIVE_SELL_BLOCKED`], safety audit
/// #7 follow-up 1): the runtime's own overdue grace past the protection
/// deadline (`composition::manage::PROTECTION_OVERDUE_GRACE_MS`, 10 s). The
/// venue holds no lot's deadline; a protective exit reaches it no later than
/// that deadline (planned at the breach, or as the deadline's own fallback),
/// so the wait counted from its first withholding passes this no later than
/// the runtime's `PROTECTION_OVERDUE` — and a cancel acknowledged within a few
/// seconds, which is normal, never raises it.
pub const PROTECTIVE_BUY_CANCEL_OVERDUE_NS: i64 =
    crate::composition::manage::PROTECTION_OVERDUE_GRACE_MS as i64 * 1_000_000;
/// The prefix of the escalation of a `BUY` still working at the broker when
/// the system's protective exit has waited [`PROTECTIVE_BUY_CANCEL_OVERDUE_NS`]
/// behind its cancel (safety audit #7 follow-up 1, AGENTS §2): the venue keeps
/// asking with its backoff, and an operator cancels the `BUY` at the broker.
pub const PROTECTIVE_SELL_BLOCKED: &str = "PROTECTIVE_SELL_BLOCKED";

/// How long a person's take-profit touch order may keep working with no
/// renewal from management before this venue cancels it itself (safety audit
/// #6 MED-2, #7 F3). The touch order (`HUMAN_TP`, `STAGE-BOUNDARIES.md` §9-3:
/// the lot's whole quantity as one `LIMIT` `DAY` reduce at the person's line,
/// intent `pm:<lot>:HUMAN_TP:<ns>`) is meant to rest only while management
/// steers it — management cancels it once the bid leaves the line — and while
/// it works the broker-side backup stop is reduced by it (`backup`:
/// `min(lots, broker)` less our working `SELL`s, nothing at all for a whole
/// lot). When management cannot steer it the order would rest, the lot
/// without its broker-side protection, until the session ends.
///
/// The lease follows management's progress, not the pipe: it is renewed only
/// by a runtime ping whose `steered` number moved (`Wire::Ping`,
/// `HostService::note_runner_tick`) — the runner's tick completed with its
/// commit accepted (or nothing to commit) while the outbox the live accounts'
/// frames travel had room. So a runtime gone or silent, one whose ticks are
/// refused while the pipe stays up, and one whose frames are held in a full
/// live outbox (`LIVE_OUTBOX_FULL` — a connected but slow execd, the retreat
/// cancel among the held frames) all leave the lease to run out; the pipe
/// worker's keepalive repeats the last ping's bytes and renews nothing, so a
/// stalled runtime loop behind a connected pipe does too.
///
/// Thirty seconds: fifteen times the link's own silence limit (`local.rs`
/// `IPC_TIMEOUT_NS`, 2 s, pings every 0.5 s), so a reconnect of the pipe, a
/// quick restart of the runtime or a few slow or refused ticks never fire it
/// and the order keeps its place in the queue; many of management's mark and
/// clock calls, so a runtime that has not steered that long is not watching
/// the line; and the chain's own settle horizon
/// (`service::durable::BROKER_RESEND_WINDOW_NS`, `backup::BACKUP_SETTLE_NS`).
/// The lot is then short of its backup for at most the lease, a row refresh
/// ([`ROW_REFRESH_NS`]) and a sync — never for the rest of the session.
/// Firing costs the order its queue place and one send at the next touch once
/// management steers again, nothing more: the lease errs short.
pub const TP_LEASE_NS: i64 = 30 * 1_000_000_000;

/// The prefix of the operator notice of a take-profit touch order this venue
/// cancelled when its lease ran out — no renewal from management for
/// [`TP_LEASE_NS`] (safety audit #6 MED-2, #7 F3). It blocks nothing.
pub const TP_LEASE_EXPIRED: &str = "TP_LEASE_EXPIRED";

/// The fault a cash observation execd refused raises.
pub const FAULT_CASH: &str = "cash";
/// The fault an account answer the venue could not state raises.
pub const FAULT_ACCOUNT: &str = "account";
/// The fault a `BUY` whose notional cannot be stated raises: the day's new risk is closed.
pub const FAULT_NEW_RISK_TALLY: &str = "new-risk-tally";

/// M2 (F25): new risk is refused while working orders of the account await their broker row
/// after a realtime-channel gap (or a restart) — what filled of them is not known.
pub const LIVE_ROWS_GAP_OPEN: &str = "LIVE_ROWS_GAP_OPEN";
/// M2: new risk is refused while execd refuses the account's cash observation
/// ([`FAULT_CASH`]): the runner's copy ages.
pub const LIVE_CASH_UNPUBLISHED: &str = "LIVE_CASH_UNPUBLISHED";
/// M2: new risk is refused while the account's answer cannot be stated ([`FAULT_ACCOUNT`]).
pub const LIVE_ACCOUNT_UNSTATABLE: &str = "LIVE_ACCOUNT_UNSTATABLE";
/// M2: new risk is refused for the rest of the KST trade date once a `BUY` sent that day whose
/// notional cannot be stated closed its tally ([`FAULT_NEW_RISK_TALLY`] shows it).
pub const LIVE_NEW_RISK_TALLY_CLOSED: &str = "LIVE_NEW_RISK_TALLY_CLOSED";

// ───────────────────────────────────────────────────────────── vocabulary

/// A Toss decimal as received: `units × 10^-scale`, exact — the client's
/// `TossDecimal`, restated so this module never names the client crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TossDec {
    /// The unscaled value.
    pub units: i128,
    /// The decimal places.
    pub scale: u8,
}

impl TossDec {
    /// `units × 10^-scale`.
    pub const fn new(units: i128, scale: u8) -> TossDec {
        TossDec { units, scale }
    }

    /// The value at `scale`, exactly, as an `i128`; `None` when it would drop
    /// a digit or overflow.
    pub fn units_at(self, scale: u8) -> Option<i128> {
        if scale >= self.scale {
            let factor = 10_i128.checked_pow(u32::from(scale - self.scale))?;
            self.units.checked_mul(factor)
        } else {
            let factor = 10_i128.checked_pow(u32::from(self.scale - scale))?;
            (self.units % factor == 0).then(|| self.units / factor)
        }
    }

    /// The value as a domain [`Fixed`] at `scale`, exactly; `None` when it
    /// would drop a digit or leave `i64`.
    pub fn to_fixed(self, scale: u8) -> Option<Fixed> {
        let units = self.units_at(scale)?;
        Fixed::new(i64::try_from(units).ok()?, scale).ok()
    }

    /// The value at `scale` rounded toward negative infinity, as a domain
    /// [`Fixed`]; `None` when it leaves `i64`. For a figure where less is the
    /// safe side (what the account may spend).
    pub fn floor_fixed(self, scale: u8) -> Option<Fixed> {
        let units = if scale >= self.scale {
            self.units_at(scale)?
        } else {
            let factor = 10_i128.checked_pow(u32::from(self.scale - scale))?;
            self.units.div_euclid(factor)
        };
        Fixed::new(i64::try_from(units).ok()?, scale).ok()
    }

    /// The smallest scale that states it exactly (`10.50` → `10.5`).
    pub fn normalized(self) -> TossDec {
        let mut value = self;
        while value.scale > 0 && value.units % 10 == 0 {
            value.units /= 10;
            value.scale -= 1;
        }
        value
    }

    /// A domain value, exactly.
    pub fn of_fixed(value: Fixed) -> TossDec {
        TossDec::new(i128::from(value.raw()), value.scale()).normalized()
    }

    /// The spec's decimal string (`"70000"`, `"150.25"`), normalized.
    pub fn to_text(self) -> String {
        let value = self.normalized();
        if value.scale == 0 {
            return value.units.to_string();
        }
        let negative = value.units < 0;
        let digits = value.units.unsigned_abs().to_string();
        let scale = usize::from(value.scale);
        let padded = if digits.len() <= scale {
            format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = padded.split_at(padded.len() - scale);
        format!("{}{whole}.{fraction}", if negative { "-" } else { "" })
    }
}

/// `orderType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TossOrderType {
    /// 지정가.
    Limit,
    /// 시장가.
    Market,
}

impl TossOrderType {
    /// The spec's spelling.
    pub const fn code(self) -> &'static str {
        match self {
            TossOrderType::Limit => "LIMIT",
            TossOrderType::Market => "MARKET",
        }
    }
}

/// `timeInForce` (spec): `DAY`; `CLS` (US + `LIMIT` = LOC); `OPG` (KR 시가단일가).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TossTif {
    /// 당일 유효.
    Day,
    /// 장 마감 주문 — US + `LIMIT` only.
    Cls,
    /// 장 개시 주문 — KR only.
    Opg,
}

impl TossTif {
    /// The spec's spelling.
    pub const fn code(self) -> &'static str {
        match self {
            TossTif::Day => "DAY",
            TossTif::Cls => "CLS",
            TossTif::Opg => "OPG",
        }
    }
}

/// The spec's `timeInForce` rule (SOURCE.md): `CLS` only on a US `LIMIT`, `OPG`
/// only on KR. Ready for the human order's `OPG`/`CLS` (§9-3), which needs
/// `stock_execution::TimeInForce` variants first; today only `DAY` reaches it
/// ([`toss_tif`]).
///
/// # Errors
///
/// Why the combination is not one Toss takes.
pub fn tif_rule(market: MarketId, order_type: TossOrderType, tif: TossTif) -> Result<(), String> {
    match (tif, market, order_type) {
        (TossTif::Day, _, _) => Ok(()),
        (TossTif::Cls, MarketId::Us, TossOrderType::Limit) => Ok(()),
        (TossTif::Cls, _, _) => Err("CLS is a US LIMIT (LOC) only".to_string()),
        (TossTif::Opg, MarketId::Kr, _) => Ok(()),
        (TossTif::Opg, _, _) => Err("OPG is a KR order only".to_string()),
    }
}

/// The Toss `timeInForce` of an execd order: `DAY`, `OPG` and `CLS` as
/// themselves (whether the market and order type take them is [`tif_rule`]'s);
/// `IOC`/`FOK` have no Toss counterpart and are refused, never approximated.
///
/// # Errors
///
/// The refusal.
pub fn toss_tif(tif: TimeInForce) -> Result<TossTif, String> {
    match tif {
        TimeInForce::Day => Ok(TossTif::Day),
        TimeInForce::Opg => Ok(TossTif::Opg),
        TimeInForce::Cls => Ok(TossTif::Cls),
        other => Err(format!("{} has no Toss timeInForce", other.code())),
    }
}

/// One create, as this venue states it — rebuilt byte for byte from the intent
/// alone, so the in-window re-request of an UNKNOWN create is the same body
/// under the same key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TossNewOrder {
    /// The idempotency key ([`client_order_id`]).
    pub client_order_id: String,
    /// The symbol's market (the rules depend on it; the body has none).
    pub market: MarketId,
    /// 종목 심볼 (KRX 6 characters, US ticker).
    pub symbol: String,
    /// 주문 방향.
    pub side: Side,
    /// 호가 유형.
    pub order_type: TossOrderType,
    /// 주문 유효 조건 — always stated (`DAY` included), so the body never
    /// leans on Toss's default.
    pub tif: TossTif,
    /// 주문 수량: whole shares (a fraction only on a US `MARKET` `SELL`).
    pub quantity: Qty,
    /// 지정가 (`LIMIT` only).
    pub price: Option<Price>,
    /// `confirmHighValueOrder`, sent only when `Some` ([`confirm_high_value`],
    /// finding 7).
    pub confirm_high_value: Option<bool>,
}

impl TossNewOrder {
    /// The JSON body as the client crate sends it (`clientOrderId`, `symbol`,
    /// `side`, `orderType`, `timeInForce`, `quantity`, `price`,
    /// `confirmHighValueOrder`). No account field: the account travels in a
    /// header the payload masks.
    pub fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        body.insert(
            "clientOrderId".into(),
            Value::from(self.client_order_id.as_str()),
        );
        body.insert("symbol".into(), Value::from(self.symbol.as_str()));
        body.insert("side".into(), Value::from(self.side.code()));
        body.insert("orderType".into(), Value::from(self.order_type.code()));
        body.insert("timeInForce".into(), Value::from(self.tif.code()));
        body.insert(
            "quantity".into(),
            Value::from(TossDec::of_fixed(self.quantity).to_text()),
        );
        if let Some(price) = self.price {
            body.insert(
                "price".into(),
                Value::from(TossDec::of_fixed(price).to_text()),
            );
        }
        if let Some(confirm) = self.confirm_high_value {
            body.insert("confirmHighValueOrder".into(), Value::from(confirm));
        }
        Value::Object(body)
    }
}

/// Who a live order's plan stands for, as far as `confirmHighValueOrder`
/// goes (finding 7): every intent of the plan `AUTO`, any `HUMAN`, or a plan
/// whose provenance is not stated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderOrigin {
    /// The runner's own decision.
    Auto,
    /// A human command.
    Human,
    /// The plan states no provenance.
    Unstated,
}

/// The origin of `order`'s plan ([`OrderOrigin`]).
pub fn order_origin(order: &BookedOrder) -> OrderOrigin {
    let actors: Vec<Option<stock_domain::human::ActionActor>> = order
        .handoff
        .plan
        .intents
        .iter()
        .map(|intent| intent.provenance().map(|provenance| provenance.actor))
        .collect();
    if actors.contains(&Some(stock_domain::human::ActionActor::Human)) {
        OrderOrigin::Human
    } else if !actors.is_empty()
        && actors
            .iter()
            .all(|actor| *actor == Some(stock_domain::human::ActionActor::Auto))
    {
        OrderOrigin::Auto
    } else {
        OrderOrigin::Unstated
    }
}

/// `confirmHighValueOrder` of `order` (finding 7; `STAGE-BOUNDARIES.md` §9-3).
/// Spec (`OrderCreateQuantityBased`, `OrderModifyRequest`,
/// `ConditionalOrderCreateRequest`): "1억원 이상의 주문 시 `true`가 아니면
/// `400 confirm-high-value-required`" — no side qualifier, so an exit of ₩1억
/// or more without it is refused.
///
/// * A `SELL` of the cash account — protective, reducing, an exit — always
///   `true`: the flag states awareness of the amount, and an exit is never
///   refused for it. The backup conditional likewise (`backup`). The
///   threshold is KRW, so on a US order too: always set, no FX needed.
/// * An automatic `BUY` — `true`: it is bounded by the owner's declared
///   `[[live]]` `order_notional_cap`, which is the owner's acknowledgment of
///   automatic order size.
/// * A human `BUY` — the human command's own flag
///   ([`human_confirm_high_value`]).
/// * A `BUY` whose plan states no provenance — none (refused at ₩1억 rather
///   than confirmed on a guess).
pub fn confirm_high_value(order: &OrderIntent, origin: OrderOrigin) -> Option<bool> {
    if order.side() == Side::Sell {
        return Some(true);
    }
    match origin {
        OrderOrigin::Auto => Some(true),
        OrderOrigin::Human => human_confirm_high_value(order),
        OrderOrigin::Unstated => None,
    }
}

/// The human command's `confirm_high_value` flag of a human-origin new-risk
/// order — **the one place the venue reads it** (finding 7): the
/// `OrderIntent` carries it ([`OrderIntent::high_value_confirmed`], set only
/// on a human-origin new-risk order whose command carried it). Stated, it is
/// `Some(true)`; not stated, `None` — a human `BUY` of ₩1억 or more is then
/// refused `400 confirm-high-value-required` rather than sent confirmed
/// without the owner having said so.
pub fn human_confirm_high_value(order: &OrderIntent) -> Option<bool> {
    order.high_value_confirmed().then_some(true)
}

/// The broker-side backup stop of one lot: a conditional `SINGLE` order, a
/// `MARKET` `SELL` of the lot's shares when the price trades at or through
/// `trigger` (`POST /api/v1/conditional-orders`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TossBackupStop {
    /// The idempotency key ([`client_order_id`] of the lot and its trigger).
    pub client_order_id: String,
    /// The symbol's market.
    pub market: MarketId,
    /// 종목 심볼.
    pub symbol: String,
    /// The lot's shares.
    pub quantity: Qty,
    /// 감시 가격 — on the market's tick grid.
    pub trigger: Price,
    /// 만료일 `YYYY-MM-DD`.
    pub expire_date: String,
    /// `confirmHighValueOrder`: always `Some(true)` on a backup stop (a
    /// risk-reducing `SELL`, [`confirm_high_value`]; finding 7).
    pub confirm_high_value: Option<bool>,
}

/// What one write became at the I/O — the client's `TossError::submit_fate`
/// classes, with the answer when there was one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TossSend<T> {
    /// Toss accepted it and answered with this.
    Accepted(T),
    /// Toss answered and placed (or changed) nothing: HTTP status, `error.code`,
    /// `error.message` (masked, bounded).
    Refused {
        /// HTTP status.
        status: u16,
        /// `error.code`.
        code: String,
        /// `error.message`.
        message: String,
    },
    /// `429`: the group's bucket is empty. An order write is never retried.
    RateLimited {
        /// `Retry-After`, seconds.
        retry_after_s: Option<u64>,
    },
    /// Nothing reached Toss (refused locally, the connection never opened, a
    /// build without the order sender).
    NotSent {
        /// Why.
        reason: String,
    },
    /// The I/O gave the request up before starting it and never sends it —
    /// proven, this process only.
    Withdrawn {
        /// Why.
        reason: String,
    },
    /// Toss may have placed (or changed) it: UNKNOWN.
    Unknown {
        /// Where certainty was lost.
        stage: String,
    },
}

/// `OrderStatus` (spec), with the client's `Unknown(code)` fallback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum TossOrderStatus {
    /// 체결 대기.
    Pending,
    /// 취소 대기.
    PendingCancel,
    /// 정정 대기.
    PendingReplace,
    /// 부분 체결.
    PartialFilled,
    /// 체결 완료.
    Filled,
    /// 취소 완료.
    Canceled,
    /// 거부됨.
    Rejected,
    /// 취소 거부 — a separate record; the original returns to its state.
    CancelRejected,
    /// 정정 거부 — a separate record.
    ReplaceRejected,
    /// 정정됨.
    Replaced,
    /// A code this build does not know, as Toss sent it.
    Unknown(String),
}

impl TossOrderStatus {
    /// Still working at the broker; `None` for an unknown code.
    pub const fn is_working(&self) -> Option<bool> {
        match self {
            TossOrderStatus::Pending
            | TossOrderStatus::PendingCancel
            | TossOrderStatus::PendingReplace
            | TossOrderStatus::PartialFilled => Some(true),
            TossOrderStatus::Filled
            | TossOrderStatus::Canceled
            | TossOrderStatus::Rejected
            | TossOrderStatus::CancelRejected
            | TossOrderStatus::ReplaceRejected
            | TossOrderStatus::Replaced => Some(false),
            TossOrderStatus::Unknown(_) => None,
        }
    }
}

/// One order row (`Order`, from `realtime-order` or `GET`), as the I/O
/// received it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TossOrderRow {
    /// 주문 식별자 (opaque).
    pub order_id: String,
    /// 종목 심볼.
    pub symbol: String,
    /// 주문 방향.
    pub side: Side,
    /// 호가 유형.
    pub order_type: TossOrderType,
    /// 주문 유효 조건.
    pub tif: TossTif,
    /// 주문 상태.
    pub status: TossOrderStatus,
    /// 주문 수량.
    pub quantity: TossDec,
    /// 주문 가격; `None` for `MARKET`.
    pub price: Option<TossDec>,
    /// 체결 수량.
    pub filled_quantity: TossDec,
    /// 평균 체결 가격.
    pub average_filled_price: Option<TossDec>,
    /// 총 체결 금액.
    pub filled_amount: Option<TossDec>,
    /// 총 체결 수수료 (evidence; the fill fee is the declared schedule's).
    pub commission: Option<TossDec>,
    /// 총 체결 세금 (evidence).
    pub tax: Option<TossDec>,
    /// `orderedAt`, wall ns, when it parsed.
    pub ordered_at_ns: Option<i64>,
    /// When the I/O received the row (wall ns).
    pub received_at_ns: i64,
    /// From the `realtime-order` channel (`false`: a `GET` answer).
    pub realtime: bool,
}

/// One answer, with when it was received (wall ns).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamped<T> {
    /// The answer.
    pub value: T,
    /// When it was received.
    pub at_ns: i64,
}

/// One holding (`HoldingsItem`) as Toss states it, in its currency. `GET /api/v1/holdings`
/// lists the whole brokerage account — KR and US shares in one list — so each row carries its
/// market and a venue reads only its own market's rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TossHolding {
    /// 종목 심볼.
    pub symbol: String,
    /// 시장 (`marketCountry`); `None` for a code this venue does not know — a row of
    /// neither account.
    pub market: Option<MarketId>,
    /// 보유 수량 (US may be fractional).
    pub quantity: TossDec,
    /// 매수 평균가 (`averagePurchasePrice`).
    pub average_purchase_price: TossDec,
    /// 현재가 (`lastPrice`).
    pub last_price: TossDec,
    /// 매입금액 (`marketValue.purchaseAmount`).
    pub purchase_amount: TossDec,
    /// 시장 평가금액 (`marketValue.amount`).
    pub market_value: TossDec,
    /// 손익금액 (`profitLoss.amount`).
    pub profit_loss: TossDec,
    /// 손익률, a decimal ratio (`profitLoss.rate`: `0.1077` = 10.77 %).
    pub profit_loss_rate: TossDec,
}

impl TossHolding {
    /// The row as the runner's broker-holding facts state it (FIX-1025 A10): its instrument when
    /// `instrument_id` names one, the quantity in whole shares (`None` for a fraction — never
    /// truncated — or a negative), each figure Toss's own decimal text, the rate in percent.
    pub fn facts(&self, instrument_id: Option<String>) -> crate::execution::BrokerHoldingFacts {
        let qty = self
            .quantity
            .units_at(0)
            .and_then(|units| u64::try_from(units).ok());
        crate::execution::BrokerHoldingFacts {
            symbol: self.symbol.clone(),
            instrument_id,
            qty,
            // Toss's holdings state no orderable quantity (that is `sellable-quantity`).
            orderable_qty: None,
            avg_price: Some(self.average_purchase_price.to_text()),
            price: Some(self.last_price.to_text()),
            purchase_amount: Some(self.purchase_amount.to_text()),
            eval_amount: Some(self.market_value.to_text()),
            pnl: Some(self.profit_loss.to_text()),
            pnl_rate_pct: ratio_as_percent(self.profit_loss_rate).map(TossDec::to_text),
        }
    }
}

/// `ratio × 100`, exactly (`0.1077` → `10.77`); `None` on overflow.
fn ratio_as_percent(ratio: TossDec) -> Option<TossDec> {
    if ratio.scale >= 2 {
        Some(TossDec::new(ratio.units, ratio.scale - 2))
    } else {
        let factor = 10_i128.checked_pow(u32::from(2 - ratio.scale))?;
        Some(TossDec::new(ratio.units.checked_mul(factor)?, 0))
    }
}

/// One refresh round's evaluation terms of the whole Toss account (M3), as received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TossEvaluation {
    /// KRW `cashBuyingPower`.
    pub cash_krw: TossDec,
    /// USD `cashBuyingPower`.
    pub cash_usd: TossDec,
    /// The KRW holdings' market value.
    pub held_krw: TossDec,
    /// The USD holdings' market value.
    pub held_usd: TossDec,
}

impl TossEvaluation {
    /// The terms as `live_caps` takes them, received at `at_ns`: the KRW terms each floored to
    /// whole won, the USD terms exact at the finer of their scales; `None` for a figure out of
    /// range.
    pub fn caps_terms(&self, at_ns: i64) -> Option<live_caps::Evaluation> {
        let won = |value: TossDec| {
            value
                .floor_fixed(live_caps::KRW_SCALE)
                .map(|fixed| i128::from(fixed.raw()))
        };
        let usd_scale = self.cash_usd.scale.max(self.held_usd.scale);
        let usd = self
            .cash_usd
            .units_at(usd_scale)?
            .checked_add(self.held_usd.units_at(usd_scale)?)?;
        Some(live_caps::Evaluation {
            krw_raw: won(self.cash_krw)?.checked_add(won(self.held_krw)?)?,
            usd_units: usd,
            usd_scale,
            as_of_ns: at_ns,
        })
    }
}

/// The newest account answers the I/O holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TossAccountCache {
    /// `cashBuyingPower` in the account's currency, when answered.
    pub buying_power: Option<Stamped<TossDec>>,
    /// The holdings, when answered.
    pub holdings: Option<Stamped<Vec<TossHolding>>>,
    /// The whole Toss account's evaluation terms of one refresh round (M3): both currencies'
    /// `cashBuyingPower` and the holdings' market value per currency (`HoldingsOverview`
    /// `marketValue.amount.krw` / `.usd` — 0 when it holds none in that currency) — the base a
    /// share cap is taken of (`live_caps::krw_base`). `None` until one round answered all three.
    pub evaluation: Option<Stamped<TossEvaluation>>,
    /// Toss's USD/KRW (`GET /api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW`,
    /// `midRate`), when answered (M3).
    pub usd_krw: Option<Stamped<TossDec>>,
    /// The broker refused the token (`401`) at this instant, unless a later
    /// answer came.
    pub auth_failed_at_ns: Option<i64>,
}

/// The `realtime-order` channel's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TossChannel {
    /// Subscribed and receiving.
    pub connected: bool,
    /// Since when it has been continuously connected; `None` while it is not.
    pub continuous_since_ns: Option<i64>,
}

/// `GET /api/v1/orders` `status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TossListStatus {
    /// 진행 중.
    Open,
    /// 종료.
    Closed,
}

/// Whether an UNKNOWN create may be asked again under its key now (safety
/// audit 2026-10-14, CRIT-3). An in-window re-ask can be the first send that
/// reaches the broker (the first was lost before Toss read it), so for an order
/// that adds risk it must stand on what preflight stood on: the driver re-reads
/// the account's kill and its ON right before and passes the verdict here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReaskGate {
    /// A protective order, or new risk on a clear kill and an ON account.
    Open,
    /// New risk the kill or the ON blocks now, with why: no re-ask — only the
    /// order lists may name what the first send became.
    Blocked(String),
}

/// The client's `match_order` answer, by order id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TossMatch {
    /// Exactly one order could be the attempt's.
    Unique(String),
    /// None could be — not proof it does not exist.
    None,
    /// Several could be: an operator decides.
    Ambiguous(Vec<String>),
}

// ───────────────────────────────────────────────────────────── the I/O seam

/// What the venue needs of the broker — `toss_venue::api`'s service in execd
/// (feature `toss-live`), a scripted fake in the goldens. Every method is
/// non-blocking except the writes, which wait at most `wait`. A read refused
/// by the rate limiter is paced and asked again by the I/O; a write never is.
pub trait TossBrokerIo {
    /// Whether this build can send an order at all (`Err` with why — a build
    /// without `toss-live-order`, credentials that did not load).
    fn order_capable(&self) -> Result<(), String>;
    /// `createOrder` (never resent by the I/O). `key_window` is how long from
    /// now a same-key re-request still falls inside its key's window
    /// ([`TossBrokerIo::resend_remaining`]); the I/O sends it only if it leaves
    /// within that (HIGH-2), else answers it `NotSent`. `None`: a first send.
    fn create(
        &mut self,
        order: &TossNewOrder,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String>;
    /// `cancelOrder`: answered with the **new** order id the cancel was issued.
    fn cancel(&mut self, order_id: &str, wait: Duration) -> TossSend<String>;
    /// `createConditionalOrder` (`SINGLE`, `MARKET` `SELL`): the conditional id.
    /// `key_window` as [`TossBrokerIo::create`]'s.
    fn create_conditional(
        &mut self,
        stop: &TossBackupStop,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String>;
    /// `modifyConditionalOrder`: the **new** conditional id (the modify replaces it).
    fn modify_conditional(
        &mut self,
        conditional_id: &str,
        stop: &TossBackupStop,
        wait: Duration,
    ) -> TossSend<String>;
    /// `cancelConditionalOrder`.
    fn cancel_conditional(&mut self, conditional_id: &str, wait: Duration) -> TossSend<()>;
    /// Asks for Toss's `OPEN` conditional list, every page (the answer arrives
    /// through [`TossBrokerIo::conditional_orders`]).
    fn request_conditional_orders(&mut self);
    /// The newest **whole** `OPEN` conditional list and when it was received;
    /// `None` before one (a list cut short by paging is not kept).
    fn conditional_orders(&self) -> Option<Stamped<Vec<TossConditional>>>;
    /// Asks for one conditional's own read, `GET
    /// /api/v1/conditional-orders/{conditionalOrderId}` (safety audit 3
    /// MED-2; the answer arrives through [`TossBrokerIo::conditional_order`]).
    fn request_conditional_order(&mut self, conditional_id: &str);
    /// The newest answer of `conditional_id`'s own read and when it was
    /// received; `None` before one. A read refused for itself (a rate limit,
    /// a lost answer, a `404` of another code than
    /// `conditional-order-not-found`) is not kept: it is asked again.
    fn conditional_order(&self, conditional_id: &str) -> Option<Stamped<TossConditionalRead>>;
    /// The newest account answers.
    fn account(&self) -> TossAccountCache;
    /// The non-secret fingerprint of the Toss account this I/O resolved —
    /// `stock_broker_toss::model::account_fingerprint` of its `accountSeq`,
    /// the first 16 hex of sha256 over its decimal text, the one function the
    /// broker view calls too (lead 2026-10-15) — `None` before the account
    /// resolved. The `accountSeq` itself never leaves the I/O.
    fn account_fingerprint(&self) -> Option<String>;
    /// Order rows received since the last drain, `realtime-order` and `GET`.
    fn drain_rows(&mut self) -> Vec<TossOrderRow>;
    /// Asks for every order of `status` (answers arrive through
    /// [`TossBrokerIo::drain_rows`]).
    fn request_orders(&mut self, status: TossListStatus);
    /// Asks for one order's detail.
    fn request_order(&mut self, order_id: &str);
    /// When both an `OPEN` and a `CLOSED` list were last received whole (the
    /// older of the two); `None` before both.
    fn lists_received_at(&self) -> Option<i64>;
    /// The newest **whole** `OPEN` order list (`GET /api/v1/orders?status=OPEN`,
    /// unpaged, every market of the account) and when it was received; `None`
    /// before one. A list holding an order this build cannot state as a row
    /// is not kept (the read then ages): the account's open-orders read
    /// ([`crate::execution::BrokerReadStatus`]) and the duplicate check
    /// ([`BrokerAdapter::working_unheld`]) stand on it (C1, FIX-1025 A8/D2).
    fn open_orders(&self) -> Option<Stamped<Vec<TossOrderRow>>>;
    /// The orders of the newest `OPEN` answer this build could not state as a row (a side,
    /// type or TIF code it does not know), by Toss order id, and when that answer came: why
    /// the list was not kept (C1). Empty while the newest answer was whole.
    fn open_orders_unstated(&self) -> Option<Stamped<Vec<String>>> {
        None
    }
    /// The `realtime-order` channel.
    fn channel(&self) -> TossChannel;
    /// The client's idempotency rule (`stock_broker_toss::resend_is_idempotent`).
    fn resend_is_idempotent(&self, first_sent_ns: i64, now_ns: i64) -> bool;
    /// How long after `now_ns` a same-key re-request of an attempt first sent
    /// at `first_sent_ns` may still leave (`reconcile::resend_remaining`);
    /// `None` once the window has closed.
    fn resend_remaining(&self, first_sent_ns: i64, now_ns: i64) -> Option<Duration>;
    /// The client's matching rule (`stock_broker_toss::match_order`) of
    /// `order`, sent first at `first_sent_ns` and last at `last_sent_ns`,
    /// against `rows`.
    fn match_order(
        &self,
        order: &TossNewOrder,
        first_sent_ns: i64,
        last_sent_ns: i64,
        rows: &[TossOrderRow],
    ) -> TossMatch;
}

// ───────────────────────────────────────────────────────────── pure rules

/// The `clientOrderId` of `key` (an intent's idempotency key, or a backup
/// stop's lot key): `sb` + the first 34 hex digits of its SHA-256 — 36
/// characters of `[a-z0-9]`, recomputable from the durable record after a
/// restart, the same for the same key always.
pub fn client_order_id(key: &str) -> String {
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    let mut id = String::with_capacity(CLIENT_ORDER_ID_LEN);
    id.push_str(CLIENT_ORDER_ID_PREFIX);
    id.push_str(&digest[..CLIENT_ORDER_ID_LEN - CLIENT_ORDER_ID_PREFIX.len()]);
    id
}

/// The broker order id execd records for Toss's `orderId`.
pub fn broker_order_id(order_id: &str) -> String {
    format!("{BROKER_ORDER_PREFIX}:{order_id}")
}

/// Toss's `orderId` of a broker order id this venue named.
pub fn toss_order_id(broker_order_id: &str) -> Option<&str> {
    broker_order_id
        .strip_prefix(BROKER_ORDER_PREFIX)?
        .strip_prefix(':')
        .filter(|id| !id.is_empty())
}

/// The fill id of the cumulative step ending at `cumulative` shares.
pub fn fill_id(order_id: &str, cumulative: Qty) -> String {
    format!(
        "{BROKER_ORDER_PREFIX}:{order_id}:{}",
        TossDec::of_fixed(cumulative).to_text()
    )
}

/// Whether `price` is one Toss takes on `market` (spec `price` description):
/// KR whole won; US at most four places under $1, at most two from $1 — the
/// spec truncates past that ("그 이하 자릿수는 절삭"), so a longer price is
/// refused here instead.
pub fn price_expressible(market: MarketId, price: Price) -> bool {
    if price.raw() <= 0 {
        return false;
    }
    let value = TossDec::of_fixed(price);
    match market {
        MarketId::Kr => value.scale == 0,
        MarketId::Us => {
            let below_one = value.units < 10_i128.pow(u32::from(value.scale));
            value.scale <= if below_one { 4 } else { 2 }
        }
    }
}

/// One cumulative step of an order: what [`fill_step`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FillStep {
    /// The row states nothing the record does not hold.
    Nothing,
    /// One exact fill.
    Fill {
        /// `toss:<orderId>:<cumulative after>`.
        fill_id: String,
        /// The step's shares.
        qty: Qty,
        /// The step's price at the plan's price scale.
        price: Price,
    },
    /// The row moves the record but no exact fill states it: the order's row
    /// must restate it (module doc).
    Inexact(String),
}

/// The cumulative step from `record` to `row` (module doc, "Fill identity"):
/// shares at scale 0, the price `(Δ filledAmount) / Δqty` exactly at
/// `price_scale` — against the record's exact `filled_notional` — or, when the
/// row states no amount and nothing filled before, its average price.
pub fn fill_step(record: &OrderRecord, row: &TossOrderRow, price_scale: u8) -> FillStep {
    let Some(filled) = row.filled_quantity.units_at(0) else {
        return FillStep::Inexact("a fractional filled quantity".to_string());
    };
    let held = i128::from(record.cumulative_filled().raw());
    if record.cumulative_filled().scale() != 0 {
        return FillStep::Inexact("the record's quantity is not whole shares".to_string());
    }
    if filled <= held {
        return FillStep::Nothing;
    }
    let Ok(step) = i64::try_from(filled - held) else {
        return FillStep::Inexact("a step out of range".to_string());
    };
    let Ok(qty) = Qty::new(step, 0) else {
        return FillStep::Inexact("a step out of range".to_string());
    };
    let price_raw = match row.filled_amount {
        Some(amount) => {
            let Some(amount) = amount.units_at(price_scale) else {
                return FillStep::Inexact(
                    "the filled amount is finer than the plan's price scale".to_string(),
                );
            };
            let before = match record.filled_notional() {
                Some(notional) if notional.scale() == price_scale => i128::from(notional.raw()),
                Some(notional) => match notional.normalize_to(price_scale) {
                    Ok(notional) => i128::from(notional.raw()),
                    Err(_) => {
                        return FillStep::Inexact(
                            "the record's notional is at another scale".to_string(),
                        );
                    }
                },
                None if held == 0 => 0,
                None => {
                    return FillStep::Inexact("the record's cost is unknown".to_string());
                }
            };
            let delta = amount - before;
            if delta <= 0 || delta % i128::from(step) != 0 {
                return FillStep::Inexact(
                    "the step's amount does not divide into one price".to_string(),
                );
            }
            delta / i128::from(step)
        }
        None if held == 0 => match row
            .average_filled_price
            .and_then(|average| average.units_at(price_scale))
        {
            Some(average) => average,
            None => {
                return FillStep::Inexact("no amount and no exact average price".to_string());
            }
        },
        None => return FillStep::Inexact("a later step without an amount".to_string()),
    };
    let Some(price) = i64::try_from(price_raw)
        .ok()
        .filter(|raw| *raw > 0)
        .and_then(|raw| Price::new(raw, price_scale).ok())
    else {
        return FillStep::Inexact("the step's price is out of range".to_string());
    };
    FillStep::Fill {
        fill_id: fill_id(
            &row.order_id,
            Qty::new(filled_i64(filled), 0).unwrap_or(qty),
        ),
        qty,
        price,
    }
}

fn filled_i64(filled: i128) -> i64 {
    i64::try_from(filled).unwrap_or(i64::MAX)
}

/// What the broker's row says the order is, as a reconciliation states it
/// (`BrokerResolution`): the state, the cumulative, the average price when it
/// is exact at `price_scale`, and what was cancelled. `Err` when the row
/// cannot be a state of this order (a fractional fill, a replaced order —
/// this venue never modifies one — or a code this build does not know).
///
/// # Errors
///
/// Why, for an operator.
pub fn row_resolution(
    record: &OrderRecord,
    row: &TossOrderRow,
    price_scale: u8,
) -> Result<BrokerResolution, String> {
    let filled = row
        .filled_quantity
        .to_fixed(0)
        .ok_or("a fractional or out-of-range filled quantity")?;
    let ordered = record.submitted_qty();
    if filled.raw() > ordered.raw() {
        return Err(format!(
            "the broker filled {} of an order of {}",
            filled.raw(),
            ordered.raw()
        ));
    }
    let rest = Qty::new(ordered.raw() - filled.raw(), 0).map_err(|e| e.to_string())?;
    let (observed, cancelled) = match &row.status {
        TossOrderStatus::Pending | TossOrderStatus::PendingReplace if filled.raw() == 0 => {
            (OrderState::Ack, None)
        }
        TossOrderStatus::Pending
        | TossOrderStatus::PendingReplace
        | TossOrderStatus::PartialFilled => (OrderState::Partial, None),
        TossOrderStatus::PendingCancel if filled.raw() == 0 => (OrderState::Ack, None),
        TossOrderStatus::PendingCancel => (OrderState::Partial, None),
        TossOrderStatus::Filled if rest.raw() == 0 => (OrderState::Filled, None),
        TossOrderStatus::Filled => {
            return Err("a FILLED row short of the order's quantity".to_string());
        }
        TossOrderStatus::Canceled => (OrderState::Cancelled, Some(rest)),
        TossOrderStatus::Rejected if filled.raw() == 0 => (OrderState::Rejected, None),
        // Refused after part of it filled: the rest is not working any more.
        TossOrderStatus::Rejected => (OrderState::Cancelled, Some(rest)),
        TossOrderStatus::Replaced => {
            return Err("a REPLACED row: this venue never modifies an order".to_string());
        }
        TossOrderStatus::CancelRejected | TossOrderStatus::ReplaceRejected => {
            return Err("the record of a refused cancel or modify is not the order".to_string());
        }
        TossOrderStatus::Unknown(code) => return Err(format!("an unknown order status {code}")),
    };
    let order_id = OrderId::new(broker_order_id(&row.order_id)).map_err(|e| e.to_string())?;
    Ok(BrokerResolution {
        broker_order_id: (observed != OrderState::Rejected).then_some(order_id),
        observed,
        cumulative_filled: filled,
        avg_fill_price: row
            .average_filled_price
            .and_then(|average| average.to_fixed(price_scale))
            .filter(|_| filled.raw() > 0),
        cancelled,
        broker_org_no: None,
        evidence: format!(
            "toss order row {} ({}, received {}{})",
            row.order_id,
            match &row.status {
                TossOrderStatus::Unknown(code) => code.clone(),
                other => format!("{other:?}"),
            },
            row.received_at_ns,
            if row.realtime { ", realtime" } else { ", GET" }
        ),
    })
}

/// The price scale an order's fills are stated at: its limit's, else the
/// plan's reservation price's.
fn price_scale_of(order: &BookedOrder) -> u8 {
    order
        .handoff
        .order
        .limit_price()
        .map_or(order.handoff.plan.reservation_price.scale(), |price| {
            price.scale()
        })
}

const fn working_at_broker(state: OrderState) -> bool {
    matches!(
        state,
        OrderState::Submitted | OrderState::Ack | OrderState::Partial | OrderState::PendingCancel
    )
}

// ───────────────────────────────────────────────────────────── the venue

/// Declared inputs of a live venue (the operator file's `[[live]]` entry and
/// the venue's priors). Nothing defaults them.
#[derive(Clone, Debug)]
pub struct TossLiveVenueConfig {
    /// The internal account label (never the broker number).
    pub account_id: String,
    /// The account's market.
    pub market: MarketId,
    /// The scale of the account's money (0 KRW, 2 USD …).
    pub money_scale: u8,
    /// The broker's lot (1 share).
    pub lot_size: i64,
    /// The account is a declared `[[live]]` account — the deployment's half of
    /// the live lock (`ApprovalEvidence::enable_trading`, with the order
    /// sender built).
    pub declared: bool,
    /// How long the driver waits for a write's answer.
    pub submit_wait: Duration,
    /// Past this age a cached account answer is `STALE`.
    pub cash_max_age_ns: i64,
    /// How long a cash observation may be used after the broker's answer.
    pub cash_validity_ns: i64,
    /// How long an unmatched UNKNOWN waits before it is an operator's.
    pub unknown_escalate_after_ns: i64,
    /// `[[live]]` per-order notional cap (new risk only): an amount, or a share
    /// of the broker evaluation (`live_caps::CapRule`).
    pub order_notional_cap: live_caps::CapRule,
    /// `[[live]]` daily new-risk cap (new risk only, KST trade date).
    pub daily_new_risk_cap: live_caps::CapRule,
    /// The account's fee schedule: the fee each fill is booked at.
    pub fees: FeeSchedule,
    /// [`BACKUP_STOP_BUFFER_BP`], or the deployment's.
    pub backup_stop_buffer_bp: u32,
}

/// What the venue knows of one order it sent.
#[derive(Clone, Debug)]
struct LiveOrder {
    instrument: InstrumentId,
    /// Toss's order id, once an answer or a match named it.
    order_id: Option<String>,
    /// Its side, when the venue saw the order (a send or a seat).
    side: Option<Side>,
    /// Its shares, when the venue saw the order.
    qty: Option<Qty>,
}

/// A cancel the venue sent and the broker has not answered for good.
#[derive(Clone, Debug)]
struct CancelEpisode {
    /// The cancel's own new order id; `None` for one adopted from the
    /// original's `PENDING_CANCEL` / `CANCELED` row after a restart (LOW (c)).
    cancel_order_id: Option<String>,
    /// When the episode began (sent, or adopted).
    since_ns: i64,
    /// Execd asked for it ([`BrokerAdapter::cancel`], its record
    /// `PENDING_CANCEL`): its end is answered there. `false` for a cancel this
    /// venue sent of its own — a take-profit touch order's lease or the
    /// drain, a `BUY` withdrawn for an OFF, a kill, the drain or a `SELL` —
    /// whose end the order's row restates (`check_working`) until a cancel of
    /// execd's adopts it (safety audit #7 F1).
    execd_asked: bool,
}

/// A venue-own cancel of a working `BUY` that has not taken yet (safety audit
/// #7 follow-up 1): Toss refused it, it did not leave, it was rate limited or
/// its answer was lost. The `BUY` is asked again after a doubling backoff
/// ([`BUY_CANCEL_RETRY_BASE_NS`] up to [`BUY_CANCEL_RETRY_CAP_NS`]) for as long
/// as it works and is to be cancelled — a refusal Toss marks final
/// ([`FINAL_CANCEL_REFUSALS`]) waits for the order's row instead.
#[derive(Clone, Copy, Debug, Default)]
struct BuyCancelRetry {
    /// Tries in a row that did not take.
    misses: u32,
    /// The earliest instant the next try may go.
    next_ns: i64,
    /// When Toss answered a refusal it marks final (the order filled, was
    /// cancelled, rejected or replaced, or is not found): no try goes until a
    /// row of the order read after it says it still works.
    final_at: Option<i64>,
}

/// A `SELL` withheld behind the account's `BUY` cancels (CRIT-4, re-audit 6b).
#[derive(Clone, Debug)]
struct WithheldSell {
    /// Its instrument.
    instrument: String,
    /// Since when it waits.
    since_ns: i64,
    /// It is the system's protective exit ([`Seller::Protective`]): a `BUY`
    /// still working past [`PROTECTIVE_BUY_CANCEL_OVERDUE_NS`] is escalated
    /// ([`PROTECTIVE_SELL_BLOCKED`]).
    protective: bool,
}

/// Since when an order needs the broker's row of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowNeed {
    revision: u64,
    since_ns: i64,
    first_ns: i64,
}

/// A `BUY` counted in the new risk that left (HIGH-3): what
/// [`live_caps::day_new_risk`] reads — the order, its plan's reservation
/// price (a `MARKET` order's bound), and the instant it counts at.
#[derive(Clone, Debug)]
struct CountedNewRisk {
    order: OrderIntent,
    reservation: Option<Price>,
    at_ns: i64,
}

/// One fill the venue turned a row step into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveFill {
    /// The intent whose order filled.
    pub intent_id: String,
    /// The durable event id (`toss-fill:<fill id>`).
    pub event_id: String,
    /// The `Fill` event.
    pub event: OrderEvent,
    /// When the row arrived.
    pub received_at_ns: i64,
}

/// What one [`TossLiveVenue::poll`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LivePoll {
    /// Fills of orders execd holds, in row order.
    pub fills: Vec<LiveFill>,
    /// Broker refusals of orders it had accepted, nothing filled
    /// (`intent`, `Rejected`).
    pub refusals: Vec<(String, OrderEvent)>,
    /// Rows of orders this venue does not know (kept as evidence).
    pub orphans: usize,
    /// Rows that could not be used, with why.
    pub anomalies: Vec<String>,
}

/// One open live lot the backup stop protects — the input seam
/// ([`TossLiveVenue::sync_backup_stops`]): the runtime's lot as its
/// `position_state` row states it (`live_protection_from_rows`), or another
/// producer of the same facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveLotProtection {
    /// The lot (`position_state.position_id`).
    pub lot_key: String,
    /// Its instrument.
    pub instrument: InstrumentId,
    /// Its shares.
    pub qty: Qty,
    /// Its current stop.
    pub stop: Price,
    /// The capital actions the runtime applied to the lot's basis, oldest
    /// first (`stock_position::PositionState::rebases`, `plan/LIVE.md`
    /// LIVE-12): its `qty` and `stop` are on the basis they leave — what a
    /// standing backup stop's trigger is put on before the next session
    /// (8th audit part B).
    pub rebases: Vec<LotRebase>,
    /// Its TP1 guard, once set (`stock_position::PositionState::tp1_guard`,
    /// FLOW-1018 §1-7): what the backup stop follows (`backup::backup_legs`).
    pub tp1_guard: Option<LotGuard>,
}

/// A live lot's TP1 guard as the backup stop reads it
/// (`stock_position::Tp1Guard`): `qty` of its shares — the part TP2 takes —
/// leave at or under `line`, while the lot's own stop stays the stop of every
/// share (so the guarded shares' stop is the higher of the two).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LotGuard {
    /// The guarded shares (whole shares, at most the lot's).
    pub qty: Qty,
    /// Their line, on the lot's price basis.
    pub line: Price,
}

/// One capital action the runtime applied to a live lot's basis
/// (`stock_position::BasisRebase`, LIVE-12), as the backup stop reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotRebase {
    /// The ledger action's identity (`share_actions::KnownAction::identity`),
    /// or `<identity>:BROKER_QTY` for one the runtime derived from the
    /// broker's holding.
    pub action_id: String,
    /// The first session on the new basis (`Date32`, market-local).
    pub ex_date: i32,
    /// The factor the lot's prices were divided by.
    pub price_factor: stock_position::QtyFactor,
}

/// A share action of an instrument the lake's ledger states, whose boundary
/// has begun (`share_actions::ShareActionBook::begun`, execd's own read of the
/// ledger the runtime applies): what the lots' [`LotRebase`]s are checked
/// against before a backup stop stands across it (8th audit part B).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerAction {
    /// The action's identity (`KnownAction::identity` / `UnresolvedAction::identity`).
    pub identity: String,
    /// When the holding takes it — the ex-date's market-local midnight for a
    /// live account, ns.
    pub boundary_ns: i64,
}

/// Where one backup conditional stands in execd's ledger (`backup`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BackupState {
    /// A create was written to the ledger and sent; its answer not yet held.
    PendingCreate,
    /// It stands at Toss under `conditional_id`.
    Watching,
    /// A modify of `conditional_id` was sent; its answer not yet held.
    PendingModify,
    /// A cancel of `conditional_id` was sent; its answer not yet held.
    PendingCancel,
    /// An answer was lost (or a restart found a write in flight): only Toss's
    /// `OPEN` conditional list decides.
    Unknown,
}

/// One symbol's backup stop, as execd's ledger holds it (`backup`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BackupStop {
    /// The symbol (the ledger's key with the account).
    pub symbol: String,
    /// Its instrument.
    pub instrument: String,
    /// Where it stands.
    pub state: BackupState,
    /// The conditional order's current id (a modify issues a new one); `None`
    /// before a create's answer.
    pub conditional_id: Option<String>,
    /// The create's idempotency key.
    pub client_order_id: String,
    /// Its shares.
    pub qty: Qty,
    /// Its trigger.
    pub trigger: Price,
    /// Its expiry date as sent (`YYYY-MM-DD`): an in-window re-ask is the same
    /// body.
    pub expire_date: String,
    /// When its last write was sent (wall ns).
    pub sent_at_ns: i64,
    /// When it was last confirmed (wall ns).
    pub at_ns: i64,
}

/// One conditional order of Toss's `OPEN` list (`GET /api/v1/conditional-orders`,
/// every page), as the venue judges it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TossConditional {
    /// Its id.
    pub conditional_id: String,
    /// The symbol.
    pub symbol: String,
    /// Standing — `WATCHING`, `PAUSED`, `ORDERING`, or a status this build does
    /// not know (counted as standing).
    pub active: bool,
    /// Of our kind — `SINGLE`, `MARKET`, its one leg a `SELL` — or of a shape
    /// this build does not know (counted as ours).
    pub ours_shape: bool,
    /// Of our kind for certain: every code known and `SINGLE`, `MARKET`, one
    /// `SELL` leg — the one shape a lost answer may adopt (re-audit 5).
    pub shape_certain: bool,
    /// Its shares.
    pub quantity: TossDec,
    /// Its trigger.
    pub trigger: Option<TossDec>,
    /// Its expiry date as Toss states it (`YYYY-MM-DD`); `None` when the
    /// answer states none (safety audit 3 MED-1: what a conditional adopted by
    /// its id is restated with).
    pub expire_date: Option<String>,
}

/// What one conditional's own read answered (`GET
/// /api/v1/conditional-orders/{conditionalOrderId}`, safety audit 3 MED-2):
/// what decides whether a conditional a list no longer shows is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TossConditionalRead {
    /// Toss holds it, as it states it now: [`TossConditional::active`] is
    /// false once it ended (`ORDERED`, `COMPLETED`, `EXPIRED`, or every leg
    /// ended — a cancelled `SINGLE` included).
    Found(TossConditional),
    /// `404 conditional-order-not-found`: Toss holds no conditional of that
    /// id.
    NotFound,
}

/// A conditional of ours this venue replaced (an accepted modify) or
/// cancelled, as it stood then (safety audit 3 MED-2): one standing again
/// beside the ledger's, exactly so, is a duplicate of ours. Kept in this
/// process only — after a restart nothing proves a duplicate ours, and it is a
/// notice, never cancelled.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Superseded {
    conditional_id: String,
    qty: Qty,
    trigger: Price,
}

/// execd's backup-stop ledger (`execution.sqlite` `toss_backup_stops`), the
/// venue's only durable state: written **before** each conditional write
/// (`backup` module doc). A write that fails sends nothing.
pub trait BackupLedger {
    /// Writes `stop` as it stands now (inserted or replaced).
    ///
    /// # Errors
    ///
    /// Why it was not written.
    fn put(&mut self, account_id: &str, stop: &BackupStop) -> Result<(), String>;
    /// Removes `symbol`'s row: nothing of ours stands there.
    ///
    /// # Errors
    ///
    /// Why it was not removed.
    fn remove(&mut self, account_id: &str, symbol: &str) -> Result<(), String>;
}

/// A ledger that keeps nothing (a venue with no execd book: the goldens of the
/// pure rules).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoBackupLedger;

impl BackupLedger for NoBackupLedger {
    fn put(&mut self, _account_id: &str, _stop: &BackupStop) -> Result<(), String> {
        Ok(())
    }

    fn remove(&mut self, _account_id: &str, _symbol: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Our own `SELL` waiting for its symbol's conditional to be reduced (`backup`).
#[derive(Clone, Debug)]
struct SellHold {
    symbol: String,
    qty: Qty,
    since_ns: i64,
}

/// What one backup-stop write did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BackupOutcome {
    /// A conditional was placed for the symbol.
    Placed {
        /// The symbol.
        symbol: String,
        /// Its trigger.
        trigger: Price,
    },
    /// The lots' stop rose (or their shares moved): the conditional was
    /// modified.
    Moved {
        /// The symbol.
        symbol: String,
        /// The old trigger.
        from: Price,
        /// The new trigger.
        to: Price,
    },
    /// No lot is left on the symbol: its conditional was cancelled.
    Cancelled {
        /// The symbol.
        symbol: String,
    },
    /// A lost answer settled from Toss's list: the conditional standing under
    /// the ledger row's own id, restated as Toss states it (safety audit 3
    /// MED-1), else the one standing on the symbol that is exactly the ledger
    /// row's — our shape for certain, its shares and trigger — is the ledger's
    /// (re-audit 5).
    Adopted {
        /// The symbol.
        symbol: String,
        /// The conditional.
        conditional_id: String,
    },
    /// A lost answer settled from Toss's list: nothing of ours stands on the
    /// symbol; the row is gone.
    Cleared {
        /// The symbol.
        symbol: String,
    },
    /// The conditional's expiry was near: it was restated by a modify with a
    /// fresh one, its shares and trigger as they were (re-audit 2).
    Renewed {
        /// The symbol.
        symbol: String,
        /// The new expiry date as sent (`YYYY-MM-DD`).
        expire_date: String,
    },
    /// A `WATCHING` conditional a later `OPEN` list no longer shows: the row
    /// is `UNKNOWN`, an operator is told, and the list settles it (re-audit 2).
    Vanished {
        /// The symbol.
        symbol: String,
        /// The conditional the ledger held.
        conditional_id: String,
    },
    /// A conditional of our kind on Toss's list that this venue did not place
    /// — no ledger row and no live lot on its symbol, or not the exact one a
    /// lost answer was waiting for: an operator is told, and it is never
    /// modified or cancelled (re-audit 5).
    Foreign {
        /// The symbol.
        symbol: String,
        /// The conditional.
        conditional_id: String,
    },
    /// Safety audit 3 MED-2: a conditional this venue superseded (modified or
    /// cancelled) stood again beside the ledger's, exactly as it was: it was
    /// cancelled (an operator is told only of one whose cancel does not take,
    /// `backup::BACKUP_STOP_DUPLICATE`).
    DuplicateCancelled {
        /// The symbol.
        symbol: String,
        /// The duplicate.
        conditional_id: String,
    },
    /// A conditional fired after our own sale and its order was refused by
    /// sellable quantity — the duplicate the contract expects to be refused.
    FiredAfterSaleRefused {
        /// The refused order.
        order_id: String,
        /// The instrument.
        symbol: String,
    },
    /// A conditional sold shares outside execd's book: an operator decides.
    SoldOutsideBook {
        /// The order.
        order_id: String,
        /// The instrument.
        symbol: String,
    },
    /// The write was refused, did not leave, or its answer was lost.
    Failed {
        /// The symbol (or the instrument, when it has no symbol).
        symbol: String,
        /// Why (the broker's code, `NOT_SENT`, `UNKNOWN`).
        reason: String,
    },
}

/// A `BUY` of the account that may still work at the broker, as execd's
/// book holds it (re-audit 4): what a stop of the live execd must not leave
/// behind unknowingly — filled while the stack is down, its lot would have no
/// runtime lot and so no backup stop until the next boot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveWorkingBuy {
    /// The intent.
    pub intent_id: String,
    /// Execd's broker order id (`toss:<orderId>`), once one is named.
    pub order_id: Option<String>,
    /// Its state in execd's book (`SUBMITTED`, `ACK`, `PARTIAL`,
    /// `PENDING_CANCEL`, `UNKNOWN_RECOVERY`).
    pub state: &'static str,
    /// A cancel of it is in flight: execd's own (`PENDING_CANCEL`), or one
    /// this venue sent (a drain, an OFF, a `SELL` on its symbol).
    pub cancel_sent: bool,
}

/// A person's take-profit touch order of the account (`HUMAN_TP`,
/// `pm:<lot>:HUMAN_TP:<ns>`) that may still work at the broker, as execd's
/// book holds it (safety audit #6 MED-2, lead 2026-10-15): what a drain
/// cancels with the account's `BUY`s, holds its lease for, and a stop waits
/// on — left working while nothing watches its line, it keeps the lot's
/// backup stop reduced until the next boot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveWorkingTouchOrder {
    /// The intent.
    pub intent_id: String,
    /// Execd's broker order id (`toss:<orderId>`), once one is named.
    pub order_id: Option<String>,
    /// Its state in execd's book (`SUBMITTED`, `ACK`, `PARTIAL`,
    /// `PENDING_CANCEL`, `UNKNOWN_RECOVERY`).
    pub state: &'static str,
    /// A cancel of it is in flight: execd's own (`PENDING_CANCEL`), or one
    /// this venue sent (its lease ran out, or the drain).
    pub cancel_sent: bool,
}

/// One open lot of a [`BackupRestoreWait`] symbol, as last handed to the venue
/// ([`TossLiveVenue::sync_backup_stops`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct BackupRestoreLot {
    /// The lot (`position_state.position_id`).
    pub lot_key: String,
    /// Its shares, as a decimal.
    pub qty: String,
    /// Its stop, as a decimal.
    pub stop: String,
}

/// A symbol whose take-profit touch order a cancel of this venue's own ended
/// (its lease, or the drain) and whose backup stop is not yet placed again at
/// what its lots want (`tp_restore`, safety audit #7 F1,
/// [`TossLiveVenue::backup_restore_waits`]): what a live execd's drain waits
/// on — at most `live_config::LIVE_BUY_CANCEL_GRACE`
/// (`HostService::note_backup_restore_pending`) — and writes down with its
/// lots when it stops waiting (`drain_left::DrainLeft::backup_restore_pending`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct BackupRestoreWait {
    /// The account.
    pub account_id: String,
    /// The symbol.
    pub symbol: String,
    /// When the venue saw the touch order's end (wall ns).
    pub since_ns: i64,
    /// The symbol's open lots as last handed in — the shares a backup stop
    /// does not cover as it should now.
    pub lots: Vec<BackupRestoreLot>,
    /// The backup row the ledger holds for the symbol now (`STATE n share(s),
    /// trigger p`); `None` when none stands.
    pub backup: Option<String>,
}

/// The prefix of the draining venue's line for its take-profit touch orders
/// still working at the broker (safety audit #6 MED-2, lead 2026-10-15): the
/// drain cancels them, and execd's drain holds its lease on each until it has
/// ended (`DurableExecution::drain_counts` counts a live touch order still
/// working) — at most the drain's cancel window
/// (`drain_left::DRAIN_CANCEL_WINDOW_NS`), past which one still working is
/// written down as left (safety audit #7 F1).
pub const DRAIN_TOUCH_ORDER_PENDING: &str = "DRAIN_TOUCH_ORDER_PENDING";
/// The prefix of the draining venue's line — and of the drain's hold — for a
/// symbol whose take-profit touch order ended and whose backup stop is not
/// yet placed again (safety audit #7 F1): the touch order's end is restated in
/// execd's book as it is, and the wait for the backup is the venue's own flag
/// (`tp_restore`, [`TossLiveVenue::backup_restore_waits`]), which execd's drain
/// holds its lease on for at most `live_config::LIVE_BUY_CANCEL_GRACE`
/// (`HostService::note_backup_restore_pending`).
pub const DRAIN_BACKUP_RESTORE_PENDING: &str = "DRAIN_BACKUP_RESTORE_PENDING";

/// The live venue's own readiness, apart from every other venue's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveVenueStatus {
    /// The account.
    pub account_id: String,
    /// `TOSS`.
    pub venue: &'static str,
    /// [`LIVE_VENUE_ENABLED`] or [`LIVE_VENUE_DISABLED`].
    pub state: &'static str,
    /// Why it is disabled; `None` while it is enabled.
    pub reason_code: Option<&'static str>,
    /// The Toss account the venue trades, as a non-secret fingerprint
    /// ([`TossBrokerIo::account_fingerprint`]: the first 16 hex of sha256 over
    /// the resolved `accountSeq`'s decimal text), never the number itself;
    /// `None` before the account resolved and for a venue execd did not
    /// open. The broker view publishes the same of its snapshot, and the desk
    /// holds the two against each other (`ACCOUNT_MISMATCH`, lead 2026-10-15).
    pub account_fingerprint: Option<String>,
    /// The account's ON as read now (`ON`, `OFF`, `UNREADABLE`).
    pub approval: &'static str,
    /// Why it does not read ON, when a code says so
    /// (`LiveApprovalRead::reason_code`: `LIVE_APPROVAL_DECLARATION_CHANGED`,
    /// `LIVE_CREDENTIAL_CHANGED` (re-audit 6c), `LIVE_CREDENTIAL_BINDING_LOST`
    /// (safety audit 3 LOW-2), `LIVE_APPROVAL_UNREADABLE`);
    /// `None` when ON and for a plain OFF. The desk reads it as
    /// `approval_reason_code`.
    pub approval_code: Option<&'static str>,
    /// The `LIVE_ENABLE` / `LIVE_DISABLE` command the ON as read rests on;
    /// `None` when no command ever set it (OFF by default) or it is unreadable.
    pub approval_command_id: Option<String>,
    /// Since when it holds (the command's `approved_at_ns` / `revoked_at_ns`),
    /// Unix ns; `None` with no command.
    pub approval_since_ns: Option<i64>,
    /// The broker refused the token (`401`) at this instant, and no answer
    /// came since; `None` while the token is accepted or nothing was asked yet.
    pub token_rejected_at_ns: Option<i64>,
    /// When the account's newest whole answer arrived (the older of buying
    /// power and holdings); `None` before both.
    pub account_answered_at_ns: Option<i64>,
    /// When the order lists (`OPEN` and `CLOSED`) were last both received
    /// whole — the broker side of the orders' reconcile; `None` before both.
    pub orders_listed_at_ns: Option<i64>,
    /// What blocks a `LIVE_ENABLE` now (codes, [`LiveOnBlocker`]).
    pub on_blockers: Vec<&'static str>,
    /// The broker takes orders from this venue now.
    pub order_capability: bool,
    /// Account answers fresh, the order channel continuous and the account ON:
    /// new risk may go.
    pub new_risk_ready: bool,
    /// Every reason it is not.
    pub degraded: Vec<String>,
    /// Orders handed to an operator.
    pub manual_intervention: Vec<String>,
    /// Lines an operator should read that hold nothing (re-audit 5, 6b): a
    /// conditional of our kind this venue never placed and will never touch, a
    /// protective sell withheld past the chain's resend window. Newest last,
    /// bounded.
    pub operator_notices: Vec<String>,
    /// The account's `BUY`s that may still work at the broker (re-audit 4):
    /// what a stop of the live execd waits on before it ends the task, and
    /// states and records when it cannot.
    pub working_buys: Vec<LiveWorkingBuy>,
    /// The account's take-profit touch orders that may still work at the
    /// broker (safety audit #6 MED-2): a drain cancels them with the `BUY`s
    /// and a stop waits on them and records them the same way.
    pub working_touch_orders: Vec<LiveWorkingTouchOrder>,
    /// Symbols whose take-profit touch order a cancel of ours ended (its
    /// lease, or the drain) and whose backup stop is not yet placed again at
    /// what the lots want: a stop waits on them too, and execd's own drain
    /// (both at most `live_config::LIVE_BUY_CANCEL_GRACE`). Each with its lots
    /// and the backup row the ledger holds ([`BackupRestoreWait`], the drain-left
    /// record's shape): what a forced stop records for a person (safety audit
    /// #7 follow-up 3).
    pub backup_restore_pending: Vec<BackupRestoreWait>,
    /// The cash observation last published to the runner.
    pub broker_cash: Option<BrokerCashObservation>,
    /// Whether the `realtime-order` channel is connected.
    pub channel_connected: Option<bool>,
    /// The account truth's quality as preflight reads it.
    pub account_truth: Option<Quality>,
    /// The backup stops the venue keeps.
    pub backup_stops: Vec<BackupStop>,
    /// The latest backup-stop outcomes, newest last (bounded).
    pub backup_outcomes: Vec<BackupOutcome>,
    /// The account's caps as the venue's admit judges them now
    /// ([`LiveCapsStatus`]); `None` for a venue execd did not open. Absent from
    /// the file when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<LiveCapsStatus>,
}

/// The caps a live venue's admit holds new risk to now (`live_caps::cap_raw`,
/// the planner's function), for the desk's ON panel: the declared form, the
/// broker evaluation a share is taken of and its instant, the two caps and
/// what today already sent — or the code that holds every new-risk order while
/// a cap cannot be stated. A cap of 0 (an account with no deposit) is stated
/// as 0, not as a refusal: every new-risk order is then over it
/// (`VENUE_ORDER_NOTIONAL_CAP`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveCapsStatus {
    /// The money scale every raw figure here is at.
    pub money_scale: u8,
    /// The per-order cap's share of the broker evaluation, ppm; `None` for an
    /// amount.
    pub per_order_ppm: Option<u32>,
    /// The daily cap's share, ppm; `None` for an amount.
    pub daily_ppm: Option<u32>,
    /// The broker evaluation (buying power plus the holdings' value in the
    /// account's currency), raw; `None` before both answers.
    pub basis_raw: Option<i64>,
    /// When the older of its answers arrived (wall ns).
    pub basis_as_of_ns: Option<i64>,
    /// The per-order cap now, raw; `None` while it cannot be stated.
    pub per_order_raw: Option<i64>,
    /// The daily cap now, raw; `None` while it cannot be stated.
    pub daily_raw: Option<i64>,
    /// What today's `BUY`s already take of it: this account's for a declared amount; for a
    /// share, every live account's of the Toss credential (M3), in this account's currency.
    pub daily_sent_raw: Option<i64>,
    /// The other live accounts of the Toss credential whose sends today the shared daily share
    /// counts (M3); empty when none sent.
    pub daily_shared_with: Vec<String>,
    /// Toss's USD/KRW the shares are stated at (`midRate`), when one was answered (M3).
    pub usd_krw: Option<String>,
    /// When that rate was received (wall ns).
    pub usd_krw_at_ns: Option<i64>,
    /// Why a cap cannot be stated (`LIVE_CAP_BASIS_*`); `None` when both are.
    pub refused_code: Option<&'static str>,
    /// What exactly.
    pub refused_detail: Option<String>,
}

impl LiveVenueStatus {
    /// The status of the declared live account `account_id` execd did not
    /// open: `DISABLED` for `code`, `detail` (path and key names at most,
    /// never a value) as its one reason. Its `approval` is `OFF` until
    /// [`LiveVenueStatus::with_approval`] states the ledger's read.
    pub fn disabled(account_id: &str, code: &'static str, detail: &str) -> LiveVenueStatus {
        LiveVenueStatus {
            account_id: account_id.to_string(),
            venue: BrokerVenue::Toss.code(),
            state: LIVE_VENUE_DISABLED,
            reason_code: Some(code),
            account_fingerprint: None,
            approval: "OFF",
            approval_code: None,
            approval_command_id: None,
            approval_since_ns: None,
            token_rejected_at_ns: None,
            account_answered_at_ns: None,
            orders_listed_at_ns: None,
            on_blockers: Vec::new(),
            order_capability: false,
            new_risk_ready: false,
            degraded: vec![format!("{code}: {detail}")],
            manual_intervention: Vec::new(),
            operator_notices: Vec::new(),
            working_buys: Vec::new(),
            working_touch_orders: Vec::new(),
            backup_restore_pending: Vec::new(),
            broker_cash: None,
            channel_connected: None,
            account_truth: None,
            backup_stops: Vec::new(),
            backup_outcomes: Vec::new(),
            caps: None,
        }
    }

    /// The same status with the account's ON as the ledger reads it now —
    /// a disabled venue's too (safety audit LOW (b)): the ledger may hold an
    /// ON this execd cannot act on, and the status says so instead of `OFF`.
    #[must_use]
    pub fn with_approval(mut self, read: &LiveApprovalRead) -> LiveVenueStatus {
        let (command_id, since) = match read {
            LiveApprovalRead::On {
                command_id,
                approved_at_ns,
                ..
            } => (Some(command_id.clone()), Some(*approved_at_ns)),
            LiveApprovalRead::Off {
                command_id,
                revoked_at_ns,
                ..
            } => (command_id.clone(), *revoked_at_ns),
            LiveApprovalRead::Unreadable { .. } => (None, None),
        };
        self.approval = read.code();
        self.approval_code = read.reason_code();
        self.approval_command_id = command_id;
        self.approval_since_ns = since;
        self
    }
}

/// Most backup outcomes a status keeps.
const MAX_BACKUP_OUTCOMES: usize = 32;
/// Most operator notices a status keeps.
const MAX_OPERATOR_NOTICES: usize = 32;

/// The Toss live venue (module doc).
pub struct TossLiveVenue {
    config: TossLiveVenueConfig,
    io: Box<dyn TossBrokerIo + Send>,
    approval: Arc<dyn LiveApprovalSource>,
    /// The account's kill switch as execd reads it (the driver's source,
    /// [`TossLiveVenue::set_kill_source`]; none until handed one): what the
    /// venue's kill sweep reads (safety audit 3 MED-3).
    kills: Arc<dyn KillSource>,
    symbols: BTreeMap<String, VenueSymbol>,
    /// Intent → what the venue knows of its order.
    orders: BTreeMap<String, LiveOrder>,
    /// Toss order id → intent (the original and every cancel's new id).
    by_order_id: BTreeMap<String, String>,
    /// The latest row of each Toss order id.
    rows: BTreeMap<String, TossOrderRow>,
    /// Rows of orders no intent names, newest last (matching evidence).
    evidence: Vec<TossOrderRow>,
    /// Cancels in flight, by intent.
    cancels: BTreeMap<String, CancelEpisode>,
    /// Orders execd held in `PENDING_CANCEL` when this venue was seated —
    /// whether their cancel left before the restart is not known (LOW (c)) —
    /// and when the original's row was asked for (`None` before).
    cancel_unproven: BTreeMap<String, Option<i64>>,
    /// BUYs this venue asked to cancel so a `SELL` on their symbol may go
    /// (CRIT-4), by the BUY's intent: the cancel's new order id, while Toss has
    /// not refused it.
    preempted: BTreeMap<String, String>,
    /// Each such BUY whose cancel of ours has not taken yet, by intent: tries
    /// that did not take in a row, when the next may go, and a refusal Toss
    /// marked final ([`BuyCancelRetry`], safety audit #7 follow-up 1).
    buy_cancel_retry: BTreeMap<String, BuyCancelRetry>,
    /// Intents whose last send this venue withdrew before it left, since when.
    unsent: BTreeMap<String, i64>,
    /// `SELL`s withheld behind the account's `BUY` cancels (CRIT-4), by
    /// intent (re-audit 6b, [`WithheldSell`]).
    sell_withheld: BTreeMap<String, WithheldSell>,
    /// Cancels that did not leave, by intent: how many in a row, and the
    /// earliest instant the next may be tried.
    cancel_unsent: BTreeMap<String, (u32, i64)>,
    /// Orders that need the broker's row of them, by intent.
    row_needs: BTreeMap<String, RowNeed>,
    /// When each order's detail was last asked for, by Toss order id.
    order_asked: BTreeMap<String, i64>,
    /// When the order lists were last asked for.
    lists_asked_ns: Option<i64>,
    /// When the periodic `OPEN` list was last asked for ([`OPEN_LIST_REFRESH_NS`]) —
    /// apart from `lists_asked_ns`, so the periodic read never stands in for
    /// the `OPEN` + `CLOSED` pair an UNKNOWN waits on.
    open_asked_ns: Option<i64>,
    /// The live execd drains: every working `BUY` is cancelled first
    /// (re-audit 4), whatever the account's ON.
    draining: bool,
    /// When each UNKNOWN create was last asked again under its key, by intent.
    resent: BTreeMap<String, i64>,
    /// How many times each UNKNOWN create was asked again, by intent (at
    /// most [`MAX_UNKNOWN_REASKS`]).
    reasks: BTreeMap<String, u32>,
    /// Each intent's plan origin ([`OrderOrigin`]) as the driver noted it
    /// before its drive, or as its booked plan states it: what its
    /// `confirmHighValueOrder` follows (finding 7).
    origins: BTreeMap<String, OrderOrigin>,
    /// Last instant an order of the instrument was sent or filled.
    activity: BTreeMap<String, i64>,
    /// Last instant a fill of the instrument was received (FIX-1025 A10): what a holdings
    /// answer older than it may not count ([`BrokerBalanceFacts::active_after`]) — a send alone
    /// moves no holding (lead 2026-10-25), as on the paper venue.
    fill_activity: BTreeMap<String, i64>,
    /// The order channel's continuity as last seen.
    continuity_seen: Option<Option<i64>>,
    /// Working orders a break in the channel may have hidden fills of.
    gap: BTreeSet<String>,
    /// Orders handed to an operator.
    manual: BTreeMap<String, String>,
    /// Operator lines that hold nothing ([`LiveVenueStatus::operator_notices`]),
    /// one per key ([`TossLiveVenue::notice`]), oldest first.
    notices: Vec<(String, String)>,
    /// Faults of the venue's own bookkeeping by kind.
    faults: BTreeMap<String, String>,
    /// The last cash observation the driver published.
    published: Option<BrokerCashObservation>,
    /// The new risk that left, by intent (each counted once): every `BUY`
    /// that may stand — accepted or UNKNOWN — at its send, and rebuilt from
    /// execd's book when a restarted venue seats (HIGH-3). A KST trade date's
    /// total is [`live_caps::day_new_risk`] over it, the planner's measure.
    new_risk_counted: BTreeMap<String, CountedNewRisk>,
    /// The daily tally every live account of this venue's Toss credential shares (M3): each
    /// `BUY` counted here is counted there too; a daily share is judged against it. This
    /// venue's own until `live_config::open_live_venues` hands it the credential's
    /// ([`TossLiveVenue::share_new_risk`]).
    new_risk_shared: live_caps::SharedNewRisk,
    /// The reservation price each `MARKET` new-risk intent was admitted at
    /// ([`BrokerAdapter::admit_planned`], `&self`), for the daily tally when
    /// it leaves (taken then).
    reserved_at: std::sync::Mutex<BTreeMap<String, Price>>,
    /// The plan purpose each `SELL` intent was admitted under
    /// ([`BrokerAdapter::admit_planned`], `&self`: the chain states it before
    /// every send, a resend included), taken at its send — what tells the
    /// system's protective exit from its discretionary `REDUCE` / `EXIT`
    /// ([`Seller`], safety audit #6 LOW-2).
    sell_purposes: std::sync::Mutex<BTreeMap<String, Purpose>>,
    /// The latest instant the venue was told of (poll, submit).
    clock_ns: i64,
    /// The live execd meets the credential-ownership contract
    /// (`safety::CredentialOwnership`), as the deployment measured it.
    ownership_ok: bool,
    /// The backup stops, by symbol, as the ledger holds them (`backup`).
    backups: BTreeMap<String, BackupStop>,
    /// The latest backup outcomes.
    backup_outcomes: Vec<BackupOutcome>,
    /// When a backup-stop write of each symbol was last tried and did not
    /// take (or a lost create was last asked again).
    backup_tried: BTreeMap<String, i64>,
    /// How many times each symbol's lost backup create was asked again (at
    /// most [`MAX_UNKNOWN_REASKS`]).
    backup_reasks: BTreeMap<String, u32>,
    /// When the ledger was seated; `None` before — no conditional write.
    backup_seated_ns: Option<i64>,
    /// The seated ledger was reconciled against Toss's list read after it.
    backup_reconciled: bool,
    /// The receive instant of the last `OPEN` conditional list every
    /// `WATCHING` row was judged against (re-audit 2).
    backup_list_judged_ns: Option<i64>,
    /// When the conditional list was last asked for.
    conditional_asked_ns: Option<i64>,
    /// Our own `SELL`s waiting for their symbol's conditional, by intent.
    sell_holds: BTreeMap<String, SellHold>,
    /// The lots last handed to [`TossLiveVenue::sync_backup_stops`].
    last_lots: Vec<LiveLotProtection>,
    /// Symbols whose lots the broker's holdings do not show while nothing of
    /// ours sells them, and since when (`backup::BACKUP_STOP_UNCOVERED`).
    backup_uncovered: BTreeMap<String, i64>,
    /// The conditionals whose own read the venue waits on (safety audit 3
    /// MED-2), by id: when first asked, and when last.
    backup_reads: BTreeMap<String, (i64, i64)>,
    /// Symbols whose `WATCHING` conditional a list no longer showed, while
    /// its own read decides (MED-2: told once it is confirmed gone).
    backup_vanished: BTreeSet<String>,
    /// Conditionals of ours this venue replaced or cancelled, by symbol,
    /// newest last (bounded, this process only — MED-2).
    backup_superseded: BTreeMap<String, Vec<Superseded>>,
    /// When a cancel of each duplicate of ours was last tried, by id.
    backup_duplicate_tried: BTreeMap<String, i64>,
    /// When the runtime last renewed the take-profit lease, as the driver last
    /// stated it ([`TossLiveVenue::note_runtime_renewal`]) — or, before any
    /// renewal, when the venue was first told; `None` before anything was
    /// stated — what a take-profit touch order's lease is judged on
    /// ([`TP_LEASE_NS`], safety audit #6 MED-2, #7 F3).
    lease_renewed_ns: Option<i64>,
    /// Take-profit touch orders this venue cancelled when their lease ran out,
    /// by intent: the cancel's new order id. Sent once each; Toss's row of the
    /// order then restates it in execd's book (`check_working`, a row that
    /// ended the order unasked).
    tp_leased: BTreeMap<String, String>,
    /// When a lease cancel of each was last tried and not accepted — tried
    /// again no sooner than [`RESEND_PACE_NS`].
    tp_lease_tried: BTreeMap<String, i64>,
    /// Symbols whose take-profit touch order a cancel of ours (its lease, or
    /// the drain) ended, and since when, until a sync finds the backup stop
    /// placed again at what the lots want
    /// ([`LiveVenueStatus::backup_restore_pending`]).
    tp_restore: BTreeMap<String, i64>,
    /// While draining: every take-profit touch order seen working, by intent,
    /// with its symbol — followed to its end whoever cancels it (execd's own
    /// cancel too), when its symbol joins `tp_restore`.
    drain_touch: BTreeMap<String, String>,
    /// The capital actions the lots of each symbol carried, with their price
    /// factors, when this process last wrote the symbol's backup stop — the
    /// basis its trigger is on (8th audit part B, `backup`). A row seated
    /// from the ledger is absent until a sync establishes it.
    backup_basis: BTreeMap<String, BTreeMap<String, stock_position::QtyFactor>>,
    /// The ledger's begun share actions of each instrument as the driver last
    /// stated them ([`TossLiveVenue::note_ledger_actions`]), or why they did
    /// not read.
    ledger_actions: BTreeMap<String, Result<Vec<LedgerAction>, String>>,
    /// When this process first saw each ledger action begun, by identity:
    /// what [`backup::REBASE_APPLY_GRACE_NS`] runs from.
    ledger_seen: BTreeMap<String, i64>,
    /// Symbols whose backup stop is held off because its trigger cannot be put
    /// on the lots' basis — cancelled, an operator told — with the ledger
    /// action that waits to reach the lots, when one does.
    rebase_blocked: BTreeMap<String, backup::RebaseBlock>,
    /// When this process first saw each lot open (its `lot_key`, handed in
    /// with shares): a lot seen before a ledger share action began existed
    /// then, so the runtime owes it the action (it re-bases a lot whose first
    /// fill precedes the boundary) — what a backup placed with no row standing
    /// is held against (T2.2 item 1, `backup::stale_lots`). Never pruned: a
    /// lot a read leaves out for a moment keeps its first sighting.
    lot_seen: BTreeMap<String, i64>,
}

impl std::fmt::Debug for TossLiveVenue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossLiveVenue")
            .field("account_id", &self.config.account_id)
            .field("orders", &self.orders.len())
            .finish_non_exhaustive()
    }
}

impl TossLiveVenue {
    /// A venue for `config.account_id` over `io`, its ON read from `approval`.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank account, a fee schedule of
    /// another market, a lot below one share, non-positive ages or caps, or a
    /// buffer of 100 % or more.
    pub fn new(
        config: TossLiveVenueConfig,
        io: Box<dyn TossBrokerIo + Send>,
        approval: Arc<dyn LiveApprovalSource>,
    ) -> Result<TossLiveVenue, DomainError> {
        let refuse = |reason: &str| DomainError::InvalidField {
            field: "toss_live_venue".to_string(),
            reason: reason.to_string(),
        };
        if config.account_id.trim().is_empty() {
            return Err(refuse("the account id must not be blank"));
        }
        if config.fees.market() != config.market {
            return Err(refuse("the fee schedule is another market's"));
        }
        if config.lot_size < 1
            || config.cash_max_age_ns <= 0
            || config.cash_validity_ns <= 0
            || config.unknown_escalate_after_ns <= 0
            || !config.order_notional_cap.valid()
            || !config.daily_new_risk_cap.valid()
            || config.backup_stop_buffer_bp == 0
            || config.backup_stop_buffer_bp >= 10_000
        {
            return Err(refuse(
                "lot size, every age and cap must be positive and the buffer below 100 %",
            ));
        }
        Ok(TossLiveVenue {
            config,
            io,
            approval,
            kills: Arc::new(NoKillSource),
            symbols: BTreeMap::new(),
            orders: BTreeMap::new(),
            by_order_id: BTreeMap::new(),
            rows: BTreeMap::new(),
            evidence: Vec::new(),
            cancels: BTreeMap::new(),
            cancel_unproven: BTreeMap::new(),
            preempted: BTreeMap::new(),
            buy_cancel_retry: BTreeMap::new(),
            unsent: BTreeMap::new(),
            sell_withheld: BTreeMap::new(),
            cancel_unsent: BTreeMap::new(),
            row_needs: BTreeMap::new(),
            order_asked: BTreeMap::new(),
            lists_asked_ns: None,
            open_asked_ns: None,
            draining: false,
            resent: BTreeMap::new(),
            reasks: BTreeMap::new(),
            origins: BTreeMap::new(),
            activity: BTreeMap::new(),
            fill_activity: BTreeMap::new(),
            continuity_seen: None,
            gap: BTreeSet::new(),
            manual: BTreeMap::new(),
            notices: Vec::new(),
            faults: BTreeMap::new(),
            published: None,
            new_risk_counted: BTreeMap::new(),
            new_risk_shared: live_caps::SharedNewRisk::default(),
            reserved_at: std::sync::Mutex::new(BTreeMap::new()),
            sell_purposes: std::sync::Mutex::new(BTreeMap::new()),
            clock_ns: 0,
            ownership_ok: false,
            backups: BTreeMap::new(),
            backup_outcomes: Vec::new(),
            backup_tried: BTreeMap::new(),
            backup_reasks: BTreeMap::new(),
            backup_seated_ns: None,
            backup_reconciled: false,
            backup_list_judged_ns: None,
            conditional_asked_ns: None,
            sell_holds: BTreeMap::new(),
            last_lots: Vec::new(),
            backup_uncovered: BTreeMap::new(),
            backup_reads: BTreeMap::new(),
            backup_vanished: BTreeSet::new(),
            backup_superseded: BTreeMap::new(),
            backup_duplicate_tried: BTreeMap::new(),
            lease_renewed_ns: None,
            tp_leased: BTreeMap::new(),
            tp_lease_tried: BTreeMap::new(),
            tp_restore: BTreeMap::new(),
            drain_touch: BTreeMap::new(),
            backup_basis: BTreeMap::new(),
            ledger_actions: BTreeMap::new(),
            ledger_seen: BTreeMap::new(),
            rebase_blocked: BTreeMap::new(),
            lot_seen: BTreeMap::new(),
        })
    }

    /// Hands the venue the source it reads the account's kill switch from —
    /// execd's (`ExecdDriver::set_kill_source`, `RuntimeKillReader` over the
    /// runtime's own rows): what its kill sweep reads (safety audit 3 MED-3).
    pub fn set_kill_source(&mut self, kills: Arc<dyn KillSource>) {
        self.kills = kills;
    }

    /// The venue with the deployment's measured credential-ownership verdict
    /// (`safety::CredentialOwnership::verify` of the live execd).
    #[must_use]
    pub fn with_ownership(mut self, ok: bool) -> TossLiveVenue {
        self.ownership_ok = ok;
        self
    }

    /// The account.
    pub fn account_id(&self) -> &str {
        &self.config.account_id
    }

    /// The account's market.
    pub const fn market(&self) -> MarketId {
        self.config.market
    }

    /// The broker's lot.
    pub const fn lot_size(&self) -> i64 {
        self.config.lot_size
    }

    /// Declares the symbol one instrument trades under. Never parsed out of
    /// the instrument id.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a symbol of another market.
    pub fn declare_symbol(
        &mut self,
        instrument: &InstrumentId,
        symbol: VenueSymbol,
    ) -> Result<(), DomainError> {
        if symbol.market() != self.config.market {
            return Err(DomainError::InvalidField {
                field: "toss_live_venue.symbol".to_string(),
                reason: format!(
                    "{} is not a {} symbol",
                    symbol.symbol(),
                    self.config.market.code()
                ),
            });
        }
        self.symbols.insert(instrument.as_str().to_string(), symbol);
        Ok(())
    }

    /// Whether a symbol is declared for `instrument`.
    pub fn symbol_declared(&self, instrument: &InstrumentId) -> bool {
        self.symbols.contains_key(instrument.as_str())
    }

    fn symbol(&self, instrument: &InstrumentId) -> Result<&str, String> {
        self.symbols
            .get(instrument.as_str())
            .map(VenueSymbol::symbol)
            .ok_or_else(|| format!("no symbol declared for {}", instrument.as_str()))
    }

    /// The account's check-5 evidence now (`live_approval`): its ON as read,
    /// over the venue's `declared` half — `[[live]]` declared and the order
    /// sender built. Execd's book adds `live_holding` (chain).
    pub fn approval_evidence(&self) -> (ApprovalEvidence, LiveApprovalRead) {
        let read = self
            .approval
            .approval(&self.config.account_id, BrokerVenue::Toss);
        let declared = self.config.declared && self.io.order_capable().is_ok();
        (read.evidence(&self.config.account_id, declared), read)
    }

    /// The Toss create of `order` (module doc): a function of the intent alone.
    ///
    /// # Errors
    ///
    /// An order this venue cannot express — no symbol, a TIF Toss has not, a
    /// fraction outside a US `MARKET` `SELL`, a price off the spec's grid.
    pub fn new_order(&self, order: &OrderIntent) -> Result<TossNewOrder, String> {
        let symbol = self.symbol(order.instrument_id())?.to_string();
        let order_type = match order.kind() {
            OrderKind::Limit => TossOrderType::Limit,
            OrderKind::Market => TossOrderType::Market,
        };
        let tif = toss_tif(order.tif())?;
        tif_rule(self.config.market, order_type, tif)?;
        let quantity = TossDec::of_fixed(order.qty());
        let fractional_allowed = self.config.market == MarketId::Us
            && order_type == TossOrderType::Market
            && order.side() == Side::Sell;
        if quantity.units <= 0 || quantity.scale > 6 || (quantity.scale > 0 && !fractional_allowed)
        {
            return Err(format!(
                "quantity {} is not one Toss takes (whole shares; a fraction of at most six \
                 places on a US MARKET SELL only)",
                quantity.to_text()
            ));
        }
        let price = match (order_type, order.limit_price()) {
            (TossOrderType::Limit, Some(price)) if price_expressible(self.config.market, price) => {
                Some(price)
            }
            (TossOrderType::Limit, Some(price)) => {
                return Err(format!(
                    "price {} is off Toss's {} price grid",
                    TossDec::of_fixed(price).to_text(),
                    self.config.market.code()
                ));
            }
            (TossOrderType::Limit, None) => return Err("a LIMIT without a price".to_string()),
            (TossOrderType::Market, None) => None,
            (TossOrderType::Market, Some(_)) => {
                return Err("a MARKET order carries no price".to_string());
            }
        };
        let origin = self
            .origins
            .get(order.intent_id())
            .copied()
            .unwrap_or(OrderOrigin::Unstated);
        Ok(TossNewOrder {
            client_order_id: client_order_id(order.idempotency_key().as_str()),
            market: self.config.market,
            symbol,
            side: order.side(),
            order_type,
            tif,
            quantity: order.qty(),
            price,
            confirm_high_value: confirm_high_value(order, origin),
        })
    }

    /// The whole Toss account's evaluation terms the I/O last read (M3), when every figure is
    /// in range.
    fn evaluation(&self) -> Option<live_caps::Evaluation> {
        self.io
            .account()
            .evaluation
            .and_then(|round| round.value.caps_terms(round.at_ns))
    }

    /// Toss's USD/KRW the I/O last read (M3), as `live_caps` takes it.
    fn usd_krw(&self) -> Option<live_caps::UsdKrw> {
        self.io.account().usd_krw.map(|rate| live_caps::UsdKrw {
            units: rate.value.units,
            scale: rate.value.scale,
            at_ns: rate.at_ns,
        })
    }

    /// Where a cap is judged at `now_ns`: the venue's instant, or the newest answer the I/O
    /// received after it — the newest there is, not one from the future.
    fn cap_at(&self, now_ns: i64) -> live_caps::CapAt {
        let newest = [
            self.evaluation().map(|evaluation| evaluation.as_of_ns),
            self.usd_krw().map(|rate| rate.at_ns),
        ]
        .into_iter()
        .flatten()
        .fold(now_ns, i64::max);
        live_caps::CapAt {
            money_scale: self.config.money_scale,
            now_ns: newest,
            max_age_ns: self.config.cash_max_age_ns,
            market: self.config.market,
        }
    }

    /// The broker evaluation a share cap is taken of (`live_caps::account_basis`, M3): the
    /// whole Toss account — KRW cash, USD cash at Toss's USD/KRW and every holding's value — in
    /// this account's currency at its money scale, as of the older of the round and the rate.
    /// Toss states no deposit (예수금) figure: the cash terms are the buying power.
    ///
    /// # Errors
    ///
    /// No fresh round, or a rate it needs missing or old (`LIVE_CAP_*`).
    pub fn cap_basis(&self, now_ns: i64) -> Result<live_caps::CapBasis, live_caps::CapRefused> {
        live_caps::account_basis(self.evaluation(), self.usd_krw(), self.cap_at(now_ns))
    }

    /// The caps now, raw at the money scale (`live_caps::cap_raw`, the planner's
    /// function): `(per order, per KST trade date)`. A share's basis is the whole
    /// Toss account's evaluation ([`Self::cap_basis`]), judged against
    /// `cash_max_age_ns` at the venue's latest instant — an answer the I/O
    /// received after that instant is the newest there is, not one from the
    /// future. A daily share is judged against the credential's shared tally
    /// at admit ([`live_caps::daily_room_krw`]); this states its cap in the
    /// account's currency.
    ///
    /// # Errors
    ///
    /// The refusal of the first cap that cannot be stated.
    pub fn caps_now(&self) -> Result<(i128, i128), live_caps::CapRefused> {
        self.caps_at(self.clock_ns)
    }

    /// [`Self::caps_now`] at `now_ns`.
    fn caps_at(&self, now_ns: i64) -> Result<(i128, i128), live_caps::CapRefused> {
        let at = self.cap_at(now_ns);
        let cap = |rule: live_caps::CapRule, per_order: bool| match rule {
            live_caps::CapRule::Fixed(_) => live_caps::cap_raw(rule, None, at, per_order),
            live_caps::CapRule::Ratio(_) => {
                let basis = self.cap_basis(now_ns)?;
                live_caps::cap_raw(rule, Some(basis), at, per_order)
            }
        };
        let per_order = cap(self.config.order_notional_cap, true)?;
        let daily = cap(self.config.daily_new_risk_cap, false)?;
        Ok((per_order, daily))
    }

    /// What today's new risk already takes of the daily cap, in the account's currency at its
    /// money scale: a declared amount counts this account's `BUY`s; a share counts the shared
    /// tally of every live account of the credential (M3), in won, restated in this account's
    /// currency (a US account's at Toss's USD/KRW, floored).
    ///
    /// # Errors
    ///
    /// A rate the shared tally or the restatement needs, missing or old.
    fn daily_sent(&self, now_ns: i64) -> Result<i128, live_caps::CapRefused> {
        let day = live_caps::trade_date(now_ns);
        if let live_caps::CapRule::Fixed(_) = self.config.daily_new_risk_cap {
            return Ok(self.day_new_risk(&day));
        }
        let at = self.cap_at(now_ns);
        let won = self.new_risk_shared.day_krw(&day, self.usd_krw(), at)?;
        if won == i128::MAX {
            return Ok(i128::MAX);
        }
        match self.config.market {
            MarketId::Kr => Ok(won
                .checked_mul(10_i128.pow(u32::from(self.config.money_scale)))
                .unwrap_or(i128::MAX)),
            MarketId::Us => {
                let fx = live_caps::usable_fx(self.usd_krw(), at, "the day is stated in dollars")?;
                Ok(fx.to_usd(won, self.config.money_scale).unwrap_or(i128::MAX))
            }
        }
    }

    /// Gives this venue the daily tally the live accounts of its credential share (M3,
    /// `live_config::open_live_venues`): what it counted alone goes into it, and every `BUY`
    /// it counts from now on (a seat's included) is counted there.
    pub fn share_new_risk(&mut self, shared: live_caps::SharedNewRisk) {
        self.new_risk_shared.merge_into(&shared);
        self.new_risk_shared = shared;
    }

    /// The accounts whose sends this venue's shared daily tally holds, besides its own.
    fn shares_daily_with(&self) -> Vec<String> {
        self.new_risk_shared
            .accounts()
            .into_iter()
            .filter(|account| *account != self.config.account_id)
            .collect()
    }

    /// The caps as the ON panel shows them ([`LiveCapsStatus`]) at `now_ns`.
    fn caps_status(&self, now_ns: i64) -> LiveCapsStatus {
        let basis = self.cap_basis(now_ns).ok();
        let ppm = |rule: live_caps::CapRule| match rule {
            live_caps::CapRule::Ratio(ppm) => Some(ppm),
            live_caps::CapRule::Fixed(_) => None,
        };
        let raw = |value: i128| i64::try_from(value).ok();
        let caps = self.caps_at(now_ns);
        let sent = self.daily_sent(now_ns);
        let fx = self.usd_krw();
        let refused = caps.as_ref().err().or(sent.as_ref().err());
        LiveCapsStatus {
            money_scale: self.config.money_scale,
            per_order_ppm: ppm(self.config.order_notional_cap),
            daily_ppm: ppm(self.config.daily_new_risk_cap),
            basis_raw: basis.and_then(|basis| raw(basis.total_raw)),
            basis_as_of_ns: basis.map(|basis| basis.as_of_ns),
            per_order_raw: caps.as_ref().ok().and_then(|caps| raw(caps.0)),
            daily_raw: caps.as_ref().ok().and_then(|caps| raw(caps.1)),
            daily_sent_raw: sent.as_ref().ok().and_then(|sent| raw(*sent)),
            daily_shared_with: self.shares_daily_with(),
            usd_krw: fx.map(live_caps::UsdKrw::text),
            usd_krw_at_ns: fx.map(|rate| rate.at_ns),
            refused_code: refused.map(|why| why.code),
            refused_detail: refused.map(|why| why.detail.clone()),
        }
    }

    /// Counts `order` in the new risk of the KST trade date of `at_ns`, once
    /// per intent (HIGH-3); the day's total is [`live_caps::day_new_risk`]
    /// over what was counted ([`Self::day_new_risk`]). A `BUY` whose notional
    /// cannot be stated ([`live_caps::new_risk_notional`]) closes the day's
    /// new risk and is said as a fault (fail-closed for new entries only — the
    /// cap never holds a protective exit).
    fn count_new_risk(&mut self, order: &OrderIntent, reservation: Option<Price>, at_ns: i64) {
        if order.side() != Side::Buy || self.new_risk_counted.contains_key(order.intent_id()) {
            return;
        }
        if let Err(reason) =
            live_caps::new_risk_notional(order, reservation, self.config.money_scale)
        {
            self.note_fault(
                FAULT_NEW_RISK_TALLY,
                &format!(
                    "{}: {reason} - the day's new risk is closed",
                    order.intent_id()
                ),
            );
        }
        self.new_risk_counted.insert(
            order.intent_id().to_string(),
            CountedNewRisk {
                order: order.clone(),
                reservation,
                at_ns,
            },
        );
        // M3: and in the tally the credential's live accounts share.
        self.new_risk_shared.count(
            &self.config.account_id,
            order.intent_id(),
            live_caps::SharedSend {
                market: self.config.market,
                money_scale: self.config.money_scale,
                notional_raw: live_caps::new_risk_notional(
                    order,
                    reservation,
                    self.config.money_scale,
                )
                .ok(),
                at_ns,
            },
        );
    }

    /// The new risk that left on KST trade date `day` (raw, money scale):
    /// [`live_caps::day_new_risk`] over every counted `BUY`, the measure the
    /// planner clips to.
    fn day_new_risk(&self, day: &str) -> i128 {
        live_caps::day_new_risk(
            self.new_risk_counted
                .values()
                .map(|counted| (&counted.order, counted.reservation, counted.at_ns)),
            day,
            self.config.money_scale,
        )
    }

    /// Binds `intent` to Toss's `order_id`.
    fn bind(&mut self, intent: &str, instrument: &InstrumentId, order_id: &str) {
        self.by_order_id
            .insert(order_id.to_string(), intent.to_string());
        self.orders
            .entry(intent.to_string())
            .or_insert_with(|| LiveOrder {
                instrument: instrument.clone(),
                order_id: None,
                side: None,
                qty: None,
            })
            .order_id = Some(order_id.to_string());
    }

    /// Seats execd's orders of this account (a restarted venue): every order
    /// with a broker id this venue named is bound again, and every `BUY` that
    /// left counts again against its day's new risk (HIGH-3) — the daily cap
    /// is execd's book's, not this process's memory. `sent_at` is execd's
    /// execution journal's send instant of the book's orders
    /// (`HostService::sent_at`: the first `Submitted` / `Unknown` event) — the
    /// date the runtime's `live_new_risk_today` counts the same send on (G3 8th
    /// A-2, carry-over 4), and the instant this venue counted it at when it
    /// sent it (that event is stamped at the send's `now`). `attempts` are
    /// execd's send attempts: one not `REJECTED` (`PENDING`, `ACCEPTED`,
    /// `UNKNOWN`) left; an order whose record says it left counts too. With no
    /// journal instant — an attempt `PENDING` whose answer was never recorded,
    /// its `Unknown` event still to come at a later drive — it is dated by the
    /// attempt (never after the runtime's date for it), else its submission,
    /// else `now_ns`.
    pub fn seat(
        &mut self,
        book: &[BookedOrder],
        attempts: &[BrokerAttempt],
        sent_at: &BTreeMap<String, i64>,
        now_ns: i64,
    ) {
        self.clock_ns = self.clock_ns.max(now_ns);
        let sent: BTreeMap<&str, &BrokerAttempt> = attempts
            .iter()
            .filter(|attempt| attempt.account_id == self.config.account_id)
            .map(|attempt| (attempt.intent_id.as_str(), attempt))
            .collect();
        for booked in book {
            let order = &booked.handoff.order;
            if order.account_id() != self.config.account_id {
                continue;
            }
            let attempt = sent.get(order.intent_id());
            let journal = sent_at.get(order.intent_id()).copied();
            let left = journal.is_some()
                || attempt.is_some_and(|attempt| attempt.outcome != "REJECTED")
                || left_the_venue(&booked.record);
            if left {
                let at_ns = journal
                    .or_else(|| attempt.map(|attempt| attempt.attempt_at_ns))
                    .or(booked.submitted_at_ns)
                    .unwrap_or(now_ns);
                self.count_new_risk(order, Some(booked.handoff.plan.reservation_price), at_ns);
            }
            // A cancel that may have left before the restart is never sent
            // again on a guess (LOW (c)): its original's row decides first.
            if booked.record.state() == OrderState::PendingCancel {
                self.cancel_unproven
                    .entry(order.intent_id().to_string())
                    .or_insert(None);
            }
            if let Some(id) = booked
                .record
                .order_id()
                .and_then(|id| toss_order_id(id.as_str()))
                .map(str::to_string)
            {
                self.bind(order.intent_id(), order.instrument_id(), &id);
            } else {
                self.orders
                    .entry(order.intent_id().to_string())
                    .or_insert_with(|| LiveOrder {
                        instrument: order.instrument_id().clone(),
                        order_id: None,
                        side: None,
                        qty: None,
                    });
            }
            if let Some(live) = self.orders.get_mut(order.intent_id()) {
                live.side = Some(order.side());
                live.qty = Some(order.qty());
            }
            self.origins
                .entry(order.intent_id().to_string())
                .or_insert_with(|| order_origin(booked));
            // Re-audit 4: an order that worked while this venue was down — a
            // stop that ended the live execd's task, a crash — may have filled
            // unseen (a filled order is on no OPEN list, and the channel
            // replays nothing): its own GET row restates it before a step is
            // taken from a row (`check_working`).
            if working_at_broker(booked.record.state()) {
                self.gap.insert(order.intent_id().to_string());
            }
        }
    }

    /// Escalates `intent` to an operator with `reason` (the first reason kept).
    pub fn escalate(&mut self, intent: &str, reason: &str) {
        self.manual
            .entry(intent.to_string())
            .or_insert_with(|| reason.to_string());
    }

    /// Withdraws the escalation `intent` once what raised it is observed
    /// resolved (T2.2 item 3) — only while the reason it keeps is of `code`
    /// (`<code>: …`): a key several conditions share keeps another's reason,
    /// and an event an operator must see (`BACKUP_STOP_VANISHED`, an order's
    /// own escalation) is never withdrawn here. An escalation left standing
    /// holds `LIVE_ENABLE` back ([`LiveOnBlocker::ReconcileOpen`]) until a
    /// restart.
    /// [`Self::resolve`] for the driver (O-30 safety audit 5): an escalation of `code` whose
    /// condition is over is withdrawn, so it holds `LIVE_ENABLE` back no longer.
    pub fn withdraw_escalation(&mut self, intent: &str, code: &str) {
        self.resolve(intent, code);
    }

    fn resolve(&mut self, intent: &str, code: &str) {
        let kept = self.manual.get(intent).is_some_and(|reason| {
            reason
                .strip_prefix(code)
                .is_some_and(|rest| rest.starts_with(':'))
        });
        if kept {
            self.manual.remove(intent);
        }
    }

    /// Notes `intent_id`'s plan origin before it is driven (finding 7): its
    /// `confirmHighValueOrder` follows it ([`confirm_high_value`]). The driver
    /// notes it from the booked plan ([`order_origin`]).
    pub fn note_origin(&mut self, intent_id: &str, origin: OrderOrigin) {
        self.origins.insert(intent_id.to_string(), origin);
    }

    /// Notes a fault of `kind`.
    pub fn note_fault(&mut self, kind: &str, reason: &str) {
        self.faults.insert(kind.to_string(), reason.to_string());
    }

    /// Clears the fault of `kind`.
    pub fn clear_fault(&mut self, kind: &str) {
        self.faults.remove(kind);
    }

    /// States `line` for an operator ([`LiveVenueStatus::operator_notices`]):
    /// it holds nothing, unlike [`TossLiveVenue::escalate`]. One line per
    /// `key` — the notice's code and what it is of (`<code>:<symbol>`, …),
    /// never its free text (T2.2 item 4): a line stated again under a known
    /// key takes the old one's place, so a reason whose detail changes from
    /// one sync to the next (an error's text) never pushes the other notices
    /// out of the `MAX_OPERATOR_NOTICES` kept. Returns whether `key` is new
    /// (a key pushed out with its line is new again).
    pub fn notice(&mut self, key: &str, line: String) -> bool {
        if let Some(held) = self.notices.iter_mut().find(|held| held.0 == key) {
            held.1 = line;
            return false;
        }
        self.notices.push((key.to_string(), line));
        if self.notices.len() > MAX_OPERATOR_NOTICES {
            self.notices.remove(0);
        }
        true
    }

    /// States when the runtime last renewed the take-profit lease, as execd
    /// holds it at `now_ns` (safety audit #6 MED-2, #7 F3):
    /// `HostService::runtime_steered_at` — the instant a ping arrived carrying
    /// a newly steered tick of management's (`Wire::Ping`'s `steered`), `None`
    /// before one did. The driver states it before every
    /// [`TossLiveVenue::poll`], which cancels a take-profit touch order once no
    /// renewal came for longer than [`TP_LEASE_NS`]; the venue's first word
    /// starts the lease when no renewal is known yet (a restarted execd that
    /// finds no runtime). A renewal inside the lease ends the episode: what was
    /// not yet cancelled is not cancelled for it.
    pub fn note_runtime_renewal(&mut self, renewed_at_ns: Option<i64>, now_ns: i64) {
        let held = self.lease_renewed_ns.get_or_insert(now_ns);
        if let Some(at) = renewed_at_ns {
            *held = (*held).max(at);
        }
    }

    /// Marks `intent` as needing its broker row (execd refused a restatement).
    pub fn require_row(&mut self, intent: &str) {
        self.row_needs.remove(intent);
        self.gap.insert(intent.to_string());
    }

    /// The pairs this venue's orders trade, as `(account, instrument)`.
    pub fn booked_pairs(&self) -> BTreeSet<(String, String)> {
        self.orders
            .values()
            .map(|order| {
                (
                    self.config.account_id.clone(),
                    order.instrument.as_str().to_string(),
                )
            })
            .collect()
    }

    /// Whether the broker takes orders from this venue now.
    ///
    /// # Errors
    ///
    /// Why not.
    pub fn order_capability(&self) -> Result<(), String> {
        self.io.order_capable()?;
        let cache = self.io.account();
        if let Some(failed) = cache.auth_failed_at_ns {
            let recovered = cache
                .buying_power
                .as_ref()
                .is_some_and(|power| power.at_ns > failed);
            if !recovered {
                return Err("the broker refused the access token".to_string());
            }
        }
        Ok(())
    }

    /// Takes the broker's rows: each is kept as the latest of its order (the
    /// larger cumulative wins; at equal cumulative, the later received), rows
    /// of no known order as matching evidence.
    fn absorb(&mut self, row: TossOrderRow, poll: &mut LivePoll) {
        let newer = match self.rows.get(&row.order_id) {
            None => true,
            Some(held) => {
                match row
                    .filled_quantity
                    .units_at(6)
                    .zip(held.filled_quantity.units_at(6))
                {
                    Some((new, old)) if new != old => new > old,
                    _ => row.received_at_ns >= held.received_at_ns,
                }
            }
        };
        if !self.by_order_id.contains_key(&row.order_id) {
            poll.orphans += 1;
            self.backup_evidence(&row);
            self.evidence.push(row.clone());
            if self.evidence.len() > MAX_EVIDENCE {
                self.evidence.remove(0);
            }
        }
        if newer {
            self.rows.insert(row.order_id.clone(), row);
        }
    }

    /// Drains the broker's news against execd's book of this account (module
    /// doc, "Fill identity"): each exact cumulative step of a bound order is a
    /// fill; a refusal of an order nothing of which filled is its `Rejected`;
    /// anything else a row must restate is marked for
    /// [`TossLiveVenue::check_working`]. Asks for the `OPEN` list every
    /// [`OPEN_LIST_REFRESH_NS`], an order working or not. Nothing here writes; the
    /// driver applies what it returns.
    pub fn poll(&mut self, book: &[BookedOrder], now_ns: i64) -> LivePoll {
        self.clock_ns = self.clock_ns.max(now_ns);
        let mut poll = LivePoll::default();
        for row in self.io.drain_rows() {
            self.absorb(row, &mut poll);
        }
        self.track_continuity(book);
        // M2: an order no longer working at the broker awaits no row — its gap entry would
        // hold the account's new risk for nothing.
        self.gap.retain(|intent| {
            book.iter().any(|booked| {
                booked.handoff.order.intent_id() == intent
                    && booked.handoff.order.account_id() == self.config.account_id
                    && working_at_broker(booked.record.state())
            })
        });
        for booked in book {
            let order = &booked.handoff.order;
            let record = &booked.record;
            if order.account_id() != self.config.account_id || !working_at_broker(record.state()) {
                continue;
            }
            let intent = order.intent_id().to_string();
            let Some(id) = record
                .order_id()
                .and_then(|id| toss_order_id(id.as_str()))
                .map(str::to_string)
            else {
                continue;
            };
            let Some(row) = self.rows.get(&id).cloned() else {
                continue;
            };
            if self.gap.contains(&intent)
                || record.unattributed_filled().raw() > 0
                || !record.pending_attribution().is_empty()
            {
                continue;
            }
            match fill_step(record, &row, price_scale_of(booked)) {
                FillStep::Nothing => {}
                FillStep::Inexact(why) => {
                    poll.anomalies.push(format!("{intent}: {why}"));
                    self.gap.insert(intent.clone());
                    continue;
                }
                FillStep::Fill {
                    fill_id,
                    qty,
                    price,
                } => match self.fill_fee(order.side(), price, qty) {
                    Ok(fee) => {
                        let Ok(id) = FillId::new(fill_id.clone()) else {
                            continue;
                        };
                        self.activity.insert(
                            order.instrument_id().as_str().to_string(),
                            row.received_at_ns,
                        );
                        self.fill_activity.insert(
                            order.instrument_id().as_str().to_string(),
                            row.received_at_ns,
                        );
                        poll.fills.push(LiveFill {
                            intent_id: intent.clone(),
                            event_id: format!("toss-fill:{fill_id}"),
                            event: OrderEvent::Fill {
                                fill_id: id,
                                qty,
                                price,
                                fee,
                            },
                            received_at_ns: row.received_at_ns,
                        });
                    }
                    Err(error) => poll.anomalies.push(format!("{intent}: {error}")),
                },
            }
            // A refusal of the order the broker had accepted, nothing filled:
            // the order is dead at the broker.
            if row.status == TossOrderStatus::Rejected
                && row.filled_quantity.units == 0
                && record.cumulative_filled().raw() == 0
                && record.state() != OrderState::PendingCancel
            {
                poll.refusals.push((
                    intent.clone(),
                    OrderEvent::Rejected {
                        reason: format!(
                            "{{\"venue\":\"TOSS\",\"class\":\"PERMANENT_REJECT\",\
                             \"refusal\":\"ROW_REJECTED\",\"code\":{:?}}}",
                            row.order_id
                        ),
                    },
                ));
            }
        }
        self.escalate_blocked_protective_sells(now_ns);
        self.note_withheld_sells(now_ns);
        self.prune_sell_holds(book, now_ns);
        self.settle_own_cancels(book);
        self.expire_tp_leases(book, now_ns);
        if self.draining {
            let withdrawn = self.withdraw_new_risk(now_ns);
            if withdrawn > 0 {
                poll.anomalies.push(format!(
                    "the live execd drains: {withdrawn} working BUY order(s) are being cancelled"
                ));
            }
            // Its take-profit touch orders went in `expire_tp_leases` above;
            // execd's drain holds on each until it has ended (at most its
            // cancel window), and then on its symbol's backup stop until it
            // stands again (`tp_restore`, at most `LIVE_BUY_CANCEL_GRACE`):
            // `HostService::note_backup_restore_pending` (safety audit #7 F1).
            if !self.tp_leased.is_empty() {
                poll.anomalies.push(format!(
                    "{DRAIN_TOUCH_ORDER_PENDING}: the live execd drains: {} take-profit touch \
                     order(s) are being cancelled - its drain holds until each has ended, at \
                     most its cancel window",
                    self.tp_leased.len()
                ));
            }
            if !self.tp_restore.is_empty() {
                poll.anomalies.push(format!(
                    "{DRAIN_BACKUP_RESTORE_PENDING}: the live execd drains: the backup stop of {} \
                     is not yet placed again after its take-profit touch order ended - its drain \
                     holds until it stands, at most {} s",
                    self.tp_restore
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    crate::live_config::LIVE_BUY_CANCEL_GRACE.as_secs()
                ));
            }
        } else {
            let withdrawn = self.withdraw_new_risk_when_off(now_ns);
            if withdrawn > 0 {
                poll.anomalies.push(format!(
                    "the account reads OFF: {withdrawn} working BUY order(s) are being cancelled"
                ));
            } else {
                let killed = self.withdraw_new_risk_when_killed(book, now_ns);
                if killed > 0 {
                    poll.anomalies.push(format!(
                        "a kill covers the account: {killed} working BUY order(s) are being \
                         cancelled"
                    ));
                }
            }
        }
        // C1: the `OPEN` list on a fixed period, an order of ours working or not — the
        // account's open-orders read (`read_status`) and the duplicate check
        // (`working_unheld`) stand on it; an order placed in the Toss app or one execd's
        // reset state forgot is on it.
        if self
            .open_asked_ns
            .is_none_or(|at| now_ns.saturating_sub(at) >= OPEN_LIST_REFRESH_NS)
        {
            self.io.request_orders(TossListStatus::Open);
            self.open_asked_ns = Some(now_ns);
        }
        poll
    }

    /// Follows the order channel's continuity: a break while orders worked
    /// puts each of them in the gap — its fills there are restated from its
    /// row, never stepped from a row that may have skipped executions.
    fn track_continuity(&mut self, book: &[BookedOrder]) {
        let channel = self.io.channel();
        let now = channel.continuous_since_ns.filter(|_| channel.connected);
        let broke = match self.continuity_seen {
            None => false,
            Some(seen) => seen != now,
        };
        if broke {
            for booked in book {
                if booked.handoff.order.account_id() == self.config.account_id
                    && working_at_broker(booked.record.state())
                {
                    self.gap
                        .insert(booked.handoff.order.intent_id().to_string());
                }
            }
        }
        self.continuity_seen = Some(now);
    }

    /// The fee of one fill at the account's money scale, from the declared
    /// schedule, rounded up to the minor unit.
    fn fill_fee(&self, side: Side, price: Price, qty: Qty) -> Result<Money, DomainError> {
        let exact = self
            .config
            .fees
            .fill_fee(side, price, qty)
            .map_err(|error| DomainError::InvalidField {
                field: "toss_fill.fee".to_string(),
                reason: error.to_string(),
            })?;
        fee_at_scale(exact, self.config.money_scale)
    }

    fn need(&mut self, intent: &str, revision: u64, now_ns: i64) -> RowNeed {
        let need = self.row_needs.entry(intent.to_string()).or_insert(RowNeed {
            revision,
            since_ns: now_ns,
            first_ns: now_ns,
        });
        if need.revision != revision {
            need.revision = revision;
            need.since_ns = now_ns;
        }
        *need
    }

    /// Asks for `order_id`'s detail, at most every [`ROW_REFRESH_NS`].
    fn ask_order(&mut self, order_id: &str, now_ns: i64) {
        let due = self
            .order_asked
            .get(order_id)
            .is_none_or(|at| now_ns.saturating_sub(*at) >= ROW_REFRESH_NS);
        if due {
            self.io.request_order(order_id);
            self.order_asked.insert(order_id.to_string(), now_ns);
        }
    }

    /// What execd should do about a **working** live order of this account,
    /// from its broker row, when the steps cannot say (module doc): a channel
    /// gap, an inexact step, unattributed or held shares, or a row that seals
    /// the order with no cancel of execd's in flight (a `DAY` order's end, a
    /// cancel made in the app, one this venue sent of its own). A terminal row
    /// is always restated as what it is — nothing here withholds an order's
    /// end (safety audit #7 F1). A row must postdate the question; past
    /// [`TossLiveVenueConfig::unknown_escalate_after_ns`] without one the
    /// order is an operator's.
    pub fn check_working(&mut self, order: &BookedOrder, now_ns: i64) -> WorkingVerdict {
        let intent = order.handoff.order.intent_id().to_string();
        let record = &order.record;
        let Some(id) = record
            .order_id()
            .and_then(|id| toss_order_id(id.as_str()))
            .map(str::to_string)
        else {
            return WorkingVerdict::Fine;
        };
        if order.handoff.order.account_id() != self.config.account_id
            || !working_at_broker(record.state())
        {
            return WorkingVerdict::Fine;
        }
        let row = self.rows.get(&id).cloned();
        let gap = self.gap.contains(&intent);
        let held =
            record.unattributed_filled().raw() > 0 || !record.pending_attribution().is_empty();
        // A row that ends the order while no cancel of execd's is in flight —
        // one this venue sent of its own (a lease, the drain, a `BUY`
        // withdrawn) included: execd learns that end here, as it is (safety
        // audit #7 F1).
        let sealed_unasked = row.as_ref().is_some_and(|row| {
            row.status.is_working() == Some(false)
                && !self
                    .cancels
                    .get(&intent)
                    .is_some_and(|episode| episode.execd_asked)
                && !(row.status == TossOrderStatus::Rejected && row.filled_quantity.units == 0)
                && row.status != TossOrderStatus::Filled
        });
        if !gap && !held && !sealed_unasked {
            self.row_needs.remove(&intent);
            return WorkingVerdict::Fine;
        }
        let need = self.need(&intent, record.revision(), now_ns);
        self.ask_order(&id, now_ns);
        let overdue = now_ns.saturating_sub(need.first_ns) > self.config.unknown_escalate_after_ns;
        let fresh = row.filter(|row| row.received_at_ns >= need.since_ns && !row.realtime);
        match fresh {
            Some(row) => match row_resolution(record, &row, price_scale_of(order)) {
                Ok(resolution) => {
                    self.gap.remove(&intent);
                    let agrees = record.state() != OrderState::UnknownRecovery
                        && !resolution.observed.is_terminal()
                        && resolution.cumulative_filled == record.cumulative_filled();
                    if agrees {
                        self.row_needs.remove(&intent);
                        WorkingVerdict::Fine
                    } else {
                        WorkingVerdict::Resolve(resolution)
                    }
                }
                Err(reason) => {
                    self.escalate(&intent, &reason);
                    WorkingVerdict::Waiting(reason)
                }
            },
            None if !overdue => WorkingVerdict::Waiting(
                "the order's GET row since the question has not come".to_string(),
            ),
            None => {
                let reason = "the order's broker row never came: an operator decides";
                self.escalate(&intent, reason);
                WorkingVerdict::Waiting(reason.to_string())
            }
        }
    }

    /// What the broker says about one create whose fate execd does not know
    /// (module doc, "UNKNOWN"), for `order` as execd holds it:
    ///
    /// * a known order id (an accepted create a restart left unknown, or one a
    ///   re-request named): its own `GET` row, received after the question;
    /// * inside the window: the same request under the same key, at most every
    ///   [`RESEND_PACE_NS`] — accepted names the order; a refusal is the first
    ///   request's refusal (`REJECTED`); `409`, a lost answer or a rate limit
    ///   wait;
    /// * past it: the `OPEN` and `CLOSED` lists received after the question,
    ///   rows already another intent's removed — a unique match resolves, none
    ///   waits (then an operator's), several are an operator's at once.
    ///
    /// Never grounds to send a new order. A re-ask the `reask` gate blocks
    /// (CRIT-3: new risk under a kill or without ON) is not made: the order
    /// lists decide, in the window as past it.
    pub fn match_unknown(
        &mut self,
        attempt: &BrokerAttempt,
        order: &BookedOrder,
        reask: ReaskGate,
        now_ns: i64,
    ) -> UnknownVerdict {
        self.clock_ns = self.clock_ns.max(now_ns);
        let intent = order.handoff.order.intent_id().to_string();
        // An in-window re-ask is the same body: the origin noted for the first
        // send in this process, else (a restart) the booked plan's — the one the
        // driver noted it from (finding 7).
        self.origins
            .entry(intent.clone())
            .or_insert_with(|| order_origin(order));
        let need = self.need(&intent, order.record.revision(), now_ns);
        let overdue = now_ns.saturating_sub(need.first_ns.max(attempt.attempt_at_ns))
            > self.config.unknown_escalate_after_ns;
        let known = attempt
            .broker_order_id
            .as_deref()
            .and_then(toss_order_id)
            .map(str::to_string)
            .or_else(|| self.orders.get(&intent).and_then(|o| o.order_id.clone()))
            .or_else(|| {
                order
                    .record
                    .order_id()
                    .and_then(|id| toss_order_id(id.as_str()))
                    .map(str::to_string)
            });
        if let Some(id) = known {
            self.bind(&intent, order.handoff.order.instrument_id(), &id);
            self.ask_order(&id, now_ns);
            let fresh = self
                .rows
                .get(&id)
                .filter(|row| row.received_at_ns >= need.since_ns && !row.realtime)
                .cloned();
            return match fresh {
                Some(row) => match row_resolution(&order.record, &row, price_scale_of(order)) {
                    Ok(resolution) => {
                        self.row_needs.remove(&intent);
                        UnknownVerdict::Resolved(resolution)
                    }
                    Err(reason) => {
                        self.escalate(&intent, &reason);
                        UnknownVerdict::ManualIntervention(reason)
                    }
                },
                None if overdue => {
                    let reason = "the named order's row never came: an operator decides";
                    self.escalate(&intent, reason);
                    UnknownVerdict::ManualIntervention(reason.to_string())
                }
                None => UnknownVerdict::Pending("the named order's row is awaited".to_string()),
            };
        }
        let request = match self.new_order(&order.handoff.order) {
            Ok(request) => request,
            Err(reason) => {
                let reason = format!("the attempt cannot be restated: {reason}");
                self.escalate(&intent, &reason);
                return UnknownVerdict::ManualIntervention(reason);
            }
        };
        if self.io.resend_is_idempotent(attempt.attempt_at_ns, now_ns)
            && self.io.order_capable().is_ok()
            && reask == ReaskGate::Open
            && self.reasks.get(&intent).copied().unwrap_or(0) < MAX_UNKNOWN_REASKS
        {
            let due = self
                .resent
                .get(&intent)
                .is_none_or(|at| now_ns.saturating_sub(*at) >= RESEND_PACE_NS);
            if !due {
                return UnknownVerdict::Pending(
                    "asked again under its key; the answer is awaited".to_string(),
                );
            }
            self.resent.insert(intent.clone(), now_ns);
            *self.reasks.entry(intent.clone()).or_insert(0) += 1;
            // The window judged when the re-ask leaves, not here (HIGH-2).
            let key_window = self.io.resend_remaining(attempt.attempt_at_ns, now_ns);
            return match self
                .io
                .create(&request, self.config.submit_wait, key_window)
            {
                TossSend::Accepted(order_id) => {
                    // The key's first result: the order. Its row says what it
                    // became.
                    self.bind(&intent, order.handoff.order.instrument_id(), &order_id);
                    self.ask_order(&order_id, now_ns);
                    UnknownVerdict::Pending(format!(
                        "the key names order {order_id}; its row is awaited"
                    ))
                }
                // The key's first result was a business refusal: nothing was
                // placed. (A `409 request-in-progress`, a `422
                // idempotency-key-conflict` and a 5xx are the client's UNKNOWN
                // fate, never a refusal: they arrive below as `Unknown` and are
                // asked again — past the window the order lists decide.)
                TossSend::Refused {
                    status,
                    code,
                    message,
                } if first_result_refusal(status) => UnknownVerdict::Resolved(BrokerResolution {
                    broker_order_id: None,
                    observed: OrderState::Rejected,
                    cumulative_filled: Qty::new(0, 0).unwrap_or(order.record.cumulative_filled()),
                    avg_fill_price: None,
                    cancelled: None,
                    broker_org_no: None,
                    evidence: format!(
                        "the key's first result, asked again in the window: HTTP {status} {code} {}",
                        super::storage::mask_digit_runs(&message)
                    ),
                }),
                // A refusal of the re-ask itself (its own token refused, a
                // permission, a missing path): not the first request's result,
                // which may stand — still UNKNOWN, asked again (CRIT-2).
                TossSend::Refused { status, code, .. } => UnknownVerdict::Pending(format!(
                    "the re-ask was refused for itself (HTTP {status} {code}), not with the key's \
                     first result: still UNKNOWN, asked again"
                )),
                TossSend::RateLimited { .. }
                | TossSend::NotSent { .. }
                | TossSend::Withdrawn { .. }
                | TossSend::Unknown { .. } => UnknownVerdict::Pending(
                    "the re-request under the key was not answered; asked again".to_string(),
                ),
            };
        }
        // Past the window, or a re-ask the gate blocks: the broker's records
        // only.
        let asked = self
            .lists_asked_ns
            .is_none_or(|at| now_ns.saturating_sub(at) >= ROW_REFRESH_NS);
        if asked {
            self.io.request_orders(TossListStatus::Open);
            self.io.request_orders(TossListStatus::Closed);
            self.lists_asked_ns = Some(now_ns);
        }
        let lists_fresh = self
            .io
            .lists_received_at()
            .is_some_and(|at| at >= need.since_ns.max(attempt.attempt_at_ns));
        if !lists_fresh {
            return if overdue {
                let reason = "the order lists never answered after the window: an operator decides";
                self.escalate(&intent, reason);
                UnknownVerdict::ManualIntervention(reason.to_string())
            } else {
                UnknownVerdict::Pending("the order lists since the question are awaited".into())
            };
        }
        let owned: BTreeSet<&String> = self
            .by_order_id
            .iter()
            .filter(|(_, owner)| **owner != intent)
            .map(|(id, _)| id)
            .collect();
        let candidates: Vec<TossOrderRow> = self
            .rows
            .values()
            .chain(self.evidence.iter())
            .filter(|row| !owned.contains(&row.order_id))
            .cloned()
            .collect();
        match self.io.match_order(
            &request,
            attempt.attempt_at_ns,
            self.resent
                .get(&intent)
                .copied()
                .unwrap_or(attempt.attempt_at_ns),
            &candidates,
        ) {
            TossMatch::Unique(order_id) => {
                self.bind(&intent, order.handoff.order.instrument_id(), &order_id);
                match self.rows.get(&order_id).cloned() {
                    Some(row) => match row_resolution(&order.record, &row, price_scale_of(order)) {
                        Ok(resolution) => {
                            self.row_needs.remove(&intent);
                            UnknownVerdict::Resolved(resolution)
                        }
                        Err(reason) => {
                            self.escalate(&intent, &reason);
                            UnknownVerdict::ManualIntervention(reason)
                        }
                    },
                    None => {
                        self.ask_order(&order_id, now_ns);
                        UnknownVerdict::Pending("the matched order's row is awaited".into())
                    }
                }
            }
            TossMatch::Ambiguous(ids) => {
                let reason = format!(
                    "{} broker orders could be the attempt's: an operator decides",
                    ids.len()
                );
                self.escalate(&intent, &reason);
                UnknownVerdict::ManualIntervention(reason)
            }
            TossMatch::None if overdue => {
                let reason =
                    "no broker order matches the attempt past the window: an operator decides";
                self.escalate(&intent, reason);
                UnknownVerdict::ManualIntervention(reason.to_string())
            }
            TossMatch::None => UnknownVerdict::Pending(
                "no broker order matches yet (not proof of absence)".to_string(),
            ),
        }
    }

    /// The account's spendable cash for preflight: the buying-power answer,
    /// less what working BUYs sent after it hold, and how good it is —
    /// `HEALTHY` only when the answer is fresh, the order channel continuous
    /// and no fault holds.
    ///
    /// # Errors
    ///
    /// A figure that cannot be stated.
    pub fn account_snapshot(
        &self,
        book: &[BookedOrder],
        lots: BTreeMap<LotId, u64>,
        now_ns: i64,
    ) -> Result<AccountObservation, DomainError> {
        let observation = self.cash_observation(now_ns);
        let scale = self.config.money_scale;
        let available = observation
            .orderable_cash
            .map_or(Ok(Money::new(0, scale)?), |cash| cash.normalize_to(scale))?;
        let as_of = observation.as_of_ns.unwrap_or(i64::MAX);
        let mut held = 0_i64;
        for booked in book {
            let order = &booked.handoff.order;
            if order.account_id() != self.config.account_id
                || order.side() != Side::Buy
                || booked.record.state().is_terminal()
                || matches!(booked.record.state(), OrderState::Intent)
                || booked.submitted_at_ns.is_some_and(|at| at < as_of)
            {
                continue;
            }
            let price = order
                .limit_price()
                .unwrap_or(booked.handoff.plan.reservation_price);
            let notional = Money::new(
                price
                    .raw()
                    .checked_mul(booked.record.remaining().raw())
                    .ok_or(DomainError::NumericOverflow)?,
                price.scale(),
            )?;
            let notional = fee_at_scale(notional, scale)?;
            held = held
                .checked_add(notional.raw())
                .ok_or(DomainError::NumericOverflow)?;
        }
        let (available, reserved) = if held > available.raw() {
            (0, held)
        } else {
            (available.raw(), held)
        };
        let snapshot = CapitalAccountSnapshot::new(
            &self.config.account_id,
            self.config.market,
            Money::new(available, scale)?,
            Money::new(reserved, scale)?,
            0,
            0,
        )
        .map_err(|deny| DomainError::InvalidField {
            field: "toss_live_venue.account".to_string(),
            reason: deny.to_string(),
        })?
        .with_lot_revisions(lots);
        Ok(AccountObservation::new(
            snapshot,
            self.account_truth(observation.quality, now_ns),
        ))
    }

    /// The account truth preflight's check 2 reads (C1, FIX-1025 D2 — "잔고·미체결 모두
    /// T_fresh"): `STALE` while the account's broker reads — balance and the `OPEN` list
    /// ([`Self::read_status`]) — are not fresh at `now_ns`, which refuses new risk
    /// (`BROKER_READ_STALE`) and passes every sell; else the cash answer's quality, and
    /// `DEGRADED` (shown, never a refusal) while the order channel is down, the gap
    /// rows and faults of the venue's own bookkeeping beside it.
    fn account_truth(&self, cash: Quality, now_ns: i64) -> Quality {
        if !self.read_status().fresh_at(now_ns) {
            return Quality::Stale;
        }
        let channel = self.io.channel();
        if cash == Quality::Healthy
            && (!channel.connected || !self.gap.is_empty() || !self.faults.is_empty())
        {
            Quality::Degraded
        } else {
            cash
        }
    }

    /// M2 (F25): what of the venue's own bookkeeping holds the account's new risk — on this live
    /// venue only (preflight passes a `DEGRADED` truth, lead decision 4, which the paper venue
    /// keeps): working orders awaiting their broker row after a channel gap or a restart
    /// ([`LIVE_ROWS_GAP_OPEN`]), a cash observation execd refused ([`LIVE_CASH_UNPUBLISHED`]), an
    /// account answer that cannot be stated ([`LIVE_ACCOUNT_UNSTATABLE`]); a closed day's tally
    /// is the daily check's ([`LIVE_NEW_RISK_TALLY_CLOSED`], that day only). The order channel
    /// down alone holds nothing: a fresh
    /// `OPEN` list stands for it (check 2 shows it `DEGRADED`). `None` when nothing holds. Never
    /// asked of an order that reduces risk.
    pub fn new_risk_hold(&self) -> Option<VenueDeny> {
        if !self.gap.is_empty() {
            return Some(VenueDeny::new(
                LIVE_ROWS_GAP_OPEN,
                format!(
                    "{} working order(s) of the account await their broker row after a \
                     realtime-order channel gap or a restart ({}): what filled of them is not \
                     known yet",
                    self.gap.len(),
                    self.gap.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
                false,
            ));
        }
        // A closed tally holds its day only: the daily check names it
        // (`LIVE_NEW_RISK_TALLY_CLOSED`), its fault stays shown.
        for (kind, code) in [
            (FAULT_CASH, LIVE_CASH_UNPUBLISHED),
            (FAULT_ACCOUNT, LIVE_ACCOUNT_UNSTATABLE),
        ] {
            if let Some(why) = self.faults.get(kind) {
                return Some(VenueDeny::new(code, format!("{kind}: {why}"), false));
            }
        }
        None
    }

    /// The newest whole `OPEN` list while it is fresh at `now_ns`: received at or before it and
    /// no older than `cash_max_age_ns` (`T_fresh`).
    fn open_list_at(&self, now_ns: i64) -> Option<Stamped<Vec<TossOrderRow>>> {
        self.io.open_orders().filter(|list| {
            list.at_ns <= now_ns && now_ns.saturating_sub(list.at_ns) <= self.config.cash_max_age_ns
        })
    }

    /// The account's two broker reads (C1, FIX-1025 A5/D2): the balance — the older of the
    /// buying-power and the holdings answers — and the newest whole `OPEN` order list, each
    /// as received, fresh for `cash_max_age_ns` (`T_fresh`) after the older. `ok` is `false`
    /// while the broker refuses the token and no buying-power answer came since.
    pub fn read_status(&self) -> crate::execution::BrokerReadStatus {
        let cache = self.io.account();
        let balance_at_ns = cache
            .buying_power
            .as_ref()
            .zip(cache.holdings.as_ref())
            .map(|(power, holdings)| power.at_ns.min(holdings.at_ns));
        let token_ok = cache.auth_failed_at_ns.is_none_or(|failed| {
            cache
                .buying_power
                .as_ref()
                .is_some_and(|power| power.at_ns > failed)
        });
        crate::execution::BrokerReadStatus::new(
            balance_at_ns,
            self.io.open_orders().map(|list| list.at_ns),
            token_ok,
            self.config.cash_max_age_ns,
        )
    }

    /// What the account can spend, for the runner (`Wire::BrokerCash`) and
    /// for preflight: `cashBuyingPower`, this market's holdings when fresh
    /// (their count and rows — Toss lists both markets in one answer), the
    /// age and validity. A missing answer is `MISSING` with no figure, never
    /// a zero.
    pub fn cash_observation(&self, now_ns: i64) -> BrokerCashObservation {
        let cache = self.io.account();
        let scale = self.config.money_scale;
        // M3: the whole Toss account's evaluation in this account's currency, judged at `now_ns`.
        let basis = live_caps::account_basis(
            self.evaluation(),
            self.usd_krw(),
            live_caps::CapAt {
                now_ns,
                ..self.cap_at(now_ns)
            },
        )
        .ok();
        // FIX-1025 A10: each declared instrument's Toss symbol (case-blind, as `broker_held`
        // matches), for the rows below to name their instrument by; one symbol of two
        // instruments names neither.
        let mut by_symbol: BTreeMap<String, Option<String>> = BTreeMap::new();
        for (instrument, symbol) in &self.symbols {
            by_symbol
                .entry(symbol.symbol().to_ascii_uppercase())
                .and_modify(|named| *named = None)
                .or_insert_with(|| Some(instrument.clone()));
        }
        let balance = cache
            .holdings
            .as_ref()
            .filter(|holdings| {
                holdings.at_ns <= now_ns
                    && now_ns.saturating_sub(holdings.at_ns) <= self.config.cash_max_age_ns
            })
            .map(|holdings| BrokerBalanceFacts {
                source_tr: "GET /api/v1/holdings".to_string(),
                as_of_ns: holdings.at_ns,
                held_instruments: holdings
                    .value
                    .iter()
                    .filter(|item| item.market == Some(self.config.market))
                    .try_fold(0_u32, |held, item| {
                        if item.quantity.units < 0 {
                            None
                        } else if item.quantity.units == 0 {
                            Some(held)
                        } else {
                            held.checked_add(1)
                        }
                    }),
                // Toss states no 총평가금액: the broker evaluation the share caps take is
                // the whole account's — both currencies' buying power and holdings at Toss's
                // USD/KRW (`cap_basis`, M3) — all fresh, in this account's currency.
                total_eval: basis
                    .filter(|basis| {
                        basis.as_of_ns <= now_ns
                            && now_ns.saturating_sub(basis.as_of_ns) <= self.config.cash_max_age_ns
                    })
                    .and_then(|basis| i64::try_from(basis.total_raw).ok())
                    .and_then(|raw| Money::new(raw, scale).ok()),
                fees_today: None,
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: None,
                unsettled_cash: None,
                account_totals: std::collections::BTreeMap::new(),
                // FIX-1025 A10 (정민님 2026-10-25: the broker's holding is the answer): this
                // market's rows holding a quantity, each naming its instrument — the runtime
                // restates a lot of a pair the system already holds from them; a row of no lot
                // (the owner's own shares, MANUAL_EXTERNAL) is shown, never adopted.
                holdings: holdings
                    .value
                    .iter()
                    .filter(|item| item.market == Some(self.config.market))
                    .filter(|item| item.quantity.units != 0)
                    .map(|item| {
                        item.facts(
                            by_symbol
                                .get(&item.symbol.to_ascii_uppercase())
                                .cloned()
                                .flatten(),
                        )
                    })
                    .collect(),
                // A fill at or after the answer: its rows may not count it (a send alone moves
                // no holding, lead 2026-10-25).
                active_after: self
                    .fill_activity
                    .iter()
                    .filter(|(_, at)| **at >= holdings.at_ns)
                    .map(|(instrument, _)| instrument.clone())
                    .collect(),
                // Toss keeps no periodic today's-orders read: an order of ours not settled on
                // the ledger leaves its pair unstated (`instruments_unsettled_since`).
                orders_read: None,
            });
        let power = cache
            .buying_power
            .as_ref()
            .filter(|power| power.at_ns <= now_ns);
        let (orderable, as_of, mut quality, mut reason) = match power {
            None => (
                None,
                None,
                Quality::Missing,
                Some("no buying-power answer yet".to_string()),
            ),
            // Floored to the money scale: what may be spent is never stated
            // above what the broker said.
            Some(power) => match power
                .value
                .floor_fixed(scale)
                .filter(|cash| cash.raw() >= 0)
            {
                None => (
                    None,
                    Some(power.at_ns),
                    Quality::Missing,
                    Some("cashBuyingPower negative or out of range".into()),
                ),
                Some(cash) if now_ns.saturating_sub(power.at_ns) > self.config.cash_max_age_ns => (
                    Some(cash),
                    Some(power.at_ns),
                    Quality::Stale,
                    Some("the buying-power answer is older than the venue's tolerance".into()),
                ),
                Some(cash) => (Some(cash), Some(power.at_ns), Quality::Healthy, None),
            },
        };
        if let Err(blocked) = self.order_capability()
            && quality == Quality::Healthy
        {
            quality = Quality::Degraded;
            reason = Some(blocked);
        }
        let valid_until_ns = match (quality, as_of) {
            (Quality::Healthy, Some(at)) => {
                at.saturating_add(self.config.cash_validity_ns).max(now_ns)
            }
            _ => now_ns,
        };
        BrokerCashObservation {
            account_id: self.config.account_id.clone(),
            market: self.config.market,
            venue: BrokerVenue::Toss.code().to_string(),
            orderable_cash: orderable,
            deposit: None,
            as_of_ns: as_of,
            observed_at_ns: now_ns,
            valid_until_ns,
            source_tr: "GET /api/v1/buying-power".to_string(),
            quality,
            // M3: the shared daily tally as this venue's admit judges it, for the planner.
            daily_new_risk_sent: self.daily_sent(now_ns).ok().and_then(|sent| {
                let raw = i64::try_from(sent).unwrap_or(i64::MAX);
                Money::new(raw, self.config.money_scale).ok()
            }),
            reason,
            balance,
            // C1: the balance and the periodic `OPEN` list — the runner holds the account's new
            // risk while they are not fresh (FIX-1025 D2), as preflight's check 2 does here.
            reads: Some(self.read_status()),
        }
    }

    /// Whether `observation` is worth a frame to the runner (the paper
    /// venue's rule): another quality or figure than the last published, the
    /// reads' latest attempts answering otherwise, the runner's copy of the
    /// reads half way through their freshness while newer ones are held here
    /// (C1 — its copy never lapses while they are fresh), or the last one half
    /// way to the end of its validity.
    pub fn cash_due(&self, observation: &BrokerCashObservation) -> bool {
        match &self.published {
            None => true,
            Some(published) => {
                let reads_ok = |cash: &BrokerCashObservation| cash.reads.map(|reads| reads.ok);
                let reads_lapsing =
                    observation
                        .reads
                        .zip(published.reads)
                        .is_some_and(|(now, sent)| {
                            now.fresh_until_ns > sent.fresh_until_ns
                                && sent.fresh_until_ns.is_none_or(|until| {
                                    until.saturating_sub(observation.observed_at_ns)
                                        <= self.config.cash_max_age_ns / 2
                                })
                        });
                published.quality != observation.quality
                    || published.orderable_cash != observation.orderable_cash
                    || published.held_instruments() != observation.held_instruments()
                    || reads_ok(published) != reads_ok(observation)
                    || reads_lapsing
                    || observation
                        .observed_at_ns
                        .saturating_sub(published.observed_at_ns)
                        >= self.config.cash_validity_ns / 2
            }
        }
    }

    /// Records that `observation` was published.
    pub fn note_published(&mut self, observation: &BrokerCashObservation) {
        self.published = Some(observation.clone());
    }

    /// T2.4: the shares of `instrument` this venue's own account holds as the
    /// broker's holdings answer states them, at `scale`, with the answer's
    /// instant — when that answer was received within `valid_for_ns` of
    /// `now_ns` (and `cash_max_age_ns`), never from the future, and no send or
    /// fill of ours on the instrument came after it (the holding may have
    /// moved since). `None` otherwise: no fresh broker observation.
    pub fn broker_held(
        &self,
        instrument: &InstrumentId,
        scale: u8,
        now_ns: i64,
        valid_for_ns: i64,
    ) -> Option<(Qty, i64)> {
        let holdings = self
            .io
            .account()
            .holdings
            .filter(|holdings| holdings.at_ns <= now_ns)?;
        let age = now_ns.saturating_sub(holdings.at_ns);
        if age > valid_for_ns
            || age > self.config.cash_max_age_ns
            || self
                .activity
                .get(instrument.as_str())
                .is_some_and(|at| *at >= holdings.at_ns)
        {
            return None;
        }
        let symbol = self.symbol(instrument).ok()?;
        let mut held: i128 = 0;
        for item in holdings
            .value
            .iter()
            .filter(|item| item.market == Some(self.config.market))
            .filter(|item| item.symbol.eq_ignore_ascii_case(symbol))
        {
            held = held.checked_add(item.quantity.units_at(scale)?)?;
        }
        Some((
            Qty::new(i64::try_from(held).ok()?, scale).ok()?,
            holdings.at_ns,
        ))
    }

    /// Broker truth for one pair from the cached holdings, when it can be
    /// stated: no order of the pair works at the broker, and the holdings
    /// answer is fresh and newer than the pair's last send or fill —
    /// otherwise `None` and the pair's truth waits.
    pub fn observe(
        &self,
        instrument: &InstrumentId,
        book: &[BookedOrder],
        now_ns: i64,
        valid_for_ns: i64,
    ) -> Option<ReconcileObservation> {
        let working = book.iter().any(|booked| {
            let order = &booked.handoff.order;
            order.account_id() == self.config.account_id
                && order.instrument_id() == instrument
                && !booked.record.state().is_terminal()
                && !matches!(
                    booked.record.state(),
                    OrderState::Intent | OrderState::Preflight
                )
        });
        if working {
            return None;
        }
        let holdings = self
            .io
            .account()
            .holdings
            .filter(|holdings| holdings.at_ns <= now_ns)?;
        if now_ns.saturating_sub(holdings.at_ns) > self.config.cash_max_age_ns
            || self
                .activity
                .get(instrument.as_str())
                .is_some_and(|at| *at >= holdings.at_ns)
        {
            return None;
        }
        let symbol = self.symbol(instrument).ok()?;
        let mut held: i128 = 0;
        for item in holdings
            .value
            .iter()
            .filter(|item| item.market == Some(self.config.market))
            .filter(|item| item.symbol.eq_ignore_ascii_case(symbol))
        {
            // A fractional holding is not a quantity execd's book can state.
            held = held.checked_add(item.quantity.units_at(0)?)?;
        }
        let held = Qty::new(i64::try_from(held).ok()?, 0).ok()?;
        Some(ReconcileObservation {
            observation_id: String::new(),
            account_id: self.config.account_id.clone(),
            instrument_id: instrument.clone(),
            observed_at_ns: holdings.at_ns,
            valid_until_ns: holdings.at_ns.saturating_add(valid_for_ns),
            position_qty: Some(held),
            orders: Vec::new(),
            scope: ObservationScope::OpenOrders,
        })
    }

    /// What blocks a `LIVE_ENABLE` of this account now (§9-2), in
    /// [`LiveOnBlocker::ALL`] order.
    pub fn on_blockers(&self, book: &[BookedOrder], now_ns: i64) -> Vec<LiveOnBlocker> {
        let mut blockers = Vec::new();
        if !self.config.declared {
            blockers.push(LiveOnBlocker::VenueUndeclared);
        }
        if self.io.order_capable().is_err() {
            blockers.push(LiveOnBlocker::OrderFeatureAbsent);
        }
        let cash = self.cash_observation(now_ns);
        if cash.as_of_ns.is_none() || self.io.account().auth_failed_at_ns.is_some() {
            blockers.push(LiveOnBlocker::CredentialsUnreadable);
        }
        if cash.quality != Quality::Healthy || cash.balance.is_none() {
            blockers.push(LiveOnBlocker::BrokerTruthUnmatched);
        }
        let open = book.iter().any(|booked| {
            booked.handoff.order.account_id() == self.config.account_id
                && booked.record.state() == OrderState::UnknownRecovery
        });
        if open || !self.manual.is_empty() || !self.gap.is_empty() {
            blockers.push(LiveOnBlocker::ReconcileOpen);
        }
        if !self.ownership_ok {
            blockers.push(LiveOnBlocker::CredentialOwnershipUnmet);
        }
        blockers
    }

    /// The venue's own readiness.
    pub fn status(&self, book: &[BookedOrder], now_ns: i64) -> LiveVenueStatus {
        let (_, read) = self.approval_evidence();
        let capability = self.order_capability();
        let cash = self.cash_observation(now_ns);
        let truth = self.account_truth(cash.quality, now_ns);
        let channel = self.io.channel();
        let mut degraded = Vec::new();
        if let Err(why) = &capability {
            degraded.push(why.clone());
        }
        if let Some(reason) = &cash.reason {
            degraded.push(format!("cash: {reason}"));
        }
        if let Some(stale) = cash.reads.and_then(|reads| reads.refusal_at(now_ns)) {
            degraded.push(stale);
        }
        // C1: why the newest OPEN answer was not kept, when it was not — the read answers,
        // but an order on it is one this build cannot state.
        if let Some(unstated) = self.io.open_orders_unstated()
            && !unstated.value.is_empty()
        {
            degraded.push(format!(
                "the OPEN order list answered at {} holds {} order(s) whose side, type or time in \
                 force this build does not know ({}): the list is not kept and new risk waits \
                 until they end",
                unstated.at_ns,
                unstated.value.len(),
                unstated.value.join(", ")
            ));
        }
        if !channel.connected {
            degraded.push("the realtime-order channel is not connected".to_string());
        }
        if !self.gap.is_empty() {
            degraded.push(format!(
                "{} order(s) await their row after a channel gap",
                self.gap.len()
            ));
        }
        for (kind, why) in &self.faults {
            degraded.push(format!("{kind}: {why}"));
        }
        if let LiveApprovalRead::Unreadable { reason } = &read {
            degraded.push(format!(
                "{}: {reason}",
                super::live_approval::LIVE_APPROVAL_UNREADABLE
            ));
        }
        if let LiveApprovalRead::Off {
            code: Some(code),
            command_id,
            ..
        } = &read
        {
            let command = command_id.as_deref().unwrap_or("-");
            degraded.push(if *code == crate::live_config::LIVE_CREDENTIAL_CHANGED {
                format!(
                    "{code}: the ON of command {command} was first used under another Toss \
                     credential than the one this execd opened - OFF until the owner turns the \
                     account OFF and ON again (re-audit 6c)"
                )
            } else if *code == crate::live_config::LIVE_CREDENTIAL_BINDING_LOST {
                format!(
                    "{code}: the ON of command {command} has no credential binding in the live \
                     execd's state directory and was given before this execd opened its \
                     credential - OFF until the owner turns the account OFF and ON again (safety \
                     audit 3 LOW-2)"
                )
            } else {
                format!(
                    "{code}: the ON of command {command} was given for another [[live]] \
                     declaration - OFF until a LIVE_ENABLE names this one"
                )
            });
        }
        let (approval_command_id, approval_since_ns) = match &read {
            LiveApprovalRead::On {
                command_id,
                approved_at_ns,
                ..
            } => (Some(command_id.clone()), Some(*approved_at_ns)),
            LiveApprovalRead::Off {
                command_id,
                revoked_at_ns,
                ..
            } => (command_id.clone(), *revoked_at_ns),
            LiveApprovalRead::Unreadable { .. } => (None, None),
        };
        let account = self.io.account();
        if let Some(at) = account.auth_failed_at_ns {
            degraded.push(format!("the broker refused the token at {at}"));
        }
        LiveVenueStatus {
            account_id: self.config.account_id.clone(),
            venue: BrokerVenue::Toss.code(),
            state: LIVE_VENUE_ENABLED,
            reason_code: None,
            account_fingerprint: self.io.account_fingerprint(),
            approval: read.code(),
            approval_code: read.reason_code(),
            approval_command_id,
            approval_since_ns,
            token_rejected_at_ns: account.auth_failed_at_ns,
            account_answered_at_ns: match (&account.buying_power, &account.holdings) {
                (Some(cash), Some(holdings)) => Some(cash.at_ns.min(holdings.at_ns)),
                _ => None,
            },
            orders_listed_at_ns: self.io.lists_received_at(),
            on_blockers: self
                .on_blockers(book, now_ns)
                .into_iter()
                .map(LiveOnBlocker::code)
                .collect(),
            order_capability: capability.is_ok(),
            // M2: the channel down alone (`DEGRADED`, a fresh OPEN list standing) admits new
            // risk; a gap or a fault does not (`new_risk_hold`).
            new_risk_ready: capability.is_ok()
                && matches!(truth, Quality::Healthy | Quality::Degraded)
                && self.new_risk_hold().is_none()
                && read.is_on(),
            degraded,
            manual_intervention: self
                .manual
                .iter()
                .map(|(intent, why)| format!("{intent}: {why}"))
                .collect(),
            broker_cash: self.published.clone(),
            channel_connected: Some(channel.connected),
            account_truth: Some(truth),
            backup_stops: self.backups.values().cloned().collect(),
            backup_outcomes: self.backup_outcomes.clone(),
            operator_notices: self.notices.iter().map(|(_, line)| line.clone()).collect(),
            working_buys: self.working_buys_of(book),
            working_touch_orders: self.working_touch_orders_of(book),
            backup_restore_pending: self.backup_restore_waits(),
            caps: Some(self.caps_status(now_ns)),
        }
    }

    // ─────────────────────────────────────── the broker-side backup stop

    /// The trigger of a lot whose stop is `stop`: `stop × (1 − buffer)`,
    /// floored onto the market's tick grid — never above the stop, so our own
    /// stop (the primary) acts first while the stack is up.
    ///
    /// # Errors
    ///
    /// A price the tick table refuses.
    pub fn backup_trigger(&self, stop: Price) -> Result<Price, String> {
        let keep = i128::from(10_000 - self.config.backup_stop_buffer_bp);
        let raw = i128::from(stop.raw()) * keep / 10_000;
        let raw = i64::try_from(raw).map_err(|_| "the trigger is out of range".to_string())?;
        let price = Price::new(raw, stop.scale()).map_err(|e| e.to_string())?;
        let price =
            stock_data::tick::round_to_market_tick(self.config.market, price, RoundMode::Down)
                .map_err(|e| e.to_string())?;
        if price.raw() <= 0 {
            return Err("the trigger is not positive".to_string());
        }
        Ok(price)
    }

    fn note_backup(&mut self, outcome: BackupOutcome) {
        self.backup_outcomes.push(outcome);
        if self.backup_outcomes.len() > MAX_BACKUP_OUTCOMES {
            self.backup_outcomes.remove(0);
        }
    }

    /// A row of no intent of ours on a symbol a backup stop guards: the
    /// conditional fired. Refused (sellable quantity) after our own sale is
    /// the duplicate the contract expects; filled is a sale outside execd's
    /// book — an operator decides.
    fn backup_evidence(&mut self, row: &TossOrderRow) {
        if row.side != Side::Sell {
            return;
        }
        let guarded = self
            .backups
            .keys()
            .any(|symbol| symbol.eq_ignore_ascii_case(&row.symbol));
        if !guarded {
            return;
        }
        let already = self.backup_outcomes.iter().any(|outcome| match outcome {
            BackupOutcome::FiredAfterSaleRefused { order_id, .. }
            | BackupOutcome::SoldOutsideBook { order_id, .. } => *order_id == row.order_id,
            _ => false,
        });
        if already {
            return;
        }
        match row.status {
            TossOrderStatus::Rejected if row.filled_quantity.units == 0 => {
                self.note_backup(BackupOutcome::FiredAfterSaleRefused {
                    order_id: row.order_id.clone(),
                    symbol: row.symbol.clone(),
                });
            }
            _ if row.filled_quantity.units > 0 => {
                let reason = format!(
                    "{BACKUP_STOP_SOLD}: broker order {} sold {} of {} outside execd's book — \
                     reconcile and an operator decide",
                    row.order_id,
                    row.filled_quantity.to_text(),
                    row.symbol
                );
                self.escalate(&format!("backup:{}", row.order_id), &reason);
                self.note_backup(BackupOutcome::SoldOutsideBook {
                    order_id: row.order_id.clone(),
                    symbol: row.symbol.clone(),
                });
            }
            _ => {}
        }
    }
}

/// Whether a refusal of an in-window re-ask under an UNKNOWN create's key is
/// the key's **first result** (safety audit 2026-10-14, CRIT-2):
/// only a business refusal Toss replays from the idempotency key — `400`, and
/// the `409` / `422` codes the client's fate leaves refused (`request-in-progress`
/// and `idempotency-key-conflict` are UNKNOWN and never arrive here). Anything
/// about the re-ask itself — `401` (its own token), `403`, `404`, `408`, `429`,
/// any other status — says nothing of the first request, which may stand: the
/// attempt stays UNKNOWN and is asked again, or past the window the order lists
/// decide.
pub const fn first_result_refusal(status: u16) -> bool {
    matches!(status, 400 | 409 | 422)
}

/// Whether execd's record of an order says it may have reached the broker
/// (HIGH-3): a broker id, a fill, or a state past the send — `UNKNOWN`
/// included. An order never sent, or refused before anything was placed,
/// did not.
fn left_the_venue(record: &OrderRecord) -> bool {
    record.order_id().is_some()
        || record.cumulative_filled().raw() > 0
        || matches!(
            record.state(),
            OrderState::Submitted
                | OrderState::Ack
                | OrderState::Partial
                | OrderState::PendingCancel
                | OrderState::Filled
                | OrderState::UnknownRecovery
        )
}

/// The fixed reason of a write that did not become an acceptance.
fn send_reason<T>(answer: &TossSend<T>) -> String {
    match answer {
        TossSend::Accepted(_) => "accepted".to_string(),
        TossSend::Refused {
            status,
            code,
            message,
        } => format!(
            "HTTP {status} {code}: {}",
            super::storage::mask_digit_runs(message)
        ),
        TossSend::RateLimited { retry_after_s } => format!(
            "RATE_LIMIT (retry after {})",
            retry_after_s.map_or_else(|| "-".to_string(), |s| format!("{s} s"))
        ),
        TossSend::NotSent { reason } => format!("NOT_SENT: {reason}"),
        TossSend::Withdrawn { reason } => format!("WITHDRAWN: {reason}"),
        TossSend::Unknown { stage } => format!("UNKNOWN: {stage}"),
    }
}

/// One open lot holding shares, a stop or none (T2.3, `held_lots_from_rows`):
/// what a disabled paper venue's status states unprotected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldLot {
    /// The lot (`position_state.position_id`).
    pub lot_key: String,
    /// Its instrument.
    pub instrument: InstrumentId,
    /// Its shares.
    pub qty: Qty,
    /// Its stop, when it has one (an `ACCUMULATE` lot has none).
    pub stop: Option<Price>,
}

/// Every open lot of the runtime's `position_state` rows (`(position_id,
/// state_json)`) that holds shares — in a phase that is not terminal, a stop or
/// none (T2.3: an `ACCUMULATE` lot holds shares without one, and a disabled
/// paper venue states it unprotected too). A row that does not parse is
/// skipped and named.
pub fn held_lots_from_rows(rows: &[(String, String)]) -> (Vec<HeldLot>, Vec<String>) {
    let mut lots = Vec::new();
    let mut skipped = Vec::new();
    for (position_id, state_json) in rows {
        match serde_json::from_str::<stock_position::PositionState>(state_json) {
            Ok(state) => {
                if state.phase().is_terminal() || state.qty().raw() <= 0 {
                    continue;
                }
                lots.push(HeldLot {
                    lot_key: position_id.clone(),
                    instrument: state.instrument_id().clone(),
                    qty: state.qty(),
                    stop: state.stop(),
                });
            }
            Err(error) => skipped.push(format!("{position_id}: {error}")),
        }
    }
    (lots, skipped)
}

/// The open live lots of `account_id` from the runtime's `position_state`
/// rows (`(position_id, state_json)`), parsed through the reducer's own
/// validating wire: a lot in an open phase, holding shares, with a stop. A row
/// that does not parse is skipped and named — the backup stop of that lot is
/// left as it is, never cancelled on a read failure.
pub fn live_protection_from_rows(
    rows: &[(String, String)],
) -> (Vec<LiveLotProtection>, Vec<String>) {
    let mut lots = Vec::new();
    let mut skipped = Vec::new();
    for (position_id, state_json) in rows {
        match serde_json::from_str::<stock_position::PositionState>(state_json) {
            Ok(state) => {
                // An UNKNOWN_RECOVERY lot still holds its shares: the broker's
                // backup matters most then.
                if state.phase().is_terminal() || state.qty().raw() <= 0 {
                    continue;
                }
                if let Some(stop) = state.stop() {
                    lots.push(LiveLotProtection {
                        lot_key: position_id.clone(),
                        instrument: state.instrument_id().clone(),
                        qty: state.qty(),
                        stop,
                        rebases: state
                            .rebases()
                            .iter()
                            .map(|rebase| LotRebase {
                                action_id: rebase.action_id.clone(),
                                ex_date: rebase.ex_date,
                                price_factor: rebase.price_factor,
                            })
                            .collect(),
                        tp1_guard: state.tp1_guard().map(|guard| LotGuard {
                            qty: guard.qty(),
                            line: guard.line(),
                        }),
                    });
                }
            }
            Err(error) => skipped.push(format!("{position_id}: {error}")),
        }
    }
    (lots, skipped)
}

/// How a cap was declared, for a refusal's detail: the amount, or the share.
fn cap_text(rule: live_caps::CapRule) -> String {
    match rule {
        live_caps::CapRule::Fixed(money) => format!("declared {}", money.raw()),
        live_caps::CapRule::Ratio(ppm) => {
            format!("{} % of the broker evaluation", live_caps::ppm_text(ppm))
        }
    }
}

impl BrokerAdapter for TossLiveVenue {
    fn venue(&self) -> BrokerVenue {
        BrokerVenue::Toss
    }

    fn admit(&self, order: &OrderIntent, purpose: Purpose) -> Result<(), VenueDeny> {
        self.admit_planned(order, purpose, None)
    }

    /// [`BrokerAdapter::admit`] with the plan's reservation price: the bound a
    /// new-risk `MARKET` order (a human market buy, §9-3) is held to the
    /// `[[live]]` caps at — the price its cash was reserved at.
    fn admit_planned(
        &self,
        order: &OrderIntent,
        purpose: Purpose,
        reservation_price: Option<Price>,
    ) -> Result<(), VenueDeny> {
        if order.account_id() != self.config.account_id {
            return Err(VenueDeny::new(
                "VENUE_ACCOUNT_MISMATCH",
                format!(
                    "{} is not this live venue's account {}",
                    order.account_id(),
                    self.config.account_id
                ),
                true,
            ));
        }
        // What adds risk is judged by side as well as purpose (safety audit
        // LOW (d)): every BUY of a cash account adds risk — the predicate
        // preflight's kill check reads (`PreflightIntent::adds_risk`) and the
        // daily tally counts — so no purpose label takes a BUY past the caps.
        let adds_risk = order.side() == Side::Buy || purpose.is_new_risk();
        // Reducing risk is refused only when it cannot be expressed at all
        // (AGENTS.md §2: an entry block must not stop a protective exit), and
        // then an operator is asked rather than the reservation held forever.
        // A time in force first, under its own code.
        let order_type = match order.kind() {
            OrderKind::Limit => TossOrderType::Limit,
            OrderKind::Market => TossOrderType::Market,
        };
        if let Err(reason) =
            toss_tif(order.tif()).and_then(|tif| tif_rule(self.config.market, order_type, tif))
        {
            return Err(VenueDeny::new(
                crate::execution::VENUE_TIF_UNSUPPORTED,
                reason,
                !adds_risk,
            ));
        }
        if let Err(reason) = self.new_order(order) {
            let code = if self.symbol_declared(order.instrument_id()) {
                "VENUE_ORDER_UNSUPPORTED"
            } else {
                "VENUE_SYMBOL_UNKNOWN"
            };
            return Err(VenueDeny::new(code, reason, !adds_risk));
        }
        if !adds_risk {
            // Audit #6 LOW-2: the SELL's purpose for its send (`Seller`).
            if order.side() == Side::Sell
                && let Ok(mut held) = self.sell_purposes.lock()
            {
                held.insert(order.intent_id().to_string(), purpose);
            }
            return Ok(());
        }
        // M2 (F25): a gap, a refused cash observation, an unstatable account answer or a closed
        // tally holds new risk by its own code; the channel down alone does not.
        if let Some(hold) = self.new_risk_hold() {
            return Err(hold);
        }
        let notional =
            live_caps::new_risk_notional(order, reservation_price, self.config.money_scale)
                .map_err(|reason| VenueDeny::new("VENUE_NEW_RISK_UNPRICED", reason, false))?;
        // 정민님 2026-10-25: a share cap is recomputed from this venue's fresh broker answers at
        // every admit; no basis or a stale one refuses with its own code, never 0, never no cap.
        let (per_order, daily) = self
            .caps_now()
            .map_err(|why| VenueDeny::new(why.code, why.detail, false))?;
        if notional > per_order {
            return Err(VenueDeny::new(
                "VENUE_ORDER_NOTIONAL_CAP",
                format!(
                    "a new-risk order of {notional} (raw, money scale {}) is over the account's \
                     per-order cap {per_order} ({})",
                    self.config.money_scale,
                    cap_text(self.config.order_notional_cap)
                ),
                false,
            ));
        }
        // M3: a daily share is one tally of every live account of the Toss credential, in won,
        // against the share of the whole account's evaluation; a declared amount is this
        // account's own, in its currency.
        let (sent, cap, order_amount, unit) = match self.config.daily_new_risk_cap {
            live_caps::CapRule::Fixed(_) => (
                self.day_new_risk(&live_caps::trade_date(self.clock_ns)),
                daily,
                notional,
                format!("raw, money scale {}", self.config.money_scale),
            ),
            live_caps::CapRule::Ratio(ppm) => {
                let (cap, sent, order_won) = live_caps::daily_room_krw(
                    ppm,
                    self.evaluation(),
                    self.usd_krw(),
                    self.cap_at(self.clock_ns),
                    &self.new_risk_shared,
                    notional,
                )
                .map_err(|why| VenueDeny::new(why.code, why.detail, false))?;
                let shared = self.shares_daily_with();
                let unit = if shared.is_empty() {
                    "won, the Toss account's whole evaluation".to_string()
                } else {
                    format!(
                        "won, the Toss account's whole evaluation, shared with {}",
                        shared.join(", ")
                    )
                };
                (sent, cap, order_won, unit)
            }
        };
        // A sent BUY whose notional cannot be stated closed the day (fail-closed for new risk).
        if sent == i128::MAX {
            return Err(VenueDeny::new(
                LIVE_NEW_RISK_TALLY_CLOSED,
                format!(
                    "a BUY sent today has no notional that can be stated: the day's new risk is \
                     closed ({})",
                    cap_text(self.config.daily_new_risk_cap)
                ),
                false,
            ));
        }
        if sent.saturating_add(order_amount) > cap {
            return Err(VenueDeny::new(
                "VENUE_DAILY_NEW_RISK_CAP",
                format!(
                    "{sent} already sent today plus {order_amount} is over the account's daily \
                     new-risk cap {cap} ({}; {unit})",
                    cap_text(self.config.daily_new_risk_cap),
                ),
                false,
            ));
        }
        if order.limit_price().is_none()
            && let (Some(price), Ok(mut held)) = (reservation_price, self.reserved_at.lock())
        {
            held.insert(order.intent_id().to_string(), price);
        }
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<Value, String> {
        let request = self.new_order(order)?;
        Ok(serde_json::json!({
            "path": ORDERS_PATH,
            "method": "POST",
            "headers": {"X-Tossinvest-Account": MASKED_ACCOUNT},
            "market": request.market.code(),
            "session": order.session(),
            "body": request.body(),
        }))
    }

    fn submit(&mut self, order: &OrderIntent, now_ns: i64) -> BrokerSubmitOutcome {
        self.clock_ns = self.clock_ns.max(now_ns);
        // The purpose this send was admitted under (`admit_planned`).
        let purpose = self
            .sell_purposes
            .get_mut()
            .ok()
            .and_then(|held| held.remove(order.intent_id()));
        let request = match self.new_order(order) {
            Ok(request) => request,
            Err(reason) => return BrokerSubmitOutcome::NotSent { reason },
        };
        if let Err(reason) = self.io.order_capable() {
            return BrokerSubmitOutcome::NotSent { reason };
        }
        // CRIT-4: Toss refuses a SELL while a BUY of the account works on the
        // symbol. The working BUYs there this SELL may cancel are cancelled
        // first and the SELL waits, proven unsent (`Withdrawn`), until their
        // rows say they ended — the system's protective exit is never refused
        // for a BUY that could have been cancelled. Only it cancels a BUY a
        // person placed: a person's SELL, the system's discretionary REDUCE /
        // EXIT and a take-profit touch order (which cancels no BUY at all) are
        // not sent beside one, and say which BUY holds them (safety audit #6
        // LOW-2, §9-3).
        if order.side() == Side::Sell {
            match self.clear_working_buys(order, purpose, now_ns) {
                SellGate::Clear => {}
                SellGate::Wait(reason) => {
                    self.unsent
                        .entry(order.intent_id().to_string())
                        .or_insert(now_ns);
                    let protective = self.seller(order, purpose) == Seller::Protective;
                    self.sell_withheld
                        .entry(order.intent_id().to_string())
                        .or_insert_with(|| WithheldSell {
                            instrument: order.instrument_id().as_str().to_string(),
                            since_ns: now_ns,
                            protective,
                        });
                    return BrokerSubmitOutcome::Withdrawn { reason };
                }
                SellGate::Refuse(why) => {
                    self.unsent.remove(order.intent_id());
                    self.sell_withheld.remove(order.intent_id());
                    return BrokerSubmitOutcome::Refused {
                        refusal: BrokerRefusal::OppositeOrderPending,
                        code: OPPOSITE_BUY_KEPT.to_string(),
                        msg: why,
                    };
                }
            }
        }
        self.sell_withheld.remove(order.intent_id());
        // CRIT-1 / CRIT-4: the symbol's backup conditional is reduced to what
        // the SELL leaves before the SELL goes (a WATCHING conditional is taken
        // to reserve sellable quantity) — never longer than
        // `backup::BACKUP_SELL_HOLD_NS`.
        if order.side() == Side::Sell
            && let Some(reason) = self.backup_holds_sell(order, now_ns)
        {
            self.unsent
                .entry(order.intent_id().to_string())
                .or_insert(now_ns);
            return BrokerSubmitOutcome::Withdrawn { reason };
        }
        let answer = self.io.create(&request, self.config.submit_wait, None);
        if let TossSend::Withdrawn { reason } = &answer {
            self.unsent
                .entry(order.intent_id().to_string())
                .or_insert(now_ns);
            return BrokerSubmitOutcome::Withdrawn {
                reason: reason.clone(),
            };
        }
        self.unsent.remove(order.intent_id());
        self.activity
            .insert(order.instrument_id().as_str().to_string(), now_ns);
        self.orders
            .entry(order.intent_id().to_string())
            .or_insert_with(|| LiveOrder {
                instrument: order.instrument_id().clone(),
                order_id: None,
                side: None,
                qty: None,
            });
        if let Some(live) = self.orders.get_mut(order.intent_id()) {
            live.side = Some(order.side());
            live.qty = Some(order.qty());
        }
        // HIGH-3: a BUY that may stand counts against the day's new risk —
        // accepted, or UNKNOWN (what it became is settled later; the day's
        // tally is never lowered for it) — at this send's instant, the one its
        // `Submitted` / `Unknown` event is stamped at (`execution::sent_at`,
        // the runtime's date for it: G3 8th A-2, carry-over 4).
        if matches!(answer, TossSend::Accepted(_) | TossSend::Unknown { .. }) {
            let reserved = self
                .reserved_at
                .lock()
                .ok()
                .and_then(|mut held| held.remove(order.intent_id()));
            self.count_new_risk(order, reserved, now_ns);
        }
        match answer {
            TossSend::Accepted(order_id) => {
                let Ok(broker_order_id) = OrderId::new(broker_order_id(&order_id)) else {
                    return BrokerSubmitOutcome::Ambiguous {
                        stage: "an accepted answer with an unusable orderId".to_string(),
                        code: None,
                    };
                };
                self.bind(order.intent_id(), order.instrument_id(), &order_id);
                BrokerSubmitOutcome::Accepted {
                    broker_order_id,
                    msg_cd: String::new(),
                    broker_org_no: None,
                }
            }
            // A `409 request-in-progress`, a `422 idempotency-key-conflict`
            // and a 5xx never arrive as a refusal: the client's fate makes
            // them `Unknown` (below) — the order may exist, and only the
            // in-window re-request or the order lists say what it became.
            TossSend::Refused {
                status: 401,
                code,
                message,
            } => BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::Auth,
                code,
                msg: message,
            },
            // CRIT-4: a BUY worked on the symbol after all (one the venue did
            // not know, or a race): never a silent reject — its own class, an
            // operator told, the BUYs there this SELL may cancel (audit #6
            // LOW-2) cancelled for the next exit, which goes as a new intent.
            TossSend::Refused {
                status: 409,
                code,
                message,
            } if code == OPPOSITE_PENDING_ORDER_EXISTS => {
                if order.side() == Side::Sell {
                    let buys = match self.clear_working_buys(order, purpose, now_ns) {
                        SellGate::Refuse(why) => format!("nothing is cancelled for it: {why}"),
                        SellGate::Clear | SellGate::Wait(_) => {
                            "the account's BUYs there this SELL may cancel are being cancelled"
                                .to_string()
                        }
                    };
                    self.escalate(
                        order.intent_id(),
                        &format!(
                            "{OPPOSITE_ORDER_PENDING}: Toss refused the SELL of {} while a BUY \
                             works on it - {buys}; the exit must go again as a new intent",
                            order.instrument_id().as_str()
                        ),
                    );
                } else {
                    self.backup_blocks_buy(order, now_ns);
                }
                BrokerSubmitOutcome::Refused {
                    refusal: BrokerRefusal::OppositeOrderPending,
                    code,
                    msg: message,
                }
            }
            // Finding 7: over Toss's per-order maximum (₩30억) — refused whatever
            // the flag. Its own code, never retried, and an operator told: an
            // exit is not cut into several orders (one broker order per intent).
            TossSend::Refused {
                status: 422,
                code,
                message,
            } if code == TOSS_MAX_ORDER_AMOUNT_CODE => {
                self.escalate(
                    order.intent_id(),
                    &format!(
                        "{MAX_ORDER_AMOUNT_EXCEEDED}: Toss refused the {} of {} {} as over its \
                         per-order maximum (₩30억, whatever confirmHighValueOrder) - an exit is \
                         not split across orders here; an operator decides",
                        order.side().code(),
                        order.qty().raw(),
                        order.instrument_id().as_str()
                    ),
                );
                BrokerSubmitOutcome::Refused {
                    refusal: BrokerRefusal::PermanentReject,
                    code: MAX_ORDER_AMOUNT_EXCEEDED.to_string(),
                    msg: message,
                }
            }
            TossSend::Refused {
                status,
                code,
                message,
            } => BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::PermanentReject,
                code: if code == "-" || code.is_empty() {
                    format!("HTTP{status}")
                } else {
                    code
                },
                msg: message,
            },
            TossSend::RateLimited { retry_after_s } => BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::RateLimit,
                code: "HTTP429".to_string(),
                msg: format!(
                    "rate limited (ORDER group), retry after {}",
                    retry_after_s.map_or_else(|| "-".to_string(), |s| format!("{s} s"))
                ),
            },
            TossSend::NotSent { reason } => BrokerSubmitOutcome::NotSent { reason },
            TossSend::Withdrawn { reason } => BrokerSubmitOutcome::NotSent { reason },
            TossSend::Unknown { stage } => BrokerSubmitOutcome::Ambiguous { stage, code: None },
        }
    }

    fn unsent_since(&self, intent_id: &str) -> Option<i64> {
        self.unsent.get(intent_id).copied()
    }

    /// C1 (FIX-1025 A8, AGENTS §2 — 보내기 전 증권사 미체결 조회): the newest whole `OPEN`
    /// list, while it is fresh, shows an order of `order`'s symbol and side still working
    /// that this venue holds no Toss order id for — one placed in the Toss app, or one an
    /// execd whose state was reset sent (T2.4). A row of it received after the list that
    /// states it ended (the realtime channel, a detail read) shows it gone; a status this
    /// build does not know counts as working. A list not fresh answers `false`: preflight's
    /// check 2 refuses the new risk `BROKER_READ_STALE` by itself. The chain asks this of
    /// new risk only — a sell is never held here.
    fn working_unheld(&self, order: &OrderIntent, now_ns: i64) -> bool {
        let Ok(symbol) = self.symbol(order.instrument_id()) else {
            return false;
        };
        let Some(list) = self.open_list_at(now_ns) else {
            return false;
        };
        list.value.iter().any(|row| {
            if !row.symbol.eq_ignore_ascii_case(symbol)
                || row.side != order.side()
                || self.by_order_id.contains_key(&row.order_id)
            {
                return false;
            }
            let newest = self
                .rows
                .get(&row.order_id)
                .filter(|held| held.received_at_ns > list.at_ns)
                .unwrap_or(row);
            newest.status.is_working() != Some(false)
        })
    }

    fn cancel(&mut self, record: &OrderRecord, now_ns: i64) -> BrokerCancelOutcome {
        let intent_id = record.intent().intent_id().to_string();
        if let Some((count, next_ns)) = self.cancel_unsent.get(&intent_id)
            && *count >= CANCEL_NOT_SENT_LIMIT
            && now_ns < *next_ns
        {
            return BrokerCancelOutcome::NotSent {
                reason: "cancels that did not leave reached their limit: waiting out the \
                         backoff, an operator decides"
                    .to_string(),
            };
        }
        let outcome = self.cancel_once(record, now_ns);
        if let BrokerCancelOutcome::NotSent { .. } = &outcome {
            let entry = self
                .cancel_unsent
                .entry(intent_id.clone())
                .or_insert((0, now_ns));
            entry.0 = entry.0.saturating_add(1);
            if entry.0 >= CANCEL_NOT_SENT_LIMIT {
                entry.1 = now_ns.saturating_add(CANCEL_RETRY_BACKOFF_NS);
                self.escalate(
                    &intent_id,
                    "the cancel could not be sent ten times: an operator decides",
                );
            }
        } else {
            self.cancel_unsent.remove(&intent_id);
        }
        outcome
    }
}

/// Whose `SELL` it is and what for, as far as the account's `BUY`s working on
/// its symbol go (safety audit #6 LOW-2, `STAGE-BOUNDARIES.md` §9-3, AGENTS
/// §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seller {
    /// The system's protective exit — purpose `PROTECTIVE_EXIT`, actor not
    /// `HUMAN` (its plan's origin automatic or unstated) — or such a `SELL`
    /// whose purpose was not stated to the venue: every working `BUY` there is
    /// cancelled first (CRIT-4) — a protective exit is never held for a `BUY`
    /// that could be cancelled.
    Protective,
    /// The system's discretionary `REDUCE` / `EXIT` (any other purpose, actor
    /// not `HUMAN`): only a system `BUY` is cancelled for it; a `BUY` a person
    /// placed, or one whose plan states no origin, holds it back unsent — the
    /// runtime's back-off and escalation then put the conflict to the owner.
    Discretionary,
    /// A person's `REDUCE` / `EXIT`, whatever its purpose: a person's order
    /// never cancels another order. Only a system `BUY` — which the runtime
    /// holds beside a person's sell (`HUMAN_SELL_RESTING`) — is cancelled for
    /// it; a `BUY` a person placed, or one whose plan states no origin, holds
    /// it back unsent.
    Person,
    /// A person's take-profit touch order (`pm:<lot>:HUMAN_TP:<ns>`): it
    /// cancels no `BUY` at all — management never sends it beside one.
    TakeProfit,
}

/// What the account's `BUY`s working on a `SELL`'s symbol ask of it now
/// (`TossLiveVenue::clear_working_buys`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum SellGate {
    /// None works there: the `SELL` may go.
    Clear,
    /// Only `BUY`s this `SELL` may cancel work there: each is asked to cancel
    /// once, and the `SELL` waits for their rows (`Withdrawn`) — why.
    Wait(String),
    /// A `BUY` this `SELL` must not cancel works there: the `SELL` is not sent
    /// ([`OPPOSITE_BUY_KEPT`]) and nothing is cancelled for it — why, naming
    /// that `BUY`.
    Refuse(String),
}

impl TossLiveVenue {
    /// Whose `SELL` `sell` is and what for ([`Seller`]): a take-profit touch
    /// order by its intent's spelling
    /// (`composition::manage::is_take_profit_intent`), a person's by its
    /// plan's origin as noted ([`OrderOrigin::Human`]), else the system's —
    /// protective by the `purpose` its send was admitted under
    /// (`PROTECTIVE_EXIT`, or none stated), discretionary otherwise.
    fn seller(&self, sell: &OrderIntent, purpose: Option<Purpose>) -> Seller {
        if crate::composition::manage::is_take_profit_intent(sell.intent_id()) {
            Seller::TakeProfit
        } else if self.origins.get(sell.intent_id()) == Some(&OrderOrigin::Human) {
            Seller::Person
        } else if purpose.is_none_or(|purpose| purpose == Purpose::ProtectiveExit) {
            Seller::Protective
        } else {
            Seller::Discretionary
        }
    }

    /// The account's BUYs working at the broker on `sell`'s instrument
    /// (CRIT-4), judged by who sells and what for ([`Seller`], safety audit #6
    /// LOW-2; `purpose` the one its send was admitted under). The ones the
    /// `SELL` may cancel are each asked to cancel — again, after a backoff,
    /// when a cancel does not take ([`TossLiveVenue::cancel_buys_once`]) — and
    /// its row then ends it in execd's book ([`TossLiveVenue::check_working`],
    /// a seal with no cancel of execd's in flight); the `SELL` waits while any works
    /// ([`SellGate::Wait`]); one it must not cancel refuses it, and then
    /// nothing is cancelled ([`SellGate::Refuse`]). A BUY whose create is
    /// UNKNOWN (no order id) cannot be cancelled and does not hold the SELL:
    /// Toss's own refusal answers then.
    fn clear_working_buys(
        &mut self,
        sell: &OrderIntent,
        purpose: Option<Purpose>,
        now_ns: i64,
    ) -> SellGate {
        let working: Vec<(String, String)> = self
            .working_buys()
            .into_iter()
            .filter(|(intent, _)| {
                intent != sell.intent_id()
                    && self
                        .orders
                        .get(intent)
                        .is_some_and(|live| live.instrument == *sell.instrument_id())
            })
            .collect();
        if working.is_empty() {
            return SellGate::Clear;
        }
        let seller = self.seller(sell, purpose);
        let (cancellable, kept): (Vec<_>, Vec<_>) =
            working.into_iter().partition(|(intent, _)| match seller {
                Seller::Protective => true,
                Seller::Person | Seller::Discretionary => {
                    self.origins.get(intent) == Some(&OrderOrigin::Auto)
                }
                Seller::TakeProfit => false,
            });
        if !kept.is_empty() {
            let named = kept
                .iter()
                .map(|(intent, order_id)| {
                    let origin = match self.origins.get(intent) {
                        Some(OrderOrigin::Human) => "a person's",
                        Some(OrderOrigin::Auto) => "the system's",
                        Some(OrderOrigin::Unstated) | None => "its origin unstated",
                    };
                    format!("{intent} (toss:{order_id}, {origin})")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let rule = match seller {
                Seller::TakeProfit => "a take-profit touch order never cancels a BUY",
                Seller::Discretionary => {
                    "only the system's protective exit cancels a BUY a person placed or one of \
                     unstated origin, and this is its discretionary REDUCE / EXIT"
                }
                Seller::Person | Seller::Protective => {
                    "a person's SELL never cancels a BUY a person placed or one of unstated \
                     origin (§9-3)"
                }
            };
            return SellGate::Refuse(format!(
                "{rule}: BUY {named} works on {} - nothing was sent and nothing cancelled; the \
                 SELL may go once that BUY has ended",
                sell.instrument_id().as_str()
            ));
        }
        self.cancel_buys_once(&cancellable, now_ns);
        SellGate::Wait(format!(
            "{} BUY order(s) of the account work on {}: cancelled first, the SELL waits for \
             their rows (CRIT-4)",
            cancellable.len(),
            sell.instrument_id().as_str()
        ))
    }

    /// The account's `BUY`s that may still work at Toss under a known order
    /// id, as `(intent, order_id)`; a preemption, or a cancel still to be
    /// tried again, whose `BUY` no longer works is forgotten.
    fn working_buys(&mut self) -> Vec<(String, String)> {
        let working: Vec<(String, String)> = self
            .orders
            .iter()
            .filter(|(_, live)| live.side == Some(Side::Buy))
            .filter_map(|(intent, live)| {
                let order_id = live.order_id.as_ref()?;
                let works = self
                    .rows
                    .get(order_id)
                    .is_none_or(|row| row.status.is_working() != Some(false));
                works.then(|| (intent.clone(), order_id.clone()))
            })
            .collect();
        self.preempted
            .retain(|intent, _| working.iter().any(|(held, _)| held == intent));
        self.buy_cancel_retry
            .retain(|intent, _| working.iter().any(|(held, _)| held == intent));
        working
    }

    /// Cancels each of `working` — this venue's own cancel
    /// ([`TossLiveVenue::send_own_cancel`]); one already cancelled — by us or
    /// by execd's own cancel — is asked for its row again. Its `CANCELED` row
    /// restates the order in execd's book (`check_working`, a row that ended
    /// it with no cancel of execd's in flight).
    ///
    /// Safety audit #7 follow-up 1 (AGENTS §2): a cancel that does not take —
    /// Toss refused it at once or by its `CANCEL_REJECTED` row after taking
    /// it, it did not leave, it was rate limited, its answer was lost — is
    /// tried again for as long as the `BUY` works and is to be cancelled (a
    /// protective exit waiting on it presents it again on every send, the
    /// OFF, kill and drain sweeps on every poll), after a pause that doubles
    /// from [`BUY_CANCEL_RETRY_BASE_NS`] to [`BUY_CANCEL_RETRY_CAP_NS`]. A
    /// refusal Toss marks final ([`FINAL_CANCEL_REFUSALS`]) is not asked again:
    /// the order's row settles it, and only a row read after the refusal that
    /// still shows the `BUY` working resumes the tries.
    fn cancel_buys_once(&mut self, working: &[(String, String)], now_ns: i64) {
        for (intent, order_id) in working {
            // A cancel of ours Toss took and then refused: the BUY works on.
            if let Some(cancel_order_id) = self.preempted.get(intent)
                && self
                    .rows
                    .get(cancel_order_id)
                    .is_some_and(|row| row.status == TossOrderStatus::CancelRejected)
            {
                self.preempted.remove(intent);
                if self
                    .cancels
                    .get(intent)
                    .is_some_and(|episode| !episode.execd_asked)
                {
                    self.cancels.remove(intent);
                }
                self.miss_buy_cancel(intent, now_ns, 0);
            }
            if self.preempted.contains_key(intent) || self.cancels.contains_key(intent) {
                self.ask_order(order_id, now_ns);
                continue;
            }
            let retry = self
                .buy_cancel_retry
                .get(intent)
                .copied()
                .unwrap_or_default();
            if let Some(refused_at) = retry.final_at {
                let works_after = self.rows.get(order_id).is_some_and(|row| {
                    row.received_at_ns >= refused_at && row.status.is_working() != Some(false)
                });
                if !works_after {
                    self.ask_order(order_id, now_ns);
                    continue;
                }
                // Final in name only: the order works on after it.
                if let Some(held) = self.buy_cancel_retry.get_mut(intent) {
                    held.final_at = None;
                }
            }
            if now_ns < retry.next_ns {
                self.ask_order(order_id, now_ns);
                continue;
            }
            match self.send_own_cancel(intent, order_id, now_ns) {
                TossSend::Accepted(cancel_order_id) => {
                    self.preempted.insert(intent.clone(), cancel_order_id);
                }
                TossSend::Refused { code, .. }
                    if FINAL_CANCEL_REFUSALS.contains(&code.as_str()) =>
                {
                    self.buy_cancel_retry
                        .entry(intent.clone())
                        .or_default()
                        .final_at = Some(now_ns);
                }
                TossSend::RateLimited { retry_after_s } => {
                    let after = retry_after_s
                        .and_then(|s| i64::try_from(s).ok())
                        .map_or(0, |s| s.saturating_mul(1_000_000_000));
                    self.miss_buy_cancel(intent, now_ns, after);
                }
                TossSend::Refused { .. }
                | TossSend::NotSent { .. }
                | TossSend::Withdrawn { .. }
                | TossSend::Unknown { .. } => self.miss_buy_cancel(intent, now_ns, 0),
            }
            self.ask_order(order_id, now_ns);
        }
    }

    /// Counts a try of `intent`'s `BUY` cancel that did not take at `now_ns`:
    /// the next goes after the doubling backoff, or after `at_least_ns` when
    /// Toss asked for longer (a rate limit's `Retry-After`).
    fn miss_buy_cancel(&mut self, intent: &str, now_ns: i64, at_least_ns: i64) {
        let retry = self.buy_cancel_retry.entry(intent.to_string()).or_default();
        retry.misses = retry.misses.saturating_add(1);
        let doubled = BUY_CANCEL_RETRY_BASE_NS
            .saturating_mul(1_i64 << retry.misses.saturating_sub(1).min(5))
            .min(BUY_CANCEL_RETRY_CAP_NS);
        retry.next_ns = now_ns.saturating_add(doubled.max(at_least_ns));
    }

    /// G3 8th A-2, carry-over 5 (`[U]`): Toss answered a `BUY` `409
    /// opposite-pending-order-exists` on a symbol where no `SELL` of ours
    /// works but this venue's backup stop — a conditional `SELL` — may stand
    /// (its ledger holds a row for the symbol): the broker counts the
    /// conditional as a pending opposite order, and every buy of the symbol is
    /// then refused while it stands. Stated for an operator once per account,
    /// symbol and session ([`BACKUP_BLOCKS_BUY`], a notice that holds nothing);
    /// the `BUY` stays the broker's refusal and nothing else changes — whether
    /// live adds are declared off or the backup is lowered before a buy is
    /// 정민님's decision, once this first real refusal settles the `[U]`.
    /// A `409` beside a `SELL` of ours, or on a symbol with no backup, is not
    /// this.
    fn backup_blocks_buy(&mut self, order: &OrderIntent, now_ns: i64) {
        let instrument = order.instrument_id();
        let Ok(symbol) = self.symbol(instrument).map(str::to_string) else {
            return;
        };
        let Some(backup) = self.backups.get(&symbol) else {
            return;
        };
        let conditional = backup
            .conditional_id
            .clone()
            .unwrap_or_else(|| format!("(create {} unanswered)", backup.client_order_id));
        let state = backup.state.code();
        let sell_works = self.orders.iter().any(|(intent, live)| {
            intent != order.intent_id()
                && live.side == Some(Side::Sell)
                && live.instrument == *instrument
                && live.order_id.as_ref().is_none_or(|id| {
                    self.rows
                        .get(id)
                        .is_none_or(|row| row.status.is_working() != Some(false))
                })
        });
        if sell_works {
            return;
        }
        let session = stock_data::calendar::local_datetime(
            now_ns,
            stock_data::calendar::market_tz(self.config.market),
        )
        .date_naive();
        let key = format!("{BACKUP_BLOCKS_BUY}:{symbol}:{session}");
        // Once a session: the first refusal's line stands (a notice stated again under its key
        // would take the later one's place).
        if self.notices.iter().any(|(held, _)| *held == key) {
            return;
        }
        let line = format!(
            "{BACKUP_BLOCKS_BUY}: Toss refused the BUY {} of {} on {symbol} ({}) as \
             opposite-pending-order-exists while no SELL of ours works there and this venue's \
             backup stop {conditional} ({state}) stands - the conditional SELL counts as a \
             pending order at Toss [U, first seen], so no buy of {symbol} goes while it stands; \
             nothing was changed (the BUY is the broker's refusal) - the owner decides: no live \
             adds on Toss, or the backup lowered before a buy",
            order.intent_id(),
            self.config.account_id,
            session
        );
        self.notice(&key, line);
    }

    /// Safety audit #7 follow-up 1 (AGENTS §2): the system's protective exit
    /// withheld behind a `BUY` of the account for
    /// [`PROTECTIVE_BUY_CANCEL_OVERDUE_NS`] while that `BUY` still works at
    /// the broker — its cancel refused, unanswered or not yet ended — is put to
    /// an operator, once per `BUY` ([`PROTECTIVE_SELL_BLOCKED`], the venue's
    /// escalation): the tries go on with their backoff meanwhile.
    fn escalate_blocked_protective_sells(&mut self, now_ns: i64) {
        let overdue: Vec<(String, String, i64)> = self
            .sell_withheld
            .iter()
            .filter(|(_, held)| {
                held.protective
                    && now_ns.saturating_sub(held.since_ns) >= PROTECTIVE_BUY_CANCEL_OVERDUE_NS
            })
            .map(|(sell, held)| (sell.clone(), held.instrument.clone(), held.since_ns))
            .collect();
        if overdue.is_empty() {
            return;
        }
        let working = self.working_buys();
        for (sell, instrument, since) in overdue {
            for (buy, order_id) in &working {
                let on_symbol = self
                    .orders
                    .get(buy)
                    .is_some_and(|live| live.instrument.as_str() == instrument);
                if !on_symbol {
                    continue;
                }
                let misses = self
                    .buy_cancel_retry
                    .get(buy)
                    .map_or(0, |retry| retry.misses);
                let reason = format!(
                    "{PROTECTIVE_SELL_BLOCKED}: the protective SELL {sell} on {instrument} has \
                     waited {} s behind BUY {buy} (toss:{order_id}), still working at the broker \
                     - its cancel did not take ({misses} tr(ies) refused, unsent or lost, asked \
                     again every {} s at most); cancel the BUY at the broker",
                    now_ns.saturating_sub(since) / 1_000_000_000,
                    BUY_CANCEL_RETRY_CAP_NS / 1_000_000_000
                );
                self.escalate(buy, &reason);
            }
        }
    }

    /// Sends `cancelOrder` for `intent`'s order `order_id` of this venue's own
    /// accord — no record of execd's asked for it — and, once Toss accepts it,
    /// chains the cancel's new id to the intent and records the episode as
    /// this venue's (safety audit #7 F1): a cancel execd then asks for the same
    /// order adopts it ([`TossLiveVenue::cancel_once`]) instead of sending a
    /// second `cancelOrder`, and until one does the order's row restates its
    /// end ([`TossLiveVenue::check_working`]). Toss's answer, as it came.
    fn send_own_cancel(&mut self, intent: &str, order_id: &str, now_ns: i64) -> TossSend<String> {
        let answer = self.io.cancel(order_id, self.config.submit_wait);
        if let TossSend::Accepted(cancel_order_id) = &answer {
            self.by_order_id
                .insert(cancel_order_id.clone(), intent.to_string());
            self.cancels.insert(
                intent.to_string(),
                CancelEpisode {
                    cancel_order_id: Some(cancel_order_id.clone()),
                    since_ns: now_ns,
                    execd_asked: false,
                },
            );
        }
        answer
    }

    /// Forgets each cancel this venue sent of its own once it is settled
    /// (safety audit #7 F1): Toss refused it (the cancel's `CANCEL_REJECTED`
    /// row — the order works on, and its sender may try again), or the order
    /// has ended at Toss and execd's `book` holds it working no more (its row
    /// restated the end). One execd adopted is answered, and forgotten, by
    /// execd's cancel ([`TossLiveVenue::cancel_once`]).
    fn settle_own_cancels(&mut self, book: &[BookedOrder]) {
        let working: BTreeSet<&str> = book
            .iter()
            .filter(|booked| {
                booked.handoff.order.account_id() == self.config.account_id
                    && working_at_broker(booked.record.state())
            })
            .map(|booked| booked.handoff.order.intent_id())
            .collect();
        let (rows, orders) = (&self.rows, &self.orders);
        self.cancels.retain(|intent, episode| {
            if episode.execd_asked {
                return true;
            }
            let refused = episode
                .cancel_order_id
                .as_ref()
                .and_then(|id| rows.get(id))
                .is_some_and(|row| row.status == TossOrderStatus::CancelRejected);
            let ended = orders
                .get(intent)
                .and_then(|live| live.order_id.as_ref())
                .and_then(|id| rows.get(id))
                .is_some_and(|row| row.status.is_working() == Some(false));
            !(refused || (ended && !working.contains(intent.as_str())))
        });
    }

    /// Re-audit 6b: a `SELL` withheld behind the account's `BUY` cancels has
    /// no time limit here; past the chain's resend window
    /// (`service::durable::BROKER_RESEND_WINDOW_NS`) the chain settles its
    /// attempt `NOT_SENT` and never sends it again, so an operator is told —
    /// once, in the status file ([`PROTECTIVE_SELL_WITHHELD`]). The exit's new
    /// plan is the runtime's.
    fn note_withheld_sells(&mut self, now_ns: i64) {
        let window = crate::service::durable::BROKER_RESEND_WINDOW_NS;
        let past: Vec<(String, String, i64)> = self
            .sell_withheld
            .iter()
            .filter(|(_, held)| now_ns.saturating_sub(held.since_ns) > window)
            .map(|(intent, held)| (intent.clone(), held.instrument.clone(), held.since_ns))
            .collect();
        for (intent, instrument, since) in past {
            self.sell_withheld.remove(&intent);
            self.notice(
                &format!("{PROTECTIVE_SELL_WITHHELD}:{intent}"),
                format!(
                    "{PROTECTIVE_SELL_WITHHELD}: SELL {intent} on {instrument} was withheld {} s \
                     behind the account's BUY cancels - past the chain's {} s resend window it \
                     settles NOT_SENT and the runtime plans the exit again; check the broker's \
                     BUYs on the symbol",
                    now_ns.saturating_sub(since) / 1_000_000_000,
                    window / 1_000_000_000
                ),
            );
        }
    }

    /// Safety audit #6 MED-2, #7 F3: a person's take-profit touch order is
    /// leased to management's progress ([`TP_LEASE_NS`]), renewed only by a
    /// newly steered tick of the runtime's ([`TossLiveVenue::note_runtime_renewal`]).
    /// Once no renewal came for longer than the lease — the link down, the
    /// runtime's ticks refused, its frames held in a full outbox, its loop
    /// stalled — each touch order of the account still working at Toss is
    /// cancelled here — once, this venue's own cancel
    /// ([`TossLiveVenue::send_own_cancel`]: a cancel the runtime then asks for
    /// adopts it); a cancel that does not take is tried again every
    /// [`RESEND_PACE_NS`] — and an operator is told ([`TP_LEASE_EXPIRED`]). Its
    /// row then restates it in execd's book as it is (`check_working`, a row
    /// that ended the order with no cancel of execd's in flight), the backup stop
    /// takes its shares back at the next sync, and once management steers
    /// again it watches the line and sends it again on the next touch.
    /// A draining venue (lead 2026-10-15) does the same at once, whatever the
    /// lease: the stack is leaving and nobody will watch the line — no notice
    /// then, the drain's own line says it. Each symbol whose touch order a
    /// cancel of ours ended — while draining, whoever cancelled it — waits, as
    /// `tp_restore`, for a sync to place its backup stop again
    /// ([`LiveVenueStatus::backup_restore_pending`]).
    ///
    /// A touch order is a `SELL` whose intent is the decision's own spelling
    /// `pm:<lot>:HUMAN_TP:<ns>` (`composition::manage::is_take_profit_intent`)
    /// of a person's plan ([`OrderOrigin::Human`]), working under a known Toss
    /// order id with no cancel of execd's or ours in flight. No other `SELL` is
    /// ever cancelled here — not a protective one, not a person's `REDUCE` /
    /// `EXIT`. Execd's `book` of the account has the last word on an order it
    /// holds: one in `PENDING_CANCEL` (the runtime's own cancel, execd's to
    /// send), one sealed, or one whose plan is not a reduce is left alone.
    fn expire_tp_leases(&mut self, book: &[BookedOrder], now_ns: i64) {
        // A lease cancel whose order ended is done — its symbol's backup stop
        // is to be placed again; one Toss refused (the order filled first, or
        // works on) may be tried again, paced.
        let (rows, orders, symbols) = (&self.rows, &self.orders, &self.symbols);
        let ended = |intent: &str| {
            orders
                .get(intent)
                .and_then(|live| live.order_id.as_ref())
                .and_then(|id| rows.get(id))
                .is_some_and(|row| row.status.is_working() == Some(false))
        };
        let symbol_of = |intent: &str| {
            orders
                .get(intent)
                .and_then(|live| symbols.get(live.instrument.as_str()))
                .map(|symbol| symbol.symbol().to_string())
        };
        let mut restore = Vec::new();
        self.tp_leased.retain(|intent, cancel_order_id| {
            if ended(intent.as_str()) {
                restore.extend(symbol_of(intent.as_str()));
                return false;
            }
            !rows
                .get(cancel_order_id.as_str())
                .is_some_and(|row| row.status == TossOrderStatus::CancelRejected)
        });
        self.tp_lease_tried
            .retain(|intent, _| !ended(intent.as_str()));
        // While draining, every touch order that works is followed to its end,
        // whoever cancels it (execd's own cancel the runtime asked for too):
        // its symbol's backup stop is then to stand again before the lease
        // goes.
        let draining = self.draining;
        if draining {
            for (intent, live) in orders {
                if live.side == Some(Side::Sell)
                    && live.order_id.is_some()
                    && crate::composition::manage::is_take_profit_intent(intent)
                    && self.origins.get(intent) == Some(&OrderOrigin::Human)
                    && !ended(intent.as_str())
                    && let Some(symbol) = symbol_of(intent.as_str())
                {
                    self.drain_touch.insert(intent.clone(), symbol);
                }
            }
        }
        self.drain_touch.retain(|intent, symbol| {
            if ended(intent.as_str()) {
                restore.push(symbol.clone());
                return false;
            }
            true
        });
        for symbol in restore {
            self.tp_restore.entry(symbol).or_insert(now_ns);
        }
        let quiet_ns = self
            .lease_renewed_ns
            .map(|renewed| now_ns.saturating_sub(renewed));
        if !(draining || quiet_ns.is_some_and(|quiet| quiet > TP_LEASE_NS))
            || self.io.order_capable().is_err()
        {
            return;
        }
        let booked: BTreeMap<&str, &BookedOrder> = book
            .iter()
            .filter(|booked| booked.handoff.order.account_id() == self.config.account_id)
            .map(|booked| (booked.handoff.order.intent_id(), booked))
            .collect();
        let due: Vec<(String, String, String)> = self
            .orders
            .iter()
            .filter(|(intent, live)| {
                live.side == Some(Side::Sell)
                    && crate::composition::manage::is_take_profit_intent(intent)
                    && self.origins.get(*intent) == Some(&OrderOrigin::Human)
                    && !self.tp_leased.contains_key(*intent)
                    && !self.cancels.contains_key(*intent)
                    && !self.cancel_unproven.contains_key(*intent)
                    && booked.get(intent.as_str()).is_none_or(|booked| {
                        booked.handoff.plan.purpose == Purpose::Reduce
                            && matches!(
                                booked.record.state(),
                                OrderState::Submitted | OrderState::Ack | OrderState::Partial
                            )
                    })
            })
            .filter_map(|(intent, live)| {
                let order_id = live.order_id.as_ref()?;
                let works = self
                    .rows
                    .get(order_id)
                    .is_none_or(|row| row.status.is_working() != Some(false));
                works.then(|| {
                    (
                        intent.clone(),
                        order_id.clone(),
                        live.instrument.as_str().to_string(),
                    )
                })
            })
            .collect();
        for (intent, order_id, instrument) in due {
            let paced = self
                .tp_lease_tried
                .get(&intent)
                .is_some_and(|at| now_ns.saturating_sub(*at) < RESEND_PACE_NS);
            if paced {
                self.ask_order(&order_id, now_ns);
                continue;
            }
            self.tp_lease_tried.insert(intent.clone(), now_ns);
            if let TossSend::Accepted(cancel_order_id) =
                self.send_own_cancel(&intent, &order_id, now_ns)
            {
                self.tp_leased.insert(intent.clone(), cancel_order_id);
                if !draining {
                    self.notice(
                        &format!("{TP_LEASE_EXPIRED}:{intent}"),
                        format!(
                            "{TP_LEASE_EXPIRED}: the take-profit touch order {intent} \
                             (toss:{order_id}) on {instrument} was cancelled - the runtime has \
                             not renewed its lease for {} s, past its {} s lease (no tick of \
                             management's steered: its link down, its ticks refused or its \
                             frames held), so nobody steers its line; the backup stop takes its \
                             shares back at the next sync, and management sends it again on the \
                             next touch once it steers again",
                            quiet_ns.unwrap_or(0) / 1_000_000_000,
                            TP_LEASE_NS / 1_000_000_000
                        ),
                    );
                }
            }
            self.ask_order(&order_id, now_ns);
        }
    }

    /// Safety audit MED: an account read OFF (`LIVE_DISABLE`, or an ON given
    /// for another declaration) keeps no working new risk — its working
    /// `BUY`s are cancelled, once each. Its `SELL`s (protection) are never
    /// touched, and an approval that does not read cancels nothing (new risk
    /// is refused at check 5 meanwhile). Returns how many are being cancelled.
    fn withdraw_new_risk_when_off(&mut self, now_ns: i64) -> usize {
        let read = self
            .approval
            .approval(&self.config.account_id, BrokerVenue::Toss);
        if !matches!(read, LiveApprovalRead::Off { .. }) {
            return 0;
        }
        self.withdraw_new_risk(now_ns)
    }

    /// Safety audit 3 MED-3: a kill that covers the account keeps no working
    /// new risk at the broker, as an OFF does ([`Self::withdraw_new_risk_when_off`]).
    /// Each working `BUY` is read against the kill as the kill reader scopes
    /// it — the account's own switch, or one scoped to the `BUY`'s strategy
    /// (its booked plan's, when `book` holds it) or instrument
    /// ([`KillSource::kill_scoped`], what the re-ask gate and preflight read)
    /// — and each one engaged is cancelled, once each and paced as the OFF
    /// sweep. Its `SELL`s and the backup conditionals are never touched, and
    /// a switch that does not read cancels nothing (`kill_source.rs`: an
    /// unreadable switch is not a kill; new risk is held at preflight
    /// meanwhile). Returns how many are being cancelled.
    fn withdraw_new_risk_when_killed(&mut self, book: &[BookedOrder], now_ns: i64) -> usize {
        let working = self.working_buys();
        if working.is_empty() {
            return 0;
        }
        let strategies: BTreeMap<&str, &str> = book
            .iter()
            .filter(|booked| booked.handoff.order.account_id() == self.config.account_id)
            .filter_map(|booked| {
                let strategy = booked.handoff.plan.intents.first()?.strategy_id().as_str();
                Some((booked.handoff.order.intent_id(), strategy))
            })
            .collect();
        let killed: Vec<(String, String)> = working
            .into_iter()
            .filter(|(intent, _)| {
                let Some(live) = self.orders.get(intent) else {
                    return false;
                };
                self.kills.kill_scoped(
                    &self.config.account_id,
                    strategies.get(intent.as_str()).copied(),
                    live.instrument.as_str(),
                ) == KillRead::Engaged
            })
            .collect();
        self.cancel_buys_once(&killed, now_ns);
        killed.len()
    }

    /// Cancels every working `BUY` of the account once each (paced): an OFF
    /// account's, or every one while the live execd drains (re-audit 4).
    /// Returns how many are being cancelled.
    fn withdraw_new_risk(&mut self, now_ns: i64) -> usize {
        let working = self.working_buys();
        self.cancel_buys_once(&working, now_ns);
        working.len()
    }

    /// The live execd drains (re-audit 4): from the next poll every working
    /// `BUY` of the account is cancelled first — a stop that ends the task
    /// before they end would leave them working while nothing watches them —
    /// and so is every take-profit touch order (safety audit #6 MED-2, lead
    /// 2026-10-15): left working, it would keep the lot's backup stop reduced
    /// while nothing watches its line. Its other `SELL`s (protection, a
    /// person's `REDUCE` / `EXIT`) are never touched.
    pub fn begin_drain(&mut self) {
        self.draining = true;
    }

    /// Whether [`TossLiveVenue::begin_drain`] was called.
    pub const fn draining(&self) -> bool {
        self.draining
    }

    /// The account's take-profit touch orders in `book` that may still work
    /// at the broker ([`LiveWorkingTouchOrder`]): a `SELL` of a person's plan
    /// whose intent is `pm:<lot>:HUMAN_TP:<ns>`, the orders the lease and the
    /// drain cancel.
    fn working_touch_orders_of(&self, book: &[BookedOrder]) -> Vec<LiveWorkingTouchOrder> {
        book.iter()
            .filter(|booked| {
                let order = &booked.handoff.order;
                order.account_id() == self.config.account_id
                    && order.side() == Side::Sell
                    && crate::composition::manage::is_take_profit_intent(order.intent_id())
                    && self.origins.get(order.intent_id()) == Some(&OrderOrigin::Human)
                    && (working_at_broker(booked.record.state())
                        || booked.record.state() == OrderState::UnknownRecovery)
            })
            .map(|booked| {
                let intent = booked.handoff.order.intent_id();
                LiveWorkingTouchOrder {
                    intent_id: intent.to_string(),
                    order_id: booked.record.order_id().map(|id| id.as_str().to_string()),
                    state: booked.record.state().code(),
                    cancel_sent: booked.record.state() == OrderState::PendingCancel
                        || self.tp_leased.contains_key(intent)
                        || self.cancels.contains_key(intent),
                }
            })
            .collect()
    }

    /// The account's `BUY`s in `book` that may still work at the broker
    /// ([`LiveWorkingBuy`]).
    fn working_buys_of(&self, book: &[BookedOrder]) -> Vec<LiveWorkingBuy> {
        book.iter()
            .filter(|booked| {
                let order = &booked.handoff.order;
                order.account_id() == self.config.account_id
                    && order.side() == Side::Buy
                    && (working_at_broker(booked.record.state())
                        || booked.record.state() == OrderState::UnknownRecovery)
            })
            .map(|booked| {
                let intent = booked.handoff.order.intent_id();
                LiveWorkingBuy {
                    intent_id: intent.to_string(),
                    order_id: booked.record.order_id().map(|id| id.as_str().to_string()),
                    state: booked.record.state().code(),
                    cancel_sent: booked.record.state() == OrderState::PendingCancel
                        || self.preempted.contains_key(intent)
                        || self.cancels.contains_key(intent),
                }
            })
            .collect()
    }

    /// One cancel try: the first sends `cancelOrder` (the answer is the new
    /// order id, chained to the original); later tries answer from the rows —
    /// the original's (or the cancel's) `CANCELED` row confirms the remainder,
    /// a `CANCEL_REJECTED` record refuses it, a step of fills first is handed
    /// out before the confirmation.
    fn cancel_once(&mut self, record: &OrderRecord, now_ns: i64) -> BrokerCancelOutcome {
        let intent_id = record.intent().intent_id().to_string();
        let Some(original) = record
            .order_id()
            .and_then(|id| toss_order_id(id.as_str()))
            .map(str::to_string)
            .or_else(|| self.orders.get(&intent_id).and_then(|o| o.order_id.clone()))
        else {
            return BrokerCancelOutcome::NotSent {
                reason: "the venue does not know the order's Toss id".to_string(),
            };
        };
        // Safety audit #7 F1: a cancel this venue sent of its own (a
        // take-profit lease, the drain, a `BUY` withdrawn) is adopted by
        // execd's — answered from its rows like execd's own, never sent twice.
        if let Some(episode) = self.cancels.get_mut(&intent_id) {
            episode.execd_asked = true;
        }
        if let Some(episode) = self.cancels.get(&intent_id).cloned() {
            let cancel_row = episode
                .cancel_order_id
                .as_ref()
                .and_then(|id| self.rows.get(id))
                .cloned();
            // An adopted cancel names no record of its own: a refusal shows as
            // the original back at work in a row read after the adoption.
            let refused_adopted = episode.cancel_order_id.is_none()
                && self.rows.get(&original).is_some_and(|row| {
                    row.received_at_ns >= episode.since_ns
                        && matches!(
                            row.status,
                            TossOrderStatus::Pending | TossOrderStatus::PartialFilled
                        )
                });
            if refused_adopted
                || cancel_row
                    .as_ref()
                    .is_some_and(|row| row.status == TossOrderStatus::CancelRejected)
            {
                self.cancels.remove(&intent_id);
                return BrokerCancelOutcome::Answered(vec![OrderEvent::CancelRejected]);
            }
            let sealed = [Some(original.as_str()), episode.cancel_order_id.as_deref()]
                .into_iter()
                .flatten()
                .filter_map(|id| self.rows.get(id).cloned())
                .find(|row| row.status == TossOrderStatus::Canceled);
            let Some(row) = sealed else {
                self.ask_order(&original, now_ns);
                return BrokerCancelOutcome::Answered(Vec::new());
            };
            let scale = record
                .intent()
                .limit_price()
                .map(|price| price.scale())
                .or_else(|| record.filled_notional().map(|notional| notional.scale()))
                .unwrap_or(match self.config.market {
                    MarketId::Kr => 0,
                    MarketId::Us => 4,
                });
            let mut events = Vec::new();
            let mut remaining = record.remaining();
            match fill_step(record, &row, scale) {
                FillStep::Nothing => {}
                FillStep::Fill {
                    fill_id,
                    qty,
                    price,
                } => {
                    let (Ok(id), Ok(fee)) = (
                        FillId::new(fill_id),
                        self.fill_fee(record.intent().side(), price, qty),
                    ) else {
                        self.cancels.remove(&intent_id);
                        return BrokerCancelOutcome::Ambiguous {
                            reason: "fills raced the cancel and cannot be stated".to_string(),
                        };
                    };
                    remaining = Qty::new(remaining.raw() - qty.raw(), remaining.scale())
                        .unwrap_or(remaining);
                    events.push(OrderEvent::Fill {
                        fill_id: id,
                        qty,
                        price,
                        fee,
                    });
                }
                FillStep::Inexact(_) => {
                    self.cancels.remove(&intent_id);
                    return BrokerCancelOutcome::Ambiguous {
                        reason: "fills raced the cancel and their step is not exact".to_string(),
                    };
                }
            }
            self.cancels.remove(&intent_id);
            if remaining.raw() > 0 {
                events.push(OrderEvent::CancelAck {
                    cancelled_qty: remaining,
                });
            }
            return BrokerCancelOutcome::Answered(events);
        }
        if record.remaining().raw() <= 0 {
            return BrokerCancelOutcome::Answered(Vec::new());
        }
        // LOW (c): execd was in PENDING_CANCEL when this venue was seated —
        // whether that cancel left before the restart is not known here, and
        // a second cancelOrder is never sent on a guess. The original's row,
        // read after now, decides: `PENDING_CANCEL` or `CANCELED` — it left
        // (adopted; its end read from the rows); still at work — it did not,
        // and it is sent.
        if let Some(asked) = self.cancel_unproven.get(&intent_id).copied() {
            let Some(asked) = asked else {
                self.cancel_unproven.insert(intent_id.clone(), Some(now_ns));
                self.ask_order(&original, now_ns);
                return BrokerCancelOutcome::Answered(Vec::new());
            };
            match self
                .rows
                .get(&original)
                .filter(|row| row.received_at_ns >= asked)
                .map(|row| row.status.clone())
            {
                None => {
                    self.ask_order(&original, now_ns);
                    return BrokerCancelOutcome::Answered(Vec::new());
                }
                Some(TossOrderStatus::PendingCancel | TossOrderStatus::Canceled) => {
                    self.cancel_unproven.remove(&intent_id);
                    self.cancels.insert(
                        intent_id.clone(),
                        CancelEpisode {
                            cancel_order_id: None,
                            since_ns: now_ns,
                            execd_asked: true,
                        },
                    );
                    return self.cancel_once(record, now_ns);
                }
                Some(_) => {
                    self.cancel_unproven.remove(&intent_id);
                }
            }
        }
        if let Err(reason) = self.io.order_capable() {
            return BrokerCancelOutcome::NotSent { reason };
        }
        if let Some(order) = self.orders.get(&intent_id) {
            self.activity
                .insert(order.instrument.as_str().to_string(), now_ns);
        }
        match self.io.cancel(&original, self.config.submit_wait) {
            TossSend::Accepted(cancel_order_id) => {
                self.by_order_id
                    .insert(cancel_order_id.clone(), intent_id.clone());
                self.cancels.insert(
                    intent_id,
                    CancelEpisode {
                        cancel_order_id: Some(cancel_order_id),
                        since_ns: now_ns,
                        execd_asked: true,
                    },
                );
                self.ask_order(&original, now_ns);
                BrokerCancelOutcome::Answered(Vec::new())
            }
            TossSend::Unknown { stage } => BrokerCancelOutcome::Ambiguous {
                reason: format!("the cancel's answer was lost ({stage})"),
            },
            TossSend::NotSent { .. }
            | TossSend::Withdrawn { .. }
            | TossSend::RateLimited { .. } => BrokerCancelOutcome::NotSent {
                reason: "the cancel request did not leave".to_string(),
            },
            // The broker refused the cancel: the order still works (or it
            // already filled — its row says), and another attempt is the
            // runner's decision.
            TossSend::Refused { .. } => {
                BrokerCancelOutcome::Answered(vec![OrderEvent::CancelRejected])
            }
        }
    }
}

// ───────────────────────────────────────────────────────────── preflight view

/// What preflight observes for a live order: the market from the Shadow tape
/// of the account's market (`ShadowExecutionAdapter::market_inputs` — the live
/// account's own kill switch), the account from the live venue
/// ([`TossLiveVenue::account_snapshot`]) and the broker's order capability. It
/// answers `preflight` only: a live order is never priced, simulated or
/// cancelled through [`ExecutionAdapter`]. The paper venue's view
/// (`kis_venue::PaperPreflight`) is KRX-only and stays as it is.
pub struct LivePreflight<'a> {
    tape: &'a ShadowExecutionAdapter,
    account: AccountObservation,
    order_capability: bool,
    lot_size: i64,
}

impl<'a> LivePreflight<'a> {
    /// The view for one drive.
    pub fn new(
        tape: &'a ShadowExecutionAdapter,
        account: AccountObservation,
        order_capability: bool,
        lot_size: i64,
    ) -> LivePreflight<'a> {
        LivePreflight {
            tape,
            account,
            order_capability,
            lot_size,
        }
    }
}

impl ExecutionAdapter for LivePreflight<'_> {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> Result<PreflightInput, String> {
        if handoff.account().market() != self.tape.market() {
            return Err(format!(
                "a {} live order is priced on the {} tape only",
                handoff.account().market().code(),
                self.tape.market().code()
            ));
        }
        let inputs = self.tape.market_inputs(
            handoff.order.instrument_id(),
            handoff.order.account_id(),
            handoff
                .plan
                .intents
                .first()
                .map(|intent| intent.strategy_id().as_str()),
            handoff.order.side() == Side::Buy,
            handoff.order.session(),
            // A live order goes in the session it is for: no pre-open send (FIX-1021 A3 is the
            // Shadow and paper accounts' — live is the owner's approval, AGENTS §2).
            false,
            // O-30: an order that adds no risk on a name with no tape point yet is judged on
            // its newest book, a protective exit with none on a `MISSING` market; new live risk
            // still waits for the tape.
            if handoff.plan.purpose.is_new_risk() {
                super::shadow_adapter::Unpointed::Refuse
            } else {
                super::shadow_adapter::Unpointed::for_broker(handoff.plan.purpose)
            },
            now_ns,
        )?;
        let broker = BrokerSnapshot::new(
            self.account.truth(),
            inputs.session_open,
            self.order_capability,
            inputs.instrument_status,
            self.lot_size,
            inputs.at_ns,
        )
        .map_err(|deny| deny.to_string())?;
        Ok(PreflightInput {
            broker,
            market: inputs.market,
            quote: inputs.quote,
            account: self.account.snapshot().clone(),
        })
    }

    fn build_payload(&mut self, _order: &OrderIntent) -> Result<Value, String> {
        Err("the live preflight view builds no payload; the broker adapter does".to_string())
    }

    fn simulate(&mut self, _order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        Err("a live order is never simulated".to_string())
    }

    fn cancel(&mut self, _order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        Err("a live order is cancelled through its broker adapter".to_string())
    }
}

#[cfg(test)]
mod tests;
