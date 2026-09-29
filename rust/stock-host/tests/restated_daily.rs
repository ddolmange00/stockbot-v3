//! Golden: a restart after the lake restated a market's daily history holds
//! that history (`composition::runner` "Boot" step 2, `lake_daily.rs`
//! `LakeDailyBackfill::backfill_as_of` "A restated history"), 2026-09-28 —
//! the US history backfill rewrote every US daily month at 02:10 KST, and
//! every runner restart after it held no US daily bar: the lake's `bars.v1`
//! daily partitions are read under the commit clock
//! (`IngestClock::GenerationCommit`), so every row of a month read as
//! received at the rewrite's commit — after the instant the journal's runner
//! took its history at — and the backfill deferred all of them, while the
//! daily feed skipped them as applied already (below its watermark) and the
//! warmup skipped them as not knowable before the day. `OHLCV.D1` and
//! `STRUCTURE.BREAKOUT` read MISSING for all 135 US instruments.
//!
//! The deployment in miniature: the packaged S04 (its 252-bar `D1` warmup),
//! a US universe of `AAPL` (prices at the US scale 4) and `SPY` (received
//! last each evening, so its bar holds the feed's watermark) in the lake's
//! `bars.v1` daily partitions — 260 NYSE sessions ending the last session
//! before today, a 52-week breakout on the last — read by the real
//! `LakeDailyBackfill` and daily feed under the commit clock, `LAKE_D1`
//! hysteresis 2. The lake stamps its commits with the wall clock, so the
//! runner's instants are taken from it too; the first generation of every
//! month is sealed again with the evening of the last session as its commit
//! instant — the daily ingest before the restart's day.
//!
//! Pinned:
//!
//! * a restart before any rewrite takes the journal's cursor as before (no
//!   feed restated), warms the month and holds the full lane;
//! * after a generation restating every month — the same rows, and the rows
//!   of an instrument outside the universe — which the running runner
//!   spliced at its next probe (every `AAPL` bar below the watermark), a
//!   restart holds exactly what a first boot at that instant holds: the `D1`
//!   lane (all 260 bars) and the `W1` lane, the latest daily bar in common
//!   truth, the breakout derived from it; its daily feed is taken from the
//!   first fact (`daily:US`), and a further restart over the same lake holds
//!   the same again. Without the restated backfill the `D1` lane holds one
//!   bar; without the restated feed common truth holds no `D1` of `AAPL` —
//!   the 2026-09-28 state.

#[path = "support/world.rs"]
mod world;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::cost::UsCostModel;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_domain::time::Clock as Freshness;
use stock_domain::time::Pit4;
use stock_execution::{AccountKey, FeeSchedule};
use stock_host::composition::derive::{ATR_14, BREAKOUT};
use stock_host::composition::lake_daily::{DailyHistory, LakeDailyBackfill};
use stock_host::composition::runner::{
    DAILY_PROBE_NS, DailyFeed, DecisionInputs, Derivations, Injected, NoDecisionInputs, NoQuotes,
    PinnedBoot, Runner, RunnerAccount, RunnerConfig, TickBudget, TickReport, TrialProvenance,
};
use stock_host::composition::scan::ScanRuntime;
use stock_host::composition::{
    BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput, TruthView,
    session_revision,
};
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostService, Result as HostResult, Time};
use stock_lake::layout;
use stock_lake::{GenerationManifest, ManifestDraft};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommitUnit, LakeWriter};
use world::{Temp, clock_policy, synchronized};

// ── the fixture ─────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const S04: &str = "S04_SWING_BREAKOUT";
const INSTRUMENT: &str = "AAPL";
/// The universe's other instrument, received last each evening: its bar
/// holds the feed's watermark, so every `AAPL` bar lies below it — as every
/// instrument's but the benchmark's did in the lake on 2026-09-28.
const LAST: &str = "SPY";
/// In the partitions, outside the universe: what a whole-market backfill
/// adds to the runner's months.
const OUTSIDE: &str = "ZZZZ";
const ACCOUNT: &str = "US-RESTATED-1";
const RELEASE: &str = "release-restated-daily";
const BUDGET: usize = 512;
/// The US price scale (`MarketId::price_scale`).
const SCALE: u8 = 4;
/// The daily feed's source name.
const FEED: &str = "daily:US";

/// Route, capability, provider, freshness (session time) — the production
/// deployment's US bindings.
const ROUTES: [(&str, &str, &str, i64); 10] = [
    ("us-s1", "OHLCV.S1", "KIS_WS", 300 * NS),
    ("us-m15", "OHLCV.M15", "KIS_WS", 1_350 * NS),
    ("us-m30", "OHLCV.M30", "KIS_WS", 2_700 * NS),
    ("us-h1", "OHLCV.H1", "KIS_WS", 5_400 * NS),
    ("us-d1", "OHLCV.D1", "LAKE_D1", 35_100 * NS),
    ("us-w1", "OHLCV.W1", "LAKE_D1", 175_500 * NS),
    ("us-zones", "STRUCTURE.ZONES", "LAKE_D1", 5_400 * NS),
    ("us-activity", "SESSION.ACTIVITY", "KIS_WS", 1_350 * NS),
    ("us-atr", ATR_14, "LAKE_D1", 35_100 * NS),
    ("us-breakout", BREAKOUT, "LAKE_D1", 35_100 * NS),
];

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// The wall clock: the lake stamps every commit with it.
fn wall() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("in range")
}

/// The engine's time at `unix_ns`; the monotonic frame starts in 2020.
fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - 1_577_836_800 * NS,
    }
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider id")
}

fn account() -> AccountKey {
    AccountKey::new(ACCOUNT, MarketId::Us).expect("account")
}

/// Every weekday of 2024–2030: the KR table the boot document needs.
fn kr_open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut cursor = date("2024-01-01");
    while cursor <= date("2030-12-31") {
        if cursor.weekday().num_days_from_monday() < 5 {
            open.insert(cursor);
        }
        cursor = cursor.succ_opt().expect("next day");
    }
    open
}

fn document() -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": "USD",
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 4, "daily_quota": 1_000_000,
        "monthly_quota": 30_000_000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let routes: Vec<_> = ROUTES
        .iter()
        .map(|(id, _, primary, _)| route(id, primary))
        .collect();
    let mut budgets = serde_json::Map::new();
    budgets.insert("KIS_WS".into(), budget.clone());
    budgets.insert("LAKE_D1".into(), budget);
    let mut rows = serde_json::Map::new();
    rows.insert(
        "KIS_WS".into(),
        json!({"auth": "KEYED", "hysteresis_n": 3, "requires_resync": true}),
    );
    rows.insert(
        "LAKE_D1".into(),
        json!({"auth": "ANONYMOUS", "hysteresis_n": 2, "requires_resync": false}),
    );
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    // The US calendar is the NYSE rule calendar (no operator table).
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            revision: "kr-restated-daily-v1".into(),
            start: date("2024-01-01"),
            end: date("2030-12-31"),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-restated-daily-v1".into(),
        us: None,
    };
    let bindings = ROUTES
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: MarketId::Us,
            freshness_ns: *freshness_ns,
            freshness_clock: Freshness::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("fixed"),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Shadow,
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

fn pinned_boot() -> PinnedBoot {
    let bytes = serde_json::to_vec(&document()).expect("boot bytes");
    PinnedBoot {
        sha256: digest(&bytes),
        bytes,
    }
}

fn boot_inputs() -> BootInputs {
    let pinned = pinned_boot();
    BootInputs::load(&pinned.bytes, &pinned.sha256).expect("boot")
}

// ── the history ─────────────────────────────────────────────────────────────

/// `[open, high, low, close, volume]`, at the US scale.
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

/// `tests/boot_discovery.rs` `momentum_base` at the US scale: a rise with one
/// spike, a tight 30-bar base and a bullish three-times-volume close — the
/// 52-week detector fires on its last bar (260 bars).
fn momentum_base() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = 7_000_i64;
    for i in 0..229_i64 {
        let mut close = 7_000 + (i * 2_300) / 228;
        close -= close % 10;
        rows.push(bar_row(prev, close, 30, 100_000 + (i % 5) * 2_000));
        prev = close;
    }
    rows[150][1] = 10_000;
    let base = [9_760, 9_800, 9_840, 9_820, 9_780, 9_800];
    for k in 0..30_i64 {
        let close = base[(k % 6) as usize];
        rows.push(bar_row(prev, close, 20, 100_000 + ((229 + k) % 5) * 2_000));
        prev = close;
    }
    rows.push([9_800, 9_960, 9_790, 9_950, 300_000]);
    assert_eq!(rows.len(), 260);
    rows.into_iter()
        .map(|[open, high, low, close, volume]| {
            [open * 100, high * 100, low * 100, close * 100, volume]
        })
        .collect()
}

/// The `n` NYSE sessions ending the last one before `at_ns`'s New York
/// date, oldest first: `(date, regular open, session completion)`.
fn sessions_before(at_ns: i64, n: usize) -> Vec<(NaiveDate, i64, i64)> {
    let boot = boot_inputs();
    let calendar = boot.calendar_handle(MarketId::Us);
    let today = local_datetime(at_ns, market_tz(MarketId::Us)).date_naive();
    let mut days = Vec::with_capacity(n);
    let mut cursor = today.pred_opt().expect("a day before");
    while days.len() < n {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), cursor).expect("a known day")
        {
            days.push((cursor, interval.start_ns, interval.end_ns));
        }
        cursor = cursor.pred_opt().expect("a day before");
    }
    days.reverse();
    days
}

/// One `bars.v1` daily row: labelled at its session's regular open,
/// received `after` its completion.
fn daily_row(
    instrument: &str,
    (_, open_ns, end_ns): (NaiveDate, i64, i64),
    after: i64,
    row: Row,
) -> BarRow {
    let [open, high, low, close, volume] = row;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "US".to_string(),
        ts_ns: open_ns,
        open,
        high,
        low,
        close,
        price_scale: SCALE,
        volume,
        turnover: None,
        pit_available_at_ns: end_ns + after,
        quality: "HEALTHY".to_string(),
        source_id: "kis_overseas_dailyprice".to_string(),
        revision: 0,
        ingested_at_ns: None,
    }
}

/// The history's sessions and the months their partitions are.
struct History {
    days: Vec<(NaiveDate, i64, i64)>,
}

impl History {
    fn new(at_ns: i64) -> History {
        History {
            days: sessions_before(at_ns, 260),
        }
    }

    fn from(&self) -> NaiveDate {
        self.days[0].0
    }

    fn to(&self) -> NaiveDate {
        self.days[self.days.len() - 1].0
    }

    fn last_close(&self) -> i64 {
        self.days[self.days.len() - 1].2
    }

    /// The evening of the last session, when its daily ingest committed:
    /// every bar received, and before the day the runner runs on.
    fn ingested_evening(&self) -> i64 {
        self.last_close() + 30 * MINUTE
    }

    /// The universe's rows, and — `outside` — an instrument's the universe
    /// does not name, by month partition.
    fn partitions(&self, outside: bool) -> BTreeMap<String, Vec<BarRow>> {
        let mut months: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
        for (day, row) in self.days.iter().zip(momentum_base()) {
            let partition = format!(
                "market=US/tf=D1/period={:04}-{:02}",
                day.0.year(),
                day.0.month()
            );
            let rows = months.entry(partition).or_default();
            rows.push(daily_row(INSTRUMENT, *day, 5 * MINUTE, row));
            rows.push(daily_row(LAST, *day, 10 * MINUTE, row));
            if outside {
                rows.push(daily_row(
                    OUTSIDE,
                    *day,
                    5 * MINUTE,
                    [5_000_000, 5_100_000, 4_900_000, 5_000_000, 1_000],
                ));
            }
        }
        months
    }
}

/// Commits one generation of every month of the history: `outside` adds an
/// instrument outside the universe, as a whole-market backfill does. With
/// `dated`, each generation's manifest is sealed again with that commit
/// instant — the lake stamps a commit with the wall clock, and the evening's
/// ingest of the day before is what a restart finds committed before its
/// day.
fn commit_months(lake: &Path, writer: &str, history: &History, outside: bool, dated: Option<i64>) {
    let mut writer = LakeWriter::without_row_ingest_clock(lake.to_path_buf(), writer);
    for (partition, rows) in history.partitions(outside) {
        let manifest = writer
            .commit(&CommitUnit {
                partition: partition.clone(),
                rows,
                source_revisions: Vec::new(),
            })
            .expect("a daily generation");
        let Some(committed_at_ns) = dated else {
            continue;
        };
        let sealed = GenerationManifest::seal(ManifestDraft {
            dataset: manifest.dataset().to_string(),
            partition: manifest.partition().to_string(),
            generation: manifest.generation(),
            schema_version: manifest.schema_version().to_string(),
            files: manifest.files().to_vec(),
            committed_at_ns,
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

fn config(lake: &Path, history: &History, tape_from_ns: i64) -> RunnerConfig {
    let universe = BTreeSet::from([INSTRUMENT.to_string(), LAST.to_string()]);
    let backfill = LakeDailyBackfill::new(
        &boot_inputs(),
        DailyHistory {
            root: lake.to_path_buf(),
            market: MarketId::Us,
            route: "us-d1".into(),
            provider: provider("LAKE_D1"),
            ingest: IngestClock::GenerationCommit,
            instruments: universe.clone(),
            from: history.from(),
            to: history.to(),
        },
    )
    .expect("the backfill");
    RunnerConfig {
        boot: pinned_boot(),
        accounts: vec![RunnerAccount {
            key: account(),
            fees: FeeSchedule::Us(UsCostModel::default_2026().expect("US fees")),
        }],
        quote_max_age_ns: 30 * NS,
        lake_root: Some(lake.to_path_buf()),
        feeds: Vec::new(),
        tails: Vec::new(),
        daily_feeds: vec![DailyFeed {
            market: MarketId::Us,
            route: "us-d1".into(),
            provider: provider("LAKE_D1"),
            ingest: IngestClock::GenerationCommit,
            instruments: universe,
        }],
        history: Vec::new(),
        sources: Vec::new(),
        bar_lanes: None,
        derivations: Derivations {
            weekly_from_daily: true,
            facts: vec![ATR_14, BREAKOUT],
            tape_from_ns,
            benchmarks: Vec::new(),
            acc_inputs: None,
        },
        release_identity: RELEASE.into(),
        mode: ExecutionMode::Shadow,
        trial: TrialProvenance {
            universe_snapshot: "universe-restated-daily".into(),
            corporate_action_revision: "ca-restated-daily".into(),
            execution_model_version: "realistic_fill.v2".into(),
            preregistered_change_axis: "NONE".into(),
        },
        inputs: Box::new(NoDecisionInputs),
        quotes: Box::new(NoQuotes),
        daily: Some(Box::new(backfill)),
    }
}

// ── the runtime ─────────────────────────────────────────────────────────────

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> HostResult<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn lease() -> LeasePolicy {
    LeasePolicy::new(30 * DAY, 12 * HOUR, 5_000).expect("lease")
}

fn s04_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml")
}

/// A state directory with the packaged S04 active and the US account opened.
/// Field order is drop order.
struct Rig {
    runner: Option<Runner>,
    runtime: Option<HostService>,
    clock: Script,
    tape_from_ns: i64,
    /// How far the engine clock runs ahead of the wall clock.
    ahead_ns: i64,
    dir: Temp,
}

impl Rig {
    fn new() -> Rig {
        let dir = Temp::new();
        let start = wall();
        sqlite::open_with_wal_at(
            &dir.0.join(packages::RUNTIME_DATABASE),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            start,
            LeasePolicy::DEFAULT,
        )
        .expect("runtime.sqlite")
        .release_lease()
        .expect("a clean stop releases");
        packages::register(&dir.0, &[s04_source()], &At(start + 1), "restated-daily")
            .expect("S04 registers");
        packages::activate(
            &dir.0,
            &[Member::parse(&format!("{S04}@1.0.0")).expect("member")],
            0,
            &At(start + 2),
            "restated-daily",
        )
        .expect("S04 activates");
        let opened = start + 3;
        let mut rig = Rig {
            runner: None,
            runtime: None,
            clock: Script(time(opened)),
            tape_from_ns: opened,
            ahead_ns: 0,
            dir,
        };
        rig.open_runtime(opened);
        rig.runtime
            .as_mut()
            .expect("runtime")
            .initialize_execution_account(
                &account(),
                Money::new(150_000_000, SCALE).expect("money"),
                time(opened),
            )
            .expect("the account opens");
        rig
    }

    fn open_runtime(&mut self, at: i64) {
        let now = time(at);
        let mut runtime = HostService::open(
            &self.dir.0,
            ServiceKind::Runtime,
            "restated-daily",
            now,
            lease(),
            DAY,
        )
        .expect("the runtime opens");
        runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
        self.runtime = Some(runtime);
    }

    fn runner(&self) -> &Runner {
        self.runner.as_ref().expect("runner")
    }

    /// Boots a runner now (the wall clock), a new process when one ran
    /// before, and ticks it once a second later; returns the tick.
    fn boot_and_tick(&mut self, lake: &Path, history: &History) -> TickReport {
        let at = wall() + self.ahead_ns;
        if self.runner.take().is_some() {
            drop(self.runtime.take());
            self.open_runtime(at);
        }
        let config = config(lake, history, self.tape_from_ns);
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(Runner::boot(runtime, config, time(at)).expect("the runner boots"));
        self.tick_at(at + NS)
    }

    /// Boots a runner now in a new process with `inputs` as its decision
    /// inputs, without ticking it; returns the boot's instant.
    fn reboot_with(
        &mut self,
        lake: &Path,
        history: &History,
        inputs: Box<dyn DecisionInputs>,
    ) -> i64 {
        let at = wall() + self.ahead_ns;
        drop(self.runner.take());
        drop(self.runtime.take());
        self.open_runtime(at);
        let mut config = config(lake, history, self.tape_from_ns);
        config.inputs = inputs;
        let runtime = self.runtime.as_mut().expect("runtime");
        self.runner = Some(Runner::boot(runtime, config, time(at)).expect("the runner boots"));
        at
    }

    /// Ticks the running runner at `at` with a budget of `inputs`.
    fn tick_with(&mut self, at: i64, inputs: usize) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs })
            .unwrap_or_else(|error| panic!("the tick failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{:?} {:?}",
            report.refused,
            report.refusals
        );
        report
    }

    /// Ticks the running runner a daily probe interval later: the feed reads
    /// the partition's newest generation.
    fn tick_after_probe(&mut self) -> TickReport {
        self.ahead_ns += DAILY_PROBE_NS + NS;
        self.tick_at(wall() + self.ahead_ns)
    }

    fn tick_at(&mut self, at: i64) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs: BUDGET })
            .unwrap_or_else(|error| panic!("the tick failed: {error:?}"));
        assert!(
            report.refused.is_none() && report.refusals.is_empty(),
            "{:?} {:?}",
            report.refused,
            report.refusals
        );
        report
    }

    /// What the runner holds of the instrument's daily history: its `D1` and
    /// `W1` lanes (bar, provenance), and common truth's `D1`, `W1`, ATR and
    /// breakout — each capability's quality and its fact's instant, revision,
    /// values, codes and flags.
    fn held(&self) -> Held {
        let runner = self.runner();
        let lane = |timeframe| {
            runner
                .bars()
                .completed(INSTRUMENT, timeframe)
                .map(|held| format!("{:?} {:?}", held.bar, held.provenance))
                .collect::<Vec<_>>()
        };
        let view = runner
            .truth()
            .view(MarketId::Us, INSTRUMENT, 0, self.clock.0.unix_ns)
            .expect("a view");
        let mut truth = BTreeMap::new();
        for capability in ["OHLCV.D1", "OHLCV.W1", ATR_14, BREAKOUT] {
            let id = CapabilityId(capability.to_string());
            let quality = view
                .capabilities
                .get(&id)
                .map(|state| format!("{:?}", state.quality));
            let fact = view.facts.get(&id).map(|fact| {
                format!(
                    "{} r{} {:?} {:?} {:?}",
                    fact.occurred_at_ns, fact.revision, fact.values, fact.codes, fact.flags
                )
            });
            truth.insert(capability, (quality, fact));
        }
        Held {
            daily: lane(Timeframe::D1),
            weekly: lane(Timeframe::W1),
            truth,
            latest_daily: view
                .facts
                .get(&CapabilityId("OHLCV.D1".into()))
                .map(|fact| fact.occurred_at_ns),
            breakout: view
                .facts
                .get(&CapabilityId(BREAKOUT.into()))
                .and_then(|fact| fact.flags.get("breakout_detected").copied()),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Held {
    daily: Vec<String>,
    weekly: Vec<String>,
    truth: BTreeMap<&'static str, (Option<String>, Option<String>)>,
    latest_daily: Option<i64>,
    breakout: Option<bool>,
}

// ── the golden ──────────────────────────────────────────────────────────────

/// A restart after a generation restating every month of the history holds
/// what a first boot at that instant holds, and takes the daily feed from
/// its first fact; a restart before any rewrite keeps the journal's cursor.
#[test]
fn a_restart_after_the_lake_restated_the_history_holds_it() {
    let lake = Temp::new();
    let history = History::new(wall());
    commit_months(
        &lake.0,
        "us-daily",
        &history,
        false,
        Some(history.ingested_evening()),
    );

    // The first boot takes the history knowable at its instant; its first
    // tick delivers the feed's month.
    let mut rig = Rig::new();
    let first = rig.boot_and_tick(&lake.0, &history);
    assert!(first.inputs > 0, "the feed's month is delivered");
    assert!(rig.runner().restated_daily().is_empty());
    let booted = rig.held();
    assert_eq!(
        booted.daily.len(),
        history.days.len(),
        "the D1 lane holds the history"
    );
    assert_eq!(booted.latest_daily, Some(history.last_close()));
    assert_eq!(booted.breakout, Some(true), "the breakout of the last bar");

    // A restart before any rewrite: the journal's cursor, nothing restated,
    // nothing delivered again.
    let before = rig.boot_and_tick(&lake.0, &history);
    assert!(rig.runner().restated_daily().is_empty());
    assert_eq!(before.inputs, 0, "the journal's runner applied the month");
    assert_eq!(rig.held().daily, booted.daily);

    // The lake restates every month: the same rows, and an instrument's the
    // universe does not name — as the US history backfill did.
    commit_months(&lake.0, "us-daily-backfill", &history, true, None);

    // The running runner reads the new generation at its next probe and
    // splices it at its watermark: every bar of `AAPL` lies below it and is
    // skipped as applied; only the watermark's bar is offered again.
    let probed = rig.tick_after_probe();
    assert_eq!(
        probed
            .daily_opened
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [FEED]
    );

    let after = rig.boot_and_tick(&lake.0, &history);
    assert_eq!(rig.runner().restated_daily(), [FEED.to_string()]);
    assert_eq!(
        after.inputs, first.inputs,
        "the restated feed is taken from its first fact"
    );
    let restarted = rig.held();
    assert_eq!(
        restarted.daily.len(),
        history.days.len(),
        "the history is held: {restarted:?}"
    );
    assert_eq!(restarted.latest_daily, Some(history.last_close()));
    assert_eq!(restarted.breakout, Some(true));

    // Exactly what a first boot over the same lake holds at that instant.
    let mut fresh = Rig::new();
    fresh.boot_and_tick(&lake.0, &history);
    assert_eq!(restarted, fresh.held());

    // And again at a further restart over the same lake.
    rig.boot_and_tick(&lake.0, &history);
    assert_eq!(rig.runner().restated_daily(), [FEED.to_string()]);
    assert_eq!(rig.held(), fresh.held());
}

/// Every call of the decision inputs: per view, its instrument and the
/// instant of the `OHLCV.D1` fact it carries.
type Calls = Rc<RefCell<Vec<Vec<(String, Option<i64>)>>>>;

/// Decision inputs that decide nothing and record what they were handed.
struct Recorder(Calls);

impl DecisionInputs for Recorder {
    fn on_views(
        &mut self,
        views: &[TruthView],
        _bars: &BarStore,
        _scan: &ScanRuntime,
        _at: Pit4,
    ) -> HostResult<Injected> {
        let daily = CapabilityId("OHLCV.D1".into());
        self.0.borrow_mut().push(
            views
                .iter()
                .map(|view| {
                    (
                        view.instrument.clone(),
                        view.facts.get(&daily).map(|fact| fact.occurred_at_ns),
                    )
                })
                .collect(),
        );
        Ok(Injected::default())
    }
}

/// A restated daily feed delivers its facts through the ticks, one budget
/// at a time; until it has delivered every fact due at the boot no tick
/// decides — the decision inputs are not called and no boot view is taken —
/// and the first tick that decides hands them the latest daily bar
/// (2026-09-29: each boot decided the restored US candidates on views
/// without `OHLCV.D1`, a `DATA_NOT_READY` row at every restart).
#[test]
fn a_restated_boot_decides_nothing_until_its_feed_caught_up() {
    let lake = Temp::new();
    let history = History::new(wall());
    commit_months(
        &lake.0,
        "us-daily",
        &history,
        false,
        Some(history.ingested_evening()),
    );
    let mut rig = Rig::new();
    rig.boot_and_tick(&lake.0, &history);
    commit_months(&lake.0, "us-daily-backfill", &history, true, None);
    rig.tick_after_probe();

    let calls: Calls = Rc::default();
    let booted = rig.reboot_with(&lake.0, &history, Box::new(Recorder(Rc::clone(&calls))));
    assert_eq!(rig.runner().restated_daily(), [FEED.to_string()]);

    // One fact a tick: every tick but the last of the feed's facts decides
    // nothing.
    let mut catching_up = 0;
    let mut at = booted;
    let decided = loop {
        at += NS;
        let tick = rig.tick_with(at, 1);
        if !tick.catching_up {
            break tick;
        }
        catching_up += 1;
        assert_eq!(tick.inputs, 1, "a tick's budget of the feed's facts");
        assert_eq!(tick.boot_views, 0, "no boot view while catching up");
        assert!(
            calls.borrow().is_empty(),
            "a decision while the restated feed held facts due at the boot"
        );
    };
    assert!(catching_up > 0, "the month is more than one tick's budget");
    assert_eq!(
        decided.inputs, 1,
        "the tick that decides applied the last fact"
    );
    assert!(decided.boot_views > 0, "the boot's views are decided");
    assert_eq!(
        calls.borrow().len(),
        1,
        "one decision: the tick that caught up"
    );
    // Nothing of the boot was left to apply.
    let after = rig.tick_with(at + NS, 1);
    assert_eq!(after.inputs, 0, "the feed had caught up when it decided");
    assert!(!after.catching_up);

    // What was decided is what common truth holds once every fact is in.
    let held = rig.held().latest_daily;
    let calls = calls.borrow();
    let daily: Vec<Option<i64>> = calls[0]
        .iter()
        .filter(|(instrument, _)| instrument == INSTRUMENT)
        .map(|(_, daily)| *daily)
        .collect();
    assert!(!daily.is_empty(), "{INSTRUMENT} is decided: {calls:?}");
    assert!(
        daily.iter().all(|at| *at == held),
        "every view decided carries the daily bar truth holds ({held:?}): {daily:?}"
    );
}

/// The NYSE sessions from `at_ns`'s New York date on, oldest first:
/// `(date, regular open, session completion)`.
fn sessions_from(at_ns: i64, n: usize) -> Vec<(NaiveDate, i64, i64)> {
    let boot = boot_inputs();
    let calendar = boot.calendar_handle(MarketId::Us);
    let mut cursor = local_datetime(at_ns, market_tz(MarketId::Us)).date_naive();
    let mut days = Vec::with_capacity(n);
    while days.len() < n {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), cursor).expect("a known day")
        {
            days.push((cursor, interval.start_ns, interval.end_ns));
        }
        cursor = cursor.succ_opt().expect("a day after");
    }
    days
}

/// A restated feed drained well after the lake handed it over still proves
/// its provider (`truth.rs` `drain`: the verdict is judged at the fact's
/// ingest). 2026-09-29: the lake restated the KR month at 09:11 KST and the
/// 13:21 boot drained it from 13:23 on — by then the bar before the last
/// (09-23) had aged past `kr-d1`'s 35,100 s of session time and only the last
/// (09-28) was fresh, so `LAKE_D1` (hysteresis 2) never proved a streak and
/// every KR candidate read `OHLCV.D1=MISSING` from the first deciding tick
/// until the next daily bar.
///
/// In miniature, US: the history ends on session `D`; the restating
/// generation commits an hour before the open of the next session `S`, when
/// the bars of `D` and of the session before it are both within 35,100 s;
/// the runner reboots four hours into `S`, when the bar before `D`'s is past
/// it (23,400 s of `D` and 14,400 s of `S`). The first tick that decides
/// hands the decision inputs `AAPL`'s bar of `D`, and `OHLCV.D1` is
/// `Healthy` then and an hour later.
#[test]
fn a_restated_feed_drained_mid_session_serves_the_daily_bar() {
    const FULL: i64 = 23_400 * NS;
    // The first pair of full sessions `(D, S)` whose `D` ends after now:
    // every instant of the run is ahead of the wall clock.
    let days = sessions_from(wall(), 20);
    let (d, s) = days
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .find(|(d, s)| d.2 - d.1 == FULL && s.2 - s.1 == FULL && d.2 > wall() + 10 * MINUTE)
        .expect("two full sessions ahead");
    let history = History::new(s.1);
    assert_eq!(history.to(), d.0, "the history ends on D");
    assert_eq!(history.last_close(), d.2);

    let lake = Temp::new();
    commit_months(
        &lake.0,
        "us-daily",
        &history,
        false,
        Some(history.ingested_evening()),
    );
    let mut rig = Rig::new();
    // The first runner boots the evening of D and holds the month.
    rig.ahead_ns = history.ingested_evening() + 10 * MINUTE - wall();
    rig.boot_and_tick(&lake.0, &history);

    // The lake restates every month an hour before S opens.
    commit_months(
        &lake.0,
        "us-daily-backfill",
        &history,
        true,
        Some(s.1 - HOUR),
    );

    // The runner reboots four hours into S and catches the feed up, one
    // fact a tick: the tick that decides applies the month's last fact
    // (`SPY`'s bar of D) and takes `AAPL`'s view at its instant.
    let calls: Calls = Rc::default();
    rig.ahead_ns = s.1 + 4 * HOUR - wall();
    let booted = rig.reboot_with(&lake.0, &history, Box::new(Recorder(Rc::clone(&calls))));
    assert_eq!(rig.runner().restated_daily(), [FEED.to_string()]);
    let mut at = booted;
    loop {
        at += NS;
        if !rig.tick_with(at, 1).catching_up {
            break;
        }
    }

    let decided: Vec<Option<i64>> = calls.borrow()[0]
        .iter()
        .filter(|(instrument, _)| instrument == INSTRUMENT)
        .map(|(_, daily)| *daily)
        .collect();
    assert_eq!(
        decided,
        [Some(d.2)],
        "the first tick that decides carries the bar of D"
    );
    let held = rig.held();
    assert_eq!(held.truth["OHLCV.D1"].0.as_deref(), Some("Healthy"));
    assert_eq!(held.latest_daily, Some(d.2));

    // Not for one tick: an hour later common truth still serves it.
    rig.tick_with(at + HOUR, BUDGET);
    let later = rig.held();
    assert_eq!(later.truth["OHLCV.D1"].0.as_deref(), Some("Healthy"));
    assert_eq!(later.latest_daily, Some(d.2));
}
