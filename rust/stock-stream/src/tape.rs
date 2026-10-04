//! The tiered tape: every HOT instrument's completed one-minute bars from the
//! KIS REST minute charts, and a REST book snapshot for the ones the websocket
//! does not carry.
//!
//! ```text
//!  HOT demand (runtime) ──▶ HotSet ── 40 wire units ──▶ websocket: S1 prints + live book  (tier WS)
//!                     └──▶ Tape ── every demanded instrument, once a minute:
//!                             FHKST03010200 / HHDFS76950200 ─▶ M1 bars ─▶ lake bars_rest/…/tf=M1
//!                             at each M15 boundary, the ones the socket does not carry:
//!                             FHKST01010200 / HHDFS76200100 ─▶ top of book ─▶ lake quotes/…   (tier REST)
//! ```
//!
//! # Why every HOT instrument, not only the overflow
//!
//! The runner builds its `M15`/`M30`/`H1` lanes and the session activity from
//! **one** tape per instrument. Feeding an instrument's lanes from `S1` while
//! it holds a socket slot and from `M1` while it does not would, at every
//! tier change, derive the same interval twice — once from each tape — and
//! common truth latches two unequal revisions of one bar as a material
//! conflict; the session accumulator would count the overlap twice. So the
//! minute tape covers every demanded instrument (≈ one call each a minute),
//! the lanes read it alone, and the socket's tier decides only what the tape
//! cannot give: the `S1` print (the execution-critical mark) and the live book.
//! A slot that moves between instruments never moves a bar's source.
//!
//! # A minute is complete, or it is not written
//!
//! KIS returns the minute that is still forming as the newest row. A row is a
//! bar only once its minute ended at least [`MINUTE_SETTLE_NS`] before the
//! response was received, and only with a positive volume (a zero-volume row
//! is "no trade that minute": no bar, never a zero bar). An instrument's
//! minutes are written only once the tape holds them **from the session
//! open**: its first contact pages back to the open (KR 30 rows a call, US
//! 120), so the lanes see the day in order and the domestic turnover chain is
//! whole. A minute seen again with other values within the last
//! [`REVISE_MINUTES`] written is re-written as the next revision
//! (`IMP-50-DATA.md` §9); older ones are closed.
//!
//! * **KR** (`FHKST03010200`, today only, newest first): `stck_cntg_hour` is
//!   the minute's **start** label, prices are whole won (scale 0), `cntg_vol`
//!   the minute's volume. `acml_tr_pbmn` is the day's **cumulative** value, so
//!   a minute's turnover is the difference to the previous minute's row
//!   (zero-volume rows carry the chain); without that row, or when the
//!   difference's average price is outside the bar's low..high, the turnover
//!   is absent and the bar `DEGRADED` (the rule of
//!   `python/stockbot_io/providers/kis_minute.py`).
//! * **US** (`HHDFS76950200`, newest first, `NEXT`/`KEYB` paging): `xymd`/`xhms`
//!   exchange-local start, regular session only — the minutes
//!   `stock_data::volume_basis::minute_session` places in `REGULAR`: 09:30
//!   through the close minute **inclusive** (the `bars` columns cannot tell an
//!   extended-hours bar apart). The close minute (16:00:00, 13:00:00 on an
//!   early close) is the closing cross printed at the close plus whatever
//!   traded in its first minute; it settles at close + 1 min + 1 s, inside the
//!   [`AFTER_CLOSE_NS`] polling tail. Prices at the market scale 4; a finer
//!   print is refused, never rounded. Quality is the KR rule: `HEALTHY` with a
//!   turnover (`eamt`) whose average price lies in the bar
//!   (`stock_data::volume_basis::turnover_within_bar`), else `DEGRADED` — the
//!   rule of the websocket and the minute history alike. The volume is
//!   exchange prints only, no off-exchange TRF volume
//!   (`stock_data::volume_basis::volume_basis`, measured 2026-10-05: = the
//!   minute history = the websocket's prints); that is the source's volume
//!   basis, not a quality. Rows written before 2026-10-05 carry a blanket
//!   `DEGRADED`; readers re-derive their quality from their values
//!   (`stock_data::volume_basis::effective_bar_quality`).
//!
//! # Where it is written, and why there
//!
//! Dataset [`TAPE_DATASET`] (`bars_rest`), partitions
//! `market=<M>/tf=M1/date=<D>/bucket=<NN>` (the `S1` bucket rule), schema
//! `bars.v2`, `source_id` [`TAPE_SOURCE_ID`]. Not `bars/…/tf=M1`: that
//! partition (`bars/market=<M>/tf=M1/date=<D>`, no bucket) is the provider
//! minute backfill's — one writer that skips a symbol already present and
//! refuses a conflicting row — and a second writer in it would either be
//! skipped over or make the evening backfill refuse the day. A dataset of its
//! own has one writer, this one, and the `LakeWriter` snapshot rule:
//! restart = continuous run.
//!
//! # The REST book
//!
//! An instrument the socket does not carry has no live book, and the runner
//! sizes an entry only on a book at most `quote_max_age_ns` (30 s) old. The
//! runner decides entries on its trigger timeframe's close; so at every
//! `M15` boundary cycle, for each such instrument, the book is fetched just
//! before its minutes — the bar that closes the interval and the book it will
//! be sized on land in the same commit. The row is a `quotes.v2` row like the
//! socket's, `source_id` [`TAPE_SOURCE_ID`] — the KR book's top-five depth sums
//! from `bidp_rsqn1..5`/`askp_rsqn1..5` (every one present, else none), the
//! US level-one book's `NULL`: `occurred_at_ns` is the book's
//! own last change (`aspr_acpt_hour`), so a quiet book ages at the reader as
//! it does from the socket; `available`/`ingested` = the response's receipt.
//! Its condition is the book's (`NORMAL`, `LOCKED`, `CROSSED`, `ONE_SIDED`,
//! `EMPTY`); `STALE` is the socket's late-delivery verdict and a snapshot has
//! no delivery lag to judge — its age is judged from `occurred_at_ns`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use stock_data::volume_basis::{MinuteSession, minute_session, turnover_within_bar};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition_bucketed;
use stock_domain::market::MarketId;
use stock_feed::IdScheme;
use stock_lake::layout;
use stock_provider::kis::frame::{VENUE_KRX, VENUE_OVERSEAS};
use stock_provider::quote::QuoteQualityKind;
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::hot::UsVenue;
use crate::pipeline::{BARS_DATASET, BarRow, CommitUnit};
use crate::quotes::{DEPTH_SUM_LEVELS, QuoteCommitUnit, QuoteRow, quotes_partition};
use crate::rest::KisRest;

/// Dataset of the REST minute tape.
pub const TAPE_DATASET: &str = stock_lake::schema::BARS_REST_DATASET;
/// `source_id` of every row the tape writes.
pub const TAPE_SOURCE_ID: &str = stock_data::volume_basis::KIS_REST_SOURCE_ID;

/// Domestic minute chart (today, 30 rows a call, newest first).
pub const KR_MINUTE_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-time-itemchartprice";
/// Its TR.
pub const KR_MINUTE_TR: &str = "FHKST03010200";
/// Overseas minute chart (120 rows a call, newest first).
pub const US_MINUTE_PATH: &str = "/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice";
/// Its TR.
pub const US_MINUTE_TR: &str = "HHDFS76950200";
/// Domestic ten-level book with expected execution.
pub const KR_BOOK_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
/// Its TR.
pub const KR_BOOK_TR: &str = "FHKST01010200";
/// Overseas book.
pub const US_BOOK_PATH: &str = "/uapi/overseas-price/v1/quotations/inquire-asking-price";
/// Its TR.
pub const US_BOOK_TR: &str = "HHDFS76200100";

const SECOND_NS: i64 = 1_000_000_000;
const MINUTE_NS: i64 = 60 * SECOND_NS;
/// A minute is complete once it ended this long before the response arrived.
pub const MINUTE_SETTLE_NS: i64 = SECOND_NS;
/// Written minutes a later poll may still revise.
pub const REVISE_MINUTES: usize = 5;
/// Pages one first contact may take in one cycle (KR 30 rows: 13 cover a day).
pub const KR_MAX_PAGES: usize = 14;
/// US pages (120 rows: 4 cover a regular session, more with pre-market).
pub const US_MAX_PAGES: usize = 6;
/// Rows a domestic page holds.
pub const KR_PAGE_ROWS: usize = 30;
/// Rows an overseas page asks for.
pub const US_PAGE_ROWS: usize = 120;
/// The US price scale (`MarketId::price_scale`).
const US_SCALE: u8 = 4;
/// The cycle's wake-up after each minute boundary.
pub const POLL_OFFSET: Duration = Duration::from_secs(2);
/// The share of a minute one cycle may spend before it leaves the remaining
/// first contacts to the next.
pub const CYCLE_BUDGET: Duration = Duration::from_secs(50);
/// The tape polls from the open's first minute to this long after the close
/// (the domestic closing auction prints at the close).
pub const AFTER_CLOSE_NS: i64 = 3 * MINUTE_NS;

// ── the provider seam ────────────────────────────────────────────────────────

/// A quotation TR and the clock its answers are received on. [`KisRest`] in
/// the collector, a scripted fake in the goldens.
pub trait QuoteApi {
    /// One quotation TR's `rt_cd == "0"` body.
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send;
    /// The instant an answer is received at.
    fn now_ns(&self) -> Result<i64, StreamError>;
    /// Client counters, for health.
    fn stats(&self) -> crate::rest::RestStats;
}

impl QuoteApi for KisRest {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        KisRest::get(self, path, tr_id, params)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        crate::wall_clock_ns()
    }

    fn stats(&self) -> crate::rest::RestStats {
        KisRest::stats(self)
    }
}

impl QuoteApi for crate::rest::SharedRest {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        crate::rest::SharedRest::get(self, path, tr_id, params)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        crate::wall_clock_ns()
    }

    fn stats(&self) -> crate::rest::RestStats {
        crate::rest::SharedRest::stats(self)
    }
}

// ── parsing ──────────────────────────────────────────────────────────────────

fn text(row: &Value, key: &str) -> Option<String> {
    match row.get(key)? {
        Value::String(text) => Some(text.trim().replace(',', "")),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A decimal string at exactly `scale` places: `"185.23"` at 4 = `1_852_300`.
/// A finer value is refused, never rounded.
pub fn decimal_at(raw: &str, scale: u8) -> Option<i64> {
    let raw = raw.trim();
    let (negative, digits) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw.strip_prefix('+').unwrap_or(raw)),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > usize::from(scale) {
        return None;
    }
    let mut value: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    for _ in 0..scale {
        value = value.checked_mul(10)?;
    }
    let mut part: i64 = if fraction.is_empty() {
        0
    } else {
        fraction.parse().ok()?
    };
    for _ in fraction.len()..usize::from(scale) {
        part = part.checked_mul(10)?;
    }
    let value = value.checked_add(part)?;
    Some(if negative { -value } else { value })
}

/// A KST (UTC+9) `YYYYMMDD` + `HHMMSS` stamp as UTC nanoseconds.
fn kst_instant_ns(day: &str, label: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y%m%d").ok()?;
    let midnight_utc = date.and_hms_opt(0, 0, 0)?.and_utc().timestamp_nanos_opt()?;
    Some(midnight_utc + hhmmss_ns(label)? - 9 * 3_600 * SECOND_NS)
}

fn hhmmss_ns(label: &str) -> Option<i64> {
    if label.len() != 6 || !label.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m, s): (i64, i64, i64) = (
        label[0..2].parse().ok()?,
        label[2..4].parse().ok()?,
        label[4..6].parse().ok()?,
    );
    if h > 23 || m > 59 || s > 59 {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * SECOND_NS)
}

fn hhmmss_of(offset_ns: i64) -> String {
    let secs = offset_ns.div_euclid(SECOND_NS).clamp(0, 86_399);
    format!("{:02}{:02}{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// One minute-chart row, before it is judged complete or a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinuteRow {
    /// Minute start, Unix ns.
    pub start_ns: i64,
    /// Open, raw at the market scale.
    pub open: i64,
    /// High.
    pub high: i64,
    /// Low.
    pub low: i64,
    /// Close.
    pub close: i64,
    /// The minute's volume.
    pub volume: i64,
    /// KR: the day's cumulative traded value at the row.
    pub cumulative: Option<i64>,
    /// US: the minute's traded value at the market scale.
    pub value: Option<i64>,
}

/// The session's KR rows of one `FHKST03010200` page, and how many rows the
/// page held in all (a short page ends the day's history).
pub fn parse_kr_minutes(body: &Value, session: &SessionSpec) -> (Vec<MinuteRow>, usize) {
    let date = session.date_iso().replace('-', "");
    let rows = body.get("output2").and_then(Value::as_array);
    let Some(rows) = rows else {
        return (Vec::new(), 0);
    };
    let mut out = Vec::new();
    for row in rows {
        if text(row, "stck_bsop_date").as_deref() != Some(date.as_str()) {
            continue;
        }
        let Some(offset) = text(row, "stck_cntg_hour").and_then(|label| hhmmss_ns(&label)) else {
            continue;
        };
        let price = |key: &str| text(row, key).and_then(|raw| decimal_at(&raw, 0));
        let (Some(open), Some(high), Some(low), Some(close), Some(volume)) = (
            price("stck_oprc"),
            price("stck_hgpr"),
            price("stck_lwpr"),
            price("stck_prpr"),
            price("cntg_vol"),
        ) else {
            continue;
        };
        out.push(MinuteRow {
            start_ns: session.midnight_ns() + offset,
            open,
            high,
            low,
            close,
            volume,
            cumulative: price("acml_tr_pbmn"),
            value: None,
        });
    }
    (out, rows.len())
}

/// The session's US rows of one `HHDFS76950200` page, every row counted, and
/// the page's earliest `YYYYMMDDHHMMSS` (the next page's cursor).
pub fn parse_us_minutes(
    body: &Value,
    session: &SessionSpec,
) -> (Vec<MinuteRow>, usize, Option<String>) {
    let date = session.date_iso().replace('-', "");
    let Some(rows) = body.get("output2").and_then(Value::as_array) else {
        return (Vec::new(), 0, None);
    };
    let mut out = Vec::new();
    let mut earliest: Option<String> = None;
    for row in rows {
        let (Some(day), Some(label)) = (text(row, "xymd"), text(row, "xhms")) else {
            continue;
        };
        if day.len() != 8 || label.len() != 6 {
            continue;
        }
        let stamp = format!("{day}{label}");
        if earliest.as_ref().is_none_or(|held| stamp < *held) {
            earliest = Some(stamp);
        }
        if day != date {
            continue;
        }
        let Some(offset) = hhmmss_ns(&label) else {
            continue;
        };
        let price = |key: &str| text(row, key).and_then(|raw| decimal_at(&raw, US_SCALE));
        let (Some(open), Some(high), Some(low), Some(close), Some(volume)) = (
            price("open"),
            price("high"),
            price("low"),
            price("last"),
            text(row, "evol").and_then(|raw| decimal_at(&raw, 0)),
        ) else {
            continue;
        };
        out.push(MinuteRow {
            start_ns: session.midnight_ns() + offset,
            open,
            high,
            low,
            close,
            volume,
            cumulative: None,
            value: price("eamt"),
        });
    }
    (out, rows.len(), earliest)
}

/// Regular open and close of the session, Unix ns.
pub fn regular_hours(session: &SessionSpec) -> (i64, i64) {
    let midnight = session.midnight_ns();
    let hours = session.hours();
    (
        midnight + i64::from(hours.regular_open.minutes_since_midnight()) * MINUTE_NS,
        midnight + i64::from(hours.session_complete.minutes_since_midnight()) * MINUTE_NS,
    )
}

/// Does the minute starting at `start_ns` belong to the session's regular
/// session (`stock_data::volume_basis::minute_session`: open through the close
/// minute, the close minute included)? A start off the session's date is not.
pub fn in_regular_session(session: &SessionSpec, start_ns: i64) -> bool {
    let offset = start_ns - session.midnight_ns();
    if !(0..24 * 3_600 * SECOND_NS).contains(&offset) {
        return false;
    }
    let Ok(start_s) = u32::try_from(offset / SECOND_NS) else {
        return false;
    };
    minute_session(session.market(), start_s, session.hours().session_complete)
        == Some(MinuteSession::Regular)
}

fn book_side(price: Option<i64>, size: Option<i64>) -> (Option<i64>, Option<i64>) {
    match (price, size) {
        (Some(price), Some(size)) if price > 0 && size > 0 => (Some(price), Some(size)),
        _ => (None, None),
    }
}

/// The top of a book: each side's `(price, size)`, the prices' scale and the
/// top-[`DEPTH_SUM_LEVELS`] depth sums when the book publishes them.
struct Top {
    bid: (Option<i64>, Option<i64>),
    ask: (Option<i64>, Option<i64>),
    scale: u8,
    depth: (Option<i64>, Option<i64>),
}

/// The sum of `{prefix}1..{DEPTH_SUM_LEVELS}` integer sizes of a REST book;
/// `None` unless every one is present and a non-negative integer.
fn rest_depth(book: &Value, prefix: &str) -> Option<i64> {
    (1..=DEPTH_SUM_LEVELS).try_fold(0_i64, |sum, level| {
        let size = text(book, &format!("{prefix}{level}")).and_then(|raw| decimal_at(&raw, 0))?;
        (size >= 0).then(|| sum.checked_add(size)).flatten()
    })
}

fn book_row(
    instrument: &str,
    session: &SessionSpec,
    venue: &str,
    (occurred_at_ns, received_ns): (i64, i64),
    Top {
        bid,
        ask,
        scale,
        depth,
    }: Top,
) -> Result<QuoteRow, StreamError> {
    let quality = match (bid.0, ask.0) {
        (Some(bid), Some(ask)) if bid < ask => QuoteQualityKind::Normal,
        (Some(bid), Some(ask)) if bid == ask => QuoteQualityKind::Locked,
        (Some(_), Some(_)) => QuoteQualityKind::Crossed,
        (Some(_), None) | (None, Some(_)) => QuoteQualityKind::OneSided,
        (None, None) => QuoteQualityKind::Empty,
    };
    let row = QuoteRow {
        instrument_id: instrument.to_string(),
        market: session.market().code().to_string(),
        venue: venue.to_string(),
        ts_ns: occurred_at_ns - occurred_at_ns.rem_euclid(SECOND_NS),
        occurred_at_ns,
        bid_price: bid.0,
        bid_size: bid.1,
        ask_price: ask.0,
        ask_size: ask.1,
        price_scale: (bid.0.is_some() || ask.0.is_some()).then_some(scale),
        quality,
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: TAPE_SOURCE_ID.to_string(),
        revision: 0,
        bid_depth: depth.0,
        ask_depth: depth.1,
    };
    row.check()?;
    Ok(row)
}

/// The top of an `FHKST01010200` book as a `quotes.v2` row (module doc, "The
/// REST book"). `None` when the book names no acceptance time, or one after
/// its own receipt — its event time would be invented.
///
/// # Errors
///
/// [`StreamError::QuoteRow`] for a row that breaks the row contract.
pub fn parse_kr_book(
    body: &Value,
    instrument: &str,
    session: &SessionSpec,
    received_ns: i64,
) -> Result<Option<QuoteRow>, StreamError> {
    let book = match body.get("output1") {
        Some(Value::Array(rows)) => rows.first(),
        other => other,
    };
    let Some(book) = book.filter(|book| book.is_object()) else {
        return Ok(None);
    };
    let Some(offset) = text(book, "aspr_acpt_hour").and_then(|label| hhmmss_ns(&label)) else {
        return Ok(None);
    };
    let occurred = session.midnight_ns() + offset;
    if occurred > received_ns {
        return Ok(None);
    }
    let int = |key: &str| text(book, key).and_then(|raw| decimal_at(&raw, 0));
    let bid = book_side(int("bidp1"), int("bidp_rsqn1"));
    let ask = book_side(int("askp1"), int("askp_rsqn1"));
    let depth = match (rest_depth(book, "bidp_rsqn"), rest_depth(book, "askp_rsqn")) {
        (Some(bid), Some(ask)) => (Some(bid), Some(ask)),
        _ => (None, None),
    };
    book_row(
        instrument,
        session,
        VENUE_KRX,
        (occurred, received_ns),
        Top {
            bid,
            ask,
            scale: 0,
            depth,
        },
    )
    .map(Some)
}

/// The top of an `HHDFS76200100` book as a `quotes.v2` row (level one: no
/// depth sums): `output2`'s
/// `pbid1`/`vbid1`/`pask1`/`vask1`, the exchange-local `output1`
/// `dymd`/`dhms` (or `output2` `dymd`/`dhms`) as its event time. `None`
/// without an event time on the session date, or one after its receipt.
///
/// # Errors
///
/// [`StreamError::QuoteRow`] for a row that breaks the row contract.
pub fn parse_us_book(
    body: &Value,
    instrument: &str,
    session: &SessionSpec,
    received_ns: i64,
) -> Result<Option<QuoteRow>, StreamError> {
    let first = |value: Option<&Value>| -> Option<Value> {
        match value? {
            Value::Array(rows) => rows.first().cloned(),
            other => Some(other.clone()),
        }
    };
    let (Some(head), Some(levels)) = (first(body.get("output1")), first(body.get("output2")))
    else {
        return Ok(None);
    };
    // `dymd`/`dhms` of HHDFS76200100 are Korean wall time (KST, UTC+9 — measured
    // 2026-09-28 by the live-view probe), not the listing's zone: a US regular
    // session's quote at 10:00 ET reads 23:00 KST, and after KST midnight the
    // next KST date. The instant is that KST stamp; it must fall inside the
    // session's own 36 hours and not after its receipt.
    let stamp = [&head, &levels].into_iter().find_map(|part| {
        let day = text(part, "dymd")?;
        let label = text(part, "dhms")?;
        Some((day, label))
    });
    let Some(occurred) = stamp.and_then(|(day, label)| kst_instant_ns(&day, &label)) else {
        return Ok(None);
    };
    let window = session.midnight_ns()..session.midnight_ns() + 36 * 3_600 * SECOND_NS;
    if !window.contains(&occurred) || occurred > received_ns {
        return Ok(None);
    }
    let price = |key: &str| text(&levels, key).and_then(|raw| decimal_at(&raw, US_SCALE));
    let size = |key: &str| text(&levels, key).and_then(|raw| decimal_at(&raw, 0));
    let bid = book_side(price("pbid1"), size("vbid1"));
    let ask = book_side(price("pask1"), size("vask1"));
    book_row(
        instrument,
        session,
        VENUE_OVERSEAS,
        (occurred, received_ns),
        Top {
            bid,
            ask,
            scale: US_SCALE,
            depth: (None, None),
        },
    )
    .map(Some)
}

// ── one instrument's minute tape ─────────────────────────────────────────────

/// Where one instrument's tape stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LaneState {
    /// First contact: paging back to the open; nothing written yet.
    #[default]
    Backfilling,
    /// Held from the open; polled every minute.
    Live,
}

/// One instrument's minute tape (module doc).
#[derive(Clone, Debug, Default)]
struct Lane {
    state: LaneState,
    /// Every row seen today, by minute start — the turnover chain and the
    /// written bars' comparison basis.
    rows: BTreeMap<i64, MinuteRow>,
    /// The earliest start the backfill has reached; the next page's cursor.
    reached_ns: Option<i64>,
    /// Written bars by start: `(revision, row)`, the last few only.
    written: BTreeMap<i64, BarRow>,
    /// Start of the newest minute written.
    last_written_ns: Option<i64>,
    /// The last poll's outcome instant and error.
    last_ok_ns: Option<i64>,
    last_error: Option<String>,
}

impl Lane {
    /// The bars this lane's rows now make: every complete minute after the
    /// last one written, and a changed recent one as its next revision.
    fn emit(
        &mut self,
        instrument: &str,
        market: MarketId,
        open_ns: i64,
        received_ns: i64,
    ) -> Vec<BarRow> {
        if self.state != LaneState::Live {
            return Vec::new();
        }
        let complete_before = received_ns - MINUTE_SETTLE_NS - MINUTE_NS;
        let floor = self.written.keys().next().copied().unwrap_or(i64::MIN);
        let mut out = Vec::new();
        let starts: Vec<i64> = self
            .rows
            .range(floor.max(open_ns)..=complete_before)
            .map(|(start, _)| *start)
            .collect();
        for start in starts {
            let Some(bar) = self.bar(instrument, market, open_ns, start, received_ns) else {
                continue;
            };
            match self.written.get(&start) {
                Some(held)
                    if held.same_bar(&BarRow {
                        revision: held.revision,
                        ..bar.clone()
                    }) => {}
                Some(held) => {
                    let revised = BarRow {
                        revision: held.revision + 1,
                        ..bar
                    };
                    self.written.insert(start, revised.clone());
                    out.push(revised);
                }
                None if self.last_written_ns.is_none_or(|last| start > last) => {
                    self.written.insert(start, bar.clone());
                    self.last_written_ns = Some(start);
                    out.push(bar);
                }
                // Older than the revision window: closed.
                None => {}
            }
        }
        while self.written.len() > REVISE_MINUTES {
            self.written.pop_first();
        }
        out
    }

    /// The bar of the row at `start`, or `None` for a no-trade minute.
    fn bar(
        &self,
        instrument: &str,
        market: MarketId,
        open_ns: i64,
        start: i64,
        received_ns: i64,
    ) -> Option<BarRow> {
        let row = self.rows.get(&start)?;
        if row.volume <= 0
            || row.low > row.open.min(row.close)
            || row.high < row.open.max(row.close)
        {
            return None;
        }
        let (scale, turnover, healthy) = match market {
            MarketId::Kr => {
                let previous = match self.rows.range(..start).next_back() {
                    Some((previous, row)) if *previous == start - MINUTE_NS => row.cumulative,
                    // The day's first row: nothing traded before it.
                    None if start <= open_ns => Some(0),
                    _ => None,
                };
                let turnover = match (row.cumulative, previous) {
                    (Some(now), Some(before)) if now >= before => Some(now - before),
                    _ => None,
                };
                // An average price outside the bar says the difference is not
                // this minute's value.
                let turnover = turnover
                    .filter(|value| turnover_within_bar(row.low, row.high, row.volume, *value));
                (0, turnover, turnover.is_some())
            }
            // The same check on the given minute value (module doc).
            MarketId::Us => {
                let turnover = row
                    .value
                    .filter(|value| turnover_within_bar(row.low, row.high, row.volume, *value));
                (US_SCALE, turnover, turnover.is_some())
            }
        };
        Some(BarRow {
            instrument_id: instrument.to_string(),
            market: market.code().to_string(),
            ts_ns: start,
            open: row.open,
            high: row.high,
            low: row.low,
            close: row.close,
            price_scale: scale,
            volume: row.volume,
            turnover,
            pit_available_at_ns: received_ns,
            quality: if healthy { "HEALTHY" } else { "DEGRADED" }.to_string(),
            source_id: TAPE_SOURCE_ID.to_string(),
            revision: 0,
            ingested_at_ns: Some(received_ns),
        })
    }
}

// ── the tape ─────────────────────────────────────────────────────────────────

/// An instrument the tape polls, in the order it is polled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TapeTarget {
    /// The wire ticker: the bars' `instrument_id`.
    pub instrument_id: String,
    /// The US listing venue (`EXCD`), for a US instrument.
    pub us_venue: Option<UsVenue>,
    /// The socket carries its prints and book (tier WS); `false` = tier REST.
    pub ws_held: bool,
}

/// What one cycle wrote.
#[derive(Debug, Default)]
pub struct TapeBatch {
    /// Minute bars, by partition of [`TAPE_DATASET`].
    pub bars: Vec<CommitUnit>,
    /// REST books, by partition of the `quotes` dataset.
    pub quotes: Vec<QuoteCommitUnit>,
}

impl TapeBatch {
    /// Nothing to commit.
    pub fn is_empty(&self) -> bool {
        self.bars.is_empty() && self.quotes.is_empty()
    }
}

/// The tape's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TapeView {
    /// Instruments the tape was asked to poll.
    pub targets: usize,
    /// Held from the open and polled within the last three minutes.
    pub live: usize,
    /// Paging back to the open.
    pub backfilling: usize,
    /// Whose last poll failed.
    pub failing: usize,
    /// Targets the socket carries (tier WS).
    pub ws: usize,
    /// Targets the socket does not carry whose tape is live (tier REST).
    pub rest: usize,
    /// Targets with neither: no socket slot and no live tape.
    pub unfed: usize,
    /// Minute bars handed to the writer, this session.
    pub bars: u64,
    /// REST books handed to the writer, this session.
    pub books: u64,
    /// Books refused: no acceptance time, or one after their receipt.
    pub books_without_time: u64,
    /// Cycles run; the last one's calls and milliseconds.
    pub cycles: u64,
    /// Calls of the last cycle.
    pub last_cycle_calls: u64,
    /// Duration of the last cycle.
    pub last_cycle_ms: u64,
    /// The REST client's counters.
    pub rest_stats: crate::rest::RestStats,
    /// Up to five failing instruments with their error, safe to show.
    pub errors: Vec<String>,
}

/// The tape of one market session (module doc).
#[derive(Debug)]
pub struct Tape {
    session: SessionSpec,
    buckets: u16,
    books: bool,
    lanes: BTreeMap<String, Lane>,
    view: TapeView,
}

impl Tape {
    /// A tape of `session`, writing into `buckets` bucket partitions; `books`
    /// also takes the REST book of the instruments the socket does not carry.
    pub fn new(session: SessionSpec, buckets: u16, books: bool) -> Tape {
        Tape {
            session,
            buckets,
            books,
            lanes: BTreeMap::new(),
            view: TapeView::default(),
        }
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &TapeView {
        &self.view
    }

    /// Where `instrument`'s tape stands, when it has one.
    pub fn lane_state(&self, instrument: &str) -> Option<LaneState> {
        self.lanes.get(instrument).map(|lane| lane.state)
    }

    /// One cycle over `targets` (in priority order): every live lane polled,
    /// the books of the tier-REST ones first when `boundary`; then first
    /// contacts paged back towards the open until `deadline`. Each
    /// instrument's rows go to `sink` as soon as they are made.
    ///
    /// # Errors
    ///
    /// Only the sink's closure (the collector is gone) and a row that cannot
    /// be placed in a partition; a failed call is the instrument's, recorded
    /// and retried next cycle.
    pub async fn cycle<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &[TapeTarget],
        boundary: bool,
        deadline: tokio::time::Instant,
        sink: &mpsc::Sender<TapeBatch>,
    ) -> Result<(), StreamError> {
        let started = tokio::time::Instant::now();
        let calls_before = api.stats().calls;
        for target in targets {
            let lane = self.lanes.entry(target.instrument_id.clone()).or_default();
            if lane.state != LaneState::Live {
                continue;
            }
            let batch = self.poll(api, target, boundary).await?;
            send(sink, batch).await?;
        }
        for target in targets {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            if self.lanes.get(&target.instrument_id).map(|lane| lane.state) == Some(LaneState::Live)
            {
                continue;
            }
            let batch = self.poll(api, target, boundary).await?;
            send(sink, batch).await?;
        }
        let now = api.now_ns()?;
        self.view.cycles += 1;
        self.view.last_cycle_calls = api.stats().calls.saturating_sub(calls_before);
        self.view.last_cycle_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.tally(targets, now, api.stats());
        Ok(())
    }

    /// One instrument: its book (tier REST, boundary), then its minutes.
    async fn poll<A: QuoteApi>(
        &mut self,
        api: &mut A,
        target: &TapeTarget,
        boundary: bool,
    ) -> Result<TapeBatch, StreamError> {
        let mut quotes = Vec::new();
        let live = self.lane_state(&target.instrument_id) == Some(LaneState::Live);
        if self.books && boundary && !target.ws_held && live {
            match self.book(api, target).await {
                Ok(Some(row)) => quotes.push(row),
                Ok(None) => self.view.books_without_time += 1,
                Err(error) => self.fail(&target.instrument_id, &error),
            }
        }
        let bars = match self.minutes(api, target).await {
            Ok(bars) => bars,
            Err(error) => {
                self.fail(&target.instrument_id, &error);
                Vec::new()
            }
        };
        self.view.bars += bars.len() as u64;
        self.view.books += quotes.len() as u64;
        self.batch(bars, quotes)
    }

    fn fail(&mut self, instrument: &str, error: &StreamError) {
        let lane = self.lanes.entry(instrument.to_string()).or_default();
        lane.last_error = Some(error.to_string());
        tracing::warn!(instrument, error = %error, "REST tape poll failed");
    }

    async fn book<A: QuoteApi>(
        &mut self,
        api: &mut A,
        target: &TapeTarget,
    ) -> Result<Option<QuoteRow>, StreamError> {
        let instrument = target.instrument_id.as_str();
        match self.session.market() {
            MarketId::Kr => {
                let body = api
                    .get(
                        KR_BOOK_PATH,
                        KR_BOOK_TR,
                        &[
                            ("FID_COND_MRKT_DIV_CODE", "J"),
                            ("FID_INPUT_ISCD", instrument),
                        ],
                    )
                    .await?;
                parse_kr_book(&body, instrument, &self.session, api.now_ns()?)
            }
            MarketId::Us => {
                let venue = us_venue(target)?;
                let body = api
                    .get(
                        US_BOOK_PATH,
                        US_BOOK_TR,
                        &[
                            ("AUTH", ""),
                            ("EXCD", venue.realtime_code()),
                            ("SYMB", instrument),
                        ],
                    )
                    .await?;
                parse_us_book(&body, instrument, &self.session, api.now_ns()?)
            }
        }
    }

    /// The pages this lane needs now, absorbed; the bars they make.
    async fn minutes<A: QuoteApi>(
        &mut self,
        api: &mut A,
        target: &TapeTarget,
    ) -> Result<Vec<BarRow>, StreamError> {
        let (open_ns, _) = regular_hours(&self.session);
        let market = self.session.market();
        let instrument = target.instrument_id.clone();
        let lane = self.lanes.entry(instrument.clone()).or_default().clone();
        // Where paging may stop: the open for a first contact, the newest row
        // held for a live lane (one page, unless it was away longer).
        let floor = match lane.state {
            LaneState::Backfilling => open_ns,
            LaneState::Live => lane.rows.keys().next_back().copied().unwrap_or(open_ns),
        };
        let mut rows: Vec<MinuteRow> = Vec::new();
        let mut reached_open = false;
        let mut received = api.now_ns()?;
        match market {
            MarketId::Kr => {
                // A live lane starts at the newest minute; a first contact
                // resumes where its last cycle stopped.
                let mut anchor = match (lane.state, lane.reached_ns) {
                    (LaneState::Backfilling, Some(reached)) => reached - MINUTE_NS,
                    _ => received,
                };
                for _ in 0..KR_MAX_PAGES {
                    let label = hhmmss_of(anchor - self.session.midnight_ns());
                    let body = api
                        .get(
                            KR_MINUTE_PATH,
                            KR_MINUTE_TR,
                            &[
                                ("FID_ETC_CLS_CODE", ""),
                                ("FID_COND_MRKT_DIV_CODE", "J"),
                                ("FID_INPUT_ISCD", &instrument),
                                ("FID_INPUT_HOUR_1", &label),
                                ("FID_PW_DATA_INCU_YN", "Y"),
                            ],
                        )
                        .await?;
                    received = api.now_ns()?;
                    let (page, held) = parse_kr_minutes(&body, &self.session);
                    let oldest = page.iter().map(|row| row.start_ns).min();
                    rows.extend(complete(page, received));
                    match oldest {
                        // Another day's rows, a short page, or the open: the
                        // day's history ends here.
                        Some(oldest) if held >= KR_PAGE_ROWS && oldest > open_ns => {
                            if oldest <= floor {
                                break;
                            }
                            anchor = oldest - MINUTE_NS;
                            self.lanes.entry(instrument.clone()).or_default().reached_ns =
                                Some(oldest);
                        }
                        _ => {
                            reached_open = true;
                            break;
                        }
                    }
                }
            }
            MarketId::Us => {
                let venue = us_venue(target)?;
                let mut cursor: Option<String> = match (lane.state, lane.reached_ns) {
                    (LaneState::Backfilling, Some(reached)) => {
                        Some(us_cursor(&self.session, reached - MINUTE_NS))
                    }
                    _ => None,
                };
                let limit = US_PAGE_ROWS.to_string();
                for _ in 0..US_MAX_PAGES {
                    let (next, keyb) = match &cursor {
                        Some(keyb) => ("1", keyb.as_str()),
                        None => ("", ""),
                    };
                    let body = api
                        .get(
                            US_MINUTE_PATH,
                            US_MINUTE_TR,
                            &[
                                ("AUTH", ""),
                                ("EXCD", venue.realtime_code()),
                                ("SYMB", &instrument),
                                ("NMIN", "1"),
                                ("PINC", "1"),
                                ("NEXT", next),
                                ("NREC", &limit),
                                ("FILL", ""),
                                ("KEYB", keyb),
                            ],
                        )
                        .await?;
                    received = api.now_ns()?;
                    let (page, held, earliest) = parse_us_minutes(&body, &self.session);
                    let date = self.session.date_iso().replace('-', "");
                    let oldest_today = page.iter().map(|row| row.start_ns).min();
                    rows.extend(complete(page, received));
                    let Some(earliest) = earliest.filter(|_| held > 0) else {
                        reached_open = true;
                        break;
                    };
                    // Another day, or at/before the open: done.
                    let before_today = earliest[..8] < *date;
                    let at_open = oldest_today.is_some_and(|oldest| oldest <= open_ns);
                    if before_today || at_open {
                        reached_open = true;
                        break;
                    }
                    let Some(oldest) = oldest_today else {
                        reached_open = true;
                        break;
                    };
                    if oldest <= floor {
                        break;
                    }
                    self.lanes.entry(instrument.clone()).or_default().reached_ns = Some(oldest);
                    cursor = Some(us_cursor(&self.session, oldest - MINUTE_NS));
                }
            }
        }
        let lane = self.lanes.entry(instrument.clone()).or_default();
        for row in rows {
            // US: regular session only, the close minute included (module doc).
            if market == MarketId::Us && !in_regular_session(&self.session, row.start_ns) {
                continue;
            }
            lane.rows.insert(row.start_ns, row);
        }
        if lane.state == LaneState::Backfilling && reached_open {
            lane.state = LaneState::Live;
        }
        lane.last_ok_ns = Some(received);
        lane.last_error = None;
        Ok(lane.emit(&instrument, market, open_ns, received))
    }

    /// Groups rows into commit units by partition.
    fn batch(&self, bars: Vec<BarRow>, quotes: Vec<QuoteRow>) -> Result<TapeBatch, StreamError> {
        let market = self.session.market();
        let date = self.session.date_iso();
        let scheme = stock_symbol::id_scheme_marker(IdScheme::Raw.code());
        let mut units: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
        for row in bars {
            let domain = bars_partition_bucketed(
                market,
                Timeframe::M1,
                date,
                &row.instrument_id,
                self.buckets,
            )?;
            let partition = layout::from_domain_partition(BARS_DATASET, &domain)?;
            units.entry(partition).or_default().push(row);
        }
        let bar_tr = match market {
            MarketId::Kr => KR_MINUTE_TR,
            MarketId::Us => US_MINUTE_TR,
        };
        let bars = units
            .into_iter()
            .map(|(partition, mut rows)| {
                rows.sort_by_key(BarRow::key);
                let mut source_revisions =
                    vec![format!("{TAPE_SOURCE_ID}:{bar_tr}:{date}"), scheme.clone()];
                source_revisions.sort();
                CommitUnit {
                    partition,
                    rows,
                    source_revisions,
                }
            })
            .collect();
        let mut books: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
        for row in quotes {
            let partition = quotes_partition(market, date, &row.instrument_id, self.buckets)?;
            books.entry(partition).or_default().push(row);
        }
        let book_tr = match market {
            MarketId::Kr => KR_BOOK_TR,
            MarketId::Us => US_BOOK_TR,
        };
        let quotes = books
            .into_iter()
            .map(|(partition, mut rows)| {
                rows.sort_by_key(QuoteRow::key);
                let mut source_revisions =
                    vec![format!("{TAPE_SOURCE_ID}:{book_tr}:{date}"), scheme.clone()];
                source_revisions.sort();
                QuoteCommitUnit {
                    partition,
                    rows,
                    source_revisions,
                }
            })
            .collect();
        Ok(TapeBatch { bars, quotes })
    }

    fn tally(&mut self, targets: &[TapeTarget], now: i64, stats: crate::rest::RestStats) {
        let fresh = |lane: &Lane| {
            lane.state == LaneState::Live
                && lane.last_error.is_none()
                && lane.last_ok_ns.is_some_and(|at| now - at <= 3 * MINUTE_NS)
        };
        let mut view = TapeView {
            targets: targets.len(),
            bars: self.view.bars,
            books: self.view.books,
            books_without_time: self.view.books_without_time,
            cycles: self.view.cycles,
            last_cycle_calls: self.view.last_cycle_calls,
            last_cycle_ms: self.view.last_cycle_ms,
            rest_stats: stats,
            ..TapeView::default()
        };
        for target in targets {
            let lane = self.lanes.get(&target.instrument_id);
            let live = lane.is_some_and(fresh);
            if live {
                view.live += 1;
            }
            if lane.is_none_or(|lane| lane.state == LaneState::Backfilling) {
                view.backfilling += 1;
            }
            if let Some(error) = lane.and_then(|lane| lane.last_error.as_ref()) {
                view.failing += 1;
                if view.errors.len() < 5 {
                    view.errors
                        .push(format!("{}: {error}", target.instrument_id));
                }
            }
            match (target.ws_held, live) {
                (true, _) => view.ws += 1,
                (false, true) => view.rest += 1,
                (false, false) => view.unfed += 1,
            }
        }
        self.view = view;
    }
}

/// The rows of a page whose minute had ended [`MINUTE_SETTLE_NS`] before the
/// page was received: the forming minute is never held, so nothing held is
/// ever a partial minute (module doc, "A minute is complete").
fn complete(page: Vec<MinuteRow>, received_ns: i64) -> impl Iterator<Item = MinuteRow> {
    page.into_iter()
        .filter(move |row| row.start_ns + MINUTE_NS + MINUTE_SETTLE_NS <= received_ns)
}

fn us_venue(target: &TapeTarget) -> Result<UsVenue, StreamError> {
    target
        .us_venue
        .ok_or_else(|| StreamError::UnsupportedTarget {
            reason: format!("US symbol {:?} has no known venue", target.instrument_id),
        })
}

/// `YYYYMMDDHHMMSS` of an exchange-local instant on the session date.
fn us_cursor(session: &SessionSpec, at_ns: i64) -> String {
    format!(
        "{}{}",
        session.date_iso().replace('-', ""),
        hhmmss_of(at_ns - session.midnight_ns())
    )
}

async fn send(sink: &mpsc::Sender<TapeBatch>, batch: TapeBatch) -> Result<(), StreamError> {
    if batch.is_empty() {
        return Ok(());
    }
    sink.send(batch)
        .await
        .map_err(|_| StreamError::EventChannelClosed)
}

/// What the tape task tells the collector.
#[derive(Debug)]
pub enum TapeEvent {
    /// Rows to commit.
    Rows(TapeBatch),
    /// Health after a cycle.
    View(TapeView),
    /// VI rows to commit (`crate::vi`, the poll beside the tape).
    Vi(Vec<crate::vi::ViCommitUnit>),
    /// The VI poll's health after a sweep.
    ViView(crate::vi::ViView),
}

/// Runs the tape of `session` until `shutdown` turns true: a cycle at once,
/// then one [`POLL_OFFSET`] after every minute boundary between the open's
/// first minute and [`AFTER_CLOSE_NS`] after the close, over the targets
/// `plan` holds at the cycle's start.
///
/// # Errors
///
/// A clock that cannot be read, a row that cannot be placed, or the
/// collector gone; a failed call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut tape: Tape,
    plan: watch::Receiver<Vec<TapeTarget>>,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(tape.session());
    let (rows_tx, mut rows_rx) = mpsc::channel::<TapeBatch>(64);
    let mut first = true;
    loop {
        let now = crate::wall_clock_ns()?;
        let wake_ns = if first {
            now
        } else {
            now - now.rem_euclid(MINUTE_NS)
                + MINUTE_NS
                + i64::try_from(POLL_OFFSET.as_nanos()).unwrap_or(0)
        };
        first = false;
        if wake_ns > close_ns + AFTER_CLOSE_NS {
            return Ok(());
        }
        let sleep = Duration::from_nanos(u64::try_from(wake_ns.saturating_sub(now)).unwrap_or(0));
        tokio::select! {
            () = tokio::time::sleep(sleep) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
                continue;
            }
        }
        let now = crate::wall_clock_ns()?;
        if now < open_ns + MINUTE_NS {
            continue;
        }
        let targets = plan.borrow().clone();
        let boundary = (now - now.rem_euclid(MINUTE_NS)).rem_euclid(15 * MINUTE_NS) == 0;
        let deadline = tokio::time::Instant::now() + CYCLE_BUDGET;
        {
            let cycle = tape.cycle(&mut api, &targets, boundary, deadline, &rows_tx);
            tokio::pin!(cycle);
            let outcome = loop {
                tokio::select! {
                    outcome = &mut cycle => break outcome,
                    Some(batch) = rows_rx.recv() => {
                        events
                            .send(TapeEvent::Rows(batch))
                            .await
                            .map_err(|_| StreamError::EventChannelClosed)?;
                    }
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return Ok(());
                        }
                    }
                }
            };
            outcome?;
        }
        while let Ok(batch) = rows_rx.try_recv() {
            events
                .send(TapeEvent::Rows(batch))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        events
            .send(TapeEvent::View(tape.view().clone()))
            .await
            .map_err(|_| StreamError::EventChannelClosed)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_exact_or_refused() {
        assert_eq!(decimal_at("185.23", 4), Some(1_852_300));
        assert_eq!(decimal_at("185.230000", 4), Some(1_852_300));
        assert_eq!(decimal_at("71500", 0), Some(71_500));
        assert_eq!(decimal_at("0.00005", 4), None);
        assert_eq!(decimal_at("1,000", 0), None);
        assert_eq!(decimal_at("", 0), None);
        assert_eq!(decimal_at("-3.5", 1), Some(-35));
    }

    #[test]
    fn labels_read_as_offsets() {
        assert_eq!(hhmmss_ns("091500"), Some((9 * 3600 + 900) * SECOND_NS));
        assert_eq!(hhmmss_ns("246000"), None);
        assert_eq!(hhmmss_of((9 * 3600 + 900) * SECOND_NS), "091500");
    }
}
