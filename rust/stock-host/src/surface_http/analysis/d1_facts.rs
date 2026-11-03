//! The per-name daily facts a desk list reads on every row — the ATR(14) the candidate ledger
//! measures the entry distance in, and the last completed daily close a row is marked at when no
//! quote is fresh — built **once per `D1` listing** of a market (each month's committed
//! generation) on a background thread, never on a request (OVERHAUL-1103 O-23, 2026-11-04 08:00
//! KST: the first KR ledger after the install took 50–59 s — each row's ATR walked the cold month
//! index and decoded one more month on the request, so the ledger became the warmer, and the
//! desk's 10 s request limit answered "응답 없음").
//!
//! | when | what builds |
//! |---|---|
//! | `serve` start | each market's book, beside the month index's warm-up ([`D1Facts::spawn_build`] from `InstrumentReads::spawn_warm`) |
//! | a `D1` commit | the daily watcher, right after it re-warms the month index (`analysis::watch_daily_months`) |
//! | a read that finds no book holding for it | it starts one (one build per market at a time) and answers at once: no ATR, `NOT_READY` "ATR 계산 중" ([`building_reason`]) |
//!
//! A book is the listing it was built on (`(month, generation)`, newest first), the instant it
//! read at, and per name what [`chart::each_daily_tail`] gives over the newest
//! [`chart::BOOK_MONTHS`] months: the ATR as the runner computes and reads it ([`atr_of`] —
//! `FEATURE.atr_14`, `wilder_atr(D1, 14)` through the fact's round trip, over the last
//! [`ATR_SESSIONS`] bars) and the last completed bar (its close, date and availability). It
//! answers a read only while it is that read's truth ([`Built::holds_at`]): the same listing, the
//! read's instant at or past the newest bar it holds and before the earliest bar it left out as
//! not yet knowable — else the read says "계산 중" and a build starts. Nothing here is a
//! judgement: the ATR is the runner's statistic, the close the lake's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use serde_json::{Value, json};
use stock_domain::numeric::Price;

use super::chart::{self, D1Index, D1Listing, DailyClose};

/// The completed daily bars the ATR reads (the runner's `FEATURE.atr_14` warm-up and Wilder's
/// smoothing forgetting the window's start — (13/14)^105 < 0.05 % of the seed).
pub const ATR_SESSIONS: usize = 120;

/// One name's facts in a book.
#[derive(Clone, Debug)]
pub struct Fact {
    /// The ATR(14) and the trade date of the last bar it read, or why none.
    pub atr: Result<(Price, String), String>,
    /// The last completed bar knowable at the book's instant (`None` = the months hold none), or
    /// why it could not be read.
    pub close: Result<Option<DailyClose>, String>,
}

/// One market's book (module doc).
#[derive(Debug)]
pub struct Built {
    /// The listing it was built on.
    pub listing: D1Listing,
    /// The instant it read at.
    pub at_ns: i64,
    /// The newest `available_ns` among the bars it holds.
    newest_ns: i64,
    /// The earliest `available_ns` after `at_ns` among the bars it left out.
    later_ns: Option<i64>,
    /// How long the build took.
    pub took_ms: u64,
    /// The months it read.
    pub months: usize,
    facts: HashMap<String, Fact>,
}

impl Built {
    /// Whether this book is the truth of a read of `listing` at `now_ns` (module doc).
    pub fn holds_at(&self, listing: &[(String, Option<u64>)], now_ns: i64) -> bool {
        self.listing.as_slice() == listing
            && now_ns >= self.newest_ns
            && self.later_ns.is_none_or(|later| now_ns < later)
    }

    /// The facts of `symbol` (the lake's venue symbol), `None` = no bar of it in the months read.
    pub fn fact(&self, symbol: &str) -> Option<&Fact> {
        self.facts.get(symbol)
    }

    /// Names held.
    pub fn len(&self) -> usize {
        self.facts.len()
    }

    /// Whether it holds no name.
    pub fn is_empty(&self) -> bool {
        self.facts.is_empty()
    }
}

/// The books of both markets (module doc), shared by every answer of the server.
#[derive(Debug, Default)]
pub struct D1Facts {
    books: [RwLock<Option<Arc<Built>>>; 2],
    /// A build of the market runs.
    building: [AtomicBool; 2],
    /// Since when (wall clock, ns) the running build of the market runs; 0 = none.
    since: [AtomicI64; 2],
    /// Builds finished (diagnostics and tests).
    builds: AtomicU64,
}

fn slot(market: &str) -> usize {
    usize::from(market == "US")
}

fn market_key(market: &str) -> &'static str {
    if market == "US" { "US" } else { "KR" }
}

/// ns since the epoch → RFC 3339 UTC.
fn at_text(ns: i64) -> Option<String> {
    crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000))
}

fn wall_ns() -> i64 {
    super::super::materializer::now_us().saturating_mul(1_000)
}

impl D1Facts {
    /// The market's book when it holds for a read of `listing` at `now_ns`.
    pub fn book(
        &self,
        market: &str,
        listing: &[(String, Option<u64>)],
        now_ns: i64,
    ) -> Option<Arc<Built>> {
        self.books[slot(market)]
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|built| built.holds_at(listing, now_ns))
            .cloned()
    }

    /// The market's last book, whatever it holds for (the ledger's `atr_book` header).
    pub fn last(&self, market: &str) -> Option<Arc<Built>> {
        self.books[slot(market)]
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Since when (wall clock, ns) a build of the market runs, `None` = none runs.
    pub fn building_since(&self, market: &str) -> Option<i64> {
        let since = self.since[slot(market)].load(Ordering::Acquire);
        (self.building[slot(market)].load(Ordering::Acquire) && since > 0).then_some(since)
    }

    /// Builds finished since the start.
    pub fn builds(&self) -> u64 {
        self.builds.load(Ordering::Acquire)
    }

    /// Builds `market`'s book on this thread over the lake `lake` at `now_ns`, unless a build of
    /// it runs (`false` then — that one stands). A build that fails or panics is logged and keeps
    /// the last book (a read it does not hold for says "계산 중" and starts another).
    pub fn build(&self, index: &D1Index, lake: &Path, market: &str, now_ns: i64) -> bool {
        let market = market_key(market);
        let s = slot(market);
        if self.building[s].swap(true, Ordering::AcqRel) {
            return false;
        }
        self.since[s].store(wall_ns().max(1), Ordering::Release);
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            build_book(index, lake, market, now_ns)
        }));
        match built {
            Ok(Ok(built)) => {
                eprintln!(
                    "stock-surface: {market} daily facts (ATR · last close) built in {} ms — {} names over {} months",
                    built.took_ms,
                    built.len(),
                    built.months
                );
                *self.books[s].write().unwrap_or_else(PoisonError::into_inner) =
                    Some(Arc::new(built));
                self.builds.fetch_add(1, Ordering::AcqRel);
            }
            Ok(Err(why)) => eprintln!("stock-surface: {market} daily facts not built — {why}"),
            Err(_) => eprintln!("stock-surface: {market} daily facts build panicked"),
        }
        self.since[s].store(0, Ordering::Release);
        self.building[s].store(false, Ordering::Release);
        true
    }

    /// Starts one background build of `market`'s book at the wall clock unless one runs.
    pub fn spawn_build(self: &Arc<Self>, index: Arc<D1Index>, lake: PathBuf, market: &str) {
        let market = market_key(market);
        if self.building[slot(market)].load(Ordering::Acquire) {
            return;
        }
        let facts = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name(format!("surface-d1-facts-{market}"))
            .spawn(move || {
                facts.build(&index, &lake, market, wall_ns());
            });
        if let Err(why) = spawned {
            eprintln!("stock-surface: {market} daily facts not built — no thread: {why}");
        }
    }

    /// The book's state for a read of `market` (`book` = what the read found): `READY` with the
    /// book's instant and build time, else `BUILDING` (since when) or `NONE` with why — the
    /// candidate ledger's `atr_book` header.
    pub fn state_json(&self, market: &str, book: Option<&Built>, why: Option<&str>) -> Value {
        match book {
            Some(built) => json!({
                "status": "READY",
                "as_of": at_text(built.at_ns),
                "built_in_ms": built.took_ms,
                "names": built.len(),
                "since": null,
                "why": null,
            }),
            None => {
                let since = self.building_since(market);
                json!({
                    "status": if since.is_some() || why.is_none() { "BUILDING" } else { "NONE" },
                    "as_of": null,
                    "built_in_ms": null,
                    "names": null,
                    "since": since.and_then(at_text),
                    "why": why.map_or_else(|| building_reason(market), str::to_owned),
                })
            }
        }
    }
}

/// The words of a read that found no book holding for it.
pub fn building_reason(market: &str) -> String {
    format!(
        "ATR 계산 중 — {market} 일봉 세대가 바뀌어(또는 서버 시작 뒤) ATR 장부를 다시 만드는 중, 잠시 뒤 다시"
    )
}

/// `market`'s book over `lake` at `now_ns` (module doc).
fn build_book(index: &D1Index, lake: &Path, market: &str, now_ns: i64) -> Result<Built, String> {
    let started = Instant::now();
    let listing = chart::d1_listing_in(lake, market)?;
    let mut facts = HashMap::new();
    let mut newest = i64::MIN;
    let mut later: Option<i64> = None;
    let months = chart::each_daily_tail(
        index,
        lake,
        market,
        &listing,
        ATR_SESSIONS,
        now_ns,
        |name, tail, left| {
            if let Some(left) = left {
                later = Some(later.map_or(left, |held| held.min(left)));
            }
            let fact = match tail {
                Ok(rows) => {
                    if let Some(at) = rows.iter().map(|r| r.available_ns).max() {
                        newest = newest.max(at);
                    }
                    Fact {
                        atr: atr_of(&rows),
                        close: Ok(rows.last().cloned()),
                    }
                }
                Err(why) => Fact {
                    atr: Err(why.clone()),
                    close: Err(why),
                },
            };
            facts.insert(name.to_owned(), fact);
        },
    );
    Ok(Built {
        listing,
        at_ns: now_ns,
        newest_ns: newest,
        later_ns: later,
        took_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        months,
        facts,
    })
}

/// `FEATURE.atr_14` over `rows` (oldest first) as the runner computes and reads it —
/// `wilder_atr(D1, 14)` through the fact's round trip (`scenario::feature_atr`) — with the trade
/// date of the last, or why none. The true range reads the high, the low and the close before.
pub fn atr_of(rows: &[DailyClose]) -> Result<(Price, String), String> {
    let Some(last) = rows.last() else {
        return Err("lake 에 이 종목의 완료 일봉 없음".into());
    };
    let scale = rows.iter().map(|r| r.scale).max().unwrap_or(0);
    let price = |raw: i64, from: u8| -> Result<Price, String> {
        let wide = u32::from(scale)
            .checked_sub(u32::from(from))
            .and_then(|up| 10_i128.checked_pow(up))
            .and_then(|factor| i128::from(raw).checked_mul(factor))
            .and_then(|v| i64::try_from(v).ok())
            .ok_or_else(|| "일봉 가격을 한 자릿수로 맞출 수 없음".to_owned())?;
        Price::new(wide, scale).map_err(|e| format!("일봉 가격 형식 — {e}"))
    };
    let mut bars = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let close = price(r.close, r.scale)?;
        // The open is the close: the true range reads only the high, the low and the close before.
        let bar = stock_data::bar::Bar::new(
            i64::try_from(i).unwrap_or(i64::MAX),
            close,
            price(r.high, r.scale)?,
            price(r.low, r.scale)?,
            close,
            0,
        )
        .map_err(|e| format!("{} 일봉이 봉 형식이 아님 — {e}", r.day))?;
        bars.push(bar);
    }
    match crate::surface_http::scenario::feature_atr(&bars) {
        Some((atr, _)) => Ok((atr, last.day.clone())),
        None => Err(format!(
            "완료 일봉 {}개로 ATR(14)을 잴 수 없음 — 15개부터, 고저 폭이 모두 0 이면 없음",
            rows.len()
        )),
    }
}
