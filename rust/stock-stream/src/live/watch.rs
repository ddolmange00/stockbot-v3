//! The live watch: the instruments on the desk, fetched when opened and
//! followed while they are watched.
//!
//! ```text
//!  ui_demand.v1 (desk) ──read every 0.5 s──▶ LiveWatch ──▶ live_view.v2.sqlite ──▶ desk /ws/v1
//!  collector socket (ON_DEMAND_UI slot) ──prints/books──┘   ▲
//!                                          KIS REST (own pacer, default 3 calls/s)
//! ```
//!
//! # What one watched instrument costs
//!
//! Opening it: one book call first (the price on screen within a call's
//! latency), then the newest minute page of every venue, then the cached
//! trade dates paged back ([`BACKFILL_PAGES_PER_TICK`] pages a tick, behind
//! every live poll): KR ≈ 8 calls a date (`J` 09:00–15:30 in 4, `UN`
//! 15:31–20:00 and 08:00–08:49 in 4), US ≈ 12 (`NAS` 04:00–20:00 in 8, the
//! day market in 4). Following it: the active venue's newest page every
//! [`LATEST_EVERY_NS`] (2 s — the forming minute and the last print) and its
//! book every [`BOOK_EVERY_NS`] (5 s): ≈ 0.7 calls/s. With a websocket slot
//! the book and the print come from the socket and the page slows to
//! [`LATEST_EVERY_WS_NS`]; outside every session both slow to a minute.
//! [`CALLS_PER_TICK`] calls a tick at most, paced by the client's own rate.
//!
//! # The active venue
//!
//! The clock's session picks it ([`crate::live::session`]): KR `J` in the
//! regular session, `UN` outside it; US the listing exchange from 04:00 to
//! 20:00 ET, the day-market exchange from 20:00 to 04:00. When the session
//! changes the previous venue keeps being polled for [`TAIL_NS`], so the
//! closing minute it prints after the boundary is not lost.
//!
//! # Held lots outside the regular session
//!
//! The account's holdings are valued on the desk at a mark the surface picks
//! (`stock-host` `surface_http::runtime::display`), and a US lot nobody has
//! opened has no live quote here — its mark is the broker's 현재가 on the
//! balance row, which stays at the 20:00 ET last through the KIS day market
//! (measured 2026-10-28 07:2x–10:14 KST: all 26 held US rows unchanged). So
//! the watch also follows the **price** of each US lot the runtime's demand
//! holds (`hot_demand.v1` `OPEN_POSITION`, handed in by the collector as
//! [`LiveInput::HeldUs`]) while the US clock is in [`FOLLOW_SESSIONS`]: one
//! `HHDFS76200100` call on the session's exchange (`BAQ`/`BAY`/`BAA` in the
//! day market, the listing's in the pre-market) every [`FOLLOW_EVERY_NS`] —
//! no minutes, no backfill, no book (the order door's best quote never reads
//! a day-market book: only `price`, `prev_close` and the venue's stated time
//! are written). Not in the regular session or the after-market: the broker's
//! row moves then (it carried the after-hours last on 10-28). A lot the desk
//! watches is the watched instrument's (one writer per quote row). Its calls
//! rank behind every call of a watched instrument, history pages included:
//! 26 lots ≈ 1.3 calls/s of the client's pace. Its watch row carries its
//! standing (`FAILING` on failed calls, as below); a failed call leaves the
//! last quote as it was — it ages, nothing is invented. **Display only**: the
//! runner reads neither this file nor these prices (its extended-session
//! guard reads the held lane's lake minutes, `crate::held_lane`).
//!
//! # Failure
//!
//! A failed call is the instrument's: its state turns `FAILING` with the
//! reason, and the next call waits `2^n` seconds (at most 30). Nothing here
//! stops the collector — the watch is display, and a cache that cannot be
//! written is reported in the collector's health, not raised.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use chrono::{Days, NaiveDate};
use serde::Serialize;
use stock_data::calendar::session::{local_datetime, local_minute, market_tz};
use stock_data::calendar::{MarketCalendar, SessionHours, TradingDaySet, UsRuleCalendar};
use stock_domain::market::MarketId;
use tokio::sync::{mpsc, watch};

use crate::error::StreamError;
use crate::hot::UsVenue;
use crate::live::demand::{UiDemandKind, UiWatch, read_watches, ui_demand_current_path};
use crate::live::fetch::{
    LiveBar, MinuteRow, PAGE_ROWS, QuoteFacts, bars_from_rows_with_hours, kr_anchor_before,
    kr_book, kr_book_facts, kr_chart_facts, kr_day_page, kr_latest, kr_rows, local_hms, us_book,
    us_book_facts, us_cursor_before, us_page, us_rows,
};
use crate::live::session::{
    DisplaySession, US_DAY_OPEN, kr_division, session_of_minute_with_hours, us_exchange,
};
use crate::live::store::{LiveQuote, LiveStore, QuoteSource, Tier, WatchRow, WatchState};
use crate::tape::QuoteApi;

/// The loop's period.
pub const LIVE_TICK: Duration = Duration::from_millis(250);
/// How often the desk's document is read.
pub const DEMAND_READ_EVERY_NS: i64 = 500_000_000;
/// Calls one tick may make.
pub const CALLS_PER_TICK: usize = 2;
/// Backfill pages one tick may make (inside [`CALLS_PER_TICK`]).
pub const BACKFILL_PAGES_PER_TICK: usize = 1;
/// The active venue's newest page, REST tier.
pub const LATEST_EVERY_NS: i64 = 2 * SECOND_NS;
/// The same with a websocket slot (prints come from the socket).
pub const LATEST_EVERY_WS_NS: i64 = 10 * SECOND_NS;
/// The book, REST tier.
pub const BOOK_EVERY_NS: i64 = 5 * SECOND_NS;
/// Both, outside every session.
pub const CLOSED_EVERY_NS: i64 = 60 * SECOND_NS;
/// How long the previous venue is still polled after a session change.
pub const TAIL_NS: i64 = 3 * 60 * SECOND_NS;
/// Its period.
pub const TAIL_EVERY_NS: i64 = 15 * SECOND_NS;
/// The longest wait after failures.
pub const RETRY_MAX_NS: i64 = 30 * SECOND_NS;
/// A socket print older than this no longer makes the tier `WS`.
pub const WS_FRESH_NS: i64 = 10 * SECOND_NS;
/// Pages one domestic segment may take (a full day of `J` is 4).
pub const KR_MAX_PAGES: usize = 6;
/// Pages one overseas venue may take per cached date.
pub const US_MAX_PAGES_PER_DAY: usize = 10;
/// Default calls per second of the watch's own client.
pub const DEFAULT_LIVE_RATE_PER_SEC: u32 = 3;
/// How often the watch logs its counters.
pub const REPORT_EVERY_NS: i64 = 60 * SECOND_NS;
/// How often a followed lot's price is asked (module doc, "Held lots"): below the marks'
/// 30 s quote tolerance, so a lot asked on time is never stale between two answers.
pub const FOLLOW_EVERY_NS: i64 = 20 * SECOND_NS;
/// How often a lot the session's exchange answered empty for (it does not carry the ticker) is
/// asked again.
pub const FOLLOW_NOT_CARRIED_EVERY_NS: i64 = 5 * 60 * SECOND_NS;
/// The US sessions a held lot's price is followed in.
pub const FOLLOW_SESSIONS: [DisplaySession; 2] = [DisplaySession::Day, DisplaySession::Pre];

const SECOND_NS: i64 = 1_000_000_000;
const MINUTE_NS: i64 = 60 * SECOND_NS;

// ── calendars ────────────────────────────────────────────────────────────────

/// The calendars the watch asks "is this a trading day, does it close early".
/// Without one the clock alone decides (weekdays trade, no early close).
#[derive(Clone, Debug, Default)]
pub struct LiveCalendars {
    /// KR sessions (the runtime's injected table).
    pub kr: Option<TradingDaySet>,
    /// US rules.
    pub us: Option<UsRuleCalendar>,
}

impl LiveCalendars {
    /// Dated boundaries from the injected calendar; unknown covered dates stay unknown.
    /// A watch without a calendar retains its existing display-only standard schedule.
    pub fn hours(&self, market: MarketId, date: NaiveDate) -> Option<SessionHours> {
        let calendar: Option<&dyn MarketCalendar> = match market {
            MarketId::Kr => self
                .kr
                .as_ref()
                .map(|calendar| calendar as &dyn MarketCalendar),
            MarketId::Us => self
                .us
                .as_ref()
                .map(|calendar| calendar as &dyn MarketCalendar),
        };
        match calendar {
            Some(calendar) if calendar.is_open_day(date) == Some(true) => {
                calendar.session_hours(date).ok()
            }
            Some(_) => None,
            None => Some(SessionHours::standard(market, false)),
        }
    }
    /// `Some(Some(early))` trading, `Some(None)` closed, `None` unknown.
    fn verdict(&self, market: MarketId, date: NaiveDate) -> Option<Option<bool>> {
        let calendar: &dyn stock_data::calendar::MarketCalendar = match market {
            MarketId::Kr => self.kr.as_ref()?,
            MarketId::Us => self.us.as_ref()?,
        };
        crate::schedule::verdict(calendar, date).ok().flatten()
    }

    fn is_trading(&self, market: MarketId, date: NaiveDate) -> bool {
        match self.verdict(market, date) {
            Some(open) => open.is_some(),
            None => {
                use chrono::Datelike;
                date.weekday().number_from_monday() <= 5
            }
        }
    }

    /// Whether the US regular session of `date` closes at 13:00.
    pub fn early_close(&self, market: MarketId, date: NaiveDate) -> bool {
        market == MarketId::Us && matches!(self.verdict(market, date), Some(Some(true)))
    }

    /// Up to `n` trading days before `date`, newest first (14 days looked at).
    pub fn previous_days(&self, market: MarketId, date: NaiveDate, n: usize) -> Vec<NaiveDate> {
        let mut out = Vec::new();
        for back in 1..=14_u64 {
            if out.len() >= n {
                break;
            }
            let Some(day) = date.checked_sub_days(Days::new(back)) else {
                break;
            };
            if self.is_trading(market, day) {
                out.push(day);
            }
        }
        out
    }

    /// The session the clock is in for `market` at `now_ns`, and the trade
    /// date it belongs to (a US day-market minute belongs to the next day).
    pub fn clock(&self, market: MarketId, now_ns: i64) -> (Option<DisplaySession>, NaiveDate) {
        let local = local_datetime(now_ns, market_tz(market));
        let minute = local_minute(now_ns, market_tz(market));
        let mut trade_date = local.date_naive();
        if market == MarketId::Us && minute >= US_DAY_OPEN {
            trade_date = trade_date
                .checked_add_days(Days::new(1))
                .unwrap_or(trade_date);
        }
        if !self.is_trading(market, trade_date) {
            return (None, trade_date);
        }
        (
            self.hours(market, trade_date)
                .and_then(|hours| session_of_minute_with_hours(market, minute, hours)),
            trade_date,
        )
    }
}

// ── one instrument ───────────────────────────────────────────────────────────

/// One page still to fetch for a cached date.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PageJob {
    /// A domestic page of `date` at or before `anchor`, down to `stop`.
    Kr {
        date: NaiveDate,
        anchor: String,
        stop: String,
        pages: usize,
    },
    /// An overseas page before `keyb`.
    Us { keyb: String },
}

/// One venue of an instrument: where its sessions' minutes are read.
#[derive(Clone, Debug)]
struct Feed {
    /// `J`, `UN`, `NAS`, `BAQ`, …
    venue: String,
    /// The sessions it feeds.
    keep: &'static [DisplaySession],
    /// Trade dates cached from their start, newest first (set by the first
    /// newest page).
    wanted: Vec<NaiveDate>,
    /// Pages still to fetch.
    jobs: VecDeque<PageJob>,
    /// The first newest page has been read.
    started: bool,
    /// US: pages taken walking back, and the distinct trade dates met.
    us_pages: usize,
    us_dates: BTreeSet<NaiveDate>,
    /// Next newest-page poll; `i64::MAX` = not scheduled.
    next_latest_ns: i64,
    /// Polled as the previous venue until then.
    tail_until_ns: i64,
    /// The newest row of the last newest page (gap repair).
    last_page_newest_ns: Option<i64>,
}

impl Feed {
    fn new(venue: &str, keep: &'static [DisplaySession]) -> Feed {
        Feed {
            venue: venue.to_string(),
            keep,
            wanted: Vec::new(),
            jobs: VecDeque::new(),
            started: false,
            us_pages: 0,
            us_dates: BTreeSet::new(),
            next_latest_ns: 0,
            tail_until_ns: 0,
            last_page_newest_ns: None,
        }
    }
}

const KR_J_KEEP: &[DisplaySession] = &[DisplaySession::Regular];
const KR_UN_KEEP: &[DisplaySession] = &[DisplaySession::Pre, DisplaySession::After];
const US_LISTING_KEEP: &[DisplaySession] = &[
    DisplaySession::Pre,
    DisplaySession::Regular,
    DisplaySession::After,
];
const US_DAY_KEEP: &[DisplaySession] = &[DisplaySession::Day];

/// A domestic venue's paging segments `(first anchor, stop label)`.
fn kr_segments(venue: &str) -> &'static [(&'static str, &'static str)] {
    if venue == kr_division(DisplaySession::Regular) {
        &[("153000", "090000")]
    } else {
        &[("200000", "153100"), ("084900", "080000")]
    }
}

#[derive(Clone, Debug)]
struct Watched {
    market: MarketId,
    symbol: String,
    days: u8,
    since_ns: i64,
    /// The US listing venue; `None` until found (KR: unused).
    us_venue: Option<UsVenue>,
    /// US venues still to try when none is known.
    probe: VecDeque<UsVenue>,
    feeds: Vec<Feed>,
    /// Index of the feed of the clock's session.
    active: Option<usize>,
    session: Option<DisplaySession>,
    next_book_ns: i64,
    ws_held: bool,
    ws_last_print_ns: Option<i64>,
    quote: Option<LiveQuote>,
    /// Bars written, for "did it change".
    held: BTreeMap<i64, LiveBar>,
    first_quote_ns: Option<i64>,
    failures: u32,
    retry_at_ns: i64,
    last_ok_ns: Option<i64>,
    detail: Option<String>,
    calls: u64,
    written: Option<WatchRow>,
}

impl Watched {
    fn new(watch: &UiWatch, us_venues: &BTreeMap<String, UsVenue>, now_ns: i64) -> Watched {
        let us_venue = match watch.market {
            MarketId::Kr => None,
            MarketId::Us => watch
                .us_venue
                .or_else(|| us_venues.get(&watch.symbol).copied()),
        };
        let mut watched = Watched {
            market: watch.market,
            symbol: watch.symbol.clone(),
            days: watch.days,
            since_ns: now_ns,
            us_venue,
            probe: VecDeque::new(),
            feeds: Vec::new(),
            active: None,
            session: None,
            next_book_ns: 0,
            ws_held: false,
            ws_last_print_ns: None,
            quote: None,
            held: BTreeMap::new(),
            first_quote_ns: None,
            failures: 0,
            retry_at_ns: 0,
            last_ok_ns: None,
            detail: None,
            calls: 0,
            written: None,
        };
        match watch.market {
            MarketId::Kr => {
                watched.feeds = vec![
                    Feed::new(kr_division(DisplaySession::Regular), KR_J_KEEP),
                    Feed::new(kr_division(DisplaySession::After), KR_UN_KEEP),
                ];
            }
            MarketId::Us => match us_venue {
                Some(venue) => watched.set_us_venue(venue),
                None => {
                    watched.probe = VecDeque::from([UsVenue::Nas, UsVenue::Nys, UsVenue::Ams]);
                }
            },
        }
        watched
    }

    fn set_us_venue(&mut self, venue: UsVenue) {
        self.us_venue = Some(venue);
        self.feeds = vec![
            Feed::new(us_exchange(venue, DisplaySession::Regular), US_LISTING_KEEP),
            Feed::new(us_exchange(venue, DisplaySession::Day), US_DAY_KEEP),
        ];
    }

    fn feed_of(&self, session: Option<DisplaySession>) -> Option<usize> {
        let wants = |feed: &Feed| match session {
            Some(session) => feed.keep.contains(&session),
            // No session: the venue that printed last — KR `UN` (to 20:00),
            // US the listing (to 20:00 ET).
            None => feed.keep.contains(&DisplaySession::After),
        };
        self.feeds.iter().position(wants)
    }

    fn tier(&self, now_ns: i64) -> Tier {
        if self.ws_held
            && self
                .ws_last_print_ns
                .is_some_and(|at| now_ns - at <= WS_FRESH_NS)
        {
            Tier::Ws
        } else if self.quote.is_some() {
            Tier::Rest
        } else {
            Tier::None
        }
    }

    fn state(&self, now_ns: i64) -> WatchState {
        call_state(
            self.detail.is_some(),
            self.last_ok_ns,
            self.failures,
            self.quote.is_some(),
            now_ns,
        )
    }

    fn cached_dates(&self) -> Vec<String> {
        let mut dates: BTreeSet<NaiveDate> = BTreeSet::new();
        let started: Vec<&Feed> = self.feeds.iter().filter(|feed| feed.started).collect();
        if started.is_empty() {
            return Vec::new();
        }
        for feed in &started {
            dates.extend(feed.wanted.iter().copied());
        }
        // A date is cached once no feed still has pages to fetch.
        if started.iter().any(|feed| !feed.jobs.is_empty()) || started.len() < self.feeds.len() {
            return Vec::new();
        }
        dates
            .into_iter()
            .rev()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .collect()
    }

    fn row(&self, now_ns: i64) -> WatchRow {
        WatchRow {
            market: self.market,
            symbol: self.symbol.clone(),
            state: self.state(now_ns),
            tier: self.tier(now_ns),
            session: self.session,
            venue: self.active.map(|i| self.feeds[i].venue.clone()),
            detail: self.detail.clone(),
            watched_since_ns: self.since_ns,
            first_quote_ns: self.first_quote_ns,
            cached_dates: self.cached_dates(),
            calls: self.calls,
            updated_at_ns: now_ns,
        }
    }

    /// The watch row, when something a reader shows changed.
    fn changed_row(&mut self, now_ns: i64) -> Option<WatchRow> {
        let row = self.row(now_ns);
        changed(&mut self.written, row)
    }

    /// The bars of `bars` that differ from what was written.
    fn changed_bars(&mut self, bars: Vec<LiveBar>) -> Vec<LiveBar> {
        let mut out = Vec::new();
        for bar in bars {
            let same = self.held.get(&bar.ts_ns).is_some_and(|held| {
                LiveBar {
                    received_ns: bar.received_ns,
                    ..held.clone()
                } == bar
            });
            if !same {
                self.held.insert(bar.ts_ns, bar.clone());
                out.push(bar);
            }
        }
        out
    }

    fn quote_mut(&mut self, venue: &str, session: Option<DisplaySession>) -> &mut LiveQuote {
        let scale = match self.market {
            MarketId::Kr => crate::live::fetch::KR_SCALE,
            MarketId::Us => crate::live::fetch::US_SCALE,
        };
        let quote = self.quote.get_or_insert_with(|| LiveQuote {
            market: self.market,
            symbol: self.symbol.clone(),
            session,
            venue: venue.to_string(),
            source: QuoteSource::KisRest,
            price_scale: scale,
            facts: QuoteFacts::default(),
            price_received_ns: None,
            book_received_ns: None,
        });
        quote.session = session;
        quote.venue = venue.to_string();
        quote
    }

    /// A price the venue stated at `received_ns`.
    fn take_price(
        &mut self,
        venue: &str,
        facts: &QuoteFacts,
        received_ns: i64,
        source: QuoteSource,
    ) -> bool {
        if facts.price.is_none() {
            return false;
        }
        let session = self.session;
        let quote = self.quote_mut(venue, session);
        if quote
            .price_received_ns
            .is_some_and(|held| held > received_ns)
        {
            return false;
        }
        let before = quote.clone();
        quote.source = source;
        quote.facts.price = facts.price;
        if facts.prev_close.is_some() {
            quote.facts.prev_close = facts.prev_close;
        }
        if facts.day_volume.is_some() {
            quote.facts.day_volume = facts.day_volume;
        }
        quote.price_received_ns = Some(received_ns);
        if self.first_quote_ns.is_none() {
            self.first_quote_ns = Some(received_ns);
        }
        self.quote.as_ref() != Some(&before)
    }

    /// A book the venue stated at `received_ns` (its price too, when stated).
    fn take_book(&mut self, venue: &str, facts: &QuoteFacts, received_ns: i64) -> bool {
        let session = self.session;
        let quote = self.quote_mut(venue, session);
        let before = quote.clone();
        let f = &mut quote.facts;
        f.bid = facts.bid;
        f.ask = facts.ask;
        f.bid_size = facts.bid_size;
        f.ask_size = facts.ask_size;
        f.quoted_at_ns = facts.quoted_at_ns;
        f.levels.clone_from(&facts.levels);
        f.total_bid_size = facts.total_bid_size;
        f.total_ask_size = facts.total_ask_size;
        f.day_open = facts.day_open.or(f.day_open);
        f.day_high = facts.day_high.or(f.day_high);
        f.day_low = facts.day_low.or(f.day_low);
        if facts.prev_close.is_some() {
            f.prev_close = facts.prev_close;
        }
        quote.book_received_ns = Some(received_ns);
        let newer_price = quote
            .price_received_ns
            .is_none_or(|held| held <= received_ns);
        if newer_price && facts.price.is_some() {
            quote.facts.price = facts.price;
            quote.price_received_ns = Some(received_ns);
            quote.source = QuoteSource::KisRest;
            if self.first_quote_ns.is_none() {
                self.first_quote_ns = Some(received_ns);
            }
        }
        self.quote.as_ref() != Some(&before)
    }

    fn fail(&mut self, now_ns: i64, error: &StreamError) {
        self.failures = self.failures.saturating_add(1);
        self.retry_at_ns = now_ns + retry_wait_ns(self.failures);
        self.detail = Some(error.to_string());
        tracing::warn!(
            market = self.market.code(),
            symbol = %self.symbol,
            failures = self.failures,
            error = %error,
            "live view call failed"
        );
    }

    fn succeed(&mut self, now_ns: i64) {
        self.failures = 0;
        self.retry_at_ns = 0;
        self.last_ok_ns = Some(now_ns);
        self.detail = None;
    }
}

/// Where an instrument stands from its calls (both tiers): `FAILING` once its last calls failed
/// for longer than [`RETRY_MAX_NS`] or three times running, `STARTING` until a price arrived.
fn call_state(
    failing: bool,
    last_ok_ns: Option<i64>,
    failures: u32,
    quoted: bool,
    now_ns: i64,
) -> WatchState {
    if failing && last_ok_ns.is_none_or(|ok| now_ns - ok > RETRY_MAX_NS || failures >= 3) {
        WatchState::Failing
    } else if !quoted {
        WatchState::Starting
    } else {
        WatchState::Live
    }
}

/// The wait after the `failures`th failure in a row: `2^n` seconds, at most [`RETRY_MAX_NS`].
fn retry_wait_ns(failures: u32) -> i64 {
    (SECOND_NS << failures.min(5)).min(RETRY_MAX_NS)
}

/// `row`, when something a reader shows differs from what `written` holds (then held).
fn changed(written: &mut Option<WatchRow>, row: WatchRow) -> Option<WatchRow> {
    let same = written.as_ref().is_some_and(|held| {
        held.state == row.state
            && held.tier == row.tier
            && held.session == row.session
            && held.venue == row.venue
            && held.detail == row.detail
            && held.first_quote_ns == row.first_quote_ns
            && held.cached_dates == row.cached_dates
    });
    if same {
        return None;
    }
    *written = Some(row.clone());
    Some(row)
}

// ── a held lot, price only ───────────────────────────────────────────────────

/// A US lot the runtime holds, its price followed in [`FOLLOW_SESSIONS`] (module doc, "Held
/// lots").
#[derive(Clone, Debug)]
struct Followed {
    symbol: String,
    /// The listing venue; the day market's exchange is its `day_code`.
    venue: UsVenue,
    /// The session it is followed in now; `None` = not followed now (another session, or the
    /// desk watches it).
    session: Option<DisplaySession>,
    /// When this stretch of following began.
    since_ns: i64,
    next_ns: i64,
    quote: Option<LiveQuote>,
    first_quote_ns: Option<i64>,
    failures: u32,
    retry_at_ns: i64,
    last_ok_ns: Option<i64>,
    /// Why the last calls failed.
    detail: Option<String>,
    /// An answer that is no failure and gave no price (the exchange does not carry the ticker).
    note: Option<String>,
    calls: u64,
    written: Option<WatchRow>,
}

impl Followed {
    fn new(symbol: String, venue: UsVenue) -> Followed {
        Followed {
            symbol,
            venue,
            session: None,
            since_ns: 0,
            next_ns: 0,
            quote: None,
            first_quote_ns: None,
            failures: 0,
            retry_at_ns: 0,
            last_ok_ns: None,
            detail: None,
            note: None,
            calls: 0,
            written: None,
        }
    }

    /// The exchange asked in the session followed now.
    fn exchange(&self) -> Option<&'static str> {
        self.session.map(|session| us_exchange(self.venue, session))
    }

    fn row(&self, now_ns: i64) -> WatchRow {
        let followed = self.session.is_some();
        WatchRow {
            market: MarketId::Us,
            symbol: self.symbol.clone(),
            state: if followed {
                call_state(
                    self.detail.is_some(),
                    self.last_ok_ns,
                    self.failures,
                    self.quote.is_some(),
                    now_ns,
                )
            } else {
                WatchState::Idle
            },
            tier: if followed && self.quote.is_some() {
                Tier::Rest
            } else {
                Tier::None
            },
            session: self.session,
            venue: self.exchange().map(str::to_string),
            detail: self.detail.clone().or_else(|| self.note.clone()),
            watched_since_ns: self.since_ns,
            first_quote_ns: self.first_quote_ns,
            // No minutes are cached for a followed lot.
            cached_dates: Vec::new(),
            calls: self.calls,
            updated_at_ns: now_ns,
        }
    }

    fn changed_row(&mut self, now_ns: i64) -> Option<WatchRow> {
        let row = self.row(now_ns);
        changed(&mut self.written, row)
    }

    /// The last price `exchange` stated at `received_ns` in `session`, as a price-only quote (no
    /// book). Whether the quote changed — its receipt does on every answer, which is what keeps
    /// the mark fresh.
    fn take_price(
        &mut self,
        exchange: &str,
        session: DisplaySession,
        facts: &QuoteFacts,
        received_ns: i64,
    ) -> bool {
        let Some(price) = facts.price else {
            return false;
        };
        if self
            .quote
            .as_ref()
            .and_then(|q| q.price_received_ns)
            .is_some_and(|held| held > received_ns)
        {
            return false;
        }
        let next = LiveQuote {
            market: MarketId::Us,
            symbol: self.symbol.clone(),
            session: Some(session),
            venue: exchange.to_string(),
            source: QuoteSource::KisRest,
            price_scale: crate::live::fetch::US_SCALE,
            facts: QuoteFacts {
                price: Some(price),
                prev_close: facts.prev_close,
                quoted_at_ns: facts.quoted_at_ns,
                ..QuoteFacts::default()
            },
            price_received_ns: Some(received_ns),
            book_received_ns: None,
        };
        self.first_quote_ns.get_or_insert(received_ns);
        let changed = self.quote.as_ref() != Some(&next);
        self.quote = Some(next);
        changed
    }

    fn fail(&mut self, now_ns: i64, error: &StreamError) {
        self.failures = self.failures.saturating_add(1);
        self.retry_at_ns = now_ns + retry_wait_ns(self.failures);
        self.detail = Some(error.to_string());
        tracing::warn!(
            symbol = %self.symbol,
            failures = self.failures,
            error = %error,
            "live view: held lot price call failed"
        );
    }

    fn succeed(&mut self, now_ns: i64) {
        self.failures = 0;
        self.retry_at_ns = 0;
        self.last_ok_ns = Some(now_ns);
        self.detail = None;
        self.note = None;
    }
}

// ── actions ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Action {
    /// US: ask the next exchange whether it lists the ticker.
    Probe,
    /// The active venue's book.
    Book,
    /// A venue's newest page.
    Latest(usize),
    /// A backfill page of a venue.
    Page(usize),
    /// A held lot's price (its index in the followed lots, not the watched instruments).
    Follow(usize),
}

impl Action {
    const fn priority(self) -> u8 {
        match self {
            Action::Probe => 0,
            Action::Book | Action::Latest(_) => 1,
            Action::Page(_) => 3,
            // Behind every call of an instrument the desk watches (module doc, "Held lots").
            Action::Follow(_) => 4,
        }
    }
}

// ── the watch ────────────────────────────────────────────────────────────────

/// What the collector's snapshot says about the watch — slow-changing facts
/// only, so the snapshot is not reprinted every poll.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LiveView {
    /// Instruments followed.
    pub watching: Vec<LiveViewLine>,
    /// The US lots whose price is followed (module doc, "Held lots"): `IDLE` outside
    /// [`FOLLOW_SESSIONS`] and while the desk watches the lot.
    pub following: Vec<LiveViewLine>,
    /// Held US lots without a listing venue — not followed.
    pub following_unsupported: usize,
    /// The cache could not be written, or the desk's document not read.
    pub fault: Option<String>,
}

/// One followed instrument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveViewLine {
    /// Market.
    pub market: MarketId,
    /// Symbol.
    pub symbol: String,
    /// Standing.
    pub state: WatchState,
    /// Tier.
    pub tier: Tier,
}

/// Input from the collector's socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveInput {
    /// The UI instruments of `market` the socket now carries.
    WsHeld {
        /// Market.
        market: MarketId,
        /// Tickers held.
        symbols: Vec<String>,
    },
    /// A print.
    Print {
        /// Market.
        market: MarketId,
        /// Ticker.
        symbol: String,
        /// Price, raw.
        price: i64,
        /// Its scale.
        price_scale: u8,
        /// The print's time.
        occurred_at_ns: i64,
        /// When the frame arrived.
        received_ns: i64,
    },
    /// A book (the socket's ladder, at the market's quote scale): the top,
    /// the levels and the stated totals in `facts`; no price.
    Book {
        /// Market.
        market: MarketId,
        /// Ticker.
        symbol: String,
        /// The book (boxed: the ladder is the large variant).
        facts: Box<QuoteFacts>,
        /// When the frame arrived.
        received_ns: i64,
    },
    /// The US lots the runtime's demand holds (`hot_demand.v1` `OPEN_POSITION`,
    /// `crate::held_lane::held_targets_of`), the whole list each time: their price is followed
    /// in [`FOLLOW_SESSIONS`].
    HeldUs {
        /// `(ticker, listing venue)`.
        lots: Vec<(String, UsVenue)>,
        /// Held US ids without a listing venue (not followed).
        unsupported: usize,
    },
}

/// Configuration of the watch.
#[derive(Clone, Debug)]
pub struct LiveConfig {
    /// Where `ui_demand.v1.json` is read and `live_view.v2.sqlite` written.
    pub state_dir: PathBuf,
    /// Markets followed.
    pub markets: Vec<MarketId>,
    /// Known US listing venues.
    pub us_venues: BTreeMap<String, UsVenue>,
    /// Calendars.
    pub calendars: LiveCalendars,
}

/// The watch (module doc).
pub struct LiveWatch {
    config: LiveConfig,
    store: LiveStore,
    watched: Vec<Watched>,
    demand_read_at_ns: i64,
    demand_mtime: Option<std::time::SystemTime>,
    demand: Vec<UiWatch>,
    /// The held US lots whose price is followed (module doc, "Held lots").
    followed: Vec<Followed>,
    follow_unsupported: usize,
    fault: Option<String>,
    calls: u64,
    report_at_ns: i64,
}

impl std::fmt::Debug for LiveWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveWatch")
            .field("watched", &self.watched.len())
            .field("calls", &self.calls)
            .finish_non_exhaustive()
    }
}

impl LiveWatch {
    /// Opens the cache (marking every row a previous run left live as idle,
    /// and pruning).
    ///
    /// # Errors
    ///
    /// The cache cannot be opened.
    pub fn open(config: LiveConfig, now_ns: i64) -> Result<LiveWatch, StreamError> {
        let mut store = LiveStore::open(&config.state_dir)?;
        store.idle_all(now_ns)?;
        store.prune(now_ns, true)?;
        Ok(LiveWatch {
            config,
            store,
            watched: Vec::new(),
            demand_read_at_ns: i64::MIN,
            demand_mtime: None,
            demand: Vec::new(),
            followed: Vec::new(),
            follow_unsupported: 0,
            fault: None,
            calls: 0,
            report_at_ns: now_ns + REPORT_EVERY_NS,
        })
    }

    /// REST calls made.
    pub const fn calls(&self) -> u64 {
        self.calls
    }

    /// The snapshot's view.
    pub fn view(&self, now_ns: i64) -> LiveView {
        LiveView {
            watching: self
                .watched
                .iter()
                .map(|w| LiveViewLine {
                    market: w.market,
                    symbol: w.symbol.clone(),
                    state: w.state(now_ns),
                    tier: w.tier(now_ns),
                })
                .collect(),
            following: self
                .followed
                .iter()
                .map(|f| {
                    let row = f.row(now_ns);
                    LiveViewLine {
                        market: MarketId::Us,
                        symbol: f.symbol.clone(),
                        state: row.state,
                        tier: row.tier,
                    }
                })
                .collect(),
            following_unsupported: self.follow_unsupported,
            fault: self.fault.clone(),
        }
    }

    /// Follows exactly the held US lots `lots` from now ([`LiveInput::HeldUs`]): a lot no longer
    /// held stops, and its row goes `IDLE` (pruned with the idle rows) unless the desk watches it.
    pub fn set_followed(&mut self, lots: Vec<(String, UsVenue)>, unsupported: usize, now_ns: i64) {
        self.follow_unsupported = unsupported;
        if !self.config.markets.contains(&MarketId::Us) {
            return;
        }
        let mut dropped: Vec<Followed> = Vec::new();
        self.followed.retain(|f| {
            let keep = lots.iter().any(|(symbol, _)| *symbol == f.symbol);
            if !keep {
                dropped.push(f.clone());
            }
            keep
        });
        for mut gone in dropped {
            if gone.session.take().is_some() {
                let row = gone.row(now_ns);
                self.write(Some(&row), None, &[]);
            }
        }
        for (symbol, venue) in lots {
            match self.followed.iter_mut().find(|f| f.symbol == symbol) {
                // A venue that changed asks the new exchange next.
                Some(held) if held.venue != venue => {
                    held.venue = venue;
                    held.next_ns = now_ns;
                }
                Some(_) => {}
                None => self.followed.push(Followed::new(symbol, venue)),
            }
        }
    }

    /// Reads the desk's document when it is due and changed.
    pub fn read_demand(&mut self, now_ns: i64) {
        if now_ns.saturating_sub(self.demand_read_at_ns) < DEMAND_READ_EVERY_NS {
            return;
        }
        self.demand_read_at_ns = now_ns;
        let path = ui_demand_current_path(&self.config.state_dir);
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        // Re-read on a change, and at least every few seconds for the leases.
        if mtime.is_some() && mtime == self.demand_mtime && !self.demand.is_empty() {
            self.set_demand(self.demand.clone(), now_ns);
            return;
        }
        self.demand_mtime = mtime;
        // The live view follows what the desk opened (`WATCH`); a listed or searched name's
        // minutes come from the REST tape (`ui_demand.v2`, decision ⑩).
        let watches = match read_watches(&self.config.state_dir, now_ns) {
            Ok(Some((live, refused))) => {
                for reason in refused {
                    tracing::warn!(reason = %reason, "ui demand entry refused");
                }
                live.into_iter()
                    .filter(|watch| watch.kind == UiDemandKind::Watch)
                    .collect()
            }
            Ok(None) => Vec::new(),
            Err(error) => {
                self.fault = Some(format!("ui demand: {error}"));
                return;
            }
        };
        self.demand = watches.clone();
        self.set_demand(watches, now_ns);
    }

    /// Follows exactly `watches` (of the configured markets) from now.
    pub fn set_demand(&mut self, watches: Vec<UiWatch>, now_ns: i64) {
        let watches: Vec<UiWatch> = watches
            .into_iter()
            .filter(|w| self.config.markets.contains(&w.market))
            .collect();
        // Leases that ran out since the document was read.
        let mut dropped: Vec<Watched> = Vec::new();
        self.watched.retain(|w| {
            let keep = watches
                .iter()
                .any(|d| d.market == w.market && d.symbol == w.symbol);
            if !keep {
                dropped.push(w.clone());
            }
            keep
        });
        for gone in dropped {
            let mut row = gone.row(now_ns);
            row.state = WatchState::Idle;
            row.tier = Tier::None;
            self.write(Some(&row), None, &[]);
        }
        for watch in watches {
            let held = self
                .watched
                .iter_mut()
                .find(|w| w.market == watch.market && w.symbol == watch.symbol);
            match held {
                Some(held) => {
                    if watch.days > held.days {
                        // More history asked for: the feeds page back again.
                        held.days = watch.days;
                        for feed in &mut held.feeds {
                            feed.started = false;
                            feed.next_latest_ns = 0;
                            feed.us_pages = 0;
                            feed.us_dates.clear();
                        }
                    }
                }
                None => {
                    tracing::info!(
                        market = watch.market.code(),
                        symbol = %watch.symbol,
                        days = watch.days,
                        "live view: now watched"
                    );
                    self.watched
                        .push(Watched::new(&watch, &self.config.us_venues, now_ns));
                }
            }
        }
    }

    /// Applies one socket input.
    pub fn on_input(&mut self, input: LiveInput, now_ns: i64) {
        match input {
            LiveInput::WsHeld { market, symbols } => {
                for w in self.watched.iter_mut().filter(|w| w.market == market) {
                    w.ws_held = symbols.contains(&w.symbol);
                }
            }
            LiveInput::Print {
                market,
                symbol,
                price,
                price_scale,
                occurred_at_ns,
                received_ns,
            } => {
                let Some(index) = self
                    .watched
                    .iter()
                    .position(|w| w.market == market && w.symbol == symbol && w.ws_held)
                else {
                    return;
                };
                let w = &mut self.watched[index];
                if price_scale
                    != match market {
                        MarketId::Kr => crate::live::fetch::KR_SCALE,
                        MarketId::Us => crate::live::fetch::US_SCALE,
                    }
                {
                    return;
                }
                w.ws_last_print_ns = Some(received_ns);
                let venue = w
                    .active
                    .map_or_else(String::new, |i| w.feeds[i].venue.clone());
                let facts = QuoteFacts {
                    price: Some(price),
                    ..QuoteFacts::default()
                };
                let changed = w.take_price(&venue, &facts, received_ns, QuoteSource::KisWs);
                let _ = occurred_at_ns;
                let quote = changed.then(|| w.quote.clone()).flatten();
                let row = w.changed_row(now_ns);
                self.write(row.as_ref(), quote.as_ref(), &[]);
            }
            LiveInput::Book {
                market,
                symbol,
                facts,
                received_ns,
            } => {
                let Some(index) = self
                    .watched
                    .iter()
                    .position(|w| w.market == market && w.symbol == symbol && w.ws_held)
                else {
                    return;
                };
                let w = &mut self.watched[index];
                // A book older than the one held (a REST answer received later) is not taken.
                if w.quote
                    .as_ref()
                    .and_then(|q| q.book_received_ns)
                    .is_some_and(|held| held > received_ns)
                {
                    return;
                }
                let venue = w
                    .active
                    .map_or_else(String::new, |i| w.feeds[i].venue.clone());
                let changed = w.take_book(&venue, &facts, received_ns);
                let quote = changed.then(|| w.quote.clone()).flatten();
                let row = w.changed_row(now_ns);
                self.write(row.as_ref(), quote.as_ref(), &[]);
            }
            LiveInput::HeldUs { lots, unsupported } => self.set_followed(lots, unsupported, now_ns),
        }
    }

    fn write(&mut self, row: Option<&WatchRow>, quote: Option<&LiveQuote>, bars: &[LiveBar]) {
        match self.store.write(row, quote, bars) {
            Ok(_) => {
                if self
                    .fault
                    .as_deref()
                    .is_some_and(|f| f.starts_with("cache:"))
                {
                    self.fault = None;
                }
            }
            Err(error) => {
                tracing::error!(error = %error, "live view cache not written");
                self.fault = Some(format!("cache: {error}"));
            }
        }
    }

    /// Moves every instrument's active venue to the clock's session.
    fn follow_clock(&mut self, now_ns: i64) {
        for w in &mut self.watched {
            let (session, _) = self.config.calendars.clock(w.market, now_ns);
            let active = w.feed_of(session);
            if active != w.active {
                if let Some(previous) = w.active {
                    w.feeds[previous].tail_until_ns = now_ns + TAIL_NS;
                }
                if let Some(next) = active {
                    // Poll the new venue now.
                    w.feeds[next].next_latest_ns = w.feeds[next].next_latest_ns.min(now_ns);
                }
                w.next_book_ns = w.next_book_ns.min(now_ns);
            }
            w.active = active;
            w.session = session;
        }
        self.follow_clock_held(now_ns);
    }

    /// Which held lots are followed now, and in which session (module doc, "Held lots"): the US
    /// clock in [`FOLLOW_SESSIONS`], and the desk not watching the lot. A lot that stops being
    /// followed because the session moved on goes `IDLE`; one the desk now watches is left to
    /// the watched instrument's rows.
    fn follow_clock_held(&mut self, now_ns: i64) {
        if self.followed.is_empty() {
            return;
        }
        let (clock, _) = self.config.calendars.clock(MarketId::Us, now_ns);
        let session = clock.filter(|s| FOLLOW_SESSIONS.contains(s));
        let mut idle: Vec<WatchRow> = Vec::new();
        for f in &mut self.followed {
            let watched = self
                .watched
                .iter()
                .any(|w| w.market == MarketId::Us && w.symbol == f.symbol);
            let next = if watched { None } else { session };
            if next == f.session {
                continue;
            }
            let was = f.session;
            f.session = next;
            if next.is_some() {
                if was.is_none() {
                    f.since_ns = now_ns;
                }
                // Another exchange, or following again: ask now, and write the row afresh.
                f.next_ns = now_ns;
                f.written = None;
            } else if watched {
                f.written = None;
            } else {
                idle.push(f.row(now_ns));
                f.written = None;
            }
        }
        for row in idle {
            self.write(Some(&row), None, &[]);
        }
    }

    /// Due actions, most urgent first: `(priority, due, instrument, action)`.
    fn due(&self, now_ns: i64) -> Vec<(u8, i64, usize, Action)> {
        let mut out = Vec::new();
        for (index, w) in self.watched.iter().enumerate() {
            if w.retry_at_ns > now_ns {
                continue;
            }
            if w.feeds.is_empty() {
                if !w.probe.is_empty() {
                    out.push((Action::Probe.priority(), w.since_ns, index, Action::Probe));
                }
                continue;
            }
            let ws = w.tier(now_ns) == Tier::Ws;
            if !ws && w.next_book_ns <= now_ns {
                // The first price outranks every other call.
                let priority = if w.quote.is_none() {
                    0
                } else {
                    Action::Book.priority()
                };
                out.push((priority, w.next_book_ns, index, Action::Book));
            }
            for (f, feed) in w.feeds.iter().enumerate() {
                let active = w.active == Some(f);
                let tail = feed.tail_until_ns > now_ns;
                let due_latest =
                    !feed.started || ((active || tail) && feed.next_latest_ns <= now_ns);
                if due_latest && feed.next_latest_ns <= now_ns {
                    let priority = if active { 1 } else { 2 };
                    out.push((priority, feed.next_latest_ns, index, Action::Latest(f)));
                }
                if feed.started && !feed.jobs.is_empty() {
                    out.push((Action::Page(f).priority(), now_ns, index, Action::Page(f)));
                }
            }
        }
        for (index, f) in self.followed.iter().enumerate() {
            if f.session.is_some() && f.retry_at_ns <= now_ns && f.next_ns <= now_ns {
                let action = Action::Follow(index);
                out.push((action.priority(), f.next_ns, index, action));
            }
        }
        out.sort_by_key(|(priority, due, index, _)| (*priority, *due, *index));
        out
    }

    /// One tick: follow the clock, then make the most urgent due calls.
    ///
    /// # Errors
    ///
    /// Only the clock's; a failed call is its instrument's.
    pub async fn tick<A: QuoteApi>(&mut self, api: &mut A, now_ns: i64) -> Result<(), StreamError> {
        self.follow_clock(now_ns);
        let mut calls = 0;
        let mut pages = 0;
        for (_, _, index, action) in self.due(now_ns) {
            if calls >= CALLS_PER_TICK {
                break;
            }
            if matches!(action, Action::Page(_)) {
                if pages >= BACKFILL_PAGES_PER_TICK {
                    continue;
                }
                pages += 1;
            }
            // One call per instrument per tick keeps the others moving.
            calls += 1;
            self.run_action(api, index, action).await?;
        }
        let now = api.now_ns()?;
        for index in 0..self.watched.len() {
            if let Some(row) = self.watched[index].changed_row(now) {
                self.write(Some(&row), None, &[]);
            }
        }
        for lot in 0..self.followed.len() {
            if self.followed[lot].session.is_some()
                && let Some(row) = self.followed[lot].changed_row(now)
            {
                self.write(Some(&row), None, &[]);
            }
        }
        if now >= self.report_at_ns {
            self.report_at_ns = now + REPORT_EVERY_NS;
            let stats = api.stats();
            tracing::info!(
                watching = self.watched.len(),
                calls = self.calls,
                rest_calls = stats.calls,
                rate_limited = stats.rate_limited,
                latency_ms_max = stats.latency_ms_max,
                "live view heartbeat"
            );
            if let Err(error) = self.store.prune(now, false) {
                self.fault = Some(format!("cache: {error}"));
            }
        }
        Ok(())
    }

    async fn run_action<A: QuoteApi>(
        &mut self,
        api: &mut A,
        index: usize,
        action: Action,
    ) -> Result<(), StreamError> {
        if let Action::Follow(lot) = action {
            return self.follow(api, lot).await;
        }
        self.calls += 1;
        self.watched[index].calls += 1;
        let now = api.now_ns()?;
        let outcome = match action {
            Action::Probe => self.probe(api, index).await,
            Action::Book => self.book(api, index, now).await,
            Action::Latest(feed) => self.latest(api, index, feed, now).await,
            Action::Page(feed) => self.page(api, index, feed).await,
            // Returned above: a held lot is not a watched instrument.
            Action::Follow(_) => Ok((false, Vec::new())),
        };
        let now = api.now_ns()?;
        let w = &mut self.watched[index];
        match outcome {
            Ok((quote_changed, bars)) => {
                w.succeed(now);
                let bars = w.changed_bars(bars);
                let quote = if quote_changed { w.quote.clone() } else { None };
                let row = w.changed_row(now);
                self.write(row.as_ref(), quote.as_ref(), &bars);
            }
            Err(error) => {
                w.fail(now, &error);
                let row = w.changed_row(now);
                self.write(row.as_ref(), None, &[]);
            }
        }
        Ok(())
    }

    /// A held lot's last price on the exchange of the session it is followed in (module doc,
    /// "Held lots"): a price-only quote when the exchange states one; an empty answer (the
    /// exchange does not carry the ticker) is no failure and is asked again after
    /// [`FOLLOW_NOT_CARRIED_EVERY_NS`]; a failed call leaves the last quote as it was.
    async fn follow<A: QuoteApi>(&mut self, api: &mut A, lot: usize) -> Result<(), StreamError> {
        let now = api.now_ns()?;
        let f = &mut self.followed[lot];
        let (Some(session), Some(exchange)) = (f.session, f.exchange()) else {
            return Ok(());
        };
        self.calls += 1;
        f.calls += 1;
        f.next_ns = now + FOLLOW_EVERY_NS;
        let outcome = us_book(api, &f.symbol, exchange).await;
        let now = api.now_ns()?;
        let mut quote = None;
        match outcome {
            Ok((body, received)) => {
                f.succeed(now);
                match us_book_facts(&body, received) {
                    Some(facts) => {
                        if f.take_price(exchange, session, &facts, received) {
                            quote.clone_from(&f.quote);
                        }
                    }
                    None => {
                        f.next_ns = now + FOLLOW_NOT_CARRIED_EVERY_NS;
                        f.note = Some(format!(
                            "KIS {exchange} 가 {} 를 싣지 않음(빈 답) — {}초 뒤 다시 물음",
                            f.symbol,
                            FOLLOW_NOT_CARRIED_EVERY_NS / SECOND_NS
                        ));
                    }
                }
            }
            Err(error) => f.fail(now, &error),
        }
        let row = f.changed_row(now);
        self.write(row.as_ref(), quote.as_ref(), &[]);
        Ok(())
    }

    /// US: one exchange asked whether it lists the ticker.
    async fn probe<A: QuoteApi>(
        &mut self,
        api: &mut A,
        index: usize,
    ) -> Result<(bool, Vec<LiveBar>), StreamError> {
        let w = &mut self.watched[index];
        let Some(venue) = w.probe.pop_front() else {
            return Ok((false, Vec::new()));
        };
        let (body, received) = us_book(api, &w.symbol, venue.realtime_code()).await?;
        match us_book_facts(&body, received) {
            Some(facts) => {
                w.probe.clear();
                w.set_us_venue(venue);
                tracing::info!(symbol = %w.symbol, venue = venue.realtime_code(), "live view: US listing found");
                w.active = w.feed_of(w.session);
                let changed = w.take_book(venue.realtime_code(), &facts, received);
                w.next_book_ns = received + BOOK_EVERY_NS;
                Ok((changed, Vec::new()))
            }
            None if w.probe.is_empty() => Err(StreamError::UnsupportedTarget {
                reason: format!(
                    "KIS lists {} on none of NAS, NYS, AMS (empty answers)",
                    w.symbol
                ),
            }),
            None => Ok((false, Vec::new())),
        }
    }

    async fn book<A: QuoteApi>(
        &mut self,
        api: &mut A,
        index: usize,
        now_ns: i64,
    ) -> Result<(bool, Vec<LiveBar>), StreamError> {
        let w = &mut self.watched[index];
        let Some(active) = w.active.or_else(|| w.feed_of(None)) else {
            w.next_book_ns = now_ns + CLOSED_EVERY_NS;
            return Ok((false, Vec::new()));
        };
        let venue = w.feeds[active].venue.clone();
        let every = if w.session.is_some() {
            BOOK_EVERY_NS
        } else {
            CLOSED_EVERY_NS
        };
        w.next_book_ns = now_ns + every;
        let (facts, received) = match w.market {
            MarketId::Kr => {
                let (body, received) = kr_book(api, &w.symbol, &venue).await?;
                (Some(kr_book_facts(&body, received)), received)
            }
            MarketId::Us => {
                let (body, received) = us_book(api, &w.symbol, &venue).await?;
                (us_book_facts(&body, received), received)
            }
        };
        let changed = match facts {
            Some(facts) => w.take_book(&venue, &facts, received),
            // A listing that answers empty on its own exchange (a day-market
            // exchange that does not carry it): no book, not an error.
            None => false,
        };
        Ok((changed, Vec::new()))
    }

    async fn latest<A: QuoteApi>(
        &mut self,
        api: &mut A,
        index: usize,
        f: usize,
        now_ns: i64,
    ) -> Result<(bool, Vec<LiveBar>), StreamError> {
        let calendars = self.config.calendars.clone();
        let w = &mut self.watched[index];
        let active = w.active == Some(f);
        let every = if !active {
            TAIL_EVERY_NS
        } else if w.session.is_none() {
            CLOSED_EVERY_NS
        } else if w.tier(now_ns) == Tier::Ws {
            LATEST_EVERY_WS_NS
        } else {
            LATEST_EVERY_NS
        };
        w.feeds[f].next_latest_ns = now_ns + every;
        let venue = w.feeds[f].venue.clone();
        let (rows, received, facts, full) = match w.market {
            MarketId::Kr => {
                let (body, received) = kr_latest(api, &w.symbol, &venue, now_ns).await?;
                let rows = kr_rows(&body);
                let facts = kr_chart_facts(&body);
                (rows, received, Some(facts), false)
            }
            MarketId::Us => {
                let (body, received) = us_page(api, &w.symbol, &venue, None).await?;
                let (rows, held) = us_rows(&body);
                let last = rows.iter().max_by_key(|r| r.ts_ns).map(|r| QuoteFacts {
                    price: Some(r.close),
                    ..QuoteFacts::default()
                });
                (rows, received, last, held >= PAGE_ROWS)
            }
        };
        let started = w.feeds[f].started;
        if started {
            // A trade date that began while watched joins the cache.
            let days = usize::from(w.days.max(1));
            let feed = &mut w.feeds[f];
            if let Some(newest) = rows.iter().map(|r| r.trade_date).max()
                && feed.wanted.first().is_none_or(|held| newest > *held)
            {
                feed.wanted.insert(0, newest);
                feed.wanted.truncate(days);
            }
            repair_gap(w, f, &rows);
        } else {
            plan_backfill(w, f, &rows, received, full, &calendars);
        }
        w.feeds[f].last_page_newest_ns = rows.iter().map(|r| r.ts_ns).max();
        let bars = feed_bars(w, f, &rows, received, &calendars);
        let mut changed = false;
        if active && let Some(facts) = facts {
            // A price from the venue of the clock's session only.
            changed = w.take_price(&venue, &facts, received, QuoteSource::KisRest);
        }
        Ok((changed, bars))
    }

    async fn page<A: QuoteApi>(
        &mut self,
        api: &mut A,
        index: usize,
        f: usize,
    ) -> Result<(bool, Vec<LiveBar>), StreamError> {
        let calendars = self.config.calendars.clone();
        let w = &mut self.watched[index];
        let Some(job) = w.feeds[f].jobs.pop_front() else {
            return Ok((false, Vec::new()));
        };
        let venue = w.feeds[f].venue.clone();
        match job {
            PageJob::Kr {
                date,
                anchor,
                stop,
                pages,
            } => {
                let outcome = kr_day_page(api, &w.symbol, &venue, date, &anchor).await;
                let (body, received) = match outcome {
                    Ok(answer) => answer,
                    Err(error) => {
                        // Tried again after the back-off.
                        w.feeds[f].jobs.push_front(PageJob::Kr {
                            date,
                            anchor,
                            stop,
                            pages,
                        });
                        return Err(error);
                    }
                };
                let page = body
                    .get("output2")
                    .and_then(serde_json::Value::as_array)
                    .map_or(0, Vec::len);
                let rows = kr_rows(&body);
                let bars = feed_bars(w, f, &rows, received, &calendars);
                let same_date: Vec<&MinuteRow> =
                    rows.iter().filter(|r| r.trade_date == date).collect();
                let earliest = same_date.iter().map(|r| r.ts_ns).min();
                let all_same = same_date.len() == rows.len();
                if let Some(earliest) = earliest
                    && page >= PAGE_ROWS
                    && all_same
                    && pages + 1 < KR_MAX_PAGES
                    && local_hms(MarketId::Kr, earliest) > stop
                {
                    w.feeds[f].jobs.push_front(PageJob::Kr {
                        date,
                        anchor: kr_anchor_before(earliest),
                        stop,
                        pages: pages + 1,
                    });
                }
                Ok((false, bars))
            }
            PageJob::Us { keyb } => {
                let outcome = us_page(api, &w.symbol, &venue, Some(&keyb)).await;
                let (body, received) = match outcome {
                    Ok(answer) => answer,
                    Err(error) => {
                        w.feeds[f].jobs.push_front(PageJob::Us { keyb });
                        return Err(error);
                    }
                };
                let (rows, held) = us_rows(&body);
                w.feeds[f].us_pages += 1;
                continue_us(w, f, &rows, held >= PAGE_ROWS);
                let bars = feed_bars(w, f, &rows, received, &calendars);
                Ok((false, bars))
            }
        }
    }

    /// Marks every followed instrument idle (the collector is stopping).
    pub fn close(&mut self, now_ns: i64) {
        if let Err(error) = self.store.idle_all(now_ns) {
            tracing::warn!(error = %error, "live view cache not marked idle");
        }
    }
}

/// The dates a feed caches and the pages that fill them, from its first
/// newest page.
fn plan_backfill(
    w: &mut Watched,
    f: usize,
    rows: &[MinuteRow],
    received_ns: i64,
    full: bool,
    calendars: &LiveCalendars,
) {
    let market = w.market;
    let days = usize::from(w.days.max(1));
    let feed = &mut w.feeds[f];
    feed.started = true;
    feed.jobs.clear();
    let latest = match (rows.iter().map(|r| r.trade_date).max(), market) {
        (Some(latest), _) => latest,
        // The domestic chart of "today" before today's first print: the
        // calendar names the last trading date.
        (None, MarketId::Kr) => {
            let (_, today) = calendars.clock(market, received_ns);
            if calendars.is_trading(market, today)
                && local_hms(market, received_ns).as_str() >= "080000"
            {
                today
            } else {
                match calendars.previous_days(market, today, 1).first() {
                    Some(day) => *day,
                    None => {
                        feed.wanted = Vec::new();
                        return;
                    }
                }
            }
        }
        // Nothing on this exchange (a ticker the day market does not carry):
        // nothing to page.
        (None, MarketId::Us) => {
            feed.wanted = Vec::new();
            return;
        }
    };
    match market {
        MarketId::Kr => {
            let mut wanted = vec![latest];
            wanted.extend(calendars.previous_days(market, latest, days - 1));
            let today = local_datetime(received_ns, market_tz(market)).date_naive();
            let now_label = local_hms(market, received_ns);
            for date in &wanted {
                for (anchor, stop) in kr_segments(&feed.venue) {
                    let anchor = if *date == today && now_label.as_str() < *anchor {
                        now_label.clone()
                    } else {
                        (*anchor).to_string()
                    };
                    if anchor.as_str() <= *stop {
                        continue;
                    }
                    feed.jobs.push_back(PageJob::Kr {
                        date: *date,
                        anchor,
                        stop: (*stop).to_string(),
                        pages: 0,
                    });
                }
            }
            feed.wanted = wanted;
        }
        MarketId::Us => {
            feed.us_pages = 1;
            feed.us_dates = rows.iter().map(|r| r.trade_date).collect();
            feed.wanted = vec![latest];
            continue_us(w, f, rows, full);
            let _ = days;
        }
    }
}

/// US: the next page back, while the page was full and fewer than `days`
/// trade dates have been passed.
fn continue_us(w: &mut Watched, f: usize, rows: &[MinuteRow], full: bool) {
    let days = usize::from(w.days.max(1));
    let feed = &mut w.feeds[f];
    feed.us_dates.extend(rows.iter().map(|r| r.trade_date));
    let mut newest: Vec<NaiveDate> = feed.us_dates.iter().rev().copied().collect();
    newest.truncate(days);
    feed.wanted = newest;
    let passed = feed.us_dates.len() > days;
    let Some(earliest) = rows.iter().map(|r| r.ts_ns).min() else {
        return;
    };
    if full && !passed && feed.us_pages < US_MAX_PAGES_PER_DAY * days {
        feed.jobs.push_back(PageJob::Us {
            keyb: us_cursor_before(earliest),
        });
    }
}

/// When this newest page does not overlap the previous one of the same date
/// (the watch was starved of calls for longer than a page — 30 domestic
/// minutes), the stretch between them is paged, so a hole is filled rather
/// than kept. Page coverage, not bars, decides: a quiet stock's minutes
/// without trades are no hole. KR only — an overseas page holds two hours.
fn repair_gap(w: &mut Watched, f: usize, rows: &[MinuteRow]) {
    if w.market != MarketId::Kr || !w.feeds[f].jobs.is_empty() {
        return;
    }
    let (Some(oldest), Some(previous)) = (
        rows.iter().min_by_key(|r| r.ts_ns),
        w.feeds[f].last_page_newest_ns,
    ) else {
        return;
    };
    let same_date =
        local_datetime(previous, market_tz(MarketId::Kr)).date_naive() == oldest.trade_date;
    if same_date && oldest.ts_ns > previous + MINUTE_NS {
        w.feeds[f].jobs.push_back(PageJob::Kr {
            date: oldest.trade_date,
            anchor: kr_anchor_before(oldest.ts_ns),
            stop: local_hms(MarketId::Kr, previous),
            pages: 0,
        });
    }
}

/// The bars a page makes for a feed: its sessions, its cached dates.
fn feed_bars(
    w: &Watched,
    f: usize,
    rows: &[MinuteRow],
    received_ns: i64,
    calendars: &LiveCalendars,
) -> Vec<LiveBar> {
    let feed = &w.feeds[f];
    let market = w.market;
    let mut bars = bars_from_rows_with_hours(
        market,
        &w.symbol,
        &feed.venue,
        feed.keep,
        rows,
        received_ns,
        |date| calendars.hours(market, date),
    );
    if !feed.wanted.is_empty() {
        let wanted: BTreeSet<String> = feed
            .wanted
            .iter()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .collect();
        bars.retain(|bar| wanted.contains(&bar.trade_date));
    }
    bars
}

/// Runs the watch until `shutdown` turns true: a tick every [`LIVE_TICK`],
/// socket inputs in between. Returns only on shutdown.
///
/// # Errors
///
/// The cache cannot be opened, or the clock cannot be read.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    config: LiveConfig,
    mut inputs: mpsc::Receiver<LiveInput>,
    view: watch::Sender<LiveView>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let mut live = LiveWatch::open(config, api.now_ns()?)?;
    let mut tick = tokio::time::interval(LIVE_TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            input = inputs.recv() => {
                if let Some(input) = input {
                    let now = api.now_ns()?;
                    live.on_input(input, now);
                }
                continue;
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
                continue;
            }
        }
        let now = api.now_ns()?;
        live.read_demand(now);
        live.tick(&mut api, now).await?;
        let next = live.view(now);
        view.send_if_modified(|held| {
            if *held == next {
                false
            } else {
                *held = next;
                true
            }
        });
    }
    let now = api.now_ns()?;
    live.close(now);
    Ok(())
}
