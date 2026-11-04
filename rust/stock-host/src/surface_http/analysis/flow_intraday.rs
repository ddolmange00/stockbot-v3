//! `ui.instrument_flow_intraday.v1` — one instrument's intraday order flow (`plan/impl/DESK-1018.md`
//! §3.5, contract C6): `GET /api/v1/instrument/flow-intraday?market=&symbol=`, read on request from
//! the collector's lake datasets, KR and US at the same depth where the market has the source.
//!
//! | block | read from | KR | US |
//! |---|---|---|---|
//! | `investor` | `investor_intraday.v1` (one partition a session, every polled target — `stock_stream::investor_intraday`) | foreign brokers' net (`FHKST644400C0`), program net (`FHPPG04650101`), the brokers' provisional estimate (`HHPTJ04160200`) | not supported by the market (DESK-1018 §2.4 — no public source of US investor types) |
//! | `strength` | `trade_flow.v1` (per second, the instrument's bucket — `stock_stream::flow`) | 체결강도 per minute (the feed's own CTTR, the minute's last) and aggressor volumes | aggressor volumes from the feed's cumulative buy/sell steps (`BIVL_ASVL_DELTA`, `[U]`) |
//! | `large_prints` | `trade_prints_large.v1` (the instrument's bucket — `stock_stream::large_prints`) | the socket's large prints, newest first | the same |
//! | `depth` | `quotes.v3` (the instrument's bucket — `stock_stream::quotes`) | total resting size per minute and its change, the ten-level change heatmap | level one only (KIS free range) — no ladder |
//! | `short_volume` | — | not part of this panel | FINRA Reg SHO daily short volume: the source is stopped (terms) — the stop reason, never a value |
//!
//! # Which session
//!
//! Each block reads the newest market-local date, today or up to [`LOOKBACK_DAYS`] before it,
//! that has a committed partition — outside the session it shows the last session's facts, says
//! which (`date`) and is `CLOSED`. A row is used only once received by the request's instant, and
//! of each key the highest revision received by then.
//!
//! # Streamed or not
//!
//! Large prints and the ten-level book exist only for an instrument the socket carries (the HOT
//! set). Whether it does is read from the instrument's own `quotes` rows of the date, never from a
//! list: a row from the socket (`source_id` other than the REST tape's) means streamed; only REST
//! tape rows mean `NOT_STREAMED` — the panel says so instead of "no large print".
//!
//! # Units (as the collector states them)
//!
//! Shares are integers. The program amounts (`FHPPG04650101` `whol_smtn_*_tr_pbmn`) are **원
//! (KRW)**: KIS's examples do not state the unit, so it was measured on the stored rows
//! ([`PROGRAM_AMOUNT_BASIS`] — amount ÷ shares is the row's own price, not a millionth of it). A
//! program line carries the verbatim text (`net_amount_raw`, as before) and the integers in won
//! (`*_amount_krw`); the block says `amount_unit: "KRW"` with that basis. The estimate's slot is the
//! brokers' input code `bsop_hour_gb`, not a clock (the receipt is its time).
//!
//! # Cost (`plan/UI.md` §11 budget)
//!
//! Every request probes each block's `CURRENT` (a few bytes, up to [`LOOKBACK_DAYS`] dates) and
//! decodes a partition again only when its generation moved ([`FlowCache`]): in the session the
//! collector commits often, so a poll every 15 s decodes the instrument's own rows of its `quotes`
//! bucket and of the session's `investor_intraday` (`read_committed_*_of`: only the instrument's
//! rows are decoded into rows) and its `trade_flow` bucket once per moved generation. The answer
//! is bounded: [`TAPE_ROWS`] prints with the cut counted, [`HEAT_MINUTES`] heatmap minutes, one row
//! a minute of the session otherwise. It carries no request clock, so an unchanged answer is a
//! `304`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{Days, NaiveDate};
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::flow::{FlowRow, SIDE_BIVL_ASVL_DELTA, TRADE_FLOW_DATASET, read_committed_flow};
use stock_stream::investor_intraday::{
    INVESTOR_INTRADAY_DATASET, InvestorIntradayRow, investor_partition,
    read_committed_investor_intraday_of, rows_as_of,
};
use stock_stream::large_prints::{
    LargePrintRow, RELATIVE_MIN_PRINTS, RELATIVE_MULTIPLE, TRADE_PRINTS_LARGE_DATASET, floor_of,
    read_committed_large_prints,
};
use stock_stream::quotes::{
    LADDER_LEVELS, QUOTES_DATASET, QuoteRow, quotes_partition, read_committed_quotes_of,
};
use stock_stream::tape::TAPE_SOURCE_ID;

use super::Instrument;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::Answer;

/// `ui.instrument_flow_intraday.v1`.
pub const FLOW_INTRADAY: &str = "ui.instrument_flow_intraday.v1";
/// Market-local dates looked back for a committed partition (a long holiday).
pub const LOOKBACK_DAYS: u64 = 7;
/// Large prints served, newest first (the rest counted in `cut`).
pub const TAPE_ROWS: usize = 100;
/// Minutes of the depth heatmap (the newest).
pub const HEAT_MINUTES: usize = 60;
/// The investor poll is stale in the session past two of its periods (`INVESTOR_POLL_PERIOD`
/// 5 min).
const INVESTOR_STALE_NS: i64 = 2 * 300 * 1_000_000_000;
/// Entries kept per dataset in [`FlowCache`].
const CACHE_ENTRIES: usize = 24;
const MINUTE_NS: i64 = 60_000_000_000;
/// The lake root of the collector's datasets, repository-relative.
const LAKE_REL: &str = "data/lake/canonical";

/// Decoded partitions kept between requests, keyed by partition (and symbol for the book digest
/// and the investor rows — one instrument's rows of the partition), each with the generation it
/// was read at.
#[derive(Debug, Default)]
pub struct FlowCache {
    held: Mutex<Held>,
}

#[derive(Debug, Default)]
struct Held {
    investor: BTreeMap<String, (u64, Arc<Vec<InvestorIntradayRow>>)>,
    flow: BTreeMap<String, (u64, Arc<Vec<FlowRow>>)>,
    prints: BTreeMap<String, (u64, Arc<Vec<LargePrintRow>>)>,
    book: BTreeMap<String, (u64, Arc<BookDigest>)>,
}

impl FlowCache {
    /// Entries and rows of each kept map (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): the
    /// investor, flow and print rows by count and their shallow bytes, the book digests by
    /// minutes.
    pub fn census(&self) -> serde_json::Value {
        fn rows<T>(map: &BTreeMap<String, (u64, Arc<Vec<T>>)>) -> serde_json::Value {
            let rows: usize = map.values().map(|(_, rows)| rows.len()).sum();
            serde_json::json!({
                "entries": map.len(),
                "rows": rows,
                "shallow_bytes": rows * std::mem::size_of::<T>(),
            })
        }
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        serde_json::json!({
            "investor": rows(&held.investor),
            "flow": rows(&held.flow),
            "prints": rows(&held.prints),
            "book": {
                "entries": held.book.len(),
                "minutes": held.book.values().map(|(_, book)| book.minutes.len()).sum::<usize>(),
            },
        })
    }
}

/// Which of [`Held`]'s maps a cached read uses.
type Pick<T> = fn(&mut Held) -> &mut BTreeMap<String, (u64, Arc<T>)>;

/// The cached entry of `key` at `generation`, or `load()` it and keep it (the lock is not held
/// while loading).
fn cached<T>(
    cache: &FlowCache,
    pick: Pick<T>,
    key: &str,
    generation: u64,
    load: impl FnOnce() -> Result<Option<T>, String>,
) -> Result<Option<Arc<T>>, String> {
    {
        let mut held = cache.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((kept, value)) = pick(&mut held).get(key)
            && *kept == generation
        {
            return Ok(Some(Arc::clone(value)));
        }
    }
    let Some(value) = load()? else {
        return Ok(None);
    };
    let value = Arc::new(value);
    let mut held = cache.held.lock().unwrap_or_else(PoisonError::into_inner);
    let map = pick(&mut held);
    map.insert(key.to_string(), (generation, Arc::clone(&value)));
    while map.len() > CACHE_ENTRIES {
        let Some(first) = map.keys().next().cloned() else {
            break;
        };
        map.remove(&first);
    }
    Ok(Some(value))
}

/// The newest date (today, then back) whose partition of `dataset` has a `CURRENT`:
/// `(date, partition, generation)`.
fn newest_partition(
    lake: &Path,
    dataset: &str,
    today: NaiveDate,
    partition_of: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Option<(String, String, u64)>, String> {
    for back in 0..=LOOKBACK_DAYS {
        let Some(day) = today.checked_sub_days(Days::new(back)) else {
            break;
        };
        let date = day.to_string();
        let partition = partition_of(&date)?;
        let dir = layout::partition_dir(lake, dataset, &partition)
            .map_err(|error| format!("{dataset} {partition}: {error}"))?;
        match layout::read_current(&dir) {
            Ok(Some(generation)) => return Ok(Some((date, partition, generation))),
            Ok(None) => {}
            Err(error) => return Err(format!("{dataset} {partition}: CURRENT {error}")),
        }
    }
    Ok(None)
}

fn iso(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

/// `HH:MM` of `ns` in the market's local time.
fn hm(market: MarketId, ns: i64) -> String {
    local_datetime(ns, market_tz(market))
        .format("%H:%M")
        .to_string()
}

/// A verbatim integer text as a number; `None` for anything else.
fn int_of(text: Option<&String>) -> Option<i64> {
    text.and_then(|text| text.replace(',', "").parse::<i64>().ok())
}

/// The market's `ui.market_session.v1` state now.
fn session_state(store: &Store, market: &str, now_ns: i64) -> Option<String> {
    let (data, _) = crate::surface_http::market_session::read(store.runtime_config(), now_ns);
    data["markets"]
        .as_array()?
        .iter()
        .find(|m| m["market"] == market)?["state"]
        .as_str()
        .map(str::to_string)
}

/// Whether the session is the regular one (the sweep's rule, `atlas::intraday::in_session`).
fn in_session(state: Option<&str>) -> bool {
    crate::surface_http::atlas::intraday::in_session(state)
}

/// Where the collector's intraday datasets are: its lake and bucket count as the deployment names
/// them (the runner's own book source, [`quotes_lake`]) — `basis`
/// `SHADOW_CONFIG` — or, without a deployment, the repository's default (`DEFAULT`, and `note`
/// says so). Read by this panel and the chart's CVD (`chart::cvd`).
pub struct FlowLake {
    /// The lake root.
    pub root: std::path::PathBuf,
    /// Hash buckets of the intraday partitions.
    pub buckets: u16,
    /// `SHADOW_CONFIG` or `DEFAULT`.
    pub basis: &'static str,
    /// Why the default was assumed.
    pub note: Option<String>,
}

/// The deployment's quotes lake and its bucket count (`runner.quotes` of the first
/// `--shadow-config`, source `LAKE`), or why none is named — also where the desk reads a held
/// symbol's `OHLCV.S1` prints (`runtime::display`, `TRADE`). The file (1.4 MB on 2026-10-29) is
/// parsed once per stamp — its path, length and modified time, the rule the deployment's other
/// readers keep it by (`outlook::shadow`, `InstrumentMap::load_cached`) — not once per answer
/// with a held lot.
pub(crate) fn quotes_lake(
    config: &crate::surface_http::runtime::RuntimeConfig,
) -> Result<(std::path::PathBuf, u16), String> {
    type Stamp = (std::path::PathBuf, u64, std::time::SystemTime);
    static KEPT: Mutex<Option<(Stamp, (std::path::PathBuf, u16))>> = Mutex::new(None);
    let path = config.shadow_configs.first().ok_or_else(|| {
        "배포 설정(--shadow-config)이 없어 quotes lake 경로가 정해지지 않음".to_string()
    })?;
    // Read before the file, so a write after it moves the stamp the next read compares.
    let stamp: Option<Stamp> = std::fs::metadata(path)
        .ok()
        .and_then(|meta| Some((path.clone(), meta.len(), meta.modified().ok()?)));
    if let Some(stamp) = &stamp
        && let Some((_, found)) = KEPT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|(kept, _)| kept == stamp)
    {
        return Ok(found.clone());
    }
    let found = quotes_lake_read(path)?;
    if let Some(stamp) = stamp {
        *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some((stamp, found.clone()));
    }
    Ok(found)
}

/// [`quotes_lake`] read from the file at `path`.
fn quotes_lake_read(path: &std::path::Path) -> Result<(std::path::PathBuf, u16), String> {
    let doc: serde_json::Value = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| format!("배포 설정 {} 를 읽지 못함", path.display()))?;
    let quotes = &doc["runner"]["quotes"];
    match (
        quotes["source"].as_str(),
        quotes["lake_root"].as_str(),
        quotes["buckets"]
            .as_u64()
            .and_then(|b| u16::try_from(b).ok()),
    ) {
        (Some("LAKE"), Some(root), Some(buckets)) => Ok((std::path::PathBuf::from(root), buckets)),
        _ => Err("배포 설정이 quotes lake(runner.quotes, source LAKE)를 지정하지 않음".to_string()),
    }
}

/// [`FlowLake`] of the deployment `store` serves.
pub(crate) fn flow_lake(store: &Store) -> FlowLake {
    match quotes_lake(store.runtime_config()) {
        Ok((root, buckets)) => FlowLake {
            root,
            buckets,
            basis: "SHADOW_CONFIG",
            note: None,
        },
        Err(why) => FlowLake {
            root: store.instrument().root().join(LAKE_REL),
            buckets: INTRADAY_DEFAULT_BUCKETS,
            basis: "DEFAULT",
            note: Some(format!(
                "{why} — 저장소 기본 lake({LAKE_REL})와 기본 버킷 {INTRADAY_DEFAULT_BUCKETS} 을 가정"
            )),
        },
    }
}

/// The committed `trade_flow` rows of one partition (the [`FlowCache`] entry of its generation).
fn flow_partition(
    lake: &Path,
    cache: &FlowCache,
    partition: &str,
    generation: u64,
) -> Result<Option<Arc<Vec<FlowRow>>>, String> {
    let root = lake.to_path_buf();
    cached(
        cache,
        |held| &mut held.flow,
        partition,
        generation,
        || {
            let committed =
                read_committed_flow(&root, partition).map_err(|error| error.to_string())?;
            let Some(committed) = committed else {
                return Ok(None);
            };
            if !committed.quarantined.is_empty() {
                return Err(format!(
                    "검증되지 않은 파일 — {}",
                    committed.quarantined.join("; ")
                ));
            }
            Ok(Some(committed.rows))
        },
    )
}

/// Of each second of `symbol` on the market-local `date`, the `trade_flow` row of the highest
/// revision received by `now_ns`, oldest first — `Ok(None)` when the date has no committed
/// partition for the symbol's bucket. Shares the panel's [`FlowCache`].
pub(crate) fn flow_seconds(
    lake: &FlowLake,
    cache: &FlowCache,
    market: MarketId,
    symbol: &str,
    date: &str,
    now_ns: i64,
) -> Result<Option<Vec<FlowRow>>, String> {
    let partition =
        quotes_partition(market, date, symbol, lake.buckets).map_err(|error| error.to_string())?;
    let dir = layout::partition_dir(&lake.root, TRADE_FLOW_DATASET, &partition)
        .map_err(|error| format!("trade_flow {partition}: {error}"))?;
    let generation = match layout::read_current(&dir) {
        Ok(Some(generation)) => generation,
        Ok(None) => return Ok(None),
        Err(error) => return Err(format!("trade_flow {partition}: CURRENT {error}")),
    };
    let Some(rows) = flow_partition(&lake.root, cache, &partition, generation)? else {
        return Ok(None);
    };
    let mut best: BTreeMap<i64, &FlowRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == symbol && row.pit_available_at_ns <= now_ns)
    {
        if best
            .get(&row.ts_ns)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(row.ts_ns, row);
        }
    }
    Ok(Some(best.into_values().cloned().collect()))
}

/// `GET /api/v1/instrument/flow-intraday` (module doc).
pub fn read(store: &Store, inst: &Instrument, now_us: i64) -> Answer {
    // Each block's share of a slow read (`blocking::Parts`, `SLOW_PARTS`).
    let mut timing = crate::surface_http::blocking::Parts::new(
        "flow_intraday.read",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let now_ns = now_us.saturating_mul(1_000);
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let FlowLake {
        root: lake,
        buckets,
        basis: lake_basis,
        note: lake_note,
    } = flow_lake(store);
    let cache = store.instrument().flow_cache();
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    timing.mark("flow_lake");
    let state = session_state(store, inst.market, now_ns);
    let live = in_session(state.as_deref());
    timing.mark("session_state");
    let ctx = Ctx {
        lake: &lake,
        buckets,
        cache,
        market,
        symbol: &inst.symbol,
        today,
        now_ns,
        live,
        state: state.as_deref(),
    };
    let book = book_block(&ctx);
    let streamed = book.streamed;
    timing.mark("book");
    let mut gaps = Vec::new();
    let investor = if market == MarketId::Kr {
        let block = investor_block(&ctx);
        timing.mark("investor");
        block
    } else {
        gaps.push(json!({
            "field": "investor",
            "code": "DESK_FLOW_NOT_IN_MARKET",
            "reason": "미장 투자자 유형별(개인·외국인·기관) 장중 수급 — 시장에 공개 1차 원천이 없음(KIS 해외 TR 에 투자자 TR 없음, DESK-1018 §2.4)",
        }));
        json!({
            "status": "NOT_IN_MARKET",
            "blank_reason": blank::not_applicable("미장은 투자자 유형별 장중 수급 원천이 없음 — 시장이 공개하지 않음"),
        })
    };
    let strength = strength_block(&ctx);
    timing.mark("strength");
    let prints = prints_block(&ctx, streamed);
    timing.mark("prints");
    let short_volume = if market == MarketId::Us {
        gaps.push(json!({
            "field": "short_volume",
            "code": "DESK_FLOW_SOURCE_STOPPED",
            "reason": crate::surface_http::refdata::FINRA_STOPPED,
        }));
        json!({
            "status": "SOURCE_STOPPED",
            "blank_reason": blank::not_ready(crate::surface_http::refdata::FINRA_STOPPED, None, None, ""),
        })
    } else {
        json!({
            "status": "NOT_IN_PANEL",
            "blank_reason": blank::not_applicable("국장 공매도는 이 장중 패널의 줄이 아님 — 미장 Reg SHO 일 공매도량 자리(국장 장중 공매도 원천 수집 없음)"),
        })
    };
    if streamed == Some(false) {
        gaps.push(json!({
            "field": "large_prints",
            "code": "DESK_FLOW_NOT_STREAMED",
            "reason": "이 종목은 실시간 소켓에 없음(REST 호가 테이프만) — 대량체결·10단 호가 변화는 소켓 종목(HOT)만",
        }));
    }
    let summary = summary_of(&investor, &strength, &prints);
    let data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "session_state": state,
        "in_session": live,
        "summary": summary,
        "investor": investor,
        "strength": strength,
        "large_prints": prints,
        "depth": book.block,
        "short_volume": short_volume,
        "gaps": gaps,
        "rules": rules(market),
    });
    let mut data = data;
    if data["session_state"].is_null() {
        data["session_state_blank_reason"] = blank::unjudgeable(
            "배포 설정의 거래소 달력이 이 시장의 세션 상태를 답하지 않음",
            "ui.market_session.v1",
            "세션 상태 없음",
        );
    }
    data["lake"] = json!({ "root_basis": lake_basis, "buckets": buckets });
    let files = vec![SourceFile {
        name: "lake_canonical_flow",
        path: format!(
            "{} (quotes · trade_flow · trade_prints_large · investor_intraday)",
            lake.display()
        ),
        mtime: None,
        status: SourceStatus::Ok,
        blank_reason: lake_note,
    }];
    timing.mark("assemble");
    Ok((data, files))
}

struct Ctx<'a> {
    lake: &'a Path,
    cache: &'a FlowCache,
    market: MarketId,
    symbol: &'a str,
    today: NaiveDate,
    now_ns: i64,
    live: bool,
    state: Option<&'a str>,
    /// Hash buckets of the intraday partitions (the deployment's `runner.quotes.buckets`).
    buckets: u16,
}

impl Ctx<'_> {
    /// `CLOSED` outside the session or for an older date, else `LIVE`.
    fn status(&self, date: &str) -> &'static str {
        if self.live && date == self.today.to_string() {
            "LIVE"
        } else {
            "CLOSED"
        }
    }

    fn closed_reason(&self, date: &str) -> Option<String> {
        (self.status(date) == "CLOSED").then(|| {
            format!(
                "정규장 밖({}) — {date} 세션의 기록",
                self.state.map_or(
                    "세션 상태 입력 없음",
                    crate::surface_http::market_session::state_word
                )
            )
        })
    }

    fn bucket_partition(&self, date: &str) -> Result<String, String> {
        quotes_partition(self.market, date, self.symbol, self.buckets)
            .map_err(|error| error.to_string())
    }
}

fn lake_error(what: &str, why: &str) -> Value {
    json!({
        "status": "ERROR",
        "blank_reason": blank::error(format!("{what} 를 읽지 못함"), what, why, None),
    })
}

fn absent(text: String) -> Value {
    json!({ "status": "NOT_READY", "blank_reason": blank::not_ready(text, None, None, "") })
}

// ── investor (KR) ────────────────────────────────────────────────────────────

fn investor_block(ctx: &Ctx<'_>) -> Value {
    let found = newest_partition(
        ctx.lake,
        INVESTOR_INTRADAY_DATASET,
        ctx.today,
        &|date: &str| investor_partition(MarketId::Kr, date).map_err(|error| error.to_string()),
    );
    let (date, partition, generation) = match found {
        Ok(Some(found)) => found,
        Ok(None) => {
            return absent(format!(
                "investor_intraday 구획 없음(최근 {LOOKBACK_DAYS}일) — 이 데이터셋을 쓰는 수집기 릴리스가 설치 전이거나 정규장 폴링이 아직 돌지 않음"
            ));
        }
        Err(why) => return lake_error("investor_intraday", &why),
    };
    let lake = ctx.lake.to_path_buf();
    // The instrument's own rows of the session (every revision): the key of `rows_as_of` holds
    // the instrument, so its rows as of now are the whole session's as of now cut to it
    // (2026-10-30: every request took the latest revision of all 273 k rows of every polled
    // instrument, cloning four strings a row, then kept one name's — a repeated KR panel request
    // still took ~1 s).
    let key = format!("{partition}#{}", ctx.symbol);
    let rows = cached(
        ctx.cache,
        |held| &mut held.investor,
        &key,
        generation,
        || {
            let committed = read_committed_investor_intraday_of(&lake, &partition, ctx.symbol)
                .map_err(|error| error.to_string())?;
            let Some(committed) = committed else {
                return Ok(None);
            };
            if !committed.quarantined.is_empty() {
                return Err(format!(
                    "검증되지 않은 파일 — {}",
                    committed.quarantined.join("; ")
                ));
            }
            Ok(Some(committed.rows))
        },
    );
    let rows = match rows {
        Ok(Some(rows)) => rows,
        Ok(None) => return absent("investor_intraday 구획이 읽는 사이 사라짐".to_string()),
        Err(why) => return lake_error("investor_intraday", &why),
    };
    let mine: Vec<InvestorIntradayRow> = rows_as_of(&rows, ctx.now_ns)
        .into_iter()
        .filter(|row| row.instrument_id == ctx.symbol)
        .collect();
    if mine.is_empty() {
        return json!({
            "status": "NOT_READY",
            "date": date,
            "blank_reason": blank::not_ready(
                format!("{date} 장중 수급 폴링 대상에 이 종목이 없음 — 대상 = REST 테이프 앞 60종목(보유·주문·진입 가까운 후보 순)"),
                None,
                None,
                "",
            ),
        });
    }
    let timed = |source: &str| -> Vec<Value> {
        let mut rows: Vec<&InvestorIntradayRow> =
            mine.iter().filter(|row| row.source == source).collect();
        rows.sort_by(|a, b| a.slot.cmp(&b.slot));
        rows.iter()
            .map(|row| {
                let mut line = json!({
                    "slot": row.slot,
                    "time": slot_time(&row.slot),
                    "at": iso(row.ts_ns),
                    "net_qty": int_of(row.net_qty.as_ref()),
                    "net_qty_change": int_of(row.net_qty_change.as_ref()),
                    "buy_qty": int_of(row.buy_qty.as_ref()),
                    "sell_qty": int_of(row.sell_qty.as_ref()),
                    "revision": row.revision,
                });
                if source == "PROGRAM" {
                    program_amounts(&mut line, row);
                }
                blank::reason_nulls(&mut line, |key| {
                    blank::unjudgeable(
                        format!(
                            "KIS 응답의 이 칸({key})이 비었거나 정수가 아님 — 원문 그대로 저장된 값"
                        ),
                        "investor_intraday.v1",
                        "칸 없음",
                    )
                });
                line
            })
            .collect()
    };
    let mut slots: BTreeMap<&str, Map3> = BTreeMap::new();
    for row in mine.iter().filter(|row| row.source == "ESTIMATE") {
        let entry = slots.entry(row.slot.as_str()).or_default();
        entry.received = Some(entry.received.map_or(row.pit_available_at_ns, |at: i64| {
            at.min(row.pit_available_at_ns)
        }));
        let value = int_of(row.net_qty.as_ref());
        match row.investor.as_str() {
            "FOREIGN" => entry.foreign = value,
            "INSTITUTION" => entry.institution = value,
            _ => entry.sum = value,
        }
    }
    let estimate: Vec<Value> = slots
        .iter()
        .map(|(slot, entry)| {
            let mut point = json!({
                "slot": slot,
                "received_at": entry.received.map_or(Value::Null, iso),
                "foreign_net_qty": entry.foreign,
                "institution_net_qty": entry.institution,
                "sum_net_qty": entry.sum,
            });
            blank::reason_nulls(&mut point, |key| {
                blank::unjudgeable(
                    format!("추정 가집계 응답에 이 칸({key})이 없음"),
                    "HHPTJ04160200",
                    "칸 없음",
                )
            });
            point
        })
        .collect();
    let newest = mine.iter().map(|row| row.pit_available_at_ns).max();
    let mut status = ctx.status(&date);
    let mut why = ctx.closed_reason(&date);
    if status == "LIVE" && newest.is_some_and(|at| ctx.now_ns - at > INVESTOR_STALE_NS) {
        status = "STALE";
        why = Some("마지막 폴링 응답이 10분(폴링 주기 5분 × 2)보다 오래됨".to_string());
    }
    let mut block = json!({
        "status": status,
        "status_reason": why,
        "date": date,
        "as_of": newest.map_or(Value::Null, iso),
        "foreign_member": timed("FOREIGN_MEMBER"),
        "program": timed("PROGRAM"),
        "estimate": estimate,
        "amount_unit": PROGRAM_AMOUNT_UNIT,
        "amount_unit_basis": PROGRAM_AMOUNT_BASIS,
    });
    drop_null(&mut block, "status_reason");
    block
}

/// The unit of the program amounts (`FHPPG04650101` `whol_smtn_*_tr_pbmn`): won.
pub(crate) const PROGRAM_AMOUNT_UNIT: &str = "KRW";

/// How [`PROGRAM_AMOUNT_UNIT`] was found — KIS's examples do not state it.
pub(crate) const PROGRAM_AMOUNT_BASIS: &str = "프로그램 매매 금액 = 원 — KIS 예제에 단위가 없어 저장 행으로 잼: 2026-10-23 세션 investor_intraday.v1 PROGRAM 행 중 매수 1,000주 넘는 108,010행에서 매수 금액 ÷ 매수 주식 수 ÷ 그 행의 현재가 = 중앙값 0.999(1~99 백분위 0.966~1.032, 전부 0.8~1.25) · 백만원이면 이 비가 0.000001";

/// A program line's amounts: the verbatim text (as before) and the integers in won.
fn program_amounts(line: &mut Value, row: &InvestorIntradayRow) {
    line["net_amount_raw"] = json!(row.net_amount);
    line["net_amount_change_raw"] = json!(row.net_amount_change);
    line["net_amount_krw"] = json!(int_of(row.net_amount.as_ref()));
    line["net_amount_change_krw"] = json!(int_of(row.net_amount_change.as_ref()));
    line["buy_amount_krw"] = json!(int_of(row.buy_amount.as_ref()));
    line["sell_amount_krw"] = json!(int_of(row.sell_amount.as_ref()));
}

/// Removes `key` when it is `null` (a status without a reason says nothing more).
fn drop_null(block: &mut Value, key: &str) {
    if block.get(key).is_some_and(Value::is_null)
        && let Some(map) = block.as_object_mut()
    {
        map.remove(key);
    }
}

#[derive(Debug, Default)]
struct Map3 {
    received: Option<i64>,
    foreign: Option<i64>,
    institution: Option<i64>,
    sum: Option<i64>,
}

/// `HH:MM:SS` of an `HHMMSS` slot, else the slot as it is.
fn slot_time(slot: &str) -> String {
    if slot.len() == 6 && slot.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}:{}:{}", &slot[0..2], &slot[2..4], &slot[4..6])
    } else {
        slot.to_string()
    }
}

// ── strength (trade_flow) ────────────────────────────────────────────────────

fn strength_block(ctx: &Ctx<'_>) -> Value {
    let found = newest_partition(ctx.lake, TRADE_FLOW_DATASET, ctx.today, &|date: &str| {
        ctx.bucket_partition(date)
    });
    let (date, partition, generation) = match found {
        Ok(Some(found)) => found,
        Ok(None) => {
            return absent(format!(
                "trade_flow 구획 없음(이 종목 버킷, 최근 {LOOKBACK_DAYS}일) — 설치된 수집기 릴리스가 이 데이터셋 전이거나(코드 2026-10-13, 설치 릴리스 10-12) 그 버킷에 체결이 아직 없음"
            ));
        }
        Err(why) => return lake_error("trade_flow", &why),
    };
    let rows = match flow_partition(ctx.lake, ctx.cache, &partition, generation) {
        Ok(Some(rows)) => rows,
        Ok(None) => return absent("trade_flow 구획이 읽는 사이 사라짐".to_string()),
        Err(why) => return lake_error("trade_flow", &why),
    };
    // Of each second, the highest revision received by now.
    let mut best: BTreeMap<i64, &FlowRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == ctx.symbol && row.pit_available_at_ns <= ctx.now_ns)
    {
        if best
            .get(&row.ts_ns)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(row.ts_ns, row);
        }
    }
    if best.is_empty() {
        return json!({
            "status": "NOT_READY",
            "date": date,
            "blank_reason": blank::not_ready(
                format!("{date} trade_flow 에 이 종목 행이 없음 — 소켓이 이 종목을 싣지 않았거나 그날 체결이 없음"),
                None,
                None,
                "",
            ),
        });
    }
    let mut minutes: BTreeMap<i64, Minute> = BTreeMap::new();
    for row in best.values() {
        let minute = minutes.entry(row.ts_ns.div_euclid(MINUTE_NS)).or_default();
        minute.buy += row.buy_volume;
        minute.sell += row.sell_volume;
        minute.other += row.other_volume;
        minute.trades += u64::from(row.trades);
        if row.cttr.is_some() {
            minute.cttr = row.cttr;
        }
    }
    let side_source = best
        .values()
        .next_back()
        .map_or("", |row| row.side_source.as_str());
    let flat: Vec<FlowRow> = best.values().map(|row| (*row).clone()).collect();
    let session = crate::composition::quotes::session_flow(&flat, ctx.symbol, ctx.now_ns);
    let fixed_text = |fixed: Option<stock_domain::numeric::Fixed>| {
        fixed.map(|value| {
            stock_stream::large_prints::decimal(i128::from(value.raw()), value.scale())
        })
    };
    let lines: Vec<Value> = minutes
        .iter()
        .map(|(minute, m)| {
            json!([
                hm(ctx.market, minute * MINUTE_NS),
                m.cttr.map(|raw| raw as f64 / 100.0),
                m.buy,
                m.sell,
                m.other,
                m.trades
            ])
        })
        .collect();
    let newest = best.values().map(|row| row.pit_available_at_ns).max();
    let mut block = json!({
        "status": ctx.status(&date),
        "status_reason": ctx.closed_reason(&date),
        "date": date,
        "as_of": newest.map_or(Value::Null, iso),
        "side_source": side_source,
        "direction_unverified": side_source == SIDE_BIVL_ASVL_DELTA,
        "columns": ["time", "cttr", "buy_volume", "sell_volume", "other_volume", "trades"],
        "minutes": lines,
        "cttr_last": fixed_text(session.and_then(|s| s.cttr_last)),
        "buy_ratio_session": fixed_text(session.and_then(|s| s.buy_ratio_session)),
    });
    let us = ctx.market == MarketId::Us;
    blank::reason_nulls(&mut block, |key| match key {
        "cttr_last" if us => blank::not_applicable(
            "미장 체결 피드(HDFSCNT0)는 체결강도를 싣지 않음 — 매수·매도 체결량 증분(BIVL/ASVL)으로 본 매수 비율만",
        ),
        "cttr_last" => blank::unjudgeable(
            "이 세션 체결에 체결강도 칸이 없음",
            "trade_flow.v1 cttr",
            "칸 없음",
        ),
        "buy_ratio_session" => blank::not_ready("방향이 읽힌 체결이 아직 없음", None, None, ""),
        _ => blank::not_applicable("정규장 안의 오늘 기록 — 사유 없음"),
    });
    drop_null(&mut block, "status_reason");
    block
}

#[derive(Debug, Default)]
struct Minute {
    buy: i64,
    sell: i64,
    other: i64,
    trades: u64,
    cttr: Option<i64>,
}

// ── large prints ─────────────────────────────────────────────────────────────

fn prints_block(ctx: &Ctx<'_>, streamed: Option<bool>) -> Value {
    let rule = json!({
        "floor": floor_of(ctx.market).to_string(),
        "currency": if ctx.market == MarketId::Us { "USD" } else { "KRW" },
        "relative_multiple": RELATIVE_MULTIPLE.to_string(),
        "relative_min_prints": RELATIVE_MIN_PRINTS,
    });
    if streamed == Some(false) {
        return json!({
            "status": "NOT_STREAMED",
            "rule": rule,
            "blank_reason": blank::not_applicable(
                "이 종목은 실시간 소켓에 없음(REST 호가 테이프만) — 대량체결은 소켓 체결 건별로만 만든다(HOT 종목)",
            ),
        });
    }
    let found = newest_partition(
        ctx.lake,
        TRADE_PRINTS_LARGE_DATASET,
        ctx.today,
        &|date: &str| ctx.bucket_partition(date),
    );
    let (date, partition, generation) = match found {
        Ok(Some(found)) => found,
        Ok(None) => {
            return json!({
                "status": "NOT_READY",
                "rule": rule,
                "blank_reason": blank::not_ready(
                    format!("이 종목 버킷의 trade_prints_large 구획 없음(최근 {LOOKBACK_DAYS}일) — 그 버킷에 대량체결이 아직 없거나 이 데이터셋을 쓰는 수집기가 설치 전"),
                    None,
                    None,
                    "",
                ),
            });
        }
        Err(why) => return lake_error("trade_prints_large", &why),
    };
    let lake = ctx.lake.to_path_buf();
    let rows = cached(
        ctx.cache,
        |held| &mut held.prints,
        &partition,
        generation,
        || {
            let committed = read_committed_large_prints(&lake, &partition)
                .map_err(|error| error.to_string())?;
            let Some(committed) = committed else {
                return Ok(None);
            };
            if !committed.quarantined.is_empty() {
                return Err(format!(
                    "검증되지 않은 파일 — {}",
                    committed.quarantined.join("; ")
                ));
            }
            Ok(Some(committed.rows))
        },
    );
    let rows = match rows {
        Ok(Some(rows)) => rows,
        Ok(None) => return absent("trade_prints_large 구획이 읽는 사이 사라짐".to_string()),
        Err(why) => return lake_error("trade_prints_large", &why),
    };
    // Of each print (instant, price, size), the highest revision received by now.
    let mut best: BTreeMap<(i64, String, i64), &LargePrintRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == ctx.symbol && row.pit_available_at_ns <= ctx.now_ns)
    {
        let key = (row.ts_ns, row.price.clone(), row.qty);
        if best
            .get(&key)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(key, row);
        }
    }
    let (mut buy, mut sell, mut none) = (0u64, 0u64, 0u64);
    for row in best.values() {
        match row.side.as_str() {
            "BUY" => buy += 1,
            "SELL" => sell += 1,
            _ => none += 1,
        }
    }
    let total = best.len();
    let tape: Vec<Value> = best
        .values()
        .rev()
        .take(TAPE_ROWS)
        .map(|row| {
            json!({
                "at": iso(row.ts_ns),
                "time": hm(ctx.market, row.ts_ns),
                "price": row.price,
                "qty": row.qty,
                "amount": row.amount,
                "side": row.side,
                "side_source": row.side_source,
                "rule": row.rule,
            })
        })
        .collect();
    let net = i64::try_from(buy).unwrap_or(i64::MAX) - i64::try_from(sell).unwrap_or(i64::MAX);
    let mut block = json!({
        "status": ctx.status(&date),
        "status_reason": ctx.closed_reason(&date),
        "date": date,
        "rule": rule,
        "counts": { "buy": buy, "sell": sell, "none": none, "net": net },
        "rows": tape,
        "cut": total.saturating_sub(TAPE_ROWS),
        "streamed": streamed,
    });
    drop_null(&mut block, "status_reason");
    blank::reason_nulls(&mut block, |_| {
        blank::not_ready(
            "이 종목의 그날 호가 행이 없어 소켓 종목인지 판정 못 함",
            None,
            None,
            "",
        )
    });
    block
}

// ── depth (quotes.v3) ────────────────────────────────────────────────────────

/// One instrument's book of a date, cut to a row a minute.
#[derive(Debug, Default)]
pub struct BookDigest {
    /// Whether any row came from the socket (not the REST tape).
    streamed: bool,
    /// Whether any row carried a ladder.
    ladder: bool,
    /// Minute → the minute's last book.
    minutes: BTreeMap<i64, MinuteBook>,
    /// The newest receipt used.
    newest: Option<i64>,
}

#[derive(Clone, Debug, Default)]
struct MinuteBook {
    bid_total: Option<i64>,
    ask_total: Option<i64>,
    bid_levels: Vec<Option<i64>>,
    ask_levels: Vec<Option<i64>>,
    best_bid: Option<i64>,
    best_ask: Option<i64>,
    scale: Option<u8>,
}

fn digest(rows: &[QuoteRow], symbol: &str, now_ns: i64) -> BookDigest {
    let mut best: BTreeMap<i64, &QuoteRow> = BTreeMap::new();
    let mut out = BookDigest::default();
    for row in rows
        .iter()
        .filter(|row| row.instrument_id == symbol && row.pit_available_at_ns <= now_ns)
    {
        out.streamed |= row.source_id != TAPE_SOURCE_ID;
        if best
            .get(&row.ts_ns)
            .is_none_or(|kept| kept.revision < row.revision)
        {
            best.insert(row.ts_ns, row);
        }
    }
    for row in best.values() {
        out.newest = Some(out.newest.map_or(row.pit_available_at_ns, |at| {
            at.max(row.pit_available_at_ns)
        }));
        let (bid_levels, ask_levels) = match &row.ladder {
            Some(ladder) => {
                out.ladder = true;
                (
                    ladder
                        .iter()
                        .take(LADDER_LEVELS)
                        .map(|l| l.bid_size)
                        .collect::<Vec<_>>(),
                    ladder
                        .iter()
                        .take(LADDER_LEVELS)
                        .map(|l| l.ask_size)
                        .collect::<Vec<_>>(),
                )
            }
            None => (Vec::new(), Vec::new()),
        };
        let total = |levels: &[Option<i64>]| -> Option<i64> {
            if levels.is_empty() {
                None
            } else {
                Some(levels.iter().flatten().sum())
            }
        };
        out.minutes.insert(
            row.ts_ns.div_euclid(MINUTE_NS),
            MinuteBook {
                bid_total: total(bid_levels.as_slice()),
                ask_total: total(ask_levels.as_slice()),
                bid_levels,
                ask_levels,
                best_bid: row.bid_price,
                best_ask: row.ask_price,
                scale: row.price_scale,
            },
        );
    }
    out
}

/// The `depth` block and whether the instrument is streamed (`None` = no book row to judge).
struct Book {
    block: Value,
    streamed: Option<bool>,
}

fn book_block(ctx: &Ctx<'_>) -> Book {
    let found = newest_partition(ctx.lake, QUOTES_DATASET, ctx.today, &|date: &str| {
        ctx.bucket_partition(date)
    });
    let (date, partition, generation) = match found {
        Ok(Some(found)) => found,
        Ok(None) => {
            return Book {
                block: absent(format!(
                    "이 종목 버킷의 quotes 구획 없음(최근 {LOOKBACK_DAYS}일) — 수집기 호가 기록(--quotes)이 이 버킷을 아직 쓰지 않음"
                )),
                streamed: None,
            };
        }
        Err(why) => {
            return Book {
                block: lake_error("quotes", &why),
                streamed: None,
            };
        }
    };
    let lake = ctx.lake.to_path_buf();
    let key = format!("{partition}#{}", ctx.symbol);
    let symbol = ctx.symbol.to_string();
    let now_ns = ctx.now_ns;
    let digest = cached(
        ctx.cache,
        |held| &mut held.book,
        &key,
        generation,
        || {
            let committed = read_committed_quotes_of(&lake, &partition, &symbol)
                .map_err(|error| error.to_string())?;
            let Some(committed) = committed else {
                return Ok(None);
            };
            if !committed.quarantined.is_empty() {
                return Err(format!(
                    "검증되지 않은 파일 — {}",
                    committed.quarantined.join("; ")
                ));
            }
            Ok(Some(digest(&committed.rows, &symbol, now_ns)))
        },
    );
    let digest = match digest {
        Ok(Some(digest)) => digest,
        Ok(None) => {
            return Book {
                block: absent("quotes 구획이 읽는 사이 사라짐".to_string()),
                streamed: None,
            };
        }
        Err(why) => {
            return Book {
                block: lake_error("quotes", &why),
                streamed: None,
            };
        }
    };
    if digest.minutes.is_empty() {
        return Book {
            block: json!({
                "status": "NOT_READY",
                "date": date,
                "blank_reason": blank::not_ready(
                    format!("{date} quotes 에 이 종목 호가 행이 없음 — 수집기가 이 종목을 싣지 않음(소켓·REST 테이프 대상 밖)"),
                    None,
                    None,
                    "",
                ),
            }),
            streamed: None,
        };
    }
    let streamed = Some(digest.streamed);
    if !digest.ladder {
        let why = if ctx.market == MarketId::Us {
            "미장 호가는 1호가만(KIS 무료 범위 — 10단 없음, DESK-1018 §2.4) — 잔량 합계·단 변화 없음"
        } else if !digest.streamed {
            "이 종목은 실시간 소켓에 없음(REST 호가 테이프 = 최우선 1호가만) — 10단 잔량 변화는 소켓 종목(HOT)만"
        } else {
            "이 종목의 그날 호가 행에 10단 사다리가 없음(quotes.v3 전 세대)"
        };
        return Book {
            block: json!({
                "status": if digest.streamed { "NO_LADDER" } else { "NOT_STREAMED" },
                "date": date,
                "blank_reason": blank::not_applicable(why),
            }),
            streamed,
        };
    }
    let entries: Vec<(&i64, &MinuteBook)> = digest.minutes.iter().collect();
    let mut totals = Vec::new();
    let mut previous: Option<&MinuteBook> = None;
    for (minute, book) in &entries {
        let change = |now: Option<i64>, before: Option<i64>| match (now, before) {
            (Some(a), Some(b)) => Some(a - b),
            _ => None,
        };
        totals.push(json!([
            hm(ctx.market, **minute * MINUTE_NS),
            book.bid_total,
            book.ask_total,
            change(book.bid_total, previous.and_then(|p| p.bid_total)),
            change(book.ask_total, previous.and_then(|p| p.ask_total)),
        ]));
        previous = Some(*book);
    }
    let start = entries.len().saturating_sub(HEAT_MINUTES + 1);
    let window = &entries[start..];
    let level_change = |now: &[Option<i64>], before: &[Option<i64>]| -> Vec<Option<i64>> {
        (0..LADDER_LEVELS)
            .map(|k| {
                match (
                    now.get(k).copied().flatten(),
                    before.get(k).copied().flatten(),
                ) {
                    (Some(a), Some(b)) => Some(a - b),
                    _ => None,
                }
            })
            .collect()
    };
    let heat: Vec<Value> = window
        .windows(2)
        .map(|pair| {
            let ((_, before), (minute, now)) = (pair[0], pair[1]);
            json!({
                "time": hm(ctx.market, *minute * MINUTE_NS),
                "best_bid": now.best_bid.map(|raw| scaled(raw, now.scale)),
                "best_ask": now.best_ask.map(|raw| scaled(raw, now.scale)),
                "bid": level_change(now.bid_levels.as_slice(), before.bid_levels.as_slice()),
                "ask": level_change(now.ask_levels.as_slice(), before.ask_levels.as_slice()),
            })
        })
        .collect();
    let last = entries
        .last()
        .map(|(_, book)| (*book).clone())
        .unwrap_or_default();
    let mut block = json!({
            "status": ctx.status(&date),
            "status_reason": ctx.closed_reason(&date),
            "date": date,
            "as_of": digest.newest.map_or(Value::Null, iso),
            "levels": LADDER_LEVELS,
            "bid_total": last.bid_total,
            "ask_total": last.ask_total,
            "columns": ["time", "bid_total", "ask_total", "bid_change", "ask_change"],
            "minutes": totals,
            "heatmap": heat,
            "heat_minutes": HEAT_MINUTES,
    });
    drop_null(&mut block, "status_reason");
    blank::reason_nulls(&mut block, |key| {
        blank::unjudgeable(
            format!("그 분의 호가에 이 칸({key})이 없음"),
            "quotes.v3",
            "칸 없음",
        )
    });
    Book { block, streamed }
}

/// A raw price at `scale` as a decimal string.
fn scaled(raw: i64, scale: Option<u8>) -> String {
    stock_stream::large_prints::decimal(i128::from(raw), scale.unwrap_or(0))
}

// ── summary and rules ────────────────────────────────────────────────────────

/// The one-line summary (the 종합 tab's 수급 cell and the panel head): the newest foreign-broker
/// and program net shares, the newest 체결강도 (KR) or the session buy ratio (US), the large-print
/// buy − sell count — each the block's own value, nothing new.
fn summary_of(investor: &Value, strength: &Value, prints: &Value) -> Value {
    let last = |series: &str, field: &str| -> Value {
        investor[series]
            .as_array()
            .and_then(|rows| rows.iter().rev().find(|row| !row[field].is_null()))
            .map_or(Value::Null, |row| row[field].clone())
    };
    let mut summary = json!({
        "foreign_member_net_qty": last("foreign_member", "net_qty"),
        "program_net_qty": last("program", "net_qty"),
        "program_net_amount_krw": last("program", "net_amount_krw"),
        "cttr_last": strength["cttr_last"].clone(),
        "buy_ratio_session": strength["buy_ratio_session"].clone(),
        "large_buy": prints["counts"]["buy"].clone(),
        "large_sell": prints["counts"]["sell"].clone(),
        "large_net": prints["counts"]["net"].clone(),
    });
    let investor_status = investor["status"].as_str().unwrap_or("").to_string();
    let prints_status = prints["status"].as_str().unwrap_or("").to_string();
    let strength_status = strength["status"].as_str().unwrap_or("").to_string();
    blank::reason_nulls(&mut summary, |key| match key {
        "foreign_member_net_qty" | "program_net_qty" | "program_net_amount_krw" => {
            block_reason(investor, &investor_status)
        }
        "cttr_last" | "buy_ratio_session" => strength
            .get(format!("{key}_blank_reason").as_str())
            .cloned()
            .filter(|reason| !reason.is_null())
            .unwrap_or_else(|| block_reason(strength, &strength_status)),
        _ => block_reason(prints, &prints_status),
    });
    summary
}

fn block_reason(block: &Value, status: &str) -> Value {
    block
        .get("blank_reason")
        .cloned()
        .filter(|reason| !reason.is_null())
        .unwrap_or_else(|| {
            blank::not_ready(
                format!("이 블록에 값이 아직 없음(상태 {status})"),
                None,
                None,
                "",
            )
        })
}

fn rules(market: MarketId) -> Value {
    json!({
        "large_print": format!(
            "대량체결 = 건별 금액(가격 × 수량) ≥ {} {} 이거나, 그 세션 체결 {RELATIVE_MIN_PRINTS}건 뒤부터 세션 평균 금액 × {RELATIVE_MULTIPLE} 이상(문턱 [U]) · 매수/매도 = 체결 주도 방향(투자자 유형 아님)",
            floor_of(market),
            if market == MarketId::Us { "USD" } else { "KRW" }
        ),
        "strength": if market == MarketId::Us {
            "미장 매수·매도 = 체결 피드의 매수·매도 누적 체결량 증분(BIVL/ASVL — 방향 해석 [U] 미검증) · 체결강도 칸 없음"
        } else {
            "체결강도 = KIS 체결 피드 값(그 분의 마지막 체결) · 100 이상이면 매수 우위(키움 0101 정의와 같음)"
        },
        "investor": "외국계 = 외국계 증권사 창구 순매수(거래소 외국인 집계 아님) · 프로그램 = 프로그램 매매 순매수(주식 수와 금액 — 금액 단위 = 원, 저장 행으로 잼) · 추정 가집계 = 증권사 장중 입력(잠정, 차수 = KIS 입력 구분 코드 그대로, 시각 = 처음 받은 시각)",
        "depth": "잔량 = 10단 합계(그 분의 마지막 호가) · 변화 = 앞 분 대비 · 열지도 = 단 위치 기준 변화(가격이 움직이면 단의 가격도 바뀜)",
        "session": "정규장 밖이면 마지막 세션의 기록(CLOSED, 날짜 표기) · 장중 수급 폴링이 10분 넘게 멈추면 STALE",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_reads_as_a_clock_only_when_it_is_one() {
        assert_eq!(slot_time("093000"), "09:30:00");
        assert_eq!(slot_time("2"), "2");
    }

    #[test]
    fn verbatim_integers_parse_and_others_do_not() {
        assert_eq!(int_of(Some(&"-12000".to_string())), Some(-12000));
        assert_eq!(int_of(Some(&"1,200".to_string())), Some(1200));
        assert_eq!(int_of(Some(&"12.5".to_string())), None);
        assert_eq!(int_of(None), None);
    }

    /// The 2026-10-23 stored row of 005930 at 12:21:56 (the session's largest program net): the
    /// amounts are won — −147,914,663,750 원 for −715,262 shares is 206,800 원 a share.
    #[test]
    fn program_amounts_are_won_integers_beside_the_verbatim_text() {
        let text = |v: &str| Some(v.to_string());
        let row = InvestorIntradayRow {
            market: "KR".to_string(),
            ts_ns: 0,
            instrument_id: "005930".to_string(),
            source: "PROGRAM".to_string(),
            slot: "122156".to_string(),
            investor: "PROGRAM".to_string(),
            price: text("210000"),
            cumulative_volume: None,
            sell_qty: None,
            buy_qty: None,
            net_qty: text("-715262"),
            net_qty_change: None,
            sell_amount: None,
            buy_amount: text("1,200"),
            net_amount: text("-147914663750"),
            net_amount_change: text("12.5"),
            pit_available_at_ns: 0,
            ingested_at_ns: 0,
            source_id: "kis-rest".to_string(),
            revision: 0,
        };
        let mut line = json!({});
        program_amounts(&mut line, &row);
        assert_eq!(line["net_amount_raw"], "-147914663750");
        assert_eq!(line["net_amount_krw"], -147_914_663_750_i64);
        assert_eq!(line["buy_amount_krw"], 1200);
        assert!(line["net_amount_change_krw"].is_null());
        assert!(line["sell_amount_krw"].is_null());
        assert_eq!(PROGRAM_AMOUNT_UNIT, "KRW");
    }
}
