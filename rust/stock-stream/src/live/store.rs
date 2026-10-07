//! The view cache: one SQLite file the collector writes and the desk reads.
//!
//! `<state-dir>/live_view.v2.sqlite` (WAL). It holds, for the instruments a
//! person is looking at, the minutes of the cached trade dates (every session,
//! each labelled), the forming minute, the latest quote and the watch's own
//! standing — the chart's data as a trading app keeps it: fetched when the
//! instrument is opened, appended to while it is watched, dropped a while
//! after nobody looks ([`CACHE_KEEP_NS`], [`BAR_KEEP_NS`]). It is **not** the
//! lake: no generation, no manifest, no reader but the desk, and the runner
//! never opens it.
//!
//! # Change detection
//!
//! Every write transaction takes the next value of one counter and stamps it
//! on every row it touches, so a reader asks `SELECT seq` a few times a second
//! and, when it moved, reads only the rows above the last value it saw.
//!
//! # Retention
//!
//! A minute older than [`BAR_KEEP_NS`] is deleted whatever is watched. An
//! instrument nobody has watched for [`CACHE_KEEP_NS`] loses its rows
//! entirely. The collector prunes at start and every
//! [`PRUNE_EVERY_NS`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use stock_domain::market::MarketId;

use crate::error::StreamError;
use crate::live::fetch::{BookLevel, LiveBar, QuoteFacts};
use crate::live::session::DisplaySession;

/// File name below the state directory. A cache: a new schema is a new file
/// (v2 = the quote's book ladder and stated totals); the old file is left as
/// it was and is not read.
pub const LIVE_STORE_FILE: &str = "live_view.v2.sqlite";
/// `meta.schema`.
pub const LIVE_STORE_SCHEMA: &str = "live_view.v2";
/// An instrument unwatched this long loses its cached rows.
pub const CACHE_KEEP_NS: i64 = 6 * 3_600 * 1_000_000_000;
/// No cached minute outlives this.
pub const BAR_KEEP_NS: i64 = 6 * 86_400 * 1_000_000_000;
/// How often the writer prunes.
pub const PRUNE_EVERY_NS: i64 = 3_600 * 1_000_000_000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// The schema (both sides apply it idempotently; the writer creates it).
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'live_view.v2');
CREATE TABLE IF NOT EXISTS counter (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  seq INTEGER NOT NULL
) STRICT;
INSERT OR IGNORE INTO counter (id, seq) VALUES (1, 0);
CREATE TABLE IF NOT EXISTS watch (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('STARTING', 'LIVE', 'FAILING', 'IDLE')),
  tier TEXT NOT NULL CHECK (tier IN ('WS', 'REST', 'NONE')),
  session TEXT,
  venue TEXT,
  detail TEXT,
  watched_since_ns INTEGER NOT NULL,
  first_quote_ns INTEGER,
  cached_dates TEXT NOT NULL,
  calls INTEGER NOT NULL,
  updated_at_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY (market, symbol)
) STRICT;
CREATE TABLE IF NOT EXISTS quote (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  session TEXT,
  venue TEXT NOT NULL,
  source TEXT NOT NULL CHECK (source IN ('KIS_REST', 'KIS_WS')),
  price_scale INTEGER NOT NULL,
  price INTEGER,
  prev_close INTEGER,
  day_open INTEGER,
  day_high INTEGER,
  day_low INTEGER,
  day_volume INTEGER,
  bid INTEGER,
  ask INTEGER,
  bid_size INTEGER,
  ask_size INTEGER,
  quoted_at_ns INTEGER,
  price_received_ns INTEGER,
  book_received_ns INTEGER,
  levels TEXT,
  total_bid_size INTEGER,
  total_ask_size INTEGER,
  seq INTEGER NOT NULL,
  PRIMARY KEY (market, symbol)
) STRICT;
CREATE TABLE IF NOT EXISTS bar (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  ts_ns INTEGER NOT NULL,
  trade_date TEXT NOT NULL,
  session TEXT NOT NULL CHECK (session IN ('DAY', 'PRE', 'REGULAR', 'AFTER')),
  venue TEXT NOT NULL,
  open INTEGER NOT NULL,
  high INTEGER NOT NULL,
  low INTEGER NOT NULL,
  close INTEGER NOT NULL,
  price_scale INTEGER NOT NULL,
  volume INTEGER NOT NULL,
  complete INTEGER NOT NULL CHECK (complete IN (0, 1)),
  received_ns INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  PRIMARY KEY (market, symbol, ts_ns)
) STRICT;
CREATE INDEX IF NOT EXISTS bar_by_seq ON bar (seq);
";

/// Where the cache lives.
pub fn live_store_path(state_dir: &Path) -> PathBuf {
    state_dir.join(LIVE_STORE_FILE)
}

fn store_error(reason: impl std::fmt::Display) -> StreamError {
    StreamError::Config {
        field: "live view cache",
        reason: reason.to_string(),
    }
}

/// Where a watched instrument stands.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WatchState {
    /// Asked for; no answer yet.
    Starting,
    /// Answers arrive.
    Live,
    /// The last calls failed; `detail` says why.
    Failing,
    /// Nobody watches it any more; its rows stay until pruned.
    Idle,
}

impl WatchState {
    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            WatchState::Starting => "STARTING",
            WatchState::Live => "LIVE",
            WatchState::Failing => "FAILING",
            WatchState::Idle => "IDLE",
        }
    }

    fn parse(code: &str) -> Option<WatchState> {
        [
            WatchState::Starting,
            WatchState::Live,
            WatchState::Failing,
            WatchState::Idle,
        ]
        .into_iter()
        .find(|state| state.code() == code)
    }
}

/// What carries a watched instrument's last print.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Tier {
    /// A websocket slot (its prints and book).
    Ws,
    /// REST polling.
    Rest,
    /// Neither yet.
    None,
}

impl Tier {
    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Tier::Ws => "WS",
            Tier::Rest => "REST",
            Tier::None => "NONE",
        }
    }

    fn parse(code: &str) -> Option<Tier> {
        [Tier::Ws, Tier::Rest, Tier::None]
            .into_iter()
            .find(|tier| tier.code() == code)
    }
}

/// One watch row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WatchRow {
    /// Market.
    pub market: MarketId,
    /// Symbol.
    pub symbol: String,
    /// Standing.
    pub state: WatchState,
    /// What carries its prints.
    pub tier: Tier,
    /// The session the clock is in for it, `None` when no session is.
    pub session: Option<DisplaySession>,
    /// The division / exchange polled now.
    pub venue: Option<String>,
    /// Why it is failing, safe to show.
    pub detail: Option<String>,
    /// When it was asked for.
    pub watched_since_ns: i64,
    /// When its first price arrived.
    pub first_quote_ns: Option<i64>,
    /// Trade dates held from their first session (`YYYY-MM-DD`), newest first.
    pub cached_dates: Vec<String>,
    /// REST calls spent on it.
    pub calls: u64,
    /// Last change.
    pub updated_at_ns: i64,
}

/// Where a quote's last print came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuoteSource {
    /// A REST answer.
    KisRest,
    /// The collector's websocket.
    KisWs,
}

impl QuoteSource {
    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            QuoteSource::KisRest => "KIS_REST",
            QuoteSource::KisWs => "KIS_WS",
        }
    }
}

/// One instrument's latest quote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LiveQuote {
    /// Market.
    pub market: MarketId,
    /// Symbol.
    pub symbol: String,
    /// The session of the venue the price came from.
    pub session: Option<DisplaySession>,
    /// Division / exchange of the price.
    pub venue: String,
    /// What carried the last price.
    pub source: QuoteSource,
    /// Scale of every price field.
    pub price_scale: u8,
    /// The facts.
    pub facts: QuoteFacts,
    /// When the price was received.
    pub price_received_ns: Option<i64>,
    /// When the book was received.
    pub book_received_ns: Option<i64>,
}

/// A read quote, with the write that last touched it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredQuote {
    /// The quote.
    #[serde(flatten)]
    pub quote: LiveQuote,
    /// Its write.
    pub seq: i64,
}

/// A read bar, with the write that last touched it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredBar {
    /// The bar.
    #[serde(flatten)]
    pub bar: LiveBar,
    /// Its write.
    pub seq: i64,
}

fn configure(connection: &Connection) -> Result<(), StreamError> {
    connection.busy_timeout(BUSY_TIMEOUT).map_err(store_error)?;
    Ok(())
}

/// The writer (the collector's live watch).
pub struct LiveStore {
    connection: Connection,
    path: PathBuf,
    last_prune_ns: Option<i64>,
}

impl std::fmt::Debug for LiveStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The ladder as stored: `[[bid, bid_size, ask, ask_size], …]`, best first
/// (`null` = a blank side); no ladder = `NULL`.
fn levels_json(levels: &[BookLevel]) -> Result<Option<String>, StreamError> {
    if levels.is_empty() {
        return Ok(None);
    }
    let rows: Vec<[Option<i64>; 4]> = levels
        .iter()
        .map(|l| [l.bid, l.bid_size, l.ask, l.ask_size])
        .collect();
    serde_json::to_string(&rows).map(Some).map_err(store_error)
}

fn levels_of(stored: Option<String>) -> Result<Vec<BookLevel>, String> {
    let Some(text) = stored else {
        return Ok(Vec::new());
    };
    let rows: Vec<[Option<i64>; 4]> =
        serde_json::from_str(&text).map_err(|e| format!("quote.levels: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|[bid, bid_size, ask, ask_size]| BookLevel {
            bid,
            bid_size,
            ask,
            ask_size,
        })
        .collect())
}

fn opt_i64(value: Option<u64>) -> Option<i64> {
    value.and_then(|v| i64::try_from(v).ok())
}

impl LiveStore {
    /// Opens (creating) `<state-dir>/live_view.v2.sqlite`.
    ///
    /// # Errors
    ///
    /// The file cannot be opened or its schema applied.
    pub fn open(state_dir: &Path) -> Result<LiveStore, StreamError> {
        let path = live_store_path(state_dir);
        let connection = Connection::open(&path).map_err(store_error)?;
        configure(&connection)?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(store_error)?;
        // A cache: losing the last write on a power cut costs one refetch.
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(store_error)?;
        connection.execute_batch(DDL).map_err(store_error)?;
        let schema: String = connection
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
                row.get(0)
            })
            .map_err(store_error)?;
        if schema != LIVE_STORE_SCHEMA {
            return Err(store_error(format!(
                "{} is {schema}, not {LIVE_STORE_SCHEMA}",
                path.display()
            )));
        }
        Ok(LiveStore {
            connection,
            path,
            last_prune_ns: None,
        })
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// One write: the watch row, the quote and the bars given, under one new
    /// `seq`. Returns the `seq`, or `None` when there was nothing to write.
    ///
    /// # Errors
    ///
    /// The transaction's.
    pub fn write(
        &mut self,
        watch: Option<&WatchRow>,
        quote: Option<&LiveQuote>,
        bars: &[LiveBar],
    ) -> Result<Option<i64>, StreamError> {
        if watch.is_none() && quote.is_none() && bars.is_empty() {
            return Ok(None);
        }
        let tx = self.connection.transaction().map_err(store_error)?;
        tx.execute("UPDATE counter SET seq = seq + 1 WHERE id = 1", [])
            .map_err(store_error)?;
        let seq: i64 = tx
            .query_row("SELECT seq FROM counter WHERE id = 1", [], |row| row.get(0))
            .map_err(store_error)?;
        if let Some(watch) = watch {
            let dates = serde_json::to_string(&watch.cached_dates).map_err(store_error)?;
            tx.execute(
                "INSERT INTO watch (market, symbol, state, tier, session, venue, detail, \
                 watched_since_ns, first_quote_ns, cached_dates, calls, updated_at_ns, seq) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT (market, symbol) DO UPDATE SET state = excluded.state, \
                 tier = excluded.tier, session = excluded.session, venue = excluded.venue, \
                 detail = excluded.detail, watched_since_ns = excluded.watched_since_ns, \
                 first_quote_ns = excluded.first_quote_ns, cached_dates = excluded.cached_dates, \
                 calls = excluded.calls, updated_at_ns = excluded.updated_at_ns, seq = excluded.seq",
                params![
                    watch.market.code(),
                    watch.symbol,
                    watch.state.code(),
                    watch.tier.code(),
                    watch.session.map(DisplaySession::code),
                    watch.venue,
                    watch.detail,
                    watch.watched_since_ns,
                    watch.first_quote_ns,
                    dates,
                    opt_i64(Some(watch.calls)).unwrap_or(i64::MAX),
                    watch.updated_at_ns,
                    seq
                ],
            )
            .map_err(store_error)?;
        }
        if let Some(quote) = quote {
            let f = &quote.facts;
            tx.execute(
                "INSERT INTO quote (market, symbol, session, venue, source, price_scale, price, \
                 prev_close, day_open, day_high, day_low, day_volume, bid, ask, bid_size, \
                 ask_size, quoted_at_ns, price_received_ns, book_received_ns, seq, levels, \
                 total_bid_size, total_ask_size) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, \
                 ?17, ?18, ?19, ?20, ?21, ?22, ?23) \
                 ON CONFLICT (market, symbol) DO UPDATE SET session = excluded.session, \
                 venue = excluded.venue, source = excluded.source, \
                 price_scale = excluded.price_scale, price = excluded.price, \
                 prev_close = excluded.prev_close, day_open = excluded.day_open, \
                 day_high = excluded.day_high, day_low = excluded.day_low, \
                 day_volume = excluded.day_volume, bid = excluded.bid, ask = excluded.ask, \
                 bid_size = excluded.bid_size, ask_size = excluded.ask_size, \
                 quoted_at_ns = excluded.quoted_at_ns, \
                 price_received_ns = excluded.price_received_ns, \
                 book_received_ns = excluded.book_received_ns, seq = excluded.seq, \
                 levels = excluded.levels, total_bid_size = excluded.total_bid_size, \
                 total_ask_size = excluded.total_ask_size",
                params![
                    quote.market.code(),
                    quote.symbol,
                    quote.session.map(DisplaySession::code),
                    quote.venue,
                    quote.source.code(),
                    i64::from(quote.price_scale),
                    f.price,
                    f.prev_close,
                    f.day_open,
                    f.day_high,
                    f.day_low,
                    f.day_volume,
                    f.bid,
                    f.ask,
                    f.bid_size,
                    f.ask_size,
                    f.quoted_at_ns,
                    quote.price_received_ns,
                    quote.book_received_ns,
                    seq,
                    levels_json(&f.levels)?,
                    f.total_bid_size,
                    f.total_ask_size
                ],
            )
            .map_err(store_error)?;
        }
        {
            let mut statement = tx
                .prepare_cached(
                    "INSERT INTO bar (market, symbol, ts_ns, trade_date, session, venue, open, \
                     high, low, close, price_scale, volume, complete, received_ns, seq) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
                     ON CONFLICT (market, symbol, ts_ns) DO UPDATE SET \
                     trade_date = excluded.trade_date, session = excluded.session, \
                     venue = excluded.venue, open = excluded.open, high = excluded.high, \
                     low = excluded.low, close = excluded.close, \
                     price_scale = excluded.price_scale, volume = excluded.volume, \
                     complete = excluded.complete, received_ns = excluded.received_ns, \
                     seq = excluded.seq",
                )
                .map_err(store_error)?;
            for bar in bars {
                statement
                    .execute(params![
                        bar.market.code(),
                        bar.symbol,
                        bar.ts_ns,
                        bar.trade_date,
                        bar.session.code(),
                        bar.venue,
                        bar.open,
                        bar.high,
                        bar.low,
                        bar.close,
                        i64::from(bar.price_scale),
                        bar.volume,
                        i64::from(bar.complete),
                        bar.received_ns,
                        seq
                    ])
                    .map_err(store_error)?;
            }
        }
        tx.commit().map_err(store_error)?;
        Ok(Some(seq))
    }

    /// Deletes what the retention rules drop (module doc), when a prune is due.
    /// Returns the rows deleted.
    ///
    /// # Errors
    ///
    /// The statements'.
    pub fn prune(&mut self, now_ns: i64, force: bool) -> Result<usize, StreamError> {
        if !force
            && self
                .last_prune_ns
                .is_some_and(|last| now_ns - last < PRUNE_EVERY_NS)
        {
            return Ok(0);
        }
        self.last_prune_ns = Some(now_ns);
        let tx = self.connection.transaction().map_err(store_error)?;
        let mut deleted = tx
            .execute(
                "DELETE FROM bar WHERE ts_ns < ?1",
                params![now_ns - BAR_KEEP_NS],
            )
            .map_err(store_error)?;
        let stale = now_ns - CACHE_KEEP_NS;
        for table in ["bar", "quote"] {
            deleted += tx
                .execute(
                    &format!(
                        "DELETE FROM {table} WHERE (market, symbol) IN \
                         (SELECT market, symbol FROM watch WHERE state = 'IDLE' AND updated_at_ns < ?1)"
                    ),
                    params![stale],
                )
                .map_err(store_error)?;
        }
        deleted += tx
            .execute(
                "DELETE FROM watch WHERE state = 'IDLE' AND updated_at_ns < ?1",
                params![stale],
            )
            .map_err(store_error)?;
        tx.commit().map_err(store_error)?;
        Ok(deleted)
    }

    /// Every watch row left `STARTING`/`LIVE`/`FAILING` by a previous run
    /// becomes `IDLE` (a restarted collector follows the desk's document
    /// again from nothing).
    ///
    /// # Errors
    ///
    /// The statement's.
    pub fn idle_all(&mut self, now_ns: i64) -> Result<usize, StreamError> {
        let tx = self.connection.transaction().map_err(store_error)?;
        tx.execute("UPDATE counter SET seq = seq + 1 WHERE id = 1", [])
            .map_err(store_error)?;
        let changed = tx
            .execute(
                "UPDATE watch SET state = 'IDLE', tier = 'NONE', updated_at_ns = ?1, \
                 seq = (SELECT seq FROM counter WHERE id = 1) WHERE state != 'IDLE'",
                params![now_ns],
            )
            .map_err(store_error)?;
        tx.commit().map_err(store_error)?;
        Ok(changed)
    }
}

/// The reader (the desk). Read-only; `None` from [`LiveReader::open`] while
/// the collector has not created the file.
pub struct LiveReader {
    connection: Connection,
}

impl std::fmt::Debug for LiveReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveReader").finish_non_exhaustive()
    }
}

fn market_of(code: &str) -> rusqlite::Result<MarketId> {
    MarketId::from_code(code).map_err(|_| rusqlite::Error::InvalidQuery)
}

fn session_of(code: Option<String>) -> Option<DisplaySession> {
    code.as_deref().and_then(DisplaySession::parse)
}

fn scale_of(value: i64) -> rusqlite::Result<u8> {
    u8::try_from(value).map_err(|_| rusqlite::Error::InvalidQuery)
}

impl LiveReader {
    /// Opens the cache below `state_dir` read-only.
    ///
    /// # Errors
    ///
    /// A file that exists and cannot be opened, or is another schema.
    pub fn open(state_dir: &Path) -> Result<Option<LiveReader>, StreamError> {
        let path = live_store_path(state_dir);
        if !path.is_file() {
            return Ok(None);
        }
        let connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(store_error)?;
        configure(&connection)?;
        let schema: Option<String> = connection
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(store_error)?;
        if schema.as_deref() != Some(LIVE_STORE_SCHEMA) {
            return Err(store_error(format!(
                "{} is {:?}, not {LIVE_STORE_SCHEMA}",
                path.display(),
                schema
            )));
        }
        Ok(Some(LiveReader { connection }))
    }

    /// The last write's `seq`.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn seq(&self) -> Result<i64, StreamError> {
        self.connection
            .query_row("SELECT seq FROM counter WHERE id = 1", [], |row| row.get(0))
            .map_err(store_error)
    }

    /// One instrument's watch row.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn watch(&self, market: MarketId, symbol: &str) -> Result<Option<WatchRow>, StreamError> {
        self.connection
            .query_row(
                "SELECT state, tier, session, venue, detail, watched_since_ns, first_quote_ns, \
                 cached_dates, calls, updated_at_ns FROM watch WHERE market = ?1 AND symbol = ?2",
                params![market.code(), symbol],
                |row| {
                    let dates: String = row.get(7)?;
                    let calls: i64 = row.get(8)?;
                    Ok(WatchRow {
                        market,
                        symbol: symbol.to_string(),
                        state: WatchState::parse(&row.get::<_, String>(0)?)
                            .ok_or(rusqlite::Error::InvalidQuery)?,
                        tier: Tier::parse(&row.get::<_, String>(1)?)
                            .ok_or(rusqlite::Error::InvalidQuery)?,
                        session: session_of(row.get(2)?),
                        venue: row.get(3)?,
                        detail: row.get(4)?,
                        watched_since_ns: row.get(5)?,
                        first_quote_ns: row.get(6)?,
                        cached_dates: serde_json::from_str(&dates).unwrap_or_default(),
                        calls: u64::try_from(calls).unwrap_or(0),
                        updated_at_ns: row.get(9)?,
                    })
                },
            )
            .optional()
            .map_err(store_error)
    }

    /// One instrument's quote.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn quote(
        &self,
        market: MarketId,
        symbol: &str,
    ) -> Result<Option<StoredQuote>, StreamError> {
        self.connection
            .query_row(
                "SELECT session, venue, source, price_scale, price, prev_close, day_open, \
                 day_high, day_low, day_volume, bid, ask, bid_size, ask_size, quoted_at_ns, \
                 price_received_ns, book_received_ns, seq, levels, total_bid_size, \
                 total_ask_size FROM quote \
                 WHERE market = ?1 AND symbol = ?2",
                params![market.code(), symbol],
                |row| {
                    let source: String = row.get(2)?;
                    Ok(StoredQuote {
                        quote: LiveQuote {
                            market,
                            symbol: symbol.to_string(),
                            session: session_of(row.get(0)?),
                            venue: row.get(1)?,
                            source: if source == QuoteSource::KisWs.code() {
                                QuoteSource::KisWs
                            } else {
                                QuoteSource::KisRest
                            },
                            price_scale: scale_of(row.get(3)?)?,
                            facts: QuoteFacts {
                                price: row.get(4)?,
                                prev_close: row.get(5)?,
                                day_open: row.get(6)?,
                                day_high: row.get(7)?,
                                day_low: row.get(8)?,
                                day_volume: row.get(9)?,
                                bid: row.get(10)?,
                                ask: row.get(11)?,
                                bid_size: row.get(12)?,
                                ask_size: row.get(13)?,
                                quoted_at_ns: row.get(14)?,
                                levels: levels_of(row.get(18)?).map_err(|e| {
                                    rusqlite::Error::FromSqlConversionFailure(
                                        18,
                                        rusqlite::types::Type::Text,
                                        e.into(),
                                    )
                                })?,
                                total_bid_size: row.get(19)?,
                                total_ask_size: row.get(20)?,
                            },
                            price_received_ns: row.get(15)?,
                            book_received_ns: row.get(16)?,
                        },
                        seq: row.get(17)?,
                    })
                },
            )
            .optional()
            .map_err(store_error)
    }

    /// One instrument's cached minutes starting in `[from_ns, to_ns)` and
    /// written after `after_seq`, oldest first.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn bars(
        &self,
        market: MarketId,
        symbol: &str,
        from_ns: i64,
        to_ns: i64,
        after_seq: i64,
    ) -> Result<Vec<StoredBar>, StreamError> {
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT ts_ns, trade_date, session, venue, open, high, low, close, price_scale, \
                 volume, complete, received_ns, seq FROM bar \
                 WHERE market = ?1 AND symbol = ?2 AND ts_ns >= ?3 AND ts_ns < ?4 AND seq > ?5 \
                 ORDER BY ts_ns",
            )
            .map_err(store_error)?;
        let rows = statement
            .query_map(
                params![market.code(), symbol, from_ns, to_ns, after_seq],
                |row| {
                    let session: String = row.get(2)?;
                    Ok(StoredBar {
                        bar: LiveBar {
                            market,
                            symbol: symbol.to_string(),
                            ts_ns: row.get(0)?,
                            trade_date: row.get(1)?,
                            session: DisplaySession::parse(&session)
                                .ok_or(rusqlite::Error::InvalidQuery)?,
                            venue: row.get(3)?,
                            open: row.get(4)?,
                            high: row.get(5)?,
                            low: row.get(6)?,
                            close: row.get(7)?,
                            price_scale: scale_of(row.get(8)?)?,
                            volume: row.get(9)?,
                            complete: row.get::<_, i64>(10)? == 1,
                            received_ns: row.get(11)?,
                        },
                        seq: row.get(12)?,
                    })
                },
            )
            .map_err(store_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(store_error)
    }

    /// Instruments whose rows a write after `after_seq` touched.
    ///
    /// # Errors
    ///
    /// The query's.
    pub fn changed_since(&self, after_seq: i64) -> Result<Vec<(MarketId, String)>, StreamError> {
        let mut statement = self
            .connection
            .prepare_cached(
                "SELECT market, symbol FROM watch WHERE seq > ?1 \
                 UNION SELECT market, symbol FROM quote WHERE seq > ?1 \
                 UNION SELECT market, symbol FROM bar WHERE seq > ?1",
            )
            .map_err(store_error)?;
        let rows = statement
            .query_map(params![after_seq], |row| {
                Ok((market_of(&row.get::<_, String>(0)?)?, row.get(1)?))
            })
            .map_err(store_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(store_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "stock-stream-live-{tag}-{}-{}",
            std::process::id(),
            crate::short_digest(format!("{:?}", std::time::SystemTime::now()).as_bytes())
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn bar(ts: i64, session: DisplaySession, complete: bool) -> LiveBar {
        LiveBar {
            market: MarketId::Kr,
            symbol: "005930".into(),
            trade_date: "2026-09-28".into(),
            ts_ns: ts,
            session,
            venue: "UN".into(),
            open: 1,
            high: 2,
            low: 1,
            close: 2,
            price_scale: 0,
            volume: 10,
            complete,
            received_ns: ts + 5,
        }
    }

    #[test]
    fn writes_are_seen_by_seq_and_pruned_by_age() {
        let dir = dir("store");
        let mut store = LiveStore::open(&dir).expect("open");
        let reader = LiveReader::open(&dir).expect("reader").expect("exists");
        assert_eq!(reader.seq().expect("seq"), 0);
        let now = 10 * 86_400 * 1_000_000_000_i64;
        let first = store
            .write(
                None,
                None,
                &[
                    bar(now - 120, DisplaySession::Pre, true),
                    bar(now - 60, DisplaySession::After, false),
                ],
            )
            .expect("write")
            .expect("seq");
        let forming_done = bar(now - 60, DisplaySession::After, true);
        let second = store
            .write(None, None, std::slice::from_ref(&forming_done))
            .expect("write")
            .expect("seq");
        assert!(second > first);
        let all = reader
            .bars(MarketId::Kr, "005930", 0, i64::MAX, 0)
            .expect("bars");
        assert_eq!(all.len(), 2);
        let changed = reader
            .bars(MarketId::Kr, "005930", 0, i64::MAX, first)
            .expect("bars");
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].bar, forming_done);
        assert_eq!(
            reader.changed_since(first).expect("changed"),
            vec![(MarketId::Kr, "005930".to_string())]
        );
        // An idle instrument past the keep window loses its rows.
        let watch = WatchRow {
            market: MarketId::Kr,
            symbol: "005930".into(),
            state: WatchState::Idle,
            tier: Tier::None,
            session: None,
            venue: None,
            detail: None,
            watched_since_ns: now,
            first_quote_ns: None,
            cached_dates: vec!["2026-09-28".into()],
            calls: 3,
            updated_at_ns: now,
        };
        store.write(Some(&watch), None, &[]).expect("watch");
        assert_eq!(store.prune(now + 60, true).expect("prune"), 0);
        assert_eq!(
            store.prune(now + CACHE_KEEP_NS + 1, true).expect("prune"),
            3
        );
        assert!(
            reader
                .watch(MarketId::Kr, "005930")
                .expect("watch")
                .is_none()
        );
        drop(reader);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The quote's ladder and stated totals round-trip as written: a blank side stays `None`,
    /// no ladder reads back empty — never zeros.
    #[test]
    fn the_book_ladder_and_totals_round_trip() {
        let dir = dir("ladder");
        let mut store = LiveStore::open(&dir).expect("open");
        let reader = LiveReader::open(&dir).expect("reader").expect("exists");
        let mut quote = LiveQuote {
            market: MarketId::Kr,
            symbol: "005930".into(),
            session: Some(DisplaySession::Regular),
            venue: "J".into(),
            source: QuoteSource::KisWs,
            price_scale: 0,
            facts: QuoteFacts {
                bid: Some(270_000),
                ask: Some(270_500),
                bid_size: Some(1_000),
                ask_size: Some(100),
                levels: vec![
                    BookLevel {
                        bid: Some(270_000),
                        bid_size: Some(1_000),
                        ask: Some(270_500),
                        ask_size: Some(100),
                    },
                    BookLevel {
                        bid: None,
                        bid_size: None,
                        ask: Some(271_000),
                        ask_size: Some(200),
                    },
                ],
                total_bid_size: Some(31_000),
                total_ask_size: Some(0),
                ..QuoteFacts::default()
            },
            price_received_ns: None,
            book_received_ns: Some(5),
        };
        store.write(None, Some(&quote), &[]).expect("write");
        let read = reader
            .quote(MarketId::Kr, "005930")
            .expect("quote")
            .expect("row");
        assert_eq!(read.quote, quote);
        quote.facts.levels.clear();
        quote.facts.total_bid_size = None;
        store.write(None, Some(&quote), &[]).expect("write");
        let read = reader
            .quote(MarketId::Kr, "005930")
            .expect("quote")
            .expect("row");
        assert!(read.quote.facts.levels.is_empty());
        assert_eq!(read.quote.facts.total_bid_size, None);
        drop(reader);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
