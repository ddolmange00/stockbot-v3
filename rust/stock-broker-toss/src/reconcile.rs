//! What an UNKNOWN write became — the two pure rules the execd adapter applies.
//!
//! # The idempotency window
//!
//! `clientOrderId` is an idempotency key **for 10 minutes**: a re-request with
//! the same key returns the first request's result; after 10 minutes the same
//! key is a **new order** (`OrderCreateRequest…clientOrderId` description, and
//! `ConditionalOrderCreateRequest.clientOrderId` "주문 생성 API 와 동일"). So
//! an UNKNOWN create is resolved, in order:
//!
//! 1. inside the window ([`resend_is_idempotent`]): re-request the **same**
//!    body with the **same** key — Toss answers the first result (or `409
//!    request-in-progress`: wait and ask again, still inside the window);
//! 2. past it: only the broker's own records — `GET /api/v1/orders?status=OPEN`
//!    and `?status=CLOSED` (and `GET /api/v1/orders/{orderId}`), matched by
//!    [`match_order`]. Never a resend: the same key would place a second order.
//!
//! # Why "no order found" is not "safe to resend"
//!
//! [`Match::None`] means only that the lists read did not show the order: the
//! answer may predate the order's record, the order may be on a `CLOSED` page
//! not read, its `orderedAt` may fall outside the window (clock skew), or Toss
//! may list it under a status not yet known. The `Order` model carries no
//! `clientOrderId`, so nothing in the history can prove an order **absent**.
//! `None` keeps the attempt UNKNOWN: inside the window the same-key re-request
//! settles it; past the window it goes to an operator. [`Match::Ambiguous`]
//! (two or more candidates) goes to an operator at once — never "pick one".

use std::time::Duration;

use crate::model::{Order, OrderType, Side, TimeInForce};
use crate::request::{OrderCreateRequest, OrderSize};
use crate::value::TossDecimal;

/// The idempotency key's validity (spec: "멱등성 키는 10분간 유효").
pub const IDEMPOTENCY_WINDOW: Duration = Duration::from_secs(10 * 60);

/// What [`resend_is_idempotent`] keeps back from [`IDEMPOTENCY_WINDOW`]: 60 s.
///
/// Our clock starts the window at `first_sent_ns`; Toss's starts when it
/// receives the first request — later, which is in our favour — but these
/// eat into it:
///
/// * the re-request's own transit and queueing before Toss checks the key:
///   up to the request timeout (10 s);
/// * a step of the wall clock between the two instants (`first_sent_ns` is
///   wall-clock and persisted, so it survives a restart; Windows time sync
///   steps it — `w32time` has been seen unsynchronized on this host): 30 s;
/// * how Toss measures "10분" (a key store's TTL granularity, its own clock):
///   unpublished, 20 s.
///
/// Resending a second too late places a second order; asking the order list
/// a minute early costs one reconcile. The margin is the sum.
pub const IDEMPOTENCY_SAFETY_MARGIN: Duration = Duration::from_secs(60);

fn ns(duration: Duration) -> i64 {
    i64::try_from(duration.as_nanos()).unwrap_or(i64::MAX)
}

/// Whether re-sending the same body with the same `clientOrderId` at `now_ns`
/// is still answered with the first request's result: only within
/// [`IDEMPOTENCY_WINDOW`] − [`IDEMPOTENCY_SAFETY_MARGIN`] of the first send
/// (wall-clock ns). A clock that reads earlier than the first send says
/// nothing trustworthy: `false`.
pub fn resend_is_idempotent(first_sent_ns: i64, now_ns: i64) -> bool {
    let Some(elapsed) = now_ns.checked_sub(first_sent_ns) else {
        return false;
    };
    elapsed >= 0 && elapsed < ns(IDEMPOTENCY_WINDOW) - ns(IDEMPOTENCY_SAFETY_MARGIN)
}

/// How long after `now_ns` a re-request with the same key still falls inside
/// the window [`resend_is_idempotent`] grants — what a re-request must still
/// leave within (safety audit HIGH-2: the window is judged when the request
/// leaves, not when it was decided); `None` once it has closed.
pub fn resend_remaining(first_sent_ns: i64, now_ns: i64) -> Option<Duration> {
    let elapsed = now_ns.checked_sub(first_sent_ns)?;
    if elapsed < 0 {
        return None;
    }
    let open = ns(IDEMPOTENCY_WINDOW) - ns(IDEMPOTENCY_SAFETY_MARGIN);
    let left = open.checked_sub(elapsed)?;
    (left > 0).then(|| Duration::from_nanos(u64::try_from(left).unwrap_or(0)))
}

/// The window around the send(s) in which a broker order's `orderedAt` may
/// fall and still be this attempt's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchWindow {
    /// Allowed before the first send (the two clocks' skew).
    pub before_ns: i64,
    /// Allowed after the last send (transit, queueing, skew).
    pub after_ns: i64,
}

/// `[U]` prior: 5 s of skew before the first send, 2 minutes after the last.
/// A wider window only admits more candidates, which the uniqueness rule then
/// refuses — it can turn a `Unique` into `Ambiguous`, never into a wrong match.
pub const DEFAULT_MATCH_WINDOW: MatchWindow = MatchWindow {
    before_ns: 5 * 1_000_000_000,
    after_ns: 120 * 1_000_000_000,
};

/// One create attempt as it was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderAttempt {
    /// 종목 심볼.
    pub symbol: String,
    /// 주문 방향.
    pub side: Side,
    /// 호가 유형.
    pub order_type: OrderType,
    /// 주문 유효 조건 as Toss applies it (`DAY` when none was sent).
    pub time_in_force: TimeInForce,
    /// 수량 or 금액.
    pub size: OrderSize,
    /// 지정가.
    pub price: Option<TossDecimal>,
    /// The first send, wall-clock ns.
    pub first_sent_ns: i64,
    /// The last send of the same key (= `first_sent_ns` when sent once).
    pub last_sent_ns: i64,
}

impl OrderAttempt {
    /// The attempt of `request`, sent first at `first_sent_ns` and last at
    /// `last_sent_ns`.
    pub fn of_request(
        request: &OrderCreateRequest,
        first_sent_ns: i64,
        last_sent_ns: i64,
    ) -> OrderAttempt {
        OrderAttempt {
            symbol: request.symbol().to_string(),
            side: request.side().clone(),
            order_type: request.order_type().clone(),
            time_in_force: request.effective_time_in_force(),
            size: request.size().clone(),
            price: request.price().copied(),
            first_sent_ns,
            last_sent_ns: last_sent_ns.max(first_sent_ns),
        }
    }

    /// Whether `order` could be this attempt's (every field equal, `orderedAt`
    /// inside `window`). A record of a refused cancel or modify
    /// (`CANCEL_REJECTED`/`REPLACE_REJECTED`) is never a create. An
    /// `orderedAt` that does not parse keeps the order a candidate: it could be
    /// this attempt's, so it may only make the answer ambiguous.
    pub fn could_be(&self, order: &Order, window: MatchWindow) -> bool {
        if order.status.is_rejected_operation_record() {
            return false;
        }
        if !order.symbol.eq_ignore_ascii_case(&self.symbol)
            || order.side != self.side
            || order.order_type != self.order_type
            || order.time_in_force != self.time_in_force
        {
            return false;
        }
        let size_matches = match &self.size {
            OrderSize::Quantity(quantity) => {
                order.order_amount.is_none() && order.quantity.same_value(quantity)
            }
            OrderSize::Amount(amount) => order
                .order_amount
                .as_ref()
                .is_some_and(|ordered| ordered.same_value(amount)),
        };
        if !size_matches {
            return false;
        }
        let price_matches = match (&self.price, &order.price) {
            (Some(ours), Some(theirs)) => ours.same_value(theirs),
            (None, None) => true,
            _ => false,
        };
        if !price_matches {
            return false;
        }
        match ordered_at_ns(&order.ordered_at) {
            Some(at) => {
                at >= self.first_sent_ns.saturating_sub(window.before_ns)
                    && at <= self.last_sent_ns.saturating_add(window.after_ns)
            }
            None => true,
        }
    }
}

/// `orderedAt` (ISO 8601 with offset, KST, with or without `.SSS`) as
/// wall-clock ns.
pub fn ordered_at_ns(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()?
        .timestamp_nanos_opt()
}

/// What the broker's orders say of one attempt (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Match<'a> {
    /// Exactly one order could be the attempt's: it is.
    Unique(&'a Order),
    /// None could be — **not** proof the order does not exist (module doc).
    None,
    /// Two or more could be: an operator decides.
    Ambiguous(Vec<&'a Order>),
}

/// [`match_order_within`] with [`DEFAULT_MATCH_WINDOW`]. `orders` is every
/// order read (OPEN and CLOSED pages), with the orders the caller already
/// owns (other attempts' known order ids) removed first.
pub fn match_order<'a>(attempt: &OrderAttempt, orders: &'a [Order]) -> Match<'a> {
    match_order_within(attempt, orders, DEFAULT_MATCH_WINDOW)
}

/// The candidates of `attempt` among `orders` (an order id listed twice — an
/// OPEN and a CLOSED read of the same order — counts once).
pub fn match_order_within<'a>(
    attempt: &OrderAttempt,
    orders: &'a [Order],
    window: MatchWindow,
) -> Match<'a> {
    let mut candidates: Vec<&'a Order> = Vec::new();
    for order in orders {
        if attempt.could_be(order, window)
            && !candidates
                .iter()
                .any(|seen| seen.order_id == order.order_id)
        {
            candidates.push(order);
        }
    }
    match candidates.len() {
        0 => Match::None,
        1 => Match::Unique(candidates[0]),
        _ => Match::Ambiguous(candidates),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Currency, OrderExecution, OrderStatus};

    const SEC: i64 = 1_000_000_000;
    // 2026-03-29T09:30:00+09:00
    const T: i64 = 1_774_744_200 * SEC;

    fn d(raw: &str) -> TossDecimal {
        TossDecimal::parse(raw).expect(raw)
    }

    fn order(id: &str, ordered_at: &str) -> Order {
        Order {
            order_id: id.to_string(),
            symbol: "005930".to_string(),
            side: Side::Buy,
            order_type: OrderType::Limit,
            time_in_force: TimeInForce::Day,
            status: OrderStatus::Pending,
            price: Some(d("70000")),
            quantity: d("10"),
            order_amount: None,
            currency: Currency::Krw,
            ordered_at: ordered_at.to_string(),
            canceled_at: None,
            execution: OrderExecution {
                filled_quantity: d("0"),
                average_filled_price: None,
                filled_amount: None,
                commission: None,
                tax: None,
                filled_at: None,
                settlement_date: None,
            },
        }
    }

    fn attempt() -> OrderAttempt {
        OrderAttempt {
            symbol: "005930".to_string(),
            side: Side::Buy,
            order_type: OrderType::Limit,
            time_in_force: TimeInForce::Day,
            size: OrderSize::Quantity(d("10.0")),
            price: Some(d("70000")),
            first_sent_ns: T,
            last_sent_ns: T,
        }
    }

    #[test]
    fn the_ten_minute_boundary() {
        let limit = 9 * 60 * SEC;
        assert!(resend_is_idempotent(T, T));
        assert!(resend_is_idempotent(T, T + limit - 1));
        assert!(!resend_is_idempotent(T, T + limit), "the margin is kept");
        assert!(!resend_is_idempotent(T, T + 10 * 60 * SEC));
        assert!(
            !resend_is_idempotent(T, T - 1),
            "a clock behind the first send"
        );
        assert!(!resend_is_idempotent(i64::MIN, i64::MAX), "overflow");
        // HIGH-2: what is left of the window, the same boundary.
        assert_eq!(resend_remaining(T, T), Some(Duration::from_secs(9 * 60)));
        assert_eq!(
            resend_remaining(T, T + limit - 1),
            Some(Duration::from_nanos(1))
        );
        assert_eq!(resend_remaining(T, T + limit), None, "the margin is kept");
        assert_eq!(
            resend_remaining(T, T - 1),
            None,
            "a clock behind the first send"
        );
        assert_eq!(resend_remaining(i64::MIN, i64::MAX), None, "overflow");
        for now in [T, T + SEC, T + limit - 1, T + limit, T + limit + 1, T - 1] {
            assert_eq!(
                resend_remaining(T, now).is_some(),
                resend_is_idempotent(T, now),
                "the two rules agree at {now}"
            );
        }
        assert_eq!(ordered_at_ns("2026-03-29T09:30:00+09:00"), Some(T));
        assert_eq!(ordered_at_ns("2026-03-29T09:30:00.000+09:00"), Some(T));
    }

    #[test]
    fn unique_none_and_ambiguous() {
        let ours = order("o1", "2026-03-29T09:30:01.250+09:00");
        let orders = vec![ours.clone()];
        assert_eq!(match_order(&attempt(), &orders), Match::Unique(&orders[0]));
        // The same order read twice (OPEN, then CLOSED) is one candidate.
        let twice = vec![ours.clone(), ours.clone()];
        assert!(matches!(match_order(&attempt(), &twice), Match::Unique(_)));

        let mut other_price = ours.clone();
        other_price.price = Some(d("70100"));
        let mut other_side = ours.clone();
        other_side.side = Side::Sell;
        let mut too_early = ours.clone();
        too_early.ordered_at = "2026-03-29T09:29:50+09:00".to_string();
        let mut too_late = ours.clone();
        too_late.ordered_at = "2026-03-29T09:32:01+09:00".to_string();
        let mut refused_cancel = ours.clone();
        refused_cancel.status = OrderStatus::CancelRejected;
        let none = vec![other_price, other_side, too_early, too_late, refused_cancel];
        assert_eq!(match_order(&attempt(), &none), Match::None);

        let mut twin = order("o2", "2026-03-29T09:30:02+09:00");
        twin.status = OrderStatus::Filled;
        let two = vec![ours.clone(), twin];
        match match_order(&attempt(), &two) {
            Match::Ambiguous(found) => assert_eq!(found.len(), 2),
            other => panic!("{other:?}"),
        }
        let mut unparseable = order("o3", "yesterday");
        unparseable.status = OrderStatus::Canceled;
        let with_unparseable = vec![ours, unparseable];
        assert!(
            matches!(
                match_order(&attempt(), &with_unparseable),
                Match::Ambiguous(_)
            ),
            "an order whose time cannot be read could be ours"
        );
    }

    #[test]
    fn amount_orders_match_on_the_amount() {
        let mut amount_order = order("a1", "2026-03-29T09:30:00+09:00");
        amount_order.symbol = "AAPL".to_string();
        amount_order.order_type = OrderType::Market;
        amount_order.price = None;
        amount_order.order_amount = Some(d("100.50"));
        amount_order.quantity = d("0");
        let attempt = OrderAttempt {
            symbol: "aapl".to_string(),
            order_type: OrderType::Market,
            size: OrderSize::Amount(d("100.5")),
            price: None,
            ..attempt()
        };
        let orders = vec![amount_order];
        assert_eq!(match_order(&attempt, &orders), Match::Unique(&orders[0]));
        let quantity_attempt = OrderAttempt {
            size: OrderSize::Quantity(d("0")),
            ..attempt
        };
        assert_eq!(match_order(&quantity_attempt, &orders), Match::None);
    }
}
