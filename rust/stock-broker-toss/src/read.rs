//! The typed reads (feature `net`): account, holdings, order information,
//! order history (with paging), conditional-order history, and the market
//! data the order popup and the venue's preflight read (STAGE-BOUNDARIES
//! §9-3: "실거래는 토스 GET").
//!
//! Every read goes through [`TossClient::get_result`] (token, bucket, retry
//! rule). Query values are checked before sending — a symbol against the
//! spec's `^[A-Za-z0-9.\-]+$`, a page `limit` against 1–100, a date against
//! `YYYY-MM-DD`, a path id against the URL-safe alphabet — so no request is
//! sent that Toss can only refuse.

use crate::client::TossClient;
use crate::endpoint::Operation;
use crate::error::TossError;
use crate::model::{
    Account, BuyingPowerResponse, Commission, ConditionalOrderDetailResponse, Currency,
    HoldingsOverview, ListStatus, Order, OrderbookResponse, PaginatedConditionalOrderResponse,
    PaginatedOrderResponse, PriceLimitResponse, PriceResponse, SellableQuantityResponse,
};
use crate::request::validate_path_id;
use crate::transport::Transport;

/// `limit` of a `CLOSED` order page and of a conditional-order page: 1–100.
pub const MAX_PAGE_LIMIT: u32 = 100;
/// `symbols` of `GET /api/v1/prices`: at most 200.
pub const MAX_PRICE_SYMBOLS: usize = 200;

fn invalid(field: &'static str, reason: &str) -> TossError {
    TossError::InvalidRequest {
        field,
        reason: reason.to_string(),
    }
}

/// Checks a query symbol: the spec's `^[A-Za-z0-9.\-]+$` (market-free).
///
/// # Errors
///
/// [`TossError::InvalidRequest`] (field `symbol`).
pub fn validate_query_symbol(symbol: &str) -> Result<(), TossError> {
    if !symbol.is_empty()
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        Ok(())
    } else {
        Err(invalid("symbol", "must match ^[A-Za-z0-9.\\-]+$"))
    }
}

fn validate_date(raw: &str, field: &'static str) -> Result<(), TossError> {
    if raw.len() == 10 && chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok() {
        Ok(())
    } else {
        Err(invalid(field, "must be YYYY-MM-DD"))
    }
}

fn validate_limit(limit: u32) -> Result<(), TossError> {
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(())
    } else {
        Err(invalid("limit", "must be 1 to 100"))
    }
}

fn validate_cursor(cursor: &str) -> Result<(), TossError> {
    // The conditional-order cursor's pattern is `^[A-Za-z0-9_\-]+$`; the order
    // cursor is base64 (`…=` in the example). Both are bounded and printable.
    if !cursor.is_empty()
        && cursor.len() <= 1_024
        && cursor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_=+/".contains(&b))
    {
        Ok(())
    } else {
        Err(invalid("cursor", "not a cursor this API issues"))
    }
}

/// The order-history filters (`symbol`, `from`, `to` — dates are KST, on
/// `orderedAt`, inclusive).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OrderFilter {
    /// Only this symbol.
    pub symbol: Option<String>,
    /// `from` `YYYY-MM-DD`.
    pub from: Option<String>,
    /// `to` `YYYY-MM-DD`.
    pub to: Option<String>,
}

impl OrderFilter {
    fn query(&self, status: ListStatus) -> Result<Vec<(&'static str, String)>, TossError> {
        let mut query = vec![("status", status.as_str().to_string())];
        if let Some(symbol) = &self.symbol {
            validate_query_symbol(symbol)?;
            query.push(("symbol", symbol.clone()));
        }
        if let Some(from) = &self.from {
            validate_date(from, "from")?;
            query.push(("from", from.clone()));
        }
        if let Some(to) = &self.to {
            validate_date(to, "to")?;
            query.push(("to", to.clone()));
        }
        Ok(query)
    }
}

impl<T: Transport> TossClient<T> {
    /// `GET /api/v1/accounts` — the entry point: `accountSeq` of every
    /// normal account ([`crate::model::single_brokerage_account`]).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn accounts(&mut self) -> Result<Vec<Account>, TossError> {
        let op = Operation::GetAccounts;
        self.get_result(op, op.path_template(), None, &[]).await
    }

    /// `GET /api/v1/holdings[?symbol=]`.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn holdings(
        &mut self,
        account_seq: i64,
        symbol: Option<&str>,
    ) -> Result<HoldingsOverview, TossError> {
        let op = Operation::GetHoldings;
        let mut query = Vec::new();
        if let Some(symbol) = symbol {
            validate_query_symbol(symbol)?;
            query.push(("symbol", symbol.to_string()));
        }
        self.get_result(op, op.path_template(), Some(account_seq), &query)
            .await
    }

    /// `GET /api/v1/buying-power?currency=` — cash buying power (no margin).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn buying_power(
        &mut self,
        account_seq: i64,
        currency: &Currency,
    ) -> Result<BuyingPowerResponse, TossError> {
        if !currency.is_known() {
            return Err(invalid("currency", "must be KRW or USD"));
        }
        let op = Operation::GetBuyingPower;
        self.get_result(
            op,
            op.path_template(),
            Some(account_seq),
            &[("currency", currency.as_str().to_string())],
        )
        .await
    }

    /// `GET /api/v1/sellable-quantity?symbol=`.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn sellable_quantity(
        &mut self,
        account_seq: i64,
        symbol: &str,
    ) -> Result<SellableQuantityResponse, TossError> {
        validate_query_symbol(symbol)?;
        let op = Operation::GetSellableQuantity;
        self.get_result(
            op,
            op.path_template(),
            Some(account_seq),
            &[("symbol", symbol.to_string())],
        )
        .await
    }

    /// `GET /api/v1/commissions`.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn commissions(&mut self, account_seq: i64) -> Result<Vec<Commission>, TossError> {
        let op = Operation::GetCommissions;
        self.get_result(op, op.path_template(), Some(account_seq), &[])
            .await
    }

    /// `GET /api/v1/orders?status=OPEN` — every working order (the spec: OPEN
    /// is not paged; `limit`/`cursor` are ignored). An answer that claims a
    /// next page is refused rather than read as complete.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read; [`TossError::Decode`] for an OPEN answer
    /// with `hasNext`.
    pub async fn open_orders(
        &mut self,
        account_seq: i64,
        filter: &OrderFilter,
    ) -> Result<Vec<Order>, TossError> {
        let op = Operation::GetOrders;
        let query = filter.query(ListStatus::Open)?;
        let page: PaginatedOrderResponse = self
            .get_result(op, op.path_template(), Some(account_seq), &query)
            .await?;
        if page.has_next {
            return Err(TossError::Decode {
                op,
                reason: "status=OPEN answered hasNext=true (OPEN is documented unpaged)"
                    .to_string(),
            });
        }
        Ok(page.orders)
    }

    /// One `GET /api/v1/orders?status=CLOSED` page.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn closed_orders_page(
        &mut self,
        account_seq: i64,
        filter: &OrderFilter,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<PaginatedOrderResponse, TossError> {
        validate_limit(limit)?;
        let op = Operation::GetOrders;
        let mut query = filter.query(ListStatus::Closed)?;
        if let Some(cursor) = cursor {
            validate_cursor(cursor)?;
            query.push(("cursor", cursor.to_string()));
        }
        query.push(("limit", limit.to_string()));
        self.get_result(op, op.path_template(), Some(account_seq), &query)
            .await
    }

    /// Every `CLOSED` page, `limit` 100, at most `max_pages`.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of a page; [`TossError::Decode`] for `hasNext`
    /// without a cursor; [`TossError::TooManyPages`] past `max_pages` — a
    /// history is whole or not used.
    pub async fn closed_orders(
        &mut self,
        account_seq: i64,
        filter: &OrderFilter,
        max_pages: usize,
    ) -> Result<Vec<Order>, TossError> {
        let op = Operation::GetOrders;
        let mut orders = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..max_pages {
            let page = self
                .closed_orders_page(account_seq, filter, cursor.as_deref(), MAX_PAGE_LIMIT)
                .await?;
            orders.extend(page.orders);
            if !page.has_next {
                return Ok(orders);
            }
            match page.next_cursor {
                Some(next) if !next.is_empty() => cursor = Some(next),
                _ => {
                    return Err(TossError::Decode {
                        op,
                        reason: "hasNext=true without nextCursor".to_string(),
                    });
                }
            }
        }
        Err(TossError::TooManyPages { op, max_pages })
    }

    /// `GET /api/v1/orders/{orderId}` — any status.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read (`404 order-not-found` included).
    pub async fn order(&mut self, account_seq: i64, order_id: &str) -> Result<Order, TossError> {
        validate_path_id(order_id, "orderId")?;
        let path = format!("/api/v1/orders/{order_id}");
        self.get_result(Operation::GetOrder, &path, Some(account_seq), &[])
            .await
    }

    /// One `GET /api/v1/conditional-orders` page (orders of other channels —
    /// the Toss app — included).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn conditional_orders_page(
        &mut self,
        account_seq: i64,
        status: ListStatus,
        symbol: Option<&str>,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<PaginatedConditionalOrderResponse, TossError> {
        validate_limit(limit)?;
        let op = Operation::GetConditionalOrders;
        let mut query = vec![("status", status.as_str().to_string())];
        if let Some(symbol) = symbol {
            validate_query_symbol(symbol)?;
            query.push(("symbol", symbol.to_string()));
        }
        if let Some(cursor) = cursor {
            validate_cursor(cursor)?;
            query.push(("cursor", cursor.to_string()));
        }
        query.push(("limit", limit.to_string()));
        self.get_result(op, op.path_template(), Some(account_seq), &query)
            .await
    }

    /// `GET /api/v1/conditional-orders/{conditionalOrderId}`.
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn conditional_order(
        &mut self,
        account_seq: i64,
        conditional_order_id: &str,
    ) -> Result<ConditionalOrderDetailResponse, TossError> {
        validate_path_id(conditional_order_id, "conditionalOrderId")?;
        let path = format!("/api/v1/conditional-orders/{conditional_order_id}");
        self.get_result(
            Operation::GetConditionalOrder,
            &path,
            Some(account_seq),
            &[],
        )
        .await
    }

    /// `GET /api/v1/price-limits?symbol=` (no account).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn price_limit(&mut self, symbol: &str) -> Result<PriceLimitResponse, TossError> {
        validate_query_symbol(symbol)?;
        let op = Operation::GetPriceLimit;
        self.get_result(
            op,
            op.path_template(),
            None,
            &[("symbol", symbol.to_string())],
        )
        .await
    }

    /// `GET /api/v1/prices?symbols=a,b,…` (1–200, no account).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn prices(&mut self, symbols: &[&str]) -> Result<Vec<PriceResponse>, TossError> {
        if symbols.is_empty() || symbols.len() > MAX_PRICE_SYMBOLS {
            return Err(invalid("symbols", "1 to 200 symbols"));
        }
        for symbol in symbols {
            validate_query_symbol(symbol)?;
        }
        let op = Operation::GetPrices;
        self.get_result(
            op,
            op.path_template(),
            None,
            &[("symbols", symbols.join(","))],
        )
        .await
    }

    /// `GET /api/v1/orderbook?symbol=` (no account).
    ///
    /// # Errors
    ///
    /// Any [`TossError`] of the read.
    pub async fn orderbook(&mut self, symbol: &str) -> Result<OrderbookResponse, TossError> {
        validate_query_symbol(symbol)?;
        let op = Operation::GetOrderbook;
        self.get_result(
            op,
            op.path_template(),
            None,
            &[("symbol", symbol.to_string())],
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_checked() {
        validate_query_symbol("005930").expect("kr");
        validate_query_symbol("BRK.B").expect("us");
        assert!(validate_query_symbol("a b").is_err());
        assert!(validate_query_symbol("").is_err());
        let filter = OrderFilter {
            symbol: Some("005930".to_string()),
            from: Some("2026-10-14".to_string()),
            to: None,
        };
        assert_eq!(
            filter.query(ListStatus::Closed).expect("query"),
            vec![
                ("status", "CLOSED".to_string()),
                ("symbol", "005930".to_string()),
                ("from", "2026-10-14".to_string())
            ]
        );
        let bad_date = OrderFilter {
            from: Some("2026/10/14".to_string()),
            ..OrderFilter::default()
        };
        assert!(bad_date.query(ListStatus::Open).is_err());
        assert!(validate_limit(0).is_err() && validate_limit(101).is_err());
        validate_limit(100).expect("100");
        validate_cursor("eyJvcmRlcmVkQXQiOiIyMDI2LTAzLTI4VDA5OjMwOjAwKzA5OjAwIiwib3JkZXJJZCI6Ik9SRDIwMjYwMzI4MDAxIn0=")
            .expect("spec cursor");
        validate_cursor("bmV4dC1rZXk").expect("conditional cursor");
        assert!(validate_cursor("a&b").is_err());
    }
}
