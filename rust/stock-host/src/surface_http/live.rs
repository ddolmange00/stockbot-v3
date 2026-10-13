//! The desk's live view over `/ws/v1` (plan/UI.md §19 차트 실시간).
//!
//! ```text
//!  browser ─{"type":"watch","market","symbol"[,"days"]}─▶ /ws/v1 ─▶ LiveHub
//!  browser ─{"type":"expose","source":"LIST"|"SEARCH","items":[{market,symbol[,venue]}]}─▶ LiveHub
//!     LiveHub ─ui_demand.v2 (lease, renewed)─▶ <runtime-state>/ui_demand.v2.json ─▶ stock-stream
//!     stock-stream ─▶ <runtime-state>/live_view.v2.sqlite ─seq poll─▶ LiveHub ─{"type":"live",…}─▶ that browser
//! ```
//!
//! The surface holds no key (a keyless read model): the price on screen comes
//! from the collector, through two files in the collector's state directory
//! — the first `--runtime-state` (the one `stockctl` starts the collector
//! in). This module writes one of them, the demand, and reads the other.
//!
//! # What a client may ask
//!
//! One instrument at a time (the latest `watch` replaces the previous one; an
//! `unwatch` or a closed socket ends it), KR six-character codes and US
//! tickers only, at most [`WATCH_CHANGES_PER_MINUTE`] changes a minute. The
//! collector follows at most six instruments over every client. A `watch`
//! names no account, no order and no mode; what it costs is REST calls on the
//! collector's own quote-key pacer.
//!
//! # What a client may expose (정민님 decision ⑩ 2026-10-13)
//!
//! The instruments a desk list shows (`source: "LIST"`) and the top results of a desk search
//! (`"SEARCH"`): each message replaces that connection's set of that source (an empty list ends
//! it), at most [`UI_DEMAND_EXPOSED_MAX`] / [`UI_DEMAND_SEARCH_MAX`] items a connection (the first
//! ones, in the desk's order), at most [`EXPOSE_CHANGES_PER_MINUTE`] changes a minute. They become
//! `EXPOSED` / `SEARCH` entries of the demand — the collector claims their minutes for the tape
//! (`ON_DEMAND_UI`, today only); the live view's pushes stay for `watch`. One document carries
//! every kind (`ui_demand.v2`, stock-stream `UiDemandDocumentV2`: one entry per instrument of its
//! strongest kind, each kind cut to its cap); the first version is no longer written.
//!
//! # What it is told
//!
//! `{"type":"live", market, symbol, watch, quote, day_bar, bars, reload}`,
//! only to the clients watching that instrument: the collector's standing
//! for it (state, tier, session, venue, first-price latency, cached dates),
//! the latest quote (decimal strings; change and change % against the
//! previous close are computed here from those two values — the only
//! arithmetic), the forming daily bar during the regular session (the
//! provider's own day open/high/low/last/volume of the regular venue), and
//! the minutes written since the client last heard — or `reload: true` when
//! more than [`PUSH_BARS_MAX`] changed at once (a first contact's backfill),
//! meaning "ask the chart route again". A live message carries no `seq`: it
//! is not an invalidation, and a lost one is repaired by the next.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_stream::live::demand::{UI_DEMAND_LEASE_NS, UI_DEMAND_RENEW_NS, valid_symbol};
use stock_stream::live::store::{LiveReader, StoredBar, StoredQuote, WatchRow};
use stock_stream::live::{
    DisplaySession, UI_DEMAND_EXPOSED_MAX, UI_DEMAND_SEARCH_MAX, UiDemandDocumentV2,
    UiDemandEntryV2, UiDemandKind,
};

use super::hub::Hub;
use super::runtime::read::decimal;
use crate::legacy_import::py::rfc3339_micros;

/// The pusher's period.
pub const PUSH_EVERY: Duration = Duration::from_millis(200);
/// More changed minutes than this at once is a `reload`, not a push.
pub const PUSH_BARS_MAX: usize = 240;
/// Watch changes one client may make a minute.
pub const WATCH_CHANGES_PER_MINUTE: usize = 30;
/// Exposure changes one client may make a minute (each source's message counts).
pub const EXPOSE_CHANGES_PER_MINUTE: usize = 30;
/// Cached minutes a push looks back over.
const PUSH_LOOKBACK_NS: i64 = 6 * 86_400 * 1_000_000_000;

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// One client's watched instrument.
#[derive(Clone, Debug)]
struct Watcher {
    market: MarketId,
    symbol: String,
    venue: Option<String>,
    days: u8,
    since_ns: i64,
    /// The cache `seq` this client has been told up to; `None` = send the
    /// full standing first.
    seen: Option<i64>,
}

/// An instrument a client shows (`expose`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
    market: MarketId,
    symbol: String,
    venue: Option<String>,
}

/// One client's shown instruments by source, each set replaced whole by its next `expose`, with
/// the instant it was set (the demand entry's request instant).
#[derive(Clone, Debug, Default)]
struct Exposure {
    list: Vec<Shown>,
    list_at_ns: i64,
    search: Vec<Shown>,
    search_at_ns: i64,
}

impl Exposure {
    fn is_empty(&self) -> bool {
        self.list.is_empty() && self.search.is_empty()
    }
}

#[derive(Default)]
struct Inner {
    watchers: BTreeMap<u64, Watcher>,
    changes: BTreeMap<u64, VecDeque<Instant>>,
    exposures: BTreeMap<u64, Exposure>,
    expose_changes: BTreeMap<u64, VecDeque<Instant>>,
    /// The demand needs writing now.
    dirty: bool,
    /// When the demand was last written, and whether it named anything.
    written_at_ns: i64,
    written_entries: usize,
    /// The cache reader, opened lazily and dropped on an error.
    reader: Option<LiveReader>,
    last_seq: i64,
    fault: Option<String>,
}

/// The live view's state (module doc).
pub struct LiveHub {
    state_dir: Option<PathBuf>,
    hub: Arc<Hub>,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for LiveHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveHub")
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
}

fn error_message(code: &str, message: &str) -> String {
    json!({"type": "live_error", "code": code, "message": message}).to_string()
}

/// A message's market (`KR` · `US`).
fn market_of(value: &Value) -> Option<MarketId> {
    match value.get("market").and_then(Value::as_str) {
        Some("KR") => Some(MarketId::Kr),
        Some("US") => Some(MarketId::Us),
        _ => None,
    }
}

/// A message's US listing venue, when it names one of the three.
fn venue_of(value: &Value) -> Option<String> {
    value
        .get("venue")
        .and_then(Value::as_str)
        .map(str::to_ascii_uppercase)
        .filter(|v| matches!(v.as_str(), "NAS" | "NYS" | "AMS"))
}

/// Whether one more change fits the client's minute (`changes` = its recent changes).
fn within_rate(changes: &mut VecDeque<Instant>, per_minute: usize) -> bool {
    let now = Instant::now();
    while changes
        .front()
        .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
    {
        changes.pop_front();
    }
    if changes.len() >= per_minute {
        return false;
    }
    changes.push_back(now);
    true
}

impl LiveHub {
    /// A live view over the collector state directory `state_dir` (`None` =
    /// no Rust deployment named: every watch is answered `LIVE_NOT_CONFIGURED`).
    pub fn new(state_dir: Option<PathBuf>, hub: Arc<Hub>) -> Arc<LiveHub> {
        Arc::new(LiveHub {
            state_dir,
            hub,
            inner: Mutex::new(Inner::default()),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Instruments watched now, `(market, symbol, viewers)`.
    pub fn watched(&self) -> Vec<(MarketId, String, usize)> {
        let inner = self.lock();
        let mut out: BTreeMap<(&'static str, String), (MarketId, usize)> = BTreeMap::new();
        for w in inner.watchers.values() {
            out.entry((w.market.code(), w.symbol.clone()))
                .or_insert((w.market, 0))
                .1 += 1;
        }
        out.into_iter()
            .map(|((_, symbol), (market, n))| (market, symbol, n))
            .collect()
    }

    /// A text message from client `id`. Returns a reply for that client (a
    /// refusal), or `None`.
    pub fn on_message(&self, id: u64, text: &str) -> Option<String> {
        let value: Value = serde_json::from_str(text.trim()).ok()?;
        let kind = value.get("type").and_then(Value::as_str)?;
        match kind {
            "unwatch" => {
                let mut inner = self.lock();
                if inner.watchers.remove(&id).is_some() {
                    inner.dirty = true;
                }
                None
            }
            "watch" => {
                let Some(_) = &self.state_dir else {
                    return Some(error_message(
                        "LIVE_NOT_CONFIGURED",
                        "실시간 보기 — 수집기 상태 폴더(--runtime-state)가 지정되지 않음",
                    ));
                };
                let Some(market) = market_of(&value) else {
                    return Some(error_message("INVALID_MARKET", "market 은 KR 또는 US"));
                };
                let symbol = value
                    .get("symbol")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_uppercase();
                if !valid_symbol(market, &symbol) {
                    return Some(error_message(
                        "INVALID_SYMBOL",
                        "실시간 보기는 국장 6자리 코드·미장 티커만",
                    ));
                }
                let venue = venue_of(&value);
                let days = value
                    .get("days")
                    .and_then(Value::as_u64)
                    .map_or(2, |d| d.clamp(1, 5));
                let days = u8::try_from(days).unwrap_or(2);
                let mut inner = self.lock();
                let recent = inner.changes.entry(id).or_default();
                let now = Instant::now();
                while recent
                    .front()
                    .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
                {
                    recent.pop_front();
                }
                if recent.len() >= WATCH_CHANGES_PER_MINUTE {
                    return Some(error_message(
                        "WATCH_RATE",
                        "실시간 보기 요청이 너무 잦음 — 잠시 뒤 다시",
                    ));
                }
                recent.push_back(now);
                let same = inner
                    .watchers
                    .get(&id)
                    .is_some_and(|w| w.market == market && w.symbol == symbol && w.days >= days);
                if !same {
                    inner.watchers.insert(
                        id,
                        Watcher {
                            market,
                            symbol,
                            venue,
                            days,
                            since_ns: now_ns(),
                            seen: None,
                        },
                    );
                    inner.dirty = true;
                }
                None
            }
            "expose" => self.on_expose(id, &value),
            _ => None,
        }
    }

    /// `expose` (module doc, "What a client may expose"): replaces client `id`'s set of the
    /// source; an item that is no KR code or US ticker is left out and said.
    fn on_expose(&self, id: u64, value: &Value) -> Option<String> {
        let Some(_) = &self.state_dir else {
            return Some(error_message(
                "LIVE_NOT_CONFIGURED",
                "실시간 수요 — 수집기 상태 폴더(--runtime-state)가 지정되지 않음",
            ));
        };
        let (search, cap) = match value.get("source").and_then(Value::as_str) {
            Some("LIST") => (false, UI_DEMAND_EXPOSED_MAX),
            Some("SEARCH") => (true, UI_DEMAND_SEARCH_MAX),
            _ => {
                return Some(error_message(
                    "INVALID_SOURCE",
                    "source 는 LIST 또는 SEARCH",
                ));
            }
        };
        let Some(items) = value.get("items").and_then(Value::as_array) else {
            return Some(error_message("INVALID_ITEMS", "items 는 목록"));
        };
        let mut shown: Vec<Shown> = Vec::new();
        let mut refused = 0_usize;
        for item in items {
            let symbol = item
                .get("symbol")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            let Some(market) = market_of(item).filter(|market| valid_symbol(*market, &symbol))
            else {
                refused += 1;
                continue;
            };
            let next = Shown {
                market,
                symbol,
                venue: venue_of(item),
            };
            if shown.len() < cap && !shown.contains(&next) {
                shown.push(next);
            }
        }
        let mut inner = self.lock();
        if !within_rate(
            inner.expose_changes.entry(id).or_default(),
            EXPOSE_CHANGES_PER_MINUTE,
        ) {
            return Some(error_message(
                "EXPOSE_RATE",
                "목록·검색 노출 알림이 너무 잦음 — 잠시 뒤 다시",
            ));
        }
        let exposure = inner.exposures.entry(id).or_default();
        let (set, at) = if search {
            (&mut exposure.search, &mut exposure.search_at_ns)
        } else {
            (&mut exposure.list, &mut exposure.list_at_ns)
        };
        let changed = *set != shown;
        if changed {
            *set = shown;
            *at = now_ns();
        }
        if changed {
            inner.dirty = true;
        }
        (refused > 0).then(|| {
            error_message(
                "INVALID_SYMBOL",
                &format!("노출 항목 {refused}개는 국장 6자리 코드·미장 티커가 아니어서 뺌"),
            )
        })
    }

    /// Client `id` is gone.
    pub fn on_close(&self, id: u64) {
        let mut inner = self.lock();
        inner.changes.remove(&id);
        inner.expose_changes.remove(&id);
        if inner.watchers.remove(&id).is_some() {
            inner.dirty = true;
        }
        if inner
            .exposures
            .remove(&id)
            .is_some_and(|exposure| !exposure.is_empty())
        {
            inner.dirty = true;
        }
    }

    /// The demand document the watchers and the exposures make at `now_ns` (`ui_demand.v2`:
    /// `WATCH` with its days, `SEARCH` / `EXPOSED` today only; the document merges an instrument
    /// into its strongest kind and cuts each kind to its cap).
    fn document(inner: &Inner, now_ns: i64) -> UiDemandDocumentV2 {
        let expires_at_ns = now_ns + UI_DEMAND_LEASE_NS;
        let mut entries: Vec<UiDemandEntryV2> = inner
            .watchers
            .values()
            .map(|w| UiDemandEntryV2 {
                market: w.market,
                symbol: w.symbol.clone(),
                venue: w.venue.clone(),
                kind: UiDemandKind::Watch,
                requested_at_ns: w.since_ns,
                expires_at_ns,
                viewers: 1,
                days: w.days,
            })
            .collect();
        for exposure in inner.exposures.values() {
            let sets = [
                (&exposure.list, UiDemandKind::Exposed, exposure.list_at_ns),
                (
                    &exposure.search,
                    UiDemandKind::Search,
                    exposure.search_at_ns,
                ),
            ];
            for (set, kind, at) in sets {
                entries.extend(set.iter().map(|shown| UiDemandEntryV2 {
                    market: shown.market,
                    symbol: shown.symbol.clone(),
                    venue: shown.venue.clone(),
                    kind,
                    requested_at_ns: at,
                    expires_at_ns,
                    viewers: 1,
                    days: 1,
                }));
            }
        }
        UiDemandDocumentV2::new(
            now_ns,
            format!("stock-surface-serve:{}", std::process::id()),
            entries,
        )
    }

    /// Writes the demand when it changed or its leases need renewing.
    fn write_demand(&self, inner: &mut Inner, now_ns: i64) {
        let Some(dir) = &self.state_dir else {
            return;
        };
        // Nothing wanted and nothing written that would need withdrawing: the
        // file is not touched (a desk nobody uses never writes).
        let wanted = !inner.watchers.is_empty() || inner.exposures.values().any(|e| !e.is_empty());
        if !wanted && inner.written_entries == 0 {
            inner.dirty = false;
            return;
        }
        let due = inner.dirty || (wanted && now_ns - inner.written_at_ns >= UI_DEMAND_RENEW_NS);
        if !due {
            return;
        }
        let document = LiveHub::document(inner, now_ns);
        match document.write(dir) {
            Ok(()) => {
                inner.dirty = false;
                inner.written_at_ns = now_ns;
                inner.written_entries = document.entries.len();
                if inner
                    .fault
                    .as_deref()
                    .is_some_and(|f| f.starts_with("demand"))
                {
                    inner.fault = None;
                }
            }
            Err(error) => {
                inner.fault = Some(format!("demand: {error}"));
            }
        }
    }

    /// One pass: the demand, then the pushes (module doc). Returns the
    /// messages sent.
    pub fn step(&self, now_ns: i64) -> usize {
        let mut inner = self.lock();
        self.write_demand(&mut inner, now_ns);
        if inner.watchers.is_empty() {
            return 0;
        }
        let Some(dir) = self.state_dir.clone() else {
            return 0;
        };
        if inner.reader.is_none() {
            match LiveReader::open(&dir) {
                Ok(reader) => inner.reader = reader,
                Err(error) => inner.fault = Some(format!("cache: {error}")),
            }
        }
        let seq = match inner.reader.as_ref().map(LiveReader::seq) {
            Some(Ok(seq)) => Some(seq),
            Some(Err(error)) => {
                inner.fault = Some(format!("cache: {error}"));
                inner.reader = None;
                None
            }
            None => None,
        };
        let fresh = inner.watchers.values().any(|w| w.seen.is_none());
        if !fresh && seq.is_some_and(|seq| seq == inner.last_seq) {
            return 0;
        }
        let mut sent = 0;
        let ids: Vec<u64> = inner.watchers.keys().copied().collect();
        for id in ids {
            let Some(watcher) = inner.watchers.get(&id).cloned() else {
                continue;
            };
            let message = match (inner.reader.as_ref(), seq) {
                (Some(reader), Some(seq)) => {
                    if watcher.seen == Some(seq) {
                        continue;
                    }
                    match build(reader, &watcher, now_ns) {
                        Ok(message) => {
                            if let Some(w) = inner.watchers.get_mut(&id) {
                                w.seen = Some(seq);
                            }
                            message
                        }
                        Err(error) => {
                            inner.fault = Some(format!("cache: {error}"));
                            continue;
                        }
                    }
                }
                _ => {
                    if watcher.seen.is_some() {
                        continue;
                    }
                    if let Some(w) = inner.watchers.get_mut(&id) {
                        w.seen = Some(-1);
                    }
                    waiting(&watcher, &dir)
                }
            };
            if self.hub.send_to(id, Arc::from(message.as_str())) {
                sent += 1;
            }
        }
        if let Some(seq) = seq {
            inner.last_seq = seq;
        }
        sent
    }

    /// Starts the pusher thread (`serve`).
    pub fn spawn(self: &Arc<Self>, stop: Arc<AtomicBool>) -> std::io::Result<()> {
        let live = Arc::clone(self);
        std::thread::Builder::new()
            .name("surface-live".to_string())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    live.step(now_ns());
                    std::thread::sleep(PUSH_EVERY);
                }
                // Stopping: the collector stops following at once.
                let mut inner = live.lock();
                inner.watchers.clear();
                inner.dirty = true;
                live.write_demand(&mut inner, now_ns());
            })?;
        Ok(())
    }
}

fn waiting(watcher: &Watcher, dir: &Path) -> String {
    json!({
        "type": "live",
        "market": watcher.market.code(),
        "symbol": watcher.symbol,
        "timezone": market_tz(watcher.market).name(),
        "listing": null,
        "watch": null,
        "watch_blank_reason": format!(
            "수집기 실시간 캐시 없음 — {} (수집기가 아직 요청을 받지 않았거나 꺼져 있음)",
            dir.join(stock_stream::live::LIVE_STORE_FILE).display()
        ),
        "quote": null,
        "day_bar": null,
        "columns": LIVE_BAR_COLUMNS,
        "bars": [],
        "reload": false,
    })
    .to_string()
}

fn time_text(ns: Option<i64>) -> Value {
    ns.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000)))
        .map_or(Value::Null, Value::String)
}

fn price_text(raw: Option<i64>, scale: u8) -> Value {
    raw.map_or(Value::Null, |raw| json!(decimal(raw, i64::from(scale))))
}

/// The regular venue of a market (the daily bars' basis).
fn regular_venue(market: MarketId, venue: &str) -> bool {
    match market {
        MarketId::Kr => venue == "J",
        MarketId::Us => matches!(venue, "NAS" | "NYS" | "AMS"),
    }
}

fn quote_value(quote: &StoredQuote) -> Value {
    let q = &quote.quote;
    let f = &q.facts;
    let scale = q.price_scale;
    let (change, change_pct) = match (f.price, f.prev_close) {
        (Some(price), Some(prev)) if prev > 0 => (
            json!(decimal(price - prev, i64::from(scale))),
            json!((((price - prev) as f64 / prev as f64) * 10_000.0).round() / 100.0),
        ),
        _ => (Value::Null, Value::Null),
    };
    json!({
        "session": q.session.map(DisplaySession::code),
        "venue": q.venue,
        "source": q.source.code(),
        "price": price_text(f.price, scale),
        "prev_close": price_text(f.prev_close, scale),
        "change": change,
        "change_pct": change_pct,
        "day_open": price_text(f.day_open, scale),
        "day_high": price_text(f.day_high, scale),
        "day_low": price_text(f.day_low, scale),
        "day_volume": f.day_volume,
        "bid": price_text(f.bid, scale),
        "ask": price_text(f.ask, scale),
        "bid_size": f.bid_size,
        "ask_size": f.ask_size,
        // The ladder, best first (KR up to 10 a side; empty = the top only, US).
        "levels": f
            .levels
            .iter()
            .map(|l| {
                json!({
                    "bid": price_text(l.bid, scale),
                    "bid_size": l.bid_size,
                    "ask": price_text(l.ask, scale),
                    "ask_size": l.ask_size,
                })
            })
            .collect::<Vec<_>>(),
        "total_bid_size": f.total_bid_size,
        "total_ask_size": f.total_ask_size,
        "quoted_at": time_text(f.quoted_at_ns),
        "price_received_at": time_text(q.price_received_ns),
        "book_received_at": time_text(q.book_received_ns),
    })
}

/// The regular session's forming daily bar: the provider's own day values of
/// the regular venue, only while the regular session is live.
fn day_bar(quote: &StoredQuote, now_ns: i64) -> Value {
    let q = &quote.quote;
    let f = &q.facts;
    if q.session != Some(DisplaySession::Regular) || !regular_venue(q.market, &q.venue) {
        return Value::Null;
    }
    let (Some(open), Some(high), Some(low), Some(close)) =
        (f.day_open, f.day_high, f.day_low, f.price)
    else {
        return Value::Null;
    };
    let date = local_datetime(now_ns, market_tz(q.market))
        .format("%Y-%m-%d")
        .to_string();
    let scale = q.price_scale;
    json!({
        "trade_date": date,
        "open": decimal(open, i64::from(scale)),
        "high": decimal(high.max(close), i64::from(scale)),
        "low": decimal(low.min(close), i64::from(scale)),
        "close": decimal(close, i64::from(scale)),
        "volume": f.day_volume,
    })
}

fn watch_value(row: &WatchRow) -> Value {
    json!({
        "state": row.state.code(),
        "tier": row.tier.code(),
        "session": row.session.map(DisplaySession::code),
        "venue": row.venue,
        "detail": row.detail,
        "watched_since": time_text(Some(row.watched_since_ns)),
        "first_price_ms": row.first_quote_ns.map(|at| (at - row.watched_since_ns) / 1_000_000),
        "cached_dates": row.cached_dates,
        "updated_at": time_text(Some(row.updated_at_ns)),
    })
}

/// One minute as the chart's intraday row plus its session, whether it is
/// still forming and its start instant (Unix seconds — the chart's time
/// axis): `[trade_date, local_time, open, high, low, close, volume, session,
/// complete, ts]`.
pub fn bar_row(bar: &StoredBar) -> Value {
    let b = &bar.bar;
    let local = local_datetime(b.ts_ns, market_tz(b.market));
    let scale = i64::from(b.price_scale);
    json!([
        b.trade_date,
        local.format("%H:%M").to_string(),
        decimal(b.open, scale),
        decimal(b.high, scale),
        decimal(b.low, scale),
        decimal(b.close, scale),
        b.volume,
        b.session.code(),
        b.complete,
        b.ts_ns.div_euclid(1_000_000_000),
    ])
}

/// The columns of a live message's `bars`.
pub const LIVE_BAR_COLUMNS: [&str; 10] = [
    "trade_date",
    "local_time",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "session",
    "complete",
    "ts",
];

/// The US listing exchange a venue belongs to (`BAQ` → `NAS`, …); `None`
/// for a KR venue.
fn listing(market: MarketId, venue: Option<&str>) -> Option<&'static str> {
    if market != MarketId::Us {
        return None;
    }
    match venue? {
        "NAS" | "BAQ" => Some("NAS"),
        "NYS" | "BAY" => Some("NYS"),
        "AMS" | "BAA" => Some("AMS"),
        _ => None,
    }
}

fn build(
    reader: &LiveReader,
    watcher: &Watcher,
    now_ns: i64,
) -> Result<String, stock_stream::StreamError> {
    let row = reader.watch(watcher.market, &watcher.symbol)?;
    let quote = reader.quote(watcher.market, &watcher.symbol)?;
    let since = watcher.seen.unwrap_or(i64::MAX).max(0);
    // A first message carries no minutes: the chart route just read them.
    let bars = if watcher.seen.is_some() {
        reader.bars(
            watcher.market,
            &watcher.symbol,
            now_ns - PUSH_LOOKBACK_NS,
            i64::MAX,
            since,
        )?
    } else {
        Vec::new()
    };
    let reload = bars.len() > PUSH_BARS_MAX;
    let rows: Vec<Value> = if reload {
        Vec::new()
    } else {
        bars.iter().map(bar_row).collect()
    };
    Ok(json!({
        "type": "live",
        "market": watcher.market.code(),
        "symbol": watcher.symbol,
        "timezone": market_tz(watcher.market).name(),
        "listing": listing(
            watcher.market,
            row.as_ref()
                .and_then(|r| r.venue.as_deref())
                .or(quote.as_ref().map(|q| q.quote.venue.as_str())),
        ),
        "watch": row.as_ref().map_or(Value::Null, watch_value),
        "watch_blank_reason": if row.is_none() { json!("수집기가 이 종목 요청을 아직 받지 않음(최대 1초)") } else { Value::Null },
        "quote": quote.as_ref().map_or(Value::Null, quote_value),
        "day_bar": quote.as_ref().map_or(Value::Null, |q| day_bar(q, now_ns)),
        "columns": LIVE_BAR_COLUMNS,
        "bars": rows,
        "reload": reload,
    })
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_stream::live::fetch::{LiveBar, QuoteFacts};
    use stock_stream::live::store::{LiveQuote, LiveStore, QuoteSource};

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "surface-live-{tag}-{}-{}",
            std::process::id(),
            now_ns()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn a_watch_becomes_a_lease_and_a_closed_socket_ends_it() {
        let state = dir("lease");
        let hub = Arc::new(Hub::default());
        let live = LiveHub::new(Some(state.clone()), Arc::clone(&hub));
        assert!(
            live.on_message(1, r#"{"type":"watch","market":"KR","symbol":"005930"}"#)
                .is_none()
        );
        assert!(
            live.on_message(
                2,
                r#"{"type":"watch","market":"US","symbol":"aapl","venue":"NAS","days":9}"#
            )
            .is_none()
        );
        // Refusals are answered, not silently dropped.
        assert!(
            live.on_message(3, r#"{"type":"watch","market":"KR","symbol":"../x"}"#)
                .is_some_and(|m| m.contains("INVALID_SYMBOL"))
        );
        let now = now_ns();
        live.step(now);
        let doc = demand(&state);
        assert_eq!(doc.entries.len(), 2);
        assert!(doc.entries.iter().all(|e| e.kind == UiDemandKind::Watch));
        // The second version only (stock-stream reads it first).
        assert!(!state.join(stock_stream::live::UI_DEMAND_FILE).exists());
        let us = doc.entries.iter().find(|e| e.symbol == "AAPL").expect("us");
        assert_eq!((us.venue.as_deref(), us.days), (Some("NAS"), 5));
        assert_eq!(us.expires_at_ns, now + UI_DEMAND_LEASE_NS);
        live.on_close(1);
        live.on_message(2, r#"{"type":"unwatch"}"#);
        live.step(now + 1);
        let doc = demand(&state);
        assert!(doc.entries.is_empty());
        let _ = std::fs::remove_dir_all(&state);
    }

    fn demand(state: &Path) -> UiDemandDocumentV2 {
        let bytes =
            std::fs::read(stock_stream::live::demand::ui_demand_v2_path(state)).expect("v2");
        UiDemandDocumentV2::parse(&bytes).expect("doc")
    }

    /// ⑩: a list's and a search's instruments become EXPOSED / SEARCH entries (one day), a
    /// watched one stays WATCH, the next message replaces the set, a bad item is said and left
    /// out, and a closed socket withdraws them.
    #[test]
    fn exposed_and_searched_instruments_become_demand_until_replaced() {
        let state = dir("expose");
        let hub = Arc::new(Hub::default());
        let live = LiveHub::new(Some(state.clone()), Arc::clone(&hub));
        live.on_message(1, r#"{"type":"watch","market":"KR","symbol":"005930"}"#);
        assert!(
            live.on_message(
                1,
                r#"{"type":"expose","source":"LIST","items":[{"market":"KR","symbol":"005930"},{"market":"KR","symbol":"000660"},{"market":"US","symbol":"nvda","venue":"NAS"}]}"#
            )
            .is_none()
        );
        assert!(
            live.on_message(
                2,
                r#"{"type":"expose","source":"SEARCH","items":[{"market":"US","symbol":"aapl"},{"market":"KR","symbol":"../x"}]}"#
            )
            .is_some_and(|m| m.contains("INVALID_SYMBOL"))
        );
        assert!(
            live.on_message(2, r#"{"type":"expose","source":"TAPE","items":[]}"#)
                .is_some_and(|m| m.contains("INVALID_SOURCE"))
        );
        let now = now_ns();
        live.step(now);
        let doc = demand(&state);
        let kind = |symbol: &str| {
            doc.entries
                .iter()
                .find(|e| e.symbol == symbol)
                .map(|e| (e.kind, e.days))
        };
        assert_eq!(kind("005930"), Some((UiDemandKind::Watch, 2)), "{doc:?}");
        assert_eq!(kind("000660"), Some((UiDemandKind::Exposed, 1)));
        assert_eq!(kind("NVDA"), Some((UiDemandKind::Exposed, 1)));
        assert_eq!(kind("AAPL"), Some((UiDemandKind::Search, 1)));
        assert_eq!(doc.entries.len(), 4);
        // The next list replaces the set; an empty search ends it.
        live.on_message(
            1,
            r#"{"type":"expose","source":"LIST","items":[{"market":"KR","symbol":"035420"}]}"#,
        );
        live.on_message(2, r#"{"type":"expose","source":"SEARCH","items":[]}"#);
        live.step(now + 1);
        let doc = demand(&state);
        let symbols: Vec<&str> = doc.entries.iter().map(|e| e.symbol.as_str()).collect();
        assert_eq!(symbols, ["005930", "035420"]);
        live.on_close(1);
        live.step(now + 2);
        assert!(demand(&state).entries.is_empty());
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_cache_write_reaches_the_watching_client_only() {
        let state = dir("push");
        let hub = Arc::new(Hub::default());
        let mut watcher = hub.subscribe().expect("client");
        let mut other = hub.subscribe().expect("client");
        let live = LiveHub::new(Some(state.clone()), Arc::clone(&hub));
        live.on_message(
            watcher.id,
            r#"{"type":"watch","market":"KR","symbol":"005930"}"#,
        );
        let mut store = LiveStore::open(&state).expect("store");
        let now = now_ns();
        live.step(now);
        // The first message: the standing, no minutes.
        let first: Value =
            serde_json::from_str(&watcher.receiver.try_recv().expect("first")).expect("json");
        assert_eq!(first["type"], "live");
        assert!(first["watch"].is_null());
        let quote = LiveQuote {
            market: MarketId::Kr,
            symbol: "005930".into(),
            session: Some(DisplaySession::Regular),
            venue: "J".into(),
            source: QuoteSource::KisRest,
            price_scale: 0,
            facts: QuoteFacts {
                price: Some(270_000),
                prev_close: Some(285_500),
                day_open: Some(284_500),
                day_high: Some(285_500),
                day_low: Some(268_500),
                day_volume: Some(21_346_064),
                ..QuoteFacts::default()
            },
            price_received_ns: Some(now),
            book_received_ns: None,
        };
        let bar = LiveBar {
            market: MarketId::Kr,
            symbol: "005930".into(),
            trade_date: "2026-09-28".into(),
            ts_ns: now - 60_000_000_000,
            session: DisplaySession::After,
            venue: "UN".into(),
            open: 270_000,
            high: 270_500,
            low: 269_500,
            close: 270_000,
            price_scale: 0,
            volume: 10,
            complete: false,
            received_ns: now,
        };
        let written_at = Instant::now();
        store.write(None, Some(&quote), &[bar]).expect("write");
        assert_eq!(live.step(now), 1);
        let pushed_in = written_at.elapsed();
        let message: Value =
            serde_json::from_str(&watcher.receiver.try_recv().expect("push")).expect("json");
        assert_eq!(message["quote"]["price"], "270000");
        assert_eq!(message["quote"]["change"], "-15500");
        assert_eq!(message["quote"]["change_pct"], -5.43);
        assert_eq!(message["day_bar"]["close"], "270000");
        assert_eq!(message["bars"][0][7], "AFTER");
        assert_eq!(message["bars"][0][8], false);
        assert_eq!(
            message["bars"][0][9],
            (now - 60_000_000_000) / 1_000_000_000
        );
        assert!(other.receiver.try_recv().is_err(), "not the other client's");
        // Nothing new: nothing sent.
        assert_eq!(live.step(now), 0);
        // One step from write to queue is well inside a pusher period.
        assert!(pushed_in < PUSH_EVERY, "{pushed_in:?}");
        drop(store);
        let _ = std::fs::remove_dir_all(&state);
    }
}
