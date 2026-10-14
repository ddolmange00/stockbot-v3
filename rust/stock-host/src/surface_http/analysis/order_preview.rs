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
//! | `broker_limits` | live (Toss): what Toss itself states, as the broker view last read it (`data/state/toss_account.sqlite` `order_limits`, `toss_order_limits.v1`, read-only): the symbol's sellable quantity and price limits when the account holds it, the account's commission rate for the market today; paper · Shadow: not applicable |
//! | `market_ceiling` | a `MARKET` buy only (`order_type=MARKET`, §9-3 H2 ②): it goes out as a `LIMIT` at `ask × (1 + cap)` floored onto the tick grid — `composition::human::market_ceiling` over the active `HUMAN_MANUAL` package's cap (`ActiveChaseCap`, `runtime.sqlite`'s registry, one reader for the process), the same function the runner calls. The reservation here is the collector's best ask (`live_view.v2.sqlite`) with its own instant, held to the deployment's `quote_max_age_ns` as the runner's gates hold theirs (`QUOTE_ABSENT` · `QUOTE_UNUSABLE`); the runner takes the best ask again at the tick that issues the order, so this is an estimate (`estimate: true`) — the binding ceiling is on the receipt |
//!
//! A cell that cannot be stated is `null` with its cause — the band's are the runner's own codes
//! (`NO_REFERENCE_CLOSE`, `CA_UNRESOLVED`, `REFERENCE_INVALID`, `NO_FIXED_LIMIT`). Buying power is
//! not subtracted here: preflight check 11 compares the notional with the ledger's cash less its
//! reservations, which the window shows from the account model beside this rule. The broker view
//! reads one Toss account (read-only, its own credential): `broker_limits.basis` says so — the
//! live account's declaration is taken to be that account. Its limits are the broker view's last
//! read: older than [`LIMITS_STALE_AFTER_US`] they are `stale` (it reads every 90 s in session,
//! 300 s outside).

use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, RoundMode};
use stock_position::Side;

use super::Instrument;
use super::chart;
use crate::composition::human::{
    ActiveChaseCap, HUMAN_MANUAL, HUMAN_PACKAGE_NOT_ACTIVE, QUOTE_ABSENT, QUOTE_UNUSABLE,
    market_ceiling,
};
use crate::composition::plan::{
    CA_UNRESOLVED, NO_FIXED_LIMIT, NO_REFERENCE_CLOSE, REFERENCE_INVALID,
};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::Answer;
use crate::surface_http::runtime::Refused;
use crate::surface_http::runtime::paper::{StatusFile, broker_cash_of, read_status_file};
use crate::surface_http::runtime::read::{self as runtime_read, fixed};

/// `GET /api/v1/instrument/order-preview`.
pub const ORDER_PREVIEW: &str = "ui.order_preview.v1";

/// The broker view's limits older than this are `stale` (three idle cycles).
pub const LIMITS_STALE_AFTER_US: i64 = 15 * 60 * 1_000_000;

/// What `broker_limits.basis` states (module doc).
const LIMITS_BASIS: &str =
    "토스 브로커 뷰가 읽는 계좌(읽기 전용) — 실거래 계좌 선언과 같은 토스 계좌로 봄";

/// The request's own inputs, checked.
pub struct Query {
    account: String,
    side: Side,
    price: Option<Fixed>,
    qty: Option<Fixed>,
    /// `MARKET` or `LIMIT` (absent = not stated): a `MARKET` buy gets `market_ceiling`.
    market: bool,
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
        let market_order = match last("order_type") {
            None | Some("LIMIT") => false,
            Some("MARKET") => true,
            Some(other) => {
                return Err(unprocessable(format!(
                    "order_type {other:?} 는 MARKET 또는 LIMIT"
                )));
            }
        };
        Ok(Query {
            account,
            side,
            price,
            qty,
            market: market_order,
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
    // The paper venues' file is execd's, in its own directory once deploy moved
    // it there (item A); the live execd's lies in its own already.
    let path = if lane == "PAPER" {
        crate::deploy::execd_state_dir(state_dir).join(&rel)
    } else {
        state_dir.join(&rel)
    };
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

/// A refusal of one of the broker view's reads, as the window says it (the code stays in `kind`).
fn refused(what: &str, error: &Value, path: &str) -> Value {
    let status = error["status"]
        .as_u64()
        .map_or_else(String::new, |s| format!(" (HTTP {s})"));
    blank::unjudgeable(
        format!("증권사가 {what} 조회를 거부함{status}"),
        path,
        error["code"].as_str().unwrap_or("거부"),
    )
}

/// The cells of one held symbol and the account's commissions (module doc, `broker_limits`).
fn limits_cells(doc: &Value, market: MarketId, symbol: &str, today: &str) -> Value {
    let entry = doc["symbols"].get(symbol).filter(|e| e.is_object());
    let stopped = doc["stopped"].is_object();
    let not_held = || {
        if stopped {
            blank::unjudgeable(
                "브로커 뷰의 한도 읽기가 이 종목 전에 멈춤(토큰 · 인증 · 연결)",
                "toss_account.sqlite order_limits",
                "중단",
            )
        } else {
            blank::not_applicable(
                "이 계좌가 보유하지 않은 종목 — 브로커 뷰는 보유 종목의 판매가능 · 상하한가만 읽음",
            )
        }
    };
    let (sellable, sellable_why) = match entry {
        Some(e) if e["sellable_quantity"].is_string() => {
            (e["sellable_quantity"].clone(), Value::Null)
        }
        Some(e) if e["sellable_error"].is_object() => (
            Value::Null,
            refused(
                "판매가능 수량",
                &e["sellable_error"],
                "GET /api/v1/sellable-quantity",
            ),
        ),
        Some(_) => (
            Value::Null,
            blank::unjudgeable(
                "브로커 뷰가 이 종목의 판매가능 수량을 적지 않음",
                "toss_account.sqlite order_limits",
                "값 없음",
            ),
        ),
        None => (Value::Null, not_held()),
    };
    let us_none = || blank::not_applicable("미장 — 증권사 상하한가 없음");
    let (limit, limit_why) = match entry.map(|e| (&e["price_limit"], &e["price_limit_error"])) {
        Some((limit, _)) if limit.is_object() => {
            if limit["upper"].is_null() && limit["lower"].is_null() {
                (Value::Null, us_none())
            } else {
                (
                    json!({
                        "upper": limit["upper"],
                        "lower": limit["lower"],
                        "currency": limit["currency"],
                        "read_on": limit["read_on"],
                    }),
                    Value::Null,
                )
            }
        }
        Some((_, error)) if error.is_object() => (
            Value::Null,
            refused("상하한가", error, "GET /api/v1/price-limits"),
        ),
        _ if market == MarketId::Us => (Value::Null, us_none()),
        Some(_) => (
            Value::Null,
            blank::unjudgeable(
                "브로커 뷰가 이 종목의 상하한가를 아직 읽지 않음",
                "toss_account.sqlite order_limits",
                "값 없음",
            ),
        ),
        None => (Value::Null, not_held()),
    };
    let commissions = &doc["commissions"];
    let (rate, rate_why) = if let Some(rows) = commissions["rows"].as_array() {
        let active = rows.iter().find(|row| {
            row["market"].as_str() == Some(market.code())
                && row["start_date"]
                    .as_str()
                    .is_none_or(|start| start <= today)
                && row["end_date"].as_str().is_none_or(|end| today <= end)
        });
        match active.and_then(|row| row["rate"].as_str()) {
            Some(rate) => (json!(rate), Value::Null),
            None => (
                Value::Null,
                blank::unjudgeable(
                    format!(
                        "증권사 수수료율 표에 오늘({today}) 적용되는 {} 행 없음",
                        market.code()
                    ),
                    "GET /api/v1/commissions",
                    "행 없음",
                ),
            ),
        }
    } else if commissions["error"].is_object() {
        (
            Value::Null,
            refused("수수료율", &commissions["error"], "GET /api/v1/commissions"),
        )
    } else {
        (
            Value::Null,
            blank::unjudgeable(
                "브로커 뷰가 수수료율을 읽지 못함",
                "toss_account.sqlite order_limits",
                "값 없음",
            ),
        )
    };
    json!({
        "sellable_quantity": sellable,
        "sellable_quantity_blank_reason": sellable_why,
        "commission_rate": rate,
        "commission_rate_blank_reason": rate_why,
        "price_limit": limit,
        "price_limit_blank_reason": limit_why,
    })
}

/// A Toss live account's limits as the broker view last read them (module doc): `(block, why
/// blank, the file)`.
fn broker_limits(
    store: &Store,
    lane: &str,
    market: MarketId,
    symbol: &str,
    now_us: i64,
) -> (Value, Value, Option<SourceFile>) {
    if lane != "LIVE" {
        return (
            Value::Null,
            blank::not_applicable(
                "토스 실거래 계좌만 — 모의는 KIS 모의 서버의 규칙, Shadow 는 장부 규칙",
            ),
            None,
        );
    }
    let path = store.repo_root().join(stock_broker_view::store::DB_REL);
    let name = "toss_order_limits";
    let file = |status: SourceStatus, why: Option<String>| SourceFile {
        name,
        path: path.display().to_string(),
        mtime: None,
        status,
        blank_reason: why,
    };
    let unreadable = |why: String| {
        (
            Value::Null,
            blank::error("토스 브로커 뷰 저장소를 읽지 못함", name, &why, None),
            Some(file(SourceStatus::Unreadable, Some(why))),
        )
    };
    let reader = match stock_broker_view::store::Reader::open(&path) {
        Ok(Some(reader)) => reader,
        Ok(None) => {
            let why = "토스 브로커 뷰 저장소 없음 — 브로커 뷰 미가동".to_string();
            return (
                Value::Null,
                blank::unjudgeable(why.clone(), name, "파일 없음"),
                Some(file(SourceStatus::Missing, Some(why))),
            );
        }
        Err(error) => return unreadable(error.to_string()),
    };
    let (doc, written_us) = match reader.order_limits() {
        Ok(Some(row)) => row,
        Ok(None) => {
            let why =
                "브로커 뷰가 아직 주문 한도를 읽지 않음 — 이 칸을 쓰기 전 빌드이거나 첫 동기화 전"
                    .to_string();
            return (
                Value::Null,
                blank::unjudgeable(why.clone(), name, "행 없음"),
                Some(file(SourceStatus::Missing, Some(why))),
            );
        }
        Err(error) => return unreadable(error.to_string()),
    };
    if doc["schema"].as_str() != Some(stock_broker_view::store::ORDER_LIMITS_SCHEMA) {
        return unreadable(format!(
            "주문 한도 문서의 판본이 {} 가 아님",
            stock_broker_view::store::ORDER_LIMITS_SCHEMA
        ));
    }
    let today = chrono::DateTime::from_timestamp_micros(now_us.saturating_add(9 * 3_600_000_000))
        .map(|at| at.date_naive().format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let mut block = limits_cells(&doc, market, symbol, &today);
    block["basis"] = json!(LIMITS_BASIS);
    block["observed_at"] = doc["observed_at"].clone();
    block["stale"] = json!(now_us.saturating_sub(written_us) > LIMITS_STALE_AFTER_US);
    (block, Value::Null, Some(file(SourceStatus::Ok, None)))
}

/// One chase-cap reader for the process: the active package is compiled once, again only when
/// it changes (de U5a — never one per request).
fn chase_cap() -> &'static Mutex<ActiveChaseCap> {
    static CAP: OnceLock<Mutex<ActiveChaseCap>> = OnceLock::new();
    CAP.get_or_init(|| Mutex::new(ActiveChaseCap::default()))
}

/// A blank of a cell stated with its registered cause.
fn cause_blank(cause: &str, text: impl Into<String>) -> Value {
    json!({"code": "UNJUDGEABLE", "cause": cause, "text": text.into()})
}

/// The reservation a market buy's ceiling is estimated on (module doc, `market_ceiling`): the
/// best ask and its instant, held to the deployment's quote tolerance as the runner's gates hold
/// theirs — `Err((cause, why))`.
fn reservation(
    ask: Option<(Fixed, i64)>,
    now_ns: i64,
    max_age_ns: i64,
) -> Result<(Fixed, i64), (&'static str, String)> {
    let Some((ask, at)) = ask else {
        return Err((
            QUOTE_ABSENT,
            "매도 1호가 없음 — 수집기 실시간 호가에 이 종목이 없음(종목을 연 동안 받는다)"
                .to_string(),
        ));
    };
    if at > now_ns {
        return Err((
            QUOTE_UNUSABLE,
            "매도 1호가의 시각이 지금보다 뒤 — 시각이 맞지 않는 호가는 쓰지 않음".to_string(),
        ));
    }
    let age = now_ns - at;
    if age > max_age_ns {
        return Err((
            QUOTE_UNUSABLE,
            format!(
                "매도 1호가가 {}초 전 값 — 러너는 {}초 넘은 호가로 주문하지 않음",
                age / 1_000_000_000,
                max_age_ns / 1_000_000_000
            ),
        ));
    }
    Ok((ask, at))
}

/// The collector's best ask of the instrument and its instant (the quote's own time, else the
/// book's receipt); `Ok(None)` = the cache holds no ask of it.
fn collector_ask(
    state_dir: &Path,
    market: MarketId,
    symbol: &str,
) -> Result<Option<(Fixed, i64)>, String> {
    let Some(reader) =
        stock_stream::live::LiveReader::open(state_dir).map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let Some(stored) = reader
        .quote(market, symbol)
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let q = &stored.quote;
    let (Some(raw), Some(at)) = (q.facts.ask, q.facts.quoted_at_ns.or(q.book_received_ns)) else {
        return Ok(None);
    };
    Fixed::new(raw, q.price_scale)
        .map(|ask| Some((ask, at)))
        .map_err(|error| error.to_string())
}

/// The market buy's ceiling cell (module doc): `(cell, blank reason)`.
fn ceiling_cell(
    store: &Store,
    market: MarketId,
    symbol: &str,
    max_age_ns: i64,
    now_ns: i64,
) -> (Value, Value) {
    let Some(state_dir) = store.runtime_config().state_dirs.first() else {
        return (
            Value::Null,
            cause_blank(
                "LIVE_NO_STATE_DIR",
                "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 호가와 사람 주문 패키지를 찾을 곳 없음",
            ),
        );
    };
    let ask = match collector_ask(state_dir, market, symbol) {
        Ok(ask) => ask,
        Err(why) => {
            return (
                Value::Null,
                cause_blank(
                    "LIVE_CACHE_UNREADABLE",
                    format!("수집기 실시간 호가를 읽지 못함 — {why}"),
                ),
            );
        }
    };
    let (ask, at) = match reservation(ask, now_ns, max_age_ns) {
        Ok(found) => found,
        Err((cause, why)) => return (Value::Null, cause_blank(cause, why)),
    };
    let (db, conn) = runtime_read::open_checked(
        state_dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let Some(conn) = conn else {
        return (
            Value::Null,
            cause_blank(
                "REGISTRY_UNREADABLE",
                format!(
                    "러너 레지스트리(runtime.sqlite)를 읽지 못함 — {}",
                    db.reason.as_deref().unwrap_or("열지 못함")
                ),
            ),
        );
    };
    let cap = chase_cap()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .read(&conn, now_ns);
    let refused = |refusal: crate::composition::human::HumanRefusal| {
        let cause = refusal
            .cause
            .split(':')
            .next()
            .unwrap_or(refusal.code)
            .trim()
            .to_string();
        let text = if cause == HUMAN_PACKAGE_NOT_ACTIVE {
            "사람 주문 패키지가 활성 상태가 아님 — 최대 체결가를 정할 수 없음".to_string()
        } else {
            format!("최대 체결가를 정할 수 없음 — {refusal}")
        };
        (Value::Null, cause_blank(&cause, text))
    };
    let cap_ppm = match cap {
        Ok(cap) => cap,
        Err(refusal) => return refused(refusal),
    };
    match market_ceiling(market, ask, cap_ppm) {
        Ok(ceiling) => (
            json!({
                "ceiling": fixed(ceiling),
                "cap_ppm": cap_ppm,
                "cap_pct": f64::from(cap_ppm) / 10_000.0,
                "package": HUMAN_MANUAL,
                "estimate": true,
                "basis": {
                    "kind": "BEST_ASK",
                    "ask": fixed(ask),
                    "observed_at": rfc3339_micros(at.div_euclid(1_000)),
                    "source": "수집기 실시간 호가의 매도 1호가 — 러너는 주문을 내는 판단 회차의 매도 1호가로 다시 정한다(정의는 같고 시각만 다름)",
                },
            }),
            Value::Null,
        ),
        Err(refusal) => refused(refusal),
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
    let (limits, limits_why, limits_file) =
        broker_limits(store, lane, market, &inst.symbol, now_us);
    let (ceiling, ceiling_why) = if q.side == Side::Buy && q.market {
        ceiling_cell(
            store,
            market,
            &inst.symbol,
            shadow.quote_max_age_ns(),
            now_ns,
        )
    } else {
        (
            Value::Null,
            blank::not_applicable(
                "최대 체결가는 시장가 매수에만 — 지정가는 그 가격, 시장가 매도는 진짜 시장가",
            ),
        )
    };
    let mut files = Vec::new();
    files.extend(cash_file);
    files.extend(limits_file);
    let data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "account_id": q.account,
        "lane": lane,
        "inputs": {
            "side": if q.side == Side::Buy { "BUY" } else { "SELL" },
            "price": q.price.map(fixed),
            "qty": q.qty.map(fixed),
            "order_type": if q.market { "MARKET" } else { "LIMIT" },
        },
        "tick": tick,
        "tick_blank_reason": tick_why,
        "band": band,
        "band_blank_reason": band_why,
        "fee": fee,
        "fee_blank_reason": fee_why,
        "broker_cash": cash,
        "broker_cash_blank_reason": cash_why,
        "broker_limits": limits,
        "broker_limits_blank_reason": limits_why,
        "market_ceiling": ceiling,
        "market_ceiling_blank_reason": ceiling_why,
        "buying_power_rule": "매수 금액(수량 × 가격, 시장가는 매도 1호가) ≤ 장부 현금 − 예약 — 사전 검사 11",
        "gaps": [],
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
        // order_type: MARKET asks for the ceiling; LIMIT or none does not; any other word refuses.
        let market = |t: &str| {
            Query::parse(
                MarketId::Kr,
                &pairs(&[("account", "A"), ("side", "BUY"), ("order_type", t)]),
            )
        };
        assert!(market("MARKET").unwrap().market);
        assert!(!market("LIMIT").unwrap().market);
        assert!(market("STOP").is_err());
    }

    /// A market buy's reservation is the best ask held to the deployment's quote tolerance: none
    /// is QUOTE_ABSENT, one older than the tolerance or dated after now is QUOTE_UNUSABLE.
    #[test]
    fn the_reservation_is_a_fresh_best_ask() {
        let now = 1_800_000_000_000_000_000;
        let ask = Fixed::new(70_000, 0).unwrap();
        let tolerance = 30_000_000_000;
        assert_eq!(
            reservation(Some((ask, now - 5_000_000_000)), now, tolerance),
            Ok((ask, now - 5_000_000_000))
        );
        assert_eq!(
            reservation(None, now, tolerance).unwrap_err().0,
            QUOTE_ABSENT
        );
        assert_eq!(
            reservation(Some((ask, now - 31_000_000_000)), now, tolerance)
                .unwrap_err()
                .0,
            QUOTE_UNUSABLE
        );
        assert_eq!(
            reservation(Some((ask, now + 1)), now, tolerance)
                .unwrap_err()
                .0,
            QUOTE_UNUSABLE
        );
        // de's worked example: KR 70,000 at 3 % is 72,100.
        assert_eq!(
            market_ceiling(MarketId::Kr, ask, 30_000).unwrap(),
            Fixed::new(72_100, 0).unwrap()
        );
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

    /// The broker view's limits row (`toss_order_limits.v1`) in the window's cells: a held KR
    /// symbol's sellable quantity and limits, a refused read with its HTTP status, a symbol not
    /// held (not applicable, or not judged when the read stopped), a US symbol's absent limit, and
    /// the commission row whose dates cover today.
    #[test]
    fn the_broker_limits_cells_read_the_broker_views_row() {
        let doc = json!({
            "schema": "toss_order_limits.v1",
            "commissions": {"rows": [
                {"market": "KR", "rate": "0.0002", "start_date": "2025-01-01", "end_date": "2025-12-31"},
                {"market": "KR", "rate": "0.00015", "start_date": "2026-01-01", "end_date": null},
                {"market": "US", "rate": "0.001", "start_date": null, "end_date": null},
            ]},
            "symbols": {
                "005930": {"market": "KR", "sellable_quantity": "7",
                           "price_limit": {"upper": "91000", "lower": "49000", "currency": "KRW",
                                           "timestamp": "t", "read_on": "2026-10-14"}},
                "000660": {"market": "KR", "sellable_quantity": null,
                           "sellable_error": {"kind": "TossApiError", "status": 400, "code": "account-not-found"},
                           "price_limit": null,
                           "price_limit_error": {"kind": "TossApiError", "status": 404, "code": "stock-not-found"}},
                "AAPL": {"market": "US", "sellable_quantity": "5.5",
                         "price_limit": {"upper": null, "lower": null, "currency": "USD", "read_on": "2026-10-14"}},
            },
            "stopped": null,
        });
        let today = "2026-10-14";
        let held = limits_cells(&doc, MarketId::Kr, "005930", today);
        assert_eq!(held["sellable_quantity"], "7");
        assert_eq!(held["price_limit"]["upper"], "91000");
        assert_eq!(
            held["commission_rate"], "0.00015",
            "the row whose dates cover today"
        );
        let refused = limits_cells(&doc, MarketId::Kr, "000660", today);
        assert_eq!(refused["sellable_quantity"], Value::Null);
        assert!(
            refused["sellable_quantity_blank_reason"]
                .to_string()
                .contains("HTTP 400")
        );
        assert!(refused["price_limit_blank_reason"].is_object());
        let not_held = limits_cells(&doc, MarketId::Kr, "035420", today);
        assert_eq!(
            not_held["sellable_quantity_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        let us = limits_cells(&doc, MarketId::Us, "AAPL", today);
        assert_eq!(us["sellable_quantity"], "5.5");
        assert_eq!(us["price_limit"], Value::Null);
        assert_eq!(us["price_limit_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(us["commission_rate"], "0.001");
        let mut stopped = doc.clone();
        stopped["stopped"] = json!({"kind": "NetworkError", "status": null, "code": null});
        let cut = limits_cells(&stopped, MarketId::Kr, "035420", today);
        assert_eq!(cut["sellable_quantity_blank_reason"]["code"], "UNJUDGEABLE");
        let old = limits_cells(&doc, MarketId::Kr, "005930", "2024-06-01");
        assert_eq!(
            old["commission_rate"],
            Value::Null,
            "no KR row covers that day"
        );
    }
}
