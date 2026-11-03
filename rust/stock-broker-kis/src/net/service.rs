//! The paper broker as a service for execd (feature `net`): one I/O thread
//! that owns the [`KisPaperClient`], a synchronous handle the execd loop calls.
//! Only a build with feature `order` holds the order sender; without it every
//! send is refused before anything leaves ([`PaperService::order_capable`]),
//! so a binary that never sends orders is built without that code.
//!
//! # What runs on the thread
//!
//! A single-threaded tokio runtime with two tasks:
//!
//! * **REST worker** — the only user of the client, so every call shares one
//!   pacer ([`crate::pacing::PAPER_MIN_INTERVAL`], paper REST one per second).
//!   Between calls it takes, in this order: an order send (cash order or
//!   revise/cancel — a cancel or a sell ahead of any buy still queued), a
//!   queued query (a notice approval key, a daily-orders page set), then —
//!   when [`ServiceConfig::refresh_every`] has passed — one account refresh
//!   (KR: balance, buying power, then today's orders; US: the balance of NASD,
//!   NYSE and AMEX, the present balance, buying power, then today's orders —
//!   [`ServiceConfig::market`]), whose answers are kept as the
//!   [`AccountCache`] the caller reads. The caller's per-instrument questions
//!   are answered from that cache; they never become KIS calls. Today's orders
//!   (KR `VTTC0081R`, US `VTTS3035R`, the market's local date) are the
//!   broker's open-orders read: a row with `rmn_qty`/`nccs_qty` above zero
//!   still works (FIX-1025 A5). Each read's last failure is kept beside it
//!   ([`AccountCache::balance_failed`], [`AccountCache::orders_failed`]).
//!
//!   The cache keeps, per answer, the one before the newest too, and the
//!   caller reads it **as of** an instant ([`PaperService::account_cache_at`]):
//!   the newest answer received at or before it. An execd tick reads its
//!   clock first and the cache seconds later; with only the newest answer
//!   kept, an answer that landed in between hid the one before it and the
//!   tick saw none (FIX-1025 E6: KR 주문가능현금 `MISSING: no buying-power
//!   answer yet` on about one status line in five, 10-22..24).
//!
//!   A query never holds an order past one call: between the pages of a
//!   balance or a daily-orders query, and before any retry, a queued order
//!   preempts it ([`KisError::Preempted`]). A preempted balance is dropped
//!   whole (a picture straddling an order is no picture) and the refresh
//!   starts over right after the order; a preempted daily-orders query goes
//!   back to the head of the queries.
//! * **Notice supervisor** — runs [`super::notice::run_session`] for the HTS
//!   id, reconnecting after [`ServiceConfig::notice_backoff`], and keeps every
//!   decoded notice for the caller to drain. [`NoticeStatus::continuous_since_ns`]
//!   is the start of the current unbroken, accepted subscription: a reconnect,
//!   an undecodable line or a buffer overflow restarts it, because a notice may
//!   have been lost there.
//!
//! # One send, and a wait that cannot leave a send behind
//!
//! [`PaperService::submit_cash`] queues the order and waits at most `wait` for
//! its answer. Each request carries a phase the worker and the waiter race on
//! with a compare-and-swap: the worker moves `QUEUED → STARTED` before it
//! sends; a waiter that runs out of time moves `QUEUED → WITHDRAWN`. So a
//! request either was never sent ([`SendAnswer::Withdrawn`] — nothing left the
//! process) or was started and its answer is unknown to the waiter
//! ([`SendAnswer::Unanswered`]); the worker never sends a withdrawn request
//! later. An answer that arrives after its waiter gave up is kept as a
//! [`LateAnswer`] for reconciliation, never dropped. Nothing here resends: an
//! order POST is sent once ([`super::order`]).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::{Notify, oneshot};

use crate::config::{PaperCredentials, SubmitMode};
use crate::error::{KisError, bounded_msg};
use crate::inquiry::{BuyingPower, UsBuyingPower, UsPresentBalance};
use crate::market::{OverseasExchange, PaperMarket};
use crate::notice::{ApprovalKey, ExecutionNotice};
use crate::order::{
    CashOrder, OrderOutcome, Pdno, RvseCnclOrder, UsCancelOrder, UsOrder, UsSymbol,
};
use crate::secret::SecretString;
use crate::value::KisDecimal;
use crate::{host, wall_clock_ns};

use super::notice::{SessionEnd, SessionEvent, run_session};
#[cfg(feature = "order")]
use super::order::KisPaperOrderSender;
use super::{Balance, DailyCcld, KisPaperClient};

/// Why a send is refused by a build without the order sender.
pub const NO_ORDER_SENDER: &str =
    "this binary is built without the paper order sender (stock-broker-kis feature `order`)";

/// Most notices kept undrained; past it the oldest go and continuity restarts.
pub const MAX_BUFFERED_NOTICES: usize = 10_000;

/// Declared inputs of the service. Nothing defaults them.
#[derive(Clone, Debug)]
pub struct ServiceConfig {
    /// The account's market: its client's queries, orders and notice TR
    /// ([`crate::net::KisPaperClient::with_market`]).
    pub market: PaperMarket,
    /// How often the account cache is refreshed when no order waits (`[U]`:
    /// paper allows one REST call a second; a KR refresh is three calls, a US
    /// one six — three balances, the present balance, the buying power — and
    /// today's orders in both).
    pub refresh_every: Duration,
    /// The product and price the buying-power query (`VTTC8908R` KR,
    /// `VTTS3007R` US) is asked with; `None` asks no buying power at all.
    /// Whether paper's figure depends on them is `[U]` until a probe runs.
    pub buying_power_probe: Option<BuyingPowerProbe>,
    /// Pause before a notice reconnect.
    pub notice_backoff: Duration,
}

/// The product and price a buying-power query is asked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuyingPowerProbe {
    /// KR: a KRX code at whole 원.
    Kr {
        /// `PDNO`.
        pdno: Pdno,
        /// `ORD_UNPR`, whole 원.
        won: u64,
    },
    /// US: a symbol on its exchange at a dollar price.
    Us {
        /// `OVRS_EXCG_CD`.
        exchange: OverseasExchange,
        /// `ITEM_CD`, KIS spelling.
        symbol: UsSymbol,
        /// `OVRS_ORD_UNPR`, dollars.
        price: KisDecimal,
    },
}

impl BuyingPowerProbe {
    /// The deployment's `buying_power_probe = (code, price)` for `market`:
    /// KR `("005930", 70000)` — a KRX code at whole 원; US `("NASD:AAPL",
    /// 1_500_000)` — `EXCHANGE:SYMBOL` (KIS spelling, `BRK/B`) at a price at
    /// money scale `money_scale` (4: `1_500_000` = `$150.0000`).
    ///
    /// # Errors
    ///
    /// [`KisError::InvalidRequest`] for a code of the wrong shape, an
    /// exchange other than NASD/NYSE/AMEX, or a zero price.
    pub fn parse(
        market: PaperMarket,
        code: &str,
        price: u64,
        money_scale: u8,
    ) -> Result<BuyingPowerProbe, KisError> {
        let invalid = |reason: &str| KisError::InvalidRequest {
            field: "buying_power_probe",
            reason: reason.to_string(),
        };
        if price == 0 {
            return Err(invalid("the price must be positive"));
        }
        match market {
            PaperMarket::Kr => Ok(BuyingPowerProbe::Kr {
                pdno: Pdno::new(code)?,
                won: price,
            }),
            PaperMarket::Us => {
                let (exchange, symbol) = code
                    .split_once(':')
                    .ok_or_else(|| invalid("a US probe is EXCHANGE:SYMBOL (NASD:AAPL)"))?;
                let exchange = OverseasExchange::parse(exchange)
                    .ok_or_else(|| invalid("the exchange must be NASD, NYSE or AMEX"))?;
                let units =
                    i64::try_from(price).map_err(|_| invalid("the price is out of range"))?;
                let price = KisDecimal::from_units(units, money_scale)
                    .ok_or_else(|| invalid("the money scale is out of range"))?;
                Ok(BuyingPowerProbe::Us {
                    exchange,
                    symbol: UsSymbol::new(symbol)?,
                    price,
                })
            }
        }
    }

    /// The market whose account the probe is asked on.
    pub const fn market(&self) -> PaperMarket {
        match self {
            BuyingPowerProbe::Kr { .. } => PaperMarket::Kr,
            BuyingPowerProbe::Us { .. } => PaperMarket::Us,
        }
    }
}

/// A value and the wall instant (ns) it was received at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamped<T> {
    /// The value.
    pub value: T,
    /// When it arrived.
    pub at_ns: i64,
}

/// The newest account answers the worker received.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountCache {
    /// 주식잔고조회, every page.
    pub balance: Option<Stamped<Balance>>,
    /// 매수가능조회 for the configured probe (KR account).
    pub buying_power: Option<Stamped<BuyingPower>>,
    /// 해외주식 매수가능금액조회 for the configured probe (US account).
    pub us_buying_power: Option<Stamped<UsBuyingPower>>,
    /// 해외주식 체결기준현재잔고 — the USD deposit (US account).
    pub us_present_balance: Option<Stamped<UsPresentBalance>>,
    /// 주식일별주문체결조회 for one trade date (`YYYYMMDD`), the latest asked.
    pub daily_ccld: Option<Stamped<(String, DailyCcld)>>,
    /// Today's order rows (the market's local date, `YYYYMMDD`), read every
    /// refresh (module doc): the broker's open-orders read.
    pub today_orders: Option<Stamped<(String, DailyCcld)>>,
    /// The last balance read that failed (fixed reason), cleared by the next
    /// that answers: `None` = the latest balance read answered.
    pub balance_failed: Option<Stamped<String>>,
    /// The last today's-orders read that failed, cleared by the next that
    /// answers.
    pub orders_failed: Option<Stamped<String>>,
    /// The last query failure (fixed reason, no account identity).
    pub last_error: Option<Stamped<String>>,
    /// When the worker last began an account refresh (wall ns; a preempted one starts over and
    /// begins again): with [`AccountCache::refresh_done_ns`], what a read past its freshness
    /// bound is told by — begun long ago and not done is a slow broker, none begun since the
    /// last done is the lane given to orders and queries (OVERHAUL-1103: the KR paper account
    /// went `STALE` 90 times on 11-02/03 and nothing said why).
    pub refresh_started_ns: Option<i64>,
    /// When the worker last finished an account refresh (every read answered or failed).
    pub refresh_done_ns: Option<i64>,
}

impl AccountCache {
    /// The cache as of `now_ns` (module doc, FIX-1025 E6): each answer the
    /// newest of `self` (the newest received) and `prior` (the one before it)
    /// received at or before `now_ns`; none when both are later. The failure
    /// marks are the newest at or before `now_ns` too.
    pub fn as_of(&self, prior: &AccountCache, now_ns: i64) -> AccountCache {
        fn pick<T: Clone>(
            latest: &Option<Stamped<T>>,
            prior: &Option<Stamped<T>>,
            now_ns: i64,
        ) -> Option<Stamped<T>> {
            [latest, prior]
                .into_iter()
                .flatten()
                .find(|answer| answer.at_ns <= now_ns)
                .cloned()
        }
        AccountCache {
            balance: pick(&self.balance, &prior.balance, now_ns),
            buying_power: pick(&self.buying_power, &prior.buying_power, now_ns),
            us_buying_power: pick(&self.us_buying_power, &prior.us_buying_power, now_ns),
            us_present_balance: pick(&self.us_present_balance, &prior.us_present_balance, now_ns),
            daily_ccld: pick(&self.daily_ccld, &prior.daily_ccld, now_ns),
            today_orders: pick(&self.today_orders, &prior.today_orders, now_ns),
            balance_failed: self
                .balance_failed
                .clone()
                .filter(|failed| failed.at_ns <= now_ns),
            orders_failed: self
                .orders_failed
                .clone()
                .filter(|failed| failed.at_ns <= now_ns),
            last_error: self.last_error.clone(),
            refresh_started_ns: self.refresh_started_ns.filter(|at| *at <= now_ns),
            refresh_done_ns: self.refresh_done_ns.filter(|at| *at <= now_ns),
        }
    }
}

/// Puts `value` in `latest`, the answer it replaces in `prior`
/// ([`AccountCache::as_of`]).
pub(crate) fn put<T>(
    latest: &mut Option<Stamped<T>>,
    prior: &mut Option<Stamped<T>>,
    value: Stamped<T>,
) {
    if let Some(replaced) = latest.replace(value) {
        *prior = Some(replaced);
    }
}

/// The notice channel's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoticeStatus {
    /// A notice session runs at all (an HTS id is configured).
    pub enabled: bool,
    /// The current session's subscription was accepted and is open.
    pub connected: bool,
    /// Start of the current unbroken, accepted subscription (module doc).
    pub continuous_since_ns: Option<i64>,
    /// Sessions accepted so far.
    pub sessions: u64,
    /// Undecodable data lines so far.
    pub undecodable: u64,
    /// Notices of another account under the same HTS id, dropped.
    pub foreign: u64,
    /// The last failure (fixed reason).
    pub last_error: Option<Stamped<String>>,
    /// Why [`NoticeStatus::continuous_since_ns`] last restarted, and when: an
    /// undecodable line (its fixed reason — counts and codes, never frame
    /// content), a buffer overflow, a second subscribe acknowledgement inside
    /// one session, or the end of a session. A break while the socket stays
    /// connected was visible only as a moved `continuous_since_ns`
    /// (2026-10-21: the first paper order's notices broke continuity twice
    /// and nothing said why); `last_error` is also the approval's and the
    /// session end's, so it cannot carry this.
    pub last_break: Option<Stamped<String>>,
    /// KIS refused the latest subscribe (`rt_cd != "0"`): its code and
    /// message. Cleared by the next accepted subscribe. A refusal is followed
    /// by the server dropping the socket, so `last_error` alone would end up
    /// naming only the drop.
    pub refused: Option<Stamped<NoticeRefusal>>,
}

/// A refused notice subscribe: what KIS said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeRefusal {
    /// `msg_cd`, e.g. `OPSP0017`.
    pub msg_cd: Option<String>,
    /// `msg1`, bounded (`error::bounded_msg`), e.g. `ERROR : htsid가잘못되었습니다`.
    pub msg: Option<String>,
}

impl NoticeRefusal {
    /// `OPSP0017: ERROR : htsid가잘못되었습니다` (a missing part reads `-`).
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "{}: {}",
            self.msg_cd.as_deref().unwrap_or("-"),
            self.msg.as_deref().unwrap_or("-")
        )
    }
}

/// One notice and the wall instant (ns) it was received at.
#[derive(Clone, Debug)]
pub struct StampedNotice {
    /// The notice.
    pub notice: ExecutionNotice,
    /// When it arrived.
    pub received_at_ns: i64,
}

/// The answer to a send whose waiter had already given up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateAnswer {
    /// The request ([`SendAnswer`] names it).
    pub request: u64,
    /// What KIS answered, or why it was refused before sending.
    pub answer: Result<OrderOutcome, String>,
}

/// What one send became, as its waiter saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendAnswer {
    /// The send ran: KIS's answer ([`OrderOutcome`], an ambiguous one
    /// included), or `Err` — refused before anything was sent (no token, the
    /// host check, a malformed body, `KIS_PAPER_SUBMIT=0`).
    Answered {
        /// The request.
        request: u64,
        /// The answer.
        answer: Result<OrderOutcome, String>,
    },
    /// The wait ran out before the worker started the request, and the
    /// worker will never start it: nothing was sent.
    Withdrawn {
        /// The request.
        request: u64,
    },
    /// The worker started the request and the wait ran out before its
    /// answer: it may have reached KIS. The answer, when it comes, is a
    /// [`LateAnswer`].
    Unanswered {
        /// The request.
        request: u64,
    },
}

const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const WITHDRAWN: u8 = 2;

#[derive(Default)]
struct Slot {
    answer: Option<Result<OrderOutcome, String>>,
    abandoned: bool,
}

struct Ticket {
    phase: AtomicU8,
    slot: Mutex<Slot>,
    ready: Condvar,
}

// Without the order sender (`order`) a job is refused unread.
#[cfg_attr(not(feature = "order"), allow(dead_code))]
enum OrderKind {
    Cash(CashOrder),
    RvseCncl(RvseCnclOrder),
    Us(UsOrder),
    UsCancel(UsCancelOrder),
}

impl OrderKind {
    /// A cancel or a sell: what reduces risk goes before a buy.
    fn urgent(&self) -> bool {
        match self {
            OrderKind::Cash(order) => order.side == crate::order::OrderSide::Sell,
            OrderKind::Us(order) => order.side == crate::order::OrderSide::Sell,
            OrderKind::RvseCncl(_) | OrderKind::UsCancel(_) => true,
        }
    }
}

struct OrderJob {
    request: u64,
    kind: OrderKind,
    ticket: Arc<Ticket>,
}

enum Query {
    Approval(oneshot::Sender<Result<ApprovalKey, String>>),
    DailyCcld(String),
}

#[derive(Default)]
struct State {
    orders: VecDeque<OrderJob>,
    queries: VecDeque<Query>,
    cache: AccountCache,
    /// Per answer, the one [`State::cache`] replaced (`AccountCache::as_of`).
    prior: AccountCache,
    notices: VecDeque<StampedNotice>,
    status: NoticeStatus,
    late: Vec<LateAnswer>,
    next_request: u64,
}

struct Shared {
    state: Mutex<State>,
    notify: Notify,
    stop: AtomicBool,
    /// `KIS_PAPER_SUBMIT` of the client's credentials.
    submit: SubmitMode,
    /// Test seam: while set, the worker starts no order.
    #[cfg(test)]
    hold: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_ns() -> i64 {
    wall_clock_ns().unwrap_or(0)
}

/// The paper broker service (module doc).
pub struct PaperService {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for PaperService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaperService").finish_non_exhaustive()
    }
}

impl PaperService {
    /// Starts the service for `credentials`' paper account: the client
    /// ([`KisPaperClient::new`], token cache in `token_cache_dir`), the REST
    /// worker and — when the credentials name an HTS id — the notice session.
    ///
    /// # Errors
    ///
    /// [`KisError::Transport`] when the client or the thread cannot be built.
    pub fn start(
        credentials: &PaperCredentials,
        token_cache_dir: Option<&Path>,
        config: ServiceConfig,
    ) -> Result<PaperService, KisError> {
        let client = KisPaperClient::new(credentials, token_cache_dir)?.with_market(config.market);
        PaperService::spawn(client, credentials.hts_id().cloned(), config)
    }

    pub(crate) fn spawn(
        client: KisPaperClient,
        hts_id: Option<SecretString>,
        config: ServiceConfig,
    ) -> Result<PaperService, KisError> {
        if client.market() != config.market
            || config
                .buying_power_probe
                .as_ref()
                .is_some_and(|probe| probe.market() != config.market)
        {
            return Err(KisError::InvalidRequest {
                field: "market",
                reason: "the client, the probe and the service name different markets".to_string(),
            });
        }
        let mut client = client;
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            notify: Notify::new(),
            stop: AtomicBool::new(false),
            submit: client.submit_mode(),
            #[cfg(test)]
            hold: AtomicBool::new(false),
        });
        let waiting = Arc::downgrade(&shared);
        client.set_preempt(Arc::new(move || {
            waiting
                .upgrade()
                .is_some_and(|shared| order_waiting(&shared))
        }));
        lock(&shared.state).status.enabled = hts_id.is_some();
        let thread_shared = shared.clone();
        let thread = std::thread::Builder::new()
            .name("kis-paper-io".to_string())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => runtime.block_on(run(thread_shared, client, hts_id, config)),
                    Err(_) => {
                        let mut state = lock(&thread_shared.state);
                        state.cache.last_error = Some(Stamped {
                            value: "the I/O runtime could not be built".to_string(),
                            at_ns: now_ns(),
                        });
                    }
                }
            })
            .map_err(|_| KisError::Transport {
                tr_id: "-",
                stage: "starting the I/O thread",
            })?;
        Ok(PaperService {
            shared,
            thread: Some(thread),
        })
    }

    /// Whether this service can send an order at all: a build with the order
    /// sender (feature `order`) and credentials that allow submission
    /// (`KIS_PAPER_SUBMIT=1`). `Err` with why otherwise — every send is then
    /// refused before anything leaves.
    ///
    /// # Errors
    ///
    /// The reason no order can be sent.
    pub fn order_capable(&self) -> Result<(), String> {
        if !cfg!(feature = "order") {
            return Err(NO_ORDER_SENDER.to_string());
        }
        if self.shared.submit != SubmitMode::Submit {
            return Err(KisError::SubmitDisabled.to_string());
        }
        Ok(())
    }

    /// Sends one cash order and waits at most `wait` (module doc).
    pub fn submit_cash(&self, order: CashOrder, wait: Duration) -> SendAnswer {
        self.send(OrderKind::Cash(order), wait)
    }

    /// Sends one revise/cancel and waits at most `wait` (module doc).
    pub fn submit_rvsecncl(&self, order: RvseCnclOrder, wait: Duration) -> SendAnswer {
        self.send(OrderKind::RvseCncl(order), wait)
    }

    /// Sends one US limit order and waits at most `wait` (module doc). On a
    /// KR account it is refused before anything leaves.
    pub fn submit_us(&self, order: UsOrder, wait: Duration) -> SendAnswer {
        self.send(OrderKind::Us(order), wait)
    }

    /// Sends one US cancel and waits at most `wait` (module doc). On a KR
    /// account it is refused before anything leaves.
    pub fn submit_us_cancel(&self, order: UsCancelOrder, wait: Duration) -> SendAnswer {
        self.send(OrderKind::UsCancel(order), wait)
    }

    fn send(&self, kind: OrderKind, wait: Duration) -> SendAnswer {
        let ticket = Arc::new(Ticket {
            phase: AtomicU8::new(QUEUED),
            slot: Mutex::new(Slot::default()),
            ready: Condvar::new(),
        });
        let request = {
            let mut state = lock(&self.shared.state);
            state.next_request += 1;
            let request = state.next_request;
            // A cancel or a sell goes ahead of every buy still queued (never
            // ahead of another cancel or sell: those keep their order).
            let at = if kind.urgent() {
                state
                    .orders
                    .iter()
                    .position(|job| !job.kind.urgent())
                    .unwrap_or(state.orders.len())
            } else {
                state.orders.len()
            };
            state.orders.insert(
                at,
                OrderJob {
                    request,
                    kind,
                    ticket: ticket.clone(),
                },
            );
            request
        };
        self.shared.notify.notify_one();
        let deadline = std::time::Instant::now() + wait;
        let mut slot = lock(&ticket.slot);
        loop {
            if let Some(answer) = slot.answer.take() {
                return SendAnswer::Answered { request, answer };
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                break;
            }
            slot = ticket
                .ready
                .wait_timeout(slot, deadline - now)
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
        if ticket
            .phase
            .compare_exchange(QUEUED, WITHDRAWN, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return SendAnswer::Withdrawn { request };
        }
        if let Some(answer) = slot.answer.take() {
            return SendAnswer::Answered { request, answer };
        }
        slot.abandoned = true;
        SendAnswer::Unanswered { request }
    }

    /// The newest account answers.
    pub fn account_cache(&self) -> AccountCache {
        lock(&self.shared.state).cache.clone()
    }

    /// The account answers as of `now_ns` ([`AccountCache::as_of`]): what a
    /// caller deciding at `now_ns` may use.
    pub fn account_cache_at(&self, now_ns: i64) -> AccountCache {
        let state = lock(&self.shared.state);
        state.cache.as_of(&state.prior, now_ns)
    }

    /// Asks for the daily orders of `trade_date` (`YYYYMMDD`) at the worker's
    /// next free turn; the answer lands in [`AccountCache::daily_ccld`]. A
    /// request already queued for the date is not queued twice.
    pub fn request_daily_ccld(&self, trade_date: &str) {
        let mut state = lock(&self.shared.state);
        let queued = state
            .queries
            .iter()
            .any(|query| matches!(query, Query::DailyCcld(date) if date == trade_date));
        if !queued {
            state
                .queries
                .push_back(Query::DailyCcld(trade_date.to_string()));
        }
        drop(state);
        self.shared.notify.notify_one();
    }

    /// Every notice received since the last drain, in arrival order.
    pub fn drain_notices(&self) -> Vec<StampedNotice> {
        lock(&self.shared.state).notices.drain(..).collect()
    }

    /// The notice channel's state.
    pub fn notice_status(&self) -> NoticeStatus {
        lock(&self.shared.state).status.clone()
    }

    /// Answers that arrived after their waiter gave up, since the last take.
    pub fn take_late_answers(&self) -> Vec<LateAnswer> {
        std::mem::take(&mut lock(&self.shared.state).late)
    }

    #[cfg(test)]
    #[cfg_attr(not(feature = "order"), allow(dead_code))]
    pub(crate) fn hold(&self, held: bool) {
        self.shared.hold.store(held, Ordering::Release);
        self.shared.notify.notify_one();
    }
}

impl Drop for PaperService {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.notify.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn run(
    shared: Arc<Shared>,
    client: KisPaperClient,
    hts_id: Option<SecretString>,
    config: ServiceConfig,
) {
    let cano = client.account().cano().clone();
    let market = client.market();
    let notices = hts_id.map(|hts_id| {
        tokio::spawn(notice_loop(
            shared.clone(),
            hts_id,
            cano,
            market,
            config.notice_backoff,
        ))
    });
    worker(shared, client, config).await;
    if let Some(task) = notices {
        task.abort();
    }
}

/// Whether an order waits that the worker may start now.
fn order_waiting(shared: &Shared) -> bool {
    #[cfg(test)]
    {
        if shared.hold.load(Ordering::Acquire) {
            return false;
        }
    }
    !lock(&shared.state).orders.is_empty()
}

fn next_order(shared: &Shared) -> Option<OrderJob> {
    #[cfg(test)]
    {
        if shared.hold.load(Ordering::Acquire) {
            return None;
        }
    }
    lock(&shared.state).orders.pop_front()
}

async fn worker(shared: Arc<Shared>, mut client: KisPaperClient, config: ServiceConfig) {
    let mut next_refresh = tokio::time::Instant::now();
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        if let Some(job) = next_order(&shared) {
            if job
                .ticket
                .phase
                .compare_exchange(QUEUED, STARTED, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                continue;
            }
            let answer = send_order(&mut client, &job.kind).await;
            deliver(&shared, &job, answer);
            continue;
        }
        let query = lock(&shared.state).queries.pop_front();
        if let Some(query) = query {
            match query {
                Query::Approval(reply) => {
                    let _ = reply.send(client.approval_key().await.map_err(|e| e.to_string()));
                }
                Query::DailyCcld(date) => {
                    let answer = client.inquire_daily_ccld(&date, &date).await;
                    let at_ns = now_ns();
                    let mut state = lock(&shared.state);
                    match answer {
                        Ok(ccld) => {
                            let state = &mut *state;
                            put(
                                &mut state.cache.daily_ccld,
                                &mut state.prior.daily_ccld,
                                Stamped {
                                    value: (date, ccld),
                                    at_ns,
                                },
                            );
                        }
                        // Gave way to an order: asked again right after it.
                        Err(KisError::Preempted { .. }) => {
                            state.queries.push_front(Query::DailyCcld(date));
                        }
                        Err(error) => {
                            state.cache.last_error = Some(Stamped {
                                value: error.to_string(),
                                at_ns,
                            });
                        }
                    }
                }
            }
            continue;
        }
        if tokio::time::Instant::now() >= next_refresh {
            // A refresh an order preempted starts over right after it.
            if refresh(&shared, &mut client, &config).await {
                next_refresh = tokio::time::Instant::now() + config.refresh_every;
            }
            continue;
        }
        tokio::select! {
            () = shared.notify.notified() => {}
            () = tokio::time::sleep_until(next_refresh) => {}
        }
    }
}

/// Sends one order through the client's order sender — or, in a build without
/// one, refuses it before anything leaves.
#[cfg(feature = "order")]
async fn send_order(client: &mut KisPaperClient, kind: &OrderKind) -> Result<OrderOutcome, String> {
    match KisPaperOrderSender::new(client) {
        Err(error) => Err(error),
        Ok(mut sender) => match kind {
            OrderKind::Cash(order) => sender.submit_cash_order(order).await,
            OrderKind::RvseCncl(order) => sender.submit_rvsecncl(order).await,
            OrderKind::Us(order) => sender.submit_us_order(order).await,
            OrderKind::UsCancel(order) => sender.submit_us_cancel(order).await,
        },
    }
    .map_err(|error| error.to_string())
}

/// Sends one order through the client's order sender — or, in a build without
/// one, refuses it before anything leaves.
#[cfg(not(feature = "order"))]
async fn send_order(
    _client: &mut KisPaperClient,
    _kind: &OrderKind,
) -> Result<OrderOutcome, String> {
    Err(NO_ORDER_SENDER.to_string())
}

/// Hands `answer` to the job's waiter, or keeps it as a late answer when the
/// waiter already gave up.
fn deliver(shared: &Shared, job: &OrderJob, answer: Result<OrderOutcome, String>) {
    let mut slot = lock(&job.ticket.slot);
    if slot.abandoned {
        drop(slot);
        lock(&shared.state).late.push(LateAnswer {
            request: job.request,
            answer,
        });
        return;
    }
    slot.answer = Some(answer);
    job.ticket.ready.notify_all();
}

/// One account refresh; `false` when an order preempted it (it is then
/// started over right after the order, module doc). A failed answer keeps the
/// previous one in the cache (a US balance is whole only when NASD, NYSE and
/// AMEX all answered, `KisPaperClient::inquire_us_balance`), its error in
/// `last_error` — and, for the balance and today's orders, in their own
/// failure mark until the next answer.
async fn refresh(shared: &Shared, client: &mut KisPaperClient, config: &ServiceConfig) -> bool {
    lock(&shared.state).cache.refresh_started_ns = Some(now_ns());
    let done = refresh_reads(shared, client, config).await;
    if done {
        lock(&shared.state).cache.refresh_done_ns = Some(now_ns());
    }
    done
}

/// The reads of one account refresh ([`refresh`]); `false` when an order preempted it.
async fn refresh_reads(
    shared: &Shared,
    client: &mut KisPaperClient,
    config: &ServiceConfig,
) -> bool {
    let balance = client.inquire_balance().await;
    if !keep(
        shared,
        balance,
        |cache| &mut cache.balance,
        Some(balance_mark as Mark),
    ) {
        return false;
    }
    // An order that arrived meanwhile goes before the next query.
    if order_waiting(shared) {
        return false;
    }
    if config.market == PaperMarket::Us {
        let present = client.inquire_us_present_balance().await;
        if !keep(
            shared,
            present,
            |cache| &mut cache.us_present_balance,
            NO_MARK,
        ) {
            return false;
        }
        if order_waiting(shared) {
            return false;
        }
    }
    let answered = match &config.buying_power_probe {
        None => true,
        Some(BuyingPowerProbe::Kr { pdno, won }) => {
            let power = client.inquire_buying_power(pdno, *won).await;
            keep(shared, power, |cache| &mut cache.buying_power, NO_MARK)
        }
        Some(BuyingPowerProbe::Us {
            exchange,
            symbol,
            price,
        }) => {
            let power = client
                .inquire_us_buying_power(*exchange, symbol, *price)
                .await;
            keep(shared, power, |cache| &mut cache.us_buying_power, NO_MARK)
        }
    };
    if !answered || order_waiting(shared) {
        return false;
    }
    // Today's orders: the broker's open-orders read (module doc).
    let Some(today) = config.market.local_date(now_ns()) else {
        return true;
    };
    let orders = client
        .inquire_daily_ccld(&today, &today)
        .await
        .map(|rows| (today, rows));
    keep(
        shared,
        orders,
        |cache| &mut cache.today_orders,
        Some(orders_mark as Mark),
    )
}

/// [`AccountCache::balance_failed`].
fn balance_mark(cache: &mut AccountCache) -> &mut Option<Stamped<String>> {
    &mut cache.balance_failed
}

/// [`AccountCache::orders_failed`].
fn orders_mark(cache: &mut AccountCache) -> &mut Option<Stamped<String>> {
    &mut cache.orders_failed
}

/// The slot of one answer in the cache.
type CacheSlot<T> = fn(&mut AccountCache) -> &mut Option<Stamped<T>>;
/// The failure mark of a read ([`AccountCache::balance_failed`]).
type Mark = fn(&mut AccountCache) -> &mut Option<Stamped<String>>;
/// A read with no failure mark of its own.
const NO_MARK: Option<Mark> = None;

/// Puts one query's answer in its `slot` (the answer it replaces kept as
/// prior, [`AccountCache::as_of`]) and clears its failure `mark`, or puts its
/// error in `last_error` and the `mark` (the previous answer stays); `false`
/// when an order preempted it.
fn keep<T>(
    shared: &Shared,
    answer: Result<T, KisError>,
    slot: CacheSlot<T>,
    mark: Option<Mark>,
) -> bool {
    let at_ns = now_ns();
    let mut state = lock(&shared.state);
    let state = &mut *state;
    match answer {
        Ok(value) => {
            put(
                slot(&mut state.cache),
                slot(&mut state.prior),
                Stamped { value, at_ns },
            );
            if let Some(mark) = mark {
                *mark(&mut state.cache) = None;
            }
        }
        Err(KisError::Preempted { .. }) => return false,
        Err(error) => {
            let failed = Stamped {
                value: error.to_string(),
                at_ns,
            };
            if let Some(mark) = mark {
                *mark(&mut state.cache) = Some(failed.clone());
            }
            state.cache.last_error = Some(failed);
        }
    }
    true
}

/// Restarts the notice channel's continuity: whatever happens before `at_ns`
/// may have been missed.
fn break_continuity(status: &mut NoticeStatus, reason: String, at_ns: i64) {
    status.continuous_since_ns = status.connected.then_some(at_ns);
    status.last_break = Some(Stamped {
        value: reason.clone(),
        at_ns,
    });
    status.last_error = Some(Stamped {
        value: reason,
        at_ns,
    });
}

/// Applies one event of a running notice session to the channel's state and
/// the undrained notices: the accepted subscription starts continuity, a
/// refusal is kept past the drop that follows it (`refused_here`), a notice of
/// another account is counted and dropped ([`ours`]), and every event after
/// which a notice may have been lost restarts continuity with its reason
/// ([`NoticeStatus::last_break`]).
fn note_session_event(
    status: &mut NoticeStatus,
    notices: &mut VecDeque<StampedNotice>,
    refused_here: &mut Option<String>,
    cano: &SecretString,
    event: SessionEvent,
    at_ns: i64,
) {
    match event {
        SessionEvent::Subscribed {
            accepted,
            msg_cd,
            msg,
        } => {
            if accepted && status.connected {
                // KIS acknowledged a subscription this session already
                // holds. Nothing says no notice was lost around it, so it
                // restarts continuity like any other doubt — with its code,
                // so it can be told apart from an undecodable line.
                break_continuity(
                    status,
                    format!(
                        "a second subscribe acknowledgement in one session ({})",
                        msg_cd.as_deref().unwrap_or("-")
                    ),
                    at_ns,
                );
                status.refused = None;
                *refused_here = None;
                return;
            }
            status.connected = accepted;
            if accepted {
                status.sessions += 1;
                status.continuous_since_ns = Some(at_ns);
                status.refused = None;
                *refused_here = None;
            } else {
                let refusal = NoticeRefusal {
                    msg_cd,
                    msg: msg.as_deref().map(bounded_msg),
                };
                let reason = format!("subscription refused ({})", refusal.describe());
                *refused_here = Some(reason.clone());
                status.refused = Some(Stamped {
                    value: refusal,
                    at_ns,
                });
                break_continuity(status, reason, at_ns);
            }
        }
        SessionEvent::Notice(notice) if !ours(&notice, cano) => {
            status.foreign += 1;
        }
        SessionEvent::Notice(notice) => {
            if notices.len() >= MAX_BUFFERED_NOTICES {
                notices.pop_front();
                break_continuity(status, "notice buffer overflow".to_string(), at_ns);
            }
            notices.push_back(StampedNotice {
                notice: *notice,
                received_at_ns: at_ns,
            });
        }
        SessionEvent::Undecodable(reason) => {
            status.undecodable += 1;
            break_continuity(
                status,
                format!("an undecodable notice line: {reason}"),
                at_ns,
            );
        }
    }
}

/// The end of a notice session (`ended`, a fixed reason; a refusal earlier in
/// the session leads it): the channel is down and continuity is gone until the
/// next accepted subscription.
fn note_session_end(
    status: &mut NoticeStatus,
    refused_here: Option<String>,
    ended: String,
    at_ns: i64,
) {
    status.connected = false;
    status.continuous_since_ns = None;
    let reason = match refused_here {
        Some(refusal) => format!("{refusal}; then {ended}"),
        None => ended,
    };
    status.last_break = Some(Stamped {
        value: format!("the session ended: {reason}"),
        at_ns,
    });
    status.last_error = Some(Stamped {
        value: reason,
        at_ns,
    });
}

/// Whether a notice is this service's account's. One HTS id may hold several
/// paper accounts, and a notice of another is not this account's fill: a
/// notice whose `ACNT_NO` does not begin with this account's `CANO` is
/// dropped (and counted). Whether paper sends `ACNT_NO` as the 8-digit `CANO`
/// or with the product code appended is `[U]`; both begin with the `CANO`. A
/// notice with no account at all cannot be told apart and is kept.
fn ours(notice: &ExecutionNotice, cano: &SecretString) -> bool {
    notice
        .acnt_no
        .as_ref()
        .is_none_or(|account| account.expose().trim().starts_with(cano.expose()))
}

async fn notice_loop(
    shared: Arc<Shared>,
    hts_id: SecretString,
    cano: SecretString,
    market: PaperMarket,
    backoff: Duration,
) {
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        let (reply, answer) = oneshot::channel();
        lock(&shared.state)
            .queries
            .push_back(Query::Approval(reply));
        shared.notify.notify_one();
        let approval = match answer.await {
            Ok(Ok(approval)) => Some(approval),
            Ok(Err(error)) => {
                let mut state = lock(&shared.state);
                break_continuity(&mut state.status, error, now_ns());
                None
            }
            Err(_) => return,
        };
        if let Some(approval) = approval {
            let url = host::paper_notice_ws_url();
            // A refusal in this session: kept in `last_error` past the drop
            // that follows it.
            let mut refused_here: Option<String> = None;
            let ended = run_session(&url, &approval, &hts_id, market, &shared.stop, |event| {
                let at_ns = now_ns();
                let mut state = lock(&shared.state);
                let state = &mut *state;
                note_session_event(
                    &mut state.status,
                    &mut state.notices,
                    &mut refused_here,
                    &cano,
                    event,
                    at_ns,
                );
            })
            .await;
            let at_ns = now_ns();
            let mut state = lock(&shared.state);
            let ended = match ended {
                Ok(SessionEnd::Stopped) => {
                    state.status.connected = false;
                    state.status.continuous_since_ns = None;
                    return;
                }
                Ok(SessionEnd::ClosedByServer) => "closed by the server".to_string(),
                Err(error) => error.to_string(),
            };
            note_session_end(&mut state.status, refused_here, ended, at_ns);
        }
        tokio::time::sleep(backoff).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::{
        NoticeStatus, SessionEvent, StampedNotice, note_session_end, note_session_event, ours,
    };
    use crate::notice::{ExecutionNotice, NoticeKind};
    use crate::secret::SecretString;

    fn accepted() -> SessionEvent {
        SessionEvent::Subscribed {
            accepted: true,
            msg_cd: Some("OPSP0000".to_string()),
            msg: Some("SUBSCRIBE SUCCESS".to_string()),
        }
    }

    /// 2026-10-21: the first paper order's notices moved
    /// `continuous_since_ns` while the socket stayed connected, and nothing
    /// recorded why. Each in-session break now names its cause, and the
    /// session's end does not erase a break the caller has not seen.
    #[test]
    fn a_break_while_connected_names_its_cause() {
        let cano = SecretString::new("50123456").expect("cano");
        let mut status = NoticeStatus::default();
        let mut notices: VecDeque<StampedNotice> = VecDeque::new();
        let mut refused = None;
        let mut feed = |status: &mut NoticeStatus, event, at_ns| {
            note_session_event(status, &mut notices, &mut refused, &cano, event, at_ns);
        };
        feed(&mut status, accepted(), 100);
        assert!(status.connected);
        assert_eq!(status.continuous_since_ns, Some(100));
        assert_eq!(status.sessions, 1);
        assert!(
            status.last_break.is_none(),
            "the first subscription is no break"
        );

        feed(
            &mut status,
            SessionEvent::Undecodable("notice: 23 fields for 1 record(s) of 26".to_string()),
            200,
        );
        assert!(
            status.connected,
            "an undecodable line does not drop the socket"
        );
        assert_eq!(status.continuous_since_ns, Some(200));
        assert_eq!(status.undecodable, 1);
        let broke = status.last_break.clone().expect("named");
        assert_eq!(broke.at_ns, 200);
        assert_eq!(
            broke.value,
            "an undecodable notice line: notice: 23 fields for 1 record(s) of 26"
        );

        // A second acknowledgement inside the session: told apart by its code.
        feed(&mut status, accepted(), 300);
        assert_eq!(status.continuous_since_ns, Some(300));
        assert_eq!(status.sessions, 1, "not a new session");
        assert_eq!(
            status.last_break.as_ref().map(|b| b.value.as_str()),
            Some("a second subscribe acknowledgement in one session (OPSP0000)")
        );

        note_session_end(
            &mut status,
            None,
            "websocket: receiving (protocol reset without closing handshake)".to_string(),
            400,
        );
        assert!(!status.connected && status.continuous_since_ns.is_none());
        assert_eq!(
            status.last_break.as_ref().map(|b| b.value.as_str()),
            Some(
                "the session ended: websocket: receiving (protocol reset without closing handshake)"
            )
        );
        assert_eq!(
            status.last_error.as_ref().map(|e| e.value.as_str()),
            Some("websocket: receiving (protocol reset without closing handshake)")
        );

        // The next session starts continuity again; the break stays named.
        feed(&mut status, accepted(), 500);
        assert_eq!(status.sessions, 2);
        assert_eq!(status.continuous_since_ns, Some(500));
        assert_eq!(status.last_break.as_ref().map(|b| b.at_ns), Some(400));
    }

    /// A refused subscribe leads the drop that follows it, in `last_error`
    /// and in the break.
    #[test]
    fn a_refusal_leads_the_session_end() {
        let cano = SecretString::new("50123456").expect("cano");
        let mut status = NoticeStatus::default();
        let mut notices: VecDeque<StampedNotice> = VecDeque::new();
        let mut refused = None;
        note_session_event(
            &mut status,
            &mut notices,
            &mut refused,
            &cano,
            SessionEvent::Subscribed {
                accepted: false,
                msg_cd: Some("OPSP0017".to_string()),
                msg: Some("ERROR : htsid가잘못되었습니다".to_string()),
            },
            10,
        );
        assert!(!status.connected && status.continuous_since_ns.is_none());
        assert!(status.refused.is_some());
        note_session_end(&mut status, refused, "closed by the server".to_string(), 20);
        let expected = "subscription refused (OPSP0017: ERROR : htsid가잘못되었습니다); then closed by the server";
        assert_eq!(
            status.last_error.as_ref().map(|e| e.value.as_str()),
            Some(expected)
        );
        assert_eq!(
            status.last_break.as_ref().map(|b| b.value.clone()),
            Some(format!("the session ended: {expected}"))
        );
    }

    /// Our notices are kept in arrival order; another account's are counted
    /// and dropped, and neither breaks continuity.
    #[test]
    fn notices_are_kept_or_counted_without_a_break() {
        let cano = SecretString::new("50123456").expect("cano");
        let mut status = NoticeStatus::default();
        let mut notices: VecDeque<StampedNotice> = VecDeque::new();
        let mut refused = None;
        note_session_event(
            &mut status,
            &mut notices,
            &mut refused,
            &cano,
            accepted(),
            1,
        );
        for (at, account) in [(2, "5012345601"), (3, "50999999")] {
            note_session_event(
                &mut status,
                &mut notices,
                &mut refused,
                &cano,
                SessionEvent::Notice(Box::new(notice(Some(account)))),
                at,
            );
        }
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].received_at_ns, 2);
        assert_eq!(status.foreign, 1);
        assert_eq!(status.continuous_since_ns, Some(1));
        assert!(status.last_break.is_none());
    }

    fn notice(account: Option<&str>) -> ExecutionNotice {
        ExecutionNotice {
            cust_id: None,
            acnt_no: account.and_then(SecretString::new),
            acnt_name: None,
            kind: NoticeKind::Fill,
            order_no: "1".to_string(),
            orig_order_no: String::new(),
            side_code: "02".to_string(),
            receipt_code: String::new(),
            order_kind: String::new(),
            order_cond: String::new(),
            symbol: "005930".to_string(),
            filled_qty: Some(1),
            filled_price: None,
            filled_price_alt: None,
            fill_time: String::new(),
            refused_code: String::new(),
            accept_code: String::new(),
            branch_no: String::new(),
            order_qty: Some(1),
            order_price: None,
            exchange_code: String::new(),
            cntg_isnm40: String::new(),
        }
    }

    #[test]
    fn a_notice_of_another_account_under_the_same_hts_id_is_not_ours() {
        let cano = SecretString::new("50123456").expect("cano");
        assert!(ours(&notice(Some("50123456")), &cano));
        assert!(
            ours(&notice(Some("5012345601")), &cano),
            "CANO + product code"
        );
        assert!(!ours(&notice(Some("50999999")), &cano));
        assert!(!ours(&notice(Some("40123456")), &cano));
        assert!(
            ours(&notice(None), &cano),
            "no account: cannot be told apart"
        );
    }
}
