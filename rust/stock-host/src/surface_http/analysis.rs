//! 종목분석 read models (`plan/UI.md` §19, stage 3): one instrument, KR and
//! US at the same depth.
//!
//! | route | model | source |
//! |---|---|---|
//! | `GET /api/v1/instrument?market=&symbol=&section=` | `ui.instrument_overview.v1` | `LEGACY_IMPORT` — the stored analysis in the analysis lake (`analysis_deep.v1`, `data/lake/analysis/analysis_deep/market=<M>/bucket=<NN>`) over its stage-1 row ([`overview`]); `section=consensus` also carries the instrument's row of the market's earnings events file (`data/state/earnings_events/<M>.json`, `earnings_events`: next event · days · consensus reads · reported quarters, [`earnings`]) |
//! | `GET /api/v1/instrument/chart?market=&symbol=[&tf=D1\|M5\|M1][&limit=][&ext=0\|1][&before=][&avwap_anchor=]` | `ui.instrument_chart.v1` | `LEGACY_IMPORT` — committed `D1` (or intraday `M5` · `M1`) bars of `data/lake/canonical`, intraday merged with the collector's live cache (every session labelled; `ext=1` = extended sessions too), with the drawn overlays ([`chart`]); a daily-grain answer (`D1` · `W1` · `MN1`) is the lane's DAT-13 back-adjusted view as of the request (`price_basis` `BACK_ADJUSTED` / `RAW_NO_ACTION` / `UNREADABLE` + reason, `factor_revision`, `applied_actions[]`, `cuts[]` — additive fields of v1, absent on older servers; `basis` stays the bar completeness); an intraday answer is on the same view, each session's minutes by that session's factor (`cuts[].row_ts` = the first minute after a cut); every answer pages back through the stored history (intraday: every stored day; daily grains: every stored month, each page a slice of the one view of the whole lane, the same `factor_revision`): `before=<Unix s>` = the `limit` bars starting before it, `row_ts[]` / `has_older` / `older_cursor` (the next `before`) / `before` — additive too |
//! | `GET /api/v1/runtime/instrument?market=&symbol=` | `ui.runtime_instrument.v1` | `RUNTIME` — the Rust Shadow runner's facts for the instrument ([`bot`]) |
//! | `GET /api/v1/runtime/sell-slots?market=[&symbol=]` | `ui.sell_slot.v1` | `RUNTIME` — per account and instrument the one sell slot: the sell of ours resting there, the take-profit lines with their rest band and why each rests or is held off, the stop lines with their near-stop price ([`sell_slot`], T2.5) |
//! | `GET /api/v1/instrument/quick?market=&symbol=` | `ui.symbol_quick.v1` | `COMPOSITE` — the three above, cut to the P-01 drawer ([`quick`]) |
//! | `GET /api/v1/instrument/order-preview?market=&symbol=&account=&side=[&price=&qty=&qty_basis=&pct_bp=&amount=&position_id=]` | `ui.order_preview.v2` | `COMPOSITE` — what a limit order of the account would meet: tick, KR price band, fee of one fill, the execd's broker cash, the chase limit, the server's whole shares on a percentage or amount (`sizing`), from the runtime's and the preflight's own kernels ([`order_preview`], §9-6 O2, T2.6) |
//! | `GET /api/v1/instrument/research/history?market=&symbol=[&revision=&as_of_ns=&offset=&limit=]` | `ui.company_research_history.v1` | `LEGACY_IMPORT` — original captured research, independent of current inputs ([`research_history`]) |
//! | `GET /api/v1/instrument/fund-holders?market=US&symbol=[&limit=]` · `…/fund?market=US&symbol=[&top=]` · `…/fund-overlap?market=US&a=&b=[&top=]` · `GET /api/v1/atlas/fund-positioning?market=US` | `ui.nport_stock_holders.v1` · `ui.nport_fund.v1` · `ui.nport_fund_overlap.v1` · `ui.nport_sector_flow.v1` | `LEGACY_IMPORT` — the N-PORT fund positioning as of the request ([`nport`]) |
//!
//! Every route is read when requested, off the async threads, and never
//! writes: the stored analysis is read from the lake's committed generation
//! (a producer's commit never changes what a reader already resolved), the bars lake is
//! read through its committed-generation reader, the runner's databases
//! through the §16 read-only opener. Nothing here computes a price, a score,
//! a distance or a verdict: a value no producer writes is a `gaps[]` entry or
//! `null` with its reason.
//!
//! `market` is `KR` or `US` and `symbol` the producer's own file grammar
//! (`[A-Za-z0-9._-]`, not starting with `.`, at most 16, upper-cased) — any
//! other is `422`. An instrument without a stored analysis, without lake bars
//! or outside the runner's universe is `200` with the reason, never `404`: the
//! page must say why a column is empty.
//! A requested research SHA outside the archive/capture filter is `404`,
//! unreadable history is `503`; neither falls back to today's cache.

pub mod bot;
pub mod chart;
mod class;
mod company_macro;
pub mod d1_facts;
pub mod earnings;
mod financials;
pub mod flow_intraday;
pub mod nport;
pub mod observed_tags;
pub mod order_preview;
pub mod overview;
pub mod quick;
pub mod research_history;
pub mod selection;
pub mod sell_slot;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;

use super::envelope::{Effort, Published};
use super::materializer::{Store, now_us};
use super::runtime::{Answer, Refused};
use super::server::{AppState, json_error, respond};

/// `ui.instrument_overview.v1`.
pub const INSTRUMENT_OVERVIEW: &str = "ui.instrument_overview.v1";
/// `ui.instrument_chart.v1`.
pub const INSTRUMENT_CHART: &str = "ui.instrument_chart.v1";
/// `ui.runtime_instrument.v1`.
pub const RUNTIME_INSTRUMENT: &str = "ui.runtime_instrument.v1";
/// `ui.symbol_quick.v1`.
pub const SYMBOL_QUICK: &str = "ui.symbol_quick.v1";
/// Captured original research, independent of today's analysis.
pub const COMPANY_RESEARCH_HISTORY: &str = "ui.company_research_history.v1";
/// `source.kind` of the P-01 model: its files come from the three sources.
pub const COMPOSITE_KIND: &str = "COMPOSITE";

/// The longest symbol a request may name.
const SYMBOL_MAX: usize = 16;

/// The repository root the instrument reads resolve against, the shared
/// daily-bar month index ([`chart::D1Index`]) and the intraday partition
/// cache ([`chart::IntradayCache`]).
#[derive(Debug)]
pub struct InstrumentReads {
    root: PathBuf,
    index: Arc<chart::D1Index>,
    intraday: Arc<chart::IntradayCache>,
    /// The collector's state directory, whose `live_view.v2.sqlite` holds the
    /// live view's minutes (the first `--runtime-state`).
    live_state: Option<PathBuf>,
    /// The intraday flow panel's decoded partitions ([`flow_intraday::FlowCache`]).
    flow: Arc<flow_intraday::FlowCache>,
    /// The chart CVD pane's session deltas ([`chart::cvd::DeltaCache`]).
    deltas: Arc<chart::cvd::DeltaCache>,
    /// How many `D1` commits the daily watcher re-warmed ([`watch_daily_months`]) — the lake's
    /// daily-close marker the importer tick's change gate reads (`materializer` "# Change gate").
    daily_moves: std::sync::atomic::AtomicU64,
    /// The per-name daily facts the lists read on every row ([`d1_facts::D1Facts`]: the ATR and
    /// the last close, built once per `D1` listing).
    d1_facts: Arc<d1_facts::D1Facts>,
}

impl InstrumentReads {
    /// Reads below `root` (the `--repo-root`). The month index is shared with the per-symbol
    /// daily history readers of the same lake (`chart::months_of`).
    pub fn new(root: &Path) -> InstrumentReads {
        let index = Arc::new(chart::D1Index::default());
        chart::share_months(&chart::lake_root(root), &index);
        InstrumentReads {
            root: root.to_path_buf(),
            index,
            intraday: Arc::new(chart::IntradayCache::default()),
            live_state: None,
            flow: Arc::new(flow_intraday::FlowCache::default()),
            deltas: Arc::new(chart::cvd::DeltaCache::default()),
            daily_moves: std::sync::atomic::AtomicU64::new(0),
            d1_facts: Arc::new(d1_facts::D1Facts::default()),
        }
    }

    /// What the instrument reads keep beside the month index (`daily_rows::held_census` says
    /// that one): the intraday partitions, the flow panel's and the CVD pane's decoded rows (the
    /// desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3).
    pub fn census(&self) -> serde_json::Value {
        serde_json::json!({
            "intraday": self.intraday.census(),
            "flow": self.flow.census(),
            "deltas": self.deltas.census(),
        })
    }

    /// How many `D1` commits the daily watcher has re-warmed since the start (0 where no watcher
    /// runs): a move says the lake's daily closes changed.
    pub fn daily_moves(&self) -> u64 {
        self.daily_moves.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The same reads, with the collector's live cache below `state_dir`.
    pub fn with_live_state(mut self, state_dir: Option<PathBuf>) -> InstrumentReads {
        self.live_state = state_dir;
        self
    }

    /// The live cache's minutes of an instrument (the last six days) and its
    /// `source.files` entry. An absent or unreadable cache is no minutes and
    /// says so — never an error of the chart.
    pub fn live_minutes(
        &self,
        market: stock_domain::market::MarketId,
        symbol: &str,
    ) -> (
        Vec<stock_stream::live::store::StoredBar>,
        super::envelope::SourceFile,
    ) {
        use crate::legacy_import::SourceStatus;
        let file = |status, reason: Option<String>| super::envelope::SourceFile {
            name: "live_view_cache",
            path: self.live_state.as_ref().map_or_else(
                || "(no --runtime-state)".to_string(),
                |dir| {
                    dir.join(stock_stream::live::LIVE_STORE_FILE)
                        .display()
                        .to_string()
                },
            ),
            mtime: None,
            status,
            blank_reason: reason,
        };
        let Some(dir) = &self.live_state else {
            return (
                Vec::new(),
                file(
                    SourceStatus::Missing,
                    Some("수집기 상태 폴더(--runtime-state)가 지정되지 않음".to_string()),
                ),
            );
        };
        let reader = match stock_stream::live::LiveReader::open(dir) {
            Ok(Some(reader)) => reader,
            Ok(None) => {
                return (
                    Vec::new(),
                    file(
                        SourceStatus::Missing,
                        Some("수집기 실시간 캐시 없음".to_string()),
                    ),
                );
            }
            Err(error) => {
                return (
                    Vec::new(),
                    file(SourceStatus::Unreadable, Some(error.to_string())),
                );
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        match reader.bars(
            market,
            symbol,
            now - stock_stream::live::store::BAR_KEEP_NS,
            i64::MAX,
            0,
        ) {
            Ok(bars) if bars.is_empty() => (
                bars,
                file(
                    SourceStatus::Missing,
                    Some("수집기 캐시에 이 종목 분봉 없음(종목을 연 동안 받는다)".to_string()),
                ),
            ),
            Ok(bars) => (bars, file(SourceStatus::Ok, None)),
            Err(error) => (
                Vec::new(),
                file(SourceStatus::Unreadable, Some(error.to_string())),
            ),
        }
    }

    /// The collector's newest regular-session trade of `symbol` (its live cache): the quote's
    /// last price when the quote is of the regular session (its own time, else its receipt), else
    /// the newest regular minute's close (a complete minute at its end, a forming one at its
    /// receipt) — `(price, at_ns)`. `Ok(None)` = the cache holds no regular trade of it; `Err` =
    /// `(code, why)` the cache cannot be read (`LIVE_NO_STATE_DIR`, `LIVE_CACHE_UNREADABLE`).
    /// The desk pattern scenario's last price (`desk_pattern.rs`, "Last price").
    pub fn live_regular_last(
        &self,
        market: stock_domain::market::MarketId,
        symbol: &str,
    ) -> Result<Option<(stock_domain::numeric::Price, i64)>, (&'static str, String)> {
        use stock_stream::live::DisplaySession;
        let Some(dir) = &self.live_state else {
            return Err((
                "LIVE_NO_STATE_DIR",
                "수집기 상태 폴더(--runtime-state)가 지정되지 않음".to_owned(),
            ));
        };
        let unreadable =
            |error: &dyn std::fmt::Display| ("LIVE_CACHE_UNREADABLE", error.to_string());
        let reader = match stock_stream::live::LiveReader::open(dir) {
            Ok(Some(reader)) => reader,
            Ok(None) => return Ok(None),
            Err(error) => return Err(unreadable(&error)),
        };
        let price = |raw: i64, scale: u8| {
            stock_domain::numeric::Price::new(raw, scale).map_err(|error| unreadable(&error))
        };
        if let Some(stored) = reader
            .quote(market, symbol)
            .map_err(|error| unreadable(&error))?
            && stored.quote.session == Some(DisplaySession::Regular)
            && let Some(raw) = stored.quote.facts.price
            && let Some(at) = stored
                .quote
                .facts
                .quoted_at_ns
                .or(stored.quote.price_received_ns)
        {
            return Ok(Some((price(raw, stored.quote.price_scale)?, at)));
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        let bars = reader
            .bars(
                market,
                symbol,
                now - stock_stream::live::store::BAR_KEEP_NS,
                i64::MAX,
                0,
            )
            .map_err(|error| unreadable(&error))?;
        let Some(last) = bars
            .iter()
            .rev()
            .find(|stored| stored.bar.session == DisplaySession::Regular)
        else {
            return Ok(None);
        };
        let at = if last.bar.complete {
            last.bar.ts_ns.saturating_add(60_000_000_000)
        } else {
            last.bar.received_ns
        };
        Ok(Some((price(last.bar.close, last.bar.price_scale)?, at)))
    }

    /// The repository root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The daily-bar month index.
    pub fn index(&self) -> &Arc<chart::D1Index> {
        &self.index
    }

    /// The per-name daily facts book ([`d1_facts`]).
    pub fn d1_facts(&self) -> &Arc<d1_facts::D1Facts> {
        &self.d1_facts
    }

    /// Starts a background build of `market`'s daily facts book unless one runs ([`d1_facts`]:
    /// a read that found no book holding for it).
    pub fn spawn_d1_facts(&self, market: &str) {
        self.d1_facts.spawn_build(
            Arc::clone(&self.index),
            chart::lake_root(&self.root),
            market,
        );
    }

    /// The intraday partition cache.
    pub fn intraday(&self) -> &Arc<chart::IntradayCache> {
        &self.intraday
    }

    /// The intraday flow panel's partition cache.
    pub fn flow_cache(&self) -> &flow_intraday::FlowCache {
        &self.flow
    }

    /// The collector's state directory (the first `--runtime-state`), if the server was given one.
    pub fn live_state(&self) -> Option<&Path> {
        self.live_state.as_deref()
    }

    /// The chart CVD pane's session-delta cache.
    pub(crate) fn deltas(&self) -> &chart::cvd::DeltaCache {
        &self.deltas
    }

    /// Warms the month index of both markets in the background (`serve`
    /// start), and builds each market's daily facts book beside it ([`d1_facts`] — it holds the
    /// months it reads itself, waiting for one the warmer is decoding) — never blocks the caller.
    pub fn spawn_warm(&self) {
        self.index.spawn_warm_all(chart::lake_root(&self.root));
        for market in ["KR", "US"] {
            self.spawn_d1_facts(market);
        }
    }
}

/// Warms, on its own thread, the process-wide readers the instrument page's first requests share
/// (`serve` start; desk saturation 2026-10-19: the overview took 10.7 s and the plan 21.1 s right
/// after a restart): the deployment (`outlook::shadow`, the plan's and the lists'), and per market
/// the stage-1 snapshot (`stock_analysis::read::UniverseCache`, the overview's and the report
/// data's) and the symbol master (`load_committed_cached`). Each is logged with its time, like the
/// rotation warm-up; a refusal is only logged — the request path reads it again as before. Never
/// blocks the caller.
pub fn spawn_warm_shared(store: Arc<Store>) {
    let spawned = std::thread::Builder::new()
        .name("surface-shared-warm".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            match super::outlook::shadow(store.runtime_config()) {
                Ok(_) => eprintln!(
                    "stock-surface: deployment warmed in {} ms",
                    started.elapsed().as_millis()
                ),
                Err(why) => eprintln!("stock-surface: deployment not warmed — {why}"),
            }
            let root = store.instrument().root().to_path_buf();
            let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
            let canonical = root.join("data").join(stock_analysis::CANONICAL_LAKE);
            for (market, id) in [
                ("KR", stock_domain::market::MarketId::Kr),
                ("US", stock_domain::market::MarketId::Us),
            ] {
                let started = std::time::Instant::now();
                match stock_analysis::read::UniverseCache::global().snapshot(&lake, market) {
                    Ok(Some(_)) => eprintln!(
                        "stock-surface: stage 1 {market} warmed in {} ms",
                        started.elapsed().as_millis()
                    ),
                    Ok(None) => {
                        eprintln!("stock-surface: stage 1 {market} not warmed (none committed)")
                    }
                    Err(why) => eprintln!("stock-surface: stage 1 {market} not warmed — {why}"),
                }
                let started = std::time::Instant::now();
                match stock_symbol::arrow_io::load_committed_cached(&canonical, id) {
                    Ok(_) => eprintln!(
                        "stock-surface: symbol master {market} warmed in {} ms",
                        started.elapsed().as_millis()
                    ),
                    Err(why) => {
                        eprintln!("stock-surface: symbol master {market} not warmed — {why}")
                    }
                }
            }
            // No instrument warm loop (FIX-1025 E16): the plan, outlook and scenario of a name the
            // runner does not hold are the premarket batch's (`prepared`), read from one file.
            let canonical = chart::lake_root(store.instrument().root());
            let seen =
                WARM_NAMES.map(|(market, _)| DailyWatch::new(daily_stamp(&canonical, market)));
            warm_market_books(&store);
            watch_daily_months(&store, &canonical, seen);
        });
    if let Err(why) = spawned {
        eprintln!("stock-surface: shared readers not warmed — no thread: {why}");
    }
}

/// The names whose page builds each market's shared books at `serve` start ([`warm_market_books`]):
/// listed, liquid, always in the lake.
const WARM_NAMES: [(&str, &str); 2] = [("KR", "005930"), ("US", "AAPL")];

/// The instrument page's market-wide books, built once on the warm thread (2026-10-29, after
/// install 20261029b: the first KR page after a restart took 61 s and the first US one 38 s — the
/// plan's price-basis book, KR 38.7 s / US 34.2 s, the F4 SEC book 13.5 s, the minute files' first
/// digest 14.5 s — while the next name opened in 2.4–2.8 s). One page of one name per market
/// ([`WARM_NAMES`]) — the plan, the head, the daily chart with its runner join and the one-minute
/// chart with the extended sessions, through the request path itself — builds every book they share
/// (price basis, F4 DART / SEC, investor flows, the basis ledger and lineage, the runner gate index,
/// the sealed lake files); each stays keyed by its own inputs, so a later request reads it only
/// while it holds. Not an instrument warm loop (FIX-1025 E16): the name's own answers are a
/// by-product. Runs beside the importer's first tick — the plan needs the name index only for the
/// display name. Each market's time is logged; nothing it reads is published.
fn warm_market_books(store: &Store) {
    for (market, symbol) in WARM_NAMES {
        warm_market_book(store, market, symbol);
    }
}

/// [`warm_market_books`] of one market, on `symbol`'s page.
fn warm_market_book(store: &Store, market: &str, symbol: &str) {
    let Ok(inst) = instrument(Some(market), Some(symbol)) else {
        return;
    };
    let started = std::time::Instant::now();
    let now = super::materializer::now_us();
    let root = store.instrument().root().to_path_buf();
    let names = store.names();
    let inputs = super::outlook::Inputs {
        config: store.runtime_config(),
        root: &root,
        names: &names,
    };
    let plan = super::symbol_plan::read(&inputs, store.instrument(), &inst, now).is_ok();
    let head = quick::read(store, &inst, now).is_ok();
    let flow = flow_intraday::flow_lake(store);
    let daily = chart::read_tf_page_anchored(
        store.instrument(),
        &inst,
        chart::Tf::D1,
        chart::DEFAULT_BARS,
        false,
        None,
        None,
        Some(&flow),
    )
    .map(|answer| chart::setups::join_runner(answer, store.runtime_config(), &inst))
    .is_ok();
    let minutes = chart::read_tf_page_anchored(
        store.instrument(),
        &inst,
        chart::Tf::M1,
        chart::DEFAULT_BARS,
        true,
        None,
        None,
        Some(&flow),
    )
    .is_ok();
    eprintln!(
        "stock-surface: {market} page books warmed on {symbol} in {} ms (plan {plan}, head {head}, daily {daily}, minutes {minutes})",
        started.elapsed().as_millis()
    );
}

/// How often the warm thread looks for a moved `D1` month or ledger ([`watch_daily_months`]).
const DAILY_WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// A move seen within this long of a market's last re-warm is part of a burst
/// ([`watch_daily_months`]): its re-warm waits for a look that sees nothing move.
const DAILY_BURST_GAP: std::time::Duration = std::time::Duration::from_secs(60);

/// The longest a burst's re-warm waits for a quiet look.
const DAILY_BURST_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// What a market's daily books are read from, as the watcher looks at it ([`daily_stamp`]):
/// each `period=YYYY-MM` `D1` month with the generation its `CURRENT` names, and the ledger's
/// committed key (`stock_analysis::price_basis::ledger_key`: the corporate actions, the break
/// verdicts and the symbol master). `None` = not readable on that look.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DailyStamp {
    months: Option<Vec<(String, u64)>>,
    ledger: Option<stock_analysis::price_basis::LedgerKey>,
}

/// The [`DailyStamp`] of `market` under the canonical lake `lake` now: one listing of its `D1`
/// months, one `CURRENT` read per month, and the ledger's partition listings.
fn daily_stamp(lake: &Path, market: &str) -> DailyStamp {
    let dir = lake
        .join(stock_stream::pipeline::BARS_DATASET)
        .join(format!("market={market}"))
        .join("tf=D1");
    let months = std::fs::read_dir(&dir).ok().and_then(|entries| {
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with("period="))
            .collect();
        names.sort_unstable();
        names
            .into_iter()
            .filter_map(
                |name| match stock_lake::layout::read_current(&dir.join(&name)) {
                    Ok(Some(generation)) => Some(Ok((name, generation))),
                    Ok(None) => None,
                    Err(_) => Some(Err(())),
                },
            )
            .collect::<Result<Vec<_>, ()>>()
            .ok()
    });
    let id = if market == "US" {
        stock_domain::market::MarketId::Us
    } else {
        stock_domain::market::MarketId::Kr
    };
    DailyStamp {
        months,
        ledger: stock_analysis::price_basis::ledger_key(lake, id).ok(),
    }
}

/// What moved from `was` to `now`, in a log's words.
fn daily_moves(was: &DailyStamp, now: &DailyStamp) -> String {
    let mut moved = Vec::new();
    if let (Some(was), Some(now)) = (&was.months, &now.months) {
        let held: BTreeMap<&str, u64> = was.iter().map(|(m, g)| (m.as_str(), *g)).collect();
        for (month, generation) in now {
            match held.get(month.as_str()) {
                Some(at) if at == generation => {}
                Some(at) => moved.push(format!("D1 {month} gen {at} -> {generation}")),
                None => moved.push(format!("D1 {month} new at gen {generation}")),
            }
        }
        let listed: BTreeSet<&str> = now.iter().map(|(m, _)| m.as_str()).collect();
        moved.extend(
            was.iter()
                .filter(|(month, _)| !listed.contains(month.as_str()))
                .map(|(month, _)| format!("D1 {month} gone")),
        );
    }
    if was.ledger != now.ledger {
        moved.push("ledger (corporate actions · break verdicts · symbol master)".to_owned());
    }
    if moved.len() > 3 {
        let more = moved.len() - 3;
        moved.truncate(3);
        moved.push(format!("{more} more"));
    }
    moved.join(", ")
}

/// One market as the watcher follows it ([`watch_daily_months`]).
struct DailyWatch {
    /// What it last saw.
    seen: DailyStamp,
    /// When its books were last re-warmed.
    warmed: Option<std::time::Instant>,
    /// Moves seen in a burst and not re-warmed yet: since when, and what.
    waiting: Option<(std::time::Instant, Vec<String>)>,
}

impl DailyWatch {
    fn new(seen: DailyStamp) -> DailyWatch {
        DailyWatch {
            seen,
            warmed: None,
            waiting: None,
        }
    }

    /// One look at `now`: what to re-warm for (`None` = nothing) — a move right away unless it
    /// is part of a burst (within [`DAILY_BURST_GAP`] of the last re-warm), whose moves are
    /// re-warmed together on the first look that sees nothing move or after
    /// [`DAILY_BURST_MAX_WAIT`].
    fn look(&mut self, now: DailyStamp) -> Option<String> {
        // A part that does not read on this look is no move: it is looked at again.
        let readable = now.months.is_some() && now.ledger.is_some();
        if readable && now != self.seen {
            let moved = daily_moves(&self.seen, &now);
            self.seen = now;
            let burst = self.warmed.is_some_and(|at| at.elapsed() < DAILY_BURST_GAP);
            if let Some((_, held)) = &mut self.waiting {
                held.push(moved);
            } else if burst {
                self.waiting = Some((std::time::Instant::now(), vec![moved]));
            } else {
                return Some(moved);
            }
            if self
                .waiting
                .as_ref()
                .is_some_and(|(since, _)| since.elapsed() < DAILY_BURST_MAX_WAIT)
            {
                return None;
            }
        }
        self.waiting.take().map(|(_, moved)| moved.join("; "))
    }
}

/// After the start's warm-up, the warm thread looks every [`DAILY_WATCH_EVERY`] at each market's
/// `D1` months and ledger ([`daily_stamp`]: one listing and one `CURRENT` read per month, the
/// ledger's partition listings; `seen` = what it last saw, read before the start's warm-up so a
/// commit during it counts). When one moved, what the move invalidated is warmed again, and only
/// that: the month index (`chart::D1Index::warm` — the months that moved decoded again, the
/// ledger read again when it moved, each moved month's lineage walk continued) and the plan's
/// price-basis book (`scenario::warm_basis` — the moved months' sources taken from the index, the
/// tickers a new ledger reaches read into the months that stood). Nothing else a page builds is
/// keyed by a `D1` month or the ledger — the head, the minute chart and the name's own answers are
/// not, and are no longer built here (2026-10-30: 13 US `D1` commits in two hours each rebuilt
/// AAPL's whole page, 2.5–7.9 s, the plan's `on_basis` 1.6 s of it; and the 20:40 KR
/// corporate-actions commit, which nothing watched, cost the next new name's plan 4.3 s). So the
/// first page after a commit finds its market's books current (2026-10-30 13:53 KST: the first KR
/// page after the 08:15 commit took 14.9 s, `chart_basis` 12.6 s and `on_basis` 9.1 s of one shared
/// rebuild). A move is re-warmed on the look that sees it; moves within [`DAILY_BURST_GAP`] of the
/// last re-warm are a burst, re-warmed together once a look sees nothing move
/// ([`DailyWatch::look`]). One market at a time on this one thread, each re-warm logged with its
/// times (a panic in one is caught and logged; the watcher stays); a commit during a re-warm is
/// seen on the next look.
fn watch_daily_months(store: &Store, lake: &Path, mut watched: [DailyWatch; 2]) -> ! {
    loop {
        std::thread::sleep(DAILY_WATCH_EVERY);
        for ((market, _), watch) in WARM_NAMES.iter().zip(watched.iter_mut()) {
            let Some(moved) = watch.look(daily_stamp(lake, market)) else {
                continue;
            };
            let started = std::time::Instant::now();
            // A re-warm that panics is logged and looked at again on the next commit; the
            // watcher stays.
            let rewarmed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store.instrument().index().warm(lake, market);
                let index_ms = started.elapsed().as_millis();
                // The lists' per-name daily facts of the moved listing, before anything else the
                // move invalidated: the candidate ledger reads them on every row (O-23).
                let facts_at = std::time::Instant::now();
                store.instrument().d1_facts().build(
                    store.instrument().index(),
                    lake,
                    market,
                    now_us().saturating_mul(1_000),
                );
                let facts_ms = facts_at.elapsed().as_millis();
                let at = std::time::Instant::now();
                let basis = match super::outlook::shadow(store.runtime_config()) {
                    Ok((shadow, _)) => super::scenario::warm_basis(
                        shadow.lake_root(),
                        if *market == "US" {
                            stock_domain::market::MarketId::Us
                        } else {
                            stock_domain::market::MarketId::Kr
                        },
                        now_us().saturating_mul(1_000),
                    )
                    .map(|reads| format!("{reads} D1 partitions read"))
                    .unwrap_or_else(|why| format!("not read — {why}")),
                    Err(why) => format!("not read — {why}"),
                };
                eprintln!(
                    "stock-surface: {market} {moved}: month index warmed in {index_ms} ms, daily facts in {facts_ms} ms, plan price basis in {} ms ({basis})",
                    at.elapsed().as_millis()
                );
            }));
            if rewarmed.is_err() {
                eprintln!(
                    "stock-surface: {market} {moved}: the re-warm panicked after {} ms — the next request builds what it needs",
                    started.elapsed().as_millis()
                );
            }
            watch.warmed = Some(std::time::Instant::now());
            // Counted after the re-warm: a tick that sees the move reads a warmed index.
            store
                .instrument()
                .daily_moves
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
    }
}

/// A validated instrument request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instrument {
    /// `KR` or `US`.
    pub market: &'static str,
    /// The venue symbol, upper-cased.
    pub symbol: String,
}

/// `market` + `symbol` of a request, or `422`.
pub fn instrument(market: Option<&str>, symbol: Option<&str>) -> Result<Instrument, Refused> {
    let market = match market {
        Some("KR") => "KR",
        Some("US") => "US",
        _ => {
            return Err(Refused::Invalid(
                "INVALID_MARKET",
                "market 은 KR 또는 US".into(),
            ));
        }
    };
    let symbol = symbol
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_uppercase();
    let valid = !symbol.is_empty()
        && symbol.len() <= SYMBOL_MAX
        && !symbol.starts_with('.')
        && symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(Refused::Invalid(
            "INVALID_SYMBOL",
            format!("symbol 은 영문·숫자·. _ - 1–{SYMBOL_MAX}자"),
        ));
    }
    Ok(Instrument { market, symbol })
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

/// The last value of `key` (a repeated parameter keeps its last value).
pub fn last<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// One request-time read: the store, the query pairs and the request's clock.
pub(super) type Reader = fn(&Store, &[(String, String)], i64) -> Answer;

/// One normalized read request ([`read_model_in`]): the schema and the query pairs, stably sorted
/// by name — the order of one name's values (whose last one counts, [`last`]) is kept.
type ReadKey = (&'static str, &'static str, Vec<(String, String)>);

/// The read requests computing now (`blocking::Pool::run_shared`).
fn read_flights() -> &'static super::blocking::Flights<ReadKey, Result<Published, Refused>> {
    static FLIGHTS: std::sync::LazyLock<
        super::blocking::Flights<ReadKey, Result<Published, Refused>>,
    > = std::sync::LazyLock::new(super::blocking::Flights::new);
    &FLIGHTS
}

/// Reads off the async threads and answers with the §14 envelope.
pub(super) async fn read_model(
    state: AppState,
    query: QueryPairs,
    headers: HeaderMap,
    kind: &'static str,
    schema: &'static str,
    read: Reader,
) -> Response {
    read_model_in(
        super::blocking::reads(),
        state,
        query,
        headers,
        kind,
        schema,
        read,
    )
    .await
}

/// [`read_model`] in `pool` (the instrument page's heavy reads: `blocking::heavy`), identical
/// concurrent requests sharing one computation (`blocking::Pool::run_shared`) — each answered
/// with its own headers (`ETag`, encoding).
pub(super) async fn read_model_in(
    pool: &'static super::blocking::Pool,
    state: AppState,
    query: QueryPairs,
    headers: HeaderMap,
    kind: &'static str,
    schema: &'static str,
    read: Reader,
) -> Response {
    let pairs = match query {
        Ok(Query(pairs)) => pairs,
        Err(_) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "INVALID_QUERY",
                "query string is not form-encoded",
            );
        }
    };
    let mut normalized = pairs.clone();
    normalized.sort_by(|a, b| a.0.cmp(&b.0));
    // The request a slow read's parts are about (`blocking::Parts`): its sorted query.
    let subject = normalized
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let key = (kind, schema, normalized);
    let store = Arc::clone(&state.store);
    let task = pool
        .run_shared(read_flights(), key, schema, move || {
            // The read against its envelope (serialized body, `ETag`): which of the two is slow.
            let mut parts = super::blocking::Parts::new(schema, subject);
            let now = now_us();
            let answer = read(&store, &pairs, now);
            parts.mark("read");
            answer.map(|(data, files)| {
                let published = Published::build_kind(
                    kind,
                    schema,
                    &data,
                    &files,
                    now,
                    String::new(),
                    Effort::Dynamic,
                );
                parts.mark("publish");
                published
            })
        })
        .await;
    match task.as_deref() {
        Ok(Ok(published)) => respond(published, &headers),
        Ok(Err(Refused::Invalid(code, message))) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, message)
        }
        Ok(Err(Refused::NotFound(message))) => {
            json_error(StatusCode::NOT_FOUND, "INSTRUMENT_NOT_FOUND", message)
        }
        Ok(Err(Refused::Unavailable(message))) => {
            let mut response = json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "INSTRUMENT_READ_RETRY",
                message,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        Err(denied) => denied.response(),
    }
}

async fn overview_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model_in(
        super::blocking::heavy(),
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        INSTRUMENT_OVERVIEW,
        |store, pairs, _| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            let section = overview::Section::parse(last(pairs, "section"))?;
            // The stored analysis against the lake facts the route adds (`blocking::Parts`; the
            // analysis' own steps are its own line, `overview.read_with`).
            let mut parts = super::blocking::Parts::new(
                "overview.route",
                format!("{}:{}", inst.market, inst.symbol),
            );
            parts.note("section", serde_json::json!(section.code()));
            let (mut data, mut files) = overview::read_joined(
                store.instrument().root(),
                &store.names(),
                &store.semantic(),
                &inst,
                section,
            )?;
            parts.mark("read_joined");
            let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
            lake_facts(
                store.instrument(),
                &inst,
                section,
                now_ns,
                &mut data,
                &mut files,
            );
            parts.mark("lake_facts");
            // ② news v1: each article's late-article mark, from the lake's bars (lead 46).
            if section == overview::Section::News {
                chart::news_late::stamp_section(store.instrument(), &inst, now_ns, &mut data);
                parts.mark("news_late");
            }
            Ok((data, files))
        },
    )
    .await
}

/// The lake facts judged at the instrument's as-of session — the market-local date of its newest
/// daily bar knowable at `now_ns` ([`chart::knowable_session`]), the session the runner's screen
/// reads: the 종합 tab's `observed_tags` ([`observed_tags`]) and the 재무 tab's
/// `selection_quality` marked with it ([`selection::mark_session`]). They need the bars index, so
/// the route adds them beside the stored analysis.
pub fn lake_facts(
    reads: &InstrumentReads,
    inst: &Instrument,
    section: overview::Section,
    now_ns: i64,
    data: &mut serde_json::Value,
    files: &mut Vec<super::envelope::SourceFile>,
) {
    if !matches!(
        section,
        overview::Section::Overview | overview::Section::Financials
    ) {
        return;
    }
    let Some(body) = data
        .get_mut("body")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    let session = chart::knowable_session(reads, inst.market, &inst.symbol, now_ns);
    if section == overview::Section::Overview {
        let (block, file) = observed_tags::read(reads.root(), inst, &session, now_ns);
        body.insert("observed_tags".into(), block);
        files.push(file);
    } else if let Some(block) = body.get_mut("selection_quality") {
        selection::mark_session(block, &session);
    }
}

async fn chart_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model_in(
        super::blocking::heavy(),
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        INSTRUMENT_CHART,
        |store, pairs, _| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            let tf = chart::check_tf(last(pairs, "tf"))?;
            let limit = chart::parse_limit(last(pairs, "limit"))?;
            let ext = chart::check_ext(last(pairs, "ext"))?;
            let before = chart::parse_before(last(pairs, "before"))?;
            let avwap_anchor = chart::parse_avwap_anchor(last(pairs, "avwap_anchor"))?;
            // The bars' read against the runner join (`blocking::Parts`; the read's own steps are
            // its own line, `chart.read_daily` / `chart.read_intraday`).
            let mut parts = super::blocking::Parts::new(
                "chart.route",
                format!("{}:{}", inst.market, inst.symbol),
            );
            parts.note("tf", serde_json::json!(tf.code()));
            let flow = flow_intraday::flow_lake(store);
            parts.mark("flow_lake");
            let page = chart::read_tf_page_anchored(
                store.instrument(),
                &inst,
                tf,
                limit,
                ext,
                before,
                avwap_anchor,
                Some(&flow),
            );
            parts.mark("read_tf_page_anchored");
            let joined = page
                .map(|answer| chart::setups::join_runner(answer, store.runtime_config(), &inst));
            parts.mark("join_runner");
            joined
        },
    )
    .await
}

async fn bot_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::runtime::SOURCE_KIND,
        RUNTIME_INSTRUMENT,
        |store, pairs, now| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            bot::read_with(
                store.runtime_config(),
                &store.names(),
                &inst,
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

async fn sell_slot_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::runtime::SOURCE_KIND,
        sell_slot::SELL_SLOT,
        |store, pairs, now| sell_slot::read(store.runtime_config(), pairs, now),
    )
    .await
}

async fn quick_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        COMPOSITE_KIND,
        SYMBOL_QUICK,
        |store, pairs, now| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            quick::read(store, &inst, now)
        },
    )
    .await
}

async fn order_preview_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        COMPOSITE_KIND,
        order_preview::ORDER_PREVIEW,
        |store, pairs, now| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            order_preview::read(store, &inst, pairs, now)
        },
    )
    .await
}

async fn research_history_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        COMPANY_RESEARCH_HISTORY,
        |store, pairs, _| {
            let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            let query = research_history::Query::parse(pairs)?;
            research_history::read(store.instrument().root(), &inst, &query)
        },
    )
    .await
}

async fn fund_holders_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        nport::STOCK_HOLDERS,
        nport::read_holders,
    )
    .await
}

async fn fund_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        nport::FUND,
        nport::read_fund,
    )
    .await
}

async fn fund_overlap_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        nport::FUND_OVERLAP,
        nport::read_overlap,
    )
    .await
}

async fn fund_positioning_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        nport::FUND_POSITIONING,
        nport::read_positioning,
    )
    .await
}

/// Instrument routes, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/instrument", get(overview_route))
        .route("/api/v1/instrument/chart", get(chart_route))
        .route("/api/v1/instrument/quick", get(quick_route))
        .route("/api/v1/instrument/order-preview", get(order_preview_route))
        .route(
            "/api/v1/instrument/research/history",
            get(research_history_route),
        )
        .route("/api/v1/runtime/instrument", get(bot_route))
        .route("/api/v1/runtime/sell-slots", get(sell_slot_route))
        .route("/api/v1/instrument/fund-holders", get(fund_holders_route))
        .route("/api/v1/instrument/fund", get(fund_route))
        .route("/api/v1/instrument/fund-overlap", get(fund_overlap_route))
        .route(
            "/api/v1/atlas/fund-positioning",
            get(fund_positioning_route),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_grammar_is_the_producer_file_grammar() {
        assert_eq!(
            instrument(Some("US"), Some(" nvda ")).unwrap().symbol,
            "NVDA"
        );
        assert_eq!(instrument(Some("KR"), Some("005930")).unwrap().market, "KR");
        for bad in ["", ".x", "../x", "a/b", "a\\b", "ABCDEFGHIJKLMNOPQ", "삼성"] {
            assert!(instrument(Some("KR"), Some(bad)).is_err(), "{bad}");
        }
        assert!(instrument(Some("JP"), Some("7203")).is_err());
        assert!(instrument(None, Some("7203")).is_err());
    }

    /// The daily watcher re-warms a move on the look that sees it; moves soon after a re-warm are
    /// a burst, re-warmed together on the first look that sees nothing move; a part that does not
    /// read is no move.
    #[test]
    fn the_daily_watcher_rewarms_a_move_at_once_and_a_burst_once() {
        let stamp = |generation: u64, ledger: u64| DailyStamp {
            months: Some(vec![
                ("period=2026-09".to_owned(), 7),
                ("period=2026-10".to_owned(), generation),
            ]),
            ledger: Some((
                vec![("market=KR/period=2026".to_owned(), ledger)],
                vec![],
                vec![],
            )),
        };
        let mut watch = DailyWatch::new(stamp(746, 22));
        assert_eq!(watch.look(stamp(746, 22)), None, "nothing moved");
        assert_eq!(
            watch.look(stamp(747, 22)).as_deref(),
            Some("D1 period=2026-10 gen 746 -> 747"),
            "a move, re-warmed at once"
        );
        watch.warmed = Some(std::time::Instant::now());
        assert_eq!(watch.look(stamp(748, 22)), None, "a burst waits");
        assert_eq!(watch.look(stamp(749, 23)), None, "the burst goes on");
        assert_eq!(
            watch.look(stamp(749, 23)).as_deref(),
            Some(
                "D1 period=2026-10 gen 747 -> 748; D1 period=2026-10 gen 748 -> 749, ledger (corporate actions · break verdicts · symbol master)"
            ),
            "a quiet look re-warms the burst once"
        );
        assert_eq!(watch.look(stamp(749, 23)), None);
        let unreadable = DailyStamp {
            months: None,
            ..stamp(749, 23)
        };
        assert_eq!(watch.look(unreadable), None, "not read is no move");
        assert_eq!(watch.look(stamp(749, 23)), None);
    }
}
