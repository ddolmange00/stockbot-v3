//! The production [`TossBrokerIo`]: the **one** module of stock-host that
//! names `stock-broker-toss` (feature `toss-live`; the order writes need
//! `toss-live-order`, which turns on the client's `order-submit`). A change of
//! the client's names touches this file and nothing else.
//!
//! # What this file uses of `stock-broker-toss` (wk/6e-toss 3f6beaa3e)
//!
//! | item | where |
//! |---|---|
//! | `config::TossCredentials::load(&Path)` | the account's explicit env file, nothing else |
//! | `auth::fingerprint(client_id, client_secret)` | the non-secret client-id fingerprint ([`client_fingerprint_of`], re-audit 3 / 6c) |
//! | `transport::ReqwestTransport::new(Duration)`, `client::TossClient::new(transport, credentials, Option<&Path>)` | the shared token cache dir (the broker view's) |
//! | `TossClient::{access_token, accounts, holdings, buying_power, open_orders, closed_orders, order, conditional_orders_page, conditional_order}` | reads, `&mut self`, async |
//! | `model::single_brokerage_account(&[Account])` | `accountSeq` at boot |
//! | `order::TossOrderSender::new(&mut client)` → `create_order`, `cancel_order`, `create_conditional_order`, `modify_conditional_order`, `cancel_conditional_order` | writes, feature `order-submit` only |
//! | `request::{NewOrder, OrderSize, OrderCreateRequest, ClientOrderId, ConditionLeg, ConditionalOrderSpec, ConditionalOrderCreateRequest, ConditionalOrderModifyRequest}`, `read::OrderFilter` | request bodies, built and validated by the client |
//! | `model::{Order, OrderExecution, OrderStatus, OrderType, Side, TimeInForce, MarketCountry, Currency, ConditionalOrderType}`, `value::TossDecimal` | rows and decimals |
//! | `TossError::{submit_fate, is_token_rejected, http_status, code}`, `SubmitFate` | UNKNOWN only by the client's rule (5xx, `409 request-in-progress`, `422 idempotency-key-conflict` = Unknown) |
//! | `reconcile::{resend_is_idempotent, OrderAttempt::of_request, match_order, Match, ordered_at_ns}` | the window and the matcher |
//! | `realtime::session::{connect, run_order_session, SessionEvent, SessionEnd}` | the `personal:order` session |
//!
//! # The service
//!
//! The client's futures are not `Send`, so — the way `stock-broker-kis`'s
//! `PaperService` runs its client — one thread owns the client on a
//! current-thread runtime, and nothing is `tokio::spawn`ed: the REST worker and
//! the realtime session are two futures joined on that thread. The venue's
//! calls never block on it but the writes, which wait at most their `wait`: a
//! write the worker has not started by then is withdrawn — proven, never sent
//! ([`TossSend::Withdrawn`]); one it started and did not finish is
//! [`TossSend::Unknown`]. Writes go before any read. The account answers
//! refresh every [`ACCOUNT_REFRESH`]; `realtime-order` rows and `GET` answers
//! queue for [`TossBrokerIo::drain_rows`]. The realtime callback only queues
//! (Toss drops a reader that stalls for two seconds); a session that ends is
//! reconnected with backoff and the `OPEN` list re-read for the gap. A read the
//! client refused is asked again on a later round; a write is never retried
//! here. Tokens are the client's alone: it shares one per client id through the
//! token cache file (the broker view uses the same directory).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use stock_broker_toss::client::TossClient;
use stock_broker_toss::model;
use stock_broker_toss::transport::ReqwestTransport;
use stock_broker_toss::value::TossDecimal;
use stock_broker_toss::{SubmitFate, TossError};
use stock_domain::market::MarketId;
use stock_position::Side;

use super::{
    Stamped, TossAccountCache, TossBackupStop, TossBrokerIo, TossChannel, TossConditional,
    TossConditionalRead, TossDec, TossHolding, TossListStatus, TossMatch, TossNewOrder,
    TossOrderRow, TossOrderStatus, TossOrderType, TossSend, TossTif,
};

/// How often the buying power and the holdings are asked for.
pub const ACCOUNT_REFRESH: Duration = Duration::from_secs(5);
/// The HTTP timeout of one request (the client's prior, `[U]`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How many `CLOSED` pages a list read follows at most.
pub const CLOSED_MAX_PAGES: usize = 10;
/// How far back the `CLOSED` list is read (days, KST dates).
pub const CLOSED_LOOKBACK_DAYS: i64 = 2;
/// How many `OPEN` conditional pages a list read follows; a list longer than
/// that is not kept (the venue never judges a cut list).
pub const CONDITIONAL_MAX_PAGES: usize = 10;
/// Conditional orders per page (the spec's maximum).
pub const CONDITIONAL_PAGE_LIMIT: u32 = 100;
/// Most conditional reads (`GET /api/v1/conditional-orders/{id}`) kept for
/// the venue; past it the oldest answer goes.
const MAX_CONDITIONAL_READS: usize = 256;
/// The first and the longest wait before a realtime reconnect.
const RECONNECT_FIRST: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(60);
/// Most rows kept for the venue between two drains.
const MAX_QUEUED_ROWS: usize = 10_000;

type Client = TossClient<ReqwestTransport>;

fn now_ns() -> i64 {
    stock_broker_toss::wall_clock_ns().unwrap_or(0)
}

// ───────────────────────────────────────────── conversions (this file only)

fn dec(value: &TossDecimal) -> TossDec {
    TossDec::new(value.units(), value.scale())
}

fn toss_decimal(value: TossDec) -> Option<TossDecimal> {
    TossDecimal::from_parts(value.units, value.scale)
}

fn invalid(field: &'static str) -> TossError {
    TossError::InvalidRequest {
        field,
        reason: "out of range".to_string(),
    }
}

fn market_country(market: MarketId) -> model::MarketCountry {
    match market {
        MarketId::Kr => model::MarketCountry::Kr,
        MarketId::Us => model::MarketCountry::Us,
    }
}

fn currency(market: MarketId) -> model::Currency {
    match market {
        MarketId::Kr => model::Currency::Krw,
        MarketId::Us => model::Currency::Usd,
    }
}

fn side(side: Side) -> model::Side {
    match side {
        Side::Buy => model::Side::Buy,
        Side::Sell => model::Side::Sell,
    }
}

fn order_type(kind: TossOrderType) -> model::OrderType {
    match kind {
        TossOrderType::Limit => model::OrderType::Limit,
        TossOrderType::Market => model::OrderType::Market,
    }
}

fn tif(tif: TossTif) -> model::TimeInForce {
    match tif {
        TossTif::Day => model::TimeInForce::Day,
        TossTif::Cls => model::TimeInForce::Cls,
        TossTif::Opg => model::TimeInForce::Opg,
    }
}

/// The client's validated create body of `order`.
fn create_request(
    order: &TossNewOrder,
) -> Result<stock_broker_toss::request::OrderCreateRequest, TossError> {
    let quantity =
        toss_decimal(TossDec::of_fixed(order.quantity)).ok_or_else(|| invalid("quantity"))?;
    let price = match order.price {
        Some(price) => {
            Some(toss_decimal(TossDec::of_fixed(price)).ok_or_else(|| invalid("price"))?)
        }
        None => None,
    };
    stock_broker_toss::request::OrderCreateRequest::new(&stock_broker_toss::request::NewOrder {
        market: market_country(order.market),
        client_order_id: stock_broker_toss::request::ClientOrderId::new(&order.client_order_id)?,
        symbol: order.symbol.clone(),
        side: side(order.side),
        order_type: order_type(order.order_type),
        time_in_force: Some(tif(order.tif)),
        size: stock_broker_toss::request::OrderSize::Quantity(quantity),
        price,
        confirm_high_value_order: order.confirm_high_value,
    })
}

/// The client's conditional spec of a backup stop: `SINGLE`, `MARKET` `SELL`.
#[cfg_attr(not(feature = "toss-live-order"), allow(dead_code))]
fn conditional_spec(
    stop: &TossBackupStop,
) -> Result<stock_broker_toss::request::ConditionalOrderSpec, TossError> {
    Ok(stock_broker_toss::request::ConditionalOrderSpec {
        market: market_country(stop.market),
        kind: model::ConditionalOrderType::Single,
        quantity: toss_decimal(TossDec::of_fixed(stop.quantity))
            .ok_or_else(|| invalid("quantity"))?,
        order_type: model::OrderType::Market,
        expire_date: stop.expire_date.clone(),
        first: stock_broker_toss::request::ConditionLeg {
            order_side: model::Side::Sell,
            trigger_price: toss_decimal(TossDec::of_fixed(stop.trigger))
                .ok_or_else(|| invalid("first.triggerPrice"))?,
            order_price: None,
        },
        second: None,
        confirm_high_value_order: stop.confirm_high_value,
    })
}

fn status(status: &model::OrderStatus) -> TossOrderStatus {
    use model::OrderStatus as S;
    match status {
        S::Pending => TossOrderStatus::Pending,
        S::PendingCancel => TossOrderStatus::PendingCancel,
        S::PendingReplace => TossOrderStatus::PendingReplace,
        S::PartialFilled => TossOrderStatus::PartialFilled,
        S::Filled => TossOrderStatus::Filled,
        S::Canceled => TossOrderStatus::Canceled,
        S::Rejected => TossOrderStatus::Rejected,
        S::CancelRejected => TossOrderStatus::CancelRejected,
        S::ReplaceRejected => TossOrderStatus::ReplaceRejected,
        S::Replaced => TossOrderStatus::Replaced,
        S::Unknown(code) => TossOrderStatus::Unknown(code.clone()),
    }
}

/// The venue's row of a client `Order`; `None` for a side, type or TIF code
/// this build does not know (kept out rather than guessed).
fn row(order: &model::Order, received_at_ns: i64, realtime: bool) -> Option<TossOrderRow> {
    let side = match order.side {
        model::Side::Buy => Side::Buy,
        model::Side::Sell => Side::Sell,
        model::Side::Unknown(_) => return None,
    };
    let order_type = match order.order_type {
        model::OrderType::Limit => TossOrderType::Limit,
        model::OrderType::Market => TossOrderType::Market,
        model::OrderType::Unknown(_) => return None,
    };
    let tif = match order.time_in_force {
        model::TimeInForce::Day => TossTif::Day,
        model::TimeInForce::Cls => TossTif::Cls,
        model::TimeInForce::Opg => TossTif::Opg,
        model::TimeInForce::Unknown(_) => return None,
    };
    Some(TossOrderRow {
        order_id: order.order_id.clone(),
        symbol: order.symbol.clone(),
        side,
        order_type,
        tif,
        status: status(&order.status),
        quantity: dec(&order.quantity),
        price: order.price.as_ref().map(dec),
        filled_quantity: dec(&order.execution.filled_quantity),
        average_filled_price: order.execution.average_filled_price.as_ref().map(dec),
        filled_amount: order.execution.filled_amount.as_ref().map(dec),
        commission: order.execution.commission.as_ref().map(dec),
        tax: order.execution.tax.as_ref().map(dec),
        ordered_at_ns: stock_broker_toss::reconcile::ordered_at_ns(&order.ordered_at),
        received_at_ns,
        realtime,
    })
}

/// The venue's view of one conditional of the `OPEN` list (CRIT-1): standing
/// and of our kind unless the code says otherwise — an unknown status or shape
/// counts as standing and ours, so the venue never creates beside it.
fn conditional(item: &model::ConditionalOrderDetailResponse) -> TossConditional {
    use model::ConditionalOrderStatus as S;
    let active = !matches!(item.status, S::Ordered | S::Completed | S::Expired);
    let ours_shape = matches!(
        item.order_kind,
        model::ConditionalOrderType::Single | model::ConditionalOrderType::Unknown(_)
    ) && !matches!(item.order_type, model::OrderType::Limit)
        && !matches!(item.first.order_side, model::Side::Buy)
        && item.second.is_none();
    // The one shape a lost answer may adopt (re-audit 5): every code known.
    let shape_certain = matches!(item.order_kind, model::ConditionalOrderType::Single)
        && matches!(item.order_type, model::OrderType::Market)
        && matches!(item.first.order_side, model::Side::Sell)
        && item.second.is_none();
    TossConditional {
        conditional_id: item.conditional_order_id.clone(),
        symbol: item.symbol.clone(),
        active,
        ours_shape,
        shape_certain,
        quantity: dec(&item.quantity),
        trigger: item.first.trigger_price.as_ref().map(dec),
        expire_date: item.expire_date.clone(),
    }
}

/// The venue's view of one conditional's own read (safety audit 3 MED-2):
/// [`conditional`]'s, and not standing once every leg it has ended — a
/// cancelled `SINGLE` included, whose group status the spec does not name
/// (`CANCELED` is a leg status only). A leg whose status this build does not
/// know counts as standing.
fn conditional_read(item: &model::ConditionalOrderDetailResponse) -> TossConditional {
    use model::ConditionLegStatus as L;
    let ended = |status: &L| matches!(status, L::Ordered | L::Completed | L::Expired | L::Canceled);
    let mut read = conditional(item);
    let legs_ended = ended(&item.first.status)
        && item
            .second
            .as_ref()
            .is_none_or(|second| ended(&second.status));
    read.active = read.active && !legs_ended;
    read
}

/// The client `Order` of a venue row (for the client's matcher).
fn order_of(row: &TossOrderRow) -> Option<model::Order> {
    let status = match &row.status {
        TossOrderStatus::Pending => model::OrderStatus::Pending,
        TossOrderStatus::PendingCancel => model::OrderStatus::PendingCancel,
        TossOrderStatus::PendingReplace => model::OrderStatus::PendingReplace,
        TossOrderStatus::PartialFilled => model::OrderStatus::PartialFilled,
        TossOrderStatus::Filled => model::OrderStatus::Filled,
        TossOrderStatus::Canceled => model::OrderStatus::Canceled,
        TossOrderStatus::Rejected => model::OrderStatus::Rejected,
        TossOrderStatus::CancelRejected => model::OrderStatus::CancelRejected,
        TossOrderStatus::ReplaceRejected => model::OrderStatus::ReplaceRejected,
        TossOrderStatus::Replaced => model::OrderStatus::Replaced,
        TossOrderStatus::Unknown(code) => model::OrderStatus::Unknown(code.clone()),
    };
    // An `orderedAt` that did not parse stays unparseable: the client's
    // matcher then keeps the order a candidate (it may only make the answer
    // ambiguous).
    let ordered_at = row
        .ordered_at_ns
        .map(|ns| chrono::DateTime::from_timestamp_nanos(ns).to_rfc3339())
        .unwrap_or_default();
    Some(model::Order {
        order_id: row.order_id.clone(),
        symbol: row.symbol.clone(),
        side: side(row.side),
        order_type: order_type(row.order_type),
        time_in_force: tif(row.tif),
        status,
        price: row.price.and_then(toss_decimal),
        quantity: toss_decimal(row.quantity)?,
        order_amount: None,
        // Not compared by the matcher (symbol, side, type, TIF, size, price,
        // time).
        currency: model::Currency::Krw,
        ordered_at,
        canceled_at: None,
        execution: model::OrderExecution {
            filled_quantity: toss_decimal(row.filled_quantity)?,
            average_filled_price: row.average_filled_price.and_then(toss_decimal),
            filled_amount: row.filled_amount.and_then(toss_decimal),
            commission: row.commission.and_then(toss_decimal),
            tax: row.tax.and_then(toss_decimal),
            filled_at: None,
            settlement_date: None,
        },
    })
}

/// A write's answer as the venue reads it — the client's
/// `TossError::submit_fate` and nothing else.
#[cfg_attr(not(feature = "toss-live-order"), allow(dead_code))]
fn fate<T>(answer: Result<T, TossError>) -> TossSend<T> {
    match answer {
        Ok(value) => TossSend::Accepted(value),
        Err(error) => match error.submit_fate() {
            SubmitFate::NotSent => TossSend::NotSent {
                reason: error.to_string(),
            },
            SubmitFate::Unknown => TossSend::Unknown {
                stage: error.to_string(),
            },
            SubmitFate::Refused => match &error {
                TossError::RateLimited { retry_after_s, .. } => TossSend::RateLimited {
                    retry_after_s: *retry_after_s,
                },
                TossError::Http {
                    status,
                    code,
                    message,
                    ..
                } => TossSend::Refused {
                    status: *status,
                    code: code.clone(),
                    message: message.clone(),
                },
                other => TossSend::Refused {
                    status: other.http_status().unwrap_or(0),
                    code: other.code().unwrap_or("-").to_string(),
                    message: other.to_string(),
                },
            },
        },
    }
}

/// `YYYY-MM-DD` of the KST date `days` before `now_ns`.
fn kst_iso_date(now_ns: i64, days: i64) -> String {
    let compact = super::kst_date(now_ns.saturating_sub(days * 86_400 * 1_000_000_000));
    format!(
        "{}-{}-{}",
        compact.get(0..4).unwrap_or("0000"),
        compact.get(4..6).unwrap_or("00"),
        compact.get(6..8).unwrap_or("00")
    )
}

// ───────────────────────────────────────────── the service thread

/// A write the worker has not started (`0`), started (`1`) or that its waiter
/// withdrew (`2`) — the proof [`TossSend::Withdrawn`] rests on.
const PENDING: u8 = 0;
const STARTED: u8 = 1;
const WITHDRAWN: u8 = 2;

#[cfg_attr(not(feature = "toss-live-order"), allow(dead_code))]
enum Write {
    Create(TossNewOrder),
    Cancel(String),
    CreateConditional(TossBackupStop),
    ModifyConditional(String, TossBackupStop),
    CancelConditional(String),
}

enum WriteAnswer {
    Id(TossSend<String>),
    Unit(TossSend<()>),
}

struct Job {
    write: Write,
    claim: Arc<AtomicU8>,
    answer: mpsc::Sender<WriteAnswer>,
    /// The instant (this process's monotonic clock) a same-key re-request must
    /// leave by (HIGH-2); `None` for every other write.
    deadline: Option<std::time::Instant>,
}

#[derive(Default)]
struct State {
    jobs: VecDeque<Job>,
    lists: VecDeque<TossListStatus>,
    details: VecDeque<String>,
    account: TossAccountCache,
    rows: VecDeque<TossOrderRow>,
    channel: TossChannel,
    open_at: Option<i64>,
    closed_at: Option<i64>,
    /// The newest whole `OPEN` list, every order a row (C1).
    open_list: Option<Stamped<Vec<TossOrderRow>>>,
    /// The orders of the newest `OPEN` answer that are no row, and when it came (C1).
    open_unstated: Option<Stamped<Vec<String>>>,
    /// Why the service cannot send (boot failed); `None` while it can.
    broken: Option<String>,
    /// The venue asked for the `OPEN` conditional list.
    conditionals_wanted: bool,
    /// The newest whole `OPEN` conditional list.
    conditionals: Option<Stamped<Vec<TossConditional>>>,
    /// Conditional ids whose own read the venue asked for (MED-2).
    conditional_reads_wanted: VecDeque<String>,
    /// The newest answer of each conditional's own read, by id.
    conditional_reads: std::collections::BTreeMap<String, Stamped<TossConditionalRead>>,
    /// The token the realtime handshake sends, refreshed by the worker.
    token: Option<stock_broker_toss::secret::SecretString>,
    /// The resolved account's non-secret fingerprint
    /// (`model::account_fingerprint`); the `accountSeq` is never kept here.
    account_fingerprint: Option<String>,
}

struct Shared {
    state: Mutex<State>,
    notify: tokio::sync::Notify,
    stop: AtomicBool,
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared
        .state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn push_rows(shared: &Shared, rows: impl IntoIterator<Item = TossOrderRow>) {
    let mut state = lock(shared);
    for row in rows {
        state.rows.push_back(row);
    }
    while state.rows.len() > MAX_QUEUED_ROWS {
        state.rows.pop_front();
    }
}

/// The client-id fingerprint of the credentials in `env_file`: the first 16 hex
/// of `sha256("<client_id>:<client_secret>")` — the name its token cache file
/// carries (`toss_token.<fp16>.json`), never a secret (re-audit 3, 6c). The file
/// is read by that path and nothing else; nothing of it is printed.
///
/// # Errors
///
/// The credential file refused (file and key named, never a value).
pub fn client_fingerprint_of(env_file: &Path) -> Result<String, String> {
    let credentials = stock_broker_toss::config::TossCredentials::load(env_file)
        .map_err(|error| error.to_string())?;
    Ok(stock_broker_toss::auth::fingerprint(
        credentials.client_id(),
        credentials.client_secret(),
    ))
}

/// The production I/O (module doc).
pub struct TossService {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for TossService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossService").finish_non_exhaustive()
    }
}

impl TossService {
    /// Loads the account's credentials from `env_file` (that path and nothing
    /// else — no process environment) and starts the service thread for the
    /// one brokerage account they open, its token shared through
    /// `token_cache_dir` (the broker view's directory). Nothing of the file is
    /// printed.
    ///
    /// # Errors
    ///
    /// The credential file refused (file and key named, never a value), the
    /// transport or the thread not built.
    pub fn start(
        env_file: &Path,
        token_cache_dir: Option<PathBuf>,
        market: MarketId,
    ) -> Result<TossService, String> {
        let credentials = stock_broker_toss::config::TossCredentials::load(env_file)
            .map_err(|error| error.to_string())?;
        let transport =
            ReqwestTransport::new(REQUEST_TIMEOUT).map_err(|error| error.to_string())?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            notify: tokio::sync::Notify::new(),
            stop: AtomicBool::new(false),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("toss-live-io".to_string())
            .spawn(move || {
                let client = Client::new(transport, credentials, token_cache_dir.as_deref());
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime.block_on(run(thread_shared, client, market)),
                    Err(error) => {
                        lock(&thread_shared).broken =
                            Some(format!("the I/O runtime did not start: {error}"));
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(TossService {
            shared,
            thread: Some(thread),
        })
    }

    fn write(&mut self, write: Write, wait: Duration) -> WriteAnswer {
        self.write_by(write, wait, None)
    }

    /// A write that, as a same-key re-request, must leave within `key_window`
    /// of now (HIGH-2): the deadline rides with the job and is checked right
    /// before the transport.
    fn write_by(
        &mut self,
        write: Write,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> WriteAnswer {
        let claim = Arc::new(AtomicU8::new(PENDING));
        let (answer, receiver) = mpsc::channel();
        let deadline = key_window.map(|window| std::time::Instant::now() + window);
        lock(&self.shared).jobs.push_back(Job {
            write,
            claim: Arc::clone(&claim),
            answer,
            deadline,
        });
        self.shared.notify.notify_one();
        match receiver.recv_timeout(wait) {
            Ok(answer) => answer,
            // Withdrawn when the worker had not started it: then it never will.
            Err(_) => {
                if claim
                    .compare_exchange(PENDING, WITHDRAWN, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    WriteAnswer::Id(TossSend::Withdrawn {
                        reason: "the I/O thread did not start the request within the wait"
                            .to_string(),
                    })
                } else {
                    WriteAnswer::Id(TossSend::Unknown {
                        stage: "the wait ran out after the request started".to_string(),
                    })
                }
            }
        }
    }

    fn id_write(
        &mut self,
        write: Write,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String> {
        match self.write_by(write, wait, key_window) {
            WriteAnswer::Id(answer) => answer,
            WriteAnswer::Unit(_) => TossSend::NotSent {
                reason: "the I/O answered another write".to_string(),
            },
        }
    }
}

impl Drop for TossService {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.notify.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl TossBrokerIo for TossService {
    fn order_capable(&self) -> Result<(), String> {
        if !stock_broker_toss::ORDER_SUBMIT_COMPILED {
            return Err("execd was built without toss-live-order: no order sender".to_string());
        }
        lock(&self.shared).broken.clone().map_or(Ok(()), Err)
    }

    fn create(
        &mut self,
        order: &TossNewOrder,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String> {
        self.id_write(Write::Create(order.clone()), wait, key_window)
    }

    fn cancel(&mut self, order_id: &str, wait: Duration) -> TossSend<String> {
        self.id_write(Write::Cancel(order_id.to_string()), wait, None)
    }

    fn create_conditional(
        &mut self,
        stop: &TossBackupStop,
        wait: Duration,
        key_window: Option<Duration>,
    ) -> TossSend<String> {
        self.id_write(Write::CreateConditional(stop.clone()), wait, key_window)
    }

    fn modify_conditional(
        &mut self,
        conditional_id: &str,
        stop: &TossBackupStop,
        wait: Duration,
    ) -> TossSend<String> {
        self.id_write(
            Write::ModifyConditional(conditional_id.to_string(), stop.clone()),
            wait,
            None,
        )
    }

    fn cancel_conditional(&mut self, conditional_id: &str, wait: Duration) -> TossSend<()> {
        match self.write(Write::CancelConditional(conditional_id.to_string()), wait) {
            WriteAnswer::Unit(answer) => answer,
            WriteAnswer::Id(TossSend::Withdrawn { reason }) => TossSend::Withdrawn { reason },
            WriteAnswer::Id(TossSend::Unknown { stage }) => TossSend::Unknown { stage },
            WriteAnswer::Id(_) => TossSend::NotSent {
                reason: "the I/O answered another write".to_string(),
            },
        }
    }

    fn request_conditional_orders(&mut self) {
        lock(&self.shared).conditionals_wanted = true;
        self.shared.notify.notify_one();
    }

    fn conditional_orders(&self) -> Option<Stamped<Vec<TossConditional>>> {
        lock(&self.shared).conditionals.clone()
    }

    fn request_conditional_order(&mut self, conditional_id: &str) {
        let mut state = lock(&self.shared);
        if !state
            .conditional_reads_wanted
            .iter()
            .any(|wanted| wanted == conditional_id)
        {
            state
                .conditional_reads_wanted
                .push_back(conditional_id.to_string());
        }
        drop(state);
        self.shared.notify.notify_one();
    }

    fn conditional_order(&self, conditional_id: &str) -> Option<Stamped<TossConditionalRead>> {
        lock(&self.shared)
            .conditional_reads
            .get(conditional_id)
            .cloned()
    }

    fn account(&self) -> TossAccountCache {
        lock(&self.shared).account.clone()
    }

    fn account_fingerprint(&self) -> Option<String> {
        lock(&self.shared).account_fingerprint.clone()
    }

    fn drain_rows(&mut self) -> Vec<TossOrderRow> {
        lock(&self.shared).rows.drain(..).collect()
    }

    fn request_orders(&mut self, status: TossListStatus) {
        // One queued read per list: the periodic `OPEN` ask never piles up behind a slow
        // worker (C1).
        let mut state = lock(&self.shared);
        if !state.lists.contains(&status) {
            state.lists.push_back(status);
        }
        drop(state);
        self.shared.notify.notify_one();
    }

    fn request_order(&mut self, order_id: &str) {
        lock(&self.shared).details.push_back(order_id.to_string());
        self.shared.notify.notify_one();
    }

    fn lists_received_at(&self) -> Option<i64> {
        let state = lock(&self.shared);
        Some(state.open_at?.min(state.closed_at?))
    }

    fn open_orders(&self) -> Option<Stamped<Vec<TossOrderRow>>> {
        lock(&self.shared).open_list.clone()
    }

    fn open_orders_unstated(&self) -> Option<Stamped<Vec<String>>> {
        lock(&self.shared).open_unstated.clone()
    }

    fn channel(&self) -> TossChannel {
        lock(&self.shared).channel
    }

    fn resend_is_idempotent(&self, first_sent_ns: i64, now_ns: i64) -> bool {
        stock_broker_toss::reconcile::resend_is_idempotent(first_sent_ns, now_ns)
    }

    fn resend_remaining(&self, first_sent_ns: i64, now_ns: i64) -> Option<Duration> {
        stock_broker_toss::reconcile::resend_remaining(first_sent_ns, now_ns)
    }

    fn match_order(
        &self,
        order: &TossNewOrder,
        first_sent_ns: i64,
        last_sent_ns: i64,
        rows: &[TossOrderRow],
    ) -> TossMatch {
        let Ok(request) = create_request(order) else {
            return TossMatch::None;
        };
        let attempt = stock_broker_toss::reconcile::OrderAttempt::of_request(
            &request,
            first_sent_ns,
            last_sent_ns,
        );
        // A row the client's model cannot hold could be the attempt's: the
        // answer is then ambiguous, never a unique match by omission.
        let mut orders = Vec::with_capacity(rows.len());
        for row in rows {
            match order_of(row) {
                Some(order) => orders.push(order),
                None => return TossMatch::Ambiguous(vec![row.order_id.clone()]),
            }
        }
        match stock_broker_toss::reconcile::match_order(&attempt, &orders) {
            stock_broker_toss::reconcile::Match::Unique(order) => {
                TossMatch::Unique(order.order_id.clone())
            }
            stock_broker_toss::reconcile::Match::None => TossMatch::None,
            stock_broker_toss::reconcile::Match::Ambiguous(orders) => TossMatch::Ambiguous(
                orders
                    .into_iter()
                    .map(|order| order.order_id.clone())
                    .collect(),
            ),
        }
    }
}

/// The service thread: resolves `accountSeq`, then joins the REST worker and
/// the realtime session (module doc). Nothing is spawned: the client's futures
/// are not `Send`.
async fn run(shared: Arc<Shared>, mut client: Client, market: MarketId) {
    let account_seq = match client.accounts().await {
        Ok(accounts) => match model::single_brokerage_account(&accounts) {
            Ok(seq) => {
                // The one function the broker view calls too (lead
                // 2026-10-15): the two fingerprints compare.
                lock(&shared).account_fingerprint = Some(model::account_fingerprint(seq));
                seq
            }
            Err(why) => {
                lock(&shared).broken = Some(why.to_string());
                return;
            }
        },
        Err(error) => {
            lock(&shared).broken = Some(format!("GET /api/v1/accounts: {error}"));
            return;
        }
    };
    tokio::join!(
        worker(&shared, &mut client, account_seq, market),
        realtime(&shared, account_seq)
    );
}

/// The REST worker: writes first, then queued list and detail reads, then the
/// account refresh; idle until notified or the next refresh.
async fn worker(shared: &Shared, client: &mut Client, account_seq: i64, market: MarketId) {
    let mut next_refresh = tokio::time::Instant::now();
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        let job = lock(shared).jobs.pop_front();
        if let Some(job) = job {
            // Started only if its waiter has not withdrawn it: the proof a
            // withdrawn write never leaves.
            if job
                .claim
                .compare_exchange(PENDING, STARTED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let answer = write_once(client, account_seq, job.write, job.deadline).await;
                let _ = job.answer.send(answer);
            }
            continue;
        }
        let list = lock(shared).lists.pop_front();
        if let Some(status) = list {
            read_list(shared, client, account_seq, status).await;
            continue;
        }
        let detail = lock(shared).details.pop_front();
        if let Some(order_id) = detail {
            if let Ok(order) = client.order(account_seq, &order_id).await {
                push_rows(shared, row(&order, now_ns(), false));
            }
            continue;
        }
        let read = lock(shared).conditional_reads_wanted.pop_front();
        if let Some(conditional_id) = read {
            read_conditional(shared, client, account_seq, &conditional_id).await;
            continue;
        }
        let conditionals = std::mem::take(&mut lock(shared).conditionals_wanted);
        if conditionals {
            read_conditionals(shared, client, account_seq).await;
            continue;
        }
        if tokio::time::Instant::now() >= next_refresh {
            refresh(shared, client, account_seq, market).await;
            next_refresh = tokio::time::Instant::now() + ACCOUNT_REFRESH;
            continue;
        }
        tokio::select! {
            () = shared.notify.notified() => {}
            () = tokio::time::sleep_until(next_refresh) => {}
        }
    }
}

async fn refresh(shared: &Shared, client: &mut Client, account_seq: i64, market: MarketId) {
    // The token the realtime handshake sends: the client's own (shared
    // through its cache file), never issued here.
    if let Ok(token) = client.access_token().await {
        lock(shared).token = Some(token);
    }
    let at = now_ns();
    // M3: both currencies' buying power — the account's own is its cash check's, the two
    // together with the holdings the whole Toss account's evaluation — and Toss's USD/KRW.
    let own = currency(market);
    let other = match market {
        MarketId::Kr => model::Currency::Usd,
        MarketId::Us => model::Currency::Krw,
    };
    let power = client.buying_power(account_seq, &own).await;
    let other_power = client.buying_power(account_seq, &other).await;
    let holdings = client.holdings(account_seq, None).await;
    let fx = usd_krw(client).await;
    let mut state = lock(shared);
    match &power {
        Ok(power) => {
            state.account.buying_power = Some(Stamped {
                value: dec(&power.cash_buying_power),
                at_ns: at,
            });
            state.account.auth_failed_at_ns = None;
        }
        Err(error) if error.is_token_rejected() => state.account.auth_failed_at_ns = Some(at),
        Err(_) => {}
    }
    if let Ok(rate) = fx {
        state.account.usd_krw = Some(Stamped {
            value: dec(&rate.mid_rate),
            at_ns: at,
        });
    }
    if let Ok(holdings) = holdings {
        // The holdings' market value per currency, of the same answer (`krw` is 0 without KRW
        // holdings, `usd` null without USD ones — read as 0, the spec's "요약 금액은 0"): with
        // both buying powers of the same round, the whole account's evaluation (M3).
        let amount = &holdings.market_value.amount;
        let held_krw = dec(&amount.krw);
        let held_usd = amount.usd.as_ref().map_or(TossDec::new(0, 0), dec);
        if let (Ok(power), Ok(other_power)) = (&power, &other_power) {
            let (cash_krw, cash_usd) = match market {
                MarketId::Kr => (power, other_power),
                MarketId::Us => (other_power, power),
            };
            state.account.evaluation = Some(Stamped {
                value: super::TossEvaluation {
                    cash_krw: dec(&cash_krw.cash_buying_power),
                    cash_usd: dec(&cash_usd.cash_buying_power),
                    held_krw,
                    held_usd,
                },
                at_ns: at,
            });
        }
        state.account.holdings = Some(Stamped {
            value: holdings
                .items
                .iter()
                .map(|item| TossHolding {
                    symbol: item.symbol.clone(),
                    market: match item.market_country {
                        model::MarketCountry::Kr => Some(MarketId::Kr),
                        model::MarketCountry::Us => Some(MarketId::Us),
                        model::MarketCountry::Unknown(_) => None,
                    },
                    quantity: dec(&item.quantity),
                    average_purchase_price: dec(&item.average_purchase_price),
                    last_price: dec(&item.last_price),
                    purchase_amount: dec(&item.market_value.purchase_amount),
                    market_value: dec(&item.market_value.amount),
                    profit_loss: dec(&item.profit_loss.amount),
                    profit_loss_rate: dec(&item.profit_loss.rate),
                })
                .collect(),
            at_ns: at,
        });
    }
}

/// Toss's USD/KRW (`GET /api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW`, MARKET_INFO
/// group, no account header): its 매매기준율 `midRate` is the rate the share caps state USD at
/// (M3) — the one the broker view's capital NAV reads (lead decision 1, 2026-10-18).
async fn usd_krw(client: &mut Client) -> Result<model::ExchangeRateResponse, TossError> {
    let op = stock_broker_toss::endpoint::Operation::GetExchangeRate;
    client
        .get_result(
            op,
            op.path_template(),
            None,
            &[
                ("baseCurrency", "USD".to_string()),
                ("quoteCurrency", "KRW".to_string()),
            ],
        )
        .await
}

async fn read_list(shared: &Shared, client: &mut Client, account_seq: i64, status: TossListStatus) {
    let at = now_ns();
    let read = match status {
        TossListStatus::Open => {
            client
                .open_orders(
                    account_seq,
                    &stock_broker_toss::read::OrderFilter::default(),
                )
                .await
        }
        TossListStatus::Closed => {
            let filter = stock_broker_toss::read::OrderFilter {
                from: Some(kst_iso_date(at, CLOSED_LOOKBACK_DAYS)),
                ..stock_broker_toss::read::OrderFilter::default()
            };
            client
                .closed_orders(account_seq, &filter, CLOSED_MAX_PAGES)
                .await
        }
    };
    let Ok(orders) = read else {
        return;
    };
    let rows: Vec<TossOrderRow> = orders
        .iter()
        .filter_map(|order| row(order, at, false))
        .collect();
    // C1: the `OPEN` list the duplicate check and the open-orders read stand on is kept only
    // whole — an order this build cannot state as a row (a side, type or TIF code it does not
    // know) could be any order, so the list is not kept and the read ages (new risk is then
    // refused `BROKER_READ_STALE`, a sell is not).
    let whole = rows.len() == orders.len();
    let unstated: Vec<String> = orders
        .iter()
        .filter(|order| row(order, at, false).is_none())
        .map(|order| order.order_id.clone())
        .collect();
    push_rows(shared, rows.iter().cloned());
    let mut state = lock(shared);
    match status {
        TossListStatus::Open => {
            state.open_at = Some(at);
            state.open_unstated = Some(Stamped {
                value: unstated,
                at_ns: at,
            });
            if whole {
                state.open_list = Some(Stamped {
                    value: rows,
                    at_ns: at,
                });
            }
        }
        TossListStatus::Closed => state.closed_at = Some(at),
    }
}

/// Every page of the `OPEN` conditional list (CRIT-1), kept only when whole: a
/// refused page or more than [`CONDITIONAL_MAX_PAGES`] keep the last whole
/// list, and the venue asks again.
async fn read_conditionals(shared: &Shared, client: &mut Client, account_seq: i64) {
    let at = now_ns();
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..CONDITIONAL_MAX_PAGES {
        let Ok(page) = client
            .conditional_orders_page(
                account_seq,
                model::ListStatus::Open,
                None,
                cursor.as_deref(),
                CONDITIONAL_PAGE_LIMIT,
            )
            .await
        else {
            return;
        };
        items.extend(page.conditional_orders.iter().map(conditional));
        match (page.has_next, page.next_cursor) {
            (false, _) => {
                lock(shared).conditionals = Some(Stamped {
                    value: items,
                    at_ns: at,
                });
                return;
            }
            (true, Some(next)) => cursor = Some(next),
            // More pages and no cursor to them: not whole.
            (true, None) => return,
        }
    }
}

/// One conditional's own read (safety audit 3 MED-2): its detail, or
/// [`TossConditionalRead::NotFound`] on `404 conditional-order-not-found`
/// only — another `404` (`account-not-found`), a refusal or a lost answer
/// keeps nothing, and the venue asks again.
async fn read_conditional(
    shared: &Shared,
    client: &mut Client,
    account_seq: i64,
    conditional_id: &str,
) {
    let at = now_ns();
    let read = match client.conditional_order(account_seq, conditional_id).await {
        Ok(item) => TossConditionalRead::Found(conditional_read(&item)),
        Err(error)
            if error.is(
                404,
                stock_broker_toss::error::codes::CONDITIONAL_ORDER_NOT_FOUND,
            ) =>
        {
            TossConditionalRead::NotFound
        }
        Err(_) => return,
    };
    let mut state = lock(shared);
    state.conditional_reads.insert(
        conditional_id.to_string(),
        Stamped {
            value: read,
            at_ns: at,
        },
    );
    while state.conditional_reads.len() > MAX_CONDITIONAL_READS {
        let oldest = state
            .conditional_reads
            .iter()
            .min_by_key(|(_, read)| read.at_ns)
            .map(|(id, _)| id.clone());
        match oldest {
            Some(id) => {
                state.conditional_reads.remove(&id);
            }
            None => break,
        }
    }
}

/// The `personal:order` session, reconnected with backoff; each reconnect
/// asks the worker to re-read the `OPEN` list for the gap. The callback only
/// queues rows.
async fn realtime(shared: &Shared, account_seq: i64) {
    let mut backoff = RECONNECT_FIRST;
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        let token = lock(shared).token.clone();
        if let Some(token) = token
            && let Ok(socket) = stock_broker_toss::realtime::session::connect(&token).await
        {
            {
                let mut state = lock(shared);
                state.channel = TossChannel {
                    connected: true,
                    continuous_since_ns: Some(now_ns()),
                };
                state.lists.push_back(TossListStatus::Open);
            }
            shared.notify.notify_one();
            let end = stock_broker_toss::realtime::session::run_order_session(
                socket,
                account_seq,
                &shared.stop,
                |event| {
                    if let stock_broker_toss::realtime::session::SessionEvent::Order(event) = event
                    {
                        push_rows(shared, row(&event.order, now_ns(), true));
                    }
                },
            )
            .await;
            lock(shared).channel = TossChannel::default();
            match end {
                Ok(stock_broker_toss::realtime::session::SessionEnd::Stopped) => return,
                Ok(_) => backoff = RECONNECT_FIRST,
                Err(_) => {}
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(RECONNECT_MAX);
    }
}

#[cfg(feature = "toss-live-order")]
async fn write_once(
    client: &mut Client,
    account_seq: i64,
    write: Write,
    deadline: Option<std::time::Instant>,
) -> WriteAnswer {
    // A same-key re-request whose window already closed in the queue never
    // starts (HIGH-2); the sender checks again right before the transport.
    if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
        let reason = "the idempotency key's window closed before the re-request left".to_string();
        return match write {
            Write::CancelConditional(_) => WriteAnswer::Unit(TossSend::NotSent { reason }),
            _ => WriteAnswer::Id(TossSend::NotSent { reason }),
        };
    }
    let mut sender = stock_broker_toss::order::TossOrderSender::new(client).with_deadline(deadline);
    match write {
        Write::Create(order) => match create_request(&order) {
            Ok(request) => WriteAnswer::Id(fate(
                sender
                    .create_order(account_seq, &request)
                    .await
                    .map(|response| response.order_id),
            )),
            Err(error) => WriteAnswer::Id(TossSend::NotSent {
                reason: error.to_string(),
            }),
        },
        Write::Cancel(order_id) => WriteAnswer::Id(fate(
            sender
                .cancel_order(account_seq, &order_id)
                .await
                .map(|response| response.order_id),
        )),
        Write::CreateConditional(stop) => {
            let request = conditional_spec(&stop).and_then(|spec| {
                stock_broker_toss::request::ConditionalOrderCreateRequest::new(
                    &stop.symbol,
                    &stock_broker_toss::request::ClientOrderId::new(&stop.client_order_id)?,
                    &spec,
                )
            });
            match request {
                Ok(request) => WriteAnswer::Id(fate(
                    sender
                        .create_conditional_order(account_seq, &request)
                        .await
                        .map(|response| response.conditional_order_id),
                )),
                Err(error) => WriteAnswer::Id(TossSend::NotSent {
                    reason: error.to_string(),
                }),
            }
        }
        Write::ModifyConditional(id, stop) => {
            match conditional_spec(&stop).and_then(|spec| {
                stock_broker_toss::request::ConditionalOrderModifyRequest::new(&spec)
            }) {
                Ok(request) => WriteAnswer::Id(fate(
                    sender
                        .modify_conditional_order(account_seq, &id, &request)
                        .await
                        .map(|response| response.conditional_order_id),
                )),
                Err(error) => WriteAnswer::Id(TossSend::NotSent {
                    reason: error.to_string(),
                }),
            }
        }
        Write::CancelConditional(id) => WriteAnswer::Unit(fate(
            sender.cancel_conditional_order(account_seq, &id).await,
        )),
    }
}

/// A build without `toss-live-order` holds no order sender: every write is
/// refused before anything leaves.
#[cfg(not(feature = "toss-live-order"))]
async fn write_once(
    _client: &mut Client,
    _account_seq: i64,
    write: Write,
    _deadline: Option<std::time::Instant>,
) -> WriteAnswer {
    let reason = "execd was built without toss-live-order: no order sender".to_string();
    match write {
        Write::CancelConditional(_) => WriteAnswer::Unit(TossSend::NotSent { reason }),
        _ => WriteAnswer::Id(TossSend::NotSent { reason }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The venue's key is one the client validates.
    #[test]
    fn the_venue_key_is_a_client_order_id() {
        let key = super::super::client_order_id("IDEM-KR-LIVE-1:W01:intent-0001");
        assert!(stock_broker_toss::request::ClientOrderId::new(&key).is_ok());
    }

    /// The venue's decimals round-trip through the client's.
    #[test]
    fn decimals_round_trip_through_the_client() {
        let value = TossDec::new(15_025, 2);
        let client = toss_decimal(value).expect("in range");
        assert_eq!(dec(&client), value);
    }

    /// The venue's create body is the client's, field for field: what the
    /// would-submit payload records is what would be sent.
    #[test]
    fn the_venue_body_is_the_clients_body() {
        let order = TossNewOrder {
            client_order_id: super::super::client_order_id("k"),
            market: MarketId::Kr,
            symbol: "005930".to_string(),
            side: Side::Buy,
            order_type: TossOrderType::Limit,
            tif: TossTif::Day,
            quantity: stock_domain::numeric::Qty::new(10, 0).unwrap(),
            price: Some(stock_domain::numeric::Price::new(71_500, 0).unwrap()),
            confirm_high_value: None,
        };
        let request = create_request(&order).expect("a valid request");
        assert_eq!(request.body_json(), order.body());
        // Finding 7: the flag, when the venue states it, is the client's too.
        let confirmed = TossNewOrder {
            confirm_high_value: Some(true),
            ..order
        };
        let request = create_request(&confirmed).expect("a valid request");
        assert_eq!(request.body_json(), confirmed.body());
        assert_eq!(request.body_json()["confirmHighValueOrder"], true);
    }

    /// Finding 7: a backup stop's conditional body carries
    /// `confirmHighValueOrder: true`, created or modified.
    #[test]
    fn a_backup_stop_is_confirmed_whatever_its_amount() {
        let stop = TossBackupStop {
            client_order_id: super::super::client_order_id("backup"),
            market: MarketId::Kr,
            symbol: "005930".to_string(),
            quantity: stock_domain::numeric::Qty::new(2_000, 0).unwrap(),
            trigger: stock_domain::numeric::Price::new(68_000, 0).unwrap(),
            expire_date: "2027-09-15".to_string(),
            confirm_high_value: Some(true),
        };
        let spec = conditional_spec(&stop).expect("a valid spec");
        let key = stock_broker_toss::request::ClientOrderId::new(&stop.client_order_id).unwrap();
        let create = stock_broker_toss::request::ConditionalOrderCreateRequest::new(
            &stop.symbol,
            &key,
            &spec,
        )
        .expect("a valid create");
        assert_eq!(create.body_json()["confirmHighValueOrder"], true);
        let modify =
            stock_broker_toss::request::ConditionalOrderModifyRequest::new(&spec).expect("modify");
        assert_eq!(modify.body_json()["confirmHighValueOrder"], true);
    }

    /// The client's fate rule decides UNKNOWN: a 409 in progress and a 5xx are
    /// UNKNOWN, a 400 is a refusal.
    #[test]
    fn unknown_is_the_clients_submit_fate() {
        let http = |status: u16, code: &str| TossError::Http {
            op: stock_broker_toss::endpoint::Operation::CreateOrder,
            status,
            code: code.to_string(),
            message: String::new(),
            request_id: None,
            data: None,
        };
        assert!(matches!(
            fate::<String>(Err(http(409, "request-in-progress"))),
            TossSend::Unknown { .. }
        ));
        assert!(matches!(
            fate::<String>(Err(http(503, "internal-error"))),
            TossSend::Unknown { .. }
        ));
        assert!(matches!(
            fate::<String>(Err(http(400, "invalid-request"))),
            TossSend::Refused { status: 400, .. }
        ));
    }
}
