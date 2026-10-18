//! Acceptance of the research vertical (`stock-research`,
//! `stock_host::research_run`; `docs/research/2026-10-08-stage1-readiness.md`
//! §4.3, `plan/MEA.md` MEA-15 stage 1): one request, run over the production
//! composition in miniature, then restored into a fresh directory.
//!
//! The world is `tests/grade_starter.rs`'s, moved into a lake and a
//! `shadow_config.v1` so the driver builds it exactly as `stock-runtime
//! --shadow-config` would: the packaged S04, the discovery planner, the
//! daily facts the host derives (ATR, breakout, zones, session activity), 24
//! instruments with 260 daily bars each (the leader `momentum_base`, a
//! 52-week breakout on its last bar), the evening's last three bars as the
//! daily feed, the next morning's prints as a `REPLAY` feed rolled up into
//! `M15`/`M30`/`H1` lanes, the book in the lake's `quotes` dataset, and
//! execd's Shadow venue filling against it (the Realistic arm). No economics
//! is claimed: the fixture's prices are scripted to walk one lot through its
//! lifecycle.
//!
//! The lifecycle cases replay a whole simulated trade day at execd's reconcile
//! interval (5 s) — about an hour in a debug build — and are `#[ignore]`d; the
//! release gate runs them once, in the release profile:
//!
//! ```text
//! cargo test --release -p stock-host --test research_run -- --ignored --test-threads=1
//! ```
//!
//! The `INPUTS_MOVED` refusal needs no trade day and stays in the ordinary
//! suite.

#[path = "support/kr_status.rs"]
mod kr_status;
#[path = "support/world.rs"]
mod world;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::time::Clock as Freshness;
use stock_host::composition::derive::{ATR_14, BREAKOUT, SESSION_ACTIVITY, ZONES};
use stock_host::composition::runner::PinnedBoot;
use stock_host::composition::{
    BootDocument, BootInputs, CalendarInput, KrCalendarInput, session_revision,
};
use stock_host::research_run::{self, Manifest, ResearchRunError, TrialOutcome};
use stock_lake::layout;
use stock_lake::{GenerationManifest, ManifestDraft};
use stock_provider::orchestrator::registry::ProviderRegistry;
use stock_provider::quote::QuoteQualityKind;
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_stream::config::SessionSpec;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter};
use stock_stream::quotes::{QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition};
use stock_stream::vi::{ViWriter, parse_kr_vi, vi_commit_units};
use world::Temp;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;

const S04: &str = "S04_SWING_BREAKOUT";
const BUDGET: usize = 4_096;
/// The day the leader breaks out (a Wednesday).
///
/// In the future on purpose: the runner reads a lake generation as of the
/// instant it was committed, and this lake is committed when the test runs
/// — so the fixture's sessions come after it, as a live collector's would.
/// The `M1` history is the one exception, re-sealed at its own sessions'
/// evenings ([`commit_minutes`]): the RVOL baseline, the X-1 floor and the
/// lane seed read a minute day only when it was committed after its close
/// and by the instant they read as of (`regular_sessions.rs` "As of the
/// open", `lake_intraday.rs`).
const BREAKOUT_DAY: &str = "2030-11-20";
/// The day its starter is taken.
const NEXT_DAY: &str = "2030-11-21";
/// The sessions of `M1` minutes each instrument has before [`NEXT_DAY`]: the
/// RVOL baseline's twenty and some.
const MINUTE_SESSIONS: usize = 25;
/// The evening's daily bars: the last three sessions of each instrument.
const FED: usize = 3;
const MEMBERS: usize = 24;

// ── the market ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct Mkt {
    market: MarketId,
    prefix: &'static str,
    unit: &'static str,
    scale: u8,
    /// KR whole won → this market's raw price.
    mult: i64,
    /// The smallest price step at the leader's price, raw.
    tick: i64,
    account: &'static str,
    /// Opening cash, raw at `scale`.
    opening: i64,
    fee_schedule: &'static str,
}

const KR: Mkt = Mkt {
    market: MarketId::Kr,
    prefix: "kr",
    unit: "KRW",
    scale: 0,
    mult: 1,
    tick: 10,
    account: "KR-RESEARCH-1",
    opening: 20_000_000,
    fee_schedule: "KR-CASH-2026-01",
};

const US: Mkt = Mkt {
    market: MarketId::Us,
    prefix: "us",
    unit: "USD",
    scale: 4,
    mult: 100,
    tick: 100,
    account: "US-RESEARCH-1",
    opening: 150_000_000,
    fee_schedule: "US-CASH-2026-04",
};

impl Mkt {
    fn instrument(&self, index: usize) -> String {
        match self.market {
            MarketId::Kr => format!("KRX:{:06}", 100 + index),
            MarketId::Us => format!("T{index:03}"),
        }
    }

    fn symbol(&self, index: usize) -> String {
        match self.market {
            MarketId::Kr => format!("{:06}", 100 + index),
            MarketId::Us => format!("T{index:03}"),
        }
    }

    fn leader(&self) -> String {
        self.instrument(0)
    }

    fn route(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// Every weekday of 2024–2031 (the KR table the boot document states).
fn kr_open_days() -> std::collections::BTreeSet<NaiveDate> {
    use chrono::Datelike;
    let mut open = std::collections::BTreeSet::new();
    let mut cursor = date("2024-01-01");
    while cursor <= date("2031-12-31") {
        if cursor.weekday().num_days_from_monday() < 5 {
            open.insert(cursor);
        }
        cursor = cursor.succ_opt().expect("next day");
    }
    open
}

/// Route, capability, provider, freshness (session time).
fn routes(m: Mkt) -> Vec<(String, &'static str, &'static str, i64)> {
    vec![
        (m.route("s1"), "OHLCV.S1", "KIS_WS", 300 * NS),
        (m.route("m15"), "OHLCV.M15", "KIS_WS", 1_350 * NS),
        (m.route("m30"), "OHLCV.M30", "KIS_WS", 2_700 * NS),
        (m.route("h1"), "OHLCV.H1", "KIS_WS", 5_400 * NS),
        (m.route("d1"), "OHLCV.D1", "LAKE_D1", 35_100 * NS),
        (m.route("w1"), "OHLCV.W1", "LAKE_D1", 175_500 * NS),
        (m.route("zones"), ZONES, "LAKE_D1", 5_400 * NS),
        (m.route("activity"), SESSION_ACTIVITY, "KIS_WS", 1_350 * NS),
        (m.route("atr"), ATR_14, "LAKE_D1", 35_100 * NS),
        (m.route("breakout"), BREAKOUT, "LAKE_D1", 35_100 * NS),
    ]
}

fn document(m: Mkt) -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": m.unit,
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 4, "daily_quota": 1_000_000,
        "monthly_quota": 30_000_000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let table = routes(m);
    let routes: Vec<_> = table
        .iter()
        .map(|(id, _, primary, _)| route(id, primary))
        .collect();
    let mut budgets = serde_json::Map::new();
    budgets.insert("KIS_WS".into(), budget.clone());
    budgets.insert("LAKE_D1".into(), budget);
    let mut rows = serde_json::Map::new();
    rows.insert(
        "KIS_WS".into(),
        json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true}),
    );
    rows.insert(
        "LAKE_D1".into(),
        json!({"auth": "ANONYMOUS", "hysteresis_n": 2, "requires_resync": false}),
    );
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-research-run-v1".into(),
            start: date("2024-01-01"),
            end: date("2031-12-31"),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-research-run-v1".into(),
        us: None,
    };
    let bindings = table
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: route.clone(),
            capability: (*capability).into(),
            market: m.market,
            freshness_ns: *freshness_ns,
            freshness_clock: Freshness::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("fixed"),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: stock_domain::exec_mode::ExecutionMode::Shadow,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .expect("registry")
                .config_hash()
                .expect("hash"),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).expect("profile")),
            calendar_hash: digest(&serde_json::to_vec(&calendar).expect("calendar")),
            session_revision: session_revision(),
            bindings,
            common_required: Vec::new(),
            queue_capacity: BUDGET,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

fn pinned_boot(m: Mkt) -> PinnedBoot {
    let bytes = serde_json::to_vec(&document(m)).expect("boot bytes");
    PinnedBoot {
        sha256: digest(&bytes),
        bytes,
    }
}

fn calendar(m: Mkt) -> std::sync::Arc<dyn MarketCalendar + Send + Sync> {
    let pinned = pinned_boot(m);
    BootInputs::load(&pinned.bytes, &pinned.sha256)
        .expect("boot")
        .calendar_handle(m.market)
}

/// `(regular open, session completion)` of `day`.
fn session(m: Mkt, day: NaiveDate) -> (i64, i64) {
    let interval = session_interval(Timeframe::D1, calendar(m).as_ref(), day)
        .expect("a known day")
        .expect("a session");
    (interval.start_ns, interval.end_ns)
}

/// The local wall-clock instant `h:m` of `day` in `m`'s market.
fn local(m: Mkt, day: NaiveDate, h: u32, minute: u32) -> i64 {
    let (open, _) = session(m, day);
    let opened = local_datetime(open, market_tz(m.market));
    let delta = (i64::from(h) * 60 + i64::from(minute))
        - (i64::from(chrono::Timelike::hour(&opened)) * 60
            + i64::from(chrono::Timelike::minute(&opened)));
    open + delta * MINUTE
}

fn rfc3339(m: Mkt, unix_ns: i64) -> String {
    local_datetime(unix_ns, market_tz(m.market)).to_rfc3339()
}

// ── the bars ────────────────────────────────────────────────────────────────

/// `[open, high, low, close, volume]`, KR whole won.
type Row = [i64; 5];

fn bar_row(open: i64, close: i64, wick: i64, volume: i64) -> Row {
    [
        open,
        open.max(close) + wick,
        open.min(close) - wick,
        close,
        volume,
    ]
}

/// `gen_breakout_parity.py` `momentum_base` with fifty times its volume
/// (`tests/grade_starter.rs`): a 52-week breakout on its last bar.
fn leader_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = 7_000_i64;
    for i in 0..229_i64 {
        let mut close = 7_000 + (i * 2_300) / 228;
        close -= close % 10;
        rows.push(bar_row(prev, close, 30, 5_000_000 + (i % 5) * 100_000));
        prev = close;
    }
    rows[150][1] = 10_000;
    let base = [9_760, 9_800, 9_840, 9_820, 9_780, 9_800];
    for k in 0..30_i64 {
        let close = base[(k % 6) as usize];
        rows.push(bar_row(
            prev,
            close,
            20,
            5_000_000 + ((229 + k) % 5) * 100_000,
        ));
        prev = close;
    }
    rows.push([9_800, 9_960, 9_790, 9_950, 15_000_000]);
    assert_eq!(rows.len(), 260);
    rows
}

/// Another instrument: a steady drift from 10,000.
fn member_rows(index: usize) -> Vec<Row> {
    let drift = (index as i64 % 9) - 6;
    let mut rows = Vec::new();
    let mut prev = 10_000_i64;
    for i in 0..260_i64 {
        let wobble = [0, 20, -10, 30, -20, 10][(i % 6) as usize];
        let close = 10_000 + drift * i * 3 + wobble;
        rows.push(bar_row(prev, close, 25, 1_000_000 + (i % 7) * 10_000));
        prev = close;
    }
    rows
}

/// Instrument `index`'s daily rows: a leader's breakout, or a member's drift.
fn rows_of(index: usize, leaders: &[usize]) -> Vec<Row> {
    if leaders.contains(&index) {
        leader_rows()
    } else {
        member_rows(index)
    }
}

/// The 260 sessions ending on the breakout day: `(day, open, completion)`.
fn days(m: Mkt) -> Vec<(NaiveDate, i64, i64)> {
    let calendar = calendar(m);
    let mut out = Vec::new();
    let mut cursor = date(BREAKOUT_DAY);
    while out.len() < 260 {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), cursor).expect("a known day")
        {
            out.push((cursor, interval.start_ns, interval.end_ns));
        }
        cursor = cursor.pred_opt().expect("a day before");
    }
    out.reverse();
    out
}

fn d1_partition(m: Mkt, day: NaiveDate) -> String {
    use chrono::Datelike;
    format!(
        "market={}/tf=D1/period={:04}-{:02}",
        m.market.code(),
        day.year(),
        day.month()
    )
}

/// One lake bar row of `m` at `ts`, received at `received`.
fn lake_row(m: Mkt, instrument: &str, ts: i64, row: Row, received: i64, source: &str) -> BarRow {
    let [open, high, low, close, volume] = row;
    BarRow {
        instrument_id: instrument.to_string(),
        market: m.market.code().to_string(),
        ts_ns: ts,
        open: open * m.mult,
        high: high * m.mult,
        low: low * m.mult,
        close: close * m.mult,
        price_scale: m.scale,
        volume,
        turnover: Some(close * m.mult * volume),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: source.to_string(),
        revision: 0,
        ingested_at_ns: Some(received),
    }
}

/// Every instrument's daily rows by month partition: labelled at the regular
/// open, received 35 minutes after the session — but the last [`FED`]
/// sessions, received at 08:00 of the next day: the daily feed's, delivered
/// to a runner booted half an hour later.
fn daily_partitions(m: Mkt, leaders: &[usize]) -> BTreeMap<String, Vec<BarRow>> {
    let days = days(m);
    let evening = local(m, date(NEXT_DAY), 8, 0);
    let mut months: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for index in 0..MEMBERS {
        let rows = rows_of(index, leaders);
        for (at, ((day, open_ns, end_ns), row)) in days.iter().zip(rows).enumerate() {
            let received = if at >= days.len() - FED {
                evening
            } else {
                end_ns + 35 * MINUTE
            };
            months
                .entry(d1_partition(m, *day))
                .or_default()
                .push(lake_row(
                    m,
                    &m.instrument(index),
                    *open_ns,
                    row,
                    received,
                    "krx_openapi",
                ));
        }
    }
    for rows in months.values_mut() {
        rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
    }
    months
}

/// The leader's prints of the next day, one a minute (whole won), and the book
/// the venue reads at each: the first hour of `tests/grade_starter.rs` —
/// opening at 9,950, the quarter hours at 9,990, the hour closing at 10,010
/// above the 52-week high (Family F02) — then under the trigger inside the
/// breakout band at 9,960, where the starter is taken; then `after` (minute
/// offset from the open, price) for the rest of the session.
fn prints(after: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out = vec![(0, 9_950)];
    for minute in 1..59 {
        out.push((minute, 9_990));
    }
    out.push((59, 10_010));
    for minute in 60..75 {
        out.push((minute, 9_960));
    }
    out.extend_from_slice(after);
    out.sort_unstable();
    out
}

/// Every instrument's regular-session minutes of the last [`MINUTE_SESSIONS`]
/// sessions up to the breakout day, by `market=<M>/tf=M1/date=…` partition:
/// each day's daily bar spread evenly over its 390 minutes at its close — the
/// same-source baseline of the RVOL pace and the X-1 floor.
fn minute_partitions(m: Mkt, leaders: &[usize]) -> BTreeMap<String, Vec<BarRow>> {
    let days = days(m);
    let first = days.len() - MINUTE_SESSIONS;
    let mut out: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for index in 0..MEMBERS {
        let rows = rows_of(index, leaders);
        for ((day, open_ns, _), [_, _, _, close, volume]) in days.iter().zip(rows).skip(first) {
            let partition = format!("market={}/tf=M1/date={day}", m.market.code());
            let per_minute = volume / 390;
            let minutes = out.entry(partition).or_default();
            for minute in 0..390 {
                let ts = open_ns + minute * MINUTE;
                minutes.push(lake_row(
                    m,
                    &m.instrument(index),
                    ts,
                    [close, close + 10, close - 10, close, per_minute],
                    ts + MINUTE,
                    "kis_domestic_minute_history",
                ));
            }
        }
    }
    for rows in out.values_mut() {
        rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
    }
    out
}

/// Commits [`minute_partitions`], each day's manifest sealed again at 18:00
/// of that day — after its close, as the minute ingest commits a day
/// (`tests/lake_intraday.rs` dates its fixture generations the same way).
fn commit_minutes(m: Mkt, lake: &Path, leaders: &[usize]) {
    let mut writer = LakeWriter::for_dataset(
        lake.to_path_buf(),
        "research-run-minutes",
        BARS_DATASET,
        Timeframe::M1,
    );
    for (partition, rows) in minute_partitions(m, leaders) {
        let day = date(partition.rsplit_once("date=").expect("a dated partition").1);
        let manifest = writer
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("an M1 day");
        let sealed = GenerationManifest::seal(ManifestDraft {
            dataset: manifest.dataset().to_string(),
            partition: manifest.partition().to_string(),
            generation: manifest.generation(),
            schema_version: manifest.schema_version().to_string(),
            files: manifest.files().to_vec(),
            committed_at_ns: local(m, day, 18, 0),
            source_revisions: manifest.source_revisions().to_vec(),
            writer_id: manifest.writer_id().to_string(),
        })
        .expect("sealed");
        let dir = layout::partition_dir(lake, BARS_DATASET, &partition).expect("partition");
        std::fs::write(
            layout::manifest_path(&dir, manifest.generation()),
            sealed.to_json_bytes().expect("manifest bytes"),
        )
        .expect("manifest dated");
    }
}

/// The KR VI poll of each leader every ten seconds of the next day's
/// session, answering `N` (no VI) — the §5-1 X-3 gate's observation,
/// committed as the collector does.
fn commit_vi(m: Mkt, lake: &Path, leaders: &[usize]) {
    if m.market != MarketId::Kr {
        return;
    }
    let (open, close) = session(m, date(NEXT_DAY));
    let mut rows = Vec::new();
    for leader in leaders {
        let mut at = open - 10 * MINUTE;
        while at <= close {
            let body =
                json!({"rt_cd": "0", "output": {"vi_cls_code": "N", "ovtm_vi_cls_code": "N"}});
            rows.push(parse_kr_vi(&body, &m.instrument(*leader), at).expect("an answer"));
            at += 10 * NS;
        }
    }
    let spec = SessionSpec::resolve(MarketId::Kr, NEXT_DAY, true, false).expect("session");
    let mut writer = ViWriter::new(lake, "research-run-vi");
    for unit in vi_commit_units(rows, &spec, INTRADAY_DEFAULT_BUCKETS).expect("units") {
        writer.commit(&unit).expect("committed");
    }
}

/// `instrument`'s S1 partition of the next day, as the venue buckets it.
fn s1_partition(m: Mkt, instrument: &str) -> String {
    quotes_partition(m.market, NEXT_DAY, instrument, INTRADAY_DEFAULT_BUCKETS)
        .expect("the instrument's bucket")
}

// ── the world ───────────────────────────────────────────────────────────────

struct World {
    dir: Temp,
    lake: PathBuf,
    config: PathBuf,
    config_sha256: String,
}

/// What a world varies: which instruments break out (each traded the next
/// day on the same tape), the account's opening cash (the market's own when
/// `None`), the tape after the first 75 minutes, and the shares at the ask
/// through the starter's minutes.
struct Setup<'a> {
    leaders: &'a [usize],
    opening: Option<i64>,
    after: &'a [(i64, i64)],
    ask_size: i64,
}

/// Commits the lake and writes the deployment of `m`, the leader alone.
fn world(m: Mkt, after: &[(i64, i64)], ask_size: i64) -> World {
    world_with(
        m,
        &Setup {
            leaders: &[0],
            opening: None,
            after,
            ask_size,
        },
    )
}

/// Commits the lake and writes the deployment of `m` under `setup`: the daily
/// months, the `M1` history, each leader's prints of the breakout day and the
/// next, its book at every ten seconds — `ask_size` shares at the ask through
/// the starter's minutes, then deep — and its VI poll.
fn world_with(m: Mkt, setup: &Setup<'_>) -> World {
    let leaders = setup.leaders;
    let dir = Temp::new();
    let lake = dir.0.join("lake");
    std::fs::create_dir_all(&lake).expect("lake");
    let mut writer = LakeWriter::new(lake.clone(), "research-run");
    for (partition, rows) in daily_partitions(m, leaders) {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("a D1 month");
    }
    commit_minutes(m, &lake, leaders);
    let (open, close) = session(m, date(NEXT_DAY));
    let tape = prints(setup.after);
    let mut next_day: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    let mut books: BTreeMap<String, Vec<QuoteRow>> = BTreeMap::new();
    for leader in leaders {
        let instrument = m.instrument(*leader);
        next_day
            .entry(s1_partition(m, &instrument))
            .or_default()
            .extend(tape.iter().map(|(minute, price)| {
                let ts = open + minute * MINUTE;
                lake_row(
                    m,
                    &instrument,
                    ts,
                    [*price, *price + 10, *price - 10, *price, 60_000],
                    ts + NS,
                    "kis-ws",
                )
            }));
        // The book: every ten seconds of the session, one tick wide below the
        // last print — thin at the ask through the starter's minutes.
        let book = books.entry(s1_partition(m, &instrument)).or_default();
        let mut at = open;
        while at < close {
            let minute = (at - open) / MINUTE;
            let price = tape
                .iter()
                .rev()
                .find(|(m0, _)| *m0 <= minute)
                .map_or(tape[0].1, |(_, p)| *p);
            let ask = price * m.mult;
            let size = if (0..2).contains(&minute) || (60..62).contains(&minute) {
                setup.ask_size
            } else {
                100_000
            };
            book.push(QuoteRow {
                instrument_id: instrument.clone(),
                market: m.market.code().to_string(),
                venue: if m.market == MarketId::Kr {
                    "KRX".into()
                } else {
                    "NASD".into()
                },
                ts_ns: at,
                occurred_at_ns: at,
                bid_price: Some(ask - m.tick),
                bid_size: Some(100_000),
                ask_price: Some(ask),
                ask_size: Some(size),
                price_scale: Some(m.scale),
                quality: QuoteQualityKind::Normal,
                pit_available_at_ns: at + 50_000_000,
                ingested_at_ns: at + 50_000_000,
                source_id: "kis-ws".to_string(),
                revision: 0,
                bid_depth: None,
                ask_depth: None,
                ladder: None,
            });
            at += 10 * NS;
        }
    }
    let mut feeds = Vec::new();
    {
        let what = "the prints";
        for (partition, rows) in next_day.iter_mut() {
            rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
            writer
                .commit(&CommitUnit {
                    partition: partition.clone(),
                    rows: std::mem::take(rows),
                    source_revisions: Vec::new(),
                })
                .expect(what);
            feeds.push(json!({"kind": "REPLAY", "partition": partition,
                              "route": m.route("s1"), "provider": "KIS_WS", "ingest": "ROW"}));
        }
    }
    let mut quotes = QuoteWriter::new(lake.clone(), "research-run");
    for (partition, mut rows) in books {
        rows.sort_by(|a, b| (&a.instrument_id, a.ts_ns).cmp(&(&b.instrument_id, b.ts_ns)));
        quotes
            .commit(&QuoteCommitUnit {
                partition,
                rows,
                source_revisions: vec!["kis-ws:fixture".to_string()],
            })
            .expect("the book");
    }
    commit_vi(m, &lake, leaders);

    // KR: the symbol master, the board caps and a clear designation (the §2
    // universe gate and A16), the analysis lake (the grade's references) and
    // the empty DART list (A11).
    let tickers: Vec<String> = (0..MEMBERS).map(|index| m.instrument(index)).collect();
    let tickers: Vec<&str> = tickers.iter().map(String::as_str).collect();
    let features = if m.market == MarketId::Kr {
        let (_, features) = kr_status::kr_universe(
            &lake,
            &tickers,
            date("2030-11-13"),
            &[date(BREAKOUT_DAY), date(NEXT_DAY)],
        );
        Some(features)
    } else {
        None
    };
    let analysis = analysis_lake(m, &dir.0);
    let acc = acc_inputs(m, &dir.0.join("acc_inputs"));

    let boot_bytes = serde_json::to_vec(&document(m)).expect("boot bytes");
    let boot = dir.0.join("boot.json");
    std::fs::write(&boot, &boot_bytes).expect("boot written");
    let instruments: Vec<Value> = (0..MEMBERS)
        .map(|index| {
            let mut entry = json!({
                "instrument_id": m.instrument(index),
                "venue_symbol": {"market": m.market.code(), "symbol": m.symbol(index),
                                 "valid_from_ns": 0, "valid_to_ns": null}
            });
            if m.market == MarketId::Us {
                entry["exchange"] = json!("NASD");
            }
            entry
        })
        .collect();
    let first_day = days(m)[0].0;
    let mut derivations = json!({
        "weekly_from_daily": true,
        "facts": [ATR_14, BREAKOUT, ZONES, SESSION_ACTIVITY],
        "tape_from_ns": open - HOUR,
        "analysis_lake": analysis,
    });
    if let Some(features) = features {
        derivations["features_lake"] = json!(features);
    }
    if let Some(acc) = acc {
        derivations["acc_inputs"] = json!(acc);
    }
    let document = json!({
        "schema": "shadow_config.v1",
        "boot": {"path": boot, "sha256": digest(&boot_bytes)},
        "lake_root": lake,
        "quote_max_age_ns": 30 * NS,
        "accounts": [{
            "market": m.market.code(), "account_id": m.account,
            "opening_cash": {"raw": setup.opening.unwrap_or(m.opening), "scale": m.scale},
            "fee_schedule": m.fee_schedule
        }],
        "instruments": instruments,
        "runner": {
            "feeds": feeds,
            "daily_feeds": [{"market": m.market.code(), "route": m.route("d1"),
                             "provider": "LAKE_D1", "ingest": "ROW"}],
            "history": [],
            "daily_history": {"market": m.market.code(), "route": m.route("d1"),
                              "provider": "LAKE_D1", "ingest": "ROW",
                              "from": first_day.to_string()},
            "bar_lanes": {"timeframes": ["M15", "M30", "H1"], "session_policy": "REGULAR_ONLY"},
            "derivations": derivations,
            "trial": {"universe_snapshot": "universe-research-run",
                      "corporate_action_revision": "ca-research-run",
                      "preregistered_change_axis": "NONE"},
            "quotes": {"source": "LAKE", "lake_root": lake,
                       "buckets": INTRADAY_DEFAULT_BUCKETS}
        },
        "venue": {
            "market": m.market.code(), "lot_size": 1,
            "decision_latency_ns": 0, "submit_latency_ns": 0,
            "stress": {"spread_mult_ppm": 2_000_000, "liquidity_div_ppm": 2_000_000,
                       "latency_mult_ppm": 2_000_000, "adverse_move_ppm": 1_000},
            "routing": {"cano": "SHADOW-BOOK", "account_product_code": "01"},
            "s1_buckets": INTRADAY_DEFAULT_BUCKETS
        }
    });
    let bytes = serde_json::to_vec_pretty(&document).expect("config bytes");
    let config = dir.0.join("shadow_config.json");
    std::fs::write(&config, &bytes).expect("config written");
    World {
        lake,
        config,
        config_sha256: digest(&bytes),
        dir,
    }
}

/// The sector of member `index`: four sectors of six.
fn sector_of(index: usize) -> &'static str {
    ["Tech", "Bank", "Bio", "Auto"][index % 4]
}

/// The analysis lake below `dir`: the breakout day's reference rows of every
/// member (`tests/grade_starter.rs`).
fn analysis_lake(m: Mkt, dir: &Path) -> PathBuf {
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};
    let root = dir.join("analysis");
    let (_, end) = session(m, date(BREAKOUT_DAY));
    let staged = end + 2 * HOUR;
    let as_of = i32::try_from(
        (date(BREAKOUT_DAY) - NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")).num_days(),
    )
    .expect("days");
    let row = |instrument: String, source: &str, sector: Option<&str>, cap: Option<f64>| {
        let mut texts = vec![None; REFERENCE_TEXT_COLUMNS.len()];
        let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
        let at =
            |columns: &[&str], name: &str| columns.iter().position(|c| *c == name).expect("column");
        texts[at(&REFERENCE_TEXT_COLUMNS, "sector")] = sector.map(str::to_owned);
        numbers[at(&REFERENCE_NUMBER_COLUMNS, "market_cap")] = cap;
        ReferenceRow {
            instrument_id: instrument,
            market: m.market.code().to_owned(),
            as_of_date: as_of,
            source_id: source.to_owned(),
            source_revision: format!("{source}:{BREAKOUT_DAY}:research-run"),
            texts,
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(staged),
            ingested_at_ns: staged,
            quality: "HEALTHY".to_owned(),
            revision: 0,
        }
    };
    let mut rows = Vec::new();
    for index in 0..MEMBERS {
        let id = m.instrument(index);
        let cap = 3e11 + index as f64 * 1e10;
        match m.market {
            MarketId::Kr => {
                rows.push(row(
                    id.clone(),
                    "kis_sector_master",
                    Some(sector_of(index)),
                    None,
                ));
                rows.push(row(id.clone(), "kis_value_master", None, Some(cap)));
                rows.push(row(id, "krx_openapi_daily", None, Some(cap)));
            }
            MarketId::Us => {
                use stock_host::composition::derive_reference::{US_CAP_SOURCE, US_SECTOR_SOURCE};
                // The US sector and cap sources (T4.12): one row when they are one source, else
                // one each.
                if US_SECTOR_SOURCE == US_CAP_SOURCE {
                    rows.push(row(
                        id,
                        US_SECTOR_SOURCE.id(),
                        Some(sector_of(index)),
                        Some(cap),
                    ));
                } else {
                    rows.push(row(
                        id.clone(),
                        US_SECTOR_SOURCE.id(),
                        Some(sector_of(index)),
                        None,
                    ));
                    rows.push(row(id, US_CAP_SOURCE.id(), None, Some(cap)));
                }
            }
        }
    }
    stock_analysis::ingest::ingest_reference(&root, m.market.code(), &rows)
        .expect("the reference rows are committed");
    root
}

/// The KR `acc_inputs.v1` snapshot of the breakout day: the DART list of every
/// instrument, complete and empty.
fn acc_inputs(m: Mkt, dir: &Path) -> Option<PathBuf> {
    if m.market != MarketId::Kr {
        return None;
    }
    let (_, end) = session(m, date(BREAKOUT_DAY));
    let produced = end + 4 * HOUR;
    let feed = json!({
        "status": "PRESENT", "quality": "HEALTHY",
        "complete_from": "2030-06-01", "complete_through": BREAKOUT_DAY,
        "records": [],
    });
    let mut instruments = serde_json::Map::new();
    for index in 0..MEMBERS {
        instruments.insert(m.instrument(index), json!({ "disclosures": feed.clone() }));
    }
    let snapshot = json!({
        "schema": "acc_inputs.v1", "market": "KR", "as_of_date": BREAKOUT_DAY,
        "as_of_ns": end, "produced_at_ns": produced,
        "producer": {"job": "research-run", "version": "1"}, "sources": [],
        "instruments": instruments,
    });
    let folder = dir.join("KR");
    std::fs::create_dir_all(&folder).expect("acc_inputs folder");
    std::fs::write(
        folder.join(format!("{BREAKOUT_DAY}.{produced}.acc_inputs.v1.json")),
        serde_json::to_vec(&snapshot).expect("snapshot bytes"),
    )
    .expect("the snapshot is written");
    Some(dir.to_path_buf())
}

// ── the request ─────────────────────────────────────────────────────────────

fn package(version: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../strategies/packages/{S04}/{version}/strategy.toml"
    ))
}

/// The request of `m` over `world` under S04 `version`: from 08:30 of the
/// trade day — the evening's daily bars already received, the lanes seeded
/// from the `M1` history — to its 15:40 (KR) / 16:10 (US), stepping five
/// seconds: execd's reconcile interval, the coarsest step the driver takes.
fn request(m: Mkt, world: &World, version: &str) -> PathBuf {
    let until = match m.market {
        MarketId::Kr => local(m, date(NEXT_DAY), 15, 40),
        MarketId::Us => local(m, date(NEXT_DAY), 16, 10),
    };
    request_until(m, world, version, until)
}

/// [`request`] ending at `until` instead of after the session.
fn request_until(m: Mkt, world: &World, version: &str, until: i64) -> PathBuf {
    let from = local(m, date(NEXT_DAY), 8, 30);
    let request = json!({
        "schema": research_run::REQUEST_SCHEMA,
        "shadow_config": {"path": world.config, "sha256": world.config_sha256},
        "release_bundle_id": "release-research-run",
        "packages": {"sources": [package(version)], "members": [format!("{S04}@{version}")]},
        "decision_inputs": null,
        "window": {"from": rfc3339(m, from), "until": rfc3339(m, until)},
        "step_ms": 5_000,
        "trials": [{
            "account_id": m.account, "strategy_id": S04,
            "trial_id": format!("research-run:{}:{version}", m.prefix),
            "hypothesis_id": "S04 swing breakout, one lot's lifecycle",
            "parent_strategy_version": null, "variants_tested": 1
        }]
    });
    let path = world.dir.0.join("request.json");
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&request).expect("request bytes"),
    )
    .expect("request written");
    path
}

// ── reading the outcome ─────────────────────────────────────────────────────

fn rows(db: &Path, sql: &str) -> Vec<String> {
    let conn = Connection::open(db).expect("db");
    let mut stmt = conn.prepare(sql).expect(sql);
    stmt.query_map([], |row| row.get::<_, String>(0))
        .expect(sql)
        .collect::<Result<_, _>>()
        .expect(sql)
}

/// What the run left, for a failing assertion's message.
fn explain(out: &Path) -> String {
    let runtime = out.join("state/runtime.sqlite");
    let execution = out.join("state/execution.sqlite");
    let manifest = std::fs::read_to_string(out.join("manifest.json")).unwrap_or_default();
    let ticks = std::fs::read_to_string(out.join("ticks.jsonl")).unwrap_or_default();
    let ticks: Vec<&str> = ticks.lines().collect();
    let ticks = ticks[ticks.len().saturating_sub(30)..].join("\n");
    format!(
        "manifest {manifest}\nticks (last 30)\n{ticks}\ncandidates {:?}\nno-trade {:?}\nno-trade records {:?}\nintents {:?}\norders {:?}\nfills {:?}\nattempts {:?}",
        rows(
            &runtime,
            "SELECT instrument_id || ' ' || state || '/' || coalesce(entry_state,'-') || '/' || coalesce(terminal_reason,'-') FROM candidate_record"
        ),
        rows(
            &runtime,
            "SELECT reason || ' x' || count(*) FROM no_trade_reason GROUP BY reason"
        ),
        rows(
            &runtime,
            "SELECT decided_at_ns || ' ' || substr(record_json, 1, 3000) FROM no_trade_record \
             ORDER BY decided_at_ns DESC LIMIT 3"
        ),
        rows(
            &execution,
            "SELECT intent_id FROM execution_intents ORDER BY intent_id"
        ),
        rows(
            &execution,
            "SELECT state || ' x' || count(*) FROM orders GROUP BY state"
        ),
        rows(
            &execution,
            "SELECT side || ' ' || qty_raw || ' @' || price_raw FROM fills ORDER BY rowid"
        ),
        rows(
            &runtime,
            "SELECT attempt_id || ' ' || seq || ' ' || status || ' ' || coalesce(reason,'') FROM research_attempt"
        ),
    )
}

// ── the lifecycle ───────────────────────────────────────────────────────────

/// `m`'s one-lot day under S04 `version`, `after` the starter's minutes:
/// run, then restored into a fresh directory.
fn lifecycle(m: Mkt, version: &str, after: &[(i64, i64)]) -> (World, Manifest, PathBuf) {
    let world = world(m, after, 5);
    let request = request(m, &world, version);
    let out = world.dir.0.join("out");
    let manifest = research_run::run(&request, &out)
        .unwrap_or_else(|error| panic!("the run: {error}\n{}", explain(&out)));
    (world, manifest, out)
}

/// After the starter: an hour at 9,960, then a fall through every stop.
fn falling_after() -> Vec<(i64, i64)> {
    let mut after: Vec<(i64, i64)> = (75..120).map(|minute| (minute, 9_960)).collect();
    after.extend((120..390).map(|minute| (minute, 9_000)));
    after
}

/// `m`'s plumbing lifecycle (S04 1.1.0): the leader's breakout is
/// discovered, its starter is taken on a thin book (a partial fill), the
/// price falls through the stop and the lot is closed by the protective
/// exit; the run seals flat at the window's end, the trial it preregistered
/// before the run is the one the seal recorded, its capsule is written and
/// recorded, and the restore into a fresh directory reproduces the causal
/// and accounting hashes.
fn plumbing_lifecycle(m: Mkt) {
    let (_world, manifest, out) = lifecycle(m, "1.1.0", &falling_after());
    let detail = explain(&out);
    eprintln!("{detail}");
    let [trial] = manifest.trials.as_slice() else {
        panic!("one trial: {detail}")
    };
    assert_eq!(trial.status, "SUCCEEDED", "{detail}");
    let fills = rows(
        &out.join("state/execution.sqlite"),
        "SELECT side FROM fills ORDER BY rowid",
    );
    assert!(
        fills.iter().filter(|side| side.contains("BUY")).count() >= 2
            && fills.iter().any(|side| side.contains("SELL")),
        "the starter filled in parts on the thin book, and an exit fill: {detail}"
    );
    assert!(
        out.join(trial.capsule.as_deref().expect("a capsule"))
            .is_file()
    );
    let fresh = out.with_file_name("fresh");
    let report = research_run::restore(&out, &fresh)
        .unwrap_or_else(|error| panic!("the restore: {error}\n{}", explain(&fresh)));
    assert_eq!(report.reproduced, vec![trial.trial_spec_hash.clone()]);
}

/// The research vertical's acceptance on the KR plumbing package.
#[test]
#[ignore = "a simulated trade day at execd's 5 s step: the release gate runs it (module doc)"]
fn a_kr_lot_runs_end_to_end_and_restores_to_the_same_hashes() {
    plumbing_lifecycle(KR);
}

/// The same on a US account: its own calendar, money scale and fee
/// schedule, no VI gate.
#[test]
#[ignore = "a simulated trade day at execd's 5 s step: the release gate runs it (module doc)"]
fn a_us_lot_runs_end_to_end_and_restores_to_the_same_hashes() {
    plumbing_lifecycle(US);
}

/// `(side, qty, price, fee)` raw of every fill of the run, in order.
fn fills_of(out: &Path) -> Vec<(String, i64, i64, i64)> {
    rows(
        &out.join("state/execution.sqlite"),
        "SELECT side || ' ' || qty_raw || ' ' || price_raw || ' ' || fee_raw FROM fills ORDER BY rowid",
    )
    .iter()
    .map(|line| {
        let mut fields = line.split(' ');
        let side = fields.next().expect("a side").to_owned();
        let mut number = || -> i64 { fields.next().expect("a field").parse().expect("a number") };
        (side, number(), number(), number())
    })
    .collect()
}

/// The run of `leaders` breaking out together under one KR account (S04
/// 1.1.0, the falling tape), its manifest's one trial `SUCCEEDED`: the world
/// (kept alive), the output directory, the trial and the explanation.
fn leaders_run(leaders: &[usize]) -> (World, PathBuf, TrialOutcome, String) {
    let m = KR;
    let after = falling_after();
    let world = world_with(
        m,
        &Setup {
            leaders,
            opening: None,
            after: &after,
            ask_size: 100_000,
        },
    );
    let request = request(m, &world, "1.1.0");
    let out = world.dir.0.join("out");
    let manifest = research_run::run(&request, &out)
        .unwrap_or_else(|error| panic!("the run: {error}\n{}", explain(&out)));
    let detail = explain(&out);
    eprintln!("{detail}");
    let [trial] = manifest.trials.as_slice() else {
        panic!("one trial: {detail}")
    };
    assert_eq!(trial.status, "SUCCEEDED", "{detail}");
    let trial = trial.clone();
    (world, out, trial, detail)
}

/// Each leader is discovered and its outcome is on record: an intent, or the
/// no-trade / refusal that stopped it.
fn assert_outcomes_on_record(out: &Path, leaders: &[usize], detail: &str) {
    let runtime = out.join("state/runtime.sqlite");
    let ticks = std::fs::read_to_string(out.join("ticks.jsonl")).unwrap_or_default();
    for leader in leaders.iter().map(|index| KR.instrument(*index)) {
        let candidates = rows(
            &runtime,
            &format!("SELECT candidate_id FROM candidate_record WHERE instrument_id = '{leader}'"),
        );
        assert!(!candidates.is_empty(), "{leader} is discovered: {detail}");
        let intents = rows(
            &out.join("state/execution.sqlite"),
            &format!("SELECT intent_id FROM execution_intents WHERE intent_id LIKE '%{leader}%'"),
        );
        let refused = rows(
            &runtime,
            &format!(
                "SELECT candidate_id FROM no_trade_record WHERE candidate_id LIKE '{leader}:%'"
            ),
        );
        assert!(
            !intents.is_empty() || !refused.is_empty() || ticks.contains(leader.as_str()),
            "{leader}'s outcome is on record: {detail}"
        );
    }
}

/// The books balance across every lot of the run: once the lots are closed
/// nothing stays reserved or deployed, the capital ledger's accrued fees are
/// the fill ledger's, and its cash is the opening less every buy plus every
/// sell less those fees (runtime capital against execd's fills).
fn assert_books_balance(out: &Path, detail: &str) {
    let accounts = rows(
        &out.join("state/runtime.sqlite"),
        "SELECT cash_raw || ' ' || reserved_raw || ' ' || deployed_raw || ' ' || accrued_fee_raw \
         || ' ' || opening_raw FROM execution_accounts",
    );
    let [account] = accounts.as_slice() else {
        panic!("one account: {accounts:?}")
    };
    let values: Vec<i64> = account
        .split(' ')
        .map(|value| value.parse().expect("a number"))
        .collect();
    let (cash, reserved, deployed, accrued, opening) =
        (values[0], values[1], values[2], values[3], values[4]);
    let fills = fills_of(out);
    let side = |which: &str| -> i64 {
        fills
            .iter()
            .filter(|fill| fill.0 == which)
            .map(|fill| fill.1 * fill.2)
            .sum()
    };
    let fees: i64 = fills.iter().map(|fill| fill.3).sum();
    assert!(!fills.is_empty(), "something was bought: {detail}");
    assert_eq!((reserved, deployed), (0, 0), "every lot closed: {detail}");
    assert_eq!(
        accrued, fees,
        "the capital ledger's fees are the fills': {detail}"
    );
    assert_eq!(
        cash,
        opening - side("BUY") + side("SELL") - fees,
        "cash = opening − buys + sells − fees across the lots: {fills:?}\n{detail}"
    );
}

/// A fresh restore of `out` reproduces `trial`.
fn assert_restores(out: &Path, trial: &TrialOutcome) {
    let fresh = out.with_file_name("fresh");
    let report = research_run::restore(out, &fresh)
        .unwrap_or_else(|error| panic!("the restore: {error}\n{}", explain(&fresh)));
    assert_eq!(report.reproduced, vec![trial.trial_spec_hash.clone()]);
}

/// Two leaders break out together under one KR account (`STRATEGY.md` §1:
/// one book per market): both are discovered and their starters planned on
/// the same ticks against one capital view — the second against what the
/// first reserved. Each leader's outcome is on record, the books balance
/// across the lots, and the run restores to the same hashes. (Two full
/// positions take 40 % of the account: capital does not bind here — see the
/// six-leader case.)
#[test]
#[ignore = "a simulated trade day at execd's 5 s step: the release gate runs it (module doc)"]
fn two_leaders_compete_for_one_accounts_capital_and_the_books_balance() {
    let leaders = [0, 12];
    let (_world, out, trial, detail) = leaders_run(&leaders);
    assert_outcomes_on_record(&out, &leaders, &detail);
    assert_books_balance(&out, &detail);
    assert_restores(&out, &trial);
}

/// Six leaders break out together under one KR account (S04 1.1.0, the
/// falling tape). Under `PlanPolicy::v1` each full position is about a fifth
/// of the account, so every starter and second rung fits and the cash binds
/// on the third rungs: management holds them `CASH_SHORT` — no intent, so
/// nothing reserved — and each hold management records leaves its durable
/// reason in `manage_hold_record` (generation 19) with the amounts it
/// compared: a row for every hold the tick reported, none of them lost.
///
/// When the price falls through the stop at minute 120 it fills the resting
/// second rung in the same step the runner plans the protective exit on the
/// pre-fill lot; execd refuses that exit `STALE_POSITION_REVISION` and the
/// runner issues it again at its next tick (5 s later), on the post-fill
/// revision, with no new price — not at the next print a minute later. The
/// books balance across every lot and the run restores to the same hashes.
#[test]
#[ignore = "a simulated trade day at execd's 5 s step: the release gate runs it (module doc)"]
fn six_leaders_hold_the_rungs_the_cash_cannot_carry_and_exit_on_the_next_tick() {
    let leaders = [0, 4, 8, 12, 16, 20];
    let (_world, out, trial, detail) = leaders_run(&leaders);
    assert_outcomes_on_record(&out, &leaders, &detail);
    let runtime = out.join("state/runtime.sqlite");
    let execution = out.join("state/execution.sqlite");

    // The held rungs: durable, with machine-readable amounts.
    let holds = rows(
        &runtime,
        "SELECT position_id || ' ' || json_extract(detail_json, '$.leg') || ' ' \
         || json_extract(detail_json, '$.intent_id') || ' ' \
         || json_extract(detail_json, '$.amounts.needed') || ' ' \
         || json_extract(detail_json, '$.amounts.free') || ' ' \
         || json_extract(detail_json, '$.currency') \
         FROM manage_hold_record WHERE cause = 'LADDER_LEG' AND reason = 'CASH_SHORT'",
    );
    assert!(!holds.is_empty(), "the cash binds on a rung: {detail}");
    let intents = rows(&execution, "SELECT intent_id FROM execution_intents");
    for hold in &holds {
        let fields: Vec<&str> = hold.split(' ').collect();
        let [position, leg, intent, needed, free, currency] = fields.as_slice() else {
            panic!("a CASH_SHORT row states its leg, intent and amounts: {hold}")
        };
        let (needed, free): (i64, i64) =
            (needed.parse().expect("needed"), free.parse().expect("free"));
        assert!(needed > free && *currency == "KRW", "{hold}");
        assert!(
            !intents.iter().any(|id| id == intent),
            "a held leg registered no intent: {hold}"
        );
        assert!(
            position.contains(":lot:") && leg.starts_with("leg"),
            "{hold}"
        );
    }
    let ticks = std::fs::read_to_string(out.join("ticks.jsonl")).unwrap_or_default();
    assert_eq!(
        holds.len(),
        ticks.matches("cause: LadderLeg, reason: CashShort").count(),
        "every CASH_SHORT hold the ticks reported is on record"
    );

    // The first leader's protective exit: refused on the stale revision at
    // the fall, issued again at the next tick, filled.
    let leader = KR.leader();
    let exits = rows(
        &execution,
        &format!(
            "SELECT i.intent_id || ' ' || o.state FROM execution_intents i \
             JOIN orders o ON o.intent_id = i.intent_id \
             WHERE i.intent_id LIKE '%{leader}%PROTECTIVE_STOP%' ORDER BY i.intent_id"
        ),
    );
    let at_of = |row: &str| -> i64 {
        row.split(' ')
            .next()
            .and_then(|id| id.rsplit(':').next())
            .and_then(|ns| ns.parse().ok())
            .expect("an exit intent ends with its decision instant")
    };
    let [refused, filled] = exits.as_slice() else {
        panic!("one refused exit and its re-issue: {exits:#?}\n{detail}")
    };
    assert!(refused.ends_with(" REJECTED"), "{exits:#?}");
    assert!(filled.ends_with(" FILLED"), "{exits:#?}");
    assert_eq!(
        at_of(filled) - at_of(refused),
        5 * NS,
        "re-issued at the next tick, not at the next print: {exits:#?}"
    );
    let refusal = rows(
        &execution,
        &format!(
            "SELECT event_json FROM execution_events WHERE intent_id = '{}'",
            refused.split(' ').next().expect("an id")
        ),
    );
    assert!(
        refusal
            .iter()
            .any(|event| event.contains("STALE_POSITION_REVISION")),
        "{refusal:#?}"
    );

    assert_books_balance(&out, &detail);
    assert_restores(&out, &trial);
}

/// How many decision-tape links and runner journal entries of the run carry
/// `code` — what the management step decided, as recorded.
fn recorded_count(out: &Path, code: &str) -> usize {
    let runtime = out.join("state/runtime.sqlite");
    rows(
        &runtime,
        &format!("SELECT link_id FROM decision_tape_link WHERE item_json LIKE '%{code}%'"),
    )
    .len()
        + rows(
            &runtime,
            &format!(
                "SELECT CAST(journal_seq AS TEXT) FROM runner_journal                  WHERE recorded_json LIKE '%{code}%'"
            ),
        )
        .len()
}

/// The package Shadow activates (S04 1.4.0: `SWING_PM_V4`, the
/// `STRUCTURE_LADDER_V1` exit — no holding limit, no time stop, no fixed
/// take-profit): after the starter the leader rises well past 1.5R, the
/// ladder raises the stop to break-even (`STRUCTURE_BREAKEVEN` /
/// `BREAKEVEN_ARM`), and when the price
/// comes back the lot is closed by its protective exit at the raised stop —
/// not at the initial one; the run seals flat and restores to the same hashes.
#[test]
#[ignore = "a simulated trade day at execd's 5 s step: the release gate runs it (module doc)"]
fn a_kr_lot_under_1_4_0_ladders_to_break_even_and_exits_on_the_raised_stop() {
    let m = KR;
    let mut after: Vec<(i64, i64)> = (75..135)
        .map(|minute| (minute, 9_960 + (minute - 74) * 10))
        .collect();
    after.extend((135..200).map(|minute| (minute, 10_600)));
    // Back down ten won a minute, so the stop is met where it stands.
    after.extend((200..270).map(|minute| (minute, 10_600 - (minute - 199) * 10)));
    after.extend((270..390).map(|minute| (minute, 9_900)));
    let (_world, manifest, out) = lifecycle(m, "1.4.0", &after);
    let ladder =
        recorded_count(&out, "STRUCTURE_BREAKEVEN") + recorded_count(&out, "BREAKEVEN_ARM");
    let detail = format!(
        "{}
ladder break-even records {ladder}
protective-stop records {}",
        explain(&out),
        recorded_count(&out, "PROTECTIVE_STOP")
    );
    eprintln!("{detail}");
    let [trial] = manifest.trials.as_slice() else {
        panic!("one trial: {detail}")
    };
    assert_eq!(trial.status, "SUCCEEDED", "{detail}");
    assert!(
        ladder >= 1,
        "the ladder moved the stop to break-even: {detail}"
    );
    assert!(
        recorded_count(&out, "PROTECTIVE_STOP") >= 1,
        "the lot was closed by its protective stop: {detail}"
    );
    let fills = rows(
        &out.join("state/execution.sqlite"),
        "SELECT side || ' ' || price_raw FROM fills ORDER BY rowid",
    );
    let price = |side: &str| -> Vec<i64> {
        fills
            .iter()
            .filter_map(|fill| fill.strip_prefix(side))
            .map(|raw| raw.trim().parse().expect("a price"))
            .collect()
    };
    let (bought, sold) = (price("BUY"), price("SELL"));
    assert!(!bought.is_empty() && !sold.is_empty(), "{detail}");
    let entry = *bought.iter().max().expect("an entry price");
    assert!(
        sold.iter().all(|exit| *exit >= entry - m.tick),
        "the exit is at the raised stop, not the initial one: {detail}"
    );
    let fresh = out.with_file_name("fresh");
    let report = research_run::restore(&out, &fresh).unwrap_or_else(|error| {
        panic!(
            "the restore: {error}
{}",
            explain(&fresh)
        )
    });
    assert_eq!(report.reproduced, vec![trial.trial_spec_hash.clone()]);
}

/// A restore refuses, naming the partition, once an input the trial did not
/// pin moved: here the book of the next day is committed again.
#[test]
fn a_restore_refuses_when_an_unpinned_input_moved() {
    let m = KR;
    // Ten minutes before the open is run enough: the restore is refused on
    // the snapshot, before any replay.
    let world = world(m, &falling_after(), 5);
    let request = request_until(m, &world, "1.1.0", local(m, date(NEXT_DAY), 8, 40));
    let out = world.dir.0.join("out");
    research_run::run(&request, &out).unwrap_or_else(|error| {
        panic!(
            "the run: {error}
{}",
            explain(&out)
        )
    });
    // One more book row after the close: a new generation of the partition.
    let at = local(m, date(NEXT_DAY), 15, 35);
    QuoteWriter::new(world.lake.clone(), "research-run-again")
        .commit(&QuoteCommitUnit {
            partition: s1_partition(m, &m.leader()),
            rows: vec![QuoteRow {
                instrument_id: m.leader(),
                market: m.market.code().to_string(),
                venue: "KRX".into(),
                ts_ns: at,
                occurred_at_ns: at,
                bid_price: Some(8_990),
                bid_size: Some(100),
                ask_price: Some(9_000),
                ask_size: Some(100),
                price_scale: Some(m.scale),
                quality: QuoteQualityKind::Normal,
                pit_available_at_ns: at,
                ingested_at_ns: at,
                source_id: "kis-ws".to_string(),
                revision: 0,
                bid_depth: None,
                ask_depth: None,
                ladder: None,
            }],
            source_revisions: vec!["kis-ws:again".to_string()],
        })
        .expect("the book again");
    match research_run::restore(&out, &out.with_file_name("fresh")) {
        Err(ResearchRunError::InputsMoved(moved)) => {
            assert!(
                moved.iter().any(|line| line.contains("quotes")),
                "{moved:?}"
            );
        }
        other => panic!("expected INPUTS_MOVED, got {other:?}"),
    }
}
