//! The production [`TossBrokerIo`]: the **one** module of stock-host that
//! names `stock-broker-toss` (feature `toss-live`; the order writes need
//! `toss-live-order`, which turns on the client's `order-submit`). A change of
//! the client's names touches this file and nothing else.
//!
//! # What this file assumes of `stock-broker-toss`
//!
//! Read in `C:\t\6e-toss` (2026-10-14, in progress) where it existed, assumed
//! where it did not. Every item below is a call or a type this file uses; the
//! ones marked *assumed* were not yet in the crate when this was written:
//!
//! | item | kind |
//! |---|---|
//! | `TossCredentials::load(&Path) -> Result<TossCredentials, TossError>` | read (config.rs) |
//! | `TossClient::connect(TossCredentials, Option<PathBuf>) -> Result<TossClient, TossError>` (async, token cache dir) | *assumed* |
//! | `TossClient::accounts(&self) -> Result<Vec<Account>, TossError>` (async) + `single_brokerage_account(&[Account]) -> Result<i64, &str>` | *assumed* / read (model.rs) |
//! | `TossClient::buying_power(&self, i64, Currency) -> Result<BuyingPowerResponse, TossError>` (async) | *assumed* |
//! | `TossClient::holdings(&self, i64) -> Result<HoldingsOverview, TossError>` (async) | *assumed* |
//! | `TossClient::orders(&self, i64, ListStatus) -> Result<Vec<Order>, TossError>` (async, every page) | *assumed* |
//! | `TossClient::order(&self, i64, &str) -> Result<Order, TossError>` (async) | *assumed* |
//! | `TossClient::order_events(&self, i64) -> Result<OrderEventStream, TossError>` (async; `OrderEventStream::next(&mut self) -> Option<Result<Order, TossError>>`, async — the `personal:order` snapshot) | *assumed* |
//! | `TossClient::create_order(&self, i64, &OrderCreateRequest) -> Result<OrderResponse, TossError>` (async, `order-submit`) | *assumed* |
//! | `TossClient::cancel_order(&self, i64, &str) -> Result<OrderOperationResponse, TossError>` (async, `order-submit`) | *assumed* |
//! | `TossClient::create_conditional_order(&self, i64, &ConditionalOrderCreateRequest) -> Result<ConditionalOrderCreateResponse, TossError>` (async, `order-submit`) | *assumed* |
//! | `TossClient::modify_conditional_order(&self, i64, &str, &ConditionalOrderModifyRequest) -> Result<ConditionalOrderResponse, TossError>` (async, `order-submit`) | *assumed* |
//! | `TossClient::cancel_conditional_order(&self, i64, &str) -> Result<(), TossError>` (async, `order-submit`) | *assumed* |
//! | `NewOrder`, `OrderSize`, `OrderCreateRequest::new`, `ClientOrderId::new`, `ConditionLeg`, `ConditionalOrderSpec`, `ConditionalOrderType`, `ConditionalOrderCreateRequest::new`, `ConditionalOrderModifyRequest::new` | read (request.rs) |
//! | `Order`, `OrderStatus`, `OrderType`, `Side`, `TimeInForce`, `MarketCountry`, `Currency`, `ListStatus`, `HoldingsOverview`, `BuyingPowerResponse` | read (model.rs) |
//! | `TossDecimal::{from_parts, units, scale}` | read (value.rs) |
//! | `TossError::{submit_fate, code}`, `TossError::{Http, RateLimited}`, `SubmitFate` | read (error.rs) |
//! | `OrderAttempt::of_request`, `match_order`, `Match`, `resend_is_idempotent`, `reconcile::ordered_at_ns` | read (reconcile.rs) |
//!
//! All of them re-exported at the crate root is assumed (`stock_broker_toss::X`).
//!
//! # The service
//!
//! One thread owns the client and a current-thread runtime (the way
//! `report::worker` runs its async client). The venue's calls never block on
//! it but the writes, which wait at most their `wait`: a write the thread has
//! not started by then is withdrawn — proven, never sent
//! ([`TossSend::Withdrawn`]); one it started and did not finish is
//! [`TossSend::Unknown`]. The account answers refresh every
//! [`ACCOUNT_REFRESH`]; `realtime-order` rows and `GET` answers queue for
//! [`TossBrokerIo::drain_rows`]. A read refused by the rate limiter is asked
//! again on the next round; a write is never retried here.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use stock_domain::market::MarketId;
use stock_position::Side;

use super::{
    Stamped, TossAccountCache, TossBackupStop, TossBrokerIo, TossChannel, TossDec, TossHolding,
    TossListStatus, TossMatch, TossNewOrder, TossOrderRow, TossOrderStatus, TossOrderType,
    TossSend, TossTif,
};

/// How often the buying power and the holdings are asked for.
pub const ACCOUNT_REFRESH: Duration = Duration::from_secs(5);
/// Most rows kept for the venue between two drains.
const MAX_QUEUED_ROWS: usize = 10_000;

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
        .unwrap_or(0)
}

// ───────────────────────────────────────────── conversions (this file only)

fn dec(value: &stock_broker_toss::TossDecimal) -> TossDec {
    TossDec::new(value.units(), value.scale())
}

fn toss_decimal(value: TossDec) -> Option<stock_broker_toss::TossDecimal> {
    stock_broker_toss::TossDecimal::from_parts(value.units, value.scale)
}

fn market_country(market: MarketId) -> stock_broker_toss::MarketCountry {
    match market {
        MarketId::Kr => stock_broker_toss::MarketCountry::Kr,
        MarketId::Us => stock_broker_toss::MarketCountry::Us,
    }
}

fn currency(market: MarketId) -> stock_broker_toss::Currency {
    match market {
        MarketId::Kr => stock_broker_toss::Currency::Krw,
        MarketId::Us => stock_broker_toss::Currency::Usd,
    }
}

fn side(side: Side) -> stock_broker_toss::Side {
    match side {
        Side::Buy => stock_broker_toss::Side::Buy,
        Side::Sell => stock_broker_toss::Side::Sell,
    }
}

fn order_type(kind: TossOrderType) -> stock_broker_toss::OrderType {
    match kind {
        TossOrderType::Limit => stock_broker_toss::OrderType::Limit,
        TossOrderType::Market => stock_broker_toss::OrderType::Market,
    }
}

fn tif(tif: TossTif) -> stock_broker_toss::TimeInForce {
    match tif {
        TossTif::Day => stock_broker_toss::TimeInForce::Day,
        TossTif::Cls => stock_broker_toss::TimeInForce::Cls,
        TossTif::Opg => stock_broker_toss::TimeInForce::Opg,
    }
}

/// The client's validated create body of `order`.
fn create_request(
    order: &TossNewOrder,
) -> Result<stock_broker_toss::OrderCreateRequest, stock_broker_toss::TossError> {
    let quantity = toss_decimal(TossDec::of_fixed(order.quantity)).ok_or_else(|| {
        stock_broker_toss::TossError::InvalidRequest {
            field: "quantity",
            reason: "out of range".to_string(),
        }
    })?;
    let price = match order.price {
        Some(price) => Some(toss_decimal(TossDec::of_fixed(price)).ok_or_else(|| {
            stock_broker_toss::TossError::InvalidRequest {
                field: "price",
                reason: "out of range".to_string(),
            }
        })?),
        None => None,
    };
    stock_broker_toss::OrderCreateRequest::new(&stock_broker_toss::NewOrder {
        market: market_country(order.market),
        client_order_id: stock_broker_toss::ClientOrderId::new(&order.client_order_id)?,
        symbol: order.symbol.clone(),
        side: side(order.side),
        order_type: order_type(order.order_type),
        time_in_force: Some(tif(order.tif)),
        size: stock_broker_toss::OrderSize::Quantity(quantity),
        price,
        confirm_high_value_order: None,
    })
}

/// The client's conditional spec of a backup stop: `SINGLE`, `MARKET` `SELL`.
#[cfg_attr(not(feature = "toss-live-order"), allow(dead_code))]
fn conditional_spec(
    stop: &TossBackupStop,
) -> Result<stock_broker_toss::ConditionalOrderSpec, stock_broker_toss::TossError> {
    let invalid = |field: &'static str| stock_broker_toss::TossError::InvalidRequest {
        field,
        reason: "out of range".to_string(),
    };
    Ok(stock_broker_toss::ConditionalOrderSpec {
        market: market_country(stop.market),
        kind: stock_broker_toss::ConditionalOrderType::Single,
        quantity: toss_decimal(TossDec::of_fixed(stop.quantity))
            .ok_or_else(|| invalid("quantity"))?,
        order_type: stock_broker_toss::OrderType::Market,
        expire_date: stop.expire_date.clone(),
        first: stock_broker_toss::ConditionLeg {
            order_side: stock_broker_toss::Side::Sell,
            trigger_price: toss_decimal(TossDec::of_fixed(stop.trigger))
                .ok_or_else(|| invalid("first.triggerPrice"))?,
            order_price: None,
        },
        second: None,
        confirm_high_value_order: None,
    })
}

fn status(status: &stock_broker_toss::OrderStatus) -> TossOrderStatus {
    use stock_broker_toss::OrderStatus as S;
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
fn row(
    order: &stock_broker_toss::Order,
    received_at_ns: i64,
    realtime: bool,
) -> Option<TossOrderRow> {
    let side = match order.side {
        stock_broker_toss::Side::Buy => Side::Buy,
        stock_broker_toss::Side::Sell => Side::Sell,
        stock_broker_toss::Side::Unknown(_) => return None,
    };
    let order_type = match order.order_type {
        stock_broker_toss::OrderType::Limit => TossOrderType::Limit,
        stock_broker_toss::OrderType::Market => TossOrderType::Market,
        stock_broker_toss::OrderType::Unknown(_) => return None,
    };
    let tif = match order.time_in_force {
        stock_broker_toss::TimeInForce::Day => TossTif::Day,
        stock_broker_toss::TimeInForce::Cls => TossTif::Cls,
        stock_broker_toss::TimeInForce::Opg => TossTif::Opg,
        stock_broker_toss::TimeInForce::Unknown(_) => return None,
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

/// The client `Order` of a venue row (for the client's matcher).
fn order_of(row: &TossOrderRow) -> Option<stock_broker_toss::Order> {
    let status = match &row.status {
        TossOrderStatus::Pending => stock_broker_toss::OrderStatus::Pending,
        TossOrderStatus::PendingCancel => stock_broker_toss::OrderStatus::PendingCancel,
        TossOrderStatus::PendingReplace => stock_broker_toss::OrderStatus::PendingReplace,
        TossOrderStatus::PartialFilled => stock_broker_toss::OrderStatus::PartialFilled,
        TossOrderStatus::Filled => stock_broker_toss::OrderStatus::Filled,
        TossOrderStatus::Canceled => stock_broker_toss::OrderStatus::Canceled,
        TossOrderStatus::Rejected => stock_broker_toss::OrderStatus::Rejected,
        TossOrderStatus::CancelRejected => stock_broker_toss::OrderStatus::CancelRejected,
        TossOrderStatus::ReplaceRejected => stock_broker_toss::OrderStatus::ReplaceRejected,
        TossOrderStatus::Replaced => stock_broker_toss::OrderStatus::Replaced,
        TossOrderStatus::Unknown(code) => stock_broker_toss::OrderStatus::Unknown(code.clone()),
    };
    // An `orderedAt` that did not parse stays unparseable: the client's matcher
    // then keeps the order a candidate (it may only make the answer ambiguous).
    let ordered_at = row
        .ordered_at_ns
        .map(|ns| chrono::DateTime::from_timestamp_nanos(ns).to_rfc3339())
        .unwrap_or_default();
    Some(stock_broker_toss::Order {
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
        // time); the venue's market is the account's.
        currency: stock_broker_toss::Currency::Krw,
        ordered_at,
        canceled_at: None,
        execution: stock_broker_toss::OrderExecution {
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

/// A write's answer as the venue reads it (`TossError::submit_fate`).
#[cfg_attr(not(feature = "toss-live-order"), allow(dead_code))]
fn fate<T>(answer: Result<T, stock_broker_toss::TossError>) -> TossSend<T> {
    use stock_broker_toss::{SubmitFate, TossError};
    match answer {
        Ok(value) => TossSend::Accepted(value),
        Err(TossError::RateLimited { retry_after_s, .. }) => {
            TossSend::RateLimited { retry_after_s }
        }
        Err(error) => match error.submit_fate() {
            SubmitFate::NotSent => TossSend::NotSent {
                reason: error.to_string(),
            },
            SubmitFate::Unknown => TossSend::Unknown {
                stage: error.to_string(),
            },
            SubmitFate::Refused => match &error {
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
                    status: 0,
                    code: other.code().unwrap_or("-").to_string(),
                    message: other.to_string(),
                },
            },
        },
    }
}

// ───────────────────────────────────────────── the service thread

/// A write the thread has not started (`0`), started (`1`) or that its waiter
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

enum Command {
    Write {
        write: Write,
        claim: Arc<AtomicU8>,
        answer: mpsc::Sender<WriteAnswer>,
    },
    List(TossListStatus),
    Detail(String),
}

#[derive(Default)]
struct Shared {
    account: TossAccountCache,
    rows: VecDeque<TossOrderRow>,
    channel: TossChannel,
    open_at: Option<i64>,
    closed_at: Option<i64>,
    capable: Option<String>,
}

/// The production I/O (module doc).
pub struct TossService {
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    shared: Arc<Mutex<Shared>>,
    market: MarketId,
}

impl std::fmt::Debug for TossService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TossService")
            .field("market", &self.market)
            .finish_non_exhaustive()
    }
}

impl TossService {
    /// Loads the account's credentials from `env_file` (that path and nothing
    /// else — no process environment) and starts the service thread for the
    /// one brokerage account they open. Nothing is printed of the file.
    ///
    /// # Errors
    ///
    /// The credential file refused (file and key named, never a value), or
    /// the thread not started.
    pub fn start(
        env_file: &Path,
        token_cache_dir: Option<PathBuf>,
        market: MarketId,
    ) -> Result<TossService, String> {
        let credentials = stock_broker_toss::TossCredentials::load(env_file)
            .map_err(|error| error.to_string())?;
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("toss-live-io".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        if let Ok(mut shared) = thread_shared.lock() {
                            shared.capable =
                                Some(format!("the I/O runtime did not start: {error}"));
                        }
                        return;
                    }
                };
                runtime.block_on(run(
                    credentials,
                    token_cache_dir,
                    market,
                    receiver,
                    thread_shared,
                ));
            })
            .map_err(|error| error.to_string())?;
        Ok(TossService {
            commands,
            shared,
            market,
        })
    }

    fn write(&mut self, write: Write, wait: Duration) -> Option<WriteAnswer> {
        let claim = Arc::new(AtomicU8::new(PENDING));
        let (answer, receiver) = mpsc::channel();
        if self
            .commands
            .send(Command::Write {
                write,
                claim: Arc::clone(&claim),
                answer,
            })
            .is_err()
        {
            return None;
        }
        match receiver.recv_timeout(wait) {
            Ok(answer) => Some(answer),
            Err(_) => {
                // Withdrawn if the thread had not started it: then it never will.
                if claim
                    .compare_exchange(PENDING, WITHDRAWN, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    Some(WriteAnswer::Id(TossSend::Withdrawn {
                        reason: "the I/O thread did not start the request within the wait"
                            .to_string(),
                    }))
                } else {
                    Some(WriteAnswer::Id(TossSend::Unknown {
                        stage: "the wait ran out after the request started".to_string(),
                    }))
                }
            }
        }
    }

    fn id_write(&mut self, write: Write, wait: Duration) -> TossSend<String> {
        match self.write(write, wait) {
            Some(WriteAnswer::Id(answer)) => answer,
            Some(WriteAnswer::Unit(_)) | None => TossSend::NotSent {
                reason: "the I/O thread is not running".to_string(),
            },
        }
    }
}

impl TossBrokerIo for TossService {
    fn order_capable(&self) -> Result<(), String> {
        if !cfg!(feature = "toss-live-order") {
            return Err("execd was built without toss-live-order: no order sender".to_string());
        }
        match self.shared.lock() {
            Ok(shared) => shared.capable.clone().map_or(Ok(()), Err),
            Err(_) => Err("the I/O state lock is poisoned".to_string()),
        }
    }

    fn create(&mut self, order: &TossNewOrder, wait: Duration) -> TossSend<String> {
        self.id_write(Write::Create(order.clone()), wait)
    }

    fn cancel(&mut self, order_id: &str, wait: Duration) -> TossSend<String> {
        self.id_write(Write::Cancel(order_id.to_string()), wait)
    }

    fn create_conditional(&mut self, stop: &TossBackupStop, wait: Duration) -> TossSend<String> {
        self.id_write(Write::CreateConditional(stop.clone()), wait)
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
        )
    }

    fn cancel_conditional(&mut self, conditional_id: &str, wait: Duration) -> TossSend<()> {
        match self.write(Write::CancelConditional(conditional_id.to_string()), wait) {
            Some(WriteAnswer::Unit(answer)) => answer,
            Some(WriteAnswer::Id(TossSend::Withdrawn { reason })) => TossSend::Withdrawn { reason },
            Some(WriteAnswer::Id(TossSend::Unknown { stage })) => TossSend::Unknown { stage },
            Some(WriteAnswer::Id(_)) | None => TossSend::NotSent {
                reason: "the I/O thread is not running".to_string(),
            },
        }
    }

    fn account(&self) -> TossAccountCache {
        self.shared
            .lock()
            .map(|shared| shared.account.clone())
            .unwrap_or_default()
    }

    fn drain_rows(&mut self) -> Vec<TossOrderRow> {
        self.shared
            .lock()
            .map(|mut shared| shared.rows.drain(..).collect())
            .unwrap_or_default()
    }

    fn request_orders(&mut self, status: TossListStatus) {
        let _ = self.commands.send(Command::List(status));
    }

    fn request_order(&mut self, order_id: &str) {
        let _ = self.commands.send(Command::Detail(order_id.to_string()));
    }

    fn lists_received_at(&self) -> Option<i64> {
        self.shared.lock().ok().and_then(|shared| {
            let (open, closed) = (shared.open_at?, shared.closed_at?);
            Some(open.min(closed))
        })
    }

    fn channel(&self) -> TossChannel {
        self.shared
            .lock()
            .map(|shared| shared.channel)
            .unwrap_or_default()
    }

    fn resend_is_idempotent(&self, first_sent_ns: i64, now_ns: i64) -> bool {
        stock_broker_toss::resend_is_idempotent(first_sent_ns, now_ns)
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
        let attempt =
            stock_broker_toss::OrderAttempt::of_request(&request, first_sent_ns, last_sent_ns);
        // A row the client's model cannot hold could be the attempt's: the
        // answer is then ambiguous, never a unique match by omission.
        let mut orders = Vec::with_capacity(rows.len());
        for row in rows {
            match order_of(row) {
                Some(order) => orders.push(order),
                None => return TossMatch::Ambiguous(vec![row.order_id.clone()]),
            }
        }
        match stock_broker_toss::match_order(&attempt, &orders) {
            stock_broker_toss::Match::Unique(order) => TossMatch::Unique(order.order_id.clone()),
            stock_broker_toss::Match::None => TossMatch::None,
            stock_broker_toss::Match::Ambiguous(orders) => {
                TossMatch::Ambiguous(orders.into_iter().map(|o| o.order_id.clone()).collect())
            }
        }
    }
}

fn push_rows(shared: &Arc<Mutex<Shared>>, rows: impl IntoIterator<Item = TossOrderRow>) {
    if let Ok(mut shared) = shared.lock() {
        for row in rows {
            shared.rows.push_back(row);
        }
        while shared.rows.len() > MAX_QUEUED_ROWS {
            shared.rows.pop_front();
        }
    }
}

/// The service thread: the client, the account refresh, the order events,
/// the queued requests (module doc).
async fn run(
    credentials: stock_broker_toss::TossCredentials,
    token_cache_dir: Option<PathBuf>,
    market: MarketId,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
    shared: Arc<Mutex<Shared>>,
) {
    let fail = |why: String| {
        if let Ok(mut state) = shared.lock() {
            state.capable = Some(why);
        }
    };
    let client = match stock_broker_toss::TossClient::connect(credentials, token_cache_dir).await {
        Ok(client) => client,
        Err(error) => return fail(format!("the Toss client did not start: {error}")),
    };
    let account_seq = match client.accounts().await {
        Ok(accounts) => match stock_broker_toss::single_brokerage_account(&accounts) {
            Ok(seq) => seq,
            Err(why) => return fail(why.to_string()),
        },
        Err(error) => return fail(format!("GET /api/v1/accounts: {error}")),
    };
    let mut refresh = tokio::time::interval(ACCOUNT_REFRESH);
    let mut events = None;
    loop {
        if events.is_none() {
            match client.order_events(account_seq).await {
                Ok(stream) => {
                    events = Some(stream);
                    if let Ok(mut state) = shared.lock() {
                        state.channel = TossChannel {
                            connected: true,
                            continuous_since_ns: Some(now_ns()),
                        };
                    }
                    // A reconnect re-syncs from GET (asyncapi realtime-order).
                    let _ = list(&client, account_seq, TossListStatus::Open, &shared).await;
                }
                Err(_) => {
                    if let Ok(mut state) = shared.lock() {
                        state.channel = TossChannel::default();
                    }
                }
            }
        }
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { return };
                handle(&client, account_seq, command, &shared).await;
            }
            _ = refresh.tick() => {
                let at = now_ns();
                let power = client.buying_power(account_seq, currency(market)).await;
                let holdings = client.holdings(account_seq).await;
                if let Ok(mut state) = shared.lock() {
                    match power {
                        Ok(power) => {
                            state.account.buying_power = Some(Stamped {
                                value: dec(&power.cash_buying_power),
                                at_ns: at,
                            });
                        }
                        Err(error) if error.is_token_rejected() => {
                            state.account.auth_failed_at_ns = Some(at);
                        }
                        Err(_) => {}
                    }
                    if let Ok(holdings) = holdings {
                        state.account.holdings = Some(Stamped {
                            value: holdings
                                .items
                                .iter()
                                .map(|item| TossHolding {
                                    symbol: item.symbol.clone(),
                                    quantity: dec(&item.quantity),
                                })
                                .collect(),
                            at_ns: at,
                        });
                    }
                }
            }
            event = async {
                match events.as_mut() {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                match event {
                    Some(Ok(order)) => push_rows(&shared, row(&order, now_ns(), true)),
                    Some(Err(_)) | None => {
                        events = None;
                        if let Ok(mut state) = shared.lock() {
                            state.channel = TossChannel::default();
                        }
                    }
                }
            }
        }
    }
}

async fn list(
    client: &stock_broker_toss::TossClient,
    account_seq: i64,
    status: TossListStatus,
    shared: &Arc<Mutex<Shared>>,
) -> Result<(), String> {
    let wanted = match status {
        TossListStatus::Open => stock_broker_toss::ListStatus::Open,
        TossListStatus::Closed => stock_broker_toss::ListStatus::Closed,
    };
    let at = now_ns();
    let orders = client
        .orders(account_seq, wanted)
        .await
        .map_err(|error| error.to_string())?;
    push_rows(
        shared,
        orders.iter().filter_map(|order| row(order, at, false)),
    );
    if let Ok(mut state) = shared.lock() {
        match status {
            TossListStatus::Open => state.open_at = Some(at),
            TossListStatus::Closed => state.closed_at = Some(at),
        }
    }
    Ok(())
}

async fn handle(
    client: &stock_broker_toss::TossClient,
    account_seq: i64,
    command: Command,
    shared: &Arc<Mutex<Shared>>,
) {
    match command {
        Command::List(status) => {
            let _ = list(client, account_seq, status, shared).await;
        }
        Command::Detail(order_id) => {
            if let Ok(order) = client.order(account_seq, &order_id).await {
                push_rows(shared, row(&order, now_ns(), false));
            }
        }
        Command::Write {
            write,
            claim,
            answer,
        } => {
            // Started only if the waiter has not withdrawn it: the proof a
            // withdrawn write never leaves.
            if claim
                .compare_exchange(PENDING, STARTED, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            let reply = write_once(client, account_seq, write).await;
            let _ = answer.send(reply);
        }
    }
}

#[cfg(feature = "toss-live-order")]
async fn write_once(
    client: &stock_broker_toss::TossClient,
    account_seq: i64,
    write: Write,
) -> WriteAnswer {
    match write {
        Write::Create(order) => match create_request(&order) {
            Ok(request) => WriteAnswer::Id(fate(
                client
                    .create_order(account_seq, &request)
                    .await
                    .map(|response| response.order_id),
            )),
            Err(error) => WriteAnswer::Id(TossSend::NotSent {
                reason: error.to_string(),
            }),
        },
        Write::Cancel(order_id) => WriteAnswer::Id(fate(
            client
                .cancel_order(account_seq, &order_id)
                .await
                .map(|response| response.order_id),
        )),
        Write::CreateConditional(stop) => {
            let request = conditional_spec(&stop).and_then(|spec| {
                stock_broker_toss::ConditionalOrderCreateRequest::new(
                    &stop.symbol,
                    &stock_broker_toss::ClientOrderId::new(&stop.client_order_id)?,
                    &spec,
                )
            });
            match request {
                Ok(request) => WriteAnswer::Id(fate(
                    client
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
            match conditional_spec(&stop)
                .and_then(|spec| stock_broker_toss::ConditionalOrderModifyRequest::new(&spec))
            {
                Ok(request) => WriteAnswer::Id(fate(
                    client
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
            client.cancel_conditional_order(account_seq, &id).await,
        )),
    }
}

/// A build without `toss-live-order` holds no order sender: every write is
/// refused before anything leaves.
#[cfg(not(feature = "toss-live-order"))]
async fn write_once(
    _client: &stock_broker_toss::TossClient,
    _account_seq: i64,
    write: Write,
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

    /// The venue's key is one the client validates (`ClientOrderId::new`).
    #[test]
    fn the_venue_key_is_a_client_order_id() {
        let key = super::super::client_order_id("IDEM-KR-LIVE-1:W01:intent-0001");
        assert!(stock_broker_toss::ClientOrderId::new(&key).is_ok());
    }

    /// The venue's decimals round-trip through the client's.
    #[test]
    fn decimals_round_trip_through_the_client() {
        let value = TossDec::new(15_025, 2);
        let client = toss_decimal(value).expect("in range");
        assert_eq!(dec(&client), value);
    }
}
