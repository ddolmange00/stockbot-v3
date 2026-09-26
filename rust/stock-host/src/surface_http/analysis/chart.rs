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
//! The series of an instrument is cached keyed by the generation every month
//! partition's `CURRENT` names (a few bytes per month per request): a new
//! commit anywhere is a new key.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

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
/// The most bars one request may ask for (and the cache holds).
pub const MAX_BARS: usize = 1_000;
/// Instrument series kept.
const CACHE_SLOTS: usize = 16;
/// The lake root below the repository.
const LAKE_ROOT: &str = "data/lake/canonical";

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

/// One day of the series.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Day {
    trade_date: String,
    ts_ns: i64,
    revision: u32,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: i64,
    turnover: Option<String>,
    quality: String,
    available_ns: i64,
}

/// A read series (at most [`MAX_BARS`], oldest first) and what the read met.
#[derive(Debug)]
pub struct Series {
    days: Vec<Day>,
    months_read: Vec<String>,
    unread: Vec<String>,
    schemas: Vec<String>,
    id_schemes: Vec<String>,
    total_seen: usize,
}

type Key = (String, &'static str, String, Vec<(String, Option<u64>)>);

/// The last [`CACHE_SLOTS`] series read, most recent last.
#[derive(Debug, Default)]
pub struct ChartCache {
    slots: Mutex<VecDeque<(Key, Arc<Series>)>>,
}

impl ChartCache {
    fn get(&self, key: &Key) -> Option<Arc<Series>> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let index = slots.iter().position(|(k, _)| k == key)?;
        let entry = slots.remove(index)?;
        let series = Arc::clone(&entry.1);
        slots.push_back(entry);
        Some(series)
    }

    fn put(&self, key: Key, series: Arc<Series>) {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.retain(|(k, _)| k != &key);
        slots.push_back((key, series));
        while slots.len() > CACHE_SLOTS {
            slots.pop_front();
        }
    }

    /// Series kept (diagnostics and tests).
    pub fn len(&self) -> usize {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn prefix(market: &str, tf: &str) -> String {
    format!("{BARS_DATASET}/market={market}/tf={tf}")
}

/// `period=YYYY-MM` months below the market's `D1` directory, newest first.
fn months(lake: &Path, market: &str) -> std::io::Result<Vec<String>> {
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
    Ok(months)
}

fn read_series(lake: &Path, inst: &Instrument, months: &[String]) -> Series {
    let mut by_ts: BTreeMap<i64, Day> = BTreeMap::new();
    let mut series = Series {
        days: Vec::new(),
        months_read: Vec::new(),
        unread: Vec::new(),
        schemas: Vec::new(),
        id_schemes: Vec::new(),
        total_seen: 0,
    };
    for month in months {
        if by_ts.len() >= MAX_BARS {
            break;
        }
        let partition = format!("market={}/tf=D1/{month}", inst.market);
        match read_committed_bars(lake, &partition) {
            Ok(None) => {}
            Err(error) => series.unread.push(format!("{month}: {error}")),
            Ok(Some(committed)) => {
                series.months_read.push(month.clone());
                if !series.schemas.contains(&committed.schema_version) {
                    series.schemas.push(committed.schema_version.clone());
                }
                for scheme in committed
                    .source_revisions
                    .iter()
                    .filter_map(|r| r.strip_prefix("id-scheme:"))
                {
                    if !series.id_schemes.iter().any(|s| s == scheme) {
                        series.id_schemes.push(scheme.to_string());
                    }
                }
                for file in &committed.quarantined {
                    series.unread.push(format!("{month}: {file}"));
                }
                for row in committed.rows {
                    if row.instrument_id != inst.symbol {
                        continue;
                    }
                    let Some(trade_date) = local_date(inst.market, row.ts_ns) else {
                        series
                            .unread
                            .push(format!("{month}: 거래일을 정할 수 없는 봉 {}", row.ts_ns));
                        continue;
                    };
                    let scale = i64::from(row.price_scale);
                    let day = Day {
                        trade_date,
                        ts_ns: row.ts_ns,
                        revision: row.revision,
                        open: decimal(row.open, scale),
                        high: decimal(row.high, scale),
                        low: decimal(row.low, scale),
                        close: decimal(row.close, scale),
                        volume: row.volume,
                        turnover: row.turnover.map(|t| decimal(t, scale)),
                        quality: row.quality,
                        available_ns: row.pit_available_at_ns,
                    };
                    match by_ts.get(&row.ts_ns) {
                        Some(kept) if kept.revision >= day.revision => {}
                        _ => {
                            by_ts.insert(row.ts_ns, day);
                        }
                    }
                }
            }
        }
    }
    series.total_seen = by_ts.len();
    let skip = by_ts.len().saturating_sub(MAX_BARS);
    series.days = by_ts.into_values().skip(skip).collect();
    series
}

/// The series of `inst` (cached by the months' committed generations).
fn series(reads: &InstrumentReads, inst: &Instrument) -> Result<Option<Arc<Series>>, String> {
    let lake = reads.root().join(LAKE_ROOT);
    let months = match months(&lake, inst.market) {
        Ok(months) => months,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("lake 일봉 폴더를 읽을 수 없음 — {error}")),
    };
    let generations: Vec<(String, Option<u64>)> = months
        .iter()
        .map(|month| {
            let dir = lake.join(format!("{}/{month}", prefix(inst.market, "D1")));
            (month.clone(), layout::read_current(&dir).ok().flatten())
        })
        .collect();
    let key: Key = (
        lake.display().to_string(),
        inst.market,
        inst.symbol.clone(),
        generations,
    );
    if let Some(kept) = reads.charts().get(&key) {
        return Ok(Some(kept));
    }
    let series = Arc::new(read_series(&lake, inst, &months));
    reads.charts().put(key, Arc::clone(&series));
    Ok(Some(series))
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

/// `ui.instrument_chart.v1`.
pub fn read(reads: &InstrumentReads, inst: &Instrument, limit: usize) -> Answer {
    let lake = reads.root().join(LAKE_ROOT);
    let path = format!("{LAKE_ROOT}/{}", prefix(inst.market, "D1"));
    let series = series(reads, inst).map_err(Refused::Unavailable)?;
    let intraday = intraday_reason(&lake, inst.market);
    let timeframes = json!([
        {"tf": "D1", "available": true, "blank_reason": null},
        {"tf": "W1", "available": false, "blank_reason": "주봉 — 조회 모델 v1 은 일봉만(표면은 봉을 묶지 않음)"},
        {"tf": "MN1", "available": false, "blank_reason": "월봉 — 조회 모델 v1 은 일봉만(표면은 봉을 묶지 않음)"},
        {"tf": "INTRADAY", "available": false, "blank_reason": intraday},
    ]);
    let Some(series) = series else {
        let reason = "lake 에 이 시장 일봉 파티션 없음".to_string();
        return Ok((
            json!({
                "market": inst.market, "symbol": inst.symbol, "tf": "D1",
                "basis": "COMPLETED_DAILY_BAR",
                "columns": COLUMNS, "rows": null, "rows_blank_reason": reason,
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
    };
    let skip = series.days.len().saturating_sub(limit);
    let days = &series.days[skip..];
    let rows: Vec<Value> = days
        .iter()
        .map(|d| {
            json!([
                d.trade_date,
                d.open,
                d.high,
                d.low,
                d.close,
                d.volume,
                d.turnover,
                d.quality
            ])
        })
        .collect();
    let rows_blank = if days.is_empty() {
        Some(
            if series.months_read.is_empty() && series.unread.is_empty() {
                "lake 에 커밋된 일봉 달이 없음".to_string()
            } else {
                format!("lake 일봉에 이 종목({}) 행 없음", inst.symbol)
            },
        )
    } else {
        None
    };
    let received = days.iter().map(|d| d.available_ns).max();
    let (status, reason) = if series.unread.is_empty() {
        (SourceStatus::Ok, None)
    } else {
        (
            SourceStatus::Unreadable,
            Some(format!(
                "읽지 못한 달·파일 {}건 — 그 달의 봉은 빠져 있음",
                series.unread.len()
            )),
        )
    };
    Ok((
        json!({
            "market": inst.market,
            "symbol": inst.symbol,
            "tf": "D1",
            "basis": "COMPLETED_DAILY_BAR",
            "columns": COLUMNS,
            "rows": rows,
            "rows_blank_reason": rows_blank,
            "bar_count": days.len(),
            "total_count": series.total_seen,
            "last_trade_date": days.last().map(|d| d.trade_date.clone()),
            "as_of": null,
            "as_of_blank_reason": "일봉 — 거래일만(시각 없음)",
            "received_at": received.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
            "months_read": series.months_read,
            "unread": series.unread,
            "schema_versions": series.schemas,
            "id_schemes": series.id_schemes,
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
