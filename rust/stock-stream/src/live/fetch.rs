//! The live view's KIS REST calls and what their answers say.
//!
//! Every call is a quotation `GET` through [`crate::tape::QuoteApi`] (the
//! collector's [`crate::rest::KisRest`] — quote key, no account field; a
//! scripted fake in the goldens). Every answer below was read off the live
//! wire on 2026-09-28 (KR after its 20:00 close, US pre-market):
//!
//! | TR | what the view takes | clock |
//! |---|---|---|
//! | `FHKST03010200` 당일분봉 (30 rows, newest first) | the forming and the last 29 minutes; `output1` = price, previous close, day volume of the division | `stck_bsop_date` + `stck_cntg_hour` = minute **start**, KST |
//! | `FHKST03010230` 일자별분봉 (120 rows ≤ anchor, any date) | a trade date's minutes, paged back | same |
//! | `FHKST01010200` 호가 | top of book (`output1`), price / previous close / day OHLC (`output2`) | `aspr_acpt_hour` = the book's time, KST |
//! | `HHDFS76950200` 해외분봉 (120 rows, `NEXT`/`KEYB`) | minutes of the exchange asked (`NAS` 04:00–20:00 ET, `BAQ` 20:00–04:00 ET) | `tymd` = trade date, `xymd`+`xhms` = minute start, ET |
//! | `HHDFS76200100` 해외호가 | `output1` last / base (previous close) / day OHLC, `output2` top of book | `dymd`+`dhms` = **KST** (measured: `NAS` answered `215114` at 21:51 KST, `BAQ` `170000` = its 17:00 KST close) |
//!
//! A US ticker asked on an exchange that does not list it is answered with
//! empty strings (`rsym = ""`), which is how an unknown listing venue is found
//! rather than guessed: [`us_book_facts`] returns `None` for it.
//!
//! # A minute is a bar only when it traded
//!
//! A zero-volume row is no bar. The domestic chart's newest row is the
//! forming minute, and until that minute's first print KIS repeats the
//! previous minute's volume in it (the official example's note; the 20:00
//! row after the close repeats 19:59 exactly) — so a forming row whose day
//! cumulative value (`acml_tr_pbmn`) equals the previous minute's has not
//! traded and is dropped. A minute is complete once it ended
//! [`crate::tape::MINUTE_SETTLE_NS`] before the answer arrived.

use chrono::{NaiveDate, TimeZone};
use serde::Serialize;
use serde_json::Value;
use stock_data::calendar::session::{LocalMinute, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_provider::kis::symbols::to_kis_us;

use crate::error::StreamError;
use crate::live::session::{DisplaySession, kr_division, session_of_minute_with_hours};
use crate::tape::{
    KR_BOOK_PATH, KR_BOOK_TR, KR_MINUTE_PATH, KR_MINUTE_TR, MINUTE_SETTLE_NS, QuoteApi,
    US_BOOK_PATH, US_BOOK_TR, US_MINUTE_PATH, US_MINUTE_TR, decimal_at,
};

/// Domestic minute chart of any date (120 rows at or before the anchor).
pub const KR_DAY_MINUTE_PATH: &str =
    "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice";
/// Its TR.
pub const KR_DAY_MINUTE_TR: &str = "FHKST03010230";
/// Rows a full page of either minute chart that pages holds.
pub const PAGE_ROWS: usize = 120;
/// Domestic price scale (whole won).
pub const KR_SCALE: u8 = 0;
/// US price scale (`MarketId::price_scale`); a finer print is refused.
pub const US_SCALE: u8 = 4;

const SECOND_NS: i64 = 1_000_000_000;
const MINUTE_NS: i64 = 60 * SECOND_NS;

/// One cached minute bar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveBar {
    /// Market.
    pub market: MarketId,
    /// KR code or US ticker.
    pub symbol: String,
    /// The trade date the minute belongs to (`YYYY-MM-DD`) — a US day-market
    /// minute at 21:00 ET belongs to the next day's session.
    pub trade_date: String,
    /// Minute start, Unix ns.
    pub ts_ns: i64,
    /// Session.
    pub session: DisplaySession,
    /// Division / exchange the minute was read from (`J`, `UN`, `NAS`, `BAQ`, …).
    pub venue: String,
    /// Open, raw at `price_scale`.
    pub open: i64,
    /// High.
    pub high: i64,
    /// Low.
    pub low: i64,
    /// Close (the last print so far, for a forming minute).
    pub close: i64,
    /// Price scale.
    pub price_scale: u8,
    /// Shares.
    pub volume: i64,
    /// The minute had ended when this was read.
    pub complete: bool,
    /// When the answer arrived, Unix ns.
    pub received_ns: i64,
}

/// One minute row as a chart page states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinuteRow {
    /// Trade date.
    pub trade_date: NaiveDate,
    /// Minute start, Unix ns.
    pub ts_ns: i64,
    /// The market-local minute of the start.
    pub minute: LocalMinute,
    /// Open.
    pub open: i64,
    /// High.
    pub high: i64,
    /// Low.
    pub low: i64,
    /// Close.
    pub close: i64,
    /// Volume.
    pub volume: i64,
    /// KR: the day's cumulative traded value at the row.
    pub cumulative: Option<i64>,
}

fn text(row: &Value, key: &str) -> Option<String> {
    match row.get(key)? {
        Value::String(text) => {
            let text = text.trim().replace(',', "");
            (!text.is_empty()).then_some(text)
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn ymd(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw, "%Y%m%d").ok()
}

fn hms(raw: &str) -> Option<(u32, u32, u32)> {
    if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: u32 = raw[0..2].parse().ok()?;
    let m: u32 = raw[2..4].parse().ok()?;
    let s: u32 = raw[4..6].parse().ok()?;
    (h < 24 && m < 60 && s < 60).then_some((h, m, s))
}

/// The instant a wall-clock `YYYYMMDD` + `HHMMSS` names in `market`'s zone —
/// `None` for a malformed stamp or one a DST change makes ambiguous.
pub fn local_ns(market: MarketId, date: &str, time: &str) -> Option<i64> {
    local_ns_in(market_tz(market), date, time)
}

fn local_ns_in(tz: chrono_tz::Tz, date: &str, time: &str) -> Option<i64> {
    let day = ymd(date)?;
    let (h, m, s) = hms(time)?;
    let naive = day.and_hms_opt(h, m, s)?;
    tz.from_local_datetime(&naive)
        .single()?
        .timestamp_nanos_opt()
}

fn minute_of(market: MarketId, ts_ns: i64) -> LocalMinute {
    stock_data::calendar::session::local_minute(ts_ns, market_tz(market))
}

fn first(value: Option<&Value>) -> Option<&Value> {
    match value? {
        Value::Array(rows) => rows.first(),
        other => Some(other),
    }
    .filter(|value| value.is_object())
}

/// The rows of a domestic minute page (`FHKST03010200` or `FHKST03010230`).
/// A row without a date, a label or a price is skipped.
pub fn kr_rows(body: &Value) -> Vec<MinuteRow> {
    let Some(rows) = body.get("output2").and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let date = text(row, "stck_bsop_date")?;
            let label = text(row, "stck_cntg_hour")?;
            let ts_ns = local_ns(MarketId::Kr, &date, &label)?;
            let int = |key: &str| text(row, key).and_then(|raw| decimal_at(&raw, KR_SCALE));
            Some(MinuteRow {
                trade_date: ymd(&date)?,
                ts_ns,
                minute: minute_of(MarketId::Kr, ts_ns),
                open: int("stck_oprc")?,
                high: int("stck_hgpr")?,
                low: int("stck_lwpr")?,
                close: int("stck_prpr")?,
                volume: int("cntg_vol")?,
                cumulative: int("acml_tr_pbmn"),
            })
        })
        .collect()
}

/// The rows of an overseas minute page (`HHDFS76950200`), and how many rows
/// the page held in all (a short page ends the history).
pub fn us_rows(body: &Value) -> (Vec<MinuteRow>, usize) {
    let Some(rows) = body.get("output2").and_then(Value::as_array) else {
        return (Vec::new(), 0);
    };
    let parsed = rows
        .iter()
        .filter_map(|row| {
            let trade_date = ymd(&text(row, "tymd")?)?;
            let ts_ns = local_ns(MarketId::Us, &text(row, "xymd")?, &text(row, "xhms")?)?;
            let price = |key: &str| text(row, key).and_then(|raw| decimal_at(&raw, US_SCALE));
            Some(MinuteRow {
                trade_date,
                ts_ns,
                minute: minute_of(MarketId::Us, ts_ns),
                open: price("open")?,
                high: price("high")?,
                low: price("low")?,
                close: price("last")?,
                volume: text(row, "evol").and_then(|raw| decimal_at(&raw, 0))?,
                cumulative: None,
            })
        })
        .collect();
    (parsed, rows.len())
}

/// The bars `rows` make: those of the `keep` sessions (the venue's own),
/// traded, geometrically whole, one per minute (the first row of a minute
/// wins — pages are newest first and a later page never revises), and — for
/// the forming minute — only once it has printed (module doc).
#[allow(clippy::too_many_arguments)]
pub fn bars_from_rows(
    market: MarketId,
    symbol: &str,
    venue: &str,
    keep: &[DisplaySession],
    rows: &[MinuteRow],
    received_ns: i64,
    early_close: impl Fn(NaiveDate) -> bool,
) -> Vec<LiveBar> {
    bars_from_rows_with_hours(market, symbol, venue, keep, rows, received_ns, |date| {
        Some(stock_data::calendar::SessionHours::standard(
            market,
            early_close(date),
        ))
    })
}

/// Dated-calendar variant. Rows without known hours are not labelled with guessed sessions.
#[allow(clippy::too_many_arguments)]
pub fn bars_from_rows_with_hours(
    market: MarketId,
    symbol: &str,
    venue: &str,
    keep: &[DisplaySession],
    rows: &[MinuteRow],
    received_ns: i64,
    hours_on: impl Fn(NaiveDate) -> Option<stock_data::calendar::SessionHours>,
) -> Vec<LiveBar> {
    let mut by_ts: std::collections::BTreeMap<i64, MinuteRow> = std::collections::BTreeMap::new();
    for row in rows {
        by_ts.entry(row.ts_ns).or_insert(*row);
    }
    if market == MarketId::Kr && venue == kr_division(DisplaySession::Regular) {
        relabel_closing_auction(&mut by_ts, &hours_on);
    }
    let scale = match market {
        MarketId::Kr => KR_SCALE,
        MarketId::Us => US_SCALE,
    };
    let mut out = Vec::new();
    for (ts, row) in &by_ts {
        let Some(hours) = hours_on(row.trade_date) else {
            continue;
        };
        let Some(session) = session_of_minute_with_hours(market, row.minute, hours) else {
            continue;
        };
        if !keep.contains(&session) || row.volume <= 0 {
            continue;
        }
        if row.low > row.open.min(row.close) || row.high < row.open.max(row.close) {
            continue;
        }
        let complete = ts + MINUTE_NS + MINUTE_SETTLE_NS <= received_ns;
        if !complete
            && let (Some(now), Some((_, before))) = (row.cumulative, by_ts.range(..*ts).next_back())
            && before.ts_ns == ts - MINUTE_NS
            && before.cumulative == Some(now)
        {
            // The forming minute has not printed: KIS repeats the previous one.
            continue;
        }
        out.push(LiveBar {
            market,
            symbol: symbol.to_string(),
            trade_date: row.trade_date.format("%Y-%m-%d").to_string(),
            ts_ns: *ts,
            session,
            venue: venue.to_string(),
            open: row.open,
            high: row.high,
            low: row.low,
            close: row.close,
            price_scale: scale,
            volume: row.volume,
            complete,
            received_ns,
        });
    }
    out
}

/// Minutes after `session_complete` within which a KRX row is the closing
/// auction's print ([`relabel_closing_auction`]).
const CLOSING_AUCTION_WINDOW_MIN: u16 = 10;

/// KIS labels some names' KRX closing-auction print a few minutes after the
/// close instead of at it — measured `153200` (SB-43b, 2026-10-13: the row's
/// close and volume are Creon's 15:30 bar, and no `153000` row comes beside
/// it; all 196 such rows in the lake's minute history sit at 15:32).
/// Classified by its label it would fall after `session_complete` and leave
/// the regular session without its closing auction. On the KRX (`J`) feed —
/// nothing else prints there between 15:30 and 15:40; the after-market rows
/// come from `UN`, which keeps trading — a trade date with no
/// `session_complete` row has its first row within
/// [`CLOSING_AUCTION_WINDOW_MIN`] after it moved there. The same rule as the
/// backfill parser (`stockbot_io.providers.kis_minute.closing_auction_relabel`).
fn relabel_closing_auction(
    by_ts: &mut std::collections::BTreeMap<i64, MinuteRow>,
    hours_on: &impl Fn(NaiveDate) -> Option<stock_data::calendar::SessionHours>,
) {
    let mut moves: Vec<(i64, i64, LocalMinute)> = Vec::new();
    let dates: std::collections::BTreeSet<NaiveDate> =
        by_ts.values().map(|row| row.trade_date).collect();
    for date in dates {
        let Some(hours) = hours_on(date) else {
            continue;
        };
        let close = hours.session_complete.minutes_since_midnight();
        let mut has_close = false;
        let mut late: Option<&MinuteRow> = None;
        for row in by_ts.values().filter(|row| row.trade_date == date) {
            let minute = row.minute.minutes_since_midnight();
            if minute == close {
                has_close = true;
            } else if minute > close
                && minute < close + CLOSING_AUCTION_WINDOW_MIN
                && late.is_none_or(|first| row.ts_ns < first.ts_ns)
            {
                late = Some(row);
            }
        }
        if let (false, Some(row)) = (has_close, late) {
            let shift = i64::from(row.minute.minutes_since_midnight() - close) * MINUTE_NS;
            moves.push((row.ts_ns, row.ts_ns - shift, hours.session_complete));
        }
    }
    for (from, to, minute) in moves {
        if let Some(mut row) = by_ts.remove(&from) {
            row.ts_ns = to;
            row.minute = minute;
            by_ts.insert(to, row);
        }
    }
}

/// Book levels a quote carries at most (KRX: 10 a side).
pub const BOOK_LEVELS: usize = 10;

/// One level of the book, the best first. A side the answer leaves blank (a
/// price of 0, a missing field) is `None` — never a zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct BookLevel {
    /// Bid price at this level.
    pub bid: Option<i64>,
    /// Size resting at that bid.
    pub bid_size: Option<i64>,
    /// Ask price at this level.
    pub ask: Option<i64>,
    /// Size resting at that ask.
    pub ask_size: Option<i64>,
}

impl BookLevel {
    fn is_empty(&self) -> bool {
        self.bid.is_none() && self.ask.is_none()
    }
}

/// What a quote answer states. Every field is `None` when the answer does
/// not carry it — never a zero.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct QuoteFacts {
    /// Last price.
    pub price: Option<i64>,
    /// Previous regular close (KR 기준가, US `base`).
    pub prev_close: Option<i64>,
    /// The division's day open.
    pub day_open: Option<i64>,
    /// Day high.
    pub day_high: Option<i64>,
    /// Day low.
    pub day_low: Option<i64>,
    /// Day volume.
    pub day_volume: Option<i64>,
    /// Best bid.
    pub bid: Option<i64>,
    /// Best ask.
    pub ask: Option<i64>,
    /// Size at the best bid.
    pub bid_size: Option<i64>,
    /// Size at the best ask.
    pub ask_size: Option<i64>,
    /// The book's own time, when stated and not after its receipt.
    pub quoted_at_ns: Option<i64>,
    /// The book, best level first, up to [`BOOK_LEVELS`] — empty when the
    /// answer states only the top (US) or no book. Level 1 is `bid` · `ask`.
    pub levels: Vec<BookLevel>,
    /// Total resting bid size the venue states (KR `total_bidp_rsqn`).
    pub total_bid_size: Option<i64>,
    /// Total resting ask size the venue states (KR `total_askp_rsqn`).
    pub total_ask_size: Option<i64>,
}

fn positive(value: Option<i64>) -> Option<i64> {
    value.filter(|v| *v > 0)
}

/// `FHKST01010200`: the book (10 levels a side and the stated totals), the
/// book time and the division's price / previous close / day OHLC. Trailing
/// levels the answer leaves blank are dropped; a blank inside is kept `None`.
pub fn kr_book_facts(body: &Value, received_ns: i64) -> QuoteFacts {
    let book = first(body.get("output1"));
    let head = first(body.get("output2"));
    let int = |row: Option<&Value>, key: &str| {
        row.and_then(|row| text(row, key))
            .and_then(|raw| decimal_at(&raw, KR_SCALE))
    };
    let today = local_datetime(received_ns, market_tz(MarketId::Kr))
        .format("%Y%m%d")
        .to_string();
    let quoted_at_ns = book
        .and_then(|row| text(row, "aspr_acpt_hour"))
        .and_then(|label| local_ns(MarketId::Kr, &today, &label))
        .filter(|at| *at <= received_ns);
    let size = |key: String| int(book, &key).filter(|v| *v >= 0);
    let mut levels: Vec<BookLevel> = (1..=BOOK_LEVELS)
        .map(|n| BookLevel {
            bid: positive(int(book, &format!("bidp{n}"))),
            bid_size: size(format!("bidp_rsqn{n}")),
            ask: positive(int(book, &format!("askp{n}"))),
            ask_size: size(format!("askp_rsqn{n}")),
        })
        .collect();
    while levels.last().is_some_and(BookLevel::is_empty) {
        levels.pop();
    }
    let top = levels.first().copied().unwrap_or_default();
    QuoteFacts {
        price: positive(int(head, "stck_prpr")),
        prev_close: positive(int(head, "stck_sdpr")),
        day_open: positive(int(head, "stck_oprc")),
        day_high: positive(int(head, "stck_hgpr")),
        day_low: positive(int(head, "stck_lwpr")),
        day_volume: None,
        bid: top.bid,
        ask: top.ask,
        bid_size: top.bid_size,
        ask_size: top.ask_size,
        quoted_at_ns,
        levels,
        total_bid_size: size("total_bidp_rsqn".into()),
        total_ask_size: size("total_askp_rsqn".into()),
    }
}

/// `FHKST03010200` `output1`: the division's price, previous close and day
/// volume.
pub fn kr_chart_facts(body: &Value) -> QuoteFacts {
    let head = first(body.get("output1"));
    let int = |key: &str| {
        head.and_then(|row| text(row, key))
            .and_then(|raw| decimal_at(&raw, KR_SCALE))
    };
    QuoteFacts {
        price: positive(int("stck_prpr")),
        prev_close: positive(int("stck_prdy_clpr")),
        day_volume: int("acml_vol").filter(|v| *v >= 0),
        ..QuoteFacts::default()
    }
}

/// `HHDFS76200100`: last, previous close, day OHLC, top of book and the book
/// time (KST). `None` when the exchange asked does not list the ticker
/// (`rsym` empty) — the answer to "is it listed there", not a quote.
pub fn us_book_facts(body: &Value, received_ns: i64) -> Option<QuoteFacts> {
    let head = first(body.get("output1"))?;
    text(head, "rsym")?;
    let levels = first(body.get("output2"));
    let price = |row: Option<&Value>, key: &str| {
        row.and_then(|row| text(row, key))
            .and_then(|raw| decimal_at(&raw, US_SCALE))
    };
    let size = |key: &str| {
        levels
            .and_then(|row| text(row, key))
            .and_then(|raw| decimal_at(&raw, 0))
            .filter(|v| *v >= 0)
    };
    let quoted_at_ns = match (text(head, "dymd"), text(head, "dhms")) {
        (Some(date), Some(time)) => local_ns(MarketId::Kr, &date, &time),
        _ => None,
    }
    .filter(|at| *at <= received_ns);
    Some(QuoteFacts {
        price: positive(price(Some(head), "last")),
        prev_close: positive(price(Some(head), "base")),
        day_open: positive(price(Some(head), "open")),
        day_high: positive(price(Some(head), "high")),
        day_low: positive(price(Some(head), "low")),
        day_volume: None,
        bid: positive(price(levels, "pbid1")),
        ask: positive(price(levels, "pask1")),
        bid_size: size("vbid1"),
        ask_size: size("vask1"),
        quoted_at_ns,
        ..QuoteFacts::default()
    })
}

/// The socket's book (`stock_provider::quote::CanonicalQuote`) as quote facts
/// at `scale` (the market's quote scale): the top, up to [`BOOK_LEVELS`]
/// levels, the stated totals and the book's own time. `None` when a price
/// does not fit the scale without losing digits — a book is never rounded.
pub fn socket_book_facts(
    quote: &stock_provider::quote::CanonicalQuote,
    scale: u8,
) -> Option<QuoteFacts> {
    let price = |level: Option<stock_provider::quote::Level>| -> Result<Option<i64>, ()> {
        level
            .map(|l| {
                l.price()
                    .normalize_to(scale)
                    .map(|p| p.raw())
                    .map_err(|_| ())
            })
            .transpose()
    };
    let size = |level: Option<stock_provider::quote::Level>| -> Result<Option<i64>, ()> {
        level
            .map(|l| l.size().normalize_to(0).map(|s| s.raw()).map_err(|_| ()))
            .transpose()
    };
    let total = |t: Option<stock_domain::numeric::Fixed>| -> Result<Option<i64>, ()> {
        t.map(|t| t.normalize_to(0).map(|s| s.raw()).map_err(|_| ()))
            .transpose()
    };
    let mut levels = Vec::with_capacity(BOOK_LEVELS);
    for (bid, ask) in quote.depth().iter().take(BOOK_LEVELS) {
        levels.push(BookLevel {
            bid: price(*bid).ok()?,
            bid_size: size(*bid).ok()?,
            ask: price(*ask).ok()?,
            ask_size: size(*ask).ok()?,
        });
    }
    while levels.last().is_some_and(BookLevel::is_empty) {
        levels.pop();
    }
    Some(QuoteFacts {
        bid: price(quote.bid()).ok()?,
        ask: price(quote.ask()).ok()?,
        bid_size: size(quote.bid()).ok()?,
        ask_size: size(quote.ask()).ok()?,
        quoted_at_ns: Some(quote.pit().occurred_at_ns()),
        levels,
        total_bid_size: total(quote.total_bid_size()).ok()?,
        total_ask_size: total(quote.total_ask_size()).ok()?,
        ..QuoteFacts::default()
    })
}

/// The newest row of an overseas page — the forming minute's close is the
/// last print.
pub fn us_page_last(rows: &[MinuteRow]) -> Option<&MinuteRow> {
    rows.iter().max_by_key(|row| row.ts_ns)
}

// ── calls ───────────────────────────────────────────────────────────────────

/// `HHMMSS` of `ts_ns` in `market`'s zone.
pub fn local_hms(market: MarketId, ts_ns: i64) -> String {
    local_datetime(ts_ns, market_tz(market))
        .format("%H%M%S")
        .to_string()
}

/// The newest domestic page of `division` (the forming minute first).
///
/// # Errors
///
/// The call's.
pub async fn kr_latest<A: QuoteApi>(
    api: &mut A,
    symbol: &str,
    division: &str,
    now_ns: i64,
) -> Result<(Value, i64), StreamError> {
    let hour = local_hms(MarketId::Kr, now_ns);
    let body = api
        .get(
            KR_MINUTE_PATH,
            KR_MINUTE_TR,
            &[
                ("FID_ETC_CLS_CODE", ""),
                ("FID_COND_MRKT_DIV_CODE", division),
                ("FID_INPUT_ISCD", symbol),
                ("FID_INPUT_HOUR_1", &hour),
                ("FID_PW_DATA_INCU_YN", "Y"),
            ],
        )
        .await?;
    Ok((body, api.now_ns()?))
}

/// One domestic page of `date` at or before `anchor` (`HHMMSS`).
///
/// # Errors
///
/// The call's.
pub async fn kr_day_page<A: QuoteApi>(
    api: &mut A,
    symbol: &str,
    division: &str,
    date: NaiveDate,
    anchor: &str,
) -> Result<(Value, i64), StreamError> {
    let day = date.format("%Y%m%d").to_string();
    let body = api
        .get(
            KR_DAY_MINUTE_PATH,
            KR_DAY_MINUTE_TR,
            &[
                ("FID_COND_MRKT_DIV_CODE", division),
                ("FID_INPUT_ISCD", symbol),
                ("FID_INPUT_HOUR_1", anchor),
                ("FID_INPUT_DATE_1", &day),
                ("FID_PW_DATA_INCU_YN", "Y"),
                ("FID_FAKE_TICK_INCU_YN", "N"),
            ],
        )
        .await?;
    Ok((body, api.now_ns()?))
}

/// The domestic book of `division`.
///
/// # Errors
///
/// The call's.
pub async fn kr_book<A: QuoteApi>(
    api: &mut A,
    symbol: &str,
    division: &str,
) -> Result<(Value, i64), StreamError> {
    let body = api
        .get(
            KR_BOOK_PATH,
            KR_BOOK_TR,
            &[
                ("FID_COND_MRKT_DIV_CODE", division),
                ("FID_INPUT_ISCD", symbol),
            ],
        )
        .await?;
    Ok((body, api.now_ns()?))
}

/// One overseas minute page of `exchange`: the newest (`keyb = None`) or the
/// one before `keyb` (`YYYYMMDDHHMMSS`, exchange-local).
///
/// # Errors
///
/// The call's.
pub async fn us_page<A: QuoteApi>(
    api: &mut A,
    symbol: &str,
    exchange: &str,
    keyb: Option<&str>,
) -> Result<(Value, i64), StreamError> {
    let limit = PAGE_ROWS.to_string();
    let (next, key) = match keyb {
        Some(key) => ("1", key),
        None => ("", ""),
    };
    // KIS's spelling of the ticker (`BRK.B` → `BRK/B`).
    let symb = to_kis_us(symbol);
    let body = api
        .get(
            US_MINUTE_PATH,
            US_MINUTE_TR,
            &[
                ("AUTH", ""),
                ("EXCD", exchange),
                ("SYMB", &symb),
                ("NMIN", "1"),
                ("PINC", "1"),
                ("NEXT", next),
                ("NREC", &limit),
                ("FILL", ""),
                ("KEYB", key),
            ],
        )
        .await?;
    Ok((body, api.now_ns()?))
}

/// The overseas book of `exchange`.
///
/// # Errors
///
/// The call's.
pub async fn us_book<A: QuoteApi>(
    api: &mut A,
    symbol: &str,
    exchange: &str,
) -> Result<(Value, i64), StreamError> {
    let symb = to_kis_us(symbol);
    let body = api
        .get(
            US_BOOK_PATH,
            US_BOOK_TR,
            &[("AUTH", ""), ("EXCD", exchange), ("SYMB", &symb)],
        )
        .await?;
    Ok((body, api.now_ns()?))
}

/// The `KEYB` cursor one minute before `ts_ns` (exchange-local).
pub fn us_cursor_before(ts_ns: i64) -> String {
    local_datetime(ts_ns - MINUTE_NS, market_tz(MarketId::Us))
        .format("%Y%m%d%H%M%S")
        .to_string()
}

/// The domestic anchor one minute before `ts_ns`.
pub fn kr_anchor_before(ts_ns: i64) -> String {
    local_hms(MarketId::Kr, ts_ns - MINUTE_NS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kr_row(hhmmss: &str, price: &str, volume: &str, cumulative: &str) -> serde_json::Value {
        json!({"stck_bsop_date":"20260821","stck_cntg_hour":hhmmss,"stck_prpr":price,"stck_oprc":price,
               "stck_hgpr":price,"stck_lwpr":price,"cntg_vol":volume,"acml_tr_pbmn":cumulative})
    }

    #[test]
    fn a_closing_auction_labelled_15_32_is_the_regular_close_on_the_krx_feed_only() {
        // 293780 2026-08-21 (SB-43b): KIS gave the closing auction at 15:32;
        // Creon's 15:30 bar is 6,800 x 10,005 (the minute history: 10,001).
        let body = json!({"output2": [
            kr_row("153200", "6800", "10001", "1000000000"),
            kr_row("151900", "5990", "336", "931993280"),
            kr_row("151800", "5990", "100", "929980640")
        ]});
        let rows = kr_rows(&body);
        let later = local_ns(MarketId::Kr, "20260821", "200000").expect("instant");
        let regular = bars_from_rows(
            MarketId::Kr,
            "293780",
            "J",
            &[DisplaySession::Regular],
            &rows,
            later,
            |_| false,
        );
        let last = regular.last().expect("bars");
        let at_15_30 = local_ns(MarketId::Kr, "20260821", "153000").expect("instant");
        assert_eq!(
            (last.ts_ns, last.close, last.volume),
            (at_15_30, 6800, 10001)
        );
        assert_eq!(regular.len(), 3);
        // The consolidated feed keeps trading after 15:30: nothing moves there.
        let after = bars_from_rows(
            MarketId::Kr,
            "293780",
            "UN",
            &[DisplaySession::After],
            &rows,
            later,
            |_| false,
        );
        let at_15_32 = local_ns(MarketId::Kr, "20260821", "153200").expect("instant");
        assert_eq!(
            after.iter().map(|b| b.ts_ns).collect::<Vec<_>>(),
            vec![at_15_32]
        );
        // A day with its 15:30 row keeps a later row where it is.
        let body = json!({"output2": [
            kr_row("153200", "6800", "5", "1000034000"),
            kr_row("153000", "6800", "10001", "1000000000"),
            kr_row("151900", "5990", "336", "931993280")
        ]});
        let rows = kr_rows(&body);
        let regular = bars_from_rows(
            MarketId::Kr,
            "293780",
            "J",
            &[DisplaySession::Regular],
            &rows,
            later,
            |_| false,
        );
        assert_eq!(
            regular.last().map(|b| (b.ts_ns, b.volume)),
            Some((at_15_30, 10001))
        );
        assert_eq!(regular.len(), 2);
    }

    #[test]
    fn a_forming_domestic_minute_counts_only_once_it_printed() {
        // 19:59 traded; the 20:00 row repeats it (no print yet).
        let body = json!({"output2": [
            {"stck_bsop_date":"20260928","stck_cntg_hour":"200000","stck_prpr":"270000","stck_oprc":"270000","stck_hgpr":"270000","stck_lwpr":"269500","cntg_vol":"94996","acml_tr_pbmn":"9893654684750"},
            {"stck_bsop_date":"20260928","stck_cntg_hour":"195900","stck_prpr":"270000","stck_oprc":"270000","stck_hgpr":"270000","stck_lwpr":"269500","cntg_vol":"94996","acml_tr_pbmn":"9893654684750"},
            {"stck_bsop_date":"20260928","stck_cntg_hour":"195800","stck_prpr":"270000","stck_oprc":"269500","stck_hgpr":"270000","stck_lwpr":"269500","cntg_vol":"58714","acml_tr_pbmn":"9868032472750"}
        ]});
        let rows = kr_rows(&body);
        assert_eq!(rows.len(), 3);
        let at_20_00_30 = local_ns(MarketId::Kr, "20260928", "200030").expect("instant");
        let bars = bars_from_rows(
            MarketId::Kr,
            "005930",
            "UN",
            &[DisplaySession::Pre, DisplaySession::After],
            &rows,
            at_20_00_30,
            |_| false,
        );
        // 20:00 is no session anyway; 19:59 is complete, 19:58 too.
        assert_eq!(bars.len(), 2);
        assert!(
            bars.iter()
                .all(|b| b.complete && b.session == DisplaySession::After)
        );
        // At 19:59:30 the 19:59 row is forming and has printed (its cumulative
        // moved from 19:58's), so it is kept as forming.
        let at_19_59_30 = local_ns(MarketId::Kr, "20260928", "195930").expect("instant");
        let bars = bars_from_rows(
            MarketId::Kr,
            "005930",
            "UN",
            &[DisplaySession::After],
            &rows[1..],
            at_19_59_30,
            |_| false,
        );
        assert_eq!(bars.last().map(|b| b.complete), Some(false));
        // The same row with the previous cumulative has not printed.
        let mut stale = rows[1];
        stale.cumulative = rows[2].cumulative;
        let bars = bars_from_rows(
            MarketId::Kr,
            "005930",
            "UN",
            &[DisplaySession::After],
            &[stale, rows[2]],
            at_19_59_30,
            |_| false,
        );
        assert_eq!(bars.len(), 1);
    }

    #[test]
    fn overseas_rows_carry_their_trade_date_and_session() {
        let body = json!({"output2": [
            {"tymd":"20260928","xymd":"20260927","xhms":"210000","kymd":"20260928","khms":"100000","open":"340.1","high":"340.2","low":"340.0","last":"340.2","evol":"10","eamt":"3402"},
            {"tymd":"20260928","xymd":"20260928","xhms":"084900","kymd":"20260928","khms":"214900","open":"339.9279","high":"340.0800","low":"339.9094","last":"339.9094","evol":"280","eamt":"95205"},
            {"tymd":"20260928","xymd":"20260928","xhms":"084800","kymd":"20260928","khms":"214800","open":"340.0250","high":"340.0755","low":"339.9000","last":"340.0755","evol":"0","eamt":"0"}
        ]});
        let (rows, held) = us_rows(&body);
        assert_eq!((rows.len(), held), (3, 3));
        let received = local_ns(MarketId::Us, "20260928", "085005").expect("instant");
        let bars = bars_from_rows(
            MarketId::Us,
            "AAPL",
            "NAS",
            &[
                DisplaySession::Pre,
                DisplaySession::Regular,
                DisplaySession::After,
            ],
            &rows,
            received,
            |_| false,
        );
        // The day-market row is not the NAS feed's; the zero-volume row is no bar.
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].session, DisplaySession::Pre);
        assert_eq!(bars[0].close, 3_399_094);
        assert!(bars[0].complete);
        let day = bars_from_rows(
            MarketId::Us,
            "AAPL",
            "BAQ",
            &[DisplaySession::Day],
            &rows,
            received,
            |_| false,
        );
        assert_eq!(day.len(), 1);
        assert_eq!(day[0].trade_date, "2026-09-28");
        assert_eq!(day[0].session, DisplaySession::Day);
    }

    /// The KR answer's ten levels a side and its totals, as stated: level 1 is
    /// the top, a blank level inside stays `None` (never 0), trailing blanks are
    /// dropped.
    #[test]
    fn the_kr_book_is_read_ten_levels_deep_with_its_totals() {
        let received = local_ns(MarketId::Kr, "20260928", "100500").expect("instant");
        let mut book = serde_json::Map::new();
        book.insert("aspr_acpt_hour".into(), json!("100459"));
        for n in 1..=8 {
            book.insert(format!("askp{n}"), json!(format!("{}", 270_000 + 500 * n)));
            book.insert(
                format!("bidp{n}"),
                json!(format!("{}", 270_000 - 500 * (n - 1))),
            );
            book.insert(format!("askp_rsqn{n}"), json!(format!("{}", 100 * n)));
            book.insert(format!("bidp_rsqn{n}"), json!(format!("{}", 1_000 * n)));
        }
        // Level 5's bid side blank; levels 9 and 10 blank (a thin book).
        book.insert("bidp5".into(), json!("0"));
        book.insert("bidp_rsqn5".into(), json!(""));
        for n in 9..=10 {
            for side in ["askp", "bidp", "askp_rsqn", "bidp_rsqn"] {
                book.insert(format!("{side}{n}"), json!("0"));
            }
        }
        book.insert("total_askp_rsqn".into(), json!("3600"));
        book.insert("total_bidp_rsqn".into(), json!("31000"));
        let kr = kr_book_facts(
            &json!({"output1": book, "output2": {"stck_prpr":"270000"}}),
            received,
        );
        assert_eq!(kr.levels.len(), 8);
        assert_eq!(
            kr.levels[0],
            BookLevel {
                bid: Some(270_000),
                bid_size: Some(1_000),
                ask: Some(270_500),
                ask_size: Some(100)
            }
        );
        assert_eq!(
            (kr.bid, kr.ask, kr.bid_size, kr.ask_size),
            (Some(270_000), Some(270_500), Some(1_000), Some(100))
        );
        assert_eq!((kr.levels[4].bid, kr.levels[4].bid_size), (None, None));
        assert_eq!(kr.levels[4].ask, Some(272_500));
        assert_eq!(kr.levels[7].ask, Some(274_000));
        assert_eq!(
            (kr.total_ask_size, kr.total_bid_size),
            (Some(3_600), Some(31_000))
        );
    }

    #[test]
    fn quote_answers_are_read_as_stated() {
        let received = local_ns(MarketId::Kr, "20260928", "215500").expect("instant");
        let kr = kr_book_facts(
            &json!({
                "output1": {"aspr_acpt_hour":"200000","askp1":"270000","bidp1":"269500","askp_rsqn1":"42423","bidp_rsqn1":"32788"},
                "output2": {"stck_prpr":"270000","stck_sdpr":"285500","stck_oprc":"284500","stck_hgpr":"285500","stck_lwpr":"268500"}
            }),
            received,
        );
        assert_eq!(kr.price, Some(270_000));
        assert_eq!(kr.prev_close, Some(285_500));
        assert_eq!((kr.bid, kr.ask), (Some(269_500), Some(270_000)));
        assert_eq!(
            kr.quoted_at_ns,
            local_ns(MarketId::Kr, "20260928", "200000")
        );
        // Only level 1 stated: one level, no totals.
        assert_eq!(kr.levels.len(), 1);
        assert_eq!((kr.total_bid_size, kr.total_ask_size), (None, None));
        let us = us_book_facts(
            &json!({
                "output1": {"rsym":"DNASAAPL","base":"341.0700","open":"340.4300","high":"341.4875","low":"337.9101","last":"340.0500","dymd":"20260928","dhms":"215114"},
                "output2": {"pbid1":"340.0500","pask1":"340.2000","vbid1":"6","vask1":"76"}
            }),
            received,
        )
        .expect("listed");
        assert_eq!(us.price, Some(3_400_500));
        assert_eq!(us.prev_close, Some(3_410_700));
        assert_eq!(
            us.quoted_at_ns,
            local_ns(MarketId::Kr, "20260928", "215114")
        );
        // US states the top only: no ladder, no totals.
        assert!(us.levels.is_empty());
        assert_eq!(us.total_bid_size, None);
        // Not listed on that exchange: empty strings, no quote.
        assert_eq!(
            us_book_facts(
                &json!({"output1": {"rsym":"","last":""}, "output2": {}}),
                received
            ),
            None
        );
    }
}
