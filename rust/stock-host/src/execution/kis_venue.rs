//! The KIS 모의투자 (paper) venue: the broker side of a `PAPER` account —
//! orders really sent to KIS's simulated venue, zero real money (owner
//! approval 2026-10-04).
//!
//! # One venue, two markets
//!
//! A paper account is one market's ([`KisPaperVenueConfig::market`]): the KR
//! account (KRX cash equity, `order-cash`, `H0STCNI9`) or the US account
//! (NASD/NYSE/AMEX, the overseas `order`, `H0GSCNI9`), each with its own app
//! key, env file and broker service. Everything below holds for both; where
//! the market changes a rule it says so:
//!
//! * the trade date of a broker order id is the market's local date (KST, or
//!   New York — a US session spans KST midnight), and a `DAY` order's end is
//!   its own session's;
//! * a US order is always a limit (paper takes `ORD_DVSN` `00` only): a
//!   `MARKET` `SELL` is sent as the marketable limit the Shadow venue states
//!   for it (`shadow_adapter::us_marketable_sell_limit`, 30 bp under the
//!   plan's reservation price, which [`BrokerAdapter::admit_planned`] hands
//!   the venue), a `MARKET` `BUY` and the extended sessions are refused by
//!   name; the exchange (`OVRS_EXCG_CD`) is the deployment's per-instrument
//!   declaration ([`KisPaperVenueConfig::exchanges`]) — an instrument without
//!   one is refused (`VENUE_SYMBOL_UNKNOWN`), never guessed;
//! * a US cancel needs no branch number;
//! * the US account has no contest: every declared instrument of the market
//!   may take new risk (the `universe` of [`KisPaperVenue::new`] is `None`);
//! * a US fill's price is read exactly at the price scale
//!   ([`US_PRICE_SCALE`], `ExecutionNotice::us_fill_price` — a point-less
//!   `CNTG_UNPR` at `US_CNTG_UNPR_PLACES`), never rounded; an order row's
//!   **average** over fills at several prices is put on the grid against the
//!   account (`average_price`);
//! * in both markets a fill notice [`DECIMAL_SLIP_FACTOR`] times off the
//!   order's own price (its limit, or the plan's reservation price) is never
//!   booked (`off_by_a_decimal`): the order waits for its broker row, which
//!   states the fill with the broker's average;
//! * the US cash is `VTTS3007R`'s `ord_psbl_frcr_amt` (buying power) and
//!   `VTRP6504R`'s USD `frcr_dncl_amt_2` (deposit), the holdings `VTTS3012R`
//!   of the three exchanges (whole only when all three answered), the order
//!   rows `VTTS3035R` — their response field names are `[U]` until the US
//!   probe runs (`kis-paper-probe --market US`).
//!
//! # What lives here, and what does not
//!
//! [`KisPaperVenue`] is the [`BrokerAdapter`] `DurableExecution::drive_broker`
//! sends through, and everything the execd driver asks of a paper account:
//!
//! | question | answer |
//! |---|---|
//! | may this order go at all ([`BrokerAdapter::admit`]) | the contest's tradable list for new risk; a protective exit always passes |
//! | what would be sent ([`BrokerAdapter::payload`]) | the KIS `order-cash` request with `CANO`/`ACNT_PRDT_CD` masked — built by the same function that builds the real body |
//! | send it ([`BrokerAdapter::submit`]) | one POST through [`PaperBrokerIo`], answered within [`KisPaperVenueConfig::submit_wait`] |
//! | cancel ([`BrokerAdapter::cancel`]) | one `order-rvsecncl` per cancel episode; the confirmation arrives as a notice |
//! | what filled ([`KisPaperVenue::poll`]) | `H0STCNI9` fill notices of orders execd holds, as fill events |
//! | what an ambiguous send became ([`KisPaperVenue::match_unknown`]) | a **unique** match of the broker's own evidence, or nothing |
//! | what the account can spend ([`KisPaperVenue::cash_observation`]) | the cached buying-power answer, never a zero for a missing one |
//! | what the account holds ([`KisPaperVenue::observe`]) | the cached balance, for a pair with no order working |
//!
//! The account number never leaves [`PaperBrokerIo`] (the service holds it);
//! nothing this module returns, stores or logs carries it.
//!
//! # Cadence: the broker is asked on its own schedule
//!
//! Paper REST takes one call a second. The I/O thread
//! (`stock_broker_kis::net::service`) refreshes balance and buying power on
//! its own period and every per-instrument question here is answered from that
//! cache; an order send goes before any query. A question the driver asks
//! every tick never becomes a KIS call.
//!
//! # Fill identity
//!
//! A `H0STCNI9` record carries no fill id and no cumulative quantity
//! (`plan/S8.md` D ④-c names `CCNO`/`TOT_CCLD_QTY`; the paper record's 26
//! columns have neither). The fill id is
//! `kis-paper:<trade date>:<ODNO>:<time>:<qty>:<price>` — the notice's own
//! fields — so a notice delivered twice, in this process or after a restart,
//! produces the **same** id: the venue drops a repeat it has seen, and the
//! reducer drops one it has not (`FillVerdict::ExactDuplicate`). An id built
//! from execd's durable cumulative (`(ODNO, cumulative)`) would not be
//! idempotent: the cumulative already counts a redelivered fill, so the repeat
//! would name a new one and be counted twice. The price of this rule: two
//! genuinely identical fills of one order (same second, quantity and price)
//! are one fill here — an **under**-count, which the balance reconcile
//! (`observe`) then shows as a divergence that holds new risk on the pair,
//! never an over-count.
//!
//! # `[U]` — to be confirmed against the paper server (probe)
//!
//! The codes below are read off KIS's official examples' column names; their
//! values on the paper server are not observed here: [`SIDE_SELL`]/[`SIDE_BUY`]
//! (`SELN_BYOV_CLS`), [`REFUSED_CODES`] (`RFUS_YN`), [`CANCEL_CONFIRMED_ACPT`]
//! (`ACPT_YN`), whether a cancel confirmation's `ODER_QTY` is the cancelled
//! quantity, whether `ODER_NO` is zero-padded like the order answer's `ODNO`
//! (matched here with leading zeros ignored), whether paper `ODNO`s restart
//! daily (the broker order id carries the KST trade date), and whether
//! `KRX_FWDG_ORD_ORGNO` is constant per account (the accepted answer's is kept
//! on the attempt, `execution_broker_submits.broker_org_no`, and seated back
//! after a restart; a notice's or a daily-order row's `ord_gno_brno` fills a
//! missing one in memory).
//!
//! # The broker's daily-order row
//!
//! What the notices cannot say — the fills of a gap in the notice channel,
//! what a held fill is waiting on, a cancel or refusal whose notice was lost,
//! a `DAY` order's end at its session's close — only the broker's own row of
//! the order says (`VTTC0081R`, [`KisPaperVenue::match_unknown`],
//! [`KisPaperVenue::check_working`]). A row is used only when it was received
//! **after** the instant the question arose (the order's last known change,
//! the gap's end, the session's end), so an answer from before cannot settle
//! it; while an order needs its row the venue asks for the trade date's rows
//! again every [`DAILY_CCLD_REFRESH_NS`]. `[U]`: the legacy paper probe
//! (2026-05-29, `stock_broker_kis::inquiry` module doc) saw `output1` **empty**
//! even after a fill — if paper never returns rows, these questions wait and
//! are handed to an operator; nothing is ever inferred from an absent row.
//! `rjct_qty` (refused quantity) and `cncl_yn` are read as the official
//! example's column names say; their values on paper are `[U]`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use stock_broker_kis::config::PaperAccount;
use stock_broker_kis::inquiry::DailyCcldRow;
use stock_broker_kis::market::{OverseasExchange, PaperMarket};
use stock_broker_kis::net::service::{
    AccountCache, LateAnswer, NoticeStatus, PaperService, SendAnswer, StampedNotice,
};
use stock_broker_kis::notice::{ExecutionNotice, NoticeKind};
use stock_broker_kis::order::{
    CashOrder, OrderOutcome, OrderPrice, OrderSide, Pdno, RvseCnclAction, RvseCnclOrder,
    RvseCnclQty, UsCancelOrder, UsOrder, UsSymbol, cash_order_request, us_order_request,
};
use stock_broker_kis::value::KisDecimal;
use stock_data::calendar::MarketCalendar;
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_data::cost::{CostModelVersion, KrCostModel, UsCostModel};
use stock_data::resample::session_interval;
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::{
    BrokerSnapshot, CapitalAccountSnapshot, FeeSchedule, LotId, OrderEvent, OrderIntent, OrderKind,
    OrderRecord, OrderSession, PaperVenue, PaperVenueAuthority, TimeInForce,
};
use stock_position::{FillId, OrderId, Purpose, Side};

use super::driver::{BookHolding, BookedOrder};
use super::shadow_adapter::{AccountObservation, ShadowExecutionAdapter};
use super::{
    BrokerAdapter, BrokerBalanceFacts, BrokerCancelOutcome, BrokerCashObservation, BrokerRefusal,
    BrokerResolution, BrokerSubmitOutcome, ExecutionAdapter, IntentHandoff, ObservationScope,
    PreflightInput, ReconcileObservation, VenueDeny, fee_at_scale,
};
use crate::execution::BrokerAttempt;

// ───────────────────────────────────────────────────────────── constants

/// The prefix of every broker order id and fill id this venue names.
pub const BROKER_ORDER_PREFIX: &str = "kis-paper";

/// `SELN_BYOV_CLS` / `SLL_BUY_DVSN_CD` of a sell. `[U]` (module doc).
pub const SIDE_SELL: &str = "01";
/// `SELN_BYOV_CLS` / `SLL_BUY_DVSN_CD` of a buy. `[U]` (module doc).
pub const SIDE_BUY: &str = "02";
/// `RFUS_YN` values that mean the broker refused. `[U]` (module doc).
pub const REFUSED_CODES: [&str; 2] = ["1", "Y"];
/// `ACPT_YN` of a confirmed revise/cancel (`확인`). `[U]` (module doc).
pub const CANCEL_CONFIRMED_ACPT: &str = "2";

/// How far after its send attempt the broker's evidence of an order may be
/// stamped and still be matched to it (`[U]` prior: one minute — paper
/// answers within seconds; a wider window only admits more candidates, which
/// the uniqueness rule then refuses).
pub const UNKNOWN_MATCH_WINDOW_NS: i64 = 60 * 1_000_000_000;
/// Clock skew allowed between execd's attempt instant and the broker's
/// stamps (`[U]` prior: two seconds).
pub const MATCH_SKEW_NS: i64 = 2 * 1_000_000_000;
/// Evidence kept for matching (receipts, orphan fills), newest last.
pub const MAX_EVIDENCE: usize = 5_000;
/// How often a trade date's daily orders are asked for again while an order
/// needs its broker row (module doc, "The broker's daily-order row"). `[U]`
/// prior: five seconds — paper REST takes one call a second and the I/O
/// sends orders first, so the re-asks take at most a fifth of the lane.
pub const DAILY_CCLD_REFRESH_NS: i64 = 5 * 1_000_000_000;
/// How long an unmatched ambiguous **sell** waits before it is an operator's
/// (SB-50, lead 46 2026-10-13): the lot's exits wait on it, so a minute — not
/// the deployment's `unknown_escalate_after_ms`, which stays for buys (the
/// shorter of the two when that one is shorter).
pub const SELL_UNKNOWN_ESCALATE_AFTER_NS: i64 = 60 * 1_000_000_000;
/// How long an unmatched ambiguous send of `side` waits before it is an
/// operator's (SB-50): a sell, [`SELL_UNKNOWN_ESCALATE_AFTER_NS`] (or the
/// deployment's window when that is shorter); a buy, the deployment's
/// `unknown_escalate_after_ms`.
pub fn unknown_escalate_window(side: Side, configured_ns: i64) -> i64 {
    match side {
        Side::Sell => SELL_UNKNOWN_ESCALATE_AFTER_NS.min(configured_ns),
        Side::Buy => configured_ns,
    }
}

/// The prefix of a sell's escalation in [`KisPaperVenue::status`]'s manual
/// list — what the operator alert (SB-49) keys on.
pub const SELL_UNKNOWN_ESCALATED: &str = "SELL_UNKNOWN";

/// The prefix of an escalation in [`KisPaperVenue::status`]'s manual list
/// when neither the broker's daily orders nor its balance prove what became
/// of an order a restart left unknown (SB-48 3(b), lead 46 2026-10-13): the
/// order is an operator's at once, not after the escalation window.
pub const BALANCE_UNPROVEN: &str = "BALANCE_UNPROVEN";

/// What the broker's balance says of one unknown order
/// ([`KisPaperVenue::balance_verdict`]).
#[derive(Clone, Debug)]
enum BalanceVerdict {
    /// The balance is no evidence now (why): the question waits as before.
    NotEvidence(String),
    /// Nothing moved unheard: the order as execd last knew it.
    Proves(BrokerResolution),
    /// The balance is evidence and cannot say what the order became (why).
    Unproven(String),
}
/// Consecutive cancels of one order that did not leave (no branch number,
/// the I/O busy) before an operator is told; past it the cancel is tried
/// again only every [`CANCEL_RETRY_BACKOFF_NS`]. `[U]` prior: ten.
pub const CANCEL_NOT_SENT_LIMIT: u32 = 10;
/// The pause between cancel tries once [`CANCEL_NOT_SENT_LIMIT`] is reached.
/// `[U]` prior: one minute.
pub const CANCEL_RETRY_BACKOFF_NS: i64 = 60 * 1_000_000_000;

/// The masked `CANO` a would-submit payload carries.
pub const MASKED_CANO: &str = "********";
/// The masked `ACNT_PRDT_CD` a would-submit payload carries.
pub const MASKED_PRODUCT_CODE: &str = "**";

// ───────────────────────────────────────────────────────────── the I/O seam

/// What the venue needs of the broker's I/O — `stock_broker_kis`'s
/// [`PaperService`] in execd, a scripted fake in the goldens. Every method is
/// non-blocking except the two sends, which wait at most `wait`.
pub trait PaperBrokerIo {
    /// Sends one cash order (never resent by the I/O).
    fn submit_cash(&mut self, order: CashOrder, wait: Duration) -> SendAnswer;
    /// Sends one revise/cancel (never resent by the I/O).
    fn submit_rvsecncl(&mut self, order: RvseCnclOrder, wait: Duration) -> SendAnswer;
    /// Sends one US limit order (never resent by the I/O).
    fn submit_us(&mut self, order: UsOrder, wait: Duration) -> SendAnswer;
    /// Sends one US cancel (never resent by the I/O).
    fn submit_us_cancel(&mut self, order: UsCancelOrder, wait: Duration) -> SendAnswer;
    /// The newest account answers.
    fn account_cache(&self) -> AccountCache;
    /// The account answers as of `now_ns`: per answer the newest received at
    /// or before it (`stock_broker_kis::net::AccountCache::as_of`, FIX-1025 E6).
    /// An I/O that keeps one answer per kind returns [`Self::account_cache`].
    fn account_cache_at(&self, now_ns: i64) -> AccountCache {
        let _ = now_ns;
        self.account_cache()
    }
    /// Notices received since the last drain.
    fn drain_notices(&mut self) -> Vec<StampedNotice>;
    /// The notice channel's state.
    fn notice_status(&self) -> NoticeStatus;
    /// Send answers that arrived after their waiter gave up.
    fn take_late_answers(&mut self) -> Vec<LateAnswer>;
    /// Asks for the daily orders of `trade_date` (`YYYYMMDD`, the market's
    /// local date).
    fn request_daily_ccld(&mut self, trade_date: &str);
    /// Whether this build of the I/O can send an order at all (`Err` with
    /// why when it cannot — a binary built without the order sender).
    fn order_capable(&self) -> Result<(), String> {
        Ok(())
    }
}

impl PaperBrokerIo for PaperService {
    fn order_capable(&self) -> Result<(), String> {
        PaperService::order_capable(self)
    }

    fn submit_cash(&mut self, order: CashOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_cash(self, order, wait)
    }

    fn submit_rvsecncl(&mut self, order: RvseCnclOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_rvsecncl(self, order, wait)
    }

    fn submit_us(&mut self, order: UsOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_us(self, order, wait)
    }

    fn submit_us_cancel(&mut self, order: UsCancelOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_us_cancel(self, order, wait)
    }

    fn account_cache(&self) -> AccountCache {
        PaperService::account_cache(self)
    }

    fn account_cache_at(&self, now_ns: i64) -> AccountCache {
        PaperService::account_cache_at(self, now_ns)
    }

    fn drain_notices(&mut self) -> Vec<StampedNotice> {
        PaperService::drain_notices(self)
    }

    fn notice_status(&self) -> NoticeStatus {
        PaperService::notice_status(self)
    }

    fn take_late_answers(&mut self) -> Vec<LateAnswer> {
        PaperService::take_late_answers(self)
    }

    fn request_daily_ccld(&mut self, trade_date: &str) {
        PaperService::request_daily_ccld(self, trade_date);
    }
}

// ───────────────────────────────────────────────────────────── costs

/// The paper account's cost schedule: a versioned `KrCostModel` (`plan/LIVE.md`
/// LIVE-12: `effective_from` + source), and where its rates come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperCostSchedule {
    schedule: FeeSchedule,
    source: String,
}

impl PaperCostSchedule {
    /// The contest's own rules (한투모투배틀 AI리그 2026): commission
    /// `0.0140527%` of notional both sides, 증권거래세 `0.20%` on the sell, no
    /// slippage term (the fill price is the broker's). `effective_from` is a
    /// declared input — the contest start is not confirmed here.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for an `effective_from` that is not ISO
    /// `YYYY-MM-DD`.
    pub fn kis_contest_2026(effective_from: &str) -> Result<PaperCostSchedule, DomainError> {
        let refuse = |reason: String| DomainError::InvalidField {
            field: "paper_cost_schedule".to_string(),
            reason,
        };
        let model = KrCostModel::new(
            CostModelVersion::new("KR-KIS-PAPER-CONTEST-2026")
                .map_err(|e| refuse(e.to_string()))?,
            effective_from,
            Fixed::new(140_527, 9)?,
            Fixed::new(2, 3)?,
            Fixed::new(0, 0)?,
        )
        .map_err(|e| refuse(e.to_string()))?;
        Ok(PaperCostSchedule {
            schedule: FeeSchedule::Kr(model),
            source:
                "한국투자증권 모의투자 대회(한투모투배틀 AI리그 2026) 규정: 수수료 0.0140527%, \
                     매도 제세금 0.20%"
                    .to_string(),
        })
    }

    /// The US paper account's schedule: the US Shadow schedule's rates
    /// (`UsCostModel::default_2026`, `US-CASH-2026-04`: commission `0.25%`
    /// both sides, SEC fee and TAF on the sell — read from it, not restated)
    /// under its own version `US-KIS-PAPER-2026`, with no slippage term (the
    /// fill price is the broker's, as in [`PaperCostSchedule::kis_contest_2026`]).
    /// `[U]`: KIS has not stated what its paper US account charges; the live
    /// schedule is the honest prior, never a fee-free one. `effective_from`
    /// is a declared input.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for an `effective_from` that is not ISO
    /// `YYYY-MM-DD`.
    pub fn kis_paper_us_2026(effective_from: &str) -> Result<PaperCostSchedule, DomainError> {
        let refuse = |reason: String| DomainError::InvalidField {
            field: "paper_cost_schedule".to_string(),
            reason,
        };
        let base = UsCostModel::default_2026().map_err(|e| refuse(e.to_string()))?;
        let model = UsCostModel::new(
            CostModelVersion::new(US_PAPER_COST_VERSION).map_err(|e| refuse(e.to_string()))?,
            effective_from,
            base.commission_rate(),
            base.sec_fee_rate(),
            base.taf_per_share(),
            base.taf_cap_per_trade(),
            Fixed::new(0, 0)?,
        )
        .map_err(|e| refuse(e.to_string()))?;
        Ok(PaperCostSchedule {
            schedule: FeeSchedule::Us(model),
            source: format!(
                "KIS 모의투자 해외주식 수수료 [U] — 미장 Shadow 수수료표 {} 의 요율을 그대로 \
                 사용(수수료 0.25% 양방향, 매도 SEC fee·TAF)",
                base.version().as_str()
            ),
        })
    }

    /// The schedule.
    pub const fn schedule(&self) -> &FeeSchedule {
        &self.schedule
    }

    /// Where the rates come from.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The fee of one fill at the account's money scale, rounded up to the
    /// account's minor unit (as the Shadow venue rounds its own).
    ///
    /// # Errors
    ///
    /// A fee the schedule refuses, or one that leaves `i64`.
    pub fn fill_fee(
        &self,
        side: Side,
        price: Price,
        qty: Qty,
        money_scale: u8,
    ) -> Result<Money, DomainError> {
        let exact = self.schedule.fill_fee(side, price, qty).map_err(|error| {
            DomainError::InvalidField {
                field: "paper_fill.fee".to_string(),
                reason: error.to_string(),
            }
        })?;
        fee_at_scale(exact, money_scale)
    }
}

/// The version tag of the US paper cost schedule
/// ([`PaperCostSchedule::kis_paper_us_2026`]).
pub const US_PAPER_COST_VERSION: &str = "US-KIS-PAPER-2026";

// ───────────────────────────────────────────────────────────── the contest list

/// One paper contest's tradable-list definition: fixed base date, the indexes
/// and their exact constituent counts (`python/stockbot_io/contest_universe.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContestDefinition {
    /// The contest.
    pub contest_id: &'static str,
    /// The base date the lists are fixed at (ISO).
    pub base_date: &'static str,
    /// Index label → exact constituent count.
    pub indexes: &'static [(&'static str, usize)],
}

/// 한투모투배틀 AI리그 2026: KOSPI200 (201 on the base date — one split-off
/// temporary inclusion) and KOSDAQ150, fixed at 2026-09-21.
pub const HANTOO_MTB_2026: ContestDefinition = ContestDefinition {
    contest_id: "hantoo_mtb_2026",
    base_date: "2026-09-21",
    indexes: &[("KOSPI200", 201), ("KOSDAQ150", 150)],
};

/// When a paper account of `contest_id` takes a share-moving capital action (readiness
/// follow-up ⑥): the contest's rules decide it, so the contest id is the key. `None` = a
/// contest this build does not define (`shadow_config` refuses such a declaration).
pub fn contest_settlement(
    contest_id: &str,
) -> Option<stock_execution::corporate::CaSettlementProfile> {
    (contest_id == HANTOO_MTB_2026.contest_id)
        .then_some(stock_execution::corporate::CaSettlementProfile::KisPaperContest2026)
}

/// The `relations.v1` source the lists are committed under.
pub const CONTEST_SOURCE_ID: &str = "krx_index";
/// `source_relation_kind` of a constituent edge.
pub const CONTEST_RELATION_KIND: &str = "INDEX_CONSTITUENT";

/// A contest's tradable list, read and checked against its definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContestUniverse {
    contest_id: String,
    base_date: &'static str,
    generation: u64,
    codes: BTreeSet<String>,
}

impl ContestUniverse {
    /// Builds the list from codes per index, refusing anything but the
    /// definition's exact counts, a code repeated across indexes, or a code
    /// that is not six capitals/digits.
    ///
    /// # Errors
    ///
    /// The contract breach, named.
    pub fn from_codes(
        contest: &ContestDefinition,
        generation: u64,
        codes_by_index: &BTreeMap<String, Vec<String>>,
    ) -> Result<ContestUniverse, String> {
        let mut codes = BTreeSet::new();
        for (index, expected) in contest.indexes {
            let listed = codes_by_index.get(*index).map_or(&[][..], Vec::as_slice);
            if listed.len() != *expected {
                return Err(format!(
                    "{}: {index} has {} constituents, the contract says {expected}",
                    contest.contest_id,
                    listed.len()
                ));
            }
            for code in listed {
                if !is_krx_code(code) {
                    return Err(format!(
                        "{}: {code:?} is not a KRX code",
                        contest.contest_id
                    ));
                }
                if !codes.insert(code.clone()) {
                    return Err(format!("{}: {code} is listed twice", contest.contest_id));
                }
            }
        }
        if codes_by_index
            .keys()
            .any(|index| !contest.indexes.iter().any(|(known, _)| known == index))
        {
            return Err(format!(
                "{}: an index outside the contract",
                contest.contest_id
            ));
        }
        Ok(ContestUniverse {
            contest_id: contest.contest_id.to_string(),
            base_date: contest.base_date,
            generation,
            codes,
        })
    }

    /// Whether `code` (a KRX short code) may be traded.
    pub fn contains(&self, code: &str) -> bool {
        self.codes.contains(code)
    }

    /// The contest.
    pub fn contest_id(&self) -> &str {
        &self.contest_id
    }

    /// The base date the contest's rules fix the list at (ISO) — the list's as-of.
    pub const fn base_date(&self) -> &'static str {
        self.base_date
    }

    /// The lake generation read.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// How many codes the list holds.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    /// Whether the list is empty (never, once built).
    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }
}

fn is_krx_code(code: &str) -> bool {
    code.len() == 6
        && code
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

/// Reads `contest`'s list from the lake under `canonical_root`
/// (`data/lake/canonical`): the `relations` partition
/// `source=krx_index/period=<year>`, its `CURRENT` generation, every file
/// checksum-verified. Of its constituent edges (`INDEX_CONSTITUENT`, the base
/// date, the definition's index nodes) the latest revision of each edge counts,
/// and of those only the ones from each index's newest response
/// (`attrs.response_sha256` of the latest `ingested_at_ns`) — the Python
/// reader's rule, so both read one list. Anything short of the contract is an
/// error: the caller holds paper new risk `NOT_READY` on it, never trades on a
/// partial list.
///
/// # Errors
///
/// A partition that is not committed, a quarantined file, a malformed row, a
/// response with two digests at one instant, or counts off the definition.
pub fn load_contest_universe(
    canonical_root: &Path,
    contest: &ContestDefinition,
) -> Result<ContestUniverse, String> {
    use arrow::array::{Array, Int64Array, StringArray, UInt32Array};

    let year: i32 = contest
        .base_date
        .get(..4)
        .and_then(|year| year.parse().ok())
        .ok_or_else(|| format!("{}: base date has no year", contest.contest_id))?;
    let partition = stock_domain::lake::relations_partition_segment(CONTEST_SOURCE_ID, year)
        .map_err(|error| error.to_string())?;
    let read = stock_lake::reader::read_partition(
        canonical_root,
        stock_domain::canonical::RELATIONS_DATASET,
        &partition,
        stock_lake::reader::Verify::Sha256,
    )
    .map_err(|error| format!("{}: {partition}: {error}", contest.contest_id))?;
    if !read.quarantined.is_empty() {
        return Err(format!(
            "{}: {partition} has {} quarantined file(s)",
            contest.contest_id,
            read.quarantined.len()
        ));
    }
    let nodes: BTreeMap<String, &str> = contest
        .indexes
        .iter()
        .map(|(index, _)| (format!("{CONTEST_SOURCE_ID}:{index}"), *index))
        .collect();

    struct Edge {
        revision: u32,
        index: &'static str,
        code: String,
        dst_node: String,
        sha: String,
        ingested_at_ns: i64,
    }
    let mut latest: BTreeMap<String, Edge> = BTreeMap::new();
    for batch in &read.batches {
        let text = |name: &str| -> Result<&StringArray, String> {
            batch
                .column_by_name(name)
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .ok_or_else(|| format!("relations: column {name} is not text"))
        };
        let source_id = text("source_id")?;
        let kind = text("source_relation_kind")?;
        let period = text("period")?;
        let src_node = text("src_node")?;
        let dst_node = text("dst_node")?;
        let edge_key = text("source_edge_id")?;
        let attrs = text("attrs_json")?;
        let revision = batch
            .column_by_name("revision")
            .and_then(|column| column.as_any().downcast_ref::<UInt32Array>())
            .ok_or("relations: column revision is not u32")?;
        let ingested = batch
            .column_by_name("ingested_at_ns")
            .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
            .ok_or("relations: column ingested_at_ns is not i64")?;
        for row in 0..batch.num_rows() {
            if source_id.value(row) != CONTEST_SOURCE_ID
                || kind.is_null(row)
                || kind.value(row) != CONTEST_RELATION_KIND
                || period.value(row) != contest.base_date
            {
                continue;
            }
            let Some(index) = contest
                .indexes
                .iter()
                .map(|(index, _)| *index)
                .find(|index| nodes.get(src_node.value(row)) == Some(index))
            else {
                continue;
            };
            let parsed: Value = serde_json::from_str(attrs.value(row))
                .map_err(|_| format!("relations: {} attrs are not JSON", edge_key.value(row)))?;
            let field = |name: &str| parsed.get(name).and_then(Value::as_str).unwrap_or("");
            if field("index") != index || field("base_date") != contest.base_date {
                return Err(format!(
                    "relations: {} attrs name another index or base date",
                    edge_key.value(row)
                ));
            }
            let edge = Edge {
                revision: revision.value(row),
                index,
                code: field("code").to_string(),
                dst_node: dst_node.value(row).to_string(),
                sha: field("response_sha256").to_string(),
                ingested_at_ns: ingested.value(row),
            };
            let key = edge_key.value(row).to_string();
            if latest
                .get(&key)
                .is_none_or(|held| edge.revision > held.revision)
            {
                latest.insert(key, edge);
            }
        }
    }
    // Per index, the newest response (latest receipt) and its digest.
    let mut newest: BTreeMap<&str, (i64, String)> = BTreeMap::new();
    for edge in latest.values() {
        let replace = newest
            .get(edge.index)
            .is_none_or(|(at, _)| edge.ingested_at_ns > *at);
        if replace {
            newest.insert(edge.index, (edge.ingested_at_ns, edge.sha.clone()));
        }
    }
    for edge in latest.values() {
        if let Some((at, sha)) = newest.get(edge.index)
            && edge.ingested_at_ns == *at
            && &edge.sha != sha
        {
            return Err(format!(
                "{}: {} has two response digests at one instant",
                contest.contest_id, edge.index
            ));
        }
    }
    let mut by_index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for edge in latest.values() {
        if newest.get(edge.index).map(|(_, sha)| sha) != Some(&edge.sha) {
            continue;
        }
        if edge.dst_node != format!("krx:{}", edge.code) {
            return Err(format!(
                "{}: {} code and node disagree",
                contest.contest_id, edge.code
            ));
        }
        by_index
            .entry(edge.index.to_string())
            .or_default()
            .push(edge.code.clone());
    }
    ContestUniverse::from_codes(contest, read.generation, &by_index)
}

// ───────────────────────────────────────────────────────────── identities

/// The trade date (KST, `YYYYMMDD`) of a wall instant. KST has no daylight
/// saving, so a fixed +9 h is exact.
pub fn kst_date(at_ns: i64) -> String {
    let seconds = at_ns.div_euclid(1_000_000_000) + 9 * 3_600;
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|at| at.date_naive().format("%Y%m%d").to_string())
        .unwrap_or_else(|| "00000000".to_string())
}

/// The wall instant of `HHMMSS` on the KST trade date `YYYYMMDD`.
fn kst_instant(trade_date: &str, hhmmss: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(trade_date, "%Y%m%d").ok()?;
    let time = chrono::NaiveTime::parse_from_str(hhmmss, "%H%M%S").ok()?;
    let local = date.and_time(time).and_utc().timestamp();
    (local - 9 * 3_600).checked_mul(1_000_000_000)
}

/// The price scale a US paper fill, row average or limit is read at: four
/// places, the finer band of the US tick grid (`$0.0001` under `$1`).
pub const US_PRICE_SCALE: u8 = 4;

/// The trade date (`YYYYMMDD`) of a wall instant in `market`'s own zone: KST
/// for KR ([`kst_date`]), New York (daylight saving included) for US — the
/// date the US order rows are asked by (`VTTS3035R` "현지시각 기준").
pub fn market_date(market: MarketId, at_ns: i64) -> String {
    match market {
        MarketId::Kr => kst_date(at_ns),
        MarketId::Us => local_datetime(at_ns, market_tz(market))
            .date_naive()
            .format("%Y%m%d")
            .to_string(),
    }
}

/// The wall instant of `HHMMSS` on `market`'s local date `YYYYMMDD`; `None`
/// for a malformed one or a local time daylight saving skips.
fn market_instant(market: MarketId, trade_date: &str, hhmmss: &str) -> Option<i64> {
    use chrono::TimeZone;
    match market {
        MarketId::Kr => kst_instant(trade_date, hhmmss),
        MarketId::Us => {
            let date = chrono::NaiveDate::parse_from_str(trade_date, "%Y%m%d").ok()?;
            let time = chrono::NaiveTime::parse_from_str(hhmmss, "%H%M%S").ok()?;
            market_tz(market)
                .from_local_datetime(&date.and_time(time))
                .earliest()?
                .timestamp_nanos_opt()
        }
    }
}

/// The wall instant `market`'s local date `YYYYMMDD` ends (the next local
/// midnight): the bound of a `DAY` order's end when no calendar says better.
fn market_date_end_ns(market: MarketId, trade_date: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(trade_date, "%Y%m%d").ok()?;
    let next = date.succ_opt()?;
    market_instant(market, &next.format("%Y%m%d").to_string(), "000000")
}

/// The wall instant the KST trade date `YYYYMMDD` ends (the next day's
/// 00:00 KST): the bound a venue handed no calendar
/// ([`KisPaperVenue::with_calendar`]) judges a `DAY` order's end by. KRX
/// retires the regular session's unfilled orders at its close and the
/// after-close windows end before midnight, so the date's end is a bound
/// that holds whatever the session's hours were — later than the session's,
/// never earlier.
fn date_end_ns(trade_date: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(trade_date, "%Y%m%d").ok()?;
    let next = date.succ_opt()?;
    kst_instant(&next.format("%Y%m%d").to_string(), "000000")
}

/// How long after the regular session's completion a `DAY` order of the
/// paper account may still fill: the contest's rules (한투모투배틀 대회규정,
/// `vts3.koreainvestment.com/vts/#/univ/info/1`, read 2026-10-11: "미체결은
/// 16:00 까지 체결 가능") let an unfilled order fill until 16:00 KST after the
/// close, so its end is judged no earlier than 30 minutes past the session's
/// completion.
pub const PAPER_DAY_AFTER_CLOSE_NS: i64 = 30 * 60 * 1_000_000_000;

/// The earliest KST time of a trade date a `DAY` order's end is judged at,
/// whatever the calendar says: the contest's 16:00 ([`PAPER_DAY_AFTER_CLOSE_NS`]'s
/// rule).
pub const PAPER_DAY_END_FLOOR_HHMMSS: &str = "160000";

/// Whether an order in `state` works at the broker (sent, its fate known,
/// not sealed).
const fn working_at_broker(state: OrderState) -> bool {
    matches!(
        state,
        OrderState::Submitted | OrderState::Ack | OrderState::Partial | OrderState::PendingCancel
    )
}

/// The notice channel's account of its continuity, for the venue's status:
/// the last break's cause and instant ([`NoticeStatus::last_break`]) and the
/// session's counts — undecodable lines, other accounts' notices dropped,
/// sessions accepted. Fixed reasons and numbers only, never frame content.
fn notice_break_detail(notices: &NoticeStatus) -> String {
    let last = notices.last_break.as_ref().map_or_else(
        || {
            "no break of the channel recorded: its first connection, or a notice the venue \
             could not take"
                .to_string()
        },
        |broke| format!("last break at {}: {}", broke.at_ns, broke.value),
    );
    format!(
        "{last}; {} undecodable and {} foreign notice line(s), {} session(s) so far",
        notices.undecodable, notices.foreign, notices.sessions
    )
}

/// `ODNO` with its leading zeros dropped: the order answer pads to ten digits,
/// and whether the notice's `ODER_NO` does is `[U]`.
fn odno_key(odno: &str) -> String {
    let trimmed = odno.trim().trim_start_matches('0');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The broker order id execd records for KIS's `ODNO` on `trade_date`.
pub fn broker_order_id(trade_date: &str, odno: &str) -> String {
    format!("{BROKER_ORDER_PREFIX}:{trade_date}:{}", odno.trim())
}

/// `(trade date, ODNO)` of a broker order id this venue named.
fn split_broker_order_id(id: &str) -> Option<(String, String)> {
    let rest = id.strip_prefix(BROKER_ORDER_PREFIX)?.strip_prefix(':')?;
    let (date, odno) = rest.split_once(':')?;
    (date.len() == 8 && !odno.is_empty()).then(|| (date.to_string(), odno.to_string()))
}

/// How far a fill notice's price may stand from its order's own price (limit or
/// reservation) before it is read as a price at another decimal scale and not
/// booked ([`off_by_a_decimal`]): one implied decimal is a factor of ten. A
/// market never comes near it — KRX moves at most 30 % a day, and a paper
/// order is a limit its fill meets or betters near the limit (a US `MARKET`
/// `SELL` 30 bp under its reference). Measured 2026-10-27 over the 75 paper
/// fills on file (`execution.sqlite`, both accounts): 74 within 0.97–1.00× of
/// their order's price, and one 10,000× off — US-PAPER-1 PAX 2026-10-26, a
/// point-less `CNTG_UNPR` `100000` booked as $100,000 against a $10.00
/// reservation.
pub const DECIMAL_SLIP_FACTOR: i128 = 10;

/// Whether `fill` is [`DECIMAL_SLIP_FACTOR`] times `reference` or more, or that
/// fraction of it or less. A non-positive price judges nothing.
fn off_by_a_decimal(fill: Price, reference: Price) -> bool {
    let at = |price: Price, scale: u8| {
        10_i128
            .checked_pow(u32::from(scale))
            .and_then(|factor| i128::from(price.raw()).checked_mul(factor))
    };
    // Both at the sum of the two scales: `fill × 10^ref` against `ref × 10^fill`.
    let (Some(fill_at), Some(reference_at)) =
        (at(fill, reference.scale()), at(reference, fill.scale()))
    else {
        return false;
    };
    if fill_at <= 0 || reference_at <= 0 {
        return false;
    }
    fill_at >= reference_at.saturating_mul(DECIMAL_SLIP_FACTOR)
        || reference_at >= fill_at.saturating_mul(DECIMAL_SLIP_FACTOR)
}

/// A KRW price as `Price` at scale 0 — whole won, or `None`.
fn won_price(value: KisDecimal) -> Option<Price> {
    Price::new(value.whole()?, 0).ok().filter(|p| p.raw() > 0)
}

/// A broker price of `market` as `Price`: whole won (scale 0) for KR, exact
/// at [`US_PRICE_SCALE`] for US — `None` for anything else, never rounded.
fn market_price(market: MarketId, value: KisDecimal) -> Option<Price> {
    match market {
        MarketId::Kr => won_price(value),
        MarketId::Us => Price::new(value.units_at(US_PRICE_SCALE)?, US_PRICE_SCALE)
            .ok()
            .filter(|p| p.raw() > 0),
    }
}

/// A broker **average** (a daily-order row's `avg_prvs` KR / `ft_ccld_unpr3` US) on
/// `market`'s price grid (whole won KR, [`US_PRICE_SCALE`] US), rounded **against the
/// account** — up for a buy, down for a sell, the rule `storage::step_price` prices an unnamed
/// step by. An average of fills at several prices is rarely on the grid (6 @ 43.79 + 182 @
/// 43.80 = `43.79968085`); read exactly ([`market_price`]) it was `None`, the runner's lot could
/// not take the broker's answer (`manage::reconciled_truth` needs an average for shares it
/// had not counted) and stayed in `UNKNOWN_RECOVERY` with no shares while execd's lots held
/// them (US-PAPER-1 TNL/KBR/MPC 2026-10-21). A fill's own price is never rounded. A blank,
/// zero or negative average is still `None`.
fn average_price(market: MarketId, value: KisDecimal, side: Side) -> Option<Price> {
    if let Some(exact) = market_price(market, value) {
        return Some(exact);
    }
    let scale = match market {
        MarketId::Kr => 0,
        MarketId::Us => US_PRICE_SCALE,
    };
    // On the grid already and still refused: zero, negative or out of range.
    if value.scale() <= scale {
        return None;
    }
    let divisor = 10_i64.checked_pow(u32::from(value.scale() - scale))?;
    let floor = value.units().div_euclid(divisor);
    let units = match side {
        Side::Buy if value.units().rem_euclid(divisor) != 0 => floor.checked_add(1)?,
        _ => floor,
    };
    Price::new(units, scale).ok().filter(|p| p.raw() > 0)
}

/// Whole won of a domain price, or `None` for a fraction.
fn whole_won(price: Price) -> Option<u64> {
    let factor = 10_i64.checked_pow(u32::from(price.scale()))?;
    (price.raw() % factor == 0)
        .then(|| price.raw() / factor)
        .and_then(|won| u64::try_from(won).ok())
}

fn side_of(order: &OrderIntent) -> OrderSide {
    match order.side() {
        Side::Buy => OrderSide::Buy,
        Side::Sell => OrderSide::Sell,
    }
}

fn side_code(side: Side) -> &'static str {
    match side {
        Side::Buy => SIDE_BUY,
        Side::Sell => SIDE_SELL,
    }
}

fn ambiguous_stage(stage: stock_broker_kis::order::AmbiguousStage) -> String {
    serde_json::to_value(stage)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{stage:?}"))
}

// ───────────────────────────────────────────────────────────── the venue

/// Declared inputs of a paper venue. Nothing defaults them.
#[derive(Clone, Debug)]
pub struct KisPaperVenueConfig {
    /// The internal account label the venue trades (never the broker number).
    pub account_id: String,
    /// The account's market: KR (KRX cash equity) or US (NASD/NYSE/AMEX).
    pub market: MarketId,
    /// The US exchange each instrument is ordered on: instrument id
    /// (`US:AAPL`) → `NASD`/`NYSE`/`AMEX` (the deployment's
    /// `instruments[].exchange`). Empty for KR. A US instrument absent here
    /// is refused (`VENUE_SYMBOL_UNKNOWN`), never routed by guess.
    pub exchanges: BTreeMap<String, String>,
    /// The paper-venue authority the deployment's env loader made for it.
    pub authority: PaperVenueAuthority,
    /// The broker's lot (1 share for KRX and US cash equity).
    pub lot_size: i64,
    /// The scale of the account's money (0 for KRW, 4 for USD).
    pub money_scale: u8,
    /// How long the driver waits for a send's answer (`[U]`).
    pub submit_wait: Duration,
    /// Past this age a cached account answer is `STALE` — and the account's
    /// broker reads (balance and open orders) no longer admit new risk
    /// (`T_fresh`, FIX-1025 A5/D2, [`crate::execution::BrokerReadStatus`]):
    /// 30 s deployed, three of the measured US refresh cycles.
    pub cash_max_age_ns: i64,
    /// How long a cash observation may be used after the broker's answer.
    pub cash_validity_ns: i64,
    /// How long an unmatched ambiguous send waits before it is handed to an
    /// operator (`MANUAL_INTERVENTION`).
    pub unknown_escalate_after_ns: i64,
    /// The account's cost schedule.
    pub costs: PaperCostSchedule,
}

/// Since when an order needs the broker's row of it: the record's revision
/// the need was registered at, the instant a row must postdate, and when the
/// need first arose (what an operator is told after).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowNeed {
    revision: u64,
    since_ns: i64,
    first_ns: i64,
}

/// What the broker's row says about one order, against execd's record.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowVerdict {
    /// The row restates the order: apply it.
    Resolve(BrokerResolution),
    /// The row agrees with the record: nothing to apply.
    Agrees,
    /// No usable row yet (none newer than the need, or one behind the fills
    /// execd already holds): asked again, and waited for.
    Wait(&'static str),
    /// The broker's rows of the date, newer than the need, have none of the
    /// order.
    NoRow,
    /// The row contradicts the order: an operator's.
    Manual(String),
}

/// What [`KisPaperVenue::check_working`] says about a working order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkingVerdict {
    /// Nothing to establish, or the broker agrees.
    Fine,
    /// The broker's row restates the order
    /// (`HostService::resolve_broker_row`).
    Resolve(BrokerResolution),
    /// The row is awaited.
    Waiting(String),
    /// What became of the order cannot be established: it is held in
    /// `UNKNOWN_RECOVERY` (`HostService::hold_broker_unknown`) and an
    /// operator is told. Never a resolution.
    Hold(String),
}

/// One order the venue knows the broker's identity of.
#[derive(Clone, Debug)]
struct PaperOrder {
    intent_id: String,
    instrument: InstrumentId,
    side: Side,
    /// `ODNO` as KIS stated it (the cancel's `ORGN_ODNO`).
    odno: String,
    /// `KRX_FWDG_ORD_ORGNO`, once an answer or a notice stated it.
    org_no: Option<String>,
    /// The KR order's pricing, which its cancel restates; `None` for a US
    /// order (its cancel states `"0"`).
    price: Option<OrderPrice>,
    /// The price the order went against: a `LIMIT`'s own, else the plan's
    /// reservation price ([`BrokerAdapter::admit_planned`] — what a US
    /// `MARKET` `SELL`'s marketable limit is taken under). A fill notice
    /// [`DECIMAL_SLIP_FACTOR`] times off it is not booked ([`off_by_a_decimal`]).
    /// `None` when neither is known (a market order seated after a restart):
    /// nothing to judge by.
    reference: Option<Price>,
}

/// An order in its market's KIS body: order-cash (KR) or the overseas order
/// (US).
#[derive(Clone, Debug)]
enum BrokerOrder {
    Kr(CashOrder),
    Us(UsOrder),
}

/// A cancel the venue sent and the broker has not answered for good.
#[derive(Clone, Debug)]
struct CancelEpisode {
    /// The cancel order's own `ODNO` (from the `order-rvsecncl` answer).
    cancel_odno: String,
    /// Confirmations the notices brought, not yet handed out.
    events: Vec<OrderEvent>,
}

/// A receipt notice kept as evidence.
#[derive(Clone, Debug)]
struct Receipt {
    odno: String,
    orig_odno: String,
    pdno: String,
    side_code: String,
    order_qty: Option<u64>,
    refused: bool,
    accept_code: String,
    received_at_ns: i64,
}

/// One fill the venue turned a notice into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperFill {
    /// The intent whose order filled.
    pub intent_id: String,
    /// The durable event id (`paper-fill:<fill id>`).
    pub event_id: String,
    /// The `Fill` event.
    pub event: OrderEvent,
    /// When the notice arrived.
    pub received_at_ns: i64,
}

/// What one [`KisPaperVenue::poll`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaperPoll {
    /// Fills of orders execd holds, in notice order.
    pub fills: Vec<PaperFill>,
    /// Broker refusals of orders it had accepted (`intent`, `Rejected`).
    pub refusals: Vec<(String, OrderEvent)>,
    /// Notices of orders this venue does not know (kept as evidence).
    pub orphans: usize,
    /// Repeated fill notices dropped (the same fill, delivered again).
    pub duplicates: usize,
    /// Notices that could not be used, with why.
    pub anomalies: Vec<String>,
}

/// What reconciliation can say about one ambiguous send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnknownVerdict {
    /// The broker's evidence names exactly one order.
    Resolved(BrokerResolution),
    /// Not yet: the evidence may still arrive.
    Pending(String),
    /// No automatic answer exists: an operator decides. Never grounds to
    /// send again.
    ManualIntervention(String),
}

/// What [`KisPaperVenue::sealed_average`] says of a sealed BUY whose broker row counted shares
/// and stated no average its lot could be priced by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealedAverage {
    /// The broker states the average: the order's own answer restated with it
    /// (`HostService::restate_sealed_average`).
    Restate(BrokerResolution),
    /// Not yet: the answer that may state it is still to come.
    Waiting(String),
    /// No broker answer states it, or one contradicts the sealed record: the runner's lot stays
    /// escalated (`RECONCILE_UNREPRESENTABLE`) for an operator, with why. Never a price made up.
    Unpriced(String),
}

/// The paper venue's own readiness, apart from every other venue's
/// (`IMP-60` §8 conditions stay Shadow's: a paper venue's fault never drops
/// the Shadow venue's READY).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaperVenueStatus {
    /// The account.
    pub account_id: String,
    /// `KIS_PAPER`.
    pub venue: &'static str,
    /// [`PAPER_VENUE_ENABLED`], or [`PAPER_VENUE_DISABLED`]: the declared venue
    /// was not opened — no credential of it loaded, nothing sent — and Shadow
    /// runs without it ([`PaperVenueStatus::disabled`]).
    pub state: &'static str,
    /// Why it is disabled (a `PAPER_*` code); `None` while it is enabled.
    pub reason_code: Option<&'static str>,
    /// The broker takes orders from this venue now.
    pub order_capability: bool,
    /// New risk may go (FIX-1025 D2): the broker takes orders, the cash
    /// answer is usable, the contest list is read, and the account's broker
    /// reads (balance and open orders) are fresh ([`crate::execution::BrokerReadStatus`]). A
    /// notice-channel break or a fault is listed in `degraded`, never a stop.
    pub new_risk_ready: bool,
    /// Every reason it is not.
    pub degraded: Vec<String>,
    /// The tradable list's generation, when it was read.
    pub universe_generation: Option<u64>,
    /// Orders matched to no broker evidence in time, handed to an operator.
    pub manual_intervention: Vec<String>,
    /// The cash observation last published to the runner (`Wire::BrokerCash`,
    /// the same frame, account label only): it moves when the figure or the
    /// quality does and at the validity heartbeat, so the status — and the
    /// status file written on its change — is restated at that cadence.
    /// `None` before the first publication and for a venue not opened.
    pub broker_cash: Option<BrokerCashObservation>,
    /// Whether the execution-notice channel is connected; `None` for a venue
    /// not opened.
    pub notices_connected: Option<bool>,
    /// The account truth's quality as preflight reads it
    /// ([`KisPaperVenue::account_snapshot`]: `HEALTHY` while the broker reads
    /// are fresh, else `STALE`, FIX-1025 D2); `None` for a venue not opened.
    pub account_truth: Option<Quality>,
}

/// The degraded reason of an opened venue whose execution-notice subscribe KIS
/// refused, followed by KIS's `msg_cd` in parentheses and its message
/// (`NOTICE_SUBSCRIBE_REFUSED(OPSP0017): ERROR : htsid가잘못되었습니다 — …`).
pub const NOTICE_SUBSCRIBE_REFUSED: &str = "NOTICE_SUBSCRIBE_REFUSED";

/// [`PaperVenueStatus::state`] of an opened venue.
pub const PAPER_VENUE_ENABLED: &str = "ENABLED";
/// [`PaperVenueStatus::state`] of a declared venue execd did not open.
pub const PAPER_VENUE_DISABLED: &str = "DISABLED";

impl PaperVenueStatus {
    /// The status of the declared paper account `account_id` execd did not
    /// open: `DISABLED` for `code`, `detail` (path and key names at most,
    /// never a value) as its one reason.
    pub fn disabled(account_id: &str, code: &'static str, detail: &str) -> PaperVenueStatus {
        PaperVenueStatus {
            account_id: account_id.to_string(),
            venue: PaperVenue::KisPaper.code(),
            state: PAPER_VENUE_DISABLED,
            reason_code: Some(code),
            order_capability: false,
            new_risk_ready: false,
            degraded: vec![format!("{code}: {detail}")],
            universe_generation: None,
            manual_intervention: Vec::new(),
            broker_cash: None,
            notices_connected: None,
            account_truth: None,
        }
    }

    /// T2.3: the disabled status of an account that holds something — every
    /// `held` line (an instrument and its shares from execd's own book, or a
    /// lot the runtime holds open) becomes one [`PAPER_HOLDINGS_UNPROTECTED`]
    /// entry of `manual_intervention`, with the code the venue is disabled
    /// for: nothing this execd sends can protect it, so the paper alarm
    /// (`observability::paper_manual_intervention`) fires and first-hour row 4
    /// fails. Entries hold no `,` or `;` (the alarm's evidence separators). An
    /// opened venue's status is left as it is.
    #[must_use]
    pub fn unprotected(mut self, held: &[String]) -> PaperVenueStatus {
        let Some(code) = self
            .reason_code
            .filter(|_| self.state == PAPER_VENUE_DISABLED)
        else {
            return self;
        };
        self.manual_intervention = held
            .iter()
            .map(|line| {
                format!("{PAPER_HOLDINGS_UNPROTECTED} {line} ({code})").replace([',', ';'], " ")
            })
            .collect();
        self
    }
}

/// T2.3: the `manual_intervention` entry of a disabled paper venue
/// ([`PaperVenueStatus::unprotected`]) for what its account still holds — a
/// lot or execd's booked shares no protective sell can reach while the venue
/// is not opened. The runtime keeps re-issuing the lot's protective sells
/// after its backoff, and each is refused by name with the disabled code.
pub const PAPER_HOLDINGS_UNPROTECTED: &str = "PAPER_HOLDINGS_UNPROTECTED";

/// The KIS paper venue (module doc).
pub struct KisPaperVenue {
    config: KisPaperVenueConfig,
    io: Box<dyn PaperBrokerIo + Send>,
    /// The contest's tradable list: `None` = no contest (every declared
    /// instrument of the market may take new risk), `Some(Err)` = a contest
    /// whose list could not be read (new risk `NOT_READY`).
    universe: Option<Result<ContestUniverse, String>>,
    /// [`KisPaperVenueConfig::exchanges`], parsed.
    exchanges: BTreeMap<String, OverseasExchange>,
    /// The plan's reservation price of each intent [`BrokerAdapter::admit_planned`]
    /// saw: the reference a US `MARKET` `SELL`'s marketable limit is taken
    /// under. Behind a lock because admission reads the venue shared.
    reference_prices: Mutex<BTreeMap<String, Price>>,
    symbols: BTreeMap<String, VenueSymbol>,
    /// Broker identity → order, keyed by `(trade date, ODNO without zeros)`.
    orders: BTreeMap<(String, String), PaperOrder>,
    /// Intent → broker identity key.
    by_intent: BTreeMap<String, (String, String)>,
    /// Sends whose answer outlived the wait: request → intent.
    unanswered: BTreeMap<u64, String>,
    /// Late answers, by intent.
    late: BTreeMap<String, Result<OrderOutcome, String>>,
    /// Fill notices already turned into fills: `(date, ODNO, time, qty, price)`.
    seen: BTreeSet<(String, String, String, u64, i64)>,
    /// Fill notices of orders the venue does not know yet.
    orphans: Vec<StampedNotice>,
    /// Receipt notices, newest last.
    receipts: Vec<Receipt>,
    /// Cancels in flight, by intent.
    cancels: BTreeMap<String, CancelEpisode>,
    /// Last instant an order of the instrument was sent or filled.
    activity: BTreeMap<String, i64>,
    /// Last instant a fill notice of the instrument was received (FIX-1025 A10): what a
    /// balance answer older than it may not count ([`BrokerBalanceFacts::active_after`]) — a
    /// send alone moves no holding.
    fill_activity: BTreeMap<String, i64>,
    /// The broker refused the token (`AUTH`): when.
    auth_failed_at_ns: Option<i64>,
    /// The broker said the paper account cannot trade (`40910000`).
    account_expired: bool,
    /// The last cash observation the driver published.
    published: Option<BrokerCashObservation>,
    /// Orders handed to an operator.
    manual: BTreeMap<String, String>,
    /// Fills of orders held in `UNKNOWN_RECOVERY`, by intent.
    deferred: BTreeMap<String, Vec<PaperFill>>,
    /// Repeated fill notices dropped since the last poll.
    duplicates: usize,
    /// Orders that need the broker's row of them, by intent.
    row_needs: BTreeMap<String, RowNeed>,
    /// When each trade date's daily orders were last asked for.
    ccld_asked: BTreeMap<String, i64>,
    /// The notice channel's continuity as last seen (`None` before the first
    /// look; `Some(None)` while it is not continuous).
    continuity_seen: Option<Option<i64>>,
    /// Working orders a break in the notice channel may have hidden fills
    /// of, until their broker row is reconciled.
    gap: BTreeSet<String>,
    /// Intents whose last send this venue withdrew before it left, since when.
    unsent: BTreeMap<String, i64>,
    /// Cancels that did not leave, by intent: how many in a row, and the
    /// earliest instant the next may be tried.
    cancel_unsent: BTreeMap<String, (u32, i64)>,
    /// When the broker last refused each order's cancel (FIX-1025 A7): the
    /// next cancel of it goes only once an open-orders read after that
    /// instant shows the order still working.
    cancel_refused_at: BTreeMap<String, i64>,
    /// Faults of the venue's own bookkeeping by kind (an account answer it could not
    /// state), a fixed sentence, cleared by the next good answer.
    faults: BTreeMap<String, String>,
    /// The market calendar a `DAY` order's end is judged by
    /// ([`KisPaperVenue::with_calendar`]); `None` = the trade date's end.
    calendar: Option<Arc<dyn MarketCalendar + Send + Sync>>,
    /// Sealed BUYs waiting for an average ([`KisPaperVenue::sealed_average`]), by intent: when
    /// this venue first asked (a balance read for one must postdate it), and the last
    /// `Unpriced` reason said of it (said once, not every tick).
    sealed: BTreeMap<String, (i64, Option<String>)>,
    /// When the sealed BUYs waiting for an average were last listed
    /// ([`KisPaperVenue::sealed_due`]).
    sealed_swept: Option<i64>,
    /// Execd's orders of the account no longer working by its own book (`FILLED`,
    /// `CANCELLED` — a `DAY` order's expiry is sealed `CANCELLED` — or `REJECTED`), keyed
    /// `(trade date, ODNO without zeros)` as [`KisPaperVenue::note_execd_states`] last stated
    /// them: their broker rows hold no cash ([`KisPaperVenue::us_unfilled_buys`]).
    execd_terminal: BTreeSet<(String, String)>,
    /// US: each recent trade date's cash as execd saw it ([`KisPaperVenue::note_day_open_cash`]),
    /// by trade date — what [`KisPaperVenue::us_unfilled_buys`] and
    /// [`KisPaperVenue::us_unsettled_cash`] count the flows from. Kept on disk when
    /// [`KisPaperVenue::keep_day_cash`] names a file, so an execd restart keeps it.
    day_cash: BTreeMap<String, DayCash>,
    /// The file [`Self::day_cash`] is kept in, and the last write failure said (once).
    day_cash_file: Option<std::path::PathBuf>,
    day_cash_fault: Option<String>,
}

/// One US trade date's cash ([`KisPaperVenue::note_day_open_cash`]): 주문가능현금 (`VTTS3007R`)
/// read on the date before any order row of it existed — KIS's batch has settled the account by
/// then (07:28–07:36 KST on a weekday, before the New York date turns) and nothing of the date
/// holds or moves it — and the account's cash by the date's flows as last read on the date
/// (opening + sold − bought − the schedule's fees, [`KisPaperVenue::us_flow_cash`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DayCash {
    /// The New York date, `YYYYMMDD`.
    trade_date: String,
    /// The account's money scale.
    scale: u8,
    /// The opening 주문가능현금.
    open_raw: i64,
    /// The cash by the date's flows, last read on the date.
    flow_raw: i64,
}

/// The file a US paper account's [`DayCash`] records are kept in, under execd's state directory
/// ([`KisPaperVenue::keep_day_cash`]).
pub const PAPER_DAY_CASH_FILE_PREFIX: &str = "paper_day_cash";

/// The schema of that file.
pub const PAPER_DAY_CASH_SCHEMA: &str = "paper_day_cash.v1";

/// How many trade dates the file keeps (a week of sessions and the weekend between).
const DAY_CASH_KEPT: usize = 10;

/// The file's document.
#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DayCashFile {
    schema: String,
    account_id: String,
    days: Vec<DayCash>,
}

impl std::fmt::Debug for KisPaperVenue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KisPaperVenue")
            .field("account_id", &self.config.account_id)
            .field("orders", &self.orders.len())
            .finish_non_exhaustive()
    }
}

impl KisPaperVenue {
    /// A venue for `config.account_id` over `io`, trading the contest list
    /// `universe`: `None` = the account has no contest (the US account) and
    /// every declared instrument of its market may take new risk;
    /// `Some(Err)` holds paper new risk `NOT_READY` with its reason;
    /// `Some(Ok)` limits new risk to the list (the KR contest).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank account, an authority for
    /// another account or venue, a lot below one share, non-positive ages, an
    /// exchange other than `NASD`/`NYSE`/`AMEX`, exchanges declared for a KR
    /// account, or a cost schedule of another market.
    pub fn new(
        config: KisPaperVenueConfig,
        io: Box<dyn PaperBrokerIo + Send>,
        universe: Option<Result<ContestUniverse, String>>,
    ) -> Result<KisPaperVenue, DomainError> {
        let refuse = |reason: &str| DomainError::InvalidField {
            field: "kis_paper_venue".to_string(),
            reason: reason.to_string(),
        };
        if config.account_id.trim().is_empty() {
            return Err(refuse("the account id must not be blank"));
        }
        if !config.authority.covers(&config.account_id)
            || config.authority.venue() != PaperVenue::KisPaper
        {
            return Err(refuse("the authority covers another account or venue"));
        }
        if config.lot_size < 1
            || config.cash_max_age_ns <= 0
            || config.cash_validity_ns <= 0
            || config.unknown_escalate_after_ns <= 0
        {
            return Err(refuse("lot size and every age must be positive"));
        }
        if config.costs.schedule().market() != config.market {
            return Err(refuse("the cost schedule is another market's"));
        }
        if config.market == MarketId::Kr && !config.exchanges.is_empty() {
            return Err(refuse("a KR paper account declares no US exchange"));
        }
        let mut exchanges = BTreeMap::new();
        for (instrument, code) in &config.exchanges {
            let exchange = OverseasExchange::parse(code.trim()).ok_or_else(|| {
                refuse(&format!(
                    "{instrument}: exchange {code:?} is not NASD, NYSE or AMEX"
                ))
            })?;
            exchanges.insert(instrument.clone(), exchange);
        }
        Ok(KisPaperVenue {
            config,
            io,
            universe,
            exchanges,
            reference_prices: Mutex::new(BTreeMap::new()),
            symbols: BTreeMap::new(),
            orders: BTreeMap::new(),
            by_intent: BTreeMap::new(),
            unanswered: BTreeMap::new(),
            late: BTreeMap::new(),
            seen: BTreeSet::new(),
            orphans: Vec::new(),
            receipts: Vec::new(),
            cancels: BTreeMap::new(),
            activity: BTreeMap::new(),
            fill_activity: BTreeMap::new(),
            auth_failed_at_ns: None,
            account_expired: false,
            published: None,
            manual: BTreeMap::new(),
            deferred: BTreeMap::new(),
            duplicates: 0,
            row_needs: BTreeMap::new(),
            ccld_asked: BTreeMap::new(),
            continuity_seen: None,
            gap: BTreeSet::new(),
            unsent: BTreeMap::new(),
            cancel_unsent: BTreeMap::new(),
            cancel_refused_at: BTreeMap::new(),
            faults: BTreeMap::new(),
            calendar: None,
            sealed: BTreeMap::new(),
            sealed_swept: None,
            execd_terminal: BTreeSet::new(),
            day_cash: BTreeMap::new(),
            day_cash_file: None,
            day_cash_fault: None,
        })
    }

    /// The venue judging a `DAY` order's end by `calendar`'s session
    /// ([`KisPaperVenue::day_end_ns`]) instead of the trade date's end.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a calendar of another market than
    /// the venue's.
    pub fn with_calendar(
        mut self,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
    ) -> Result<KisPaperVenue, DomainError> {
        if calendar.market() != self.market() {
            return Err(DomainError::InvalidField {
                field: "kis_paper_venue".to_string(),
                reason: "the calendar is another market's".to_string(),
            });
        }
        self.calendar = Some(calendar);
        Ok(self)
    }

    /// The wall instant from which a `DAY` order of the KST trade date
    /// `YYYYMMDD` no longer works at the broker, so its daily-order row's
    /// cumulative is its last:
    ///
    /// * with a calendar, the session's completion on that date (15:30 KST,
    ///   later on a day the calendar shifts, the CSAT day) plus
    ///   [`PAPER_DAY_AFTER_CLOSE_NS`], and never before 16:00 KST of the date
    ///   (the contest's after-close fills, [`PAPER_DAY_END_FLOOR_HHMMSS`]);
    /// * without one, or for a date the calendar does not know as a session,
    ///   the date's end ([`date_end_ns`]) — a later bound, never an earlier
    ///   one.
    ///
    /// For the US account the trade date is New York's: with a calendar, the
    /// session's completion plus [`PAPER_DAY_AFTER_CLOSE_NS`] (no contest
    /// floor); without one, the New York date's end.
    pub fn day_end_ns(&self, trade_date: &str) -> Option<i64> {
        let fallback = match self.config.market {
            MarketId::Kr => date_end_ns(trade_date),
            MarketId::Us => market_date_end_ns(MarketId::Us, trade_date),
        };
        let Some(session_end) = self.session_end_ns(trade_date) else {
            return fallback;
        };
        let end = session_end.saturating_add(PAPER_DAY_AFTER_CLOSE_NS);
        match self.config.market {
            MarketId::Kr => Some(end.max(kst_instant(trade_date, PAPER_DAY_END_FLOOR_HHMMSS)?)),
            MarketId::Us => Some(end),
        }
    }

    /// The regular session's completion on the trade date `YYYYMMDD` by the
    /// venue's calendar; `None` without a calendar or for a date it does not
    /// know as a session.
    fn session_end_ns(&self, trade_date: &str) -> Option<i64> {
        let calendar = self.calendar.as_ref()?;
        let date = chrono::NaiveDate::parse_from_str(trade_date, "%Y%m%d").ok()?;
        session_interval(
            stock_domain::arrow_schema::Timeframe::D1,
            calendar.as_ref(),
            date,
        )
        .ok()
        .flatten()
        .map(|session| session.end_ns)
    }

    /// The instant from which a `DAY` order of the trade date `YYYYMMDD` is
    /// no longer cancelled (FIX-1025 A7): it expires at the broker by itself,
    /// and the daily-order reconciliation seals its remainder `CANCELLED` at
    /// [`KisPaperVenue::day_end_ns`]. The US: the regular session's
    /// completion - KIS refused every cancel of four working US buys from
    /// 16:00 ET on 2026-10-24 (184 refusals 05:00-05:29 KST; the refusal's
    /// message was not stored). KR: the day's end the contest's after-close
    /// fills run to (16:00 KST at the earliest, the contest's rules) - a cancel
    /// still means something until then. Without a calendar, the day's end.
    pub fn cancel_cutoff_ns(&self, trade_date: &str) -> Option<i64> {
        match self.config.market {
            MarketId::Us => self
                .session_end_ns(trade_date)
                .or_else(|| self.day_end_ns(trade_date)),
            MarketId::Kr => self.day_end_ns(trade_date),
        }
    }

    /// The newest of the account's order-row reads of `trade_date` received
    /// after `since_ns` and by `now_ns` - the venue's own daily-order query
    /// or the refresh's today's orders (FIX-1025 A5), whichever is newer.
    fn order_rows_after(
        &self,
        trade_date: &str,
        since_ns: i64,
        now_ns: i64,
    ) -> Option<Vec<CcldOrder>> {
        let cache = self.io.account_cache_at(now_ns);
        [cache.daily_ccld, cache.today_orders]
            .into_iter()
            .flatten()
            .filter(|stamped| {
                stamped.value.0 == trade_date && stamped.at_ns > since_ns && stamped.at_ns <= now_ns
            })
            .max_by_key(|stamped| stamped.at_ns)
            .map(|stamped| {
                stamped
                    .value
                    .1
                    .rows
                    .iter()
                    .filter_map(|row| CcldOrder::of_market(self.config.market, row))
                    .collect()
            })
    }

    /// The trade date of a wall instant in the account's market
    /// ([`market_date`]).
    pub fn trade_date(&self, at_ns: i64) -> String {
        market_date(self.config.market, at_ns)
    }

    fn paper_market(&self) -> PaperMarket {
        match self.config.market {
            MarketId::Kr => PaperMarket::Kr,
            MarketId::Us => PaperMarket::Us,
        }
    }

    /// The account.
    pub fn account_id(&self) -> &str {
        &self.config.account_id
    }

    /// The paper account's market.
    pub const fn market(&self) -> MarketId {
        self.config.market
    }

    /// The paper-venue authority execd drives this account's orders on.
    pub const fn authority(&self) -> &PaperVenueAuthority {
        &self.config.authority
    }

    /// The broker's lot.
    pub const fn lot_size(&self) -> i64 {
        self.config.lot_size
    }

    /// Declares the symbol one instrument trades under (a KRX code, or a US
    /// ticker as the listing master spells it — `BRK.B`, sent as KIS's
    /// `BRK/B`). Never parsed out of the instrument id.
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
                field: "kis_paper_venue.symbol".to_string(),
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

    /// The US exchange declared for `instrument`.
    fn exchange(&self, instrument: &InstrumentId) -> Result<OverseasExchange, String> {
        self.exchanges
            .get(instrument.as_str())
            .copied()
            .ok_or_else(|| {
                format!(
                    "no US exchange (OVRS_EXCG_CD NASD/NYSE/AMEX) declared for {}",
                    instrument.as_str()
                )
            })
    }

    /// The US symbol of `instrument` as KIS spells it (`BRK.B` → `BRK/B`).
    fn us_symbol(&self, instrument: &InstrumentId) -> Result<UsSymbol, String> {
        let symbol = self
            .symbols
            .get(instrument.as_str())
            .ok_or_else(|| format!("no US symbol declared for {}", instrument.as_str()))?;
        UsSymbol::new(&stock_provider::kis::symbols::to_kis_us(symbol.symbol()))
            .map_err(|error| error.to_string())
    }

    /// The product code the broker states `instrument` by in its balances,
    /// rows and notices: the KRX code, or the US symbol in KIS spelling.
    fn product(&self, instrument: &InstrumentId) -> Result<String, String> {
        match self.config.market {
            MarketId::Kr => self.pdno(instrument, None).map(|p| p.as_str().to_string()),
            MarketId::Us => self.us_symbol(instrument).map(|s| s.as_str().to_string()),
        }
    }

    fn pdno(&self, instrument: &InstrumentId, at_ns: Option<i64>) -> Result<Pdno, String> {
        let symbol = self
            .symbols
            .get(instrument.as_str())
            .ok_or_else(|| format!("no KRX code declared for {}", instrument.as_str()))?;
        if let Some(at_ns) = at_ns
            && !symbol.is_valid_at(at_ns)
        {
            return Err(format!("{} is not the code at {at_ns}", symbol.symbol()));
        }
        Pdno::new(symbol.symbol()).map_err(|error| error.to_string())
    }

    /// The KIS order for `order`, in the account's market's body
    /// ([`KisPaperVenue::cash_order`] KR, [`KisPaperVenue::us_order`] US).
    fn broker_order(&self, order: &OrderIntent) -> Result<BrokerOrder, String> {
        match self.config.market {
            MarketId::Kr => self.cash_order(order).map(BrokerOrder::Kr),
            MarketId::Us => self.us_order(order).map(BrokerOrder::Us),
        }
    }

    /// The US limit for `order` (module doc): exchange, KIS symbol, side,
    /// whole shares, and a limit on the US tick grid — a `LIMIT`'s own, or a
    /// `MARKET` `SELL`'s marketable limit under the plan's reservation price
    /// ([`BrokerAdapter::admit_planned`]). Regular session and `DAY` only; a
    /// `MARKET` `BUY` has no paper code.
    fn us_order(&self, order: &OrderIntent) -> Result<UsOrder, String> {
        if order.tif() != TimeInForce::Day {
            return Err(format!(
                "{} has no KIS overseas order code",
                order.tif().code()
            ));
        }
        if order.qty().scale() != 0 || order.qty().raw() <= 0 {
            return Err("the quantity must be whole, positive shares".to_string());
        }
        if !order.session().is_regular() {
            return Err(format!(
                "EXT_SESSION_ORDER_UNSUPPORTED: the KIS paper US account takes regular-session \
                 orders only, not {}",
                order.session().code()
            ));
        }
        let limit = match (order.kind(), order.limit_price(), order.side()) {
            (OrderKind::Limit, Some(limit), _) => limit,
            (OrderKind::Limit, None, _) => return Err("a LIMIT order has no limit price".into()),
            (OrderKind::Market, _, Side::Sell) => {
                let reference = self
                    .reference_prices
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(order.intent_id())
                    .copied()
                    .ok_or("a US market sell has no reservation price to take its limit under")?;
                super::shadow_adapter::us_marketable_sell_limit(reference)
                    .map_err(|error| error.to_string())?
            }
            (OrderKind::Market, _, Side::Buy) => {
                return Err(
                    "the KIS paper US account has no market buy (ORD_DVSN 00 only)".to_string(),
                );
            }
        };
        let text = super::shadow_adapter::kis_us_price(limit).map_err(|error| error.to_string())?;
        Ok(UsOrder {
            exchange: self.exchange(order.instrument_id())?,
            symbol: self.us_symbol(order.instrument_id())?,
            side: side_of(order),
            qty: u64::try_from(order.qty().raw()).map_err(|_| "quantity out of range")?,
            limit: KisDecimal::parse(&text).ok_or("the US limit is not a decimal")?,
        })
    }

    /// The KIS order for `order`: product, side, whole shares, and a limit
    /// in whole won or a market order. A non-`DAY` order has no KIS code.
    fn cash_order(&self, order: &OrderIntent) -> Result<CashOrder, String> {
        if order.tif() != TimeInForce::Day {
            return Err(format!("{} has no KIS order-cash code", order.tif().code()));
        }
        if order.qty().scale() != 0 || order.qty().raw() <= 0 {
            return Err("the quantity must be whole, positive shares".to_string());
        }
        let price = match (order.session(), order.kind(), order.limit_price()) {
            (OrderSession::Regular, OrderKind::Limit, Some(limit)) => OrderPrice::Limit {
                won: whole_won(limit).ok_or("a KRW limit must be whole won")?,
            },
            (_, OrderKind::Limit, None) => {
                return Err("a LIMIT order has no limit price".into());
            }
            (OrderSession::Regular, OrderKind::Market, _) => OrderPrice::Market,
            // 정민님 결정 ⑦: the after-market takes no market order; a
            // protective sell there is its 최유리지정가.
            (OrderSession::KrxAfterMarket, OrderKind::Market, _) => OrderPrice::AfterMarketBest,
            (session, kind, _) => {
                return Err(format!(
                    "EXT_SESSION_ORDER_UNSUPPORTED: no KIS order-cash code for a {} {} order",
                    session.code(),
                    kind.code()
                ));
            }
        };
        Ok(CashOrder {
            pdno: self.pdno(order.instrument_id(), None)?,
            side: side_of(order),
            qty: u64::try_from(order.qty().raw()).map_err(|_| "quantity out of range")?,
            price,
        })
    }

    /// Binds the broker's identity to an intent: from now on its notices are
    /// this intent's, and the fills that arrived before the binding are handed
    /// out (in arrival order) for the caller to apply.
    pub fn bind(
        &mut self,
        intent_id: &str,
        broker_order_id: &str,
        order: &OrderIntent,
    ) -> Result<Vec<PaperFill>, String> {
        let (trade_date, odno) =
            split_broker_order_id(broker_order_id).ok_or("not a KIS paper broker order id")?;
        let key = (trade_date, odno_key(&odno));
        if let Some(held) = self.orders.get(&key)
            && held.intent_id != intent_id
        {
            return Err(format!("{broker_order_id} is already another intent's"));
        }
        let price = match (
            self.config.market,
            order.session(),
            order.kind(),
            order.limit_price(),
        ) {
            (MarketId::Us, ..) => None,
            (MarketId::Kr, _, OrderKind::Limit, Some(limit)) => Some(OrderPrice::Limit {
                won: whole_won(limit).unwrap_or(0),
            }),
            (MarketId::Kr, OrderSession::KrxAfterMarket, _, _) => Some(OrderPrice::AfterMarketBest),
            (MarketId::Kr, ..) => Some(OrderPrice::Market),
        };
        let org_no = self.orders.get(&key).and_then(|held| held.org_no.clone());
        let reference = order.limit_price().or_else(|| {
            self.reference_prices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(intent_id)
                .copied()
        });
        self.orders.insert(
            key.clone(),
            PaperOrder {
                intent_id: intent_id.to_string(),
                instrument: order.instrument_id().clone(),
                side: order.side(),
                odno,
                org_no,
                price,
                reference,
            },
        );
        self.by_intent.insert(intent_id.to_string(), key.clone());
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.orphans)
            .into_iter()
            .partition(|stamped| {
                (
                    market_date(self.config.market, stamped.received_at_ns),
                    odno_key(&stamped.notice.order_no),
                ) == key
            });
        self.orphans = others;
        let mut fills = Vec::new();
        let mut anomalies = Vec::new();
        for stamped in mine {
            self.fill_of(&stamped, &mut fills, &mut anomalies);
        }
        Ok(fills)
    }

    /// Seats the orders execd holds (`HostService::account_book`) back after
    /// a restart: every order with a broker id of this venue is bound to its
    /// intent. The branch number is not durable (module doc).
    pub fn seat(&mut self, book: &[BookedOrder]) {
        for booked in book {
            let order = &booked.handoff.order;
            if order.account_id() != self.config.account_id {
                continue;
            }
            if let Some(id) = booked.record.order_id()
                && split_broker_order_id(id.as_str()).is_some()
            {
                let _ = self.bind(order.intent_id(), id.as_str(), order);
            }
        }
    }

    /// The branch (`KRX_FWDG_ORD_ORGNO`) of `intent_id`'s order, as the
    /// accepted answer on file stated it (`BrokerAttempt::broker_org_no`):
    /// what a cancel after a restart names. A branch already known is kept.
    pub fn note_branch(&mut self, intent_id: &str, org_no: &str) {
        let org_no = org_no.trim();
        if org_no.is_empty() {
            return;
        }
        if let Some(key) = self.by_intent.get(intent_id)
            && let Some(order) = self.orders.get_mut(key)
            && order.org_no.is_none()
        {
            order.org_no = Some(org_no.to_string());
        }
    }

    /// States which of execd's orders of this venue no longer work by execd's own book:
    /// `orders` = each order's broker id (`kis-paper:<date>:<ODNO>`) and its record's state,
    /// as the driver reads them from `HostService::account_book` — every working order and
    /// every one sealed within the seat window. Replaces what was stated before. A broker id of
    /// another venue is skipped.
    ///
    /// The broker's rows of a sealed order hold no cash any more (2026-10-28 US-PAPER-1: IBM
    /// 10 @ 243.59, a `DAY` buy execd sealed `CANCELLED` at 16:00 ET, still stated 미체결수량 10
    /// in `VTTS3035R` after KIS's overnight batch had released its hold into 주문가능현금 — the
    /// desk's US 총평가금액 counted $2,435.90 twice), so [`KisPaperVenue::us_unfilled_buys`]
    /// skips them.
    pub fn note_execd_states<'a>(
        &mut self,
        orders: impl IntoIterator<Item = (&'a str, OrderState)>,
    ) {
        self.execd_terminal = orders
            .into_iter()
            .filter(|(_, state)| state.is_terminal())
            .filter_map(|(id, _)| split_broker_order_id(id))
            .map(|(trade_date, odno)| (trade_date, odno_key(&odno)))
            .collect();
    }

    /// US: notes the account's cash of its trade date ([`DayCash`]) — at its start, 주문가능현금
    /// (`VTTS3007R`) read on the date, no later than a today's-orders read (`VTTS3035R`) of the
    /// date with no row at all, so no order of the date had held or moved it (the newest such
    /// reading stands until the date's first row, then stays for the date); and the cash by the
    /// date's flows as now read ([`KisPaperVenue::us_flow_cash`]). Called each tick before
    /// [`KisPaperVenue::cash_observation`]; a change is written to the kept file
    /// ([`KisPaperVenue::keep_day_cash`]). KR: nothing (the broker states 총평가금액 itself).
    pub fn note_day_open_cash(&mut self, now_ns: i64) {
        if self.paper_market() != PaperMarket::Us {
            return;
        }
        let cache = self.io.account_cache_at(now_ns);
        let today = self.trade_date(now_ns);
        let scale = self.config.money_scale;
        let mut changed = false;
        if let (Some(orders), Some(power)) =
            (cache.today_orders.as_ref(), cache.us_buying_power.as_ref())
            && orders.value.0 == today
            && orders.value.1.rows.is_empty()
            && orders.at_ns <= now_ns
            && power.at_ns <= orders.at_ns
            && self.trade_date(power.at_ns) == today
            && let Some(cash) = power
                .value
                .ord_psbl_frcr_amt
                .and_then(|value| value.units_at(scale))
                .filter(|raw| *raw >= 0)
        {
            let day = DayCash {
                trade_date: today.clone(),
                scale,
                open_raw: cash,
                flow_raw: cash,
            };
            if self.day_cash.get(&today) != Some(&day) {
                self.day_cash.insert(today.clone(), day);
                changed = true;
            }
        }
        if let Some(flow) = self.us_flow_cash(&cache, now_ns)
            && let Some(day) = self.day_cash.get_mut(&today)
            && day.flow_raw != flow
        {
            day.flow_raw = flow;
            changed = true;
        }
        if changed {
            while self.day_cash.len() > DAY_CASH_KEPT {
                self.day_cash.pop_first();
            }
            self.save_day_cash();
        }
    }

    /// Keeps the account's [`DayCash`] records in `dir` (execd's state directory,
    /// `<PAPER_DAY_CASH_FILE_PREFIX>.<account>.json`): reads what an earlier execd wrote there —
    /// a restart keeps the trade date's opening cash and an unsettled session's flows — and
    /// writes every change after. A file of another schema or account, or one that does not
    /// read, is said once and not taken.
    pub fn keep_day_cash(&mut self, dir: &std::path::Path) {
        let path = dir.join(format!(
            "{PAPER_DAY_CASH_FILE_PREFIX}.{}.json",
            self.config.account_id
        ));
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<DayCashFile>(&text) {
                Ok(file)
                    if file.schema == PAPER_DAY_CASH_SCHEMA
                        && file.account_id == self.config.account_id =>
                {
                    for day in file.days {
                        if day.scale == self.config.money_scale {
                            self.day_cash.entry(day.trade_date.clone()).or_insert(day);
                        }
                    }
                }
                Ok(file) => self.say_day_cash_fault(format!(
                    "{}: schema {} of account {} is not this account's {PAPER_DAY_CASH_SCHEMA}",
                    path.display(),
                    file.schema,
                    file.account_id
                )),
                Err(error) => self.say_day_cash_fault(format!("{}: {error}", path.display())),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.say_day_cash_fault(format!("{}: {error}", path.display())),
        }
        self.day_cash_file = Some(path);
    }

    /// Writes the [`DayCash`] records to the kept file, whole (temporary file, then rename).
    fn save_day_cash(&mut self) {
        let Some(path) = self.day_cash_file.clone() else {
            return;
        };
        let file = DayCashFile {
            schema: PAPER_DAY_CASH_SCHEMA.to_owned(),
            account_id: self.config.account_id.clone(),
            days: self.day_cash.values().cloned().collect(),
        };
        let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let written = serde_json::to_vec_pretty(&file)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                std::fs::write(&temp, bytes)
                    .and_then(|()| std::fs::rename(&temp, &path))
                    .map_err(|error| error.to_string())
            });
        match written {
            Ok(()) => self.day_cash_fault = None,
            Err(error) => self.say_day_cash_fault(format!("{}: {error}", path.display())),
        }
    }

    /// States a day-cash file fault once until it changes (execd's stderr): the records stay in
    /// memory.
    fn say_day_cash_fault(&mut self, why: String) {
        if self.day_cash_fault.as_ref() != Some(&why) {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "PAPER_DAY_CASH_FILE_FAULT",
                    "account_id": self.config.account_id,
                    "detail": why,
                })
            );
            self.day_cash_fault = Some(why);
        }
    }

    /// Hands `intent_id` to an operator with `reason` (a fixed sentence), as
    /// [`KisPaperVenue::status`] lists it.
    pub fn escalate(&mut self, intent_id: &str, reason: &str) {
        self.manual
            .insert(intent_id.to_string(), reason.to_string());
    }

    /// Withdraws `intent_id`'s escalation once the condition that raised it is over — only while
    /// the reason it keeps is of `code` (`<code>: …`): another condition's reason stays until the
    /// order is sealed (O-30 safety audit 6: an order escalated for an unobservable market and
    /// then sent kept its line while it worked).
    pub fn withdraw_escalation(&mut self, intent_id: &str, code: &str) {
        let kept = self.manual.get(intent_id).is_some_and(|reason| {
            reason
                .strip_prefix(code)
                .is_some_and(|rest| rest.starts_with(':'))
        });
        if kept {
            self.manual.remove(intent_id);
        }
    }

    /// Records a fault of kind `kind` in the venue's own bookkeeping (a fixed
    /// sentence): the venue is degraded — its account truth `DEGRADED`, new
    /// risk held — until [`KisPaperVenue::clear_fault`] of the same kind.
    pub fn note_fault(&mut self, kind: &str, reason: &str) {
        self.faults.insert(kind.to_string(), reason.to_string());
    }

    /// The venue's bookkeeping of kind `kind` is sound again.
    pub fn clear_fault(&mut self, kind: &str) {
        self.faults.remove(kind);
    }

    /// Marks `intent_id`'s working order as needing its broker row (a
    /// refusal notice it could not take, a notice that contradicts it).
    pub fn require_row(&mut self, intent_id: &str) {
        self.gap.insert(intent_id.to_string());
    }

    /// Whether a working order still waits for a broker row after a break in
    /// the notice channel — the account's truth is `DEGRADED` meanwhile.
    pub fn gap_pending(&self) -> bool {
        !self.gap.is_empty()
    }

    /// Follows the notice channel's continuity against execd's orders of the
    /// account (`book`): whenever it breaks — a reconnect, a lost line, an
    /// overflow, or the first connection of this venue — every order that
    /// was working at the broker before the new continuity began may have
    /// filled unheard, and waits for its broker row
    /// ([`KisPaperVenue::check_working`]). Orders no longer working leave the
    /// set; so do intents the book no longer holds.
    pub fn track_continuity(&mut self, book: &[BookedOrder], now_ns: i64) {
        let status = self.io.notice_status();
        let current = if status.connected {
            status.continuous_since_ns
        } else {
            None
        };
        if self.continuity_seen != Some(current) {
            let until = current.unwrap_or(now_ns);
            for booked in book {
                let order = &booked.handoff.order;
                if order.account_id() == self.config.account_id
                    && working_at_broker(booked.record.state())
                    && booked
                        .record
                        .order_id()
                        .is_some_and(|id| split_broker_order_id(id.as_str()).is_some())
                    && booked.submitted_at_ns.is_some_and(|at| at < until)
                {
                    // A new break is a new question, whatever was asked before.
                    self.gap.insert(order.intent_id().to_string());
                    self.row_needs.remove(order.intent_id());
                }
            }
            self.continuity_seen = Some(current);
        }
        let working: BTreeSet<&str> = book
            .iter()
            .filter(|booked| working_at_broker(booked.record.state()))
            .map(|booked| booked.handoff.order.intent_id())
            .collect();
        self.gap.retain(|intent| working.contains(intent.as_str()));
        let open: BTreeSet<&str> = book
            .iter()
            .filter(|booked| !booked.record.state().is_terminal())
            .map(|booked| booked.handoff.order.intent_id())
            .collect();
        self.row_needs
            .retain(|intent, _| open.contains(intent.as_str()));
        self.cancel_unsent
            .retain(|intent, _| open.contains(intent.as_str()));
        self.unsent
            .retain(|intent, _| open.contains(intent.as_str()));
        // A sealed order leaves nothing for an operator to decide.
        let sealed: BTreeSet<&str> = book
            .iter()
            .filter(|booked| booked.record.state().is_terminal())
            .map(|booked| booked.handoff.order.intent_id())
            .collect();
        self.manual
            .retain(|intent, _| !sealed.contains(intent.as_str()));
        self.reference_prices
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|intent, _| !sealed.contains(intent.as_str()));
    }

    /// Registers that `intent_id` at `revision` needs a row received after
    /// now, or returns the question already standing; the record's next
    /// revision is a new question (a row must postdate it), though the
    /// operator's clock (`first_ns`) keeps running.
    fn need(&mut self, intent_id: &str, revision: u64, now_ns: i64) -> RowNeed {
        let need = self
            .row_needs
            .entry(intent_id.to_string())
            .or_insert(RowNeed {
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

    /// Asks for `trade_date`'s daily orders, at most once every
    /// [`DAILY_CCLD_REFRESH_NS`].
    fn ask_ccld(&mut self, trade_date: &str, now_ns: i64) {
        let due = self
            .ccld_asked
            .get(trade_date)
            .is_none_or(|at| now_ns.saturating_sub(*at) >= DAILY_CCLD_REFRESH_NS);
        if due {
            self.io.request_daily_ccld(trade_date);
            self.ccld_asked.insert(trade_date.to_string(), now_ns);
        }
    }

    /// The broker's rows of `trade_date`, when an answer received after
    /// `since_ns` (and not after `now_ns`) is held.
    fn rows_after(&self, trade_date: &str, since_ns: i64, now_ns: i64) -> Option<Vec<CcldOrder>> {
        self.io
            .account_cache_at(now_ns)
            .daily_ccld
            .filter(|stamped| {
                stamped.value.0 == trade_date && stamped.at_ns > since_ns && stamped.at_ns <= now_ns
            })
            .map(|stamped| {
                stamped
                    .value
                    .1
                    .rows
                    .iter()
                    .filter_map(|row| CcldOrder::of_market(self.config.market, row))
                    .collect()
            })
    }

    /// What the broker's row of `order` (named `broker_id`) says, from an
    /// answer received after `since_ns` (module doc).
    fn row_verdict(
        &mut self,
        order: &BookedOrder,
        broker_id: &str,
        since_ns: i64,
        now_ns: i64,
    ) -> RowVerdict {
        let Some((trade_date, odno)) = split_broker_order_id(broker_id) else {
            return RowVerdict::Manual(format!("{broker_id} is not a KIS paper order id"));
        };
        // Asked again on every look while the question stands: the rows are
        // the broker's, and the next answer may be the one.
        self.ask_ccld(&trade_date, now_ns);
        let Some(rows) = self.rows_after(&trade_date, since_ns, now_ns) else {
            return RowVerdict::Wait("waiting for a daily-order answer newer than the question");
        };
        let Some(row) = rows.iter().find(|row| row.odno_key == odno_key(&odno)) else {
            return RowVerdict::NoRow;
        };
        if let Some(org_no) = row.org_no.clone() {
            let key = (trade_date.clone(), odno_key(&odno));
            if let Some(held) = self.orders.get_mut(&key)
                && held.org_no.is_none()
            {
                held.org_no = Some(org_no);
            }
        }
        let record = &order.record;
        let Ok(filled) = i64::try_from(row.tot_ccld_qty) else {
            return RowVerdict::Manual("a cumulative out of range".to_string());
        };
        if filled < record.cumulative_filled().raw() {
            // Behind the fills execd already took from notices: an older
            // picture than the record, never applied.
            return RowVerdict::Wait("the broker's row is behind the fills execd holds");
        }
        let resolution = match self.row_resolution(broker_id, row, order, now_ns) {
            Ok(resolution) => resolution,
            Err(reason) => return RowVerdict::Manual(reason),
        };
        let agrees = record.state() != OrderState::UnknownRecovery
            && !resolution.observed.is_terminal()
            && resolution.cumulative_filled == record.cumulative_filled();
        if agrees {
            RowVerdict::Agrees
        } else {
            RowVerdict::Resolve(resolution)
        }
    }

    /// What execd should do about a **working** `PAPER` order of this
    /// account (`ACK`, `PARTIAL`, `PENDING_CANCEL`, `SUBMITTED`), from its
    /// broker row, when the notices alone cannot say:
    ///
    /// * a break in the notice channel while it worked
    ///   ([`KisPaperVenue::track_continuity`]): its fills there were never
    ///   heard — the row's cumulative restates them (no fill identity), and
    ///   the account's truth stays `DEGRADED` until every such order agrees
    ///   or is restated;
    /// * shares reconciliation counted without a name, or a fill held over
    ///   them (`unattributed_filled`, `pending_attribution`): a fill notice
    ///   cannot settle any more of the order, so its row is asked for again
    ///   every [`DAILY_CCLD_REFRESH_NS`] and each larger cumulative restated;
    /// * a `DAY` order past its session's end ([`KisPaperVenue::day_end_ns`]):
    ///   it no longer works at the broker, so its row's cumulative is its last, and the remainder is expired
    ///   (`CANCELLED`, the fills kept). With no row past
    ///   [`KisPaperVenueConfig::unknown_escalate_after_ns`] it is held in
    ///   `UNKNOWN_RECOVERY` for an operator — never sealed unseen.
    ///
    /// A row must postdate the question (module doc).
    pub fn check_working(&mut self, order: &BookedOrder, now_ns: i64) -> WorkingVerdict {
        let intent = order.handoff.order.intent_id().to_string();
        let record = &order.record;
        let Some(broker_id) = record
            .order_id()
            .map(|id| id.as_str().to_string())
            .filter(|id| split_broker_order_id(id).is_some())
        else {
            return WorkingVerdict::Fine;
        };
        if order.handoff.order.account_id() != self.config.account_id
            || !working_at_broker(record.state())
        {
            return WorkingVerdict::Fine;
        }
        let Some((trade_date, _)) = split_broker_order_id(&broker_id) else {
            return WorkingVerdict::Fine;
        };
        let gap = self.gap.contains(&intent);
        let held =
            record.unattributed_filled().raw() > 0 || !record.pending_attribution().is_empty();
        let expiry = self.day_end_ns(&trade_date).filter(|end| now_ns >= *end);
        if !gap && !held && expiry.is_none() {
            self.row_needs.remove(&intent);
            return WorkingVerdict::Fine;
        }
        // A gap is reconciled once it has closed: a row asked for while the
        // channel is still down could miss fills still to come unheard.
        if gap && self.continuity_seen.flatten().is_none() {
            return WorkingVerdict::Waiting(
                "the notice channel is not continuous: the gap has not closed".into(),
            );
        }
        // The question is registered now (after the gap closed, after the
        // session ended, after the hold), so a row must postdate it.
        let need = self.need(&intent, record.revision(), now_ns);
        let verdict = self.row_verdict(order, &broker_id, need.since_ns, now_ns);
        let overdue = now_ns.saturating_sub(need.first_ns) > self.config.unknown_escalate_after_ns;
        match verdict {
            // A row received after the gap closed restates the gap's fills:
            // the gap is answered (`require_row` marks it again if execd
            // refuses the restatement).
            RowVerdict::Resolve(resolution) => {
                self.gap.remove(&intent);
                WorkingVerdict::Resolve(resolution)
            }
            RowVerdict::Agrees => {
                self.gap.remove(&intent);
                WorkingVerdict::Fine
            }
            RowVerdict::Manual(reason) => {
                self.escalate(&intent, &reason);
                WorkingVerdict::Waiting(reason)
            }
            RowVerdict::Wait(why) if !overdue => WorkingVerdict::Waiting(why.to_string()),
            RowVerdict::NoRow if !overdue => {
                WorkingVerdict::Waiting("the broker's rows do not list the order yet".into())
            }
            RowVerdict::Wait(_) | RowVerdict::NoRow if expiry.is_some() => {
                let reason = "a DAY order past its session whose broker row never came: held \
                              UNKNOWN, an operator decides";
                self.escalate(&intent, reason);
                WorkingVerdict::Hold(reason.to_string())
            }
            RowVerdict::Wait(_) | RowVerdict::NoRow => {
                let reason = if gap {
                    "fills of a notice gap cannot be confirmed: no broker row, an operator decides"
                } else {
                    "a held fill cannot be confirmed: no broker row, an operator decides"
                };
                self.escalate(&intent, reason);
                WorkingVerdict::Waiting(reason.to_string())
            }
        }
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

    /// Turns one fill notice of a bound order into a fill event.
    fn fill_of(
        &mut self,
        stamped: &StampedNotice,
        fills: &mut Vec<PaperFill>,
        anomalies: &mut Vec<String>,
    ) {
        let notice = &stamped.notice;
        let key = (
            self.trade_date(stamped.received_at_ns),
            odno_key(&notice.order_no),
        );
        let Some(order) = self.orders.get(&key).cloned() else {
            return;
        };
        let price = match self.config.market {
            MarketId::Kr => notice.filled_price.and_then(won_price),
            // `CNTG_UNPR` or `CNTG_UNPR12`, whichever is exact (`[U]`, module
            // doc); two that disagree are an anomaly, never a guess.
            MarketId::Us => match notice.us_fill_price(US_PRICE_SCALE) {
                Ok(units) => Price::new(units, US_PRICE_SCALE).ok(),
                Err(reason) => {
                    anomalies.push(format!(
                        "a fill notice of {} without a usable price: {reason}",
                        order.intent_id
                    ));
                    // The fill is the broker's row's to state now.
                    self.require_row(&order.intent_id);
                    return;
                }
            },
        };
        let (Some(qty), Some(price)) = (notice.filled_qty, price) else {
            anomalies.push(format!(
                "a fill notice of {} without a whole quantity and price",
                order.intent_id
            ));
            self.require_row(&order.intent_id);
            return;
        };
        // A price [`DECIMAL_SLIP_FACTOR`] times off the order's own is a price
        // read at another decimal scale (US-PAPER-1 PAX 2026-10-26: $10.00
        // booked as $100,000, +$28.7M realized), never a fill: not booked, and
        // the broker's row restates the order with its own average
        // (`check_working`). Meanwhile the order stays working on execd's book
        // (no second exit of its shares is sent) and the venue's status names
        // the wait; neither new risk nor any other exit is held by it.
        if let Some(reference) = order.reference
            && off_by_a_decimal(price, reference)
        {
            let text = |price: Price| {
                KisDecimal::from_units(price.raw(), price.scale()).map_or_else(
                    || format!("{}e-{}", price.raw(), price.scale()),
                    |v| v.to_string(),
                )
            };
            anomalies.push(format!(
                "a fill notice of {} states {} (CNTG_UNPR read {}) against the order's {}: a \
                 price ten times off is never booked — the broker's row states the fill",
                order.intent_id,
                text(price),
                notice
                    .filled_price
                    .map_or_else(|| "blank".to_string(), |v| v.to_string()),
                text(reference)
            ));
            self.require_row(&order.intent_id);
            return;
        }
        if notice.side_code != side_code(order.side) {
            anomalies.push(format!(
                "a fill notice of {} states side {:?}",
                order.intent_id, notice.side_code
            ));
            return;
        }
        // The record's layout is KIS's client's reading of a short paper record
        // (`stock_broker_kis::notice` "Record width"): a fill binds only when its
        // symbol is the order's too (KR as `005930` or `A005930`), so a record laid
        // out otherwise is never taken for a fill. The broker's reads restate it.
        let symbol = notice.symbol.trim();
        if !self.product(&order.instrument).is_ok_and(|product| {
            symbol == product
                || self.config.market == MarketId::Kr
                    && symbol.strip_prefix('A') == Some(product.as_str())
        }) {
            anomalies.push(format!(
                "a fill notice of {} states another symbol",
                order.intent_id
            ));
            return;
        }
        let Some(shares) = i64::try_from(qty)
            .ok()
            .filter(|qty| *qty > 0)
            .and_then(|qty| Qty::new(qty, 0).ok())
        else {
            anomalies.push(format!(
                "a fill notice of {} with an unusable quantity",
                order.intent_id
            ));
            return;
        };
        // A repeat of a notice already turned into a fill (module doc, "Fill
        // identity"): the same fill, not another.
        if !self.seen.insert((
            key.0.clone(),
            key.1.clone(),
            notice.fill_time.clone(),
            qty,
            price.raw(),
        )) {
            self.duplicates += 1;
            return;
        }
        let fill_id = format!(
            "{BROKER_ORDER_PREFIX}:{}:{}:{}:{qty}:{}",
            key.0,
            key.1,
            notice.fill_time,
            price.raw()
        );
        let fee =
            match self
                .config
                .costs
                .fill_fee(order.side, price, shares, self.config.money_scale)
            {
                Ok(fee) => fee,
                Err(error) => {
                    anomalies.push(format!("a fill of {}: {error}", order.intent_id));
                    return;
                }
            };
        let Ok(fill_id) = FillId::new(fill_id) else {
            return;
        };
        self.activity.insert(
            order.instrument.as_str().to_string(),
            stamped.received_at_ns,
        );
        self.fill_activity.insert(
            order.instrument.as_str().to_string(),
            stamped.received_at_ns,
        );
        fills.push(PaperFill {
            intent_id: order.intent_id.clone(),
            event_id: format!("paper-fill:{}", fill_id.as_str()),
            event: OrderEvent::Fill {
                fill_id,
                qty: shares,
                price,
                fee,
            },
            received_at_ns: stamped.received_at_ns,
        });
    }

    /// Drains the broker's news: fill notices of bound orders become fill
    /// events, receipts are kept as evidence (and confirm or refuse cancels
    /// in flight), late send answers are kept for their intents, and a notice
    /// of an unknown order waits as evidence. Nothing here writes; the driver
    /// applies what it returns.
    pub fn poll(&mut self, now_ns: i64) -> PaperPoll {
        let mut poll = PaperPoll::default();
        for late in self.io.take_late_answers() {
            if let Some(intent) = self.unanswered.remove(&late.request) {
                // An answer that arrives after the broker's own evidence named
                // the order (a receipt, a daily-order row) is compared with
                // it: another order number would be a second order at the
                // broker, a refusal would contradict the order named — an
                // operator decides, nothing is changed here (`plan/LIVE.md`
                // IN-0024: one send, one order).
                let contradiction = self
                    .by_intent
                    .get(&intent)
                    .and_then(|(_, named)| match &late.answer {
                        Ok(OrderOutcome::Accepted { odno, .. }) if odno_key(odno) != *named => {
                            Some(format!(
                                "the send's late answer names order {odno}, the broker's \
                                 evidence named {named}: a second order may be at the broker"
                            ))
                        }
                        Ok(
                            OrderOutcome::Rejected { .. }
                            | OrderOutcome::RateLimited { .. }
                            | OrderOutcome::AuthFailed { .. }
                            | OrderOutcome::AccountExpired { .. },
                        ) => Some(format!(
                            "the send's late answer refuses the order the broker's evidence \
                             named ({named})"
                        )),
                        _ => None,
                    });
                if let Some(reason) = contradiction {
                    poll.anomalies.push(format!("{intent}: {reason}"));
                    self.escalate(&intent, &reason);
                }
                self.late.insert(intent, late.answer);
            }
        }
        for stamped in self.io.drain_notices() {
            let notice = stamped.notice.clone();
            if notice.branch_no.trim().is_empty() {
                // nothing to learn about the branch
            } else if let Some(order) = self.orders.get_mut(&(
                self.trade_date(stamped.received_at_ns),
                odno_key(&notice.order_no),
            )) && order.org_no.is_none()
            {
                order.org_no = Some(notice.branch_no.trim().to_string());
            }
            match notice.kind {
                NoticeKind::Fill => {
                    let key = (
                        self.trade_date(stamped.received_at_ns),
                        odno_key(&notice.order_no),
                    );
                    if self.orders.contains_key(&key) {
                        self.fill_of(&stamped, &mut poll.fills, &mut poll.anomalies);
                    } else {
                        poll.orphans += 1;
                        self.orphans.push(stamped);
                        if self.orphans.len() > MAX_EVIDENCE {
                            self.orphans.remove(0);
                        }
                    }
                }
                NoticeKind::Receipt => self.receipt(&stamped, &notice, &mut poll),
                NoticeKind::Other(code) => {
                    poll.anomalies.push(format!("a notice of kind {code:?}"));
                }
            }
        }
        poll.duplicates = std::mem::take(&mut self.duplicates);
        // Evidence older than two days can match no open attempt.
        let horizon = now_ns.saturating_sub(2 * 86_400 * 1_000_000_000);
        self.receipts
            .retain(|receipt| receipt.received_at_ns >= horizon);
        self.orphans
            .retain(|orphan| orphan.received_at_ns >= horizon);
        poll
    }

    fn receipt(&mut self, stamped: &StampedNotice, notice: &ExecutionNotice, poll: &mut PaperPoll) {
        let refused = REFUSED_CODES.contains(&notice.refused_code.trim());
        let receipt = Receipt {
            odno: notice.order_no.trim().to_string(),
            orig_odno: notice.orig_order_no.trim().to_string(),
            pdno: notice.symbol.trim().to_string(),
            side_code: notice.side_code.trim().to_string(),
            order_qty: notice.order_qty,
            refused,
            accept_code: notice.accept_code.trim().to_string(),
            received_at_ns: stamped.received_at_ns,
        };
        // A cancel in flight: the confirmation or refusal names the cancel
        // order's own number.
        let cancel = self
            .cancels
            .iter_mut()
            .find(|(_, episode)| odno_key(&episode.cancel_odno) == odno_key(&receipt.odno));
        if let Some((_, episode)) = cancel {
            if refused {
                episode.events.push(OrderEvent::CancelRejected);
            } else if receipt.accept_code == CANCEL_CONFIRMED_ACPT
                && let Some(qty) = receipt.order_qty.and_then(|q| i64::try_from(q).ok())
                && let Ok(cancelled_qty) = Qty::new(qty, 0)
            {
                episode.events.push(OrderEvent::CancelAck { cancelled_qty });
            }
        } else if refused {
            // A refusal of an order the broker had answered for: the order is
            // dead at the broker.
            let key = (
                self.trade_date(stamped.received_at_ns),
                odno_key(&receipt.odno),
            );
            if let Some(order) = self.orders.get(&key) {
                poll.refusals.push((
                    order.intent_id.clone(),
                    OrderEvent::Rejected {
                        reason: format!(
                            "{{\"venue\":\"KIS_PAPER\",\"class\":\"PERMANENT_REJECT\",\
                             \"refusal\":\"NOTICE_REFUSED\",\"code\":{:?}}}",
                            notice.refused_code.trim()
                        ),
                    },
                ));
            }
        }
        self.receipts.push(receipt);
        if self.receipts.len() > MAX_EVIDENCE {
            self.receipts.remove(0);
        }
    }

    /// Whether the broker takes orders from this venue now: not after it said
    /// the paper account cannot trade, not while its token is refused (until a
    /// newer account answer shows the venue reaching the broker again).
    pub fn order_capability(&self) -> Result<(), String> {
        self.io.order_capable()?;
        if self.account_expired {
            return Err("the paper account cannot take orders (40910000)".to_string());
        }
        if let Some(failed) = self.auth_failed_at_ns {
            let recovered = self
                .io
                .account_cache()
                .balance
                .is_some_and(|balance| balance.at_ns > failed);
            if !recovered {
                return Err("the broker refused the access token".to_string());
            }
        }
        Ok(())
    }

    /// The account's spendable cash for preflight: the buying-power answer,
    /// less what working BUYs sent after it hold (the broker's figure may not
    /// count them yet), and the account truth — `HEALTHY` only while the
    /// broker reads are fresh (FIX-1025 D2), so stale reads refuse new risk at
    /// check 2 (`BROKER_READ_STALE`) and every sell still passes.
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
            )?
            .normalize_to(scale)?;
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
            field: "kis_paper_venue.account".to_string(),
            reason: deny.to_string(),
        })?
        .with_lot_revisions(lots);
        Ok(AccountObservation::new(
            snapshot,
            account_truth(&observation, now_ns),
        ))
    }

    /// What the account can spend, for the runner (`Wire::BrokerCash`) and
    /// for preflight: the buying-power answer (KR `VTTC8908R`
    /// `ord_psbl_cash`, US `VTTS3007R` `ord_psbl_frcr_amt`), the deposit (KR
    /// the balance's `dnca_tot_amt`, US the present balance's USD
    /// `frcr_dncl_amt_2`), the broker's 총평가금액 beside a fresh balance (KR
    /// `tot_evlu_amt`; none read for US), the age and validity. A figure is read exactly at
    /// the account's money scale or not at all. An answer received after
    /// `now_ns` is not used yet; a missing answer is `MISSING` with no figure,
    /// never a zero.
    pub fn cash_observation(&self, now_ns: i64) -> BrokerCashObservation {
        let cache = self.io.account_cache_at(now_ns);
        let scale = self.config.money_scale;
        let market = self.paper_market();
        let money = |value: KisDecimal| {
            value
                .units_at(scale)
                .and_then(|raw| Money::new(raw, scale).ok())
                .filter(|money| money.raw() >= 0)
        };
        let deposit = match market {
            PaperMarket::Kr => cache
                .balance
                .as_ref()
                .filter(|balance| balance.at_ns <= now_ns)
                .and_then(|balance| balance.value.summary.as_ref())
                .and_then(|summary| summary.dnca_tot_amt),
            PaperMarket::Us => cache
                .us_present_balance
                .as_ref()
                .filter(|present| present.at_ns <= now_ns)
                .and_then(|present| present.value.usd_deposit()),
        }
        .and_then(money);
        // A KR balance summary figure at the account's money scale (US: no summary).
        let summary_figure =
            |pick: fn(&stock_broker_kis::inquiry::BalanceSummary) -> Option<KisDecimal>| {
                match market {
                    PaperMarket::Kr => cache
                        .balance
                        .as_ref()
                        .and_then(|balance| balance.value.summary.as_ref())
                        .and_then(pick)
                        .and_then(money),
                    PaperMarket::Us => None,
                }
            };
        let us_day = match market {
            PaperMarket::Kr => None,
            PaperMarket::Us => self.us_day_amounts(&cache, now_ns),
        };
        // The cash today's working US buys hold (KR states 총평가금액 itself).
        let us_unfilled_buys = match market {
            PaperMarket::Kr => None,
            PaperMarket::Us => self.us_unfilled_buys(&cache, now_ns),
        };
        // An unsettled session's cash 주문가능현금 does not count yet (정민님 2026-11-04, US 10-30).
        let us_unsettled = match market {
            PaperMarket::Kr => None,
            PaperMarket::Us => self.us_unsettled_cash(&cache, now_ns),
        };
        // FIX-1025 A10: the broker's own fill count of each of execd's orders in today's
        // newest orders read — what the runtime confirms its ledger by before a holding row
        // is a lot's book (`DurableExecution::instruments_unsettled_since`). A row of an order
        // execd did not send, or one that does not parse, is not listed.
        let orders_read = cache
            .today_orders
            .as_ref()
            .filter(|orders| {
                orders.at_ns <= now_ns && orders.value.0 == self.trade_date(orders.at_ns)
            })
            .map(|orders| crate::execution::BrokerOrdersRead {
                as_of_ns: orders.at_ns,
                filled: orders
                    .value
                    .1
                    .rows
                    .iter()
                    .filter_map(|row| CcldOrder::of_market(self.config.market, row))
                    .filter_map(|row| {
                        let order = self
                            .orders
                            .get(&(orders.value.0.clone(), row.odno_key.clone()))?;
                        Some(crate::execution::BrokerOrderFilled {
                            intent_id: order.intent_id.clone(),
                            instrument_id: order.instrument.as_str().to_string(),
                            filled_qty: i64::try_from(row.tot_ccld_qty).ok()?,
                        })
                    })
                    .collect(),
            });
        // FIX-1025 A10: each declared instrument's product code, for the rows below to
        // name their instrument by; one code of two instruments names neither.
        let mut by_product: BTreeMap<String, Option<String>> = BTreeMap::new();
        for instrument in self.symbols.keys() {
            let Ok(id) = InstrumentId::new(instrument.clone()) else {
                continue;
            };
            let Ok(product) = self.product(&id) else {
                continue;
            };
            by_product
                .entry(product)
                .and_modify(|named| *named = None)
                .or_insert_with(|| Some(instrument.clone()));
        }
        // The holdings the same balance answer states, only while it is fresh:
        // a count of rows holding a positive quantity, `None` when a row's
        // quantity is unreadable (never counted as none held).
        let balance = cache
            .balance
            .as_ref()
            .filter(|balance| {
                balance.at_ns <= now_ns
                    && now_ns.saturating_sub(balance.at_ns) <= self.config.cash_max_age_ns
            })
            .map(|balance| BrokerBalanceFacts {
                source_tr: market.balance_tr().to_string(),
                as_of_ns: balance.at_ns,
                held_instruments: balance.value.holdings.iter().try_fold(0_u32, |held, row| {
                    match row.hldg_qty {
                        Some(0) => Some(held),
                        Some(_) => held.checked_add(1),
                        None => None,
                    }
                }),
                // KR `VTTC8434R` `output2[0]`: 총평가금액 `tot_evlu_amt`, 금일제비용
                // `thdt_tlex_amt`, 금일매수/매도금액 `thdt_buy_amt`/`thdt_sll_amt`. The US
                // balance (`VTTS3012R`) states no total; the present balance's account block
                // (`VTRP6504R` `output3`) does, in a currency its official example does not
                // name (`[U]`, `inquiry::UsAccountTotals`) — carried verbatim in
                // `account_totals`, never read as a dollar total. US bought/sold amounts are
                // today's order rows' (`KisPaperVenue::us_day_amounts`).
                total_eval: summary_figure(|summary| summary.tot_evlu_amt),
                fees_today: summary_figure(|summary| summary.thdt_tlex_amt),
                buy_amount_today: match market {
                    PaperMarket::Kr => summary_figure(|summary| summary.thdt_buy_amt),
                    PaperMarket::Us => us_day.map(|(bought, _)| bought),
                },
                sell_amount_today: match market {
                    PaperMarket::Kr => summary_figure(|summary| summary.thdt_sll_amt),
                    PaperMarket::Us => us_day.map(|(_, sold)| sold),
                },
                unfilled_buy_amount: us_unfilled_buys,
                unsettled_cash: us_unsettled,
                account_totals: match market {
                    PaperMarket::Kr => std::collections::BTreeMap::new(),
                    PaperMarket::Us => cache
                        .us_present_balance
                        .as_ref()
                        .filter(|present| {
                            present.at_ns <= now_ns
                                && now_ns.saturating_sub(present.at_ns)
                                    <= self.config.cash_max_age_ns
                        })
                        .and_then(|present| present.value.totals.as_ref())
                        .map(|totals| {
                            totals
                                .stated()
                                .into_iter()
                                .map(|(name, value)| (name.to_string(), value))
                                .collect()
                        })
                        .unwrap_or_default(),
                },
                holdings: balance
                    .value
                    .holdings
                    .iter()
                    .filter(|row| row.hldg_qty != Some(0))
                    .map(|row| crate::execution::BrokerHoldingFacts {
                        symbol: row.pdno.clone(),
                        instrument_id: by_product.get(row.pdno.trim()).cloned().flatten(),
                        qty: row.hldg_qty,
                        orderable_qty: row.ord_psbl_qty,
                        avg_price: row.pchs_avg_pric.map(|v| v.to_string()),
                        price: row.prpr.map(|v| v.to_string()),
                        purchase_amount: row.pchs_amt.map(|v| v.to_string()),
                        eval_amount: row.evlu_amt.map(|v| v.to_string()),
                        pnl: row.evlu_pfls_amt.map(|v| v.to_string()),
                        pnl_rate_pct: row.evlu_pfls_rt.map(|v| v.to_string()),
                    })
                    .collect(),
                // A fill at or after the answer: its rows may not count it (a send alone
                // moves no holding, lead 2026-10-25).
                active_after: self
                    .fill_activity
                    .iter()
                    .filter(|(_, at)| **at >= balance.at_ns)
                    .map(|(instrument, _)| instrument.clone())
                    .collect(),
                orders_read,
            });
        // (when it arrived, the orderable figure, its field's name)
        let power: Option<(i64, Option<KisDecimal>, &str)> = match market {
            PaperMarket::Kr => cache
                .buying_power
                .as_ref()
                .map(|power| (power.at_ns, power.value.ord_psbl_cash, "ord_psbl_cash")),
            PaperMarket::Us => cache.us_buying_power.as_ref().map(|power| {
                (
                    power.at_ns,
                    power.value.ord_psbl_frcr_amt,
                    "ord_psbl_frcr_amt",
                )
            }),
        }
        .filter(|(at_ns, _, _)| *at_ns <= now_ns);
        let (orderable, as_of, mut quality, mut reason) = match power {
            None => (
                None,
                None,
                Quality::Missing,
                Some("no buying-power answer yet".to_string()),
            ),
            Some((at_ns, figure, field)) => match figure.and_then(money) {
                None => (
                    None,
                    Some(at_ns),
                    Quality::Missing,
                    Some(format!("{field} absent or unreadable")),
                ),
                Some(cash) if now_ns.saturating_sub(at_ns) > self.config.cash_max_age_ns => (
                    Some(cash),
                    Some(at_ns),
                    Quality::Stale,
                    Some("the buying-power answer is older than the venue's tolerance".to_string()),
                ),
                Some(cash) => (Some(cash), Some(at_ns), Quality::Healthy, None),
            },
        };
        // KIS 모의 해외 funds the account as orderable USD with a USD deposit of zero (probe
        // 2026-10-22: frcr_dncl_amt_2 0, ord_psbl_frcr_amt 100,000.00 with nothing held), so the
        // deposit a US account opens on is that orderable figure while nothing is held.
        let deposit = match (market, deposit) {
            (PaperMarket::Us, deposit) if deposit.is_none_or(|cash| cash.raw() == 0) => {
                let unheld = balance
                    .as_ref()
                    .is_some_and(|facts| facts.held_instruments == Some(0));
                if unheld {
                    orderable.or(deposit)
                } else {
                    deposit
                }
            }
            (_, deposit) => deposit,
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
            venue: PaperVenue::KisPaper.code().to_string(),
            orderable_cash: orderable,
            deposit,
            as_of_ns: as_of,
            observed_at_ns: now_ns,
            valid_until_ns,
            source_tr: market.buying_power_tr().to_string(),
            quality,
            daily_new_risk_sent: None,
            reason,
            balance,
            reads: Some(self.read_status(&cache)),
        }
    }

    /// The account's two broker reads as of the cache `cache` was read at
    /// (FIX-1025 A5): the balance, and today's order rows of the market's
    /// date — rows of another date are no open-orders read of today.
    fn read_status(&self, cache: &AccountCache) -> crate::execution::BrokerReadStatus {
        let today = |at_ns: i64| self.trade_date(at_ns);
        let orders_at_ns = cache
            .today_orders
            .as_ref()
            .filter(|orders| orders.value.0 == today(orders.at_ns))
            .map(|orders| orders.at_ns);
        crate::execution::BrokerReadStatus::new(
            cache.balance.as_ref().map(|balance| balance.at_ns),
            orders_at_ns,
            cache.balance_failed.is_none() && cache.orders_failed.is_none(),
            self.config.cash_max_age_ns,
        )
    }

    /// The day's bought and sold amounts of the US account as of `now_ns`:
    /// the sums of today's order rows' `ft_ccld_amt3` (`VTTS3035R`, 체결금액)
    /// by side (`sll_buy_dvsn_cd` `02` buy, `01` sell), at the account's money
    /// scale. `None` without today's rows, or when a filled row's amount is
    /// unreadable — never a partial sum.
    fn us_day_amounts(&self, cache: &AccountCache, now_ns: i64) -> Option<(Money, Money)> {
        let orders = cache.today_orders.as_ref()?;
        if orders.value.0 != self.trade_date(now_ns) {
            return None;
        }
        let scale = self.config.money_scale;
        let (mut bought, mut sold) = (0_i64, 0_i64);
        for row in &orders.value.1.rows {
            let field = |name: &str| row.fields.get(name).map(|value| value.trim());
            let filled = field("ft_ccld_qty")
                .and_then(stock_broker_kis::value::parse_count)
                .unwrap_or(0);
            if filled == 0 {
                continue;
            }
            let amount = field("ft_ccld_amt3")
                .and_then(KisDecimal::parse)
                .and_then(|value| value.units_at(scale))
                .filter(|raw| *raw >= 0)?;
            match field("sll_buy_dvsn_cd") {
                Some("02") => bought = bought.checked_add(amount)?,
                Some("01") => sold = sold.checked_add(amount)?,
                _ => return None,
            }
        }
        Some((
            Money::new(bought, scale).ok()?,
            Money::new(sold, scale).ok()?,
        ))
    }

    /// The cash the US account's working buys hold out of 주문가능현금 as of `now_ns`
    /// ([`BrokerBalanceFacts::unfilled_buy_amount`]), at the account's money scale.
    ///
    /// No working buy in today's order rows (`VTTS3035R`): zero — 주문가능현금 is then the
    /// account's cash. A buy row works while it is a buy (`sll_buy_dvsn_cd` 02), not refused,
    /// not a cancel request, has an open quantity, and is not one of execd's orders execd's own
    /// book has sealed ([`KisPaperVenue::note_execd_states`] — the paper rows keep a `DAY` buy's
    /// open quantity after it expired, 2026-10-28 IBM).
    ///
    /// With working buys, what KIS 모의 해외 holds for them is not their 미체결수량 × 주문단가:
    /// it held more than that on 10-28 04:21 KST and less on 10-29 (seven buys of $7,390.58,
    /// about $2,725 taken out of 주문가능현금; GLBE $2,738.96 sent 22:34 KST moved it not at all —
    /// the desk's US total counted ~$4,650 twice, 정민님 "왜 총 시드가 늘어나냐"). So the hold is
    /// the account's cash by the day's flows less 주문가능현금: the cash at the start of the
    /// trade date ([`KisPaperVenue::note_day_open_cash`]) + today's sold − today's bought
    /// (`ft_ccld_amt3`, [`KisPaperVenue::us_day_amounts`]) − their fees by the account's fee
    /// schedule (`[U]` — KIS states no US paper fee; its schedule is the honest prior), never
    /// below zero (the schedule may charge a little more than KIS does). `None` without today's
    /// read, without the date's opening cash (execd started after the date's first order), or
    /// when a figure it needs is unreadable — never a partial sum.
    fn us_unfilled_buys(&self, cache: &AccountCache, now_ns: i64) -> Option<Money> {
        let orders = cache.today_orders.as_ref()?;
        let today = self.trade_date(now_ns);
        if orders.value.0 != today {
            return None;
        }
        let scale = self.config.money_scale;
        let mut working = false;
        for row in &orders.value.1.rows {
            let field = |name: &str| row.fields.get(name).map(|value| value.trim());
            // A refused order or a cancel request row holds no cash (`rjct_rson`,
            // `rvse_cncl_dvsn` 02 — `[U]` portal names).
            if field("sll_buy_dvsn_cd") != Some("02")
                || field("rjct_rson").is_some_and(|why| !why.is_empty())
                || field("rvse_cncl_dvsn") == Some("02")
            {
                continue;
            }
            // An order execd's book has sealed holds no cash.
            if field("odno").is_some_and(|odno| {
                self.execd_terminal
                    .contains(&(orders.value.0.clone(), odno_key(odno)))
            }) {
                continue;
            }
            if field("nccs_qty").and_then(stock_broker_kis::value::parse_count)? > 0 {
                working = true;
            }
        }
        if !working {
            return Money::new(0, scale).ok();
        }
        let cash = self.us_flow_cash(cache, now_ns)?;
        let orderable = self.us_orderable_raw(cache, now_ns)?;
        Money::new(cash.checked_sub(orderable)?.max(0), scale).ok()
    }

    /// The US account's cash by the day's flows as of `now_ns`, raw at the account's money scale:
    /// the cash at the start of the trade date ([`KisPaperVenue::note_day_open_cash`]) + today's
    /// sold − today's bought (`ft_ccld_amt3`, [`KisPaperVenue::us_day_amounts`]) − their fees by
    /// the account's fee schedule (`[U]` — KIS states no US paper fee; its schedule is the honest
    /// prior). `None` without today's read, without the date's opening cash (execd started after
    /// the date's first order), or when a figure it needs is unreadable — never a partial sum.
    fn us_flow_cash(&self, cache: &AccountCache, now_ns: i64) -> Option<i64> {
        let orders = cache.today_orders.as_ref()?;
        let today = self.trade_date(now_ns);
        if orders.value.0 != today {
            return None;
        }
        let scale = self.config.money_scale;
        let open = self
            .day_cash
            .get(&today)
            .filter(|day| day.scale == scale)?
            .open_raw;
        let (bought, sold) = self.us_day_amounts(cache, now_ns)?;
        let mut fees = 0_i64;
        for row in &orders.value.1.rows {
            let field = |name: &str| row.fields.get(name).map(|value| value.trim());
            let filled = field("ft_ccld_qty")
                .and_then(stock_broker_kis::value::parse_count)
                .unwrap_or(0);
            if filled == 0 {
                continue;
            }
            let side = match field("sll_buy_dvsn_cd") {
                Some("02") => Side::Buy,
                Some("01") => Side::Sell,
                _ => return None,
            };
            let price = field("ft_ccld_unpr3")
                .and_then(KisDecimal::parse)
                .and_then(|value| average_price(MarketId::Us, value, side))?;
            let qty = Qty::new(i64::try_from(filled).ok()?, 0).ok()?;
            let fee = self.config.costs.fill_fee(side, price, qty, scale).ok()?;
            fees = fees.checked_add(fee.raw())?;
        }
        open.checked_add(sold.raw())?
            .checked_sub(bought.raw())?
            .checked_sub(fees)
    }

    /// The US buying-power answer's 주문가능현금 (`VTTS3007R` `ord_psbl_frcr_amt`) received by
    /// `now_ns`, raw at the account's money scale; `None` without one or unreadable.
    fn us_orderable_raw(&self, cache: &AccountCache, now_ns: i64) -> Option<i64> {
        cache
            .us_buying_power
            .as_ref()
            .filter(|power| power.at_ns <= now_ns)
            .and_then(|power| power.value.ord_psbl_frcr_amt)
            .and_then(|value| value.units_at(self.config.money_scale))
    }

    /// The cash an unsettled US session's flows put in the account that 주문가능현금 does not
    /// count yet, as of `now_ns` ([`BrokerBalanceFacts::unsettled_cash`]), at the account's money
    /// scale.
    ///
    /// KIS 모의 해외 settles a session in its weekday-morning KST batch; until then 주문가능현금
    /// leaves out part of the session's flows — sales' proceeds, what expired and cancelled buys
    /// held. Weekday mornings the batch runs before the session row is read; Saturday it does not
    /// (정민님 2026-11-04: 주문가능현금 30,018.19 from Friday 10-30's close through Saturday
    /// 07:50 KST — the desk's curve dipped 7.4 % — and 36,980.09 after Monday's 07:28 batch).
    /// So for the sessions whose settle floor (`composition::us_settle_floor_ns` of the trade
    /// date's 16:00 ET) is still ahead — the earliest of them opened on settled cash — the figure
    /// is the account's cash by their flows ([`DayCash`]: the earliest's opening 주문가능현금 + each
    /// one's flows; today's as now read, [`KisPaperVenue::us_flow_cash`]) less 주문가능현금 and
    /// what working buys hold ([`KisPaperVenue::us_unfilled_buys`] — it takes the gap while buys
    /// work), never below zero (a broker figure above the flows stays the broker's). Zero with
    /// no such session: the broker's figures are settled. Its flows are the fee schedule's
    /// estimate, not KIS's settlement (Monday's batch credited $333.84 less than 10-30's flows
    /// and Tuesday's $822.20 more than 11-02's) — a live figure marked provisional, never a
    /// session row's (the row is read past the floor). `None` when today's rows exist while
    /// today has no opening cash on record (execd started after the date's first order, and no
    /// kept file had it), or when a figure is unreadable — never a partial sum.
    fn us_unsettled_cash(&self, cache: &AccountCache, now_ns: i64) -> Option<Money> {
        let scale = self.config.money_scale;
        let today = self.trade_date(now_ns);
        let today_rows = cache
            .today_orders
            .as_ref()
            .is_some_and(|orders| orders.value.0 == today && !orders.value.1.rows.is_empty());
        if today_rows && !self.day_cash.contains_key(&today) {
            return None;
        }
        let pending: Vec<&DayCash> = self
            .day_cash
            .values()
            .filter(|day| day.scale == scale)
            .filter(|day| {
                market_instant(MarketId::Us, &day.trade_date, "160000")
                    .and_then(crate::composition::us_settle_floor_ns)
                    .is_some_and(|floor| floor > now_ns)
            })
            .collect();
        let Some(first) = pending.first() else {
            return Money::new(0, scale).ok();
        };
        let mut cash = first.open_raw;
        for day in &pending {
            let flow = if day.trade_date == today {
                self.us_flow_cash(cache, now_ns)?
            } else {
                day.flow_raw
            };
            cash = cash.checked_add(flow.checked_sub(day.open_raw)?)?;
        }
        let orderable = self.us_orderable_raw(cache, now_ns)?;
        let held = self.us_unfilled_buys(cache, now_ns)?;
        let gap = cash.checked_sub(orderable)?.checked_sub(held.raw())?;
        Money::new(gap.max(0), scale).ok()
    }

    /// Whether `observation` is worth a frame to the runner: another quality
    /// or another figure than the last one published (the orderable cash, the
    /// cash working US buys hold or an unsettled session's cash not yet orderable —
    /// the account's US total adds both — or
    /// what the balance says is held — the runner opens a paper ledger only
    /// once it is known none is), or the last one half
    /// way to the end of its validity — a heartbeat, so the runner's copy
    /// never lapses while the broker keeps saying the same thing. A refresh
    /// that only restates the figure is not sent: the account refreshes every
    /// few seconds, and a frame per refresh would be a durable outbox row and
    /// two receipts each, all day.
    pub fn cash_due(&self, observation: &BrokerCashObservation) -> bool {
        match &self.published {
            None => true,
            Some(published) => {
                let reads_ok = |cash: &BrokerCashObservation| cash.reads.map(|reads| reads.ok);
                // The runner's copy of the reads must not lapse while they are
                // fresh here: sent again once half its freshness is spent.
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
                let unfilled = |cash: &BrokerCashObservation| {
                    cash.balance
                        .as_ref()
                        .and_then(|balance| balance.unfilled_buy_amount)
                };
                let unsettled = |cash: &BrokerCashObservation| {
                    cash.balance
                        .as_ref()
                        .and_then(|balance| balance.unsettled_cash)
                };
                published.quality != observation.quality
                    || published.orderable_cash != observation.orderable_cash
                    || unfilled(published) != unfilled(observation)
                    || unsettled(published) != unsettled(observation)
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

    /// Broker truth for one pair, from the cached balance, when it can be
    /// stated: no order of the pair works at the broker (`book`: execd's
    /// orders of the account), and the balance answer is fresh and newer than
    /// the pair's last send or fill and still inside `valid_for_ns` — otherwise
    /// `None`, and the pair's truth
    /// waits (an entry on it is refused meanwhile, a protective exit is not).
    /// The listing names no order (scope `OPEN_ORDERS`): sealed orders are
    /// expected absent, and their fills must add up to the held quantity.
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
        let cache = self.io.account_cache_at(now_ns);
        let balance = cache.balance.filter(|balance| balance.at_ns <= now_ns)?;
        // A balance older than the observation's own window is expired at birth:
        // `reconcile_execution` judges it unmatched with no cause and the pair is no
        // longer due (US-PAPER-1 WM 2026-10-27 02:40: balance 02:40:01, valid until
        // 02:40:16, judged 02:40:20 — 636 findings over 122 pairs left open since
        // 10-23, every one expected 0 and shown 0). The pair waits for a fresh one.
        if now_ns.saturating_sub(balance.at_ns) > self.config.cash_max_age_ns
            || balance.at_ns.saturating_add(valid_for_ns) < now_ns
            || self
                .activity
                .get(instrument.as_str())
                .is_some_and(|at| *at >= balance.at_ns)
        {
            return None;
        }
        let product = self.product(instrument).ok()?;
        let held = balance
            .value
            .holdings
            .iter()
            .filter(|holding| holding.pdno.trim() == product)
            .map(|holding| holding.hldg_qty)
            .try_fold(0_u64, |total, qty| total.checked_add(qty?))?;
        let held = Qty::new(i64::try_from(held).ok()?, 0).ok()?;
        Some(ReconcileObservation {
            observation_id: String::new(),
            account_id: self.config.account_id.clone(),
            instrument_id: instrument.clone(),
            observed_at_ns: balance.at_ns,
            valid_until_ns: balance.at_ns.saturating_add(valid_for_ns),
            position_qty: Some(held),
            orders: Vec::new(),
            scope: ObservationScope::OpenOrders,
        })
    }

    /// What the broker's evidence says about one send whose fate execd does
    /// not know (`BrokerAttempt` `UNKNOWN`, or an accepted one a restart left
    /// in `UNKNOWN_RECOVERY`), for `order` as execd holds it.
    ///
    /// * An order with a known broker id: its daily-order row
    ///   ([`KisPaperVenue::check_working`]'s rule — a row received after the
    ///   question arose, the cumulative never behind the record, a `DAY`
    ///   order past its date expired).
    /// * The send's own late answer names it exactly.
    /// * Otherwise receipt notices and daily-order rows of the same product,
    ///   side and quantity, stamped inside the attempt's window
    ///   ([`UNKNOWN_MATCH_WINDOW_NS`]) and not already another intent's, are
    ///   candidates: exactly one resolves it; several are an operator's.
    /// * None: not grounds to send again (`IN-0024`) — the evidence may be
    ///   late, so it waits, and past
    ///   [`KisPaperVenueConfig::unknown_escalate_after_ns`] (counted from the
    ///   later of the attempt and the instant the question arose) it is
    ///   handed to an operator.
    ///
    /// A resolution names the order as the broker accepted it (`ACK`, nothing
    /// filled) when the notice channel was continuous across the whole attempt
    /// — its fill notices then follow as ordinary fills
    /// ([`KisPaperVenue::bind`]); otherwise only a daily-order row's cumulative
    /// may name what filled, with no fill identity.
    ///
    /// The question is the order at its revision: a held fill moves the
    /// record on, and only a row received after that may answer it — so an
    /// answer from before never restates the order again (the cache is asked
    /// again every [`DAILY_CCLD_REFRESH_NS`] while it stands).
    ///
    /// SB-48 3(b) (lead 46 2026-10-13): an order with a known broker id whose
    /// row has not come is also read against the broker's balance and
    /// execd's book of the pair (`holding`, [`KisPaperVenue::balance_verdict`]):
    /// a balance that proves nothing moved unheard resolves it; once a daily-
    /// order answer newer than the question lacks its row and the balance
    /// cannot prove what it became, it is an operator's at once
    /// ([`BALANCE_UNPROVEN`]) — never sent again (`IN-0024`).
    pub fn match_unknown(
        &mut self,
        attempt: &BrokerAttempt,
        order: &BookedOrder,
        holding: Option<&BookHolding>,
        now_ns: i64,
    ) -> UnknownVerdict {
        let intent = &order.handoff.order;
        let need = self.need(intent.intent_id(), order.record.revision(), now_ns);
        let since = need.since_ns.max(attempt.attempt_at_ns);
        let asked_from = need.first_ns.max(attempt.attempt_at_ns);
        // SB-50: an unknown sell holds the lot's exits — an operator's after a
        // minute; a buy keeps the deployment's window.
        let window_ns =
            unknown_escalate_window(intent.side(), self.config.unknown_escalate_after_ns);
        let trade_date = self.trade_date(attempt.attempt_at_ns);

        // A known broker id (an accepted send a restart left unknown, or an
        // order a hold put back here): its own row.
        let known = attempt
            .broker_order_id
            .clone()
            .or_else(|| order.record.order_id().map(|id| id.as_str().to_string()));
        if let Some(known) = known {
            let (no_row, why) = match self.row_verdict(order, &known, since, now_ns) {
                RowVerdict::Resolve(resolution) => return UnknownVerdict::Resolved(resolution),
                RowVerdict::Manual(reason) => {
                    self.escalate(&attempt.intent_id, &reason);
                    return UnknownVerdict::ManualIntervention(reason);
                }
                // An order still unknown always takes the row's answer; a row
                // that agrees cannot happen here, and is waited past.
                RowVerdict::Agrees | RowVerdict::Wait(_) => (
                    false,
                    "no daily-order answer of the accepted order newer than the question yet",
                ),
                RowVerdict::NoRow => (true, "no daily-order row of the accepted order yet"),
            };
            return match self.balance_verdict(order, &known, holding, since, now_ns) {
                BalanceVerdict::Proves(resolution) => UnknownVerdict::Resolved(resolution),
                BalanceVerdict::Unproven(reason) if no_row => {
                    let reason = format!(
                        "{BALANCE_UNPROVEN}: the broker's daily orders do not list the order and \
                         its balance cannot say what it became ({reason}): an operator checks \
                         the broker screen now"
                    );
                    self.escalate(&attempt.intent_id, &reason);
                    UnknownVerdict::ManualIntervention(reason)
                }
                // Not yet an operator's: it waits as before, what the balance said
                // stated with it (the pending reason, the escalation's).
                BalanceVerdict::Unproven(reason) => {
                    let why = format!("{why}; the balance cannot say what it became: {reason}");
                    self.wait_or_escalate(attempt, asked_from, now_ns, window_ns, &why)
                }
                BalanceVerdict::NotEvidence(reason) => {
                    let why = format!("{why}; the balance is no evidence: {reason}");
                    self.wait_or_escalate(attempt, asked_from, now_ns, window_ns, &why)
                }
            };
        }

        self.ask_ccld(&trade_date, now_ns);
        let rows: Vec<CcldOrder> = self
            .rows_after(&trade_date, since, now_ns)
            .unwrap_or_default();
        let notices = self.io.notice_status();
        let continuous = notices
            .continuous_since_ns
            .is_some_and(|since| since <= attempt.attempt_at_ns.saturating_sub(MATCH_SKEW_NS));

        // The send's own late answer.
        if let Some(answer) = self.late.get(intent.intent_id()).cloned() {
            return match answer {
                Ok(OrderOutcome::Accepted { odno, org_no, .. }) => {
                    let id = broker_order_id(&trade_date, &odno);
                    self.resolution_for(
                        &id,
                        &odno,
                        org_no,
                        continuous,
                        &rows,
                        order,
                        now_ns,
                        "the send's own late answer",
                    )
                }
                Ok(
                    OrderOutcome::Rejected { .. }
                    | OrderOutcome::RateLimited { .. }
                    | OrderOutcome::AuthFailed { .. }
                    | OrderOutcome::AccountExpired { .. },
                ) => match Qty::new(0, 0) {
                    // The broker refused the send: no order exists, and none
                    // is named.
                    Ok(zero) => UnknownVerdict::Resolved(BrokerResolution {
                        broker_order_id: None,
                        observed: OrderState::Rejected,
                        cumulative_filled: zero,
                        avg_fill_price: None,
                        cancelled: None,
                        broker_org_no: None,
                        evidence: "the send's own late answer: refused".to_string(),
                    }),
                    Err(_) => UnknownVerdict::Pending("zero quantity".into()),
                },
                Ok(OrderOutcome::AmbiguousSubmit { .. }) | Err(_) => self.wait_or_escalate(
                    attempt,
                    asked_from,
                    now_ns,
                    window_ns,
                    "the late answer was itself ambiguous",
                ),
            };
        }

        let Ok(product) = self.product(intent.instrument_id()) else {
            return UnknownVerdict::ManualIntervention(
                "the order's product code is not declared".to_string(),
            );
        };
        let qty = u64::try_from(intent.qty().raw()).unwrap_or(0);
        let side = side_code(intent.side());
        let from = attempt.attempt_at_ns.saturating_sub(MATCH_SKEW_NS);
        let until = attempt
            .attempt_at_ns
            .saturating_add(UNKNOWN_MATCH_WINDOW_NS);
        let bound: BTreeSet<&String> = self.orders.keys().map(|(_, odno)| odno).collect();
        // ODNO (without zeros) → (ODNO as stated, a receipt refused it).
        let mut candidates: BTreeMap<String, (String, bool)> = BTreeMap::new();
        for receipt in &self.receipts {
            if (receipt.pdno == product || receipt.pdno == format!("A{product}"))
                && receipt.side_code == side
                && receipt.order_qty == Some(qty)
                && receipt.orig_odno.trim_start_matches('0').is_empty()
                && (from..=until).contains(&receipt.received_at_ns)
                && self.trade_date(receipt.received_at_ns) == trade_date
                && !bound.contains(&odno_key(&receipt.odno))
            {
                let entry = candidates
                    .entry(odno_key(&receipt.odno))
                    .or_insert_with(|| (receipt.odno.clone(), false));
                entry.1 |= receipt.refused;
            }
        }
        for row in &rows {
            // A US row's `ord_tmd` is read as New York time (`[U]`): read
            // wrong, no row falls in the window and the send waits for an
            // operator — never a false match.
            if row.pdno == product
                && row.side_code == side
                && row.ord_qty == qty
                && row.orig_odno_key == "0"
                && market_instant(self.config.market, &trade_date, &row.ord_tmd)
                    .is_some_and(|at| (from..=until).contains(&at))
                && !bound.contains(&row.odno_key)
            {
                candidates
                    .entry(row.odno_key.clone())
                    .or_insert_with(|| (row.odno.clone(), false));
            }
        }
        match candidates.len() {
            1 => {
                let Some((odno, refused)) = candidates.into_values().next() else {
                    return UnknownVerdict::Pending("no candidate".into());
                };
                let id = broker_order_id(&trade_date, &odno);
                if refused {
                    // The broker named the order and refused it.
                    return match (OrderId::new(id), Qty::new(0, 0)) {
                        (Ok(id), Ok(zero)) => UnknownVerdict::Resolved(BrokerResolution {
                            broker_order_id: Some(id),
                            observed: OrderState::Rejected,
                            cumulative_filled: zero,
                            avg_fill_price: None,
                            cancelled: None,
                            broker_org_no: None,
                            evidence: "a unique receipt match: the broker refused the order"
                                .to_string(),
                        }),
                        _ => UnknownVerdict::ManualIntervention("an unusable ODNO".into()),
                    };
                }
                self.resolution_for(
                    &id,
                    &odno,
                    None,
                    continuous,
                    &rows,
                    order,
                    now_ns,
                    "a unique receipt/daily-order match",
                )
            }
            0 => self.wait_or_escalate(
                attempt,
                asked_from,
                now_ns,
                window_ns,
                "no broker order matches the send yet (not grounds to send again)",
            ),
            many => {
                let reason = format!("{many} broker orders match the send: an operator decides");
                self.escalate(intent.intent_id(), &reason);
                UnknownVerdict::ManualIntervention(reason)
            }
        }
    }

    /// SB-48 3(b) (lead 46 2026-10-13): what the broker's balance
    /// (`VTTC8434R`) proves of `order` — a paper order a restart left in
    /// `UNKNOWN_RECOVERY` under the broker id `broker_id`, whose daily-order
    /// row has not come (paper has not been seen to return one, 6ed5d3c48) —
    /// against execd's own book of the pair (`holding`).
    ///
    /// The balance is evidence only when it was answered after the question
    /// (`since_ns`) and within [`KisPaperVenueConfig::cash_max_age_ns`], the
    /// notice channel was continuous from before it (a fill after it comes as
    /// a notice), nothing was sent or filled on the instrument since it, no
    /// fill of the order waits deferred, the order is the pair's only one
    /// working at the broker, and execd's book states the holding (its share
    /// actions placed). It proves one thing: whether a share moved unheard.
    ///
    /// * None moved — the order is as execd last knew it: past its trade
    ///   date its remainder expired (`CANCELLED`, the fills kept); with a
    ///   cancel sent and unanswered on its own date, unknown — the balance
    ///   cannot tell a cancel that landed from one that did not; otherwise
    ///   still working (`ACK` / `PARTIAL` at the cumulative execd holds).
    /// * Shares moved — the balance does not state their price — or the
    ///   holding contradicts the book: unknown.
    fn balance_verdict(
        &self,
        order: &BookedOrder,
        broker_id: &str,
        holding: Option<&BookHolding>,
        since_ns: i64,
        now_ns: i64,
    ) -> BalanceVerdict {
        let not = |why: &str| BalanceVerdict::NotEvidence(why.to_string());
        let intent = order.handoff.order.intent_id().to_string();
        let Some(holding) = holding else {
            return not("execd's book of the pair was not read");
        };
        let Some(expected) = holding.qty else {
            return not("a share action of the pair cannot be placed or read");
        };
        if holding.working.as_slice() != std::slice::from_ref(&intent) {
            return BalanceVerdict::NotEvidence(format!(
                "{} orders of the pair work at the broker",
                holding.working.len()
            ));
        }
        if self
            .deferred
            .get(&intent)
            .is_some_and(|fills| !fills.is_empty())
        {
            return not("fill notices of the order wait for its naming");
        }
        let cache = self.io.account_cache_at(now_ns);
        let Some(balance) = cache
            .balance
            .filter(|balance| balance.at_ns > since_ns && balance.at_ns <= now_ns)
        else {
            return not("no balance answer newer than the question");
        };
        if now_ns.saturating_sub(balance.at_ns) > self.config.cash_max_age_ns {
            return not("the balance answer is past its age");
        }
        if !self
            .io
            .notice_status()
            .continuous_since_ns
            .is_some_and(|since| since <= balance.at_ns)
        {
            return not("the notice channel was not continuous from before the balance");
        }
        let instrument = order.handoff.order.instrument_id();
        if self
            .activity
            .get(instrument.as_str())
            .is_some_and(|at| *at >= balance.at_ns)
        {
            return not("the instrument moved after the balance");
        }
        let Ok(product) = self.product(instrument) else {
            return not("the order's product code is not declared");
        };
        let Some(held) = balance
            .value
            .holdings
            .iter()
            .filter(|row| row.pdno.trim() == product)
            .map(|row| row.hldg_qty)
            .try_fold(0_u64, |total, qty| total.checked_add(qty?))
            .and_then(|held| i64::try_from(held).ok())
        else {
            return not("a holding row of the instrument without its quantity");
        };
        let at = balance.at_ns;
        if held != expected {
            return BalanceVerdict::Unproven(format!(
                "the balance at {at} holds {held} shares, execd's book {expected}: shares moved \
                 unheard at prices the balance does not state"
            ));
        }
        let record = &order.record;
        let qty = order.handoff.order.qty().raw();
        let filled = record.cumulative_filled().raw();
        let expired = split_broker_order_id(broker_id)
            .and_then(|(date, _)| self.day_end_ns(&date))
            .is_some_and(|end| now_ns >= end);
        let (observed, cancelled, why) = if filled >= qty {
            (OrderState::Filled, Some(0), "filled")
        } else if expired {
            (
                OrderState::Cancelled,
                Some(qty - filled),
                "a DAY order past its trade date: the remainder expired",
            )
        } else if holding.cancel_open {
            return BalanceVerdict::Unproven(format!(
                "the balance at {at} holds the {held} shares execd's book does, and a cancel \
                 sent on the order's own date is unanswered: whether it landed is not in the \
                 balance"
            ));
        } else if filled > 0 {
            (OrderState::Partial, None, "working, part filled")
        } else {
            (OrderState::Ack, None, "working")
        };
        let Ok(id) = OrderId::new(broker_id) else {
            return BalanceVerdict::NotEvidence(format!("{broker_id} is not an order id"));
        };
        let Ok(cancelled) = cancelled.map(|qty| Qty::new(qty, 0)).transpose() else {
            return not("a remainder out of range");
        };
        BalanceVerdict::Proves(BrokerResolution {
            broker_order_id: Some(id),
            observed,
            cumulative_filled: record.cumulative_filled(),
            avg_fill_price: record.avg_fill_price(),
            cancelled,
            broker_org_no: None,
            evidence: format!(
                "the broker's balance ({} at {at}): {held} shares, as execd's book holds — \
                 nothing moved unheard; {why}",
                self.paper_market().balance_tr()
            ),
        })
    }

    /// The average of a **sealed** BUY of this account whose broker row counted its shares
    /// with none its lot could be priced by (`HostService::sealed_without_average`; US-PAPER-1
    /// TNL/KBR/MPC/GFL 2026-10-21, an off-grid `ft_ccld_unpr3` read as none). Asked on every
    /// pass — at boot and after — until it is answered; nothing in the venue's memory decides
    /// whether to ask (`sealed` only dates the question and quiets a repeated reason).
    ///
    /// 1. The order's own daily-order row (`VTTC0081R` `avg_prvs` KR, `VTTS3035R`
    ///    `ft_ccld_unpr3` US — each account's own TR through its own `io`), the average rounded
    ///    against the account ([`average_price`]). The row must count exactly the record's
    ///    shares: fewer is an older answer (asked again), more is a divergence.
    /// 2. Only when the row states none: the broker balance's `pchs_avg_pric` of the
    ///    instrument (`VTTC8434R` KR, `VTTS3012R` US), under SB-48 3(b)'s terms for reading a
    ///    balance against execd's book ([`KisPaperVenue::balance_verdict`]) plus the one that
    ///    makes a holding's average this order's: the balance answered after the question and
    ///    within [`KisPaperVenueConfig::cash_max_age_ns`], nothing sent or filled on the
    ///    instrument since it, no order of the pair working, this order the pair's only one
    ///    with a fill, and the broker holding exactly the shares execd's book and this order
    ///    hold, in one row stating its average. Otherwise `Unpriced` — a cost is never made up.
    ///
    /// The restatement carries the record's own state, broker id, cumulative and cancelled:
    /// only the average is the evidence's. The account's daily-order answer holds one date at
    /// a time: while working orders ask for today's rows, the dates take turns (each asked at
    /// most every [`DAILY_CCLD_REFRESH_NS`], a request already queued not queued twice) — a
    /// sealed order is never made to wait for a session's orders to end.
    pub fn sealed_average(
        &mut self,
        order: &OrderIntent,
        record: &OrderRecord,
        holding: Option<&BookHolding>,
        now_ns: i64,
    ) -> SealedAverage {
        let intent = order.intent_id().to_string();
        let unpriced = SealedAverage::Unpriced;
        if order.account_id() != self.config.account_id {
            return unpriced("the order is another account's".into());
        }
        if !record.state().is_terminal() || order.side() != Side::Buy {
            return unpriced("only a sealed BUY is priced from the broker's answers".into());
        }
        let Some(broker_id) = record.order_id().map(|id| id.as_str().to_string()) else {
            return unpriced("the sealed order has no broker id".into());
        };
        let Some((trade_date, odno)) = split_broker_order_id(&broker_id) else {
            return unpriced(format!("{broker_id} is not a KIS paper order id"));
        };
        let asked_ns = self
            .sealed
            .entry(intent.clone())
            .or_insert((now_ns, None))
            .0;
        let filled = record.cumulative_filled().raw();
        let market = self.paper_market();
        self.ask_ccld(&trade_date, now_ns);
        let Some(rows) = self.rows_after(&trade_date, i64::MIN, now_ns) else {
            return SealedAverage::Waiting(format!(
                "waiting for the broker's daily-order rows of {trade_date}"
            ));
        };
        let row_said = match rows.iter().find(|row| row.odno_key == odno_key(&odno)) {
            Some(row) => {
                let Ok(counted) = i64::try_from(row.tot_ccld_qty) else {
                    return unpriced("the broker's row counts a cumulative out of range".into());
                };
                if counted < filled {
                    return SealedAverage::Waiting(
                        "the broker's row is behind the sealed record: asked again".into(),
                    );
                }
                if counted > filled {
                    return unpriced(format!(
                        "the broker's row ({} {trade_date} ODNO {odno}) counts {counted} shares, \
                         the sealed record {filled}: a divergence an operator reconciles",
                        market.order_rows_tr()
                    ));
                }
                if let Some(average) = row
                    .avg_prvs
                    .and_then(|avg| average_price(self.config.market, avg, Side::Buy))
                {
                    let raw = row.avg_prvs.map(|avg| avg.to_string()).unwrap_or_default();
                    return self.sealed_restatement(
                        &intent,
                        record,
                        average,
                        row.org_no.clone(),
                        format!(
                            "the broker's daily-order row ({} {trade_date} ODNO {odno}): \
                             {filled} filled at an average of {raw}, rounded against the account",
                            market.order_rows_tr()
                        ),
                    );
                }
                format!(
                    "the broker's row ({} {trade_date} ODNO {odno}) states no average",
                    market.order_rows_tr()
                )
            }
            None => format!(
                "the broker's rows of {trade_date} ({}) do not list ODNO {odno}",
                market.order_rows_tr()
            ),
        };
        match self.held_average(order, record, holding, asked_ns, now_ns) {
            Ok((average, evidence)) => self.sealed_restatement(
                &intent,
                record,
                average,
                None,
                format!("{row_said}; {evidence}"),
            ),
            Err(Ok(wait)) => SealedAverage::Waiting(format!("{row_said}; {wait}")),
            Err(Err(why)) => unpriced(format!("{row_said}; {why}")),
        }
    }

    /// Whether the sealed BUYs waiting for an average are due to be listed again: every
    /// [`DAILY_CCLD_REFRESH_NS`] (the first pass at once), the cadence their rows are asked at.
    pub fn sealed_due(&mut self, now_ns: i64) -> bool {
        let due = self
            .sealed_swept
            .is_none_or(|at| now_ns.saturating_sub(at) >= DAILY_CCLD_REFRESH_NS);
        if due {
            self.sealed_swept = Some(now_ns);
        }
        due
    }

    /// Whether `reason` is new for `intent` (said once, then again only when it changes).
    pub fn note_sealed_unpriced(&mut self, intent: &str, reason: &str) -> bool {
        match self.sealed.get_mut(intent) {
            Some((_, said)) if said.as_deref() == Some(reason) => false,
            Some((_, said)) => {
                *said = Some(reason.to_string());
                true
            }
            None => true,
        }
    }

    fn sealed_restatement(
        &mut self,
        intent: &str,
        record: &OrderRecord,
        average: Price,
        org_no: Option<String>,
        evidence: String,
    ) -> SealedAverage {
        self.sealed.remove(intent);
        SealedAverage::Restate(BrokerResolution {
            broker_order_id: record.order_id().cloned(),
            observed: record.state(),
            cumulative_filled: record.cumulative_filled(),
            avg_fill_price: Some(average),
            cancelled: Some(record.cancelled()),
            broker_org_no: org_no,
            evidence,
        })
    }

    /// The balance's `pchs_avg_pric` of `order`'s instrument when it can only be this order's
    /// ([`KisPaperVenue::sealed_average`] 2.): `Ok((average, evidence))`, `Err(Ok(why))` to
    /// wait, `Err(Err(why))` when it is not this order's average.
    fn held_average(
        &self,
        order: &OrderIntent,
        record: &OrderRecord,
        holding: Option<&BookHolding>,
        asked_ns: i64,
        now_ns: i64,
    ) -> Result<(Price, String), Result<String, String>> {
        let wait = |why: &str| Err(Ok(why.to_string()));
        let refuse = |why: String| Err(Err(why));
        let intent = order.intent_id();
        let filled = record.cumulative_filled().raw();
        let Some(holding) = holding else {
            return wait("execd's book of the pair was not read");
        };
        let Some(expected) = holding.qty else {
            return refuse("a share action of the pair cannot be placed or read".into());
        };
        if !holding.working.is_empty() {
            return wait("an order of the pair works at the broker");
        }
        if !matches!(holding.filled.as_slice(), [only] if only == intent) {
            return refuse(format!(
                "{} orders of the pair filled: the holding's average is not this order's alone",
                holding.filled.len()
            ));
        }
        if expected != filled {
            return refuse(format!(
                "execd's book holds {expected} shares of the pair, the order {filled}: the \
                 holding's average is not this order's alone"
            ));
        }
        let cache = self.io.account_cache_at(now_ns);
        let Some(balance) = cache
            .balance
            .filter(|balance| balance.at_ns > asked_ns && balance.at_ns <= now_ns)
        else {
            return wait("no balance answer newer than the question");
        };
        if now_ns.saturating_sub(balance.at_ns) > self.config.cash_max_age_ns {
            return wait("the balance answer is past its age");
        }
        let instrument = order.instrument_id();
        if self
            .activity
            .get(instrument.as_str())
            .is_some_and(|at| *at >= balance.at_ns)
        {
            return wait("the instrument moved after the balance");
        }
        let Ok(product) = self.product(instrument) else {
            return refuse("the order's product code is not declared".into());
        };
        let rows: Vec<_> = balance
            .value
            .holdings
            .iter()
            .filter(|row| row.pdno.trim() == product)
            .collect();
        let at = balance.at_ns;
        let tr = self.paper_market().balance_tr();
        let [row] = rows.as_slice() else {
            return refuse(format!(
                "the balance ({tr} at {at}) has {} rows of the instrument, not one",
                rows.len()
            ));
        };
        let held = row.hldg_qty.and_then(|qty| i64::try_from(qty).ok());
        if held != Some(filled) {
            return refuse(format!(
                "the balance ({tr} at {at}) holds {held:?} shares, the order {filled}: the \
                 holding's average is not this order's alone"
            ));
        }
        let Some(raw) = row.pchs_avg_pric else {
            return refuse(format!(
                "the balance ({tr} at {at}) states no pchs_avg_pric"
            ));
        };
        let Some(average) = average_price(self.config.market, raw, Side::Buy) else {
            return refuse(format!(
                "the balance's pchs_avg_pric ({raw}) is not a price of the market"
            ));
        };
        Ok((
            average,
            format!(
                "the broker's balance ({tr} at {at}): {filled} shares, the pair's only fill, \
                 pchs_avg_pric {raw}, rounded against the account"
            ),
        ))
    }

    fn wait_or_escalate(
        &mut self,
        attempt: &BrokerAttempt,
        asked_from_ns: i64,
        now_ns: i64,
        window_ns: i64,
        why: &str,
    ) -> UnknownVerdict {
        if now_ns.saturating_sub(asked_from_ns) > window_ns {
            let reason = if window_ns < self.config.unknown_escalate_after_ns {
                format!(
                    "{SELL_UNKNOWN_ESCALATED}: {why}; a sell's fate unknown past a minute: an \
                     operator checks the broker screen now"
                )
            } else {
                format!("{why}; past the escalation window: an operator decides")
            };
            self.manual
                .insert(attempt.intent_id.clone(), reason.clone());
            UnknownVerdict::ManualIntervention(reason)
        } else {
            UnknownVerdict::Pending(why.to_string())
        }
    }

    /// The resolution for a uniquely named order `odno`.
    #[allow(clippy::too_many_arguments)]
    fn resolution_for(
        &mut self,
        broker_id: &str,
        odno: &str,
        org_no: Option<String>,
        continuous: bool,
        rows: &[CcldOrder],
        order: &BookedOrder,
        now_ns: i64,
        evidence: &str,
    ) -> UnknownVerdict {
        let Ok(id) = OrderId::new(broker_id) else {
            return UnknownVerdict::ManualIntervention(format!("{broker_id} is not an order id"));
        };
        let row = rows.iter().find(|row| row.odno_key == odno_key(odno));
        let expired = split_broker_order_id(broker_id)
            .and_then(|(date, _)| self.day_end_ns(&date))
            .is_some_and(|end| now_ns >= end);
        if continuous && !expired {
            // Accepted with nothing filled; its fill notices follow (`bind`).
            return UnknownVerdict::Resolved(BrokerResolution {
                broker_order_id: Some(id),
                observed: OrderState::Ack,
                cumulative_filled: match Qty::new(0, 0) {
                    Ok(zero) => zero,
                    Err(_) => return UnknownVerdict::Pending("zero quantity".into()),
                },
                avg_fill_price: None,
                cancelled: None,
                broker_org_no: org_no.or_else(|| row.and_then(|row| row.org_no.clone())),
                evidence: format!("{evidence}; notices continuous since before the send"),
            });
        }
        match row {
            Some(row) => match self.row_resolution(broker_id, row, order, now_ns) {
                Ok(mut resolution) => {
                    resolution.broker_org_no = org_no.or(resolution.broker_org_no);
                    UnknownVerdict::Resolved(resolution)
                }
                Err(reason) => UnknownVerdict::ManualIntervention(reason),
            },
            None => UnknownVerdict::Pending(format!(
                "{evidence}, but the notice channel was not continuous: waiting for the \
                 broker's daily-order row"
            )),
        }
    }

    /// The resolution a daily-order row states: its cumulative, the state it
    /// implies and the cancelled split, with no fill identity.
    ///
    /// * everything filled → `FILLED`;
    /// * a refused quantity (`rjct_qty`, `[U]`) with nothing filled →
    ///   `REJECTED`; with something filled → `CANCELLED`, the remainder dead;
    /// * `cncl_yn = Y` (`[U]`), or a `DAY` order past its trade date (it no
    ///   longer works at the broker, [`KisPaperVenue::day_end_ns`]) → `CANCELLED`, the fills
    ///   kept, the remainder dead;
    /// * otherwise `PARTIAL` or `ACK`, the cancelled split not stated.
    fn row_resolution(
        &self,
        broker_id: &str,
        row: &CcldOrder,
        order: &BookedOrder,
        now_ns: i64,
    ) -> Result<BrokerResolution, String> {
        let qty = order.handoff.order.qty().raw();
        let filled = i64::try_from(row.tot_ccld_qty).map_err(|_| "a cumulative out of range")?;
        if filled > qty {
            return Err("the broker's row fills more than the order".to_string());
        }
        let refused = row.rjct_qty.is_some_and(|refused| refused > 0);
        let expired = split_broker_order_id(broker_id)
            .and_then(|(date, _)| self.day_end_ns(&date))
            .is_some_and(|end| now_ns >= end);
        let dead = qty - filled;
        let (observed, cancelled, why) = if filled == qty {
            (OrderState::Filled, Some(0), "filled")
        } else if refused && filled == 0 {
            (OrderState::Rejected, Some(qty), "refused (rjct_qty)")
        } else if refused {
            (
                OrderState::Cancelled,
                Some(dead),
                "the remainder refused (rjct_qty)",
            )
        } else if row.cncl_yn == "Y" {
            (OrderState::Cancelled, Some(dead), "cancelled (cncl_yn)")
        } else if expired {
            (
                OrderState::Cancelled,
                Some(dead),
                "a DAY order past its trade date: the remainder expired",
            )
        } else if filled > 0 {
            (OrderState::Partial, None, "working, part filled")
        } else {
            (OrderState::Ack, None, "working")
        };
        let id = OrderId::new(broker_id).map_err(|_| format!("{broker_id} is not an order id"))?;
        let filled = Qty::new(filled, 0).map_err(|e| e.to_string())?;
        let cancelled = cancelled
            .map(|qty| Qty::new(qty, 0))
            .transpose()
            .map_err(|e| e.to_string())?;
        Ok(BrokerResolution {
            broker_order_id: Some(id),
            observed,
            cumulative_filled: filled,
            avg_fill_price: row
                .avg_prvs
                .and_then(|avg| average_price(self.config.market, avg, order.handoff.order.side())),
            cancelled,
            broker_org_no: row.org_no.clone(),
            evidence: format!("the broker's daily-order row (cumulative, no fill identity): {why}"),
        })
    }

    /// Keeps a fill of an order execd holds in `UNKNOWN_RECOVERY` until
    /// reconciliation names the order ([`KisPaperVenue::take_deferred`]).
    pub fn defer(&mut self, fill: PaperFill) {
        self.deferred
            .entry(fill.intent_id.clone())
            .or_default()
            .push(fill);
    }

    /// The fills kept for `intent_id` while it was unknown, in arrival order.
    pub fn take_deferred(&mut self, intent_id: &str) -> Vec<PaperFill> {
        self.deferred.remove(intent_id).unwrap_or_default()
    }

    /// Orders handed to an operator, with why.
    pub fn manual_intervention(&self) -> &BTreeMap<String, String> {
        &self.manual
    }

    /// The venue's own readiness (`PaperVenueStatus`).
    pub fn status(&self, now_ns: i64) -> PaperVenueStatus {
        let mut degraded = Vec::new();
        let capability = self.order_capability();
        if let Err(reason) = &capability {
            degraded.push(reason.clone());
        }
        let cash = self.cash_observation(now_ns);
        if cash.quality != Quality::Healthy {
            degraded.push(format!(
                "cash {}: {}",
                cash.quality.code(),
                cash.reason.clone().unwrap_or_default()
            ));
        }
        let truth = account_truth(&cash, now_ns);
        if let Some(why) = cash.reads.and_then(|reads| reads.refusal_at(now_ns)) {
            degraded.push(why);
        }
        degraded.extend(read_trouble(
            &self.io.account_cache_at(now_ns),
            truth,
            now_ns,
        ));
        let notices = self.io.notice_status();
        if let Some(refused) = &notices.refused {
            // KIS refused the notice subscribe (e.g. OPSP0017, a wrong HTS id —
            // paper probe 2026-10-12): said by its code, not as a bare drop.
            degraded.push(format!(
                "{NOTICE_SUBSCRIBE_REFUSED}({}): {} — execution notices not connected",
                refused.value.msg_cd.as_deref().unwrap_or("-"),
                refused.value.msg.as_deref().unwrap_or("-")
            ));
        } else if !notices.connected {
            degraded.push(format!(
                "execution notices not connected{}",
                notices
                    .last_error
                    .as_ref()
                    .map(|error| format!(": {}", error.value))
                    .unwrap_or_default()
            ));
        }
        if let Some(Err(reason)) = &self.universe {
            degraded.push(format!("contest list NOT_READY: {reason}"));
        }
        if self.gap_pending() {
            // Said with the channel's own account of its last break, so the
            // status line (logged on every change) names what broke it — on
            // 2026-10-21 a break while connected said nothing more than this
            // sentence, and the reason was gone by the next reconnect.
            degraded.push(format!(
                "a break in the notice channel ({}): working orders await their daily-order rows",
                notice_break_detail(&notices)
            ));
        }
        // Sends off is the first boot's alone: a broker balance holding
        // anything while they are off is held by nothing that could protect it
        // (an account whose own book held anything was not opened like this —
        // `ShadowExecd::open`). Said for an operator; the stop for a holding
        // account is its kill, which keeps protective exits going.
        if !self.config.authority.submit_enabled()
            && let Some(held) = cash.held_instruments().filter(|held| *held > 0)
        {
            degraded.push(format!(
                "{}: the broker balance holds {held} instrument(s) while order submission is \
                 off ([[paper]] submit = false) — nothing can protect them; stop a holding \
                 account with its kill (stockctl kill), not by turning submission off",
                crate::shadow_config::PAPER_SUBMIT_OFF_WITH_HOLDINGS
            ));
        }
        degraded.extend(self.faults.values().cloned());
        let new_risk_ready = capability.is_ok()
            && cash.quality == Quality::Healthy
            && truth == Quality::Healthy
            && !matches!(self.universe, Some(Err(_)));
        PaperVenueStatus {
            account_id: self.config.account_id.clone(),
            venue: PaperVenue::KisPaper.code(),
            state: PAPER_VENUE_ENABLED,
            reason_code: None,
            order_capability: capability.is_ok(),
            new_risk_ready,
            degraded,
            universe_generation: self
                .universe
                .as_ref()
                .and_then(|universe| universe.as_ref().ok())
                .map(ContestUniverse::generation),
            manual_intervention: self.manual.keys().cloned().collect(),
            broker_cash: self.published.clone(),
            notices_connected: Some(notices.connected),
            account_truth: Some(truth),
        }
    }

    fn record_refusal(&mut self, outcome: &OrderOutcome, now_ns: i64) {
        match outcome {
            OrderOutcome::AuthFailed { .. } => self.auth_failed_at_ns = Some(now_ns),
            OrderOutcome::AccountExpired { .. } => self.account_expired = true,
            _ => {}
        }
    }
}

/// What a paper venue's status says of its account reads beyond their ages (OVERHAUL-1103: the
/// KR paper account went `STALE` 90 times on 11-02/03 — 55 with a failed read, 35 by age alone —
/// and no record said why): each read whose latest attempt failed, with the client's reason
/// ([`crate::execution::BROKER_READ_FAILED`]); and, while the truth is `STALE`, when the worker
/// last began and finished an account refresh — a refresh begun long ago and not finished is a
/// slow broker, none begun since the last finished is the lane taken by orders and queries.
/// Ages in milliseconds, which a status line's change test reads as one
/// (`shadow_config::PaperVenueLog`).
fn read_trouble(cache: &AccountCache, truth: Quality, now_ns: i64) -> Vec<String> {
    let ago = |at: i64| format!("{} ms ago", now_ns.saturating_sub(at) / 1_000_000);
    let mut said = Vec::new();
    for (read, failed) in [
        ("balance", &cache.balance_failed),
        ("open orders", &cache.orders_failed),
    ] {
        if let Some(failed) = failed {
            said.push(format!(
                "{}: the {read} read failed {}: {}",
                crate::execution::BROKER_READ_FAILED,
                ago(failed.at_ns),
                failed.value
            ));
        }
    }
    if truth == Quality::Stale {
        let instant = |at: Option<i64>| at.map_or_else(|| "never".to_owned(), ago);
        said.push(format!(
            "{}: the account refresh last began {}, last finished {}",
            crate::execution::BROKER_READ_STALE,
            instant(cache.refresh_started_ns),
            instant(cache.refresh_done_ns)
        ));
    }
    said
}

/// The account truth preflight's check 2 reads (FIX-1025 D2, 정민님 2026-10-25): `HEALTHY` while
/// the account's broker reads — balance and open orders — are fresh at `now_ns`
/// ([`crate::execution::BrokerReadStatus::fresh_at`]), else `STALE`. A notice-channel break, a gap awaiting its
/// rows or a fault no longer degrade it: the reads are what the broker states, and a stale
/// read stops new risk only.
fn account_truth(cash: &BrokerCashObservation, now_ns: i64) -> Quality {
    if cash.reads.is_some_and(|reads| reads.fresh_at(now_ns)) {
        Quality::Healthy
    } else {
        Quality::Stale
    }
}

/// One daily-order row, typed for matching.
#[derive(Clone, Debug)]
struct CcldOrder {
    odno: String,
    odno_key: String,
    orig_odno_key: String,
    pdno: String,
    side_code: String,
    ord_qty: u64,
    ord_tmd: String,
    tot_ccld_qty: u64,
    cncl_yn: String,
    avg_prvs: Option<KisDecimal>,
    /// `ord_gno_brno` — the order's branch, what a cancel names.
    org_no: Option<String>,
    /// `rjct_qty` — the quantity the broker refused (`[U]` on paper).
    rjct_qty: Option<u64>,
    /// What still works of the order: KR `rmn_qty` (잔여수량, names
    /// `chk_inquire_daily_ccld.py:22-57`), US `nccs_qty` (미체결수량, portal
    /// names `[U]`, `stock_broker_kis::inquiry::US_CCNL_ROW_FIELDS`).
    rmn_qty: Option<u64>,
}

impl CcldOrder {
    /// Whether the row's order still works at the broker (FIX-1025 A7, A8):
    /// its stated remainder above zero, or — no remainder stated — neither
    /// filled whole nor a cancel row.
    fn still_working(&self) -> bool {
        self.rmn_qty.map_or_else(
            || self.cncl_yn != "Y" && self.tot_ccld_qty < self.ord_qty,
            |remaining| remaining > 0,
        )
    }
}

impl CcldOrder {
    /// A row of `market`'s order rows (`VTTC0081R` KR, `VTTS3035R` US).
    fn of_market(market: MarketId, row: &DailyCcldRow) -> Option<CcldOrder> {
        match market {
            MarketId::Kr => CcldOrder::of(row),
            MarketId::Us => CcldOrder::of_us(row),
        }
    }

    /// A US order row (`stock_broker_kis::inquiry::US_CCNL_ROW_FIELDS`, names
    /// `[U]`): `ft_ord_qty` ordered, `ft_ccld_qty` the cumulative fill,
    /// `ft_ccld_unpr3` its average. Neither a refusal nor a cancel is
    /// inferred from a row (no `rjct_qty`/`cncl_yn` column; `rjct_rson`'s
    /// paper values are `[U]`): a refusal is the order answer's or the
    /// notice's, a cancel the notice's confirmation, a `DAY` order's end its
    /// session's.
    fn of_us(row: &DailyCcldRow) -> Option<CcldOrder> {
        let field = |name: &str| row.fields.get(name).map(|value| value.trim().to_string());
        let count =
            |name: &str| field(name).and_then(|value| stock_broker_kis::value::parse_count(&value));
        let odno = field("odno")?;
        let ord_qty = count("ft_ord_qty")?;
        let tot_ccld_qty = count("ft_ccld_qty")?;
        Some(CcldOrder {
            odno_key: odno_key(&odno),
            orig_odno_key: odno_key(&field("orgn_odno").unwrap_or_default()),
            odno,
            pdno: field("pdno")?,
            side_code: field("sll_buy_dvsn_cd")?,
            ord_qty,
            ord_tmd: field("ord_tmd")?,
            tot_ccld_qty,
            cncl_yn: String::new(),
            avg_prvs: field("ft_ccld_unpr3").and_then(|value| KisDecimal::parse(&value)),
            org_no: field("ord_gno_brno").filter(|value| !value.is_empty()),
            rjct_qty: None,
            rmn_qty: count("nccs_qty"),
        })
    }

    fn of(row: &DailyCcldRow) -> Option<CcldOrder> {
        let field = |name: &str| row.fields.get(name).map(|value| value.trim().to_string());
        let count =
            |name: &str| field(name).and_then(|value| stock_broker_kis::value::parse_count(&value));
        let odno = field("odno")?;
        Some(CcldOrder {
            odno_key: odno_key(&odno),
            orig_odno_key: odno_key(&field("orgn_odno").unwrap_or_default()),
            odno,
            pdno: field("pdno")?,
            side_code: field("sll_buy_dvsn_cd")?,
            ord_qty: count("ord_qty")?,
            ord_tmd: field("ord_tmd")?,
            tot_ccld_qty: count("tot_ccld_qty")?,
            cncl_yn: field("cncl_yn").unwrap_or_default(),
            avg_prvs: field("avg_prvs").and_then(|value| KisDecimal::parse(&value)),
            org_no: field("ord_gno_brno").filter(|value| !value.is_empty()),
            rjct_qty: count("rjct_qty"),
            rmn_qty: count("rmn_qty"),
        })
    }
}

impl BrokerAdapter for KisPaperVenue {
    fn venue(&self) -> PaperVenue {
        PaperVenue::KisPaper
    }

    fn admit(&self, order: &OrderIntent, purpose: Purpose) -> Result<(), VenueDeny> {
        if order.account_id() != self.config.account_id {
            return Err(VenueDeny::new(
                "VENUE_ACCOUNT_MISMATCH",
                format!(
                    "{} is not this paper venue's account {}",
                    order.account_id(),
                    self.config.account_id
                ),
                true,
            ));
        }
        // A time in force the order-cash body cannot state (`DAY` only):
        // refused by name, never sent as something else.
        if order.tif() != TimeInForce::Day {
            return Err(VenueDeny::new(
                crate::execution::VENUE_TIF_UNSUPPORTED,
                format!(
                    "{} has no KIS order-cash code: the paper venue sends DAY only",
                    order.tif().code()
                ),
                !purpose.is_new_risk(),
            ));
        }
        // Reducing risk is never blocked here (AGENTS.md §2: an entry block
        // must not stop a protective exit) — except by the one thing that
        // makes any send impossible: no KRX code to send it under. That is
        // refused outright and an operator is asked (`escalate`), rather than
        // left in `PREFLIGHT` holding its reservation forever.
        if !purpose.is_new_risk() {
            if !self.symbol_declared(order.instrument_id()) {
                return Err(VenueDeny::new(
                    "VENUE_SYMBOL_UNKNOWN",
                    format!(
                        "no product code declared for {}: the exit cannot be sent, an operator \
                         decides",
                        order.instrument_id().as_str()
                    ),
                    true,
                ));
            }
            // A US exit with no exchange to send it on: the same — refused
            // outright, an operator asked, never routed by guess.
            if self.config.market == MarketId::Us
                && let Err(reason) = self.exchange(order.instrument_id())
            {
                return Err(VenueDeny::new(
                    "VENUE_SYMBOL_UNKNOWN",
                    format!("{reason}: the exit cannot be sent, an operator decides"),
                    true,
                ));
            }
            return Ok(());
        }
        let product = self
            .product(order.instrument_id())
            .map_err(|reason| VenueDeny::new("VENUE_SYMBOL_UNKNOWN", reason, false))?;
        if self.config.market == MarketId::Us {
            self.exchange(order.instrument_id())
                .map_err(|reason| VenueDeny::new("VENUE_SYMBOL_UNKNOWN", reason, false))?;
            // New risk the paper overseas order cannot state: a market buy
            // (`ORD_DVSN` `00` limit only) or an extended-session order.
            if order.kind() == OrderKind::Market || !order.session().is_regular() {
                return Err(VenueDeny::new(
                    "VENUE_ORDER_UNSUPPORTED",
                    format!(
                        "the KIS paper US account takes regular-session limits only, not a {} \
                         {} {}",
                        order.session().code(),
                        order.kind().code(),
                        if order.side() == Side::Buy {
                            "BUY"
                        } else {
                            "SELL"
                        }
                    ),
                    false,
                ));
            }
        }
        // No contest: every instrument of the account's market is tradable.
        let Some(universe) = &self.universe else {
            return Ok(());
        };
        let universe = universe.as_ref().map_err(|reason| {
            VenueDeny::new(
                "VENUE_UNIVERSE_NOT_READY",
                format!("the contest's tradable list is not readable: {reason}"),
                false,
            )
        })?;
        if !universe.contains(&product) {
            return Err(VenueDeny::new(
                "VENUE_INSTRUMENT_NOT_ELIGIBLE",
                format!(
                    "{} ({product}) is not on the {} tradable list (generation {})",
                    order.instrument_id().as_str(),
                    universe.contest_id(),
                    universe.generation()
                ),
                false,
            ));
        }
        Ok(())
    }

    /// [`BrokerAdapter::admit`], keeping the plan's reservation price: the
    /// reference a US `MARKET` `SELL`'s marketable limit is taken under
    /// ([`KisPaperVenue::us_order`]), as the Shadow venue takes it
    /// (`shadow_adapter::us_marketable_sell_limit` of the same price). The
    /// plan is durable, so a re-drive states the same limit.
    fn admit_planned(
        &self,
        order: &OrderIntent,
        purpose: Purpose,
        reservation_price: Option<Price>,
    ) -> Result<(), VenueDeny> {
        self.admit(order, purpose)?;
        if let Some(price) = reservation_price {
            self.reference_prices
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(order.intent_id().to_string(), price);
        }
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<Value, String> {
        // The real body's own builder, on a placeholder account whose two
        // fields are then masked: the payload is the request field for field.
        let placeholder = PaperAccount::new("00000000", "00").map_err(|e| e.to_string())?;
        let request = match self.broker_order(order)? {
            BrokerOrder::Kr(cash) => cash_order_request(&placeholder, &cash),
            BrokerOrder::Us(us) => us_order_request(&placeholder, &us),
        }
        .map_err(|e| e.to_string())?;
        let mut body: Value = serde_json::from_str(request.body()).map_err(|e| e.to_string())?;
        let object = body
            .as_object_mut()
            .ok_or("the order body is not an object")?;
        object.insert("CANO".into(), Value::from(MASKED_CANO));
        object.insert("ACNT_PRDT_CD".into(), Value::from(MASKED_PRODUCT_CODE));
        Ok(serde_json::json!({
            "path": request.path(),
            "method": "POST",
            "tr_id": request.tr_id(),
            "body": body,
        }))
    }

    fn submit(&mut self, order: &OrderIntent, now_ns: i64) -> BrokerSubmitOutcome {
        let broker_order = match self.broker_order(order) {
            Ok(broker_order) => broker_order,
            Err(reason) => return BrokerSubmitOutcome::NotSent { reason },
        };
        let trade_date = self.trade_date(now_ns);
        let answer = match broker_order {
            BrokerOrder::Kr(cash) => self.io.submit_cash(cash, self.config.submit_wait),
            BrokerOrder::Us(us) => self.io.submit_us(us, self.config.submit_wait),
        };
        if matches!(answer, SendAnswer::Withdrawn { .. }) {
            // Proven: the I/O gave the request up before starting it and
            // never sends it (`SendAnswer::Withdrawn`). The proof is this
            // process's; the same intent may go again while it holds.
            self.unsent
                .entry(order.intent_id().to_string())
                .or_insert(now_ns);
            return BrokerSubmitOutcome::Withdrawn {
                reason: "the I/O thread did not start the send within the wait".to_string(),
            };
        }
        self.unsent.remove(order.intent_id());
        // The send started (or was refused before it): the pair's balance
        // must postdate this instant before it states the pair's truth. A
        // withdrawn send above moved nothing at the broker.
        self.activity
            .insert(order.instrument_id().as_str().to_string(), now_ns);
        match answer {
            SendAnswer::Withdrawn { .. } => BrokerSubmitOutcome::NotSent {
                reason: "the I/O thread did not start the send within the wait".to_string(),
            },
            SendAnswer::Unanswered { request } => {
                self.unanswered
                    .insert(request, order.intent_id().to_string());
                BrokerSubmitOutcome::Ambiguous {
                    stage: "the wait ran out after the send started".to_string(),
                    code: None,
                }
            }
            SendAnswer::Answered {
                answer: Err(reason),
                ..
            } => BrokerSubmitOutcome::NotSent { reason },
            SendAnswer::Answered {
                answer: Ok(outcome),
                ..
            } => {
                self.record_refusal(&outcome, now_ns);
                match outcome {
                    OrderOutcome::Accepted {
                        odno,
                        org_no,
                        msg_cd,
                        ..
                    } => {
                        let id = broker_order_id(&trade_date, &odno);
                        let Ok(broker_order_id) = OrderId::new(id.clone()) else {
                            return BrokerSubmitOutcome::Ambiguous {
                                stage: "an accepted answer with an unusable ODNO".to_string(),
                                code: Some(msg_cd),
                            };
                        };
                        let _ = self.bind(order.intent_id(), &id, order);
                        let org_no = org_no
                            .map(|org| org.trim().to_string())
                            .filter(|org| !org.is_empty());
                        if let Some(held) = self.orders.get_mut(&(trade_date, odno_key(&odno))) {
                            held.org_no = org_no.clone().or(held.org_no.take());
                        }
                        BrokerSubmitOutcome::Accepted {
                            broker_order_id,
                            msg_cd,
                            broker_org_no: org_no,
                        }
                    }
                    OrderOutcome::Rejected {
                        http_status,
                        msg_cd,
                        msg,
                    } => BrokerSubmitOutcome::Refused {
                        refusal: BrokerRefusal::PermanentReject,
                        code: if msg_cd == "-" {
                            format!("HTTP{http_status}")
                        } else {
                            msg_cd
                        },
                        msg,
                    },
                    OrderOutcome::RateLimited { http_status } => BrokerSubmitOutcome::Refused {
                        refusal: BrokerRefusal::RateLimit,
                        code: stock_broker_kis::order::MSG_RATE_LIMITED.to_string(),
                        msg: format!("HTTP {http_status}"),
                    },
                    OrderOutcome::AuthFailed {
                        http_status,
                        msg_cd,
                    } => BrokerSubmitOutcome::Refused {
                        refusal: BrokerRefusal::Auth,
                        code: msg_cd.unwrap_or_else(|| format!("HTTP{http_status}")),
                        msg: "the access token was refused".to_string(),
                    },
                    OrderOutcome::AccountExpired { msg_cd, msg } => BrokerSubmitOutcome::Refused {
                        refusal: BrokerRefusal::AccountExpired,
                        code: msg_cd,
                        msg,
                    },
                    OrderOutcome::AmbiguousSubmit { stage, msg_cd, .. } => {
                        BrokerSubmitOutcome::Ambiguous {
                            stage: ambiguous_stage(stage),
                            code: msg_cd,
                        }
                    }
                }
            }
        }
    }

    fn cancel(&mut self, record: &OrderRecord, now_ns: i64) -> BrokerCancelOutcome {
        let intent_id = record.intent().intent_id().to_string();
        // Past the limit of cancels that did not leave, tried again only
        // after the backoff — no I/O, no wait, meanwhile.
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
        if let BrokerCancelOutcome::NotSent { reason } = &outcome {
            let entry = self
                .cancel_unsent
                .entry(intent_id.clone())
                .or_insert((0, now_ns));
            entry.0 = entry.0.saturating_add(1);
            if entry.0 >= CANCEL_NOT_SENT_LIMIT {
                entry.1 = now_ns.saturating_add(CANCEL_RETRY_BACKOFF_NS);
                let reason = format!(
                    "the cancel could not be sent {CANCEL_NOT_SENT_LIMIT} times ({}): an \
                     operator decides",
                    reason_class(reason)
                );
                self.escalate(&intent_id, &reason);
            }
        } else {
            self.cancel_unsent.remove(&intent_id);
        }
        outcome
    }

    fn unsent_since(&self, intent_id: &str) -> Option<i64> {
        self.unsent.get(intent_id).copied()
    }

    fn working_unheld(&self, order: &OrderIntent, now_ns: i64) -> bool {
        let Ok(product) = self.product(order.instrument_id()) else {
            return false;
        };
        let trade_date = self.trade_date(now_ns);
        let Some(rows) = self.order_rows_after(&trade_date, i64::MIN, now_ns) else {
            return false;
        };
        // `sll_buy_dvsn_cd`: `02` buy, `01` sell (KR and US rows alike).
        let side = if order.side() == Side::Buy {
            "02"
        } else {
            "01"
        };
        rows.iter().any(|row| {
            row.pdno == product
                && row.side_code == side
                && row.still_working()
                && !self
                    .orders
                    .contains_key(&(trade_date.clone(), row.odno_key.clone()))
        })
    }
}

/// The fixed class of a cancel's not-sent reason, for an operator line that
/// does not change with every try.
fn reason_class(reason: &str) -> &'static str {
    if reason.contains("KRX_FWDG_ORD_ORGNO") {
        "the order's branch number is not known"
    } else if reason.contains("did not leave") {
        "the broker I/O did not start it"
    } else {
        "the venue could not name the order"
    }
}

impl KisPaperVenue {
    /// One cancel try of [`BrokerAdapter::cancel`].
    fn cancel_once(&mut self, record: &OrderRecord, now_ns: i64) -> BrokerCancelOutcome {
        let intent_id = record.intent().intent_id().to_string();
        if let Some(episode) = self.cancels.get_mut(&intent_id) {
            let events = std::mem::take(&mut episode.events);
            // A confirmation for another quantity than what is working now:
            // fills raced the cancel, and only reconciliation can say what
            // is left.
            for event in &events {
                if let OrderEvent::CancelAck { cancelled_qty } = event
                    && *cancelled_qty != record.remaining()
                {
                    self.cancels.remove(&intent_id);
                    return BrokerCancelOutcome::Ambiguous {
                        reason: "the broker confirmed a cancel of another quantity than \
                                 the remainder"
                            .to_string(),
                    };
                }
            }
            if events.iter().any(|event| {
                matches!(
                    event,
                    OrderEvent::CancelAck { .. } | OrderEvent::CancelRejected
                )
            }) {
                self.cancels.remove(&intent_id);
            }
            return BrokerCancelOutcome::Answered(events);
        }
        let Some(key) = self.by_intent.get(&intent_id).cloned() else {
            return BrokerCancelOutcome::NotSent {
                reason: "the venue does not know the order's broker identity".to_string(),
            };
        };
        let Some(order) = self.orders.get(&key).cloned() else {
            return BrokerCancelOutcome::NotSent {
                reason: "the venue does not know the order".to_string(),
            };
        };
        let Ok(remaining) = u64::try_from(record.remaining().raw()) else {
            return BrokerCancelOutcome::NotSent {
                reason: "the remainder is out of range".to_string(),
            };
        };
        // FIX-1025 A7: past its session's end a DAY order is not cancelled - it
        // expires by itself, and the daily-order reconciliation seals it.
        if self
            .cancel_cutoff_ns(&key.0)
            .is_some_and(|cutoff| now_ns >= cutoff)
        {
            return BrokerCancelOutcome::Answered(Vec::new());
        }
        // After a refusal the order is read first: the cancel goes again only
        // once an open-orders read after the refusal shows it still working;
        // gone (filled whole, or no row of it), nothing is sent and the
        // reconciliation of its rows settles it.
        if let Some(refused_at) = self.cancel_refused_at.get(&intent_id).copied() {
            let Some(rows) = self.order_rows_after(&key.0, refused_at, now_ns) else {
                self.ask_ccld(&key.0, now_ns);
                return BrokerCancelOutcome::Answered(Vec::new());
            };
            let working = rows
                .iter()
                .any(|row| row.odno_key == key.1 && row.still_working());
            if !working {
                return BrokerCancelOutcome::Answered(Vec::new());
            }
        }
        let answer = match self.config.market {
            MarketId::Kr => match self.kr_cancel(&key, &order, remaining, now_ns) {
                Ok(Some(answer)) => answer,
                Ok(None) => return BrokerCancelOutcome::Answered(Vec::new()),
                Err(outcome) => return outcome,
            },
            // The overseas cancel names no branch: exchange, symbol, the
            // original `ODNO` and the remainder (`RVSE_CNCL_DVSN_CD` `02`,
            // `OVRS_ORD_UNPR` `0`).
            MarketId::Us => {
                if remaining == 0 {
                    return BrokerCancelOutcome::Answered(Vec::new());
                }
                let (exchange, symbol) = match (
                    self.exchange(&order.instrument),
                    self.us_symbol(&order.instrument),
                ) {
                    (Ok(exchange), Ok(symbol)) => (exchange, symbol),
                    (Err(reason), _) | (_, Err(reason)) => {
                        return BrokerCancelOutcome::NotSent { reason };
                    }
                };
                self.activity
                    .insert(order.instrument.as_str().to_string(), now_ns);
                let request = UsCancelOrder {
                    exchange,
                    symbol,
                    orig_odno: order.odno.clone(),
                    qty: remaining,
                };
                self.io.submit_us_cancel(request, self.config.submit_wait)
            }
        };
        match answer {
            SendAnswer::Withdrawn { .. } | SendAnswer::Answered { answer: Err(_), .. } => {
                BrokerCancelOutcome::NotSent {
                    reason: "the cancel request did not leave".to_string(),
                }
            }
            SendAnswer::Unanswered { .. } => BrokerCancelOutcome::Ambiguous {
                reason: "the cancel's answer did not arrive within the wait".to_string(),
            },
            SendAnswer::Answered {
                answer: Ok(outcome),
                ..
            } => {
                self.record_refusal(&outcome, now_ns);
                match outcome {
                    OrderOutcome::Accepted { odno, .. } => {
                        self.cancel_refused_at.remove(&intent_id);
                        self.cancels.insert(
                            intent_id,
                            CancelEpisode {
                                cancel_odno: odno,
                                events: Vec::new(),
                            },
                        );
                        BrokerCancelOutcome::Answered(Vec::new())
                    }
                    OrderOutcome::AmbiguousSubmit { stage, .. } => BrokerCancelOutcome::Ambiguous {
                        reason: format!(
                            "the cancel's fate is unknown ({})",
                            ambiguous_stage(stage)
                        ),
                    },
                    // The broker refused the cancel: the order still works,
                    // and another attempt is the runner's decision - sent once
                    // the next open-orders read shows the order still working
                    // (FIX-1025 A7), execd spacing the tries out
                    // (`chain::cancel_interval_ns`).
                    OrderOutcome::Rejected { .. }
                    | OrderOutcome::RateLimited { .. }
                    | OrderOutcome::AuthFailed { .. }
                    | OrderOutcome::AccountExpired { .. } => {
                        self.cancel_refused_at.insert(intent_id, now_ns);
                        self.ask_ccld(&key.0, now_ns);
                        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelRejected])
                    }
                }
            }
        }
    }

    /// The KR cancel of [`KisPaperVenue::cancel_once`]: `Ok(None)` for nothing
    /// left to cancel, `Err` for a cancel that cannot be named yet.
    fn kr_cancel(
        &mut self,
        key: &(String, String),
        order: &PaperOrder,
        remaining: u64,
        now_ns: i64,
    ) -> Result<Option<SendAnswer>, BrokerCancelOutcome> {
        // The branch: the accepted answer's (on file, seated back after a
        // restart), a notice's, or the broker's daily-order row of the order.
        let org_no = match order.org_no.clone() {
            Some(org_no) => org_no,
            None => {
                let from_rows = self.rows_after(&key.0, i64::MIN, now_ns).and_then(|rows| {
                    rows.into_iter()
                        .find(|row| row.odno_key == key.1)
                        .and_then(|row| row.org_no)
                });
                match from_rows {
                    Some(org_no) => {
                        if let Some(held) = self.orders.get_mut(key) {
                            held.org_no = Some(org_no.clone());
                        }
                        org_no
                    }
                    None => {
                        self.ask_ccld(&key.0, now_ns);
                        return Err(BrokerCancelOutcome::NotSent {
                            reason: "the order's branch number (KRX_FWDG_ORD_ORGNO) is not known"
                                .to_string(),
                        });
                    }
                }
            }
        };
        if remaining == 0 {
            return Ok(None);
        }
        self.activity
            .insert(order.instrument.as_str().to_string(), now_ns);
        let request = RvseCnclOrder {
            org_no,
            orig_odno: order.odno.clone(),
            action: RvseCnclAction::Cancel {
                // A KR order's pricing is always on file (`PaperOrder::price`).
                original: order.price.ok_or_else(|| BrokerCancelOutcome::NotSent {
                    reason: "the venue could not name the order's pricing".to_string(),
                })?,
            },
            qty: RvseCnclQty::AllRemaining { qty: remaining },
        };
        Ok(Some(
            self.io.submit_rvsecncl(request, self.config.submit_wait),
        ))
    }
}

// ───────────────────────────────────────────────────────────── preflight view

/// What preflight observes for a paper order: the market from the Shadow
/// tape of the market (`ShadowExecutionAdapter::market_inputs` — one tape,
/// one story about an instant), the account from the paper venue
/// ([`KisPaperVenue::account_snapshot`]), and the broker's order capability.
/// It answers `preflight` only: a paper order is never priced, simulated or
/// cancelled through [`ExecutionAdapter`].
pub struct PaperPreflight<'a> {
    tape: &'a ShadowExecutionAdapter,
    account: AccountObservation,
    order_capability: bool,
    lot_size: i64,
}

impl<'a> PaperPreflight<'a> {
    /// The view for one drive.
    pub fn new(
        tape: &'a ShadowExecutionAdapter,
        account: AccountObservation,
        order_capability: bool,
        lot_size: i64,
    ) -> PaperPreflight<'a> {
        PaperPreflight {
            tape,
            account,
            order_capability,
            lot_size,
        }
    }
}

impl ExecutionAdapter for PaperPreflight<'_> {
    fn preflight(
        &mut self,
        handoff: &IntentHandoff,
        now_ns: i64,
    ) -> Result<PreflightInput, String> {
        if handoff.account().market() != self.tape.market() {
            return Err(format!(
                "a KIS paper order of a {} account is priced on its own market's tape, not {}'s",
                handoff.account().market().code(),
                self.tape.market().code()
            ));
        }
        // The paper account's own kill switch (check 1), not the Shadow
        // account's that shares this tape.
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
            // FIX-1021 A3: KIS takes the day's regular-session limits from 08:30.
            super::shadow_adapter::rests_for_the_open(&handoff.order),
            // O-30: a name with no tape point yet is judged on its newest book, and a
            // protective exit with none on a `MISSING` market — never held for good.
            super::shadow_adapter::Unpointed::for_broker(handoff.plan.purpose),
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
        Err("the paper preflight view builds no payload; the broker adapter does".to_string())
    }

    fn simulate(&mut self, _order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        Err("a paper order is never simulated".to_string())
    }

    fn cancel(&mut self, _order: &OrderRecord) -> Result<Vec<OrderEvent>, String> {
        Err("a paper order is cancelled through its broker adapter".to_string())
    }
}

#[cfg(test)]
mod tests;
