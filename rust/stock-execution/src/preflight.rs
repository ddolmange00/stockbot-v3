//! `preflight` — the last gate an order passes inside the engine
//! (`plan/impl/IMP-40-LIFECYCLE.md` §10, §17).
//!
//! # What this module is
//!
//! [`preflight`] answers one question: *may this intent be handed to the
//! submit path, and to which route?* It is a pure function — no clock, no
//! filesystem, no network, no broker client (`IMP-CODE-RULES` §4). Wall-clock
//! time arrives as [`PreflightClock`], exactly as it does for the position
//! reducer.
//!
//! It does **not** re-score the strategy (IMP-40 §10 "전략 score를 다시 계산하지
//! 않는다"), does not size the order and does not repair its input.
//!
//! # Fail-closed
//!
//! `.claude/rules/security.md` and `ARCHITECTURE.md` describe the four-layer
//! order defence: the three-way live gate, the kill switch, the single risk
//! choke point and the single submit site. Preflight carries that spirit into
//! one rule: **an unknown value is a deny, never a pass.** A `None` quote where
//! one is required, a [`Quality`] that is not `HEALTHY`, an
//! [`InstrumentStatus::Unknown`], an arithmetic overflow and a timestamp that
//! runs backwards all produce a [`PreflightDeny`]. Where a protective exit is
//! let past one of those conditions it is never silent: its permit carries
//! [`Warn::ProtectiveOverride`]; an order that only reduces a holding, let past a
//! `STALE` market lane (check 8), carries [`Warn::MarketStaleRiskReducingOnly`].
//! Nothing is rounded, clamped or defaulted on
//! the way through: a limit price off the tick grid is refused rather than
//! snapped, because a silently snapped price is an order the strategy never
//! asked for.
//!
//! # Check order
//!
//! The thirteen checks of IMP-40 §10 run in the fixed order of [`CheckId::ALL`]
//! and the **first** failure returns. The order is part of the contract: when
//! two conditions fail at once the reported [`DenyReason`] is the one belonging
//! to the earlier check, so a deny is reproducible from a fixture. Kill is
//! first because a kill is the one refusal that must not depend on any other
//! snapshot being readable.
//!
//! | # | [`CheckId`] | refuses |
//! |---|---|---|
//! | 1 | `KILL` | new risk while the kill switch is engaged (§17) |
//! | 2 | `ACCOUNT_TRUTH` | a snapshot for another account (always), or an order adding risk while the account truth (its broker reads, FIX-1025 D2) is neither `HEALTHY` nor `DEGRADED` — every sell passes (`BROKER_READ_STALE`); `DEGRADED` (a venue condition other than its reads) passes, warned `BROKER_ACCOUNT_DEGRADED` |
//! | 3 | `POSITION_TRUTH` | an order on an instrument whose ownership blocks new risk, and **every** order — protective exits included — when there is no position truth at all (§18, `STRATEGY.md` §14) |
//! | 4 | `RECONCILE_STATE` | an order on an instrument whose open orders are not reconciled (`STRATEGY.md` §14 "UNKNOWN 에서 재발사 금지"), or whose broker truth is past its age ([`PositionTruth::stale`], `TRUTH_STALE`) — the protection fallback excepted |
//! | 5 | `MODE_APPROVAL` | a live mode without approval evidence for its account (an order adding no risk on a held live lot excepted); a `PAPER` intent without a paper-venue authority for its account |
//! | 6 | `SESSION_CAPABILITY` | a closed session or a broker that cannot take orders |
//! | 7 | `INSTRUMENT_STATUS` | a halted instrument, or one whose status is unknown |
//! | 8 | `MARKET_FRESHNESS` | unusable market quality — a `STALE` one only for an order that does not just reduce a holding ([`PreflightIntent::reduces_holding`], which passes warned) — and the §17 stale tiers; never a resting new-risk `LIMIT` ([`PreflightIntent::is_resting_new_risk`]) |
//! | 9 | `QTY_POSITIVE` | a zero or negative quantity |
//! | 10 | `TICK_LOT` | a quantity off the lot grid, a price off the tick grid, a `LIMIT` outside the session's daily price limits when they are known ([`PriceBand`]) — never a protective exit |
//! | 11 | `BUYING_POWER` | a buy larger than uncommitted cash |
//! | 12 | `POSITION_REVISION` | an intent built on a superseded revision of a lot it names (of the account, when it names none) |
//! | 13 | `QUOTE_FRESHNESS` | a missing, stale or unhealthy quote where one is required — except under a protective `SELL` of either order type, which passes carrying the quote's state, and a resting new-risk `LIMIT`, which reads no quote |
//!
//! FIX-1021 §2-4 (정민님 2026-10-21 "주문넣는데 뭔 개지랄을 다 떨어"): a buy `LIMIT` — an entry
//! placed ahead at its line, a planned add — rests at its own price and fills only at or under
//! it, so the market's and the quote's age say nothing about where it may trade: checks 8 and 13
//! do not judge it. Every check of the order's safety — the kill, the account and its broker
//! truth's state and age, the mode, the session, a halt, the grids and the band, the cash, the
//! revision — still does.
//!
//! Checks 3 and 4 sit next to check 2 because all three ask the same question —
//! *is our picture of this account and this position true enough to trade on?*
//! Where the picture is merely **degraded** — account truth not `HEALTHY`, a
//! blocked but classified ownership, an unreconciled open order — the
//! protection fallback passes carrying [`Warn::ProtectiveOverride`]. Where the
//! picture is **absent** — no [`PositionTruth`] at all — nothing passes: a
//! protective SELL routed before ownership is classified can liquidate a
//! holding the bot never opened, which is the one thing §18 quarantines
//! (`GPT-AUTO-CHECK-8c-0006` P0-2).
//!
//! # Vocabulary
//!
//! Nothing here re-declares shared vocabulary. [`ExecutionMode`], [`Quality`],
//! [`MarketId`], [`InstrumentId`] and the [`Price`]/[`Qty`]/[`Money`] integers
//! come from `stock-domain`; [`Side`], [`Purpose`] and [`KillState`] come from
//! `stock-position`; [`LotId`] is [`crate::lot`]'s identifier, carried as an
//! identity only; tick alignment is `stock_data::tick::is_tick_aligned`, so
//! the KRX 호가가격단위 table is not restated. Transport types
//! (`ipc_domain::*V1`) are not used (`IMP-CODE-RULES` §1).
//!
//! Four types here are deliberately *views* rather than the real thing:
//! [`PreflightIntent`] (of the execution `OrderIntent`), [`PreflightQuote`] (of
//! `stock_provider::CanonicalQuote`), [`PreflightOrderKind`] and
//! [`PositionTruth`] (of [`crate::reconcile::OwnershipReport`] and the
//! [`ReconcileState`] of this instrument's open orders). Preflight needs only
//! the fields it checks, and taking a narrow view keeps this module compilable
//! without depending on the module that owns the full type — which is why
//! [`PositionTruth::from_ownership`] lives in [`crate::bridge`] with the other
//! adapters and not here: this module reads `stock-domain`'s [`ReconcileState`]
//! vocabulary, never [`crate::reconcile`]'s report.

use stock_data::tick::is_tick_aligned;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::reconcile::ReconcileState;
use stock_position::{KillState, Purpose, Side};

use crate::lot::LotId;

// ───────────────────────────────────────────────────────────── vocabulary

/// Declares a contract enum: stable `code()`, `Display`, `ALL` in declaration
/// order and serde that round-trips through `code()`.
///
/// `stock-domain` and `stock-position` each keep their own crate-private copy
/// of this macro. This is a third copy of the *macro*, not a third copy of any
/// enum: every enum it declares below is this module's own.
macro_rules! code_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, ::serde::Serialize)]
        pub enum $name {
            $(
                $(#[$vmeta])*
                #[serde(rename = $code)]
                $variant
            ),+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; [$($code),+].len()] = [ $( $name::$variant ),+ ];

            /// Stable contract string shared by logs, goldens and reports.
            pub const fn code(self) -> &'static str {
                match self {
                    $( $name::$variant => $code ),+
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.code())
            }
        }
    };
}

code_enum! {
    /// The thirteen checks of IMP-40 §10, in execution order.
    ///
    /// `ALL` **is** the order: [`preflight`] walks it top to bottom and the
    /// permit returns it as the evidence of what was actually checked.
    pub enum CheckId {
        /// Kill switch (§17).
        Kill => "KILL",
        /// Account snapshot identity and broker account truth.
        AccountTruth => "ACCOUNT_TRUTH",
        /// Ownership of this instrument's holding (§18), and the presence of
        /// any position truth at all.
        PositionTruth => "POSITION_TRUTH",
        /// Reconciliation state of this instrument's open orders.
        ReconcileState => "RECONCILE_STATE",
        /// Execution mode crossed with approval evidence.
        ModeApproval => "MODE_APPROVAL",
        /// Session open and broker order capability.
        SessionCapability => "SESSION_CAPABILITY",
        /// Instrument tradability.
        InstrumentStatus => "INSTRUMENT_STATUS",
        /// Market data quality and the stale tiers.
        MarketFreshness => "MARKET_FRESHNESS",
        /// Quantity strictly positive.
        QtyPositive => "QTY_POSITIVE",
        /// Lot grid and tick grid.
        TickLot => "TICK_LOT",
        /// Uncommitted cash covers the buy.
        BuyingPower => "BUYING_POWER",
        /// Intent built on the current position revision.
        PositionRevision => "POSITION_REVISION",
        /// Quote present, fresh and healthy where required.
        QuoteFreshness => "QUOTE_FRESHNESS",
    }
}

/// How many checks a permit is evidence of.
pub const CHECK_COUNT: usize = CheckId::ALL.len();

code_enum! {
    /// Why an intent was refused. Enumerated in full so a deny can never be a
    /// free-text string that nothing can match on.
    pub enum DenyReason {
        /// The intent itself is malformed (blank id, contradictory fields).
        /// Raised by [`PreflightIntent::new`], before any check runs.
        MalformedIntent => "MALFORMED_INTENT",
        /// A snapshot is malformed (non-positive lot, crossed quote, thresholds
        /// out of order). Raised by the snapshot constructors.
        MalformedSnapshot => "MALFORMED_SNAPSHOT",
        /// Kill engaged and the order would add risk.
        KillEngaged => "KILL_ENGAGED",
        /// The capital snapshot names another account or market.
        AccountSnapshotMismatch => "ACCOUNT_SNAPSHOT_MISMATCH",
        /// The account's broker reads (balance and open orders) are not fresh —
        /// the broker account truth is not `HEALTHY` — and the order adds risk
        /// (FIX-1025 D2: the one rule that stops new entries; every sell passes).
        BrokerReadStale => "BROKER_READ_STALE",
        /// The instrument's holding is not ours to trade: an external orphan
        /// (`IMP-40` §18) or a holding whose quantity could not be reconciled
        /// (`STRATEGY.md` §14 `UNKNOWN_RECONCILED`).
        OwnershipBlocked => "OWNERSHIP_BLOCKED",
        /// No [`PositionTruth`] was supplied, so ownership was never
        /// classified. Refuses every broker order, the protection fallback
        /// included, and escalates (`GPT-AUTO-CHECK-8c-0006` P0-2).
        PositionTruthMissing => "POSITION_TRUTH_MISSING",
        /// This instrument's open orders are not reconciled
        /// (`STRATEGY.md` §14 "UNKNOWN 에서 재발사 금지").
        ReconcilePending => "RECONCILE_PENDING",
        /// The instrument's broker truth is past the age that admits new risk, or there is
        /// none ([`PositionTruth::stale`]): every order but the protection fallback.
        TruthStale => "TRUTH_STALE",
        /// A live execution mode without complete approval evidence.
        ApprovalMissing => "APPROVAL_MISSING",
        /// A `PAPER` intent without a complete [`PaperVenueAuthority`] for its
        /// own account. Live [`ApprovalEvidence`] does not stand in for it.
        PaperAuthorityMissing => "PAPER_AUTHORITY_MISSING",
        /// The trading session is not open.
        SessionClosed => "SESSION_CLOSED",
        /// The broker cannot accept orders right now.
        OrderCapabilityDown => "ORDER_CAPABILITY_DOWN",
        /// The instrument is halted.
        InstrumentHalted => "INSTRUMENT_HALTED",
        /// The instrument's tradability is unknown.
        InstrumentStatusUnknown => "INSTRUMENT_STATUS_UNKNOWN",
        /// A timestamp is in the future relative to [`PreflightClock`].
        ClockOrderViolation => "CLOCK_ORDER_VIOLATION",
        /// Market data quality is not usable for this purpose.
        MarketQualityNotHealthy => "MARKET_QUALITY_NOT_HEALTHY",
        /// Market data is stale past the tier this purpose is allowed.
        MarketStale => "MARKET_STALE",
        /// Quantity is zero or negative.
        QtyNotPositive => "QTY_NOT_POSITIVE",
        /// Quantity is fractional or off the lot grid.
        QtyNotLotAligned => "QTY_NOT_LOT_ALIGNED",
        /// A limit order carries no limit price.
        LimitPriceMissing => "LIMIT_PRICE_MISSING",
        /// A market order carries a limit price.
        LimitPriceUnexpected => "LIMIT_PRICE_UNEXPECTED",
        /// The limit price cannot be checked against a grid at all
        /// (non-positive, or a scale that cannot express its own tick).
        LimitPriceInvalid => "LIMIT_PRICE_INVALID",
        /// The limit price is not on the exchange tick grid.
        PriceNotTickAligned => "PRICE_NOT_TICK_ALIGNED",
        /// A `LIMIT` outside the session's daily price limits ([`PriceBand`]):
        /// the exchange takes no order there. Never raised for a protective
        /// exit, nor without a band.
        PriceOutsideDailyLimit => "PRICE_OUTSIDE_DAILY_LIMIT",
        /// A quote is required for this order and none was supplied.
        QuoteRequired => "QUOTE_REQUIRED",
        /// Uncommitted cash does not cover the buy.
        InsufficientBuyingPower => "INSUFFICIENT_BUYING_POWER",
        /// Integer arithmetic left `i64`; no amount may be asserted.
        NumericOverflow => "NUMERIC_OVERFLOW",
        /// The intent was built on a superseded position revision.
        StalePositionRevision => "STALE_POSITION_REVISION",
        /// The supplied quote is older than the quote tolerance.
        QuoteStale => "QUOTE_STALE",
        /// The supplied quote's quality is not `HEALTHY`.
        QuoteQualityNotHealthy => "QUOTE_QUALITY_NOT_HEALTHY",
    }
}

impl DenyReason {
    /// Which check produced this reason, or `None` for the two construction
    /// reasons that are raised before [`preflight`] runs.
    pub const fn check(self) -> Option<CheckId> {
        Some(match self {
            DenyReason::MalformedIntent | DenyReason::MalformedSnapshot => return None,
            DenyReason::KillEngaged => CheckId::Kill,
            DenyReason::AccountSnapshotMismatch | DenyReason::BrokerReadStale => {
                CheckId::AccountTruth
            }
            DenyReason::OwnershipBlocked | DenyReason::PositionTruthMissing => {
                CheckId::PositionTruth
            }
            DenyReason::ReconcilePending | DenyReason::TruthStale => CheckId::ReconcileState,
            DenyReason::ApprovalMissing | DenyReason::PaperAuthorityMissing => {
                CheckId::ModeApproval
            }
            DenyReason::SessionClosed | DenyReason::OrderCapabilityDown => {
                CheckId::SessionCapability
            }
            DenyReason::InstrumentHalted | DenyReason::InstrumentStatusUnknown => {
                CheckId::InstrumentStatus
            }
            DenyReason::ClockOrderViolation
            | DenyReason::MarketQualityNotHealthy
            | DenyReason::MarketStale => CheckId::MarketFreshness,
            DenyReason::QtyNotPositive => CheckId::QtyPositive,
            DenyReason::QtyNotLotAligned
            | DenyReason::LimitPriceMissing
            | DenyReason::LimitPriceUnexpected
            | DenyReason::LimitPriceInvalid
            | DenyReason::PriceNotTickAligned
            | DenyReason::PriceOutsideDailyLimit => CheckId::TickLot,
            DenyReason::InsufficientBuyingPower | DenyReason::NumericOverflow => {
                CheckId::BuyingPower
            }
            DenyReason::StalePositionRevision => CheckId::PositionRevision,
            // `QUOTE_REQUIRED` belongs to the quote check even when the buying
            // power step is the one that first needed the ask.
            DenyReason::QuoteRequired
            | DenyReason::QuoteStale
            | DenyReason::QuoteQualityNotHealthy => CheckId::QuoteFreshness,
        })
    }
}

code_enum! {
    /// A condition that did not refuse the order but must travel with it.
    ///
    /// A warning is never a downgraded deny for the order that carries it:
    /// every warning here describes a permit a frozen rule allows — the IMP-40
    /// §17 stale and kill carve-outs, and check 13's protective sell
    /// (`STRATEGY.md` §8 "청산 무접촉", §14 "시장가는 … 보호 청산에만", `plan/LIVE.md`
    /// IN-0059 "보호 축소/청산과 신규 위험 게이트 분리"). The `QUOTE_*` warnings
    /// name conditions that *are* denies for every other order; for the one
    /// order check 13 exempts they record what it was sent without.
    pub enum Warn {
        /// Kill is engaged; this order passed only because it reduces risk.
        KillRiskReducingOnly => "KILL_RISK_REDUCING_ONLY",
        /// Market quality is `DEGRADED` — usable, below contract.
        MarketQualityDegraded => "MARKET_QUALITY_DEGRADED",
        /// Market data is stale past the warn tier (§17 "5m warn").
        StaleWarn => "STALE_WARN",
        /// The instrument's market quality is `STALE` and this order passed check 8 only
        /// because it reduces a holding: a `SELL` that is no `ADD`, within the open quantity
        /// the evidence states when it states one ([`PreflightIntent::reduces_holding`]). The
        /// lane's quality, not its age — [`Warn::StaleWarn`] is the age tier.
        MarketStaleRiskReducingOnly => "EXEC_MARKET_STALE_RISK_REDUCING_ONLY",
        /// A protective exit was allowed through an account-truth or
        /// market-data condition that would have refused any other purpose
        /// (`STRATEGY.md` §14 `UNKNOWN_RECONCILED` "보호 청산 허용", IMP-40 §17
        /// "protective policy는 fallback path").
        ProtectiveOverride => "PROTECTIVE_OVERRIDE",
        /// This instrument's open orders disagree with broker truth in a way
        /// that is understood and bounded ([`ReconcileState::Lagging`],
        /// [`ReconcileState::DivergedKnown`]). The order passed; the
        /// disagreement travels with it.
        ReconcileLagging => "RECONCILE_LAGGING",
        /// Market data is stale past the escalation tier (§17 "30m operator
        /// escalation"); an operator must be told even though this order passed.
        OperatorEscalation => "OPERATOR_ESCALATION",
        /// A protective `MARKET` `SELL` passed with no quote at all — the
        /// condition that is [`DenyReason::QuoteRequired`] for every other
        /// market order (check 13).
        QuoteAbsent => "QUOTE_ABSENT",
        /// A protective `SELL` (`MARKET` or `LIMIT`) passed on a quote older than the quote
        /// tolerance — the condition that is [`DenyReason::QuoteStale`] for
        /// every other order (check 13).
        QuotePastTolerance => "QUOTE_PAST_TOLERANCE",
        /// A protective `SELL` (`MARKET` or `LIMIT`) passed on a quote whose [`Quality`] is
        /// not `HEALTHY` — the condition that is
        /// [`DenyReason::QuoteQualityNotHealthy`] for every other order
        /// (check 13).
        QuoteUnhealthy => "QUOTE_UNHEALTHY",
        /// The account truth is `DEGRADED` — a condition of the venue other than its
        /// reads (Toss: the realtime-order channel down, orders awaiting their row after
        /// a channel gap, a venue fault; the venue's status names it): shown on the
        /// permit, never a refusal (FIX-1025, lead decision 4).
        AccountTruthDegraded => "BROKER_ACCOUNT_DEGRADED",
        /// A live order that adds no risk passed check 5 on a declared live
        /// account whose approval is off or unreadable, because the account
        /// holds a lot the live venue filled: turning an account OFF stops
        /// new risk, never the protection of what it holds (`AGENTS.md` §2,
        /// `STAGE-BOUNDARIES.md` §9-2).
        LiveApprovalRiskReducingOnly => "LIVE_APPROVAL_RISK_REDUCING_ONLY",
    }
}

code_enum! {
    /// A broker venue an order may be sent to: a broker's simulated (모의투자)
    /// venue a [`PaperVenueAuthority`] names, or a live venue whose orders
    /// move real money (`plan/impl/STAGE-BOUNDARIES.md` §9-1).
    ///
    /// The code is the one `execution_broker_submits.venue` records:
    /// `KIS_PAPER` since `execution.sqlite` generation 8, `TOSS` since 9.
    /// The paper path keeps its own name for it ([`PaperVenue`]).
    pub enum BrokerVenue {
        /// KIS 모의투자 (`openapivts.koreainvestment.com`).
        KisPaper => "KIS_PAPER",
        /// 토스증권 Open API (`openapi.tossinvest.com`), a live account: real
        /// money, sent only under that account's [`ApprovalEvidence`].
        Toss => "TOSS",
    }
}

/// The venue a [`PaperVenueAuthority`] names: the paper path's name for
/// [`BrokerVenue`]. Only [`BrokerVenue::KisPaper`] makes an authority
/// complete ([`PaperVenueAuthority::is_complete`]).
pub type PaperVenue = BrokerVenue;

impl BrokerVenue {
    /// Whether an order sent here moves real money — the venues only a live
    /// mode under complete [`ApprovalEvidence`] may route to.
    pub const fn is_live(self) -> bool {
        matches!(self, BrokerVenue::Toss)
    }

    /// Whether this is a broker's simulated venue — the venues only `PAPER`
    /// under a complete [`PaperVenueAuthority`] may route to.
    pub const fn is_paper(self) -> bool {
        matches!(self, BrokerVenue::KisPaper)
    }

    /// Whether the venue refuses a buy of a pair while a sell of it works — Toss answers
    /// `409 opposite-pending-order-exists`; KIS 모의투자 takes both (`plan/impl/FLOW-1018.md`
    /// §1-9, the g17 Toss line: a held lot's planned buy waits for the sell instead).
    pub const fn refuses_buy_beside_sell(self) -> bool {
        matches!(self, BrokerVenue::Toss)
    }

    /// Whether the venue's day of fees and tax of 0 (KIS 잔고 `금일제비용`) is a statement that
    /// nothing was charged. KIS 모의투자 states the day's figure while the day trades (KR-PAPER-1
    /// 2026-10-27: 508, then 16,222) and answers 0 once it resets its day figures (about
    /// 17:25 KST, the sold amount with it); its fill notices carry no fee, and its account's
    /// declared fee table never charges 0 on a day with a fill — so its 0 states nothing and
    /// each fill keeps the fee its table booked. A positive figure of it is the broker's.
    /// A live venue's 0 is its statement.
    pub const fn states_zero_day_fees(self) -> bool {
        !self.is_paper()
    }

    /// Whether an intent in `mode` may be sent to this venue at all: a paper
    /// venue takes `PAPER` only, a live venue the two real-money modes only.
    /// The counterfactual modes are sent nowhere.
    pub const fn takes(self, mode: ExecutionMode) -> bool {
        match mode {
            ExecutionMode::Paper => self.is_paper(),
            ExecutionMode::LimitedLive | ExecutionMode::ProductionLive => self.is_live(),
            ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun => false,
        }
    }
}

code_enum! {
    /// Where a permitted order may be sent.
    pub enum Route {
        /// Counterfactual fill only; nothing reaches a broker.
        Shadow => "SHADOW",
        /// The broker submit path.
        Broker => "BROKER",
    }
}

code_enum! {
    /// Tradability of one instrument as the broker reports it.
    ///
    /// `Unknown` is a first-class value, not an absence: a broker that cannot
    /// say whether an instrument trades has said something, and preflight
    /// refuses on it rather than assuming `Tradable`.
    pub enum InstrumentStatus {
        /// Open for orders.
        Tradable => "TRADABLE",
        /// Suspended by the venue.
        Halted => "HALTED",
        /// The broker could not report a status.
        Unknown => "UNKNOWN",
    }
}

code_enum! {
    /// Order kind as preflight sees it.
    ///
    /// A view of the execution `OrderKind`, narrowed to the distinction
    /// preflight acts on: whether a price is carried by the order (`Limit`) or
    /// taken from the book (`Market`).
    pub enum PreflightOrderKind {
        /// Priced by the order.
        Limit => "LIMIT",
        /// Priced by the book; requires a quote.
        Market => "MARKET",
    }
}

// ───────────────────────────────────────────────────────────── outcomes

/// A refused intent: one reason, one human-readable detail, one escalation bit.
///
/// This is also the module's error type — a malformed input and a failed check
/// are the same event from the caller's side, so there is no second error enum
/// to translate between.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PreflightDeny {
    /// Why, from the closed vocabulary.
    pub reason: DenyReason,
    /// What exactly, with the offending values. Never carries a secret: the
    /// account id is the only identifier that reaches it and it is an internal
    /// account label, not a broker account number (`IMP-CODE-RULES` §9).
    pub detail: String,
    /// Whether an operator must be paged (§17 "30m operator escalation").
    pub escalate: bool,
}

impl PreflightDeny {
    /// A deny that the engine handles on its own.
    pub fn new(reason: DenyReason, detail: impl Into<String>) -> PreflightDeny {
        PreflightDeny {
            reason,
            detail: detail.into(),
            escalate: false,
        }
    }

    /// A deny that also requires a human (§17).
    pub fn escalating(reason: DenyReason, detail: impl Into<String>) -> PreflightDeny {
        PreflightDeny {
            reason,
            detail: detail.into(),
            escalate: true,
        }
    }
}

impl core::fmt::Display for PreflightDeny {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.reason.code(), self.detail)
    }
}

impl core::error::Error for PreflightDeny {}

/// A permitted intent, with the evidence of what was checked.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PreflightPermit {
    /// Where the order may go. `Shadow` is a permit to simulate, never to send.
    pub route: Route,
    /// Conditions that did not refuse the order, in the order they were found.
    pub warnings: Vec<Warn>,
    /// The checks this permit stands on, in execution order. A permit exists
    /// only when every one of them passed, so this is [`CheckId::ALL`]; it is
    /// carried rather than implied so a stored permit can be audited without
    /// re-running the code that produced it.
    pub checks: [CheckId; CHECK_COUNT],
}

impl PreflightPermit {
    /// Whether an operator must be told about a permitted order.
    pub fn needs_operator(&self) -> bool {
        self.warnings.contains(&Warn::OperatorEscalation)
    }
}

// ───────────────────────────────────────────────────────────── inputs

fn require_label(field: &str, value: &str) -> Result<String, PreflightDeny> {
    if value.trim().is_empty() {
        return Err(PreflightDeny::new(
            DenyReason::MalformedIntent,
            format!("{field} must not be blank"),
        ));
    }
    Ok(value.to_string())
}

/// The session's daily price limits of the instrument (KRX 하한가·상한가),
/// as the planner computed them for the order
/// (`stock_data::order_price::kr_price_band` of the day's reference price,
/// review D-5): check 10 refuses a `LIMIT` outside them
/// ([`DenyReason::PriceOutsideDailyLimit`]) — the broker would refuse it
/// anyway. Absent ([`PreflightIntent::price_band`] `None`) when not known or
/// not fixed (US): then nothing is refused for it, and the planner states
/// why on its decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceBand {
    /// 하한가: the lowest price the session accepts.
    pub lower: Price,
    /// 상한가: the highest price the session accepts.
    pub upper: Price,
}

/// The view of an order intent that preflight needs.
///
/// The execution `OrderIntent` (IMP-40 §9) carries scenario pins, package
/// pins, a decision id and an idempotency key that no check here reads.
/// Preflight takes this narrow view instead, so the gate cannot quietly start
/// depending on provenance fields, and so a golden can state a case in the
/// fields that decide it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightIntent {
    intent_id: String,
    account_id: String,
    market: MarketId,
    instrument: InstrumentId,
    side: Side,
    purpose: Purpose,
    kind: PreflightOrderKind,
    qty: Qty,
    limit_price: Option<Price>,
    expected_position_revision: u64,
    execution_mode: ExecutionMode,
    lots: Vec<LotId>,
    price_band: Option<PriceBand>,
}

impl PreflightIntent {
    /// Builds the view, refusing only what no check could meaningfully report
    /// on: a blank identifier.
    ///
    /// A non-positive quantity, a `Limit` order without a price and a `Market`
    /// order that carries one are **not** refused here — they are checks 9 and
    /// 10, and a caller must be able to see which gate stopped them.
    ///
    /// The view names no lot; [`PreflightIntent::with_lots`] states the lots
    /// the order trades.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        intent_id: &str,
        account_id: &str,
        market: MarketId,
        instrument: InstrumentId,
        side: Side,
        purpose: Purpose,
        kind: PreflightOrderKind,
        qty: Qty,
        limit_price: Option<Price>,
        expected_position_revision: u64,
        execution_mode: ExecutionMode,
    ) -> Result<PreflightIntent, PreflightDeny> {
        Ok(PreflightIntent {
            intent_id: require_label("intent.intent_id", intent_id)?,
            account_id: require_label("intent.account_id", account_id)?,
            market,
            instrument,
            side,
            purpose,
            kind,
            qty,
            limit_price,
            expected_position_revision,
            execution_mode,
            lots: Vec::new(),
            price_band: None,
        })
    }

    /// The lots the order trades, each once and in id order.
    ///
    /// `expected_position_revision` is then the revision each of these lots
    /// was at when the order was decided, and check 12 holds the intent to it
    /// lot by lot ([`CapitalAccountSnapshot::position_revision_of`]): a fill on
    /// one of them since the decision refuses the order, a fill on any other
    /// lot of the account does not. An intent that names no lot is held to the
    /// snapshot's account-wide [`CapitalAccountSnapshot::position_revision`].
    #[must_use]
    pub fn with_lots(mut self, lots: impl IntoIterator<Item = LotId>) -> PreflightIntent {
        let lots: std::collections::BTreeSet<LotId> = lots.into_iter().collect();
        self.lots = lots.into_iter().collect();
        self
    }

    /// The lots the order trades, in id order; empty when the view names none.
    pub fn lots(&self) -> &[LotId] {
        &self.lots
    }

    /// The session's daily price limits the order was planned under
    /// ([`PriceBand`]); `None` leaves check 10's band test out.
    #[must_use]
    pub fn with_price_band(mut self, band: Option<PriceBand>) -> PreflightIntent {
        self.price_band = band;
        self
    }

    /// The session's daily price limits, when the planner knew them.
    pub const fn price_band(&self) -> Option<PriceBand> {
        self.price_band
    }

    /// Engine-side identity of this intent.
    pub fn intent_id(&self) -> &str {
        &self.intent_id
    }

    /// Account the order belongs to.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Market whose tick grid and session apply.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Instrument being traded.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Buy or sell.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// What the order is for.
    pub const fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// Limit or market.
    pub const fn kind(&self) -> PreflightOrderKind {
        self.kind
    }

    /// Quantity requested.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Limit price, when the order carries one.
    pub const fn limit_price(&self) -> Option<Price> {
        self.limit_price
    }

    /// Position revision this intent was built on — of the lots it names, or
    /// of the account when it names none.
    pub const fn expected_position_revision(&self) -> u64 {
        self.expected_position_revision
    }

    /// Execution authority mode (`STRATEGY.md` §14).
    pub const fn execution_mode(&self) -> ExecutionMode {
        self.execution_mode
    }

    /// Whether the order would add risk.
    ///
    /// Every buy adds risk, and so does a [`Purpose::Add`] rung. This is the
    /// predicate the kill switch reads (§17 "new BUY/ADD deny") and the one the
    /// 15-minute stale tier reads ("new entry/pyramid stop").
    pub const fn adds_risk(&self) -> bool {
        matches!(self.side, Side::Buy) || self.purpose.is_new_risk()
    }

    /// Whether this order is a new-risk `LIMIT` that rests at its own price — an entry placed
    /// ahead at its line, a planned add (FIX-1021 §2-4): the market's and the quote's age do not
    /// judge it (checks 8 and 13), its limit bounds every fill.
    pub const fn is_resting_new_risk(&self) -> bool {
        self.adds_risk() && matches!(self.kind, PreflightOrderKind::Limit)
    }

    /// Whether this order only reduces a holding (check 8's `STALE` carve-out): it adds no
    /// risk — a `SELL` that is no [`Purpose::Add`]: these cash accounts hold no short, the
    /// order is built from the lots it sells and the broker caps a sell at its 주문가능수량 —
    /// and, when `approval` states the pair's open quantity
    /// ([`ApprovalEvidence::live_open_qty`], the live book's), it is no larger than that.
    pub fn reduces_holding(&self, approval: &ApprovalEvidence) -> bool {
        !self.adds_risk()
            && approval
                .live_open_qty()
                .is_none_or(|open| qty_within(self.qty, open))
    }

    /// Whether this order is the protective fallback path of §17.
    ///
    /// Only [`Purpose::ProtectiveExit`] qualifies: a discretionary `Exit` and a
    /// planned `Reduce` are ordinary risk-reducing orders and do not get the
    /// stale override or the quote override of check 13.
    pub const fn is_protective(&self) -> bool {
        matches!(self.purpose, Purpose::ProtectiveExit)
    }

    /// Whether check 13 may pass this order on a quote it cannot use: a
    /// protective exit `SELL`, of either order type (lead T2 decision
    /// 2026-10-18, after T2.6 made a person's sells limit orders: a protective
    /// sell is never blocked by a stale quote, AGENTS §2).
    ///
    /// Both conditions are needed. A `LIMIT` protective sell's own price still
    /// bounds its fill, so the quote decides nothing about where it may trade;
    /// a `BUY` is never a protective exit, and a market buy is sized against
    /// the ask. Every other `LIMIT` order — a take-profit, a discretionary
    /// exit, a planned reduce — keeps the rule that a supplied quote must be
    /// usable.
    const fn quote_exempt(&self) -> bool {
        self.is_protective() && matches!(self.side, Side::Sell)
    }
}

/// What the broker says about this account and instrument right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrokerSnapshot {
    account_truth: Quality,
    session_open: bool,
    order_capability: bool,
    instrument_status: InstrumentStatus,
    lot_size: i64,
    observed_at_ns: i64,
}

impl BrokerSnapshot {
    /// Builds the snapshot, refusing a lot size below one share.
    ///
    /// There is no default lot: a broker that has not told us its lot grid has
    /// not been read, and check 10 would otherwise divide by an invented number.
    pub fn new(
        account_truth: Quality,
        session_open: bool,
        order_capability: bool,
        instrument_status: InstrumentStatus,
        lot_size: i64,
        observed_at_ns: i64,
    ) -> Result<BrokerSnapshot, PreflightDeny> {
        if lot_size < 1 {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                format!("broker.lot_size must be >= 1, got {lot_size}"),
            ));
        }
        Ok(BrokerSnapshot {
            account_truth,
            session_open,
            order_capability,
            instrument_status,
            lot_size,
            observed_at_ns,
        })
    }

    /// Quality of the broker's account truth (positions, cash, working orders).
    pub const fn account_truth(self) -> Quality {
        self.account_truth
    }

    /// Whether the venue session is open.
    pub const fn session_open(self) -> bool {
        self.session_open
    }

    /// Whether the broker can accept an order at all.
    pub const fn order_capability(self) -> bool {
        self.order_capability
    }

    /// Tradability of the instrument.
    pub const fn instrument_status(self) -> InstrumentStatus {
        self.instrument_status
    }

    /// Lot grid, in whole shares.
    pub const fn lot_size(self) -> i64 {
        self.lot_size
    }

    /// When this snapshot was taken (ns since unix epoch).
    pub const fn observed_at_ns(self) -> i64 {
        self.observed_at_ns
    }
}

/// What reconciliation knows about **one instrument's** position, as a value.
///
/// # Why a value and not the report
///
/// [`crate::reconcile::classify_holdings`] produces an
/// [`crate::reconcile::OwnershipReport`] over every holding, and
/// [`crate::reconcile::classify`] produces a
/// [`crate::reconcile::ReconcileFinding`] per open order. The gate needs
/// neither shape — it decides for one intent, on one instrument — so it takes
/// the three answers it acts on and nothing else. The direction is one-way by
/// construction: [`crate::reconcile`] does not know this type exists, and the
/// adapter that fills it from a report is [`PositionTruth::from_ownership`] in
/// [`crate::bridge`].
///
/// # The fields
///
/// | field | where it comes from |
/// |---|---|
/// | `ownership_blocked` | whether this instrument is in [`crate::reconcile::OwnershipReport::blocked`] — that is, [`crate::reconcile::OwnershipStatus::blocks_new_entry`] |
/// | `protective_allowed` | [`crate::reconcile::OwnershipStatus::protective_exit_allowed`] for this instrument's holding |
/// | `reconcile_state` | the **worst** [`ReconcileState`] among this instrument's open orders, or `None` when it has none |
/// | `as_of_ns` | when the reconciliation pass that produced the above ran |
///
/// An instrument that appears in no holding is not blocked and its protective
/// exit is allowed: there is nothing held to quarantine. That is the ordinary
/// state of every name the bot has never traded, so it must not be a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionTruth {
    ownership_blocked: bool,
    protective_allowed: bool,
    reconcile_state: Option<ReconcileState>,
    as_of_ns: i64,
    /// The broker's answer is past the age that admits new risk, or there is none
    /// ([`PositionTruth::stale`]).
    stale: bool,
}

impl PositionTruth {
    /// Builds the truth, refusing the one combination no
    /// [`crate::reconcile::OwnershipStatus`] can produce.
    ///
    /// `BOT_OWNED` is (`false`, `true`), `UNKNOWN_RECONCILED` is
    /// (`true`, `true`) and `EXTERNAL` is (`true`, `false`). A holding that
    /// permits new risk while forbidding a protective exit is not a
    /// conservative reading of anything — it is an input that inverts the
    /// carve-out, letting entries through on a position the bot may not close.
    /// It is refused rather than repaired.
    ///
    /// # Errors
    ///
    /// [`DenyReason::MalformedSnapshot`] for that combination.
    pub fn new(
        ownership_blocked: bool,
        protective_allowed: bool,
        reconcile_state: Option<ReconcileState>,
        as_of_ns: i64,
    ) -> Result<PositionTruth, PreflightDeny> {
        if !ownership_blocked && !protective_allowed {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                "position truth allows new risk but forbids a protective exit, \
                 which is no OwnershipStatus"
                    .to_string(),
            ));
        }
        Ok(PositionTruth {
            ownership_blocked,
            protective_allowed,
            reconcile_state,
            as_of_ns,
            stale: false,
        })
    }

    /// The same truth whose broker answer no longer admits new risk — older than its age, from
    /// a clock gone ahead, or none on record (`stock_features::truth_admits_new_risk`, FIX-1021
    /// A1): check 4 refuses every order but the allowed protective exit (`TRUTH_STALE`). Said
    /// as broker truth's age, never as an ownership block.
    pub const fn stale(self) -> PositionTruth {
        PositionTruth {
            stale: true,
            ..self
        }
    }

    /// Whether the broker answer is past its age ([`PositionTruth::stale`]).
    pub const fn is_stale(&self) -> bool {
        self.stale
    }

    /// The same truth carrying the reconciliation state of this instrument's
    /// open orders.
    ///
    /// The state **replaces** whatever was there; the caller folds its open
    /// orders down to the worst one first. Folding here would mean this module
    /// deciding which of six states is worse than which, and that ordering
    /// belongs to the reconciler, not to the gate.
    pub const fn with_reconcile(self, state: ReconcileState) -> PositionTruth {
        PositionTruth {
            ownership_blocked: self.ownership_blocked,
            protective_allowed: self.protective_allowed,
            reconcile_state: Some(state),
            as_of_ns: self.as_of_ns,
            stale: self.stale,
        }
    }

    /// Whether this instrument's holding blocks new risk.
    pub const fn ownership_blocked(self) -> bool {
        self.ownership_blocked
    }

    /// Whether the bot may run a protective exit on this instrument.
    pub const fn protective_allowed(self) -> bool {
        self.protective_allowed
    }

    /// Worst reconciliation state among this instrument's open orders.
    pub const fn reconcile_state(self) -> Option<ReconcileState> {
        self.reconcile_state
    }

    /// When the reconciliation pass behind this truth ran (ns since unix
    /// epoch).
    pub const fn as_of_ns(self) -> i64 {
        self.as_of_ns
    }
}

/// The three staleness tiers of IMP-40 §17 plus the quote tolerance.
///
/// The tiers are values, not constants baked into the gate: a market with a
/// different cadence carries different numbers, and a golden states the tier it
/// is testing instead of sleeping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaleThresholds {
    warn_ns: i64,
    entry_block_ns: i64,
    escalate_ns: i64,
    quote_ns: i64,
}

/// Five minutes in nanoseconds — the §17 warn tier.
pub const WARN_TIER_NS: i64 = 5 * 60 * 1_000_000_000;
/// Fifteen minutes in nanoseconds — the §17 "new entry/pyramid stop" tier.
pub const ENTRY_BLOCK_TIER_NS: i64 = 15 * 60 * 1_000_000_000;
/// Thirty minutes in nanoseconds — the §17 "operator escalation" tier.
pub const ESCALATE_TIER_NS: i64 = 30 * 60 * 1_000_000_000;

impl StaleThresholds {
    /// Builds the tiers, refusing a set that is not strictly usable:
    /// every bound must be positive and `warn <= entry_block <= escalate`.
    /// Tiers out of order would make the reported tier depend on evaluation
    /// order rather than on the data.
    pub fn new(
        warn_ns: i64,
        entry_block_ns: i64,
        escalate_ns: i64,
        quote_ns: i64,
    ) -> Result<StaleThresholds, PreflightDeny> {
        if warn_ns <= 0 || entry_block_ns <= 0 || escalate_ns <= 0 || quote_ns <= 0 {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                "stale thresholds must be positive".to_string(),
            ));
        }
        if warn_ns > entry_block_ns || entry_block_ns > escalate_ns {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                format!(
                    "stale thresholds must be ordered warn <= entry_block <= escalate, \
                     got {warn_ns} / {entry_block_ns} / {escalate_ns}"
                ),
            ));
        }
        Ok(StaleThresholds {
            warn_ns,
            entry_block_ns,
            escalate_ns,
            quote_ns,
        })
    }

    /// The §17 tiers (5m / 15m / 30m) with a caller-supplied quote tolerance.
    ///
    /// The quote tolerance is an argument because §17 does not state one: it is
    /// a per-market property of the feed, and inventing a number here would
    /// make a policy look like a spec.
    pub fn lifecycle_17(quote_ns: i64) -> Result<StaleThresholds, PreflightDeny> {
        StaleThresholds::new(
            WARN_TIER_NS,
            ENTRY_BLOCK_TIER_NS,
            ESCALATE_TIER_NS,
            quote_ns,
        )
    }

    /// Age at which a warning is attached.
    pub const fn warn_ns(self) -> i64 {
        self.warn_ns
    }

    /// Age at which new entries and pyramid adds stop.
    pub const fn entry_block_ns(self) -> i64 {
        self.entry_block_ns
    }

    /// Age at which an operator is paged.
    pub const fn escalate_ns(self) -> i64 {
        self.escalate_ns
    }

    /// Maximum quote age still accepted, inclusive.
    pub const fn quote_ns(self) -> i64 {
        self.quote_ns
    }
}

/// Market-wide state: data quality, the last market event we saw, the kill
/// latch and the tiers that interpret them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketState {
    quality: Quality,
    last_market_event_ns: i64,
    kill: KillState,
    stale: StaleThresholds,
}

impl MarketState {
    /// Builds the market view. No field has a default.
    pub const fn new(
        quality: Quality,
        last_market_event_ns: i64,
        kill: KillState,
        stale: StaleThresholds,
    ) -> MarketState {
        MarketState {
            quality,
            last_market_event_ns,
            kill,
            stale,
        }
    }

    /// Quality of the market data feeding this decision.
    pub const fn quality(self) -> Quality {
        self.quality
    }

    /// Timestamp of the most recent market event (ns since unix epoch).
    pub const fn last_market_event_ns(self) -> i64 {
        self.last_market_event_ns
    }

    /// Kill latch.
    pub const fn kill(self) -> KillState {
        self.kill
    }

    /// Staleness tiers in force.
    pub const fn stale(self) -> StaleThresholds {
        self.stale
    }
}

/// The view of a canonical quote that preflight needs.
///
/// `stock_provider::CanonicalQuote` is the full order-book type (depth,
/// venue, stream PIT clocks, its own quality vocabulary). Preflight reads only
/// top-of-book, an as-of clock and a [`Quality`], so it takes this view —
/// the same relationship [`PreflightIntent`] has with the execution
/// `OrderIntent`.
///
/// # Two clocks
///
/// `as_of_ns` is the clock the quote's **freshness** is judged on (check 13,
/// the planner's and management's tolerance); `event_at_ns` is the book's own
/// market event time — its last change. For a streamed book the two are the
/// same instant. A REST snapshot is an observation made when it was queried:
/// its freshness is the query's receipt and its event time stays the book's
/// last change (owner decision 2026-10-08, "REST 호가 신선도 기준 = 조회 시각
/// 기준으로 변경" — `docs/research/2026-10-05-owner-decisions.md`). The
/// budget itself does not change, and neither clock is ever moved onto the
/// other ([`PreflightQuote::with_event_at`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreflightQuote {
    bid: Price,
    ask: Price,
    bid_size: Qty,
    ask_size: Qty,
    as_of_ns: i64,
    event_at_ns: i64,
    quality: Quality,
}

impl PreflightQuote {
    /// Builds the quote view, refusing a book that cannot be true: a
    /// non-positive price, a negative size, two sides at different scales, or a
    /// crossed book (`bid > ask`).
    ///
    /// A crossed book is refused rather than repaired — the provider layer owns
    /// that judgement, and preflight must not invent a mid.
    pub fn new(
        bid: Price,
        ask: Price,
        bid_size: Qty,
        ask_size: Qty,
        as_of_ns: i64,
        quality: Quality,
    ) -> Result<PreflightQuote, PreflightDeny> {
        let malformed = |what: String| PreflightDeny::new(DenyReason::MalformedSnapshot, what);
        if bid.raw() <= 0 || ask.raw() <= 0 {
            return Err(malformed(format!(
                "quote prices must be positive, got bid raw {} ask raw {}",
                bid.raw(),
                ask.raw()
            )));
        }
        if bid.scale() != ask.scale() {
            return Err(malformed(format!(
                "quote sides must share one scale, got {} and {}",
                bid.scale(),
                ask.scale()
            )));
        }
        if bid.raw() > ask.raw() {
            return Err(malformed(format!(
                "crossed book: bid raw {} > ask raw {}",
                bid.raw(),
                ask.raw()
            )));
        }
        if bid_size.raw() < 0 || ask_size.raw() < 0 {
            return Err(malformed("quote sizes must not be negative".to_string()));
        }
        Ok(PreflightQuote {
            bid,
            ask,
            bid_size,
            ask_size,
            as_of_ns,
            event_at_ns: as_of_ns,
            quality,
        })
    }

    /// The same quote whose book last changed at `event_at_ns` — a snapshot
    /// observed at `as_of_ns` of a book that had been quiet since then (type
    /// doc, "Two clocks").
    ///
    /// # Errors
    ///
    /// [`DenyReason::ClockOrderViolation`] for an event after the
    /// observation: a book cannot have changed after it was seen.
    pub fn with_event_at(self, event_at_ns: i64) -> Result<PreflightQuote, PreflightDeny> {
        if event_at_ns > self.as_of_ns {
            return Err(PreflightDeny::new(
                DenyReason::ClockOrderViolation,
                format!(
                    "quote event time {event_at_ns} is after its observation {}",
                    self.as_of_ns
                ),
            ));
        }
        Ok(PreflightQuote {
            event_at_ns,
            ..self
        })
    }

    /// Best bid.
    pub const fn bid(self) -> Price {
        self.bid
    }

    /// Best ask — the price a market buy is sized against.
    pub const fn ask(self) -> Price {
        self.ask
    }

    /// Size resting at the best bid.
    pub const fn bid_size(self) -> Qty {
        self.bid_size
    }

    /// Size resting at the best ask.
    pub const fn ask_size(self) -> Qty {
        self.ask_size
    }

    /// When the book was observed (ns since unix epoch): the clock its
    /// freshness is judged on (type doc, "Two clocks").
    pub const fn as_of_ns(self) -> i64 {
        self.as_of_ns
    }

    /// The book's own market event time — its last change; `as_of_ns` for a
    /// streamed book, never after it (type doc, "Two clocks").
    pub const fn event_at_ns(self) -> i64 {
        self.event_at_ns
    }

    /// Quality of the quote.
    pub const fn quality(self) -> Quality {
        self.quality
    }
}

/// The account's capital position as the Capital Brain last wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapitalAccountSnapshot {
    account_id: String,
    market: MarketId,
    cash_available: Money,
    cash_reserved: Money,
    revision: u64,
    position_revision: u64,
    lot_revisions: std::collections::BTreeMap<LotId, u64>,
}

impl CapitalAccountSnapshot {
    /// Builds the snapshot, refusing a blank account id and negative cash.
    ///
    /// Negative cash is refused rather than clamped: a negative available
    /// balance would make the buying-power comparison pass for a zero-notional
    /// order and is a sign the producer, not the gate, is broken.
    ///
    /// The snapshot states no lot; `position_revision` is then the revision of
    /// every lot ([`CapitalAccountSnapshot::with_lot_revisions`]).
    pub fn new(
        account_id: &str,
        market: MarketId,
        cash_available: Money,
        cash_reserved: Money,
        revision: u64,
        position_revision: u64,
    ) -> Result<CapitalAccountSnapshot, PreflightDeny> {
        if account_id.trim().is_empty() {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                "account.account_id must not be blank".to_string(),
            ));
        }
        if cash_available.raw() < 0 || cash_reserved.raw() < 0 {
            return Err(PreflightDeny::new(
                DenyReason::MalformedSnapshot,
                format!(
                    "account cash must not be negative, got available raw {} reserved raw {}",
                    cash_available.raw(),
                    cash_reserved.raw()
                ),
            ));
        }
        Ok(CapitalAccountSnapshot {
            account_id: account_id.to_string(),
            market,
            cash_available,
            cash_reserved,
            revision,
            position_revision,
            lot_revisions: std::collections::BTreeMap::new(),
        })
    }

    /// The revision each listed lot is at: how many fills its book has applied
    /// to it, entries and exits alike.
    ///
    /// A producer that keeps a book per lot (the Shadow venue) lists every lot
    /// with a fill and states `0` as the account-wide `position_revision`, so a
    /// lot it does not list — one with no fill yet — is at `0`. A producer
    /// without a per-lot book lists none, and its account-wide figure is then
    /// what every lot is judged at.
    #[must_use]
    pub fn with_lot_revisions(
        mut self,
        revisions: std::collections::BTreeMap<LotId, u64>,
    ) -> CapitalAccountSnapshot {
        self.lot_revisions = revisions;
        self
    }

    /// The revision `lot` is at: the one listed for it, else the account-wide
    /// [`CapitalAccountSnapshot::position_revision`].
    pub fn position_revision_of(&self, lot: &LotId) -> u64 {
        self.lot_revisions
            .get(lot)
            .copied()
            .unwrap_or(self.position_revision)
    }

    /// Account this snapshot describes.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Market the account's cash is denominated for.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Cash the broker reports as available.
    pub const fn cash_available(&self) -> Money {
        self.cash_available
    }

    /// Cash already reserved by working orders and open reservations.
    pub const fn cash_reserved(&self) -> Money {
        self.cash_reserved
    }

    /// Revision of the capital snapshot itself.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Revision of the position book this snapshot was taken with: what an
    /// intent that names no lot is held to, and the revision of every lot the
    /// snapshot does not list.
    pub const fn position_revision(&self) -> u64 {
        self.position_revision
    }
}

/// Wall-clock time, supplied by the caller.
///
/// Preflight never reads a clock (`IMP-CODE-RULES` §4, §12): `SystemTime::now`
/// inside a deterministic core makes a golden un-writable and a replay
/// un-reproducible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreflightClock {
    now_ns: i64,
}

impl PreflightClock {
    /// Pins the decision instant.
    pub const fn new(now_ns: i64) -> PreflightClock {
        PreflightClock { now_ns }
    }

    /// The decision instant (ns since unix epoch).
    pub const fn now_ns(self) -> i64 {
        self.now_ns
    }
}

/// The operator evidence a live execution mode requires, for **one** account
/// (`STAGE-BOUNDARIES.md` §9-2: ON is per account).
///
/// The three pieces are the live lock, carried as values rather than read from
/// the environment: preflight does not touch `std::env`, so a test states the
/// gate instead of setting it. For a live venue the producer
/// (`stock-host` `execution::live_approval`) states them as
///
/// * `enable_trading` — the account is a declared live account (`[[live]]`)
///   of an execd built with the order sender: the deployment's half;
/// * `confirm_live` — the account's durable `LIVE_ENABLE` approval stands
///   (not revoked by `LIVE_DISABLE`, and readable): the owner's ON;
/// * `approved_by` — who turned it ON.
///
/// The evidence names the account it is for ([`ApprovalEvidence::for_account`]);
/// evidence without one covers no account, so it never routes an order
/// anywhere (an unscoped approval would turn every live account on at once).
///
/// `live_holding` is what the producer read in execd's own book: the intent's
/// account holds, in the intent's instrument, an **open** quantity live orders
/// filled (buys less sells, safety audit MED — not a buy ever made). It is
/// the one ground on which a live order that adds no risk passes check 5
/// without `confirm_live` ([`Warn::LiveApprovalRiskReducingOnly`]) — OFF, or
/// an approval that cannot be read, stops new risk and never the protection of
/// what the account already holds (`AGENTS.md` §2) — and then only up to that
/// open quantity (`live_open_qty`): a sell beyond it would be new risk.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ApprovalEvidence {
    enable_trading: bool,
    confirm_live: bool,
    approved_by: Option<String>,
    account_id: Option<String>,
    live_holding: bool,
    live_open_qty: Option<Qty>,
}

impl ApprovalEvidence {
    /// Records the evidence exactly as it was found. Nothing is inferred:
    /// a blank `approved_by` stays blank and is refused at check 5. The
    /// evidence covers no account until [`ApprovalEvidence::for_account`]
    /// names one.
    pub fn new(
        enable_trading: bool,
        confirm_live: bool,
        approved_by: Option<&str>,
    ) -> ApprovalEvidence {
        ApprovalEvidence {
            enable_trading,
            confirm_live,
            approved_by: approved_by.map(str::to_string),
            account_id: None,
            live_holding: false,
            live_open_qty: None,
        }
    }

    /// No approval at all — the state every non-live profile is in.
    pub fn none() -> ApprovalEvidence {
        ApprovalEvidence::default()
    }

    /// The same evidence, for `account_id` (the internal account label the
    /// intent carries, never a broker account number). Exact match only.
    #[must_use]
    pub fn for_account(mut self, account_id: &str) -> ApprovalEvidence {
        self.account_id = Some(account_id.to_string());
        self
    }

    /// The same evidence, stating whether execd's book holds a lot a live
    /// order filled in the intent's account and instrument.
    #[must_use]
    pub fn with_live_holding(mut self, held: bool) -> ApprovalEvidence {
        self.live_holding = held;
        self
    }

    /// The same evidence with the open quantity execd's book holds of the
    /// intent's pair from live orders (buys less sells): the pair is held when
    /// it is positive, and the carve-out passes an order of at most it.
    #[must_use]
    pub fn with_live_open_qty(mut self, open: Qty) -> ApprovalEvidence {
        self.live_holding = open.raw() > 0;
        self.live_open_qty = Some(open);
        self
    }

    /// The open quantity execd's book holds of the pair, when stated.
    pub const fn live_open_qty(&self) -> Option<Qty> {
        self.live_open_qty
    }

    /// The account this evidence is for, when it names one.
    pub fn account_id(&self) -> Option<&str> {
        self.account_id.as_deref()
    }

    /// Whether this evidence is for `account_id` — exact match, no trimming;
    /// evidence naming no account (or a blank one) covers none.
    pub fn covers(&self, account_id: &str) -> bool {
        self.account_id
            .as_deref()
            .is_some_and(|own| !own.trim().is_empty() && own == account_id)
    }

    /// Whether execd's book holds a live-filled lot of the intent's pair.
    pub const fn live_holding(&self) -> bool {
        self.live_holding
    }

    /// `ENABLE_TRADING`.
    pub const fn enable_trading(&self) -> bool {
        self.enable_trading
    }

    /// `CONFIRM_LIVE_TRADING`.
    pub const fn confirm_live(&self) -> bool {
        self.confirm_live
    }

    /// Who approved, when someone did.
    pub fn approved_by(&self) -> Option<&str> {
        self.approved_by.as_deref()
    }

    /// Whether all three pieces are present. A blank approver is absent.
    pub fn is_complete(&self) -> bool {
        self.enable_trading
            && self.confirm_live
            && self
                .approved_by
                .as_deref()
                .is_some_and(|who| !who.trim().is_empty())
    }
}

/// The operator evidence [`ExecutionMode::Paper`] requires: a broker's
/// simulated venue, for one account, switched on, by someone.
///
/// Deliberately its own type rather than a flavour of [`ApprovalEvidence`].
/// The live lock (`ENABLE_TRADING` ∧ `CONFIRM_LIVE_TRADING` ∧ approver) and
/// this authority answer different questions, and neither may answer the
/// other's: check 5 ignores this value for `LIMITED_LIVE` / `PRODUCTION_LIVE`
/// and ignores [`ApprovalEvidence`] for `PAPER`. `submit_enabled` is the paper
/// adapter's own switch (`KIS_PAPER_SUBMIT`), carried as a value for the same
/// reason the live booleans are — preflight does not read the environment.
///
/// The authority covers exactly one account, named by the internal account
/// label the intent carries (never the broker account number), so a paper
/// authority cannot route an intent for any other account to a broker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperVenueAuthority {
    venue: PaperVenue,
    account_id: String,
    submit_enabled: bool,
    approved_by: Option<String>,
}

impl PaperVenueAuthority {
    /// Records the authority exactly as it was found. Nothing is inferred: a
    /// blank account or approver stays blank and is refused at check 5.
    pub fn new(
        venue: PaperVenue,
        account_id: &str,
        submit_enabled: bool,
        approved_by: Option<&str>,
    ) -> PaperVenueAuthority {
        PaperVenueAuthority {
            venue,
            account_id: account_id.to_string(),
            submit_enabled,
            approved_by: approved_by.map(str::to_string),
        }
    }

    /// The simulated venue this authority names.
    pub const fn venue(&self) -> PaperVenue {
        self.venue
    }

    /// The internal account label this authority covers.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// The paper adapter's submit switch (`KIS_PAPER_SUBMIT`).
    pub const fn submit_enabled(&self) -> bool {
        self.submit_enabled
    }

    /// Who approved paper submission, when someone did.
    pub fn approved_by(&self) -> Option<&str> {
        self.approved_by.as_deref()
    }

    /// Whether the switch is on, the venue is a simulated one and both the
    /// account and the approver are named. A blank name is absent; an
    /// authority naming a live venue is never complete — a paper authority
    /// cannot route anything to a real-money venue.
    pub fn is_complete(&self) -> bool {
        self.submit_enabled
            && self.venue.is_paper()
            && !self.account_id.trim().is_empty()
            && self
                .approved_by
                .as_deref()
                .is_some_and(|who| !who.trim().is_empty())
    }

    /// Whether this authority covers `account_id` — exact match, no trimming.
    pub fn covers(&self, account_id: &str) -> bool {
        self.account_id == account_id
    }
}

// ───────────────────────────────────────────────────────────── the gate

/// Runs the thirteen checks of IMP-40 §10 in the order of [`CheckId::ALL`] and
/// returns at the first failure.
///
/// This is [`preflight_with_paper`] with no [`PaperVenueAuthority`], so a
/// [`ExecutionMode::Paper`] intent is always refused here
/// ([`DenyReason::PaperAuthorityMissing`]). A caller that has not been taught
/// the paper venue therefore cannot route a paper intent to a broker.
///
/// See the module docs for the order table and the fail-closed rule. The
/// function is total over its inputs: it never panics, never rounds a price,
/// never substitutes a value for a missing one, and computes every amount in
/// integer [`Fixed`] arithmetic with an overflow reported as
/// [`DenyReason::NumericOverflow`] rather than wrapped.
///
/// `truth` is `Option` because a caller may genuinely have no reconciliation
/// answer for this instrument yet — at start-up, or after a pass failed. That
/// is not a pass: see check 3 in the order table above.
///
/// # Errors
///
/// [`PreflightDeny`], carrying the single [`DenyReason`] of the first check
/// that refused. Because the order is fixed, the reason is deterministic when
/// several conditions fail at once.
#[allow(clippy::too_many_arguments)]
pub fn preflight(
    intent: &PreflightIntent,
    broker: &BrokerSnapshot,
    market: &MarketState,
    quote: Option<&PreflightQuote>,
    account: &CapitalAccountSnapshot,
    truth: Option<&PositionTruth>,
    approval: &ApprovalEvidence,
    now: PreflightClock,
) -> Result<PreflightPermit, PreflightDeny> {
    preflight_with_paper(
        intent, broker, market, quote, account, truth, approval, None, now,
    )
}

/// [`preflight`], with the [`PaperVenueAuthority`] a [`ExecutionMode::Paper`]
/// intent needs at check 5.
///
/// `paper` is read for `PAPER` intents only. Every other mode decides exactly
/// as [`preflight`] does whatever is passed here: `REPLAY` / `SHADOW` /
/// `LIVE_DRY_RUN` stay on [`Route::Shadow`], and `LIMITED_LIVE` /
/// `PRODUCTION_LIVE` still need complete [`ApprovalEvidence`].
///
/// # Errors
///
/// As [`preflight`].
#[allow(clippy::too_many_arguments)]
pub fn preflight_with_paper(
    intent: &PreflightIntent,
    broker: &BrokerSnapshot,
    market: &MarketState,
    quote: Option<&PreflightQuote>,
    account: &CapitalAccountSnapshot,
    truth: Option<&PositionTruth>,
    approval: &ApprovalEvidence,
    paper: Option<&PaperVenueAuthority>,
    now: PreflightClock,
) -> Result<PreflightPermit, PreflightDeny> {
    let mut warnings: Vec<Warn> = Vec::new();

    check_kill(intent, market, &mut warnings)?;
    check_account_truth(intent, broker, account, &mut warnings)?;
    check_position_truth(intent, truth, &mut warnings)?;
    check_reconcile_state(intent, truth, &mut warnings)?;
    let route = check_mode_approval(intent, approval, paper, &mut warnings)?;
    check_session_capability(broker)?;
    check_instrument_status(broker)?;
    check_market_freshness(intent, market, approval, now, &mut warnings)?;
    check_qty_positive(intent)?;
    check_tick_lot(intent, broker)?;
    check_buying_power(intent, quote, account)?;
    check_position_revision(intent, account)?;
    check_quote_freshness(intent, market, quote, now, &mut warnings)?;

    Ok(PreflightPermit {
        route,
        warnings,
        checks: CheckId::ALL,
    })
}

/// Check 1 — kill switch (§17): new BUY/ADD is refused, protective
/// `SELL`/`REDUCE` passes with a warning so the permit records that it ran
/// under a kill.
fn check_kill(
    intent: &PreflightIntent,
    market: &MarketState,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    if market.kill() != KillState::Engaged {
        return Ok(());
    }
    if intent.adds_risk() {
        return Err(PreflightDeny::new(
            DenyReason::KillEngaged,
            format!(
                "kill engaged: {} {} adds risk",
                intent.side().code(),
                intent.purpose().code()
            ),
        ));
    }
    warnings.push(Warn::KillRiskReducingOnly);
    Ok(())
}

/// Check 2 — the capital snapshot must describe this order's account and
/// market, and an order that adds risk needs the broker's account truth
/// `HEALTHY`: the account's broker reads (balance and open orders) fresh.
///
/// Identity comes first and is unconditional: a snapshot for another account or
/// market is not weak evidence, it is the wrong evidence, and trusting a
/// `HEALTHY` truth that belongs to somewhere else is worse than refusing an
/// unhealthy one. Nothing passes this, not even a protective exit.
///
/// Account truth then stops new risk only (FIX-1025 D2, 정민님 2026-10-25 "장부
/// 대조니 뭐니 … 진입을 막고"): an order that adds risk is refused
/// [`DenyReason::BrokerReadStale`]; every sell passes — the protective exit
/// carrying [`Warn::ProtectiveOverride`] so the permit records what it was let
/// through, a discretionary `Exit` or a planned `Reduce` as it is. The broker
/// itself caps a sell at its 주문가능수량. A `DEGRADED` truth is no read's — the
/// venue's own condition (lead decision 4) — so every order passes it, warned
/// [`Warn::AccountTruthDegraded`].
fn check_account_truth(
    intent: &PreflightIntent,
    broker: &BrokerSnapshot,
    account: &CapitalAccountSnapshot,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    if intent.account_id() != account.account_id() {
        return Err(PreflightDeny::new(
            DenyReason::AccountSnapshotMismatch,
            format!(
                "intent account {} != snapshot account {}",
                intent.account_id(),
                account.account_id()
            ),
        ));
    }
    if intent.market() != account.market() {
        return Err(PreflightDeny::new(
            DenyReason::AccountSnapshotMismatch,
            format!(
                "intent market {} != snapshot market {}",
                intent.market().code(),
                account.market().code()
            ),
        ));
    }
    if broker.account_truth() == Quality::Degraded {
        // Not a read: the venue's own condition is shown, never a refusal (lead decision 4).
        push_once(warnings, Warn::AccountTruthDegraded);
    } else if broker.account_truth() != Quality::Healthy {
        if intent.adds_risk() {
            return Err(PreflightDeny::new(
                DenyReason::BrokerReadStale,
                format!(
                    "the account's broker reads are {} and {} {} adds risk",
                    broker.account_truth().code(),
                    intent.side().code(),
                    intent.purpose().code()
                ),
            ));
        }
        if intent.is_protective() {
            push_once(warnings, Warn::ProtectiveOverride);
        }
    }
    Ok(())
}

/// Check 3 — the instrument's holding must be ours to trade.
///
/// This is where [`crate::reconcile::classify_holdings`] reaches the order
/// path. Two rules meet here and they agree:
///
/// * `IMP-40` §18 — a broker holding we never opened gets **no** owner
///   assigned, and "보호/reconcile 우선": it is quarantined from the entry logic
///   *and* from the exit logic, which is why
///   [`crate::reconcile::OwnershipStatus::External`] reports
///   `protective_exit_allowed() == false` and a protective exit on it is
///   refused here too. The bot never liquidates a position it did not open.
/// * `STRATEGY.md` §14 — a holding whose quantity cannot be reconciled is
///   `UNKNOWN_RECONCILED`: "신규 진입 차단 · 보호 청산 허용". It blocks and its
///   protective exit is allowed, so the fallback passes carrying
///   [`Warn::ProtectiveOverride`].
///
/// Everything that is neither is refused, including a discretionary
/// [`Purpose::Exit`] and a planned [`Purpose::Reduce`] — the same line check 2
/// draws on unreadable account truth, for the same reason: a reduce sized
/// against a quantity we cannot confirm is an order against a book we cannot
/// read. What is refused here becomes the reconcile path of IMP-40 §11.
///
/// A missing [`PositionTruth`] refuses **every** broker order, the protection
/// fallback included ([`DenyReason::PositionTruthMissing`], escalating).
///
/// This is `IMP-CODE-RULES` §10 read strictly: required truth that could not be
/// read is not a neutral value, and it is not a weaker `External` either. A
/// `None` proves less than
/// [`OwnershipStatus::External`](crate::reconcile::OwnershipStatus::External)
/// does — it cannot say the holding is `BOT_OWNED`, cannot say it is
/// `UNKNOWN_RECONCILED`, and cannot rule out that it is exactly the manual
/// orphan §18 quarantines. Since `External` is denied even for a protective
/// exit, permitting one on evidence that is strictly weaker would let a
/// broker-routed SELL liquidate a holding the bot never opened
/// (`GPT-AUTO-CHECK-8c-0006` P0-2). The carve-out of `STRATEGY.md` §14 belongs
/// to a *classified* ownership, so it is available only from a present truth
/// whose `protective_allowed` is `true`.
///
/// The refusal escalates: an exit that cannot be routed because ownership was
/// never classified is a condition an operator has to clear, not one the engine
/// can wait out (§17).
fn check_position_truth(
    intent: &PreflightIntent,
    truth: Option<&PositionTruth>,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    let Some(truth) = truth else {
        return Err(PreflightDeny::escalating(
            DenyReason::PositionTruthMissing,
            format!(
                "no position truth for {}; {} {} may not be routed to the broker \
                 before ownership is classified",
                intent.instrument(),
                intent.side().code(),
                intent.purpose().code()
            ),
        ));
    };

    if !truth.ownership_blocked() {
        return Ok(());
    }
    if intent.is_protective() && truth.protective_allowed() {
        push_once(warnings, Warn::ProtectiveOverride);
        return Ok(());
    }
    Err(PreflightDeny::new(
        DenyReason::OwnershipBlocked,
        format!(
            "{} is blocked as of {}; {} {} is not an allowed protective exit \
             (protective_allowed {})",
            intent.instrument(),
            truth.as_of_ns(),
            intent.side().code(),
            intent.purpose().code(),
            truth.protective_allowed()
        ),
    ))
}

/// Check 4 — this instrument's open orders must be reconciled.
///
/// `STRATEGY.md` §14 states the rule for the order FSM — "unknown 은 재발사 전
/// reconcile", "UNKNOWN 에서 재발사 금지" — and this is that rule where an order
/// is actually stopped. The six [`ReconcileState`]s split three ways:
///
/// * [`ReconcileState::Matched`], and no open order at all (`None`) — silent;
/// * [`ReconcileState::Lagging`] and [`ReconcileState::DivergedKnown`] — the
///   disagreement is bounded and its cause is named, so the order passes
///   carrying [`Warn::ReconcileLagging`];
/// * [`ReconcileState::DivergedUnknown`], [`ReconcileState::Recovering`] and
///   [`ReconcileState::ManualInterventionRequired`] — truth is being re-derived
///   or has been handed to a human. Only the allowed protective exit passes.
///
/// [`ReconcileState::ManualInterventionRequired`] denies with `escalate` set:
/// the state's own definition is that automation has given up and a human must
/// act, so a refusal that nobody is told about would be the wrong shape.
///
/// The state first, then the answer's age (FIX-1021 A2): a state that passes on
/// an answer past its age ([`PositionTruth::stale`]) refuses every order but the
/// allowed protective exit, `TRUTH_STALE` — the same carve-out.
fn check_reconcile_state(
    intent: &PreflightIntent,
    truth: Option<&PositionTruth>,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    let Some(truth) = truth else {
        return Ok(());
    };
    let protected = intent.is_protective() && truth.protective_allowed();
    match truth.reconcile_state() {
        None | Some(ReconcileState::Matched) => {}
        Some(ReconcileState::Lagging | ReconcileState::DivergedKnown) => {
            push_once(warnings, Warn::ReconcileLagging);
        }
        Some(
            state @ (ReconcileState::DivergedUnknown
            | ReconcileState::Recovering
            | ReconcileState::ManualInterventionRequired),
        ) => {
            if protected {
                push_once(warnings, Warn::ProtectiveOverride);
                return Ok(());
            }
            let detail = format!(
                "{} is {} as of {}; {} {} may not be fired before reconcile",
                intent.instrument(),
                state.code(),
                truth.as_of_ns(),
                intent.side().code(),
                intent.purpose().code()
            );
            return Err(if state == ReconcileState::ManualInterventionRequired {
                PreflightDeny::escalating(DenyReason::ReconcilePending, detail)
            } else {
                PreflightDeny::new(DenyReason::ReconcilePending, detail)
            });
        }
    }
    if truth.is_stale() {
        if protected {
            push_once(warnings, Warn::ProtectiveOverride);
            return Ok(());
        }
        return Err(PreflightDeny::new(
            DenyReason::TruthStale,
            format!(
                "{}'s broker truth as of {} is past its age; {} {} may not be fired on it",
                intent.instrument(),
                truth.as_of_ns(),
                intent.side().code(),
                intent.purpose().code()
            ),
        ));
    }
    Ok(())
}

/// Check 5 — execution mode crossed with approval evidence (`STRATEGY.md` §14).
///
/// `REPLAY`, `SHADOW` and `LIVE_DRY_RUN` earn a [`Route::Shadow`] permit: the
/// order path is exercised in full but nothing may reach a broker, which is why
/// a shadow permit is still a permit and not a deny. `LIMITED_LIVE` and
/// `PRODUCTION_LIVE` earn [`Route::Broker`] only with complete evidence
/// **for the intent's own account** (`STAGE-BOUNDARIES.md` §9-2: ON is per
/// account) — with one carve-out: an order that adds no risk passes on a
/// declared live account (`enable_trading`) whose ON is off or unreadable when
/// execd's book holds a live-filled lot of the pair (`live_holding`), carrying
/// [`Warn::LiveApprovalRiskReducingOnly`] — OFF stops new risk, never the
/// protection of a held lot (`AGENTS.md` §2), as an engaged kill does at
/// check 1. `PAPER` earns [`Route::Broker`] only with a complete
/// [`PaperVenueAuthority`] covering the intent's account; the two kinds of
/// evidence never substitute for each other.
fn check_mode_approval(
    intent: &PreflightIntent,
    approval: &ApprovalEvidence,
    paper: Option<&PaperVenueAuthority>,
    warnings: &mut Vec<Warn>,
) -> Result<Route, PreflightDeny> {
    match intent.execution_mode() {
        ExecutionMode::Paper => match paper {
            Some(authority) if authority.is_complete() && authority.covers(intent.account_id()) => {
                Ok(Route::Broker)
            }
            Some(authority) => Err(PreflightDeny::new(
                DenyReason::PaperAuthorityMissing,
                format!(
                    "PAPER needs a {} authority for account {} with submit on and an \
                     approver, got account {} / submit {} / approver {}",
                    authority.venue().code(),
                    intent.account_id(),
                    authority.account_id(),
                    authority.submit_enabled(),
                    authority.approved_by().unwrap_or("<none>")
                ),
            )),
            None => Err(PreflightDeny::new(
                DenyReason::PaperAuthorityMissing,
                format!(
                    "PAPER needs a paper venue authority for account {}; none supplied \
                     (live approval does not authorize a paper submit)",
                    intent.account_id()
                ),
            )),
        },
        ExecutionMode::Replay | ExecutionMode::Shadow | ExecutionMode::LiveDryRun => {
            Ok(Route::Shadow)
        }
        ExecutionMode::LimitedLive | ExecutionMode::ProductionLive => {
            let covered = approval.covers(intent.account_id());
            if covered && approval.is_complete() {
                Ok(Route::Broker)
            } else if covered
                && approval.enable_trading()
                && approval.live_holding()
                && !intent.adds_risk()
                && approval
                    .live_open_qty()
                    .is_none_or(|open| qty_within(intent.qty(), open))
            {
                push_once(warnings, Warn::LiveApprovalRiskReducingOnly);
                Ok(Route::Broker)
            } else {
                Err(PreflightDeny::new(
                    DenyReason::ApprovalMissing,
                    format!(
                        "{} for account {} needs that account's enable_trading + confirm_live + \
                         approver, got account {} / {} / {} / {} (live holding {}, open {:?}, \
                         order qty {:?})",
                        intent.execution_mode().code(),
                        intent.account_id(),
                        approval.account_id().unwrap_or("<none>"),
                        approval.enable_trading(),
                        approval.confirm_live(),
                        approval.approved_by().unwrap_or("<none>"),
                        approval.live_holding(),
                        approval.live_open_qty(),
                        intent.qty()
                    ),
                ))
            }
        }
    }
}

/// Whether `qty` is at most `open`, compared at the finer of the two scales
/// (a scale that cannot be reached compares as not within).
fn qty_within(qty: Qty, open: Qty) -> bool {
    let scale = qty.scale().max(open.scale());
    match (qty.normalize_to(scale), open.normalize_to(scale)) {
        (Ok(qty), Ok(open)) => qty.raw() <= open.raw(),
        _ => false,
    }
}

/// Check 6 — the session must be open and the broker able to take orders.
fn check_session_capability(broker: &BrokerSnapshot) -> Result<(), PreflightDeny> {
    if !broker.session_open() {
        return Err(PreflightDeny::new(
            DenyReason::SessionClosed,
            format!(
                "session closed as of observed_at_ns {}",
                broker.observed_at_ns()
            ),
        ));
    }
    if !broker.order_capability() {
        return Err(PreflightDeny::new(
            DenyReason::OrderCapabilityDown,
            format!(
                "broker order capability down as of observed_at_ns {}",
                broker.observed_at_ns()
            ),
        ));
    }
    Ok(())
}

/// Check 7 — instrument tradability. `Unknown` refuses: an instrument whose
/// status could not be read is not an instrument that is known to trade.
fn check_instrument_status(broker: &BrokerSnapshot) -> Result<(), PreflightDeny> {
    match broker.instrument_status() {
        InstrumentStatus::Tradable => Ok(()),
        InstrumentStatus::Halted => Err(PreflightDeny::new(
            DenyReason::InstrumentHalted,
            "instrument is halted".to_string(),
        )),
        InstrumentStatus::Unknown => Err(PreflightDeny::new(
            DenyReason::InstrumentStatusUnknown,
            "broker did not report an instrument status".to_string(),
        )),
    }
}

/// Check 8 — market data quality and the three stale tiers of §17.
///
/// Quality is judged before age, because an age computed from a `MISSING` feed
/// is not an age:
///
/// * `HEALTHY` — silent; `DEGRADED` — [`Warn::MarketQualityDegraded`];
/// * `STALE` — an order that adds risk refuses ([`DenyReason::MarketQualityNotHealthy`]);
///   an order that only reduces a holding ([`PreflightIntent::reduces_holding`]) passes
///   carrying [`Warn::MarketStaleRiskReducingOnly`] — a take-profit or a planned reduce is
///   not held on the lane a late VI read marks `STALE` (2026-11-02: 138040's take-profit
///   refused 11 times in 7.5 minutes on a live socket and fresh quote). A `STALE` lane still
///   stops every marketable buy and add (`STRATEGY.md` §5-1 X-3: an unknown VI is never read
///   as clear; a resting new-risk limit is outside this check, FIX-1021), and check 13 still
///   judges the order's own quote when one is given: nothing stale is taken as fresh;
/// * `MISSING`, `UNSUPPORTED`, `CONFLICTED` — every order but the protective exit refuses.
///
/// The protective exit passes every quality carrying [`Warn::ProtectiveOverride`]. Then,
/// with `age = now − last_market_event`:
///
/// * `age < warn` — silent;
/// * `warn <= age < entry_block` — [`Warn::StaleWarn`];
/// * `entry_block <= age < escalate` — risk-adding orders refuse
///   ([`DenyReason::MarketStale`]); risk-reducing orders pass with the warning;
/// * `escalate <= age` — everything refuses with `escalate = true`, except the
///   protective fallback path, which passes carrying
///   [`Warn::OperatorEscalation`] so a human still hears about it.
///
/// A market event dated after `now` is a clock-order violation, not a
/// zero-age datum.
fn check_market_freshness(
    intent: &PreflightIntent,
    market: &MarketState,
    approval: &ApprovalEvidence,
    now: PreflightClock,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    // FIX-1021 §2-4: a resting new-risk LIMIT is judged by its own price, not the market's age.
    if intent.is_resting_new_risk() {
        return Ok(());
    }
    let protective = intent.is_protective();

    match market.quality() {
        Quality::Healthy => {}
        Quality::Degraded => warnings.push(Warn::MarketQualityDegraded),
        Quality::Stale if !protective && intent.reduces_holding(approval) => {
            push_once(warnings, Warn::MarketStaleRiskReducingOnly);
        }
        other => {
            if !protective {
                return Err(PreflightDeny::new(
                    DenyReason::MarketQualityNotHealthy,
                    format!("market data quality is {}", other.code()),
                ));
            }
            push_once(warnings, Warn::ProtectiveOverride);
        }
    }

    let Some(age_ns) = now.now_ns().checked_sub(market.last_market_event_ns()) else {
        return Err(PreflightDeny::new(
            DenyReason::NumericOverflow,
            "market age computation left i64".to_string(),
        ));
    };
    if age_ns < 0 {
        return Err(PreflightDeny::new(
            DenyReason::ClockOrderViolation,
            format!(
                "last market event {} is after now {}",
                market.last_market_event_ns(),
                now.now_ns()
            ),
        ));
    }

    let tiers = market.stale();
    if age_ns >= tiers.escalate_ns() {
        if !protective {
            return Err(PreflightDeny::escalating(
                DenyReason::MarketStale,
                format!(
                    "market data {age_ns}ns old, escalation tier {}ns",
                    tiers.escalate_ns()
                ),
            ));
        }
        warnings.push(Warn::StaleWarn);
        push_once(warnings, Warn::ProtectiveOverride);
        warnings.push(Warn::OperatorEscalation);
        return Ok(());
    }
    if age_ns >= tiers.entry_block_ns() {
        if intent.adds_risk() {
            return Err(PreflightDeny::new(
                DenyReason::MarketStale,
                format!(
                    "market data {age_ns}ns old, new-risk tier {}ns",
                    tiers.entry_block_ns()
                ),
            ));
        }
        warnings.push(Warn::StaleWarn);
        if protective {
            push_once(warnings, Warn::ProtectiveOverride);
        }
        return Ok(());
    }
    if age_ns >= tiers.warn_ns() {
        warnings.push(Warn::StaleWarn);
    }
    Ok(())
}

/// Appends `warn` unless it is already recorded, so the protective override is
/// stated once however many conditions invoked it.
fn push_once(warnings: &mut Vec<Warn>, warn: Warn) {
    if !warnings.contains(&warn) {
        warnings.push(warn);
    }
}

/// Check 9 — quantity strictly positive.
fn check_qty_positive(intent: &PreflightIntent) -> Result<(), PreflightDeny> {
    if intent.qty().raw() <= 0 {
        return Err(PreflightDeny::new(
            DenyReason::QtyNotPositive,
            format!(
                "qty must be > 0, got raw {} at scale {}",
                intent.qty().raw(),
                intent.qty().scale()
            ),
        ));
    }
    Ok(())
}

/// Check 10 — the lot grid and the tick grid.
///
/// Quantity must be whole shares (`scale == 0`) and a multiple of the broker's
/// lot. A limit order must carry a price and that price must already sit on the
/// market's tick grid; `stock_data::tick::is_tick_aligned` owns the KRX / Rule
/// 612 tables, so no threshold is restated here. An unaligned price is refused,
/// never rounded: rounding would submit a price the strategy did not choose.
fn check_tick_lot(intent: &PreflightIntent, broker: &BrokerSnapshot) -> Result<(), PreflightDeny> {
    let qty = intent.qty();
    if qty.scale() != 0 {
        return Err(PreflightDeny::new(
            DenyReason::QtyNotLotAligned,
            format!(
                "qty must be whole shares (scale 0), got scale {}",
                qty.scale()
            ),
        ));
    }
    if qty.raw() % broker.lot_size() != 0 {
        return Err(PreflightDeny::new(
            DenyReason::QtyNotLotAligned,
            format!(
                "qty {} is not a multiple of lot {}",
                qty.raw(),
                broker.lot_size()
            ),
        ));
    }

    match intent.kind() {
        PreflightOrderKind::Market => {
            if intent.limit_price().is_some() {
                return Err(PreflightDeny::new(
                    DenyReason::LimitPriceUnexpected,
                    "a MARKET order must not carry a limit price".to_string(),
                ));
            }
            Ok(())
        }
        PreflightOrderKind::Limit => {
            let Some(price) = intent.limit_price() else {
                return Err(PreflightDeny::new(
                    DenyReason::LimitPriceMissing,
                    "a LIMIT order must carry a limit price".to_string(),
                ));
            };
            match is_tick_aligned(intent.market(), price) {
                Err(err) => Err(PreflightDeny::new(
                    DenyReason::LimitPriceInvalid,
                    format!("limit price cannot be checked against the tick grid: {err}"),
                )),
                Ok(false) => Err(PreflightDeny::new(
                    DenyReason::PriceNotTickAligned,
                    format!(
                        "limit price raw {} at scale {} is off the {} tick grid",
                        price.raw(),
                        price.scale(),
                        intent.market().code()
                    ),
                )),
                Ok(true) => check_daily_limit(intent, price),
            }
        }
    }
}

/// Check 10's band test (review D-5): a `LIMIT` outside the session's daily
/// price limits is refused. A protective exit is never refused here — the
/// protection fallback and a person's protective command go out whatever the
/// band says (lead 46, D-5-BAND condition 2); a `MARKET` order has no price
/// to test. No band, or one on another scale than the price, refuses nothing:
/// the band is the planner's knowledge, not a requirement.
fn check_daily_limit(intent: &PreflightIntent, price: Price) -> Result<(), PreflightDeny> {
    let Some(band) = intent.price_band() else {
        return Ok(());
    };
    if intent.is_protective()
        || band.lower.scale() != price.scale()
        || band.upper.scale() != price.scale()
        || (band.lower.raw()..=band.upper.raw()).contains(&price.raw())
    {
        return Ok(());
    }
    Err(PreflightDeny::new(
        DenyReason::PriceOutsideDailyLimit,
        format!(
            "limit price raw {} is outside the session's daily limits {}..={} (scale {})",
            price.raw(),
            band.lower.raw(),
            band.upper.raw(),
            price.scale()
        ),
    ))
}

/// Check 11 — uncommitted cash must cover a buy.
///
/// Sells are skipped: a sell releases capital rather than consuming it.
/// The comparison is `qty × price <= cash_available − cash_reserved`, all in
/// integer [`Fixed`] arithmetic, and an exact equality passes. A market buy
/// prices against the ask, so a market buy with no quote refuses with
/// [`DenyReason::QuoteRequired`] here rather than reaching check 13 with an
/// invented price.
fn check_buying_power(
    intent: &PreflightIntent,
    quote: Option<&PreflightQuote>,
    account: &CapitalAccountSnapshot,
) -> Result<(), PreflightDeny> {
    if intent.side() != Side::Buy {
        return Ok(());
    }

    let price = match intent.kind() {
        PreflightOrderKind::Limit => intent.limit_price().ok_or_else(|| {
            PreflightDeny::new(
                DenyReason::LimitPriceMissing,
                "a LIMIT order must carry a limit price".to_string(),
            )
        })?,
        PreflightOrderKind::Market => quote
            .ok_or_else(|| {
                PreflightDeny::new(
                    DenyReason::QuoteRequired,
                    "a MARKET buy needs an ask to be sized against".to_string(),
                )
            })?
            .ask(),
    };

    let notional_raw = price.raw().checked_mul(intent.qty().raw()).ok_or_else(|| {
        PreflightDeny::new(
            DenyReason::NumericOverflow,
            format!("notional {} x {} left i64", price.raw(), intent.qty().raw()),
        )
    })?;
    // `qty` is whole shares (check 10), so the product stays on the price grid.
    let notional = Money::new(notional_raw, price.scale()).map_err(|err| {
        PreflightDeny::new(
            DenyReason::NumericOverflow,
            format!("notional is not representable: {err}"),
        )
    })?;

    let budget = sub_money(account.cash_available(), account.cash_reserved())?;
    if compare_money(notional, budget)? == core::cmp::Ordering::Greater {
        return Err(PreflightDeny::new(
            DenyReason::InsufficientBuyingPower,
            format!(
                "notional raw {} at scale {} exceeds available raw {} minus reserved raw {}",
                notional.raw(),
                notional.scale(),
                account.cash_available().raw(),
                account.cash_reserved().raw()
            ),
        ));
    }
    Ok(())
}

/// Re-expresses two amounts at the finer of their two scales.
///
/// Only widening is ever done, so no digit is dropped; a widening that leaves
/// `i64` is [`DenyReason::NumericOverflow`], never a truncation.
fn common_scale(left: Fixed, right: Fixed) -> Result<(Fixed, Fixed), PreflightDeny> {
    let scale = left.scale().max(right.scale());
    let widen = |value: Fixed| {
        value.normalize_to(scale).map_err(|err| {
            PreflightDeny::new(
                DenyReason::NumericOverflow,
                format!("cannot express raw {} at scale {scale}: {err}", value.raw()),
            )
        })
    };
    Ok((widen(left)?, widen(right)?))
}

/// `left − right` at a shared scale.
fn sub_money(left: Money, right: Money) -> Result<Money, PreflightDeny> {
    let (left, right) = common_scale(left, right)?;
    let raw = left.raw().checked_sub(right.raw()).ok_or_else(|| {
        PreflightDeny::new(
            DenyReason::NumericOverflow,
            format!("{} - {} left i64", left.raw(), right.raw()),
        )
    })?;
    Money::new(raw, left.scale()).map_err(|err| {
        PreflightDeny::new(
            DenyReason::NumericOverflow,
            format!("difference is not representable: {err}"),
        )
    })
}

/// Orders two amounts at a shared scale.
fn compare_money(left: Money, right: Money) -> Result<core::cmp::Ordering, PreflightDeny> {
    let (left, right) = common_scale(left, right)?;
    Ok(left.raw().cmp(&right.raw()))
}

/// Check 12 — the intent must have been built on the current revision of the
/// position it trades, so a fill that landed between decision and submit
/// cannot be traded over.
///
/// The position is the lot: every lot the intent names must still be at the
/// revision the intent expected (the first that is not, in id order, is the
/// one reported). A fill on another lot of the account moves nothing here. An
/// intent that names no lot is held to the account-wide revision.
fn check_position_revision(
    intent: &PreflightIntent,
    account: &CapitalAccountSnapshot,
) -> Result<(), PreflightDeny> {
    let expected = intent.expected_position_revision();
    if intent.lots().is_empty() {
        if expected != account.position_revision() {
            return Err(PreflightDeny::new(
                DenyReason::StalePositionRevision,
                format!(
                    "intent expected position revision {expected}, account is at {}",
                    account.position_revision()
                ),
            ));
        }
        return Ok(());
    }
    for lot in intent.lots() {
        let current = account.position_revision_of(lot);
        if expected != current {
            return Err(PreflightDeny::new(
                DenyReason::StalePositionRevision,
                format!("intent expected position revision {expected}, lot {lot} is at {current}"),
            ));
        }
    }
    Ok(())
}

/// Check 13 — quote presence, age and quality.
///
/// A market order needs a quote. A limit order carries its own price and may
/// pass without one; but a quote that *is* supplied is held to the same
/// standard either way, because a known-bad book is not evidence of anything.
///
/// # The protective sell
///
/// One order passes a quote it cannot use: a [`Purpose::ProtectiveExit`]
/// `SELL`, sent as a `MARKET` or a `LIMIT` order
/// ([`PreflightIntent::quote_exempt`]; the `LIMIT` since the lead's T2
/// decision of 2026-10-18 — a person's protective `REDUCE` / `EXIT` is a limit
/// order since T2.6). It prices nothing against the book — check 11 skips a
/// sell, a market order has no limit to place and a limit order's own price
/// bounds its fill — so an absent, old or unhealthy quote does not decide
/// whether it may go, only that it goes without one. Refusing it would leave
/// the stop, or the person's exit, unexecutable at the moment the feed failed.
/// A protective `LIMIT` with no quote at all passes as every `LIMIT` does,
/// recording nothing (it overrides nothing). The frozen rules keep exits out
/// of the data gates: `STRATEGY.md` §8 kill row ("청산·보호 SELL 은 kill 게이트
/// 밖") and stale row (the stale tiers stop new entries and pyramiding, "청산
/// 무접촉"), §14 ("시장가는 … 보호 청산에만"), `plan/LIVE.md` IN-0059 ("보호
/// 축소/청산과 신규 위험 게이트 분리") and IMP-40 §17 ("protective policy는
/// fallback path"). §8's degradation row fails *new risk* closed on an
/// untrusted price; it does not hold a protective exit. Each condition it passes is recorded
/// — [`Warn::QuoteAbsent`], [`Warn::QuotePastTolerance`],
/// [`Warn::QuoteUnhealthy`] — followed by [`Warn::ProtectiveOverride`], so the
/// permit states what the exit left without.
///
/// The carve-out covers the book and nothing else:
///
/// * a quote dated after `now` is still [`DenyReason::ClockOrderViolation`], and
///   an age that leaves `i64` is still [`DenyReason::NumericOverflow`] — a
///   timestamp that runs backwards is evidence against the decision clock, not
///   a poor book, and check 8 refuses the same on the market event for every
///   purpose;
/// * every earlier check has already run on it: account identity, position
///   truth and ownership, mode and approval, session and capability,
///   instrument status, the market clock, quantity and lot, and position
///   revision refuse it exactly as before;
/// * a discretionary `EXIT`, a planned `REDUCE` (a take-profit among them),
///   and every `BUY` keep all three refusals, of either order type.
fn check_quote_freshness(
    intent: &PreflightIntent,
    market: &MarketState,
    quote: Option<&PreflightQuote>,
    now: PreflightClock,
    warnings: &mut Vec<Warn>,
) -> Result<(), PreflightDeny> {
    // FIX-1021 §2-4: a resting new-risk LIMIT reads no quote.
    if intent.is_resting_new_risk() {
        return Ok(());
    }
    let exempt = intent.quote_exempt();

    let Some(quote) = quote else {
        return match intent.kind() {
            PreflightOrderKind::Limit => Ok(()),
            PreflightOrderKind::Market if exempt => {
                warnings.push(Warn::QuoteAbsent);
                push_once(warnings, Warn::ProtectiveOverride);
                Ok(())
            }
            PreflightOrderKind::Market => Err(PreflightDeny::new(
                DenyReason::QuoteRequired,
                "a MARKET order requires a quote".to_string(),
            )),
        };
    };

    let Some(age_ns) = now.now_ns().checked_sub(quote.as_of_ns()) else {
        return Err(PreflightDeny::new(
            DenyReason::NumericOverflow,
            "quote age computation left i64".to_string(),
        ));
    };
    if age_ns < 0 {
        return Err(PreflightDeny::new(
            DenyReason::ClockOrderViolation,
            format!(
                "quote as_of {} is after now {}",
                quote.as_of_ns(),
                now.now_ns()
            ),
        ));
    }
    // Every other order stops at the first condition, age before quality. The
    // exempt order runs both and records each one that holds, so a quote that
    // is old *and* unhealthy is stated as both.
    let tolerance = market.stale().quote_ns();
    let mut overridden = false;
    if age_ns > tolerance {
        if !exempt {
            return Err(PreflightDeny::new(
                DenyReason::QuoteStale,
                format!("quote {age_ns}ns old, tolerance {tolerance}ns"),
            ));
        }
        warnings.push(Warn::QuotePastTolerance);
        overridden = true;
    }
    if quote.quality() != Quality::Healthy {
        if !exempt {
            return Err(PreflightDeny::new(
                DenyReason::QuoteQualityNotHealthy,
                format!("quote quality is {}", quote.quality().code()),
            ));
        }
        warnings.push(Warn::QuoteUnhealthy);
        overridden = true;
    }
    if overridden {
        push_once(warnings, Warn::ProtectiveOverride);
    }
    Ok(())
}
