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
                *self.books[s]
                    .write()
                    .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(built));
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
        let ready = book.is_some();
        let mut out = match book {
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
        };
        crate::surface_http::blank::reason_nulls(&mut out, |key| match key {
            "since" | "why" if ready => {
                crate::surface_http::blank::not_applicable("장부가 이 읽기에 맞음")
            }
            "since" => {
                crate::surface_http::blank::not_applicable("도는 만들기 없음 — 다음 읽기가 시작")
            }
            _ => crate::surface_http::blank::not_ready(building_reason(market), None, None, ""),
        });
        out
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

/// A scratch lake of daily bars for the tests that read the facts book (here and the candidate
/// ledger's): weekday bars per name (KST 09:00 labels, knowable at 16:05 KST), one commit per
/// month — never the real `data/`.
#[cfg(test)]
pub(crate) mod testkit {
    use std::collections::BTreeMap;
    use std::path::Path;

    use chrono::{Datelike, NaiveDate, TimeZone, Weekday};

    /// `date` at `h:m` KST, ns.
    pub(crate) fn kst(date: NaiveDate, h: u32, m: u32) -> i64 {
        chrono::FixedOffset::east_opt(9 * 3_600)
            .expect("kst")
            .from_local_datetime(&date.and_hms_opt(h, m, 0).expect("time"))
            .single()
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    /// The bar of name `k` on its `i`-th session: close 10,000 + 100·k + 50·(i mod 7), high +300,
    /// low −200.
    fn bar(symbol: &str, k: usize, i: usize, day: NaiveDate) -> stock_stream::pipeline::BarRow {
        let close =
            10_000 + 100 * i64::try_from(k).expect("k") + 50 * i64::try_from(i % 7).expect("i");
        stock_stream::pipeline::BarRow {
            instrument_id: symbol.to_owned(),
            market: "KR".to_owned(),
            ts_ns: kst(day, 9, 0),
            open: close - 100,
            high: close + 300,
            low: close - 200,
            close,
            price_scale: 0,
            volume: 1_000,
            turnover: Some(close * 1_000),
            pit_available_at_ns: kst(day, 16, 5),
            quality: "HEALTHY".to_owned(),
            source_id: "krx_openapi".to_owned(),
            revision: 0,
            ingested_at_ns: Some(kst(day, 16, 6)),
        }
    }

    /// The `count` weekdays ending on `last`, oldest first.
    pub(crate) fn sessions(last: NaiveDate, count: usize) -> Vec<NaiveDate> {
        let mut out = Vec::new();
        let mut day = last;
        while out.len() < count {
            if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
                out.push(day);
            }
            day = day.pred_opt().expect("day");
        }
        out.reverse();
        out
    }

    /// Commits the bars of `symbols` on `days` below `root`'s canonical lake, one commit per month.
    pub(crate) fn write_d1(root: &Path, symbols: &[&str], days: &[NaiveDate]) {
        let lake = root.join("data/lake/canonical");
        std::fs::create_dir_all(&lake).expect("lake");
        let mut by_month: BTreeMap<String, Vec<stock_stream::pipeline::BarRow>> = BTreeMap::new();
        for (k, symbol) in symbols.iter().enumerate() {
            for (i, day) in days.iter().enumerate() {
                by_month
                    .entry(format!("{:04}-{:02}", day.year(), day.month()))
                    .or_default()
                    .push(bar(symbol, k, i, *day));
            }
        }
        for (month, mut rows) in by_month {
            rows.sort_by(|a, b| {
                (a.instrument_id.as_str(), a.ts_ns, a.revision).cmp(&(
                    b.instrument_id.as_str(),
                    b.ts_ns,
                    b.revision,
                ))
            });
            stock_stream::pipeline::LakeWriter::new(&lake, "fixture-d1-facts")
                .commit(&stock_stream::pipeline::CommitUnit {
                    partition: format!("market=KR/tf=D1/period={month}"),
                    rows,
                    source_revisions: vec!["id-scheme:raw".to_string()],
                })
                .expect("commit");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{kst, sessions, write_d1};
    use super::*;
    use crate::surface_http::analysis::InstrumentReads;
    use chrono::NaiveDate;

    struct Root(std::path::PathBuf);
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn root(tag: &str) -> Root {
        let dir = std::env::temp_dir().join(format!(
            "d1facts-{tag}-{}-{}",
            std::process::id(),
            wall_ns()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        Root(dir)
    }

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    /// The per-request read the ledger made before O-23: on a cold index each call decodes one
    /// more month itself (`chart::SYNC_MONTHS`) and says "데우는 중" until the warmer it starts
    /// has the window — the calls it took are the cold cost the facts book moves off the request.
    fn per_request(reads: &InstrumentReads, symbol: &str, now: i64) -> (Vec<DailyClose>, usize) {
        let listing = chart::d1_listing(reads, "KR").expect("listing");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut call = 0;
        loop {
            call += 1;
            match chart::daily_tail_listed(reads, "KR", symbol, ATR_SESSIONS, now, &listing) {
                Ok(rows) => return (rows, call),
                Err(why) => assert!(why.contains("데우는 중"), "{why}"),
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the window never held"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The book is built once per listing, gives each name the ATR and the last close the
    /// per-request read gave, and a read of it walks no month (`D1Index::finds`); a moved listing
    /// is not held, and a bar it left out as not yet knowable expires it at that bar's instant.
    #[test]
    fn the_book_is_built_once_per_listing_and_reads_no_lake() {
        let r = root("once");
        let days = sessions(date("2026-11-02"), 130);
        write_d1(&r.0, &["005930", "000660"], &days);
        let now = kst(date("2026-11-03"), 10, 0);
        let cold = InstrumentReads::new(&r.0);
        let (rows, calls) = per_request(&cold, "005930", now);
        assert!(
            calls > 1,
            "a cold index decodes one month per call ({calls})"
        );
        let expected = atr_of(&rows).expect("atr");
        assert_eq!(expected.1, "2026-11-02");

        let reads = InstrumentReads::new(&r.0);
        let lake = chart::lake_root(&r.0);
        let facts = reads.d1_facts();
        assert!(facts.build(reads.index(), &lake, "KR", now));
        assert_eq!(facts.builds(), 1);
        let listing = chart::d1_listing(&reads, "KR").expect("listing");
        let book = facts.book("KR", &listing, now).expect("the book holds");
        assert_eq!(book.len(), 2);
        let fact = book.fact("005930").expect("005930");
        assert_eq!(fact.atr, Ok(expected));
        let close = fact.close.clone().expect("close").expect("a bar");
        assert_eq!(
            (close.day.as_str(), close.close),
            ("2026-11-02", rows.last().expect("last").close)
        );
        assert!(book.fact("999999").is_none());
        // Read again and again: no month walk, no second build.
        let finds = reads.index().finds();
        for _ in 0..3 {
            let again = facts.book("KR", &listing, now).expect("holds");
            assert!(again.fact("000660").is_some_and(|f| f.atr.is_ok()));
        }
        assert_eq!(reads.index().finds(), finds);
        assert_eq!(facts.builds(), 1);
        // Before its newest bar was knowable the book is not that read's truth.
        assert!(
            facts
                .book("KR", &listing, kst(date("2026-11-02"), 16, 0))
                .is_none()
        );

        // 11-03's bar committed, knowable at 16:05: the listing moved — the old book is not held.
        write_d1(&r.0, &["005930"], &[date("2026-11-03")]);
        let moved = chart::d1_listing(&reads, "KR").expect("listing");
        assert_ne!(moved, listing);
        assert!(facts.book("KR", &moved, now).is_none());
        // Built again at 10:30 it holds until 16:05, when the left-out bar becomes knowable.
        let at = kst(date("2026-11-03"), 10, 30);
        assert!(facts.build(reads.index(), &lake, "KR", at));
        assert!(facts.book("KR", &moved, at).is_some());
        assert!(
            facts
                .book("KR", &moved, kst(date("2026-11-03"), 16, 4))
                .is_some()
        );
        assert!(
            facts
                .book("KR", &moved, kst(date("2026-11-03"), 16, 5))
                .is_none()
        );
        let state = facts.state_json("KR", None, None);
        assert_eq!(state["status"], "BUILDING");
        assert!(
            state["why"]
                .as_str()
                .expect("why")
                .starts_with("ATR 계산 중")
        );
    }

    /// Too few bars and no bar at all say why — never a zero ATR.
    #[test]
    fn a_name_with_too_few_bars_says_why() {
        let r = root("few");
        write_d1(&r.0, &["005930"], &sessions(date("2026-11-02"), 10));
        let reads = InstrumentReads::new(&r.0);
        let lake = chart::lake_root(&r.0);
        let now = kst(date("2026-11-03"), 10, 0);
        assert!(reads.d1_facts().build(reads.index(), &lake, "KR", now));
        let listing = chart::d1_listing(&reads, "KR").expect("listing");
        let book = reads.d1_facts().book("KR", &listing, now).expect("holds");
        let why = book
            .fact("005930")
            .expect("fact")
            .atr
            .clone()
            .expect_err("no atr");
        assert!(why.contains("완료 일봉 10개"), "{why}");
        assert_eq!(
            atr_of(&[]),
            Err("lake 에 이 종목의 완료 일봉 없음".to_owned())
        );
    }

    /// Before / after on a scaled fixture (`--ignored --nocapture`): 2,400 KR names × 130
    /// sessions (7 months), 60 of them asked for their ATR as the ledger's 워치리스트 rows are.
    /// Before = the per-request read on a cold index (each name's call decodes up to one more month
    /// itself, the rest "데우는 중"); after = the book (built off the request) read per name.
    #[test]
    #[ignore = "measurement"]
    fn bench_cold_ledger_atr_before_and_after() {
        let r = root("bench");
        let names: Vec<String> = (0..2_400).map(|i| format!("{:06}", 100_000 + i)).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let days = sessions(date("2026-11-02"), 130);
        let wrote = std::time::Instant::now();
        write_d1(&r.0, &refs, &days);
        eprintln!(
            "fixture: {} names × {} sessions written in {:?}",
            refs.len(),
            days.len(),
            wrote.elapsed()
        );
        let now = kst(date("2026-11-03"), 10, 0);
        let asked: Vec<&str> = refs.iter().step_by(40).copied().collect();

        // Before: one ledger pass on a cold index, then passes until every asked name has its ATR.
        let cold = InstrumentReads::new(&r.0);
        let listing = chart::d1_listing(&cold, "KR").expect("listing");
        let started = std::time::Instant::now();
        let mut first_pass_ready = 0;
        for name in &asked {
            if chart::daily_tail_listed(&cold, "KR", name, ATR_SESSIONS, now, &listing).is_ok() {
                first_pass_ready += 1;
            }
        }
        let first_pass = started.elapsed();
        let mut passes = 1;
        loop {
            let ready = asked
                .iter()
                .filter(|name| {
                    chart::daily_tail_listed(&cold, "KR", name, ATR_SESSIONS, now, &listing).is_ok()
                })
                .count();
            if ready == asked.len() || started.elapsed() > std::time::Duration::from_secs(120) {
                break;
            }
            passes += 1;
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        eprintln!(
            "before: first ledger pass {first_pass:?} with {first_pass_ready}/{} ATR, all after {:?} ({passes} passes)",
            asked.len(),
            started.elapsed()
        );

        // After: the book built off the request, then a ledger pass reading it.
        let reads = InstrumentReads::new(&r.0);
        let lake = chart::lake_root(&r.0);
        let started = std::time::Instant::now();
        assert!(reads.d1_facts().build(reads.index(), &lake, "KR", now));
        let build = started.elapsed();
        let listing = chart::d1_listing(&reads, "KR").expect("listing");
        let finds = reads.index().finds();
        let started = std::time::Instant::now();
        let book = reads.d1_facts().book("KR", &listing, now).expect("holds");
        let ready = asked
            .iter()
            .filter(|name| book.fact(name).is_some_and(|f| f.atr.is_ok()))
            .count();
        let pass = started.elapsed();
        assert_eq!(ready, asked.len());
        assert_eq!(reads.index().finds(), finds);
        eprintln!(
            "after: book of {} names built in {build:?} (off the request), ledger pass {pass:?} with {ready}/{} ATR",
            book.len(),
            asked.len()
        );
    }
}
