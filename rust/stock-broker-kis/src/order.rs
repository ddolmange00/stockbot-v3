//! Order request bodies and the classification of KIS's answer.
//!
//! Pure: nothing here sends. The POST itself is `net::order` (feature
//! `order`), which calls [`cash_order_request`] / [`rvsecncl_request`] (KR) or
//! [`us_order_request`] / [`us_cancel_request`] (US) and hands the reply to
//! [`classify_order_response`] — one reading for both markets: the overseas
//! answer's `output` carries the same `KRX_FWDG_ORD_ORGNO`/`ODNO`/`ORD_TMD`
//! (`[U]` until the first paper US order answers).
//!
//! # The bodies
//!
//! `order-cash` sends the nine keys of the official body in its order, every
//! one always present (`order_cash/order_cash.py:120-130`) — the same nine the
//! Shadow venue's would-submit payload states
//! (`rust/stock-host/src/execution/shadow_adapter.rs` `build_payload`):
//! `EXCG_ID_DVSN_CD = KRX` (`order_cash.py:62`; paper routes KRX only),
//! `SLL_TYPE` `01` 일반매도 on a sell and blank on a buy (`:34, :63`),
//! `CNDT_PRIC` blank but on a stop-limit (`:64` "조건가격 (스탑지정가호가 주문 시
//! 사용)"). `ORD_DVSN` `00` 지정가 / `01`
//! 시장가 (`legacy/Sample01/kis_domstk.py:54`), a market order's `ORD_UNPR`
//! `"0"` (`examples_user/domestic_stock/domestic_stock_functions.py:4057`; the
//! example refuses a blank price, `order_cash.py:96-97`). Quantities and prices
//! are strings (`order_cash.py:43`).
//!
//! A stop-limit ([`OrderPrice::StopLimit`], 정민님 2026-10-27: a broker-resting
//! protective sell while the runner is down) is `ORD_DVSN` `22` 스톱지정가 with
//! `ORD_UNPR` its limit and `CNDT_PRIC` its trigger. The code is the KIS
//! portal's `ORD_DVSN` table; whether the **paper** host takes `22` at all is
//! `[U]` until the stop-limit probe (`kis-paper-one-name --stop-limit-probe`)
//! answers. A sell only: the trigger at or above the limit.
//!
//! `order-rvsecncl` sends its ten keys (`order_rvsecncl/order_rvsecncl.py:113-124`)
//! and `CNDT_PRIC` only when non-blank (`:127-128`) — unlike order-cash. A
//! cancel restates the original's pricing (`chk_order_rvsecncl.py:60-63`), so
//! the cancel of a stop-limit sends `ORD_DVSN` `22`, its limit and its trigger
//! as `CNDT_PRIC` — the sample makes the key optional, and this crate reads it
//! as part of the order restated; whether the paper host needs or ignores it on
//! a cancel is `[U]` (the probe's cancel settles it).
//!
//! # The answer
//!
//! See [`OrderOutcome`]. The rule that matters: anything after the request
//! may have left this process that does not *prove* KIS did or did not take
//! the order is [`OrderOutcome::AmbiguousSubmit`]. The caller records UNKNOWN
//! and reconciles; nothing here or in `net::order` sends the order again.

use std::fmt;

use serde::Serialize;
use serde_json::Value;

use crate::config::PaperAccount;
use crate::error::{KisError, bounded_msg};
use crate::market::OverseasExchange;
use crate::tr;
use crate::value::KisDecimal;

/// `ORD_DVSN` 지정가 (`legacy/Sample01/kis_domstk.py:54`).
pub const ORD_DVSN_LIMIT: &str = "00";
/// `ORD_DVSN` 시장가 (`legacy/Sample01/kis_domstk.py:54`).
pub const ORD_DVSN_MARKET: &str = "01";
/// `ORD_DVSN` KRX애프터마켓 지정가 (portal order-cash `ORD_DVSN` `[KRX]`,
/// 2026-05-07; the after-market, 16:00–20:00 since 2026-09-14, replaced the
/// 시간외 단일가 `07` and takes no market order).
pub const ORD_DVSN_AFTER_LIMIT: &str = "41";
/// `ORD_DVSN` KRX애프터마켓 지정가 IOC.
pub const ORD_DVSN_AFTER_LIMIT_IOC: &str = "42";
/// `ORD_DVSN` KRX애프터마켓 지정가 FOK.
pub const ORD_DVSN_AFTER_LIMIT_FOK: &str = "43";
/// `ORD_DVSN` KRX애프터마켓 최유리지정가: the closest the after-market has to a
/// market order — what a protective sell there is sent as.
pub const ORD_DVSN_AFTER_BEST: &str = "44";
/// `ORD_DVSN` KRX애프터마켓 최유리 IOC.
pub const ORD_DVSN_AFTER_BEST_IOC: &str = "45";
/// `ORD_DVSN` KRX애프터마켓 최유리 FOK.
pub const ORD_DVSN_AFTER_BEST_FOK: &str = "46";
/// `ORD_DVSN` KRX애프터마켓 최우선지정가.
pub const ORD_DVSN_AFTER_PRIORITY: &str = "47";
/// `ORD_DVSN` 스톱지정가 (KIS portal order-cash `ORD_DVSN` table; `CNDT_PRIC` =
/// 조건가격, `order_cash.py:64`). Paper acceptance `[U]` (module doc).
pub const ORD_DVSN_STOP_LIMIT: &str = "22";
/// `ORD_UNPR` of a market order (`domestic_stock_functions.py:4057`).
pub const MARKET_ORD_UNPR: &str = "0";
/// `EXCG_ID_DVSN_CD`: KRX (`order_cash.py:62`).
pub const EXCG_KRX: &str = "KRX";
/// `SLL_TYPE` 일반매도 (`order_cash.py:63`).
pub const SLL_TYPE_ORDINARY: &str = "01";
/// `RVSE_CNCL_DVSN_CD` 정정 (`order_rvsecncl.py:32`).
pub const RVSE_CNCL_REVISE: &str = "01";
/// `RVSE_CNCL_DVSN_CD` 취소 (`order_rvsecncl.py:32`).
pub const RVSE_CNCL_CANCEL: &str = "02";

/// `msg_cd` of KIS's per-second refusal ("초당 거래건수를 초과하였습니다.",
/// legacy paper fixture `order_cash_ratelimited.json`). A gateway refusal
/// before acceptance (`stockbot/shared/kis/transport.py:28-35`).
pub const MSG_RATE_LIMITED: &str = "EGW00201";
/// `msg_cd`s of an expired or invalid access token
/// (`stockbot/shared/kis/transport.py:27`, `python/stockbot_io/providers/kis.py:65`).
pub const MSG_TOKEN_EXPIRED: [&str; 2] = ["EGW00121", "EGW00123"];
/// `msg_cd` "모의투자 주문이 불가한 계좌" — an expired paper account. Relayed by
/// lead from the KIS portal/FAQ (2026-10-04); not observed by this crate.
pub const MSG_PAPER_ACCOUNT_EXPIRED: &str = "40910000";

/// Buy or sell.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub enum OrderSide {
    /// 매수.
    Buy,
    /// 매도.
    Sell,
}

impl OrderSide {
    /// The paper order-cash TR id.
    pub const fn tr_id(self) -> &'static str {
        match self {
            OrderSide::Buy => tr::TR_ORDER_CASH_BUY,
            OrderSide::Sell => tr::TR_ORDER_CASH_SELL,
        }
    }
}

/// How an order is priced.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OrderPrice {
    /// 지정가, whole 원.
    Limit {
        /// Price in 원; must be positive.
        won: u64,
    },
    /// 시장가.
    Market,
    /// KRX 애프터마켓 최유리지정가 ([`ORD_DVSN_AFTER_BEST`]) with `ORD_UNPR`
    /// `"0"`, as for the regular session's 최유리지정가 `03` — `[U]`: the spec
    /// does not state the after-market's `ORD_UNPR`; the first paper check
    /// settles whether the paper venue takes it at all.
    AfterMarketBest,
    /// 스톱지정가 ([`ORD_DVSN_STOP_LIMIT`]): rests at the broker until the price
    /// trades at or through `trigger_won` (`CNDT_PRIC`), then works as a limit
    /// at `limit_won` (`ORD_UNPR`). Regular session, sell only, both positive
    /// and `limit_won <= trigger_won` (module doc).
    StopLimit {
        /// 조건가격, whole 원.
        trigger_won: u64,
        /// 주문단가 once triggered, whole 원.
        limit_won: u64,
    },
}

impl OrderPrice {
    fn division(self) -> &'static str {
        match self {
            OrderPrice::Limit { .. } => ORD_DVSN_LIMIT,
            OrderPrice::Market => ORD_DVSN_MARKET,
            OrderPrice::AfterMarketBest => ORD_DVSN_AFTER_BEST,
            OrderPrice::StopLimit { .. } => ORD_DVSN_STOP_LIMIT,
        }
    }

    fn unit_price(self) -> Result<String, KisError> {
        match self {
            OrderPrice::Limit { won: 0 } => Err(KisError::InvalidRequest {
                field: "ORD_UNPR",
                reason: "a limit price must be positive".to_string(),
            }),
            OrderPrice::Limit { won } => Ok(won.to_string()),
            OrderPrice::Market | OrderPrice::AfterMarketBest => Ok(MARKET_ORD_UNPR.to_string()),
            OrderPrice::StopLimit { limit_won, .. } => {
                self.stop_limit()?;
                Ok(limit_won.to_string())
            }
        }
    }

    /// `CNDT_PRIC`: the trigger of a stop-limit, blank for every other pricing.
    fn condition_price(self) -> Result<String, KisError> {
        Ok(self
            .stop_limit()?
            .map_or_else(String::new, |(trigger, _)| trigger.to_string()))
    }

    /// A stop-limit's `(trigger, limit)`, checked: both positive and the limit
    /// at or under the trigger (a sell's). `None` for every other pricing.
    fn stop_limit(self) -> Result<Option<(u64, u64)>, KisError> {
        let OrderPrice::StopLimit {
            trigger_won,
            limit_won,
        } = self
        else {
            return Ok(None);
        };
        if trigger_won == 0 || limit_won == 0 {
            return Err(KisError::InvalidRequest {
                field: "CNDT_PRIC",
                reason: "a stop-limit's trigger and limit must be positive".to_string(),
            });
        }
        if limit_won > trigger_won {
            return Err(KisError::InvalidRequest {
                field: "ORD_UNPR",
                reason: "a stop-limit sell's limit must not be above its trigger".to_string(),
            });
        }
        Ok(Some((trigger_won, limit_won)))
    }
}

/// A KRX product code (`PDNO`): six characters, seven for an ETN (`Q…`)
/// (`order_cash.py:58`; `kis_domstk.py:53`), ASCII digits and capitals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pdno(String);

impl Pdno {
    /// Checks the shape.
    ///
    /// # Errors
    ///
    /// [`KisError::InvalidRequest`] for anything else.
    pub fn new(code: &str) -> Result<Pdno, KisError> {
        let ok = matches!(code.len(), 6 | 7)
            && code
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
        if !ok {
            return Err(KisError::InvalidRequest {
                field: "PDNO",
                reason: "must be a 6-character KRX code (7 for an ETN)".to_string(),
            });
        }
        Ok(Pdno(code.to_string()))
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One KR cash order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CashOrder {
    /// The product.
    pub pdno: Pdno,
    /// Buy or sell.
    pub side: OrderSide,
    /// Whole shares; must be positive.
    pub qty: u64,
    /// Limit or market.
    pub price: OrderPrice,
}

/// A request ready to POST: path, TR id and the JSON body.
///
/// The body holds `CANO`, so `Debug` shows only path and TR id.
#[derive(Clone)]
pub struct OrderRequest {
    path: &'static str,
    tr_id: &'static str,
    body: String,
}

impl OrderRequest {
    /// The path, appended to the paper REST base.
    pub const fn path(&self) -> &'static str {
        self.path
    }

    /// The `tr_id` header.
    pub const fn tr_id(&self) -> &'static str {
        self.tr_id
    }

    /// The JSON body. Holds the account number: it goes on the wire only.
    pub fn body(&self) -> &str {
        &self.body
    }
}

impl fmt::Debug for OrderRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrderRequest")
            .field("path", &self.path)
            .field("tr_id", &self.tr_id)
            .field("body", &"<redacted: holds CANO>")
            .finish()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct CashBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    pdno: &'a str,
    ord_dvsn: &'a str,
    ord_qty: String,
    ord_unpr: String,
    excg_id_dvsn_cd: &'a str,
    sll_type: &'a str,
    cndt_pric: String,
}

fn serialize_body<T: Serialize>(body: &T) -> Result<String, KisError> {
    serde_json::to_string(body).map_err(|_| KisError::InvalidRequest {
        field: "body",
        reason: "could not be serialized".to_string(),
    })
}

fn positive_qty(qty: u64) -> Result<String, KisError> {
    if qty == 0 {
        return Err(KisError::InvalidRequest {
            field: "ORD_QTY",
            reason: "must be positive".to_string(),
        });
    }
    Ok(qty.to_string())
}

/// The order-cash request for `order` on `account` (module doc).
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a zero quantity, a zero limit price, and a
/// stop-limit that is a buy, has a zero price or a limit above its trigger.
pub fn cash_order_request(
    account: &PaperAccount,
    order: &CashOrder,
) -> Result<OrderRequest, KisError> {
    if matches!(order.price, OrderPrice::StopLimit { .. }) && order.side != OrderSide::Sell {
        return Err(KisError::InvalidRequest {
            field: "ORD_DVSN",
            reason: "a stop-limit is a protective sell only".to_string(),
        });
    }
    let body = CashBody {
        cano: account.cano().expose(),
        acnt_prdt_cd: account.product_code(),
        pdno: order.pdno.as_str(),
        ord_dvsn: order.price.division(),
        ord_qty: positive_qty(order.qty)?,
        ord_unpr: order.price.unit_price()?,
        excg_id_dvsn_cd: EXCG_KRX,
        sll_type: match order.side {
            OrderSide::Sell => SLL_TYPE_ORDINARY,
            OrderSide::Buy => "",
        },
        cndt_pric: order.price.condition_price()?,
    };
    Ok(OrderRequest {
        path: tr::ORDER_CASH_PATH,
        tr_id: order.side.tr_id(),
        body: serialize_body(&body)?,
    })
}

/// What a revise/cancel does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RvseCnclAction {
    /// 취소. `ORD_DVSN`/`ORD_UNPR` restate the original order's
    /// (the example cancels with `ord_dvsn="00"`, `ord_unpr="55000"`,
    /// `chk_order_rvsecncl.py:60-63`).
    Cancel {
        /// The original order's pricing.
        original: OrderPrice,
    },
    /// 정정 to a new pricing.
    Revise {
        /// The new pricing.
        to: OrderPrice,
    },
}

/// Which quantity a revise/cancel covers (`QTY_ALL_ORD_YN`, `order_rvsecncl.py:35`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RvseCnclQty {
    /// `Y` 잔량전부. `ORD_QTY` still carries a positive count: the example
    /// sends `"1"` with `Y` (`chk_order_rvsecncl.py:62-64`). Whether KIS reads
    /// `ORD_QTY` under `Y` is `[U]`; send the remaining quantity.
    AllRemaining {
        /// The remaining quantity the caller holds for the order.
        qty: u64,
    },
    /// `N` 일부.
    Partial {
        /// Shares to revise/cancel.
        qty: u64,
    },
}

/// A revise/cancel of one working order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RvseCnclOrder {
    /// `KRX_FWDG_ORD_ORGNO` from the original order's acceptance.
    pub org_no: String,
    /// `ORGN_ODNO`: the original `ODNO`.
    pub orig_odno: String,
    /// Cancel or revise.
    pub action: RvseCnclAction,
    /// Quantity scope.
    pub qty: RvseCnclQty,
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct RvseCnclBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    krx_fwdg_ord_orgno: &'a str,
    orgn_odno: &'a str,
    ord_dvsn: &'a str,
    rvse_cncl_dvsn_cd: &'a str,
    ord_qty: String,
    ord_unpr: String,
    qty_all_ord_yn: &'a str,
    excg_id_dvsn_cd: &'a str,
    /// Only when non-blank (`order_rvsecncl.py:127-128`): a stop-limit's trigger.
    #[serde(skip_serializing_if = "String::is_empty")]
    cndt_pric: String,
}

fn digits_field(value: &str, field: &'static str) -> Result<(), KisError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(KisError::InvalidRequest {
            field,
            reason: "must be a non-empty run of ASCII digits".to_string(),
        });
    }
    Ok(())
}

/// The order-rvsecncl request for `order` on `account` (module doc).
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a blank or non-numeric org/order number, a
/// zero quantity or a zero limit price.
pub fn rvsecncl_request(
    account: &PaperAccount,
    order: &RvseCnclOrder,
) -> Result<OrderRequest, KisError> {
    digits_field(&order.org_no, "KRX_FWDG_ORD_ORGNO")?;
    digits_field(&order.orig_odno, "ORGN_ODNO")?;
    let (code, price) = match order.action {
        RvseCnclAction::Cancel { original } => (RVSE_CNCL_CANCEL, original),
        RvseCnclAction::Revise { to } => (RVSE_CNCL_REVISE, to),
    };
    let (all, qty) = match order.qty {
        RvseCnclQty::AllRemaining { qty } => ("Y", qty),
        RvseCnclQty::Partial { qty } => ("N", qty),
    };
    let body = RvseCnclBody {
        cano: account.cano().expose(),
        acnt_prdt_cd: account.product_code(),
        krx_fwdg_ord_orgno: &order.org_no,
        orgn_odno: &order.orig_odno,
        ord_dvsn: price.division(),
        rvse_cncl_dvsn_cd: code,
        ord_qty: positive_qty(qty)?,
        ord_unpr: price.unit_price()?,
        qty_all_ord_yn: all,
        excg_id_dvsn_cd: EXCG_KRX,
        cndt_pric: price.condition_price()?,
    };
    Ok(OrderRequest {
        path: tr::ORDER_RVSECNCL_PATH,
        tr_id: tr::TR_ORDER_RVSECNCL,
        body: serialize_body(&body)?,
    })
}

// ───────────────────────────────────────────── the US (overseas) paper order
//
// `examples_llm/overseas_stock/order/order.py` and
// `order_rvsecncl/order_rvsecncl.py` (commit `2077773a`, `tr` module doc).
// Paper takes `ORD_DVSN` `00` 지정가 only on both US TR ids (`order.py:58`): a
// US paper order is always a limit. A market sell is stated by the caller as a
// marketable limit (`stock-host` `US_MARKET_SELL_AGGRESSION_BP`); a market buy
// has no code. 정정 (`RVSE_CNCL_DVSN_CD` `01`, `order_rvsecncl.py:50`) is the
// order-amend primitive a resting-limit re-price needs; it is not built here —
// only the cancel `02` is.

/// `SLL_TYPE` of a US sell (`order.py:144`); a buy sends it blank (`:127`).
pub const US_SLL_TYPE_SELL: &str = "00";
/// `ORD_SVR_DVSN_CD`: `"0"` (Default) (`order.py:57`, `order_rvsecncl.py:54`).
pub const US_ORD_SVR_DVSN_CD: &str = "0";
/// `OVRS_ORD_UNPR` of a cancel: `"0"` (`order_rvsecncl.py:52`).
pub const US_CANCEL_ORD_UNPR: &str = "0";
/// The largest number of decimals `OVRS_ORD_UNPR` holds ("23.8",
/// `inquire_psamount.py` `ovrs_ord_unpr`).
pub const US_PRICE_MAX_SCALE: u8 = 8;

impl OrderSide {
    /// The paper US order TR id (NASD/NYSE/AMEX).
    pub const fn us_tr_id(self) -> &'static str {
        match self {
            OrderSide::Buy => tr::TR_US_ORDER_BUY,
            OrderSide::Sell => tr::TR_US_ORDER_SELL,
        }
    }
}

/// A US product code as KIS spells it (`PDNO`/`ITEM_CD`): `AAPL`, `BRK/B`
/// (the caller converts the listing master's `BRK.B`). One to sixteen ASCII
/// capitals, digits, `/`, `.` or `-`, starting with a capital or a digit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UsSymbol(String);

impl UsSymbol {
    /// Checks the shape.
    ///
    /// # Errors
    ///
    /// [`KisError::InvalidRequest`] for anything else.
    pub fn new(code: &str) -> Result<UsSymbol, KisError> {
        let ok = (1..=16).contains(&code.len())
            && code
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"/.-".contains(&b));
        if !ok {
            return Err(KisError::InvalidRequest {
                field: "PDNO",
                reason: "must be a US symbol in KIS spelling (capitals, digits, / . -)".to_string(),
            });
        }
        Ok(UsSymbol(code.to_string()))
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One US limit order (paper takes no other kind).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsOrder {
    /// `OVRS_EXCG_CD`.
    pub exchange: OverseasExchange,
    /// `PDNO`.
    pub symbol: UsSymbol,
    /// Buy or sell.
    pub side: OrderSide,
    /// Whole shares; must be positive.
    pub qty: u64,
    /// `OVRS_ORD_UNPR`, in dollars, written as given (`"145.25"`, `"0.5123"`):
    /// positive, at most [`US_PRICE_MAX_SCALE`] decimals. The tick grid is the
    /// caller's.
    pub limit: KisDecimal,
}

/// A cancel of one working US order (`RVSE_CNCL_DVSN_CD` `02`). Needs no
/// branch number, unlike the KR cancel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsCancelOrder {
    /// `OVRS_EXCG_CD` of the original order.
    pub exchange: OverseasExchange,
    /// `PDNO` of the original order.
    pub symbol: UsSymbol,
    /// `ORGN_ODNO`: the original `ODNO`.
    pub orig_odno: String,
    /// Shares to cancel (the remainder).
    pub qty: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct UsOrderBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    ovrs_excg_cd: &'a str,
    pdno: &'a str,
    ord_qty: String,
    ovrs_ord_unpr: String,
    ctac_tlno: &'a str,
    mgco_aptm_odno: &'a str,
    sll_type: &'a str,
    ord_svr_dvsn_cd: &'a str,
    ord_dvsn: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct UsCancelBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    ovrs_excg_cd: &'a str,
    pdno: &'a str,
    orgn_odno: &'a str,
    rvse_cncl_dvsn_cd: &'a str,
    ord_qty: String,
    ovrs_ord_unpr: &'a str,
    mgco_aptm_odno: &'a str,
    ord_svr_dvsn_cd: &'a str,
}

/// The overseas `order` request for `order` on `account`: the eleven keys of
/// the official body in its order, every one always present
/// (`order.py:156-168`), `ORD_DVSN` `00`.
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a zero quantity or a limit that is not
/// positive or has more than [`US_PRICE_MAX_SCALE`] decimals.
pub fn us_order_request(account: &PaperAccount, order: &UsOrder) -> Result<OrderRequest, KisError> {
    if order.limit.units() <= 0 || order.limit.scale() > US_PRICE_MAX_SCALE {
        return Err(KisError::InvalidRequest {
            field: "OVRS_ORD_UNPR",
            reason: "a US limit must be positive with at most 8 decimals".to_string(),
        });
    }
    let body = UsOrderBody {
        cano: account.cano().expose(),
        acnt_prdt_cd: account.product_code(),
        ovrs_excg_cd: order.exchange.code(),
        pdno: order.symbol.as_str(),
        ord_qty: positive_qty(order.qty)?,
        ovrs_ord_unpr: order.limit.to_string(),
        ctac_tlno: "",
        mgco_aptm_odno: "",
        sll_type: match order.side {
            OrderSide::Sell => US_SLL_TYPE_SELL,
            OrderSide::Buy => "",
        },
        ord_svr_dvsn_cd: US_ORD_SVR_DVSN_CD,
        ord_dvsn: ORD_DVSN_LIMIT,
    };
    Ok(OrderRequest {
        path: tr::US_ORDER_PATH,
        tr_id: order.side.us_tr_id(),
        body: serialize_body(&body)?,
    })
}

/// The overseas `order-rvsecncl` cancel for `order` on `account`: the ten keys
/// of the official body in its order (`order_rvsecncl.py:110-121`), `02`
/// 취소, price `"0"`.
///
/// # Errors
///
/// [`KisError::InvalidRequest`] for a blank or non-numeric order number or a
/// zero quantity.
pub fn us_cancel_request(
    account: &PaperAccount,
    order: &UsCancelOrder,
) -> Result<OrderRequest, KisError> {
    digits_field(&order.orig_odno, "ORGN_ODNO")?;
    let body = UsCancelBody {
        cano: account.cano().expose(),
        acnt_prdt_cd: account.product_code(),
        ovrs_excg_cd: order.exchange.code(),
        pdno: order.symbol.as_str(),
        orgn_odno: &order.orig_odno,
        rvse_cncl_dvsn_cd: RVSE_CNCL_CANCEL,
        ord_qty: positive_qty(order.qty)?,
        ovrs_ord_unpr: US_CANCEL_ORD_UNPR,
        mgco_aptm_odno: "",
        ord_svr_dvsn_cd: US_ORD_SVR_DVSN_CD,
    };
    Ok(OrderRequest {
        path: tr::US_ORDER_RVSECNCL_PATH,
        tr_id: tr::TR_US_ORDER_RVSECNCL,
        body: serialize_body(&body)?,
    })
}

/// Where an order's fate became unknowable.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousStage {
    /// The connection failed. Conservatively ambiguous: no byte-level proof
    /// that nothing left is kept.
    Connect,
    /// Sending failed or was cut off.
    Send,
    /// No answer within the timeout.
    Timeout,
    /// The answer's body could not be read.
    ReadBody,
    /// The body is not a KIS JSON envelope.
    UndecodableBody,
    /// `rt_cd == "0"` but no `ODNO`: accepted, unidentifiable.
    AcceptedWithoutOrderNo,
    /// A gateway/server error status (5xx) whose `msg_cd` does not prove a
    /// pre-acceptance refusal.
    ServerError,
    /// A status/`rt_cd` combination KIS does not document.
    Inconsistent,
    /// A redirect (`3xx`) answered the POST, and the client does not follow
    /// redirects (the order body and the token never go to another URL).
    /// Not proof that nothing was processed — `303 See Other` is the answer of
    /// a server that *did* process a POST — so the fate is unknown, and is
    /// reconciled like any other.
    Redirected,
}

/// What KIS did with one order POST.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum OrderOutcome {
    /// `rt_cd == "0"` with an order number.
    Accepted {
        /// `output.ODNO`.
        odno: String,
        /// `output.KRX_FWDG_ORD_ORGNO` — needed to revise/cancel.
        org_no: Option<String>,
        /// `output.ORD_TMD`, `HHMMSS`.
        ord_time: Option<String>,
        /// `msg_cd` (`40600000` on the legacy paper buy fixture).
        msg_cd: String,
    },
    /// KIS refused the order (`rt_cd != "0"`, a business refusal).
    Rejected {
        /// HTTP status.
        http_status: u16,
        /// `msg_cd`.
        msg_cd: String,
        /// `msg1`, trimmed.
        msg: String,
    },
    /// `EGW00201` or HTTP 429: refused before acceptance. Not retried here.
    RateLimited {
        /// HTTP status.
        http_status: u16,
    },
    /// The access token was refused (`EGW00121`/`EGW00123`, HTTP 401/403).
    AuthFailed {
        /// HTTP status.
        http_status: u16,
        /// `msg_cd`, when the body had one.
        msg_cd: Option<String>,
    },
    /// "모의투자 주문이 불가한 계좌" (`40910000`): the paper account expired.
    AccountExpired {
        /// `msg_cd`.
        msg_cd: String,
        /// `msg1`, trimmed.
        msg: String,
    },
    /// The request may have reached KIS and its fate is unknown: record
    /// UNKNOWN and reconcile. Never resent by this crate.
    AmbiguousSubmit {
        /// Where certainty was lost.
        stage: AmbiguousStage,
        /// HTTP status, when one arrived.
        http_status: Option<u16>,
        /// `msg_cd`, when a body arrived with one.
        msg_cd: Option<String>,
    },
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(|s| s.trim().to_string())
}

/// Classifies KIS's answer to an order POST (module doc).
///
/// Order of rules: an undecodable body → ambiguous; `EGW00201`/429 → rate
/// limited; a token code or 401/403 → auth; `40910000` → account expired;
/// a 5xx otherwise → ambiguous (the legacy order client's rule: a 5xx is as
/// unknowable as a lost connection, `transport.py:242-247`); `rt_cd == "0"`
/// on 200 with `ODNO` → accepted, without → ambiguous; `rt_cd != "0"` → rejected.
pub fn classify_order_response(http_status: u16, body: &[u8]) -> OrderOutcome {
    let ambiguous = |stage, msg_cd| OrderOutcome::AmbiguousSubmit {
        stage,
        http_status: Some(http_status),
        msg_cd,
    };
    let parsed: Option<Value> = serde_json::from_slice::<Value>(body)
        .ok()
        .filter(Value::is_object);
    let rt_cd = parsed.as_ref().and_then(|v| text(v, "rt_cd"));
    let msg_cd = parsed
        .as_ref()
        .and_then(|v| text(v, "msg_cd"))
        .filter(|code| !code.is_empty());
    let msg = parsed
        .as_ref()
        .and_then(|v| text(v, "msg1"))
        .map(|m| bounded_msg(&m))
        .unwrap_or_default();

    // A redirect is never followed (`net`), and proves nothing either way:
    // a 303 is how a server that processed a POST points at its result.
    if (300..400).contains(&http_status) {
        return ambiguous(AmbiguousStage::Redirected, msg_cd);
    }
    if http_status == 429 || msg_cd.as_deref() == Some(MSG_RATE_LIMITED) {
        return OrderOutcome::RateLimited { http_status };
    }
    if matches!(http_status, 401 | 403)
        || msg_cd
            .as_deref()
            .is_some_and(|code| MSG_TOKEN_EXPIRED.contains(&code))
    {
        return OrderOutcome::AuthFailed {
            http_status,
            msg_cd,
        };
    }
    let Some(parsed) = parsed else {
        return ambiguous(
            if http_status >= 500 {
                AmbiguousStage::ServerError
            } else {
                AmbiguousStage::UndecodableBody
            },
            None,
        );
    };
    let Some(rt_cd) = rt_cd else {
        return ambiguous(AmbiguousStage::UndecodableBody, msg_cd);
    };
    if let Some(code) = msg_cd.as_deref()
        && code == MSG_PAPER_ACCOUNT_EXPIRED
        && rt_cd != "0"
    {
        return OrderOutcome::AccountExpired {
            msg_cd: code.to_string(),
            msg,
        };
    }
    if http_status >= 500 {
        return ambiguous(AmbiguousStage::ServerError, msg_cd);
    }
    if rt_cd == "0" {
        if http_status != 200 {
            return ambiguous(AmbiguousStage::Inconsistent, msg_cd);
        }
        let output = parsed.get("output");
        let field = |key: &str| {
            output
                .and_then(|o| text(o, key))
                .filter(|value| !value.is_empty())
        };
        return match field("ODNO") {
            Some(odno) => OrderOutcome::Accepted {
                odno,
                org_no: field("KRX_FWDG_ORD_ORGNO"),
                ord_time: field("ORD_TMD"),
                msg_cd: msg_cd.unwrap_or_default(),
            },
            None => ambiguous(AmbiguousStage::AcceptedWithoutOrderNo, msg_cd),
        };
    }
    OrderOutcome::Rejected {
        http_status,
        msg_cd: msg_cd.unwrap_or_else(|| "-".to_string()),
        msg,
    }
}

/// What KIS answered an order POST in its own words — the envelope's `rt_cd`,
/// `msg_cd`, `msg1` and the `output`'s order identity — beside the
/// [`OrderOutcome`] it classifies to, for a probe report that states the
/// answer as given (the stop-limit probe, 2026-10-27). Only these keys are
/// kept, so a key KIS adds later never reaches a report unread; `msg1` is
/// bounded and its long digit runs masked as every kept message is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OrderAnswer {
    /// HTTP status, when a response arrived.
    pub http_status: Option<u16>,
    /// `rt_cd`, when the body had one.
    pub rt_cd: Option<String>,
    /// `msg_cd`.
    pub msg_cd: Option<String>,
    /// `msg1`.
    pub msg1: Option<String>,
    /// `output.ODNO`.
    pub odno: Option<String>,
    /// `output.KRX_FWDG_ORD_ORGNO`.
    pub org_no: Option<String>,
    /// `output.ORD_TMD`.
    pub ord_time: Option<String>,
}

/// [`OrderAnswer`] of one response (no response: [`OrderAnswer::default`]).
pub fn order_answer(http_status: u16, body: &[u8]) -> OrderAnswer {
    let parsed = serde_json::from_slice::<Value>(body)
        .ok()
        .filter(Value::is_object);
    let get = |key: &str| parsed.as_ref().and_then(|v| text(v, key));
    let out = |key: &str| {
        parsed
            .as_ref()
            .and_then(|v| v.get("output"))
            .and_then(|o| text(o, key))
    };
    OrderAnswer {
        http_status: Some(http_status),
        rt_cd: get("rt_cd"),
        msg_cd: get("msg_cd"),
        msg1: get("msg1").map(|m| bounded_msg(&m)),
        odno: out("ODNO"),
        org_no: out("KRX_FWDG_ORD_ORGNO"),
        ord_time: out("ORD_TMD"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUY_FIXTURE: &str = include_str!("../tests/fixtures/order_cash_buy.json");
    const RATE_FIXTURE: &str = include_str!("../tests/fixtures/order_cash_ratelimited.json");
    const CANCEL_FIXTURE: &str = include_str!("../tests/fixtures/order_rvsecncl_cancel.json");

    fn account() -> PaperAccount {
        PaperAccount::new("50123456", "01").expect("account")
    }

    fn samsung() -> Pdno {
        Pdno::new("005930").expect("pdno")
    }

    #[test]
    fn cash_buy_limit_body_is_the_nine_official_keys_in_order() {
        let request = cash_order_request(
            &account(),
            &CashOrder {
                pdno: samsung(),
                side: OrderSide::Buy,
                qty: 3,
                price: OrderPrice::Limit { won: 70_000 },
            },
        )
        .expect("request");
        assert_eq!(request.path(), "/uapi/domestic-stock/v1/trading/order-cash");
        assert_eq!(request.tr_id(), "VTTC0012U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","PDNO":"005930","ORD_DVSN":"00","ORD_QTY":"3","ORD_UNPR":"70000","EXCG_ID_DVSN_CD":"KRX","SLL_TYPE":"","CNDT_PRIC":""}"#
        );
        assert!(!format!("{request:?}").contains("50123456"));
    }

    #[test]
    fn cash_sell_market_body_carries_sll_type_and_price_zero() {
        let request = cash_order_request(
            &account(),
            &CashOrder {
                pdno: samsung(),
                side: OrderSide::Sell,
                qty: 1,
                price: OrderPrice::Market,
            },
        )
        .expect("request");
        assert_eq!(request.tr_id(), "VTTC0011U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","PDNO":"005930","ORD_DVSN":"01","ORD_QTY":"1","ORD_UNPR":"0","EXCG_ID_DVSN_CD":"KRX","SLL_TYPE":"01","CNDT_PRIC":""}"#
        );
    }

    /// 정민님 결정 ⑦: a protective sell in the KRX after-market is its
    /// 최유리지정가 `44`, price `"0"`, still on KRX.
    #[test]
    fn an_after_market_sell_is_its_best_limit_code_44() {
        let request = cash_order_request(
            &account(),
            &CashOrder {
                pdno: samsung(),
                side: OrderSide::Sell,
                qty: 2,
                price: OrderPrice::AfterMarketBest,
            },
        )
        .expect("request");
        assert_eq!(request.tr_id(), "VTTC0011U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","PDNO":"005930","ORD_DVSN":"44","ORD_QTY":"2","ORD_UNPR":"0","EXCG_ID_DVSN_CD":"KRX","SLL_TYPE":"01","CNDT_PRIC":""}"#
        );
    }

    /// 정민님 2026-10-27: a broker-resting protective sell is 스톱지정가 `22`, its
    /// limit as `ORD_UNPR` and its trigger as `CNDT_PRIC`, still on KRX.
    #[test]
    fn a_stop_limit_sell_is_code_22_with_its_trigger_as_cndt_pric() {
        let request = cash_order_request(
            &account(),
            &CashOrder {
                pdno: samsung(),
                side: OrderSide::Sell,
                qty: 7,
                price: OrderPrice::StopLimit {
                    trigger_won: 68_000,
                    limit_won: 61_200,
                },
            },
        )
        .expect("request");
        assert_eq!(request.tr_id(), "VTTC0011U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","PDNO":"005930","ORD_DVSN":"22","ORD_QTY":"7","ORD_UNPR":"61200","EXCG_ID_DVSN_CD":"KRX","SLL_TYPE":"01","CNDT_PRIC":"68000"}"#
        );
        // The limit may equal the trigger.
        let at = CashOrder {
            pdno: samsung(),
            side: OrderSide::Sell,
            qty: 1,
            price: OrderPrice::StopLimit {
                trigger_won: 68_000,
                limit_won: 68_000,
            },
        };
        assert!(cash_order_request(&account(), &at).is_ok());
        // A limit above the trigger, a zero price, a buy: no body.
        for (side, trigger_won, limit_won) in [
            (OrderSide::Sell, 68_000, 68_100),
            (OrderSide::Sell, 0, 0),
            (OrderSide::Sell, 68_000, 0),
            (OrderSide::Buy, 68_000, 61_200),
        ] {
            let order = CashOrder {
                pdno: samsung(),
                side,
                qty: 1,
                price: OrderPrice::StopLimit {
                    trigger_won,
                    limit_won,
                },
            };
            assert!(
                cash_order_request(&account(), &order).is_err(),
                "{side:?} {trigger_won}/{limit_won}"
            );
        }
    }

    /// The cancel of a stop-limit restates it whole: `22`, the limit, and the
    /// trigger as the optional `CNDT_PRIC` after the ten keys (module doc).
    #[test]
    fn a_stop_limit_cancel_restates_code_22_and_its_trigger() {
        let request = rvsecncl_request(
            &account(),
            &RvseCnclOrder {
                org_no: "00950".to_string(),
                orig_odno: "0000032360".to_string(),
                action: RvseCnclAction::Cancel {
                    original: OrderPrice::StopLimit {
                        trigger_won: 68_000,
                        limit_won: 61_200,
                    },
                },
                qty: RvseCnclQty::AllRemaining { qty: 7 },
            },
        )
        .expect("request");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","KRX_FWDG_ORD_ORGNO":"00950","ORGN_ODNO":"0000032360","ORD_DVSN":"22","RVSE_CNCL_DVSN_CD":"02","ORD_QTY":"7","ORD_UNPR":"61200","QTY_ALL_ORD_YN":"Y","EXCG_ID_DVSN_CD":"KRX","CNDT_PRIC":"68000"}"#
        );
        let inverted = RvseCnclOrder {
            org_no: "00950".to_string(),
            orig_odno: "1".to_string(),
            action: RvseCnclAction::Cancel {
                original: OrderPrice::StopLimit {
                    trigger_won: 61_200,
                    limit_won: 68_000,
                },
            },
            qty: RvseCnclQty::AllRemaining { qty: 1 },
        };
        assert!(rvsecncl_request(&account(), &inverted).is_err());
    }

    /// The probe's verbatim reading keeps the envelope and the order identity
    /// only.
    #[test]
    fn an_order_answer_keeps_the_envelope_and_the_order_identity() {
        assert_eq!(
            order_answer(200, BUY_FIXTURE.as_bytes()),
            OrderAnswer {
                http_status: Some(200),
                rt_cd: Some("0".to_string()),
                msg_cd: Some("40600000".to_string()),
                msg1: Some("모의투자 매수주문이 완료 되었습니다.".to_string()),
                odno: Some("0000032341".to_string()),
                org_no: Some("00950".to_string()),
                ord_time: Some("151358".to_string()),
            }
        );
        let refused = order_answer(
            200,
            br#"{"rt_cd":"1","msg_cd":"APBK1234","msg1":" not taken ","output":{}}"#,
        );
        assert_eq!(refused.rt_cd.as_deref(), Some("1"));
        assert_eq!(refused.msg1.as_deref(), Some("not taken"));
        assert_eq!(refused.odno, None);
        assert_eq!(
            order_answer(502, b"<html>"),
            OrderAnswer {
                http_status: Some(502),
                ..OrderAnswer::default()
            }
        );
    }

    #[test]
    fn invalid_orders_are_refused_before_a_body_exists() {
        let order = |qty, price| CashOrder {
            pdno: samsung(),
            side: OrderSide::Buy,
            qty,
            price,
        };
        assert!(cash_order_request(&account(), &order(0, OrderPrice::Market)).is_err());
        assert!(cash_order_request(&account(), &order(1, OrderPrice::Limit { won: 0 })).is_err());
        for bad in ["5930", "00593o", "abcdef", "0059300X", "005 30", ""] {
            assert!(Pdno::new(bad).is_err(), "{bad}");
        }
        Pdno::new("Q500001").expect("ETN");
        Pdno::new("0009K0").expect("KRX alphanumeric code");
    }

    #[test]
    fn cancel_body_restates_the_original_and_omits_blank_cndt_pric() {
        let request = rvsecncl_request(
            &account(),
            &RvseCnclOrder {
                org_no: "00950".to_string(),
                orig_odno: "0000032357".to_string(),
                action: RvseCnclAction::Cancel {
                    original: OrderPrice::Limit { won: 72_600 },
                },
                qty: RvseCnclQty::AllRemaining { qty: 1 },
            },
        )
        .expect("request");
        assert_eq!(
            request.path(),
            "/uapi/domestic-stock/v1/trading/order-rvsecncl"
        );
        assert_eq!(request.tr_id(), "VTTC0013U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","KRX_FWDG_ORD_ORGNO":"00950","ORGN_ODNO":"0000032357","ORD_DVSN":"00","RVSE_CNCL_DVSN_CD":"02","ORD_QTY":"1","ORD_UNPR":"72600","QTY_ALL_ORD_YN":"Y","EXCG_ID_DVSN_CD":"KRX"}"#
        );
        let revise = rvsecncl_request(
            &account(),
            &RvseCnclOrder {
                org_no: "00950".to_string(),
                orig_odno: "0000032357".to_string(),
                action: RvseCnclAction::Revise {
                    to: OrderPrice::Limit { won: 72_500 },
                },
                qty: RvseCnclQty::Partial { qty: 2 },
            },
        )
        .expect("revise");
        assert!(revise.body().contains(r#""RVSE_CNCL_DVSN_CD":"01""#));
        assert!(revise.body().contains(r#""QTY_ALL_ORD_YN":"N""#));
        let blank_org = RvseCnclOrder {
            org_no: String::new(),
            orig_odno: "1".to_string(),
            action: RvseCnclAction::Cancel {
                original: OrderPrice::Market,
            },
            qty: RvseCnclQty::Partial { qty: 1 },
        };
        assert!(rvsecncl_request(&account(), &blank_org).is_err());
    }

    fn aapl() -> UsSymbol {
        UsSymbol::new("AAPL").expect("symbol")
    }

    #[test]
    fn us_buy_body_is_the_eleven_official_keys_in_order() {
        let request = us_order_request(
            &account(),
            &UsOrder {
                exchange: OverseasExchange::Nasd,
                symbol: aapl(),
                side: OrderSide::Buy,
                qty: 2,
                limit: KisDecimal::parse("145.25").expect("limit"),
            },
        )
        .expect("request");
        assert_eq!(request.path(), "/uapi/overseas-stock/v1/trading/order");
        assert_eq!(request.tr_id(), "VTTT1002U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","OVRS_EXCG_CD":"NASD","PDNO":"AAPL","ORD_QTY":"2","OVRS_ORD_UNPR":"145.25","CTAC_TLNO":"","MGCO_APTM_ODNO":"","SLL_TYPE":"","ORD_SVR_DVSN_CD":"0","ORD_DVSN":"00"}"#
        );
        assert!(!format!("{request:?}").contains("50123456"));
    }

    #[test]
    fn us_sell_body_sends_sll_type_00_under_vttt1001u() {
        let request = us_order_request(
            &account(),
            &UsOrder {
                exchange: OverseasExchange::Nyse,
                symbol: UsSymbol::new("BRK/B").expect("class share"),
                side: OrderSide::Sell,
                qty: 1,
                limit: KisDecimal::parse("0.5123").expect("limit"),
            },
        )
        .expect("request");
        // Not `VTTT1006U`: the paper server refuses it `90000000` (`tr`).
        assert_eq!(request.tr_id(), "VTTT1001U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","OVRS_EXCG_CD":"NYSE","PDNO":"BRK/B","ORD_QTY":"1","OVRS_ORD_UNPR":"0.5123","CTAC_TLNO":"","MGCO_APTM_ODNO":"","SLL_TYPE":"00","ORD_SVR_DVSN_CD":"0","ORD_DVSN":"00"}"#
        );
    }

    #[test]
    fn us_cancel_body_is_the_ten_official_keys_and_needs_no_branch() {
        let request = us_cancel_request(
            &account(),
            &UsCancelOrder {
                exchange: OverseasExchange::Amex,
                symbol: UsSymbol::new("SPY").expect("symbol"),
                orig_odno: "0030135009".to_string(),
                qty: 3,
            },
        )
        .expect("request");
        assert_eq!(
            request.path(),
            "/uapi/overseas-stock/v1/trading/order-rvsecncl"
        );
        assert_eq!(request.tr_id(), "VTTT1004U");
        assert_eq!(
            request.body(),
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","OVRS_EXCG_CD":"AMEX","PDNO":"SPY","ORGN_ODNO":"0030135009","RVSE_CNCL_DVSN_CD":"02","ORD_QTY":"3","OVRS_ORD_UNPR":"0","MGCO_APTM_ODNO":"","ORD_SVR_DVSN_CD":"0"}"#
        );
        let blank = UsCancelOrder {
            exchange: OverseasExchange::Amex,
            symbol: UsSymbol::new("SPY").expect("symbol"),
            orig_odno: String::new(),
            qty: 3,
        };
        assert!(us_cancel_request(&account(), &blank).is_err());
    }

    #[test]
    fn invalid_us_orders_are_refused_before_a_body_exists() {
        let order = |qty, limit: &str| UsOrder {
            exchange: OverseasExchange::Nasd,
            symbol: aapl(),
            side: OrderSide::Buy,
            qty,
            limit: KisDecimal::parse(limit).expect("limit"),
        };
        assert!(us_order_request(&account(), &order(0, "1.00")).is_err());
        assert!(us_order_request(&account(), &order(1, "0")).is_err());
        assert!(us_order_request(&account(), &order(1, "-1.00")).is_err());
        assert!(us_order_request(&account(), &order(1, "1.123456789")).is_err());
        for bad in ["", "aapl", "/A", "AAPL B", "ABCDEFGHIJKLMNOPQ", "AA_PL"] {
            assert!(UsSymbol::new(bad).is_err(), "{bad}");
        }
        UsSymbol::new("BF.B").expect("dot");
        UsSymbol::new("1A").expect("digit first");
    }

    #[test]
    fn the_legacy_paper_fixtures_classify() {
        assert_eq!(
            classify_order_response(200, BUY_FIXTURE.as_bytes()),
            OrderOutcome::Accepted {
                odno: "0000032341".to_string(),
                org_no: Some("00950".to_string()),
                ord_time: Some("151358".to_string()),
                msg_cd: "40600000".to_string(),
            }
        );
        assert!(matches!(
            classify_order_response(200, CANCEL_FIXTURE.as_bytes()),
            OrderOutcome::Accepted { ref odno, .. } if odno == "0000032357"
        ));
        assert_eq!(
            classify_order_response(200, RATE_FIXTURE.as_bytes()),
            OrderOutcome::RateLimited { http_status: 200 }
        );
        assert_eq!(
            classify_order_response(500, RATE_FIXTURE.as_bytes()),
            OrderOutcome::RateLimited { http_status: 500 }
        );
    }

    #[test]
    fn every_outcome_class_has_its_rule() {
        let body = |rt: &str, code: &str, msg: &str| {
            format!(r#"{{"rt_cd":"{rt}","msg_cd":"{code}","msg1":"{msg}"}}"#)
        };
        assert_eq!(
            classify_order_response(
                200,
                body("1", "TESTREJ1", " 주문가능금액을 초과 ").as_bytes()
            ),
            OrderOutcome::Rejected {
                http_status: 200,
                msg_cd: "TESTREJ1".to_string(),
                msg: "주문가능금액을 초과".to_string(),
            }
        );
        assert_eq!(
            classify_order_response(500, body("1", "EGW00123", "기간이 만료된 token").as_bytes()),
            OrderOutcome::AuthFailed {
                http_status: 500,
                msg_cd: Some("EGW00123".to_string()),
            }
        );
        assert!(matches!(
            classify_order_response(401, b"not json"),
            OrderOutcome::AuthFailed {
                http_status: 401,
                msg_cd: None
            }
        ));
        assert_eq!(
            classify_order_response(
                200,
                body("1", "40910000", "모의투자 주문이 불가한 계좌입니다.").as_bytes()
            ),
            OrderOutcome::AccountExpired {
                msg_cd: "40910000".to_string(),
                msg: "모의투자 주문이 불가한 계좌입니다.".to_string(),
            }
        );
        assert_eq!(
            classify_order_response(429, b""),
            OrderOutcome::RateLimited { http_status: 429 }
        );
        let ambiguous = |status, raw: &[u8]| match classify_order_response(status, raw) {
            OrderOutcome::AmbiguousSubmit { stage, .. } => stage,
            other => panic!("{status}: {other:?}"),
        };
        assert_eq!(
            ambiguous(500, body("1", "EGW00215", "x").as_bytes()),
            AmbiguousStage::ServerError
        );
        assert_eq!(ambiguous(502, b"<html>"), AmbiguousStage::ServerError);
        assert_eq!(ambiguous(200, b"<html>"), AmbiguousStage::UndecodableBody);
        assert_eq!(ambiguous(200, b"{}"), AmbiguousStage::UndecodableBody);
        assert_eq!(
            ambiguous(
                200,
                br#"{"rt_cd":"0","msg_cd":"40600000","output":{"ODNO":""}}"#
            ),
            AmbiguousStage::AcceptedWithoutOrderNo
        );
        assert_eq!(
            ambiguous(202, br#"{"rt_cd":"0","output":{"ODNO":"1"}}"#),
            AmbiguousStage::Inconsistent
        );
    }
}
