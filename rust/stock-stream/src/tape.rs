//! The tiered tape: every HOT instrument's completed one-minute bars from the
//! KIS REST minute charts, and a REST book snapshot for the ones the websocket
//! does not carry.
//!
//! ```text
//!  HOT demand (runtime) ──▶ HotSet ── 40 wire units ──▶ websocket: S1 prints + live book  (tier WS)
//!                     └──▶ Tape ── every demanded instrument, once a minute:
//!                             FHKST03010200 / HHDFS76950200 ─▶ M1 bars ─▶ lake bars_rest/…/tf=M1
//!                                                      (pre/after) ─▶ lake bars_rest_ext/…/tf=M1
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
//!   rule of the websocket and the minute history alike — with the minute
//!   history's one dollar either way, `eamt` being whole dollars
//!   (`stock_data::volume_basis::turnover_tolerance`, lead 46 2026-10-13). Since
//!   the prices and the traded value were set apart (lead 46 2026-10-13) the
//!   US quality is the prices': a missing `eamt` is `HEALTHY` with no turnover,
//!   one that contradicts the bar is written as answered and `DEGRADED`; the
//!   view counts both ([`TapeView::us_turnover_missing`],
//!   [`TapeView::us_turnover_out_of_tolerance`]). The volume is
//!   exchange prints only, no off-exchange TRF volume
//!   (`stock_data::volume_basis::volume_basis`, measured 2026-10-05: = the
//!   minute history = the websocket's prints); that is the source's volume
//!   basis, not a quality. Rows written before 2026-10-05 carry a blanket
//!   `DEGRADED`; readers re-derive their quality from their values
//!   (`stock_data::volume_basis::effective_bar_quality`).
//!
//! # Extended sessions (`bars_rest_ext`)
//!
//! Inside the collector's window the tape also polls its market's extended
//! session ([`extended_hours`]): the US pre-market from 04:00 ET and both
//! markets' after-market to 20:00 local (`SessionHours::pre_open` /
//! `closed`). A minute's session is its start's
//! (`stock_data::volume_basis::minute_session`, the close minute regular):
//! regular minutes go to [`TAPE_DATASET`] as before, pre- and after-market
//! minutes to [`TAPE_EXT_DATASET`] (`bars_rest_ext`) — never to `bars_rest`,
//! whose minutes every reader takes as the regular session, and never to
//! `bars_ext`, whose one writer is the provider minute backfill (its resume
//! rule takes a symbol-day already present as received, so a partial live
//! day there would keep the evening backfill out). KR reads division `J`, so
//! the after-market minutes are KRX's prints only, NXT apart
//! (`stock_data::volume_basis`: `KRX_ONLY`, as the backfill's). The quality
//! rule is the regular one; the first minute of an extended session chains
//! its KR turnover to the last row held before it, across the session
//! boundary, as the backfill chains by label order — a cumulative that did
//! not carry over fails the average-price check and the minute is
//! `DEGRADED`.
//!
//! KR's NXT pre- and after-market prints are a third dataset (`crate::nxt`, `bars_nxt`): the
//! lots and working orders (`TapeTarget::held_due`) under division `NX`, after each cycle's KRX
//! polls, under their own call cap — never merged with a KRX bar. The session's tape polls them
//! from its window's open (KR 08:50: the pre-market minutes before it arrive at the first cycle,
//! paged back to 08:00); a minute outside the window is not this tape's.
//!
//! KR before the open the tape also reads the KRX opening call's expected price of the same
//! `held_due` targets (`crate::open_auction`, FIX-1025 D4): one `FHKST01010200` call each per
//! cycle from 5 min 30 s to 30 s before the open, before the NXT pass, into `open_auction`.
//!
//! The extended phases ([`TapePhase`]) are the thin end of the day and the
//! app key is shared with the runner and the data jobs: a cycle there spends
//! at most [`EXT_CALLS_PER_MINUTE`] calls, takes no book, polls the lots and
//! working orders (`TapeTarget::held_due`) first, every cycle — the
//! extended-session stop reads their minutes — and then the other targets
//! from where the last capped cycle stopped, so every target is polled over
//! successive minutes. The view counts the extended calls, bars, capped
//! cycles and the polls whose answer held no extended-session minute (an
//! empty after-market answer is "no minutes", counted, never an error), and
//! the tape logs them when it ends. A US first contact in the pre-market goes
//! live after one page (120 minutes back): its first page already reaches
//! before the open, so earlier pre-market minutes of that day are not paged
//! for — except a lot's or a working order's, paged back to the pre-market's
//! open (04:00 ET).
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
//! # What it received (`bars_rest_coverage`)
//!
//! A no-trade minute writes no bar, so `bars_rest` alone cannot tell "nobody
//! traded" from "not received yet". An answered poll of a live lane (held from
//! the open, its minutes contiguous: the paging floor above) whose newest
//! complete minute ends past its newest bar — a zero-volume tail — states how
//! far it has received (that end, stamped with the page's receipt) in the same
//! [`TapeBatch`] as the poll's bars ([`TapeBatch::coverage`]); the collector
//! commits it after them (`crate::rest_coverage`, lead 6e 2026-10-14). A bar
//! proves its own minute and every one before it, so a poll ending on a traded
//! minute states nothing, nor does a lane still paging back to the open.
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
//! own last change (`aspr_acpt_hour`); `available`/`ingested` = the response's
//! receipt.
//! Its condition is the book's (`NORMAL`, `LOCKED`, `CROSSED`, `ONE_SIDED`,
//! `EMPTY`); `STALE` is the socket's late-delivery verdict and a snapshot has
//! no delivery lag to judge. Its age at the runner is judged from its receipt —
//! the query — not from `occurred_at_ns` (owner decision 2026-10-08, the
//! reader `stock_host` `composition/quotes.rs` "Which clock the age is judged
//! on"); `occurred_at_ns` stays the book's last change.
//!
//! A lot that wants out (FIX-1025 D3, [`TapeTarget::exit_due`]) takes its book
//! on every regular cycle, socket or not: its discretionary sell is judged on
//! a book at most 30 s old, and one refused on a stale quote waits for a
//! newer one — at most one call a minute per such lot.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use stock_data::volume_basis::{
    MinuteSession, TurnoverState, minute_session, turnover_state, turnover_within_bar,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition_bucketed;
use stock_domain::market::MarketId;
use stock_feed::IdScheme;
use stock_lake::layout;
use stock_provider::kis::frame::{VENUE_KRX, VENUE_OVERSEAS};
use stock_provider::kis::symbols::to_kis_us;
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
/// Dataset of the REST minute tape's extended-session minutes (module doc,
/// "Extended sessions").
pub const TAPE_EXT_DATASET: &str = stock_lake::schema::BARS_REST_EXT_DATASET;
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
/// (the domestic closing auction prints at the close) in its regular phase,
/// and as long after the after-market's end.
pub const AFTER_CLOSE_NS: i64 = 3 * MINUTE_NS;
/// Calls one cycle may spend in an extended phase (module doc, "Extended
/// sessions"). `[U]`: one a second — an eighth of the collector's
/// `DEFAULT_REST_RATE_PER_SEC`, about one live lane's page a minute for
/// sixty targets.
pub const EXT_CALLS_PER_MINUTE: u64 = 60;
/// The regular phase's tail window (lead 46 2026-10-13, HOT proximity A-1 6): the last stretch
/// of a cycle the lanes past the head share, least recently polled first, so a lane the head
/// leaves out is still refreshed every few minutes and moves up once its price nears its line.
/// `[U]`: 7.5 s ≈ 60 calls at the collector's 8 calls/s of one app key (`rest.rs`).
pub const TAIL_WINDOW: Duration = Duration::from_millis(7_500);
/// The regular phase's reserve for first contacts after the tail. `[U]`: 5 s.
pub const BACKFILL_RESERVE: Duration = Duration::from_secs(5);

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
    /// [`QuoteApi::get`] in the priority class of a shared client
    /// ([`crate::rest::SharedRest::get_priority`]: the VI head's turns). A
    /// client of one task has one class: the default is [`QuoteApi::get`].
    fn get_priority(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        self.get(path, tr_id, params)
    }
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

    fn get_priority(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        crate::rest::SharedRest::get_priority(self, path, tr_id, params)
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

pub(crate) fn hhmmss_ns(label: &str) -> Option<i64> {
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

pub(crate) fn hhmmss_of(offset_ns: i64) -> String {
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

/// The session of the minute starting at `start_ns`
/// (`stock_data::volume_basis::minute_session`: the regular session from the
/// open through the close minute, the pre-market before it, the after-market
/// after it to 20:00); `None` for a start off the session's date or outside
/// every session.
pub fn minute_session_at(session: &SessionSpec, start_ns: i64) -> Option<MinuteSession> {
    let offset = start_ns - session.midnight_ns();
    if !(0..24 * 3_600 * SECOND_NS).contains(&offset) {
        return None;
    }
    let start_s = u32::try_from(offset / SECOND_NS).ok()?;
    minute_session(session.market(), start_s, session.hours().session_complete)
}

/// Does the minute starting at `start_ns` belong to the session's regular
/// session ([`minute_session_at`])? A start off the session's date is not.
pub fn in_regular_session(session: &SessionSpec, start_ns: i64) -> bool {
    minute_session_at(session, start_ns) == Some(MinuteSession::Regular)
}

/// The span the tape polls in, Unix ns (module doc, "Extended sessions"):
/// from the pre-market's open — the US pre-market, the KR NXT pre-market
/// (`crate::nxt`; division `J` answers no pre-market minute, so the KR
/// pre-market cycles poll NXT only) — to the after-market's end.
pub fn extended_hours(session: &SessionSpec) -> (i64, i64) {
    let midnight = session.midnight_ns();
    let hours = session.hours();
    (
        midnight + i64::from(hours.pre_open.minutes_since_midnight()) * MINUTE_NS,
        midnight + i64::from(hours.closed.minutes_since_midnight()) * MINUTE_NS,
    )
}

/// Where the tape stands at an instant (module doc, "Extended sessions").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapePhase {
    /// Before the regular open: the US pre-market.
    Pre,
    /// The regular session and its [`AFTER_CLOSE_NS`] tail.
    Regular,
    /// After that, to the after-market's end.
    After,
}

impl TapePhase {
    /// Contract string (`PRE`, `REGULAR`, `AFTER`).
    pub const fn code(self) -> &'static str {
        match self {
            TapePhase::Pre => "PRE",
            TapePhase::Regular => "REGULAR",
            TapePhase::After => "AFTER",
        }
    }
}

/// The tape's phase at `now_ns`.
pub fn tape_phase(session: &SessionSpec, now_ns: i64) -> TapePhase {
    let (open_ns, close_ns) = regular_hours(session);
    if now_ns < open_ns {
        TapePhase::Pre
    } else if now_ns <= close_ns + AFTER_CLOSE_NS {
        TapePhase::Regular
    } else {
        TapePhase::After
    }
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
    ladder: Option<Vec<crate::quotes::LadderLevel>>,
}

/// The ladder of a KR REST book (`bidp<k>`/`bidp_rsqn<k>`, `askp<k>`/`askp_rsqn<k>`,
/// k = 1..[`crate::quotes::LADDER_LEVELS`]); a level's side with no positive price
/// is empty; `None` when not even the first level of either side is stated.
fn rest_ladder(book: &Value) -> Option<Vec<crate::quotes::LadderLevel>> {
    let int = |key: String| text(book, &key).and_then(|raw| decimal_at(&raw, 0));
    let ladder: Vec<crate::quotes::LadderLevel> = (1..=crate::quotes::LADDER_LEVELS)
        .map(|k| {
            let (bid_price, bid_size) =
                book_side(int(format!("bidp{k}")), int(format!("bidp_rsqn{k}")));
            let (ask_price, ask_size) =
                book_side(int(format!("askp{k}")), int(format!("askp_rsqn{k}")));
            crate::quotes::LadderLevel {
                bid_price,
                bid_size,
                ask_price,
                ask_size,
            }
        })
        .collect();
    ladder
        .first()
        .is_some_and(|top| top.bid_price.is_some() || top.ask_price.is_some())
        .then_some(ladder)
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
        ladder,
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
        ladder,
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
            ladder: rest_ladder(book),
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
            ladder: None,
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
    /// Written regular bars by start: `(revision, row)`, the last few only.
    written: BTreeMap<i64, BarRow>,
    /// Start of the newest regular minute written.
    last_written_ns: Option<i64>,
    /// Written extended-session bars by start, the last few only.
    ext_written: BTreeMap<i64, BarRow>,
    /// Start of the newest extended-session minute written.
    ext_last_written_ns: Option<i64>,
    /// The last poll's outcome instant and error.
    last_ok_ns: Option<i64>,
    last_error: Option<String>,
    /// The instant of the last poll asked, answered or not (the tail's order).
    last_polled_ns: Option<i64>,
    /// Set when a live lane away past the page cap went back to paging toward the open: the end
    /// of the minutes it held from the open (received through); cleared once it is live again.
    gap_after_ns: Option<i64>,
}

impl Lane {
    /// The end of the newest complete minute this lane holds as of its last answered poll, a
    /// no-trade minute included (`LaneMark::last_seen_end_ns`; the coverage a live lane states).
    fn seen_end(&self) -> Option<i64> {
        let received = self.last_ok_ns?;
        let complete_before = received - MINUTE_SETTLE_NS - MINUTE_NS;
        self.rows
            .range(..=complete_before)
            .next_back()
            .map(|(start, _)| start + MINUTE_NS)
    }

    /// The end of the newest bar this lane wrote, regular or extended-session.
    fn bar_end(&self) -> Option<i64> {
        self.last_written_ns
            .max(self.ext_last_written_ns)
            .map(|start| start + MINUTE_NS)
    }

    /// The bars this lane's rows now make, regular and extended-session apart:
    /// every complete minute after the last one written of its kind, and a
    /// changed recent one as its next revision.
    fn emit(
        &mut self,
        instrument: &str,
        session: &SessionSpec,
        open_ns: i64,
        received_ns: i64,
    ) -> (Vec<BarRow>, Vec<BarRow>) {
        if self.state != LaneState::Live {
            return (Vec::new(), Vec::new());
        }
        let complete_before = received_ns - MINUTE_SETTLE_NS - MINUTE_NS;
        let regular_floor = self
            .written
            .keys()
            .next()
            .copied()
            .unwrap_or(i64::MIN)
            .max(open_ns);
        let ext_floor = self.ext_written.keys().next().copied().unwrap_or(i64::MIN);
        let mut regular = Vec::new();
        let mut extended = Vec::new();
        let starts: Vec<(i64, bool)> = self
            .rows
            .range(regular_floor.min(ext_floor)..=complete_before)
            .filter_map(|(start, _)| match minute_session_at(session, *start) {
                Some(MinuteSession::Regular) if *start >= regular_floor => Some((*start, false)),
                Some(MinuteSession::Pre | MinuteSession::After) if *start >= ext_floor => {
                    Some((*start, true))
                }
                _ => None,
            })
            .collect();
        for (start, ext) in starts {
            let Some(bar) = self.bar(instrument, session, open_ns, start, received_ns) else {
                continue;
            };
            let (written, last_written, out) = if ext {
                (
                    &mut self.ext_written,
                    &mut self.ext_last_written_ns,
                    &mut extended,
                )
            } else {
                (&mut self.written, &mut self.last_written_ns, &mut regular)
            };
            match written.get(&start) {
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
                    written.insert(start, revised.clone());
                    out.push(revised);
                }
                None if last_written.is_none_or(|last| start > last) => {
                    written.insert(start, bar.clone());
                    *last_written = Some(start);
                    out.push(bar);
                }
                // Older than the revision window: closed.
                None => {}
            }
        }
        for written in [&mut self.written, &mut self.ext_written] {
            while written.len() > REVISE_MINUTES {
                written.pop_first();
            }
        }
        (regular, extended)
    }

    /// The bar of the row at `start`, or `None` for a no-trade minute.
    fn bar(
        &self,
        instrument: &str,
        session: &SessionSpec,
        open_ns: i64,
        start: i64,
        received_ns: i64,
    ) -> Option<BarRow> {
        let market = session.market();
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
                    // The first minute of another session chains to the last
                    // row before it, across the boundary (module doc,
                    // "Extended sessions").
                    Some((previous, row))
                        if minute_session_at(session, *previous)
                            != minute_session_at(session, start) =>
                    {
                        row.cumulative
                    }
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
            // The given minute value, written as answered; the row's quality is its
            // prices' (module doc; `stock_data::volume_basis::turnover_state`, lead 46
            // 2026-10-13): DEGRADED only for a value that contradicts the bar beyond its
            // whole dollar, a missing one being the traded value's gap.
            MarketId::Us => {
                let state = turnover_state(
                    MarketId::Us,
                    TAPE_SOURCE_ID,
                    row.low,
                    row.high,
                    row.volume,
                    row.value,
                );
                (US_SCALE, row.value, state != TurnoverState::OutOfTolerance)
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
    /// A tier-REST target takes its book at the `M15` boundary (module doc,
    /// "The REST book"). `false` for an instrument whose only claim is an
    /// `OBSERVING` candidate: it has no trigger yet, so no entry is sized on
    /// that book (lead 46, 2026-10-12: the boundary's burst delayed the
    /// minutes of every instrument behind it).
    pub book_due: bool,
    /// An open position or a working order claims it (`OPEN_POSITION` · `PENDING_ORDER`): the
    /// lots the extended-session stop guards. Both markets: an extended phase polls it first,
    /// every cycle, and a US first contact in the pre-market pages back to its open
    /// (module doc, "Extended sessions"); KR: its NXT minutes are polled too (`crate::nxt`).
    pub held_due: bool,
    /// A lot on it wants out (FIX-1025 D3, `crate::hot_demand::PRIORITY_EXIT_PENDING`): the
    /// regular phase takes its book every cycle, not only at the `M15` boundary, and whether the
    /// socket carries it or not — a quiet socket book ages like a lost one (module doc, "The REST
    /// book"), and a sell refused on a stale quote is tried again on a fresh one.
    pub exit_due: bool,
    /// OVERHAUL-1103 D10: a candidate holding a resting seat before its market's open
    /// (`crate::hot_demand::HotDemandDocument::pre_open_seats`) — the morning batch places its
    /// limit on the pre-open price read here. KR: its NXT pre-market minutes (`crate::nxt`) and
    /// its opening-call expected price (`crate::open_auction`) are read as a lot's, after the
    /// lots'; the US: the pre-market polls it every cycle, after the lots and working orders.
    /// Not `held_due`: no first-contact paging, no extended-session stop.
    pub pre_open_due: bool,
}

/// Where a target stands in the regular head and in the arrival counts
/// ([`TapeView::arrival`]; lead 6e 2026-10-14, 정민님 "판단 지연 0"): the lots and working
/// orders, then the candidates, then the names only observed or shown. The head polls the live lanes class by class, each class in the
/// demand's order, so those first ones are polled first in every minute however many
/// targets follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TapeClass {
    /// `held_due`: an open position or a working order.
    Held,
    /// Any other target that takes a boundary book (`book_due`): a candidate.
    Candidate,
    /// Observed only (an `OBSERVING` candidate, a desk claim): no book.
    Observed,
}

impl TapeClass {
    /// Contract string (`HELD`, `CANDIDATE`, `OBSERVED`).
    pub const fn code(self) -> &'static str {
        match self {
            TapeClass::Held => "HELD",
            TapeClass::Candidate => "CANDIDATE",
            TapeClass::Observed => "OBSERVED",
        }
    }

    /// The class of `target`.
    pub const fn of(target: &TapeTarget) -> TapeClass {
        if target.held_due {
            TapeClass::Held
        } else if target.book_due {
            TapeClass::Candidate
        } else {
            TapeClass::Observed
        }
    }
}

/// How late a class's new regular minutes reached the writer ([`TapeView::arrival`]): from
/// the minute's end to the answer that held it complete (the bar's `ingested_at_ns`), live
/// lanes only — a first contact's paged-back minutes are history, not arrivals.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ArrivalStats {
    /// New minutes counted, this session.
    pub minutes: u64,
    /// Their delays summed, ms (the mean = `total_ms / minutes`).
    pub total_ms: u64,
    /// The longest, ms.
    pub max_ms: u64,
    /// The latest, ms.
    pub last_ms: Option<u64>,
    /// Within 3 s of the minute's end.
    pub within_3s: u64,
    /// Within 5 s (3 s excluded).
    pub within_5s: u64,
    /// Within 15 s (5 s excluded).
    pub within_15s: u64,
    /// Within 60 s (15 s excluded).
    pub within_60s: u64,
    /// Later than 60 s.
    pub over_60s: u64,
}

impl ArrivalStats {
    /// Counts one minute that arrived `ms` after its end.
    pub fn record(&mut self, ms: u64) {
        self.minutes += 1;
        self.total_ms = self.total_ms.saturating_add(ms);
        self.max_ms = self.max_ms.max(ms);
        self.last_ms = Some(ms);
        match ms {
            0..=3_000 => self.within_3s += 1,
            3_001..=5_000 => self.within_5s += 1,
            5_001..=15_000 => self.within_15s += 1,
            15_001..=60_000 => self.within_60s += 1,
            _ => self.over_60s += 1,
        }
    }

    /// Another tape's counts added (two keys, [`merge_views`]); `last_ms` stays this one's.
    pub fn merge(&mut self, other: &ArrivalStats) {
        self.minutes += other.minutes;
        self.total_ms = self.total_ms.saturating_add(other.total_ms);
        self.max_ms = self.max_ms.max(other.max_ms);
        if self.last_ms.is_none() {
            self.last_ms = other.last_ms;
        }
        self.within_3s += other.within_3s;
        self.within_5s += other.within_5s;
        self.within_15s += other.within_15s;
        self.within_60s += other.within_60s;
        self.over_60s += other.over_60s;
    }
}

/// What one cycle wrote.
#[derive(Debug, Default)]
pub struct TapeBatch {
    /// Regular-session minute bars, by partition of [`TAPE_DATASET`].
    pub bars: Vec<CommitUnit>,
    /// Extended-session minute bars, by partition of [`TAPE_EXT_DATASET`].
    pub ext_bars: Vec<CommitUnit>,
    /// KR NXT pre-/after-market minute bars, by partition of [`crate::nxt::NXT_DATASET`].
    pub nxt_bars: Vec<CommitUnit>,
    /// REST books, by partition of the `quotes` dataset.
    pub quotes: Vec<QuoteCommitUnit>,
    /// What the polled live lane has received (module doc, "What it received"), by partition of
    /// [`crate::rest_coverage::BARS_REST_COVERAGE_DATASET`] — committed after the bars.
    pub coverage: Vec<crate::rest_coverage::RestCoverageUnit>,
    /// KR before the open: the opening call's expected prices, by partition of
    /// [`crate::open_auction::OPEN_AUCTION_DATASET`].
    pub open_auction: Vec<crate::open_auction::OpenAuctionCommitUnit>,
}

impl TapeBatch {
    /// Nothing to commit.
    pub fn is_empty(&self) -> bool {
        self.bars.is_empty()
            && self.ext_bars.is_empty()
            && self.nxt_bars.is_empty()
            && self.quotes.is_empty()
            && self.coverage.is_empty()
            && self.open_auction.is_empty()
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
    /// Regular-session minute bars handed to the writer, this session.
    pub bars: u64,
    /// Extended-session minute bars handed to the writer, this session.
    pub ext_bars: u64,
    /// Calls spent in the extended phases, this session.
    pub ext_calls: u64,
    /// Extended-phase cycles that stopped at [`EXT_CALLS_PER_MINUTE`].
    pub ext_capped_cycles: u64,
    /// Extended-phase polls whose answer held no extended-session minute.
    pub ext_empty_answers: u64,
    /// The phase of the last cycle (`PRE` / `REGULAR` / `AFTER`).
    pub phase: Option<&'static str>,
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
    /// Live lanes polled in the last regular cycle's head window.
    pub head: usize,
    /// Live lanes past it (the tail).
    pub tail: usize,
    /// Of the tail, how many its window polled.
    pub tail_polled: usize,
    /// Every target's place in the last cycle and the age of its tape (HOT proximity A-1 7).
    pub lanes: Vec<LaneMark>,
    /// Which app key's tape this is, 0 = the first (`--tape-keys 2` runs one per key,
    /// [`tape_key_of`]); a merged view ([`merge_views`]) is the first's.
    pub key: usize,
    /// US minutes handed to the writer without a turnover (`MISSING`), this session: the
    /// prices' quality does not show them (module doc, lead 46 2026-10-13).
    pub us_turnover_missing: u64,
    /// US minutes handed to the writer whose turnover contradicts the bar beyond its whole
    /// dollar (`OUT_OF_TOLERANCE`, written `DEGRADED`), this session.
    pub us_turnover_out_of_tolerance: u64,
    /// KR: the NXT pre-/after-market minutes (`crate::nxt`).
    pub nxt: crate::nxt::NxtView,
    /// KR before the open: the opening call's expected-price poll (`crate::open_auction`).
    pub open_auction: crate::open_auction::OpenAuctionView,
    /// How late each class's new regular minutes arrived ([`TapeClass`] code →
    /// [`ArrivalStats`]), this session.
    pub arrival: BTreeMap<&'static str, ArrivalStats>,
    /// The same for the names the socket carries: their prints roll the minute at its end,
    /// so this is how much later the REST minute came than the roll-up would — recorded
    /// only (lead 6e 2026-10-14).
    pub arrival_ws_held: ArrivalStats,
}

/// The app key whose tape polls `instrument` when the tape runs on `keys` keys (lead 46
/// 2026-10-13: the head per key): a stable FNV-1a hash of the id, so a lane never moves
/// between keys as the order changes — a move would page it back from the open on the other
/// key and write its minutes from two lanes. One key = 0.
pub fn tape_key_of(instrument: &str, keys: usize) -> usize {
    if keys <= 1 {
        return 0;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in instrument.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    usize::try_from(hash % u64::try_from(keys).unwrap_or(1)).unwrap_or(0)
}

/// `targets` of key `key` of `keys`, in their order ([`tape_key_of`]).
pub fn targets_of_key(targets: &[TapeTarget], key: usize, keys: usize) -> Vec<TapeTarget> {
    targets
        .iter()
        .filter(|target| tape_key_of(&target.instrument_id, keys) == key)
        .cloned()
        .collect()
}

/// The views of the tapes of one session, one per key, as one: the counts summed, the lanes
/// and errors together (errors up to five), the phase and the last cycle's figures the first
/// key's, the REST counters summed.
pub fn merge_views(views: &[&TapeView]) -> Option<TapeView> {
    let (first, rest) = views.split_first()?;
    let mut merged = (*first).clone();
    for view in rest {
        merged.targets += view.targets;
        merged.live += view.live;
        merged.backfilling += view.backfilling;
        merged.failing += view.failing;
        merged.ws += view.ws;
        merged.rest += view.rest;
        merged.unfed += view.unfed;
        merged.bars += view.bars;
        merged.ext_bars += view.ext_bars;
        merged.ext_calls += view.ext_calls;
        merged.ext_capped_cycles += view.ext_capped_cycles;
        merged.ext_empty_answers += view.ext_empty_answers;
        merged.books += view.books;
        merged.books_without_time += view.books_without_time;
        merged.cycles += view.cycles;
        merged.head += view.head;
        merged.tail += view.tail;
        merged.tail_polled += view.tail_polled;
        merged.us_turnover_missing += view.us_turnover_missing;
        merged.us_turnover_out_of_tolerance += view.us_turnover_out_of_tolerance;
        merged.nxt.targets += view.nxt.targets;
        merged.nxt.bars += view.nxt.bars;
        merged.nxt.calls += view.nxt.calls;
        merged.nxt.capped_cycles += view.nxt.capped_cycles;
        merged.nxt.empty_answers += view.nxt.empty_answers;
        merged.nxt.failing += view.nxt.failing;
        for error in &view.nxt.errors {
            if merged.nxt.errors.len() < 5 {
                merged.nxt.errors.push(error.clone());
            }
        }
        merged.open_auction.merge(&view.open_auction);
        merged.rest_stats.calls += view.rest_stats.calls;
        merged.rest_stats.ok += view.rest_stats.ok;
        merged.rest_stats.failed += view.rest_stats.failed;
        merged.rest_stats.rate_limited += view.rest_stats.rate_limited;
        merged.rest_stats.tokens_issued += view.rest_stats.tokens_issued;
        merged.rest_stats.tokens_from_cache += view.rest_stats.tokens_from_cache;
        merged.rest_stats.latency_ms_total += view.rest_stats.latency_ms_total;
        merged.rest_stats.latency_ms_max = merged
            .rest_stats
            .latency_ms_max
            .max(view.rest_stats.latency_ms_max);
        merged.lanes.extend(view.lanes.iter().cloned());
        for (class, stats) in &view.arrival {
            merged.arrival.entry(*class).or_default().merge(stats);
        }
        merged.arrival_ws_held.merge(&view.arrival_ws_held);
        for error in &view.errors {
            if merged.errors.len() < 5 {
                merged.errors.push(error.clone());
            }
        }
    }
    Some(merged)
}

/// One target's place in the last cycle (`TapeView::lanes`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LaneMark {
    /// The instrument.
    pub instrument: String,
    /// `HEAD` (polled in the head window), `TAIL` (polled in the tail window), `TAIL_WAIT`
    /// (past the head, not reached this cycle), `BACKFILL` (a first contact polled),
    /// `BACKFILL_WAIT` (a first contact not reached), `EXTENDED` (an extended-phase cycle).
    pub slot: &'static str,
    /// A tail lane's place among the tail by staleness, `"k/n"` (1 = polled longest ago).
    pub tail_rank: Option<String>,
    /// The end of its newest regular minute written, Unix ns; `None` before the first.
    pub last_bar_end_ns: Option<i64>,
    /// The end of the newest complete minute the tape has seen of it, a no-trade minute
    /// (a zero-volume row, which writes no bar) included: later than `last_bar_end_ns` = the
    /// minutes since were seen and nothing traded. A live lane only — a backfilling lane's
    /// minutes are not contiguous from the open, so they say nothing of the minutes between.
    pub last_seen_end_ns: Option<i64>,
    /// A backfilling lane's paging position: the earliest minute start its pages have reached;
    /// `None` before its first page, or live.
    pub paged_back_to_ns: Option<i64>,
    /// A lane backfilling after a gap (a live lane away past the page cap): the end of the
    /// minutes it holds from the open; no minute after it is written until it is live again.
    pub gap_after_ns: Option<i64>,
    /// When it was last polled, Unix ns.
    pub polled_ns: Option<i64>,
}

/// The tape of one market session (module doc).
#[derive(Debug)]
pub struct Tape {
    session: SessionSpec,
    buckets: u16,
    books: bool,
    lanes: BTreeMap<String, Lane>,
    view: TapeView,
    /// Where the next extended-phase cycle starts in its targets.
    ext_cursor: usize,
    /// Each target's slot in the last regular cycle, with its tail rank.
    slots: BTreeMap<String, (&'static str, Option<String>)>,
    /// Which app key's tape this is ([`TapeView::key`]).
    key: usize,
    /// KR: the NXT pre-/after-market minutes of the `held_due` targets (`crate::nxt`).
    nxt: crate::nxt::NxtTape,
    /// KR before the open: the opening call's expected prices of the `held_due` targets
    /// (`crate::open_auction`).
    open_auction: crate::open_auction::OpenAuctionPoll,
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
            ext_cursor: 0,
            slots: BTreeMap::new(),
            key: 0,
            nxt: crate::nxt::NxtTape::default(),
            open_auction: crate::open_auction::OpenAuctionPoll::default(),
        }
    }

    /// This tape as the one of app key `key` (`--tape-keys 2`, [`tape_key_of`]).
    #[must_use]
    pub fn with_key(mut self, key: usize) -> Tape {
        self.key = key;
        self.view.key = key;
        self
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

    /// One cycle over `targets` (in priority order). In the regular phase
    /// (HOT proximity A-1 6, lead 46 2026-10-13): the live lanes in order —
    /// the books of the tier-REST ones when `boundary` — until the head window
    /// ends ([`TAIL_WINDOW`] and [`BACKFILL_RESERVE`] before `deadline`); the
    /// live lanes past it (the tail), least recently polled first, until the
    /// tail window ends; then first contacts paged back towards the open until
    /// `deadline`. A cycle no longer overruns its minute when the targets are
    /// more than it can poll: the head is every minute, the tail every few.
    /// In an extended phase: no book, the targets from where the
    /// last capped cycle stopped, until [`EXT_CALLS_PER_MINUTE`] calls or
    /// `deadline` (module doc, "Extended sessions"). Each instrument's rows go
    /// to `sink` as soon as they are made.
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
        let phase = tape_phase(&self.session, api.now_ns()?);
        if phase == TapePhase::Regular {
            let tail_end = deadline.checked_sub(BACKFILL_RESERVE).unwrap_or(deadline);
            let head_end = tail_end.checked_sub(TAIL_WINDOW).unwrap_or(tail_end);
            let mut slots: BTreeMap<String, (&'static str, Option<String>)> = BTreeMap::new();
            let mut live: Vec<&TapeTarget> = targets
                .iter()
                .filter(|target| {
                    self.lanes
                        .entry(target.instrument_id.clone())
                        .or_default()
                        .state
                        == LaneState::Live
                })
                .collect();
            // The lots, the working orders and the entries being decided first, whatever the
            // list's order; each class in the demand's order (a stable sort).
            live.sort_by_key(|target| TapeClass::of(target));
            let mut head = 0;
            for target in &live {
                if tokio::time::Instant::now() >= head_end {
                    break;
                }
                let batch = self.poll(api, target, boundary, phase).await?;
                send(sink, batch).await?;
                slots.insert(target.instrument_id.clone(), ("HEAD", None));
                head += 1;
            }
            // The tail, least recently polled first (never polled first), ties in target order.
            let mut tail: Vec<(Option<i64>, usize, &TapeTarget)> = live[head..]
                .iter()
                .enumerate()
                .map(|(index, target)| {
                    let polled = self
                        .lanes
                        .get(&target.instrument_id)
                        .and_then(|lane| lane.last_polled_ns);
                    (polled, index, *target)
                })
                .collect();
            tail.sort_by_key(|(polled, index, _)| (*polled, *index));
            let tail_len = tail.len();
            let mut tail_polled = 0;
            for (rank, (_, _, target)) in tail.iter().enumerate() {
                let place = Some(format!("{}/{tail_len}", rank + 1));
                if tokio::time::Instant::now() >= tail_end {
                    slots.insert(target.instrument_id.clone(), ("TAIL_WAIT", place));
                    continue;
                }
                let batch = self.poll(api, target, boundary, phase).await?;
                send(sink, batch).await?;
                slots.insert(target.instrument_id.clone(), ("TAIL", place));
                tail_polled += 1;
            }
            for target in targets {
                if self.lanes.get(&target.instrument_id).map(|lane| lane.state)
                    == Some(LaneState::Live)
                    || slots.contains_key(&target.instrument_id)
                {
                    continue;
                }
                if tokio::time::Instant::now() >= deadline {
                    slots.insert(target.instrument_id.clone(), ("BACKFILL_WAIT", None));
                    continue;
                }
                let batch = self.poll(api, target, boundary, phase).await?;
                send(sink, batch).await?;
                slots.insert(target.instrument_id.clone(), ("BACKFILL", None));
            }
            self.slots = slots;
            self.view.head = head;
            self.view.tail = tail_len;
            self.view.tail_polled = tail_polled;
        } else if !targets.is_empty()
            // KR before the open: division `J` has no pre-market minute; only NXT is polled.
            && !(self.session.market() == MarketId::Kr && phase == TapePhase::Pre)
        {
            self.slots = targets
                .iter()
                .map(|target| (target.instrument_id.clone(), ("EXTENDED", None)))
                .collect();
            // The lots and working orders first, every cycle (`TapeTarget::held_due`): the
            // extended-session stop reads their minutes; then, every cycle, the candidates seated
            // for the morning batch (`TapeTarget::pre_open_due`, OVERHAUL-1103 D10: the batch
            // places their limits on the pre-market's last minute). Then the rest in turn, from
            // where the last capped cycle stopped.
            let spent = |calls: u64| calls.saturating_sub(calls_before) >= EXT_CALLS_PER_MINUTE;
            let (mut held, rest): (Vec<&TapeTarget>, Vec<&TapeTarget>) = targets
                .iter()
                .partition(|target| target.held_due || target.pre_open_due);
            held.sort_by_key(|target| !target.held_due);
            let mut capped = false;
            for target in held {
                if tokio::time::Instant::now() >= deadline || spent(api.stats().calls) {
                    capped = true;
                    break;
                }
                let batch = self.poll(api, target, false, phase).await?;
                send(sink, batch).await?;
            }
            if !capped && !rest.is_empty() {
                let first = self.ext_cursor % rest.len();
                let mut next = first;
                for step in 0..rest.len() {
                    let index = (first + step) % rest.len();
                    next = index;
                    if tokio::time::Instant::now() >= deadline || spent(api.stats().calls) {
                        capped = true;
                        break;
                    }
                    let batch = self.poll(api, rest[index], false, phase).await?;
                    send(sink, batch).await?;
                    next = (index + 1) % rest.len();
                }
                self.ext_cursor = next;
            }
            if capped {
                self.view.ext_capped_cycles += 1;
            }
        }
        // This cycle's KRX/US calls, before the NXT pass (which counts its own, `TapeView::nxt`).
        let krx_calls = api.stats().calls.saturating_sub(calls_before);
        // KR before the open: the opening call's expected price of the lots and working orders
        // (`crate::open_auction`, FIX-1025 D4) — one call each, inside its window, before NXT.
        if crate::open_auction::polls_at(&self.session, api.now_ns()?) {
            let open_auction = self
                .open_auction
                .cycle(api, &self.session, self.buckets, targets, deadline)
                .await?;
            if !open_auction.is_empty() {
                send(
                    sink,
                    TapeBatch {
                        open_auction,
                        ..TapeBatch::default()
                    },
                )
                .await?;
            }
        }
        // KR NXT pre-/after-market minutes of the lots and working orders (`crate::nxt`): their
        // own call cap, after this cycle's KRX polls.
        if crate::nxt::polls_at(&self.session, api.now_ns()?) {
            let nxt_bars = self
                .nxt
                .cycle(api, &self.session, self.buckets, targets, deadline)
                .await?;
            if !nxt_bars.is_empty() {
                send(
                    sink,
                    TapeBatch {
                        nxt_bars,
                        ..TapeBatch::default()
                    },
                )
                .await?;
            }
        }
        let now = api.now_ns()?;
        if phase != TapePhase::Regular {
            self.view.ext_calls += krx_calls;
        }
        self.view.cycles += 1;
        self.view.last_cycle_calls = krx_calls;
        self.view.last_cycle_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.view.phase = Some(phase.code());
        self.tally(targets, now, api.stats());
        Ok(())
    }

    /// One instrument: its book (tier REST, boundary; a lot that wants out, every regular
    /// cycle — `TapeTarget::exit_due`), then its minutes.
    async fn poll<A: QuoteApi>(
        &mut self,
        api: &mut A,
        target: &TapeTarget,
        boundary: bool,
        phase: TapePhase,
    ) -> Result<TapeBatch, StreamError> {
        let mut quotes = Vec::new();
        let live = self.lane_state(&target.instrument_id) == Some(LaneState::Live);
        let book_due = (boundary && !target.ws_held && target.book_due)
            || (target.exit_due && phase == TapePhase::Regular);
        if self.books && book_due && live {
            match self.book(api, target).await {
                Ok(Some(row)) => quotes.push(row),
                Ok(None) => self.view.books_without_time += 1,
                Err(error) => self.fail(&target.instrument_id, &error),
            }
        }
        let (bars, ext_bars, answered) = match self.minutes(api, target).await {
            Ok((bars, ext_bars, ext_rows)) => {
                if phase != TapePhase::Regular && ext_rows == 0 {
                    self.view.ext_empty_answers += 1;
                }
                (bars, ext_bars, true)
            }
            Err(error) => {
                self.fail(&target.instrument_id, &error);
                (Vec::new(), Vec::new(), false)
            }
        };
        // What the live lane has received past its newest bar, from the open through its newest
        // complete minute (module doc, "What it received"): an answered poll's statement, the
        // page's receipt — only a zero-volume tail; a bar already proves its minute.
        let coverage = self
            .lanes
            .get(&target.instrument_id)
            .filter(|lane| answered && lane.state == LaneState::Live)
            .and_then(|lane| {
                let through_end_ns = lane.seen_end()?;
                if lane
                    .bar_end()
                    .is_some_and(|bar_end| through_end_ns <= bar_end)
                {
                    return None;
                }
                Some(crate::rest_coverage::RestCoverage {
                    instrument_id: target.instrument_id.clone(),
                    market: self.session.market().code().to_string(),
                    through_end_ns,
                    received_ns: lane.last_ok_ns?,
                })
            });
        self.view.bars += bars.len() as u64;
        self.view.ext_bars += ext_bars.len() as u64;
        self.view.books += quotes.len() as u64;
        // How late the live lane's new minutes came (`TapeView::arrival`).
        if live {
            let class = TapeClass::of(target).code();
            for row in bars.iter().filter(|row| row.revision == 0) {
                let Some(ingested) = row.ingested_at_ns else {
                    continue;
                };
                let late_ms =
                    u64::try_from((ingested - (row.ts_ns + MINUTE_NS)) / 1_000_000).unwrap_or(0);
                self.view.arrival.entry(class).or_default().record(late_ms);
                if target.ws_held {
                    self.view.arrival_ws_held.record(late_ms);
                }
            }
        }
        // What the US turnovers were beside the prices (module doc).
        for row in bars.iter().chain(ext_bars.iter()) {
            if row.market != MarketId::Us.code() {
                continue;
            }
            match turnover_state(
                MarketId::Us,
                &row.source_id,
                row.low,
                row.high,
                row.volume,
                row.turnover,
            ) {
                TurnoverState::Ok => {}
                TurnoverState::Missing => self.view.us_turnover_missing += 1,
                TurnoverState::OutOfTolerance => self.view.us_turnover_out_of_tolerance += 1,
            }
        }
        self.batch(bars, ext_bars, quotes, coverage)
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
        fetch_book(api, &self.session, target).await
    }

    /// The pages this lane needs now, absorbed: the regular and the
    /// extended-session bars they make, and how many extended-session rows the
    /// pages held.
    async fn minutes<A: QuoteApi>(
        &mut self,
        api: &mut A,
        target: &TapeTarget,
    ) -> Result<(Vec<BarRow>, Vec<BarRow>, usize), StreamError> {
        let (open_ns, _) = regular_hours(&self.session);
        let market = self.session.market();
        let instrument = target.instrument_id.clone();
        let polled_ns = api.now_ns()?;
        self.lanes
            .entry(instrument.clone())
            .or_default()
            .last_polled_ns = Some(polled_ns);
        let lane = self.lanes.entry(instrument.clone()).or_default().clone();
        // How far back a first contact pages: the open — for a US lot or working order
        // (`TapeTarget::held_due`) met in the pre-market, the pre-market's open, its pre-market
        // minutes being the extended-session stop's input (module doc, "Extended sessions").
        // Met later, the open as any target: 04:00 ET lies more than `US_MAX_PAGES` pages back
        // from the after-market, and the minutes before the open are no stop's input any more.
        let reach_ns = if market == MarketId::Us && target.held_due && polled_ns < open_ns {
            extended_hours(&self.session).0
        } else {
            open_ns
        };
        // Where paging may stop: that reach for a first contact, the newest row
        // held for a live lane (one page, unless it was away longer; past the
        // page cap it pages on toward the open as a first contact, below).
        let floor = match lane.state {
            LaneState::Backfilling => reach_ns,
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
                let symb = to_kis_us(&instrument);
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
                                ("SYMB", &symb),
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
                    // Another day, or at/before the reach: done.
                    let before_today = earliest[..8] < *date;
                    let at_open = oldest_today.is_some_and(|oldest| oldest <= reach_ns);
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
        // A live lane away longer than the page cap (US: 6 pages, 720 minutes) did not page back
        // to the newest minute it held: the minutes between were not received, and writing the
        // newer ones would make their bars — and a coverage statement — claim them (a bar proves
        // every minute before it, `crate::rest_coverage`). It pages on toward the open from this
        // page's oldest as a first contact does, writing nothing until it has.
        let reached_floor = rows
            .iter()
            .map(|row| row.start_ns)
            .min()
            .is_some_and(|oldest| oldest <= floor);
        let session = self.session.clone();
        let lane = self.lanes.entry(instrument.clone()).or_default();
        if lane.state == LaneState::Live && !reached_open && !reached_floor {
            lane.state = LaneState::Backfilling;
            lane.gap_after_ns = Some(
                lane.rows
                    .keys()
                    .next_back()
                    .map_or(open_ns, |start| start + MINUTE_NS),
            );
        }
        let mut ext_rows = 0_usize;
        for row in rows {
            // Every session's minute is held (the KR turnover chain runs
            // through the day); a start outside every session is no bar.
            match minute_session_at(&session, row.start_ns) {
                None => continue,
                Some(MinuteSession::Regular) => {}
                Some(MinuteSession::Pre | MinuteSession::After) => ext_rows += 1,
            }
            lane.rows.insert(row.start_ns, row);
        }
        if lane.state == LaneState::Backfilling && reached_open {
            lane.state = LaneState::Live;
            lane.gap_after_ns = None;
        }
        lane.last_ok_ns = Some(received);
        lane.last_error = None;
        let (regular, extended) = lane.emit(&instrument, &session, open_ns, received);
        Ok((regular, extended, ext_rows))
    }

    /// Groups minute bars into commit units by partition (the same partition
    /// path in [`TAPE_DATASET`] and [`TAPE_EXT_DATASET`]).
    fn bar_units(&self, bars: Vec<BarRow>) -> Result<Vec<CommitUnit>, StreamError> {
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
        Ok(units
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
            .collect())
    }

    /// Groups rows into commit units by partition; the coverage statement goes to the
    /// instrument's `bars_rest` partition path ([`crate::rest_coverage::rest_coverage_partition`]).
    fn batch(
        &self,
        bars: Vec<BarRow>,
        ext_bars: Vec<BarRow>,
        quotes: Vec<QuoteRow>,
        coverage: Option<crate::rest_coverage::RestCoverage>,
    ) -> Result<TapeBatch, StreamError> {
        let bars = self.bar_units(bars)?;
        let ext_bars = self.bar_units(ext_bars)?;
        let quotes = book_units(&self.session, self.buckets, quotes)?;
        let coverage = match coverage {
            Some(statement) => vec![crate::rest_coverage::RestCoverageUnit {
                partition: crate::rest_coverage::rest_coverage_partition(
                    self.session.market(),
                    self.session.date_iso(),
                    &statement.instrument_id,
                    self.buckets,
                )?,
                statements: vec![statement],
            }],
            None => Vec::new(),
        };
        Ok(TapeBatch {
            bars,
            ext_bars,
            quotes,
            coverage,
            ..TapeBatch::default()
        })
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
            ext_bars: self.view.ext_bars,
            ext_calls: self.view.ext_calls,
            ext_capped_cycles: self.view.ext_capped_cycles,
            ext_empty_answers: self.view.ext_empty_answers,
            phase: self.view.phase,
            books: self.view.books,
            books_without_time: self.view.books_without_time,
            cycles: self.view.cycles,
            last_cycle_calls: self.view.last_cycle_calls,
            last_cycle_ms: self.view.last_cycle_ms,
            rest_stats: stats,
            head: self.view.head,
            tail: self.view.tail,
            tail_polled: self.view.tail_polled,
            key: self.key,
            us_turnover_missing: self.view.us_turnover_missing,
            us_turnover_out_of_tolerance: self.view.us_turnover_out_of_tolerance,
            nxt: self.nxt.view().clone(),
            open_auction: self.open_auction.view().clone(),
            arrival: self.view.arrival.clone(),
            arrival_ws_held: self.view.arrival_ws_held.clone(),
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
            let (slot, tail_rank) = self
                .slots
                .get(&target.instrument_id)
                .cloned()
                .unwrap_or(("BACKFILL_WAIT", None));
            view.lanes.push(LaneMark {
                instrument: target.instrument_id.clone(),
                slot,
                tail_rank,
                last_bar_end_ns: lane
                    .and_then(|lane| lane.last_written_ns)
                    .map(|start| start + MINUTE_NS),
                last_seen_end_ns: lane
                    .filter(|lane| lane.state == LaneState::Live)
                    .and_then(Lane::seen_end),
                paged_back_to_ns: lane
                    .filter(|lane| lane.state == LaneState::Backfilling)
                    .and_then(|lane| lane.reached_ns),
                gap_after_ns: lane.and_then(|lane| lane.gap_after_ns),
                polled_ns: lane.and_then(|lane| lane.last_polled_ns),
            });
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

/// One REST book of `target` in `session` (module doc, "The REST book"):
/// `FHKST01010200` (KR, division `J`) or `HHDFS76200100` (US, under the
/// target's venue), parsed at its receipt. `None` = an answer with no usable
/// event time ([`parse_kr_book`], [`parse_us_book`]) — never a row dated at
/// the receipt. The tape's boundary books are fetched by this one function.
///
/// # Errors
///
/// The call's, a US target without a venue, or a row that breaks the row
/// contract.
pub async fn fetch_book<A: QuoteApi>(
    api: &mut A,
    session: &SessionSpec,
    target: &TapeTarget,
) -> Result<Option<QuoteRow>, StreamError> {
    let instrument = target.instrument_id.as_str();
    match session.market() {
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
            parse_kr_book(&body, instrument, session, api.now_ns()?)
        }
        MarketId::Us => {
            let venue = us_venue(target)?;
            // KIS's spelling of the ticker (`BRK.B` → `BRK/B`); the rows
            // keep the instrument's.
            let symb = to_kis_us(instrument);
            let body = api
                .get(
                    US_BOOK_PATH,
                    US_BOOK_TR,
                    &[
                        ("AUTH", ""),
                        ("EXCD", venue.realtime_code()),
                        ("SYMB", &symb),
                    ],
                )
                .await?;
            parse_us_book(&body, instrument, session, api.now_ns()?)
        }
    }
}

/// REST books grouped into one commit unit per `quotes` partition of
/// `session`, each sorted by key, with the book TR's provenance.
///
/// # Errors
///
/// A row that cannot be placed in a partition.
pub fn book_units(
    session: &SessionSpec,
    buckets: u16,
    rows: Vec<QuoteRow>,
) -> Result<Vec<QuoteCommitUnit>, StreamError> {
    let market = session.market();
    let date = session.date_iso();
    let scheme = stock_symbol::id_scheme_marker(IdScheme::Raw.code());
    let mut books: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
    for row in rows {
        let partition = quotes_partition(market, date, &row.instrument_id, buckets)?;
        books.entry(partition).or_default().push(row);
    }
    let book_tr = match market {
        MarketId::Kr => KR_BOOK_TR,
        MarketId::Us => US_BOOK_TR,
    };
    Ok(books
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
        .collect())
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
    /// Health after a cycle (boxed: the view is the enum's largest variant by far).
    View(Box<TapeView>),
    /// VI rows to commit (`crate::vi`, the poll beside the tape).
    Vi(Vec<crate::vi::ViCommitUnit>),
    /// The VI poll's health after a sweep.
    ViView(crate::vi::ViView),
    /// Ranking rows to commit (`crate::ranks`, the KR list poll beside the tape).
    Ranks(Vec<crate::ranks::RankCommitUnit>),
    /// The ranking poll's health after a sweep.
    RanksView(crate::ranks::RankView),
    /// Industry index rows to commit (`crate::sector_index`, the KR poll beside the ranking one).
    SectorIndexes(Vec<crate::sector_index::SectorIndexCommitUnit>),
    /// The industry index poll's health after a sweep.
    SectorIndexesView(crate::sector_index::SectorIndexView),
    /// Intraday investor rows to commit (`crate::investor_intraday`, the KR poll beside the index one).
    InvestorIntraday(Vec<crate::investor_intraday::InvestorCommitUnit>),
    /// The intraday investor poll's health after a sweep.
    InvestorIntradayView(crate::investor_intraday::InvestorIntradayView),
}

/// Runs the tape of `session` until `shutdown` turns true: a cycle at once,
/// then one [`POLL_OFFSET`] after every minute boundary between the first
/// minute of [`extended_hours`] and [`AFTER_CLOSE_NS`] after its end, over the
/// targets `plan` holds at the cycle's start; the extended phases' counts are
/// logged when it ends.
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
    let (start_ns, end_ns) = extended_hours(tape.session());
    let (rows_tx, mut rows_rx) = mpsc::channel::<TapeBatch>(64);
    let mut first = true;
    let outcome = run_cycles(
        &mut api,
        &mut tape,
        &plan,
        &events,
        &mut shutdown,
        (start_ns, end_ns),
        &rows_tx,
        &mut rows_rx,
        &mut first,
    )
    .await;
    let view = tape.view();
    tracing::info!(
        market = tape.session().market().code(),
        date = %tape.session().date_iso(),
        bars = view.bars,
        ext_bars = view.ext_bars,
        ext_calls = view.ext_calls,
        ext_capped_cycles = view.ext_capped_cycles,
        ext_empty_answers = view.ext_empty_answers,
        "REST tape ended"
    );
    outcome
}

/// [`run`]'s minute loop.
#[allow(clippy::too_many_arguments)]
async fn run_cycles<A: QuoteApi + Send>(
    api: &mut A,
    tape: &mut Tape,
    plan: &watch::Receiver<Vec<TapeTarget>>,
    events: &mpsc::Sender<TapeEvent>,
    shutdown: &mut watch::Receiver<bool>,
    (start_ns, end_ns): (i64, i64),
    rows_tx: &mpsc::Sender<TapeBatch>,
    rows_rx: &mut mpsc::Receiver<TapeBatch>,
    first: &mut bool,
) -> Result<(), StreamError> {
    loop {
        let now = crate::wall_clock_ns()?;
        let wake_ns = if *first {
            now
        } else {
            now - now.rem_euclid(MINUTE_NS)
                + MINUTE_NS
                + i64::try_from(POLL_OFFSET.as_nanos()).unwrap_or(0)
        };
        *first = false;
        if wake_ns > end_ns + AFTER_CLOSE_NS {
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
        if now < start_ns + MINUTE_NS {
            continue;
        }
        let targets = plan.borrow().clone();
        let boundary = (now - now.rem_euclid(MINUTE_NS)).rem_euclid(15 * MINUTE_NS) == 0;
        let deadline = tokio::time::Instant::now() + CYCLE_BUDGET;
        {
            let cycle = tape.cycle(api, &targets, boundary, deadline, rows_tx);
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
            .send(TapeEvent::View(Box::new(tape.view().clone())))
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
