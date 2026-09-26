//! `ui.instrument_chart.v1` — one instrument's committed daily bars from the
//! lake (`plan/UI.md` §19).
//!
//! Source: `data/lake/canonical/bars/market=<M>/tf=D1/period=YYYY-MM`, read
//! through the committed-generation reader (`CURRENT` → manifest → sha256-
//! verified files; `stock_stream::pipeline::read_committed_bars`). A month
//! whose files did not verify, or that cannot be read, is named — its bars
//! are missing and the answer says so, never a short series passed off as a
//! whole one. Instrument ids are the lake's raw tickers (`id-scheme:raw`,
//! the deployment generator's rule), so the venue symbol is the id.
//!
//! A `D1` row is a completed session (the writers commit a day only after it
//! completed — `stock-migrate` `INCOMPLETE_SESSION`), labelled at the
//! session's regular open; its day is the market-local date of that label.
//! Of several revisions of one day the highest is taken (a correction is a
//! new revision). Prices and turnover are decimal strings at the row's own
//! scale — nothing is rounded, rescaled or rolled up: weekly, monthly and
//! intraday are declared unavailable in `timeframes[]` with their reason.
//!
//! # The month index ([`D1Index`])
//!
//! A month partition holds every instrument of its market, so it is verified
//! and decoded **once per committed generation** — keyed by (market, month,
//! the generation `CURRENT` names) — into compact rows grouped by instrument
//! that every instrument's request shares. A request reads only the months'
//! `CURRENT` (a few bytes each) and assembles the series from the index; a
//! month whose `CURRENT` moved is not served from its older generation. The
//! index is warmed in the background when `serve` starts (never blocking the
//! start or another route) and again whenever a request meets a month that
//! is not warm. A request loads at most [`SYNC_MONTHS`] cold month itself; a
//! month it does not load is `pending` and the answer says so
//! (`completeness: PARTIAL`, or `NOT_READY` with `rows: null` when no bar of
//! the window is warm) — the desk asks again shortly. Only months newer than
//! the oldest one the series needs count as pending.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stock_lake::layout;
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};

use super::{Instrument, InstrumentReads};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::runtime::read::decimal;
use crate::surface_http::runtime::{Answer, Refused, local_date};

/// Bars a request gets by default (about three years of KR sessions — the
/// legacy chart's 731).
pub const DEFAULT_BARS: usize = 731;
/// The most bars one request may ask for.
pub const MAX_BARS: usize = 1_000;
/// Cold months a request verifies and decodes itself (the newest month moves
/// with every daily commit; the rest are the background warmer's).
pub const SYNC_MONTHS: usize = 1;
/// A month that could not be read is tried again after this long (or at once
/// when its generation moves).
const RETRY_FAILED: Duration = Duration::from_secs(30);
/// The lake root below the repository.
const LAKE_ROOT: &str = "data/lake/canonical";
/// The two markets the index warms.
const MARKETS: [&str; 2] = ["KR", "US"];

/// The columns of `rows[]`, in order.
pub const COLUMNS: [&str; 8] = [
    "trade_date",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "turnover",
    "quality",
];

/// `tf` of a request: `D1` only (`422` otherwise — the others are declared
/// in `timeframes[]`).
pub fn check_tf(tf: Option<&str>) -> Result<(), Refused> {
    match tf {
        None | Some("D1") => Ok(()),
        Some(other) => Err(Refused::Invalid(
            "INVALID_TF",
            format!("tf {other} — 이 조회 모델은 D1 만(나머지는 timeframes 에 사유)"),
        )),
    }
}

/// `limit` of a request: 1..=[`MAX_BARS`], default [`DEFAULT_BARS`].
pub fn parse_limit(limit: Option<&str>) -> Result<usize, Refused> {
    match limit {
        None => Ok(DEFAULT_BARS),
        Some(text) => text
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_BARS).contains(n))
            .ok_or_else(|| Refused::Invalid("INVALID_LIMIT", format!("limit 은 1–{MAX_BARS}"))),
    }
}

/// One decoded bar (raw ticks — decimal strings are made when a request is
/// answered).
#[derive(Clone, Copy, Debug)]
struct Row {
    ts_ns: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    volume: i64,
    turnover: Option<i64>,
    available_ns: i64,
    revision: u32,
    scale: u8,
    /// Index into [`Month::qualities`].
    quality: u16,
}

/// One month partition at one generation, verified and decoded.
#[derive(Debug)]
struct Month {
    generation: u64,
    schema: String,
    id_schemes: Vec<String>,
    quarantined: Vec<String>,
    qualities: Vec<String>,
    rows: HashMap<String, Vec<Row>>,
}

fn decode(market: &str, month: &str, lake: &Path) -> Result<Option<Month>, String> {
    let partition = format!("market={market}/tf=D1/{month}");
    let Some(committed) = read_committed_bars(lake, &partition).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let mut qualities: Vec<String> = Vec::new();
    let mut rows: HashMap<String, Vec<Row>> = HashMap::new();
    for bar in committed.rows {
        let quality = match qualities.iter().position(|q| *q == bar.quality) {
            Some(i) => i,
            None => {
                qualities.push(bar.quality.clone());
                qualities.len() - 1
            }
        };
        rows.entry(bar.instrument_id).or_default().push(Row {
            ts_ns: bar.ts_ns,
            open: bar.open,
            high: bar.high,
            low: bar.low,
            close: bar.close,
            volume: bar.volume,
            turnover: bar.turnover,
            available_ns: bar.pit_available_at_ns,
            revision: bar.revision,
            scale: bar.price_scale,
            quality: u16::try_from(quality).unwrap_or(u16::MAX),
        });
    }
    let id_schemes = committed
        .source_revisions
        .iter()
        .filter_map(|r| r.strip_prefix("id-scheme:"))
        .map(str::to_string)
        .collect();
    Ok(Some(Month {
        generation: committed.generation,
        schema: committed.schema_version,
        id_schemes,
        quarantined: committed.quarantined,
        qualities,
        rows,
    }))
}

type Key = (&'static str, String);

/// A month that could not be read: `(generation, when, why)`.
type Failure = (Option<u64>, Instant, String);

/// The shared month index (see the module notes).
#[derive(Debug, Default)]
pub struct D1Index {
    months: RwLock<HashMap<Key, Arc<Month>>>,
    /// Months that could not be read: `(generation, when, why)`.
    failed: Mutex<HashMap<Key, Failure>>,
    /// Months being decoded right now (a second reader waits for the index).
    loading: Mutex<HashSet<Key>>,
    /// A warmer thread is running, per market.
    warming: [AtomicBool; 2],
}

/// What a request's scan of the index found.
struct Found {
    months: Vec<(String, Arc<Month>)>,
    pending: Vec<String>,
    unread: Vec<String>,
}

fn market_key(market: &str) -> &'static str {
    if market == "US" { "US" } else { "KR" }
}

impl D1Index {
    /// Rows held (diagnostics and tests).
    pub fn rows(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|m| m.rows.values().map(Vec::len).sum::<usize>())
            .sum()
    }

    /// Bytes the held rows take (row size × rows; map and key overhead aside).
    pub fn row_bytes(&self) -> usize {
        self.rows() * std::mem::size_of::<Row>()
    }

    /// Months held.
    pub fn len(&self) -> usize {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn cached(&self, key: &Key, generation: u64) -> Option<Arc<Month>> {
        self.months
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .filter(|m| m.generation == generation)
            .cloned()
    }

    fn recent_failure(&self, key: &Key, generation: Option<u64>) -> Option<String> {
        let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed
            .get(key)
            .filter(|(g, at, _)| *g == generation && at.elapsed() < RETRY_FAILED)
            .map(|(_, _, why)| why.clone())
    }

    /// Verifies and decodes one month unless another reader is doing it.
    /// `None` = someone else is loading it (or it has no committed generation).
    fn load(&self, lake: &Path, key: &Key, generation: u64) -> Option<Result<Arc<Month>, String>> {
        {
            let mut loading = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
            if !loading.insert(key.clone()) {
                return None;
            }
        }
        let result = decode(key.0, &key.1, lake);
        self.loading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
        match result {
            Ok(Some(month)) => {
                let month = Arc::new(month);
                // A generation read under a racing commit is still one whole
                // generation; it is kept under its own number.
                self.months
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), Arc::clone(&month));
                self.failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(key);
                (month.generation == generation).then_some(Ok(month))
            }
            Ok(None) => None,
            Err(why) => {
                self.failed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(key.clone(), (Some(generation), Instant::now(), why.clone()));
                Some(Err(why))
            }
        }
    }

    /// Loads every month of `market` not held at its current generation
    /// (newest first) and drops the months that are gone.
    pub fn warm(&self, lake: &Path, market: &str) {
        let market = market_key(market);
        let Ok(listing) = scan(lake, market) else {
            return;
        };
        let listed: HashSet<&String> = listing.iter().map(|(m, _)| m).collect();
        self.months
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(mk, month), _| *mk != market || listed.contains(month));
        for (month, generation) in &listing {
            let Some(generation) = generation else {
                continue;
            };
            let key: Key = (market, month.clone());
            if self.cached(&key, *generation).is_some()
                || self.recent_failure(&key, Some(*generation)).is_some()
            {
                continue;
            }
            let _ = self.load(lake, &key, *generation);
        }
    }

    /// Starts one background warmer for `market` unless one is running.
    pub fn spawn_warm(self: &Arc<Self>, lake: PathBuf, market: &str) {
        let market = market_key(market);
        let flag = usize::from(market == "US");
        if self.warming[flag].swap(true, Ordering::AcqRel) {
            return;
        }
        let index = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name(format!("surface-d1-warm-{market}"))
            .spawn(move || {
                index.warm(&lake, market);
                index.warming[flag].store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.warming[flag].store(false, Ordering::Release);
        }
    }

    /// Warms both markets in the background (`serve` start).
    pub fn spawn_warm_all(self: &Arc<Self>, lake: PathBuf) {
        for market in MARKETS {
            self.spawn_warm(lake.clone(), market);
        }
    }

    /// The months a request for `symbol` uses, newest first, stopping once
    /// they hold [`MAX_BARS`] bars of it.
    fn find(
        &self,
        lake: &Path,
        market: &'static str,
        symbol: &str,
        listing: &[(String, Option<u64>)],
    ) -> Found {
        let mut found = Found {
            months: Vec::new(),
            pending: Vec::new(),
            unread: Vec::new(),
        };
        let mut bars = 0usize;
        let mut sync = SYNC_MONTHS;
        for (month, generation) in listing {
            let Some(generation) = *generation else {
                continue;
            };
            let key: Key = (market, month.clone());
            let held = match self.cached(&key, generation) {
                Some(held) => Some(held),
                None => {
                    if let Some(why) = self.recent_failure(&key, Some(generation)) {
                        found.unread.push(format!("{month}: {why}"));
                        continue;
                    }
                    if sync > 0 {
                        sync -= 1;
                        match self.load(lake, &key, generation) {
                            Some(Ok(month)) => Some(month),
                            Some(Err(why)) => {
                                found.unread.push(format!("{month}: {why}"));
                                continue;
                            }
                            None => None,
                        }
                    } else {
                        None
                    }
                }
            };
            match held {
                Some(held) => {
                    bars += held.rows.get(symbol).map_or(0, Vec::len);
                    found
                        .unread
                        .extend(held.quarantined.iter().map(|q| format!("{month}: {q}")));
                    found.months.push((month.clone(), held));
                    if bars >= MAX_BARS {
                        break;
                    }
                }
                None => found.pending.push(month.clone()),
            }
        }
        found
    }
}

fn prefix(market: &str, tf: &str) -> String {
    format!("{BARS_DATASET}/market={market}/tf={tf}")
}

/// `(period=YYYY-MM, generation CURRENT names)` of the market's `D1`
/// directory, newest first.
fn scan(lake: &Path, market: &str) -> std::io::Result<Vec<(String, Option<u64>)>> {
    let dir = lake.join(prefix(market, "D1"));
    let mut months: Vec<String> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix("period=").is_some_and(|m| {
                m.len() == 7
                    && m.bytes().enumerate().all(|(i, b)| {
                        if i == 4 {
                            b == b'-'
                        } else {
                            b.is_ascii_digit()
                        }
                    })
            })
        })
        .collect();
    months.sort_unstable_by(|a, b| b.cmp(a));
    Ok(months
        .into_iter()
        .map(|month| {
            let generation = layout::read_current(&dir.join(&month)).ok().flatten();
            (month, generation)
        })
        .collect())
}

fn intraday_reason(lake: &Path, market: &str) -> String {
    let s1 = lake.join(prefix(market, "S1"));
    if s1.is_dir() {
        "분봉 — lake 에 S1 파티션은 있으나 이 조회 모델(v1)은 일봉만 · 분봉 모델은 다음 단계"
            .to_string()
    } else {
        "분봉 — lake 에 이 시장 S1 파티션 없음(Rust 수집기 stock-stream 가동 전)".to_string()
    }
}

/// The lake root of `reads`.
pub fn lake_root(root: &Path) -> PathBuf {
    root.join(LAKE_ROOT)
}

/// `ui.instrument_chart.v1`.
pub fn read(reads: &InstrumentReads, inst: &Instrument, limit: usize) -> Answer {
    let lake = lake_root(reads.root());
    let market = market_key(inst.market);
    let path = format!("{LAKE_ROOT}/{}", prefix(market, "D1"));
    let intraday = intraday_reason(&lake, market);
    let timeframes = json!([
        {"tf": "D1", "available": true, "blank_reason": null},
        {"tf": "W1", "available": false, "blank_reason": "주봉 — 조회 모델 v1 은 일봉만(표면은 봉을 묶지 않음)"},
        {"tf": "MN1", "available": false, "blank_reason": "월봉 — 조회 모델 v1 은 일봉만(표면은 봉을 묶지 않음)"},
        {"tf": "INTRADAY", "available": false, "blank_reason": intraday},
    ]);
    let listing = match scan(&lake, market) {
        Ok(listing) => listing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let reason = "lake 에 이 시장 일봉 파티션 없음".to_string();
            return Ok((
                json!({
                    "market": inst.market, "symbol": inst.symbol, "tf": "D1",
                    "basis": "COMPLETED_DAILY_BAR",
                    "columns": COLUMNS, "rows": null, "rows_blank_reason": reason,
                    "completeness": "COMPLETE", "pending_months": [], "completeness_blank_reason": null,
                    "bar_count": 0, "total_count": null, "last_trade_date": null,
                    "as_of": null, "as_of_blank_reason": "일봉 — 거래일만(시각 없음)",
                    "received_at": null,
                    "months_read": [], "unread": [], "schema_versions": [], "id_schemes": [],
                    "timeframes": timeframes,
                }),
                vec![SourceFile {
                    name: "lake_bars_d1",
                    path,
                    mtime: None,
                    status: SourceStatus::Missing,
                    blank_reason: Some(reason),
                }],
            ));
        }
        Err(error) => {
            return Err(Refused::Unavailable(format!(
                "lake 일봉 폴더를 읽을 수 없음 — {error}"
            )));
        }
    };
    let found = reads.index().find(&lake, market, &inst.symbol, &listing);
    if !found.pending.is_empty() {
        reads.index().spawn_warm(lake.clone(), market);
    }

    // Assemble: the highest revision of each day, oldest first.
    let mut by_ts: BTreeMap<i64, (Row, &Month)> = BTreeMap::new();
    let mut schemas: Vec<String> = Vec::new();
    let mut id_schemes: Vec<String> = Vec::new();
    for (_, month) in &found.months {
        if !schemas.contains(&month.schema) {
            schemas.push(month.schema.clone());
        }
        for scheme in &month.id_schemes {
            if !id_schemes.contains(scheme) {
                id_schemes.push(scheme.clone());
            }
        }
        for row in month.rows.get(&inst.symbol).into_iter().flatten() {
            match by_ts.get(&row.ts_ns) {
                Some((kept, _)) if kept.revision >= row.revision => {}
                _ => {
                    by_ts.insert(row.ts_ns, (*row, month));
                }
            }
        }
    }
    let total_seen = by_ts.len();
    let mut unread = found.unread;
    let mut days: Vec<(String, Row, &Month)> = Vec::with_capacity(total_seen.min(limit));
    for (row, month) in by_ts.into_values().skip(total_seen.saturating_sub(limit)) {
        match local_date(market, row.ts_ns) {
            Some(day) => days.push((day, row, month)),
            None => unread.push(format!("거래일을 정할 수 없는 봉 {}", row.ts_ns)),
        }
    }
    let rows: Vec<Value> = days
        .iter()
        .map(|(day, r, month)| {
            let scale = i64::from(r.scale);
            let quality = month
                .qualities
                .get(usize::from(r.quality))
                .cloned()
                .unwrap_or_default();
            json!([
                day,
                decimal(r.open, scale),
                decimal(r.high, scale),
                decimal(r.low, scale),
                decimal(r.close, scale),
                r.volume,
                r.turnover.map(|t| decimal(t, scale)),
                quality
            ])
        })
        .collect();
    let pending = found.pending;
    let (completeness, completeness_reason) = if pending.is_empty() {
        ("COMPLETE", None)
    } else if rows.is_empty() {
        (
            "NOT_READY",
            Some(format!(
                "일봉 색인 준비 중 — {}개월 검증·해독 전(곧 다시 요청)",
                pending.len()
            )),
        )
    } else {
        (
            "PARTIAL",
            Some(format!(
                "일봉 색인 준비 중 — {}개월 검증·해독 전이라 그 달의 봉이 빠져 있음(곧 다시 요청)",
                pending.len()
            )),
        )
    };
    let rows_blank = if !rows.is_empty() {
        None
    } else if let Some(reason) = &completeness_reason {
        Some(reason.clone())
    } else if found.months.is_empty() && unread.is_empty() {
        Some("lake 에 커밋된 일봉 달이 없음".to_string())
    } else {
        Some(format!("lake 일봉에 이 종목({}) 행 없음", inst.symbol))
    };
    let received = days.iter().map(|(_, r, _)| r.available_ns).max();
    let (status, reason) = if !unread.is_empty() {
        (
            SourceStatus::Unreadable,
            Some(format!(
                "읽지 못한 달·파일 {}건 — 그 달의 봉은 빠져 있음",
                unread.len()
            )),
        )
    } else {
        (SourceStatus::Ok, completeness_reason.clone())
    };
    let months_read: Vec<&String> = found.months.iter().map(|(m, _)| m).collect();
    Ok((
        json!({
            "market": inst.market,
            "symbol": inst.symbol,
            "tf": "D1",
            "basis": "COMPLETED_DAILY_BAR",
            "columns": COLUMNS,
            "rows": if completeness == "NOT_READY" { Value::Null } else { Value::Array(rows) },
            "rows_blank_reason": rows_blank,
            "completeness": completeness,
            "pending_months": pending,
            "completeness_blank_reason": completeness_reason,
            "bar_count": days.len(),
            "total_count": total_seen,
            "last_trade_date": days.last().map(|(d, _, _)| d.clone()),
            "as_of": null,
            "as_of_blank_reason": "일봉 — 거래일만(시각 없음)",
            "received_at": received.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
            "months_read": months_read,
            "unread": unread,
            "schema_versions": schemas,
            "id_schemes": id_schemes,
            "timeframes": timeframes,
        }),
        vec![SourceFile {
            name: "lake_bars_d1",
            path,
            mtime: None,
            status,
            blank_reason: reason,
        }],
    ))
}
