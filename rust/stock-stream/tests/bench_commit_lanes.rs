//! Throughput bench of the collector's commit lanes (`stock_stream::commit_lane`) at the scale of
//! a full KR session, with the real writers on a real (temporary) lake.
//!
//! `#[ignore]` — a measurement, not a gate. Run it in release:
//!
//! ```text
//! cargo test --release -p stock-stream --test bench_commit_lanes -- --ignored --nocapture
//! ```
//!
//! # The load
//!
//! * `bars` S1 (`bars_s1` lane): 45 rows/s (KR peaked at 41.7 frames/s on 2026-10-21) over 80
//!   instruments; handed over on the pipeline's rule (512 rows or 5 s, whichever first). A full
//!   09:00–15:30 session is 23,400 s × 45 = 1,053,000 rows over 16 bucket partitions.
//! * `quotes` (`quotes` lane): 20 ten-level books/s (one per held name per second; the 2026-10-22
//!   US session ran at 15/s), same hand-over rule; 468,000 rows a session.
//! * `bars_rest` (`bars_rest` lane): 1,000 tape targets (the US tape held 1,054), 4 batches/s
//!   (the US tape made 4.3 calls/s), each one instrument's page of its last 12 minutes; a
//!   session is 1,000 × 390 = 390,000 distinct minute rows.
//!
//! # The run
//!
//! The partitions are grown to 25 %, 50 % and 100 % of a session through the lanes themselves
//! (big seed units, not timed), and at each size the lanes run live at the real arrival rate;
//! at the full size also at 2×, 4× and 8× it. Every drained batch records its commit time, the
//! partitions it rewrote, and the age of its oldest job (enqueue → committed = the lane's
//! freshness lag); every second the queue depths are sampled.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_provider::quote::QuoteQualityKind;
use stock_stream::commit_lane::{
    LANE_CAPACITY, Lane, LaneStats, LaneWriter, QuoteJob, SocketJob, SocketWriter, TapeWriter,
};
use stock_stream::coverage::CoverageWriter;
use stock_stream::error::StreamError;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use stock_stream::quotes::{LadderLevel, QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition};
use stock_stream::rest_coverage::RestCoverageWriter;
use stock_stream::tape::{TAPE_DATASET, TapeBatch};
use tokio::sync::mpsc;

const SECOND: i64 = 1_000_000_000;
const DATE: &str = "2026-10-22";
/// 09:00 KST of `DATE`, Unix seconds.
const OPEN_S: i64 = 1_792_627_200;
const SESSION_S: f64 = 23_400.0;
const SESSION_MINUTES: i64 = 390;
const RAW: &str = "id-scheme:raw";

const S1_RATE: usize = 45;
const S1_NAMES: usize = 80;
const QUOTE_RATE: usize = 20;
const TAPE_NAMES: usize = 1_000;
const TAPE_BATCHES_PER_S: f64 = 4.0;
const TAPE_PAGE_MINUTES: i64 = 12;
/// The pipeline's hand-over rule (`DEFAULT_BATCH_ROWS`, `DEFAULT_BATCH_INTERVAL_NS`).
const BATCH_ROWS: usize = 512;
const BATCH_INTERVAL: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);

// ── measurement wrapper ──────────────────────────────────────────────────────

struct Sample {
    phase: u32,
    jobs: usize,
    parts: usize,
    rows: usize,
    commit_ms: f64,
    lag_ms: f64,
}

/// What a job writes: rows, and the partitions it touches.
trait Measure {
    fn measure(&self, parts: &mut HashSet<String>) -> usize;
}

fn measure_units<'a>(
    units: impl Iterator<Item = (&'a str, usize)>,
    parts: &mut HashSet<String>,
) -> usize {
    let mut rows = 0;
    for (partition, n) in units {
        parts.insert(partition.to_string());
        rows += n;
    }
    rows
}

impl Measure for SocketJob {
    fn measure(&self, parts: &mut HashSet<String>) -> usize {
        match self {
            SocketJob::Bars(units) => measure_units(
                units.iter().map(|u| (u.partition.as_str(), u.rows.len())),
                parts,
            ),
            _ => 0,
        }
    }
}

impl Measure for QuoteJob {
    fn measure(&self, parts: &mut HashSet<String>) -> usize {
        match self {
            QuoteJob::Quotes(units) | QuoteJob::TapeBooks(units) => measure_units(
                units.iter().map(|u| (u.partition.as_str(), u.rows.len())),
                parts,
            ),
            _ => 0,
        }
    }
}

impl Measure for TapeBatch {
    fn measure(&self, parts: &mut HashSet<String>) -> usize {
        measure_units(
            self.bars
                .iter()
                .map(|u| (u.partition.as_str(), u.rows.len())),
            parts,
        )
    }
}

struct Timed<W: LaneWriter> {
    inner: W,
    phase: Arc<AtomicU32>,
    samples: Arc<Mutex<Vec<Sample>>>,
}

impl<W> LaneWriter for Timed<W>
where
    W: LaneWriter,
    W::Job: Measure,
{
    type Job = (Instant, W::Job);

    fn commit_batch(&mut self, jobs: Vec<Self::Job>, stats: &LaneStats) -> Result<(), StreamError> {
        let oldest = jobs.iter().map(|(at, _)| *at).min();
        let mut parts = HashSet::new();
        let rows = jobs.iter().map(|(_, job)| job.measure(&mut parts)).sum();
        let count = jobs.len();
        let started = Instant::now();
        self.inner
            .commit_batch(jobs.into_iter().map(|(_, job)| job).collect(), stats)?;
        let done = Instant::now();
        let sample = Sample {
            phase: self.phase.load(Ordering::Relaxed),
            jobs: count,
            parts: parts.len(),
            rows,
            commit_ms: (done - started).as_secs_f64() * 1e3,
            lag_ms: oldest.map_or(0.0, |at| (done - at).as_secs_f64() * 1e3),
        };
        if let Ok(mut samples) = self.samples.lock() {
            samples.push(sample);
        }
        Ok(())
    }
}

// ── the load ─────────────────────────────────────────────────────────────────

fn code(base: usize, index: usize) -> String {
    format!("{:06}", base + index * 7)
}

fn s1_bar(instrument: &str, second: i64) -> BarRow {
    let ts = (OPEN_S + second) * SECOND;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open: 70_000,
        high: 70_100,
        low: 69_900,
        close: 70_000 + (second % 50) * 10,
        price_scale: 0,
        volume: 10 + second % 97,
        turnover: Some(700_000),
        pit_available_at_ns: ts + SECOND,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(ts + SECOND),
    }
}

fn m1_bar(instrument: &str, minute: i64) -> BarRow {
    let ts = (OPEN_S + minute * 60) * SECOND;
    BarRow {
        ts_ns: ts,
        pit_available_at_ns: ts + 60 * SECOND,
        ingested_at_ns: Some(ts + 61 * SECOND),
        source_id: "kis-rest".to_string(),
        ..s1_bar(instrument, 0)
    }
}

fn book(instrument: &str, second: i64) -> QuoteRow {
    let ts = (OPEN_S + second) * SECOND;
    let ladder = (0..10_i64)
        .map(|k| LadderLevel {
            bid_price: Some(70_000 - 100 * k),
            bid_size: Some(100 + k + second % 13),
            ask_price: Some(70_100 + 100 * k),
            ask_size: Some(120 + k + second % 11),
        })
        .collect();
    QuoteRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: ts,
        occurred_at_ns: ts,
        bid_price: Some(70_000),
        bid_size: Some(100),
        ask_price: Some(70_100),
        ask_size: Some(120),
        price_scale: Some(0),
        quality: QuoteQualityKind::Normal,
        pit_available_at_ns: ts + 100_000_000,
        ingested_at_ns: ts + 100_000_000,
        source_id: "kis-ws".to_string(),
        revision: 0,
        bid_depth: Some(1_000),
        ask_depth: Some(1_200),
        ladder: Some(ladder),
    }
}

/// Partition paths, computed once per instrument.
#[derive(Default)]
struct Parts {
    s1: HashMap<String, String>,
    m1: HashMap<String, String>,
    quotes: HashMap<String, String>,
}

impl Parts {
    fn bars(map: &mut HashMap<String, String>, tf: Timeframe, instrument: &str) -> String {
        map.entry(instrument.to_string())
            .or_insert_with(|| {
                let domain = bars_partition_bucketed(
                    MarketId::Kr,
                    tf,
                    DATE,
                    instrument,
                    INTRADAY_DEFAULT_BUCKETS,
                )
                .expect("partition");
                layout::from_domain_partition(BARS_DATASET, &domain).expect("lake partition")
            })
            .clone()
    }

    fn s1_units(&mut self, rows: Vec<BarRow>) -> Vec<CommitUnit> {
        let mut by: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
        for row in rows {
            let partition = Self::bars(&mut self.s1, Timeframe::S1, &row.instrument_id);
            by.entry(partition).or_default().push(row);
        }
        by.into_iter()
            .map(|(partition, rows)| CommitUnit {
                partition,
                rows,
                source_revisions: vec![format!("kis-ws:H0STCNT0:{DATE}"), RAW.to_string()],
            })
            .collect()
    }

    fn m1_units(&mut self, rows: Vec<BarRow>) -> Vec<CommitUnit> {
        let mut by: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
        for row in rows {
            let partition = Self::bars(&mut self.m1, Timeframe::M1, &row.instrument_id);
            by.entry(partition).or_default().push(row);
        }
        by.into_iter()
            .map(|(partition, rows)| CommitUnit {
                partition,
                rows,
                source_revisions: vec![format!("kis-rest:FHKST03010230:{DATE}"), RAW.to_string()],
            })
            .collect()
    }

    fn quote_units(&mut self, rows: Vec<QuoteRow>) -> Vec<QuoteCommitUnit> {
        let mut by: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
        for row in rows {
            let partition = self
                .quotes
                .entry(row.instrument_id.clone())
                .or_insert_with(|| {
                    quotes_partition(
                        MarketId::Kr,
                        DATE,
                        &row.instrument_id,
                        INTRADAY_DEFAULT_BUCKETS,
                    )
                    .expect("quote partition")
                })
                .clone();
            by.entry(partition).or_default().push(row);
        }
        by.into_iter()
            .map(|(partition, rows)| QuoteCommitUnit {
                partition,
                rows,
                source_revisions: vec![format!("kis-ws:H0STASP0:{DATE}"), RAW.to_string()],
            })
            .collect()
    }
}

/// The simulated session: where each feed is.
struct Feed {
    parts: Parts,
    s1_names: Vec<String>,
    tape_names: Vec<String>,
    /// Simulated seconds since the open, already generated.
    s1_second: i64,
    quote_second: i64,
    /// Minutes of the session the tape has seen.
    tape_minute: i64,
    tape_unit: usize,
    tape_carry: f64,
    sim: f64,
    s1_pending: Vec<BarRow>,
    s1_since: Option<Instant>,
    q_pending: Vec<QuoteRow>,
    q_since: Option<Instant>,
    rows_s1: u64,
    rows_quotes: u64,
    rows_tape_distinct: u64,
}

impl Feed {
    fn new() -> Feed {
        Feed {
            parts: Parts::default(),
            s1_names: (0..S1_NAMES).map(|i| code(1_000, i)).collect(),
            tape_names: (0..TAPE_NAMES).map(|i| code(200_000, i)).collect(),
            s1_second: 0,
            quote_second: 0,
            tape_minute: 0,
            tape_unit: 0,
            tape_carry: 0.0,
            sim: 0.0,
            s1_pending: Vec::new(),
            s1_since: None,
            q_pending: Vec::new(),
            q_since: None,
            rows_s1: 0,
            rows_quotes: 0,
            rows_tape_distinct: 0,
        }
    }

    fn s1_rows_of(&self, second: i64) -> Vec<BarRow> {
        let start = usize::try_from(second).unwrap_or(0) * S1_RATE;
        (0..S1_RATE)
            .map(|j| s1_bar(&self.s1_names[(start + j) % S1_NAMES], second))
            .collect()
    }

    fn quote_rows_of(&self, second: i64) -> Vec<QuoteRow> {
        (0..QUOTE_RATE)
            .map(|j| book(&self.s1_names[j], second))
            .collect()
    }

    /// Grows every dataset to `fraction` of a session in seed units (one per partition).
    fn seed_to(
        &mut self,
        fraction: f64,
    ) -> (Vec<CommitUnit>, Vec<QuoteCommitUnit>, Vec<CommitUnit>) {
        let target = (SESSION_S * fraction) as i64;
        let mut s1 = Vec::new();
        let mut quotes = Vec::new();
        while self.s1_second < target {
            s1.extend(self.s1_rows_of(self.s1_second));
            self.s1_second += 1;
        }
        while self.quote_second < target {
            quotes.extend(self.quote_rows_of(self.quote_second));
            self.quote_second += 1;
        }
        let minute_target = (SESSION_MINUTES as f64 * fraction) as i64;
        let mut tape = Vec::new();
        while self.tape_minute < minute_target {
            for name in &self.tape_names {
                tape.push(m1_bar(name, self.tape_minute));
            }
            self.tape_minute += 1;
        }
        self.sim = self.sim.max(target as f64);
        self.rows_s1 += s1.len() as u64;
        self.rows_quotes += quotes.len() as u64;
        self.rows_tape_distinct += tape.len() as u64;
        (
            self.parts.s1_units(s1),
            self.parts.quote_units(quotes),
            self.parts.m1_units(tape),
        )
    }
}

struct Lanes {
    s1: Lane<(Instant, SocketJob)>,
    quotes: Lane<(Instant, QuoteJob)>,
    tape: Lane<(Instant, TapeBatch)>,
    sent: [u64; 3],
}

impl Lanes {
    async fn drain(&self) {
        let deadline = Instant::now() + Duration::from_secs(600);
        loop {
            let done = [
                self.s1.view().jobs_committed,
                self.quotes.view().jobs_committed,
                self.tape.view().jobs_committed,
            ];
            if done.iter().zip(self.sent.iter()).all(|(d, s)| d >= s) {
                return;
            }
            assert!(Instant::now() < deadline, "lanes did not drain");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn empty_tape_batch(bars: Vec<CommitUnit>) -> TapeBatch {
    TapeBatch {
        bars,
        ext_bars: Vec::new(),
        nxt_bars: Vec::new(),
        quotes: Vec::new(),
        coverage: Vec::new(),
        open_auction: Vec::new(),
    }
}

struct PhaseReport {
    depth_max: [usize; 3],
    depth_end: [usize; 3],
    waits: [u64; 3],
    offered: [u64; 3],
}

/// Runs the feeds live at `mult` × the real arrival rate for `secs` of wall time.
async fn live(feed: &mut Feed, lanes: &mut Lanes, mult: f64, secs: u64) -> PhaseReport {
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let started = Instant::now();
    let waits0 = [
        lanes.s1.view().backpressure_waits,
        lanes.quotes.view().backpressure_waits,
        lanes.tape.view().backpressure_waits,
    ];
    let mut report = PhaseReport {
        depth_max: [0; 3],
        depth_end: [0; 3],
        waits: [0; 3],
        offered: [0; 3],
    };
    let mut ticks = 0_u64;
    while started.elapsed() < Duration::from_secs(secs) {
        interval.tick().await;
        ticks += 1;
        let step = TICK.as_secs_f64() * mult;
        feed.sim += step;
        let now_second = feed.sim as i64;
        while feed.s1_second < now_second {
            let rows = feed.s1_rows_of(feed.s1_second);
            report.offered[0] += rows.len() as u64;
            feed.s1_pending.extend(rows);
            feed.s1_since.get_or_insert_with(Instant::now);
            feed.s1_second += 1;
        }
        while feed.quote_second < now_second {
            let rows = feed.quote_rows_of(feed.quote_second);
            report.offered[1] += rows.len() as u64;
            feed.q_pending.extend(rows);
            feed.q_since.get_or_insert_with(Instant::now);
            feed.quote_second += 1;
        }
        if feed.s1_pending.len() >= BATCH_ROWS
            || feed
                .s1_since
                .is_some_and(|at| at.elapsed() >= BATCH_INTERVAL)
        {
            let units = feed.parts.s1_units(std::mem::take(&mut feed.s1_pending));
            feed.s1_since = None;
            lanes
                .s1
                .send((Instant::now(), SocketJob::Bars(units)))
                .await
                .expect("s1 hand-over");
            lanes.sent[0] += 1;
        }
        if feed.q_pending.len() >= BATCH_ROWS
            || feed
                .q_since
                .is_some_and(|at| at.elapsed() >= BATCH_INTERVAL)
        {
            let units = feed.parts.quote_units(std::mem::take(&mut feed.q_pending));
            feed.q_since = None;
            lanes
                .quotes
                .send((Instant::now(), QuoteJob::Quotes(units)))
                .await
                .expect("quote hand-over");
            lanes.sent[1] += 1;
        }
        feed.tape_carry += TAPE_BATCHES_PER_S * step;
        let minute = (feed.sim / 60.0) as i64;
        while feed.tape_carry >= 1.0 {
            feed.tape_carry -= 1.0;
            let name = feed.tape_names[feed.tape_unit % TAPE_NAMES].clone();
            feed.tape_unit += 1;
            let rows: Vec<BarRow> = (minute - TAPE_PAGE_MINUTES + 1..=minute)
                .filter(|m| *m >= 0)
                .map(|m| m1_bar(&name, m))
                .collect();
            report.offered[2] += rows.len() as u64;
            let units = feed.parts.m1_units(rows);
            lanes
                .tape
                .send((Instant::now(), empty_tape_batch(units)))
                .await
                .expect("tape hand-over");
            lanes.sent[2] += 1;
        }
        if ticks.is_multiple_of(10) {
            let depths = [
                lanes.s1.view().queue_depth,
                lanes.quotes.view().queue_depth,
                lanes.tape.view().queue_depth,
            ];
            for (k, depth) in depths.into_iter().enumerate() {
                report.depth_max[k] = report.depth_max[k].max(depth);
            }
        }
    }
    report.depth_end = [
        lanes.s1.view().queue_depth,
        lanes.quotes.view().queue_depth,
        lanes.tape.view().queue_depth,
    ];
    let waits1 = [
        lanes.s1.view().backpressure_waits,
        lanes.quotes.view().backpressure_waits,
        lanes.tape.view().backpressure_waits,
    ];
    for ((wait, after), before) in report.waits.iter_mut().zip(waits1).zip(waits0) {
        *wait = after - before;
    }
    report
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let index = ((values.len() - 1) as f64 * p).round() as usize;
    values[index]
}

#[allow(clippy::too_many_arguments)]
fn print_phase(
    label: &str,
    phase: u32,
    secs: u64,
    mult: f64,
    feed: &Feed,
    report: &PhaseReport,
    samples: [&Arc<Mutex<Vec<Sample>>>; 3],
) {
    let sizes = [
        feed.rows_s1 / u64::from(INTRADAY_DEFAULT_BUCKETS),
        feed.rows_quotes / u64::from(INTRADAY_DEFAULT_BUCKETS),
        feed.rows_tape_distinct / u64::from(INTRADAY_DEFAULT_BUCKETS),
    ];
    for (k, (name, samples)) in ["bars_s1", "quotes", "bars_rest"]
        .into_iter()
        .zip(samples)
        .enumerate()
    {
        let samples = samples.lock().expect("samples");
        let mine: Vec<&Sample> = samples.iter().filter(|s| s.phase == phase).collect();
        let batches = mine.len();
        let jobs: usize = mine.iter().map(|s| s.jobs).sum();
        let rows: usize = mine.iter().map(|s| s.rows).sum();
        let parts: usize = mine.iter().map(|s| s.parts).sum();
        let mut commit: Vec<f64> = mine.iter().map(|s| s.commit_ms).collect();
        let mut per_part: Vec<f64> = mine
            .iter()
            .filter(|s| s.parts > 0)
            .map(|s| s.commit_ms / s.parts as f64)
            .collect();
        let mut lag: Vec<f64> = mine.iter().map(|s| s.lag_ms).collect();
        let busy: f64 = commit.iter().sum::<f64>() / 1e3;
        println!(
            "BENCH phase={label} x{mult} lane={name} part_rows~{size} offered_rows/s={offered:.1} \
             batches={batches} jobs={jobs} jobs/batch={jpb:.2} parts/batch={ppb:.1} \
             committed_rows={rows} commit_ms[p50={c50:.1} p95={c95:.1} max={cmax:.1}] \
             per_partition_ms[p50={pp50:.1} max={ppmax:.1}] lag_ms[p50={l50:.0} p95={l95:.0} max={lmax:.0}] \
             writer_busy={util:.0}% queue_depth[max={dmax} end={dend}] loop_waits={waits}",
            size = sizes[k],
            offered = report.offered[k] as f64 / secs as f64,
            jpb = if batches > 0 {
                jobs as f64 / batches as f64
            } else {
                0.0
            },
            ppb = if batches > 0 {
                parts as f64 / batches as f64
            } else {
                0.0
            },
            c50 = percentile(&mut commit, 0.5),
            c95 = percentile(&mut commit, 0.95),
            cmax = percentile(&mut commit, 1.0),
            pp50 = percentile(&mut per_part, 0.5),
            ppmax = percentile(&mut per_part, 1.0),
            l50 = percentile(&mut lag, 0.5),
            l95 = percentile(&mut lag, 0.95),
            lmax = percentile(&mut lag, 1.0),
            util = busy / secs as f64 * 100.0,
            dmax = report.depth_max[k],
            dend = report.depth_end[k],
            waits = report.waits[k],
        );
    }
}

/// Module doc. Prints one `BENCH` line per lane and phase.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement: run in release with --ignored --nocapture"]
async fn commit_lanes_at_kr_session_scale() {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "stock-stream-bench/commit-lanes-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("bench root");
    let phase = Arc::new(AtomicU32::new(0));
    let samples: [Arc<Mutex<Vec<Sample>>>; 3] = Default::default();
    let (faults, mut faulted) = mpsc::unbounded_channel();
    let s1 = Lane::spawn(
        "bars_s1",
        Timed {
            inner: SocketWriter {
                bars: LakeWriter::new(root.clone(), "bench-s1"),
                coverage: CoverageWriter::new(root.clone(), "bench-coverage"),
                market: MarketId::Kr,
                date_iso: DATE.to_string(),
            },
            phase: Arc::clone(&phase),
            samples: Arc::clone(&samples[0]),
        },
        LANE_CAPACITY,
        faults.clone(),
    )
    .expect("s1 lane");
    let quotes = Lane::spawn(
        "quotes",
        Timed {
            inner: QuoteWriter::new(root.clone(), "bench-quotes"),
            phase: Arc::clone(&phase),
            samples: Arc::clone(&samples[1]),
        },
        LANE_CAPACITY,
        faults.clone(),
    )
    .expect("quote lane");
    let tape = Lane::spawn(
        "bars_rest",
        Timed {
            inner: TapeWriter {
                bars: LakeWriter::for_dataset(
                    root.clone(),
                    "bench-tape",
                    TAPE_DATASET,
                    Timeframe::M1,
                ),
                ext_bars: LakeWriter::for_dataset(
                    root.clone(),
                    "bench-tape-ext",
                    stock_stream::tape::TAPE_EXT_DATASET,
                    Timeframe::M1,
                ),
                nxt_bars: None,
                coverage: RestCoverageWriter::new(root.clone(), "bench-tape-coverage"),
                open_auction: None,
            },
            phase: Arc::clone(&phase),
            samples: Arc::clone(&samples[2]),
        },
        LANE_CAPACITY,
        faults,
    )
    .expect("tape lane");
    let mut lanes = Lanes {
        s1,
        quotes,
        tape,
        sent: [0; 3],
    };
    let mut feed = Feed::new();
    let plan: [(&str, f64, f64, u64); 7] = [
        ("25%", 0.25, 1.0, 40),
        ("50%", 0.50, 1.0, 40),
        ("100%", 1.00, 1.0, 60),
        ("100%", 1.00, 2.0, 40),
        ("100%", 1.00, 4.0, 40),
        ("100%", 1.00, 8.0, 40),
        ("100%", 1.00, 16.0, 30),
    ];
    let bench_started = Instant::now();
    for (index, (label, fraction, mult, secs)) in plan.into_iter().enumerate() {
        // Seed (untimed): grow the partitions to the phase's size through the lanes.
        phase.store(0, Ordering::Relaxed);
        let seeded = Instant::now();
        let (s1_units, quote_units, tape_units) = feed.seed_to(fraction);
        if !s1_units.is_empty() {
            lanes
                .s1
                .send((Instant::now(), SocketJob::Bars(s1_units)))
                .await
                .expect("seed s1");
            lanes.sent[0] += 1;
        }
        if !quote_units.is_empty() {
            lanes
                .quotes
                .send((Instant::now(), QuoteJob::Quotes(quote_units)))
                .await
                .expect("seed quotes");
            lanes.sent[1] += 1;
        }
        if !tape_units.is_empty() {
            lanes
                .tape
                .send((Instant::now(), empty_tape_batch(tape_units)))
                .await
                .expect("seed tape");
            lanes.sent[2] += 1;
        }
        lanes.drain().await;
        println!(
            "BENCH seed to {label}: {:.1} s (s1 rows {}, quote rows {}, tape rows {})",
            seeded.elapsed().as_secs_f64(),
            feed.rows_s1,
            feed.rows_quotes,
            feed.rows_tape_distinct
        );
        let id = u32::try_from(index + 1).expect("phase id");
        phase.store(id, Ordering::Relaxed);
        let report = live(&mut feed, &mut lanes, mult, secs).await;
        // Live rows grow the partitions too.
        feed.rows_s1 = (feed.s1_second as u64) * S1_RATE as u64;
        feed.rows_quotes = (feed.quote_second as u64) * QUOTE_RATE as u64;
        lanes.drain().await;
        print_phase(
            label,
            id,
            secs,
            mult,
            &feed,
            &report,
            [&samples[0], &samples[1], &samples[2]],
        );
        assert!(faulted.try_recv().is_err(), "a lane failed");
    }
    tokio::task::block_in_place(|| {
        lanes.s1.close().expect("s1 close");
        lanes.quotes.close().expect("quotes close");
        lanes.tape.close().expect("tape close");
    });
    println!("BENCH total {:.0} s", bench_started.elapsed().as_secs_f64());
    let _ = std::fs::remove_dir_all(&root);
}
