//! `ui.order_preview.v2` — `GET /api/v1/instrument/order-preview?market=&symbol=&account=&side=[&price=&qty=&qty_basis=&pct_bp=&amount=&r_bp=&position_id=&playbook=&stop_line=]`
//! (`plan/impl/STAGE-BOUNDARIES.md` §9-6 O2, the order window's preview), read on request.
//!
//! **v2 (T2.6, owner decision 2026-10-18 #8): limit orders only.** A person's order is a `LIMIT`
//! at the price they state — `order_type=MARKET` is refused (`DESK_ORDER_MARKET_REMOVED`) and
//! v1's `market_ceiling` is gone: what a market buy went out at (the best ask raised by the
//! `HUMAN_MANUAL` chase cap) is now `chase_limit`, a price the window may offer as the explicit
//! limit, with the cap stated. The quantity may be asked as a share of the account's capacity or
//! an amount (`qty_basis` = `SHARES` · `AMOUNT` · `CASH_PCT`); `sizing` states the whole shares
//! the server computes for it ([`sizing`], [`capacity`]) — the order door computes the same at
//! acceptance, the window never does.
//!
//! **`RISK_R` (T3.1, the preview's only)**: `qty_basis=RISK_R` with `r_bp` (the R multiple,
//! 1R = 10 000, 1–100 000) sizes a `BUY`'s most whole shares whose loss at the stop is at most
//! R × 1R, through the same [`sizing::size`] as the other bases (its caps listed, its steps, its
//! deviation). The loss is [`sizing::loss_at_stop`] — the distance × the shares plus the entry
//! fee at the limit and the exit fee and tax at the stop, the account's own schedule (lead
//! decision ① 2026-10-18), at the `risk` block's stop (a new entry's `stop_line`, an add's lot
//! stop) — the one definition the `risk` block states on a new entry; on an add the `risk`
//! block states the whole lot's loss after it ([`sizing::lot_loss_at_stop`], owner answer
//! 2026-10-18 evening ③) while `RISK_R` still sizes the add's own shares on this one.
//! 1R = the account's NAV (the broker's own 총평가금액 — KIS 잔고 `tot_evlu_amt` as the account's
//! execd last published it, `broker_cash.total_eval`, FIX-1025 B1(c): the runner's display
//! valuation is not kept since runtime generation 29) × the active `HUMAN_MANUAL` package's rate
//! from the runner's own function (`plan::risk_rate_ppm` through `symbol_plan::risk_rate`): the base at grade B, no grade step
//! and no sector role (`sizing.risk_r.r_unit.rate.basis_label`). A NAV execd's own use rule
//! (`broker_cash.usable_now`: quality and valid-until) does not pass sizes nothing
//! ([`sizing::NAV_STALE`], lead decision ②). The order door does not take
//! `RISK_R` ([`basis_of`] refuses it there): the window sends the shares this preview states, as
//! `SHARES`.
//!
//! What an order of `account` on the instrument would meet at `price` × `qty`, from the same
//! kernels the runtime and the preflight use — the desk restates none of them:
//!
//! | cell | kernel |
//! |---|---|
//! | `tick` | `stock_data::tick::tick_size` / `is_tick_aligned` / `round_to_market_tick` (KRX 호가가격단위, SEC Rule 612) at `price`: `size` · `aligned` · `down` · `up`, and `prev` · `next` — the nearest grid points strictly below and above, each read in its own band (₩50,000 → 49,950 · 50,100; $1.0000 → 0.9999 · 1.0100) |
//! | `band` | KR: `stock_data::order_price::kr_reference_price` over the last raw completed `D1` close before today — that bar's session must be the previous open day of the deployment's calendar — and the ledger's actions whose ex-date is today, then `kr_limit_prices` (the runner's `price_band`, `composition::runner`, step for step); US: none (`NO_FIXED_LIMIT`) |
//! | `fee` | the account's own schedule (`ShadowConfig::order_fees`: paper's contest cost schedule, live's declared) — `FeeSchedule::fill_fee` of one fill |
//! | `broker_cash` | paper / live: the cash its execd last published, as its status file restates it (`paper_venue_status.json` / `live-execd/live_venue_status.json`) |
//! | `broker_limits` | live (Toss): what Toss itself states, as the broker view last read it (`data/state/toss_account.sqlite` `order_limits`, `toss_order_limits.v1`, read-only): the symbol's sellable quantity and price limits when the account holds it, the account's commission rate for the market today; paper: not applicable |
//! | `playbook_zone` | a `BUY` whose `playbook` is `PB_PULL` / `PB_BRK` (§9-3 X3, de 9c9b176ad) with its `stop_line`: the zone the runner's playbook runs on — the runner's published `STRUCTURE.CONFLUENCE` fact of the instrument (`runner_structure_confluence`, read through `composition::human::playbook_band_of`: `HEALTHY` only, the band holding the price, else the support below) — and its `X` (`composition::human::playbook_x`: the band's low floored onto the tick grid, above the stop line, the runner's own refusal codes otherwise), with whether `X` is below the entry, the limit. The runner judges again on its own view at the tick, so this is an estimate |
//! | `chase_limit` | a `BUY` (v1's `market_ceiling`, T2.6): the limit a market buy used to go out at — `ask × (1 + cap)` floored onto the tick grid and at most the session's upper limit (KR 상한가, this answer's `band.upper` — none when the band is unknown or on US; an ask above it is `ASK_ABOVE_UPPER_LIMIT`) — `composition::human::market_ceiling_under` (de 682a4d5fa, audit #4 L7) over the active `HUMAN_MANUAL` package's cap (`composition::human::ActiveHumanPackage` — `runtime.sqlite`'s registry, one reader for the process, the 1R's too). The ask is the collector's best ask (`live_view.v2.sqlite`) with its own instant, held to the deployment's `quote_max_age_ns` as the runner's gates hold theirs (`QUOTE_ABSENT` · `QUOTE_UNUSABLE`). A price to offer, never an order type: the order the window sends is a `LIMIT` at whatever price the person confirms, and nothing re-prices it at the tick (`estimate: true` — the ask moves) |
//! | `sizing` | the quantity on `qty_basis` (C1, [`sizing`]): `capacity` ([`capacity`] — cash for a `BUY`, sellable shares for a `SELL`, with its source and instant), the whole shares (`qty`, rounded down, the fee inside a `BUY`'s budget), `notional` · `fee` · `cash_needed`, `pct_bp_effective`, the slider's `steps` (10 · 25 · 50 · 100 %), `min_amount` (one share), `limits_applied` (the caps the order meets: preflight check 11's ledger cash, a live account's declared per-order notional cap — listed, never applied to the quantity), and `deviation` (the limit against the best ask for a `BUY`, the best bid for a `SELL`: bp · ticks · `aggressive` — it crosses the quote — · `needs_confirm`: an aggressive limit at the `[U]` 3 % or 10 ticks, a resting one never, `note` says which) with `deviation_confirm_required` (the order door's own rule, `surface_http::command`: `needs_confirm`, or a distance that cannot be measured); on `RISK_R`, `r_bp` and `risk_r` (`r_unit` · `nav` · `stop_line` · `stop_source` · `stop_distance` · `loss_budget` · `loss_at_stop` · `fees` · `loss_at_stop_r_bp` · `loss_at_stop_nav_bp`, `fee_in_loss: true`) |
//! | `default_price` | the price the window starts its limit at: the filling side's best quote — a `BUY`'s best ask, a `SELL`'s best bid — the very quote `deviation` is measured against (the collector's, held to `quote_max_age_ns`), with its `side`, `basis`, `source` and `observed_at` |
//! | `door` | the order door's verdict on this very request, by the runner's own rules (G2-T3 L5, lead decision — the desk judges none): a `BUY` at `price` — `composition::manage::pair_buy_refusal_of_rows` over the account's held lots of the instrument (`PROTECTION_DUE` · `LOT_EXITING` · `BELOW_INVALIDATION`, the function the runner refuses a person's buy with) and `composition::human::limit_in_band` over this answer's `band` (`LIMIT_ABOVE_UPPER_LIMIT` · `LIMIT_BELOW_LOWER_LIMIT`, preflight's check 10): `verdict` `ALLOWED` · `REFUSED` with the `code`, the sentence and the rule's own detail. A `SELL` reduces risk — the slot model (`ui.sell_slot.v1`) says what it meets; no price, or a book that does not read, is `null` with its cause |
//! | `risk` | a `BUY`'s loss at its stop (lead T2.6 follow-up item 1): the stop and its `source` (`STOP_LINE` — a new entry's own; `LOT_STRUCTURAL_STOP` — an add's lot stop in force, `position_state`, the stop of every share of the lot: a TP1 guard protects part of the lot at its own line and is never room for an add, `stock_position::Tp1Guard`), the order's shares (`qty`, the request's or the basis's), and `scope` — what the loss counts (owner answer 2026-10-18 evening ③, "손절 나갔을 때 시드 대비 몇 %"): `ORDER` on a new entry, `loss_at_stop` = [`sizing::loss_at_stop`] of this order's shares (fees in: `fees.entry` · `fees.exit`); `LOT_AFTER_ADD` on an add, `loss_at_stop` = [`sizing::lot_loss_at_stop`] of the whole lot after it — the held shares at their exact cost (`position_state` `cost_basis`, fees out) and the entry fee still on them (the lot journal's `entry_fee_basis`, `execution_lot_events` replayed as the runner does), the add at its limit with its entry fee, every share's exit fee and tax at the lot stop (`fees.entry` = the held and the add's entry fees, `fees.exit` = every share's), signed (negative = a gain the stop has locked in), whatever the add's limit stands against the stop, with the lot's parts in `lot` (`null` on a new entry). In the account's currency, as bp of the NAV and of 1R, signed, rounded toward zero (`loss_at_stop_nav_bp` · `loss_at_stop_r_bp` · `loss_at_stop_r`) with the NAV and the 1R it is measured on — a NAV past the age rule is `stale` with its `stale_cause` (`NAV_STALE`), never silent; a lot whose book or journal does not read is its cause (`RUNTIME_UNREADABLE` · `LOT_UNKNOWN` · `NO_STOP_ACCUMULATE` · [`DESK_LOT_ENTRY_FEE_UNREAD`]), never a zero or a loss without the held fee. `RISK_R` keeps sizing the order's own shares (`sizing.risk_r`). A `SELL` has none (it reduces risk) |
//! | `risk.lines` | a person's ticket (owner ticket design 2026-10-19, T2 contract §C — [`lines`]): the draft's legs (`leg=<price>:<qty>` repeated, the first being the order: `price`, no `qty`) with their notional and buy fee, every stop line (`stop=<price>:<qty>`, 1–3, the lowest the `risk` block's stop) and take-profit line (`tp=<price>:<qty>`, 0–3) with its P&L if it fills (fees and tax in, signed) as bp of the NAV and of 1R, `exit_all` (every stop line filled · every take-profit line filled) and the break-even price — on the `HELD_AND_LEGS` basis the held lot's `lines` read (`ui.sell_slot.v1`), so the figures before the buy are the lot's after it. An add (`position_id`) reads the lot's lines in force with its new shares on the lowest. The one-order form (`price` × `qty` with `stop_line`) is one leg and one line |
//! | `sizing.qty_at_r` | for 0.5R and 1R ([`lines::QTY_AT_R_BP`]): the most shares whose every stop line filled loses at most that R × 1R, fees and tax in, split over the legs in their proportion (`legs_qty`, rounded down, every leg at least one share) — `null` with its cause (`total_qty_blank_reason`): no stop line, no 1R, a stale NAV, a `SELL` |
//! | `tick_table` | the market's tick grid as a table (`stock_data::tick::tick_bands`, KRX 호가가격단위 — NXT quotes on it — and SEC Rule 612): `{market, bands: [{from, step}]}`, lowest first |
//!
//! `door` judges the whole ticket when it states one: the runtime's own verdict on a new entry's
//! ticket (`stock_runtime::human::ticket_verdict` — legs descending, stop shares every leg's,
//! take-profit shares at most theirs, every leg above the highest stop line, the invalidation
//! line's range, a playbook's one stop line), every line on the tick grid (`EXEC_LINE_OFF_TICK`),
//! every leg in today's band, and the held lots' rules at the lowest leg.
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
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use rusqlite::{Connection, OptionalExtension};

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, RoundMode};
use stock_position::Side;

use super::Instrument;
use super::chart;
use crate::composition::human::{
    ActiveHumanPackage, HUMAN_MANUAL, HUMAN_PACKAGE_NOT_ACTIVE, HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP,
    HUMAN_PLAYBOOK_ZONES_UNREAD, HumanRefusal, QUOTE_ABSENT, QUOTE_UNUSABLE, chase_cap_ppm,
    market_ceiling_under, playbook_band_of, playbook_x,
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
use crate::surface_http::runtime::read::{self as runtime_read, InstrumentMap, fixed};
use stock_runtime::human::HumanPlaybook;
use stock_strategy::ir::NormalizedStrategyIr;

use crate::surface_http::symbol_plan::{self, RiskRate, RiskRateGap};

pub mod capacity;
pub mod lines;
pub mod sizing;

use sizing::{Basis, Capacity, Refusal};

/// `GET /api/v1/instrument/order-preview` (v2: limit orders only, `sizing`, `chase_limit` — T2.6).
pub const ORDER_PREVIEW: &str = "ui.order_preview.v2";

/// A `MARKET` order asked of the window or the door (T2.6, owner decision 2026-10-18 #8).
pub const DESK_ORDER_MARKET_REMOVED: &str = "DESK_ORDER_MARKET_REMOVED";

/// `qty_basis` of a quantity asked as a multiple of the account's 1R (the preview's only).
pub const RISK_R: &str = "RISK_R";

/// The largest `r_bp` asked (10 R).
pub const R_BP_MAX: u32 = 100_000;

/// `risk.stop.source`: a new entry's own stop line (`stop_line`).
pub const STOP_LINE: &str = "STOP_LINE";

/// `risk.stop.source`: an add's lot stop in force (`position_state`).
pub const LOT_STRUCTURAL_STOP: &str = "LOT_STRUCTURAL_STOP";

/// `risk.scope` of a new entry: the loss at the stop is this order's shares'.
pub const SCOPE_ORDER: &str = "ORDER";

/// `risk.scope` of an add: the loss at the stop is the whole lot's after the add.
pub const SCOPE_LOT_AFTER_ADD: &str = "LOT_AFTER_ADD";

/// An add's lot whose held entry fee the lot journal does not state (the journal does not
/// replay, holds no such lot, or holds other shares than the runner's book): the whole lot's loss
/// at the stop is not stated without it.
pub const DESK_LOT_ENTRY_FEE_UNREAD: &str = "DESK_LOT_ENTRY_FEE_UNREAD";

/// A lot the runner's book does not hold (the runtime's own code for an add to it).
const LOT_UNKNOWN: &str = "LOT_UNKNOWN";

/// A lot without a stop (an `ACCUMULATE` lot — the runtime's hold code).
const NO_STOP_ACCUMULATE: &str = "NO_STOP_ACCUMULATE";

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
    /// How the quantity is asked (`qty_basis`): `Shares` when `qty` is stated, `None` when
    /// neither a quantity nor a basis is (the capacity and the steps are still stated), and on
    /// `RISK_R` (formed in [`read`] on `r_bp`).
    basis: Option<Basis>,
    /// `RISK_R`: the R multiple asked (`r_bp`, 1R = 10 000).
    r_bp: Option<u32>,
    /// The lot (`position_id`, `<account>:<lot>`): a `SELL`'s lot sold (absent = every lot of the
    /// instrument), a `BUY`'s lot added to (the door's `ADD` — its stop is the lot's; absent = a
    /// new entry).
    position_id: Option<String>,
    /// The playbook a person's entry runs (`PB_PULL` · `PB_BRK`; absent or `none` = none).
    playbook: Option<HumanPlaybook>,
    /// The entry's stop line, at the market's scale (a playbook's `X` must be above it); with
    /// stop lines, the lowest of them.
    stop_line: Option<Fixed>,
    /// The ticket's legs (`leg=<price>:<qty>`, 1–5, owner ticket design 2026-10-19), the first
    /// being the order itself (`price`, its shares the `qty`); empty = the one order.
    legs: Vec<lines::Line>,
    /// A new entry's stop lines (`stop=<price>:<qty>`, 1–3), highest first.
    stops: Vec<lines::Line>,
    /// A new entry's take-profit lines (`tp=<price>:<qty>`, 0–3), nearest first.
    tps: Vec<lines::Line>,
    /// A new entry's close-confirmed invalidation line (`invalidation=<price>`).
    invalidation: Option<Fixed>,
}

/// `qty_basis` of a person's order as the window and the door spell it (DESK-1018 §4.1 C1):
/// `SHARES` (or absent) with `qty`, `AMOUNT` with `amount` (the account's currency, at most
/// `amount_scale` places), `CASH_PCT` with `pct_bp` (1–10 000). `RISK_R` is refused here — the
/// order door's rule: it is the preview's basis ([`Query::parse`] reads it before this), and the
/// window sends the shares the preview states. `Ok(None)` = neither a quantity nor a basis.
///
/// # Errors
///
/// The field and why, for the caller's own refusal.
pub fn basis_of(
    qty_basis: Option<&str>,
    qty: Option<Fixed>,
    pct_bp: Option<&str>,
    amount: Option<&str>,
    amount_scale: u8,
) -> Result<Option<Basis>, (&'static str, String)> {
    let stray = |field: &'static str, basis: &str| {
        (field, format!("{field} 는 qty_basis {basis} 에 쓰지 않음"))
    };
    match qty_basis {
        None | Some("SHARES") => {
            if pct_bp.is_some() {
                return Err(stray("pct_bp", "SHARES"));
            }
            if amount.is_some() {
                return Err(stray("amount", "SHARES"));
            }
            Ok(qty.map(|qty| Basis::Shares(qty.raw())))
        }
        Some(basis @ ("AMOUNT" | "CASH_PCT")) => {
            if qty.is_some() {
                return Err((
                    "qty",
                    format!("qty_basis {basis} 의 수량은 서버가 정함 — qty 를 보내지 않음"),
                ));
            }
            if basis == "AMOUNT" {
                if pct_bp.is_some() {
                    return Err(stray("pct_bp", basis));
                }
                let text = amount.ok_or_else(|| {
                    ("amount", "qty_basis AMOUNT 에 amount 가 없음".to_string())
                })?;
                let amount = positive_decimal(text, amount_scale).ok_or_else(|| {
                    let why = format!("amount {text:?} — 0보다 큰 수, 소수 {amount_scale}자리까지");
                    ("amount", why)
                })?;
                Ok(Some(Basis::Amount(amount)))
            } else {
                if amount.is_some() {
                    return Err(stray("amount", basis));
                }
                let text = pct_bp.ok_or_else(|| {
                    ("pct_bp", "qty_basis CASH_PCT 에 pct_bp 가 없음".to_string())
                })?;
                // Digits only (`u32::from_str` takes a `+`), 1–10 000.
                let bp = text
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| text.parse::<u32>().ok())
                    .flatten()
                    .filter(|bp| (1..=10_000).contains(bp))
                    .ok_or_else(|| ("pct_bp", format!("pct_bp {text:?} — 1–10000 정수(bp)")))?;
                Ok(Some(Basis::CashPct(bp)))
            }
        }
        Some(RISK_R) => Err((
            "qty_basis",
            "R 기준 수량(RISK_R)은 주문 미리보기에서만 — 미리보기가 정한 주 수를 SHARES 로 보냄 · 주문은 SHARES · AMOUNT · CASH_PCT"
                .to_string(),
        )),
        Some(other) => Err((
            "qty_basis",
            format!("qty_basis {other:?} 는 SHARES · AMOUNT · CASH_PCT"),
        )),
    }
}

/// A positive decimal of at most `scale` places, never rounded.
fn positive_decimal(text: &str, scale: u8) -> Option<Fixed> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (text.contains('.') && frac.is_empty())
        || frac.len() > usize::from(scale)
    {
        return None;
    }
    let raw: i64 = format!("{whole}{frac:0<width$}", width = usize::from(scale))
        .parse()
        .ok()?;
    (raw > 0).then(|| Fixed::new(raw, scale).ok()).flatten()
}

fn unprocessable(why: impl Into<String>) -> Refused {
    Refused::Invalid("INVALID_FIELD", why.into())
}

/// A positive decimal at most `scale` places, never rounded (the order door's rule).
fn decimal(text: &str, scale: u8, what: &str) -> Result<Fixed, Refused> {
    positive_decimal(text, scale).ok_or_else(|| {
        unprocessable(format!(
            "{what} {text:?} — 0보다 큰 수, 소수 {scale}자리까지"
        ))
    })
}

impl Query {
    /// `account` (required), `side` (`BUY` / `SELL`), `price` (the limit) at the market's scale,
    /// `qty` whole shares or `qty_basis` with its `pct_bp` / `amount` ([`basis_of`]), a lot's
    /// `position_id` (a `SELL`'s, or a `BUY`'s add — no `stop_line`, no `playbook`: the lot's are
    /// the door's) — the rest of the cells need `price`, the fee a quantity too.
    ///
    /// # Errors
    ///
    /// `422` for a missing account, an unknown side, a malformed price or quantity, a basis
    /// without its value, `order_type=MARKET` (`DESK_ORDER_MARKET_REMOVED`).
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
        let mut price = last("price")
            .map(|p| decimal(p, market.price_scale(), "price"))
            .transpose()?;
        let mut qty = last("qty").map(|q| decimal(q, 0, "qty")).transpose()?;
        // Owner ticket design 2026-10-19: the ticket's legs and lines, `<price>:<qty>` repeated.
        let ticket_lines =
            |key: &str, most: usize, what: &str| -> Result<Vec<lines::Line>, Refused> {
                let found: Vec<&str> = pairs
                    .iter()
                    .filter(|(k, _)| k == key)
                    .map(|(_, v)| v.trim())
                    .filter(|v| !v.is_empty())
                    .collect();
                if found.len() > most {
                    return Err(unprocessable(format!("{what}({key}=)는 {most}개까지")));
                }
                found
                    .iter()
                    .map(|text| {
                        let (at, shares) = text.split_once(':').ok_or_else(|| {
                            unprocessable(format!("{key}={text:?} — <가격>:<수량>"))
                        })?;
                        Ok(lines::Line {
                            price: decimal(at.trim(), market.price_scale(), key)?,
                            qty: decimal(shares.trim(), 0, key)?.raw(),
                        })
                    })
                    .collect()
            };
        let legs = ticket_lines("leg", stock_runtime::human::MAX_LEGS, "매수 차수")?;
        let mut stops = ticket_lines("stop", stock_runtime::human::MAX_STOP_LINES, "손절 줄")?;
        let mut tps = ticket_lines("tp", stock_runtime::human::MAX_TP_LINES, "익절 줄")?;
        stops.sort_by_key(|line| std::cmp::Reverse(line.price.raw()));
        tps.sort_by_key(|line| line.price.raw());
        let invalidation = last("invalidation")
            .map(|p| decimal(p, market.price_scale(), "invalidation"))
            .transpose()?;
        if let Some(first) = legs.first() {
            if side == Side::Sell {
                return Err(unprocessable("매수 차수(leg)는 매수에만"));
            }
            if qty.is_some() {
                return Err(unprocessable(
                    "매수 차수(leg)를 보내면 수량은 차수마다 — qty 를 보내지 않음",
                ));
            }
            if price.is_some_and(|price| price != first.price) {
                return Err(unprocessable("price 는 1차 매수(첫 leg)의 가격"));
            }
            price = Some(first.price);
        }
        if legs.is_empty() && (!stops.is_empty() || !tps.is_empty() || invalidation.is_some()) {
            return Err(unprocessable(
                "손절 줄 · 익절 줄 · 무효 줄(stop · tp · invalidation)은 매수 차수(leg)와 함께",
            ));
        }
        match last("order_type") {
            None | Some("LIMIT") => {}
            Some("MARKET") => {
                return Err(Refused::Invalid(
                    DESK_ORDER_MARKET_REMOVED,
                    "시장가 주문은 없음 — 지정가만(매수는 chase_limit 가 예전 시장가의 최대 체결가)"
                        .to_string(),
                ));
            }
            Some(other) => {
                return Err(unprocessable(format!(
                    "order_type {other:?} 는 LIMIT(지정가만)"
                )));
            }
        }
        // RISK_R is the preview's own basis, read before the door's rule (which refuses it).
        let (basis, r_bp) = if last("qty_basis") == Some(RISK_R) {
            (
                None,
                Some(r_bp_of(qty, last("r_bp"), last("pct_bp"), last("amount"))?),
            )
        } else {
            if last("r_bp").is_some() {
                return Err(unprocessable("r_bp 는 qty_basis RISK_R 에만"));
            }
            let basis = basis_of(
                last("qty_basis"),
                qty,
                last("pct_bp"),
                last("amount"),
                market.price_scale(),
            )
            .map_err(|(_, why)| unprocessable(why))?;
            (basis, None)
        };
        let position_id = last("position_id")
            .map(|lot| {
                // A lot id is the planner's (candidate scope, package @ version, `#` account):
                // printable ASCII, no space; the account prefix is what is checked.
                let ok = lot.len() <= 256
                    && lot
                        .strip_prefix(account.as_str())
                        .is_some_and(|rest| rest.len() > 1 && rest.starts_with(':'))
                    && lot.bytes().all(|b| b.is_ascii_graphic());
                if !ok {
                    return Err(unprocessable(
                        "position_id 는 이 계좌의 로트 id(<계좌>:<로트>)",
                    ));
                }
                Ok(lot.to_string())
            })
            .transpose()?;
        let playbook = match last("playbook") {
            None | Some("none") => None,
            Some("PB_PULL") => Some(HumanPlaybook::Pull),
            Some("PB_BRK") => Some(HumanPlaybook::Brk),
            Some(other) => {
                return Err(unprocessable(format!(
                    "playbook {other:?} 는 PB_PULL · PB_BRK · none"
                )));
            }
        };
        let mut stop_line = last("stop_line")
            .map(|p| decimal(p, market.price_scale(), "stop_line"))
            .transpose()?;
        // An add (a BUY on a lot) is the door's ADD: its stop is the lot's, no playbook.
        if side == Side::Buy && position_id.is_some() {
            if !stops.is_empty() || !tps.is_empty() || invalidation.is_some() {
                return Err(unprocessable(
                    "추가 매수의 손절 · 익절 · 무효 줄은 그 로트의 줄 — 로트의 줄 바꾸기로 고침",
                ));
            }
            if stop_line.is_some() {
                return Err(unprocessable(
                    "추가 매수(BUY + position_id)의 손절은 그 로트의 손절 — stop_line 을 보내지 않음",
                ));
            }
            if playbook.is_some() {
                return Err(unprocessable(
                    "플레이북은 신규 진입에만 — 추가 매수(BUY + position_id)는 그 로트의 관리",
                ));
            }
        }
        if let Some(lowest) = stops.last() {
            if stop_line.is_some() {
                return Err(unprocessable(
                    "손절은 한 줄(stop_line) 또는 여러 줄(stop) — 함께 보내지 않음",
                ));
            }
            stop_line = Some(lowest.price);
        }
        // A ticket's first leg is the order: its shares when no basis sizes them.
        let mut basis = basis;
        if let Some(first) = legs.first()
            && basis.is_none()
            && r_bp.is_none()
        {
            basis = Some(Basis::Shares(first.qty));
            qty = Some(
                Fixed::new(first.qty, 0)
                    .map_err(|error| unprocessable(format!("leg 수량 — {error}")))?,
            );
        }
        Ok(Query {
            account,
            side,
            price,
            qty,
            basis,
            r_bp,
            position_id,
            playbook,
            stop_line,
            legs,
            stops,
            tps,
            invalidation,
        })
    }
}

/// `RISK_R`'s `r_bp` (digits only, 1–[`R_BP_MAX`]); the server sizes the shares, so no `qty`,
/// and no other basis's value beside it.
fn r_bp_of(
    qty: Option<Fixed>,
    r_bp: Option<&str>,
    pct_bp: Option<&str>,
    amount: Option<&str>,
) -> Result<u32, Refused> {
    if qty.is_some() {
        return Err(unprocessable(
            "qty_basis RISK_R 의 수량은 서버가 정함 — qty 를 보내지 않음",
        ));
    }
    if pct_bp.is_some() {
        return Err(unprocessable("pct_bp 는 qty_basis RISK_R 에 쓰지 않음"));
    }
    if amount.is_some() {
        return Err(unprocessable("amount 는 qty_basis RISK_R 에 쓰지 않음"));
    }
    let text =
        r_bp.ok_or_else(|| unprocessable("qty_basis RISK_R 에 r_bp 가 없음(R 배수, 1R = 10000)"))?;
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse::<u32>().ok())
        .flatten()
        .filter(|bp| (1..=R_BP_MAX).contains(bp))
        .ok_or_else(|| unprocessable(format!("r_bp {text:?} — 1–{R_BP_MAX} 정수(1R = 10000)")))
}

/// The tick cell at `price` (module doc): its grid size, whether it sits on the grid, the grid
/// points it rounds to (`down` · `up`) and the neighbours a step moves to (`prev` · `next`: the
/// nearest grid points strictly below and above it, each found in its own band — one unit at the
/// price's scale past it, rounded onto the grid there — so a step crosses a tick boundary
/// exactly: ₩50,000 → 49,950 · 50,100, $1.0000 → 0.9999 · 1.0100).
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
        // The grid point on the far side of one unit past the price, in that unit's own band.
        let step = |raw: i64, mode: RoundMode| -> Result<Option<Fixed>, String> {
            if raw <= 0 {
                return Ok(None);
            }
            let at = Fixed::new(raw, price.scale()).map_err(|e| e.to_string())?;
            stock_data::tick::round_to_market_tick(market, at, mode)
                .map(|found| Some(found).filter(|found| found.raw() > 0))
                .map_err(|e| e.to_string())
        };
        let prev = step(price.raw() - 1, RoundMode::Down)?;
        let next = step(
            price
                .raw()
                .checked_add(1)
                .ok_or_else(|| "가격 범위 밖".to_string())?,
            RoundMode::Up,
        )?;
        let mut cell = json!({
            "size": fixed(size),
            "aligned": aligned,
            "down": fixed(down),
            "up": fixed(up),
            "prev": prev.map(fixed),
            "next": next.map(fixed),
        });
        blank::reason_nulls(&mut cell, |_| {
            blank::not_applicable("이 가격 아래에는 호가 단위가 없음 — 가장 낮은 호가")
        });
        Ok(cell)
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

/// The KR band cell (module doc): `Ok((cell, the upper limit))` or the runner's cause code with
/// why.
fn band(
    store: &Store,
    inst: &Instrument,
    market: MarketId,
    now_ns: i64,
) -> Result<(Value, Fixed, Fixed), (&'static str, String)> {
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
    Ok((
        json!({
            "lower": fixed(lower),
            "upper": fixed(upper),
            "reference": fixed(reference),
            "reference_close": fixed(prior_close),
            "reference_date": previous.to_string(),
            "ex_day_actions": actions.len(),
        }),
        upper,
        lower,
    ))
}

/// `door` (module doc): the order door's verdict on a `BUY` at `price`, by the runner's own rules.
fn door_cell(
    state_dir: Option<&Path>,
    account: &str,
    instruments: &[String],
    side: Side,
    price: Option<Fixed>,
    band: Option<(Fixed, Fixed)>,
) -> Result<Value, Value> {
    if side == Side::Sell {
        return Err(blank::not_applicable(
            "매도는 위험을 줄임 — 매도가 만나는 것(걸린 매도 · 보유 수량)은 매도 자리 칸",
        ));
    }
    let Some(price) = price else {
        return Err(blank::not_applicable(
            "지정가를 적으면 문 규칙으로 미리 판정",
        ));
    };
    let verdict = |code: &str, text: String, detail: String| json!({"verdict": "REFUSED", "code": code, "text": text, "detail": detail});
    // Preflight's check 10, stated before the order is issued (`limit_in_band`).
    if let Err(refusal) = crate::composition::human::limit_in_band(
        price,
        band.map(|(upper, lower)| stock_execution::preflight::PriceBand { lower, upper }),
    ) {
        let code = refusal_cause(&refusal);
        let text = match code.as_str() {
            "LIMIT_ABOVE_UPPER_LIMIT" => "지정가가 오늘 상한가 위 — 러너가 거부",
            "LIMIT_BELOW_LOWER_LIMIT" => "지정가가 오늘 하한가 아래 — 러너가 거부",
            _ => "지정가를 오늘 가격 제한폭에 견주지 못함 — 러너가 거부",
        };
        return Ok(verdict(&code, text.to_string(), refusal.cause));
    }
    let Some(dir) = state_dir else {
        return Err(cause_blank(
            "LIVE_NO_STATE_DIR",
            "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 보유 로트를 견줄 장부 없음",
        ));
    };
    let unread = |why: String| cause_blank("RUNTIME_UNREADABLE", why);
    let (db, conn) = runtime_read::open_checked(
        dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let Some(conn) = conn else {
        return Err(unread(format!(
            "러너 장부(runtime.sqlite)를 읽지 못함 — {}",
            db.reason.as_deref().unwrap_or("열지 못함")
        )));
    };
    let mut defects = Vec::new();
    let mut held = Vec::new();
    for id in instruments {
        held.extend(
            runtime_read::position_rows(
                &conn,
                &format!(
                    "SELECT {} FROM position_state WHERE account_id = ?1 AND instrument_id = ?2 AND json_extract(state_json, '$.phase') IS NOT 'CLOSED'",
                    runtime_read::POSITION_COLUMNS
                ),
                &[&account as &dyn rusqlite::ToSql, id],
                &mut defects,
            )
            .map_err(|error| unread(format!("러너 로트(position_state)를 읽지 못함 — {error}")))?,
        );
    }
    if let Some(defect) = defects.first() {
        return Err(unread(format!(
            "러너 로트 {} 를 읽지 못함 — {}",
            defect.key, defect.reason
        )));
    }
    let refusal = crate::composition::manage::pair_buy_refusal_of_rows(
        held.iter().map(|p| {
            (
                p.position_id.as_str(),
                p.account_id.as_str(),
                p.lot_id.as_str(),
                &p.state,
                &p.sidecar,
            )
        }),
        price,
    )
    .map_err(|why| unread(format!("러너 관리 기록을 읽지 못함 — {why}")))?;
    Ok(match refusal {
        None => json!({
            "verdict": "ALLOWED",
            "code": null,
            "code_blank_reason": blank::not_applicable("거부 없음"),
            "text": "러너의 문 규칙(보유 로트의 손절 · 나가는 중 · 보호 차례, 가격 제한폭)에 걸리지 않음 — 받는 순간 러너가 다시 판정",
            "detail": null,
            "detail_blank_reason": blank::not_applicable("거부 없음"),
        }),
        Some((code, detail)) => {
            let text = match code {
                "PROTECTION_DUE" => {
                    "보유 로트의 손절이 깨져 보호 매도가 걸릴 차례 — 그 옆에서는 사지 않음(러너가 거부)"
                }
                "LOT_EXITING" => "보유 로트가 나가는 중 — 그 옆에서는 사지 않음(러너가 거부)",
                _ => {
                    "지정가가 보유 로트의 손절(무효화선) 이하 — 무효화선 아래로는 더 사지 않음(러너가 거부)"
                }
            };
            verdict(code, text.to_string(), detail)
        }
    })
}

/// The Korean sentence of a ticket's refusal `code` (the door cell's `text`).
fn ticket_refusal_text(code: &str) -> &'static str {
    match code {
        "EXEC_LEGS_NOT_DESCENDING" => "매수 차수 가격이 위에서 아래로 내려가지 않음 — 러너가 거부",
        "EXEC_LINE_QTY_MISMATCH" => "손절 줄 수량의 합이 매수 차수 수량의 합과 다름 — 러너가 거부",
        "EXEC_TP_QTY_OVER" => "익절 줄 수량의 합이 매수 차수 수량의 합보다 큼 — 러너가 거부",
        "BELOW_INVALIDATION" => "매수 차수가 가장 높은 손절 줄 이하 — 러너가 거부",
        "EXEC_INVALIDATION_OUT_OF_RANGE" => {
            "무효 줄이 1차 매수가 아래 · 가장 낮은 손절 줄 위가 아님 — 러너가 거부"
        }
        "EXEC_PLAYBOOK_ONE_STOP_LINE" => "플레이북 로트는 손절 줄 하나 — 러너가 거부",
        "EXEC_LINE_OFF_TICK" => "줄 가격이 호가 단위에 맞지 않음 — 러너가 거부",
        "TP_NOT_ABOVE_ENTRY" => "익절 줄이 1차 매수가 위가 아님 — 러너가 거부",
        "LIMIT_ABOVE_UPPER_LIMIT" => "매수 차수가 오늘 상한가 위 — 러너가 거부",
        "LIMIT_BELOW_LOWER_LIMIT" => "매수 차수가 오늘 하한가 아래 — 러너가 거부",
        _ => "주문표의 줄이 러너 규칙에 맞지 않음 — 러너가 거부",
    }
}

/// A runtime refusal sentence's registered code (`<CODE>: …`), else the desk's own.
fn ticket_code(why: &str) -> String {
    why.split_once(':')
        .map(|(code, _)| code.trim())
        .filter(|code| {
            !code.is_empty()
                && code
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
        .unwrap_or(crate::surface_http::command::DESK_TICKET_LINES_INVALID)
        .to_string()
}

/// Ticket lines as the runtime's ([`stock_runtime::human::HumanLine`]); `None` = a line's shares
/// that are not whole shares.
fn to_human(all: &[lines::Line]) -> Option<Vec<stock_runtime::human::HumanLine>> {
    all.iter()
        .map(|line| {
            Some(stock_runtime::human::HumanLine {
                price: line.price,
                qty: Fixed::new(line.qty, 0).ok()?,
            })
        })
        .collect()
}

/// `door` over the whole ticket (module doc): the order's own verdict first, then — a ticket
/// stated — the runtime's verdict on a new entry's lines, every line on the tick grid, every leg
/// in today's band, and the held lots' rules at the lowest leg.
fn ticket_door(
    door: Result<Value, Value>,
    q: &Query,
    market: MarketId,
    (state_dir, instruments): (Option<&Path>, &[String]),
    band: Option<(Fixed, Fixed)>,
) -> Result<Value, Value> {
    let door = door?;
    let simple =
        q.legs.len() < 2 && q.stops.len() < 2 && q.tps.is_empty() && q.invalidation.is_none();
    if simple || door["verdict"] != "ALLOWED" {
        return Ok(door);
    }
    let refused = |code: String, detail: String| {
        Ok(json!({
            "verdict": "REFUSED",
            "code": code,
            "text": ticket_refusal_text(&code),
            "detail": detail,
            "judged": "TICKET",
        }))
    };
    let (Some(first), Some(later)) = (q.legs.first(), q.legs.get(1..).and_then(to_human)) else {
        return Ok(door);
    };
    if q.position_id.is_none() {
        let (Some(stops), Some(tps), Some(quantity)) = (
            to_human(&q.stops),
            to_human(&q.tps),
            Fixed::new(first.qty, 0).ok(),
        ) else {
            return refused(
                crate::surface_http::command::DESK_TICKET_LINES_INVALID.to_string(),
                "a line's shares do not read as whole shares".to_string(),
            );
        };
        let stops = if stops.is_empty() {
            // The one stop line of every share (`stop_line`).
            let total = q.legs.iter().map(|leg| leg.qty).sum::<i64>();
            match (q.stop_line, Fixed::new(total, 0)) {
                (Some(line), Ok(qty)) => vec![stock_runtime::human::HumanLine { price: line, qty }],
                _ => Vec::new(),
            }
        } else {
            stops
        };
        if let Err(why) = stock_runtime::human::ticket_verdict(
            first.price,
            quantity,
            &later,
            stops,
            tps,
            q.invalidation,
            q.playbook.is_some(),
        ) {
            return refused(ticket_code(why), why.to_string());
        }
    } else {
        let mut above = first.price;
        for leg in &q.legs[1..] {
            if leg.price.raw() >= above.raw() {
                return refused(
                    "EXEC_LEGS_NOT_DESCENDING".to_string(),
                    format!(
                        "the leg {} is not below the leg before it",
                        fixed(leg.price)
                    ),
                );
            }
            above = leg.price;
        }
    }
    let priced = q
        .legs
        .iter()
        .chain(&q.stops)
        .chain(&q.tps)
        .map(|line| line.price)
        .chain(q.invalidation);
    for price in priced {
        if !stock_data::tick::is_tick_aligned(market, price).unwrap_or(false) {
            return refused(
                "EXEC_LINE_OFF_TICK".to_string(),
                format!("{} is off the {} tick grid", fixed(price), market.code()),
            );
        }
    }
    for leg in &q.legs[1..] {
        if let Err(refusal) = crate::composition::human::limit_in_band(
            leg.price,
            band.map(|(upper, lower)| stock_execution::preflight::PriceBand { lower, upper }),
        ) {
            return refused(refusal_cause(&refusal), refusal.cause);
        }
    }
    let lowest = q.legs.last().map_or(first.price, |leg| leg.price);
    let held = door_cell(
        state_dir,
        &q.account,
        instruments,
        Side::Buy,
        Some(lowest),
        band,
    )?;
    if held["verdict"] != "ALLOWED" {
        let mut held = held;
        held["judged"] = json!("TICKET");
        return Ok(held);
    }
    let mut door = door;
    door["judged"] = json!("TICKET");
    Ok(door)
}

/// An add's lot as its draft starts from (module doc, `risk.lines`): its basis, its stop lines in
/// force, its take-profit lines — or why none.
fn lot_view(book: &LotBook) -> Result<(lines::Basis, Vec<lines::Line>, Vec<lines::Line>), Refusal> {
    let (state, memory) = book.lines.as_ref().map_err(|why| {
        (
            "RUNTIME_UNREADABLE",
            format!("러너 관리 기록(sidecar_json)을 읽지 못함 — {why}"),
        )
    })?;
    let (held, stops, tps) = lines::lot_base(memory, state, book.held_entry_fee.clone());
    if stops.is_empty() {
        return Err((
            NO_STOP_ACCUMULATE,
            "로트에 손절 줄이 없음(축적 보유분) — 줄마다 손익이 없음".to_string(),
        ));
    }
    Ok((held, stops, tps))
}

/// A `SELL`'s cause for the ticket's cells.
fn sell_lines() -> Refusal {
    (
        sizing::DESK_RISK_R_BUY_ONLY,
        "줄마다 손익과 R 수량은 매수(신규 진입 · 추가 매수)의 것 — 매도는 매도 자리 칸".to_string(),
    )
}

/// The buy draft `risk.lines` reads (module doc): the ticket's legs — or the one order of the
/// limit × its shares — over its stop and take-profit lines: a new entry's own (`stop`, else
/// `stop_line` for every share), an add's lot's in force with the new shares on the lowest.
fn draft_of<'a>(
    q: &Query,
    lot: Option<&Result<LotBook, Refusal>>,
    qty_now: Option<i64>,
    market: MarketId,
    fee: Option<sizing::FeeOf<'a>>,
    unit: &'a lines::Unit,
) -> Result<lines::DraftIn<'a>, Refusal> {
    if q.side == Side::Sell {
        return Err(sell_lines());
    }
    let price = q.price.ok_or_else(|| {
        (
            sizing::PRICE_REQUIRED,
            "지정가를 적으면 줄마다 손익을 셈".to_string(),
        )
    })?;
    let legs = if q.legs.is_empty() {
        let qty = qty_now.filter(|qty| *qty > 0).ok_or_else(|| {
            (
                sizing::QTY_ZERO_AT_BASIS,
                "수량을 적거나 수량 기준(금액 · 비율 · R)이 주 수를 정하면 줄마다 손익을 셈"
                    .to_string(),
            )
        })?;
        vec![lines::Line { price, qty }]
    } else {
        q.legs.clone()
    };
    match lot {
        None => {
            let stops = if q.stops.is_empty() {
                let line = q.stop_line.ok_or_else(|| {
                    (
                        sizing::NO_STOP_LINE,
                        "손절선(stop_line · stop)을 적으면 줄마다 손익을 셈".to_string(),
                    )
                })?;
                vec![lines::Line {
                    price: line,
                    qty: lines::shares(&legs),
                }]
            } else {
                q.stops.clone()
            };
            Ok(lines::DraftIn {
                market,
                held: lines::Basis::draft(Vec::new())?,
                legs,
                stops,
                tps: q.tps.clone(),
                fee,
                unit,
            })
        }
        Some(Err(refusal)) => Err(refusal.clone()),
        Some(Ok(book)) => {
            let (held, mut stops, tps) = lot_view(book)?;
            if let Some(lowest) = stops.last_mut() {
                lowest.qty += lines::shares(&legs);
            }
            Ok(lines::DraftIn {
                market,
                held,
                legs,
                stops,
                tps,
                fee,
                unit,
            })
        }
    }
}

/// What `sizing.qty_at_r` sizes (module doc): the ticket's legs as weights — the one order's
/// limit as one — over its stop lines as weights (an entry's `stop`, else `stop_line`), or an
/// add's lot's lines in force its new shares join on the lowest (`true`, with their shares).
fn r_draft_of<'a>(
    q: &Query,
    lot: Option<&Result<LotBook, Refusal>>,
    market: MarketId,
    fee: Option<sizing::FeeOf<'a>>,
    unit: &'a lines::Unit,
) -> Result<(lines::DraftIn<'a>, bool, i64), Refusal> {
    if q.side == Side::Sell {
        return Err(sell_lines());
    }
    let price = q.price.ok_or_else(|| {
        (
            sizing::PRICE_REQUIRED,
            "지정가를 적으면 R 수량을 셈".to_string(),
        )
    })?;
    let legs = if q.legs.is_empty() {
        vec![lines::Line { price, qty: 1 }]
    } else {
        q.legs.clone()
    };
    match lot {
        None => {
            let stops = if q.stops.is_empty() {
                let line = q.stop_line.ok_or_else(|| {
                    (
                        sizing::NO_STOP_LINE,
                        "손절선(stop_line · stop)을 적으면 R 수량을 셈".to_string(),
                    )
                })?;
                vec![lines::Line {
                    price: line,
                    qty: 1,
                }]
            } else {
                q.stops.clone()
            };
            let draft = lines::DraftIn {
                market,
                held: lines::Basis::draft(Vec::new())?,
                legs,
                stops,
                tps: Vec::new(),
                fee,
                unit,
            };
            Ok((draft, false, 0))
        }
        Some(Err(refusal)) => Err(refusal.clone()),
        Some(Ok(book)) => {
            let (held, stops, _) = lot_view(book)?;
            let held_lines = lines::shares(&stops);
            let draft = lines::DraftIn {
                market,
                held,
                legs,
                stops,
                tps: Vec::new(),
                fee,
                unit,
            };
            Ok((draft, true, held_lines))
        }
    }
}

/// The account's lane, from the deployment's shadow config: a declared paper (KIS 모의투자) or
/// live (Toss) account — there is no Shadow account (정민님 2026-10-21).
fn lane_of(shadow: &crate::shadow_config::ShadowConfig, account: &str) -> Option<&'static str> {
    if shadow
        .paper_venues()
        .iter()
        .any(|p| p.account_id == account)
    {
        Some("PAPER")
    } else if shadow.live_venues().iter().any(|l| l.account_id == account) {
        Some("LIVE")
    } else {
        None
    }
}

/// The paper / live account's broker cash, as its execd's status file restates it.
fn broker_cash(
    config: &crate::surface_http::runtime::RuntimeConfig,
    lane: &str,
    account: &str,
    currency: &str,
    now_ns: i64,
) -> (Value, Value, Option<SourceFile>) {
    let (cash, why, file, _) = broker_cash_balance(config, lane, account, currency, now_ns);
    (cash, why, file)
}

/// [`broker_cash`] and the balance answer it came with (`broker_cash.balance` of the account's
/// entry, as execd wrote it: the holdings, their instant and TR), when the entry has one.
fn broker_cash_balance(
    config: &crate::surface_http::runtime::RuntimeConfig,
    lane: &str,
    account: &str,
    currency: &str,
    now_ns: i64,
) -> (Value, Value, Option<SourceFile>, Option<Value>) {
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
        other => {
            return (
                Value::Null,
                blank::unjudgeable(
                    format!("주문 계좌 갈래 {other} 는 모의 · 실거래가 아님 — 증권사 현금 없음"),
                    "배포 설정 주문 계좌",
                    "갈래 밖",
                ),
                None,
                None,
            );
        }
    };
    let Some(state_dir) = config.state_dirs.first() else {
        return (
            Value::Null,
            blank::unjudgeable(
                "러너 상태 폴더 미지정",
                "stock-surface serve --runtime-state",
                "없음",
            ),
            None,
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
            let balance = entry
                .and_then(|e| e.get("broker_cash"))
                .and_then(|c| c.get("balance"))
                .filter(|b| b.is_object())
                .cloned();
            let why = why.map_or(Value::Null, |w| blank::unjudgeable(w, name, "현금 없음"));
            (cash, why, Some(file(SourceStatus::Ok, None)), balance)
        }
        StatusFile::Missing => {
            let why = "집행 상태 파일 없음 — 집행 미기동".to_string();
            (
                Value::Null,
                blank::unjudgeable(why.clone(), name, "파일 없음"),
                Some(file(SourceStatus::Missing, Some(why))),
                None,
            )
        }
        StatusFile::Unreadable(why) => (
            Value::Null,
            blank::error("집행 상태 파일을 읽지 못함", name, &why, None),
            Some(file(SourceStatus::Unreadable, Some(why))),
            None,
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
            blank::not_applicable("토스 실거래 계좌만 — 모의는 KIS 모의 서버의 규칙"),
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

/// One `HUMAN_MANUAL` package reader for the process ([`ActiveHumanPackage`]: the active package
/// compiled once, again only when it changes — de U5a, never one per request). The chase cap and
/// the 1R both read through it (lead T2.6 follow-up decision ③).
fn human_package() -> &'static Mutex<ActiveHumanPackage> {
    static PACKAGE: OnceLock<Mutex<ActiveHumanPackage>> = OnceLock::new();
    PACKAGE.get_or_init(|| Mutex::new(ActiveHumanPackage::default()))
}

/// The active `HUMAN_MANUAL` package's IR as `conn`'s registry states it ([`human_package`]).
fn human_ir(conn: &Connection, now_ns: i64) -> Result<Arc<NormalizedStrategyIr>, HumanRefusal> {
    human_package()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .read(conn, now_ns)
}

/// The registered cause a [`HumanRefusal`] carries (`HUMAN_PACKAGE_NOT_ACTIVE`,
/// `REGISTRY_UNREADABLE`, …): its cause's code, before any `: detail`.
fn refusal_cause(refusal: &HumanRefusal) -> String {
    refusal
        .cause
        .split(':')
        .next()
        .unwrap_or(refusal.code)
        .trim()
        .to_string()
}

/// A package read's refusal as the 1R's cause: no active package, or a registry or package that
/// does not read.
fn package_refusal(refusal: &HumanRefusal) -> Refusal {
    if refusal_cause(refusal) == HUMAN_PACKAGE_NOT_ACTIVE {
        (
            HUMAN_PACKAGE_NOT_ACTIVE,
            "사람 주문 패키지가 활성 상태가 아님 — 그 1R 비율을 정할 수 없음".to_string(),
        )
    } else {
        (
            "REGISTRY_UNREADABLE",
            format!("러너 레지스트리의 사람 주문 패키지를 읽지 못함 — {refusal}"),
        )
    }
}

/// The broker's NAV of `account` (module doc): the 총평가금액 of the balance answer the
/// account's execd last published (`broker_cash.total_eval`, [`broker_cash`]), and whether
/// execd's use rule passes now — [`sizing::NAV_UNKNOWN`] when none reads.
fn broker_nav(
    config: &crate::surface_http::runtime::RuntimeConfig,
    lane: &str,
    account: &str,
    currency: &str,
    now_ns: i64,
) -> Result<AccountNav, Refusal> {
    let (cell, why, _, balance) = broker_cash_balance(config, lane, account, currency, now_ns);
    let text = |reason: &Value| {
        reason["text"]
            .as_str()
            .or_else(|| reason.as_str())
            .unwrap_or("집행 상태 파일에 브로커 잔고 없음")
            .to_string()
    };
    if !cell.is_object() {
        return Err((
            sizing::NAV_UNKNOWN,
            format!("증권사 총평가금액 없음 — {}", text(&why)),
        ));
    }
    let amount = cell["total_eval"]
        .as_str()
        .and_then(capacity::decimal)
        .filter(|value| value.raw() > 0)
        .ok_or_else(|| {
            (
                sizing::NAV_UNKNOWN,
                format!(
                    "증권사 총평가금액 없음 — {}",
                    text(&cell["total_eval_blank_reason"])
                ),
            )
        })?;
    let as_of = cell["total_eval_as_of"].as_str().map(str::to_owned);
    let age_ns = as_of
        .as_deref()
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .and_then(|at| at.timestamp_nanos_opt())
        .map(|at| now_ns.saturating_sub(at));
    let stale_why = (cell["usable_now"].as_bool() != Some(true)).then(|| {
        cell["blank_reason"]
            .as_str()
            .unwrap_or("execd 의 사용 규칙(품질 · 사용 기한)을 통과하지 못함")
            .to_string()
    });
    Ok(AccountNav {
        amount,
        as_of,
        source_tr: cell["total_eval_source_tr"].as_str().map(str::to_owned),
        age_ns,
        stale: stale_why.is_some(),
        stale_why,
        balance,
    })
}

/// The account's 1R (module doc) — the `risk` block's and `RISK_R`'s: the active `HUMAN_MANUAL`
/// package's rate from the runner's own function, times the broker's NAV of the account.
fn risk_unit_of(
    store: &Store,
    lane: &str,
    account: &str,
    market: MarketId,
    currency: &'static str,
    now_ns: i64,
) -> Result<RiskUnit, Refusal> {
    let Some(state_dir) = store.runtime_config().state_dirs.first() else {
        return Err((
            sizing::NAV_UNKNOWN,
            "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 계좌 NAV 와 사람 주문 패키지를 찾을 곳 없음"
                .to_string(),
        ));
    };
    let (db, conn) = runtime_read::open_checked(
        state_dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let Some(conn) = conn else {
        return Err((
            "RUNTIME_UNREADABLE",
            format!(
                "러너 기록(runtime.sqlite)을 읽지 못함 — {}",
                db.reason.as_deref().unwrap_or("열지 못함")
            ),
        ));
    };
    let ir = human_ir(&conn, now_ns).map_err(|refusal| package_refusal(&refusal))?;
    let nav = broker_nav(store.runtime_config(), lane, account, currency, now_ns)?;
    risk_unit_from(&ir, nav, market, currency)
}

/// A package without a 1R rate here, as `RISK_R`'s cause: `UNSUPPORTED_RISK_BUDGET`, the planner's
/// own refusal, naming the policies the runner knows.
fn rate_refusal(gap: RiskRateGap) -> Refusal {
    let known = symbol_plan::known_risk_policies().join(" · ");
    let why = match gap {
        RiskRateGap::NotRiskBased(kind) => {
            format!("사람 주문 패키지의 자본 정책이 위험 기준이 아님({kind}) — 1R 없음")
        }
        RiskRateGap::Unsupported(id) | RiskRateGap::PairUnknown(id) => format!(
            "사람 주문 패키지의 위험 예산 정책 {id} 는 러너 예산표에 없음(아는 정책 {known}) — 계획기도 거부"
        ),
    };
    ("UNSUPPORTED_RISK_BUDGET", why)
}

/// 1R of `nav` on `ir`'s rate ([`symbol_plan::risk_rate`] — `plan::risk_rate_ppm`; a person's lot
/// is no setup pair, so no scope): the base at grade B, no grade step, no sector role.
fn risk_unit_from(
    ir: &NormalizedStrategyIr,
    nav: AccountNav,
    market: MarketId,
    currency: &'static str,
) -> Result<RiskUnit, Refusal> {
    let rate = symbol_plan::risk_rate(ir, None, market).map_err(rate_refusal)?;
    let amount =
        sizing::risk_unit(nav.amount, rate.ppm).map_err(|why| (sizing::NAV_UNKNOWN, why))?;
    if amount.raw() <= 0 {
        return Err((
            sizing::NAV_UNKNOWN,
            "NAV × 1R 비율이 0 이하 — R 로 수량을 정하지 않음".to_string(),
        ));
    }
    Ok(RiskUnit {
        amount,
        package: format!("{}@{}", ir.identity.strategy_id, ir.identity.version),
        rate,
        nav,
        currency,
    })
}

/// A blank of a cell stated with its registered cause.
fn cause_blank(cause: &str, text: impl Into<String>) -> Value {
    json!({"code": "UNJUDGEABLE", "cause": cause, "text": text.into()})
}

/// A best quote of one side as the preview uses it (`chase_limit`, `deviation`): the price and
/// its instant, held to the deployment's quote tolerance as the runner's gates hold theirs —
/// `Err((cause, why))`. `what` = the side in the window's words (`매도 1호가` · `매수 1호가`).
pub(crate) fn reservation(
    quote: Option<(Fixed, i64)>,
    now_ns: i64,
    max_age_ns: i64,
    what: &str,
) -> Result<(Fixed, i64), (&'static str, String)> {
    let Some((price, at)) = quote else {
        return Err((
            QUOTE_ABSENT,
            format!("{what} 없음 — 수집기 실시간 호가에 이 종목이 없음(종목을 연 동안 받는다)"),
        ));
    };
    if at > now_ns {
        return Err((
            QUOTE_UNUSABLE,
            format!("{what}의 시각이 지금보다 뒤 — 시각이 맞지 않는 호가는 쓰지 않음"),
        ));
    }
    let age = now_ns - at;
    if age > max_age_ns {
        return Err((
            QUOTE_UNUSABLE,
            format!(
                "{what}가 {}초 전 값 — 러너는 {}초 넘은 호가로 주문하지 않음",
                age / 1_000_000_000,
                max_age_ns / 1_000_000_000
            ),
        ));
    }
    Ok((price, at))
}

/// The collector's best bid and ask of an instrument, each with the quote's instant (its own
/// time, else the book's receipt); a side the cache does not hold is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BestQuote {
    pub(crate) bid: Option<(Fixed, i64)>,
    pub(crate) ask: Option<(Fixed, i64)>,
}

/// One side of a [`BestQuote`] (the filling side's price and size).
type QuoteSide = fn(&BestQuote) -> Option<(Fixed, i64)>;

/// [`BestQuote`] of the instrument from the collector's cache (`live_view.v2.sqlite`).
pub(crate) fn collector_quote(
    state_dir: &Path,
    market: MarketId,
    symbol: &str,
) -> Result<BestQuote, String> {
    let Some(reader) =
        stock_stream::live::LiveReader::open(state_dir).map_err(|error| error.to_string())?
    else {
        return Ok(BestQuote::default());
    };
    let Some(stored) = reader
        .quote(market, symbol)
        .map_err(|error| error.to_string())?
    else {
        return Ok(BestQuote::default());
    };
    let q = &stored.quote;
    let Some(at) = q.facts.quoted_at_ns.or(q.book_received_ns) else {
        return Ok(BestQuote::default());
    };
    let side = |raw: Option<i64>| -> Result<Option<(Fixed, i64)>, String> {
        raw.map(|raw| {
            Fixed::new(raw, q.price_scale)
                .map(|price| (price, at))
                .map_err(|error| error.to_string())
        })
        .transpose()
    };
    Ok(BestQuote {
        bid: side(q.facts.bid)?,
        ask: side(q.facts.ask)?,
    })
}

/// The `chase_limit` cell (module doc): `(cell, blank reason)` from the best ask as
/// [`reservation`] held it; `upper` = the session's upper limit when the band is known (KR).
fn chase_limit_cell(
    store: &Store,
    market: MarketId,
    ask: Result<(Fixed, i64), Value>,
    upper: Option<Fixed>,
    now_ns: i64,
) -> (Value, Value) {
    match ask.and_then(|ask| chase_limit_of(store, market, ask, upper, now_ns)) {
        Ok(cell) => (cell, Value::Null),
        Err(why) => (Value::Null, why),
    }
}

/// [`chase_limit_cell`]'s work over a held best ask: the cell or the blank reason.
fn chase_limit_of(
    store: &Store,
    market: MarketId,
    (ask, at): (Fixed, i64),
    upper: Option<Fixed>,
    now_ns: i64,
) -> Result<Value, Value> {
    let Some(state_dir) = store.runtime_config().state_dirs.first() else {
        return Err(cause_blank(
            "LIVE_NO_STATE_DIR",
            "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 사람 주문 패키지를 찾을 곳 없음",
        ));
    };
    let (db, conn) = runtime_read::open_checked(
        state_dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let Some(conn) = conn else {
        return Err(cause_blank(
            "REGISTRY_UNREADABLE",
            format!(
                "러너 레지스트리(runtime.sqlite)를 읽지 못함 — {}",
                db.reason.as_deref().unwrap_or("열지 못함")
            ),
        ));
    };
    let cap = human_ir(&conn, now_ns).and_then(|ir| chase_cap_ppm(&ir));
    let refused = |refusal: HumanRefusal| {
        let cause = refusal_cause(&refusal);
        let text = if cause == HUMAN_PACKAGE_NOT_ACTIVE {
            "사람 주문 패키지가 활성 상태가 아님 — 추격 상한 가격을 정할 수 없음".to_string()
        } else if cause == "ASK_ABOVE_UPPER_LIMIT" {
            "매도 1호가가 오늘 상한가 위 — 이 가격으로는 살 수 없음".to_string()
        } else {
            format!("추격 상한 가격을 정할 수 없음 — {refusal}")
        };
        cause_blank(&cause, text)
    };
    let cap_ppm = cap.map_err(refused)?;
    let price = market_ceiling_under(market, ask, cap_ppm, upper).map_err(refused)?;
    Ok(json!({
        "price": fixed(price),
        // The session's upper limit it stops at (KR, band known), and whether it stopped there.
        "upper_limit": upper.map(fixed),
        "at_upper": upper.is_some_and(|u| u.normalize_to(price.scale()).is_ok_and(|u| u == price)),
        "cap_ppm": cap_ppm,
        "cap_pct": f64::from(cap_ppm) / 10_000.0,
        "package": HUMAN_MANUAL,
        "estimate": true,
        "basis": {
            "kind": "BEST_ASK",
            "ask": fixed(ask),
            "observed_at": rfc3339_micros(at.div_euclid(1_000)),
            "source": "수집기 실시간 호가의 매도 1호가 × (1 + 사람 주문 패키지 추격 상한), 호가 단위로 내림 — 보낼 지정가로 고를 수 있는 값이고, 보낸 지정가는 그대로 나간다(러너가 다시 정하지 않음)",
        },
    }))
}

/// Whether `x` is below `entry`, compared at the finer of their scales (`None` when they share
/// none).
fn below(x: Fixed, entry: Fixed) -> Option<bool> {
    let scale = x.scale().max(entry.scale());
    Some(x.normalize_to(scale).ok()?.raw() < entry.normalize_to(scale).ok()?.raw())
}

/// The playbook cell (module doc, `playbook_zone`): `(cell, blank reason)`. `entry` = the limit
/// and which (`LIMIT`).
fn playbook_cell(
    store: &Store,
    instrument: &str,
    playbook: HumanPlaybook,
    stop_line: Option<Fixed>,
    entry: Option<(Fixed, &'static str)>,
) -> (Value, Value) {
    let Some(stop_line) = stop_line else {
        return (
            Value::Null,
            blank::not_applicable(
                "손절선을 적으면 플레이북 무효선 X 를 미리 봄 — X 는 손절선보다 위여야 함",
            ),
        );
    };
    let Some(state_dir) = store.runtime_config().state_dirs.first() else {
        return (
            Value::Null,
            cause_blank(
                "LIVE_NO_STATE_DIR",
                "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 러너의 합류 띠를 찾을 곳 없음",
            ),
        );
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
                "RUNTIME_UNREADABLE",
                format!(
                    "러너 기록(runtime.sqlite)을 읽지 못함 — {}",
                    db.reason.as_deref().unwrap_or("열지 못함")
                ),
            ),
        );
    };
    let doc = match runtime_read::runner_confluence(&conn, instrument) {
        Ok(Ok(doc)) => doc,
        Ok(Err(why)) => {
            return (
                Value::Null,
                cause_blank(
                    "LEVEL_FACT_UNREADABLE",
                    format!("러너의 합류 사실을 읽지 못함 — {why}"),
                ),
            );
        }
        Err(error) => {
            return (
                Value::Null,
                cause_blank(
                    "LEVEL_FACT_UNREADABLE",
                    format!("러너의 합류 사실을 읽지 못함 — {error}"),
                ),
            );
        }
    };
    let band = doc.as_ref().and_then(playbook_band_of);
    // Why no band, in the runner's words: not published, not HEALTHY, or no band in the fact.
    let no_band = || match &doc {
        None => "러너가 이 종목의 합류 띠를 게시하지 않음 — 러너 종목이 아니거나 첫 표시 회차 전"
            .to_string(),
        Some(doc) if doc.quality != "HEALTHY" => format!(
            "러너의 합류 사실이 {} — 러너는 HEALTHY 사실의 띠로만 이 플레이북을 돌림",
            doc.quality
        ),
        Some(_) => "러너 사실에 가격을 품은 띠도 그 아래 지지 띠도 없음(또는 띠를 싣기 전 러너)"
            .to_string(),
    };
    let refused = |refusal: HumanRefusal| {
        let text = match refusal.code {
            HUMAN_PLAYBOOK_ZONES_UNREAD => {
                format!("이 플레이북으로는 러너가 주문하지 않음 — {}", no_band())
            }
            HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP => {
                "무효선 X(존 하단을 호가 단위에 맞춘 값)가 손절선 이하 — 러너가 이 주문을 거부함"
                    .to_string()
            }
            _ => format!("무효선 X 를 정하지 못함 — {refusal}"),
        };
        (Value::Null, cause_blank(refusal.code, text))
    };
    let x = match playbook_x(band.as_ref(), playbook, instrument, stop_line) {
        Ok(x) => x,
        Err(refusal) => return refused(refusal),
    };
    let Some(band) = band else {
        return refused(HumanRefusal::new(
            HUMAN_PLAYBOOK_ZONES_UNREAD,
            String::new(),
        ));
    };
    let below_entry = entry.and_then(|(entry, _)| below(x, entry));
    let mut cell = json!({
        "playbook": playbook.code(),
        "x": fixed(x),
        "zone": {"lo": fixed(band.lo), "hi": fixed(band.hi), "holds_price": band.holds_price},
        "observed_at": rfc3339_micros(band.observed_at_ns.div_euclid(1_000)),
        "estimate": true,
        "entry": entry.map(|(price, kind)| json!({"price": fixed(price), "kind": kind})),
        "below_entry": below_entry,
    });
    blank::reason_nulls(&mut cell, |key| match key {
        "entry" | "below_entry" if entry.is_none() => {
            blank::not_applicable("진입가 전 — 지정가를 적으면 X 와 견줌")
        }
        "below_entry" => {
            blank::unjudgeable("X 와 진입가의 자릿수가 맞지 않음", "주문 칸", "자릿수")
        }
        _ => blank::unjudgeable(
            format!("러너 합류 사실에 {key} 없음"),
            "runner_structure_confluence",
            "값 없음",
        ),
    });
    (cell, Value::Null)
}

/// A sizing refusal as a cell's blank reason: the closed code its kind is, with the cause.
fn refusal_blank((cause, text): &Refusal) -> Value {
    let code = match *cause {
        sizing::CASH_STALE | sizing::NAV_STALE => "STALE",
        sizing::QTY_ZERO_AT_BASIS
        | sizing::PRICE_REQUIRED
        | sizing::NO_STOP_LINE
        | sizing::STOP_NOT_BELOW_PRICE
        | sizing::DESK_RISK_R_BUY_ONLY
        | NO_STOP_ACCUMULATE => "NOT_APPLICABLE",
        _ => "UNJUDGEABLE",
    };
    json!({"code": code, "cause": cause, "text": text})
}

/// What the `sizing` cell is built from (module doc) — read by [`read`], given whole to
/// [`sizing_cell`] so the contract is checked without a deployment.
struct SizingIn<'a> {
    market: MarketId,
    side: Side,
    basis: Option<Basis>,
    /// The limit.
    price: Option<Fixed>,
    capacity: &'a Result<Capacity, Refusal>,
    /// The account's fee of one fill at the limit.
    fee: Option<sizing::FeeOf<'a>>,
    /// The filling side's best quote as [`reservation`] held it, or why not.
    quote: Result<(Fixed, i64), Value>,
    /// The runtime ledger's free cash (preflight check 11), when it reads.
    ledger_cash: Option<Capacity>,
    /// A live account's largest new-risk order: the declared amount, or the share of its broker
    /// evaluation execd's admit holds it to now (`live_venue_status.json` `caps`).
    order_cap: Option<Fixed>,
    /// `RISK_R`: the multiple, the stop line and the account's 1R as [`read`] read them.
    risk_r: Option<&'a RiskRIn>,
    now_ns: i64,
}

/// The account's 1R as `RISK_R` sizes on it: NAV × the active `HUMAN_MANUAL` package's rate.
#[derive(Clone, Debug)]
struct RiskUnit {
    /// 1R, in the account's currency at the NAV's scale ([`sizing::risk_unit`]).
    amount: Fixed,
    /// The package's rate ([`symbol_plan::risk_rate`] — `plan::risk_rate_ppm`).
    rate: RiskRate,
    /// `<strategy_id>@<version>` of the package.
    package: String,
    /// The broker's NAV of the account.
    nav: AccountNav,
    currency: &'static str,
}

/// The broker's NAV of `account` in `shadow`'s deployment ([`broker_nav`] on the account's lane):
/// the 1R denominator the sell slot and the position's lines read too ([`lines::Unit::read`]).
pub(crate) fn account_nav(
    config: &crate::surface_http::runtime::RuntimeConfig,
    shadow: Option<&crate::shadow_config::ShadowConfig>,
    account: &str,
    currency: &str,
    now_ns: i64,
) -> Result<AccountNav, Refusal> {
    let lane = shadow.and_then(|shadow| lane_of(shadow, account)).ok_or_else(|| {
        (
            sizing::NAV_UNKNOWN,
            format!(
                "계좌 {account} 는 배포 설정의 주문 계좌(모의 · 실거래)가 아님 — 증권사 총평가금액을 찾을 곳 없음"
            ),
        )
    })?;
    broker_nav(config, lane, account, currency, now_ns)
}

/// The broker's NAV of an account ([`broker_nav`]): the 총평가금액 execd last published.
#[derive(Clone, Debug)]
pub(crate) struct AccountNav {
    pub(crate) amount: Fixed,
    /// The balance answer's instant, RFC 3339.
    pub(crate) as_of: Option<String>,
    /// The balance answer's TR.
    pub(crate) source_tr: Option<String>,
    /// How long before the request the balance answer was taken.
    pub(crate) age_ns: Option<i64>,
    /// execd's use rule does not pass: no current NAV — `RISK_R` sizes nothing on it
    /// ([`sizing::NAV_STALE`]), the `risk` block flags it.
    pub(crate) stale: bool,
    /// Why, in execd's words.
    pub(crate) stale_why: Option<String>,
    /// The balance answer the total came with (`broker_cash.balance`: `holdings[]` as
    /// `crate::execution::BrokerHoldingFacts`, `as_of_ns`, `source_tr`), when execd wrote one —
    /// the desk's account valuation reads the holdings from it (`runtime::display`).
    pub(crate) balance: Option<Value>,
}

/// [`sizing::NAV_STALE`] of `nav`: why execd's use rule does not pass.
fn nav_stale(nav: &AccountNav) -> Refusal {
    (
        sizing::NAV_STALE,
        format!(
            "증권사 총평가금액을 지금 쓸 수 없음 — {}: 지난 NAV 로 R 수량을 정하지 않음",
            nav.stale_why
                .as_deref()
                .unwrap_or("execd 의 사용 규칙(품질 · 사용 기한)을 통과하지 못함")
        ),
    )
}

/// The stop an order's risk is measured at (`risk.stop`, `RISK_R`'s): a new entry's stop line,
/// an add's lot stop in force ([`risk_stop`]).
#[derive(Clone, Debug)]
struct RiskStop {
    price: Fixed,
    /// [`STOP_LINE`] · [`LOT_STRUCTURAL_STOP`].
    source: &'static str,
    /// An add's lot.
    position_id: Option<String>,
}

/// An add's lot as the runner's book and the lot journal hold it — what the `risk` block counts
/// the whole lot's loss on ([`lot_stop`]).
#[derive(Clone, Debug)]
struct LotBook {
    /// `<account>:<lot>`.
    position_id: String,
    /// The shares held (`PositionState::qty`).
    held_qty: i64,
    /// Their exact cost, fees out (`PositionState::cost_basis` — Σ shares × fill price, never
    /// `qty × avg`).
    held_cost: Fixed,
    /// The runner's displayed average (`PositionState::avg_price`, ⌈cost ÷ shares⌉).
    held_avg_price: Fixed,
    /// The entry fee still on the held shares (`PositionLot::entry_fee_basis` of the lot journal),
    /// or why it is not read ([`DESK_LOT_ENTRY_FEE_UNREAD`]).
    held_entry_fee: Result<Fixed, Refusal>,
    /// The runner's book of the lot and its record beside it (`risk.lines`: its pending legs, its
    /// stop and take-profit lines), or why the record does not read.
    lines: Result<
        (
            stock_position::PositionState,
            crate::composition::manage::ManageMemory,
        ),
        String,
    >,
}

/// What `RISK_R` reads ([`read`]): the multiple, the `BUY`'s stop and the 1R, or why not.
#[derive(Clone, Debug)]
struct RiskRIn {
    r_bp: u32,
    /// The `risk` block's stop — a new entry's stop line, an add's lot stop — or why none.
    stop: Result<RiskStop, Refusal>,
    unit: Result<RiskUnit, Refusal>,
}

impl RiskRIn {
    /// The basis `RISK_R` sizes on, or the first thing it lacks: a `SELL`, no stop, no 1R, a NAV
    /// past the age rule.
    fn basis(&self, side: Side) -> Result<Basis, Refusal> {
        if side == Side::Sell {
            return Err((
                sizing::DESK_RISK_R_BUY_ONLY,
                "R 기준 수량은 매수에만 — 매도는 주 · 금액 · 매도 가능 수량 비율".to_string(),
            ));
        }
        let stop = self.stop.as_ref().map_err(Clone::clone)?.price;
        let unit = self.unit.as_ref().map_err(Clone::clone)?;
        if unit.nav.stale {
            return Err(nav_stale(&unit.nav));
        }
        Ok(Basis::RiskR {
            r_bp: self.r_bp,
            unit: unit.amount,
            stop,
        })
    }
}

/// `r_bp` as an R multiple in words' digits, signed (`5000` → `0.5`, `12500` → `1.25`,
/// `-4824` → `-0.4824` — an add's lot locked in a gain at its stop).
fn r_text(r_bp: i64) -> String {
    let sign = if r_bp < 0 { "-" } else { "" };
    let abs = r_bp.unsigned_abs();
    let (whole, frac) = (abs / 10_000, abs % 10_000);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{frac:04}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// The 1R's two cells as the `risk` block and `sizing.risk_r` state them: `r_unit` (the amount,
/// the package and its rate) and `nav` (the runner's capital base it is measured on, its age and
/// whether it is past the rule) — every `null` of `nav` with its reason.
fn unit_cells(unit: &RiskUnit) -> (Value, Value) {
    let r_unit = json!({
        "amount": fixed(unit.amount),
        "currency": unit.currency,
        "package": unit.package,
        "rate": symbol_plan::risk_rate_json(&Ok(unit.rate.clone())),
        "grade_step_applied": false,
        "sector_role_applied": false,
    });
    let mut nav = json!({
        "amount": fixed(unit.nav.amount),
        "currency": unit.currency,
        "source": "EXECD_BROKER_BALANCE",
        "basis": "BROKER_TOTAL_EVAL",
        "source_tr": unit.nav.source_tr,
        "as_of": unit.nav.as_of,
        "age_ms": unit.nav.age_ns.map(|ns| ns.div_euclid(1_000_000)),
        "stale": unit.nav.stale,
    });
    blank::reason_nulls(&mut nav, |key| match key {
        "source_tr" => blank::unjudgeable(
            "execd 가 잔고 응답의 TR 을 싣지 않음",
            "broker_cash.balance source_tr",
            "칸 없음",
        ),
        _ => blank::unjudgeable(
            "execd 가 잔고 응답 시각을 싣지 않았거나 RFC 3339 로 읽지 못함",
            "broker_cash.balance as_of_ns",
            "시각 없음",
        ),
    });
    (r_unit, nav)
}

/// The `sizing.risk_r` cell (module doc): the 1R and what it was read from, the stop and its
/// distance, the loss R allows and the loss of the sized shares with its fees
/// ([`sizing::loss_at_stop`], the function the shares were sized on) — every `null` with its
/// reason.
fn risk_r_cell(input: &SizingIn<'_>, r: &RiskRIn, sized: Option<&sizing::SizedQty>) -> Value {
    let unit = r.unit.as_ref().ok();
    let formed = r.basis(input.side);
    let stop = r.stop.as_ref().ok();
    let distance = match (input.price, stop) {
        (Some(price), Some(stop)) => sizing::stop_distance(price, stop.price).ok().flatten(),
        _ => None,
    };
    let allowed = unit.and_then(|unit| sizing::r_share(unit.amount, r.r_bp).ok());
    let loss = match (sized, input.price, stop, input.fee) {
        (Some(sized), Some(price), Some(stop), Some(fee)) => {
            sizing::loss_at_stop(price, stop.price, sized.qty, fee).ok()
        }
        _ => None,
    };
    let (r_unit, nav) = unit.map(unit_cells).unzip();
    let mut cell = json!({
        "r_bp": r.r_bp,
        "r_multiple": r_text(i64::from(r.r_bp)),
        "r_unit": r_unit,
        "nav": nav,
        "stop_line": stop.map(|stop| fixed(stop.price)),
        "stop_source": stop.map(|stop| stop.source),
        "stop_distance": distance.map(fixed),
        "loss_budget": allowed.map(fixed),
        "loss_at_stop": loss.map(|(loss, _, _)| fixed(loss)),
        "fees": loss.map(|(_, entry, exit)| json!({"entry": fixed(entry), "exit": fixed(exit)})),
        "loss_at_stop_r_bp": loss.zip(unit).and_then(|((loss, _, _), unit)| sizing::bp_of(loss, unit.amount)),
        "loss_at_stop_nav_bp": loss.zip(unit).and_then(|((loss, _, _), unit)| sizing::bp_of(loss, unit.nav.amount)),
        "fee_in_loss": true,
        "formula": "수량 = 손절까지 손실((지정가 − 손절) × 주 + 매수 수수료 + 매도 수수료 · 세금, 계좌 수수료 표)이 R × 1R 이하인 가장 큰 정수 주 · 1R = 계좌 NAV(러너 자본 기준) × 사람 주문 패키지 1R 비율(r_unit.rate.basis_label — 등급 단계 · 섹터 역할 미적용)",
    });
    let lacking = formed.as_ref().err().cloned();
    let priced = input.price.is_some();
    blank::reason_nulls(&mut cell, |key: &str| match (key, &r.stop) {
        ("stop_line" | "stop_source" | "stop_distance", Err(refusal)) => refusal_blank(refusal),
        ("stop_distance", Ok(_)) if priced => refusal_blank(&(
            sizing::STOP_NOT_BELOW_PRICE,
            "손절이 지정가 아래가 아님 — 1주당 손실 없음".to_string(),
        )),
        ("stop_distance", Ok(_)) => blank::not_applicable("지정가를 적으면 지정가 − 손절"),
        ("r_unit" | "nav" | "loss_budget", _) => match &r.unit {
            Err(refusal) => refusal_blank(refusal),
            Ok(_) => blank::unjudgeable("1R 계산 실패", "주문 미리보기", "계산 거부"),
        },
        _ => match &lacking {
            Some(refusal) => refusal_blank(refusal),
            None => blank::not_applicable("수량이 정해지지 않음 — sizing.qty 의 사유"),
        },
    });
    cell
}

/// What the `risk` block reads ([`read`]).
struct RiskIn<'a> {
    side: Side,
    /// The limit.
    price: Option<Fixed>,
    /// The order's shares and where they come from: the request's (`QTY`) or its basis's
    /// (`SIZING`).
    qty: Option<(i64, &'static str)>,
    stop: &'a Result<RiskStop, Refusal>,
    /// An add's lot ([`lot_stop`]) or why it does not read; `None` = a new entry
    /// ([`SCOPE_ORDER`]).
    lot: Option<&'a Result<LotBook, Refusal>>,
    /// The account's fee of one fill (either side, at its own price).
    fee: Option<sizing::FeeOf<'a>>,
    unit: &'a Result<RiskUnit, Refusal>,
    currency: &'static str,
}

/// What a new entry's loss at the stop counts (`risk.formula`, [`SCOPE_ORDER`]).
const ORDER_LOSS_FORMULA: &str = "손절까지 손실 = (지정가 − 손절) × 수량 + 매수 수수료(지정가) + 매도 수수료 · 세금(손절가) — 계좌 수수료 표, R 기준 수량이 주 수를 정하는 같은 식 · R = 손실 ÷ 1R(계좌 NAV × 사람 주문 패키지 1R 비율, r_unit.rate.basis_label) · NAV 대비 = 손실 ÷ NAV";

/// What an add's loss at the stop counts (`risk.formula`, [`SCOPE_LOT_AFTER_ADD`]).
const LOT_LOSS_FORMULA: &str = "추가 뒤 로트 전체의 손절 손실 = 보유분 진입 비용(러너 장부 cost_basis, 수수료 뺀 체결가 × 주) + 보유분에 남은 진입 수수료(로트 원장 entry_fee_basis) + 지정가 × 추가 수량 + 추가 매수 수수료(지정가) + 전 수량 매도 수수료 · 세금(로트 손절가) − 로트 손절가 × 전 수량 — 계좌 수수료 표 · 음수 = 손절이 로트 손익분기 위(이익 고정) · NAV 대비 = 손실 ÷ NAV · R = 손실 ÷ 1R(계좌 NAV × 사람 주문 패키지 1R 비율, r_unit.rate.basis_label), 둘 다 0 쪽으로 버림 · R 기준 수량(sizing.risk_r)은 이 주문 수량만으로 정함";

/// `risk.lot` (an add, [`SCOPE_LOT_AFTER_ADD`]): the lot, its held shares, their exact cost, the
/// runner's average, the entry fee still on them, the add's shares and entry fee, the shares
/// after it — every `null` with its reason (`why`: the lot loss's).
fn lot_cell(
    book: &LotBook,
    add: Option<i64>,
    loss: Option<&sizing::LotLoss>,
    why: &dyn Fn() -> Value,
) -> Value {
    let mut cell = json!({
        "position_id": book.position_id,
        "held_qty": book.held_qty.to_string(),
        "held_cost": fixed(book.held_cost),
        "held_avg_price": fixed(book.held_avg_price),
        "held_entry_fee": book.held_entry_fee.as_ref().ok().map(|fee| fixed(*fee)),
        "add_qty": add.map(|qty| qty.to_string()),
        "add_entry_fee": loss.map(|loss| fixed(loss.add_entry_fee)),
        "qty_after": add
            .and_then(|qty| book.held_qty.checked_add(qty))
            .map(|qty| qty.to_string()),
    });
    blank::reason_nulls(&mut cell, |key| match (key, &book.held_entry_fee) {
        ("held_entry_fee", Err(refusal)) => refusal_blank(refusal),
        ("add_qty" | "qty_after", _) if add.is_none() => blank::not_applicable(
            "추가 수량을 적거나 수량 기준(금액 · 비율 · R)이 주 수를 정하면 셈 — sizing.qty 의 사유",
        ),
        _ => why(),
    });
    cell
}

/// `risk.stop`: the price, its source and an add's lot — every `null` with its reason.
fn stop_cell(stop: &RiskStop) -> Value {
    let mut cell = json!({
        "price": fixed(stop.price),
        "source": stop.source,
        "position_id": stop.position_id,
    });
    blank::reason_nulls(&mut cell, |_| {
        blank::not_applicable("신규 진입의 손절선 — 로트가 아님")
    });
    cell
}

/// The `risk` block (module doc, lead T2.6 follow-up item 1, owner answer 2026-10-18 evening ③):
/// `(cell, blank reason)`. The loss at the stop, in the account's currency, then as bp of the NAV
/// and of 1R — on a new entry ([`SCOPE_ORDER`]) this order's shares' ([`sizing::loss_at_stop`],
/// the one definition `RISK_R` sizes on), on an add ([`SCOPE_LOT_AFTER_ADD`]) the whole lot's after
/// it ([`sizing::lot_loss_at_stop`], signed, the lot's parts in `lot`). A value that cannot be
/// stated is `null` with its cause, never a zero, and a NAV past the age rule is stated with
/// `stale: true` and its `stale_cause`.
fn risk_cell(input: &RiskIn<'_>) -> (Value, Value) {
    if input.side == Side::Sell {
        return (
            Value::Null,
            blank::not_applicable(
                "매도는 위험을 줄임 — 손절까지 손실은 매수(신규 진입 · 추가 매수)의 것",
            ),
        );
    }
    let stop = input.stop.as_ref().ok();
    let unit = input.unit.as_ref().ok();
    let distance = match (input.price, stop) {
        (Some(price), Some(stop)) => sizing::stop_distance(price, stop.price).ok().flatten(),
        _ => None,
    };
    // An add counts the whole lot after it ([`sizing::lot_loss_at_stop`], signed — the add's
    // limit may stand anywhere against the lot stop); a new entry its own shares, the stop below
    // the limit ([`sizing::loss_at_stop`]).
    let adding = input.lot.is_some();
    let book = input.lot.and_then(|lot| lot.as_ref().ok());
    let lot_measured = match (book, input.price, stop, input.qty, input.fee) {
        (Some(book), Some(price), Some(stop), Some((qty, _)), Some(fee)) => {
            book.held_entry_fee.as_ref().ok().map(|held_fee| {
                sizing::lot_loss_at_stop(
                    book.held_qty,
                    book.held_cost,
                    *held_fee,
                    price,
                    stop.price,
                    qty,
                    fee,
                )
            })
        }
        _ => None,
    };
    let lot_loss = lot_measured
        .as_ref()
        .and_then(|found| found.as_ref().ok())
        .copied();
    let measured = if adding {
        lot_measured.map(|found| found.map(|lot| (lot.loss, lot.entry_fee, lot.exit_fee)))
    } else {
        match (input.price, stop, input.qty, input.fee, distance) {
            (Some(price), Some(stop), Some((qty, _)), Some(fee), Some(_)) => {
                Some(sizing::loss_at_stop(price, stop.price, qty, fee))
            }
            _ => None,
        }
    };
    let loss = measured
        .as_ref()
        .and_then(|found| found.as_ref().ok())
        .copied();
    let refused = measured.and_then(Result::err);
    let r_bp = loss
        .zip(unit)
        .and_then(|((loss, _, _), unit)| sizing::bp_of(loss, unit.amount));
    let (r_unit, nav) = unit.map(unit_cells).unzip();
    let stale = unit.is_some_and(|unit| unit.nav.stale);
    let qty_why = blank::not_applicable(
        "수량을 적거나 수량 기준(금액 · 비율 · R)이 주 수를 정하면 셈 — sizing.qty 의 사유",
    );
    let not_below = || {
        refusal_blank(&(
            sizing::STOP_NOT_BELOW_PRICE,
            "손절이 지정가 아래가 아님 — 1주당 손실 없음".to_string(),
        ))
    };
    // Why the loss is not stated: the first input it lacks.
    let loss_why = || -> Value {
        if input.price.is_none() {
            return blank::not_applicable("지정가를 적으면 손절까지 손실을 셈");
        }
        if let Err(refusal) = input.stop {
            return refusal_blank(refusal);
        }
        if let Some(Err(refusal)) = input.lot {
            return refusal_blank(refusal);
        }
        if !adding && distance.is_none() {
            return not_below();
        }
        if input.qty.is_none() {
            return qty_why.clone();
        }
        if input.fee.is_none() {
            return refusal_blank(&(
                sizing::FEE_REFUSED,
                "이 계좌의 수수료 표를 이 빌드가 싣지 않음 — 수수료 · 세금을 뺀 손실은 적지 않음"
                    .to_string(),
            ));
        }
        if let Some(Err(refusal)) = book.map(|book| &book.held_entry_fee) {
            return refusal_blank(refusal);
        }
        if let Some(why) = &refused {
            return refusal_blank(&(sizing::FEE_REFUSED, format!("수수료 계산 거부 — {why}")));
        }
        blank::unjudgeable(
            "손절까지 손실을 계산하지 못함",
            "주문 미리보기",
            "계산 거부",
        )
    };
    let mut cell = json!({
        "scope": if adding { SCOPE_LOT_AFTER_ADD } else { SCOPE_ORDER },
        "stop": stop.map(stop_cell),
        "qty": input.qty.map(|(qty, _)| qty.to_string()),
        "qty_source": input.qty.map(|(_, source)| source),
        "stop_distance": distance.map(fixed),
        "loss_at_stop": loss.map(|(loss, _, _)| fixed(loss)),
        "fees": loss.map(|(_, entry, exit)| json!({"entry": fixed(entry), "exit": fixed(exit)})),
        "fee_in_loss": true,
        "currency": input.currency,
        "loss_at_stop_nav_bp": loss.zip(unit).and_then(|((loss, _, _), unit)| sizing::bp_of(loss, unit.nav.amount)),
        "loss_at_stop_r_bp": r_bp,
        "loss_at_stop_r": r_bp.map(r_text),
        "lot": book.map(|book| lot_cell(book, input.qty.map(|(qty, _)| qty), lot_loss.as_ref(), &loss_why)),
        "nav": nav,
        "r_unit": r_unit,
        "stale": stale,
        "formula": if adding { LOT_LOSS_FORMULA } else { ORDER_LOSS_FORMULA },
    });
    if let Some(unit) = unit.filter(|unit| unit.nav.stale) {
        cell["stale_cause"] = refusal_blank(&nav_stale(&unit.nav));
    }
    blank::reason_nulls(&mut cell, |key| match key {
        "stop" => match input.stop {
            Err(refusal) => refusal_blank(refusal),
            Ok(_) => blank::unjudgeable("손절 칸을 싣지 못함", "주문 미리보기", "계산 거부"),
        },
        "qty" | "qty_source" => qty_why.clone(),
        "stop_distance" if input.stop.is_err() || input.price.is_none() => loss_why(),
        "stop_distance" => not_below(),
        "loss_at_stop" | "fees" => loss_why(),
        "loss_at_stop_nav_bp" | "loss_at_stop_r_bp" | "loss_at_stop_r" if loss.is_none() => {
            loss_why()
        }
        "lot" => match input.lot {
            None => blank::not_applicable("신규 진입 — 손절까지 손실은 이 주문 수량만(로트 없음)"),
            Some(Err(refusal)) => refusal_blank(refusal),
            Some(Ok(_)) => blank::unjudgeable("로트 칸을 싣지 못함", "주문 미리보기", "계산 거부"),
        },
        _ => match input.unit {
            Err(refusal) => refusal_blank(refusal),
            Ok(_) => blank::unjudgeable(
                "NAV · 1R 대비 비율을 계산하지 못함(범위 밖)",
                "주문 미리보기",
                "계산 거부",
            ),
        },
    });
    (cell, Value::Null)
}

/// The stop a `BUY`'s risk is measured at (`risk.stop`, `RISK_R`'s): a new entry's own
/// `stop_line`, or — an add, its `position_id` named — the lot's stop in force ([`lot_stop`]);
/// with an add's lot as the `risk` block counts it (`None` = a new entry; the lot's read refusal
/// is the stop's too).
fn risk_stop(
    state_dir: Option<&Path>,
    q: &Query,
    instruments: &[String],
) -> (Result<RiskStop, Refusal>, Option<Result<LotBook, Refusal>>) {
    let Some(lot) = &q.position_id else {
        let stop = q
            .stop_line
            .map(|price| RiskStop {
                price,
                source: STOP_LINE,
                position_id: None,
            })
            .ok_or_else(|| {
                (
                    sizing::NO_STOP_LINE,
                    "손절선(stop_line)을 적으면 손절까지 손실을 셈 — 신규 진입은 손절선이 있어야 받음"
                        .to_string(),
                )
            });
        return (stop, None);
    };
    let read = match state_dir {
        None => Err((
            "RUNTIME_UNREADABLE",
            "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 로트의 손절을 찾을 곳 없음"
                .to_string(),
        )),
        Some(state_dir) => lot_stop(state_dir, &q.account, lot, instruments),
    };
    match read {
        Ok((stop, book)) => (Ok(stop), Some(Ok(book))),
        Err(refusal) => (Err(refusal.clone()), Some(Err(refusal))),
    }
}

/// An add's stop: the lot's stop in force as the runner's book holds it (`position_state`,
/// `PositionState::stop` — raised only, the stop of every share of the lot; a TP1 guard protects
/// part of the lot at its own line and is never room for an add, `stock_position::Tp1Guard`), of
/// a lot of this instrument (`instruments`, the deployment's ids of it; none named = not checked)
/// — with the lot's held shares, their exact cost and the entry fee still on them
/// ([`LotBook`], [`held_entry_fee`]). The row is read through the reducer's own validating wire
/// and held as `toss_venue::held_lots_from_rows` holds it: a phase that is not terminal, shares.
fn lot_stop(
    state_dir: &Path,
    account: &str,
    lot: &str,
    instruments: &[String],
) -> Result<(RiskStop, LotBook), Refusal> {
    let unreadable = |why: String| ("RUNTIME_UNREADABLE", why);
    let (db, conn) = runtime_read::open_checked(
        state_dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let Some(conn) = conn else {
        return Err(unreadable(format!(
            "러너 장부(runtime.sqlite)를 읽지 못함 — {}",
            db.reason.as_deref().unwrap_or("열지 못함")
        )));
    };
    // One read snapshot: the lot's row and the journal it is checked against are of one tick.
    let tx = conn.unchecked_transaction().map_err(|error| {
        unreadable(format!(
            "러너 장부(runtime.sqlite) 읽기를 열지 못함 — {error}"
        ))
    })?;
    let row: Option<(String, String, String)> = tx
        .query_row(
            "SELECT lot_id, state_json, sidecar_json FROM position_state WHERE position_id = ?1 AND account_id = ?2",
            [lot, account],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|error| unreadable(format!("러너 로트(position_state)를 읽지 못함 — {error}")))?;
    let Some((lot_id, state_json, sidecar_json)) = row else {
        return Err((
            LOT_UNKNOWN,
            format!("러너 장부에 이 계좌의 로트 {lot} 가 없음 — 러너는 이 로트에 더 사지 않음"),
        ));
    };
    let state: stock_position::PositionState = serde_json::from_str(&state_json)
        .map_err(|error| unreadable(format!("러너 로트를 읽지 못함 — {lot}: {error}")))?;
    if state.phase().is_terminal() || state.qty().raw() <= 0 {
        return Err((
            LOT_UNKNOWN,
            format!("로트 {lot} 는 닫혔거나 보유가 없음 — 러너는 이 로트에 더 사지 않음"),
        ));
    }
    let instrument = state.instrument_id();
    if !instruments.is_empty() && !instruments.iter().any(|id| id == instrument.as_str()) {
        return Err((
            LOT_UNKNOWN,
            format!(
                "로트 {lot} 는 이 종목의 로트가 아님({}) — 그 종목 화면에서 더 산다",
                instrument.as_str()
            ),
        ));
    }
    let price = state.stop().ok_or_else(|| {
        (
            NO_STOP_ACCUMULATE,
            format!("로트 {lot} 는 손절이 없는 축적 보유분 — 손절까지 손실이 없음"),
        )
    })?;
    let stop = RiskStop {
        price,
        source: LOT_STRUCTURAL_STOP,
        position_id: Some(lot.to_string()),
    };
    let memory = serde_json::from_str::<Value>(&sidecar_json)
        .map_err(|error| error.to_string())
        .and_then(|doc| {
            serde_json::from_value::<crate::composition::manage::ManageMemory>(doc)
                .map_err(|error| error.to_string())
        });
    let book = LotBook {
        position_id: lot.to_string(),
        held_qty: state.qty().raw(),
        held_cost: state.cost_basis(),
        held_avg_price: state.avg_price(),
        held_entry_fee: held_entry_fee(&tx, account, &lot_id, instrument, state.qty().raw()),
        lines: memory.map(|memory| (state.clone(), memory)),
    };
    Ok((stop, book))
}

/// The entry fee still on an add's held shares: `PositionLot::entry_fee_basis` of the lot in the
/// lot journal (`execution_lot_events` replayed through [`crate::execution::books`], the
/// runner's own rebuild), whose shares must be the runner's book's (`held`) — else
/// [`DESK_LOT_ENTRY_FEE_UNREAD`] with why. `position_state` carries no fee (the reducer records
/// its fills fee-less), so the journal is the only place it is stated.
fn held_entry_fee(
    conn: &Connection,
    account: &str,
    lot_id: &str,
    instrument: &stock_domain::instrument::InstrumentId,
    held: i64,
) -> Result<Fixed, Refusal> {
    let unread = |why: String| (DESK_LOT_ENTRY_FEE_UNREAD, why);
    let books = crate::execution::books(conn, account, instrument).map_err(|error| {
        unread(format!(
            "로트 원장(체결 배분 기록)을 다시 세우지 못함 — {error}"
        ))
    })?;
    let id = stock_execution::LotId::new(lot_id).map_err(|error| {
        unread(format!(
            "러너 장부의 로트 id {lot_id:?} 가 로트 원장 id 형식이 아님 — {error}"
        ))
    })?;
    let journal = books
        .values()
        .find_map(|ledger| ledger.lot(&id))
        .ok_or_else(|| {
            unread(format!(
                "로트 원장에 로트 {lot_id} 가 없음 — 보유분의 진입 수수료를 셀 원장이 없음"
            ))
        })?;
    if journal.qty().raw() != held {
        return Err(unread(format!(
            "로트 원장의 보유 {}주가 러너 장부의 {held}주와 다름 — 어느 주식의 진입 수수료인지 정하지 않음",
            journal.qty().raw()
        )));
    }
    Ok(journal.entry_fee_basis())
}

/// The `default_price` cell (module doc): the filling side's best quote as [`reservation`] held
/// it — `(cell, blank reason)`.
fn default_price_cell(
    side: Side,
    quote: &Result<(Fixed, i64), Value>,
    now_ns: i64,
) -> (Value, Value) {
    let (price, at) = match quote {
        Ok(found) => *found,
        Err(why) => return (Value::Null, why.clone()),
    };
    let buy = side == Side::Buy;
    let mut cell = json!({
        "price": fixed(price),
        "side": if buy { "ASK" } else { "BID" },
        "basis": if buy { "BEST_ASK" } else { "BEST_BID" },
        "source": "COLLECTOR_LIVE_QUOTE",
        "observed_at": rfc3339_micros(at.div_euclid(1_000)),
        "age_ms": now_ns.saturating_sub(at).div_euclid(1_000_000),
        "text": if buy {
            "매도 1호가 — 바로 체결되는 가장 낮은 값(호가와 거리 0, 확인 없음)"
        } else {
            "매수 1호가 — 바로 체결되는 가장 높은 값(호가와 거리 0, 확인 없음)"
        },
    });
    blank::reason_nulls(&mut cell, |_| {
        blank::unjudgeable(
            "호가 시각을 RFC 3339 로 바꾸지 못함",
            "live_view.v2.sqlite",
            "시각 거부",
        )
    });
    (cell, Value::Null)
}

/// One slider step (`steps[]`): the shares at `bp` of the capacity and the cash they need.
fn step_cell(input: &SizingIn<'_>, capacity: &Capacity, bp: u32) -> Value {
    let mut cell = match sizing::size(
        input.side,
        Basis::CashPct(bp),
        input.price,
        Some(capacity),
        input.fee,
    ) {
        Ok(sized) => json!({
            "pct_bp": bp,
            "qty": sized.qty.to_string(),
            "cash_needed": sized.cash_needed.map(fixed),
        }),
        Err(refusal) => json!({
            "pct_bp": bp,
            "qty": Value::Null,
            "qty_blank_reason": refusal_blank(&refusal),
            "cash_needed": Value::Null,
        }),
    };
    let side = input.side;
    blank::reason_nulls(&mut cell, |key| match key {
        "cash_needed" if side == Side::Sell => blank::not_applicable("매도는 필요 현금 없음"),
        _ => blank::not_applicable("이 눈금의 수량이 정해지지 않음"),
    });
    cell
}

/// The caps the order meets (`limits_applied`, never applied to the quantity) and what they are
/// read from (`limits_scope`).
fn limits_cell(input: &SizingIn<'_>) -> (Value, String) {
    let mut caps = Vec::new();
    let mut scope = Vec::new();
    if input.side == Side::Sell {
        return (
            json!([]),
            "매도의 상한은 매도 가능 수량(capacity) — 넘는 수량은 집행이 거부".to_string(),
        );
    }
    let Some(price) = input.price else {
        return (
            json!([]),
            "지정가를 적으면 사전 검사 11(장부 현금) · 실거래 주문당 상한의 수량 상한".to_string(),
        );
    };
    match &input.ledger_cash {
        Some(cash) => {
            if let Ok(sized) = sizing::size(
                Side::Buy,
                Basis::CashPct(10_000),
                Some(price),
                Some(cash),
                input.fee,
            ) {
                caps.push(
                    json!({"code": "INSUFFICIENT_BUYING_POWER", "qty_cap": sized.qty.to_string()}),
                );
            } else {
                caps.push(json!({"code": "INSUFFICIENT_BUYING_POWER", "qty_cap": "0"}));
            }
            scope.push("사전 검사 11: 장부 현금 − 예약(수수료 포함)");
        }
        None => scope.push("장부 현금을 읽지 못해 사전 검사 11 상한은 싣지 않음"),
    }
    if let Some(cap) = input.order_cap {
        let qty = sizing::size(Side::Buy, Basis::Amount(cap), Some(price), None, None)
            .map_or(0, |sized| sized.qty);
        caps.push(json!({"code": "VENUE_ORDER_NOTIONAL_CAP", "qty_cap": qty.to_string()}));
        scope.push(
            "실거래 주문당 상한(선언 금액, 또는 토스 평가금액 비율을 집행이 지금 셈한 금액 · 지정가 × 수량) — 하루 신규 위험 상한은 그날 쓴 양을 집행이 세어 여기 없음",
        );
    }
    scope.push("₩1억 이상은 창의 두 번째 확인(confirm_high_value)");
    (json!(caps), scope.join(" · "))
}

/// The `deviation` cell (module doc): `(cell, blank reason)`.
fn deviation_cell(input: &SizingIn<'_>) -> (Value, Value) {
    let Some(price) = input.price else {
        return (
            Value::Null,
            blank::not_applicable("지정가를 적으면 최우선 호가와의 거리"),
        );
    };
    let (quote, at) = match &input.quote {
        Ok(found) => *found,
        Err(why) => return (Value::Null, why.clone()),
    };
    match sizing::deviation(input.market, input.side, price, quote) {
        Ok(found) => (
            json!({
                "bp": found.bp,
                "ticks": found.ticks,
                "ticks_capped": found.ticks >= sizing::TICKS_COUNTED,
                "aggressive": found.aggressive,
                "needs_confirm": found.needs_confirm,
                "note": if found.aggressive {
                    "바로 체결되는 쪽(매수는 매도 1호가 위, 매도는 매수 1호가 아래) — 문턱(confirm_at) 이상 벗어나면 두 번째 확인"
                } else if found.ticks == 0 {
                    "최우선 호가 그대로 — 바로 체결될 수 있는 값, 확인 없음"
                } else {
                    "자기 쪽에 걸리는 지정가(매수는 매도 1호가 아래, 매도는 매수 1호가 위) — 바로 체결되지 않고 기다림: 거리와 상관없이 확인을 묻지 않음"
                },
                "basis": if input.side == Side::Buy { "BEST_ASK" } else { "BEST_BID" },
                "quote": fixed(quote),
                "observed_at": rfc3339_micros(at.div_euclid(1_000)),
                "confirm_at": {"bp": sizing::DEVIATION_CONFIRM_BP, "ticks": sizing::DEVIATION_CONFIRM_TICKS},
            }),
            Value::Null,
        ),
        Err(why) => (
            Value::Null,
            blank::unjudgeable(
                format!("호가와의 거리를 셀 수 없음 — {why}"),
                "호가 단위 표",
                "가격 거부",
            ),
        ),
    }
}

/// The `sizing` cell (module doc, C1) and the whole shares it states (the fee cell's quantity
/// when the request names none).
fn sizing_cell(input: &SizingIn<'_>) -> (Value, Option<i64>) {
    // RISK_R's basis is formed from what `read` read (the stop line, the 1R), or its cause.
    let asked = match input.risk_r {
        Some(r) => Some(r.basis(input.side)),
        None => input.basis.map(Ok),
    };
    // A share of a capacity that does not read is that capacity's own cause.
    let sized = asked.map(|asked| {
        asked.and_then(|basis| match (basis, input.capacity) {
            (Basis::CashPct(_), Err(refusal)) => Err(refusal.clone()),
            (basis, capacity) => sizing::size(
                input.side,
                basis,
                input.price,
                capacity.as_ref().ok(),
                input.fee,
            ),
        })
    });
    let qty = sized.as_ref().and_then(|s| s.as_ref().ok()).map(|s| s.qty);
    let (capacity, capacity_why) = match input.capacity {
        Ok(capacity) => (capacity.cell(), Value::Null),
        Err(refusal) => (Value::Null, refusal_blank(refusal)),
    };
    let steps = match input.capacity {
        Ok(capacity) => json!(
            sizing::STEPS_BP
                .iter()
                .map(|bp| step_cell(input, capacity, *bp))
                .collect::<Vec<_>>()
        ),
        Err(_) => Value::Null,
    };
    let (deviation, deviation_why) = deviation_cell(input);
    // The order door's rule (`surface_http::command`): a limit needs the confirmation when it
    // crosses the quote by the threshold, or when its distance cannot be measured.
    let confirm_required = input.price.map(|_| {
        deviation
            .get("needs_confirm")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    });
    let (limits, scope) = limits_cell(input);
    let ok = sized.as_ref().and_then(|s| s.as_ref().ok());
    let mut cell = json!({
        "basis": input.risk_r.map_or_else(|| input.basis.map(Basis::code), |_| Some(RISK_R)),
        "pct_bp": match input.basis { Some(Basis::CashPct(bp)) => json!(bp), _ => Value::Null },
        "amount": match input.basis { Some(Basis::Amount(amount)) => json!(fixed(amount)), _ => Value::Null },
        "r_bp": input.risk_r.map(|r| r.r_bp),
        "risk_r": input.risk_r.map(|r| risk_r_cell(input, r, ok)),
        "capacity": capacity,
        "capacity_blank_reason": capacity_why,
        "qty": qty.map(|qty| qty.to_string()),
        "notional": ok.and_then(|s| s.notional).map(fixed),
        "fee": ok.and_then(|s| s.fee).map(fixed),
        "cash_needed": ok.and_then(|s| s.cash_needed).map(fixed),
        "pct_bp_effective": ok.and_then(|s| s.pct_bp_effective),
        "steps": steps,
        "min_amount": input.price.and_then(|price| sizing::one_share(input.side, price, input.fee)).map(fixed),
        "limits_applied": limits,
        "limits_scope": scope,
        "deviation": deviation,
        "deviation_blank_reason": deviation_why,
        "deviation_confirm_required": confirm_required,
        "sized_at": rfc3339_micros(input.now_ns.div_euclid(1_000)),
    });
    let qty_why = match &sized {
        None => blank::not_applicable(
            "수량 · 금액 · 비율 · R(손절선과 함께) 중 하나를 적으면 서버가 주 수를 정함",
        ),
        Some(Err(refusal)) => refusal_blank(refusal),
        Some(Ok(_)) => Value::Null,
    };
    let capacity_reason = cell["capacity_blank_reason"].clone();
    let (side, priced, fee_known) = (input.side, input.price.is_some(), input.fee.is_some());
    blank::reason_nulls(&mut cell, |key| match key {
        "pct_bp" => blank::not_applicable("qty_basis CASH_PCT 일 때만"),
        "amount" => blank::not_applicable("qty_basis AMOUNT 일 때만"),
        "r_bp" | "risk_r" => blank::not_applicable("qty_basis RISK_R 일 때만"),
        "basis" | "qty" => qty_why.clone(),
        "steps" => capacity_reason.clone(),
        "min_amount" => blank::not_applicable("지정가를 적으면 1주 금액"),
        "deviation_confirm_required" => {
            blank::not_applicable("지정가를 적으면 주문 문이 두 번째 확인을 요구하는지 정함")
        }
        "cash_needed" if side == Side::Sell => blank::not_applicable("매도는 필요 현금 없음"),
        _ if qty.is_none() => qty_why.clone(),
        "notional" | "fee" | "cash_needed" if !priced => {
            blank::not_applicable("지정가를 적으면 금액")
        }
        "fee" if !fee_known => blank::unjudgeable(
            "이 계좌의 수수료 표를 이 빌드가 싣지 않음",
            "배포 설정 fee_schedule",
            "표 없음",
        ),
        "pct_bp_effective" if !capacity_reason.is_null() => capacity_reason.clone(),
        "pct_bp_effective" => blank::not_applicable("가용이 0 이하 — 차지하는 몫을 셀 수 없음"),
        _ => blank::unjudgeable(
            format!("{key} 를 계산하지 못함"),
            "주문 미리보기",
            "계산 거부",
        ),
    });
    (cell, qty)
}

/// `ui.order_preview.v2` (module doc).
pub fn read(store: &Store, inst: &Instrument, pairs: &[(String, String)], now_us: i64) -> Answer {
    let market =
        MarketId::from_code(inst.market).map_err(|_| unprocessable("market 은 KR · US"))?;
    let q = Query::parse(market, pairs)?;
    let now_ns = now_us.saturating_mul(1_000);
    let (shadow, _) =
        super::super::outlook::shadow(store.runtime_config()).map_err(Refused::Unavailable)?;
    let lane = lane_of(&shadow, &q.account).ok_or_else(|| {
        unprocessable(format!(
            "account {} 는 배포 설정의 주문 계좌(모의 · 실거래)가 아님",
            q.account
        ))
    })?;
    let currency = if market == MarketId::Kr { "KRW" } else { "USD" };
    let (tick, tick_why) = tick(market, q.price);
    // The band's upper limit is the chase limit's clamp below (none = nothing clamps).
    let (band, band_why, band_limits) = match band(store, inst, market, now_ns) {
        Ok((cell, upper, lower)) => (cell, Value::Null, Some((upper, lower))),
        Err((code, why)) if code == NO_FIXED_LIMIT => (
            Value::Null,
            json!({"code": "NOT_APPLICABLE", "cause": code, "text": why}),
            None,
        ),
        Err((code, why)) => (
            Value::Null,
            json!({"code": "UNJUDGEABLE", "cause": code, "text": why}),
            None,
        ),
    };
    let upper = band_limits.map(|(upper, _)| upper);
    let fees = shadow.order_fees(&q.account);
    let state_dir = store.runtime_config().state_dirs.first().cloned();
    // The filling side's best quote, held to the deployment's quote tolerance.
    let quote = state_dir
        .as_deref()
        .map(|dir| collector_quote(dir, market, &inst.symbol));
    let held = |side: Side| -> Result<(Fixed, i64), Value> {
        let (pick, what): (QuoteSide, &str) = match side {
            Side::Buy => (|best: &BestQuote| best.ask, "매도 1호가"),
            Side::Sell => (|best: &BestQuote| best.bid, "매수 1호가"),
        };
        match &quote {
            None => Err(cause_blank(
                "LIVE_NO_STATE_DIR",
                "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 호가를 찾을 곳 없음",
            )),
            Some(Err(why)) => Err(cause_blank(
                "LIVE_CACHE_UNREADABLE",
                format!("수집기 실시간 호가를 읽지 못함 — {why}"),
            )),
            Some(Ok(best)) => reservation(pick(best), now_ns, shadow.quote_max_age_ns(), what)
                .map_err(|(cause, why)| cause_blank(cause, why)),
        }
    };
    // What the account can spend or sell now — the door reads the same ([`capacity::read`]).
    let ids = InstrumentMap::load_cached(&store.runtime_config().shadow_configs)
        .ids_of(inst.market, &inst.symbol);
    let unread = if q.side == Side::Buy {
        sizing::CASH_UNKNOWN
    } else {
        sizing::SELLABLE_UNKNOWN
    };
    let capacity = match &state_dir {
        None => Err((
            unread,
            "러너 상태 폴더(--runtime-state)가 지정되지 않음 — 장부를 찾을 곳 없음".to_string(),
        )),
        Some(_) if q.side == Side::Sell && q.position_id.is_none() && ids.is_empty() => Err((
            sizing::SELLABLE_UNKNOWN,
            "배포 설정이 이 종목을 러너 종목으로 잇지 않음 — 보유를 찾지 못함".to_string(),
        )),
        Some(dir) => capacity::read(
            store,
            dir,
            &capacity::Ask {
                lane,
                account: &q.account,
                side: q.side,
                market,
                lot: q.position_id.as_deref(),
                instruments: &ids,
            },
            now_ns,
        ),
    };
    let ledger_cash = match (&state_dir, q.side) {
        (Some(dir), Side::Buy) => capacity::ledger(dir, &q.account, now_ns).ok(),
        _ => None,
    };
    let order_cap = shadow
        .live_venues()
        .iter()
        .find(|live| live.account_id == q.account)
        .and_then(|live| match live.cap_rules() {
            Some((crate::execution::live_caps::CapRule::Fixed(cap), _)) => Some(cap),
            // A share of the broker evaluation: the amount execd's admit holds it to now.
            Some((crate::execution::live_caps::CapRule::Ratio(_), _)) => {
                crate::surface_http::runtime::live::per_order_cap_now(
                    store.runtime_config(),
                    &q.account,
                )
            }
            None => None,
        });
    // The account's fee of one fill, either side at its own price — the door sizes with the same.
    let fee_at = fees.as_ref().map(|fees| {
        move |side: Side, price: Fixed, qty: i64| -> Result<Fixed, String> {
            let qty = Fixed::new(qty, 0).map_err(|error| error.to_string())?;
            fees.fill_fee(side, price, qty)
                .map_err(|error| error.to_string())
        }
    });
    let fee = fee_at.as_ref().map(|fee| fee as sizing::FeeOf<'_>);
    // The ticket's cells read it after the fee cell takes the name.
    let line_fee = fee;
    // A BUY's stop, an add's lot and the account's 1R: the `risk` block's and RISK_R's (a SELL
    // reads none).
    let (stop, lot, unit) = if q.side == Side::Buy {
        let (stop, lot) = risk_stop(state_dir.as_deref(), &q, &ids);
        (
            stop,
            lot,
            risk_unit_of(store, lane, &q.account, market, currency, now_ns),
        )
    } else {
        let sell = || {
            (
                sizing::DESK_RISK_R_BUY_ONLY,
                "손절까지 손실과 R 기준 수량은 매수에만".to_string(),
            )
        };
        (Err(sell()), None, Err(sell()))
    };
    let risk_r = q.r_bp.map(|r_bp| RiskRIn {
        r_bp,
        stop: stop.clone(),
        unit: unit.clone(),
    });
    let quote = held(q.side);
    let (sizing_out, sized_qty) = sizing_cell(&SizingIn {
        market,
        side: q.side,
        basis: q.basis,
        price: q.price,
        capacity: &capacity,
        fee,
        quote: quote.clone(),
        ledger_cash,
        order_cap,
        risk_r: risk_r.as_ref(),
        now_ns,
    });
    let (default_price, default_price_why) = default_price_cell(q.side, &quote, now_ns);
    let (risk, risk_why) = risk_cell(&RiskIn {
        side: q.side,
        price: q.price,
        qty: q
            .qty
            .map(|qty| (qty.raw(), "QTY"))
            .or_else(|| sized_qty.map(|qty| (qty, "SIZING"))),
        stop: &stop,
        lot: lot.as_ref(),
        fee,
        unit: &unit,
        currency,
    });
    // The fee of one fill: the stated quantity, else the one the basis sized.
    let fee_qty = q
        .qty
        .or_else(|| sized_qty.and_then(|qty| Fixed::new(qty, 0).ok()));
    let (fee, fee_why) = match (&fees, q.price, fee_qty) {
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
    let (cash, cash_why, cash_file) =
        broker_cash(store.runtime_config(), lane, &q.account, currency, now_ns);
    let (limits, limits_why, limits_file) =
        broker_limits(store, lane, market, &inst.symbol, now_us);
    let (chase, chase_why) = if q.side == Side::Buy {
        chase_limit_cell(store, market, held(Side::Buy), upper, now_ns)
    } else {
        (
            Value::Null,
            blank::not_applicable("추격 상한 가격은 매수에만 — 매도는 적은 지정가 그대로"),
        )
    };
    // The runtime keys an instrument by its venue symbol (`open_positions`, the runner's facts).
    let (playbook, playbook_why) = match (q.side, q.playbook) {
        (Side::Buy, Some(playbook)) => playbook_cell(
            store,
            &inst.symbol,
            playbook,
            q.stop_line,
            q.price.map(|price| (price, "LIMIT")),
        ),
        (Side::Buy, None) => (
            Value::Null,
            blank::not_applicable("관리 방식이 플레이북(눌림 · 돌파)이 아님 — 무효선 X 없음"),
        ),
        (Side::Sell, _) => (
            Value::Null,
            blank::not_applicable("플레이북은 매수(신규 진입)에만"),
        ),
    };
    let door = door_cell(
        state_dir.as_deref(),
        &q.account,
        &ids,
        q.side,
        q.price,
        band_limits,
    );
    // Owner ticket design 2026-10-19: the door's verdict on the whole ticket, `risk.lines`,
    // `sizing.qty_at_r` and the tick table.
    let door = ticket_door(door, &q, market, (state_dir.as_deref(), &ids), band_limits);
    let line_unit = lines::Unit::of(&unit);
    let qty_now = q.qty.map(|qty| qty.raw()).or(sized_qty);
    let (risk_lines, risk_lines_why) =
        match draft_of(&q, lot.as_ref(), qty_now, market, line_fee, &line_unit) {
            Ok(draft) => (lines::risk_lines(&draft), Value::Null),
            Err(refusal) => (Value::Null, refusal_blank(&refusal)),
        };
    let mut risk = risk;
    if let Value::Object(map) = &mut risk {
        map.insert("lines".into(), risk_lines);
        if !risk_lines_why.is_null() {
            map.insert("lines_blank_reason".into(), risk_lines_why);
        }
    }
    let mut sizing_out = sizing_out;
    sizing_out["qty_at_r"] = lines::qty_at_r(
        r_draft_of(&q, lot.as_ref(), market, line_fee, &line_unit)
            .as_ref()
            .map(|(draft, joined, held)| (draft, *joined, *held)),
    );
    let (tick_table, tick_table_why) = match stock_data::tick::tick_bands(market) {
        Ok(bands) => (
            json!({
                "market": market.code(),
                "bands": bands
                    .iter()
                    .map(|band| json!({"from": fixed(band.from), "step": fixed(band.step)}))
                    .collect::<Vec<_>>(),
            }),
            Value::Null,
        ),
        Err(error) => (
            Value::Null,
            blank::unjudgeable(
                format!("호가 단위 표를 싣지 못함 — {error}"),
                "호가 단위 표",
                "표 거부",
            ),
        ),
    };
    let mut files = Vec::new();
    files.extend(cash_file);
    files.extend(limits_file);
    let mut inputs = json!({
        "side": if q.side == Side::Buy { "BUY" } else { "SELL" },
        "price": q.price.map(fixed),
        "qty": q.qty.map(fixed),
        "qty_basis": q.r_bp.map_or_else(|| q.basis.map(Basis::code), |_| Some(RISK_R)),
        "r_bp": q.r_bp,
        "position_id": q.position_id,
        "playbook": q.playbook.map(HumanPlaybook::code),
        "stop_line": q.stop_line.map(fixed),
        "legs": lines::echo(&q.legs),
        "stops": lines::echo(&q.stops),
        "tps": lines::echo(&q.tps),
        "invalidation": q.invalidation.map(fixed),
    });
    blank::reason_nulls(&mut inputs, |key| {
        blank::not_applicable(format!("요청에 {key} 없음"))
    });
    let data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "account_id": q.account,
        "lane": lane,
        "order_type": "LIMIT",
        "inputs": inputs,
        "tick": tick,
        "tick_blank_reason": tick_why,
        "tick_table": tick_table,
        "tick_table_blank_reason": tick_table_why,
        "band": band,
        "band_blank_reason": band_why,
        "fee": fee,
        "fee_blank_reason": fee_why,
        "broker_cash": cash,
        "broker_cash_blank_reason": cash_why,
        "broker_limits": limits,
        "broker_limits_blank_reason": limits_why,
        "chase_limit": chase,
        "chase_limit_blank_reason": chase_why,
        "default_price": default_price,
        "default_price_blank_reason": default_price_why,
        "sizing": sizing_out,
        "risk": risk,
        "risk_blank_reason": risk_why,
        "playbook_zone": playbook,
        "playbook_zone_blank_reason": playbook_why,
        "door": door.as_ref().ok(),
        "door_blank_reason": door.as_ref().err(),
        "buying_power_rule": "매수 금액(수량 × 지정가 + 수수료) ≤ 장부 현금 − 예약 — 사전 검사 11",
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

    /// G2-T3 L5: the door's verdict on the request comes from the runner's rules — a limit
    /// outside today's band is the runner's `limit_in_band` refusal (before any book is read), a
    /// `SELL` and a request without a price are not judged here, a book not given is its cause.
    #[test]
    fn the_door_cell_states_the_runner_rules_verdict() {
        let px = |raw: i64| Fixed::new(raw, 0).unwrap();
        let band = Some((px(13_000), px(7_000)));
        let above = door_cell(None, "KR-PAPER-1", &[], Side::Buy, Some(px(13_100)), band).unwrap();
        assert_eq!(above["verdict"], "REFUSED");
        assert_eq!(above["code"], "LIMIT_ABOVE_UPPER_LIMIT");
        let below = door_cell(None, "KR-PAPER-1", &[], Side::Buy, Some(px(6_900)), band).unwrap();
        assert_eq!(below["code"], "LIMIT_BELOW_LOWER_LIMIT");
        let sell = door_cell(None, "KR-PAPER-1", &[], Side::Sell, Some(px(10_000)), band);
        assert_eq!(sell.unwrap_err()["code"], "NOT_APPLICABLE");
        let unpriced = door_cell(None, "KR-PAPER-1", &[], Side::Buy, None, band);
        assert_eq!(unpriced.unwrap_err()["code"], "NOT_APPLICABLE");
        // Inside the band, no book to compare the held lots with: its cause, never ALLOWED.
        let inside = door_cell(None, "KR-PAPER-1", &[], Side::Buy, Some(px(10_000)), band);
        assert_eq!(inside.unwrap_err()["cause"], "LIVE_NO_STATE_DIR");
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
        // order_type: LIMIT or none is the order (limit orders only, T2.6); MARKET is refused by
        // its own code, any other word as a field.
        let typed = |t: &str| {
            Query::parse(
                MarketId::Kr,
                &pairs(&[("account", "A"), ("side", "BUY"), ("order_type", t)]),
            )
        };
        assert!(typed("LIMIT").is_ok());
        assert!(matches!(
            typed("MARKET"),
            Err(Refused::Invalid(DESK_ORDER_MARKET_REMOVED, _))
        ));
        assert!(matches!(
            typed("STOP"),
            Err(Refused::Invalid("INVALID_FIELD", _))
        ));
        // qty_basis: SHARES with qty (or qty alone), AMOUNT with amount, CASH_PCT with pct_bp
        // 1–10000; a basis without its value, a stray value, a qty beside a server-sized basis
        // and RISK_R are refused.
        let based = |list: &[(&str, &str)]| {
            let mut all = vec![("account", "A"), ("side", "BUY")];
            all.extend_from_slice(list);
            Query::parse(MarketId::Kr, &pairs(&all))
        };
        assert_eq!(
            based(&[("qty", "10")]).unwrap().basis,
            Some(Basis::Shares(10))
        );
        assert_eq!(based(&[]).unwrap().basis, None);
        assert_eq!(
            based(&[("qty_basis", "CASH_PCT"), ("pct_bp", "2500")])
                .unwrap()
                .basis,
            Some(Basis::CashPct(2_500))
        );
        assert_eq!(
            based(&[("qty_basis", "AMOUNT"), ("amount", "500000")])
                .unwrap()
                .basis,
            Some(Basis::Amount(Fixed::new(500_000, 0).unwrap()))
        );
        for bad in [
            &[("qty_basis", "CASH_PCT")][..],
            &[("qty_basis", "CASH_PCT"), ("pct_bp", "0")],
            &[("qty_basis", "CASH_PCT"), ("pct_bp", "10001")],
            &[("qty_basis", "CASH_PCT"), ("pct_bp", "+50")],
            &[("qty_basis", "CASH_PCT"), ("pct_bp", "5000"), ("qty", "3")],
            &[("qty_basis", "AMOUNT"), ("amount", "500000.5")],
            &[("qty_basis", "AMOUNT"), ("pct_bp", "5000"), ("amount", "1")],
            &[("qty", "3"), ("pct_bp", "5000")],
            &[("qty_basis", "RISK_R")],
            &[("qty_basis", "LOTS")],
        ] {
            assert!(based(bad).is_err(), "{bad:?}");
        }
        // position_id: a lot of this account — a SELL's, or a BUY's add (no stop line, no
        // playbook: the lot's are the door's).
        let sell = |lot: &str, side: &str| {
            Query::parse(
                MarketId::Kr,
                &pairs(&[
                    ("account", "KR-PAPER-1"),
                    ("side", side),
                    ("position_id", lot),
                ]),
            )
        };
        assert_eq!(
            sell("KR-PAPER-1:LOT-1", "SELL")
                .unwrap()
                .position_id
                .as_deref(),
            Some("KR-PAPER-1:LOT-1")
        );
        assert!(sell("KR-PAPER-2:LOT-1", "SELL").is_err());
        assert!(sell("KR-PAPER-1:", "SELL").is_err());
        assert_eq!(
            sell("KR-PAPER-1:LOT-1", "BUY")
                .unwrap()
                .position_id
                .as_deref(),
            Some("KR-PAPER-1:LOT-1"),
            "a BUY on a lot is an add"
        );
        for extra in [("stop_line", "66000"), ("playbook", "PB_PULL")] {
            assert!(
                Query::parse(
                    MarketId::Kr,
                    &pairs(&[
                        ("account", "KR-PAPER-1"),
                        ("side", "BUY"),
                        ("position_id", "KR-PAPER-1:LOT-1"),
                        extra,
                    ]),
                )
                .is_err(),
                "an add takes no {extra:?}"
            );
        }
        // playbook: PB_PULL · PB_BRK · none; the stop line at the market's scale.
        let playbook = |p: &str, stop: &str| {
            Query::parse(
                MarketId::Kr,
                &pairs(&[
                    ("account", "A"),
                    ("side", "BUY"),
                    ("playbook", p),
                    ("stop_line", stop),
                ]),
            )
        };
        let pull = playbook("PB_PULL", "66000").unwrap();
        assert_eq!(pull.playbook, Some(HumanPlaybook::Pull));
        assert_eq!(pull.stop_line, Some(Fixed::new(66_000, 0).unwrap()));
        assert_eq!(playbook("none", "66000").unwrap().playbook, None);
        assert!(playbook("PB_FADE", "66000").is_err());
        assert!(playbook("PB_BRK", "66000.5").is_err());
    }

    /// A playbook's `X` is compared with the entry at the finer scale, below only when strictly so.
    #[test]
    fn x_is_below_the_entry_only_when_strictly_lower() {
        let price = |raw: i64, scale: u8| Fixed::new(raw, scale).unwrap();
        assert_eq!(below(price(66_000, 0), price(70_000, 0)), Some(true));
        assert_eq!(below(price(70_000, 0), price(70_000, 0)), Some(false));
        assert_eq!(
            below(price(1_500_300, 4), price(15_003, 2)),
            Some(false),
            "150.0300 is the entry 150.03"
        );
        assert_eq!(below(price(1_500_299, 4), price(15_003, 2)), Some(true));
    }

    /// The chase limit's and the deviation's quote is the best quote of the filling side held to
    /// the deployment's quote tolerance: none is QUOTE_ABSENT, one older than the tolerance or
    /// dated after now is QUOTE_UNUSABLE, named by its side.
    #[test]
    fn the_reservation_is_a_fresh_best_quote() {
        let now = 1_800_000_000_000_000_000;
        let ask = Fixed::new(70_000, 0).unwrap();
        let tolerance = 30_000_000_000;
        let what = "매도 1호가";
        assert_eq!(
            reservation(Some((ask, now - 5_000_000_000)), now, tolerance, what),
            Ok((ask, now - 5_000_000_000))
        );
        let (code, why) = reservation(None, now, tolerance, "매수 1호가").unwrap_err();
        assert_eq!(code, QUOTE_ABSENT);
        assert!(why.starts_with("매수 1호가"), "{why}");
        assert_eq!(
            reservation(Some((ask, now - 31_000_000_000)), now, tolerance, what)
                .unwrap_err()
                .0,
            QUOTE_UNUSABLE
        );
        assert_eq!(
            reservation(Some((ask, now + 1)), now, tolerance, what)
                .unwrap_err()
                .0,
            QUOTE_UNUSABLE
        );
        // de's worked example: KR 70,000 at 3 % is 72,100 — with no limit known, nothing clamps.
        assert_eq!(
            market_ceiling_under(MarketId::Kr, ask, 30_000, None).unwrap(),
            Fixed::new(72_100, 0).unwrap()
        );
        // 682a4d5fa: at most the session's upper limit (here 71,500), never below the ask; an
        // ask above the limit is refused.
        assert_eq!(
            market_ceiling_under(
                MarketId::Kr,
                ask,
                30_000,
                Some(Fixed::new(71_500, 0).unwrap())
            )
            .unwrap(),
            Fixed::new(71_500, 0).unwrap()
        );
        let above = market_ceiling_under(
            MarketId::Kr,
            ask,
            30_000,
            Some(Fixed::new(69_900, 0).unwrap()),
        )
        .unwrap_err();
        assert!(
            above.cause.starts_with("ASK_ABOVE_UPPER_LIMIT"),
            "{}",
            above.cause
        );
    }

    const AT: i64 = 1_800_000_000_000_000_000;

    fn won(raw: i64) -> Fixed {
        Fixed::new(raw, 0).unwrap()
    }

    /// 0.015 % of the notional rounded up to the won — a KR-like fee of one fill, either side, at
    /// its own price (70,000 → ₩11 a share, 12 shares at 66,000 → ₩119).
    fn kr_fee(_side: Side, price: Fixed, qty: i64) -> Result<Fixed, String> {
        Ok(won((price.raw() * qty * 15 + 99_999) / 100_000))
    }

    /// A new entry's stop line at `raw` won.
    fn entry_stop(raw: i64) -> Result<RiskStop, Refusal> {
        Ok(RiskStop {
            price: won(raw),
            source: STOP_LINE,
            position_id: None,
        })
    }

    fn cash(amount: i64, source: &'static str) -> Capacity {
        Capacity {
            amount: won(amount),
            unit: "KRW",
            source,
            as_of: Some("2026-10-18T00:00:00.000000Z".to_string()),
        }
    }

    fn buy_input<'a>(
        basis: Option<Basis>,
        capacity: &'a Result<Capacity, Refusal>,
        fee: Option<sizing::FeeOf<'a>>,
    ) -> SizingIn<'a> {
        SizingIn {
            market: MarketId::Kr,
            side: Side::Buy,
            basis,
            price: Some(won(70_000)),
            capacity,
            fee,
            quote: Ok((won(70_000), AT - 1_000_000_000)),
            ledger_cash: Some(cash(1_000_000, capacity::LEDGER_CASH)),
            order_cap: None,
            risk_r: None,
            now_ns: AT,
        }
    }

    /// T2.6 contract (DESK-1018 §4.1 C1, the T3.1 window's fields): a KR `BUY` of 50 % of
    /// ₩1,000,000 at 70,000 is 7 shares with the fee inside the budget; the capacity names its
    /// source and instant; the four slider steps are 1 · 3 · 7 · 14 shares; one share costs
    /// ₩70,011; the ledger cash caps the order at 14 shares (listed, not applied); the limit at
    /// the ask is no deviation; and every `null` carries its reason.
    #[test]
    fn the_sizing_cell_states_the_servers_whole_shares_and_their_basis() {
        let capacity = Ok(cash(1_000_000, capacity::LEDGER_CASH));
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let (cell, qty) = sizing_cell(&buy_input(
            Some(Basis::CashPct(5_000)),
            &capacity,
            Some(fee),
        ));
        assert_eq!(qty, Some(7));
        assert_eq!(cell["basis"], "CASH_PCT");
        assert_eq!(cell["pct_bp"], 5_000);
        assert_eq!(
            cell["capacity"],
            json!({"amount": "1000000", "unit": "KRW", "source": "LEDGER_CASH",
                   "as_of": "2026-10-18T00:00:00.000000Z"})
        );
        assert_eq!(cell["qty"], "7");
        assert_eq!(cell["notional"], "490000");
        assert_eq!(cell["fee"], "74");
        assert_eq!(cell["cash_needed"], "490074");
        assert_eq!(cell["pct_bp_effective"], 4_900);
        let steps: Vec<(u64, &str)> = cell["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["pct_bp"].as_u64().unwrap(), s["qty"].as_str().unwrap()))
            .collect();
        assert_eq!(
            steps,
            vec![(1_000, "1"), (2_500, "3"), (5_000, "7"), (10_000, "14")]
        );
        assert_eq!(cell["steps"][3]["cash_needed"], "980147");
        assert_eq!(cell["min_amount"], "70011");
        assert_eq!(
            cell["limits_applied"],
            json!([{"code": "INSUFFICIENT_BUYING_POWER", "qty_cap": "14"}])
        );
        assert_eq!(
            (
                &cell["deviation"]["bp"],
                &cell["deviation"]["ticks"],
                &cell["deviation"]["needs_confirm"],
                &cell["deviation"]["basis"]
            ),
            (&json!(0), &json!(0), &json!(false), &json!("BEST_ASK"))
        );
        assert_eq!(cell["deviation"]["aggressive"], false);
        assert!(cell["deviation"]["note"].is_string());
        assert_eq!(cell["deviation_confirm_required"], false);
        assert_eq!(
            cell["deviation"]["confirm_at"],
            json!({"bp": 300, "ticks": 10})
        );
        assert!(cell["sized_at"].is_string());
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    /// A basis the account cannot pay for one share of is `QTY_ZERO_AT_BASIS` with the one-share
    /// amount; a capacity that does not read leaves the quantity, the steps and the effective
    /// share blank with its own cause — never a zero; a stale quote leaves the deviation blank
    /// with the quote's cause; a live account's declared per-order cap is listed.
    #[test]
    fn a_sizing_cell_without_a_quantity_says_why_by_its_cause() {
        let capacity = Ok(cash(1_000_000, capacity::LEDGER_CASH));
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let (cell, qty) = sizing_cell(&buy_input(Some(Basis::CashPct(500)), &capacity, Some(fee)));
        assert_eq!(qty, None);
        assert_eq!(cell["qty"], Value::Null);
        assert_eq!(cell["qty_blank_reason"]["cause"], sizing::QTY_ZERO_AT_BASIS);
        assert!(
            cell["qty_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("70011")
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let stale: Result<Capacity, Refusal> = Err((
            sizing::CASH_STALE,
            "execd 가 정한 사용 기한이 지남".to_string(),
        ));
        let mut input = buy_input(Some(Basis::CashPct(5_000)), &stale, Some(fee));
        input.quote = Err(cause_blank(QUOTE_UNUSABLE, "매도 1호가가 40초 전 값"));
        input.order_cap = Some(won(5_000_000));
        let (cell, qty) = sizing_cell(&input);
        assert_eq!(qty, None);
        assert_eq!(cell["capacity_blank_reason"]["code"], "STALE");
        assert_eq!(cell["capacity_blank_reason"]["cause"], sizing::CASH_STALE);
        assert_eq!(cell["qty_blank_reason"]["cause"], sizing::CASH_STALE);
        assert_eq!(cell["steps"], Value::Null);
        assert_eq!(cell["steps_blank_reason"]["cause"], sizing::CASH_STALE);
        assert_eq!(cell["deviation_blank_reason"]["cause"], QUOTE_UNUSABLE);
        assert_eq!(
            cell["deviation_confirm_required"], true,
            "a distance that cannot be measured is confirmed at the door"
        );
        assert_eq!(
            cell["limits_applied"],
            json!([
                {"code": "INSUFFICIENT_BUYING_POWER", "qty_cap": "14"},
                {"code": "VENUE_ORDER_NOTIONAL_CAP", "qty_cap": "71"},
            ])
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    /// A `SELL` of 50 % of 37 sellable shares is 18, with no cash needed and no price required;
    /// the steps are of the sellable quantity; a sellable that does not read is
    /// `SELLABLE_UNKNOWN`.
    #[test]
    fn a_sell_is_sized_on_the_sellable_quantity() {
        let sellable = Ok(Capacity {
            amount: won(37),
            unit: "SHARES",
            source: capacity::BOOK_HOLDING_LESS_WORKING_SELLS,
            as_of: Some("2026-10-18T00:00:00.000000Z".to_string()),
        });
        let input = SizingIn {
            market: MarketId::Kr,
            side: Side::Sell,
            basis: Some(Basis::CashPct(5_000)),
            price: None,
            capacity: &sellable,
            fee: None,
            quote: Ok((won(70_000), AT - 1)),
            ledger_cash: None,
            order_cap: None,
            risk_r: None,
            now_ns: AT,
        };
        let (cell, qty) = sizing_cell(&input);
        assert_eq!(qty, Some(18));
        assert_eq!(cell["capacity"]["unit"], "SHARES");
        assert_eq!(cell["cash_needed_blank_reason"]["code"], "NOT_APPLICABLE");
        let steps: Vec<&str> = cell["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["qty"].as_str().unwrap())
            .collect();
        assert_eq!(steps, vec!["3", "9", "18", "37"]);
        assert_eq!(cell["limits_applied"], json!([]));
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
        let unknown: Result<Capacity, Refusal> = Err((
            sizing::SELLABLE_UNKNOWN,
            "토스 판매가능 수량이 낡음".to_string(),
        ));
        let (cell, _) = sizing_cell(&SizingIn {
            capacity: &unknown,
            ..input
        });
        assert_eq!(
            cell["capacity_blank_reason"]["cause"],
            sizing::SELLABLE_UNKNOWN
        );
        assert_eq!(cell["qty_blank_reason"]["cause"], sizing::SELLABLE_UNKNOWN);
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    // ── RISK_R (T3.1) ──────────────────────────────────────────────────────────────────────

    const HUMAN_MANUAL_100: &str =
        include_str!("../../../../../strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml");

    /// The deployed `HUMAN_MANUAL` package's IR (flat `NAV_RISK_0P5PCT_V1`), its risk budget
    /// swapped for `policy` when one is named (its tranche and loss policies kept).
    fn human_ir_on(policy: Option<&str>) -> NormalizedStrategyIr {
        let ctx = crate::packages::context(0).expect("context");
        let mut ir = stock_strategy::compile(HUMAN_MANUAL_100, &ctx)
            .expect("HUMAN_MANUAL compiles")
            .frozen
            .ir;
        if let Some(policy) = policy {
            let stock_domain::capital::CapitalPolicy::RiskBased {
                tranche_policy_ref,
                loss_definition_ref,
                ..
            } = &ir.capital_policy
            else {
                panic!("HUMAN_MANUAL is RISK_BASED");
            };
            let swapped = stock_domain::capital::CapitalPolicy::risk_based(
                policy,
                tranche_policy_ref,
                loss_definition_ref,
            )
            .expect("capital policy");
            ir.capital_policy = swapped;
        }
        ir
    }

    /// The broker's NAV of ₩20,000,000, its balance answer a second old.
    fn nav() -> AccountNav {
        AccountNav {
            amount: won(20_000_000),
            as_of: Some("2026-10-18T00:00:00.000000Z".to_string()),
            source_tr: Some("VTTC8434R".to_string()),
            age_ns: Some(1_000_000_000),
            stale: false,
            stale_why: None,
            balance: None,
        }
    }

    /// The same NAV 31 s old, past execd's valid-until.
    fn old_nav() -> AccountNav {
        AccountNav {
            age_ns: Some(31_000_000_000),
            stale: true,
            stale_why: Some("execd 가 정한 사용 기한이 지남".to_string()),
            ..nav()
        }
    }

    /// `qty_basis=RISK_R` is the preview's: `r_bp` 1–100 000 (1R = 10 000), digits only, with no
    /// `qty`, `pct_bp` or `amount` beside it; `r_bp` without RISK_R is refused; the door's rule
    /// ([`basis_of`]) still refuses RISK_R.
    #[test]
    fn risk_r_is_asked_with_its_r_multiple() {
        let based = |list: &[(&str, &str)]| {
            let mut all = vec![("account", "A"), ("side", "BUY"), ("stop_line", "66000")];
            all.extend_from_slice(list);
            Query::parse(MarketId::Kr, &pairs(&all))
        };
        let ok = based(&[("qty_basis", "RISK_R"), ("r_bp", "5000")]).unwrap();
        assert_eq!((ok.basis, ok.r_bp), (None, Some(5_000)));
        assert_eq!(
            based(&[("qty_basis", "RISK_R"), ("r_bp", "100000")])
                .unwrap()
                .r_bp,
            Some(R_BP_MAX)
        );
        for bad in [
            &[("qty_basis", "RISK_R")][..],
            &[("qty_basis", "RISK_R"), ("r_bp", "0")],
            &[("qty_basis", "RISK_R"), ("r_bp", "100001")],
            &[("qty_basis", "RISK_R"), ("r_bp", "+500")],
            &[("qty_basis", "RISK_R"), ("r_bp", "0.5")],
            &[("qty_basis", "RISK_R"), ("r_bp", "5000"), ("qty", "3")],
            &[
                ("qty_basis", "RISK_R"),
                ("r_bp", "5000"),
                ("pct_bp", "5000"),
            ],
            &[("qty_basis", "RISK_R"), ("r_bp", "5000"), ("amount", "1")],
            &[
                ("qty_basis", "CASH_PCT"),
                ("pct_bp", "5000"),
                ("r_bp", "5000"),
            ],
            &[("qty", "3"), ("r_bp", "5000")],
        ] {
            assert!(based(bad).is_err(), "{bad:?}");
        }
        let (field, _) = basis_of(Some(RISK_R), None, None, None, 0).unwrap_err();
        assert_eq!(field, "qty_basis", "the door never forms RISK_R");
        assert_eq!(r_text(5_000), "0.5");
        assert_eq!(r_text(12_500), "1.25");
        assert_eq!(r_text(20_000), "2");
        assert_eq!(r_text(-4_824), "-0.4824");
        assert_eq!(r_text(-10_000), "-1");
    }

    /// RISK_R sizes through the preview's own sizing path: 0.5 R of 1R = ₩20,000,000 × 50 bp
    /// (the flat package, `plan::risk_rate_ppm`) = ₩100,000 → ₩50,000 at a ₩4,000 stop
    /// distance (70,000 − 66,000) = 12 shares; the loss at the stop with its fees (lead decision
    /// ①) is ₩48,000 + ₩126 entry + ₩119 exit = ₩48,245 = 0.4824 R = 24 bp of NAV; the caps are
    /// listed and nothing is cut; every null has its reason. On the setup-type policy the same
    /// order is sized on T-I's 150 bp base (a person's lot is no setup pair): 1R ₩300,000 → 37
    /// shares (₩148,756 with fees) — the base at grade B, before the role.
    #[test]
    fn risk_r_sizes_r_times_the_packages_1r_over_the_stop_distance() {
        let capacity = Ok(cash(1_000_000, capacity::LEDGER_CASH));
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let flat = RiskRIn {
            r_bp: 5_000,
            stop: entry_stop(66_000),
            unit: risk_unit_from(&human_ir_on(None), nav(), MarketId::Kr, "KRW"),
        };
        let mut input = buy_input(None, &capacity, Some(fee));
        input.risk_r = Some(&flat);
        let (cell, qty) = sizing_cell(&input);
        assert_eq!(qty, Some(12), "{cell:#}");
        assert_eq!(cell["basis"], RISK_R);
        assert_eq!(cell["r_bp"], 5_000);
        let r = &cell["risk_r"];
        assert_eq!(r["r_unit"]["amount"], "100000");
        assert_eq!(r["r_unit"]["package"], "HUMAN_MANUAL@1.0.0");
        assert_eq!(r["r_unit"]["rate"]["policy_id"], "NAV_RISK_0P5PCT_V1");
        assert_eq!(r["r_unit"]["rate"]["policy_kind"], "FLAT");
        assert_eq!(r["r_unit"]["rate"]["rate_ppm"], 5_000);
        assert_eq!(r["r_unit"]["rate"]["rate_bp"], 50);
        assert_eq!(r["r_unit"]["rate"]["flat_bp"], 50);
        assert_eq!(r["r_unit"]["rate"]["basis_label"], "기준(등급 B)");
        assert_eq!(r["r_unit"]["grade_step_applied"], false);
        assert_eq!(r["r_unit"]["sector_role_applied"], false);
        assert_eq!(r["nav"]["amount"], "20000000");
        assert_eq!(r["nav"]["source"], "EXECD_BROKER_BALANCE");
        assert_eq!(r["nav"]["stale"], false);
        assert_eq!(r["stop_source"], STOP_LINE);
        assert_eq!(r["stop_distance"], "4000");
        assert_eq!(r["loss_budget"], "50000");
        assert_eq!(r["loss_at_stop"], "48245");
        assert_eq!(r["fees"], json!({"entry": "126", "exit": "119"}));
        assert_eq!(r["loss_at_stop_r_bp"], 4_824);
        assert_eq!(r["loss_at_stop_nav_bp"], 24);
        assert_eq!(r["fee_in_loss"], true);
        assert_eq!(cell["notional"], "840000");
        assert_eq!(
            cell["limits_applied"],
            json!([{"code": "INSUFFICIENT_BUYING_POWER", "qty_cap": "14"}])
        );
        assert_eq!(cell["deviation"]["bp"], 0);
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let tiers = RiskRIn {
            unit: risk_unit_from(
                &human_ir_on(Some("SETUP_TYPE_RISK_TIERS_V1")),
                nav(),
                MarketId::Kr,
                "KRW",
            ),
            ..flat.clone()
        };
        let mut input = buy_input(None, &capacity, Some(fee));
        input.risk_r = Some(&tiers);
        let (cell, qty) = sizing_cell(&input);
        assert_eq!(qty, Some(37), "{cell:#}");
        let rate = &cell["risk_r"]["r_unit"]["rate"];
        assert_eq!(rate["policy_kind"], "SETUP_TYPE_TIERS");
        assert_eq!(rate["rate_ppm"], 15_000);
        assert_eq!(rate["setup_risk_base_ppm"], 15_000);
        assert_eq!(rate["basis_label"], "기준(등급 B · 역할 전)");
        assert_eq!(cell["risk_r"]["r_unit"]["amount"], "300000");
        assert_eq!(cell["risk_r"]["loss_at_stop"], "148756");
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    /// RISK_R without a stop line is `NO_STOP_LINE`, a stop line at or over the limit
    /// `STOP_NOT_BELOW_PRICE`, a SELL `DESK_RISK_R_BUY_ONLY`, a package whose risk policy has no
    /// rate `UNSUPPORTED_RISK_BUDGET` (naming both known policies), no NAV its own cause — never
    /// a zero; the rest of the cell still answers.
    #[test]
    fn risk_r_without_its_inputs_says_which() {
        let capacity = Ok(cash(1_000_000, capacity::LEDGER_CASH));
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let unit = || risk_unit_from(&human_ir_on(None), nav(), MarketId::Kr, "KRW");
        let cause = |r: &RiskRIn, side: Side| {
            let mut input = buy_input(None, &capacity, Some(fee));
            input.side = side;
            input.risk_r = Some(r);
            let (cell, qty) = sizing_cell(&input);
            assert_eq!(qty, None, "{cell:#}");
            assert_eq!(cell["basis"], RISK_R);
            assert!(cell["capacity"].is_object(), "the capacity still reads");
            assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
            (
                cell["qty_blank_reason"]["cause"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                cell,
            )
        };
        let no_stop = RiskRIn {
            r_bp: 5_000,
            stop: Err((sizing::NO_STOP_LINE, "손절선(stop_line)이 없음".to_string())),
            unit: unit(),
        };
        let (code, cell) = cause(&no_stop, Side::Buy);
        assert_eq!(code, sizing::NO_STOP_LINE);
        assert_eq!(cell["qty_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            cell["risk_r"]["stop_line_blank_reason"]["cause"],
            sizing::NO_STOP_LINE
        );
        assert_eq!(cell["risk_r"]["r_unit"]["amount"], "100000");

        let above = RiskRIn {
            stop: entry_stop(70_000),
            ..no_stop.clone()
        };
        let (code, cell) = cause(&above, Side::Buy);
        assert_eq!(code, sizing::STOP_NOT_BELOW_PRICE);
        assert_eq!(
            cell["risk_r"]["stop_distance_blank_reason"]["cause"],
            sizing::STOP_NOT_BELOW_PRICE
        );

        let sell = RiskRIn {
            stop: entry_stop(66_000),
            ..no_stop.clone()
        };
        assert_eq!(cause(&sell, Side::Sell).0, sizing::DESK_RISK_R_BUY_ONLY);

        let unknown_policy = RiskRIn {
            unit: risk_unit_from(
                &human_ir_on(Some("NAV_RISK_9PCT_V1")),
                nav(),
                MarketId::Kr,
                "KRW",
            ),
            ..sell.clone()
        };
        let (code, cell) = cause(&unknown_policy, Side::Buy);
        assert_eq!(code, "UNSUPPORTED_RISK_BUDGET");
        let text = cell["qty_blank_reason"]["text"].as_str().unwrap();
        assert!(
            text.contains("NAV_RISK_9PCT_V1")
                && text.contains("NAV_RISK_0P5PCT_V1")
                && text.contains("SETUP_TYPE_RISK_TIERS_V1"),
            "{text}"
        );
        assert_eq!(
            cell["risk_r"]["r_unit_blank_reason"]["cause"],
            "UNSUPPORTED_RISK_BUDGET"
        );

        let no_nav = RiskRIn {
            unit: Err((
                sizing::NAV_UNKNOWN,
                "증권사 총평가금액 없음 — execd 가 신선한 잔고 응답을 싣지 않음".into(),
            )),
            ..sell.clone()
        };
        assert_eq!(cause(&no_nav, Side::Buy).0, sizing::NAV_UNKNOWN);

        // Lead decision ②: a NAV past execd's use rule sizes nothing — stated, its 1R
        // still shown with `stale`.
        let old = RiskRIn {
            unit: risk_unit_from(&human_ir_on(None), old_nav(), MarketId::Kr, "KRW"),
            ..sell
        };
        let (code, cell) = cause(&old, Side::Buy);
        assert_eq!(code, sizing::NAV_STALE);
        assert_eq!(cell["qty_blank_reason"]["code"], "STALE");
        assert_eq!(cell["risk_r"]["nav"]["stale"], true);
        assert_eq!(cell["risk_r"]["nav"]["age_ms"], 31_000);
        assert_eq!(cell["risk_r"]["nav"]["source"], "EXECD_BROKER_BALANCE");
    }

    /// The `risk` block (lead T2.6 follow-up item 1): 12 shares bought at 70,000 with the stop line
    /// at 66,000 lose ₩48,245 at the stop, fees in (₩126 at the entry, ₩119 at the exit) — 24 bp of
    /// the ₩20,000,000 NAV, 0.4824 R of the flat package's ₩100,000 1R; every null has its cause. A
    /// NAV past the age rule keeps the loss and flags it `stale` with `NAV_STALE`; no fee schedule
    /// states no loss (`FEE_REFUSED`), no stop line `NO_STOP_LINE`, no shares the quantity's
    /// reason — never a zero; a `SELL` has no block.
    #[test]
    fn the_risk_block_states_the_loss_at_the_stop_with_its_fees() {
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let stop = entry_stop(66_000);
        let unit = risk_unit_from(&human_ir_on(None), nav(), MarketId::Kr, "KRW");
        let input = RiskIn {
            side: Side::Buy,
            price: Some(won(70_000)),
            qty: Some((12, "QTY")),
            stop: &stop,
            lot: None,
            fee: Some(fee),
            unit: &unit,
            currency: "KRW",
        };
        let (cell, why) = risk_cell(&input);
        assert_eq!(why, Value::Null);
        assert_eq!(cell["scope"], SCOPE_ORDER, "{cell:#}");
        assert_eq!(cell["lot"], Value::Null);
        assert_eq!(cell["lot_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(cell["stop"]["price"], "66000", "{cell:#}");
        assert_eq!(cell["stop"]["source"], STOP_LINE);
        assert_eq!(
            cell["stop"]["position_id_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        assert_eq!(
            (&cell["qty"], &cell["qty_source"]),
            (&json!("12"), &json!("QTY"))
        );
        assert_eq!(cell["stop_distance"], "4000");
        assert_eq!(cell["loss_at_stop"], "48245");
        assert_eq!(cell["fees"], json!({"entry": "126", "exit": "119"}));
        assert_eq!(cell["fee_in_loss"], true);
        assert_eq!(cell["currency"], "KRW");
        assert_eq!(cell["loss_at_stop_nav_bp"], 24);
        assert_eq!(cell["loss_at_stop_r_bp"], 4_824);
        assert_eq!(cell["loss_at_stop_r"], "0.4824");
        assert_eq!(cell["r_unit"]["amount"], "100000");
        assert_eq!(cell["nav"]["amount"], "20000000");
        assert_eq!(cell["stale"], false);
        assert!(cell.get("stale_cause").is_none());
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let old = risk_unit_from(&human_ir_on(None), old_nav(), MarketId::Kr, "KRW");
        let (cell, _) = risk_cell(&RiskIn {
            unit: &old,
            ..input
        });
        assert_eq!(cell["loss_at_stop"], "48245", "the loss needs no NAV");
        assert_eq!(cell["stale"], true);
        assert_eq!(cell["nav"]["stale"], true);
        assert_eq!(
            (&cell["stale_cause"]["code"], &cell["stale_cause"]["cause"]),
            (&json!("STALE"), &json!(sizing::NAV_STALE))
        );

        let (cell, _) = risk_cell(&RiskIn { fee: None, ..input });
        assert_eq!(cell["loss_at_stop"], Value::Null);
        assert_eq!(
            cell["loss_at_stop_blank_reason"]["cause"],
            sizing::FEE_REFUSED
        );
        assert_eq!(
            cell["loss_at_stop_r_bp_blank_reason"]["cause"],
            sizing::FEE_REFUSED
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let no_stop: Result<RiskStop, Refusal> =
            Err((sizing::NO_STOP_LINE, "손절선이 없음".to_string()));
        let (cell, _) = risk_cell(&RiskIn {
            stop: &no_stop,
            ..input
        });
        assert_eq!(cell["stop_blank_reason"]["cause"], sizing::NO_STOP_LINE);
        assert_eq!(
            cell["loss_at_stop_blank_reason"]["cause"],
            sizing::NO_STOP_LINE
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let (cell, _) = risk_cell(&RiskIn { qty: None, ..input });
        assert_eq!(cell["loss_at_stop_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let (cell, why) = risk_cell(&RiskIn {
            side: Side::Sell,
            ..input
        });
        assert_eq!(cell, Value::Null);
        assert_eq!(why["code"], "NOT_APPLICABLE");
    }

    /// An add's stop is the lot's, read from the runner's book: a book that does not read is its
    /// cause (`RUNTIME_UNREADABLE`), never a guessed stop.
    #[test]
    fn an_adds_stop_is_the_lots_or_its_cause() {
        let missing = Path::new("Z:/no-such-runtime-state-6e");
        let (cause, _) = lot_stop(missing, "KR-PAPER-1", "KR-PAPER-1:LOT-1", &[]).unwrap_err();
        assert_eq!(cause, "RUNTIME_UNREADABLE");
        let q = Query::parse(
            MarketId::Kr,
            &pairs(&[
                ("account", "KR-PAPER-1"),
                ("side", "BUY"),
                ("position_id", "KR-PAPER-1:LOT-1"),
            ]),
        )
        .unwrap();
        let (stop, lot) = risk_stop(Some(missing), &q, &[]);
        assert_eq!(stop.unwrap_err().0, "RUNTIME_UNREADABLE");
        assert_eq!(
            lot.expect("an add has a lot").unwrap_err().0,
            "RUNTIME_UNREADABLE",
            "the lot's read refusal is the stop's"
        );
    }

    /// An add's lot stop at `raw` won.
    fn lot_stop_at(raw: i64) -> Result<RiskStop, Refusal> {
        Ok(RiskStop {
            price: won(raw),
            source: LOT_STRUCTURAL_STOP,
            position_id: Some("KR-PAPER-1:lot-1".to_string()),
        })
    }

    /// An add's lot holding 10 shares at the exact cost ₩700,000 (average 70,000), with
    /// `entry_fee` still on them.
    fn held_book(entry_fee: Result<Fixed, Refusal>) -> Result<LotBook, Refusal> {
        Ok(LotBook {
            position_id: "KR-PAPER-1:lot-1".to_string(),
            held_qty: 10,
            held_cost: won(700_000),
            held_avg_price: won(70_000),
            held_entry_fee: entry_fee,
            lines: Err("the test's lot has no runner record".to_string()),
        })
    }

    /// Owner answer 2026-10-18 evening ③ — "손절 나갔을 때 시드 대비 몇 %" of an add is the whole
    /// lot's: 10 held (₩700,000, ₩105 of entry fee on them) + 5 at 72,000 (₩54 fee), all 15 at the
    /// lot stop 66,000 (exit fee ₩149) lose ₩70,308 — 35 bp of the ₩20,000,000 NAV, 0.703 R of
    /// the ₩100,000 1R (`scope: LOT_AFTER_ADD`, the parts in `lot`); a stop at 71,000, above the
    /// lot's break-even, keeps ₩4,681 (−4,681, −2 bp, −0.0468 R, signed and never refused); a
    /// limit at or below the lot stop still states the lot's (₩35,303 at 65,000) while the
    /// order's own distance says why it has none; a NAV past the age rule keeps the number and
    /// flags it; a lot that does not read, or whose held entry fee the journal does not state, is
    /// that cause — never a zero or a loss without the held fee. Every null has its reason.
    #[test]
    fn an_adds_risk_block_states_the_whole_lots_loss_after_it() {
        let fee: sizing::FeeOf<'_> = &kr_fee;
        let stop = lot_stop_at(66_000);
        let book = held_book(Ok(won(105)));
        let unit = risk_unit_from(&human_ir_on(None), nav(), MarketId::Kr, "KRW");
        let input = RiskIn {
            side: Side::Buy,
            price: Some(won(72_000)),
            qty: Some((5, "QTY")),
            stop: &stop,
            lot: Some(&book),
            fee: Some(fee),
            unit: &unit,
            currency: "KRW",
        };
        let (cell, why) = risk_cell(&input);
        assert_eq!(why, Value::Null);
        assert_eq!(cell["scope"], SCOPE_LOT_AFTER_ADD, "{cell:#}");
        assert_eq!(cell["stop"]["source"], LOT_STRUCTURAL_STOP);
        assert_eq!(cell["stop"]["position_id"], "KR-PAPER-1:lot-1");
        assert_eq!(
            (&cell["qty"], &cell["qty_source"]),
            (&json!("5"), &json!("QTY"))
        );
        assert_eq!(cell["stop_distance"], "6000");
        assert_eq!(cell["loss_at_stop"], "70308");
        assert_eq!(cell["fees"], json!({"entry": "159", "exit": "149"}));
        assert_eq!(cell["fee_in_loss"], true);
        assert_eq!(cell["loss_at_stop_nav_bp"], 35);
        assert_eq!(cell["loss_at_stop_r_bp"], 7_030);
        assert_eq!(cell["loss_at_stop_r"], "0.703");
        assert_eq!(
            cell["lot"],
            json!({
                "position_id": "KR-PAPER-1:lot-1",
                "held_qty": "10",
                "held_cost": "700000",
                "held_avg_price": "70000",
                "held_entry_fee": "105",
                "add_qty": "5",
                "add_entry_fee": "54",
                "qty_after": "15",
            })
        );
        assert_eq!(cell["formula"], LOT_LOSS_FORMULA);
        assert_eq!(cell["stale"], false);
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let above = lot_stop_at(71_000);
        let (cell, _) = risk_cell(&RiskIn {
            stop: &above,
            ..input
        });
        assert_eq!(cell["loss_at_stop"], "-4681", "{cell:#}");
        assert_eq!(cell["fees"], json!({"entry": "159", "exit": "160"}));
        assert_eq!(cell["loss_at_stop_nav_bp"], -2);
        assert_eq!(cell["loss_at_stop_r_bp"], -468);
        assert_eq!(cell["loss_at_stop_r"], "-0.0468");
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let (cell, _) = risk_cell(&RiskIn {
            price: Some(won(65_000)),
            ..input
        });
        assert_eq!(cell["loss_at_stop"], "35303", "{cell:#}");
        assert_eq!(cell["stop_distance"], Value::Null);
        assert_eq!(
            cell["stop_distance_blank_reason"]["cause"],
            sizing::STOP_NOT_BELOW_PRICE
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let old = risk_unit_from(&human_ir_on(None), old_nav(), MarketId::Kr, "KRW");
        let (cell, _) = risk_cell(&RiskIn {
            unit: &old,
            ..input
        });
        assert_eq!(cell["loss_at_stop"], "70308", "the loss needs no NAV");
        assert_eq!(cell["loss_at_stop_nav_bp"], 35);
        assert_eq!(cell["stale"], true);
        assert_eq!(
            (&cell["stale_cause"]["code"], &cell["stale_cause"]["cause"]),
            (&json!("STALE"), &json!(sizing::NAV_STALE))
        );

        let unknown: Refusal = (LOT_UNKNOWN, "러너 장부에 이 계좌의 로트가 없음".to_string());
        let (no_stop, no_book) = (Err(unknown.clone()), Err(unknown));
        let (cell, why) = risk_cell(&RiskIn {
            stop: &no_stop,
            lot: Some(&no_book),
            ..input
        });
        assert_eq!(why, Value::Null);
        assert_eq!(cell["scope"], SCOPE_LOT_AFTER_ADD);
        assert_eq!(cell["loss_at_stop"], Value::Null);
        assert_eq!(cell["loss_at_stop_blank_reason"]["cause"], LOT_UNKNOWN);
        assert_eq!(
            cell["loss_at_stop_nav_bp_blank_reason"]["cause"],
            LOT_UNKNOWN
        );
        assert_eq!(cell["lot_blank_reason"]["cause"], LOT_UNKNOWN);
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let unread = held_book(Err((
            DESK_LOT_ENTRY_FEE_UNREAD,
            "로트 원장에 로트가 없음".to_string(),
        )));
        let (cell, _) = risk_cell(&RiskIn {
            lot: Some(&unread),
            ..input
        });
        assert_eq!(
            cell["loss_at_stop"],
            Value::Null,
            "no loss without the held fee"
        );
        assert_eq!(
            cell["loss_at_stop_blank_reason"]["cause"],
            DESK_LOT_ENTRY_FEE_UNREAD
        );
        assert_eq!(cell["lot"]["held_qty"], "10");
        assert_eq!(
            cell["lot"]["held_entry_fee_blank_reason"]["cause"],
            DESK_LOT_ENTRY_FEE_UNREAD
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let (cell, _) = risk_cell(&RiskIn { qty: None, ..input });
        assert_eq!(cell["loss_at_stop_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            cell["lot"]["add_qty_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());

        let desk = stock_reasons::Owner::from_id("desk").expect("the desk owner");
        assert!(
            stock_reasons::Reason::parse(desk, DESK_LOT_ENTRY_FEE_UNREAD).is_some(),
            "the held-fee cause is a registered desk reason"
        );
    }

    /// The window's starting limit is the filling side's best quote, with its side, source and
    /// instant; a quote that does not hold is its own cause.
    #[test]
    fn the_default_price_is_the_filling_sides_best_quote() {
        let (cell, why) = default_price_cell(Side::Buy, &Ok((won(70_100), AT - 2_000_000_000)), AT);
        assert_eq!(why, Value::Null);
        assert_eq!(
            (
                &cell["price"],
                &cell["side"],
                &cell["basis"],
                &cell["source"]
            ),
            (
                &json!("70100"),
                &json!("ASK"),
                &json!("BEST_ASK"),
                &json!("COLLECTOR_LIVE_QUOTE")
            )
        );
        assert_eq!(cell["age_ms"], 2_000);
        assert!(cell["observed_at"].is_string());
        let (cell, _) = default_price_cell(Side::Sell, &Ok((won(70_000), AT)), AT);
        assert_eq!(
            (&cell["side"], &cell["basis"]),
            (&json!("BID"), &json!("BEST_BID"))
        );
        let (cell, why) = default_price_cell(
            Side::Buy,
            &Err(cause_blank(QUOTE_ABSENT, "매도 1호가 없음")),
            AT,
        );
        assert_eq!(cell, Value::Null);
        assert_eq!(why["cause"], QUOTE_ABSENT);
    }

    /// The tick cell is the exchange grid's own answer (KRX 50,000–200,000 = 100 won): `prev` /
    /// `next` are the nearest grid points strictly below and above, each in its own band — at
    /// ₩50,000 one step down is 49,950 (the 50-won band), one up 50,100; at $1.0000 one step down
    /// is $0.9999 (the sub-dollar grid), one up $1.01; the lowest price has no `prev`, with why.
    #[test]
    fn the_tick_cell_states_the_grid_around_the_price() {
        let (cell, why) = tick(MarketId::Kr, Some(Fixed::new(71_250, 0).unwrap()));
        assert_eq!(why, Value::Null);
        assert_eq!(cell["size"], "100");
        assert_eq!(cell["aligned"], false);
        assert_eq!(cell["down"], "71200");
        assert_eq!(cell["up"], "71300");
        assert_eq!(
            (&cell["prev"], &cell["next"]),
            (&json!("71200"), &json!("71300"))
        );
        let at = |market: MarketId, raw: i64, scale: u8| {
            let (cell, _) = tick(market, Some(Fixed::new(raw, scale).unwrap()));
            (cell["prev"].clone(), cell["next"].clone())
        };
        assert_eq!(
            at(MarketId::Kr, 50_000, 0),
            (json!("49950"), json!("50100"))
        );
        assert_eq!(
            at(MarketId::Kr, 49_950, 0),
            (json!("49900"), json!("50000"))
        );
        assert_eq!(at(MarketId::Kr, 2_000, 0), (json!("1999"), json!("2005")));
        assert_eq!(
            at(MarketId::Us, 10_000, 4),
            (json!("0.9999"), json!("1.0100"))
        );
        assert_eq!(
            at(MarketId::Us, 1_500_300, 4),
            (json!("150.0200"), json!("150.0400"))
        );
        let (lowest, _) = tick(MarketId::Kr, Some(Fixed::new(1, 0).unwrap()));
        assert_eq!(lowest["prev"], Value::Null);
        assert_eq!(lowest["prev_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(lowest["next"], "2");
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

    /// Owner ticket design 2026-10-19 (T2 contract §C): a ticket's query — repeated
    /// `leg=<price>:<qty>` (the first the order: its price the limit, its shares the quantity),
    /// `stop=` (highest first, the lowest the stop line), `tp=` (nearest first), `invalidation=` —
    /// and the shapes it refuses: a `qty` beside legs, a `price` other than the first leg's, lines
    /// without legs, `stop` beside `stop_line`, an add's own lines, a malformed line, a sixth leg.
    #[test]
    fn a_tickets_query_states_its_legs_and_lines() {
        let ticket = |extra: &[(&str, &str)]| {
            let mut all = vec![("account", "KR-PAPER-1"), ("side", "BUY")];
            all.extend_from_slice(extra);
            Query::parse(MarketId::Kr, &pairs(&all))
        };
        let q = ticket(&[
            ("leg", "70000:10"),
            ("leg", "69000:10"),
            ("stop", "66000:15"),
            ("stop", "67000:5"),
            ("tp", "76000:5"),
            ("tp", "74000:10"),
            ("invalidation", "68000"),
        ])
        .unwrap();
        assert_eq!(q.price, Some(won(70_000)));
        assert_eq!(q.qty, Some(won(10)));
        assert_eq!(q.basis, Some(Basis::Shares(10)));
        assert_eq!(q.legs.len(), 2);
        assert_eq!(
            q.stops
                .iter()
                .map(|line| line.price.raw())
                .collect::<Vec<_>>(),
            vec![67_000, 66_000]
        );
        assert_eq!(
            q.stop_line,
            Some(won(66_000)),
            "the lowest line is the stop"
        );
        assert_eq!(
            q.tps
                .iter()
                .map(|line| line.price.raw())
                .collect::<Vec<_>>(),
            vec![74_000, 76_000]
        );
        assert_eq!(q.invalidation, Some(won(68_000)));
        assert!(ticket(&[("leg", "70000:10"), ("price", "70000")]).is_ok());
        for refused in [
            vec![("leg", "70000:10"), ("qty", "10")],
            vec![("leg", "70000:10"), ("price", "70100")],
            vec![("price", "70000"), ("qty", "10"), ("stop", "66000:10")],
            vec![
                ("leg", "70000:10"),
                ("stop", "66000:10"),
                ("stop_line", "66000"),
            ],
            vec![
                ("leg", "70000:10"),
                ("position_id", "KR-PAPER-1:LOT-1"),
                ("stop", "66000:10"),
            ],
            vec![("leg", "70000")],
            vec![("leg", "70000:1.5")],
            vec![
                ("leg", "70000:1"),
                ("leg", "69000:1"),
                ("leg", "68000:1"),
                ("leg", "67000:1"),
                ("leg", "66000:1"),
                ("leg", "65000:1"),
            ],
        ] {
            assert!(ticket(&refused).is_err(), "{refused:?}");
        }
    }

    /// The door judges the whole ticket by the runtime's own rules (T2 contract §C): stop shares
    /// that are not every leg's (`EXEC_LINE_QTY_MISMATCH`), a leg off the tick grid
    /// (`EXEC_LINE_OFF_TICK`), each `judged: TICKET`; a sound ticket goes on to the held lots'
    /// rules at its lowest leg (no book here: that cause); the one-order form is the order's verdict.
    #[test]
    fn the_door_judges_the_whole_ticket() {
        let allowed =
            || -> Result<Value, Value> { Ok(json!({"verdict": "ALLOWED", "code": null})) };
        let judged = |extra: &[(&str, &str)]| {
            let mut all = vec![("account", "KR-PAPER-1"), ("side", "BUY")];
            all.extend_from_slice(extra);
            let q = Query::parse(MarketId::Kr, &pairs(&all)).unwrap();
            ticket_door(allowed(), &q, MarketId::Kr, (None, &[]), None)
        };
        let mismatch = judged(&[
            ("leg", "70000:10"),
            ("leg", "69000:10"),
            ("stop", "66000:15"),
        ])
        .unwrap();
        assert_eq!(mismatch["verdict"], "REFUSED");
        assert_eq!(mismatch["code"], "EXEC_LINE_QTY_MISMATCH");
        assert_eq!(mismatch["judged"], "TICKET");
        let off_tick = judged(&[
            ("leg", "70000:10"),
            ("leg", "69050:10"),
            ("stop", "66000:20"),
        ])
        .unwrap();
        assert_eq!(off_tick["code"], "EXEC_LINE_OFF_TICK");
        let sound = judged(&[
            ("leg", "70000:10"),
            ("leg", "69000:10"),
            ("stop", "67000:5"),
            ("stop", "66000:15"),
            ("tp", "74000:10"),
        ]);
        assert_eq!(sound.unwrap_err()["cause"], "LIVE_NO_STATE_DIR");
        let simple = judged(&[("price", "70000"), ("qty", "10"), ("stop_line", "66000")]).unwrap();
        assert_eq!(simple["verdict"], "ALLOWED");
        assert!(simple.get("judged").is_none(), "the order's own verdict");
    }
}
