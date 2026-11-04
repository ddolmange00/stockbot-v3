//! The Shadow execution adapter — the first non-test implementation of
//! [`ExecutionAdapter`] (`plan/impl/IMP-80-SHADOW.md` §2, §3, §9, §10).
//!
//! `IMP-80` §2 requires Shadow to travel the *same* path as live and to replace
//! only the physical boundary. [`ExecutionAdapter`] has no submit method at all,
//! so there is nothing here to gate: this adapter observes, builds the payload a
//! live adapter would send, and prices the order against a counterfactual book.
//! [`DurableExecution::drive`](crate::service::HostService::drive_execution)
//! persists the would-submit row before `simulate` is ever reached and returns
//! early in [`ExecutionMode::LiveDryRun`](stock_domain::exec_mode::ExecutionMode),
//! so the payload and the fill are separately observable.
//!
//! # The methods
//!
//! | method | input it is given | what it produces |
//! |---|---|---|
//! | `preflight` | the handoff and the host's instant | the four [`PreflightInput`] observations: the broker, market and quote views projected from one [`MarketSnapshot`], and the account from the venue's own book |
//! | `build_payload` | the [`OrderIntent`] | the KIS request a live run would send, field for field: KR `order-cash`, US overseas `order` |
//! | `simulate` | execd's [`OrderRecord`] | the REALISTIC arm as [`OrderEvent`]s |
//! | `progress` | execd's working [`OrderRecord`] and the host's instant | the fills the tape up to that instant reached and execd lacks, then the remainder's expiry once the deadline is on the tape |
//! | `cancel` | execd's [`OrderRecord`] in `PENDING_CANCEL` | the fills the tape reached before the cancel and execd lacks, then `CancelAck` for whatever is still working |
//!
//! # The account book
//!
//! The venue is the broker in Shadow, so the account book is its own:
//! [`ShadowExecutionAdapter::open_account`] declares an account and the cash it
//! opens with, every fill the venue reports moves that cash (notional and fee)
//! and the instrument's position, and every working BUY holds its notional. A
//! fill is divided over the plan's lots by execd's own attribution kernel
//! ([`FillAllocator`] over the plan's netted allocation), and a lot's revision
//! is the number of fills applied to it, entries and exits alike — the figure
//! the runtime's `open_positions.state_revision` counts. Preflight is priced
//! against [`ShadowExecutionAdapter::account`], nothing injected. A restarted
//! venue gets the book back from execd's durable orders
//! ([`ShadowExecutionAdapter::restore_order`]).
//!
//! # One observation, two projections
//!
//! Preflight and the fill model need different views of the same instant: a
//! [`PreflightQuote`] with an as-of clock and a quality, and a [`MarketPoint`]
//! with displayed sizes, a session phase and the impact hints. A
//! [`MarketSnapshot`] is the single datum both are derived from, so the gate and
//! the fill can never be told two different stories about one instant
//! (`IMP-CODE-RULES.md` §5: an adapter normalizes, it does not decide). The
//! quote's as-of clock is the instant its book was observed
//! ([`MarketSnapshot::book`]): the point's own for a book seen there, the
//! book's publication for one a tape carries forward
//! ([`MarketSnapshot::with_book_at`]) — a venue publishes a book only when it
//! changes — so preflight check 13 holds a book to its true age.
//!
//! Nothing is filled in. A tape with no point at or before the host's instant is
//! a refusal, not an empty book; a `STALE` or `MISSING` quality travels into
//! [`MarketState`] unchanged and preflight denies on it
//! (`DenyReason::MARKET_QUALITY_NOT_HEALTHY` — on `STALE`, every order but one that
//! only reduces a holding), which is the deny this adapter exists to produce rather
//! than to paper over.
//!
//! # Determinism
//!
//! No clock, no randomness, no interior mutability beyond the recorded
//! observations. Every instant comes from the host (`preflight`'s and
//! `progress`'s `now_ns`, [`ShadowExecutionAdapter::note_instant`]) or from the
//! tape. An order is priced from the instant it was submitted: the `now_ns`
//! of the preflight that led to its submission, which is the instant execd
//! records the submission at (`orders.submitted_at_ns`) and therefore the one
//! a restarted venue gets back. A fill identity is
//! `sha256(intent_id, arm, sequence)` under length framing, so the same inputs
//! produce byte-identical events and one payload hash.
//!
//! # Where the three arms live
//!
//! This process alone holds the `IMP-80` §13 triple: execution generation 10 keeps no
//! three-arm row (FIX-1025 B7, 정민님 2026-10-25 "사후에 필요 없는 것들 굳이 저장해둘 필요
//! 없잖아"), so a restart starts without it. The triple is priced once, when the venue's answer
//! seals the order (`FILLED` or `CANCELLED`), on the order's whole life on the
//! tape — from the last touch before its submission to the instant it ended:
//! its last fill, its deadline, or the cancel the venue acted on — so the
//! REALISTIC arm restates exactly the fills the ledger holds.
//! [`ShadowExecutionAdapter::arms`] is where it is read. `OrderEvent` carries no arm, so
//! the headline arm's fills are what the order FSM and the position ledger see.
//!
//! # What is still a gap
//!
//! * **US market orders.** The KIS overseas `order` body has no market code
//!   for the regular session (`ORD_DVSN` buy `00`/`32`/`34`, sell
//!   `00`/`31`/`32`/`33`/`34`, `order.py:58` — `31`/`33` are the opening and
//!   closing auctions). A `MARKET` `SELL` is stated as the marketable limit the
//!   legacy US live runner sends for it ([`US_MARKET_SELL_AGGRESSION_BP`]); a
//!   `MARKET` `BUY` is refused. The venue still prices the order as the
//!   `MARKET` it is: the payload is the live body, the fill is the Shadow
//!   model's, and a live limit that a gap runs through can miss where the
//!   Shadow fill does not (`[U]`, `plan/LIVE.md` LIVE-12).
//! * **NXT market sells.** NXT's pre- and after-market take limit orders
//!   only: an NXT-session `MARKET` `SELL` is stated as its marketable limit
//!   ([`NXT_MARKET_SELL_AGGRESSION_BP`], `EXCG_ID_DVSN_CD` `NXT`), an NXT
//!   `MARKET` `BUY` refused; as for the US, the fill is the Shadow model's
//!   `MARKET` on NXT's tape (`[U]`). KIS 모의투자 takes no NXT order at all —
//!   the runner holds it before it comes here.
//! * **TIF.** Neither the KR `order-cash` nor the US `order` body has a
//!   time-in-force field, and the official sources reachable here state no
//!   code for one (the portal's full code list renders only in a browser), so
//!   a non-`DAY` order is refused rather than mapped to a code that cannot be
//!   sourced.
//! * **Producers.** The market tape and the venue symbol are injected
//!   ([`ShadowExecutionAdapter::observe_market`] — the lake-fed
//!   `ShadowMarketFeed` in execd — and
//!   [`ShadowExecutionAdapter::declare_symbol`]); the capital a Shadow account
//!   opens with is a declared input (`ShadowAccountConfig`).
//! * **Overselling.** The venue books a SELL beyond the position it holds as a
//!   short; the runtime's admission refuses a sell beyond the lot, so the
//!   venue does not repeat that refusal.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_execution::{
    AllocationRule, Arm, BrokerFill, BrokerSnapshot, CancelCause, CapitalAccountSnapshot,
    ExecutedAllocation, FeeSchedule, FillAllocator, FillContext, FillIntent, FillModel,
    FillOutcome, IdealFillModel, InstrumentStatus, LotId, MarketPath, MarketPoint, MarketState,
    ModelVersions, OrderEvent, OrderIntent, OrderKind, OrderRecord, OrderSession, PreflightQuote,
    QuoteSnapshot, RealisticFillModel, Remainder, SessionPhase, ShadowTradeResult, StaleThresholds,
    StressProfile, StressedFillModel, TimeInForce, net_intents, reduce_order,
};
use stock_position::{FillId, OrderId, Side};
use stock_provider::kis::symbols::to_kis_us;

use super::driver::BookedOrder;
use super::kill_source::{KillSource, NoKillSource};
use super::{
    ExecutionAdapter, IntentHandoff, ObservationScope, ObservedFill, ObservedOrder, PreflightInput,
    ReconcileObservation,
};

// ─────────────────────────────────────────────── the KIS order-cash request
//
// Every value below is read off KIS's official Open API examples, repository
// `koreainvestment/open-trading-api` at commit
// `b4e6249714418aa57833d1cbbbced39cbcc5b125` (2026-08-26):
//
// * `examples_llm/domestic_stock/order_cash/order_cash.py` — 주식주문(현금)
//   [v1_국내주식-001]: the path (line 22), the TR ids (103-118), the nine body
//   keys (120-130) and what each one means (54-64);
// * `examples_llm/domestic_stock/order_cash/chk_order_cash.py` — a real-env
//   order routed `excg_id_dvsn_cd="SOR"` (53-54);
// * `legacy/Sample01/kis_domstk.py` — the superseded request this adapter used
//   to build: `TTTC0802U`/`TTTC0801U` (31, 33) and a six-key body (50-57), with
//   `ORD_DVSN` `00` 지정가 / `01` 시장가 (54);
// * `examples_user/domestic_stock/domestic_stock_functions.py` — the same
//   order_cash (10146-10204), and the sibling order APIs' 시장가 price `0`
//   (4057, 10440).
//
// The portal page (`apiportal.koreainvestment.com`, …/order-cash) renders only
// a JavaScript shell, so nothing here comes from it, and no order was ever sent:
// that KIS accepts this body is `[U]` until one real order confirms it.

/// The KR `order-cash` endpoint (`order_cash.py:22`).
pub const KIS_ORDER_CASH_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";

/// `ORD_DVSN` for a limit order: `00` 지정가 (`kis_domstk.py:54`).
pub const KIS_ORD_DVSN_LIMIT: &str = "00";

/// `ORD_DVSN` for a market order: `01` 시장가 (`kis_domstk.py:54`).
pub const KIS_ORD_DVSN_MARKET: &str = "01";

/// `ORD_UNPR` a market order carries: `order_cash` refuses an empty price
/// (`order_cash.py:96-97`), and the sibling order APIs state `0` for 시장가
/// (`domestic_stock_functions.py:4057, 10440`).
const KIS_MARKET_PRICE: &str = "0";

/// `EXCG_ID_DVSN_CD` of every order this venue routes but an NXT-session one:
/// `KRX` (`order_cash.py:62`). The Shadow book prices those against the KRX
/// tape, so they go to KRX; `SOR` (`chk_order_cash.py:54`) is a live router's
/// choice, not this venue's.
const KIS_EXCG_ID_KRX: &str = "KRX";

/// `EXCG_ID_DVSN_CD` of an NXT-session order (`OrderSession::is_nxt`, 정민님
/// 결정 ⑦ D7): `NXT` (named for the sibling order APIs,
/// `domestic_stock_functions.py:10230, 10782`) — the order is priced on NXT's
/// own tape ([`tape_key`]), so it goes to NXT.
const KIS_EXCG_ID_NXT: &str = "NXT";

/// How far below the decision's price an NXT-session `MARKET` `SELL`'s
/// marketable limit sits, in basis points: NXT's pre- and after-market take
/// limit orders only (넥스트레이드: "시장가호가를 제한하고 지정가호가만 허용",
/// 2025-08 프리마켓 상·하한가 주문 금지 공지 기사; 다올투자증권 NXT 안내), so the
/// protective sell is stated as a limit under the price the decision read — the
/// US rule's 30 bp ([`US_MARKET_SELL_AGGRESSION_BP`]) [U], rounded up onto the
/// KRX tick grid NXT shares.
pub const NXT_MARKET_SELL_AGGRESSION_BP: i64 = 30;

/// `SLL_TYPE` of a sell: `01` 일반매도 — "매도유형 (매도주문 시)
/// (01:일반매도,02:임의매매,05:대차매도)" (`order_cash.py:63`). A buy sends the
/// key empty, as the official body always carries it (`order_cash.py:34, 128`).
const KIS_SLL_TYPE_ORDINARY: &str = "01";

/// The real-environment (실전) TR id of a cash buy (`order_cash.py:107`); the
/// paper (모의) one is `VTTC0012U` (`order_cash.py:114`).
const KIS_TR_ID_CASH_BUY: &str = "TTTC0012U";

/// The real-environment (실전) TR id of a cash sell (`order_cash.py:105`); the
/// paper (모의) one is `VTTC0011U` (`order_cash.py:112`).
const KIS_TR_ID_CASH_SELL: &str = "TTTC0011U";

// ──────────────────────────────────────────── the KIS overseas order request
//
// Read off the same repository at the same commit
// (`b4e6249714418aa57833d1cbbbced39cbcc5b125`):
// `examples_llm/overseas_stock/order/order.py` — 해외주식 주문 [v1_해외주식-001]:
// the path (line 25), the exchange codes (50), the price (53: a market order
// states `"0"`, never blank), `ORD_SVR_DVSN_CD` (57), the `ORD_DVSN` codes per
// TR id (58), the US TR ids for NASD/NYSE/AMEX (111-113 buy, 128-130 sell),
// `SLL_TYPE` (127 buy blank, 144 sell `00`) and the eleven body keys
// (156-168). No order was ever sent: that KIS accepts this body is `[U]`.

/// The US overseas `order` endpoint (`order.py:25`).
pub const KIS_US_ORDER_PATH: &str = "/uapi/overseas-stock/v1/trading/order";

/// The real-environment TR id of a US buy on NASD/NYSE/AMEX (`order.py:113`);
/// the paper one is `VTTT1002U`.
const KIS_TR_ID_US_BUY: &str = "TTTT1002U";

/// The real-environment TR id of a US sell on NASD/NYSE/AMEX (`order.py:130`);
/// the paper one is `VTTT1001U`.
const KIS_TR_ID_US_SELL: &str = "TTTT1006U";

/// `ORD_DVSN` `44` KRX애프터마켓 최유리지정가 (`stock_broker_kis::order`
/// `ORD_DVSN_AFTER_BEST`; portal order-cash `[KRX]`).
const KIS_ORD_DVSN_AFTER_BEST: &str = "44";

/// `ORD_DVSN` `00` 지정가, the one code both US TR ids take in the regular
/// session (`order.py:58`).
const KIS_US_ORD_DVSN_LIMIT: &str = "00";

/// `SLL_TYPE` of a US sell (`order.py:144`); a buy sends it blank (`:127`).
const KIS_US_SLL_TYPE_SELL: &str = "00";

/// `ORD_SVR_DVSN_CD`: `"0"` (Default) (`order.py:57`).
const KIS_US_ORD_SVR_DVSN_CD: &str = "0";

/// How far below the decision's price a US `MARKET` `SELL`'s marketable limit
/// sits, in basis points: 30 bp — the legacy US live runner's
/// `US_LIVE_EXIT_AGGRESSION_PCT` default 0.3 % (`stockbot/app/us_order_runner.py:789-790`),
/// its rule "시장가 매도 부재 → marketable LIMIT(관측가 − aggression)" (`:552-585`),
/// rounded up onto the tick grid as its sell path rounds
/// (`stockbot/execution/us_kis_order_client.py:136-142`). The price it is
/// taken below is the plan's `reservation_price` — for an exit, the lot's
/// mark when management decided it — so the body is a function of the
/// intent alone and a retried drive states it again unchanged.
pub const US_MARKET_SELL_AGGRESSION_BP: i64 = 30;

/// The most events one simulated order may produce.
///
/// `DurableExecution::drive` refuses an adapter response longer than sixteen,
/// so the adapter refuses first and says which order it was rather than letting
/// the chain report an anonymous overflow.
const MAX_EVENTS: usize = 16;

fn refuse(field: &str, reason: impl Into<String>) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.into(),
    }
}

// ────────────────────────────────────────────────────────────── observations

/// One instant of market evidence, as the shadow venue was handed it.
///
/// Wraps a [`MarketPoint`] rather than restating bid/ask/last/volume/session:
/// the fill models already own that vocabulary, and a second copy would let the
/// gate and the fill disagree about one instant. The extra axes are the
/// **observation quality** — the quality of the market-data lane as a whole,
/// which [`MarketState`] reads and which a quote's own
/// [`Quality`](stock_domain::quality::Quality) does not answer — and the
/// instant the point's book was observed, which preflight dates its quote at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketSnapshot {
    point: MarketPoint,
    quality: Quality,
    /// When the book on the point was observed ([`MarketSnapshot::book`]).
    book_at_ns: i64,
}

impl MarketSnapshot {
    /// Records one observation. A book on `point` was observed at the point.
    pub const fn new(point: MarketPoint, quality: Quality) -> MarketSnapshot {
        MarketSnapshot {
            point,
            quality,
            book_at_ns: point.at_ns(),
        }
    }

    /// Records one observation whose book was observed at `book_at_ns`, at or
    /// before the point: a book the tape carries forward from its last
    /// publication. Preflight holds the book to its age from that instant, not
    /// from the point's.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a point without a book, and for a
    /// book observed after the point.
    pub fn with_book_at(
        point: MarketPoint,
        quality: Quality,
        book_at_ns: i64,
    ) -> Result<MarketSnapshot, DomainError> {
        if point.quote().is_none() {
            return Err(refuse(
                "market_snapshot.book_at_ns",
                "a point without a book has no book instant",
            ));
        }
        if book_at_ns > point.at_ns() {
            return Err(refuse(
                "market_snapshot.book_at_ns",
                format!(
                    "a book observed at {book_at_ns} cannot be on a point at {}",
                    point.at_ns()
                ),
            ));
        }
        Ok(MarketSnapshot {
            point,
            quality,
            book_at_ns,
        })
    }

    /// The book on the point, and the instant it was observed.
    pub const fn book(&self) -> Option<(QuoteSnapshot, i64)> {
        match self.point.quote() {
            Some(book) => Some((book, self.book_at_ns)),
            None => None,
        }
    }

    /// The evidence, in the fill models' own vocabulary.
    pub const fn point(&self) -> MarketPoint {
        self.point
    }

    /// Quality of the market-data lane at this instant.
    pub const fn quality(&self) -> Quality {
        self.quality
    }

    /// When this evidence was observed (ns since unix epoch).
    pub const fn at_ns(&self) -> i64 {
        self.point.at_ns()
    }
}

/// What the broker says about one account — in Shadow, the venue's answer
/// from its own book ([`ShadowExecutionAdapter::account`]).
///
/// The capital figures and the quality of the answer travel together: a
/// snapshot whose provenance is `STALE` is still the snapshot, and preflight,
/// not this adapter, decides what that costs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountObservation {
    snapshot: CapitalAccountSnapshot,
    truth: Quality,
}

impl AccountObservation {
    /// Records the broker's answer and how good it was.
    pub const fn new(snapshot: CapitalAccountSnapshot, truth: Quality) -> AccountObservation {
        AccountObservation { snapshot, truth }
    }

    /// The capital figures.
    pub const fn snapshot(&self) -> &CapitalAccountSnapshot {
        &self.snapshot
    }

    /// Quality of the broker's account truth.
    pub const fn truth(&self) -> Quality {
        self.truth
    }
}

/// Execd's book against the Shadow venues' — what the broker reconcile of the
/// §10 shutdown and of execd's readiness is in Shadow, where the venue's book
/// is the broker's ([`ShadowExecutionAdapter::reconcile_book`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct BookReconcile {
    /// Accounts whose cash was compared.
    pub accounts: usize,
    /// Orders that reached the broker (a broker order id in either book).
    pub orders: usize,
    /// Of those, orders the venue still works.
    pub working: usize,
    /// `(account, instrument)` positions compared.
    pub positions: usize,
    /// Every disagreement, named. Empty: the books agree.
    pub divergences: Vec<String>,
}

impl BookReconcile {
    /// Whether the books agree.
    pub fn matched(&self) -> bool {
        self.divergences.is_empty()
    }

    /// Adds another venue's comparison: counts summed, divergences appended.
    pub fn absorb(&mut self, other: BookReconcile) {
        self.accounts += other.accounts;
        self.orders += other.orders;
        self.working += other.working;
        self.positions += other.positions;
        self.divergences.extend(other.divergences);
    }
}

/// The account axes of the KR `order-cash` body that no [`OrderIntent`] carries.
///
/// `CANO` and `ACNT_PRDT_CD` are broker account identity. This adapter never
/// derives them from the domain `account_id`, and a Shadow deployment states
/// the non-secret shadow book identity here: the live adapter is where a real
/// account number belongs (`.claude/rules/security.md`, "비밀 출력 금지").
///
/// The TR id is not declared: it is the real-environment id KIS documents for
/// the side (`TTTC0012U` buy, `TTTC0011U` sell), which is what a live run
/// sends — so a superseded id cannot be configured into the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrOrderRouting {
    cano: String,
    account_product_code: String,
}

impl KrOrderRouting {
    /// Builds the routing, refusing a blank field.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank value: a payload keyed by a
    /// blank account is not a payload a live run could be compared against.
    pub fn new(
        cano: impl Into<String>,
        account_product_code: impl Into<String>,
    ) -> Result<KrOrderRouting, DomainError> {
        let routing = KrOrderRouting {
            cano: cano.into(),
            account_product_code: account_product_code.into(),
        };
        for (field, value) in [
            ("routing.cano", &routing.cano),
            (
                "routing.account_product_code",
                &routing.account_product_code,
            ),
        ] {
            if value.trim().is_empty() {
                return Err(refuse(field, "must not be blank"));
            }
        }
        Ok(routing)
    }

    /// `tr_id` header for this side.
    const fn tr_id(side: Side) -> &'static str {
        match side {
            Side::Buy => KIS_TR_ID_CASH_BUY,
            Side::Sell => KIS_TR_ID_CASH_SELL,
        }
    }
}

/// The account axes of the KIS overseas `order` body that no [`OrderIntent`]
/// carries — the same two as the KR body's, stated for the same reason
/// ([`KrOrderRouting`]). The TR id is the real-environment id of the side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsOrderRouting {
    cano: String,
    account_product_code: String,
}

impl UsOrderRouting {
    /// Builds the routing, refusing a blank field.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank value.
    pub fn new(
        cano: impl Into<String>,
        account_product_code: impl Into<String>,
    ) -> Result<UsOrderRouting, DomainError> {
        let KrOrderRouting {
            cano,
            account_product_code,
        } = KrOrderRouting::new(cano, account_product_code)?;
        Ok(UsOrderRouting {
            cano,
            account_product_code,
        })
    }

    /// `tr_id` header for this side.
    const fn tr_id(side: Side) -> &'static str {
        match side {
            Side::Buy => KIS_TR_ID_US_BUY,
            Side::Sell => KIS_TR_ID_US_SELL,
        }
    }
}

/// The US exchange an instrument's overseas order is routed to:
/// `OVRS_EXCG_CD` (`order.py:50`), the three the US TR ids take (`:112`,
/// `:129`).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize, serde::Serialize,
)]
pub enum UsExchange {
    /// `NASD` 나스닥.
    #[serde(rename = "NASD")]
    Nasd,
    /// `NYSE` 뉴욕.
    #[serde(rename = "NYSE")]
    Nyse,
    /// `AMEX` 아멕스.
    #[serde(rename = "AMEX")]
    Amex,
}

impl UsExchange {
    /// The `OVRS_EXCG_CD` value.
    pub const fn code(self) -> &'static str {
        match self {
            UsExchange::Nasd => "NASD",
            UsExchange::Nyse => "NYSE",
            UsExchange::Amex => "AMEX",
        }
    }
}

/// The routing of a venue's orders: which KIS body its payload is, and the
/// account axes that body carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderRouting {
    /// The KR `order-cash` body.
    Kr(KrOrderRouting),
    /// The US overseas `order` body.
    Us(UsOrderRouting),
}

impl OrderRouting {
    /// The market whose body this is.
    pub const fn market(&self) -> MarketId {
        match self {
            OrderRouting::Kr(_) => MarketId::Kr,
            OrderRouting::Us(_) => MarketId::Us,
        }
    }
}

impl From<KrOrderRouting> for OrderRouting {
    fn from(routing: KrOrderRouting) -> OrderRouting {
        OrderRouting::Kr(routing)
    }
}

impl From<UsOrderRouting> for OrderRouting {
    fn from(routing: UsOrderRouting) -> OrderRouting {
        OrderRouting::Us(routing)
    }
}

// ────────────────────────────────────────────────────────────── venue profile

/// Everything about the simulated venue that is a declared input.
///
/// No field has a default. `STRATEGY.md` §15 forbids adopting an unverified
/// number, and a compiled-in latency or stress level would become the figure
/// every promotion decision was silently made against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowVenue {
    fees: FeeSchedule,
    stress: StressProfile,
    versions: ModelVersions,
    stale: StaleThresholds,
    routing: OrderRouting,
    decision_latency_ns: i64,
    submit_latency_ns: i64,
    session_end_ns: i64,
    lot_size: i64,
}

impl ShadowVenue {
    /// Declares the venue.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a negative latency, a lot size below
    /// one share — the broker lot grid has no default, exactly as
    /// [`BrokerSnapshot::new`] states — or a routing of another market than
    /// the fee schedule's: a venue builds the one body of its market.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        fees: FeeSchedule,
        stress: StressProfile,
        versions: ModelVersions,
        stale: StaleThresholds,
        routing: impl Into<OrderRouting>,
        decision_latency_ns: i64,
        submit_latency_ns: i64,
        session_end_ns: i64,
        lot_size: i64,
    ) -> Result<ShadowVenue, DomainError> {
        let routing = routing.into();
        if routing.market() != fees.market() {
            return Err(refuse(
                "venue.routing",
                format!(
                    "a {} routing cannot route a {} venue's orders",
                    routing.market().code(),
                    fees.market().code()
                ),
            ));
        }
        for (field, value) in [
            ("venue.decision_latency_ns", decision_latency_ns),
            ("venue.submit_latency_ns", submit_latency_ns),
        ] {
            if value < 0 {
                return Err(refuse(field, format!("must be >= 0, got {value}")));
            }
        }
        if lot_size < 1 {
            return Err(refuse(
                "venue.lot_size",
                format!("must be >= 1 share, got {lot_size}"),
            ));
        }
        Ok(ShadowVenue {
            fees,
            stress,
            versions,
            stale,
            routing,
            decision_latency_ns,
            submit_latency_ns,
            session_end_ns,
            lot_size,
        })
    }

    /// Market whose cost schedule and tick grid this venue runs.
    pub const fn market(&self) -> MarketId {
        self.fees.market()
    }
}

// ────────────────────────────────────────────────────────────── arm results

/// The `IMP-80` §9 triple for one order, with the evidence it was priced on.
///
/// All three are produced or none is: a Shadow result missing an arm is not a
/// three-arm result, and `STRATEGY.md` §11 separates decision quality from
/// execution quality by reading them together.
///
/// The two extra axes are what make the triple evidence rather than a number: the
/// instant the fill models were handed, and a digest of the whole tape they priced
/// against. The triple is this process's projection only — execution generation 10
/// keeps no three-arm row (FIX-1025 B7, 정민님 2026-10-25), so a restart starts
/// without it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArmResults {
    ideal: ShadowTradeResult,
    realistic: ShadowTradeResult,
    stressed: ShadowTradeResult,
    simulated_at_ns: i64,
    market_path_hash: String,
}

impl ArmResults {
    /// The order all three arms price.
    pub fn intent_id(&self) -> &str {
        self.realistic.intent_id()
    }

    /// The instant the three arms were priced at — the submission instant
    /// `preflight` recorded for this intent.
    pub const fn simulated_at_ns(&self) -> i64 {
        self.simulated_at_ns
    }

    /// `sha256` over the [`MarketPath`] all three arms were priced on.
    pub fn market_path_hash(&self) -> &str {
        &self.market_path_hash
    }

    /// The result of one arm.
    pub const fn get(&self, arm: Arm) -> &ShadowTradeResult {
        match arm {
            Arm::Ideal => &self.ideal,
            Arm::Realistic => &self.realistic,
            Arm::Stressed => &self.stressed,
        }
    }

    /// The arm whose fills became [`OrderEvent`]s (`IMP-80` §9: the promotion
    /// headline is REALISTIC together with STRESSED, and REALISTIC is the one a
    /// position can be booked from).
    pub const fn headline(&self) -> &ShadowTradeResult {
        &self.realistic
    }

    /// All three, in [`Arm::ALL`] order.
    pub const fn all(&self) -> [&ShadowTradeResult; 3] {
        [&self.ideal, &self.realistic, &self.stressed]
    }
}

/// What the venue keeps of an order's plan: how the order's fills divide over
/// the plan's lots, and the price bound a MARKET BUY holds cash at.
#[derive(Clone, Debug)]
struct OrderPlan {
    allocation: Vec<ExecutedAllocation>,
    reservation_price: Price,
}

impl OrderPlan {
    /// The plan behind `handoff`, netted exactly as execd nets it.
    fn of(handoff: &IntentHandoff) -> Result<OrderPlan, DomainError> {
        let first = handoff
            .plan
            .intents
            .first()
            .ok_or_else(|| refuse("plan.intents", "a plan with no intent"))?;
        let net = net_intents(
            first.account(),
            first.instrument_id(),
            &handoff.plan.intents,
        )
        .map_err(|error| refuse("plan.allocation", error.to_string()))?;
        Ok(OrderPlan {
            allocation: net.executed_allocation().to_vec(),
            reservation_price: handoff.plan.reservation_price,
        })
    }
}

/// The venue's own mirror of one order: execd's record replayed through the
/// same reducer, plus the fills this adapter said happened.
#[derive(Clone, Debug)]
struct SimulatedOrder {
    account_id: String,
    instrument: InstrumentId,
    record: OrderRecord,
    fills: Vec<ObservedFill>,
    /// How the order's fills divided over its lots: execd's attribution kernel
    /// over the plan, fed the fills in the order the venue reported them — or,
    /// for an order seated back after a restart, execd's durable allocator.
    /// `None` until the order has a fill.
    allocator: Option<FillAllocator>,
    /// The latest instant the venue priced the order through.
    priced_through: Option<i64>,
}

// ────────────────────────────────────────────────────────────── the adapter

/// A counterfactual venue that answers the [`ExecutionAdapter`] questions.
pub struct ShadowExecutionAdapter {
    venue: ShadowVenue,
    /// Each account's kill switch, as check 1 reads it for that account's
    /// order — the Shadow account's and a paper account priced on this tape
    /// alike ([`ShadowExecutionAdapter::set_kill_source`]).
    kills: Arc<dyn KillSource>,
    /// The cash each account opened with.
    accounts: BTreeMap<String, Money>,
    symbols: BTreeMap<String, VenueSymbol>,
    /// The US exchange of each instrument (a US venue only).
    exchanges: BTreeMap<String, UsExchange>,
    tapes: BTreeMap<String, Vec<MarketSnapshot>>,
    /// FIX-1029 Q: per instrument, the newest book of its regular session the feed read at its
    /// last advance and the instant it read it at ([`ShadowExecutionAdapter::admit_live_book`]) —
    /// what preflight's quote is when it is newer than the tape point's book
    /// ([`ShadowExecutionAdapter::market_inputs`]).
    live_books: BTreeMap<String, (PreflightQuote, i64)>,
    /// The instant each order was submitted at, fixed once it was.
    submissions: BTreeMap<String, i64>,
    /// The instant of the last preflight of an order not submitted yet.
    pending: BTreeMap<String, i64>,
    plans: BTreeMap<String, OrderPlan>,
    arms: BTreeMap<String, ArmResults>,
    book: BTreeMap<String, SimulatedOrder>,
    /// The latest host instant the venue was handed.
    clock: Option<i64>,
    /// The extended sessions' windows the feed stated for the venue's
    /// market (`extended_hours`, [`ShadowExecutionAdapter::note_extended_windows`]):
    /// an extended-session order's deadline is its window's close.
    extended: Vec<super::extended_hours::ExtendedWindow>,
    /// The day's pre-open order window the feed stated (FIX-1021 A3,
    /// `extended_hours::pre_open_window`, [`ShadowExecutionAdapter::note_pre_open_window`]):
    /// a regular-session `DAY` limit sent in it rests for the opening auction.
    pre_open: Option<super::extended_hours::ExtendedWindow>,
    /// O-30: the market calendar's phase at the feed's last advance and that instant
    /// ([`ShadowExecutionAdapter::note_session_phase`]) — a broker order's session on a tape
    /// with no point yet (`ShadowExecutionAdapter::unpointed_inputs`).
    phase: Option<(SessionPhase, i64)>,
    observations: u32,
}

/// O-30: what [`ShadowExecutionAdapter::market_inputs`] answers for an order whose tape has no
/// point at or before its instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unpointed {
    /// The Shadow venue's own order: its fills are priced on the tape, so it waits for a point.
    Refuse,
    /// A broker order: the instrument's newest book the feed read is the observation, else the
    /// order waits.
    Book,
    /// A broker's protective exit: the newest book, else the market stated `MISSING` — check 8
    /// passes the exit on it with `PROTECTIVE_OVERRIDE` and escalates (`AGENTS.md` §2).
    BookOrMissing,
}

impl Unpointed {
    /// A broker order's answer for `purpose`: a protective exit's is
    /// [`Unpointed::BookOrMissing`], every other order's [`Unpointed::Book`].
    pub(crate) fn for_broker(purpose: stock_position::Purpose) -> Unpointed {
        if purpose == stock_position::Purpose::ProtectiveExit {
            Unpointed::BookOrMissing
        } else {
            Unpointed::Book
        }
    }
}

impl ShadowExecutionAdapter {
    /// Builds the adapter around a declared venue. It starts with no market
    /// evidence, no account and no symbol: the tape and the symbols are
    /// observed, the accounts opened.
    pub fn new(venue: ShadowVenue) -> ShadowExecutionAdapter {
        ShadowExecutionAdapter {
            venue,
            kills: Arc::new(NoKillSource),
            accounts: BTreeMap::new(),
            symbols: BTreeMap::new(),
            exchanges: BTreeMap::new(),
            tapes: BTreeMap::new(),
            live_books: BTreeMap::new(),
            submissions: BTreeMap::new(),
            pending: BTreeMap::new(),
            plans: BTreeMap::new(),
            arms: BTreeMap::new(),
            book: BTreeMap::new(),
            clock: None,
            extended: Vec::new(),
            pre_open: None,
            phase: None,
            observations: 0,
        }
    }

    /// Where check 1 reads each account's kill switch. The switch is the
    /// runtime's, not the adapter's (`execution::RuntimeKillReader` reads its
    /// rows through); without a source every account reads clear
    /// ([`NoKillSource`]). Per account, never per venue: one account's kill does
    /// not hold another account's order on the same tape.
    pub fn set_kill_source(&mut self, kills: Arc<dyn KillSource>) {
        self.kills = kills;
    }

    /// Opens `account_id` in the venue's book with `initial_cash`, at the
    /// scale every later amount of the account is stated at.
    ///
    /// Opening an account again with the same cash changes nothing.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank id, negative cash, or an
    /// account already opened with other cash — a book does not restate its
    /// own opening.
    pub fn open_account(
        &mut self,
        account_id: &str,
        initial_cash: Money,
    ) -> Result<(), DomainError> {
        if account_id.trim().is_empty() {
            return Err(refuse("account.account_id", "must not be blank"));
        }
        if initial_cash.raw() < 0 {
            return Err(refuse(
                "account.initial_cash",
                format!("{account_id} cannot open with raw {}", initial_cash.raw()),
            ));
        }
        match self.accounts.get(account_id) {
            Some(held)
                if (held.raw(), held.scale()) != (initial_cash.raw(), initial_cash.scale()) =>
            {
                Err(refuse(
                    "account.initial_cash",
                    format!(
                        "{account_id} opened with raw {} at scale {}, not raw {} at scale {}",
                        held.raw(),
                        held.scale(),
                        initial_cash.raw(),
                        initial_cash.scale()
                    ),
                ))
            }
            Some(_) => Ok(()),
            None => {
                self.accounts.insert(account_id.to_string(), initial_cash);
                Ok(())
            }
        }
    }

    /// Hands the venue the host's instant. A cancel is acted on at the latest
    /// instant the venue has been handed — here, or through `preflight` or
    /// `progress` — and never before the instant it already priced the order
    /// through, so a cancel cannot undo a fill the venue reported.
    pub fn note_instant(&mut self, now_ns: i64) {
        self.clock = Some(self.clock.map_or(now_ns, |at| at.max(now_ns)));
    }

    /// Declares the venue ticker one instrument trades under.
    ///
    /// [`InstrumentId`] is an opaque canonical id by contract, so `PDNO` is
    /// never parsed out of it.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the symbol's market is not the
    /// venue's.
    pub fn declare_symbol(
        &mut self,
        instrument: &InstrumentId,
        symbol: VenueSymbol,
    ) -> Result<(), DomainError> {
        if symbol.market() != self.venue.market() {
            return Err(refuse(
                "symbol.market",
                format!(
                    "{} is a {} symbol; this venue trades {}",
                    symbol.symbol(),
                    symbol.market().code(),
                    self.venue.market().code()
                ),
            ));
        }
        self.symbols.insert(instrument.as_str().to_string(), symbol);
        Ok(())
    }

    /// Declares the US exchange one instrument's orders are routed to
    /// (`OVRS_EXCG_CD`). A US order of an instrument with none is refused its
    /// payload: the exchange is never guessed from the symbol.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the venue is not a US one.
    pub fn declare_exchange(
        &mut self,
        instrument: &InstrumentId,
        exchange: UsExchange,
    ) -> Result<(), DomainError> {
        if self.venue.market() != MarketId::Us {
            return Err(refuse(
                "symbol.exchange",
                format!(
                    "{} names a US exchange; this venue trades {}",
                    instrument.as_str(),
                    self.venue.market().code()
                ),
            ));
        }
        self.exchanges
            .insert(instrument.as_str().to_string(), exchange);
        Ok(())
    }

    /// The market this venue trades.
    pub const fn market(&self) -> MarketId {
        self.venue.market()
    }

    /// Appends one market observation for `instrument`, on its own tape — every order but an
    /// NXT-session one is priced there ([`ShadowExecutionAdapter::observe_nxt_market`]).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the instant does not advance: a tape
    /// that repeats or goes backwards makes the fill order depend on insertion
    /// order, which [`MarketPath`] refuses for the same reason.
    pub fn observe_market(
        &mut self,
        instrument: &InstrumentId,
        snapshot: MarketSnapshot,
    ) -> Result<(), DomainError> {
        self.observe_on(tape_key(instrument, OrderSession::Regular), snapshot)
    }

    /// Appends one observation of NXT's own prints for `instrument` (정민님 결정 ⑦ D7): its
    /// pre- and after-market minutes, on a tape of their own beside the instrument's KRX one —
    /// KRX's after-market overlaps NXT's, and a tape only moves forward, so one tape could not
    /// hold both. An NXT-session order is priced on this tape alone
    /// (`OrderSession::is_nxt`), every other order never sees it.
    ///
    /// # Errors
    ///
    /// As [`ShadowExecutionAdapter::observe_market`], on the NXT tape.
    pub fn observe_nxt_market(
        &mut self,
        instrument: &InstrumentId,
        snapshot: MarketSnapshot,
    ) -> Result<(), DomainError> {
        self.observe_on(tape_key(instrument, OrderSession::NxtAfter), snapshot)
    }

    /// FIX-1029 Q: the newest book of `instrument`'s regular session knowable at `read_at_ns`, as
    /// the feed read it at its advance (`market_feed`, "The book at the order's instant"): dated
    /// by its own freshness clock (`PreflightQuote::as_of_ns` — a streamed book's event time, a
    /// REST snapshot's receipt). Preflight reads it from `read_at_ns` on, when it is newer than
    /// the tape point's book.
    pub fn admit_live_book(
        &mut self,
        instrument: &InstrumentId,
        quote: PreflightQuote,
        read_at_ns: i64,
    ) {
        self.live_books
            .insert(instrument.as_str().to_string(), (quote, read_at_ns));
    }

    /// FIX-1029 Q: the feed's last read of `instrument`'s newest book answered none (or could
    /// not read): preflight reads the tape point's book alone.
    pub fn forget_live_book(&mut self, instrument: &InstrumentId) {
        self.live_books.remove(instrument.as_str());
    }

    /// FIX-1029 Q: preflight's quote of `instrument` for an order of `session` at `now_ns`
    /// ([`newer_book`]): the newest book read at the feed's last advance
    /// ([`ShadowExecutionAdapter::admit_live_book`]) for an order of the regular session, else
    /// `point`, the book the tape's last point carries, as before.
    fn newest_book(
        &self,
        instrument: &InstrumentId,
        session: OrderSession,
        point: Option<PreflightQuote>,
        now_ns: i64,
    ) -> Option<PreflightQuote> {
        let live = self
            .live_books
            .get(instrument.as_str())
            .filter(|_| session.is_regular())
            .copied();
        newer_book(point, live, now_ns)
    }

    /// Appends `snapshot` to the venue's tape `key` ([`tape_key`]).
    fn observe_on(&mut self, key: String, snapshot: MarketSnapshot) -> Result<(), DomainError> {
        let tape = self.tapes.entry(key).or_default();
        if let Some(last) = tape.last()
            && last.at_ns() >= snapshot.at_ns()
        {
            return Err(refuse(
                "market_snapshot.at_ns",
                format!("{} does not advance on {}", snapshot.at_ns(), last.at_ns()),
            ));
        }
        tape.push(snapshot);
        Ok(())
    }

    /// The three arms of one order, as this process projects them.
    ///
    /// [`None`] until the venue's answer sealed the order in this process (nothing
    /// is kept across a restart — [`ArmResults`]).
    pub fn arms(&self, intent_id: &str) -> Option<&ArmResults> {
        self.arms.get(intent_id)
    }

    /// The instant the order was submitted to this venue, once it was.
    pub fn submitted_at_ns(&self, intent_id: &str) -> Option<i64> {
        self.submissions.get(intent_id).copied()
    }

    /// The orders of this venue's book that are not terminal — working, or in unknown recovery —
    /// by intent id, with their state's code: what keeps a market's next session from replacing
    /// the venue (`ExecdDriver::replace_venue`, OVERHAUL-1103 R3 safety audit). Empty when every
    /// order is sealed.
    pub fn open_orders(&self) -> Vec<(String, &'static str)> {
        self.book
            .iter()
            .filter(|(_, order)| !order.record.state().is_terminal())
            .map(|(intent_id, order)| (intent_id.clone(), order.record.state().code()))
            .collect()
    }

    /// Every `(account, instrument)` an order of this venue's book trades,
    /// as `(account id, instrument id)`: the only pairs on which the venue
    /// holds anything — a position is built by the book's own fills — and so
    /// the pairs whose truth can move without an intent arriving.
    pub fn booked_pairs(&self) -> BTreeSet<(String, String)> {
        self.book
            .values()
            .map(|order| {
                (
                    order.account_id.clone(),
                    order.instrument.as_str().to_owned(),
                )
            })
            .collect()
    }

    /// The venue's answer for one account, from its own book: the cash it
    /// opened with moved by every fill it reported (notional and fee), the
    /// notional every working BUY holds — at its limit, a MARKET BUY at its
    /// plan's price bound — and the revision of every lot a fill touched, the
    /// number of fills applied to it. A lot with no fill is at `0`. The
    /// venue's book is the whole truth, so the answer is `HEALTHY`.
    ///
    /// An overdraft — fills that cost more than the balance — is cash the
    /// account owes: it is stated as held, so `available − reserved` is still
    /// the balance less what working buys hold, and any buy is refused.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for an account the venue never opened, or
    /// an amount that leaves `i64` or the account's scale.
    pub fn account(&self, account_id: &str) -> Result<AccountObservation, DomainError> {
        let opening = self.opening(account_id)?;
        let scale = opening.scale();
        let mut balance = opening.raw();
        let mut held = 0_i64;
        let mut fills = 0_u64;
        let mut lots: BTreeMap<LotId, u64> = BTreeMap::new();
        for (intent_id, simulated) in &self.book {
            if simulated.account_id != account_id {
                continue;
            }
            let side = simulated.record.intent().side();
            for fill in &simulated.fills {
                let notional = amount_at(fill.price, fill.qty, scale)?;
                let fee = fill.fee.normalize_to(scale)?.raw();
                balance = match side {
                    Side::Buy => balance.checked_sub(notional),
                    Side::Sell => balance.checked_add(notional),
                }
                .and_then(|balance| balance.checked_sub(fee))
                .ok_or_else(|| refuse("account.cash", "the balance left i64"))?;
                fills = fills
                    .checked_add(1)
                    .ok_or_else(|| refuse("account.revision", "fills exceed u64"))?;
                let rows = simulated
                    .allocator
                    .as_ref()
                    .and_then(|allocator| allocator.applied(&fill.fill_id))
                    .unwrap_or_default();
                for lot in rows.iter().filter_map(|row| row.lot_id()) {
                    *lots.entry(lot.clone()).or_default() += 1;
                }
            }
            if side == Side::Buy && !simulated.record.state().is_terminal() {
                let price = match simulated.record.intent().limit_price() {
                    Some(limit) => limit,
                    None => self.plan(intent_id)?.reservation_price,
                };
                held = held
                    .checked_add(amount_at(price, simulated.record.remaining(), scale)?)
                    .ok_or_else(|| refuse("account.reserved", "held cash left i64"))?;
            }
        }
        let (available, reserved) = if balance < 0 {
            let owed = balance
                .checked_neg()
                .ok_or_else(|| refuse("account.reserved", "the overdraft left i64"))?;
            let reserved = held
                .checked_add(owed)
                .ok_or_else(|| refuse("account.reserved", "held cash left i64"))?;
            (0, reserved)
        } else {
            (balance, held)
        };
        let snapshot = CapitalAccountSnapshot::new(
            account_id,
            self.venue.market(),
            Money::new(available, scale)?,
            Money::new(reserved, scale)?,
            fills,
            0,
        )
        .map_err(|deny| refuse("account", deny.to_string()))?
        .with_lot_revisions(lots);
        Ok(AccountObservation::new(snapshot, Quality::Healthy))
    }

    /// Shares of `instrument` the venue's fills put in `account_id`: bought
    /// less sold.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] when the net leaves `i64`.
    pub fn position(
        &self,
        account_id: &str,
        instrument: &InstrumentId,
    ) -> Result<Qty, DomainError> {
        let mut net = 0_i64;
        for simulated in self.book.values() {
            if simulated.account_id != account_id || &simulated.instrument != instrument {
                continue;
            }
            let filled = simulated.record.cumulative_filled().raw();
            net = match simulated.record.intent().side() {
                Side::Buy => net.checked_add(filled),
                Side::Sell => net.checked_sub(filled),
            }
            .ok_or_else(|| refuse("position.qty", "net quantity left i64"))?;
        }
        Qty::new(net, 0)
    }

    /// The cash `account_id` opened with.
    fn opening(&self, account_id: &str) -> Result<Money, DomainError> {
        self.accounts.get(account_id).copied().ok_or_else(|| {
            refuse(
                "account",
                format!("{account_id} has no account at this venue"),
            )
        })
    }

    /// The plan the venue holds for `intent_id`.
    fn plan(&self, intent_id: &str) -> Result<&OrderPlan, DomainError> {
        self.plans.get(intent_id).ok_or_else(|| {
            refuse(
                "simulated_order.plan",
                format!("{intent_id} reached the venue without its plan"),
            )
        })
    }

    /// Broker truth for one account and instrument, as this venue knows it.
    ///
    /// The scope is always [`ObservationScope::AllOrders`]: the simulated ledger
    /// *is* the whole truth for this instrument, so an order absent from this
    /// listing is genuinely absent from the book, and the chain is entitled to
    /// judge absence as divergence rather than as an open-order listing's
    /// ordinary silence.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a negative validity window or an
    /// unrepresentable net quantity.
    pub fn observe(
        &mut self,
        account_id: &str,
        instrument: &InstrumentId,
        observed_at_ns: i64,
        valid_for_ns: i64,
    ) -> Result<ReconcileObservation, DomainError> {
        if valid_for_ns < 0 {
            return Err(refuse(
                "observation.valid_for_ns",
                format!("must be >= 0, got {valid_for_ns}"),
            ));
        }
        let valid_until_ns = observed_at_ns
            .checked_add(valid_for_ns)
            .ok_or_else(|| refuse("observation.valid_until_ns", "instant left i64"))?;

        let position_qty = self.position(account_id, instrument)?;
        let mut orders = Vec::new();
        for simulated in self.book.values() {
            if simulated.account_id != account_id || &simulated.instrument != instrument {
                continue;
            }
            let record = &simulated.record;
            // Before submission the broker knows nothing about the order, so it
            // is not part of what the listing enumerates.
            if matches!(record.state(), OrderState::Intent | OrderState::Preflight) {
                continue;
            }
            let broker_order_id = record.order_id().cloned().ok_or_else(|| {
                refuse("observation.broker_order_id", "submitted order has no id")
            })?;
            orders.push(ObservedOrder {
                intent_id: record.intent().intent_id().to_string(),
                broker_order_id,
                state: record.state(),
                cumulative_filled: record.cumulative_filled(),
                cancelled: record.cancelled(),
                avg_fill_price: record.avg_fill_price(),
                fills: simulated.fills.clone(),
            });
        }

        self.observations = self
            .observations
            .checked_add(1)
            .ok_or_else(|| refuse("observation.observation_id", "counter exhausted"))?;
        Ok(ReconcileObservation {
            observation_id: format!(
                "shadow-obs:{account_id}:{}:{:04}",
                instrument.as_str(),
                self.observations
            ),
            account_id: account_id.to_string(),
            instrument_id: instrument.clone(),
            observed_at_ns,
            valid_until_ns,
            position_qty: Some(position_qty),
            orders,
            scope: ObservationScope::AllOrders,
        })
    }

    /// Execd's whole book against this venue's, for the accounts this venue
    /// books: every order either side says reached the broker, every
    /// `(account, instrument)` position and every account's cash
    /// ([`BookReconcile`]).
    ///
    /// This is the venue's answer to "reconcile pending broker state" (§10):
    /// in Shadow the venue's book is the broker's, so the comparison is made
    /// against it, and every disagreement is named rather than counted as
    /// agreement.
    ///
    /// * **Orders** — an order is the broker's once it carries a broker order
    ///   id. Each one held by both books must agree on state, filled and
    ///   cancelled quantity and the fills (ids and facts); one held by only
    ///   one book is a divergence. An order execd has moved to
    ///   `PENDING_CANCEL` that the venue still works is a cancel the venue has
    ///   not been asked yet, not a disagreement, and it stays counted as
    ///   working.
    /// * **Positions** — the venue's net fills per pair against the net of
    ///   execd's records.
    /// * **Cash** — the account's opening moved by each book's own fills: the
    ///   venue's reported fills against execd's fill ledgers (notional and fee).
    ///
    /// Orders of an account this venue does not book are not this venue's to
    /// judge.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for an amount that leaves `i64` or an
    /// execd fill without a fee.
    pub fn reconcile_book(&self, execd: &[BookedOrder]) -> Result<BookReconcile, DomainError> {
        let mut report = BookReconcile {
            accounts: self.accounts.len(),
            ..BookReconcile::default()
        };
        let mut held: BTreeMap<&str, &OrderRecord> = BTreeMap::new();
        for booked in execd {
            let intent = booked.record.intent();
            if self.accounts.contains_key(intent.account_id()) && booked.record.order_id().is_some()
            {
                held.insert(intent.intent_id(), &booked.record);
            }
        }
        for (intent_id, simulated) in &self.book {
            if !self.accounts.contains_key(&simulated.account_id)
                || simulated.record.order_id().is_none()
            {
                continue;
            }
            report.orders += 1;
            let venue = &simulated.record;
            if !venue.state().is_terminal() {
                report.working += 1;
            }
            let Some(record) = held.remove(intent_id.as_str()) else {
                report.divergences.push(format!(
                    "order {intent_id}: the venue holds it ({}), execd does not",
                    venue.state().code()
                ));
                continue;
            };
            let cancel_asked = record.state() == OrderState::PendingCancel
                && !venue.state().is_terminal()
                && venue.state() != OrderState::PendingCancel;
            if record.state() != venue.state() && !cancel_asked {
                report.divergences.push(format!(
                    "order {intent_id}: execd {} vs venue {}",
                    record.state().code(),
                    venue.state().code()
                ));
            }
            if record.order_id() != venue.order_id() {
                report.divergences.push(format!(
                    "order {intent_id}: broker order id differs between the books"
                ));
            }
            if record.cumulative_filled() != venue.cumulative_filled()
                || record.cancelled() != venue.cancelled()
            {
                report.divergences.push(format!(
                    "order {intent_id}: execd filled {} cancelled {} vs venue filled {} cancelled {}",
                    record.cumulative_filled().raw(),
                    record.cancelled().raw(),
                    venue.cumulative_filled().raw(),
                    venue.cancelled().raw()
                ));
            }
            if record.fills() != venue.fills() {
                report.divergences.push(format!(
                    "order {intent_id}: execd holds {} fills, the venue {} or with other facts",
                    record.fills().len(),
                    venue.fills().len()
                ));
            }
        }
        for (intent_id, record) in held {
            report.orders += 1;
            report.divergences.push(format!(
                "order {intent_id}: execd holds it ({}), the venue does not",
                record.state().code()
            ));
        }

        // Positions: every pair either book has an order on.
        let mut execd_net: BTreeMap<(&str, &str), (&InstrumentId, i64)> = BTreeMap::new();
        for booked in execd {
            let intent = booked.record.intent();
            if !self.accounts.contains_key(intent.account_id()) {
                continue;
            }
            let filled = booked.record.cumulative_filled().raw();
            let (_, net) = execd_net
                .entry((intent.account_id(), intent.instrument_id().as_str()))
                .or_insert((intent.instrument_id(), 0));
            *net = match intent.side() {
                Side::Buy => net.checked_add(filled),
                Side::Sell => net.checked_sub(filled),
            }
            .ok_or_else(|| refuse("reconcile.position", "net quantity left i64"))?;
        }
        for simulated in self.book.values() {
            if self.accounts.contains_key(&simulated.account_id) {
                execd_net
                    .entry((simulated.account_id.as_str(), simulated.instrument.as_str()))
                    .or_insert((&simulated.instrument, 0));
            }
        }
        for ((account_id, _), (instrument, net)) in execd_net {
            report.positions += 1;
            let venue = self.position(account_id, instrument)?;
            if venue.raw() != net || venue.scale() != 0 {
                report.divergences.push(format!(
                    "position {account_id}/{}: execd {net} vs venue {}",
                    instrument.as_str(),
                    venue.raw()
                ));
            }
        }

        // Cash: the opening moved by each book's own fills.
        for (account_id, opening) in &self.accounts {
            let scale = opening.scale();
            let mut venue = opening.raw();
            for simulated in self.book.values() {
                if &simulated.account_id != account_id {
                    continue;
                }
                let side = simulated.record.intent().side();
                for fill in &simulated.fills {
                    venue = cash_after(venue, side, fill.qty, fill.price, fill.fee, scale)?;
                }
            }
            let mut held_cash = opening.raw();
            for booked in execd {
                let intent = booked.record.intent();
                if intent.account_id() != account_id {
                    continue;
                }
                let ledger = booked.record.fills();
                for fill_id in ledger.ids() {
                    let Some(facts) = ledger.get(fill_id) else {
                        continue;
                    };
                    let fee = facts.fee().ok_or_else(|| {
                        refuse(
                            "reconcile.cash",
                            format!("{} holds a fill without a fee", intent.intent_id()),
                        )
                    })?;
                    held_cash = cash_after(
                        held_cash,
                        intent.side(),
                        facts.qty(),
                        facts.price(),
                        fee,
                        scale,
                    )?;
                }
            }
            if venue != held_cash {
                report.divergences.push(format!(
                    "cash {account_id}: execd {held_cash} vs venue {venue} (raw, scale {scale})"
                ));
            }
        }
        Ok(report)
    }

    /// The market half of a preflight of `account_id`'s order at `now_ns`,
    /// from the last point at or before it of the tape the order's `session`
    /// is priced on ([`tape_key`]: an NXT session's is NXT's own, so its first
    /// order of a day waits until one NXT minute is on it): the session and instrument
    /// status the point's phase states, the market state (the lane's quality,
    /// the account's own kill switch, the venue's stale tiers) and the quote
    /// dated at its book's own observation, so check 13 judges its age — the
    /// newest book the feed read at its last advance when it is newer than the
    /// point's (FIX-1029 Q, [`ShadowExecutionAdapter::newest_book`]: a point is a
    /// traded second, and a name that has not printed for a while still has a
    /// live book). The
    /// Shadow venue's preflight and a paper venue priced on this tape
    /// (`kis_venue::PaperPreflight`) read the market through this one
    /// function, so the two are never told different stories about one
    /// instant — and each order is judged under its own account's kill. An
    /// account whose switch does not read holds a new-risk order
    /// (`risk_increasing`, `Err`) and judges a protective one as under a kill
    /// (`kill_source.rs`, "A switch that does not read is not a kill").
    ///
    /// FIX-1021 A3: an order that rests for the open (`resting`, [`rests_for_the_open`]) is
    /// open in the day's pre-open order window the feed stated
    /// ([`ShadowExecutionAdapter::note_pre_open_window`]) — the tape's last point is still the
    /// session before's close then.
    ///
    /// O-30: a tape with no point at or before `now_ns` (a name the socket never printed — US
    /// LXP all night of 11-03; a name registered by its own order, or every name after a
    /// restart, before its first print of the day) is answered as `unpointed` says
    /// ([`Unpointed`]); the Shadow venue's own preflight refuses as before.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn market_inputs(
        &self,
        instrument: &InstrumentId,
        account_id: &str,
        strategy: Option<&str>,
        risk_increasing: bool,
        session: OrderSession,
        resting: bool,
        unpointed: Unpointed,
        now_ns: i64,
    ) -> std::result::Result<MarketInputs, String> {
        // The account's kill, and a scoped kill of the order's strategy or
        // instrument (lead 46 2026-10-13).
        let kill = self
            .kills
            .kill_scoped(account_id, strategy, instrument.as_str())
            .for_order(risk_increasing)?;
        let snapshot = match self.snapshot_at(instrument, session, now_ns) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return self
                    .unpointed_inputs(instrument, session, resting, kill, unpointed, now_ns)
                    .map_err(|why| format!("{error}; {why}"));
            }
        };
        let (session_open, instrument_status) =
            self.session_answer(snapshot.point().session(), session, resting, now_ns);
        let point = match snapshot.book() {
            None => None,
            Some((book, observed_at_ns)) => Some(
                PreflightQuote::new(
                    book.bid(),
                    book.ask(),
                    book.bid_size(),
                    book.ask_size(),
                    observed_at_ns,
                    book.quality(),
                )
                .map_err(|deny| deny.to_string())?,
            ),
        };
        let quote = self.newest_book(instrument, session, point, now_ns);
        Ok(MarketInputs {
            session_open,
            instrument_status,
            market: MarketState::new(snapshot.quality(), snapshot.at_ns(), kill, self.venue.stale),
            quote,
            at_ns: snapshot.at_ns(),
        })
    }

    /// The broker gate's two answers for an order of `session` in the market's `phase` at
    /// `now_ns` ([`broker_view`]). An extended-session order is open while its window is
    /// (정민님 결정 ⑦, `extended_hours`): the after-market lane lays the session's minutes on
    /// the tape only as each one ends, so the tape's last point may still be the regular close
    /// when the breach is judged. An order that rests for the open is open in the day's
    /// pre-open order window (FIX-1021 A3).
    fn session_answer(
        &self,
        phase: SessionPhase,
        session: OrderSession,
        resting: bool,
        now_ns: i64,
    ) -> (bool, InstrumentStatus) {
        let (mut session_open, instrument_status) = broker_view(phase, session);
        if !session.is_regular() {
            session_open = self
                .extended
                .iter()
                .any(|window| window.session == session && window.contains(now_ns));
        } else if resting
            && !session_open
            && self.pre_open.is_some_and(|window| window.contains(now_ns))
        {
            session_open = true;
        }
        (session_open, instrument_status)
    }

    /// O-30: the market half of a broker order's preflight on a tape with no point at or
    /// before `now_ns` ([`Unpointed`]). The session is the market calendar's phase the feed
    /// stated at its last advance ([`ShadowExecutionAdapter::note_session_phase`]) — the
    /// precedent of the one-name paper tool, which judges a single paper order on its REST book
    /// and the calendar. Then:
    ///
    /// * the instrument's newest book the feed read (the collector's `quotes`, a socket's or a
    ///   REST snapshot's — [`ShadowExecutionAdapter::admit_live_book`]) is the observation: the
    ///   market's quality and instant are the book's, and the book is the quote — checks 8 and
    ///   13 judge it as they judge a tape point's;
    /// * no book and a protective exit ([`Unpointed::BookOrMissing`]): the market is stated
    ///   `MISSING` with no event known (instant `0`), the honest answer — check 8 passes the
    ///   protective exit on it only with `PROTECTIVE_OVERRIDE` and the escalation tier's
    ///   `OPERATOR_ESCALATION`, check 13 passes it without a quote recording `QUOTE_ABSENT`,
    ///   and every other check (position truth, quantity, lot, tick, band) runs as on any
    ///   order (`AGENTS.md` §2: a new-risk block never holds a protective exit);
    /// * anything else: the reason, and the order waits for an observation.
    fn unpointed_inputs(
        &self,
        instrument: &InstrumentId,
        session: OrderSession,
        resting: bool,
        kill: stock_position::KillState,
        unpointed: Unpointed,
        now_ns: i64,
    ) -> std::result::Result<MarketInputs, String> {
        if unpointed == Unpointed::Refuse {
            return Err("the order waits for a point on the tape".to_string());
        }
        let Some((phase, phase_at_ns)) = self.phase.filter(|(_, at_ns)| *at_ns <= now_ns) else {
            return Err("and the feed stated no session phase at or before it".to_string());
        };
        let (session_open, instrument_status) =
            self.session_answer(phase, session, resting, now_ns);
        match (
            self.newest_book(instrument, session, None, now_ns),
            unpointed,
        ) {
            (Some(book), _) => Ok(MarketInputs {
                session_open,
                instrument_status,
                market: MarketState::new(book.quality(), book.as_of_ns(), kill, self.venue.stale),
                quote: Some(book),
                at_ns: phase_at_ns,
            }),
            (None, Unpointed::BookOrMissing) => Ok(MarketInputs {
                session_open,
                instrument_status,
                market: MarketState::new(Quality::Missing, 0, kill, self.venue.stale),
                quote: None,
                at_ns: phase_at_ns,
            }),
            (None, _) => Err("and the feed holds no book of it".to_string()),
        }
    }

    /// The market calendar's phase at the feed's advance and that instant
    /// (`market_feed::phase_of`), replacing the last; `None` when the calendar has no answer
    /// (O-30, `ShadowExecutionAdapter::unpointed_inputs`).
    pub fn note_session_phase(&mut self, phase: Option<(SessionPhase, i64)>) {
        self.phase = phase;
    }

    /// The latest observation at or before `now_ns` on the tape an order of
    /// `session` is priced on ([`tape_key`]), or a refusal.
    fn snapshot_at(
        &self,
        instrument: &InstrumentId,
        session: OrderSession,
        now_ns: i64,
    ) -> Result<MarketSnapshot, DomainError> {
        let key = tape_key(instrument, session);
        self.tapes
            .get(&key)
            .and_then(|tape| {
                tape.iter()
                    .rev()
                    .find(|snapshot| snapshot.at_ns() <= now_ns)
                    .copied()
            })
            .ok_or_else(|| {
                refuse(
                    "market_snapshot",
                    format!("no observation at or before {now_ns} for {key}"),
                )
            })
    }

    /// The tape of `instrument` an order of `session` ([`tape_key`]) submitted
    /// at `submitted_at_ns` is priced on up to `until_ns`: the last point
    /// before the submission — the last touch the order could have seen — and
    /// every point after it up to and including `until_ns`. No point after
    /// `until_ns` is read.
    fn path_through(
        &self,
        instrument: &InstrumentId,
        session: OrderSession,
        submitted_at_ns: i64,
        until_ns: i64,
    ) -> Result<MarketPath, DomainError> {
        let tape = self
            .tapes
            .get(&tape_key(instrument, session))
            .map_or(&[][..], Vec::as_slice);
        let end = tape.partition_point(|snapshot| snapshot.at_ns() <= until_ns);
        let start = tape[..end]
            .partition_point(|snapshot| snapshot.at_ns() < submitted_at_ns)
            .saturating_sub(1);
        let points: Vec<MarketPoint> = tape[start..end].iter().map(MarketSnapshot::point).collect();
        MarketPath::new(points).map_err(|error| refuse("market_path", error.to_string()))
    }

    /// The fill models' context: the venue's latencies, fees and session end,
    /// and the strategy's own deadline when it stated one.
    ///
    /// An extended-session order's session ends at its window's close — the
    /// window of its session holding its submission (정민님 결정 ⑦); one
    /// submitted outside every window ends at once.
    fn fill_context(
        &self,
        intent: &OrderIntent,
        submitted_at_ns: i64,
        strategy_expiry_ns: Option<i64>,
    ) -> Result<FillContext, DomainError> {
        let session_end_ns = if intent.session().is_regular() {
            self.venue.session_end_ns
        } else {
            self.extended
                .iter()
                .find(|window| {
                    window.session == intent.session() && window.contains(submitted_at_ns)
                })
                .map_or(submitted_at_ns, |window| window.close_ns)
        };
        FillContext::new(
            self.venue.decision_latency_ns,
            self.venue.submit_latency_ns,
            self.venue.fees.clone(),
            session_end_ns,
            strategy_expiry_ns,
        )
        .map_err(|error| refuse("fill_context", error.to_string()))
    }

    /// The extended sessions' windows of the venue's market the feed states
    /// at each advance (`market_feed`, `extended_hours`), replacing the last.
    pub fn note_extended_windows(&mut self, windows: Vec<super::extended_hours::ExtendedWindow>) {
        self.extended = windows;
    }

    /// The day's pre-open order window of the venue's market the feed states at each advance
    /// (`extended_hours::pre_open_window`; `None` on a day that does not trade), replacing the
    /// last (FIX-1021 A3).
    pub fn note_pre_open_window(&mut self, window: Option<super::extended_hours::ExtendedWindow>) {
        self.pre_open = window;
    }
}

/// Whether `order` rests for the open when sent before it (FIX-1021 A3): a regular-session
/// `DAY` `LIMIT` — the exchange queues it for the opening auction, its limit bounding the fill.
pub(crate) fn rests_for_the_open(order: &OrderIntent) -> bool {
    order.session().is_regular()
        && order.kind() == OrderKind::Limit
        && order.tif() == TimeInForce::Day
}

/// The suffix of an instrument's NXT tape key ([`tape_key`]): an internal key of the venue's
/// tapes, never an [`InstrumentId`].
const NXT_TAPE_SUFFIX: &str = "#NXT";

/// The key of the venue's tape an order of `session` on `instrument` is priced on (정민님 결정
/// ⑦ D7): an NXT session's on NXT's own prints (`<instrument>#NXT`,
/// [`ShadowExecutionAdapter::observe_nxt_market`]), every other session's on the instrument's
/// own tape — the regular session and the KRX/US extended sessions alike.
fn tape_key(instrument: &InstrumentId, session: OrderSession) -> String {
    if session.is_nxt() {
        format!("{}{NXT_TAPE_SUFFIX}", instrument.as_str())
    } else {
        instrument.as_str().to_string()
    }
}

/// FIX-1029 Q ([`ShadowExecutionAdapter::newest_book`]): `live` — a book and the instant the
/// feed read it at — when it was read at or before `now_ns`, is dated at or before it, and is no
/// older than `point` (the tape point's book); else `point`. A book read after `now_ns` was not
/// knowable at the order's instant.
fn newer_book(
    point: Option<PreflightQuote>,
    live: Option<(PreflightQuote, i64)>,
    now_ns: i64,
) -> Option<PreflightQuote> {
    let live = live
        .filter(|(quote, read_at_ns)| *read_at_ns <= now_ns && quote.as_of_ns() <= now_ns)
        .map(|(quote, _)| quote);
    match (point, live) {
        (Some(point), Some(live)) if live.as_of_ns() < point.as_of_ns() => Some(point),
        (_, Some(live)) => Some(live),
        (point, None) => point,
    }
}

/// What a session phase means to the broker gate.
///
/// Two axes, because preflight asks two questions and they are not the same
/// one. `session_open` is "is the continuous book matching": a pre-open, an
/// auction call and a closed market all answer no, and check 6 denies with
/// `SESSION_CLOSED`. `instrument_status` is "has the exchange suspended this
/// name": a halt and a price-limit lock answer yes, and check 7 denies with
/// `INSTRUMENT_HALTED`. A KRX 변동성완화장치 (VI) call answers no to both
/// questions' refusals: the exchange takes orders through it.
/// The market half of a preflight ([`ShadowExecutionAdapter::market_inputs`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MarketInputs {
    /// The point's phase is a continuous session.
    pub session_open: bool,
    /// Halted in a suspended phase, tradable otherwise.
    pub instrument_status: InstrumentStatus,
    /// The lane's quality, the kill latch and the venue's stale tiers.
    pub market: MarketState,
    /// The point's book, dated at its own observation.
    pub quote: Option<PreflightQuote>,
    /// The point's instant.
    pub at_ns: i64,
}

/// The broker gate's two answers for a phase: `(session_open,
/// instrument_status)`, as the doc on [`MarketInputs`] reads them.
///
/// A KRX VI single-price call is neither closed nor suspended: the exchange keeps taking new,
/// amended and cancelled orders through it and matches them when it ends, so
/// an order passes both checks and the fill models hold it to the call's
/// match (`stock_execution` `SessionPhase::is_vi_call`). New risk inside and
/// just after a call is the runner's to hold (`STRATEGY.md` §5-1 X-3,
/// `composition/vi.rs`); a protective exit is never held by one.
///
/// The session is open for an order when the phase matches the order's
/// session (`SessionPhase::matches`): a regular order in the regular session,
/// an extended-session order at an after-market point (정민님 결정 ⑦). A VI
/// call and a suspension are the regular session's.
pub(crate) const fn broker_view(
    session: SessionPhase,
    order: OrderSession,
) -> (bool, InstrumentStatus) {
    if session.is_vi_call() {
        return (order.is_regular(), InstrumentStatus::Tradable);
    }
    if session.is_suspended() {
        return (order.is_regular(), InstrumentStatus::Halted);
    }
    (session.matches(order), InstrumentStatus::Tradable)
}

/// `sha256` over every field of every point on `path`.
///
/// The input-determinism witness [`ArmResults::market_path_hash`] carries: the three
/// arms are a pure function of this tape, the intent and the venue, so two runs that
/// priced different results were given different tapes.
///
/// Written out field by field because [`MarketPath`] has no serde shape — its
/// constructor is the only way in, on purpose — and a `Debug` rendering is not a
/// contract. Every optional field contributes an **empty** part when it is
/// absent, which length framing keeps distinct from any present value including
/// `0`: a missing volume hint and a zero volume hint are different facts
/// (project principle D).
fn market_path_digest(path: &MarketPath) -> String {
    let blank = String::new;
    let mut parts: Vec<String> = Vec::new();
    for point in path.points() {
        parts.push(point.at_ns().to_string());
        parts.push(point.session().code().to_string());
        match point.quote() {
            Some(quote) => parts.extend([
                quote.bid().raw().to_string(),
                quote.ask().raw().to_string(),
                quote.ask().scale().to_string(),
                quote.bid_size().raw().to_string(),
                quote.ask_size().raw().to_string(),
                quote.quality().code().to_string(),
            ]),
            None => parts.extend([blank(), blank(), blank(), blank(), blank(), blank()]),
        }
        match point.trade() {
            Some(trade) => parts.extend([
                trade.price().raw().to_string(),
                trade.price().scale().to_string(),
                trade.size().raw().to_string(),
                trade.origin().code().to_string(),
            ]),
            None => parts.extend([blank(), blank(), blank(), blank()]),
        }
        match point.auction_price() {
            Some(price) => parts.extend([price.raw().to_string(), price.scale().to_string()]),
            None => parts.extend([blank(), blank()]),
        }
        parts.push(
            point
                .volume_hint()
                .map_or_else(blank, |hint| hint.raw().to_string()),
        );
        parts.push(
            point
                .volatility_hint()
                .map_or_else(blank, |hint| hint.get().to_string()),
        );
    }
    let framed: Vec<&str> = parts.iter().map(String::as_str).collect();
    framed_digest(&framed)
}

/// `sha256` over length-framed parts, so no two different tuples can produce
/// one identity by concatenation.
fn framed_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.len().to_string().as_bytes());
        hasher.update(b":");
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Re-expresses `value` at `scale`, rounding **up** when digits must be dropped.
///
/// The durable account arithmetic (`execution_accounts`, `open_positions`) adds
/// raw fee integers at the account's own money scale, while
/// [`FeeSchedule::fill_fee`] returns the exact fee at the wider rate scale.
/// Rounding up is the conservative direction — a Shadow P&L is never flattered
/// by a truncated fee — and the exact figure is what [`ShadowTradeResult`]
/// keeps. The real per-fill rounding a broker applies is `STRATEGY.md` §15 U7,
/// unmeasured: this is a stated convention, not a measurement.
pub(crate) fn fee_at_scale(value: Money, scale: u8) -> Result<Money, DomainError> {
    if value.scale() <= scale {
        return value.normalize_to(scale);
    }
    let factor = 10_i64
        .checked_pow(u32::from(value.scale() - scale))
        .ok_or(DomainError::NumericOverflow)?;
    value
        .round_to_tick(factor, RoundMode::Up)?
        .normalize_to(scale)
}

/// `price × qty` as a raw amount at the account's money `scale`: whole shares
/// at the price's own scale, re-expressed without dropping a digit.
fn amount_at(price: Price, qty: Qty, scale: u8) -> Result<i64, DomainError> {
    if qty.scale() != 0 {
        return Err(refuse(
            "account.qty",
            format!("must be whole shares, got scale {}", qty.scale()),
        ));
    }
    let raw = price
        .raw()
        .checked_mul(qty.raw())
        .ok_or_else(|| refuse("account.notional", "notional left i64"))?;
    Ok(Money::new(raw, price.scale())?.normalize_to(scale)?.raw())
}

/// `balance` after one fill: a BUY pays its notional, a SELL receives it, and
/// both pay the fee — the rule [`ShadowExecutionAdapter::account`] books cash
/// by.
fn cash_after(
    balance: i64,
    side: Side,
    qty: Qty,
    price: Price,
    fee: Money,
    scale: u8,
) -> Result<i64, DomainError> {
    let notional = amount_at(price, qty, scale)?;
    let fee = fee.normalize_to(scale)?.raw();
    match side {
        Side::Buy => balance.checked_sub(notional),
        Side::Sell => balance.checked_add(notional),
    }
    .and_then(|balance| balance.checked_sub(fee))
    .ok_or_else(|| refuse("reconcile.cash", "the balance left i64"))
}

/// Renders a fixed-point price the way the KIS body states it.
///
/// KR order prices are whole 원, so a fractional scale is refused rather than
/// rounded: a payload that quietly re-priced the order is not the payload a
/// live run would be compared against.
fn kis_price(price: Price) -> Result<String, DomainError> {
    if price.scale() != 0 {
        return Err(refuse(
            "payload.ORD_UNPR",
            format!(
                "KR order price must be whole 원, got scale {}",
                price.scale()
            ),
        ));
    }
    Ok(price.raw().to_string())
}

/// Renders a US price the way the overseas body states it (`order.py:71`,
/// `"145.00"`): two decimals at and above $1, four below — the SEC Rule 612
/// band's own decimals, so the text is exact
/// (`stockbot/execution/us_kis_order_client.py:48-52`). A price off the tick
/// grid is refused rather than rounded.
pub(crate) fn kis_us_price(price: Price) -> Result<String, DomainError> {
    let aligned = stock_data::tick::is_tick_aligned(MarketId::Us, price)
        .map_err(|error| refuse("payload.OVRS_ORD_UNPR", error.to_string()))?;
    if !aligned {
        return Err(refuse(
            "payload.OVRS_ORD_UNPR",
            format!(
                "raw {} at scale {} is off the US tick grid",
                price.raw(),
                price.scale()
            ),
        ));
    }
    // At the finer band's scale, a dollar is 10,000.
    let fine = price.normalize_to(price.scale().max(4))?;
    let unit = 10_i64
        .checked_pow(u32::from(fine.scale()))
        .ok_or(DomainError::NumericOverflow)?;
    let decimals: u8 = if fine.raw() >= unit { 2 } else { 4 };
    // Aligned on the band's grid, so nothing past `decimals` is dropped.
    let drop = 10_i64
        .checked_pow(u32::from(fine.scale() - decimals))
        .ok_or(DomainError::NumericOverflow)?;
    let raw = fine.raw() / drop;
    let whole = 10_i64.pow(u32::from(decimals));
    Ok(format!(
        "{}.{:0width$}",
        raw / whole,
        raw % whole,
        width = usize::from(decimals)
    ))
}

/// The marketable limit a US `MARKET` `SELL` is stated at
/// ([`US_MARKET_SELL_AGGRESSION_BP`]): `reference × (1 − 30 bp)`, floored onto
/// the exact grid of the finer band, then up onto the tick grid.
pub(crate) fn us_marketable_sell_limit(reference: Price) -> Result<Price, DomainError> {
    if reference.raw() <= 0 {
        return Err(refuse(
            "payload.OVRS_ORD_UNPR",
            "a market sell's reference price is not positive",
        ));
    }
    let reference = reference.normalize_to(reference.scale().max(4))?;
    let raw =
        i128::from(reference.raw()) * i128::from(10_000 - US_MARKET_SELL_AGGRESSION_BP) / 10_000;
    let below = Price::new(
        i64::try_from(raw).map_err(|_| DomainError::NumericOverflow)?,
        reference.scale(),
    )?;
    stock_data::tick::round_to_market_tick(MarketId::Us, below, RoundMode::Up)
        .map_err(|error| refuse("payload.OVRS_ORD_UNPR", error.to_string()))
}

/// The marketable limit an NXT-session `MARKET` `SELL` is stated at
/// ([`NXT_MARKET_SELL_AGGRESSION_BP`]): `reference × (1 − 30 bp)` in whole
/// 원, floored, then up onto the KRX tick grid.
///
/// # Errors
///
/// A reference that is not a positive whole-원 price, or one off the tick
/// table.
pub fn nxt_marketable_sell_limit(reference: Price) -> Result<Price, DomainError> {
    if reference.raw() <= 0 || reference.scale() != 0 {
        return Err(refuse(
            "payload.ORD_UNPR",
            format!(
                "an NXT market sell's reference must be a positive whole-원 price, got {} at scale {}",
                reference.raw(),
                reference.scale()
            ),
        ));
    }
    let raw =
        i128::from(reference.raw()) * i128::from(10_000 - NXT_MARKET_SELL_AGGRESSION_BP) / 10_000;
    let below = Price::new(
        i64::try_from(raw).map_err(|_| DomainError::NumericOverflow)?,
        0,
    )?;
    stock_data::tick::round_to_market_tick(MarketId::Kr, below, RoundMode::Up)
        .map_err(|error| refuse("payload.ORD_UNPR", error.to_string()))
}

impl ShadowExecutionAdapter {
    /// The KIS overseas `order` body of `order` (the constants' block, "the
    /// KIS overseas order request"), for `symbol`.
    fn us_payload(
        &self,
        routing: &UsOrderRouting,
        order: &OrderIntent,
        symbol: &VenueSymbol,
    ) -> Result<Value, DomainError> {
        let exchange = self
            .exchanges
            .get(order.instrument_id().as_str())
            .ok_or_else(|| {
                refuse(
                    "payload.OVRS_EXCG_CD",
                    format!("no US exchange for {}", order.instrument_id().as_str()),
                )
            })?;
        let price = match (order.kind(), order.limit_price(), order.side()) {
            (OrderKind::Limit, Some(limit), _) => limit,
            (OrderKind::Limit, None, _) => {
                return Err(refuse(
                    "payload.OVRS_ORD_UNPR",
                    "a LIMIT order has no limit price",
                ));
            }
            (OrderKind::Market, _, Side::Sell) => {
                us_marketable_sell_limit(self.plan(order.intent_id())?.reservation_price)?
            }
            (OrderKind::Market, _, Side::Buy) => {
                return Err(refuse(
                    "payload.ORD_DVSN",
                    "the overseas buy has no market code in the regular session \
                     (ORD_DVSN 00/32/34, order.py:58)",
                ));
            }
        };
        // The eleven keys of the official body, every one always present
        // (`order.py:156-168`).
        Ok(json!({
            "path": KIS_US_ORDER_PATH,
            "method": "POST",
            "tr_id": UsOrderRouting::tr_id(order.side()),
            "body": {
                "CANO": routing.cano,
                "ACNT_PRDT_CD": routing.account_product_code,
                "OVRS_EXCG_CD": exchange.code(),
                // KIS spells a class share `BRK/B` (`stock_provider::kis::
                // symbols`, the 2026-10-05 quote probe); the venue symbol the
                // deployment declares stays the master's `BRK.B`.
                "PDNO": to_kis_us(symbol.symbol()),
                "ORD_QTY": order.qty().raw().to_string(),
                "OVRS_ORD_UNPR": kis_us_price(price)?,
                "CTAC_TLNO": "",
                "MGCO_APTM_ODNO": "",
                "SLL_TYPE": match order.side() {
                    Side::Sell => KIS_US_SLL_TYPE_SELL,
                    Side::Buy => "",
                },
                "ORD_SVR_DVSN_CD": KIS_US_ORD_SVR_DVSN_CD,
                "ORD_DVSN": KIS_US_ORD_DVSN_LIMIT,
            },
        }))
    }

    /// Prices the `IMP-80` §9 triple of an order the venue's last answer
    /// sealed, once: on its whole life on the tape, from the last touch before
    /// its submission to the instant it ended.
    ///
    /// `acted_at_ns` is the instant the venue acted at — the host's instant of
    /// a poll or a cancel, the last point on the tape for `simulate` — and
    /// `cancel_requested` says the answer acknowledged a cancel the runtime
    /// asked for. The order ended at its last fill when it filled (or its
    /// market carry ran out), at its deadline when the venue expired it, and
    /// otherwise at the instant the venue acted on the cancel, which is then
    /// the strategy's own deadline for all three arms (`IMP-80` §7). The
    /// REALISTIC arm walks exactly the points the venue's answers were priced
    /// on, so it restates the fills the ledger holds; an arm that does not is
    /// refused rather than written.
    fn seal(
        &mut self,
        intent_id: &str,
        acted_at_ns: i64,
        cancel_requested: bool,
    ) -> Result<(), DomainError> {
        if self.arms.contains_key(intent_id) {
            return Ok(());
        }
        let Some(simulated) = self.book.get(intent_id) else {
            return Ok(());
        };
        let order = simulated.record.clone();
        if !matches!(order.state(), OrderState::Filled | OrderState::Cancelled) {
            return Ok(());
        }
        let submitted_at_ns = self.submissions.get(intent_id).copied().ok_or_else(|| {
            refuse(
                "shadow_result.submitted_at_ns",
                format!("{intent_id} sealed at a venue that never submitted it"),
            )
        })?;
        let intent = order.intent();
        let instrument = intent.instrument_id();
        let fill_intent = FillIntent::from((intent, submitted_at_ns));
        let expiry =
            (cancel_requested && order.state() == OrderState::Cancelled).then_some(acted_at_ns);
        let ctx = self.fill_context(intent, submitted_at_ns, expiry)?;

        let reached =
            self.path_through(instrument, intent.session(), submitted_at_ns, acted_at_ns)?;
        let walked = RealisticFillModel::new()
            .evaluate(&fill_intent, &reached, &ctx)
            .map_err(|error| refuse("fill_model", error.to_string()))?;
        let ended_at_ns = match walked.remainder() {
            Remainder::Cancelled(CancelCause::StrategyExpiry | CancelCause::SessionEnd) => {
                ctx.deadline().0
            }
            Remainder::Filled | Remainder::Cancelled(CancelCause::CarryExhausted) => walked
                .fills()
                .last()
                .map_or(acted_at_ns, |fill| fill.at_ns()),
            _ => acted_at_ns,
        };
        let life = self.path_through(instrument, intent.session(), submitted_at_ns, ended_at_ns)?;

        let evidence = vec![
            format!(
                "market_path:{}:{}..{}:{}",
                tape_key(instrument, intent.session()),
                life.points().first().map_or(0, |point| point.at_ns()),
                life.last_at_ns(),
                life.points().len()
            ),
            format!("order:{intent_id}"),
            format!("life:{submitted_at_ns}..{ended_at_ns}"),
        ];
        let mut results = Vec::with_capacity(3);
        for outcome in [
            IdealFillModel::new().evaluate(&fill_intent, &life, &ctx),
            RealisticFillModel::new().evaluate(&fill_intent, &life, &ctx),
            StressedFillModel::new(self.venue.stress).evaluate(&fill_intent, &life, &ctx),
        ] {
            let outcome = outcome.map_err(|error| refuse("fill_model", error.to_string()))?;
            results.push(
                ShadowTradeResult::from_outcome(
                    &outcome,
                    &fill_intent,
                    intent.entry_decision_id(),
                    intent_id,
                    &self.venue.versions,
                    &life,
                    evidence.clone(),
                )
                .map_err(|error| refuse("shadow_result", error.to_string()))?,
            );
        }
        let [ideal, realistic, stressed]: [ShadowTradeResult; 3] = results
            .try_into()
            .map_err(|_| refuse("shadow_result", "three arms did not all report"))?;
        if realistic.filled_qty() != order.cumulative_filled() {
            return Err(refuse(
                "shadow_result.realistic",
                format!(
                    "{intent_id}: the headline arm fills {} where the venue reported {}",
                    realistic.filled_qty().raw(),
                    order.cumulative_filled().raw()
                ),
            ));
        }
        self.arms.insert(
            intent_id.to_string(),
            ArmResults {
                ideal,
                realistic,
                stressed,
                simulated_at_ns: submitted_at_ns,
                market_path_hash: market_path_digest(&life),
            },
        );
        Ok(())
    }

    /// Turns the headline outcome into the events execd will apply.
    fn events_for(
        &self,
        order: &OrderRecord,
        outcome: &FillOutcome,
    ) -> Result<Vec<OrderEvent>, DomainError> {
        let intent = order.intent();
        let money_scale = self.opening(intent.account_id())?.scale();

        let mut events = Vec::new();
        if order.state() == OrderState::Submitted {
            events.push(OrderEvent::Ack);
        }
        let mut filled = 0_i64;
        for (sequence, fill) in outcome.fills().iter().enumerate() {
            filled = filled
                .checked_add(fill.qty().raw())
                .ok_or_else(|| refuse("simulated_fill.qty", "quantity left i64"))?;
            let fill_id = FillId::new(framed_digest(&[
                intent.intent_id(),
                Arm::Realistic.code(),
                &sequence.to_string(),
            ]))
            .map_err(|error| refuse("simulated_fill.fill_id", error.to_string()))?;
            events.push(OrderEvent::Fill {
                fill_id,
                qty: fill.qty(),
                price: fill.price(),
                fee: fee_at_scale(fill.fee(), money_scale)?,
            });
        }

        // `OrderState` has no `EXPIRED`: an expiry is the venue killing the
        // remainder, which the ledger states as a cancel. The cause travels on
        // the arm result's `Remainder`, not on the order event.
        if let Remainder::Cancelled(_) = outcome.remainder() {
            let remaining = order
                .remaining()
                .raw()
                .checked_sub(filled)
                .ok_or_else(|| refuse("cancel.cancelled_qty", "remainder left i64"))?;
            events.push(OrderEvent::CancelRequested);
            events.push(OrderEvent::CancelAck {
                cancelled_qty: Qty::new(remaining, 0)?,
            });
        }

        if events.len() > MAX_EVENTS {
            return Err(refuse(
                "simulated_events",
                format!(
                    "{} produced {} events, more than the bounded batch of {MAX_EVENTS}",
                    intent.intent_id(),
                    events.len()
                ),
            ));
        }
        Ok(events)
    }

    /// Replays the emitted events onto the venue's own mirror of the order, so
    /// [`ShadowExecutionAdapter::observe`] answers from the same reducer execd
    /// runs rather than from a second, hand-written state machine, and books
    /// every new fill: it is divided over the plan's lots by execd's own
    /// attribution kernel, in the order the venue reports it.
    ///
    /// The fills the venue already reported for this order stay on the mirror:
    /// a later answer (a cancel) adds to them, it does not restate the order's
    /// history, and an order listed without the fills behind its cumulative
    /// would never reconcile. `priced_through` is how far the answer read the
    /// tape.
    fn mirror(
        &mut self,
        order: &OrderRecord,
        events: &[OrderEvent],
        priced_through: Option<i64>,
    ) -> Result<(), DomainError> {
        let intent = order.intent();
        let held = self.book.get(intent.intent_id());
        let mut fills = held
            .map(|simulated| simulated.fills.clone())
            .unwrap_or_default();
        let mut allocator = held.and_then(|simulated| simulated.allocator.clone());
        let priced_through = match (
            held.and_then(|simulated| simulated.priced_through),
            priced_through,
        ) {
            (Some(before), Some(now)) => Some(before.max(now)),
            (before, now) => before.or(now),
        };
        let mut record = order.clone();
        for event in events {
            if let OrderEvent::Fill {
                fill_id,
                qty,
                price,
                fee,
            } = event
                && !fills.iter().any(|fill| &fill.fill_id == fill_id)
            {
                let order_id = record.order_id().cloned().ok_or_else(|| {
                    refuse(
                        "simulated_fill.order_id",
                        "a fill before the order has an id",
                    )
                })?;
                if allocator.is_none() {
                    allocator = Some(self.allocator_for(intent.intent_id(), &order_id)?);
                }
                if let Some(book) = allocator.as_mut() {
                    book.allocate(
                        &BrokerFill {
                            fill_id: fill_id.clone(),
                            order_id,
                            side: intent.side(),
                            qty: *qty,
                            price: *price,
                            fee: *fee,
                        },
                        intent.limit_price(),
                        AllocationRule::ProRata,
                    )
                    .map_err(|error| refuse("simulated_fill.allocation", error.to_string()))?;
                }
                fills.push(ObservedFill {
                    fill_id: fill_id.clone(),
                    qty: *qty,
                    price: *price,
                    fee: *fee,
                });
            }
            record = reduce_order(&record, event)
                .map_err(|error| refuse("simulated_order", error.to_string()))?
                .next;
        }
        self.book.insert(
            intent.intent_id().to_string(),
            SimulatedOrder {
                account_id: intent.account_id().to_string(),
                instrument: intent.instrument_id().clone(),
                record,
                fills,
                allocator,
                priced_through,
            },
        );
        Ok(())
    }

    /// A fresh attribution book for the order `order_id` names, over the plan
    /// the venue holds for `intent_id` — the one execd builds for it.
    fn allocator_for(
        &self,
        intent_id: &str,
        order_id: &OrderId,
    ) -> Result<FillAllocator, DomainError> {
        FillAllocator::new(&self.plan(intent_id)?.allocation, order_id.clone())
            .map_err(|error| refuse("simulated_order.allocation", error.to_string()))
    }

    /// The headline arm of `order`, priced on the tape up to `now_ns` from the
    /// instant it was submitted.
    ///
    /// No point after `now_ns` is read, and of the points before the submission
    /// only the last one is kept — all the walk reads there is the last touch
    /// the order could have seen. A fill's identity is its sequence among the
    /// fills of this walk, and the walk is causal, so the fills of a shorter
    /// tape are the leading fills of a longer one: a fill the venue reported
    /// before is reported under the same id again.
    fn headline_through(
        &self,
        order: &OrderRecord,
        submitted_at_ns: i64,
        now_ns: i64,
    ) -> Result<FillOutcome, DomainError> {
        let intent = order.intent();
        let path = self.path_through(
            intent.instrument_id(),
            intent.session(),
            submitted_at_ns,
            now_ns,
        )?;
        RealisticFillModel::new()
            .evaluate(
                &FillIntent::from((intent, submitted_at_ns)),
                &path,
                &self.fill_context(intent, submitted_at_ns, None)?,
            )
            .map_err(|error| refuse("fill_model", error.to_string()))
    }

    /// The fills of `outcome` that `order` does not hold yet, in venue order,
    /// as many as fit in a batch that keeps `room` events free: the events,
    /// the shares they carry, and whether every lacking fill fitted.
    fn lacking_fills(
        &self,
        order: &OrderRecord,
        outcome: &FillOutcome,
        room: usize,
    ) -> Result<(Vec<OrderEvent>, i64, bool), DomainError> {
        let intent = order.intent();
        let money_scale = self.opening(intent.account_id())?.scale();
        let mut events = Vec::new();
        let mut fresh = 0_i64;
        for (sequence, fill) in outcome.fills().iter().enumerate() {
            let fill_id = FillId::new(framed_digest(&[
                intent.intent_id(),
                Arm::Realistic.code(),
                &sequence.to_string(),
            ]))
            .map_err(|error| refuse("simulated_fill.fill_id", error.to_string()))?;
            if order.fills().contains(&fill_id) {
                continue;
            }
            if events.len() + room >= MAX_EVENTS {
                return Ok((events, fresh, false));
            }
            fresh = fresh
                .checked_add(fill.qty().raw())
                .ok_or_else(|| refuse("simulated_fill.qty", "quantity left i64"))?;
            events.push(OrderEvent::Fill {
                fill_id,
                qty: fill.qty(),
                price: fill.price(),
                fee: fee_at_scale(fill.fee(), money_scale)?,
            });
        }
        Ok((events, fresh, true))
    }

    /// What is still working on `order` once `fresh` more shares filled.
    fn working_after(order: &OrderRecord, fresh: i64) -> Result<i64, DomainError> {
        order
            .remaining()
            .raw()
            .checked_sub(fresh)
            .filter(|left| *left >= 0)
            .ok_or_else(|| refuse("progress.fills", "the venue filled more than was working"))
    }

    /// What `outcome` says that `order` does not hold yet: the fills it lacks,
    /// in venue order, then — when the outcome cancelled the remainder and every
    /// lacking fill fits in this batch — `CancelRequested` and `CancelAck` for
    /// exactly what is working after them. A batch never exceeds the chain's
    /// bound; fills that do not fit are the next poll's news.
    fn news_for(
        &self,
        order: &OrderRecord,
        outcome: &FillOutcome,
    ) -> Result<Vec<OrderEvent>, DomainError> {
        let (mut events, fresh, complete) = self.lacking_fills(order, outcome, 2)?;
        let remaining = Self::working_after(order, fresh)?;
        if complete && remaining > 0 && matches!(outcome.remainder(), Remainder::Cancelled(_)) {
            events.push(OrderEvent::CancelRequested);
            events.push(OrderEvent::CancelAck {
                cancelled_qty: Qty::new(remaining, 0)?,
            });
        }
        Ok(events)
    }

    /// Seats one order of execd's durable book into this venue — how a
    /// restarted venue learns what it had been holding
    /// (`HostService::execution_book`), so that its `ALL_ORDERS` answer names
    /// every order again and its account book adds up to what it was.
    ///
    /// The order's plan and its submission instant are kept for every order.
    /// An order with no broker order id never reached the venue and is not
    /// seated in the book. An order execd lost track of (`UNKNOWN_RECOVERY`)
    /// is re-derived from its submission: the answer is what the venue would
    /// have said had it never been interrupted, priced on the tape up to
    /// `now_ns` — and when that answer seals it, its three-arm result is priced
    /// too, for the reconcile that seals it at execd to write. Every other
    /// order is seated as execd recorded it, with the fills its ledger names
    /// and execd's own attribution of them to the lots. An order already in
    /// the book is left as it is.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a record that is not its handoff's
    /// order, a submission instant that contradicts the one the venue holds, a
    /// fill whose fee the ledger never learned, or a record the reducer refuses
    /// to rebuild.
    pub fn restore_order(&mut self, booked: &BookedOrder, now_ns: i64) -> Result<(), DomainError> {
        let record = &booked.record;
        let intent = record.intent();
        let intent_id = intent.intent_id();
        if &booked.handoff.order != intent {
            return Err(refuse(
                "restore_order.handoff",
                format!("{intent_id}: the record is not its handoff's order"),
            ));
        }
        self.plans
            .insert(intent_id.to_string(), OrderPlan::of(&booked.handoff)?);
        if let Some(submitted_at_ns) = booked.submitted_at_ns {
            if let Some(held) = self.submissions.get(intent_id)
                && *held != submitted_at_ns
            {
                return Err(refuse(
                    "restore_order.submitted_at_ns",
                    format!("{intent_id} was submitted at {held}, not {submitted_at_ns}"),
                ));
            }
            self.submissions
                .insert(intent_id.to_string(), submitted_at_ns);
        }
        let Some(order_id) = record.order_id() else {
            return Ok(());
        };
        if self.book.contains_key(intent_id) {
            return Ok(());
        }
        if record.state() == OrderState::UnknownRecovery {
            let Some(submitted_at_ns) = self.submissions.get(intent_id).copied() else {
                return Ok(());
            };
            let rebuild = |record: &OrderRecord, event: OrderEvent| {
                reduce_order(record, &event)
                    .map(|transition| transition.next)
                    .map_err(|error| refuse("restore_order", error.to_string()))
            };
            let opened = OrderRecord::new(intent.clone())
                .map_err(|error| refuse("restore_order", error.to_string()))?;
            let submitted = rebuild(
                &rebuild(&opened, OrderEvent::PreflightPassed)?,
                OrderEvent::Submitted {
                    order_id: order_id.clone(),
                },
            )?;
            let headline = self.headline_through(&submitted, submitted_at_ns, now_ns)?;
            let events = self.events_for(&submitted, &headline)?;
            self.mirror(&submitted, &events, Some(now_ns))?;
            return self.seal(intent_id, now_ns, false);
        }
        let mut fills = Vec::with_capacity(record.fills().len());
        for fill_id in record.fills().ids() {
            let facts = record
                .fills()
                .get(fill_id)
                .ok_or_else(|| refuse("restore_order.fills", "a listed fill has no facts"))?;
            fills.push(ObservedFill {
                fill_id: fill_id.clone(),
                qty: facts.qty(),
                price: facts.price(),
                fee: facts
                    .fee()
                    .ok_or_else(|| refuse("restore_order.fee", "a fill whose fee is unknown"))?,
            });
        }
        self.book.insert(
            intent_id.to_string(),
            SimulatedOrder {
                account_id: intent.account_id().to_string(),
                instrument: intent.instrument_id().clone(),
                record: record.clone(),
                fills,
                allocator: booked.allocator.clone(),
                priced_through: None,
            },
        );
        Ok(())
    }
}

impl ExecutionAdapter for ShadowExecutionAdapter {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> std::result::Result<PreflightInput, String> {
        let order = &handoff.order;
        let market = handoff.account().market();
        if market != self.venue.market() {
            return Err(refuse(
                "venue.market",
                format!(
                    "order is {} and this venue trades {}",
                    market.code(),
                    self.venue.market().code()
                ),
            )
            .to_string());
        }
        self.note_instant(now_ns);
        let observed = self
            .account(order.account_id())
            .map_err(|error| error.to_string())?;
        let plan = OrderPlan::of(handoff).map_err(|error| error.to_string())?;
        let inputs = self.market_inputs(
            order.instrument_id(),
            order.account_id(),
            handoff
                .plan
                .intents
                .first()
                .map(|intent| intent.strategy_id().as_str()),
            order.side() == Side::Buy,
            order.session(),
            rests_for_the_open(order),
            Unpointed::Refuse,
            now_ns,
        )?;

        let broker = BrokerSnapshot::new(
            observed.truth(),
            inputs.session_open,
            // The simulated venue has no outage of its own; a broker that cannot
            // take orders is a live-adapter observation.
            true,
            inputs.instrument_status,
            self.venue.lot_size,
            inputs.at_ns,
        )
        .map_err(|deny| deny.to_string())?;

        // The order is submitted, if at all, by the drive this preflight is
        // part of, at this instant — which is the instant execd records the
        // submission at. A later preflight of an order still not submitted
        // (the drive stopped before the submission) replaces it.
        self.plans.insert(order.intent_id().to_string(), plan);
        if !self.submissions.contains_key(order.intent_id()) {
            self.pending.insert(order.intent_id().to_string(), now_ns);
        }

        Ok(PreflightInput {
            broker,
            market: inputs.market,
            quote: inputs.quote,
            account: observed.snapshot().clone(),
        })
    }

    fn build_payload(&mut self, order: &OrderIntent) -> std::result::Result<Value, String> {
        let build = || -> Result<Value, DomainError> {
            if order.tif() != TimeInForce::Day {
                return Err(refuse(
                    "payload.tif",
                    format!(
                        "neither the KR order-cash nor the US order body carries a \
                         time-in-force field and ORD_DVSN has no sourced code for {}",
                        order.tif().code()
                    ),
                ));
            }
            let at_ns = self
                .pending
                .get(order.intent_id())
                .or_else(|| self.submissions.get(order.intent_id()))
                .copied()
                .ok_or_else(|| {
                    refuse(
                        "payload.submitted_at_ns",
                        format!("{} was never preflighted", order.intent_id()),
                    )
                })?;
            let symbol = self
                .symbols
                .get(order.instrument_id().as_str())
                .ok_or_else(|| {
                    refuse(
                        "payload.PDNO",
                        format!("no venue symbol for {}", order.instrument_id().as_str()),
                    )
                })?;
            if !symbol.is_valid_at(at_ns) {
                return Err(refuse(
                    "payload.PDNO",
                    format!("{} is not the ticker at {at_ns}", symbol.symbol()),
                ));
            }
            if order.qty().scale() != 0 {
                return Err(refuse(
                    "payload.ORD_QTY",
                    format!("must be whole shares, got scale {}", order.qty().scale()),
                ));
            }
            let routing = match &self.venue.routing {
                OrderRouting::Kr(routing) => routing,
                OrderRouting::Us(routing) => return self.us_payload(routing, order, symbol),
            };
            let (division, price) = match (order.kind(), order.limit_price()) {
                (OrderKind::Limit, Some(limit)) => (KIS_ORD_DVSN_LIMIT, kis_price(limit)?),
                (OrderKind::Limit, None) => {
                    return Err(refuse(
                        "payload.ORD_UNPR",
                        "a LIMIT order has no limit price",
                    ));
                }
                // NXT's pre- and after-market take limit orders only (D7): a market sell is
                // stated as its marketable limit, a market buy has no code there.
                (OrderKind::Market, _) if order.session().is_nxt() => match order.side() {
                    Side::Sell => (
                        KIS_ORD_DVSN_LIMIT,
                        kis_price(nxt_marketable_sell_limit(
                            self.plan(order.intent_id())?.reservation_price,
                        )?)?,
                    ),
                    Side::Buy => {
                        return Err(refuse(
                            "payload.ORD_DVSN",
                            "NXT's pre- and after-market take limit orders only",
                        ));
                    }
                },
                (OrderKind::Market, _) if order.session() == OrderSession::KrxAfterMarket => {
                    // The KRX after-market takes no market order: a protective
                    // sell there is its 최유리지정가 (정민님 결정 ⑦).
                    (KIS_ORD_DVSN_AFTER_BEST, KIS_MARKET_PRICE.to_string())
                }
                (OrderKind::Market, _) => (KIS_ORD_DVSN_MARKET, KIS_MARKET_PRICE.to_string()),
            };
            // The nine keys of the official body, every one always present
            // (`order_cash.py:120-130`).
            Ok(json!({
                "path": KIS_ORDER_CASH_PATH,
                "method": "POST",
                "tr_id": KrOrderRouting::tr_id(order.side()),
                "body": {
                    "CANO": routing.cano,
                    "ACNT_PRDT_CD": routing.account_product_code,
                    "PDNO": symbol.symbol(),
                    "ORD_DVSN": division,
                    "ORD_QTY": order.qty().raw().to_string(),
                    "ORD_UNPR": price,
                    "EXCG_ID_DVSN_CD": if order.session().is_nxt() {
                        KIS_EXCG_ID_NXT
                    } else {
                        KIS_EXCG_ID_KRX
                    },
                    "SLL_TYPE": match order.side() {
                        Side::Sell => KIS_SLL_TYPE_ORDINARY,
                        Side::Buy => "",
                    },
                    // A stop-limit (스탑지정가) is the one order CNDT_PRIC is
                    // for (`order_cash.py:64`); nothing here sends one.
                    "CNDT_PRIC": "",
                },
            }))
        };
        build().map_err(|error| error.to_string())
    }

    /// Submits the order at the instant its preflight was answered and prices
    /// it on the tape as it stands — which in execd is the tape up to the
    /// drive's `now`, since the feed never lays a point before it is knowable.
    /// When that answer seals the order, its three-arm result is priced too.
    fn simulate(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut run = || -> Result<Vec<OrderEvent>, DomainError> {
            let intent_id = order.intent().intent_id();
            let submitted_at_ns = match self.submissions.get(intent_id) {
                Some(at_ns) => *at_ns,
                None => {
                    let at_ns = self.pending.get(intent_id).copied().ok_or_else(|| {
                        refuse(
                            "simulate.submitted_at_ns",
                            format!("{intent_id} was never preflighted"),
                        )
                    })?;
                    self.submissions.insert(intent_id.to_string(), at_ns);
                    at_ns
                }
            };
            self.pending.remove(intent_id);
            let key = tape_key(order.intent().instrument_id(), order.intent().session());
            let acted_at_ns = self
                .tapes
                .get(&key)
                .and_then(|tape| tape.last())
                .map_or(submitted_at_ns, |last| submitted_at_ns.max(last.at_ns()));
            let headline = self.headline_through(order, submitted_at_ns, acted_at_ns)?;
            let events = self.events_for(order, &headline)?;
            self.mirror(order, &events, Some(acted_at_ns))?;
            self.seal(intent_id, acted_at_ns, false)?;
            Ok(events)
        };
        run().map_err(|error| error.to_string())
    }

    /// The venue's answer to a cancel: the order is re-priced on the tape up
    /// to the instant the venue acts on the cancel — the latest host instant
    /// it was handed, and never before the instant it already priced the order
    /// through — and the answer states the fills that reached before it and
    /// execd lacks, then `CancelAck` for whatever is still working. An order
    /// the tape filled completely is refused by exactly that statement (no
    /// `CancelAck` at all); one whose deadline passed first is acknowledged as
    /// the expiry it was. Fills that do not fit one bounded batch come first
    /// and the acknowledgement with the next ask. When the answer seals the
    /// order, its three-arm result is priced too.
    ///
    /// A venue that never held the order (no submission instant) knows it only
    /// from execd's record, and acknowledges what that record says is working.
    fn cancel(&mut self, order: &OrderRecord) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut answer = || -> Result<Vec<OrderEvent>, DomainError> {
            let intent_id = order.intent().intent_id();
            let Some(submitted_at_ns) = self.submissions.get(intent_id).copied() else {
                let remaining = order.remaining().raw();
                let events = if remaining > 0 {
                    vec![OrderEvent::CancelAck {
                        cancelled_qty: Qty::new(remaining, 0)?,
                    }]
                } else {
                    Vec::new()
                };
                self.mirror(order, &events, None)?;
                return Ok(events);
            };
            let acted_at_ns = [
                Some(submitted_at_ns),
                self.clock,
                self.book
                    .get(intent_id)
                    .and_then(|simulated| simulated.priced_through),
            ]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(submitted_at_ns);
            let headline = self.headline_through(order, submitted_at_ns, acted_at_ns)?;
            let (mut events, fresh, complete) = self.lacking_fills(order, &headline, 1)?;
            let remaining = Self::working_after(order, fresh)?;
            if complete && remaining > 0 {
                events.push(OrderEvent::CancelAck {
                    cancelled_qty: Qty::new(remaining, 0)?,
                });
            }
            self.mirror(order, &events, Some(acted_at_ns))?;
            self.seal(intent_id, acted_at_ns, true)?;
            Ok(events)
        };
        answer().map_err(|error| error.to_string())
    }

    /// Re-prices a working order on the tape as it stands at `now_ns` and
    /// answers with what execd's record lacks: the venue decides fills as the
    /// market reaches them, never ahead of it. When the answer seals the
    /// order, its three-arm result is priced too.
    fn progress(
        &mut self,
        order: &OrderRecord,
        now_ns: i64,
    ) -> std::result::Result<Vec<OrderEvent>, String> {
        let mut answer = || -> Result<Vec<OrderEvent>, DomainError> {
            self.note_instant(now_ns);
            let intent_id = order.intent().intent_id();
            let submitted_at_ns = self.submissions.get(intent_id).copied().ok_or_else(|| {
                refuse(
                    "progress.submitted_at_ns",
                    format!("{intent_id} was never submitted to this venue"),
                )
            })?;
            let headline = self.headline_through(order, submitted_at_ns, now_ns)?;
            let events = self.news_for(order, &headline)?;
            self.mirror(order, &events, Some(now_ns))?;
            self.seal(intent_id, now_ns, false)?;
            Ok(events)
        };
        answer().map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod newer_book_tests {
    use super::*;

    const SECOND: i64 = 1_000_000_000;

    fn book(as_of_ns: i64) -> PreflightQuote {
        PreflightQuote::new(
            Price::new(129_400, 0).unwrap(),
            Price::new(129_500, 0).unwrap(),
            Qty::new(400, 0).unwrap(),
            Qty::new(400, 0).unwrap(),
            as_of_ns,
            Quality::Healthy,
        )
        .unwrap()
    }

    /// FIX-1029 Q (KR-PAPER-1 006280 2026-10-28 09:01:26.4: the point's book 09:00:50, the lake's
    /// newest 09:01:25): the book the feed read at its advance is preflight's quote when it is
    /// newer than the point's; an older one, one read after the order's instant or dated after
    /// it, and none at all leave the point's book; with no point book the newest is the quote.
    #[test]
    fn the_newest_book_knowable_at_the_order_is_the_quote() {
        let now = 86 * SECOND;
        let point = Some(book(50 * SECOND));
        let fresh = book(85 * SECOND);
        assert_eq!(
            newer_book(point, Some((fresh, 85 * SECOND)), now),
            Some(fresh)
        );
        assert_eq!(
            newer_book(None, Some((fresh, 85 * SECOND)), now),
            Some(fresh)
        );
        assert_eq!(
            newer_book(point, Some((book(40 * SECOND), 85 * SECOND)), now),
            point,
            "an older book than the point's"
        );
        assert_eq!(
            newer_book(point, Some((fresh, 87 * SECOND)), now),
            point,
            "read after the order's instant"
        );
        assert_eq!(
            newer_book(point, Some((book(90 * SECOND), 85 * SECOND)), now),
            point,
            "dated after the order's instant"
        );
        assert_eq!(newer_book(point, None, now), point);
        assert_eq!(newer_book(None, None, now), None);
    }
}

#[cfg(test)]
mod unpointed_tests {
    use super::*;
    use stock_data::cost::KrCostModel;
    use stock_execution::{
        ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, Ppm, REALISTIC_FILL_RULE_ID, WARN_TIER_NS,
    };

    const SECOND: i64 = 1_000_000_000;
    const NOW: i64 = 1_793_716_200 * SECOND;

    fn adapter() -> ShadowExecutionAdapter {
        let fees = KrCostModel::default_2026().unwrap();
        let versions = ModelVersions::new(REALISTIC_FILL_RULE_ID, fees.version().as_str()).unwrap();
        let venue = ShadowVenue::new(
            FeeSchedule::Kr(fees),
            StressProfile::new(
                Ppm::new(2_000_000).unwrap(),
                Ppm::new(2_000_000).unwrap(),
                Ppm::new(2_000_000).unwrap(),
                Ppm::new(1_000).unwrap(),
            )
            .unwrap(),
            versions,
            StaleThresholds::new(
                WARN_TIER_NS,
                ENTRY_BLOCK_TIER_NS,
                ESCALATE_TIER_NS,
                60 * SECOND,
            )
            .unwrap(),
            KrOrderRouting::new("SHADOW-BOOK", "01").unwrap(),
            0,
            0,
            NOW + 3_600 * SECOND,
            1,
        )
        .unwrap();
        ShadowExecutionAdapter::new(venue)
    }

    fn book(as_of_ns: i64) -> PreflightQuote {
        PreflightQuote::new(
            Price::new(129_400, 0).unwrap(),
            Price::new(129_500, 0).unwrap(),
            Qty::new(400, 0).unwrap(),
            Qty::new(400, 0).unwrap(),
            as_of_ns,
            Quality::Healthy,
        )
        .unwrap()
    }

    fn inputs(
        adapter: &ShadowExecutionAdapter,
        unpointed: Unpointed,
    ) -> std::result::Result<MarketInputs, String> {
        adapter.market_inputs(
            &InstrumentId::new("KR:005930").unwrap(),
            "KR-PAPER-1",
            None,
            false,
            OrderSession::Regular,
            false,
            unpointed,
            NOW,
        )
    }

    /// O-30 (US-PAPER-1 LXP 11-03: no point all night, its adverse-disclosure exit refused
    /// 145,088 times with the words dropped): a tape with no point refuses the Shadow venue's
    /// own order, names why, and keeps the tape's own refusal in the words.
    #[test]
    fn a_tape_with_no_point_refuses_by_name_without_a_phase_or_for_the_shadow_venue() {
        let mut adapter = adapter();
        let why = inputs(&adapter, Unpointed::BookOrMissing)
            .map(|_| ())
            .unwrap_err();
        assert!(why.contains("no observation at or before"), "{why}");
        assert!(why.contains("no session phase"), "{why}");
        adapter.note_session_phase(Some((SessionPhase::Regular, NOW - SECOND)));
        let why = inputs(&adapter, Unpointed::Refuse).map(|_| ()).unwrap_err();
        assert!(why.contains("waits for a point on the tape"), "{why}");
        let why = inputs(&adapter, Unpointed::Book).map(|_| ()).unwrap_err();
        assert!(why.contains("holds no book"), "{why}");
        // A phase stated after the order's instant is not knowable at it.
        adapter.note_session_phase(Some((SessionPhase::Regular, NOW + SECOND)));
        let why = inputs(&adapter, Unpointed::BookOrMissing)
            .map(|_| ())
            .unwrap_err();
        assert!(why.contains("no session phase"), "{why}");
    }

    /// O-30: with the calendar's phase stated, the newest book the feed read is the market
    /// (its quality and instant) and the quote; with none, a protective exit's market is
    /// `MISSING` with no event known, never a fresh one; the phase decides the session.
    #[test]
    fn a_broker_order_with_no_point_is_judged_on_its_book_or_a_missing_market() {
        let mut adapter = adapter();
        adapter.note_session_phase(Some((SessionPhase::Regular, NOW - SECOND)));
        let missing = inputs(&adapter, Unpointed::BookOrMissing).unwrap();
        assert_eq!(missing.market.quality(), Quality::Missing);
        assert_eq!(missing.market.last_market_event_ns(), 0);
        assert_eq!(missing.quote, None);
        assert!(missing.session_open);
        assert_eq!(missing.instrument_status, InstrumentStatus::Tradable);
        assert_eq!(missing.at_ns, NOW - SECOND);

        let fresh = book(NOW - 2 * SECOND);
        adapter.admit_live_book(
            &InstrumentId::new("KR:005930").unwrap(),
            fresh,
            NOW - SECOND,
        );
        for unpointed in [Unpointed::Book, Unpointed::BookOrMissing] {
            let booked = inputs(&adapter, unpointed).unwrap();
            assert_eq!(booked.market.quality(), Quality::Healthy);
            assert_eq!(booked.market.last_market_event_ns(), NOW - 2 * SECOND);
            assert_eq!(booked.quote, Some(fresh));
            assert!(booked.session_open);
        }
        // The Shadow venue's own order still waits for a point.
        assert!(inputs(&adapter, Unpointed::Refuse).is_err());

        // Out of session the phase says so: check 6 refuses the exit as on any order.
        adapter.note_session_phase(Some((SessionPhase::Closed, NOW - SECOND)));
        assert!(
            !inputs(&adapter, Unpointed::BookOrMissing)
                .unwrap()
                .session_open
        );
    }

    /// O-30: the `MISSING` market of a protective exit with no point and no book knows no
    /// event, so it sits past the escalation tier: check 8 passes the exit on it only as the
    /// gate's protective carve-out with `PROTECTIVE_OVERRIDE` and `OPERATOR_ESCALATION`, and
    /// refuses every other order on it (`stock-execution` `golden_preflight`).
    #[test]
    fn a_missing_market_with_no_event_sits_past_the_escalation_tier() {
        let mut adapter = adapter();
        adapter.note_session_phase(Some((SessionPhase::Regular, NOW - SECOND)));
        let market = inputs(&adapter, Unpointed::BookOrMissing).unwrap().market;
        assert!(NOW - market.last_market_event_ns() >= market.stale().escalate_ns());
    }
}
