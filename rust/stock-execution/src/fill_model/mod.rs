//! `EXECUTION_SHADOW` fill models — the counterfactual half of Shadow
//! (`IMP-80-SHADOW.md` §3–§7, `STRATEGY.md` §11 3-arm, §14 "Shadow 2종").
//!
//! An [`OrderIntent`] plus a [`MarketPath`] plus a
//! [`FillContext`] go in; a [`FillOutcome`] comes out. There is no broker, no
//! socket, no filesystem and **no clock**: every instant in this module is a
//! datum carried by the tape or by the intent (`IMP-CODE-RULES.md` §4, §12).
//!
//! # The three arms
//!
//! `STRATEGY.md` §11 requires the same intent to be priced three ways so that
//! decision quality and execution quality can be told apart, and promotion
//! (LIVE-8) reads the pessimistic two:
//!
//! | arm | latency | price | size | a datum the tape lacks |
//! |---|---|---|---|---|
//! | [`IdealFillModel`] | none | mid / limit | unlimited | no usable quote: the print, at the print's precision; no auction price: nothing at that point |
//! | [`RealisticFillModel`] | decision + submit | opposite touch + impact, rounded against us; a resting limit fills at its own price | displayed size, carried over points; a resting limit takes print volume past the queue ahead of it ([`REALISTIC_FILL_RULE_ID`]) | no usable quote: a MARKET takes the print + impact, a LIMIT rests and fills only through; no impact hint, or no auction price: nothing at that point |
//! | [`StressedFillModel`] | latency x k | spread x k, then as realistic | as realistic, / k | as realistic |
//!
//! Every arm reports [`FillOutcome::precision`] and never the word "EXACT"
//! (`IMP-80` §5). Where evidence is missing the model leaves the order
//! unfilled, with a note that says why, and where the input cannot be read it
//! **refuses** ([`FillModelError`]) — it never substitutes a value, because a
//! fabricated fill is the one failure mode that makes a Shadow P&L worthless.
//!
//! A *usable* quote is one whose quality is `HEALTHY` — the bar preflight
//! check 13 holds a supplied quote to. Every arm reads only a usable quote: a
//! MARKET order without one executes against the point's print, because a
//! market order does not wait for a book, and a LIMIT order without one cannot
//! be judged marketable and waits for a print through its price.
//!
//! # A KRX VI call
//!
//! A `VI` point is a single-price call, not a halt: nothing matches
//! continuously, the order stays live, and the call ends in one match. Its
//! price is not on the tape, so every arm takes the first print at or after
//! the call began in its place (`ViCall`, [`Reason::ViUncrossApproximated`],
//! `[U]`): a LIMIT whose price that print satisfies fills there, at the print,
//! for its whole remainder; a MARKET fills there at the print — plus the
//! square-root impact on the realistic and stressed arms, as a quote-less
//! MARKET order is priced off a print — for its whole remainder. A protective
//! sell is no exception: nothing fills it inside a call. Like an auction fill,
//! the match applies no spread, size or adverse-selection lever of a
//! [`StressProfile`]; the stressed arm's longer latency still decides which
//! point the order meets.
//!
//! # Conservation
//!
//! Every outcome satisfies `sum(fills.qty) == filled <= intent.qty`, checked in
//! [`FillOutcome::new`]. [`Remainder`] then says what became of
//! `intent.qty - filled`.
//!
//! # What is deliberately not here
//!
//! Calibration (`IMP-80` §8), the shadow result schema (§13) and the divergence
//! ledger (§12) are consumers of this module, not part of it. Nothing here
//! reads or writes them.

use stock_data::cost::{KrCostModel, UsCostModel, buy_cost_us, sell_cost_us};
use stock_data::tick::round_to_market_tick;
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::numeric::{MAX_SCALE, Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_position::Side;
use thiserror::Error;

use crate::order::{OrderIntent, OrderKind, TimeInForce};

/// Declares a contract enum: stable `code()`, `Display` and `ALL` in
/// declaration order.
///
/// `stock-domain`, `stock-position` and `crate::preflight` each keep their own
/// crate-private copy for the same reason: this is a fourth copy of the
/// *macro*, not of any enum. Every enum it declares below is this module's own.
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

pub mod ideal;
pub mod market_path;
pub mod realistic;
pub mod stressed;

pub use ideal::IdealFillModel;
pub use market_path::{
    MarketPath, MarketPoint, PrecisionTier, QuoteSnapshot, SessionPhase, Trade, TradeOrigin,
};
pub use realistic::{
    BOUCHAUD_Y_PPM, MAX_CARRY_POINTS, REALISTIC_FILL_RULE_ID, RealisticFillModel, TAKER_IMPACT_PPM,
    impact_ppm,
};
pub use stressed::{StressProfile, StressedFillModel};

// ───────────────────────────────────────────────────────────── numbers

/// One part per million, the unit every ratio in this module is stated in.
///
/// `IMP-CODE-RULES.md` §3 bans `f64` for anything that reaches a price; ppm is
/// the integer denominator that replaces it. `1_000_000` ppm is "no change".
pub const PPM: i64 = 1_000_000;

/// A non-negative ratio in parts per million.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub struct Ppm(i64);

impl Ppm {
    /// The neutral ratio, `1.0`.
    pub const ONE: Ppm = Ppm(PPM);

    /// Builds a ratio, refusing a negative value.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] when `value < 0`.
    pub fn new(value: i64) -> Result<Ppm, FillModelError> {
        if value < 0 {
            return Err(FillModelError::invalid_field(
                "ppm",
                format!("must be >= 0, got {value}"),
            ));
        }
        Ok(Ppm(value))
    }

    /// The validated value in ppm.
    pub const fn get(self) -> i64 {
        self.0
    }
}

impl core::fmt::Display for Ppm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}ppm", self.0)
    }
}

// ───────────────────────────────────────────────────────────── vocabulary

code_enum! {
    /// Which of the three simulations produced an outcome (`IMP-80` §9).
    pub enum Arm {
        /// Optimistic bound: no latency, no impact, no queue.
        Ideal => "IDEAL",
        /// The headline arm for promotion together with [`Arm::Stressed`].
        Realistic => "REALISTIC",
        /// Realistic under a declared [`StressProfile`].
        Stressed => "STRESSED",
    }
}

code_enum! {
    /// Why an unfilled remainder was cancelled.
    pub enum CancelCause {
        /// Time in force `IOC`: whatever was not immediately executable.
        Ioc => "IOC",
        /// Time in force `FOK`: the whole order, because it was not all
        /// immediately executable.
        Fok => "FOK",
        /// `DAY` order still resting when [`FillContext::session_end_ns`] passed.
        SessionEnd => "SESSION_END",
        /// The strategy's own deadline passed first
        /// ([`FillContext::strategy_expiry_ns`]).
        StrategyExpiry => "STRATEGY_EXPIRY",
        /// A modelling boundary, not a venue event: a MARKET order still had a
        /// remainder after [`MAX_CARRY_POINTS`] points. The model stops walking
        /// the book rather than inventing depth it never saw.
        CarryExhausted => "CARRY_EXHAUSTED",
    }
}

/// What became of the quantity that did not fill.
///
/// [`Remainder::Filled`] is not in the `IMP-80` §3 sketch, which lists only the
/// non-empty cases; it is named here rather than overloading one of the other
/// three, because "nothing left" and "nothing filled" must never read alike.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Remainder {
    /// No remainder: the order filled in full.
    Filled,
    /// Still resting when the tape ran out, before any deadline.
    Open,
    /// Cancelled, for the stated reason.
    Cancelled(CancelCause),
    /// Nothing filled and nothing cancelled: the tape carries no point at or
    /// after the effective submission instant, so the model has no evidence
    /// either way. Not a no-fill *result* — a no-fill *verdict refused*.
    NoFill,
}

impl Remainder {
    /// Stable contract string; a cancel reads as `CANCELLED:<cause>`.
    pub fn code(self) -> String {
        match self {
            Remainder::Filled => "FILLED".to_string(),
            Remainder::Open => "OPEN".to_string(),
            Remainder::Cancelled(cause) => format!("CANCELLED:{}", cause.code()),
            Remainder::NoFill => "NO_FILL".to_string(),
        }
    }
}

code_enum! {
    /// A deterministic note about how an outcome was reached.
    ///
    /// Notes are evidence, not free text: every assumption a model made that a
    /// reader could otherwise mistake for a measurement gets one. They appear
    /// in the order the model reached them, each at most once.
    pub enum Reason {
        /// The tape had no quote anywhere; prices come from prints.
        PrecisionTradeOnly => "PRECISION_TRADE_ONLY",
        /// The tape had only bar-derived prices (`IMP-80` §5).
        PrecisionBarOnly => "PRECISION_BAR_ONLY",
        /// No point at or after the effective submission instant.
        NoExecutablePoint => "NO_EXECUTABLE_POINT",
        /// A halt or price-lock point was skipped; the order stayed live.
        TradingSuspended => "TRADING_SUSPENDED",
        /// A point inside a KRX VI single-price call — or one the VI source
        /// still called a call after the print that stood in for its match —
        /// was skipped: nothing matches continuously in a call, and the order
        /// stayed live for the call's single price ([`ViCall`]).
        ViSinglePriceCall => "VI_SINGLE_PRICE_CALL",
        /// The order was live through a VI call and met the call's match. The
        /// tape carries no single price for a VI call, so the **first print at
        /// or after the call began** stands in for it — a call prints nothing
        /// until it matches, so that print is the match or the first trade
        /// after it. `[U]`: an approximation, not the call's price. The order
        /// was matched there at that one price — a LIMIT whose price the print
        /// satisfied, a MARKET at the print plus the arm's impact — for its
        /// whole remainder ([`Reason::AuctionSizeUnknown`]), or not at all.
        ViUncrossApproximated => "VI_UNCROSS_APPROXIMATED",
        /// The VI source no longer called a call, but no print had shown the
        /// call's match yet: the point filled nothing — a book there is not
        /// the single price — and the order waited for the first print.
        ViUncrossUnobserved => "VI_UNCROSS_UNOBSERVED",
        /// A pre-open point was skipped: orders rest, nothing matches.
        PreOpenNotExecutable => "PRE_OPEN_NOT_EXECUTABLE",
        /// A closed-session point was skipped even though it carried a print —
        /// the daily close is not a fillable price (`IMP-80` §6).
        ClosedSessionIgnored => "CLOSED_SESSION_IGNORED",
        /// A continuous point of another session than the order's was skipped:
        /// a regular order at an after-market print, or an extended-session
        /// order at a regular one (정민님 결정 ⑦).
        OtherSessionIgnored => "OTHER_SESSION_IGNORED",
        /// A fill came from a single auction price, not from the book.
        AuctionFill => "AUCTION_FILL",
        /// The auction had no size datum, so the whole remainder was assumed
        /// to match. An assumption, stated.
        AuctionSizeUnknown => "AUCTION_SIZE_UNKNOWN",
        /// A live order met an auction call whose price the tape does not
        /// carry. The auction may well have matched it, but nothing about that
        /// was observed and `IMP-80` §6 forbids reading it off the regular
        /// book, so the point filled nothing and the order stayed live.
        AuctionUnobserved => "AUCTION_UNOBSERVED",
        /// The opposite touch at the effective instant differed from the one at
        /// submission: the latency window moved the price.
        LatencyMove => "LATENCY_MOVE",
        /// A size-aware impact term was added to the touch, or to the print a
        /// MARKET order without a usable quote took.
        MarketImpactApplied => "MARKET_IMPACT_APPLIED",
        /// A MARKET order met a continuous point with no quote, or with one
        /// that is not `HEALTHY`: it took that point's print — price plus
        /// impact, capped at the print's size — and nothing where the point
        /// printed nothing. The outcome's precision is the print's tier.
        MarketWithoutQuote => "MARKET_WITHOUT_QUOTE",
        /// A MARKET order met a point with no volume or no volatility hint.
        /// Its price carries the impact term, and a missing datum is not a
        /// zero: that point filled nothing and the order stayed live.
        LiquidityHintMissing => "LIQUIDITY_HINT_MISSING",
        /// A LIMIT order met a continuous point with no quote, or with one that
        /// is not `HEALTHY`: nothing says it could have crossed, so it rested,
        /// and the point said nothing about the queue at its price
        /// ([`REALISTIC_FILL_RULE_ID`]).
        LimitWithoutQuote => "LIMIT_WITHOUT_QUOTE",
        /// The quoted spread was widened by a [`StressProfile`].
        SpreadWidened => "SPREAD_WIDENED",
        /// Displayed size — and what a resting limit or a quote-less MARKET
        /// order takes from a print — was divided by a [`StressProfile`].
        LiquidityReduced => "LIQUIDITY_REDUCED",
        /// The point a limit first met also printed at or through its price.
        /// Whether that print came before or after the order arrived is not on
        /// the tape, so it is not counted ([`REALISTIC_FILL_RULE_ID`]).
        PrintAtArrivalIgnored => "PRINT_AT_ARRIVAL_IGNORED",
        /// A print at a resting limit's own price went first to the size ahead
        /// of the order — the size shown when it joined, capped by every later
        /// sight of its price — and the order took only what the print left
        /// over, if anything ([`REALISTIC_FILL_RULE_ID`]).
        QueueAheadConsumed => "QUEUE_AHEAD_CONSUMED",
        /// A print traded through a resting limit. Price-time priority empties
        /// the order's price level first, so the order filled at its limit, up
        /// to that print's size ([`REALISTIC_FILL_RULE_ID`]).
        LimitTradedThrough => "LIMIT_TRADED_THROUGH",
        /// A print at a resting limit's own price was not counted: no usable
        /// quote had shown that price at the best yet, so the size ahead of the
        /// order was never shown ([`REALISTIC_FILL_RULE_ID`]).
        QueueUnobservable => "QUEUE_UNOBSERVABLE",
        /// A bar summary at a resting limit's own price was not counted: an
        /// interval cannot be ordered against a queue (`IMP-80` §5,
        /// [`REALISTIC_FILL_RULE_ID`]).
        BarPrintAtLimit => "BAR_PRINT_AT_LIMIT",
        /// A resting limit filled and the stressed arm assumes the market kept
        /// moving against it by [`StressProfile::adverse_move`]
        /// (`IMP-80` §5 adverse-selection arm).
        AdverseSelectionAssumed => "ADVERSE_SELECTION_ASSUMED",
        /// A marketable limit crossed the spread and took the touch.
        LimitCrossedSpread => "LIMIT_CROSSED_SPREAD",
        /// A resting limit met a point with no print at or through its price.
        PriceMovedAway => "PRICE_MOVED_AWAY",
        /// A MARKET remainder outlived [`MAX_CARRY_POINTS`].
        MarketCarryExhausted => "MARKET_CARRY_EXHAUSTED",
        /// The tape ends before the order's deadline, so whether it would have
        /// filled later is unknown.
        PathEndsBeforeDeadline => "PATH_ENDS_BEFORE_DEADLINE",
    }
}

// ───────────────────────────────────────────────────────────── errors

/// Every way a fill model refuses.
///
/// There is no variant that means "carried on with a default". A refusal leaves
/// the caller with no outcome at all, which is the only honest answer when the
/// input cannot be read or the tape contradicts itself (`IMP-CODE-RULES.md`
/// §10). A datum the tape merely lacks — a quote, a liquidity hint, an auction
/// price — is not a refusal: the point prices nothing, a note says why, and the
/// order stays live.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FillModelError {
    /// A field failed its own validation.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// Two points shared an instant, or went backwards.
    #[error("market path must be strictly ascending by at_ns (violation at index {index})")]
    NonMonotonicPath {
        /// Index of the first offending point.
        index: usize,
    },

    /// Two fixed-point values that must share a scale did not.
    #[error("scale mismatch: {0}")]
    MixedScale(&'static str),

    /// Integer arithmetic left range. Refused rather than wrapped.
    #[error("arithmetic overflow in {0}")]
    Overflow(&'static str),

    /// The conservation equation `sum(fills.qty) == filled <= qty` was broken.
    #[error("fill conservation violated: {0}")]
    Conservation(&'static str),

    /// A `stock-data` kernel (tick grid, cost model) refused the value.
    #[error(transparent)]
    Kernel(#[from] stock_data::error::KernelError),

    /// A `stock-domain` contract refused the value.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

impl FillModelError {
    /// Builds an [`FillModelError::InvalidField`] without two `to_string()`
    /// calls at the site.
    pub fn invalid_field(field: &str, reason: impl Into<String>) -> FillModelError {
        FillModelError::InvalidField {
            field: field.to_string(),
            reason: reason.into(),
        }
    }
}

// ───────────────────────────────────────────────────────────── inputs

/// Market or limit, with the limit price attached where it belongs.
///
/// [`crate::order::OrderKind`] cannot carry the price (the order record keeps
/// them in separate fields so a broker message can be checked against both).
/// Here the pair is one value, so "LIMIT without a limit" is unrepresentable.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FillKind {
    /// Takes whatever the opposite side shows.
    Market,
    /// Fills at `limit` or better, or rests.
    Limit {
        /// Worst price this order accepts.
        limit: Price,
    },
}

impl FillKind {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            FillKind::Market => "MARKET",
            FillKind::Limit { .. } => "LIMIT",
        }
    }

    /// Limit price, when this is a limit order.
    pub const fn limit(self) -> Option<Price> {
        match self {
            FillKind::Market => None,
            FillKind::Limit { limit } => Some(limit),
        }
    }
}

/// What a fill model is asked to price.
///
/// A stripped [`OrderIntent`]: identity, account,
/// pins and revisions are the order ledger's business and would only let a fill
/// model depend on things a fill cannot see.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FillIntent {
    side: Side,
    kind: FillKind,
    qty: Qty,
    tif: TimeInForce,
    submitted_at_ns: i64,
    session: crate::OrderSession,
}

impl FillIntent {
    /// Builds an intent, refusing a non-positive or fractional quantity and a
    /// non-positive limit price.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a non-positive quantity or limit,
    /// or an auction-only time in force (`OPG`, `CLS`) — no arm here
    /// simulates an auction-only order, and pricing one as `DAY` would invent
    /// fills it could never get; [`FillModelError::MixedScale`] for a quantity
    /// that is not whole shares.
    pub fn new(
        side: Side,
        kind: FillKind,
        qty: Qty,
        tif: TimeInForce,
        submitted_at_ns: i64,
    ) -> Result<FillIntent, FillModelError> {
        if tif.is_auction_only() {
            return Err(FillModelError::invalid_field(
                "fill_intent.tif",
                format!("{} is auction-only; no fill model simulates it", tif.code()),
            ));
        }
        require_whole_shares("fill_intent.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(FillModelError::invalid_field(
                "fill_intent.qty",
                "must be greater than zero".to_string(),
            ));
        }
        if let Some(limit) = kind.limit() {
            require_positive_price("fill_intent.limit", limit)?;
        }
        Ok(FillIntent {
            side,
            kind,
            qty,
            tif,
            submitted_at_ns,
            session: crate::OrderSession::Regular,
        })
    }

    /// The same intent for `session` (정민님 결정 ⑦): it matches only at
    /// that session's points ([`SessionPhase::matches`]).
    #[must_use]
    pub const fn for_session(mut self, session: crate::OrderSession) -> FillIntent {
        self.session = session;
        self
    }

    /// The session the order is for.
    pub const fn session(self) -> crate::OrderSession {
        self.session
    }

    /// Buy or sell.
    pub const fn side(self) -> Side {
        self.side
    }

    /// Market or limit, with the limit price.
    pub const fn kind(self) -> FillKind {
        self.kind
    }

    /// Ordered quantity, whole shares.
    pub const fn qty(self) -> Qty {
        self.qty
    }

    /// How long the order lives.
    pub const fn tif(self) -> TimeInForce {
        self.tif
    }

    /// Instant the strategy released the order.
    pub const fn submitted_at_ns(self) -> i64 {
        self.submitted_at_ns
    }
}

impl From<(&OrderIntent, i64)> for FillIntent {
    /// Total by construction: [`OrderIntent::new`] already refuses a
    /// non-positive or fractional quantity, a `LIMIT` without a positive limit
    /// price and a `MARKET` carrying one, so nothing is left to validate here.
    ///
    /// The instant is the second half of the pair because an `OrderIntent` has
    /// no timestamp — submission time is the runtime's observation, not the
    /// intent's own field, and a fill model must never reach for a clock to
    /// supply it.
    ///
    /// The conversion lives on this side of the boundary on purpose:
    /// `crate::order` is not modified to know that a fill model exists.
    fn from((intent, submitted_at_ns): (&OrderIntent, i64)) -> FillIntent {
        let kind = match (intent.kind(), intent.limit_price()) {
            (OrderKind::Limit, Some(limit)) => FillKind::Limit { limit },
            // `OrderIntent::new` refuses `LIMIT` without a price, so this arm is
            // the MARKET case; it never silently drops a limit.
            _ => FillKind::Market,
        };
        FillIntent {
            side: intent.side(),
            kind,
            qty: intent.qty(),
            tif: intent.tif(),
            submitted_at_ns,
            session: intent.session(),
        }
    }
}

/// The fee schedule a simulated fill is charged at.
///
/// Wraps the existing `stock_data::cost` models rather than restating any rate:
/// `STRATEGY.md` §10 lives there, and a second copy would drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeeSchedule {
    /// KR cash equity: commission both sides, 증권거래세 on the sell.
    Kr(KrCostModel),
    /// US cash equity: commission both sides, SEC fee and TAF on the sell.
    Us(UsCostModel),
}

impl FeeSchedule {
    /// Which tick grid this schedule's market uses.
    pub const fn market(&self) -> MarketId {
        match self {
            FeeSchedule::Kr(_) => MarketId::Kr,
            FeeSchedule::Us(_) => MarketId::Us,
        }
    }

    /// Cost of one simulated fill of `qty` at `price`, on the side given.
    ///
    /// Per **fill**, never per aggregated quantity: the US TAF cap is per
    /// trade, so summing first would under-charge a split exit (the contract
    /// stated on [`sell_cost_us`]).
    ///
    /// Slippage is not charged here. It is already inside the fill price the
    /// model produced, and `stock_data::cost` states the same rule — charging
    /// it twice is the double-count that makes a Shadow P&L look worse than
    /// live for the wrong reason.
    ///
    /// # Errors
    ///
    /// [`FillModelError::Kernel`] for anything the cost model refuses,
    /// [`FillModelError::Overflow`] when the exact fee leaves `i64`.
    pub fn fill_fee(&self, side: Side, price: Price, qty: Qty) -> Result<Money, FillModelError> {
        require_whole_shares("fee.qty", qty)?;
        require_positive_price("fee.price", price)?;
        if qty.raw() <= 0 {
            return Err(FillModelError::invalid_field(
                "fee.qty",
                "must be greater than zero".to_string(),
            ));
        }
        match self {
            FeeSchedule::Us(model) => Ok(match side {
                Side::Buy => buy_cost_us(price, qty.raw(), model)?,
                Side::Sell => sell_cost_us(price, qty.raw(), model)?,
            }),
            // `stock_data::cost` exposes KR costs only as a round trip
            // (`realized_costs_kr`), which needs both legs; a simulated fill has
            // one. The rates are read from the same model — nothing is restated
            // — and only the multiplication happens here.
            FeeSchedule::Kr(model) => {
                let rate_scale = model.rate_scale();
                let cost_scale = price
                    .scale()
                    .checked_add(rate_scale)
                    .filter(|scale| *scale <= MAX_SCALE)
                    .ok_or(FillModelError::Overflow("fee.scale"))?;
                let notional = i128::from(price.raw())
                    .checked_mul(i128::from(qty.raw()))
                    .ok_or(FillModelError::Overflow("fee.notional"))?;

                let mut total = fee_term(notional, model.commission_rate(), rate_scale)?;
                if side == Side::Sell {
                    total = total
                        .checked_add(fee_term(notional, model.tax_rate(), rate_scale)?)
                        .ok_or(FillModelError::Overflow("fee.total"))?;
                }
                let raw =
                    i64::try_from(total).map_err(|_| FillModelError::Overflow("fee.total"))?;
                Ok(Money::new(raw, cost_scale)?)
            }
        }
    }
}

/// `notional * rate`, re-expressed at the schedule's widest rate scale.
///
/// Exact: the product sits at `price_scale + rate.scale()`, and widening to
/// `price_scale + rate_scale` multiplies by a power of ten. Nothing is rounded,
/// which is the contract `stock_data::cost` states for realized money.
fn fee_term(notional: i128, rate: Price, rate_scale: u8) -> Result<i128, FillModelError> {
    let headroom = rate_scale
        .checked_sub(rate.scale())
        .ok_or(FillModelError::Overflow("fee.rate_scale"))?;
    let widen = 10_i128
        .checked_pow(u32::from(headroom))
        .ok_or(FillModelError::Overflow("fee.rate_scale"))?;
    notional
        .checked_mul(i128::from(rate.raw()))
        .and_then(|product| product.checked_mul(widen))
        .ok_or(FillModelError::Overflow("fee.term"))
}

/// Everything about the account and the clockless deadlines that a fill model
/// needs and the tape does not carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillContext {
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    fees: FeeSchedule,
    session_end_ns: i64,
    strategy_expiry_ns: Option<i64>,
}

impl FillContext {
    /// Builds a context, refusing a negative latency.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a negative latency.
    pub fn new(
        decision_latency_ns: i64,
        submit_latency_ns: i64,
        fees: FeeSchedule,
        session_end_ns: i64,
        strategy_expiry_ns: Option<i64>,
    ) -> Result<FillContext, FillModelError> {
        for (name, value) in [
            ("decision_latency_ns", decision_latency_ns),
            ("submit_latency_ns", submit_latency_ns),
        ] {
            if value < 0 {
                return Err(FillModelError::invalid_field(
                    name,
                    format!("must be >= 0, got {value}"),
                ));
            }
        }
        Ok(FillContext {
            decision_latency_ns,
            submit_latency_ns,
            fees,
            session_end_ns,
            strategy_expiry_ns,
        })
    }

    /// Time from the strategy's decision to the order leaving the runtime.
    pub const fn decision_latency_ns(&self) -> i64 {
        self.decision_latency_ns
    }

    /// Time from submission to the venue acting on it.
    pub const fn submit_latency_ns(&self) -> i64 {
        self.submit_latency_ns
    }

    /// Fee schedule and, through it, the tick grid.
    pub const fn fees(&self) -> &FeeSchedule {
        &self.fees
    }

    /// Instant a `DAY` order stops resting.
    pub const fn session_end_ns(&self) -> i64 {
        self.session_end_ns
    }

    /// The strategy's own deadline, when it declared one.
    pub const fn strategy_expiry_ns(&self) -> Option<i64> {
        self.strategy_expiry_ns
    }

    /// `decision + submit`.
    ///
    /// # Errors
    ///
    /// [`FillModelError::Overflow`] if the sum leaves `i64`.
    pub fn total_latency_ns(&self) -> Result<i64, FillModelError> {
        self.decision_latency_ns
            .checked_add(self.submit_latency_ns)
            .ok_or(FillModelError::Overflow("latency"))
    }

    /// The instant the order dies, and why.
    ///
    /// The strategy's deadline wins a tie: `IMP-80` §7 makes strategy expiry
    /// the overriding deadline, so an expiry that lands exactly on the session
    /// end is still recorded as an expiry.
    pub fn deadline(&self) -> (i64, CancelCause) {
        match self.strategy_expiry_ns {
            Some(expiry) if expiry <= self.session_end_ns => (expiry, CancelCause::StrategyExpiry),
            _ => (self.session_end_ns, CancelCause::SessionEnd),
        }
    }
}

// ───────────────────────────────────────────────────────────── outputs

/// One simulated fill.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SimFill {
    at_ns: i64,
    qty: Qty,
    price: Price,
    fee: Money,
}

impl SimFill {
    /// Builds a fill, refusing a non-positive quantity or price and a negative
    /// fee.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a non-positive quantity or price or
    /// a negative fee; [`FillModelError::MixedScale`] for fractional shares.
    pub fn new(at_ns: i64, qty: Qty, price: Price, fee: Money) -> Result<SimFill, FillModelError> {
        require_whole_shares("sim_fill.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(FillModelError::invalid_field(
                "sim_fill.qty",
                "must be greater than zero".to_string(),
            ));
        }
        require_positive_price("sim_fill.price", price)?;
        if fee.raw() < 0 {
            return Err(FillModelError::invalid_field(
                "sim_fill.fee",
                "must not be negative".to_string(),
            ));
        }
        Ok(SimFill {
            at_ns,
            qty,
            price,
            fee,
        })
    }

    /// Instant of the market point this fill came from.
    pub const fn at_ns(self) -> i64 {
        self.at_ns
    }

    /// Filled quantity.
    pub const fn qty(self) -> Qty {
        self.qty
    }

    /// Fill price, already on the market's tick grid.
    pub const fn price(self) -> Price {
        self.price
    }

    /// Commission, tax and per-share fees for this fill alone.
    pub const fn fee(self) -> Money {
        self.fee
    }
}

/// What a fill model concluded.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FillOutcome {
    filled: Qty,
    fills: Vec<SimFill>,
    remainder: Remainder,
    precision: PrecisionTier,
    arm: Arm,
    notes: Vec<Reason>,
}

impl FillOutcome {
    /// Builds an outcome and enforces conservation.
    ///
    /// # Errors
    ///
    /// [`FillModelError::Conservation`] when `sum(fills.qty) != filled` or
    /// `filled > ordered`, and when [`Remainder`] contradicts the quantities
    /// (a `Filled` with a remainder, an `Open`/`Cancelled`/`NoFill` with none).
    pub fn new(
        ordered: Qty,
        fills: Vec<SimFill>,
        remainder: Remainder,
        precision: PrecisionTier,
        arm: Arm,
        notes: Vec<Reason>,
    ) -> Result<FillOutcome, FillModelError> {
        require_whole_shares("fill_outcome.ordered", ordered)?;
        let mut sum: i64 = 0;
        for fill in &fills {
            if fill.qty().scale() != ordered.scale() {
                return Err(FillModelError::MixedScale("fill_outcome.qty"));
            }
            sum = sum
                .checked_add(fill.qty().raw())
                .ok_or(FillModelError::Overflow("fill_outcome.filled"))?;
        }
        if sum > ordered.raw() {
            return Err(FillModelError::Conservation(
                "sum(fills.qty) exceeds the ordered quantity",
            ));
        }
        let complete = sum == ordered.raw();
        match (remainder, complete) {
            (Remainder::Filled, false) => {
                return Err(FillModelError::Conservation(
                    "remainder FILLED with an unfilled quantity",
                ));
            }
            (Remainder::Filled, true) => {}
            (_, true) => {
                return Err(FillModelError::Conservation(
                    "a fully filled order has no remainder to dispose of",
                ));
            }
            (_, false) => {}
        }
        if remainder == Remainder::NoFill && sum != 0 {
            return Err(FillModelError::Conservation(
                "remainder NO_FILL with a non-zero filled quantity",
            ));
        }

        Ok(FillOutcome {
            filled: Qty::new(sum, ordered.scale())?,
            fills,
            remainder,
            precision,
            arm,
            notes,
        })
    }

    /// Total filled quantity; always `sum(fills().qty())`.
    pub const fn filled(&self) -> Qty {
        self.filled
    }

    /// The fills, in tape order.
    pub fn fills(&self) -> &[SimFill] {
        &self.fills
    }

    /// Disposition of the unfilled quantity.
    pub const fn remainder(&self) -> Remainder {
        self.remainder
    }

    /// Precision of the evidence behind this outcome (`IMP-80` §5).
    pub const fn precision(&self) -> PrecisionTier {
        self.precision
    }

    /// Which simulation produced it.
    pub const fn arm(&self) -> Arm {
        self.arm
    }

    /// Assumptions and skipped-point notes, in the order they were reached.
    pub fn notes(&self) -> &[Reason] {
        &self.notes
    }

    /// Quantity-weighted notional across the fills, in raw price units.
    ///
    /// Integer, so two arms can be compared for cost monotonicity without a
    /// division (`STRATEGY.md` §11 3-arm ordering).
    ///
    /// # Errors
    ///
    /// [`FillModelError::Overflow`] when the sum leaves `i128`.
    pub fn notional_raw(&self) -> Result<i128, FillModelError> {
        let mut total: i128 = 0;
        for fill in &self.fills {
            let term = i128::from(fill.price().raw())
                .checked_mul(i128::from(fill.qty().raw()))
                .ok_or(FillModelError::Overflow("outcome.notional"))?;
            total = total
                .checked_add(term)
                .ok_or(FillModelError::Overflow("outcome.notional"))?;
        }
        Ok(total)
    }
}

// ───────────────────────────────────────────────────────────── the trait

/// One counterfactual execution model (`IMP-80` §3).
///
/// Pure: no clock, no I/O, no interior mutability. The same
/// `(intent, path, ctx)` gives the same [`FillOutcome`] every time, which is
/// what makes a replay hash meaningful (`STRATEGY.md` §11 Golden Decision Tape).
pub trait FillModel {
    /// Which of the three arms this model is.
    fn arm(&self) -> Arm;

    /// Prices `intent` against `path`.
    ///
    /// # Errors
    ///
    /// [`FillModelError`] whenever the input cannot support an honest answer —
    /// arithmetic out of range, a malformed value, a kernel refusal. Never a
    /// substituted value. A quote, a liquidity hint or an auction price the
    /// tape lacks is not an error: see [`Reason::MarketWithoutQuote`],
    /// [`Reason::LimitWithoutQuote`], [`Reason::LiquidityHintMissing`] and
    /// [`Reason::AuctionUnobserved`].
    fn evaluate(
        &self,
        intent: &FillIntent,
        path: &MarketPath,
        ctx: &FillContext,
    ) -> Result<FillOutcome, FillModelError>;
}

// ───────────────────────────────────────────────────── shared machinery

/// Appends `reason` unless it is already present, keeping notes deterministic
/// and free of repeats.
pub(crate) fn push_note(notes: &mut Vec<Reason>, reason: Reason) {
    if !notes.contains(&reason) {
        notes.push(reason);
    }
}

/// Records the tape's precision as a note when it is below `QUOTE`.
pub(crate) fn note_precision(notes: &mut Vec<Reason>, tier: PrecisionTier) {
    match tier {
        PrecisionTier::Quote => {}
        PrecisionTier::TradeOnly => push_note(notes, Reason::PrecisionTradeOnly),
        PrecisionTier::BarOnly => push_note(notes, Reason::PrecisionBarOnly),
    }
}

/// Lowers `precision` to `tier` when a fill rests on evidence worse than the
/// path was credited with, and records the note that says so. Never raises it.
pub(crate) fn degrade_precision(
    precision: &mut PrecisionTier,
    notes: &mut Vec<Reason>,
    tier: PrecisionTier,
) {
    if tier.rank() > precision.rank() {
        *precision = tier;
        note_precision(notes, tier);
    }
}

/// The quote an order may read: present, and `HEALTHY`.
///
/// `HEALTHY` is the standard preflight check 13 holds a supplied quote to. In
/// the Shadow chain the one order that gets past preflight on a lesser quote is
/// a protective market sell, and pricing it off that same quote would carry the
/// doubt preflight recorded into a number that reads like a measurement. A
/// replay that has no quotes at all reaches every arm the same way.
pub(crate) fn usable_quote(point: &MarketPoint) -> Option<QuoteSnapshot> {
    point
        .quote()
        .filter(|quote| quote.quality() == Quality::Healthy)
}

/// Where an order stands against a KRX VI single-price call on its tape
/// (`SessionPhase::Vi`).
///
/// A call matches nothing continuously and ends in one match at a single
/// price the tape does not carry. A call prints nothing until that match, so
/// the first print at or after a call began is the match or the first trade
/// after it, and every arm takes it as the call's price
/// ([`Reason::ViUncrossApproximated`], `[U]`). The VI source is polled, so it
/// may still call a point a call after that print, and may already call one
/// clear before any print showed the match; the walk is:
///
/// | point | `Off` | `InCall` | `Uncrossed` |
/// |---|---|---|---|
/// | `VI`, a print | match → `Uncrossed` | match → `Uncrossed` | wait |
/// | `VI`, no print | wait → `InCall` | wait | wait |
/// | `REGULAR`, a print | continuous | match → `Off` | continuous → `Off` |
/// | `REGULAR`, no print | continuous | wait ([`Reason::ViUncrossUnobserved`]) | continuous → `Off` |
/// | any other phase | as that phase | as that phase | as that phase |
///
/// "Wait" fills nothing and keeps the order live; "match" is the one point
/// the order may fill at the call's price; "continuous" is the arm's ordinary
/// rule. Points before the order became effective move the state too, without
/// a fill: an order that arrives after the call's match missed it and waits
/// for the continuous book, and one that arrives inside a call joins its
/// match.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ViCall {
    /// No call has been seen, or the book is continuous again.
    #[default]
    Off,
    /// A call is in force and its match has not printed.
    InCall,
    /// The call's match has printed; the VI source still calls a call.
    Uncrossed,
}

/// What [`ViCall::step`] makes of one point.
pub(crate) enum ViStep {
    /// Not a VI matter: the arm's rule for the point's phase applies.
    NotVi,
    /// Nothing fills at this point.
    Wait,
    /// The call's match, approximated by this print.
    Uncross(Trade),
}

impl ViCall {
    /// Moves the state over `point` and says what it means for the order
    /// (the table on [`ViCall`]), noting why in `notes`.
    pub(crate) fn step(&mut self, point: &MarketPoint, notes: &mut Vec<Reason>) -> ViStep {
        let session = point.session();
        if session.is_vi_call() {
            match (*self, point.trade()) {
                (ViCall::Off | ViCall::InCall, Some(trade)) => {
                    *self = ViCall::Uncrossed;
                    push_note(notes, Reason::ViUncrossApproximated);
                    ViStep::Uncross(trade)
                }
                (ViCall::Off | ViCall::InCall, None) => {
                    *self = ViCall::InCall;
                    push_note(notes, Reason::ViSinglePriceCall);
                    ViStep::Wait
                }
                (ViCall::Uncrossed, _) => {
                    push_note(notes, Reason::ViSinglePriceCall);
                    ViStep::Wait
                }
            }
        } else if session.is_continuous() {
            match (*self, point.trade()) {
                (ViCall::InCall, Some(trade)) => {
                    *self = ViCall::Off;
                    push_note(notes, Reason::ViUncrossApproximated);
                    ViStep::Uncross(trade)
                }
                (ViCall::InCall, None) => {
                    push_note(notes, Reason::ViUncrossUnobserved);
                    ViStep::Wait
                }
                (ViCall::Uncrossed | ViCall::Off, _) => {
                    *self = ViCall::Off;
                    ViStep::NotVi
                }
            }
        } else {
            ViStep::NotVi
        }
    }

    /// Moves the state over a point before the order became effective: the
    /// order fills nothing there and no note is recorded.
    pub(crate) fn pass(&mut self, point: &MarketPoint) {
        let _ = self.step(point, &mut Vec::new());
    }
}

/// Whether a LIMIT on `side` at `limit` accepts a single match at `price`
/// (an auction's or a VI call's): at or below a buy, at or above a sell. A
/// MARKET order accepts any.
pub(crate) fn accepts_single_price(intent: &FillIntent, price: Price) -> bool {
    match intent.kind() {
        FillKind::Market => true,
        FillKind::Limit { limit } => match intent.side() {
            Side::Buy => price.raw() <= limit.raw(),
            Side::Sell => price.raw() >= limit.raw(),
        },
    }
}

/// How a walk over the tape ended, once the loop is done.
pub(crate) struct WalkEnd {
    /// Quantity still unfilled.
    pub remaining: i64,
    /// Terminal disposition a TIF rule already decided, if any.
    pub terminal: Option<Remainder>,
    /// Whether the tape had a point at or after the effective instant.
    pub saw_point: bool,
    /// Whether a MARKET remainder outlived [`MAX_CARRY_POINTS`].
    pub carry_exhausted: bool,
    /// Effective submission instant, after latency.
    pub effective_at: i64,
}

/// Turns the end of a walk into a [`Remainder`], pushing the note that explains
/// it.
///
/// The branches, in order:
///
/// 1. nothing left — `FILLED`;
/// 2. a TIF rule already decided — that;
/// 3. a MARKET remainder outlived the carry budget — `CANCELLED:CARRY_EXHAUSTED`;
/// 4. the order became effective after its own deadline, or the tape covers the
///    deadline — `CANCELLED:<deadline cause>`;
/// 5. the tape had no point at or after the effective instant — `NO_FILL`;
/// 6. otherwise the tape simply ran out first — `OPEN`.
///
/// Branch 6 is the honest one: the model does not claim the order would have
/// gone unfilled, only that the evidence stops.
pub(crate) fn resolve_remainder(
    end: &WalkEnd,
    path: &MarketPath,
    ctx: &FillContext,
    notes: &mut Vec<Reason>,
) -> Remainder {
    if let Some(terminal) = end.terminal {
        return terminal;
    }
    if end.remaining == 0 {
        return Remainder::Filled;
    }
    if end.carry_exhausted {
        push_note(notes, Reason::MarketCarryExhausted);
        return Remainder::Cancelled(CancelCause::CarryExhausted);
    }
    let (deadline, cause) = ctx.deadline();
    if end.effective_at > deadline || path.last_at_ns() >= deadline {
        return Remainder::Cancelled(cause);
    }
    if !end.saw_point {
        push_note(notes, Reason::NoExecutablePoint);
        return Remainder::NoFill;
    }
    push_note(notes, Reason::PathEndsBeforeDeadline);
    Remainder::Open
}

/// Snaps `price` onto the market's tick grid, rounding **against** `side`.
///
/// A buy rounds up and a sell rounds down, so a rounding never makes a
/// simulated fill look better than the grid allows.
pub(crate) fn tick_against(
    market: MarketId,
    side: Side,
    price: Price,
) -> Result<Price, FillModelError> {
    let mode = match side {
        Side::Buy => RoundMode::Up,
        Side::Sell => RoundMode::Down,
    };
    Ok(round_to_market_tick(market, price, mode)?)
}

/// Snaps `price` onto the market's tick grid, nearest point, no side bias.
///
/// Only the ideal arm uses this: it is the arm that is allowed to be neutral.
pub(crate) fn tick_nearest(market: MarketId, price: Price) -> Result<Price, FillModelError> {
    Ok(round_to_market_tick(market, price, RoundMode::Nearest)?)
}

/// `ceil(value * multiplier_ppm / PPM)` for a non-negative `value`.
pub(crate) fn scale_ppm_ceil(value: i64, multiplier_ppm: i64) -> Result<i64, FillModelError> {
    let product = i128::from(value)
        .checked_mul(i128::from(multiplier_ppm))
        .ok_or(FillModelError::Overflow("ppm.scale"))?;
    let scaled = ceil_div_i128(product, i128::from(PPM))?;
    i64::try_from(scaled).map_err(|_| FillModelError::Overflow("ppm.scale"))
}

/// `ceil(num / den)` for `den > 0` and `num >= 0`.
pub(crate) fn ceil_div_i128(num: i128, den: i128) -> Result<i128, FillModelError> {
    if den <= 0 {
        return Err(FillModelError::InvalidField {
            field: "ceil_div.den".to_string(),
            reason: "must be greater than zero".to_string(),
        });
    }
    if num < 0 {
        return Err(FillModelError::InvalidField {
            field: "ceil_div.num".to_string(),
            reason: "must not be negative".to_string(),
        });
    }
    Ok((num + den - 1) / den)
}

/// Refuses a quantity that is not a whole number of shares.
pub(crate) fn require_whole_shares(field: &'static str, qty: Qty) -> Result<(), FillModelError> {
    if qty.scale() != 0 {
        return Err(FillModelError::MixedScale(field));
    }
    Ok(())
}

/// Refuses a non-positive price.
pub(crate) fn require_positive_price(
    field: &'static str,
    price: Price,
) -> Result<(), FillModelError> {
    if price.raw() <= 0 {
        return Err(FillModelError::invalid_field(
            field,
            format!("must be > 0, got raw {}", price.raw()),
        ));
    }
    Ok(())
}

/// Shares at scale 0.
pub(crate) fn shares(raw: i64) -> Result<Qty, FillModelError> {
    Ok(Qty::new(raw, 0)?)
}
