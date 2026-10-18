//! `ui.portfolio_risk.v1` — `GET /api/v1/runtime/portfolio-risk?market=KR|US[&account=]`
//! (`plan/impl/DESK-1018.md` §3.3 C3, f1 2026-10-18): the account's holdings seen as one book —
//! sector exposure, portfolio beta and beta-adjusted exposure, the holdings' pairwise correlation,
//! and today's P&L per instrument. Read on request.
//!
//! | value | source |
//! |---|---|
//! | holdings · marks · NAV | `ui.runtime_portfolio.v1` of the same account ([`super::review::portfolio_for`]: lot `qty`, `valuation.market_value`, `valuation.mark{price, source, as_of, status}`, account `valuation.nav_mark`) |
//! | fills (side, qty, price, fee, instant) | the account's `LotLedger` replayed from `execution_lot_events` ([`super::review::ledger`]) · the lot event's price · execd `fills.occurred_at_ns` of the broker fill |
//! | daily closes · benchmark · sector | the atlas index (lake completed `D1` closes knowable now, the benchmark registry's instrument, the map's sector group: KR the KIS industry, US the sector of `US_SECTOR_SOURCE` — `atlas::us_reference`) |
//! | today's session and the session before it | the deployment's exchange calendar (`ShadowConfig::market_calendar`) |
//!
//! # The numbers
//!
//! * `weight_bp` = the instrument's market value ÷ the valued holdings' total; sectors sum it.
//! * `beta` = `stock_data::factor::compute_market_risk_f64` over the instrument's and the
//!   benchmark's closes on their common sessions (the kernel's window and minimum) — the kernel
//!   the stage-1 analysis reports. Portfolio beta = Σ weight × beta over the holdings with one
//!   (coverage in bp); beta-adjusted exposure = Σ market value × beta ÷ NAV (IBKR's "Beta Delta
//!   Dollars % NLV", DESK-1018 §1.2).
//! * `correlation` = Pearson's r of daily close-to-close returns over the last [`CORR_WINDOW`]
//!   common sessions of a pair, `null` below [`CORR_MIN`] (`[U]`, DESK-1018 §6.1); at most
//!   [`CORR_MAX`] holdings, largest first.
//! * `day` = the brokers' 일간 손익 (lead 2026-10-18), per fill: the session `D` is today's
//!   trading day (else the last completed one — a weekend shows Friday), its base = the last
//!   completed session before `D` and that session's completed `D1` close. Shares held at the
//!   base close are `prev_qty`; `D`'s fills run in time order — a sell takes the base shares
//!   first, then `D`'s buys first-in-first-out, realizing qty × (sell − reference) with the
//!   reference = the base close for a base share, the buy price for a share bought on `D`; what
//!   is left is marked at the mark the same way. Gross of fees; `D`'s allocated fees beside it.
//!   Nothing is filled in: a fill without an instant, a missing price, a base close the lake
//!   does not hold yet or no mark leaves the instrument's `day` empty with that reason.
//!
//! No score, no grade: values and the rules that made them.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, TimeZone};
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::factor::{MARKET_RISK_MIN_OBS, MARKET_RISK_WINDOW_DAYS, compute_market_risk_f64};
use stock_domain::market::MarketId;

use super::read::{self, Defect};
use super::review;
use super::{Answer, Refused, sql_refused};
use crate::surface_http::atlas::AtlasIndex;
use crate::surface_http::atlas::lake::{date_number, usable_closes};
use crate::surface_http::blank;
use crate::surface_http::materializer::Store;

/// `ui.portfolio_risk.v1`.
pub const PORTFOLIO_RISK: &str = "ui.portfolio_risk.v1";
/// Returns a correlation reads (`[U]`).
pub const CORR_WINDOW: usize = 60;
/// Fewer common returns than this = no correlation (`[U]`).
pub const CORR_MIN: usize = 40;
/// Holdings the matrix carries, largest market value first.
pub const CORR_MAX: usize = 20;
/// Quantities below this are zero (the ledger's fixed-point shares read as `f64`).
const QTY_EPS: f64 = 1e-9;

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

fn share_bp(part: f64, whole: f64) -> Option<i64> {
    (whole > 0.0).then(|| (part / whole * 10_000.0).round() as i64)
}

fn ymd(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

// ── today's P&L ─────────────────────────────────────────────────────────────

/// One ledger fill of an instrument as the day's P&L reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct DayFill {
    /// A sell (else a buy).
    pub sell: bool,
    /// Shares.
    pub qty: f64,
    /// The lot event's price.
    pub price: Option<f64>,
    /// The fee allocated to the fill.
    pub fee: f64,
    /// The broker fill's instant.
    pub at_ns: Option<i64>,
}

/// The day's P&L of one instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    /// Shares held at the base close.
    pub prev_qty: f64,
    /// Shares bought on the session.
    pub bought: f64,
    /// Shares sold on the session.
    pub sold: f64,
    /// Σ qty × (sell − reference) of the session's sells.
    pub realized: f64,
    /// Σ qty × (mark − reference) of the shares still held.
    pub unrealized: f64,
    /// Fees allocated to the session's fills.
    pub fees: f64,
}

impl Day {
    /// Realized + unrealized, before fees.
    pub fn gross(&self) -> f64 {
        self.realized + self.unrealized
    }
}

/// [`Day`] of `fills` on session `day` (`date_of` = an instant's exchange-local date), against
/// the base close `base` and the mark `mark` — or why it cannot be told.
pub fn day_pnl(
    fills: &[DayFill],
    day: NaiveDate,
    date_of: impl Fn(i64) -> NaiveDate,
    base: Result<f64, String>,
    mark: Option<f64>,
) -> Result<Day, String> {
    let mut dated: Vec<(i64, NaiveDate, &DayFill)> = Vec::with_capacity(fills.len());
    for f in fills {
        let Some(at) = f.at_ns else {
            return Err(
                "체결 시각이 없는 체결이 있음 — 기준 세션 보유와 오늘 체결을 나누지 못함".into(),
            );
        };
        dated.push((at, date_of(at), f));
    }
    dated.sort_by_key(|(at, ..)| *at);
    if let Some((_, later, _)) = dated.iter().find(|(_, d, _)| *d > day) {
        return Err(format!(
            "세션 {day} 뒤({later})의 체결이 있음 — 원장과 달력이 어긋남"
        ));
    }
    let prev_qty: f64 = dated
        .iter()
        .filter(|(_, d, _)| *d < day)
        .map(|(_, _, f)| if f.sell { -f.qty } else { f.qty })
        .sum();
    if prev_qty < -QTY_EPS {
        return Err("기준 세션까지 매도가 매수를 넘음 — 원장 불일치".into());
    }
    let prev_qty = prev_qty.max(0.0);
    let base_close = if prev_qty > QTY_EPS {
        Some(base?)
    } else {
        None
    };
    let mut prev_left = prev_qty;
    let mut bought_today: Vec<(f64, f64)> = Vec::new();
    let mut out = Day {
        prev_qty,
        bought: 0.0,
        sold: 0.0,
        realized: 0.0,
        unrealized: 0.0,
        fees: 0.0,
    };
    for (_, _, f) in dated.iter().filter(|(_, d, _)| *d == day) {
        let Some(price) = f.price else {
            return Err("오늘 체결의 가격이 원장에 없음".into());
        };
        out.fees += f.fee;
        if !f.sell {
            out.bought += f.qty;
            bought_today.push((f.qty, price));
            continue;
        }
        out.sold += f.qty;
        let mut left = f.qty;
        if let Some(close) = base_close
            && prev_left > QTY_EPS
        {
            let take = left.min(prev_left);
            out.realized += take * (price - close);
            prev_left -= take;
            left -= take;
        }
        while left > QTY_EPS {
            let Some(first) = bought_today.first_mut() else {
                return Err("오늘 매도가 보유를 넘음 — 원장 불일치".into());
            };
            let take = left.min(first.0);
            out.realized += take * (price - first.1);
            first.0 -= take;
            left -= take;
            if first.0 <= QTY_EPS {
                bought_today.remove(0);
            }
        }
    }
    let left_today: f64 = bought_today.iter().map(|(q, _)| q).sum();
    if prev_left + left_today > QTY_EPS {
        let Some(mark) = mark else {
            return Err("러너 기준가(mark) 없음 — 남은 보유를 평가하지 못함".into());
        };
        out.unrealized = base_close.map_or(0.0, |close| prev_left * (mark - close))
            + bought_today
                .iter()
                .map(|(q, p)| q * (mark - p))
                .sum::<f64>();
    }
    Ok(out)
}

/// The session the day's P&L is of and the completed session before it, from `calendar` at
/// `now_ns`: today when it trades, else the last completed session (a weekend shows Friday).
pub fn sessions_at(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    now_ns: i64,
) -> Result<(NaiveDate, NaiveDate), String> {
    let unknown = |e: stock_data::error::KernelError| format!("거래소 달력이 답하지 못함 — {e}");
    let day = match calendar.trading_day(now_ns).map_err(unknown)? {
        Some(today) => today.date,
        None => calendar
            .latest_completed_session(now_ns)
            .map_err(unknown)?
            .ok_or_else(|| "거래소 달력에 완료된 세션 없음".to_string())?,
    };
    let midnight = day
        .and_hms_opt(0, 0, 0)
        .and_then(|local| market_tz(market).from_local_datetime(&local).earliest())
        .and_then(|at| at.timestamp_nanos_opt())
        .ok_or_else(|| format!("{day} 자정 시각을 세지 못함"))?;
    let base = calendar
        .latest_completed_session(midnight)
        .map_err(unknown)?
        .ok_or_else(|| format!("거래소 달력에 {day} 전 완료 세션 없음"))?;
    Ok((day, base))
}

// ── correlation ─────────────────────────────────────────────────────────────

/// Daily returns keyed by the session they end on.
fn returns(closes: &BTreeMap<u32, f64>) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::new();
    let mut prev: Option<f64> = None;
    for (date, close) in closes {
        if let Some(p) = prev
            && p > 0.0
        {
            out.insert(*date, close / p - 1.0);
        }
        prev = Some(*close);
    }
    out
}

/// Pearson's r over the last `window` common keys, `None` below `min` pairs or with no spread.
pub fn pearson(
    a: &BTreeMap<u32, f64>,
    b: &BTreeMap<u32, f64>,
    window: usize,
    min: usize,
) -> Option<f64> {
    let common: Vec<(f64, f64)> = a
        .iter()
        .filter_map(|(d, x)| b.get(d).map(|y| (*x, *y)))
        .collect();
    let take = &common[common.len().saturating_sub(window)..];
    let n = take.len();
    if n < min.max(2) {
        return None;
    }
    let (sx, sy) = take
        .iter()
        .fold((0.0, 0.0), |(sx, sy), (x, y)| (sx + x, sy + y));
    let (mx, my) = (sx / n as f64, sy / n as f64);
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in take {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx) * (x - mx);
        syy += (y - my) * (y - my);
    }
    (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx.sqrt() * syy.sqrt()))
}

/// Closes of `a` and `b` on their common sessions, oldest first.
fn aligned(a: &BTreeMap<u32, f64>, b: &BTreeMap<u32, f64>) -> (Vec<f64>, Vec<f64>) {
    a.iter()
        .filter_map(|(d, x)| b.get(d).map(|y| (*x, *y)))
        .unzip()
}

// ── the model ───────────────────────────────────────────────────────────────

/// One instrument of the account: its open lots summed.
#[derive(Default)]
struct Held {
    symbol: Option<String>,
    name: Value,
    qty: f64,
    market_value: Option<f64>,
    unvalued_lots: usize,
    mark: Value,
}

/// What the ledger read gave: fills per instrument and why there are none.
#[derive(Default)]
pub struct Fills {
    /// `instrument_id → fills`.
    pub by_instrument: BTreeMap<String, Vec<DayFill>>,
    /// `instrument_id → symbol` of the instruments the ledger names.
    pub symbols: BTreeMap<String, String>,
    /// Why the ledger gave no fills (no account, unreadable execd database).
    pub blank: Option<String>,
    /// Instruments whose events do not replay.
    pub defects: Vec<Defect>,
}

/// The day's sessions (the session, its base) or why there are none.
pub type Sessions = Result<(NaiveDate, NaiveDate), String>;

/// The model of `market`'s account from its portfolio document, its ledger fills, the day's
/// sessions and the atlas index at `now_ns`.
pub fn model_of(
    portfolio: &Value,
    fills: &Fills,
    sessions: &Sessions,
    index: &AtlasIndex,
    market: &str,
    now_ns: i64,
) -> Value {
    let tz = market_tz(if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    });
    // Open lots summed per instrument.
    let mut held: BTreeMap<String, Held> = BTreeMap::new();
    for row in portfolio["holdings"].as_array().into_iter().flatten() {
        if row["held"].as_bool() != Some(true) {
            continue;
        }
        let Some(id) = row["instrument_id"].as_str() else {
            continue;
        };
        let h = held.entry(id.to_string()).or_default();
        if h.symbol.is_none() {
            h.symbol = row["symbol"].as_str().map(str::to_string);
        }
        if h.name.is_null() {
            h.name = row["name"].clone();
        }
        h.qty += num(&row["qty"]).unwrap_or(0.0);
        match num(&row["valuation"]["market_value"]) {
            Some(mv) => h.market_value = Some(h.market_value.unwrap_or(0.0) + mv),
            None => h.unvalued_lots += 1,
        }
        if h.mark.is_null() {
            h.mark = row["valuation"]["mark"].clone();
        }
    }
    let nav = num(&portfolio["valuation"]["nav_mark"]);
    let graph = if market == "US" { &index.us } else { &index.kr };
    let series = index.tree.series.get(market);
    let closes_of = |code: &str| -> Option<BTreeMap<u32, f64>> {
        let rows = series?.get(code)?;
        let (closes, _) = usable_closes(rows, now_ns);
        (!closes.is_empty()).then_some(closes)
    };
    let bench_id = index
        .tree
        .market(market)
        .and_then(|m| m.benchmark["instrument_id"].as_str().map(str::to_string));
    let bench = bench_id.as_deref().and_then(closes_of);
    let valued = |h: &Held| h.market_value.filter(|_| h.unvalued_lots == 0);
    let total_mv: f64 = held.values().filter_map(valued).sum();

    // Today's P&L of every instrument held now or filled on the session.
    let mut day_ids: BTreeSet<String> = held.keys().cloned().collect();
    if let Ok((day, _)) = sessions {
        for (id, list) in &fills.by_instrument {
            let filled_today = list.iter().any(|f| {
                f.at_ns
                    .is_some_and(|at| local_datetime(at, tz).date_naive() == *day)
            });
            if filled_today {
                day_ids.insert(id.clone());
            }
        }
    }
    let day_of =
        |id: &str, symbol: Option<&str>, mark: Option<f64>| -> Result<(Day, Value), String> {
            if let Some(reason) = &fills.blank {
                return Err(reason.clone());
            }
            let (day, base) = sessions.as_ref().map_err(Clone::clone)?;
            let base_key = date_number(&ymd(*base)).unwrap_or(0);
            let base_close = symbol
                .and_then(closes_of)
                .and_then(|c| c.get(&base_key).copied())
                .ok_or_else(|| format!("기준 세션 {base} 의 완료 일봉 종가가 레이크에 아직 없음"));
            let list = fills.by_instrument.get(id).map_or(&[][..], Vec::as_slice);
            if list.is_empty() {
                return Err(
                    "원장에 이 종목의 체결이 없음 — 원장을 다시 세우지 못했거나 체결 전".into(),
                );
            }
            let out = day_pnl(
                list,
                *day,
                |at| local_datetime(at, tz).date_naive(),
                base_close.clone(),
                mark,
            )?;
            let basis = json!({
                "session": ymd(*day),
                "base_session": ymd(*base),
                "base_close": base_close.ok(),
            });
            Ok((out, basis))
        };
    let day_json = |result: &Result<(Day, Value), String>| -> Value {
        match result {
            Ok((d, basis)) => json!({
                "gross": round(d.gross(), 2),
                "realized": round(d.realized, 2),
                "unrealized": round(d.unrealized, 2),
                "fees": round(d.fees, 2),
                "net": round(d.gross() - d.fees, 2),
                "prev_qty": d.prev_qty,
                "bought": d.bought,
                "sold": d.sold,
                "basis": basis,
            }),
            Err(_) => Value::Null,
        }
    };
    let day_blank = |reason: &str| {
        blank::unjudgeable(
            reason.to_string(),
            "실행 원장 체결 · 레이크 D1 · 거래소 달력",
            "값 없음",
        )
    };

    let mut excluded: Vec<Value> = Vec::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut sectors: BTreeMap<String, (String, f64, usize)> = BTreeMap::new();
    let (mut beta_mv, mut beta_dollars) = (0.0, 0.0);
    let (mut day_gross, mut day_fees) = (0.0, 0.0);
    let mut day_missing: Vec<String> = Vec::new();
    let mut returns_of: Vec<(String, f64, BTreeMap<u32, f64>)> = Vec::new();
    for id in &day_ids {
        let h = held.get(id);
        let symbol = h
            .and_then(|h| h.symbol.clone())
            .or_else(|| fills.symbols.get(id).cloned());
        let mark = h.and_then(|h| num(&h.mark["price"]));
        let day = day_of(id, symbol.as_deref(), mark);
        match &day {
            Ok((d, _)) => {
                day_gross += d.gross();
                day_fees += d.fees;
            }
            Err(reason) => {
                day_missing.push(format!("{}: {reason}", symbol.as_deref().unwrap_or(id)));
            }
        }
        let Some(h) = h else {
            // Sold out on the session: its realized part only.
            let mut row = json!({
                "instrument_id": id, "symbol": symbol, "held": false, "day": day_json(&day),
            });
            if let Err(reason) = &day {
                row["day_blank_reason"] = day_blank(reason);
            }
            rows.push(row);
            continue;
        };
        let Some(mv) = valued(h) else {
            excluded.push(json!({
                "instrument_id": id, "symbol": symbol, "day": day_json(&day),
                "reason": format!("로트 {}개의 러너 평가값(valuation.market_value) 없음 — 표시 평가 전이거나 시세 없음", h.unvalued_lots),
            }));
            continue;
        };
        let code = symbol.clone().unwrap_or_default();
        let node = graph.by_code.get(&code).map(|&i| &graph.nodes[i]);
        let (sector_id, sector_name) = match node {
            Some(n) => {
                let g = &graph.sectors[n.sector];
                (
                    g.id.clone(),
                    g.name.clone().unwrap_or_else(|| g.code.clone()),
                )
            }
            None => ("UNMAPPED".to_string(), "지도 분류 없음".to_string()),
        };
        let slot = sectors
            .entry(sector_id.clone())
            .or_insert((sector_name.clone(), 0.0, 0));
        slot.1 += mv;
        slot.2 += 1;
        let closes = closes_of(&code);
        let (risk, corr_index) = match (&closes, &bench) {
            (Some(c), Some(b)) => {
                let (s, m) = aligned(c, b);
                let risk =
                    compute_market_risk_f64(&s, &m, MARKET_RISK_WINDOW_DAYS, MARKET_RISK_MIN_OBS)
                        .ok()
                        .flatten();
                let corr = pearson(
                    &returns(c),
                    &returns(b),
                    MARKET_RISK_WINDOW_DAYS,
                    MARKET_RISK_MIN_OBS,
                );
                (risk, corr)
            }
            _ => (None, None),
        };
        if let Some(r) = &risk {
            beta_mv += mv;
            beta_dollars += r.beta * mv;
        }
        if let Some(c) = &closes {
            returns_of.push((code.clone(), mv, returns(c)));
        }
        let day_reason = day.as_ref().err().cloned().unwrap_or_default();
        let no_closes = closes.is_none();
        let mut row = json!({
            "instrument_id": id,
            "symbol": symbol,
            "name": h.name,
            "held": true,
            "qty": h.qty,
            "sector_id": sector_id,
            "sector_name": sector_name,
            "market_value": round(mv, 2),
            "weight_bp": share_bp(mv, total_mv),
            "beta": risk.as_ref().map(|r| round(r.beta, 3)),
            "beta_sample": risk.as_ref().map(|r| r.sample),
            "corr_index": corr_index.map(|r| round(r, 3)),
            "mark": h.mark,
            "day": day_json(&day),
        });
        blank::reason_nulls(&mut row, |key: &str| match key {
            "beta" | "beta_sample" | "corr_index" if no_closes => blank::unjudgeable(
                "레이크에 이 종목의 완성 일봉이 없음(지도 시계열)",
                "레이크 D1 종가",
                "값 없음",
            ),
            "beta" | "beta_sample" => blank::unjudgeable(
                format!(
                    "기준 지수와 겹치는 완성 일봉이 {MARKET_RISK_MIN_OBS}개 미만이거나 기준 종목 일봉 없음(창 {MARKET_RISK_WINDOW_DAYS})"
                ),
                "레이크 D1 종가 · 기준 종목",
                "값 없음",
            ),
            "corr_index" => blank::unjudgeable(
                format!("기준 지수와 겹치는 일간 수익률이 {MARKET_RISK_MIN_OBS}개 미만"),
                "레이크 D1 종가 · 기준 종목",
                "값 없음",
            ),
            "day" => day_blank(&day_reason),
            "weight_bp" => blank::unjudgeable("보유 평가 합이 0", "러너 표시 평가", "값 없음"),
            "symbol" => blank::unjudgeable(
                "배포 설정에 이 종목의 시장 기호 없음",
                "shadow_config",
                "값 없음",
            ),
            _ => blank::unjudgeable(format!("{key} 값 없음"), "포트 위험", "값 없음"),
        });
        rows.push(row);
    }
    rows.sort_by(|a, b| {
        num(&b["market_value"])
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&num(&a["market_value"]).unwrap_or(f64::NEG_INFINITY))
    });
    let mut sector_rows: Vec<Value> = sectors
        .into_iter()
        .map(|(id, (name, mv, n))| {
            json!({
                "id": id,
                "name": name,
                "market_value": round(mv, 2),
                "weight_bp": share_bp(mv, total_mv),
                "holdings": n,
            })
        })
        .collect();
    sector_rows.sort_by_key(|s| std::cmp::Reverse(s["weight_bp"].as_i64()));

    // Correlation among the largest holdings.
    returns_of.sort_by(|a, b| b.1.total_cmp(&a.1));
    returns_of.truncate(CORR_MAX);
    let codes: Vec<&str> = returns_of.iter().map(|(s, ..)| s.as_str()).collect();
    let mut matrix: Vec<Vec<Value>> = Vec::new();
    let (mut pair_sum, mut pair_n, mut insufficient) = (0.0, 0usize, 0usize);
    for (i, (_, _, a)) in returns_of.iter().enumerate() {
        let mut line = Vec::new();
        for (j, (_, _, b)) in returns_of.iter().enumerate() {
            if i == j {
                line.push(json!(1.0));
                continue;
            }
            let r = pearson(a, b, CORR_WINDOW, CORR_MIN);
            if j > i {
                match r {
                    Some(r) => {
                        pair_sum += r;
                        pair_n += 1;
                    }
                    None => insufficient += 1,
                }
            }
            line.push(r.map_or(Value::Null, |r| json!(round(r, 2))));
        }
        matrix.push(line);
    }

    // A sum over some instruments is no day total: all or none.
    let day_total = (day_missing.is_empty() && !day_ids.is_empty()).then(|| round(day_gross, 2));
    let day_fees_total = day_total.map(|_| round(day_fees, 2));
    let sessions_json = match sessions {
        Ok((day, base)) => json!({"session": ymd(*day), "base_session": ymd(*base)}),
        Err(_) => Value::Null,
    };
    let mut summary = json!({
        "holdings": held.len(),
        "market_value_total": round(total_mv, 2),
        "nav": nav,
        "portfolio_beta": (beta_mv > 0.0).then(|| round(beta_dollars / beta_mv, 3)),
        "beta_coverage_bp": share_bp(beta_mv, total_mv),
        "beta_adjusted_exposure_bp_of_nav": nav.and_then(|n| share_bp(beta_dollars, n)),
        "day_gross": day_total,
        "day_fees": day_fees_total,
        "day_net": day_total.zip(day_fees_total).map(|(g, f)| round(g - f, 2)),
        "day_sessions": sessions_json,
        "mean_pairwise_corr": (pair_n > 0).then(|| round(pair_sum / pair_n as f64, 3)),
        "largest_sector": sector_rows.first().map(|s| json!({"id": s["id"], "name": s["name"], "weight_bp": s["weight_bp"]})),
    });
    let day_why = if day_ids.is_empty() {
        "보유도 오늘 체결도 없음".to_string()
    } else {
        format!(
            "{}종목의 오늘 손익을 세지 못함 — {}",
            day_missing.len(),
            day_missing.join("; ")
        )
    };
    let sessions_why = sessions.as_ref().err().cloned().unwrap_or_default();
    blank::reason_nulls(&mut summary, |key: &str| match key {
        "nav" | "beta_adjusted_exposure_bp_of_nav" => blank::unjudgeable(
            "계좌 표시 평가(valuation.nav_mark) 없음",
            "러너 표시 평가",
            "값 없음",
        ),
        "portfolio_beta" | "beta_coverage_bp" => blank::unjudgeable(
            "베타를 낸 보유가 없음(일봉·기준 지수 겹침 부족)",
            "레이크 D1 · 기준 종목",
            "값 없음",
        ),
        "mean_pairwise_corr" => blank::unjudgeable(
            format!("겹치는 일간 수익률이 {CORR_MIN}개 이상인 보유 쌍이 없음"),
            "레이크 D1",
            "값 없음",
        ),
        "day_gross" | "day_fees" | "day_net" => day_blank(&day_why),
        "day_sessions" => blank::unjudgeable(sessions_why.clone(), "거래소 달력", "값 없음"),
        "largest_sector" => blank::not_applicable("평가된 보유 없음"),
        _ => blank::unjudgeable(format!("{key} 값 없음"), "포트 위험", "값 없음"),
    });
    let mut data = json!({
        "market": market,
        "account": portfolio["account"],
        "summary": summary,
        "sectors": sector_rows,
        "holdings": rows,
        "excluded": excluded,
        "correlation": {
            "codes": codes, "matrix": matrix, "window": CORR_WINDOW, "min": CORR_MIN,
            "max_holdings": CORR_MAX, "pairs_insufficient": insufficient,
        },
        "benchmark": {"instrument_id": bench_id, "sessions": bench.as_ref().map(BTreeMap::len)},
        "row_defects": review::defects_json(&fills.defects),
        "rules": {
            "sector": "섹터 = 지도 분류(국장 KIS 업종 대분류 · 미장 스크리너 섹터), 비중 = 평가액 ÷ 평가된 보유 합",
            "beta": format!("베타 = stock_data::factor 시장 위험 커널(창 {MARKET_RISK_WINDOW_DAYS}, 최소 {MARKET_RISK_MIN_OBS}) — 기준 종목과 겹치는 완성 일봉; 포트 베타 = 평가액 가중 평균, 베타 조정 노출 = Σ 평가액 × 베타 ÷ NAV"),
            "correlation": format!("상관 = 두 보유의 일간 종가 수익률 피어슨 r, 겹치는 최근 {CORR_WINDOW}세션, {CORR_MIN}개 미만이면 없음, 평가액 큰 {CORR_MAX}개까지"),
            "day": "오늘 손익 = 기준 세션(오늘 전 마지막 완료 세션) 종가에 들고 있던 몫 × (기준가 − 그 종가) + 오늘 산 몫 × (기준가 − 체결가) + 오늘 판 몫 × (체결가 − 참조가: 기준 세션 몫이면 그 종가, 오늘 산 몫이면 체결가, 먼저 들어온 몫부터); 수수료 전 gross, 오늘 체결의 배분 수수료·세금은 따로; 체결 시각·가격·기준 종가·기준가 중 하나라도 없으면 값 없음, 합계는 모든 종목이 값을 낼 때만",
        },
    });
    blank::reason_nulls(&mut data, |key: &str| match key {
        "account" => blank::not_applicable("포트폴리오 문서에 계좌 없음"),
        _ => blank::unjudgeable(format!("{key} 값 없음"), "포트 위험", "값 없음"),
    });
    data
}

/// The account's fills per instrument, or why there are none.
fn fills_of(store: &Store, market: &str, account: Option<&str>) -> Result<Fills, Refused> {
    let opened = super::open_all(store.runtime_config());
    let mut fills = Fills::default();
    let home = match review::home_for(&opened, market, account)? {
        Ok(home) => home,
        Err(reason) => {
            fills.blank = Some(reason);
            return Ok(fills);
        }
    };
    let account_id = home.account.account_id.clone();
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let (lots, failed) =
        review::ledger(&tx, &account_id, &mut fills.defects).map_err(sql_refused)?;
    let prices = review::fill_prices(&tx, &account_id).map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;
    let times = match home.execution {
        Some(exec) => review::fill_times(exec, &account_id).map_err(sql_refused)?,
        None => {
            fills.blank = Some(format!(
                "{} 를 읽지 못해 체결 시각 없음 — 오늘 체결과 전일 보유를 나누지 못함",
                read::EXECUTION_DB
            ));
            BTreeMap::new()
        }
    };
    let as_f64 =
        |x: stock_domain::numeric::Fixed| read::fixed(x).parse::<f64>().unwrap_or(f64::NAN);
    for lot in &lots {
        let list = fills
            .by_instrument
            .entry(lot.instrument_id.clone())
            .or_default();
        for f in &lot.fills {
            list.push(DayFill {
                sell: f.side == "SELL",
                qty: as_f64(f.qty),
                price: prices.get(&f.fill_id).and_then(|p| p.parse().ok()),
                fee: as_f64(f.fee),
                at_ns: times.get(&f.fill_id).copied(),
            });
        }
        if let Some(symbol) = opened.instruments.symbol(&lot.instrument_id) {
            fills
                .symbols
                .insert(lot.instrument_id.clone(), symbol.to_string());
        }
    }
    // An instrument whose events do not replay has no fills: its day says so.
    for id in failed {
        fills.by_instrument.remove(&id);
    }
    Ok(fills)
}

/// `ui.portfolio_risk.v1` of `market` (and `account`) at `now_us`.
pub fn read(store: &Store, market: Option<&str>, account: Option<&str>, now_us: i64) -> Answer {
    let (portfolio, mut files) = review::portfolio_for(
        store.runtime_config(),
        &store.names(),
        market,
        account,
        now_us,
    )?;
    let market = portfolio["market"].as_str().unwrap_or("KR").to_string();
    let market_id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let now_ns = now_us.saturating_mul(1_000);
    let fills = fills_of(store, &market, account)?;
    let sessions: Sessions = super::super::outlook::shadow(store.runtime_config())
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(market_id)
                .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
        })
        .and_then(|calendar| sessions_at(calendar.as_ref(), market_id, now_ns));
    let index = store.atlas();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    Ok((
        model_of(&portfolio, &fills, &sessions, &index, &market, now_ns),
        files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, day).unwrap()
    }
    /// Test instants: the day of month × 1e9 + the order within it.
    fn date_of(at: i64) -> NaiveDate {
        d(u32::try_from(at / 1_000_000_000).unwrap())
    }
    fn fill(sell: bool, qty: f64, price: f64, day: i64, k: i64) -> DayFill {
        DayFill {
            sell,
            qty,
            price: Some(price),
            fee: 1.0,
            at_ns: Some(day * 1_000_000_000 + k),
        }
    }

    #[test]
    fn held_from_before_marks_against_the_base_close() {
        let fills = [fill(false, 10.0, 90.0, 14, 0)];
        let day = day_pnl(&fills, d(16), date_of, Ok(100.0), Some(105.0)).unwrap();
        assert_eq!(
            (day.prev_qty, day.realized, day.unrealized, day.fees),
            (10.0, 0.0, 50.0, 0.0)
        );
    }

    #[test]
    fn pyramid_and_partial_sell_split_base_and_session_shares() {
        // 10 held from before (base close 100); today buy 5 @ 104, sell 12 @ 106, mark 108.
        let fills = [
            fill(false, 10.0, 90.0, 14, 0),
            fill(false, 5.0, 104.0, 16, 1),
            fill(true, 12.0, 106.0, 16, 2),
        ];
        let day = day_pnl(&fills, d(16), date_of, Ok(100.0), Some(108.0)).unwrap();
        // Sell: 10 base × (106 − 100) = 60, then 2 bought today × (106 − 104) = 4.
        assert!((day.realized - 64.0).abs() < 1e-9);
        // Left: 3 bought today × (108 − 104) = 12.
        assert!((day.unrealized - 12.0).abs() < 1e-9);
        assert_eq!((day.bought, day.sold, day.fees), (5.0, 12.0, 2.0));
        assert!((day.gross() - 76.0).abs() < 1e-9);
    }

    #[test]
    fn a_lot_opened_today_needs_no_base_close() {
        let fills = [fill(false, 4.0, 50.0, 16, 0)];
        let day = day_pnl(&fills, d(16), date_of, Err("no close".into()), Some(55.0)).unwrap();
        assert_eq!((day.prev_qty, day.unrealized), (0.0, 20.0));
    }

    #[test]
    fn nothing_is_filled_in() {
        let base = || Ok(100.0);
        let mut no_time = fill(false, 1.0, 1.0, 14, 0);
        no_time.at_ns = None;
        assert!(day_pnl(&[no_time], d(16), date_of, base(), Some(1.0)).is_err());
        let held = [fill(false, 1.0, 1.0, 14, 0)];
        assert_eq!(
            day_pnl(
                &held,
                d(16),
                date_of,
                Err("기준 종가 없음".into()),
                Some(1.0)
            ),
            Err("기준 종가 없음".to_string())
        );
        assert!(day_pnl(&held, d(16), date_of, base(), None).is_err());
        let oversold = [fill(false, 1.0, 1.0, 16, 0), fill(true, 2.0, 1.0, 16, 1)];
        assert!(day_pnl(&oversold, d(16), date_of, base(), Some(1.0)).is_err());
        let later = [fill(false, 1.0, 1.0, 17, 0)];
        assert!(day_pnl(&later, d(16), date_of, base(), Some(1.0)).is_err());
        // A position sold out on the session needs no mark.
        let flat = [
            fill(false, 2.0, 100.0, 14, 0),
            fill(true, 2.0, 103.0, 16, 0),
        ];
        let day = day_pnl(&flat, d(16), date_of, base(), None).unwrap();
        assert!((day.realized - 6.0).abs() < 1e-9);
    }

    fn series(values: &[f64]) -> BTreeMap<u32, f64> {
        values
            .iter()
            .enumerate()
            .map(|(i, v)| (20_260_000 + u32::try_from(i).unwrap(), *v))
            .collect()
    }

    #[test]
    fn pearson_reads_the_common_tail_and_refuses_short_or_flat_pairs() {
        let a = series(&(0..70).map(|i| 100.0 + f64::from(i)).collect::<Vec<_>>());
        let ra = returns(&a);
        assert!((pearson(&ra, &ra, CORR_WINDOW, CORR_MIN).unwrap() - 1.0).abs() < 1e-9);
        let short = series(&[1.0, 2.0, 3.0]);
        assert!(pearson(&returns(&short), &returns(&short), CORR_WINDOW, CORR_MIN).is_none());
        let flat: BTreeMap<u32, f64> = ra.keys().map(|k| (*k, 0.0)).collect();
        assert!(pearson(&ra, &flat, CORR_WINDOW, CORR_MIN).is_none());
        let neg: BTreeMap<u32, f64> = ra.iter().map(|(k, v)| (*k, -v)).collect();
        assert!((pearson(&ra, &neg, CORR_WINDOW, CORR_MIN).unwrap() + 1.0).abs() < 1e-9);
    }

    #[test]
    fn closes_align_on_common_sessions() {
        let a = series(&[1.0, 2.0, 3.0]);
        let mut b = series(&[10.0, 20.0, 30.0]);
        b.remove(&20_260_001);
        assert_eq!(aligned(&a, &b), (vec![1.0, 3.0], vec![10.0, 30.0]));
    }
}
