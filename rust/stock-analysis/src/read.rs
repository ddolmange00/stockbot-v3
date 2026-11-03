//! Serving one instrument's stage-1 analysis from the analysis lake (`stock-surface`).
//!
//! [`UniverseCache::snapshot`] finds the newest committed `analysis_universe` date partition
//! of a market, decodes it (with its `analysis_evaluations` and the market's
//! `fundamental_periods`) **once per committed generation**, and keeps it shared: a request
//! reads the partitions' `CURRENT` (a few bytes) and looks the instrument up by ticker.
//!
//! [`Snapshot::document`] renders the row in the shape of a `company_analysis.v1` document —
//! the shape the overview projection already reads — built in memory for the response, never
//! stored. Sections stage 1 does not cover are present in `evidence.sections` as
//! `UNSUPPORTED` with the reason "요청 시 채움", so the desk says why they are empty.
//! [`merge_deep`] lays a stored deep analysis over it: deep sections are kept, and the price
//! and financial groups are taken from whichever layer is newer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use arrow::array::{
    BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, ListArray, RecordBatch,
    StringArray,
};
use serde_json::{Map, Value, json};
use stock_lake::analysis_schema::{
    ANALYSIS_EVALUATIONS_DATASET, ANALYSIS_UNIVERSE_DATASET, PERIOD_NUMBER_COLUMNS,
    PIOTROSKI_CRITERIA,
};
use stock_lake::layout;
use stock_lake::{GenerationFiles, StringEq, Verify, read_files_where};

use crate::compute::select_periods_for;
use crate::error::{Result, invalid};
use crate::evaluate::{self, METRICS};
use crate::ingest::{periods_partition, read_committed};
use crate::staging::{PeriodRow, period_rows};
use crate::table::{
    column, f64_list, opt_bool, opt_date, opt_f64, opt_i32, opt_i64, opt_str, str_list,
};
use crate::time::{date_label, iso_utc};

/// The revision label of a stage-1 document.
pub const STAGE1_REVISION: &str = "company_analysis:analysis_universe.v1";
/// Reason written on every section stage 1 does not cover.
pub const ON_REQUEST: &str = "1단(전 종목 일괄) 범위 밖 — 이 종목의 심층 분석을 요청하면 채움(공시·뉴스·수급·컨센서스·지배구조)";
/// Deep sections a stage-1 document declares unsupported.
const DEEP_SECTIONS: [&str; 11] = [
    "business",
    "disclosures",
    "news",
    "ownership",
    "short",
    "consensus",
    "investor_flow",
    "short_flow",
    "governance",
    "credit_balance",
    "earnings_event",
];

/// `metric_evaluations.RULES` (text of the Python module).
fn rules() -> Value {
    json!({
        "group": "같은 시장 · 같은 identity.sector 의 저장 분석 정본(표본 = 그 지표가 유한수인 종목, 자기 포함)",
        "percentile": "자기를 뺀 동료 중 (작은 값 수 + 같은 값 수 ÷ 2) ÷ (표본 - 1) × 100 — 중간순위 0~100",
        "rank_high": "값이 큰 순서의 순위(1 = 최대)",
        "position": format!("백분위 ≥ {} → HIGH · ≤ {} → LOW · 그 사이 MIDDLE", evaluate::HIGH_AT, evaluate::LOW_AT),
        "verdict": "HIGHER_IS_FAVORABLE: HIGH=FAVORABLE·LOW=UNFAVORABLE · LOWER_IS_FAVORABLE: 반대 · NONE: null · MIDDLE=NEUTRAL",
        "self_history": "연간(ANNUAL) 재무 기간 값의 같은 백분위(회계연도 순)",
        "min_sector_sample": evaluate::MIN_SECTOR_SAMPLE,
        "min_self_sample": evaluate::MIN_SELF_SAMPLE,
        "as_of": "판정에 쓴 입력(자기 + 동료 정본 pit_cutoff) 중 가장 늦은 시각",
        "positive_only": "PER·PBR 은 0 이하 값을 비교에서 뺀다",
    })
}

/// Period rows decoded at a time when a snapshot is loaded (checked, then dropped).
const PERIOD_CHECK_ROWS: usize = 4_096;

/// One market's stage-1 analysis at one date, decoded.
#[derive(Debug)]
pub struct Snapshot {
    /// `KR` | `US`.
    pub market: String,
    /// Date partition (`YYYY-MM-DD`).
    pub date: String,
    /// Generations read: (universe, evaluations, periods).
    pub generations: (u64, u64, Option<u64>),
    universe: Vec<RecordBatch>,
    evaluations: Vec<RecordBatch>,
    by_symbol: HashMap<String, (usize, usize)>,
    evals_by_symbol: HashMap<String, Vec<(usize, usize)>>,
    /// The market's committed `fundamental_periods`, read for one instrument when a document is
    /// built for it ([`Periods`]).
    periods: Periods,
    /// Counts this snapshot among the live ones while it is held ([`live_snapshots`]).
    alive: Alive,
}

/// The period rows a snapshot answers for ([`Snapshot::periods_of`]): read from the lake for one
/// instrument when a document is built for it — the generation's files as its manifest lists
/// them, only the row groups and pages whose `instrument_id` statistics can hold the instrument
/// (`stock_lake::read_files_where`; the files are sorted by instrument and carry a page index),
/// each file's sha256 checked once per process. The load decodes and checks every row once, as
/// before, and keeps how many rows each instrument of the universe has.
///
/// 2026-10-11 the rows were held decoded (the receipt text and its parsed tree — 3.2 GB of a
/// 6.2 GB desk server), then kept columnar: 2026-11-03 the US batches still held 416 MB as Arrow
/// (389 MB of it the `flow_receipt` JSON, KR 48 MB — parquet footers of `market=US` gen 19 ·
/// `market=KR` gen 33), most of the stage-1 snapshots' 713 MB of a 5.2 GB desk heap that pages
/// out (the desk's 661–739 s stalls). Now nothing of them is held between documents.
#[derive(Debug, Default)]
struct Periods {
    /// The analysis lake root the files are under.
    root: PathBuf,
    /// The committed generation's files (`None` = no period was committed).
    files: Option<GenerationFiles>,
    /// `instrument → its rows` as the load decoded them (the instruments of `universe` only).
    rows: HashMap<String, usize>,
    /// The instruments read last and their rows, newest last, at most [`PERIODS_KEPT`]: a page
    /// builds one instrument's document several times — the overview, the quick drawer, the
    /// report's sections — each a read of the lake otherwise.
    recent: Mutex<std::collections::VecDeque<(String, Arc<Vec<PeriodRow>>)>>,
}

/// Instruments whose period rows a snapshot keeps after reading them ([`Periods::recent`]).
const PERIODS_KEPT: usize = 16;

impl Periods {
    /// The files of `generation` of the market's periods under `root`, and the rows `rows` counts.
    fn at(
        root: &Path,
        market: &str,
        generation: Option<u64>,
        rows: HashMap<String, usize>,
    ) -> Result<Periods> {
        let files = match generation {
            Some(generation) => Some(GenerationFiles::of(&stock_lake::reader::read_manifest_at(
                root,
                crate::compute::PERIODS_DATASET,
                &periods_partition(market),
                generation,
            )?)),
            None => None,
        };
        Ok(Periods {
            root: root.to_path_buf(),
            files,
            rows,
            recent: Mutex::default(),
        })
    }

    /// `instrument_id`'s rows, decoded and in file order — the rows the load counted for it,
    /// else an error (a generation collected or rewritten since, which the snapshot cannot
    /// answer for).
    fn of(&self, instrument_id: &str) -> Result<Vec<PeriodRow>> {
        let (Some(&count), Some(files)) = (self.rows.get(instrument_id), &self.files) else {
            return Ok(Vec::new());
        };
        {
            let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = recent.iter().position(|(id, _)| id == instrument_id)
                && let Some(kept) = recent.remove(at)
            {
                let rows = kept.1.as_ref().clone();
                recent.push_back(kept);
                return Ok(rows);
            }
        }
        let outcome = read_files_where(
            &self.root,
            files,
            Verify::Sha256,
            StringEq {
                column: "instrument_id",
                value: instrument_id,
            },
        )?;
        if !outcome.quarantined.is_empty() {
            return Err(invalid(format!(
                "{}/{} generation {}: {} file(s) do not verify now ({}) — the snapshot's period rows of {instrument_id} cannot be read",
                files.dataset(),
                files.partition(),
                files.generation(),
                outcome.quarantined.len(),
                outcome
                    .quarantined
                    .iter()
                    .map(|q| q.path.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let mut rows = Vec::with_capacity(count);
        for batch in &outcome.batches {
            rows.extend(
                period_rows(batch)?
                    .into_iter()
                    .filter(|row| row.instrument_id == instrument_id),
            );
        }
        if rows.len() != count {
            return Err(invalid(format!(
                "{}/{} generation {}: {} period rows of {instrument_id} at load, {} now",
                files.dataset(),
                files.partition(),
                files.generation(),
                count,
                rows.len()
            )));
        }
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.push_back((instrument_id.to_string(), Arc::new(rows.clone())));
        while recent.len() > PERIODS_KEPT {
            recent.pop_front();
        }
        Ok(rows)
    }
}

/// Snapshots alive in this process (held by the cache, by a reader that still holds one the cache
/// let go, or being built) and the bytes their kept batches take — the desk's `OPEN_CENSUS`
/// (DESK-1101-RUN P3-3): a count above the markets' means an older snapshot is still held.
static LIVE_SNAPSHOTS: AtomicUsize = AtomicUsize::new(0);
static LIVE_SNAPSHOT_BYTES: AtomicUsize = AtomicUsize::new(0);

/// `(snapshots alive, bytes of their kept batches)` in this process.
pub fn live_snapshots() -> (usize, usize) {
    (
        LIVE_SNAPSHOTS.load(Ordering::Relaxed),
        LIVE_SNAPSHOT_BYTES.load(Ordering::Relaxed),
    )
}

/// One snapshot counted alive: its batches' bytes, given back when it is dropped.
#[derive(Debug)]
struct Alive {
    bytes: usize,
}

impl Alive {
    /// The bytes of `batches` (Arrow's own measure: the buffers each array holds).
    fn of(batches: &[&[RecordBatch]]) -> Alive {
        let bytes = batches
            .iter()
            .flat_map(|list| list.iter())
            .map(RecordBatch::get_array_memory_size)
            .sum();
        LIVE_SNAPSHOTS.fetch_add(1, Ordering::Relaxed);
        LIVE_SNAPSHOT_BYTES.fetch_add(bytes, Ordering::Relaxed);
        Alive { bytes }
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        LIVE_SNAPSHOTS.fetch_sub(1, Ordering::Relaxed);
        LIVE_SNAPSHOT_BYTES.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// An instrument's place in its 52-week range (`analysis_universe.v1` columns as written).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Position {
    /// `week52_position_pct` — 0 = the 252-session low, 100 = the high.
    pub week52_pct: Option<f64>,
    /// The session the close belongs to (`YYYY-MM-DD`).
    pub close_date: Option<String>,
    /// `high_252`.
    pub high_252: Option<f64>,
    /// `low_252`.
    pub low_252: Option<f64>,
    /// `close`.
    pub close: Option<f64>,
}

/// One metric's same-sector verdict (`analysis_evaluations.v1` `sector_*` columns).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// Metric key (`per`, `roa_pct`, …).
    pub metric: String,
    /// Unit.
    pub unit: Option<String>,
    /// The instrument's value.
    pub value: Option<f64>,
    /// `sector_status` (`READY` · `NOT_READY` …).
    pub status: String,
    /// Comparison group.
    pub group: Option<String>,
    /// Peers compared.
    pub sample: Option<i32>,
    /// Percentile among them.
    pub percentile: Option<f64>,
    /// `HIGH` · `MIDDLE` · `LOW`.
    pub position: Option<String>,
    /// `FAVORABLE` · `NEUTRAL` · `UNFAVORABLE` (null when the metric has no direction).
    pub verdict: Option<String>,
    /// Why there is no comparison.
    pub blank_reason: Option<String>,
    /// `evaluation_as_of`.
    pub as_of: Option<String>,
}

/// Newest `date=` partition of `dataset/market=<M>` that has a committed generation.
pub fn latest_date(root: &Path, dataset: &str, market: &str) -> Result<Option<(String, u64)>> {
    let dir = root.join(dataset).join(format!("market={market}"));
    let mut dates: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("date=") && n.len() == 15)
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    dates.sort_unstable_by(|a, b| b.cmp(a));
    for name in dates {
        let partition = format!("market={market}/{name}");
        let pdir = layout::partition_dir(root, dataset, &partition)?;
        if let Some(generation) = layout::read_current(&pdir)? {
            return Ok(Some((
                name.trim_start_matches("date=").to_string(),
                generation,
            )));
        }
    }
    Ok(None)
}

/// A stage-1 snapshot's identity ([`stage1_key`]): its date and the committed generations of
/// (universe, evaluations, periods).
pub type Stage1Key = (String, (u64, u64, Option<u64>));

/// Filed periods by instrument ([`periods_for`]).
pub type PeriodsByInstrument = HashMap<String, Vec<PeriodRow>>;

/// The identity of `market`'s newest stage-1 snapshot, read without decoding it: its date and the
/// committed generations of (universe, evaluations, periods) — what [`Snapshot::generations`]
/// holds once loaded (no evaluations = 0). `None` when stage 1 never committed one.
pub fn stage1_key(root: &Path, market: &str) -> Result<Option<Stage1Key>> {
    let Some((date, generation)) = latest_date(root, ANALYSIS_UNIVERSE_DATASET, market)? else {
        return Ok(None);
    };
    let eval_generation = {
        let partition = format!("market={market}/date={date}");
        let dir = layout::partition_dir(root, ANALYSIS_EVALUATIONS_DATASET, &partition)?;
        layout::read_current(&dir)?.unwrap_or(0)
    };
    let periods_generation = {
        let dir = layout::partition_dir(
            root,
            crate::compute::PERIODS_DATASET,
            &periods_partition(market),
        )?;
        layout::read_current(&dir)?
    };
    Ok(Some((
        date,
        (generation, eval_generation, periods_generation),
    )))
}

/// [`stage1_key`] as one text, `<date>:<universe>:<evaluations>:<periods>` (`-` = no periods).
pub fn stage1_key_text(date: &str, generations: (u64, u64, Option<u64>)) -> String {
    let (universe, evaluations, periods) = generations;
    let periods = periods.map_or_else(|| "-".to_owned(), |g| g.to_string());
    format!("{date}:{universe}:{evaluations}:{periods}")
}

/// The filed periods of `instruments` (`None` = every instrument) in `market`'s committed
/// `fundamental_periods` (every revision) and the generation they were read at — a caller of a
/// few instruments decodes and checks only theirs, not [`Snapshot::load`]'s every instrument. `None`
/// when nothing is committed.
pub fn periods_for(
    root: &Path,
    market: &str,
    instruments: Option<&[&str]>,
) -> Result<Option<(u64, PeriodsByInstrument)>> {
    let Some((generation, batches)) = read_committed(
        root,
        crate::compute::PERIODS_DATASET,
        &periods_partition(market),
    )?
    else {
        return Ok(None);
    };
    let mut out: HashMap<String, Vec<PeriodRow>> = HashMap::new();
    let Some(instruments) = instruments else {
        for batch in &batches {
            for row in period_rows(batch)? {
                out.entry(row.instrument_id.clone()).or_default().push(row);
            }
        }
        return Ok(Some((generation, out)));
    };
    let wanted: HashSet<&str> = instruments.iter().copied().collect();
    for batch in &batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        for r in 0..batch.num_rows() {
            if wanted.contains(ids.value(r)) {
                for row in period_rows(&batch.slice(r, 1))? {
                    out.entry(row.instrument_id.clone()).or_default().push(row);
                }
            }
        }
    }
    Ok(Some((generation, out)))
}

/// The fiscal year's last month of `instruments` (`None` = every instrument) as a stage-1 run at
/// `as_of_ns` states it ([`crate::fiscal_calendar::fiscal_month_of`], stage 1's admission: the
/// reference rows dated by the run's market date — the KIS master's 결산월 of the latest, KR —
/// and the periods [`select_periods_for`] admits then — their annual SEC receipts, US) — the
/// light read of the desk's KR earnings calendar. An instrument with neither is absent.
pub fn fiscal_months_for(
    root: &Path,
    market: &str,
    as_of_ns: i64,
    instruments: Option<&[&str]>,
) -> Result<HashMap<String, u32>> {
    let periods = periods_for(root, market, instruments)?
        .map(|(_, periods)| periods)
        .unwrap_or_default();
    fiscal_months_from(root, market, as_of_ns, &periods, instruments)
}

/// [`fiscal_months_for`] over `periods` the caller already read ([`periods_for`]) — only the
/// reference rows are read here.
pub fn fiscal_months_from(
    root: &Path,
    market: &str,
    as_of_ns: i64,
    periods: &HashMap<String, Vec<PeriodRow>>,
    instruments: Option<&[&str]>,
) -> Result<HashMap<String, u32>> {
    let tz = crate::time::market_tz(market)?;
    let Some(day) = crate::time::session_date(tz, as_of_ns).map(crate::time::date32) else {
        return Ok(HashMap::new());
    };
    let wanted = |id: &str| instruments.is_none_or(|ids| ids.contains(&id));
    let mut stated: HashMap<String, (i32, u32, Option<i32>)> = HashMap::new();
    let months = crate::compute::reference_months(day, day);
    for row in crate::compute::read_references(root, market, &months)? {
        if row.source_id != "kis_value_master"
            || row.as_of_date > day
            || !wanted(row.instrument_id.as_str())
        {
            continue;
        }
        if stated
            .get(&row.instrument_id)
            .is_none_or(|held| (row.as_of_date, row.revision) > (held.0, held.1))
        {
            stated.insert(
                row.instrument_id.clone(),
                (row.as_of_date, row.revision, row.fiscal_month),
            );
        }
    }
    let mut ids: HashSet<&String> = stated.keys().collect();
    ids.extend(periods.keys().filter(|id| wanted(id.as_str())));
    let mut out = HashMap::new();
    for id in ids {
        let rows: Vec<&PeriodRow> = periods
            .get(id)
            .map(|rows| rows.iter().collect())
            .unwrap_or_default();
        let selected = select_periods_for(&rows, day);
        let month = stated.get(id).and_then(|held| held.2);
        if let Some(month) = crate::fiscal_calendar::fiscal_month_of(month, &selected) {
            out.insert(id.clone(), month);
        }
    }
    Ok(out)
}

impl Snapshot {
    /// Decodes the newest committed date of `market` (`None` when stage 1 never ran).
    pub fn load(root: &Path, market: &str) -> Result<Option<Snapshot>> {
        let Some((date, _)) = latest_date(root, ANALYSIS_UNIVERSE_DATASET, market)? else {
            return Ok(None);
        };
        let partition = format!("market={market}/date={date}");
        let Some((ugen, universe)) = read_committed(root, ANALYSIS_UNIVERSE_DATASET, &partition)?
        else {
            return Ok(None);
        };
        let (egen, evaluations) = read_committed(root, ANALYSIS_EVALUATIONS_DATASET, &partition)?
            .unwrap_or((0, Vec::new()));
        let mut by_symbol = HashMap::new();
        for (b, batch) in universe.iter().enumerate() {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            for r in 0..batch.num_rows() {
                by_symbol.insert(ids.value(r).to_string(), (b, r));
            }
        }
        let mut evals_by_symbol: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (b, batch) in evaluations.iter().enumerate() {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            for r in 0..batch.num_rows() {
                evals_by_symbol
                    .entry(ids.value(r).to_string())
                    .or_default()
                    .push((b, r));
            }
        }
        let mut period_counts: HashMap<String, usize> = HashMap::new();
        let committed = read_committed(
            root,
            crate::compute::PERIODS_DATASET,
            &periods_partition(market),
        )?;
        let pgen = committed.as_ref().map(|(g, _)| *g);
        if let Some((_, batches)) = committed {
            for batch in &batches {
                // Every row is decoded and checked once here, a slice at a time (a receipt whose
                // bytes, hash or contract fail refuses the snapshot, as when the rows were held
                // decoded); neither the decoded rows nor the batches are kept ([`Periods`]).
                let mut at = 0;
                while at < batch.num_rows() {
                    let len = PERIOD_CHECK_ROWS.min(batch.num_rows() - at);
                    for row in &period_rows(&batch.slice(at, len))? {
                        if by_symbol.contains_key(&row.instrument_id) {
                            *period_counts.entry(row.instrument_id.clone()).or_default() += 1;
                        }
                    }
                    at += len;
                }
            }
        }
        let periods = Periods::at(root, market, pgen, period_counts)?;
        let alive = Alive::of(&[universe.as_slice(), evaluations.as_slice()]);
        Ok(Some(Snapshot {
            market: market.to_string(),
            date,
            generations: (ugen, egen, pgen),
            universe,
            evaluations,
            by_symbol,
            evals_by_symbol,
            periods,
            alive,
        }))
    }

    /// The newest committed date of `market` as [`Snapshot::load`] reads it, holding only the
    /// instruments `ids` name (an id or its ASCII upper case, as [`Snapshot::document`] looks one
    /// up): their universe rows and their period rows, the period rows of no other instrument
    /// decoded or checked, and the evaluations not read (their committed generation is taken from
    /// `CURRENT`, so [`Snapshot::key_text`] is the full snapshot's). [`Snapshot::document`] of a
    /// named instrument is the full snapshot's document — the same universe row, the same period
    /// rows in the same order — but [`Snapshot::verdicts`], [`Snapshot::metric_evaluations`],
    /// [`Snapshot::positions`] and [`Snapshot::len`] answer for the named instruments alone.
    ///
    /// For a caller that lays a few documents over a stage 1 a full [`Snapshot::load`] at the same
    /// key already decoded and checked whole (the score request path,
    /// [`crate::score_formulas::peers`]): the generation files are immutable and sha256-verified,
    /// so the rows skipped here are the rows that passed then. Never kept in [`UniverseCache`].
    ///
    /// # Errors
    ///
    /// A partition could not be read, or a named instrument's period row does not decode.
    pub fn load_for(root: &Path, market: &str, ids: &[String]) -> Result<Option<Snapshot>> {
        let Some((date, _)) = latest_date(root, ANALYSIS_UNIVERSE_DATASET, market)? else {
            return Ok(None);
        };
        let partition = format!("market={market}/date={date}");
        let Some((ugen, universe)) = read_committed(root, ANALYSIS_UNIVERSE_DATASET, &partition)?
        else {
            return Ok(None);
        };
        let egen = {
            let dir = layout::partition_dir(root, ANALYSIS_EVALUATIONS_DATASET, &partition)?;
            layout::read_current(&dir)?.unwrap_or(0)
        };
        let named: HashSet<String> = ids
            .iter()
            .flat_map(|id| [id.clone(), id.to_ascii_uppercase()])
            .collect();
        let mut by_symbol = HashMap::new();
        for (b, batch) in universe.iter().enumerate() {
            let column_ids = column::<StringArray>(batch, "instrument_id")?;
            for r in 0..batch.num_rows() {
                let id = column_ids.value(r);
                if named.contains(id) {
                    by_symbol.insert(id.to_string(), (b, r));
                }
            }
        }
        let mut period_counts: HashMap<String, usize> = HashMap::new();
        let committed = read_committed(
            root,
            crate::compute::PERIODS_DATASET,
            &periods_partition(market),
        )?;
        let pgen = committed.as_ref().map(|(g, _)| *g);
        if let Some((_, batches)) = committed {
            for batch in &batches {
                let column_ids = column::<StringArray>(batch, "instrument_id")?;
                for r in 0..batch.num_rows() {
                    if !by_symbol.contains_key(column_ids.value(r)) {
                        continue;
                    }
                    // Decoded and checked as `load` decodes every row; counted ([`Periods`]).
                    for row in period_rows(&batch.slice(r, 1))? {
                        if by_symbol.contains_key(&row.instrument_id) {
                            *period_counts.entry(row.instrument_id.clone()).or_default() += 1;
                        }
                    }
                }
            }
        }
        let periods = Periods::at(root, market, pgen, period_counts)?;
        let alive = Alive::of(&[universe.as_slice()]);
        Ok(Some(Snapshot {
            market: market.to_string(),
            date,
            generations: (ugen, egen, pgen),
            universe,
            evaluations: Vec::new(),
            by_symbol,
            evals_by_symbol: HashMap::new(),
            periods,
            alive,
        }))
    }

    /// `symbol`'s period rows (the `instrument_id` of the universe row), read for it from the
    /// committed generation the snapshot was loaded at ([`Periods`]) — the rows, and their order,
    /// [`period_rows`] gives over the whole dataset.
    pub fn periods_of(&self, instrument_id: &str) -> Result<Vec<PeriodRow>> {
        self.periods.of(instrument_id)
    }

    /// Instruments in the snapshot.
    pub fn len(&self) -> usize {
        self.by_symbol.len()
    }

    /// Bytes its kept batches take (universe and evaluations, Arrow's measure; the periods are
    /// read on request, [`Periods`]).
    pub fn held_bytes(&self) -> usize {
        self.alive.bytes
    }

    /// Period rows the snapshot answers for (read on request, [`Periods`]).
    pub fn held_period_rows(&self) -> usize {
        self.periods.rows.values().sum()
    }

    /// No instrument.
    pub fn is_empty(&self) -> bool {
        self.by_symbol.is_empty()
    }

    fn row(&self, symbol: &str) -> Option<(&RecordBatch, usize)> {
        let key = self
            .by_symbol
            .get(symbol)
            .or_else(|| self.by_symbol.get(&symbol.to_ascii_uppercase()))?;
        Some((&self.universe[key.0], key.1))
    }

    /// Every instrument's 52-week position and close date, one decode of two columns
    /// (the atlas reads them for all instruments at once).
    pub fn positions(&self) -> HashMap<String, Position> {
        let mut out = HashMap::with_capacity(self.by_symbol.len());
        for batch in &self.universe {
            let (Ok(ids), Ok(pos), Ok(close)) = (
                column::<StringArray>(batch, "instrument_id"),
                column::<Float64Array>(batch, "week52_position_pct"),
                column::<Date32Array>(batch, "close_date"),
            ) else {
                continue;
            };
            let high = column::<Float64Array>(batch, "high_252").ok();
            let low = column::<Float64Array>(batch, "low_252").ok();
            let last = column::<Float64Array>(batch, "close").ok();
            for r in 0..batch.num_rows() {
                out.insert(
                    ids.value(r).to_string(),
                    Position {
                        week52_pct: opt_f64(pos, r).filter(|v| v.is_finite()),
                        close_date: opt_date(close, r).map(date_label),
                        high_252: high.and_then(|a| opt_f64(a, r)),
                        low_252: low.and_then(|a| opt_f64(a, r)),
                        close: last.and_then(|a| opt_f64(a, r)),
                    },
                );
            }
        }
        out
    }

    /// The instrument's metric verdicts against its sector, evaluation order
    /// (`analysis_evaluations.v1` rows as written — nothing judged here).
    pub fn verdicts(&self, symbol: &str) -> Vec<Verdict> {
        let Some((batch, i)) = self.row(symbol) else {
            return Vec::new();
        };
        let Ok(ids) = column::<StringArray>(batch, "instrument_id") else {
            return Vec::new();
        };
        let Some(positions) = self.evals_by_symbol.get(ids.value(i)) else {
            return Vec::new();
        };
        let mut rows: Vec<(i32, Verdict)> = positions
            .iter()
            .map(|&(b, r)| {
                let e = &self.evaluations[b];
                let s = |name: &str| {
                    column::<StringArray>(e, name)
                        .ok()
                        .and_then(|a| opt_str(a, r))
                        .map(str::to_string)
                };
                let f = |name: &str| {
                    column::<Float64Array>(e, name)
                        .ok()
                        .and_then(|a| opt_f64(a, r))
                };
                let n = |name: &str| {
                    column::<Int32Array>(e, name)
                        .ok()
                        .and_then(|a| opt_i32(a, r))
                };
                (
                    n("metric_order").unwrap_or(0),
                    Verdict {
                        metric: s("metric").unwrap_or_default(),
                        unit: s("unit"),
                        value: f("value"),
                        status: s("sector_status").unwrap_or_default(),
                        group: s("sector_group"),
                        sample: n("sector_sample"),
                        percentile: f("sector_percentile"),
                        position: s("sector_position"),
                        verdict: s("sector_verdict"),
                        blank_reason: s("sector_blank_reason").or_else(|| s("blank_reason")),
                        as_of: s("evaluation_as_of"),
                    },
                )
            })
            .collect();
        rows.sort_by_key(|(order, _)| *order);
        rows.into_iter().map(|(_, v)| v).collect()
    }

    /// This snapshot's [`stage1_key_text`].
    pub fn key_text(&self) -> String {
        stage1_key_text(&self.date, self.generations)
    }

    /// The instrument's stage-1 analysis as a `company_analysis.v1`-shaped document.
    pub fn document(&self, symbol: &str) -> Result<Option<Map<String, Value>>> {
        let Some((batch, i)) = self.row(symbol) else {
            return Ok(None);
        };
        document(batch, i, self, symbol).map(Some)
    }

    /// The instrument's verdicts as a `metric_evaluations.v1` block.
    pub fn metric_evaluations(&self, symbol: &str) -> Option<Value> {
        let (batch, i) = self.row(symbol)?;
        let id = column::<StringArray>(batch, "instrument_id")
            .ok()?
            .value(i)
            .to_string();
        let positions = self.evals_by_symbol.get(&id)?;
        let mut metrics: Vec<(i32, Value)> = Vec::new();
        let mut as_of = Value::Null;
        let mut count = 0i32;
        for (b, r) in positions {
            let e = &self.evaluations[*b];
            let r = *r;
            let s = |name: &str| {
                column::<StringArray>(e, name)
                    .ok()
                    .and_then(|a| opt_str(a, r))
                    .map(str::to_string)
            };
            let f = |name: &str| {
                column::<Float64Array>(e, name)
                    .ok()
                    .and_then(|a| opt_f64(a, r))
            };
            let n = |name: &str| {
                column::<Int32Array>(e, name)
                    .ok()
                    .and_then(|a| opt_i32(a, r))
            };
            as_of = json!(s("evaluation_as_of"));
            count = n("universe_count").unwrap_or(0);
            let lists = column::<ListArray>(e, "self_periods").ok();
            let values = column::<ListArray>(e, "self_values").ok();
            metrics.push((
                n("metric_order").unwrap_or(0),
                json!({
                    "metric": s("metric"),
                    "unit": s("unit"),
                    "direction": s("direction"),
                    "value": f("value"),
                    "period": s("period"),
                    "as_of": s("value_as_of"),
                    "status": s("status"),
                    "blank_reason": s("blank_reason"),
                    "sector": {
                        "status": s("sector_status"),
                        "group_basis": "SECTOR",
                        "group": s("sector_group"),
                        "sample": n("sector_sample"),
                        "min_sample": n("sector_min_sample"),
                        "percentile": f("sector_percentile"),
                        "rank_high": n("sector_rank_high"),
                        "median": f("sector_median"),
                        "position": s("sector_position"),
                        "verdict": s("sector_verdict"),
                        "peer_as_of_min": s("sector_peer_as_of_min"),
                        "peer_as_of_max": s("sector_peer_as_of_max"),
                        "blank_reason": s("sector_blank_reason"),
                    },
                    "self_history": {
                        "status": s("self_status"),
                        "sample": n("self_sample"),
                        "min_sample": n("self_min_sample"),
                        "periods": lists.map(|a| str_list(a, r)).unwrap_or_default(),
                        "values": values.map(|a| f64_list(a, r)).unwrap_or_default(),
                        "percentile": f("self_percentile"),
                        "position": s("self_position"),
                        "verdict": s("self_verdict"),
                        "blank_reason": s("self_blank_reason"),
                    },
                }),
            ));
        }
        metrics.sort_by_key(|(order, _)| *order);
        Some(json!({
            "schema": "metric_evaluations.v1",
            "rule_version": evaluate::RULE_VERSION,
            "as_of": as_of,
            "universe": {
                "market": self.market,
                "source": "analysis_universe 전 종목 1단(lake analysis_universe · analysis_evaluations)",
                "count": count,
                "date": self.date,
            },
            "rules": rules(),
            "metrics": metrics.into_iter().map(|(_, m)| m).collect::<Vec<_>>(),
            "digest": null,
        }))
    }
}

fn section(
    name: &str,
    source: &str,
    revision: Option<&str>,
    as_of: &Value,
    health: &str,
    reason: Option<&str>,
) -> Value {
    let mut s = Map::new();
    s.insert("source".into(), json!(source));
    s.insert("section".into(), json!(name));
    if let Some(revision) = revision {
        s.insert("revision".into(), json!(revision));
        s.insert("member_revisions".into(), json!([revision]));
    }
    if !as_of.is_null() && health != "EMPTY" && health != "UNSUPPORTED" {
        s.insert("as_of".into(), as_of.clone());
    }
    s.insert("health".into(), json!(health));
    if let Some(reason) = reason {
        s.insert("blank_reason".into(), json!(reason));
    }
    Value::Object(s)
}

fn period_json(row: &PeriodRow) -> Value {
    let mut p = Map::new();
    p.insert("period".into(), json!(row.period));
    p.insert("period_type".into(), json!(row.period_type));
    p.insert("fiscal_year".into(), json!(row.fiscal_year));
    p.insert("fiscal_quarter".into(), json!(row.fiscal_quarter));
    p.insert("statement_scope".into(), json!(row.statement_scope));
    p.insert("currency".into(), json!(row.currency));
    p.insert("unit".into(), json!(row.unit));
    p.insert("source_revision".into(), json!(row.source_revision));
    p.insert("coverage".into(), json!(row.coverage));
    p.insert("proxy_fields".into(), json!(row.proxy_fields));
    for (name, value) in PERIOD_NUMBER_COLUMNS.iter().zip(&row.numbers) {
        p.insert((*name).into(), json!(value));
    }
    p.insert(
        "income_basis".into(),
        json!(row.income_basis.clone().unwrap_or_default()),
    );
    p.insert(
        "cash_flow_basis".into(),
        json!(row.cash_flow_basis.clone().unwrap_or_default()),
    );
    p.insert("source_id".into(), json!(row.source_id));
    for (name, receipt) in [
        ("flow_receipt", &row.flow_receipt),
        ("cash_flow_derivation", &row.cash_flow_derivation),
    ] {
        if let Some(receipt) = receipt {
            p.insert(name.into(), receipt.value().clone());
        }
    }
    p.insert(
        "available_date".into(),
        json!(row.available_date.map(date_label)),
    );
    Value::Object(p)
}

#[allow(clippy::too_many_lines)]
fn document(
    batch: &RecordBatch,
    i: usize,
    snap: &Snapshot,
    symbol: &str,
) -> Result<Map<String, Value>> {
    let s = |name: &str| -> Option<String> {
        column::<StringArray>(batch, name)
            .ok()
            .and_then(|a| opt_str(a, i))
            .map(str::to_string)
    };
    let f = |name: &str| {
        column::<Float64Array>(batch, name)
            .ok()
            .and_then(|a| opt_f64(a, i))
    };
    let n = |name: &str| {
        column::<Int32Array>(batch, name)
            .ok()
            .and_then(|a| opt_i32(a, i))
    };
    let d = |name: &str| {
        column::<Date32Array>(batch, name)
            .ok()
            .and_then(|a| opt_date(a, i))
            .map(date_label)
    };
    let ns = |name: &str| {
        column::<Int64Array>(batch, name)
            .ok()
            .and_then(|a| opt_i64(a, i))
    };
    let b = |name: &str| {
        column::<BooleanArray>(batch, name)
            .ok()
            .and_then(|a| opt_bool(a, i))
    };
    let market = snap.market.as_str();
    let id = s("instrument_id").unwrap_or_else(|| symbol.to_string());
    let pit = ns("pit_cutoff_ns").map_or(Value::Null, |v| json!(iso_utc(v)));
    let price_as_of = ns("price_available_at_ns").map_or(Value::Null, |v| json!(iso_utc(v)));
    let bar_revision = s("bar_revision");
    let revision_tag = format!("universe:{market}:{}:{}", snap.date, snap.generations.0);
    let health =
        |section: &str| s(&format!("{section}_health")).unwrap_or_else(|| "EMPTY".to_string());
    let reason = |section: &str| s(&format!("{section}_blank_reason"));
    let as_of_date = d("as_of_date");

    // periods, selected as the computation selected them
    let rows = snap.periods_of(&id)?;
    let refs: Vec<&PeriodRow> = rows.iter().collect();
    let as_of_day = column::<Date32Array>(batch, "as_of_date")
        .ok()
        .map_or(i32::MAX, |a| a.value(i));
    let known = match (crate::time::market_tz(market), ns("computed_at_ns")) {
        (Ok(tz), Some(at)) => crate::compute::known_day(tz, as_of_day, at),
        _ => as_of_day,
    };
    let selected = select_periods_for(&refs, known);
    // The filed-period leverage the valuation block states beside the multiples (lead 6e
    // 2026-10-14: the valuation numbers have one producer): the latest fiscal year's net debt (in
    // the currency, the period's unit applied) and interest coverage — the period's own, else
    // operating profit over the cash interest paid. A SEC period (its flow receipt) keeps its own
    // only: the producer's exact-duration guard refused a ratio it left out, and it is not rebuilt.
    let latest_annual = selected
        .iter()
        .copied()
        .filter(|p| p.period_type == "ANNUAL")
        .max_by_key(|p| p.fiscal_year);
    let net_debt = latest_annual.and_then(|p| p.number("net_debt").map(|v| v * p.unit as f64));
    let interest_coverage = latest_annual.and_then(|p| {
        if p.flow_receipt.is_some() {
            return p.number("interest_coverage");
        }
        p.number("interest_coverage").or_else(|| {
            let profit = p.number("operating_profit")?;
            let paid = p.number("interest_paid")?;
            (paid != 0.0).then(|| profit / paid.abs())
        })
    });
    let periods: Vec<Value> = selected.into_iter().map(period_json).collect();

    let currency = s("price_currency");
    let close = f("close");
    let valuation_inputs = match (s("valuation_input_receipt"), s("valuation_input_sha256")) {
        (None, None) => None,
        (Some(source), Some(sha)) => {
            let retained = crate::valuation_inputs::decode(
                &source,
                &sha,
                &id,
                market,
                &[
                    ("per", f("per")),
                    ("pbr", f("pbr")),
                    ("bps", f("bps")),
                    ("eps", f("eps")),
                ],
            )?;
            // The receipt is the valuation's provenance (it binds the price, its bar revision and
            // every input; the stage-1 document pins both revisions in its own evidence below):
            // the row's fundamentals revision names the receipt.
            if retained["quote"]["price"].as_f64() != close
                || retained["quote"]["bar_revision"].as_str() != bar_revision.as_deref()
                || retained["quote"]["currency"].as_str() != currency.as_deref()
            {
                return Err(crate::error::invalid(
                    "valuation receipt quote differs from native row",
                ));
            }
            if s("valuation_fundamentals_revision").as_deref()
                != Some(format!("valuation_inputs:{sha}").as_str())
            {
                return Err(crate::error::invalid(
                    "valuation fundamentals revision does not name its receipt",
                ));
            }
            if f("bps").is_some() {
                let (count, basis) = crate::valuation_inputs::bps_denominator(&retained)?;
                if Some(count) != f("valuation_bps_shares")
                    || Some(basis.as_str()) != s("valuation_bps_shares_basis").as_deref()
                {
                    return Err(crate::error::invalid(
                        "valuation share denominator differs from retained receipt",
                    ));
                }
            } else if f("valuation_bps_shares").is_some()
                || s("valuation_bps_shares_basis").is_some()
            {
                return Err(crate::error::invalid(
                    "valuation without BPS cannot declare its share denominator",
                ));
            }
            Some(json!({"sha256":sha, "source_utf8":source, "receipt":retained}))
        }
        _ => {
            return Err(crate::error::invalid(
                "valuation receipt requires original bytes and hash",
            ));
        }
    };
    // The instant the analysed session closed (KR 15:30 KST · US 16:00 ET): the price is that
    // session's close whenever the lake received it, so layers are compared on this instant.
    let session_close_at = column::<Date32Array>(batch, "close_date")
        .ok()
        .and_then(|a| opt_date(a, i))
        .and_then(|day| session_close_ns(market, day))
        .map(iso_utc);
    let snapshot = close.map(|price| {
        json!({
            "price": price,
            "price_as_of": price_as_of,
            "bar_revision": bar_revision,
            "price_currency": currency,
            "price_status": "CLOSE",
            "price_source": format!("lake_d1:{}", s("bar_sources").unwrap_or_default()),
            "price_session": "CLOSED",
            "session_date": d("close_date"),
            "session_close_at": session_close_at,
            "intraday_bar_revisions": {},
        })
    });
    let technicals = close.map(|price| {
        json!({
            "as_of": price_as_of,
            "price": price,
            "bar_revision": bar_revision,
            "bar_count": n("bar_count"),
            "atr14": f("atr14"), "rsi14": f("rsi14"),
            "sma5": f("sma5"), "sma20": f("sma20"), "sma60": f("sma60"),
            "sma120": f("sma120"), "sma240": f("sma240"),
            "bb_lower": f("bb_lower"), "bb_mid": f("bb_mid"), "bb_upper": f("bb_upper"),
            "high_252": f("high_252"), "low_252": f("low_252"),
            "week52_position_pct": f("week52_position_pct"),
            "prior_high": f("prior_high"), "prior_low": f("prior_low"),
            "supply_bucket": null, "supply_zone_lo": null, "supply_zone_hi": null,
            "supply_zone_strength": null, "vp_poc": null, "vp_vah": null, "vp_val": null,
            "swing_support": f("swing_support"), "swing_resistance": f("swing_resistance"),
            "beta": f("beta"), "beta_window_days": n("beta_window_days"),
            "beta_sample": n("beta_sample"), "beta_benchmark": s("beta_benchmark"),
            "realized_vol_annual_pct": f("realized_vol_annual_pct"),
            "residual_vol_annual_pct": f("residual_vol_annual_pct"),
            "bars_first_date": d("bars_first_date"),
            "series_break_date": d("series_break_date"),
            "series_break_ratio": f("series_break_ratio"),
            "blank_reason": "매물대·Value Area 는 심층 분석(요청 시)에서 채움 — 1단은 계산하지 않음",
        })
    });
    let has_valuation = close.is_some()
        && (f("per").is_some()
            || f("pbr").is_some()
            || f("bps").is_some()
            || valuation_inputs.is_some());
    let valuation = has_valuation.then(|| {
        json!({
            "as_of": price_as_of,
            "price": close,
            "price_revision": bar_revision,
            "fundamentals_revision": s("valuation_fundamentals_revision").or_else(|| s("fundamentals_revision")),
            "eps": f("eps"), "per": f("per"), "pbr": f("pbr"), "bps": f("bps"),
            "per_basis": s("per_basis"), "pbr_basis": s("pbr_basis"),
            "shares_outstanding": if valuation_inputs.is_some() { f("valuation_bps_shares") } else { f("listed_shares") },
            "shares_basis": if valuation_inputs.is_some() { s("valuation_bps_shares_basis") } else { s("shares_basis") },
            "input_receipt": valuation_inputs,
            "kis_reference_pbr": null, "pbr_reference_deviation_pct": null,
            "pbr_reference_mismatch": null, "net_debt": net_debt,
            "interest_coverage": interest_coverage,
            "pbr_source": f("pbr").map(|_| "self"),
            "bps_source": f("bps").map(|_| "self"),
            "blank_reason": reason("valuation"),
        })
    });
    let cap = f("market_cap");
    let derived = close.map(|_| {
        let mut blanks: Vec<Value> = vec![json!(["preferred_spread", "우선주 괴리는 심층 분석(요청 시)에서 채움"])];
        if cap.is_none() {
            blanks.push(json!(["market_cap", "시가총액 원천(KRX 일별·밸류 마스터·스크리너)에 값 없음"]));
        }
        json!({
            "as_of": pit,
            "source_revision": format!("derived:{revision_tag}"),
            "bar_revision": bar_revision,
            "drawdown": f("peak_close").map(|peak_close| json!({
                "lookback_bars": n("bar_count"),
                "window_start_date": d("bars_first_date"),
                "window_end_date": d("close_date"),
                "price": close,
                "peak_close": peak_close,
                "peak_close_date": d("peak_close_date"),
                "peak_high": f("peak_high"),
                "peak_high_date": d("peak_high_date"),
                "drawdown_from_close_pct": f("drawdown_from_close_pct"),
                "drawdown_from_high_pct": f("drawdown_from_high_pct"),
                "peak_scope": "LOOKBACK_WINDOW",
            })),
            "preferred_spread": null,
            "market_cap": cap.map(|value| json!({
                "market_cap_krw": if market == "KR" { json!(value) } else { Value::Null },
                "market_cap_usd": if market == "US" { json!(value) } else { Value::Null },
                "market_cap_revision": format!("{}:{}", s("market_cap_source").unwrap_or_default(), d("market_cap_as_of").unwrap_or_default()),
                "sector": s("sector"),
                "sector_rank": n("sector_cap_rank"),
                "sector_peer_count": n("sector_cap_peers"),
                "rank_asof": as_of_date,
                "rank_blank_reason": if n("sector_cap_rank").is_none() { json!("섹터 없음 — 섹터 내 순위 없음") } else { Value::Null },
            })),
            "blank_reasons": blanks,
        })
    });
    let mut piotroski = n("piotroski_f_score").map(|score| {
        // `PiotroskiSnapshot.components` lists all nine; a criterion that could not be evaluated
        // is `false` there and named in `missing_components` (the Python contract's shape).
        let components: Vec<Value> = PIOTROSKI_CRITERIA
            .iter()
            .map(|name| json!([name, b(&format!("piotroski_{name}")).unwrap_or(false)]))
            .collect();
        let missing: Vec<&str> = PIOTROSKI_CRITERIA
            .iter()
            .filter(|name| b(&format!("piotroski_{name}")).is_none())
            .copied()
            .collect();
        json!({
            "f_score": score,
            "coverage": n("piotroski_coverage"),
            "source": "analysis_universe_annual_pair",
            "fundamentals_revision": s("fundamentals_revision"),
            "current_period": s("piotroski_current_period"),
            "prior_period": s("piotroski_prior_period"),
            "cfo_proxy_used": b("piotroski_cfo_proxy_used"),
            "components": components,
            "missing_components": missing,
        })
    });
    if let Some(rule) = s("piotroski_rule_version") {
        let Some(Value::Object(pio)) = piotroski.as_mut() else {
            return Err(invalid("Piotroski rule without score"));
        };
        let prior = s("piotroski_prior_fundamentals_revision")
            .ok_or_else(|| invalid("Piotroski prior pin missing"))?;
        let current = s("piotroski_current_fundamentals_revision")
            .ok_or_else(|| invalid("Piotroski current pin missing"))?;
        let basis =
            s("piotroski_period_basis").ok_or_else(|| invalid("Piotroski basis missing"))?;
        let reasons: Vec<(String, String)> = serde_json::from_str(
            &s("piotroski_component_reasons")
                .ok_or_else(|| invalid("Piotroski reasons missing"))?,
        )
        .map_err(|e| invalid(format!("Piotroski reasons: {e}")))?;
        let missing: Vec<&str> = PIOTROSKI_CRITERIA
            .iter()
            .filter(|name| b(&format!("piotroski_{name}")).is_none())
            .copied()
            .collect();
        let met = PIOTROSKI_CRITERIA
            .iter()
            .filter(|name| b(&format!("piotroski_{name}")) == Some(true))
            .count();
        let current_row = periods.iter().find(|p| {
            p["source_revision"] == current
                && p["period"] == pio["current_period"]
                && p["period_type"] == "ANNUAL"
        });
        let prior_row = periods.iter().find(|p| {
            p["source_revision"] == prior
                && p["period"] == pio["prior_period"]
                && p["period_type"] == "ANNUAL"
        });
        let receipt_count = [current_row, prior_row]
            .iter()
            .filter(|row| row.is_some_and(|p| !p["flow_receipt"].is_null()))
            .count();
        let expected_basis = match receipt_count {
            2 => "REPORTED_ACCOUNT_DURATIONS",
            1 => "PARTIAL_ACCOUNT_DURATIONS",
            _ => "LEGACY_UNVERIFIED_ACCOUNT_PERIODS",
        };
        if rule != crate::piotroski::RULE_VERSION
            || !matches!(
                basis.as_str(),
                "REPORTED_ACCOUNT_DURATIONS"
                    | "PARTIAL_ACCOUNT_DURATIONS"
                    | "LEGACY_UNVERIFIED_ACCOUNT_PERIODS"
            )
            || reasons.len() != missing.len()
            || reasons
                .iter()
                .zip(&missing)
                .any(|((name, reason), want)| name != want || reason.trim().is_empty())
            || n("piotroski_f_score") != i32::try_from(met).ok()
            || n("piotroski_coverage") != i32::try_from(9 - missing.len()).ok()
            || basis != expected_basis
            || current_row.is_none()
            || prior_row.is_none()
            || !periods
                .iter()
                .any(|p| p["source_revision"] == prior && p["period"] == pio["prior_period"])
            || !periods
                .iter()
                .any(|p| p["source_revision"] == current && p["period"] == pio["current_period"])
        {
            return Err(invalid("Piotroski account-period evidence mismatch"));
        }
        pio.insert("prior_fundamentals_revision".into(), json!(prior));
        pio.insert("fundamentals_revision".into(), json!(current));
        pio.insert("rule_version".into(), json!(rule));
        pio.insert("period_basis".into(), json!(basis));
        pio.insert("component_reasons".into(), json!(reasons));
    } else if [
        "piotroski_current_fundamentals_revision",
        "piotroski_prior_fundamentals_revision",
        "piotroski_period_basis",
        "piotroski_component_reasons",
    ]
    .iter()
    .any(|name| s(name).is_some())
    {
        return Err(invalid("Piotroski metadata without rule"));
    }
    let identity = json!({
        "symbol": id,
        "market": market,
        "name": s("name").or_else(|| s("name_local")).unwrap_or_else(|| id.clone()),
        "name_local": s("name_local"),
        "sector": s("sector"),
        "industry": s("industry"),
        "industry_code": s("sector_code"),
        "corp_class": s("board"),
        "corp_code": s("issuer_code"),
        "market_cap_krw": if market == "KR" { json!(cap) } else { Value::Null },
        "market_cap_usd": if market == "US" { json!(cap) } else { Value::Null },
        "ceo_name": null, "address": null, "established_date": null,
        "fiscal_month": n("fiscal_month"), "homepage_url": null, "ir_url": null,
    });
    let fundamentals_source =
        s("fundamentals_sources").unwrap_or_else(|| "fundamental_periods".into());
    let mut sections = vec![
        section(
            "identity",
            &s("identity_sources").unwrap_or_else(|| "instrument_reference".into()),
            None,
            &pit,
            &health("identity"),
            reason("identity").as_deref(),
        ),
        section(
            "price_bars",
            "lake_canonical_d1",
            bar_revision.as_deref(),
            &price_as_of,
            &health("price"),
            reason("price").as_deref(),
        ),
        section(
            "fundamentals",
            &fundamentals_source,
            s("fundamentals_revision").as_deref(),
            &pit,
            &health("fundamentals"),
            reason("fundamentals").as_deref(),
        ),
        section(
            "derived_metrics",
            "derived_from_pinned_bars",
            close.map(|_| format!("derived:{revision_tag}")).as_deref(),
            &pit,
            if close.is_some() { "LIVE" } else { "EMPTY" },
            if close.is_some() {
                None
            } else {
                Some("가격 없음 — 파생 지표 없음")
            },
        ),
    ];
    if let Some(pio) = &piotroski
        && let Some(prior) = pio["prior_fundamentals_revision"].as_str()
        && let Some(section) = sections.iter_mut().find(|s| s["section"] == "fundamentals")
    {
        section["member_revisions"] = json!([
            s("fundamentals_revision"),
            pio["fundamentals_revision"],
            prior
        ]);
    }
    if valuation_inputs.is_some()
        && let Some(section) = sections.iter_mut().find(|s| s["section"] == "fundamentals")
    {
        let mut members = section["member_revisions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if let Some(revision) = s("valuation_fundamentals_revision") {
            members.push(json!(revision));
        }
        section["member_revisions"] = json!(members);
    }
    // Every period the document states is pinned by the section that vouches for it: the
    // section's revision is the digest of exactly these periods (`compute` `fundamentals_revision`,
    // each period's `source_revision`), and its members name them. A deep analysis laid over a
    // stage 1 holding a newer period takes this section with these periods ([`merge_deep`]), and
    // the score contract requires each period's revision among the section's pins. Until
    // 2026-10-30 only Piotroski's pair and the valuation input were members: every laid document
    // whose stage 1 held a newer period was refused ("financial period revision is not pinned by
    // usable evidence" — 6 KR and 12 US documents in the 10-29/30 batches: every stored document
    // whose stage 1 held a newer period, and no other).
    if let Some(section) = sections
        .iter_mut()
        .find(|s| s["section"] == "fundamentals" && s.get("revision").is_some())
    {
        let mut members = section["member_revisions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for revision in periods.iter().filter_map(|p| p["source_revision"].as_str()) {
            let revision = json!(revision);
            if !members.contains(&revision) {
                members.push(revision);
            }
        }
        section["member_revisions"] = json!(members);
    }
    for name in DEEP_SECTIONS {
        if market == "US" && matches!(name, "credit_balance" | "investor_flow") {
            continue;
        }
        sections.push(section(
            name,
            "analysis_universe",
            None,
            &Value::Null,
            "UNSUPPORTED",
            Some(ON_REQUEST),
        ));
    }
    let mut missing: Vec<Value> = DEEP_SECTIONS.iter().map(|name| json!(name)).collect();
    if cap.is_none() {
        missing.push(json!(if market == "US" {
            "market_cap_usd"
        } else {
            "market_cap_krw"
        }));
    }
    if s("sector").is_none() {
        missing.push(json!("sector"));
    }
    if let Some(code) = reason("piotroski").filter(|_| piotroski.is_none()) {
        missing.push(json!(code));
    }
    let mut doc = Map::new();
    doc.insert("schema_version".into(), json!("company_analysis.v1"));
    doc.insert("analysis_id".into(), json!(format!("{revision_tag}:{id}")));
    doc.insert("revision".into(), json!(STAGE1_REVISION));
    doc.insert("pit_cutoff".into(), pit.clone());
    doc.insert(
        "evidence".into(),
        json!({
            "schema_version": "instrument_evidence.v1",
            "evidence_set_id": format!("evidence:{revision_tag}:{id}"),
            "symbol": id,
            "market": market,
            "pit_cutoff": pit,
            "sections": sections,
        }),
    );
    doc.insert("identity".into(), identity);
    doc.insert("business_facts".into(), json!([]));
    doc.insert("financial_periods".into(), Value::Array(periods));
    doc.insert("disclosures".into(), json!([]));
    doc.insert("market_snapshot".into(), snapshot.unwrap_or(Value::Null));
    doc.insert("supply_snapshot".into(), Value::Null);
    doc.insert("short_interest".into(), Value::Null);
    doc.insert("news".into(), json!([]));
    doc.insert("valuation".into(), valuation.unwrap_or(Value::Null));
    doc.insert("technicals".into(), technicals.unwrap_or(Value::Null));
    doc.insert("derived_metrics".into(), derived.unwrap_or(Value::Null));
    doc.insert("piotroski".into(), piotroski.unwrap_or(Value::Null));
    doc.insert("missing_capabilities".into(), Value::Array(missing));
    doc.insert(
        "stage1".into(),
        json!({
            "source": if batch.schema().index_of("fiscal_month").is_ok() { "lake analysis_universe.v4" } else if batch.schema().index_of("piotroski_rule_version").is_ok() { "lake analysis_universe.v3" } else if batch.schema().index_of("valuation_input_receipt").is_ok() { "lake analysis_universe.v2" } else { "lake analysis_universe.v1" },
            "market": market,
            "as_of_date": as_of_date,
            "generation": snap.generations.0,
            "rule_version": s("rule_version"),
            "computed_at": ns("computed_at_ns").map(iso_utc),
        }),
    );
    Ok(doc)
}

/// The missing capability [`deep_alone`] states: no stage-1 row, so no valuation numbers.
pub const VALUATION_STAGE1_MISSING: &str = "valuation_stage1_missing";

/// The deep document of an instrument stage 1 has no row for: its own valuation numbers are not
/// shown (lead 6e 2026-10-14: one producer, stage 1) — `valuation` null and
/// [`VALUATION_STAGE1_MISSING`] among the missing capabilities.
pub fn deep_alone(deep: &Map<String, Value>) -> Map<String, Value> {
    let mut out = deep.clone();
    out.insert("valuation".into(), Value::Null);
    let mut missing = out
        .get("missing_capabilities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !missing.iter().any(|v| v == VALUATION_STAGE1_MISSING) {
        missing.push(json!(VALUATION_STAGE1_MISSING));
    }
    out.insert("missing_capabilities".into(), Value::Array(missing));
    out
}

/// One stored deep analysis text laid over stage 1 as the desk shows it — the text the score batch
/// ([`crate::score_formulas::batch`]) scores: [`merge_deep`] over the instrument's stage-1 document,
/// [`deep_alone`] when stage 1 holds no row for it (or there is no stage 1, `snapshot` `None`), and
/// the text itself when it is not a JSON object (the reader's contract check names that).
///
/// # Errors
///
/// Why there is no document: the instrument's stage-1 row could not be read (it is never laid as a
/// document without valuation instead), or the merged document could not be serialised.
pub fn lay_over(
    snapshot: Option<&Snapshot>,
    symbol: &str,
    text: String,
) -> std::result::Result<String, String> {
    let Ok(doc) = crate::deep::parse(&text) else {
        return Ok(text);
    };
    let layer = match snapshot.map(|s| s.document(symbol)).transpose() {
        Ok(layer) => layer.flatten(),
        Err(error) => return Err(format!("1단 분석 행을 읽지 못함 — {error}")),
    };
    let shown = match &layer {
        Some(stage1) => merge_deep(&doc, stage1).0,
        None => deep_alone(&doc),
    };
    serde_json::to_string(&shown).map_err(|error| format!("겹친 문서 직렬화 실패 — {error}"))
}

/// UTC ns of the regular close of `day` (KR 15:30 Seoul · US 16:00 New York).
pub fn session_close_ns(market: &str, day: i32) -> Option<i64> {
    use chrono::TimeZone;
    let (tz, hour, minute) = match market {
        "KR" => (chrono_tz::Asia::Seoul, 15, 30),
        "US" => (chrono_tz::America::New_York, 16, 0),
        _ => return None,
    };
    let date = crate::time::date_of(day)?;
    tz.from_local_datetime(&date.and_hms_opt(hour, minute, 0)?)
        .earliest()?
        .timestamp_nanos_opt()
}

// ── merge with a stored deep analysis ───────────────────────────────────────

fn price_instant(doc: &Map<String, Value>) -> Option<String> {
    doc.get("market_snapshot")
        .and_then(|m| m.get("price_as_of"))
        .and_then(Value::as_str)
        .and_then(normalize_instant)
}

/// The close instant of the session a stage-1 price belongs to.
fn stage1_session_close(doc: &Map<String, Value>) -> Option<String> {
    doc.get("market_snapshot")
        .and_then(|m| m.get("session_close_at"))
        .and_then(Value::as_str)
        .and_then(normalize_instant)
}

fn normalize_instant(text: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(&text.replace(' ', "T"))
        .ok()
        .map(|t| {
            t.with_timezone(&chrono::Utc)
                .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                .to_string()
        })
}

fn latest_period_key(doc: &Map<String, Value>) -> Option<(i64, i64)> {
    doc.get("financial_periods")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|p| {
            let year = p.get("fiscal_year")?.as_i64()?;
            let q = if p.get("period_type").and_then(Value::as_str) == Some("ANNUAL") {
                4
            } else {
                p.get("fiscal_quarter").and_then(Value::as_i64).unwrap_or(0)
            };
            Some((year, q))
        })
        .max()
}

fn replace_section(deep: &mut Map<String, Value>, stage1: &Map<String, Value>, name: &str) {
    let find = |doc: &Map<String, Value>| -> Option<Value> {
        doc.get("evidence")?
            .get("sections")?
            .as_array()?
            .iter()
            .find(|s| s.get("section").and_then(Value::as_str) == Some(name))
            .cloned()
    };
    let Some(new) = find(stage1) else { return };
    if let Some(sections) = deep
        .get_mut("evidence")
        .and_then(|e| e.get_mut("sections"))
        .and_then(Value::as_array_mut)
    {
        match sections
            .iter_mut()
            .find(|s| s.get("section").and_then(Value::as_str) == Some(name))
        {
            Some(slot) => *slot = new,
            None => sections.push(new),
        }
    }
}

/// Which layer each group of a merged document came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeReport {
    /// Price, technicals, valuation and derived metrics are stage 1's (newer close).
    pub price_from_stage1: bool,
    /// Financial periods and Piotroski are stage 1's (a newer period).
    pub financials_from_stage1: bool,
}

/// Lays the stored deep analysis `deep` over the stage-1 document `stage1`.
///
/// Deep sections (business, disclosures, news, flows, consensus, governance, …) are the
/// deep document's own. The **price group** (`market_snapshot`, `technicals`, `valuation`,
/// `derived_metrics`, market cap) is stage 1's when its close is newer than the deep price;
/// the **financial group** (`financial_periods`, `piotroski`) is stage 1's only when it holds
/// a newer period than the deep statements (the deep path reads full statements, stage 1 may
/// hold main accounts only). Anything taken from stage 1 changes the `analysis_id` — scores
/// computed on the deep document then no longer claim to describe what is shown.
pub fn merge_deep(
    deep: &Map<String, Value>,
    stage1: &Map<String, Value>,
) -> (Map<String, Value>, MergeReport) {
    let mut merged = deep.clone();
    // The fiscal month is the instrument's reference fact: a deep document that states none (the
    // US producer's) takes stage 1's, whatever its age; where both state one, the deep one (DART's
    // company profile) stands.
    if let (Some(Value::Object(identity)), Some(month)) = (
        merged.get_mut("identity"),
        stage1
            .get("identity")
            .and_then(|i| i.get("fiscal_month"))
            .filter(|v| !v.is_null()),
    ) && identity.get("fiscal_month").is_none_or(Value::is_null)
    {
        identity.insert("fiscal_month".into(), month.clone());
    }
    // A deep price observed at or after the close of the session stage 1 analysed is at least
    // as fresh (it is that close or a later quote), whenever the lake received the bar.
    let price_newer = match (stage1_session_close(stage1), price_instant(deep)) {
        (Some(s), Some(d)) => s > d,
        (Some(_), None) => true,
        _ => false,
    };
    let financial_newer = match (latest_period_key(stage1), latest_period_key(deep)) {
        (Some(s), Some(d)) => s > d,
        (Some(_), None) => true,
        _ => false,
    };
    if price_newer {
        for key in ["market_snapshot", "technicals", "derived_metrics"] {
            merged.insert(key.into(), stage1.get(key).cloned().unwrap_or(Value::Null));
        }
        for name in ["price_bars", "derived_metrics"] {
            replace_section(&mut merged, stage1, name);
        }
        if let (Some(Value::Object(identity)), Some(Value::Object(fresh))) =
            (merged.get_mut("identity"), stage1.get("identity"))
        {
            for key in ["market_cap_krw", "market_cap_usd"] {
                if let Some(value) = fresh.get(key).filter(|v| !v.is_null()) {
                    identity.insert(key.into(), value.clone());
                }
            }
            for key in ["sector", "industry"] {
                if identity.get(key).is_none_or(Value::is_null)
                    && let Some(value) = fresh.get(key)
                {
                    identity.insert(key.into(), value.clone());
                }
            }
        }
    }
    // The valuation is stage 1's, always (G4, `valuation::basis`; lead 6e 2026-10-14: the
    // valuation numbers have one producer — a deep document's own, written before that rule,
    // never stands, not even where stage 1 states none); the deep analysis's vendor reference (the
    // KIS PBR of its quote, `market_snapshot.reference_pbr`, or an older document's valuation) and
    // an older document's filed-period leverage ride along where stage 1's are null, the
    // reference's deviation taken against the PBR shown.
    if let Some(Value::Object(stage_valuation)) = stage1.get("valuation") {
        let mut valuation = stage_valuation.clone();
        if let Some(Value::Object(deep_valuation)) = deep.get("valuation") {
            for key in ["kis_reference_pbr", "net_debt", "interest_coverage"] {
                if valuation.get(key).is_none_or(Value::is_null)
                    && let Some(value) = deep_valuation.get(key).filter(|v| !v.is_null())
                {
                    valuation.insert(key.into(), value.clone());
                }
            }
        }
        if valuation
            .get("kis_reference_pbr")
            .is_none_or(Value::is_null)
            && let Some(reference) = deep
                .get("market_snapshot")
                .and_then(|m| m.get("reference_pbr"))
                .filter(|v| v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0))
        {
            valuation.insert("kis_reference_pbr".into(), reference.clone());
        }
        if let (Some(pbr), Some(reference)) = (
            valuation.get("pbr").and_then(Value::as_f64),
            valuation.get("kis_reference_pbr").and_then(Value::as_f64),
        ) && let Some((deviation, mismatch)) =
            crate::valuation::reference_deviation(pbr, reference)
        {
            valuation.insert("pbr_reference_deviation_pct".into(), json!(deviation));
            valuation.insert("pbr_reference_mismatch".into(), json!(mismatch));
        }
        merged.insert("valuation".into(), Value::Object(valuation));
    } else {
        merged.insert("valuation".into(), Value::Null);
    }
    if financial_newer {
        for key in ["financial_periods", "piotroski"] {
            merged.insert(key.into(), stage1.get(key).cloned().unwrap_or(Value::Null));
        }
        replace_section(&mut merged, stage1, "fundamentals");
    }
    if price_newer || financial_newer {
        let deep_id = deep
            .get("analysis_id")
            .and_then(Value::as_str)
            .unwrap_or("deep");
        let stage_id = stage1
            .get("analysis_id")
            .and_then(Value::as_str)
            .unwrap_or("stage1");
        merged.insert("analysis_id".into(), json!(format!("{deep_id}+{stage_id}")));
        let revision = deep
            .get("revision")
            .and_then(Value::as_str)
            .unwrap_or("company_analysis");
        merged.insert(
            "revision".into(),
            json!(format!("{revision}+analysis_universe.v1")),
        );
        let later = |a: Option<&Value>, b: Option<&Value>| -> Value {
            let pick = |v: Option<&Value>| v.and_then(Value::as_str).and_then(normalize_instant);
            match (pick(a), pick(b)) {
                (Some(x), Some(y)) => json!(if x >= y { x } else { y }),
                (Some(x), None) | (None, Some(x)) => json!(x),
                (None, None) => Value::Null,
            }
        };
        let pit = later(deep.get("pit_cutoff"), stage1.get("pit_cutoff"));
        merged.insert("pit_cutoff".into(), pit.clone());
        if let Some(Value::Object(evidence)) = merged.get_mut("evidence") {
            evidence.insert("pit_cutoff".into(), pit);
        }
    }
    merged.insert(
        "stage1".into(),
        json!({
            "layer": stage1.get("stage1").cloned().unwrap_or(Value::Null),
            "price_from_stage1": price_newer,
            "financials_from_stage1": financial_newer,
            "deep_analysis_id": deep.get("analysis_id"),
            "deep_pit_cutoff": deep.get("pit_cutoff"),
        }),
    );
    (
        merged,
        MergeReport {
            price_from_stage1: price_newer,
            financials_from_stage1: financial_newer,
        },
    )
}

// ── the shared cache ────────────────────────────────────────────────────────

type Key = (PathBuf, String);

/// Decoded snapshots shared by requests, keyed by (lake root, market) and valid while the
/// newest date and its generations are unchanged.
///
/// One decode at a time per key: a request that misses while another decodes the same market
/// waits for it and takes its snapshot, and a snapshot that is no longer the newest is let go
/// before the next is decoded — never a herd of whole-market decodes (the desk 2026-10-19: a
/// US snapshot decodes 36 MB of period parquet, and concurrent decodes of it reached 4.3 GB
/// before an allocation failed).
#[derive(Debug, Default)]
pub struct UniverseCache {
    held: Mutex<BTreeMap<Key, Arc<Snapshot>>>,
    /// The decode gate of each key.
    loading: Mutex<BTreeMap<Key, Arc<Mutex<()>>>>,
}

impl UniverseCache {
    /// The process-wide cache.
    pub fn global() -> &'static UniverseCache {
        static CACHE: OnceLock<UniverseCache> = OnceLock::new();
        CACHE.get_or_init(UniverseCache::default)
    }

    /// The newest snapshot of `market` under the analysis lake `root` (`None` when stage 1
    /// never committed one). A failed read is an error for this request only.
    pub fn snapshot(&self, root: &Path, market: &str) -> Result<Option<Arc<Snapshot>>> {
        let Some(stage1) = stage1_key(root, market)? else {
            return Ok(None);
        };
        let key = (root.to_path_buf(), market.to_string());
        if let Some(snapshot) = self.held_at(&key, &stage1) {
            return Ok(Some(snapshot));
        }
        let gate = Arc::clone(
            self.loading
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.clone())
                .or_default(),
        );
        let _decoding = gate.lock().unwrap_or_else(PoisonError::into_inner);
        // Another request may have decoded it while this one waited: the newest committed now.
        let Some(stage1) = stage1_key(root, market)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.held_at(&key, &stage1) {
            return Ok(Some(snapshot));
        }
        // The held one is not the newest any more and is never served again.
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
        let Some(loaded) = Snapshot::load(root, market)? else {
            return Ok(None);
        };
        let loaded = Arc::new(loaded);
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, loaded.clone());
        Ok(Some(loaded))
    }

    /// What the cache holds now (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): per lake and
    /// market, the snapshot's date, instruments, period rows and the bytes of its kept batches.
    pub fn census(&self) -> Vec<Value> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter()
            .map(|((root, market), snapshot)| {
                json!({
                    "lake": root.display().to_string(),
                    "market": market,
                    "date": snapshot.date,
                    "instruments": snapshot.len(),
                    "period_rows": snapshot.held_period_rows(),
                    "bytes": snapshot.held_bytes(),
                })
            })
            .collect()
    }

    /// The held snapshot of `key` when it is the one `stage1` names.
    fn held_at(&self, key: &Key, stage1: &Stage1Key) -> Option<Arc<Snapshot>> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(key)
            .filter(|snapshot| snapshot.date == stage1.0 && snapshot.generations == stage1.1)
            .cloned()
    }
}

/// Every metric key, in evaluation order (for callers that list them).
pub fn metric_keys() -> Vec<&'static str> {
    METRICS.iter().map(|m| m.key).collect()
}
