//! `ui.atlas_intraday.v1` — the market map's intraday change, sector → field →
//! instrument (정민님 2026-10-12 15:0x ①②; `docs/research/2026-10-12-briefing-split-atlas-memo.md`
//! §3, §9, §10), and the sweep demand that feeds it.
//!
//! ```text
//!  atlas index ──[`sweep_demand`]──▶ <state>/sweep_demand.v1.json ──▶ stock-stream live::sweep
//!  <state>/live_sweep.v1.sqlite ──[`read_snapshot`]──▶ [`model`] ──▶ ui.atlas_intraday.v1 (KR, US)
//! ```
//!
//! # What is swept (the surface chooses; the collector only asks KIS)
//!
//! * KR: every instrument of the KR map (the KIS multi-price call, 30 a call)
//!   and every KIS industry code a KR field is made of (one call each), plus the
//!   market benchmark's KIS index code (`benchmarks.v1.json` `kis_index_code` —
//!   KOSPI `0001`), every [`KR_CADENCE_S`].
//! * US: the [`US_TOP_N`] largest by cap among the classified instruments, each
//!   field's [`US_FIELD_FLOOR`] largest first, plus the SPDR sector funds the
//!   taxonomy maps to sectors and the market benchmark (`SPY`, on the registry's
//!   `kis_excd`), every [`US_CADENCE_S`] — the budget of memo §9.
//!
//! The benchmark's rows are not part of `ui.atlas_intraday.v1`: the portfolio panel's
//! strength columns read them, and the industry and fund rows the map reads, one value at a
//! time ([`index_reading`], [`stock_reading`] — DESK-1018 §3.3).
//!
//! # The numbers (no score, no verdict — changes as KIS stated them, combined by a named rule)
//!
//! * KR field = its KIS industry indices' change rates ([`RULE_KR_FIELD`]):
//!   one code → that index; a field of a KOSPI and a KOSDAQ code → the two
//!   rates weighted by the field's member caps on each board.
//! * KR sector = its fields' changes weighted by the fields' member caps
//!   ([`RULE_KR_SECTOR`]).
//! * US field = its swept members' change rates weighted by cap, with the
//!   covered share of the field's cap ([`RULE_US_FIELD`]).
//! * US sector = its SPDR sector fund's change rate ([`RULE_US_SECTOR`]).
//! * Instrument = KIS's own change rate of the sweep (KR: `prdy_ctrt` of the
//!   multi-price call; US: `rate`).
//!
//! Caps are the map's (`MarketGraph` nodes: the value master's KR cap in
//! 억원, the US cap source's, [`super::us_reference`]) — the previous session's, not a live one.
//!
//! # Status
//!
//! `LIVE` in the regular session with a fresh cycle; `STALE` in the session
//! when the last stock cycle is older than [`STALE_CYCLES`] cadences;
//! `CLOSED` outside it — the values are the last session's, said so, never
//! zeros; `NOT_READY` without a sweep store or any row, with why.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_stream::hot::UsVenue;
use stock_stream::live::sweep::{
    CycleRecord, SWEEP_STORE_FILE, StoredIndex, StoredStock, SweepDemandDocument, SweepInstrument,
    SweepMarket, SweepReader, SweepTier,
};

use super::taxonomy::{Benchmark, Taxonomy};
use super::tree::FieldSource;
use super::{AtlasIndex, MarketGraph};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::market_session;
use crate::surface_http::models::ModelOutput;

/// `ui.atlas_intraday.v1`.
pub const ATLAS_INTRADAY: &str = "ui.atlas_intraday.v1";
/// The combination rules' version (a changed rule is a new version).
pub const RULE_VERSION: &str = "atlas-intraday.2026-10-12.1";
/// KR cycle, seconds.
pub const KR_CADENCE_S: u32 = 60;
/// US cycle, seconds (251 calls at ≤ 3 calls/s — memo §9 — and the benchmark: 252).
pub const US_CADENCE_S: u32 = 90;
/// US instruments swept.
pub const US_TOP_N: usize = 240;
/// Each US field's largest members swept first.
pub const US_FIELD_FLOOR: usize = 3;
/// A stock cycle older than this many cadences is stale in the session — past a quiet window's
/// thinned stock tier (every `QUIET_EVERY` = 3rd cycle) and a rate penalty's halved pace.
pub const STALE_CYCLES: i64 = 5;
/// The SPDR sector funds trade on NYSE Arca: KIS answers them as `AMS`
/// (`stockbot/markets/us/sources/kis_us_realtime.py`, measured 2026-07-22).
const SPDR_VENUE: &str = "AMS";

/// KR field rule.
pub const RULE_KR_FIELD: &str = "국장 분야 = 그 분야를 이루는 KIS 업종지수의 전일 대비율(KIS 값 그대로). 코스피·코스닥 두 업종으로 된 분야는 두 지수의 대비율을 그 분야 종목의 시장별 시총 합(전일 기준 종목 마스터)으로 가중";
/// KR sector rule.
pub const RULE_KR_SECTOR: &str = "국장 섹터 = 그 섹터 분야들의 대비율을 분야 종목 시총 합(전일 기준)으로 가중한 평균 — 값이 있는 분야만, 덮은 시총 비중을 함께 표기";
/// US field rule.
pub const RULE_US_FIELD: &str = "미장 분야 = 그 분야의 스윕 종목(시총 상위 표본) 전일 대비율(KIS rate 그대로)을 시총으로 가중한 평균 — 덮은 시총 비중을 함께 표기";
/// US sector rule.
pub const RULE_US_SECTOR: &str =
    "미장 섹터 = 분류표가 그 섹터에 짝지은 SPDR 섹터 ETF 의 전일 대비율(KIS rate 그대로)";

fn graph<'a>(index: &'a AtlasIndex, market: &str) -> &'a MarketGraph {
    if market == "US" { &index.us } else { &index.kr }
}

/// Whether a fund key is a US ticker (the taxonomy also maps KR sector ETFs, six digits).
fn is_us_fund(fund: &str) -> bool {
    !fund.is_empty() && fund.bytes().all(|b| b.is_ascii_uppercase())
}

// ── demand ───────────────────────────────────────────────────────────────────

/// The sweep demand of the atlas `index` at `now_ns` (memo §10).
pub fn sweep_demand(index: &AtlasIndex, now_ns: i64) -> SweepDemandDocument {
    let tree = &index.tree;
    let mut markets = Vec::new();

    // KR: every map instrument; every KIS code a KR field is made of.
    let kr = &index.kr;
    let mut codes: Vec<String> = tree
        .fields
        .iter()
        .filter(|f| f.market == "KR")
        .filter_map(|f| match &f.source {
            FieldSource::Kis(codes) => Some(codes.clone()),
            FieldSource::Us(..) => None,
        })
        .flatten()
        .collect();
    // The benchmark's index (the portfolio panel's "지수 대비", DESK-1018 §3.3).
    let kr_bench = benchmark_of(index, "KR").and_then(|b| b.kis_index_code.clone());
    codes.extend(kr_bench.iter().cloned());
    codes.sort();
    codes.dedup();
    let instruments: Vec<SweepInstrument> = kr
        .nodes
        .iter()
        .map(|n| SweepInstrument {
            symbol: n.code.clone(),
            venue: None,
        })
        .collect();
    if !instruments.is_empty() || !codes.is_empty() {
        markets.push(SweepMarket {
            market: MarketId::Kr,
            cadence_s: KR_CADENCE_S,
            basis: format!(
                "국장 지도 전 종목 {} · KIS 업종지수 {}{}",
                instruments.len(),
                codes.len(),
                kr_bench
                    .as_deref()
                    .map_or_else(String::new, |c| format!("(기준 지수 {c} 포함)"))
            ),
            indices: codes,
            instruments,
        });
    }

    // US: each field's largest first, then the largest overall, to US_TOP_N; the SPDR funds.
    let us = &index.us;
    let cap = |node: usize| us.nodes[node].cap.unwrap_or(-1);
    let mut chosen: Vec<usize> = Vec::new();
    for field in tree.fields.iter().filter(|f| f.market == "US") {
        let mut members = field.members.clone();
        members.sort_by_key(|n| std::cmp::Reverse(cap(*n)));
        chosen.extend(
            members
                .into_iter()
                .filter(|n| cap(*n) > 0)
                .take(US_FIELD_FLOOR),
        );
    }
    chosen.sort_by_key(|n| std::cmp::Reverse(cap(*n)));
    chosen.dedup();
    chosen.truncate(US_TOP_N);
    if chosen.len() < US_TOP_N {
        let mut rest: Vec<usize> = (0..us.nodes.len())
            .filter(|n| cap(*n) > 0 && !chosen.contains(n))
            .collect();
        rest.sort_by_key(|n| std::cmp::Reverse(cap(*n)));
        chosen.extend(rest.into_iter().take(US_TOP_N - chosen.len()));
    }
    // The map's exchange (the screener's `exchange`) names the KIS venue, so a map ticker outside
    // the collector's `--us-venues` table (the runner's universe) is still asked; an exchange KIS
    // does not quote is left to that table.
    let mut instruments: Vec<SweepInstrument> = chosen
        .iter()
        .map(|n| SweepInstrument {
            symbol: us.nodes[*n].code.clone(),
            venue: UsVenue::parse(&us.nodes[*n].board)
                .ok()
                .map(|venue| venue.realtime_code().to_string()),
        })
        .collect();
    let funds: Vec<String> = tree
        .taxonomy
        .as_deref()
        .map(|t| {
            t.fund_sectors
                .keys()
                .filter(|k| is_us_fund(k))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    for fund in &funds {
        instruments.push(SweepInstrument {
            symbol: fund.clone(),
            venue: Some(SPDR_VENUE.to_string()),
        });
    }
    // The benchmark (the portfolio panel's "지수 대비"), on the registry's KIS exchange.
    let us_bench = benchmark_of(index, "US")
        .filter(|b| !instruments.iter().any(|i| i.symbol == b.instrument_id));
    if let Some(b) = us_bench {
        instruments.push(SweepInstrument {
            symbol: b.instrument_id.clone(),
            venue: b.kis_excd.clone(),
        });
    }
    if !chosen.is_empty() || !funds.is_empty() {
        markets.push(SweepMarket {
            market: MarketId::Us,
            cadence_s: US_CADENCE_S,
            indices: Vec::new(),
            basis: format!(
                "시총 상위 {} 기준(분야마다 최소 {}) · SPDR 섹터 ETF {}{}",
                chosen.len(),
                US_FIELD_FLOOR,
                funds.len(),
                us_bench.map_or_else(String::new, |b| format!(" · 기준 종목 {}", b.instrument_id))
            ),
            instruments,
        });
    }
    SweepDemandDocument::new(now_ns, "stock-surface atlas", markets)
}

// ── the store, read ──────────────────────────────────────────────────────────

/// One market's rows of the store.
#[derive(Clone, Debug, Default)]
pub struct MarketRows {
    /// Latest row per instrument.
    pub stocks: HashMap<String, StoredStock>,
    /// The newest minute per KIS code.
    pub index_latest: HashMap<String, StoredIndex>,
    /// Per KIS code, the latest day's `(minute_ns, change_bp)`.
    pub index_series: BTreeMap<String, Vec<(i64, i64)>>,
    /// The newest stock-tier cycle.
    pub stock_cycle: Option<CycleRecord>,
    /// The newest index-tier cycle.
    pub index_cycle: Option<CycleRecord>,
    /// How many index minutes of the market the store held, and the newest one's label, when
    /// read ([`SweepReader::index_minutes_of`] — with the two cycles, what [`read_snapshot_after`]
    /// keeps a market's rows on).
    pub index_minutes: (i64, Option<i64>),
}

/// The latest day's index minutes are read from this long before the newest one: a local day is
/// at most 25 hours (a DST change), so every minute of the newest one's day is after it.
const INDEX_DAY_SPAN_NS: i64 = 26 * 3_600 * 1_000_000_000;

/// What [`read_snapshot`] read.
#[derive(Debug, Default)]
pub struct SweepSnapshot {
    /// The store's newest cycle id (0 = no store or no cycle).
    pub generation: i64,
    /// KR rows.
    pub kr: MarketRows,
    /// US rows.
    pub us: MarketRows,
    /// `source.files` entry of the store.
    pub file: Option<SourceFile>,
    /// Why there is nothing to read.
    pub blank: Option<String>,
}

impl SweepSnapshot {
    /// `market`'s rows (`KR`, else `US`).
    pub fn rows(&self, market: &str) -> &MarketRows {
        if market == "US" { &self.us } else { &self.kr }
    }
}

const STORE_MISSING: &str =
    "스윕 저장소 없음 — 수집기(stock-stream)의 지도 스윕이 아직 한 번도 돌지 않음";

/// The store's newest cycle id under `state_dir` (0 when absent): a reader
/// rebuilds only when it moved.
pub fn generation(state_dir: &Path) -> i64 {
    SweepReader::open(state_dir)
        .ok()
        .flatten()
        .and_then(|r| r.generation().ok())
        .unwrap_or(0)
}

/// Reads the store below `state_dir`.
pub fn read_snapshot(state_dir: &Path) -> SweepSnapshot {
    read_store(state_dir, &[MarketId::Kr, MarketId::Us], 0, None)
}

/// [`read_snapshot`], keeping `previous`'s rows of a market the store has not moved since — the
/// same snapshot. A market's rows (`stock_latest`, `index_minute`) change only through that
/// market's cycle, written in the transaction that adds its `cycle` row ([`read_for_kept`]), and
/// pruning drops old index minutes: while its newest stock and index cycles and its minute count
/// and newest minute are the ones `previous` read, its rows are what was read. The other market's
/// cycle re-reads only that market (11-04: each US cycle read the KR store's 27,135 index minutes
/// again, and the map's 30 s rebuild both markets whole).
pub fn read_snapshot_after(state_dir: &Path, previous: Option<&SweepSnapshot>) -> SweepSnapshot {
    read_store(state_dir, &[MarketId::Kr, MarketId::Us], 0, previous)
}

/// Reads `market`'s rows of the store below `state_dir`, its index minutes from `since_ns` on
/// (the portfolio panel: one market, the day's sessions — [`read_snapshot`] reads both markets
/// from the start); the other market's rows stay empty.
pub fn read_for(state_dir: &Path, market: MarketId, since_ns: i64) -> SweepSnapshot {
    read_store(state_dir, &[market], since_ns, None)
}

/// One market's read [`read_for_kept`] keeps between answers.
struct KeptSweep {
    /// The store's newest cycle id when it was read.
    generation: i64,
    /// The store file's stamp `source.files` carries.
    mtime: Option<String>,
    /// The index-minute floor it was read with.
    since_ns: i64,
    snapshot: Arc<SweepSnapshot>,
}

fn kept_sweeps() -> &'static Mutex<HashMap<(PathBuf, &'static str), KeptSweep>> {
    static KEPT: OnceLock<Mutex<HashMap<(PathBuf, &'static str), KeptSweep>>> = OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// [`read_for`], kept between answers: the portfolio panel and the lists read every
/// position's sweep mark through it, and before this every answer re-read the market's whole
/// `stock_latest` (KR ≈ 2,700 rows) and its index minutes for a dozen marks.
///
/// What it answers is what [`read_for`] would: the store changes only through a cycle's
/// write, which adds a `cycle` row in the same transaction, so while the newest cycle id and
/// the file's stamp stand, `stock_latest` and the newest cycles are what was read. The index
/// minutes are the one part that depends on `since_ns`; a kept read is reused only when its
/// floor is no later and it found no minute — a later floor over the same rows finds none
/// either (the panel's floor is the answer's own clock, so a minute is rarely after it). Pruning
/// drops only old minutes and old cycle rows, never the newest. A blank read is never kept.
pub fn read_for_kept(state_dir: &Path, market: MarketId, since_ns: i64) -> Arc<SweepSnapshot> {
    let key = (state_dir.to_path_buf(), market.code());
    let mtime = store_mtime(&state_dir.join(SWEEP_STORE_FILE));
    let generation = SweepReader::open(state_dir)
        .ok()
        .flatten()
        .and_then(|reader| reader.generation().ok());
    if let Some(generation) = generation {
        let kept = kept_sweeps().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(held) = kept.get(&key) {
            let rows = held.snapshot.rows(market.code());
            if held.generation == generation
                && held.mtime == mtime
                && held.since_ns <= since_ns
                && rows.index_latest.is_empty()
                && rows.index_series.is_empty()
            {
                return Arc::clone(&held.snapshot);
            }
        }
    }
    let snapshot = Arc::new(read_for(state_dir, market, since_ns));
    let mut kept = kept_sweeps().lock().unwrap_or_else(|p| p.into_inner());
    if snapshot.blank.is_none() && Some(snapshot.generation) == generation {
        kept.insert(
            key,
            KeptSweep {
                generation: snapshot.generation,
                mtime,
                since_ns,
                snapshot: Arc::clone(&snapshot),
            },
        );
    } else {
        kept.remove(&key);
    }
    snapshot
}

fn store_mtime(path: &Path) -> Option<String> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_micros()).ok())
        .and_then(rfc3339_micros)
}

fn read_store(
    state_dir: &Path,
    markets: &[MarketId],
    since_ns: i64,
    previous: Option<&SweepSnapshot>,
) -> SweepSnapshot {
    let path = state_dir.join(SWEEP_STORE_FILE);
    let mtime = store_mtime(&path);
    let file = |status: SourceStatus, blank: Option<String>| SourceFile {
        name: "live_sweep",
        path: path.display().to_string(),
        mtime: mtime.clone(),
        status,
        blank_reason: blank,
    };
    let reader = match SweepReader::open(state_dir) {
        Ok(Some(reader)) => reader,
        Ok(None) => {
            return SweepSnapshot {
                file: Some(file(SourceStatus::Missing, Some(STORE_MISSING.to_string()))),
                blank: Some(STORE_MISSING.to_string()),
                ..SweepSnapshot::default()
            };
        }
        Err(error) => {
            let why = format!("스윕 저장소를 읽을 수 없음 — {error}");
            return SweepSnapshot {
                file: Some(file(SourceStatus::Unreadable, Some(why.clone()))),
                blank: Some(why),
                ..SweepSnapshot::default()
            };
        }
    };
    let read_market = |market: MarketId| -> Result<MarketRows, String> {
        let stock_cycle = reader
            .last_cycle(market, SweepTier::Stock)
            .map_err(|e| e.to_string())?;
        let index_cycle = reader
            .last_cycle(market, SweepTier::Index)
            .map_err(|e| e.to_string())?;
        let index_minutes = reader.index_minutes_of(market).map_err(|e| e.to_string())?;
        if let Some(kept) = previous
            .filter(|p| p.blank.is_none())
            .map(|p| p.rows(market.code()))
            && kept.stock_cycle == stock_cycle
            && kept.index_cycle == index_cycle
            && kept.index_minutes == index_minutes
        {
            return Ok(kept.clone());
        }
        let stocks = reader
            .stocks(market)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|s| (s.quote.code.clone(), s))
            .collect();
        // From a day before the newest minute, never before `since_ns` (11-04: the whole
        // three-day keep was read and sorted for the one day kept below).
        let floor = index_minutes.1.map_or(since_ns, |newest| {
            since_ns.max(newest.saturating_sub(INDEX_DAY_SPAN_NS))
        });
        let minutes = reader.indices(market, floor).map_err(|e| e.to_string())?;
        // The latest day's minutes only (the day of the newest minute, KST for KR).
        let day = |ns: i64| {
            stock_data::calendar::session::local_datetime(
                ns,
                stock_data::calendar::market_tz(market),
            )
            .date_naive()
        };
        let last_day = minutes.last().map(|m| day(m.minute_ns));
        let mut index_latest: HashMap<String, StoredIndex> = HashMap::new();
        let mut index_series: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
        for minute in minutes {
            if Some(day(minute.minute_ns)) != last_day {
                continue;
            }
            if let Some(change) = minute.change_bp {
                index_series
                    .entry(minute.code.clone())
                    .or_default()
                    .push((minute.minute_ns, change));
            }
            index_latest.insert(minute.code.clone(), minute);
        }
        Ok(MarketRows {
            stocks,
            index_latest,
            index_series,
            stock_cycle,
            index_cycle,
            index_minutes,
        })
    };
    let outcome = (|| -> Result<SweepSnapshot, String> {
        Ok(SweepSnapshot {
            generation: reader.generation().map_err(|e| e.to_string())?,
            kr: if markets.contains(&MarketId::Kr) {
                read_market(MarketId::Kr)?
            } else {
                MarketRows::default()
            },
            us: if markets.contains(&MarketId::Us) {
                read_market(MarketId::Us)?
            } else {
                MarketRows::default()
            },
            file: Some(file(SourceStatus::Ok, None)),
            blank: None,
        })
    })();
    outcome.unwrap_or_else(|why| {
        let why = format!("스윕 저장소를 읽을 수 없음 — {why}");
        SweepSnapshot {
            file: Some(file(SourceStatus::Unreadable, Some(why.clone()))),
            blank: Some(why),
            ..SweepSnapshot::default()
        }
    })
}

// ── one value for another reader (the portfolio panel, DESK-1018 §3.3) ─────────

/// The benchmark registry's row of `market` the atlas tree read (`None` = no registry or no row
/// for the market: the tree's `benchmark.blank_reason` says which).
pub fn benchmark_of<'a>(index: &'a AtlasIndex, market: &str) -> Option<&'a Benchmark> {
    index.tree.market(market)?.benchmark_entry.as_ref()
}

/// The SPDR sector fund the taxonomy pairs with declared sector `sector` (`fund_sectors`) — the
/// US sector's intraday source ([`RULE_US_SECTOR`]).
pub fn sector_fund(taxonomy: &Taxonomy, sector: usize) -> Option<String> {
    taxonomy
        .fund_sectors
        .iter()
        .find(|(k, v)| **v == sector && is_us_fund(k))
        .map(|(k, _)| k.clone())
}

/// One swept change rate as KIS stated it (against KIS's previous close) and when its answer
/// arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// KIS change rate, bp.
    pub change_bp: i64,
    /// When the answer arrived, Unix ns.
    pub received_ns: i64,
}

fn missing_list(missing: &[String]) -> String {
    if missing.is_empty() {
        "빠진 칸 기록 없음".to_string()
    } else {
        format!("빠진 칸: {}", missing.join(","))
    }
}

/// The newest minute of KR industry index `code` — the reading [`RULE_KR_FIELD`] combines — or
/// why there is none.
pub fn index_reading(rows: &MarketRows, code: &str) -> Result<Reading, Value> {
    let Some(row) = rows.index_latest.get(code) else {
        return Err(blank::not_ready(
            format!(
                "스윕 저장소에 업종지수 {code} 의 행이 없음 — 수요에 든 뒤 첫 업종지수 주기 전이거나 KIS 가 답하지 않음"
            ),
            None,
            None,
            "",
        ));
    };
    row.change_bp
        .map(|change_bp| Reading {
            change_bp,
            received_ns: row.received_ns,
        })
        .ok_or_else(|| {
            blank::unjudgeable(
                format!(
                    "KIS 업종지수 {code} 응답에 전일 대비율 칸이 없거나 숫자가 아님({})",
                    missing_list(&row.missing)
                ),
                "KIS 업종지수 스윕(FHPUP02100000)",
                "칸 없음",
            )
        })
}

/// The stock-tier row of `symbol` (an instrument or a fund) in `market`, or why there is none.
pub fn stock_reading(rows: &MarketRows, market: &str, symbol: &str) -> Result<Reading, Value> {
    let tr = if market == "US" {
        "HHDFS00000300"
    } else {
        "FHKST11300006"
    };
    let Some(row) = rows.stocks.get(symbol) else {
        return Err(blank::not_ready(
            format!(
                "스윕 저장소에 {symbol} 의 종목 행이 없음 — 수요에 든 뒤 첫 종목 주기 전이거나 KIS 가 답하지 않음"
            ),
            None,
            None,
            "",
        ));
    };
    row.quote
        .change_bp
        .map(|change_bp| Reading {
            change_bp,
            received_ns: row.received_ns,
        })
        .ok_or_else(|| {
            blank::unjudgeable(
                format!(
                    "KIS 시세 응답에 {symbol} 의 전일 대비율 칸이 없거나 숫자가 아님({})",
                    missing_list(&row.quote.missing)
                ),
                &format!("종목 스윕({tr})"),
                "칸 없음",
            )
        })
}

/// `market`'s sweep cycle, ns.
pub fn cycle_ns(market: &str) -> i64 {
    i64::from(if market == "US" {
        US_CADENCE_S
    } else {
        KR_CADENCE_S
    }) * 1_000_000_000
}

/// Whether `session_state` (`ui.market_session.v1`) is the regular session — when the sweep runs.
pub fn in_session(session_state: Option<&str>) -> bool {
    matches!(session_state, Some("REGULAR" | "CLOSE_AUCTION"))
}

/// `market`'s status in `snap` (module doc "Status") and why it is not `LIVE`.
pub fn status(
    snap: &SweepSnapshot,
    market: &str,
    session_state: Option<&str>,
    now_ns: i64,
) -> (&'static str, Option<String>) {
    let rows = snap.rows(market);
    let stock_finished = rows.stock_cycle.as_ref().map(|c| c.finished_ns);
    let has_rows = !rows.stocks.is_empty() || !rows.index_latest.is_empty();
    if let Some(why) = &snap.blank {
        ("NOT_READY", Some(why.clone()))
    } else if !has_rows {
        (
            "NOT_READY",
            Some("스윕 행 없음 — 정규장에서 첫 주기가 돌면 채워짐".to_string()),
        )
    } else if !in_session(session_state) {
        (
            "CLOSED",
            Some(format!(
                "정규장 밖({}) — 값은 마지막 정규장 스윕의 것",
                session_state.map_or("세션 상태 입력 없음", market_session::state_word)
            )),
        )
    } else if stock_finished.is_none_or(|f| now_ns - f > STALE_CYCLES * cycle_ns(market)) {
        (
            "STALE",
            Some(format!("마지막 종목 주기가 {STALE_CYCLES}주기보다 오래됨")),
        )
    } else {
        ("LIVE", None)
    }
}

// ── the model ────────────────────────────────────────────────────────────────

fn pct(bp: f64) -> f64 {
    (bp / 100.0 * 100.0).round() / 100.0
}

fn at(ns: i64) -> Value {
    json!(rfc3339_micros(ns / 1_000))
}

fn cycle_json(cycle: Option<&CycleRecord>) -> Value {
    cycle.map_or(Value::Null, |c| {
        let mut out = json!({
            "id": c.id,
            "started_at": at(c.started_ns),
            "finished_at": at(c.finished_ns),
            "asked": c.asked,
            "answered": c.answered,
            "failed": c.failed,
            "rate_limited": c.rate_limited,
            "quiet": c.quiet,
            "basis": c.basis,
            "note": c.note,
        });
        // `CycleRecord::note` = why something was skipped or refused, if anything was.
        blank::reason_nulls(&mut out, |key: &str| match key {
            "note" => blank::not_applicable("이 주기에 건너뛰거나 거절된 요청 없음 — 메모 없음"),
            _ => blank::unjudgeable(
                "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "live_sweep cycle",
                "범위 밖",
            ),
        });
        out
    })
}

/// Why a US group's advancing or declining count is blank: no swept member moved that way (a
/// count is kept only once one did).
fn breadth_blank(key: &str) -> Value {
    blank::not_applicable(format!(
        "스윕된 구성 종목 중 {} 종목 없음 — 셈을 내지 않음",
        if key == "adv" { "오른" } else { "내린" }
    ))
}

/// Why a stock or index tier has no cycle to show: none has finished in the store yet.
fn no_cycle(tier: &str) -> Value {
    blank::not_ready(
        format!("스윕 저장소에 끝난 {tier} 주기가 아직 없음"),
        None,
        None,
        "",
    )
}

/// The defensive line for a blank cell no arm names.
fn missing_value(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// A weighted mean of `(weight, change_bp)`, with the covered weight.
fn weighted(parts: &[(f64, f64)]) -> Option<(f64, f64)> {
    let total: f64 = parts.iter().map(|(w, _)| *w).sum();
    if total <= 0.0 {
        return None;
    }
    let mean = parts.iter().map(|(w, c)| w * c).sum::<f64>() / total;
    Some((mean, total))
}

/// The stock row of `node` when it carries a change.
fn stock_change(rows: &MarketRows, graph: &MarketGraph, node: usize) -> Option<i64> {
    rows.stocks.get(&graph.nodes[node].code)?.quote.change_bp
}

fn movers(rows: &MarketRows, graph: &MarketGraph, members: &[usize]) -> Value {
    let mut priced: Vec<(i64, usize)> = members
        .iter()
        .filter_map(|n| stock_change(rows, graph, *n).map(|c| (c, *n)))
        .collect();
    priced.sort_by_key(|(c, n)| (std::cmp::Reverse(*c), graph.nodes[*n].code.clone()));
    let item = |(c, n): &(i64, usize)| json!({"code": graph.nodes[*n].code, "name": graph.nodes[*n].name, "change_pct": pct(*c as f64)});
    let up: Vec<Value> = priced
        .iter()
        .filter(|(c, _)| *c > 0)
        .take(3)
        .map(item)
        .collect();
    let down: Vec<Value> = priced
        .iter()
        .rev()
        .filter(|(c, _)| *c < 0)
        .take(3)
        .map(item)
        .collect();
    json!({"up": up, "down": down})
}

/// `ui.atlas_intraday.v1` of `market`. `session_state` is the market's
/// `ui.market_session.v1` state at `now_ns` (`None` = the calendar could not say).
pub fn model(
    index: &AtlasIndex,
    snap: &SweepSnapshot,
    market: &str,
    session_state: Option<&str>,
    now_ns: i64,
) -> ModelOutput {
    let tree = &index.tree;
    let graph = graph(index, market);
    let rows = snap.rows(market);
    let cadence_ns = cycle_ns(market);
    let stock_finished = rows.stock_cycle.as_ref().map(|c| c.finished_ns);
    let (status, blank) = status(snap, market, session_state, now_ns);

    // Fields of this market.
    let mut field_change: HashMap<usize, (f64, f64)> = HashMap::new(); // field -> (change_bp, covered weight share 0..1)
    let mut fields_json = Vec::new();
    for (f, field) in tree
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.market == market)
    {
        let total_cap: f64 = field
            .members
            .iter()
            .filter_map(|n| graph.nodes[*n].cap)
            .map(|c| c as f64)
            .sum();
        let mut codes_json = Vec::new();
        let (mut adv, mut dec, mut up, mut down) =
            (None::<i64>, None::<i64>, None::<i64>, None::<i64>);
        let add = |acc: &mut Option<i64>, v: Option<i64>| {
            if let Some(v) = v {
                *acc = Some(acc.unwrap_or(0) + v);
            }
        };
        let (source, change, covered, field_blank) = match &field.source {
            FieldSource::Kis(codes) => {
                let mut parts = Vec::new();
                for code in codes {
                    let board = if code.as_str() < "1000" {
                        "KOSPI"
                    } else {
                        "KOSDAQ"
                    };
                    let board_cap: f64 = field
                        .members
                        .iter()
                        .filter(|n| graph.nodes[**n].board == board)
                        .filter_map(|n| graph.nodes[*n].cap)
                        .map(|c| c as f64)
                        .sum();
                    let reading = rows.index_latest.get(code);
                    if let Some(r) = reading {
                        add(&mut adv, r.adv);
                        add(&mut dec, r.dec);
                        add(&mut up, r.limit_up);
                        add(&mut down, r.limit_down);
                    }
                    let change = reading.and_then(|r| r.change_bp);
                    if let Some(c) = change {
                        // A one-code field needs no weight.
                        let weight = if codes.len() == 1 { 1.0 } else { board_cap };
                        parts.push((weight, c as f64));
                    }
                    let mut row = json!({
                        "code": code,
                        "board": board,
                        "value": reading.and_then(|r| r.value).map(|v| v as f64 / 100.0),
                        "change_pct": change.map(|c| pct(c as f64)),
                        "adv": reading.and_then(|r| r.adv),
                        "dec": reading.and_then(|r| r.dec),
                        "missing": reading.map_or_else(|| vec!["(행 없음)".to_string()], |r| r.missing.clone()),
                    });
                    blank::reason_nulls(&mut row, |key: &str| match reading {
                        None => blank::not_ready(
                            format!("업종 코드 {code} 의 스윕 행이 아직 없음"),
                            None,
                            None,
                            "",
                        ),
                        Some(_) => blank::unjudgeable(
                            format!(
                                "KIS 업종지수 응답에 {key} 칸이 없거나 숫자가 아님(missing 참고)"
                            ),
                            "KIS 업종지수 스윕(FHPUP02100000)",
                            "칸 없음",
                        ),
                    });
                    codes_json.push(row);
                }
                let all = if codes.len() == 1 {
                    1.0
                } else {
                    codes
                        .iter()
                        .map(|code| {
                            let board = if code.as_str() < "1000" {
                                "KOSPI"
                            } else {
                                "KOSDAQ"
                            };
                            field
                                .members
                                .iter()
                                .filter(|n| graph.nodes[**n].board == board)
                                .filter_map(|n| graph.nodes[*n].cap)
                                .map(|c| c as f64)
                                .sum::<f64>()
                        })
                        .sum()
                };
                match weighted(&parts) {
                    Some((mean, w)) => (
                        "SECTOR_INDEX",
                        Some(mean),
                        if all > 0.0 { w / all } else { 1.0 },
                        None,
                    ),
                    None => ("SECTOR_INDEX", None, 0.0, Some("업종지수 값 없음")),
                }
            }
            FieldSource::Us(..) => {
                let parts: Vec<(f64, f64)> = field
                    .members
                    .iter()
                    .filter_map(|n| {
                        let cap = graph.nodes[*n].cap? as f64;
                        stock_change(rows, graph, *n).map(|c| (cap, c as f64))
                    })
                    .collect();
                for n in &field.members {
                    match stock_change(rows, graph, *n).map(|c| c.cmp(&0)) {
                        Some(Ordering::Greater) => add(&mut adv, Some(1)),
                        Some(Ordering::Less) => add(&mut dec, Some(1)),
                        _ => {}
                    }
                }
                match weighted(&parts) {
                    Some((mean, w)) => (
                        "CONSTITUENTS",
                        Some(mean),
                        if total_cap > 0.0 { w / total_cap } else { 0.0 },
                        None,
                    ),
                    None => (
                        "CONSTITUENTS",
                        None,
                        0.0,
                        Some("스윕 표본(시총 상위)에 든 종목 없음"),
                    ),
                }
            }
        };
        if let Some(c) = change {
            field_change.insert(f, (c, covered));
        }
        let mut row = json!({
            "id": field.id,
            "name": field.name,
            "sector": tree.sector_ref(field.sector),
            "source": source,
            "change_pct": change.map(pct),
            "coverage_bp": (covered * 10_000.0).round() as i64,
            "members": field.members.len(),
            "priced": field.members.iter().filter(|n| stock_change(rows, graph, **n).is_some()).count(),
            "adv": adv,
            "dec": dec,
            "limit_up": up,
            "limit_down": down,
            "codes": codes_json,
            "movers": movers(rows, graph, &field.members),
            "blank_reason": field_blank,
        });
        let kis = matches!(field.source, FieldSource::Kis(_));
        blank::reason_nulls(&mut row, |key: &str| match key {
            "sector" => tree.field_sector_blank(f),
            "change_pct" => blank::unjudgeable(
                field_blank.unwrap_or("분야 등락률 값 없음"),
                if kis {
                    "KIS 업종지수 스윕"
                } else {
                    "종목 스윕 표본"
                },
                "값 없음",
            ),
            "adv" | "dec" | "limit_up" | "limit_down" if kis => blank::unjudgeable(
                format!("구성 업종지수 스윕 행에 {key} 값이 없음(행 없음·칸 빠짐)"),
                "KIS 업종지수 스윕(FHPUP02100000)",
                "값 없음",
            ),
            "limit_up" | "limit_down" => {
                blank::not_applicable("미장은 상·하한가 제도가 없음 — 상한·하한 종목 수 없음")
            }
            "adv" | "dec" => breadth_blank(key),
            _ => missing_value(key, "장중 분야"),
        });
        fields_json.push(row);
    }

    // Sectors.
    let mut sectors_json = Vec::new();
    if let Some(taxonomy) = tree.taxonomy.as_deref() {
        for (s, decl) in taxonomy.sectors.iter().enumerate() {
            let fields: Vec<usize> = tree
                .fields
                .iter()
                .enumerate()
                .filter(|(_, f)| f.market == market && f.sector == Some(s))
                .map(|(i, _)| i)
                .collect();
            if fields.is_empty() {
                continue;
            }
            let (change, coverage, source, sector_blank) = if market == "US" {
                let fund = sector_fund(taxonomy, s);
                let change = fund
                    .as_ref()
                    .and_then(|k| rows.stocks.get(k))
                    .and_then(|r| r.quote.change_bp);
                (
                    change.map(|c| c as f64),
                    if change.is_some() { 10_000 } else { 0 },
                    json!({"kind": "ETF", "fund": fund}),
                    change.is_none().then_some("섹터 ETF 값 없음"),
                )
            } else {
                let sector_cap: f64 = fields
                    .iter()
                    .filter_map(|f| tree.fields[*f].mcap_sum)
                    .map(|c| c as f64)
                    .sum();
                let parts: Vec<(f64, f64)> = fields
                    .iter()
                    .filter_map(|f| {
                        let (c, _) = field_change.get(f)?;
                        Some((tree.fields[*f].mcap_sum? as f64, *c))
                    })
                    .collect();
                match weighted(&parts) {
                    Some((mean, w)) => (
                        Some(mean),
                        if sector_cap > 0.0 {
                            (w / sector_cap * 10_000.0).round() as i64
                        } else {
                            0
                        },
                        json!({"kind": "FIELDS"}),
                        None,
                    ),
                    None => (
                        None,
                        0,
                        json!({"kind": "FIELDS"}),
                        Some("값이 있는 분야 없음"),
                    ),
                }
            };
            let sum = |pick: fn(&Value) -> Option<i64>| -> Option<i64> {
                let values: Vec<i64> = fields_json
                    .iter()
                    .filter(|fj| fj["sector"]["id"] == json!(decl.id))
                    .filter_map(pick)
                    .collect();
                (!values.is_empty()).then(|| values.iter().sum())
            };
            // KR: the sector's intraday tail, its fields' index series combined minute by minute.
            let tail = if market == "KR" {
                sector_tail(tree, graph, rows, &fields)
            } else {
                Value::Null
            };
            let mut source = source;
            blank::reason_nulls(&mut source, |key: &str| match key {
                "fund" => blank::unjudgeable(
                    "선언 매핑(fund_sectors)에 이 섹터의 SPDR 섹터 ETF 가 없음",
                    "config/atlas_taxonomy.v1.json fund_sectors",
                    "선언 없음",
                ),
                _ => missing_value(key, "장중 섹터 원천"),
            });
            let mut row = json!({
                "id": decl.id,
                "name": decl.name,
                "change_pct": change.map(pct),
                "coverage_bp": coverage,
                "source": source,
                "fields": fields.len(),
                "fields_priced": fields.iter().filter(|f| field_change.contains_key(*f)).count(),
                "adv": sum(|v| v["adv"].as_i64()),
                "dec": sum(|v| v["dec"].as_i64()),
                "limit_up": sum(|v| v["limit_up"].as_i64()),
                "limit_down": sum(|v| v["limit_down"].as_i64()),
                "tail": tail,
                "blank_reason": sector_blank,
            });
            let us = market == "US";
            blank::reason_nulls(&mut row, |key: &str| match key {
                "change_pct" => blank::unjudgeable(
                    sector_blank.unwrap_or("섹터 등락률 값 없음"),
                    if us {
                        "SPDR 섹터 ETF 스윕"
                    } else {
                        "구성 분야 업종지수"
                    },
                    "값 없음",
                ),
                "tail" => blank::not_applicable(
                    "미장 섹터 장중 꼬리 없음 — 스윕은 종목·ETF 의 최신 값만 저장(분 단위 이력 없음)",
                ),
                "limit_up" | "limit_down" if us => {
                    blank::not_applicable("미장은 상·하한가 제도가 없음 — 상한·하한 종목 수 없음")
                }
                "adv" | "dec" if us => breadth_blank(key),
                "adv" | "dec" | "limit_up" | "limit_down" => blank::unjudgeable(
                    format!("구성 분야 업종지수 스윕 행에 {key} 값이 없음"),
                    "KIS 업종지수 스윕(FHPUP02100000)",
                    "값 없음",
                ),
                _ => missing_value(key, "장중 섹터"),
            });
            sectors_json.push(row);
        }
    }

    // Instruments: [code, change_bp, price, received_at_ms, turnover] for every priced member of the
    // map — turnover = today's traded value as KIS stated it (KR `acml_tr_pbmn`, won; the US price TR
    // states none, so `null` there) — the market map's "size by turnover" (DESK-1018 §3.2).
    let scale = if market == "US" { 4 } else { 0 };
    let mut stocks: Vec<Value> = graph
        .nodes
        .iter()
        .filter_map(|node| {
            let row = rows.stocks.get(&node.code)?;
            Some(json!([
                node.code,
                row.quote.change_bp,
                row.quote.price,
                row.received_ns / 1_000_000,
                row.quote.turnover
            ]))
        })
        .collect();
    stocks.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));

    let mut data = json!({
        "market": market,
        "status": status,
        "blank_reason": blank,
        "session_state": session_state,
        "as_of": stock_finished.map(at),
        "index_as_of": rows.index_cycle.as_ref().map(|c| at(c.finished_ns)),
        "source": {
            "stock": {
                "tr": if market == "US" { "HHDFS00000300" } else { "FHKST11300006" },
                "cadence_s": cadence_ns / 1_000_000_000,
                "basis": rows.stock_cycle.as_ref().map(|c| c.basis.clone()),
                "last_cycle": cycle_json(rows.stock_cycle.as_ref()),
            },
            "index": if market == "KR" {
                json!({"tr": "FHPUP02100000", "cadence_s": KR_CADENCE_S, "last_cycle": cycle_json(rows.index_cycle.as_ref())})
            } else {
                Value::Null
            },
            "store_generation": snap.generation,
        },
        "rule": {
            "version": RULE_VERSION,
            "field": if market == "US" { RULE_US_FIELD } else { RULE_KR_FIELD },
            "sector": if market == "US" { RULE_US_SECTOR } else { RULE_KR_SECTOR },
            "caps": "지도 종목 마스터의 시총(국장 억원·미장 달러, 전일 기준) — 실시간 시총 아님",
        },
        "taxonomy_review": tree.review_state(),
        "sectors": sectors_json,
        "fields": fields_json,
        "stock_columns": ["code", "change_bp", "price", "received_at_ms", "turnover"],
        "turnover_unit": if market == "US" { Value::Null } else { json!("KRW") },
        "turnover_blank_reason": if market == "US" {
            // The quote TR is `source.stock.tr` (a machine field); the sentence is screen text.
            json!("미장 해외주식 현재가 응답에 거래대금 칸이 없음 — 지도 넓이 '거래대금'은 국장만")
        } else {
            Value::Null
        },
        "price_scale": scale,
        "stocks": stocks,
        "gaps": if market == "US" {
            json!([
                {"field": "us_tail", "reason": "미장 장중 꼬리 — 스윕은 종목·ETF 의 최신 값만 저장(분 단위 이력 없음)"},
                {"field": "us_breadth", "reason": "미장 분야 상승·하락 수는 스윕 표본(시총 상위) 안에서만 셈"},
            ])
        } else {
            json!([])
        },
    });
    let no_index = || blank::not_applicable("미장은 업종지수 스윕 없음 — 섹터는 SPDR 섹터 ETF");
    if let Some(stock) = data.pointer_mut("/source/stock") {
        blank::reason_nulls(stock, |key: &str| match key {
            "basis" | "last_cycle" => no_cycle("종목"),
            _ => missing_value(key, "장중 종목 스윕 원천"),
        });
    }
    if let Some(index_tier) = data
        .pointer_mut("/source/index")
        .filter(|tier| tier.is_object())
    {
        blank::reason_nulls(index_tier, |key: &str| match key {
            "last_cycle" => no_cycle("업종지수"),
            _ => missing_value(key, "장중 업종지수 스윕 원천"),
        });
    }
    if let Some(source) = data.get_mut("source") {
        blank::reason_nulls(source, |key: &str| match key {
            "index" => no_index(),
            _ => missing_value(key, "장중 스윕 원천"),
        });
    }
    blank::reason_nulls(&mut data, |key: &str| match key {
        "session_state" => blank::unjudgeable(
            "거래일 달력이 지금 이 시장의 세션 상태를 말하지 못함",
            "시장 세션 판정",
            "판정 못 함",
        ),
        "as_of" => no_cycle("종목"),
        "index_as_of" if market == "US" => no_index(),
        "index_as_of" => no_cycle("업종지수"),
        "taxonomy_review" => tree.review_state_blank(),
        _ => missing_value(key, "장중 지도"),
    });
    ModelOutput {
        data,
        files: snap.file.clone().into_iter().collect(),
        volatile: &[],
    }
}

/// A KR sector's tail: at each minute every field has a value at, the
/// fields' combined change (the sector rule over the fields' index series).
fn sector_tail(
    tree: &super::tree::Tree,
    graph: &MarketGraph,
    rows: &MarketRows,
    fields: &[usize],
) -> Value {
    // Field series: minute -> field change (the field rule per minute).
    let mut by_minute: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
    for f in fields {
        let field = &tree.fields[*f];
        let FieldSource::Kis(codes) = &field.source else {
            continue;
        };
        let Some(field_cap) = field.mcap_sum else {
            continue;
        };
        let mut minutes: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
        for code in codes {
            let board = if code.as_str() < "1000" {
                "KOSPI"
            } else {
                "KOSDAQ"
            };
            let weight = if codes.len() == 1 {
                1.0
            } else {
                field
                    .members
                    .iter()
                    .filter(|n| graph.nodes[**n].board == board)
                    .filter_map(|n| graph.nodes[*n].cap)
                    .map(|c| c as f64)
                    .sum()
            };
            for (minute, change) in rows.index_series.get(code).into_iter().flatten() {
                minutes
                    .entry(*minute)
                    .or_default()
                    .push((weight, *change as f64));
            }
        }
        for (minute, parts) in minutes {
            if parts.len() == codes.len()
                && let Some((mean, _)) = weighted(&parts)
            {
                by_minute
                    .entry(minute)
                    .or_default()
                    .push((field_cap as f64, mean));
            }
        }
    }
    let points: Vec<Value> = by_minute
        .into_iter()
        .filter_map(|(minute, parts)| {
            let (mean, _) = weighted(&parts)?;
            Some(json!([minute / 1_000_000, pct(mean)]))
        })
        .collect();
    json!({"columns": ["minute_ms", "change_pct"], "points": points})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weighted_mean_needs_weight_and_reports_it() {
        assert_eq!(weighted(&[]), None);
        assert_eq!(weighted(&[(0.0, 5.0)]), None);
        let (mean, w) = weighted(&[(3.0, 100.0), (1.0, -100.0)]).expect("mean");
        assert!((mean - 50.0).abs() < 1e-9);
        assert!((w - 4.0).abs() < 1e-9);
        assert!((pct(123.456) - 1.23).abs() < 1e-9);
    }

    #[test]
    fn a_reading_is_the_kis_rate_or_why_there_is_none() {
        let mut rows = MarketRows::default();
        assert_eq!(
            index_reading(&rows, "0001").unwrap_err()["code"],
            "NOT_READY"
        );
        let mut minute = StoredIndex {
            code: "0001".into(),
            minute_ns: 60,
            received_ns: 61,
            value: Some(270_000),
            change_bp: Some(85),
            adv: None,
            dec: None,
            unch: None,
            limit_up: None,
            limit_down: None,
            missing: Vec::new(),
        };
        rows.index_latest.insert("0001".into(), minute.clone());
        assert_eq!(
            index_reading(&rows, "0001"),
            Ok(Reading {
                change_bp: 85,
                received_ns: 61
            })
        );
        minute.change_bp = None;
        minute.missing = vec!["bstp_nmix_prdy_ctrt".into()];
        rows.index_latest.insert("0001".into(), minute);
        let why = index_reading(&rows, "0001").unwrap_err();
        assert_eq!(why["code"], "UNJUDGEABLE");
        assert!(
            why["text"]
                .as_str()
                .unwrap()
                .contains("bstp_nmix_prdy_ctrt")
        );
        assert_eq!(
            stock_reading(&rows, "US", "SPY").unwrap_err()["code"],
            "NOT_READY"
        );
    }

    #[test]
    fn the_status_follows_the_session_and_the_last_cycle() {
        let snap = SweepSnapshot {
            blank: Some("없음".into()),
            ..SweepSnapshot::default()
        };
        assert_eq!(status(&snap, "KR", Some("REGULAR"), 0).0, "NOT_READY");
        assert!(in_session(Some("CLOSE_AUCTION")));
        assert!(!in_session(Some("AFTER_HOURS")));
        assert_eq!(cycle_ns("US"), 90_000_000_000);
    }

    /// O-29: the closed reason names the session in words, never its code ("정규장 밖(AFTER_HOURS)").
    #[test]
    fn the_closed_reason_names_the_session_in_words() {
        for (code, word) in [
            ("AFTER_HOURS", "장 마감 뒤 시간외"),
            ("PRE_OPEN", "장 시작 전"),
            ("CLOSED", "장 닫힘"),
        ] {
            assert_eq!(market_session::state_word(code), word);
        }
        assert_eq!(market_session::state_word("NEW_STATE"), "NEW_STATE");
    }

    fn same_rows(a: &MarketRows, b: &MarketRows) {
        assert_eq!(a.stocks, b.stocks);
        assert_eq!(a.index_latest, b.index_latest);
        assert_eq!(a.index_series, b.index_series);
        assert_eq!(a.stock_cycle, b.stock_cycle);
        assert_eq!(a.index_cycle, b.index_cycle);
        assert_eq!(a.index_minutes, b.index_minutes);
    }

    /// DESK-1101-RUN P0-9 `sweep`: a snapshot read after another keeps the rows of the market the
    /// store has not moved (its cycles, minute count and newest minute as read) and reads the
    /// other — equal to a fresh read every time; the latest day is the day of the newest minute,
    /// read from a day before it, the same minutes as a read from the start.
    #[test]
    fn a_snapshot_after_another_reads_only_the_market_that_moved() {
        use stock_stream::live::sweep::{IndexQuote, StockQuote, SweepStore};
        let dir = std::env::temp_dir().join(format!("sweep-after-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let mut store = SweepStore::open(&dir).expect("open");
        let cycle = |market: MarketId, tier: SweepTier, at: i64| CycleRecord {
            id: 0,
            market,
            tier,
            started_ns: at,
            finished_ns: at + 1,
            asked: 1,
            answered: 1,
            failed: 0,
            rate_limited: 0,
            quiet: false,
            basis: "b".into(),
            note: None,
        };
        let quote = |code: &str, price: i64| StockQuote {
            code: code.into(),
            price: Some(price),
            price_scale: 0,
            prev_close: Some(100),
            change_bp: Some(10),
            volume: None,
            turnover: None,
            missing: vec![],
        };
        let index = |change: i64| IndexQuote {
            code: "0001".into(),
            value: Some(1),
            change_bp: Some(change),
            adv: None,
            dec: None,
            unch: None,
            limit_up: None,
            limit_down: None,
            missing: vec![],
        };
        const DAY: i64 = 86_400_000_000_000;
        // 2023-11-14 00:00 UTC; KST 09:00 that day and the two days before.
        let day0 = 1_699_920_000_000_000_000_i64;
        let old = day0 - 2 * DAY;
        let today = [day0 + 60_000_000_000, day0 + 120_000_000_000];
        store
            .write(
                &cycle(MarketId::Kr, SweepTier::Stock, day0),
                &[(quote("005930", 101), day0)],
                &[],
            )
            .expect("kr stock");
        store
            .write(
                &cycle(MarketId::Kr, SweepTier::Index, day0 + 1),
                &[],
                &[(index(3), old), (index(5), today[0]), (index(7), today[1])],
            )
            .expect("kr index");
        store
            .write(
                &cycle(MarketId::Us, SweepTier::Stock, day0 + 2),
                &[(quote("AAPL", 200), day0)],
                &[],
            )
            .expect("us stock");
        let first = read_snapshot_after(&dir, None);
        same_snapshot(&first, &read_snapshot(&dir));
        // The latest day from a day before the newest minute: what a read of every minute keeps.
        let all = SweepReader::open(&dir)
            .expect("reader")
            .expect("store")
            .indices(MarketId::Kr, 0)
            .expect("minutes");
        assert_eq!(all.len(), 3);
        assert_eq!(
            first.kr.index_series["0001"],
            vec![(today[0], 5), (today[1], 7)],
            "the latest day only"
        );
        assert_eq!(first.kr.index_minutes, (3, Some(today[1])));
        // A US cycle: the KR rows are kept (a KR row changed without a KR cycle shows it — no
        // writer does that), the US rows read.
        let conn = rusqlite::Connection::open(dir.join(SWEEP_STORE_FILE)).expect("conn");
        conn.execute(
            "UPDATE stock_latest SET price = 999 WHERE market = 'KR'",
            [],
        )
        .expect("touch");
        store
            .write(
                &cycle(MarketId::Us, SweepTier::Stock, day0 + 3),
                &[(quote("AAPL", 205), day0 + 3)],
                &[],
            )
            .expect("us stock 2");
        let after_us = read_snapshot_after(&dir, Some(&first));
        let fresh = read_snapshot(&dir);
        assert_eq!(after_us.us.stocks["AAPL"].quote.price, Some(205));
        assert_eq!(
            after_us.kr.stocks["005930"].quote.price,
            Some(101),
            "KR kept"
        );
        assert_eq!(fresh.kr.stocks["005930"].quote.price, Some(999));
        assert_eq!(after_us.generation, fresh.generation);
        same_rows(&after_us.us, &fresh.us);
        // A KR cycle: KR read again, equal to fresh.
        store
            .write(
                &cycle(MarketId::Kr, SweepTier::Stock, day0 + 4),
                &[(quote("005930", 102), day0 + 4)],
                &[],
            )
            .expect("kr stock 2");
        let after_kr = read_snapshot_after(&dir, Some(&after_us));
        same_snapshot(&after_kr, &read_snapshot(&dir));
        assert_eq!(after_kr.kr.stocks["005930"].quote.price, Some(102));
        // Pruning took a KR minute (no cycle): the count moved, KR read again.
        conn.execute("DELETE FROM index_minute WHERE minute_ns = ?1", [old])
            .expect("prune");
        conn.execute(
            "UPDATE stock_latest SET price = 777 WHERE market = 'KR'",
            [],
        )
        .expect("touch 2");
        let after_prune = read_snapshot_after(&dir, Some(&after_kr));
        same_snapshot(&after_prune, &read_snapshot(&dir));
        assert_eq!(after_prune.kr.stocks["005930"].quote.price, Some(777));
        assert_eq!(after_prune.kr.index_minutes, (2, Some(today[1])));
        // A blank earlier read keeps nothing.
        let blank = SweepSnapshot {
            blank: Some("x".into()),
            ..SweepSnapshot::default()
        };
        same_snapshot(
            &read_snapshot_after(&dir, Some(&blank)),
            &read_snapshot(&dir),
        );
        drop((conn, store));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn same_snapshot(a: &SweepSnapshot, b: &SweepSnapshot) {
        assert_eq!(a.generation, b.generation);
        same_rows(&a.kr, &b.kr);
        same_rows(&a.us, &b.us);
        assert_eq!(a.file, b.file);
        assert_eq!(a.blank, b.blank);
    }

    #[test]
    fn a_kept_sweep_read_is_the_fresh_read_until_a_cycle_lands() {
        use stock_stream::live::sweep::{IndexQuote, StockQuote, SweepStore};
        let dir = std::env::temp_dir().join(format!("sweep-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        // No store: blank, never kept.
        let none = read_for_kept(&dir, MarketId::Kr, 0);
        same_snapshot(&none, &read_for(&dir, MarketId::Kr, 0));
        assert!(none.blank.is_some());
        let mut store = SweepStore::open(&dir).expect("open");
        let cycle = |at: i64, tier: SweepTier| CycleRecord {
            id: 0,
            market: MarketId::Kr,
            tier,
            started_ns: at,
            finished_ns: at + 1,
            asked: 1,
            answered: 1,
            failed: 0,
            rate_limited: 0,
            quiet: false,
            basis: "b".into(),
            note: None,
        };
        let quote = |price: i64| StockQuote {
            code: "005930".into(),
            price: Some(price),
            price_scale: 0,
            prev_close: Some(100),
            change_bp: Some(10),
            volume: None,
            turnover: None,
            missing: vec![],
        };
        store
            .write(
                &cycle(10, SweepTier::Stock),
                &[(quote(101), 61_000_000_000)],
                &[],
            )
            .expect("w1");
        let index = IndexQuote {
            code: "0001".into(),
            value: Some(1),
            change_bp: Some(5),
            adv: None,
            dec: None,
            unch: None,
            limit_up: None,
            limit_down: None,
            missing: vec![],
        };
        store
            .write(
                &cycle(20, SweepTier::Index),
                &[],
                &[(index, 120_000_000_000)],
            )
            .expect("w2");
        // A floor after every minute: kept, and the same answer for a later floor.
        let late = 200_000_000_000;
        let first = read_for_kept(&dir, MarketId::Kr, late);
        let again = read_for_kept(&dir, MarketId::Kr, late + 1);
        assert!(
            Arc::ptr_eq(&first, &again),
            "an unmoved store is not re-read"
        );
        same_snapshot(&again, &read_for(&dir, MarketId::Kr, late + 1));
        // An earlier floor (minutes the kept read never saw): read again, and equal to fresh.
        let early = read_for_kept(&dir, MarketId::Kr, 0);
        assert!(!Arc::ptr_eq(&first, &early));
        assert_eq!(early.kr.index_latest.len(), 1);
        same_snapshot(&early, &read_for(&dir, MarketId::Kr, 0));
        // A read that found minutes is not reused even for the same floor.
        assert!(!Arc::ptr_eq(&early, &read_for_kept(&dir, MarketId::Kr, 0)));
        // A cycle lands: the next read sees it.
        let kept = read_for_kept(&dir, MarketId::Kr, late);
        store
            .write(
                &cycle(30, SweepTier::Stock),
                &[(quote(105), 300_000_000_000)],
                &[],
            )
            .expect("w3");
        let moved = read_for_kept(&dir, MarketId::Kr, late);
        assert!(!Arc::ptr_eq(&kept, &moved));
        assert_eq!(moved.kr.stocks["005930"].quote.price, Some(105));
        same_snapshot(&moved, &read_for(&dir, MarketId::Kr, late));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn us_funds_are_tickers_and_kr_funds_are_not() {
        assert!(is_us_fund("XLK"));
        assert!(!is_us_fund("139260"));
        assert!(!is_us_fund(""));
    }
}
