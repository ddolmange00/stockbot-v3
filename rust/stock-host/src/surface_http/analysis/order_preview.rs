//! `ui.order_preview.v1` — `GET /api/v1/instrument/order-preview?market=&symbol=&account=&side=[&price=&qty=]`
//! (`plan/impl/STAGE-BOUNDARIES.md` §9-6 O2, the order window's preview), read on request.
//!
//! What an order of `account` on the instrument would meet at `price` × `qty`, from the same
//! kernels the runtime and the preflight use — the desk restates none of them:
//!
//! | cell | kernel |
//! |---|---|
//! | `tick` | `stock_data::tick::tick_size` / `is_tick_aligned` / `round_to_market_tick` (KRX 호가가격단위, SEC Rule 612) at `price` |
//! | `band` | KR: `stock_data::order_price::kr_reference_price` over the last raw completed `D1` close before today — that bar's session must be the previous open day of the deployment's calendar — and the ledger's actions whose ex-date is today, then `kr_limit_prices` (the runner's `price_band`, `composition::runner`, step for step); US: none (`NO_FIXED_LIMIT`) |
//! | `fee` | the account's own schedule (`ShadowConfig::order_fees`: Shadow's declared, paper's contest cost schedule, live's declared) — `FeeSchedule::fill_fee` of one fill |
//! | `broker_cash` | paper / live: the cash its execd last published, as its status file restates it (`paper_venue_status.json` / `live-execd/live_venue_status.json`); Shadow: not applicable — its limit is the ledger (`buying_power_rule`) |
//!
//! A cell that cannot be stated is `null` with its cause — the band's are the runner's own codes
//! (`NO_REFERENCE_CLOSE`, `CA_UNRESOLVED`, `REFERENCE_INVALID`, `NO_FIXED_LIMIT`). Buying power is
//! not subtracted here: preflight check 11 compares the notional with the ledger's cash less its
//! reservations, which the window shows from the account model beside this rule. What a Toss
//! account adds (sellable quantity, the broker's own fee and limits) needs the broker view's reads
//! and is a gap until they exist.

use std::path::Path;

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, RoundMode};
use stock_position::Side;

use super::Instrument;
use super::chart;
use crate::composition::plan::{
    CA_UNRESOLVED, NO_FIXED_LIMIT, NO_REFERENCE_CLOSE, REFERENCE_INVALID,
};
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::Answer;
use crate::surface_http::runtime::Refused;
use crate::surface_http::runtime::paper::{StatusFile, broker_cash_of, read_status_file};
use crate::surface_http::runtime::read::fixed;

/// `GET /api/v1/instrument/order-preview`.
pub const ORDER_PREVIEW: &str = "ui.order_preview.v1";

/// The request's own inputs, checked.
pub struct Query {
    account: String,
    side: Side,
    price: Option<Fixed>,
    qty: Option<Fixed>,
}

fn unprocessable(why: impl Into<String>) -> Refused {
    Refused::Invalid("INVALID_FIELD", why.into())
}

/// A positive decimal at most `scale` places, never rounded (the order door's rule).
fn decimal(text: &str, scale: u8, what: &str) -> Result<Fixed, Refused> {
    let bad = || {
        unprocessable(format!(
            "{what} {text:?} — 0보다 큰 수, 소수 {scale}자리까지"
        ))
    };
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (text.contains('.') && frac.is_empty())
        || frac.len() > usize::from(scale)
    {
        return Err(bad());
    }
    let raw: i64 = format!("{whole}{frac:0<width$}", width = usize::from(scale))
        .parse()
        .map_err(|_| bad())?;
    if raw <= 0 {
        return Err(bad());
    }
    Fixed::new(raw, scale).map_err(|_| bad())
}

impl Query {
    /// `account` (required), `side` (`BUY` / `SELL`), `price` at the market's scale, `qty` whole
    /// shares — the rest of the cells need `price`, the fee `qty` too.
    ///
    /// # Errors
    ///
    /// `422` for a missing account, an unknown side, a malformed price or quantity.
    pub fn parse(market: MarketId, pairs: &[(String, String)]) -> Result<Query, Refused> {
        let last = |key: &str| {
            pairs
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.trim())
                .filter(|v| !v.is_empty())
        };
        let account = last("account")
            .filter(|a| {
                a.len() <= 64
                    && a.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .ok_or_else(|| unprocessable("account 는 주문 계좌 id(영숫자 · - · _ 64자까지)"))?
            .to_string();
        let side = match last("side") {
            Some("BUY") => Side::Buy,
            Some("SELL") => Side::Sell,
            _ => return Err(unprocessable("side 는 BUY 또는 SELL")),
        };
        let price = last("price")
            .map(|p| decimal(p, market.price_scale(), "price"))
            .transpose()?;
        let qty = last("qty").map(|q| decimal(q, 0, "qty")).transpose()?;
        Ok(Query {
            account,
            side,
            price,
            qty,
        })
    }
}

/// The tick cell at `price`.
fn tick(market: MarketId, price: Option<Fixed>) -> (Value, Value) {
    let Some(price) = price else {
        return (
            Value::Null,
            blank::not_applicable("가격 없음 — 지정가를 적거나 시세가 오면 그 가격의 호가 단위"),
        );
    };
    let cell = (|| -> Result<Value, String> {
        let size = stock_data::tick::tick_size(market, price).map_err(|e| e.to_string())?;
        let aligned =
            stock_data::tick::is_tick_aligned(market, price).map_err(|e| e.to_string())?;
        let down = stock_data::tick::round_to_market_tick(market, price, RoundMode::Down)
            .map_err(|e| e.to_string())?;
        let up = stock_data::tick::round_to_market_tick(market, price, RoundMode::Up)
            .map_err(|e| e.to_string())?;
        Ok(json!({"size": fixed(size), "aligned": aligned, "down": fixed(down), "up": fixed(up)}))
    })();
    match cell {
        Ok(value) => (value, Value::Null),
        Err(why) => (
            Value::Null,
            blank::unjudgeable(
                format!("호가 단위 표가 이 가격을 받지 않음 — {why}"),
                "호가 단위 표",
                "가격 거부",
            ),
        ),
    }
}

/// The KR band cell (module doc): `Ok(cell)` or the runner's cause code with why.
fn band(
    store: &Store,
    inst: &Instrument,
    market: MarketId,
    now_ns: i64,
) -> Result<Value, (&'static str, String)> {
    if market != MarketId::Kr {
        return Err((NO_FIXED_LIMIT, "미장은 고정 가격 제한폭이 없음".into()));
    }
    let today = stock_analysis::price_basis::bar_date(market, now_ns);
    let reads = store.instrument();
    let lake = chart::lake_root(reads.root());
    let (prior_day, prior_close) = reads
        .index()
        .last_close_before(&lake, inst.market, &inst.symbol, today)
        .map_err(|why| (NO_REFERENCE_CLOSE, why))?
        .ok_or((
            NO_REFERENCE_CLOSE,
            "오늘 전 완료 일봉 없음(신규 상장 등)".to_string(),
        ))?;
    let calendar = super::super::outlook::shadow(store.runtime_config())
        .map_err(|why| (NO_REFERENCE_CLOSE, why))?
        .0
        .market_calendar(market)
        .ok_or((
            NO_REFERENCE_CLOSE,
            "배포 설정에 국장 거래소 달력 없음 — 직전 개장일을 정하지 못함".to_string(),
        ))?;
    let today_date = stock_analysis::time::date_of(today)
        .ok_or((NO_REFERENCE_CLOSE, "오늘 날짜 변환 실패".to_string()))?;
    let previous = (1..=14)
        .filter_map(|back| today_date.checked_sub_days(chrono::Days::new(back)))
        .find(|day| calendar.is_open_day(*day) == Some(true))
        .ok_or((
            NO_REFERENCE_CLOSE,
            "달력에 14일 안 직전 개장일 없음".to_string(),
        ))?;
    if stock_analysis::time::date_of(prior_day) != Some(previous) {
        return Err((
            NO_REFERENCE_CLOSE,
            format!(
                "직전 개장일 {previous} 의 완료 일봉이 없음(마지막 일봉 {}) — 기준가를 정하지 않음",
                stock_analysis::time::date_of(prior_day)
                    .map_or_else(|| "날짜 없음".to_string(), |d| d.to_string())
            ),
        ));
    }
    let ledger = stock_analysis::price_basis::BasisCache::global()
        .ledger(&lake, market)
        .map_err(|error| {
            (
                CA_UNRESOLVED,
                format!("기업행동 원장을 읽지 못함 — {error}"),
            )
        })?;
    let actions = match ledger.for_ticker(&inst.symbol, now_ns) {
        None => Vec::new(),
        Some((_, rows)) => stock_data::adjust::resolve_actions(
            rows,
            &stock_analysis::price_basis::as_of(market, now_ns),
            &[],
            &|_, _| None,
            &stock_data::adjust::ResolveConfig::default(),
        )
        .map_err(|error| (CA_UNRESOLVED, format!("기업행동 판독 실패 — {error}")))?
        .into_iter()
        .filter(|action| action.ex_date == Some(today))
        .collect(),
    };
    let reference = stock_data::order_price::kr_reference_price(prior_close, &actions)
        .map_err(|error| (REFERENCE_INVALID, error.to_string()))?
        .ok_or((
            CA_UNRESOLVED,
            "오늘이 기준일인 기업행동의 비율이 없음(합병 · 분할 등) — 거래소가 정하는 기준가"
                .to_string(),
        ))?;
    let (upper, lower) = stock_data::order_price::kr_limit_prices(reference)
        .map_err(|error| (REFERENCE_INVALID, error.to_string()))?;
    Ok(json!({
        "lower": fixed(lower),
        "upper": fixed(upper),
        "reference": fixed(reference),
        "reference_close": fixed(prior_close),
        "reference_date": previous.to_string(),
        "ex_day_actions": actions.len(),
    }))
}

/// The account's lane and its execd status file, from the deployment's shadow config.
fn lane_of(shadow: &crate::shadow_config::ShadowConfig, account: &str) -> Option<&'static str> {
    if shadow
        .paper_venues()
        .iter()
        .any(|p| p.account_id == account)
    {
        Some("PAPER")
    } else if shadow.live_venues().iter().any(|l| l.account_id == account) {
        Some("LIVE")
    } else if shadow.order_fees(account).is_some() {
        Some("SHADOW")
    } else {
        None
    }
}

/// The paper / live account's broker cash, as its execd's status file restates it.
fn broker_cash(
    store: &Store,
    lane: &str,
    account: &str,
    currency: &str,
    now_ns: i64,
) -> (Value, Value, Option<SourceFile>) {
    let (rel, schema, name) = match lane {
        "PAPER" => (
            Path::new(crate::shadow_config::PAPER_STATUS_FILE).to_path_buf(),
            crate::shadow_config::PAPER_STATUS_SCHEMA,
            "paper_venue_status",
        ),
        "LIVE" => (
            Path::new(crate::deploy::LIVE_EXECD_STATE_DIR)
                .join(crate::live_config::LIVE_STATUS_FILE),
            crate::live_config::LIVE_STATUS_SCHEMA,
            "live_venue_status",
        ),
        _ => {
            return (
                Value::Null,
                blank::not_applicable(
                    "Shadow 계좌 — 증권사 현금 없음, 한도는 장부(장부 현금 − 예약, 사전 검사 11)",
                ),
                None,
            );
        }
    };
    let Some(state_dir) = store.runtime_config().state_dirs.first() else {
        return (
            Value::Null,
            blank::unjudgeable(
                "러너 상태 폴더 미지정",
                "stock-surface serve --runtime-state",
                "없음",
            ),
            None,
        );
    };
    let path = state_dir.join(&rel);
    let file = |status: SourceStatus, why: Option<String>| SourceFile {
        name,
        path: path.display().to_string(),
        mtime: None,
        status,
        blank_reason: why,
    };
    match read_status_file(&path, schema, "venues") {
        StatusFile::Loaded { items, .. } => {
            let entry = items
                .iter()
                .find(|v| v.get("account_id").and_then(Value::as_str) == Some(account));
            let (cash, why) = broker_cash_of(
                entry,
                "집행 상태 파일에 이 계좌 없음",
                false,
                if lane == "LIVE" {
                    "실거래 거래처가"
                } else {
                    "모의 venue 가"
                },
                name,
                currency,
                now_ns,
            );
            let why = why.map_or(Value::Null, |w| blank::unjudgeable(w, name, "현금 없음"));
            (cash, why, Some(file(SourceStatus::Ok, None)))
        }
        StatusFile::Missing => {
            let why = "집행 상태 파일 없음 — 집행 미기동".to_string();
            (
                Value::Null,
                blank::unjudgeable(why.clone(), name, "파일 없음"),
                Some(file(SourceStatus::Missing, Some(why))),
            )
        }
        StatusFile::Unreadable(why) => (
            Value::Null,
            blank::error("집행 상태 파일을 읽지 못함", name, &why, None),
            Some(file(SourceStatus::Unreadable, Some(why))),
        ),
    }
}

/// `ui.order_preview.v1` (module doc).
pub fn read(store: &Store, inst: &Instrument, pairs: &[(String, String)], now_us: i64) -> Answer {
    let market =
        MarketId::from_code(inst.market).map_err(|_| unprocessable("market 은 KR · US"))?;
    let q = Query::parse(market, pairs)?;
    let now_ns = now_us.saturating_mul(1_000);
    let (shadow, _) =
        super::super::outlook::shadow(store.runtime_config()).map_err(Refused::Unavailable)?;
    let lane = lane_of(&shadow, &q.account).ok_or_else(|| {
        unprocessable(format!(
            "account {} 는 배포 설정의 주문 계좌(Shadow · 모의 · 실거래)가 아님",
            q.account
        ))
    })?;
    let currency = if market == MarketId::Kr { "KRW" } else { "USD" };
    let (tick, tick_why) = tick(market, q.price);
    let (band, band_why) = match band(store, inst, market, now_ns) {
        Ok(cell) => (cell, Value::Null),
        Err((code, why)) if code == NO_FIXED_LIMIT => (
            Value::Null,
            json!({"code": "NOT_APPLICABLE", "cause": code, "text": why}),
        ),
        Err((code, why)) => (
            Value::Null,
            json!({"code": "UNJUDGEABLE", "cause": code, "text": why}),
        ),
    };
    let (fee, fee_why) = match (shadow.order_fees(&q.account), q.price, q.qty) {
        (None, _, _) => (
            Value::Null,
            blank::unjudgeable(
                "이 계좌의 수수료 표를 이 빌드가 싣지 않음",
                "배포 설정 fee_schedule",
                "표 없음",
            ),
        ),
        (Some(_), None, _) | (Some(_), _, None) => (
            Value::Null,
            blank::not_applicable("가격 · 수량을 적으면 한 번 체결의 수수료 · 세금"),
        ),
        (Some(fees), Some(price), Some(qty)) => match fees.fill_fee(q.side, price, qty) {
            Ok(amount) => (
                json!({"amount": fixed(amount), "currency": currency, "one_fill": true}),
                Value::Null,
            ),
            Err(error) => (
                Value::Null,
                blank::unjudgeable(
                    format!("수수료 계산 거부 — {error}"),
                    "수수료 표",
                    "계산 거부",
                ),
            ),
        },
    };
    let (cash, cash_why, cash_file) = broker_cash(store, lane, &q.account, currency, now_ns);
    let mut files = Vec::new();
    files.extend(cash_file);
    let data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "account_id": q.account,
        "lane": lane,
        "inputs": {
            "side": if q.side == Side::Buy { "BUY" } else { "SELL" },
            "price": q.price.map(fixed),
            "qty": q.qty.map(fixed),
        },
        "tick": tick,
        "tick_blank_reason": tick_why,
        "band": band,
        "band_blank_reason": band_why,
        "fee": fee,
        "fee_blank_reason": fee_why,
        "broker_cash": cash,
        "broker_cash_blank_reason": cash_why,
        "buying_power_rule": "매수 금액(수량 × 가격, 시장가는 매도 1호가) ≤ 장부 현금 − 예약 — 사전 검사 11",
        "gaps": if lane == "LIVE" {
            json!([{"field": "broker_limits", "reason": "토스 계좌의 판매가능 수량 · 수수료 · 상하한가는 증권사 조회가 생기면 이 자리에"}])
        } else {
            json!([])
        },
    });
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    /// The request is the order door's: a declared-looking account, BUY / SELL, a price at the
    /// market's scale never rounded, whole shares.
    #[test]
    fn the_query_takes_the_order_doors_shapes() {
        let ok = Query::parse(
            MarketId::Kr,
            &pairs(&[
                ("account", "KR-PAPER-1"),
                ("side", "BUY"),
                ("price", "71200"),
                ("qty", "10"),
            ]),
        )
        .unwrap();
        assert_eq!(ok.price, Some(Fixed::new(71_200, 0).unwrap()));
        assert!(Query::parse(MarketId::Kr, &pairs(&[("account", "A"), ("side", "HOLD")])).is_err());
        assert!(
            Query::parse(
                MarketId::Kr,
                &pairs(&[("account", "A"), ("side", "BUY"), ("price", "71200.5")])
            )
            .is_err()
        );
        assert!(
            Query::parse(
                MarketId::Us,
                &pairs(&[("account", "A"), ("side", "SELL"), ("qty", "1.5")])
            )
            .is_err()
        );
        assert!(Query::parse(MarketId::Kr, &pairs(&[("side", "BUY")])).is_err());
    }

    /// The tick cell is the exchange grid's own answer (KRX 50,000–200,000 = 100 won).
    #[test]
    fn the_tick_cell_states_the_grid_around_the_price() {
        let (cell, why) = tick(MarketId::Kr, Some(Fixed::new(71_250, 0).unwrap()));
        assert_eq!(why, Value::Null);
        assert_eq!(cell["size"], "100");
        assert_eq!(cell["aligned"], false);
        assert_eq!(cell["down"], "71200");
        assert_eq!(cell["up"], "71300");
        let (cell, why) = tick(MarketId::Kr, None);
        assert_eq!(cell, Value::Null);
        assert!(why.is_object());
    }
}
