//! The KIS 모의투자 (paper) venue: the broker side of a `PAPER` account —
//! orders really sent to KIS's simulated venue, zero real money (owner
//! approval 2026-10-04).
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
//! `KRX_FWDG_ORD_ORGNO` is constant per account (it is kept in memory only —
//! `execution_broker_submits` has no column for it, so a restarted venue
//! cannot cancel until a notice states the branch again).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use stock_broker_kis::config::PaperAccount;
use stock_broker_kis::inquiry::DailyCcldRow;
use stock_broker_kis::net::service::{
    AccountCache, LateAnswer, NoticeStatus, PaperService, SendAnswer, StampedNotice,
};
use stock_broker_kis::notice::{ExecutionNotice, NoticeKind};
use stock_broker_kis::order::{
    CashOrder, OrderOutcome, OrderPrice, OrderSide, Pdno, RvseCnclAction, RvseCnclOrder,
    RvseCnclQty, cash_order_request,
};
use stock_broker_kis::tr;
use stock_broker_kis::value::KisDecimal;
use stock_data::cost::{CostModelVersion, KrCostModel};
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::{
    BrokerSnapshot, CapitalAccountSnapshot, FeeSchedule, LotId, OrderEvent, OrderIntent, OrderKind,
    OrderRecord, PaperVenue, PaperVenueAuthority, TimeInForce,
};
use stock_position::{FillId, OrderId, Purpose, Side};

use super::driver::BookedOrder;
use super::shadow_adapter::{AccountObservation, ShadowExecutionAdapter};
use super::{
    BrokerAdapter, BrokerCancelOutcome, BrokerCashObservation, BrokerRefusal, BrokerResolution,
    BrokerSubmitOutcome, ExecutionAdapter, IntentHandoff, ObservationScope, PreflightInput,
    ReconcileObservation, VenueDeny, fee_at_scale,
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
    /// The newest account answers.
    fn account_cache(&self) -> AccountCache;
    /// Notices received since the last drain.
    fn drain_notices(&mut self) -> Vec<StampedNotice>;
    /// The notice channel's state.
    fn notice_status(&self) -> NoticeStatus;
    /// Send answers that arrived after their waiter gave up.
    fn take_late_answers(&mut self) -> Vec<LateAnswer>;
    /// Asks for the daily orders of `trade_date` (`YYYYMMDD`).
    fn request_daily_ccld(&mut self, trade_date: &str);
}

impl PaperBrokerIo for PaperService {
    fn submit_cash(&mut self, order: CashOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_cash(self, order, wait)
    }

    fn submit_rvsecncl(&mut self, order: RvseCnclOrder, wait: Duration) -> SendAnswer {
        PaperService::submit_rvsecncl(self, order, wait)
    }

    fn account_cache(&self) -> AccountCache {
        PaperService::account_cache(self)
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

/// The `relations.v1` source the lists are committed under.
pub const CONTEST_SOURCE_ID: &str = "krx_index";
/// `source_relation_kind` of a constituent edge.
pub const CONTEST_RELATION_KIND: &str = "INDEX_CONSTITUENT";

/// A contest's tradable list, read and checked against its definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContestUniverse {
    contest_id: String,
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

/// A KRW price as `Price` at scale 0 — whole won, or `None`.
fn won_price(value: KisDecimal) -> Option<Price> {
    Price::new(value.whole()?, 0).ok().filter(|p| p.raw() > 0)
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
    /// The paper-venue authority the deployment's env loader made for it.
    pub authority: PaperVenueAuthority,
    /// The broker's lot (1 share for KRX cash equity).
    pub lot_size: i64,
    /// The scale of the account's money (0 for KRW).
    pub money_scale: u8,
    /// How long the driver waits for a send's answer (`[U]`).
    pub submit_wait: Duration,
    /// Past this age a cached account answer is `STALE`.
    pub cash_max_age_ns: i64,
    /// How long a cash observation may be used after the broker's answer.
    pub cash_validity_ns: i64,
    /// How long an unmatched ambiguous send waits before it is handed to an
    /// operator (`MANUAL_INTERVENTION`).
    pub unknown_escalate_after_ns: i64,
    /// The account's cost schedule.
    pub costs: PaperCostSchedule,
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
    price: OrderPrice,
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

/// The paper venue's own readiness, apart from every other venue's
/// (`IMP-60` §8 conditions stay Shadow's: a paper venue's fault never drops
/// the Shadow venue's READY).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PaperVenueStatus {
    /// The account.
    pub account_id: String,
    /// `KIS_PAPER`.
    pub venue: &'static str,
    /// The broker takes orders from this venue now.
    pub order_capability: bool,
    /// Account answers fresh and the notice channel continuous: new risk may go.
    pub new_risk_ready: bool,
    /// Every reason it is not.
    pub degraded: Vec<String>,
    /// The tradable list's generation, when it was read.
    pub universe_generation: Option<u64>,
    /// Orders matched to no broker evidence in time, handed to an operator.
    pub manual_intervention: Vec<String>,
}

/// The KIS paper venue (module doc).
pub struct KisPaperVenue {
    config: KisPaperVenueConfig,
    io: Box<dyn PaperBrokerIo + Send>,
    universe: Result<ContestUniverse, String>,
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
    /// The broker refused the token (`AUTH`): when.
    auth_failed_at_ns: Option<i64>,
    /// The broker said the paper account cannot trade (`40910000`).
    account_expired: bool,
    /// The last cash observation the driver published (quality, cash, when).
    published: Option<(Quality, Option<Money>, i64)>,
    /// Orders handed to an operator.
    manual: BTreeMap<String, String>,
    /// Fills of orders held in `UNKNOWN_RECOVERY`, by intent.
    deferred: BTreeMap<String, Vec<PaperFill>>,
    /// Repeated fill notices dropped since the last poll.
    duplicates: usize,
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
    /// `universe` (an `Err` holds paper new risk `NOT_READY` with its reason).
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a blank account, an authority for
    /// another account or venue, a lot below one share, or non-positive
    /// ages.
    pub fn new(
        config: KisPaperVenueConfig,
        io: Box<dyn PaperBrokerIo + Send>,
        universe: Result<ContestUniverse, String>,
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
        Ok(KisPaperVenue {
            config,
            io,
            universe,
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
            auth_failed_at_ns: None,
            account_expired: false,
            published: None,
            manual: BTreeMap::new(),
            deferred: BTreeMap::new(),
            duplicates: 0,
        })
    }

    /// The account.
    pub fn account_id(&self) -> &str {
        &self.config.account_id
    }

    /// The paper account's market: KRX cash equity.
    pub const fn market(&self) -> MarketId {
        MarketId::Kr
    }

    /// The paper-venue authority execd drives this account's orders on.
    pub const fn authority(&self) -> &PaperVenueAuthority {
        &self.config.authority
    }

    /// The broker's lot.
    pub const fn lot_size(&self) -> i64 {
        self.config.lot_size
    }

    /// Declares the KRX code one instrument trades under. Never parsed out
    /// of the instrument id.
    ///
    /// # Errors
    ///
    /// [`DomainError::InvalidField`] for a symbol of another market.
    pub fn declare_symbol(
        &mut self,
        instrument: &InstrumentId,
        symbol: VenueSymbol,
    ) -> Result<(), DomainError> {
        if symbol.market() != MarketId::Kr {
            return Err(DomainError::InvalidField {
                field: "kis_paper_venue.symbol".to_string(),
                reason: format!("{} is not a KR symbol", symbol.symbol()),
            });
        }
        self.symbols.insert(instrument.as_str().to_string(), symbol);
        Ok(())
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

    /// The KIS order for `order`: product, side, whole shares, and a limit
    /// in whole won or a market order. A non-`DAY` order has no KIS code.
    fn cash_order(&self, order: &OrderIntent) -> Result<CashOrder, String> {
        if order.tif() != TimeInForce::Day {
            return Err(format!("{} has no KIS order-cash code", order.tif().code()));
        }
        if order.qty().scale() != 0 || order.qty().raw() <= 0 {
            return Err("the quantity must be whole, positive shares".to_string());
        }
        let price = match (order.kind(), order.limit_price()) {
            (OrderKind::Limit, Some(limit)) => OrderPrice::Limit {
                won: whole_won(limit).ok_or("a KRW limit must be whole won")?,
            },
            (OrderKind::Limit, None) => return Err("a LIMIT order has no limit price".into()),
            (OrderKind::Market, _) => OrderPrice::Market,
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
        let price = match (order.kind(), order.limit_price()) {
            (OrderKind::Limit, Some(limit)) => OrderPrice::Limit {
                won: whole_won(limit).unwrap_or(0),
            },
            _ => OrderPrice::Market,
        };
        let org_no = self.orders.get(&key).and_then(|held| held.org_no.clone());
        self.orders.insert(
            key.clone(),
            PaperOrder {
                intent_id: intent_id.to_string(),
                instrument: order.instrument_id().clone(),
                side: order.side(),
                odno,
                org_no,
                price,
            },
        );
        self.by_intent.insert(intent_id.to_string(), key.clone());
        let (mine, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.orphans)
            .into_iter()
            .partition(|stamped| {
                (
                    kst_date(stamped.received_at_ns),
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
        let key = (kst_date(stamped.received_at_ns), odno_key(&notice.order_no));
        let Some(order) = self.orders.get(&key).cloned() else {
            return;
        };
        let (Some(qty), Some(price)) = (notice.filled_qty, notice.filled_price.and_then(won_price))
        else {
            anomalies.push(format!(
                "a fill notice of {} without a whole quantity and price",
                order.intent_id
            ));
            return;
        };
        if notice.side_code != side_code(order.side) {
            anomalies.push(format!(
                "a fill notice of {} states side {:?}",
                order.intent_id, notice.side_code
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
                self.late.insert(intent, late.answer);
            }
        }
        for stamped in self.io.drain_notices() {
            let notice = stamped.notice.clone();
            if notice.branch_no.trim().is_empty() {
                // nothing to learn about the branch
            } else if let Some(order) = self
                .orders
                .get_mut(&(kst_date(stamped.received_at_ns), odno_key(&notice.order_no)))
                && order.org_no.is_none()
            {
                order.org_no = Some(notice.branch_no.trim().to_string());
            }
            match notice.kind {
                NoticeKind::Fill => {
                    let key = (kst_date(stamped.received_at_ns), odno_key(&notice.order_no));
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
            let key = (kst_date(stamped.received_at_ns), odno_key(&receipt.odno));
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
    /// count them yet), and how good it is — `HEALTHY` only when the answer is
    /// fresh and the notice channel is continuous, so a stale or blind venue
    /// refuses new risk at check 2 and still passes a protective exit.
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
            MarketId::Kr,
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
        let notices = self.io.notice_status();
        let truth = if observation.quality == Quality::Healthy && !notices.connected {
            Quality::Degraded
        } else {
            observation.quality
        };
        Ok(AccountObservation::new(snapshot, truth))
    }

    /// What the account can spend, for the runner (`Wire::BrokerCash`) and
    /// for preflight: the buying-power answer (`VTTC8908R` `ord_psbl_cash`),
    /// the deposit from the balance (`dnca_tot_amt`), the age and validity.
    /// An answer received after `now_ns` is not used yet; a missing answer is
    /// `MISSING` with no figure, never a zero.
    pub fn cash_observation(&self, now_ns: i64) -> BrokerCashObservation {
        let cache = self.io.account_cache();
        let scale = self.config.money_scale;
        let money = |value: KisDecimal| {
            value
                .whole()
                .and_then(|won| Money::new(won, 0).ok())
                .and_then(|won| won.normalize_to(scale).ok())
                .filter(|won| won.raw() >= 0)
        };
        let deposit = cache
            .balance
            .as_ref()
            .filter(|balance| balance.at_ns <= now_ns)
            .and_then(|balance| balance.value.summary.as_ref())
            .and_then(|summary| summary.dnca_tot_amt)
            .and_then(money);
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
            Some(power) => match power.value.ord_psbl_cash.and_then(money) {
                None => (
                    None,
                    Some(power.at_ns),
                    Quality::Missing,
                    Some("ord_psbl_cash absent or unreadable".to_string()),
                ),
                Some(cash) if now_ns.saturating_sub(power.at_ns) > self.config.cash_max_age_ns => (
                    Some(cash),
                    Some(power.at_ns),
                    Quality::Stale,
                    Some("the buying-power answer is older than the venue's tolerance".to_string()),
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
            market: MarketId::Kr,
            venue: PaperVenue::KisPaper.code().to_string(),
            orderable_cash: orderable,
            deposit,
            as_of_ns: as_of,
            observed_at_ns: now_ns,
            valid_until_ns,
            source_tr: tr::TR_INQUIRE_PSBL_ORDER.to_string(),
            quality,
            reason,
        }
    }

    /// Whether `observation` is worth a frame to the runner: another quality
    /// or another figure than the last one published, or the last one half
    /// way to the end of its validity — a heartbeat, so the runner's copy
    /// never lapses while the broker keeps saying the same thing. A refresh
    /// that only restates the figure is not sent: the account refreshes every
    /// few seconds, and a frame per refresh would be a durable outbox row and
    /// two receipts each, all day.
    pub fn cash_due(&self, observation: &BrokerCashObservation) -> bool {
        match &self.published {
            None => true,
            Some((quality, cash, observed_at_ns)) => {
                *quality != observation.quality
                    || *cash != observation.orderable_cash
                    || observation.observed_at_ns.saturating_sub(*observed_at_ns)
                        >= self.config.cash_validity_ns / 2
            }
        }
    }

    /// Records that `observation` was published.
    pub fn note_published(&mut self, observation: &BrokerCashObservation) {
        self.published = Some((
            observation.quality,
            observation.orderable_cash,
            observation.observed_at_ns,
        ));
    }

    /// Broker truth for one pair, from the cached balance, when it can be
    /// stated: no order of the pair works at the broker (`book`: execd's
    /// orders of the account), and the balance answer is fresh and newer than
    /// the pair's last send or fill — otherwise `None`, and the pair's truth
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
        let cache = self.io.account_cache();
        let balance = cache.balance.filter(|balance| balance.at_ns <= now_ns)?;
        if now_ns.saturating_sub(balance.at_ns) > self.config.cash_max_age_ns
            || self
                .activity
                .get(instrument.as_str())
                .is_some_and(|at| *at >= balance.at_ns)
        {
            return None;
        }
        let pdno = self.pdno(instrument, None).ok()?;
        let held = balance
            .value
            .holdings
            .iter()
            .filter(|holding| holding.pdno.trim() == pdno.as_str())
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
    /// * The send's own late answer names it exactly.
    /// * Otherwise receipt notices and daily-order rows of the same product,
    ///   side and quantity, stamped inside the attempt's window
    ///   ([`UNKNOWN_MATCH_WINDOW_NS`]) and not already another intent's, are
    ///   candidates: exactly one resolves it; several are an operator's.
    /// * None: not grounds to send again (`IN-0024`) — the evidence may be
    ///   late, so it waits, and past
    ///   [`KisPaperVenueConfig::unknown_escalate_after_ns`] it is handed to an
    ///   operator.
    ///
    /// A resolution names the order as the broker accepted it (`ACK`, nothing
    /// filled) when the notice channel was continuous across the whole attempt
    /// — its fill notices then follow as ordinary fills
    /// ([`KisPaperVenue::bind`]); otherwise only a daily-order row's cumulative
    /// may name what filled, with no fill identity.
    pub fn match_unknown(
        &mut self,
        attempt: &BrokerAttempt,
        order: &BookedOrder,
        now_ns: i64,
    ) -> UnknownVerdict {
        let intent = &order.handoff.order;
        let trade_date = kst_date(attempt.attempt_at_ns);
        let ccld = self
            .io
            .account_cache()
            .daily_ccld
            .filter(|stamped| stamped.value.0 == trade_date);
        if ccld
            .as_ref()
            .is_none_or(|stamped| stamped.at_ns <= attempt.attempt_at_ns)
        {
            self.io.request_daily_ccld(&trade_date);
        }
        let rows: Vec<CcldOrder> = ccld
            .as_ref()
            .map(|stamped| {
                stamped
                    .value
                    .1
                    .rows
                    .iter()
                    .filter_map(CcldOrder::of)
                    .collect()
            })
            .unwrap_or_default();
        let notices = self.io.notice_status();
        let continuous = notices
            .continuous_since_ns
            .is_some_and(|since| since <= attempt.attempt_at_ns.saturating_sub(MATCH_SKEW_NS));

        // A known broker id (an accepted send a restart left unknown).
        if let Some(known) = attempt.broker_order_id.as_deref() {
            let Some((_, odno)) = split_broker_order_id(known) else {
                return UnknownVerdict::ManualIntervention(format!(
                    "{known} is not a KIS paper order id"
                ));
            };
            return match rows.iter().find(|row| row.odno_key == odno_key(&odno)) {
                Some(row) => self.resolution_from_row(known, row, order),
                None => self.wait_or_escalate(
                    attempt,
                    now_ns,
                    "no daily-order row of the accepted order yet",
                ),
            };
        }

        // The send's own late answer.
        if let Some(answer) = self.late.get(intent.intent_id()).cloned() {
            return match answer {
                Ok(OrderOutcome::Accepted { odno, .. }) => {
                    let id = broker_order_id(&trade_date, &odno);
                    self.resolution_for(
                        &id,
                        &odno,
                        continuous,
                        &rows,
                        order,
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
                        evidence: "the send's own late answer: refused".to_string(),
                    }),
                    Err(_) => UnknownVerdict::Pending("zero quantity".into()),
                },
                Ok(OrderOutcome::AmbiguousSubmit { .. }) | Err(_) => {
                    self.wait_or_escalate(attempt, now_ns, "the late answer was itself ambiguous")
                }
            };
        }

        let Ok(pdno) = self.pdno(intent.instrument_id(), None) else {
            return UnknownVerdict::ManualIntervention(
                "the order's KRX code is not declared".to_string(),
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
            if (receipt.pdno == pdno.as_str() || receipt.pdno == format!("A{}", pdno.as_str()))
                && receipt.side_code == side
                && receipt.order_qty == Some(qty)
                && receipt.orig_odno.trim_start_matches('0').is_empty()
                && (from..=until).contains(&receipt.received_at_ns)
                && kst_date(receipt.received_at_ns) == trade_date
                && !bound.contains(&odno_key(&receipt.odno))
            {
                let entry = candidates
                    .entry(odno_key(&receipt.odno))
                    .or_insert_with(|| (receipt.odno.clone(), false));
                entry.1 |= receipt.refused;
            }
        }
        for row in &rows {
            if row.pdno == pdno.as_str()
                && row.side_code == side
                && row.ord_qty == qty
                && row.orig_odno_key == "0"
                && kst_instant(&trade_date, &row.ord_tmd)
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
                            evidence: "a unique receipt match: the broker refused the order"
                                .to_string(),
                        }),
                        _ => UnknownVerdict::ManualIntervention("an unusable ODNO".into()),
                    };
                }
                self.resolution_for(
                    &id,
                    &odno,
                    continuous,
                    &rows,
                    order,
                    "a unique receipt/daily-order match",
                )
            }
            0 => self.wait_or_escalate(
                attempt,
                now_ns,
                "no broker order matches the send yet (not grounds to send again)",
            ),
            many => {
                let reason = format!("{many} broker orders match the send: an operator decides");
                self.manual
                    .insert(intent.intent_id().to_string(), reason.clone());
                UnknownVerdict::ManualIntervention(reason)
            }
        }
    }

    fn wait_or_escalate(
        &mut self,
        attempt: &BrokerAttempt,
        now_ns: i64,
        why: &str,
    ) -> UnknownVerdict {
        if now_ns.saturating_sub(attempt.attempt_at_ns) > self.config.unknown_escalate_after_ns {
            let reason = format!("{why}; past the escalation window: an operator decides");
            self.manual
                .insert(attempt.intent_id.clone(), reason.clone());
            UnknownVerdict::ManualIntervention(reason)
        } else {
            UnknownVerdict::Pending(why.to_string())
        }
    }

    /// The resolution for a uniquely named order `odno`.
    fn resolution_for(
        &mut self,
        broker_id: &str,
        odno: &str,
        continuous: bool,
        rows: &[CcldOrder],
        order: &BookedOrder,
        evidence: &str,
    ) -> UnknownVerdict {
        let Ok(id) = OrderId::new(broker_id) else {
            return UnknownVerdict::ManualIntervention(format!("{broker_id} is not an order id"));
        };
        if continuous {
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
                evidence: format!("{evidence}; notices continuous since before the send"),
            });
        }
        match rows.iter().find(|row| row.odno_key == odno_key(odno)) {
            Some(row) => self.resolution_from_row(broker_id, row, order),
            None => UnknownVerdict::Pending(format!(
                "{evidence}, but the notice channel was not continuous: waiting for the \
                 broker's daily-order row"
            )),
        }
    }

    /// The resolution a daily-order row states: its cumulative and cancelled
    /// quantities, with no fill identity.
    fn resolution_from_row(
        &mut self,
        broker_id: &str,
        row: &CcldOrder,
        order: &BookedOrder,
    ) -> UnknownVerdict {
        let qty = order.handoff.order.qty().raw();
        let Ok(filled) = i64::try_from(row.tot_ccld_qty) else {
            return UnknownVerdict::ManualIntervention("a cumulative out of range".into());
        };
        let cancelled = if row.cncl_yn == "Y" {
            qty.checked_sub(filled)
        } else {
            Some(0)
        };
        let Some(cancelled) = cancelled.filter(|c| *c >= 0) else {
            return UnknownVerdict::ManualIntervention("cancelled exceeds the order".into());
        };
        let observed = if filled == qty {
            OrderState::Filled
        } else if row.cncl_yn == "Y" {
            OrderState::Cancelled
        } else if filled > 0 {
            OrderState::Partial
        } else {
            OrderState::Ack
        };
        let (Ok(id), Ok(filled), Ok(cancelled)) = (
            OrderId::new(broker_id),
            Qty::new(filled, 0),
            Qty::new(cancelled, 0),
        ) else {
            return UnknownVerdict::ManualIntervention("unrepresentable broker row".into());
        };
        UnknownVerdict::Resolved(BrokerResolution {
            broker_order_id: Some(id),
            observed,
            cumulative_filled: filled,
            avg_fill_price: row.avg_prvs.and_then(won_price),
            cancelled: Some(cancelled),
            evidence: "the broker's daily-order row (cumulative, no fill identity)".to_string(),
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
        let notices = self.io.notice_status();
        if !notices.connected {
            degraded.push(format!(
                "execution notices not connected{}",
                notices
                    .last_error
                    .as_ref()
                    .map(|error| format!(": {}", error.value))
                    .unwrap_or_default()
            ));
        }
        if let Err(reason) = &self.universe {
            degraded.push(format!("contest list NOT_READY: {reason}"));
        }
        PaperVenueStatus {
            account_id: self.config.account_id.clone(),
            venue: PaperVenue::KisPaper.code(),
            order_capability: capability.is_ok(),
            new_risk_ready: degraded.is_empty(),
            degraded,
            universe_generation: self.universe.as_ref().ok().map(ContestUniverse::generation),
            manual_intervention: self.manual.keys().cloned().collect(),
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
}

impl CcldOrder {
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
        // Reducing risk is never blocked here (AGENTS.md §2: an entry block
        // must not stop a protective exit).
        if !purpose.is_new_risk() {
            return Ok(());
        }
        let universe = self.universe.as_ref().map_err(|reason| {
            VenueDeny::new(
                "VENUE_UNIVERSE_NOT_READY",
                format!("the contest's tradable list is not readable: {reason}"),
                false,
            )
        })?;
        let pdno = self
            .pdno(order.instrument_id(), None)
            .map_err(|reason| VenueDeny::new("VENUE_SYMBOL_UNKNOWN", reason, false))?;
        if !universe.contains(pdno.as_str()) {
            return Err(VenueDeny::new(
                "VENUE_INSTRUMENT_NOT_ELIGIBLE",
                format!(
                    "{} ({}) is not on the {} tradable list (generation {})",
                    order.instrument_id().as_str(),
                    pdno.as_str(),
                    universe.contest_id(),
                    universe.generation()
                ),
                false,
            ));
        }
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<Value, String> {
        let cash = self.cash_order(order)?;
        // The real body's own builder, on a placeholder account whose two
        // fields are then masked: the payload is the request field for field.
        let placeholder = PaperAccount::new("00000000", "00").map_err(|e| e.to_string())?;
        let request = cash_order_request(&placeholder, &cash).map_err(|e| e.to_string())?;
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
        let cash = match self.cash_order(order) {
            Ok(cash) => cash,
            Err(reason) => return BrokerSubmitOutcome::NotSent { reason },
        };
        self.activity
            .insert(order.instrument_id().as_str().to_string(), now_ns);
        let trade_date = kst_date(now_ns);
        match self.io.submit_cash(cash, self.config.submit_wait) {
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
                        if let Some(held) = self.orders.get_mut(&(trade_date, odno_key(&odno))) {
                            held.org_no = org_no.or(held.org_no.take());
                        }
                        BrokerSubmitOutcome::Accepted {
                            broker_order_id,
                            msg_cd,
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
        let Some(org_no) = order.org_no.clone() else {
            return BrokerCancelOutcome::NotSent {
                reason: "the order's branch number (KRX_FWDG_ORD_ORGNO) is not known".to_string(),
            };
        };
        let Ok(remaining) = u64::try_from(record.remaining().raw()) else {
            return BrokerCancelOutcome::NotSent {
                reason: "the remainder is out of range".to_string(),
            };
        };
        if remaining == 0 {
            return BrokerCancelOutcome::Answered(Vec::new());
        }
        self.activity
            .insert(order.instrument.as_str().to_string(), now_ns);
        let request = RvseCnclOrder {
            org_no,
            orig_odno: order.odno.clone(),
            action: RvseCnclAction::Cancel {
                original: order.price,
            },
            qty: RvseCnclQty::AllRemaining { qty: remaining },
        };
        match self.io.submit_rvsecncl(request, self.config.submit_wait) {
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
                    // and another attempt is the runner's decision.
                    OrderOutcome::Rejected { .. }
                    | OrderOutcome::RateLimited { .. }
                    | OrderOutcome::AuthFailed { .. }
                    | OrderOutcome::AccountExpired { .. } => {
                        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelRejected])
                    }
                }
            }
        }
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
        if handoff.account().market() != MarketId::Kr || self.tape.market() != MarketId::Kr {
            return Err("a KIS paper order is a KRX order priced on the KR tape".to_string());
        }
        let inputs = self
            .tape
            .market_inputs(handoff.order.instrument_id(), now_ns)?;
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
