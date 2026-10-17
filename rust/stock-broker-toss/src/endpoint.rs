//! The operations this crate calls, their HTTP method and path, and the
//! **Rate Limits Group** each belongs to.
//!
//! Every operation of `openapi.json` 1.2.24 states its group in its description
//! (`**Rate Limits Group**: \`ORDER\``). [`SPEC_OPERATIONS`] is that statement
//! for all 41 operations, extracted from the spec; [`Operation`] is the subset
//! this crate implements, and a test pins that each one's group is the spec's.
//! Limits are per group, not per path: the group is the key of the rate
//! bucket ([`crate::pacing`]).

use std::fmt;

/// A Rate Limits Group, spelled as the spec spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RateGroup {
    /// `AUTH` — `POST /oauth2/token`.
    Auth,
    /// `MARKET_DATA` — orderbook, prices, trades, price limits.
    MarketData,
    /// `MARKET_DATA_CHART` — candles.
    MarketDataChart,
    /// `STOCK`.
    Stock,
    /// `STOCK_ALL`.
    StockAll,
    /// `STOCK_TRADING_TREND`.
    StockTradingTrend,
    /// `MARKET_INFO`.
    MarketInfo,
    /// `RANKING`.
    Ranking,
    /// `MARKET_INDICATOR`.
    MarketIndicator,
    /// `MARKET_INDICATOR_CHART`.
    MarketIndicatorChart,
    /// `SECTOR`.
    Sector,
    /// `SECTOR_RANKING`.
    SectorRanking,
    /// `ACCOUNT` — `GET /api/v1/accounts`.
    Account,
    /// `ASSET` — `GET /api/v1/holdings`.
    Asset,
    /// `ORDER_HISTORY` — `GET /api/v1/orders`, `GET /api/v1/orders/{orderId}`.
    OrderHistory,
    /// `ORDER` — create, modify, cancel.
    Order,
    /// `CONDITIONAL_ORDER` — conditional create, modify, cancel.
    ConditionalOrder,
    /// `CONDITIONAL_ORDER_HISTORY` — conditional list and detail.
    ConditionalOrderHistory,
    /// `ORDER_INFO` — buying power, sellable quantity, commissions.
    OrderInfo,
}

impl RateGroup {
    /// Every group the spec names.
    pub const ALL: [RateGroup; 19] = [
        RateGroup::Auth,
        RateGroup::MarketData,
        RateGroup::MarketDataChart,
        RateGroup::Stock,
        RateGroup::StockAll,
        RateGroup::StockTradingTrend,
        RateGroup::MarketInfo,
        RateGroup::Ranking,
        RateGroup::MarketIndicator,
        RateGroup::MarketIndicatorChart,
        RateGroup::Sector,
        RateGroup::SectorRanking,
        RateGroup::Account,
        RateGroup::Asset,
        RateGroup::OrderHistory,
        RateGroup::Order,
        RateGroup::ConditionalOrder,
        RateGroup::ConditionalOrderHistory,
        RateGroup::OrderInfo,
    ];

    /// The spec's spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            RateGroup::Auth => "AUTH",
            RateGroup::MarketData => "MARKET_DATA",
            RateGroup::MarketDataChart => "MARKET_DATA_CHART",
            RateGroup::Stock => "STOCK",
            RateGroup::StockAll => "STOCK_ALL",
            RateGroup::StockTradingTrend => "STOCK_TRADING_TREND",
            RateGroup::MarketInfo => "MARKET_INFO",
            RateGroup::Ranking => "RANKING",
            RateGroup::MarketIndicator => "MARKET_INDICATOR",
            RateGroup::MarketIndicatorChart => "MARKET_INDICATOR_CHART",
            RateGroup::Sector => "SECTOR",
            RateGroup::SectorRanking => "SECTOR_RANKING",
            RateGroup::Account => "ACCOUNT",
            RateGroup::Asset => "ASSET",
            RateGroup::OrderHistory => "ORDER_HISTORY",
            RateGroup::Order => "ORDER",
            RateGroup::ConditionalOrder => "CONDITIONAL_ORDER",
            RateGroup::ConditionalOrderHistory => "CONDITIONAL_ORDER_HISTORY",
            RateGroup::OrderInfo => "ORDER_INFO",
        }
    }
}

impl fmt::Display for RateGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `(operationId, method, path, group)` of every operation in `openapi.json`
/// 1.2.24, in the spec's order (extracted from each operation's description).
pub const SPEC_OPERATIONS: [(&str, &str, &str, RateGroup); 41] = [
    ("issueOAuth2Token", "POST", "/oauth2/token", RateGroup::Auth),
    (
        "getOrderbook",
        "GET",
        "/api/v1/orderbook",
        RateGroup::MarketData,
    ),
    ("getPrices", "GET", "/api/v1/prices", RateGroup::MarketData),
    ("getTrades", "GET", "/api/v1/trades", RateGroup::MarketData),
    (
        "getPriceLimit",
        "GET",
        "/api/v1/price-limits",
        RateGroup::MarketData,
    ),
    (
        "getCandles",
        "GET",
        "/api/v1/candles",
        RateGroup::MarketDataChart,
    ),
    ("getStocks", "GET", "/api/v1/stocks", RateGroup::Stock),
    (
        "listStocks",
        "GET",
        "/api/v1/stocks/all",
        RateGroup::StockAll,
    ),
    (
        "getStockWarnings",
        "GET",
        "/api/v1/stocks/{symbol}/warnings",
        RateGroup::Stock,
    ),
    (
        "getStockInvestorTrading",
        "GET",
        "/api/v1/stocks/{symbol}/investor-trading",
        RateGroup::StockTradingTrend,
    ),
    (
        "getStockProgramTrades",
        "GET",
        "/api/v1/stocks/{symbol}/program-trades",
        RateGroup::StockTradingTrend,
    ),
    (
        "getStockShortSelling",
        "GET",
        "/api/v1/stocks/{symbol}/short-selling",
        RateGroup::StockTradingTrend,
    ),
    (
        "getStockCreditTrades",
        "GET",
        "/api/v1/stocks/{symbol}/credit-trades",
        RateGroup::StockTradingTrend,
    ),
    (
        "getStockSecuritiesLending",
        "GET",
        "/api/v1/stocks/{symbol}/securities-lending",
        RateGroup::StockTradingTrend,
    ),
    (
        "getExchangeRate",
        "GET",
        "/api/v1/exchange-rate",
        RateGroup::MarketInfo,
    ),
    (
        "getKrMarketCalendar",
        "GET",
        "/api/v1/market-calendar/KR",
        RateGroup::MarketInfo,
    ),
    (
        "getUsMarketCalendar",
        "GET",
        "/api/v1/market-calendar/US",
        RateGroup::MarketInfo,
    ),
    ("getRankings", "GET", "/api/v1/rankings", RateGroup::Ranking),
    (
        "getMarketIndicatorPrices",
        "GET",
        "/api/v1/market-indicators/prices",
        RateGroup::MarketIndicator,
    ),
    (
        "getMarketIndicatorCandles",
        "GET",
        "/api/v1/market-indicators/{symbol}/candles",
        RateGroup::MarketIndicatorChart,
    ),
    (
        "getMarketIndicatorInvestorTrading",
        "GET",
        "/api/v1/market-indicators/{symbol}/investor-trading",
        RateGroup::MarketIndicator,
    ),
    ("listSectors", "GET", "/api/v1/sectors", RateGroup::Sector),
    (
        "getSectorRankings",
        "GET",
        "/api/v1/sectors/rankings",
        RateGroup::SectorRanking,
    ),
    (
        "getSector",
        "GET",
        "/api/v1/sectors/{sectorId}",
        RateGroup::Sector,
    ),
    (
        "getSectorStocks",
        "GET",
        "/api/v1/sectors/{sectorId}/stocks",
        RateGroup::Sector,
    ),
    (
        "getSectorEtfs",
        "GET",
        "/api/v1/sectors/{sectorId}/etfs",
        RateGroup::Sector,
    ),
    ("getAccounts", "GET", "/api/v1/accounts", RateGroup::Account),
    ("getHoldings", "GET", "/api/v1/holdings", RateGroup::Asset),
    (
        "getOrders",
        "GET",
        "/api/v1/orders",
        RateGroup::OrderHistory,
    ),
    ("createOrder", "POST", "/api/v1/orders", RateGroup::Order),
    (
        "getOrder",
        "GET",
        "/api/v1/orders/{orderId}",
        RateGroup::OrderHistory,
    ),
    (
        "modifyOrder",
        "POST",
        "/api/v1/orders/{orderId}/modify",
        RateGroup::Order,
    ),
    (
        "cancelOrder",
        "POST",
        "/api/v1/orders/{orderId}/cancel",
        RateGroup::Order,
    ),
    (
        "createConditionalOrder",
        "POST",
        "/api/v1/conditional-orders",
        RateGroup::ConditionalOrder,
    ),
    (
        "getConditionalOrders",
        "GET",
        "/api/v1/conditional-orders",
        RateGroup::ConditionalOrderHistory,
    ),
    (
        "getConditionalOrder",
        "GET",
        "/api/v1/conditional-orders/{conditionalOrderId}",
        RateGroup::ConditionalOrderHistory,
    ),
    (
        "cancelConditionalOrder",
        "DELETE",
        "/api/v1/conditional-orders/{conditionalOrderId}",
        RateGroup::ConditionalOrder,
    ),
    (
        "modifyConditionalOrder",
        "POST",
        "/api/v1/conditional-orders/{conditionalOrderId}/modify",
        RateGroup::ConditionalOrder,
    ),
    (
        "getBuyingPower",
        "GET",
        "/api/v1/buying-power",
        RateGroup::OrderInfo,
    ),
    (
        "getSellableQuantity",
        "GET",
        "/api/v1/sellable-quantity",
        RateGroup::OrderInfo,
    ),
    (
        "getCommissions",
        "GET",
        "/api/v1/commissions",
        RateGroup::OrderInfo,
    ),
];

/// The rate group of an `operationId` of the spec.
pub fn group_of_operation_id(operation_id: &str) -> Option<RateGroup> {
    SPEC_OPERATIONS
        .iter()
        .find(|(id, _, _, _)| *id == operation_id)
        .map(|(_, _, _, group)| *group)
}

/// An HTTP method this crate uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `DELETE`.
    Delete,
}

impl Method {
    /// The method name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Delete => "DELETE",
        }
    }
}

/// An operation this crate implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Operation {
    /// `POST /oauth2/token`.
    IssueOAuth2Token,
    /// `GET /api/v1/accounts`.
    GetAccounts,
    /// `GET /api/v1/holdings`.
    GetHoldings,
    /// `GET /api/v1/buying-power`.
    GetBuyingPower,
    /// `GET /api/v1/sellable-quantity`.
    GetSellableQuantity,
    /// `GET /api/v1/commissions`.
    GetCommissions,
    /// `GET /api/v1/orders`.
    GetOrders,
    /// `GET /api/v1/orders/{orderId}`.
    GetOrder,
    /// `POST /api/v1/orders`.
    CreateOrder,
    /// `POST /api/v1/orders/{orderId}/modify`.
    ModifyOrder,
    /// `POST /api/v1/orders/{orderId}/cancel`.
    CancelOrder,
    /// `POST /api/v1/conditional-orders`.
    CreateConditionalOrder,
    /// `GET /api/v1/conditional-orders`.
    GetConditionalOrders,
    /// `GET /api/v1/conditional-orders/{conditionalOrderId}`.
    GetConditionalOrder,
    /// `DELETE /api/v1/conditional-orders/{conditionalOrderId}`.
    CancelConditionalOrder,
    /// `POST /api/v1/conditional-orders/{conditionalOrderId}/modify`.
    ModifyConditionalOrder,
    /// `GET /api/v1/price-limits`.
    GetPriceLimit,
    /// `GET /api/v1/prices`.
    GetPrices,
    /// `GET /api/v1/orderbook`.
    GetOrderbook,
    /// `GET /api/v1/exchange-rate` — the 1-minute KRW↔USD display rate (no account).
    GetExchangeRate,
}

impl Operation {
    /// Every implemented operation.
    pub const ALL: [Operation; 20] = [
        Operation::IssueOAuth2Token,
        Operation::GetAccounts,
        Operation::GetHoldings,
        Operation::GetBuyingPower,
        Operation::GetSellableQuantity,
        Operation::GetCommissions,
        Operation::GetOrders,
        Operation::GetOrder,
        Operation::CreateOrder,
        Operation::ModifyOrder,
        Operation::CancelOrder,
        Operation::CreateConditionalOrder,
        Operation::GetConditionalOrders,
        Operation::GetConditionalOrder,
        Operation::CancelConditionalOrder,
        Operation::ModifyConditionalOrder,
        Operation::GetPriceLimit,
        Operation::GetPrices,
        Operation::GetOrderbook,
        Operation::GetExchangeRate,
    ];

    /// The spec's `operationId`.
    pub const fn operation_id(self) -> &'static str {
        match self {
            Operation::IssueOAuth2Token => "issueOAuth2Token",
            Operation::GetAccounts => "getAccounts",
            Operation::GetHoldings => "getHoldings",
            Operation::GetBuyingPower => "getBuyingPower",
            Operation::GetSellableQuantity => "getSellableQuantity",
            Operation::GetCommissions => "getCommissions",
            Operation::GetOrders => "getOrders",
            Operation::GetOrder => "getOrder",
            Operation::CreateOrder => "createOrder",
            Operation::ModifyOrder => "modifyOrder",
            Operation::CancelOrder => "cancelOrder",
            Operation::CreateConditionalOrder => "createConditionalOrder",
            Operation::GetConditionalOrders => "getConditionalOrders",
            Operation::GetConditionalOrder => "getConditionalOrder",
            Operation::CancelConditionalOrder => "cancelConditionalOrder",
            Operation::ModifyConditionalOrder => "modifyConditionalOrder",
            Operation::GetPriceLimit => "getPriceLimit",
            Operation::GetPrices => "getPrices",
            Operation::GetOrderbook => "getOrderbook",
            Operation::GetExchangeRate => "getExchangeRate",
        }
    }

    /// The HTTP method.
    pub const fn method(self) -> Method {
        match self {
            Operation::IssueOAuth2Token
            | Operation::CreateOrder
            | Operation::ModifyOrder
            | Operation::CancelOrder
            | Operation::CreateConditionalOrder
            | Operation::ModifyConditionalOrder => Method::Post,
            Operation::CancelConditionalOrder => Method::Delete,
            Operation::GetAccounts
            | Operation::GetHoldings
            | Operation::GetBuyingPower
            | Operation::GetSellableQuantity
            | Operation::GetCommissions
            | Operation::GetOrders
            | Operation::GetOrder
            | Operation::GetConditionalOrders
            | Operation::GetConditionalOrder
            | Operation::GetPriceLimit
            | Operation::GetPrices
            | Operation::GetOrderbook
            | Operation::GetExchangeRate => Method::Get,
        }
    }

    /// The spec's path, `{…}` placeholders unfilled.
    pub const fn path_template(self) -> &'static str {
        match self {
            Operation::IssueOAuth2Token => "/oauth2/token",
            Operation::GetAccounts => "/api/v1/accounts",
            Operation::GetHoldings => "/api/v1/holdings",
            Operation::GetBuyingPower => "/api/v1/buying-power",
            Operation::GetSellableQuantity => "/api/v1/sellable-quantity",
            Operation::GetCommissions => "/api/v1/commissions",
            Operation::GetOrders | Operation::CreateOrder => "/api/v1/orders",
            Operation::GetOrder => "/api/v1/orders/{orderId}",
            Operation::ModifyOrder => "/api/v1/orders/{orderId}/modify",
            Operation::CancelOrder => "/api/v1/orders/{orderId}/cancel",
            Operation::CreateConditionalOrder | Operation::GetConditionalOrders => {
                "/api/v1/conditional-orders"
            }
            Operation::GetConditionalOrder | Operation::CancelConditionalOrder => {
                "/api/v1/conditional-orders/{conditionalOrderId}"
            }
            Operation::ModifyConditionalOrder => {
                "/api/v1/conditional-orders/{conditionalOrderId}/modify"
            }
            Operation::GetPriceLimit => "/api/v1/price-limits",
            Operation::GetPrices => "/api/v1/prices",
            Operation::GetOrderbook => "/api/v1/orderbook",
            Operation::GetExchangeRate => "/api/v1/exchange-rate",
        }
    }

    /// The Rate Limits Group.
    pub const fn group(self) -> RateGroup {
        match self {
            Operation::IssueOAuth2Token => RateGroup::Auth,
            Operation::GetAccounts => RateGroup::Account,
            Operation::GetHoldings => RateGroup::Asset,
            Operation::GetBuyingPower
            | Operation::GetSellableQuantity
            | Operation::GetCommissions => RateGroup::OrderInfo,
            Operation::GetOrders | Operation::GetOrder => RateGroup::OrderHistory,
            Operation::CreateOrder | Operation::ModifyOrder | Operation::CancelOrder => {
                RateGroup::Order
            }
            Operation::CreateConditionalOrder
            | Operation::CancelConditionalOrder
            | Operation::ModifyConditionalOrder => RateGroup::ConditionalOrder,
            Operation::GetConditionalOrders | Operation::GetConditionalOrder => {
                RateGroup::ConditionalOrderHistory
            }
            Operation::GetPriceLimit | Operation::GetPrices | Operation::GetOrderbook => {
                RateGroup::MarketData
            }
            Operation::GetExchangeRate => RateGroup::MarketInfo,
        }
    }

    /// An operation that can place, change or cancel an order (everything
    /// but the reads and the token exchange). Only the `order-submit` build
    /// can send one.
    pub const fn is_write(self) -> bool {
        matches!(
            self,
            Operation::CreateOrder
                | Operation::ModifyOrder
                | Operation::CancelOrder
                | Operation::CreateConditionalOrder
                | Operation::CancelConditionalOrder
                | Operation::ModifyConditionalOrder
        )
    }

    /// Whether the request carries `X-Tossinvest-Account`.
    pub const fn needs_account(self) -> bool {
        !matches!(
            self,
            Operation::IssueOAuth2Token
                | Operation::GetAccounts
                | Operation::GetPriceLimit
                | Operation::GetPrices
                | Operation::GetOrderbook
                | Operation::GetExchangeRate
        )
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.operation_id())
    }
}

impl serde::Serialize for Operation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.operation_id())
    }
}

impl serde::Serialize for RateGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_implemented_operation_matches_the_spec_table() {
        for op in Operation::ALL {
            let row = SPEC_OPERATIONS
                .iter()
                .find(|(id, _, _, _)| *id == op.operation_id())
                .unwrap_or_else(|| panic!("{op} not in the spec table"));
            assert_eq!(row.1, op.method().as_str(), "{op}");
            assert_eq!(row.2, op.path_template(), "{op}");
            assert_eq!(row.3, op.group(), "{op}");
        }
        assert_eq!(group_of_operation_id("createOrder"), Some(RateGroup::Order));
        assert_eq!(
            group_of_operation_id("getCandles"),
            Some(RateGroup::MarketDataChart)
        );
        assert_eq!(group_of_operation_id("nope"), None);
        // Every group of the table is one of the 19 and each is used.
        for group in RateGroup::ALL {
            assert!(SPEC_OPERATIONS.iter().any(|row| row.3 == group), "{group}");
        }
    }

    #[test]
    fn writes_are_exactly_the_six_order_operations() {
        let writes: Vec<&str> = Operation::ALL
            .iter()
            .filter(|op| op.is_write())
            .map(|op| op.operation_id())
            .collect();
        assert_eq!(
            writes,
            [
                "createOrder",
                "modifyOrder",
                "cancelOrder",
                "createConditionalOrder",
                "cancelConditionalOrder",
                "modifyConditionalOrder"
            ]
        );
        assert!(!Operation::IssueOAuth2Token.is_write());
        assert!(!Operation::GetAccounts.needs_account());
        assert!(Operation::GetOrders.needs_account());
    }
}
