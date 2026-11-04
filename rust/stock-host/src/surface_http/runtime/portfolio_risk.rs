//! `ui.portfolio_risk.v1` — `GET /api/v1/runtime/portfolio-risk?market=KR|US[&account=]`
//! (`plan/impl/DESK-1018.md` §3.3 C3, f1 2026-10-18): the account's holdings seen as one book —
//! sector exposure, portfolio beta and beta-adjusted exposure, the holdings' pairwise correlation,
//! today's P&L per instrument, and each holding's strength today against the benchmark and its
//! sector. Read on request.
//!
//! | value | source |
//! |---|---|
//! | holdings · marks · NAV | `ui.runtime_portfolio.v1` of the same account ([`super::portfolio::portfolio_for`]): the broker's holding rows of the balance answer the NAV came with, at the desk's marks (account `valuation.holding_rows[]` `{instrument_id, symbol, qty, mark, market_value}` — AGENTS §2, the broker is the truth; [`super::display`]) and the broker's 총평가금액 (`valuation.nav_mark`). Without a broker answer the runner's open lots stand in (`qty`, `valuation.market_value`, `valuation.mark`), said by `holdings_basis` `RUNNER_LOTS` and its reason |
//! | fills (side, qty, price, fee, instant) | the account's `LotLedger` replayed from `execution_lot_events` ([`super::portfolio::ledger`]) · the lot event's price (a named fill's own; an unnamed step's = the broker's average over the shares it counted, else the order's bound — `execution::storage::unnamed_step`) · the instant ([`super::portfolio::fill_instants`]): a named fill's execd `fills.occurred_at_ns` (`FILL_NOTICE`), an unnamed step's (`unnamed:<order>:<cumulative>`, shares a broker order row counted without a fill id — KIS paper's daily-order restatement) the instant execd observed that row (`OBSERVED_AT`: the row carries the order's time, no fill time) |
//! | daily closes · benchmark · sector | the atlas index (lake completed `D1` closes knowable now, the benchmark registry's instrument, the map's sector group: KR the KIS industry, US the sector of `US_SECTOR_SOURCE` — `atlas::us_reference`) |
//! | today's session and the session before it | the deployment's exchange calendar (`ShadowConfig::market_calendar`) |
//! | the benchmark's and the sector's change today | the map sweep's store (`<state>/live_sweep.v1.sqlite`, [`intraday::read_for`]): KIS's change rate of the benchmark (KR the KIS index `kis_index_code`, US the `SPY` quote) and of the holding's sector (KR its KIS industry index, US the SPDR sector fund the taxonomy pairs with its sector — [`intraday::index_reading`], [`intraday::stock_reading`]) · the regular session from `ui.market_session.v1` |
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
//! * `day` = the brokers' 일간 손익 (lead 2026-10-18), per fill (execd's broker fills — a
//!   share the broker holds that no execd fill bought, an adopted one, has no day here): the session `D` is today's
//!   trading day (else the last completed one — a weekend shows Friday), its base = the last
//!   completed session before `D` and that session's completed `D1` close. Shares held at the
//!   base close are `prev_qty`; `D`'s fills run in time order — a sell takes the base shares
//!   first, then `D`'s buys first-in-first-out, realizing qty × (sell − reference) with the
//!   reference = the base close for a base share, the buy price for a share bought on `D`; what
//!   is left is marked at the mark the same way. Gross of fees; `D`'s allocated fees beside it.
//!   Nothing is filled in: a fill without an instant, a missing price, a base close the lake
//!   does not hold yet or no mark leaves the instrument's `day` empty with that reason.
//! * strength (DESK-1018 §3.3 "보유별 강약 표"): `today_pct` = the mark ÷ the base session's
//!   completed close − 1 — the mark and the base close `day` reads; `vs_index_pp` = that − the
//!   benchmark's change today; `vs_sector_pp` = that − the sector's change today — the sector the
//!   exposure joins (KR the instrument's KIS industry: KIS's own index of that code, the reading
//!   the map's field rule combines; US the declared sector the tree gives the instrument's field
//!   and its SPDR sector fund, the map's sector rule). A swept value counts for `day`'s session
//!   only, and in the regular session only while younger than the map's staleness
//!   ([`intraday::STALE_CYCLES`] cycles); a mark the runner calls stale in the regular session leaves `today_pct` empty with its age, and so does one from before `day`. The
//!   contribution is `day.gross` itself — no second P&L. Differences are taken unrounded.
//!
//! No score, no grade: values and the rules that made them.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, TimeZone};
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::factor::{MARKET_RISK_MIN_OBS, MARKET_RISK_WINDOW_DAYS, compute_market_risk_f64};
use stock_domain::market::MarketId;

use super::portfolio;
use super::read::{self, Defect};
use super::{Answer, Refused, sql_refused};
use crate::legacy_import::SourceStatus;
use crate::surface_http::atlas::AtlasIndex;
use crate::surface_http::atlas::intraday::{self, MarketRows, Reading, SweepSnapshot};
use crate::surface_http::atlas::lake::{date_number, date_text, usable_closes};
use crate::surface_http::atlas::us_reference;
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
    /// The lot event's fill id.
    pub fill_id: String,
    /// A sell (else a buy).
    pub sell: bool,
    /// Shares.
    pub qty: f64,
    /// The lot event's price.
    pub price: Option<f64>,
    /// The fee allocated to the fill.
    pub fee: f64,
    /// The fill's instant.
    pub at_ns: Option<i64>,
    /// What that instant is (`None` with no instant).
    pub at_source: Option<portfolio::FillInstant>,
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
            return Err(format!(
                "체결 시각이 없는 체결이 있음({}) — 기준 세션 보유와 오늘 체결을 나누지 못함",
                f.fill_id
            ));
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

/// The exchange-local midnight of `day` in `market`, ns.
pub(super) fn midnight_ns(day: NaiveDate, market: MarketId) -> Option<i64> {
    day.and_hms_opt(0, 0, 0)
        .and_then(|local| market_tz(market).from_local_datetime(&local).earliest())
        .and_then(|at| at.timestamp_nanos_opt())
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
    let midnight =
        midnight_ns(day, market).ok_or_else(|| format!("{day} 자정 시각을 세지 못함"))?;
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

// ── strength against the benchmark and the sector ──────────────────────────

/// What the strength columns read of the map sweep, judged the same way for every value
/// (DESK-1018 §3.3): a swept KIS change rate counts for the day's session only, and in the
/// regular session only while it is younger than the intraday model's staleness.
pub struct Live<'a> {
    /// The market's sweep rows.
    pub rows: &'a MarketRows,
    /// Why the store gives nothing (its `NOT_READY`, or `ERROR` when unreadable).
    pub store_blank: Option<Value>,
    /// The day's session (the P&L's), or why there is none.
    pub day: Result<NaiveDate, String>,
    /// Whether the regular session runs now.
    pub in_session: bool,
    /// The market's sweep cycle, ns.
    pub cycle_ns: i64,
    /// The market.
    pub market: MarketId,
    /// Now, ns.
    pub now_ns: i64,
}

impl Live<'_> {
    /// `reading` of `what` as a change today in %, with when it arrived — or why not.
    pub fn today(&self, reading: Result<Reading, Value>, what: &str) -> Result<(f64, i64), Value> {
        if let Some(why) = &self.store_blank {
            return Err(why.clone());
        }
        let r = reading?;
        let day = self.day.as_ref().map_err(|e| {
            blank::unjudgeable(
                format!("오늘 세션을 정하지 못함 — {e}"),
                "거래소 달력",
                "값 없음",
            )
        })?;
        let at = super::at_ns(r.received_ns);
        let date = local_datetime(r.received_ns, market_tz(self.market)).date_naive();
        if date != *day {
            return Err(blank::stale(
                format!(
                    "{what} 의 마지막 스윕 값이 {date} 의 것 — 세션 {day} 의 스윕 값이 아직 없음"
                ),
                at.as_deref(),
            ));
        }
        let age = self.now_ns.saturating_sub(r.received_ns);
        let limit = intraday::STALE_CYCLES * self.cycle_ns;
        if self.in_session && age > limit {
            return Err(blank::stale(
                format!(
                    "{what} 의 마지막 스윕 값이 {}초 전 — 정규장 중 {}주기({}초)를 넘음",
                    age / 1_000_000_000,
                    intraday::STALE_CYCLES,
                    limit / 1_000_000_000
                ),
                at.as_deref(),
            ));
        }
        Ok((r.change_bp as f64 / 100.0, r.received_ns))
    }
}

/// Why the store gives nothing: `ERROR` when its file is unreadable, else `NOT_READY`.
pub(super) fn store_blank(sweep: &SweepSnapshot) -> Option<Value> {
    let why = sweep.blank.as_ref()?;
    let unreadable = sweep
        .file
        .as_ref()
        .is_some_and(|f| matches!(f.status, SourceStatus::Unreadable));
    Some(if unreadable {
        blank::error(why.clone(), "live_sweep", why, None)
    } else {
        blank::not_ready(why.clone(), None, None, "")
    })
}

/// Why a swept instant is blank although its value reads: it does not fit RFC 3339.
fn out_of_range() -> Value {
    blank::unjudgeable(
        "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
        "live_sweep",
        "범위 밖",
    )
}

fn suffix(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!(" — {text}")
    }
}

/// A holding's change today in %: the runner's mark `mark` against the base session's completed
/// close — the mark and the base close the day's P&L reads — or why not (no mark, a mark the
/// runner calls stale while the regular session runs, with its age, a mark from before `day`, no
/// base close). Outside the regular session every mark is past the runner's quote tolerance (a
/// weekend's mark is Friday's close): one of `day` still reads as that session's change.
pub fn today_change(
    mark: &Value,
    base_close: Result<f64, String>,
    day: Option<NaiveDate>,
    in_session: bool,
    market: MarketId,
) -> Result<f64, Value> {
    let runner_why = mark["blank_reason"].as_str().unwrap_or("");
    let Some(price) = num(&mark["price"]) else {
        return Err(blank::unjudgeable(
            format!("러너 기준가(mark) 없음{}", suffix(runner_why)),
            "러너 표시 평가 mark",
            "값 없음",
        ));
    };
    let as_of = mark["as_of"].as_str();
    if in_session && mark["stale"].as_bool() == Some(true) {
        let age = num(&mark["age_sec"]).map_or_else(
            || format!("기준 시각 {}", as_of.unwrap_or("기록 없음")),
            |s| format!("{}초 전 값", s.round()),
        );
        return Err(blank::stale(
            format!("러너 기준가가 낡음({age}){}", suffix(runner_why)),
            as_of,
        ));
    }
    let at_ns = as_of
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt());
    if let (Some(day), Some(at)) = (day, at_ns) {
        let date = local_datetime(at, market_tz(market)).date_naive();
        if date < day {
            return Err(blank::stale(
                format!("러너 기준가가 {date} 의 값 — 세션 {day} 의 시세가 아직 없음"),
                as_of,
            ));
        }
    }
    let base = base_close.map_err(|e| blank::unjudgeable(e, "레이크 D1 종가", "값 없음"))?;
    if base <= 0.0 {
        return Err(blank::unjudgeable(
            format!("기준 종가 {base} 가 0 이하"),
            "레이크 D1 종가",
            "값 없음",
        ));
    }
    Ok((price / base - 1.0) * 100.0)
}

/// The base session's completed close in an instrument's map series `closes` (`series_empty` =
/// the market's map series is not built), or why there is none — the three causes told apart
/// (O-26 #4): 2026-11-04 07:55 KST every US holding said "레이크에 아직 없음" 21 s after the desk
/// restarted, when the importer's first tick had not built the map yet (the lake had held the
/// 11-02 close since 11-03 07:15 KST).
pub fn base_close_in(
    market: &str,
    series_empty: bool,
    closes: Option<&BTreeMap<u32, f64>>,
    base: NaiveDate,
) -> Result<f64, String> {
    if series_empty {
        return Err(format!(
            "데스크 지도 시계열에 {market} 일봉이 아직 없음 — 데스크 기동 뒤 임포터 첫 틱 전이거나 지도를 세우지 못함(기준 세션 {base} 종가를 읽을 곳 없음)"
        ));
    }
    let Some(closes) = closes else {
        return Err(format!(
            "지도 시계열에 이 종목의 완성 일봉이 없음 — 기준 세션 {base} 종가를 읽을 곳 없음"
        ));
    };
    let key = date_number(&ymd(base)).unwrap_or(0);
    closes.get(&key).copied().ok_or_else(|| {
        let last = closes
            .keys()
            .next_back()
            .map_or_else(|| "없음".to_string(), |k| date_text(*k));
        format!(
            "기준 세션 {base} 의 완료 일봉 종가가 레이크에 아직 없음(지도 시계열의 마지막 종가 {last})"
        )
    })
}

/// How the previous session's strength is read ([`prev_session`]).
pub const PREV_SESSION_BASIS: &str = "직전 세션 강약 = 지도 장중 스윕의 그 세션 마지막 값(KIS 전일 대비율) — 종목 · 기준 종목 · 섹터 모두 같은 스윕 · 같은 세션, 차이는 반올림 전 값으로. 오늘 세션의 값이 아직 없을 때(장 전 · 일봉 도착 전) 날짜를 붙여 싣는다 — 오늘 값이 아님";

/// The previous session's strength of a holding (O-26 #4, 정민님 11-04 "종목 오늘 % 없음 … 완료
/// 일봉 종가가 레이크에 아직 없음" before 08:15 KST): when the day's own today % or a difference
/// is blank and the map sweep's latest values of the stock (`stock`), the benchmark (`bench`)
/// and the sector (`sector`) are of `base` — the completed session before the day, the day
/// itself having none yet — those values with the session named, never as today's. `None` when
/// the stock's own latest value is not of `base` (a day already swept, or no row). A side whose
/// value is not of `base` is blank with the reason.
pub fn prev_session(
    stock: &Result<Reading, Value>,
    bench: &Result<Reading, Value>,
    sector: &Result<Reading, Value>,
    base: NaiveDate,
    market: MarketId,
) -> Option<Value> {
    let of_base = |r: &Result<Reading, Value>| {
        r.as_ref()
            .ok()
            .copied()
            .filter(|r| local_datetime(r.received_ns, market_tz(market)).date_naive() == base)
    };
    let s = of_base(stock)?;
    let pct = |r: Reading| r.change_bp as f64 / 100.0;
    let (b, sec) = (of_base(bench), of_base(sector));
    let side_why = |r: &Result<Reading, Value>, what: &str| match r {
        Err(why) => named(why, &format!("{what} 의 {base} 값 없음")),
        Ok(r) => blank::stale(
            format!(
                "{what} 의 마지막 스윕 값이 {} 의 것 — {base} 의 값이 아님",
                local_datetime(r.received_ns, market_tz(market)).date_naive()
            ),
            super::at_ns(r.received_ns).as_deref(),
        ),
    };
    let mut out = json!({
        "session": ymd(base),
        "today_pct": round(pct(s), 2),
        "at": super::at_ns(s.received_ns),
        "index_today_pct": b.map(|b| round(pct(b), 2)),
        "vs_index_pp": b.map(|b| round(pct(s) - pct(b), 2)),
        "sector_today_pct": sec.map(|x| round(pct(x), 2)),
        "vs_sector_pp": sec.map(|x| round(pct(s) - pct(x), 2)),
        "basis": PREV_SESSION_BASIS,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "index_today_pct" | "vs_index_pp" => side_why(bench, "기준 종목"),
        "sector_today_pct" | "vs_sector_pp" => side_why(sector, "섹터"),
        _ => out_of_range(),
    });
    Some(out)
}

/// `a − b` in %p from the unrounded values, or why not: the missing side's reason, named.
fn diff(a: &Result<f64, Value>, b: &Result<(f64, i64), Value>, b_what: &str) -> Result<f64, Value> {
    match (a, b) {
        (Ok(x), Ok((y, _))) => Ok(x - y),
        (Err(why), _) => Err(named(why, "종목 오늘 % 없음")),
        (_, Err(why)) => Err(named(why, &format!("{b_what} 오늘 % 없음"))),
    }
}

/// `why` with its sentence prefixed by `side`.
fn named(why: &Value, side: &str) -> Value {
    let mut out = why.clone();
    if let Some(text) = why["text"].as_str() {
        out["text"] = json!(format!("{side} — {text}"));
    }
    out
}

/// A swept value's source, what it is called in a sentence, and its reading.
type Swept = (Value, String, Result<Reading, Value>);

/// The benchmark's swept value: KR the KIS index of the registry's `kis_index_code`, US the
/// benchmark's own quote — or why there is none.
fn bench_swept(index: &AtlasIndex, market: &str, rows: &MarketRows) -> Result<Swept, Value> {
    const REGISTRY: &str = "python/stockbot_io/universe/benchmarks.v1.json";
    let Some(b) = intraday::benchmark_of(index, market) else {
        let why = index
            .tree
            .market(market)
            .and_then(|m| m.benchmark["blank_reason"].as_str().map(str::to_string))
            .unwrap_or_else(|| {
                format!("지도에 {market} 시장이 아직 없음 — 기준 종목을 정하지 못함")
            });
        return Err(blank::unjudgeable(why, REGISTRY, "없음"));
    };
    if market == "US" {
        let mut source = json!({"kind": "ETF", "symbol": b.instrument_id, "name": b.name});
        if let Some(venue) = &b.kis_excd {
            source["venue"] = json!(venue);
        }
        let what = format!("기준 종목 {}", b.instrument_id);
        return Ok((
            source,
            what,
            intraday::stock_reading(rows, "US", &b.instrument_id),
        ));
    }
    let Some(code) = &b.kis_index_code else {
        return Err(blank::unjudgeable(
            format!(
                "기준 종목 등록부의 {} 에 KIS 지수 코드(kis_index_code)가 없음 — 장중 스윕이 묻지 않음",
                b.instrument_id
            ),
            REGISTRY,
            "칸 없음",
        ));
    };
    Ok((
        json!({"kind": "KIS_INDEX", "code": code, "name": b.name}),
        format!("기준 지수 {}", b.instrument_id),
        intraday::index_reading(rows, code),
    ))
}

/// The holding's sector's swept value — the sector the exposure joins: KR the instrument's KIS
/// industry (KIS's index of that code); US the declared sector the tree gives the instrument's
/// field and the SPDR sector fund the taxonomy pairs with it — or why there is none.
fn sector_swept(
    index: &AtlasIndex,
    market: &str,
    node: Option<usize>,
    rows: &MarketRows,
) -> Result<Swept, Value> {
    const TAXONOMY: &str = "config/atlas_taxonomy.v1.json";
    let graph = if market == "US" { &index.us } else { &index.kr };
    let Some(n) = node else {
        if graph.nodes.is_empty() {
            // Not "unclassified": the map is not built (the importer's first tick, O-26 #4).
            return Err(blank::unjudgeable(
                format!(
                    "데스크 지도에 {market} 종목이 아직 없음 — 데스크 기동 뒤 임포터 첫 틱 전이거나 지도를 세우지 못함"
                ),
                "데스크 지도",
                "없음",
            ));
        }
        return Err(blank::not_applicable(
            "지도 분류 없음 — 섹터 대비를 낼 섹터 없음",
        ));
    };
    let group = &graph.sectors[graph.nodes[n].sector];
    if !group.connects {
        return Err(blank::not_applicable(if market == "US" {
            "원천 섹터가 없는 종목 — 섹터 대비를 낼 섹터 없음"
        } else {
            "KIS 업종 분류가 없는 종목 — 섹터 대비를 낼 업종지수 없음"
        }));
    }
    if market != "US" {
        let name = group.name.clone().unwrap_or_else(|| group.code.clone());
        return Ok((
            json!({"kind": "KIS_INDEX", "code": group.code, "name": name}),
            format!("업종지수 {} {name}", group.code),
            intraday::index_reading(rows, &group.code),
        ));
    }
    let tree = &index.tree;
    let Some(f) = tree
        .market("US")
        .and_then(|m| m.node_field.get(n).copied().flatten())
    else {
        return Err(blank::not_applicable(
            "지도 분야에 들지 않은 종목 — 섹터 대비를 낼 섹터 없음",
        ));
    };
    let field = &tree.fields[f];
    let Some(s) = field.sector else {
        return Err(blank::unjudgeable(
            field
                .sector_blank
                .clone()
                .unwrap_or_else(|| format!("섹터 {} 가 선언 섹터에 없음", group.code)),
            TAXONOMY,
            "선언 없음",
        ));
    };
    let Some(taxonomy) = tree.taxonomy.as_deref() else {
        return Err(blank::unjudgeable(
            "선언 매핑(atlas_taxonomy)을 읽지 못함 — 섹터와 짝지은 SPDR 섹터 ETF 없음",
            TAXONOMY,
            "읽지 못함",
        ));
    };
    let decl = &taxonomy.sectors[s];
    let Some(fund) = intraday::sector_fund(taxonomy, s) else {
        return Err(blank::unjudgeable(
            format!(
                "선언 매핑(fund_sectors)에 섹터 {} 의 SPDR 섹터 ETF 가 없음",
                decl.name
            ),
            "config/atlas_taxonomy.v1.json fund_sectors",
            "선언 없음",
        ));
    };
    let reading = intraday::stock_reading(rows, "US", &fund);
    Ok((
        json!({"kind": "SECTOR_ETF", "fund": fund, "sector_id": decl.id, "sector_name": decl.name}),
        format!("섹터 ETF {fund}"),
        reading,
    ))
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

/// The book's holdings per instrument and their basis (module doc): the broker's rows at the
/// desk's marks (`BROKER_HOLDINGS`), else the runner's open lots (`RUNNER_LOTS`).
fn held_of(portfolio: &Value) -> (BTreeMap<String, Held>, &'static str) {
    // The runner's open lots (their names, and the stand-in without a broker answer).
    let lots: Vec<&Value> = portfolio["holdings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["held"].as_bool() == Some(true))
        .collect();
    // The broker's holding rows at the desk's marks (AGENTS §2), summed per instrument.
    let broker_rows = portfolio["valuation"]["holding_rows"].as_array();
    let mut held: BTreeMap<String, Held> = BTreeMap::new();
    let basis = if let Some(rows) = broker_rows {
        for row in rows {
            let symbol = row["symbol"].as_str();
            let lot = lots.iter().find(|lot| match row["instrument_id"].as_str() {
                Some(id) => lot["instrument_id"].as_str() == Some(id),
                None => lot["symbol"].as_str() == symbol,
            });
            // execd names the row's instrument; else the lot of the same symbol does, else the
            // broker's symbol stands for it.
            let Some(id) = row["instrument_id"]
                .as_str()
                .or_else(|| lot.and_then(|lot| lot["instrument_id"].as_str()))
                .or(symbol)
            else {
                continue;
            };
            let h = held.entry(id.to_string()).or_default();
            if h.symbol.is_none() {
                h.symbol = lot
                    .and_then(|lot| lot["symbol"].as_str())
                    .or(symbol)
                    .map(str::to_string);
            }
            if h.name.is_null() {
                h.name = lot.map_or(Value::Null, |lot| lot["name"].clone());
            }
            h.qty += num(&row["qty"]).unwrap_or(0.0);
            match num(&row["market_value"]) {
                Some(mv) => h.market_value = Some(h.market_value.unwrap_or(0.0) + mv),
                None => h.unvalued_lots += 1,
            }
            if h.mark.is_null() {
                h.mark = row["mark"].clone();
            }
        }
        "BROKER_HOLDINGS"
    } else {
        for row in &lots {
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
        "RUNNER_LOTS"
    };
    (held, basis)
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
/// sessions, the atlas index, the map sweep's rows and the market's session state at `now_ns`.
#[allow(clippy::too_many_arguments)]
pub fn model_of(
    portfolio: &Value,
    fills: &Fills,
    sessions: &Sessions,
    index: &AtlasIndex,
    sweep: &SweepSnapshot,
    session_state: Option<&str>,
    market: &str,
    now_ns: i64,
) -> Value {
    let market_id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let tz = market_tz(market_id);
    let (held, holdings_basis) = held_of(portfolio);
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
    // The base session's completed close of an instrument (the day's P&L and today % read it).
    let series_empty = series.is_none_or(|s| s.is_empty());
    let base_close_of = |symbol: Option<&str>| -> Result<f64, String> {
        let (_, base) = sessions.as_ref().map_err(Clone::clone)?;
        base_close_in(
            market,
            series_empty,
            symbol.and_then(closes_of).as_ref(),
            *base,
        )
    };
    let day_of =
        |id: &str, symbol: Option<&str>, mark: Option<f64>| -> Result<(Day, Value), String> {
            if let Some(reason) = &fills.blank {
                return Err(reason.clone());
            }
            let (day, base) = sessions.as_ref().map_err(Clone::clone)?;
            let base_close = base_close_of(symbol);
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
            // What the session's fill instants are: a notice's, or an order row's observation.
            let mut instants: BTreeMap<&str, usize> = BTreeMap::new();
            for f in list {
                if let (Some(at), Some(source)) = (f.at_ns, f.at_source)
                    && local_datetime(at, tz).date_naive() == *day
                {
                    *instants.entry(source.code()).or_default() += 1;
                }
            }
            let basis = json!({
                "session": ymd(*day),
                "base_session": ymd(*base),
                "base_close": base_close.ok(),
                "fill_instants": instants,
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

    // Strength against the benchmark and the sector: the sweep judged once, the benchmark once.
    let live = Live {
        rows: sweep.rows(market),
        store_blank: store_blank(sweep),
        day: sessions.as_ref().map(|(d, _)| *d).map_err(Clone::clone),
        in_session: intraday::in_session(session_state),
        cycle_ns: intraday::cycle_ns(market),
        market: market_id,
        now_ns,
    };
    let (bench_source, bench_what, bench_reading) = match bench_swept(index, market, live.rows) {
        Ok((source, what, reading)) => (source, what, reading),
        Err(why) => (Value::Null, "기준 지수".to_string(), Err(why)),
    };
    let bench_today = live.today(bench_reading.clone(), &bench_what);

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
                "reason": if holdings_basis == "BROKER_HOLDINGS" {
                    format!("증권사 보유 행 {}개에 기준가가 없음 — {}", h.unvalued_lots, h.mark["blank_reason"].as_str().unwrap_or("시세 없음"))
                } else {
                    format!("로트 {}개의 평가값 없음 — {}", h.unvalued_lots, h.mark["blank_reason"].as_str().unwrap_or("시세 없음"))
                },
            }));
            continue;
        };
        let code = symbol.clone().unwrap_or_default();
        let node_ix = graph.by_code.get(&code).copied();
        let node = node_ix.map(|i| &graph.nodes[i]);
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
        // Today's change, and against the benchmark and the sector.
        let base_close = base_close_of(symbol.as_deref());
        let today = today_change(
            &h.mark,
            base_close.clone(),
            live.day.as_ref().ok().copied(),
            live.in_session,
            market_id,
        );
        let (sector_source, sector_what, sector_reading) =
            match sector_swept(index, market, node_ix, live.rows) {
                Ok((source, what, reading)) => (source, what, reading),
                Err(why) => (Value::Null, "섹터".to_string(), Err(why)),
            };
        let sector_today = live.today(sector_reading.clone(), &sector_what);
        let vs_index = diff(&today, &bench_today, &bench_what);
        let vs_sector = diff(&today, &sector_today, &sector_what);
        // The day's own strength blank (before the open, before the base close lands): the
        // previous session's, with its date (O-26 #4).
        let prev = match (&live.store_blank, sessions) {
            (None, Ok((_, base))) if today.is_err() || vs_index.is_err() || vs_sector.is_err() => {
                prev_session(
                    &intraday::stock_reading(live.rows, market, &code),
                    &bench_reading,
                    &sector_reading,
                    *base,
                    market_id,
                )
            }
            _ => None,
        };
        let base_close_why = base_close.as_ref().err().cloned().unwrap_or_default();
        let today_why = today.as_ref().err().cloned().unwrap_or(Value::Null);
        let vs_index_why = vs_index.as_ref().err().cloned().unwrap_or(Value::Null);
        let sector_why = sector_today.as_ref().err().cloned().unwrap_or(Value::Null);
        let vs_sector_why = vs_sector.as_ref().err().cloned().unwrap_or(Value::Null);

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
            "base_close": base_close.as_ref().ok().copied(),
            "today_pct": today.as_ref().ok().map(|x| round(*x, 2)),
            "vs_index_pp": vs_index.as_ref().ok().map(|x| round(*x, 2)),
            "sector_source": sector_source,
            "sector_today_pct": sector_today.as_ref().ok().map(|(x, _)| round(*x, 2)),
            "sector_at": sector_today.as_ref().ok().and_then(|(_, at)| super::at_ns(*at)),
            "vs_sector_pp": vs_sector.as_ref().ok().map(|x| round(*x, 2)),
        });
        if let Some(prev) = prev {
            row["prev_session"] = prev;
        }
        blank::reason_nulls(&mut row, |key: &str| match key {
            "base_close" => blank::unjudgeable(base_close_why.clone(), "레이크 D1 종가", "값 없음"),
            "today_pct" => today_why.clone(),
            "vs_index_pp" => vs_index_why.clone(),
            "sector_at" if sector_why.is_null() => out_of_range(),
            "sector_source" | "sector_today_pct" | "sector_at" => sector_why.clone(),
            "vs_sector_pp" => vs_sector_why.clone(),
            "beta" | "beta_sample" | "corr_index" if no_closes && series_empty => {
                blank::unjudgeable(
                    format!(
                        "데스크 지도 시계열에 {market} 일봉이 아직 없음 — 데스크 기동 뒤 임포터 첫 틱 전이거나 지도를 세우지 못함"
                    ),
                    "레이크 D1 종가",
                    "값 없음",
                )
            }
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
        "holdings_basis": holdings_basis,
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
    if holdings_basis == "RUNNER_LOTS" {
        summary["holdings_basis_reason"] = json!(format!(
            "증권사 보유 행이 없어 러너 보유 로트로 셈 — {}",
            portfolio["valuation"]["holding_rows_blank_reason"]["text"]
                .as_str()
                .or_else(|| portfolio["valuation"]["blank_reason"].as_str())
                .unwrap_or("계좌 평가가 없음")
        ));
    }
    blank::reason_nulls(&mut summary, |key: &str| match key {
        "nav" | "beta_adjusted_exposure_bp_of_nav" => blank::unjudgeable(
            format!(
                "증권사 총평가금액 없음 — {}",
                portfolio["valuation"]["nav_mark_blank_reason"]["text"]
                    .as_str()
                    .or_else(|| portfolio["valuation"]["blank_reason"].as_str())
                    .unwrap_or("계좌 평가가 없음")
            ),
            "증권사 잔고 응답",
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
    let (sweep_status, sweep_why) = intraday::status(sweep, market, session_state, now_ns);
    let bench_why = bench_today.as_ref().err().cloned().unwrap_or(Value::Null);
    let mut strength = json!({
        "session": live.day.as_ref().ok().map(|d| ymd(*d)),
        "session_state": session_state,
        "sweep_status": sweep_status,
        "sweep_status_reason": sweep_why,
        "sweep_as_of": live.rows.stock_cycle.as_ref().and_then(|c| super::at_ns(c.finished_ns)),
        "benchmark_source": bench_source,
        "benchmark_today_pct": bench_today.as_ref().ok().map(|(x, _)| round(*x, 2)),
        "benchmark_at": bench_today.as_ref().ok().and_then(|(_, at)| super::at_ns(*at)),
    });
    blank::reason_nulls(&mut strength, |key: &str| match key {
        "session" => blank::unjudgeable(sessions_why.clone(), "거래소 달력", "값 없음"),
        "session_state" => blank::unjudgeable(
            "거래일 달력이 지금 이 시장의 세션 상태를 말하지 못함",
            "시장 세션 판정",
            "판정 못 함",
        ),
        "sweep_as_of" => live.store_blank.clone().unwrap_or_else(|| {
            blank::not_ready("스윕 저장소에 끝난 종목 주기가 아직 없음", None, None, "")
        }),
        "benchmark_at" if bench_why.is_null() => out_of_range(),
        "benchmark_source" | "benchmark_today_pct" | "benchmark_at" => bench_why.clone(),
        _ => blank::unjudgeable(format!("{key} 값 없음"), "포트 위험 강약", "값 없음"),
    });
    let us_sector = us_reference::short(index.us.us_sources().sector);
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
        "strength": strength,
        "row_defects": portfolio::defects_json(&fills.defects),
        "rules": {
            "sector": format!("섹터 = 지도 분류(국장 KIS 업종 대분류 · 미장 {us_sector} 섹터), 비중 = 평가액 ÷ 평가된 보유 합"),
            "strength": format!(
                "오늘 % = 러너 기준가(mark) ÷ 기준 세션 완료 일봉 종가 − 1(오늘 손익과 같은 기준가·종가; 정규장 중 러너가 낡았다고 한 기준가와 세션 전 기준가는 없음); 지수 대비 = 오늘 % − 기준 종목의 오늘 %(지도 장중 스윕의 KIS 전일 대비율); 섹터 대비 = 오늘 % − 섹터의 오늘 %: 국장 = 종목의 KIS 업종(섹터 노출과 같은 분류)의 KIS 업종지수 대비율, 미장 = 종목 {us_sector} 섹터를 선언 매핑이 짝지은 SPDR 섹터 ETF 대비율(지도 장중 섹터와 같은 규칙); 스윕 값은 오늘 손익의 세션 것만, 정규장 중 {}주기보다 오래되면 없음; 차이는 반올림 전 값으로; 기여 = 그 종목의 오늘 손익(수수료 전)",
                intraday::STALE_CYCLES
            ),
            "beta": format!("베타 = stock_data::factor 시장 위험 커널(창 {MARKET_RISK_WINDOW_DAYS}, 최소 {MARKET_RISK_MIN_OBS}) — 기준 종목과 겹치는 완성 일봉; 포트 베타 = 평가액 가중 평균, 베타 조정 노출 = Σ 평가액 × 베타 ÷ NAV"),
            "correlation": format!("상관 = 두 보유의 일간 종가 수익률 피어슨 r, 겹치는 최근 {CORR_WINDOW}세션, {CORR_MIN}개 미만이면 없음, 평가액 큰 {CORR_MAX}개까지"),
            "day": "오늘 손익 = 기준 세션(오늘 전 마지막 완료 세션) 종가에 들고 있던 몫 × (기준가 − 그 종가) + 오늘 산 몫 × (기준가 − 체결가) + 오늘 판 몫 × (체결가 − 참조가: 기준 세션 몫이면 그 종가, 오늘 산 몫이면 체결가, 먼저 들어온 몫부터); 수수료 전 gross, 오늘 체결의 배분 수수료·세금은 따로; 체결 시각 = 체결 통보를 받은 시각(FILL_NOTICE), 체결 통보 없이 브로커 주문행이 센 몫(미지정 체결 unnamed)은 그 주문행을 확인한 시각(OBSERVED_AT — 주문행에 체결 시각이 없어 확인 시각, 실제 체결은 그 전) · 그 몫의 체결가 = 브로커 평균가(없으면 주문 지정가); basis.fill_instants = 오늘 체결의 시각 종류별 건수; 체결 시각·가격·기준 종가·기준가 중 하나라도 없으면 값 없음, 합계는 모든 종목이 값을 낼 때만",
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
    let home = match portfolio::home_for(&opened, market, account)? {
        Ok(home) => home,
        Err(reason) => {
            fills.blank = Some(reason);
            return Ok(fills);
        }
    };
    let account_id = home.account.account_id.clone();
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let (lots, failed) =
        portfolio::ledger(&tx, &account_id, &mut fills.defects).map_err(sql_refused)?;
    let prices = portfolio::fill_prices(&tx, &account_id).map_err(sql_refused)?;
    let times = portfolio::fill_instants(&tx, home.execution, &account_id, &mut fills.defects)
        .map_err(sql_refused)?;
    tx.finish().map_err(sql_refused)?;
    if home.execution.is_none() {
        fills.blank = Some(format!(
            "{} 를 읽지 못해 체결 시각 없음 — 오늘 체결과 전일 보유를 나누지 못함",
            read::EXECUTION_DB
        ));
    }
    let as_f64 =
        |x: stock_domain::numeric::Fixed| read::fixed(x).parse::<f64>().unwrap_or(f64::NAN);
    for lot in &lots {
        let list = fills
            .by_instrument
            .entry(lot.instrument_id.clone())
            .or_default();
        for f in &lot.fills {
            let at = times.get(&f.fill_id).copied();
            list.push(DayFill {
                fill_id: f.fill_id.clone(),
                sell: f.side == "SELL",
                qty: as_f64(f.qty),
                price: prices.get(&f.fill_id).and_then(|p| p.parse().ok()),
                fee: as_f64(f.fee),
                at_ns: at.map(|(at, _)| at),
                at_source: at.map(|(_, source)| source),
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
    let (portfolio, mut files) = portfolio::portfolio_reading(
        store.runtime_config(),
        &store.names(),
        market,
        account,
        now_us,
        Some(store.instrument()),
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
    // The map sweep's rows of this market from the base session on (a value of an earlier day
    // still reads, to say it is not today's), and the regular session from the market calendar.
    let since_ns = sessions
        .as_ref()
        .ok()
        .and_then(|(_, base)| midnight_ns(*base, market_id))
        .unwrap_or(0);
    let sweep = match store.runtime_config().state_dirs.first() {
        Some(dir) => intraday::read_for(dir, market_id, since_ns),
        None => SweepSnapshot {
            blank: Some(
                "배포 설정에 러너 상태 폴더(state_dirs)가 없음 — 스윕 저장소를 찾지 못함".into(),
            ),
            ..SweepSnapshot::default()
        },
    };
    files.extend(sweep.file.clone());
    let (session_doc, _) =
        crate::surface_http::market_session::read(store.runtime_config(), now_ns);
    let session_state = session_doc["markets"]
        .as_array()
        .and_then(|markets| markets.iter().find(|m| m["market"] == market.as_str()))
        .and_then(|m| m["state"].as_str())
        .map(str::to_string);
    Ok((
        model_of(
            &portfolio,
            &fills,
            &sessions,
            &index,
            &sweep,
            session_state.as_deref(),
            &market,
            now_ns,
        ),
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
            fill_id: format!("f-{day}-{k}"),
            sell,
            qty,
            price: Some(price),
            fee: 1.0,
            at_ns: Some(day * 1_000_000_000 + k),
            at_source: Some(portfolio::FillInstant::Notice),
        }
    }

    /// AGENTS §2: the book is the broker's holding rows at the desk's marks — a share the runner
    /// holds no lot of counts, the lot's own count does not; without a broker answer the lots
    /// stand in, said by the basis.
    #[test]
    fn the_book_is_the_brokers_holdings_at_the_desks_marks() {
        let lot = |id: &str, symbol: &str, qty: &str, mv: &str| {
            json!({"held": true, "instrument_id": id, "symbol": symbol, "name": format!("{symbol} 이름"),
                   "qty": qty, "valuation": {"market_value": mv, "mark": {"price": "100"}}})
        };
        let mark = |price: &str| json!({"price": price, "source": "LIVE_QUOTE", "status": "LIVE"});
        let portfolio = json!({
            "holdings": [lot("KRX:005930", "005930", "3", "300")],
            "valuation": {"holding_rows": [
                {"instrument_id": "KRX:005930", "symbol": "005930", "qty": "5", "mark": mark("101"), "market_value": "505"},
                {"instrument_id": null, "symbol": "000660", "qty": "2", "mark": mark("50"), "market_value": "100"},
                {"instrument_id": "KRX:035420", "symbol": "035420", "qty": "1",
                 "mark": {"price": null, "blank_reason": "시세 없음"}, "market_value": null},
            ]},
        });
        let (held, basis) = held_of(&portfolio);
        assert_eq!(basis, "BROKER_HOLDINGS");
        assert_eq!(held["KRX:005930"].qty, 5.0);
        assert_eq!(held["KRX:005930"].market_value, Some(505.0));
        assert_eq!(held["KRX:005930"].name, "005930 이름");
        // No instrument from execd and no lot of the symbol: the broker's symbol stands for it.
        assert_eq!(held["000660"].market_value, Some(100.0));
        assert_eq!(held["KRX:035420"].unvalued_lots, 1);

        let without = json!({
            "holdings": [lot("KRX:005930", "005930", "3", "300")],
            "valuation": {"holding_rows": null},
        });
        let (held, basis) = held_of(&without);
        assert_eq!(basis, "RUNNER_LOTS");
        assert_eq!(held["KRX:005930"].qty, 3.0);
        assert_eq!(held["KRX:005930"].market_value, Some(300.0));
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
        no_time.fill_id = "unnamed:kis-paper:20261021:0000045553:197".into();
        // The refusal names the fill that has no instant.
        assert!(
            day_pnl(&[no_time], d(16), date_of, base(), Some(1.0))
                .unwrap_err()
                .contains("unnamed:kis-paper:20261021:0000045553:197")
        );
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

    fn mark(price: Option<&str>, stale: bool, as_of: &str) -> Value {
        json!({"price": price, "stale": stale, "as_of": as_of, "age_sec": 42.0,
            "blank_reason": if stale { json!("시세 허용 30초를 넘은 값") } else { Value::Null }})
    }

    #[test]
    fn today_reads_the_mark_against_the_base_close_or_says_why_not() {
        let at = "2026-10-16T05:12:00.000000Z";
        let today_of = |m: &Value, base: Result<f64, String>, in_session: bool| {
            today_change(m, base, Some(d(16)), in_session, MarketId::Kr)
        };
        let today = today_of(&mark(Some("72400"), false, at), Ok(71500.0), true).unwrap();
        assert!((today - (72400.0 / 71500.0 - 1.0) * 100.0).abs() < 1e-9);
        let none = today_of(&mark(None, false, at), Ok(1.0), true);
        assert_eq!(none.unwrap_err()["code"], "UNJUDGEABLE");
        let stale = today_of(&mark(Some("1"), true, at), Ok(1.0), true).unwrap_err();
        assert_eq!(stale["code"], "STALE");
        assert!(stale["text"].as_str().unwrap().contains("42초 전"));
        // After the close every mark is past the quote tolerance: the session's last one reads.
        assert!(today_of(&mark(Some("1"), true, at), Ok(1.0), false).is_ok());
        // A mark of the session before (KST 10-15) is not today's change.
        let earlier = today_of(
            &mark(Some("1"), false, "2026-10-15T06:00:00.000000Z"),
            Ok(1.0),
            false,
        );
        assert_eq!(earlier.unwrap_err()["code"], "STALE");
        let no_base = today_of(
            &mark(Some("1"), false, at),
            Err("기준 종가 없음".into()),
            true,
        );
        assert_eq!(no_base.unwrap_err()["text"], "기준 종가 없음");
    }

    #[test]
    fn a_swept_value_counts_for_the_session_and_while_fresh() {
        let rows = MarketRows::default();
        // 2026-10-16 01:00 UTC = 10:00 KST.
        let received = utc_ns(2026, 10, 16, 1, 0);
        let live = |now_ns: i64, in_session: bool| Live {
            rows: &rows,
            store_blank: None,
            day: Ok(d(16)),
            in_session,
            cycle_ns: 60_000_000_000,
            market: MarketId::Kr,
            now_ns,
        };
        let reading = Ok(Reading {
            change_bp: 85,
            received_ns: received,
        });
        let fresh = live(received + 60_000_000_000, true).today(reading.clone(), "기준 지수 KOSPI");
        let (pct, at) = fresh.unwrap();
        assert!((pct - 0.85).abs() < 1e-12);
        assert_eq!(at, received);
        let stale =
            live(received + 600_000_000_000, true).today(reading.clone(), "기준 지수 KOSPI");
        assert_eq!(stale.unwrap_err()["code"], "STALE");
        // After the close the day's last value stands.
        let closed = live(received + 36_000_000_000_000, false).today(reading, "기준 지수 KOSPI");
        assert!(closed.is_ok());
        let yesterday = live(received, true).today(
            Ok(Reading {
                change_bp: 1,
                received_ns: received - 86_400_000_000_000,
            }),
            "기준 지수 KOSPI",
        );
        assert!(
            yesterday.unwrap_err()["text"]
                .as_str()
                .unwrap()
                .contains("2026-10-15")
        );
        let vs = diff(
            &Ok(1.2),
            &Err(json!({"code": "NOT_READY", "text": "행 없음"})),
            "기준 지수 KOSPI",
        );
        assert_eq!(
            vs.unwrap_err()["text"],
            "기준 지수 KOSPI 오늘 % 없음 — 행 없음"
        );
        assert!((diff(&Ok(1.2), &Ok((0.85, 0)), "x").unwrap() - 0.35).abs() < 1e-9);
    }

    /// O-26 #4 (2026-11-04): the three causes of a missing base close are told apart — the map
    /// not built (the importer's first tick after a desk restart), the instrument not in it, the
    /// base session not in it yet (with the last close's day).
    #[test]
    fn a_missing_base_close_names_which_part_is_missing() {
        let base = NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
        let closes: BTreeMap<u32, f64> = [(20_261_030, 424_500.0), (20_261_102, 446_500.0)]
            .into_iter()
            .collect();
        let empty = base_close_in("US", true, None, base).unwrap_err();
        assert!(empty.contains("임포터 첫 틱 전"), "{empty}");
        assert!(!empty.contains("레이크에 아직 없음"), "{empty}");
        let absent = base_close_in("KR", false, None, base).unwrap_err();
        assert!(
            absent.starts_with("지도 시계열에 이 종목의 완성 일봉이 없음"),
            "{absent}"
        );
        let early = base_close_in("KR", false, Some(&closes), base).unwrap_err();
        assert_eq!(
            early,
            "기준 세션 2026-11-03 의 완료 일봉 종가가 레이크에 아직 없음(지도 시계열의 마지막 종가 2026-11-02)"
        );
        let prior = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        assert_eq!(
            base_close_in("KR", false, Some(&closes), prior),
            Ok(446_500.0)
        );
    }

    /// O-26 #4 (정민님 11-04: "지수 대비 · 섹터 대비 — 종목 오늘 % 없음" before 08:15 KST): with the
    /// day's own strength blank, the sweep's last values of the base session (11-03, KST) stand —
    /// the session named, the differences from the unrounded values — and a side of another day
    /// is blank with why; a stock already swept on the day (or with no row) gives none.
    #[test]
    fn the_previous_sessions_strength_stands_with_its_date_while_the_day_has_none() {
        let base = NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
        // 06:19 UTC 11-03 = 15:19 KST, the last regular sweep of 11-03.
        let at = utc_ns(2026, 11, 3, 6, 19);
        let reading = |bp: i64, ns: i64| -> Result<Reading, Value> {
            Ok(Reading {
                change_bp: bp,
                received_ns: ns,
            })
        };
        let prev = prev_session(
            &reading(-168, at),
            &reading(-55, at),
            &reading(120, at),
            base,
            MarketId::Kr,
        )
        .expect("the base session's values");
        assert_eq!(prev["session"], "2026-11-03");
        assert_eq!(prev["today_pct"], -1.68);
        assert_eq!(prev["index_today_pct"], -0.55);
        assert_eq!(prev["vs_index_pp"], -1.13);
        assert_eq!(prev["vs_sector_pp"], -2.88);
        assert_eq!(prev["basis"], PREV_SESSION_BASIS);
        assert!(
            prev["at"]
                .as_str()
                .is_some_and(|t| t.starts_with("2026-11-03T06:19"))
        );
        assert!(blank::reasonless_nulls(&prev).is_empty(), "{prev}");
        // The sector's last value is of 11-02: that side is blank with why, the rest stands.
        let prev = prev_session(
            &reading(-168, at),
            &reading(-55, at),
            &reading(120, at - 86_400_000_000_000),
            base,
            MarketId::Kr,
        )
        .unwrap();
        assert!(prev["vs_sector_pp"].is_null());
        let why = prev["vs_sector_pp_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("2026-11-02 의 것"), "{why}");
        assert_eq!(prev["vs_index_pp"], -1.13);
        let none: Result<Reading, Value> = Err(json!({"code": "NOT_READY", "text": "행 없음"}));
        let prev = prev_session(&reading(-168, at), &none, &none, base, MarketId::Kr).unwrap();
        assert!(
            prev["vs_index_pp_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("기준 종목 의 2026-11-03 값 없음 — 행 없음"),
            "{prev}"
        );
        // The stock swept on the day already (11-04 09:05 KST), or no stock row: nothing.
        let today = utc_ns(2026, 11, 4, 0, 5);
        let swept = prev_session(
            &reading(30, today),
            &reading(10, today),
            &none,
            base,
            MarketId::Kr,
        );
        assert!(swept.is_none());
        assert!(prev_session(&none, &reading(10, at), &none, base, MarketId::Kr).is_none());
    }

    fn utc_ns(y: i32, m: u32, day: u32, h: u32, min: u32) -> i64 {
        chrono::Utc
            .with_ymd_and_hms(y, m, day, h, min, 0)
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap()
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
