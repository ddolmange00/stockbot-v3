//! The response models of `openapi.json` 1.2.24, field for field.
//!
//! Each struct is the schema of the same name under `#/components/schemas/`
//! (the one renamed type is [`PriceByCurrency`], schema `Price`, so it cannot be
//! mistaken for a price). JSON names are the spec's camelCase; every decimal is
//! a [`TossDecimal`]; a nullable or optional field is an `Option`. Every enum
//! accepts a code this crate does not know as `Unknown(code)` — the spec asks
//! it of clients ("클라이언트는 unknown code 를 허용하도록 구현해야 합니다",
//! e.g. `#/components/schemas/OrderStatus/description`) — so a new broker code
//! is carried and named, never a decode failure and never a guess.
//!
//! [`Account`] carries the account number (`accountNo`) as a redacted
//! [`SecretString`]: it is required by the schema, so it is read, but it is
//! never serialized, printed or stored (STAGE-BOUNDARIES §9-1: no account
//! number column; the venue keys on `accountSeq`).

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::secret::SecretString;
use crate::value::TossDecimal;

/// A string enum of the spec with an `Unknown(code)` fallback.
macro_rules! code_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $code:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
            /// A code this crate does not know, as Toss sent it.
            Unknown(String),
        }

        impl $name {
            /// The spec's spelling.
            pub fn as_str(&self) -> &str {
                match self {
                    $( $name::$variant => $code, )+
                    $name::Unknown(code) => code.as_str(),
                }
            }

            /// The variant of `code`; an unlisted code is `Unknown`.
            pub fn from_code(code: &str) -> $name {
                match code {
                    $( $code => $name::$variant, )+
                    other => $name::Unknown(other.to_string()),
                }
            }

            /// Whether this is a code the spec lists.
            pub const fn is_known(&self) -> bool {
                !matches!(self, $name::Unknown(_))
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let code = String::deserialize(deserializer)?;
                Ok($name::from_code(&code))
            }
        }
    };
}

code_enum! {
    /// `Currency` (`#/components/schemas/Currency`).
    pub enum Currency {
        /// 한국 원화.
        Krw => "KRW",
        /// 미국 달러.
        Usd => "USD",
    }
}

code_enum! {
    /// `MarketCountry` (`#/components/schemas/MarketCountry`): KR = KRX, US =
    /// NYSE, NASDAQ, ….
    pub enum MarketCountry {
        /// 국내 주식.
        Kr => "KR",
        /// 미국 주식.
        Us => "US",
    }
}

code_enum! {
    /// `side` / `orderSide` (`BUY` | `SELL`).
    pub enum Side {
        /// 매수.
        Buy => "BUY",
        /// 매도.
        Sell => "SELL",
    }
}

code_enum! {
    /// `orderType` (`LIMIT` 지정가 | `MARKET` 시장가).
    pub enum OrderType {
        /// 지정가.
        Limit => "LIMIT",
        /// 시장가.
        Market => "MARKET",
    }
}

code_enum! {
    /// `timeInForce`. Absent on a create request means `DAY`.
    pub enum TimeInForce {
        /// 당일 유효 — the unfilled rest is cancelled at the regular close.
        Day => "DAY",
        /// 장 마감 주문 — US + `LIMIT` only (= LOC).
        Cls => "CLS",
        /// 장 개시 주문 (국내 시가단일가) — KR only, `LIMIT` or `MARKET`.
        Opg => "OPG",
    }
}

code_enum! {
    /// `OrderStatus` (`#/components/schemas/OrderStatus`).
    pub enum OrderStatus {
        /// 체결 대기.
        Pending => "PENDING",
        /// 취소 대기.
        PendingCancel => "PENDING_CANCEL",
        /// 정정 대기.
        PendingReplace => "PENDING_REPLACE",
        /// 부분 체결.
        PartialFilled => "PARTIAL_FILLED",
        /// 체결 완료.
        Filled => "FILLED",
        /// 취소 완료 (`execution.filledQuantity` says whether part filled first).
        Canceled => "CANCELED",
        /// 거부됨 (`execution.filledQuantity` says whether part filled first).
        Rejected => "REJECTED",
        /// 취소 거부 — a **separate** order record; the original returns to its
        /// previous state.
        CancelRejected => "CANCEL_REJECTED",
        /// 정정 거부 — a **separate** order record; the original returns to its
        /// previous state.
        ReplaceRejected => "REPLACE_REJECTED",
        /// 정정됨 — the original was replaced by the modify's new order.
        Replaced => "REPLACED",
    }
}

impl OrderStatus {
    /// A record of a cancel or modify the broker refused, not of an order
    /// placed (`CANCEL_REJECTED`, `REPLACE_REJECTED`).
    pub const fn is_rejected_operation_record(&self) -> bool {
        matches!(
            self,
            OrderStatus::CancelRejected | OrderStatus::ReplaceRejected
        )
    }

    /// Still working at the broker: the `OPEN` group of `GET /api/v1/orders`
    /// (`PENDING`, `PARTIAL_FILLED`, `PENDING_CANCEL`, `PENDING_REPLACE`). An
    /// unknown status is not claimed either way: `None`.
    pub const fn is_open(&self) -> Option<bool> {
        match self {
            OrderStatus::Pending
            | OrderStatus::PartialFilled
            | OrderStatus::PendingCancel
            | OrderStatus::PendingReplace => Some(true),
            OrderStatus::Filled
            | OrderStatus::Canceled
            | OrderStatus::Rejected
            | OrderStatus::CancelRejected
            | OrderStatus::ReplaceRejected
            | OrderStatus::Replaced => Some(false),
            OrderStatus::Unknown(_) => None,
        }
    }
}

code_enum! {
    /// `Account.accountType`. The API returns `BROKERAGE` only, today.
    pub enum AccountType {
        /// 종합매매.
        Brokerage => "BROKERAGE",
        /// 해외파생.
        OverseasDerivatives => "OVERSEAS_DERIVATIVES",
        /// 연금저축.
        PensionSavings => "PENSION_SAVINGS",
        /// RIA 계좌.
        ReshoringInvestment => "RESHORING_INVESTMENT",
    }
}

code_enum! {
    /// Conditional-order group type (`ConditionalOrderCreateRequest.type`).
    pub enum ConditionalOrderType {
        /// One condition.
        Single => "SINGLE",
        /// One-Cancels-the-Other: two SELL conditions, `LIMIT` only.
        Oco => "OCO",
        /// One-Triggers-the-Other: `first` BUY then `second` SELL, `LIMIT` only.
        Oto => "OTO",
    }
}

code_enum! {
    /// Conditional-order (group) status (`ConditionalOrderDetailResponse.status`).
    pub enum ConditionalOrderStatus {
        /// 조건 감시 중.
        Watching => "WATCHING",
        /// 일시중지.
        Paused => "PAUSED",
        /// 조건 충족 — 주문 생성 진행 중.
        Ordering => "ORDERING",
        /// 주문 생성됨.
        Ordered => "ORDERED",
        /// 완료.
        Completed => "COMPLETED",
        /// 만료.
        Expired => "EXPIRED",
    }
}

code_enum! {
    /// One condition's (leg's) status (`ConditionalOrderCondition.status`):
    /// the group statuses plus the leg-only `HOLDING` and `CANCELED`.
    pub enum ConditionLegStatus {
        /// 조건 감시 중.
        Watching => "WATCHING",
        /// 선행 조건(OTO first) 체결 전 대기.
        Holding => "HOLDING",
        /// 일시중지.
        Paused => "PAUSED",
        /// 주문 생성 진행 중.
        Ordering => "ORDERING",
        /// 주문 생성됨.
        Ordered => "ORDERED",
        /// 완료.
        Completed => "COMPLETED",
        /// 만료.
        Expired => "EXPIRED",
        /// 취소됨 (the other side of a completed OCO).
        Canceled => "CANCELED",
    }
}

code_enum! {
    /// `ConditionalOrderCondition.type`.
    pub enum ConditionType {
        /// 가격 트리거.
        Stop => "STOP",
        /// 목표 수익률(%) 트리거.
        ProfitRate => "PROFIT_RATE",
    }
}

code_enum! {
    /// The `personal:order` event kind (asyncapi
    /// `#/channels/realtime-order/messages/orderStream/payload/properties/data/properties/event`).
    pub enum OrderEventKind {
        /// 접수.
        Pending => "PENDING",
        /// 부분 체결.
        PartialFill => "PARTIAL_FILL",
        /// 전량 체결.
        Fill => "FILL",
        /// 취소 중.
        Canceling => "CANCELING",
        /// 취소됨.
        Canceled => "CANCELED",
        /// 정정 중.
        Replacing => "REPLACING",
        /// 정정됨.
        Replaced => "REPLACED",
        /// 주문 거부.
        Rejected => "REJECTED",
        /// 취소 거부.
        CancelRejected => "CANCEL_REJECTED",
        /// 정정 거부.
        ReplaceRejected => "REPLACE_REJECTED",
    }
}

/// `GET /api/v1/orders` / `GET /api/v1/conditional-orders` `status` filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListStatus {
    /// 진행 중.
    Open,
    /// 종료.
    Closed,
}

impl ListStatus {
    /// The query value.
    pub const fn as_str(self) -> &'static str {
        match self {
            ListStatus::Open => "OPEN",
            ListStatus::Closed => "CLOSED",
        }
    }
}

/// `Account.accountNo`: read because the schema requires it, never shown.
#[derive(Clone, Debug)]
pub struct AccountNo(SecretString);

impl AccountNo {
    /// The number, for the one place that needs it (a pseudonymous id).
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl<'de> Deserialize<'de> for AccountNo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        SecretString::new(raw)
            .map(AccountNo)
            .ok_or_else(|| serde::de::Error::custom("blank accountNo"))
    }
}

/// `Account` (`#/components/schemas/Account`). Not `Serialize`: it holds the
/// account number.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    /// 계좌번호 — redacted.
    pub account_no: AccountNo,
    /// 계좌 식별 키: the `X-Tossinvest-Account` header value.
    pub account_seq: i64,
    /// 계좌 유형.
    pub account_type: AccountType,
}

/// Schema `Price`: a sum per currency, without conversion between them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceByCurrency {
    /// KRW-traded holdings (0 when none).
    pub krw: TossDecimal,
    /// USD-traded holdings (`null` when none).
    pub usd: Option<TossDecimal>,
}

/// `OverviewMarketValue`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewMarketValue {
    /// 시장 평가금액.
    pub amount: PriceByCurrency,
    /// 세금/수수료 공제 후 평가금액.
    pub amount_after_cost: PriceByCurrency,
}

/// `OverviewProfitLoss`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewProfitLoss {
    /// 손익금액.
    pub amount: PriceByCurrency,
    /// 세금/수수료 공제 후 손익금액.
    pub amount_after_cost: PriceByCurrency,
    /// 손익률 (소수비율, KRW 환산 기준).
    pub rate: TossDecimal,
    /// 세금/수수료 공제 후 손익률.
    pub rate_after_cost: TossDecimal,
}

/// `OverviewDailyProfitLoss`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverviewDailyProfitLoss {
    /// 일간 손익금액.
    pub amount: PriceByCurrency,
    /// 일간 손익률.
    pub rate: TossDecimal,
}

/// `MarketValue` (per holding, in its currency).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketValue {
    /// 매입금액.
    pub purchase_amount: TossDecimal,
    /// 시장 평가금액.
    pub amount: TossDecimal,
    /// 세금/수수료 공제 후 평가금액.
    pub amount_after_cost: TossDecimal,
}

/// `ProfitLoss` (per holding).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfitLoss {
    /// 손익금액.
    pub amount: TossDecimal,
    /// 세금/수수료 공제 후 손익금액.
    pub amount_after_cost: TossDecimal,
    /// 손익률.
    pub rate: TossDecimal,
    /// 세금/수수료 공제 후 손익률.
    pub rate_after_cost: TossDecimal,
}

/// `DailyProfitLoss` (per holding).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyProfitLoss {
    /// 일간 손익금액.
    pub amount: TossDecimal,
    /// 일간 손익률.
    pub rate: TossDecimal,
}

/// `Cost` (per holding).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    /// 수수료.
    pub commission: TossDecimal,
    /// 세금 (`null` when none).
    pub tax: Option<TossDecimal>,
}

/// `HoldingsItem`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsItem {
    /// 종목 심볼.
    pub symbol: String,
    /// 종목명.
    pub name: String,
    /// 시장.
    pub market_country: MarketCountry,
    /// 거래 통화.
    pub currency: Currency,
    /// 보유 수량 (US may be fractional).
    pub quantity: TossDecimal,
    /// 현재가.
    pub last_price: TossDecimal,
    /// 매수 평균가.
    pub average_purchase_price: TossDecimal,
    /// 시장 평가.
    pub market_value: MarketValue,
    /// 손익.
    pub profit_loss: ProfitLoss,
    /// 일간 손익.
    pub daily_profit_loss: DailyProfitLoss,
    /// 비용.
    pub cost: Cost,
}

/// `HoldingsOverview` (`GET /api/v1/holdings` `result`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsOverview {
    /// 투자원금.
    pub total_purchase_amount: PriceByCurrency,
    /// 시장 평가금액.
    pub market_value: OverviewMarketValue,
    /// 손익.
    pub profit_loss: OverviewProfitLoss,
    /// 일간 손익.
    pub daily_profit_loss: OverviewDailyProfitLoss,
    /// 보유 종목 (empty when none).
    pub items: Vec<HoldingsItem>,
}

/// `BuyingPowerResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuyingPowerResponse {
    /// 통화.
    pub currency: Currency,
    /// 현금 기반 매수 가능 금액 (미수 미발생 기준).
    pub cash_buying_power: TossDecimal,
}

/// `SellableQuantityResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SellableQuantityResponse {
    /// 판매 가능 수량 (US may be fractional).
    pub sellable_quantity: TossDecimal,
}

/// `Commission`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Commission {
    /// 시장.
    pub market_country: MarketCountry,
    /// 매매 수수료율 (소수 비율: `0.00015` = 0.015 %).
    pub commission_rate: TossDecimal,
    /// 적용 시작일 `YYYY-MM-DD` (KST); `null` for US.
    pub start_date: Option<String>,
    /// 적용 종료일; `null` = 무기한.
    pub end_date: Option<String>,
}

/// `OrderExecution`: the fill summary of one order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderExecution {
    /// 체결 수량 (`0` when nothing filled).
    pub filled_quantity: TossDecimal,
    /// 평균 체결 가격; `null` while unfilled.
    pub average_filled_price: Option<TossDecimal>,
    /// 총 체결 금액.
    pub filled_amount: Option<TossDecimal>,
    /// 총 체결 수수료.
    pub commission: Option<TossDecimal>,
    /// 총 체결 세금.
    pub tax: Option<TossDecimal>,
    /// 최종 체결 시간 (ISO 8601, KST). Required (nullable) on REST; the
    /// realtime `personal:order` snapshot omits it (asyncapi
    /// `#/channels/realtime-order/messages/orderStream/payload/properties/data/properties/order/description`),
    /// so absent and `null` both read as `None`.
    #[serde(default)]
    pub filled_at: Option<String>,
    /// 결제 예정일 `YYYY-MM-DD`; `null` before settlement is set.
    pub settlement_date: Option<String>,
}

/// `Order` (`#/components/schemas/Order`). Carries **no** `clientOrderId` —
/// the idempotency key cannot be read back from the order history
/// ([`crate::reconcile`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    /// 주문 식별자 (opaque).
    pub order_id: String,
    /// 종목 심볼.
    pub symbol: String,
    /// 주문 방향.
    pub side: Side,
    /// 호가 유형.
    pub order_type: OrderType,
    /// 주문 유효 조건.
    pub time_in_force: TimeInForce,
    /// 주문 상태.
    pub status: OrderStatus,
    /// 주문 가격; `null` for MARKET.
    pub price: Option<TossDecimal>,
    /// 주문 수량.
    pub quantity: TossDecimal,
    /// 주문 금액 (USD) of an amount-based US market order; else `null`.
    pub order_amount: Option<TossDecimal>,
    /// 통화.
    pub currency: Currency,
    /// 주문 시간 (ISO 8601 with offset, KST).
    pub ordered_at: String,
    /// 취소 시간; `null` when not cancelled.
    pub canceled_at: Option<String>,
    /// 체결 결과.
    pub execution: OrderExecution,
}

/// `PaginatedOrderResponse`. `OPEN`: every working order, `nextCursor` always
/// `null`; `CLOSED`: pages of `limit`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedOrderResponse {
    /// 주문 목록.
    pub orders: Vec<Order>,
    /// 다음 페이지 커서; `null` on the last page.
    pub next_cursor: Option<String>,
    /// 다음 페이지 존재 여부.
    pub has_next: bool,
}

/// `OrderResponse` (createOrder).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderResponse {
    /// 서버 생성 주문 식별자.
    pub order_id: String,
    /// The request's `clientOrderId`, echoed (`null` when none was sent).
    pub client_order_id: Option<String>,
}

/// `OrderOperationResponse` (modify, cancel): the **new** order id the
/// operation was issued — not the original's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderOperationResponse {
    /// 정정/취소로 새로 발급된 주문 식별자.
    pub order_id: String,
}

/// `ConditionalOrderCondition`: one leg as the history returns it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalOrderCondition {
    /// 감시 조건 세부 타입.
    #[serde(rename = "type")]
    pub condition_type: ConditionType,
    /// 조건(leg) 상태.
    pub status: ConditionLegStatus,
    /// 매매 유형.
    pub order_side: Side,
    /// 감시 가격 (`null` possible for a future trigger kind).
    pub trigger_price: Option<TossDecimal>,
    /// `PROFIT_RATE` 전용 감시 수익률, **percent**.
    pub target_profit_rate: Option<TossDecimal>,
    /// 지정가; `null` for MARKET.
    pub order_price: Option<TossDecimal>,
    /// The order the trigger created, for `GET /api/v1/orders/{orderId}`.
    pub triggered_order_id: Option<String>,
}

/// `ConditionalOrderDetailResponse` (list item and detail).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalOrderDetailResponse {
    /// 조건주문 식별자.
    pub conditional_order_id: String,
    /// 조건주문 타입.
    #[serde(rename = "type")]
    pub order_kind: ConditionalOrderType,
    /// 그룹 상태.
    pub status: ConditionalOrderStatus,
    /// 종목 심볼.
    pub symbol: String,
    /// 시장.
    pub market: MarketCountry,
    /// 매매 수량 (그룹 공통).
    pub quantity: TossDecimal,
    /// 호가유형 (그룹 공통).
    pub order_type: OrderType,
    /// 만료일 `YYYY-MM-DD` (not `required` in the schema).
    #[serde(default)]
    pub expire_date: Option<String>,
    /// 첫번째 감시 조건.
    pub first: ConditionalOrderCondition,
    /// 두번째 감시 조건 (OCO/OTO); `null` for SINGLE.
    #[serde(default)]
    pub second: Option<ConditionalOrderCondition>,
    /// 등록 시각 (KST).
    pub created_at: String,
}

/// `PaginatedConditionalOrderResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedConditionalOrderResponse {
    /// 조건주문 목록.
    pub conditional_orders: Vec<ConditionalOrderDetailResponse>,
    /// 다음 페이지 커서; `null` on the last page (not `required`).
    #[serde(default)]
    pub next_cursor: Option<String>,
    /// 다음 페이지 존재 여부.
    pub has_next: bool,
}

/// `ConditionalOrderCreateResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalOrderCreateResponse {
    /// 조건주문 식별자.
    pub conditional_order_id: String,
    /// The request's `clientOrderId`, echoed (`null` when none was sent).
    #[serde(default)]
    pub client_order_id: Option<String>,
}

/// `ConditionalOrderResponse` (modify): the **new** conditional order id — the
/// modify cancels the old one and creates another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalOrderResponse {
    /// 조건주문 식별자.
    pub conditional_order_id: String,
}

/// `PriceLimitResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceLimitResponse {
    /// 데이터 시각.
    pub timestamp: String,
    /// 상한가; `null` where there is no limit (US).
    pub upper_limit_price: Option<TossDecimal>,
    /// 하한가; `null` where there is no limit (US).
    pub lower_limit_price: Option<TossDecimal>,
    /// 통화.
    pub currency: Currency,
}

/// `ExchangeRateResponse.rateChangeType` — 등락 구분.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateChangeType {
    /// 상승.
    Up,
    /// 보합.
    Equal,
    /// 하락.
    Down,
}

/// `ExchangeRateResponse` — the 1-minute display rate (`getExchangeRate`: "참고용 표시 환율. 실제 주문 시
/// 적용되는 거래 환율과 다를 수 있습니다"), valid from `validFrom` to `validUntil`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeRateResponse {
    /// 기준 통화.
    pub base_currency: Currency,
    /// 표시 통화.
    pub quote_currency: Currency,
    /// 매수 환율 (1 baseCurrency = ? quoteCurrency).
    pub rate: TossDecimal,
    /// 매매기준율 (은행간 mid rate).
    pub mid_rate: TossDecimal,
    /// 매매기준율 대비 basis points, `(rate - midRate) / midRate * 10000`.
    pub basis_point: TossDecimal,
    /// 등락 구분.
    pub rate_change_type: RateChangeType,
    /// 환율 유효 시작 시각.
    pub valid_from: String,
    /// 환율 유효 종료 시각.
    pub valid_until: String,
}

/// `PriceResponse`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceResponse {
    /// 종목 심볼.
    pub symbol: String,
    /// 데이터 시각; `null` when there has been no trade.
    pub timestamp: Option<String>,
    /// 현재가.
    pub last_price: TossDecimal,
    /// 통화.
    pub currency: Currency,
}

/// `OrderbookEntry`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderbookEntry {
    /// 호가.
    pub price: TossDecimal,
    /// 잔량.
    pub volume: TossDecimal,
}

/// `OrderbookResponse`. The schema says asks are "낮은 가격순" but its own
/// example lists them high to low (`#/paths/~1api~1v1~1orderbook/get/responses/200`
/// `krStock`): the order of the lists is not relied on — use
/// [`OrderbookResponse::best_ask`] / [`OrderbookResponse::best_bid`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderbookResponse {
    /// 데이터 시각; `null` when not provided.
    pub timestamp: Option<String>,
    /// 통화.
    pub currency: Currency,
    /// 매도호가.
    pub asks: Vec<OrderbookEntry>,
    /// 매수호가.
    pub bids: Vec<OrderbookEntry>,
}

impl OrderbookResponse {
    /// The lowest ask, whatever order the list came in.
    pub fn best_ask(&self) -> Option<&OrderbookEntry> {
        self.asks.iter().min_by(|a, b| a.price.cmp_value(&b.price))
    }

    /// The highest bid, whatever order the list came in.
    pub fn best_bid(&self) -> Option<&OrderbookEntry> {
        self.bids.iter().max_by(|a, b| a.price.cmp_value(&b.price))
    }
}

/// Picks the one account a live venue may use: the single `BROKERAGE` account
/// of the list (STAGE-BOUNDARIES §9-1: `accountSeq` is resolved at boot from
/// `GET /api/v1/accounts`).
///
/// # Errors
///
/// The reason as fixed words when there is no brokerage account or more than
/// one (the venue never chooses between accounts by itself).
pub fn single_brokerage_account(accounts: &[Account]) -> Result<i64, &'static str> {
    let mut brokerage = accounts
        .iter()
        .filter(|account| account.account_type == AccountType::Brokerage);
    match (brokerage.next(), brokerage.next()) {
        (Some(account), None) => Ok(account.account_seq),
        (None, _) => Err("no BROKERAGE account in GET /api/v1/accounts"),
        (Some(_), Some(_)) => Err("more than one BROKERAGE account: the account must be named"),
    }
}

/// Which Toss account a process reads or trades, comparable across processes without carrying
/// the value: the first 16 hex of `sha256` over `accountSeq`'s decimal text. The broker view
/// stores it beside its snapshot (`stock-broker-view` store, `meta.account_fingerprint`) and the
/// live execd states it per account, so the desk can tell whether both read one account
/// (lead 2026-10-15). The one function both sides call; `accountSeq` itself is never stored.
pub fn account_fingerprint(account_seq: i64) -> String {
    let digest = sha2::Sha256::digest(account_seq.to_string());
    hex::encode(digest)[..16].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_fingerprint_is_sha256_of_the_decimal_text_cut_to_16_hex() {
        assert_eq!(account_fingerprint(1), "6b86b273ff34fce1");
        assert_eq!(account_fingerprint(12_345_678), "ef797c8118f02dfb");
        assert_ne!(account_fingerprint(1), account_fingerprint(2));
    }

    #[test]
    fn unknown_codes_are_carried_not_refused() {
        let status: OrderStatus = serde_json::from_str("\"PARKED\"").expect("unknown");
        assert_eq!(status, OrderStatus::Unknown("PARKED".to_string()));
        assert!(!status.is_known());
        assert_eq!(status.is_open(), None);
        assert_eq!(serde_json::to_string(&status).expect("ser"), "\"PARKED\"");
        assert_eq!(OrderStatus::from_code("FILLED"), OrderStatus::Filled);
        assert_eq!(OrderStatus::Filled.is_open(), Some(false));
        assert_eq!(TimeInForce::Cls.to_string(), "CLS");
        assert!(OrderStatus::CancelRejected.is_rejected_operation_record());
        assert_eq!(ListStatus::Closed.as_str(), "CLOSED");
    }

    #[test]
    fn the_account_number_never_prints() {
        let accounts: Vec<Account> = serde_json::from_str(
            r#"[{"accountNo":"12345678901","accountSeq":1,"accountType":"BROKERAGE"}]"#,
        )
        .expect("accounts");
        let rendered = format!("{accounts:?}");
        assert!(!rendered.contains("12345678901"), "{rendered}");
        assert_eq!(accounts[0].account_no.expose(), "12345678901");
        assert_eq!(single_brokerage_account(&accounts), Ok(1));
        assert!(single_brokerage_account(&[]).is_err());
    }
}
