//! `kernel_bench` — the representative performance fixture of
//! `plan/impl/IMP-20-KERNEL.md` §12 ("8,500 symbols × D1 1년 / 500 WARM / 50 HOT",
//! measuring wall time, p95, peak RSS and allocation bytes).
//!
//! **This is a benchmark example, not a kernel.** The pure-kernel bans of
//! `plan/impl/IMP-20-KERNEL.md` (no clock, no `unwrap`, no allocator games) apply
//! to `src/`; this target deliberately breaks three of them, and only here:
//!
//! * [`std::time::Instant`] — the thing being measured *is* elapsed time;
//! * `expect` on fixture construction — a malformed synthetic bar is a bug in
//!   this file, not an input to be degraded;
//! * a counting [`GlobalAlloc`] wrapper around [`System`], so "allocation bytes"
//!   is a measurement rather than a guess. It is **off** (one relaxed atomic load
//!   per allocation) during the timed pass and switched on only for a separate
//!   allocation-profile pass whose timings are discarded.
//!
//! Nothing in `stock_data` is modified, re-implemented or tuned here: the example
//! calls the shipped kernels and reports what they cost.
//!
//! # Determinism
//!
//! The synthetic universe comes from one fixed-seed LCG + SplitMix64 finalizer
//! ([`SEED`] = `20_260_920`, [`Rng`]). Same seed, same bars, every run and every
//! machine — so two measurements are comparable and a regression is a real one.
//! Prices are KR integer won ([`Price`] at scale 0) and every bar goes through
//! [`Bar::new`], so the series satisfy the bar invariants by construction.
//!
//! # What is timed
//!
//! Universe generation and the per-symbol `Vec<Price>` / `Vec<i64>` column
//! extraction happen **outside** the timed regions: they are the caller's data
//! adaptation, not kernel cost. Generation is reported separately.
//!
//! One process invocation = one repetition. Run it three times and take the
//! median; peak RSS is then a clean per-process number measured from outside.
//!
//! ```text
//! cargo run -p stock-data --release --example kernel_bench
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::indicators::{avg_volume, bollinger_bands, sma, wilder_atr, wilder_rsi};
use stock_data::regime::compute_trend_state;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, SessionContext, SessionPolicy, resample,
};
use stock_data::structure::swings::{SwingParams, detect_swings};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

// ───────────────────────────── fixture constants ─────────────────────────────

/// Fixed universe seed (the fixture date, 2026-09-20), so the bars are identical
/// on every run.
const SEED: u64 = 20_260_920;
/// Universe width from IMP-20 §12.
const SYMBOLS: usize = 8_500;
/// Bars actually generated per symbol. 300 > `regime::MIN_TREND_BARS` (264), so
/// the WARM stage can exercise `compute_trend_state` past its warmup gate while
/// the D1 stages still read exactly one year.
const GEN_BARS: usize = 300;
/// "D1 1년" — the trailing slice stages 1 and 2 read.
const D1_BARS: usize = 252;
/// WARM candidate count from IMP-20 §12.
const WARM_SYMBOLS: usize = 500;
/// HOT symbol count from IMP-20 §12.
const HOT_SYMBOLS: usize = 50;
/// One KRX regular session of 1-minute bars (09:00 → 15:29 local).
const HOT_M1_BARS: usize = 390;

/// 2026-01-01T00:00:00Z — UTC midnight, i.e. 09:00 KST, so the M1 grid starts
/// exactly on the KR session open without any calendar lookup.
const BASE_TS_NS: i64 = 1_767_225_600_000_000_000;
const DAY_NS: i64 = 86_400_000_000_000;
const MINUTE_NS: i64 = 60_000_000_000;
/// KST = UTC+9h, in ns.
const KST_OFFSET_NS: i64 = 9 * 3_600_000_000_000;
/// KRX regular session open, 09:00 local, in ns from local midnight.
const KR_OPEN_NS: i64 = 9 * 3_600_000_000_000;

/// Kernel parameters under measurement.
const ATR_PERIOD: usize = 14;
const RSI_PERIOD: usize = 14;
const MA_WINDOW: usize = 20;
const BB_NUM_STD: f64 = 2.0;
const VOL_WINDOW: usize = 20;

// ──────────────────────────── counting allocator ─────────────────────────────

/// Allocation accounting switch. Off during the timed pass.
static ALLOC_ON: AtomicBool = AtomicBool::new(false);
/// Bytes requested since the last reset (allocations only; frees are not netted,
/// so this is *churn*, not peak footprint — peak footprint is RSS).
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
/// Allocation calls since the last reset.
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);

/// [`System`] plus an opt-in request counter.
struct CountingAlloc;

// SAFETY: every method forwards unchanged to `System`, which is a correct
// `GlobalAlloc`; the only added work is two relaxed atomics on a path that does
// not touch the returned pointer. `realloc`/`alloc_zeroed` keep their default
// implementations, which route through `alloc`/`dealloc` above and are therefore
// counted too.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ALLOC_ON.load(Ordering::Relaxed) {
            ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `layout` is forwarded exactly as received.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr`/`layout` are forwarded exactly as received.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Runs `f` with allocation accounting on, returning `(value, bytes, count)`.
fn with_alloc<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    ALLOC_BYTES.store(0, Ordering::Relaxed);
    ALLOC_COUNT.store(0, Ordering::Relaxed);
    ALLOC_ON.store(true, Ordering::Relaxed);
    let out = f();
    ALLOC_ON.store(false, Ordering::Relaxed);
    (
        out,
        ALLOC_BYTES.load(Ordering::Relaxed),
        ALLOC_COUNT.load(Ordering::Relaxed),
    )
}

// ──────────────────────────────── generator ──────────────────────────────────

/// 64-bit LCG (Knuth/MMIX constants) with a SplitMix64 output finalizer.
///
/// Deterministic and dependency-free; it is a fixture generator, not a source of
/// statistical randomness.
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 29;
        x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        x ^ (x >> 32)
    }

    /// Uniform-ish value in `0..n`; the modulo bias is irrelevant for a fixture.
    fn below(&mut self, n: u64) -> i64 {
        (self.next_u64() % n) as i64
    }
}

/// KR price: integer won, scale 0.
fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

/// One synthetic OHLCV series: a ±2%/bar integer random walk starting from a
/// symbol-dependent base price, with the bar invariants satisfied by
/// construction (`low <= min(open, close)`, `high >= max(open, close)`, volume
/// positive).
fn gen_series(rng: &mut Rng, symbol: usize, bars_n: usize, step_ns: i64) -> Vec<Bar> {
    let mut prev_close: i64 = 5_000 + (symbol as i64 % 200) * 500;
    let mut out = Vec::with_capacity(bars_n);
    for i in 0..bars_n {
        let close = (prev_close + prev_close * (rng.below(401) - 200) / 10_000).max(100);
        let open = (prev_close + prev_close * (rng.below(101) - 50) / 10_000).max(100);
        let high = open.max(close) + (prev_close * rng.below(101) / 10_000).max(1);
        let low = (open.min(close) - (prev_close * rng.below(101) / 10_000).max(1)).max(1);
        let volume = 10_000 + rng.below(1_000_000);
        out.push(
            Bar::new(
                BASE_TS_NS + i as i64 * step_ns,
                px(open),
                px(high),
                px(low),
                px(close),
                volume,
            )
            .expect("generated bar satisfies the Bar invariants"),
        );
        prev_close = close;
    }
    out
}

/// The generated fixture: `SYMBOLS` daily series plus `HOT_SYMBOLS` minute series,
/// with the per-symbol close/volume columns the `&[Price]` / `&[i64]` kernels take.
struct Universe {
    daily: Vec<Vec<Bar>>,
    closes: Vec<Vec<Price>>,
    volumes: Vec<Vec<i64>>,
    hot_m1: Vec<Vec<Bar>>,
}

impl Universe {
    fn generate() -> Universe {
        let mut rng = Rng::new(SEED);
        let mut daily = Vec::with_capacity(SYMBOLS);
        let mut closes = Vec::with_capacity(SYMBOLS);
        let mut volumes = Vec::with_capacity(SYMBOLS);
        for symbol in 0..SYMBOLS {
            let bars = gen_series(&mut rng, symbol, GEN_BARS, DAY_NS);
            let tail = &bars[GEN_BARS - D1_BARS..];
            closes.push(tail.iter().map(Bar::close).collect());
            volumes.push(tail.iter().map(Bar::volume).collect());
            daily.push(bars);
        }
        let hot_m1 = (0..HOT_SYMBOLS)
            .map(|symbol| gen_series(&mut rng, symbol, HOT_M1_BARS, MINUTE_NS))
            .collect();
        Universe {
            daily,
            closes,
            volumes,
            hot_m1,
        }
    }

    /// The trailing `D1_BARS` of symbol `i` — "D1 1년".
    fn d1(&self, i: usize) -> &[Bar] {
        &self.daily[i][GEN_BARS - D1_BARS..]
    }
}

// ─────────────────────────────── measurement ─────────────────────────────────

/// One stage's raw measurement: per-item elapsed ns, the per-kernel count of
/// honest-`None` (warmup / not-computable) results, and an accumulator that
/// keeps the optimizer from deleting the work.
struct StageOut {
    durations_ns: Vec<u64>,
    none_counts: Vec<(&'static str, u64)>,
    checksum: f64,
}

/// Nearest-rank percentile of a sorted slice, in microseconds.
fn pct_us(sorted_ns: &[u64], p: f64) -> f64 {
    if sorted_ns.is_empty() {
        return 0.0;
    }
    let rank = ((p * sorted_ns.len() as f64).ceil() as usize).clamp(1, sorted_ns.len());
    sorted_ns[rank - 1] as f64 / 1_000.0
}

/// A finished stage, ready for the JSON line and the table.
struct StageReport {
    id: &'static str,
    label: &'static str,
    items: usize,
    wall_ms: f64,
    p50_us: f64,
    p95_us: f64,
    max_us: f64,
    none_counts: Vec<(&'static str, u64)>,
    alloc_bytes: u64,
    alloc_count: u64,
    checksum: f64,
}

impl StageReport {
    fn to_json(&self) -> Value {
        let none: Vec<Value> = self
            .none_counts
            .iter()
            .map(|(k, v)| json!({ "kernel": k, "none": v }))
            .collect();
        json!({
            "id": self.id,
            "label": self.label,
            "items": self.items,
            "wall_ms": self.wall_ms,
            "per_item_p50_us": self.p50_us,
            "per_item_p95_us": self.p95_us,
            "per_item_max_us": self.max_us,
            "warmup_none": none,
            "alloc_bytes": self.alloc_bytes,
            "alloc_count": self.alloc_count,
            "checksum": self.checksum,
        })
    }
}

/// Times `stage` once with allocation counting off, then runs it a second time
/// with counting on (those timings are discarded).
fn measure(id: &'static str, label: &'static str, stage: impl Fn() -> StageOut) -> StageReport {
    let wall = Instant::now();
    let timed = stage();
    let wall_ms = wall.elapsed().as_secs_f64() * 1_000.0;

    let (profiled, alloc_bytes, alloc_count) = with_alloc(&stage);
    assert_eq!(
        timed.checksum, profiled.checksum,
        "{id}: allocation pass must compute the same result as the timed pass"
    );

    let mut durations = timed.durations_ns;
    durations.sort_unstable();
    StageReport {
        id,
        label,
        items: durations.len(),
        wall_ms,
        p50_us: pct_us(&durations, 0.50),
        p95_us: pct_us(&durations, 0.95),
        max_us: pct_us(&durations, 1.0),
        none_counts: timed.none_counts,
        alloc_bytes,
        alloc_count,
        checksum: timed.checksum,
    }
}

// ─────────────────────────────────── stages ──────────────────────────────────

/// ① Full-universe daily indicators: ATR(14), RSI(14), SMA(20), BB(20, 2.0),
/// avg volume(20) — one timed region per symbol covering all five.
fn stage_indicators(u: &Universe) -> StageOut {
    let mut durations = Vec::with_capacity(SYMBOLS);
    let (mut n_atr, mut n_rsi, mut n_sma, mut n_bb, mut n_vol) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut checksum = 0.0f64;

    for i in 0..SYMBOLS {
        let bars = u.d1(i);
        let closes = &u.closes[i];
        let t = Instant::now();
        let atr = wilder_atr(bars, ATR_PERIOD).expect("valid fixture series");
        let rsi = wilder_rsi(closes, RSI_PERIOD).expect("valid fixture closes");
        let ma = sma(closes, MA_WINDOW).expect("valid fixture closes");
        let bb = bollinger_bands(closes, MA_WINDOW, BB_NUM_STD).expect("valid fixture closes");
        let av = avg_volume(bars, VOL_WINDOW).expect("valid fixture series");
        durations.push(t.elapsed().as_nanos() as u64);

        match atr {
            Some(v) => checksum += v.stat(),
            None => n_atr += 1,
        }
        match rsi {
            Some(v) => checksum += v,
            None => n_rsi += 1,
        }
        match ma {
            Some(v) => checksum += v,
            None => n_sma += 1,
        }
        match bb {
            Some((lo, mid, hi)) => checksum += lo + mid + hi,
            None => n_bb += 1,
        }
        match av {
            Some(v) => checksum += v,
            None => n_vol += 1,
        }
    }

    StageOut {
        durations_ns: durations,
        none_counts: vec![
            ("wilder_atr", n_atr),
            ("wilder_rsi", n_rsi),
            ("sma", n_sma),
            ("bollinger_bands", n_bb),
            ("avg_volume", n_vol),
        ],
        checksum: black_box(checksum),
    }
}

/// ② Full-universe causal zigzag swing detection with default [`SwingParams`].
fn stage_swings(u: &Universe) -> StageOut {
    let params = SwingParams::default();
    let mut durations = Vec::with_capacity(SYMBOLS);
    let mut empty = 0u64;
    let mut checksum = 0.0f64;

    for i in 0..SYMBOLS {
        let bars = u.d1(i);
        let volumes = &u.volumes[i];
        let t = Instant::now();
        let swings = detect_swings(bars, &params, Some(volumes)).expect("valid fixture series");
        durations.push(t.elapsed().as_nanos() as u64);
        if swings.is_empty() {
            empty += 1;
        }
        checksum += swings.len() as f64;
    }

    StageOut {
        durations_ns: durations,
        none_counts: vec![("detect_swings_empty", empty)],
        checksum: black_box(checksum),
    }
}

/// ③ `compute_trend_state` over the first [`WARM_SYMBOLS`] symbols.
///
/// `bars_n` selects the history depth: 252 is below `regime::MIN_TREND_BARS`
/// (264) and must yield `Ok(None)` for every symbol — that warmup refusal is
/// itself part of the contract under measurement — while 300 clears the gate and
/// measures the real ADX/Donchian/SMA work.
fn stage_trend(u: &Universe, bars_n: usize) -> StageOut {
    let mut durations = Vec::with_capacity(WARM_SYMBOLS);
    let mut none = 0u64;
    let mut checksum = 0.0f64;

    for series in u.daily.iter().take(WARM_SYMBOLS) {
        let bars = &series[GEN_BARS - bars_n..];
        let t = Instant::now();
        let out = compute_trend_state(bars).expect("valid fixture series");
        durations.push(t.elapsed().as_nanos() as u64);
        match out {
            Some((_, metrics)) => checksum += f64::from(metrics.vote),
            None => none += 1,
        }
    }

    StageOut {
        durations_ns: durations,
        none_counts: vec![("compute_trend_state", none)],
        checksum: black_box(checksum),
    }
}

/// ④ HOT-symbol M1 → H1 resampling over one KR session.
fn stage_resample(u: &Universe) -> StageOut {
    let spec = ResampleSpec {
        source_tf: Timeframe::M1,
        target_tf: Timeframe::H1,
        // The synthetic tape is one KR session; `Extended` admits every state in
        // it, so this stage measures the same aggregation it always did.
        session_policy: SessionPolicy::Extended,
        session: SessionContext {
            hours: None,
            market: MarketId::Kr,
            is_trading_day: true,
            early_close: false,
        },
        session_anchor_offset_ns: KR_OPEN_NS,
        tz_offset_ns: KST_OFFSET_NS,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    };
    let mut durations = Vec::with_capacity(HOT_SYMBOLS);
    let mut empty = 0u64;
    let mut checksum = 0.0f64;

    for bars in &u.hot_m1 {
        let t = Instant::now();
        let out = resample(bars, &spec).expect("valid fixture series and spec");
        durations.push(t.elapsed().as_nanos() as u64);
        if out.bars().is_empty() {
            empty += 1;
        }
        checksum += out.bars().len() as f64;
    }

    StageOut {
        durations_ns: durations,
        none_counts: vec![("resample_empty", empty)],
        checksum: black_box(checksum),
    }
}

// ───────────────────────────────────  main  ──────────────────────────────────

fn main() {
    let gen_wall = Instant::now();
    let (universe, gen_bytes, gen_allocs) = with_alloc(Universe::generate);
    let gen_ms = gen_wall.elapsed().as_secs_f64() * 1_000.0;

    let stages = vec![
        measure(
            "indicators_universe",
            "8,500 x D1 252: ATR14 + RSI14 + SMA20 + BB(20,2.0) + AVGVOL20",
            || stage_indicators(&universe),
        ),
        measure(
            "swings_universe",
            "8,500 x D1 252: detect_swings(SwingParams::default())",
            || stage_swings(&universe),
        ),
        measure(
            "trend_state_warm_252",
            "500 WARM x D1 252: compute_trend_state (below MIN_TREND_BARS=264)",
            || stage_trend(&universe, D1_BARS),
        ),
        measure(
            "trend_state_warm_300",
            "500 WARM x D1 300: compute_trend_state (gate cleared)",
            || stage_trend(&universe, GEN_BARS),
        ),
        measure(
            "resample_hot_m1_h1",
            "50 HOT x M1 390: resample M1 -> H1 (KR session, left-closed, start label)",
            || stage_resample(&universe),
        ),
    ];

    let doc = json!({
        "schema": "stock_data.kernel_bench.v1",
        "source": "plan/impl/IMP-20-KERNEL.md §12",
        "profile": "release",
        "seed": SEED,
        "universe": {
            "symbols": SYMBOLS,
            "generated_bars_per_symbol": GEN_BARS,
            "d1_bars_per_symbol": D1_BARS,
            "warm_symbols": WARM_SYMBOLS,
            "hot_symbols": HOT_SYMBOLS,
            "hot_m1_bars_per_symbol": HOT_M1_BARS,
            "total_bars": SYMBOLS * GEN_BARS + HOT_SYMBOLS * HOT_M1_BARS,
            "price_scale": 0,
            // Reported, not assumed: `Bar` x `total_bars` is what makes peak RSS
            // explainable as resident input rather than kernel working set.
            "bar_size_bytes": size_of::<Bar>(),
        },
        "generation": {
            "wall_ms": gen_ms,
            "alloc_bytes": gen_bytes,
            "alloc_count": gen_allocs,
        },
        "stages": stages.iter().map(StageReport::to_json).collect::<Vec<_>>(),
        "notes": [
            "wall_ms and the percentiles come from a pass with allocation counting OFF",
            "alloc_bytes/alloc_count come from a separate pass whose timings are discarded",
            "alloc_bytes counts requested bytes (churn), not resident peak; peak RSS is measured outside the process",
        ],
    });
    println!("{doc}");

    println!();
    println!(
        "kernel_bench — seed {SEED}, {SYMBOLS} symbols x {GEN_BARS} D1 bars + {HOT_SYMBOLS} x \
         {HOT_M1_BARS} M1 bars"
    );
    println!("generation: {gen_ms:.1} ms, {gen_bytes} alloc bytes / {gen_allocs} allocs");
    println!();
    println!(
        "{:<22} {:>7} {:>11} {:>10} {:>10} {:>10} {:>15} {:>11}",
        "stage", "items", "wall ms", "p50 us", "p95 us", "max us", "alloc bytes", "allocs"
    );
    println!("{}", "-".repeat(104));
    for s in &stages {
        println!(
            "{:<22} {:>7} {:>11.2} {:>10.3} {:>10.3} {:>10.3} {:>15} {:>11}",
            s.id, s.items, s.wall_ms, s.p50_us, s.p95_us, s.max_us, s.alloc_bytes, s.alloc_count
        );
    }
    println!();
    println!("honest-None / empty counts (never downgraded to 0):");
    for s in &stages {
        let detail: Vec<String> = s
            .none_counts
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("  {:<22} {}", s.id, detail.join(" "));
    }
    println!();
    println!("checksums (guard against dead-code elimination):");
    for s in &stages {
        println!("  {:<22} {}", s.id, s.checksum);
    }
}
