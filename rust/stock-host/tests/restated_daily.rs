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
//! * every boot is a first boot (runtime generation 29 keeps no journal): a
//!   restart before any rewrite warms the month, takes the daily feed from
//!   its first fact again and holds the full lane;
//! * after a generation restating every month — the same rows, and the rows
//!   of an instrument outside the universe — which the running runner
//!   spliced at its next probe (every `AAPL` bar below the watermark), a
//!   restart holds exactly what a first boot at that instant holds: the `D1`
//!   lane (all 260 bars) and the `W1` lane, the latest daily bar in common
//!   truth, the breakout derived from it; its daily feed is taken from the
//!   first fact (`daily:US`), each fact with the source, clocks, revision and
//!   quality the lake stored, and a further restart over the same lake holds
//!   the same again. Nothing is decided until the feed caught up, and a
//!   restatement the restart alone observes fakes no provider recovery.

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
    BarStore, BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput, RuntimeInput,
    TruthView, session_revision,
};
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostService, Result as HostResult, Time};
use stock_lake::layout;
use stock_lake::{GenerationManifest, ManifestDraft};
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::lifecycle::ServiceKind;
use stock_strategy::registry::capability::{CapabilityId, builtin};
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
            session_hours: Default::default(),
            provisional_days: Default::default(),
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
    commit_changed_months(lake, writer, history, outside, dated, None);
}

fn commit_changed_months(
    lake: &Path,
    writer: &str,
    history: &History,
    outside: bool,
    dated: Option<i64>,
    correction: Option<(i64, stock_domain::quality::Quality)>,
) {
    commit_edited_months(lake, writer, history, outside, dated, &|row| {
        if let Some((corrected_start, quality)) = correction
            && row.instrument_id == INSTRUMENT
            && row.ts_ns == corrected_start
        {
            row.revision = 1;
            row.quality = quality.code().into();
            if let Some(available) = dated {
                row.pit_available_at_ns = available;
            }
        }
    });
}

/// [`commit_months`] with every row put through `edit` first.
fn commit_edited_months(
    lake: &Path,
    writer: &str,
    history: &History,
    outside: bool,
    dated: Option<i64>,
    edit: &dyn Fn(&mut BarRow),
) {
    commit_expanded_months(lake, writer, history, outside, dated, &|mut row| {
        edit(&mut row);
        vec![row]
    });
}

/// [`commit_months`] with every row replaced by the rows `expand` makes of it — a bar's
/// revisions side by side, as a generation holds them.
fn commit_expanded_months(
    lake: &Path,
    writer: &str,
    history: &History,
    outside: bool,
    dated: Option<i64>,
    expand: &dyn Fn(BarRow) -> Vec<BarRow>,
) {
    let mut writer = LakeWriter::without_row_ingest_clock(lake.to_path_buf(), writer);
    for (partition, rows) in history.partitions(outside) {
        let rows: Vec<BarRow> = rows.into_iter().flat_map(expand).collect();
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

/// Commits one more generation of `partition` alone, sealed at
/// `committed_at_ns`: the same rows, a later commit (SB-40).
fn recommit_month(
    lake: &Path,
    writer: &str,
    history: &History,
    partition: &str,
    committed_at_ns: i64,
) {
    let mut writer = LakeWriter::without_row_ingest_clock(lake.to_path_buf(), writer);
    let rows = history
        .partitions(false)
        .remove(partition)
        .unwrap_or_else(|| panic!("the history holds {partition}"));
    let manifest = writer
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("a daily generation");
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
    let dir = layout::partition_dir(lake, BARS_DATASET, partition).expect("partition");
    std::fs::write(
        layout::manifest_path(&dir, manifest.generation()),
        sealed.to_json_bytes().expect("manifest bytes"),
    )
    .expect("manifest dated");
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
            board_benchmarks: Vec::new(),
            acc_inputs: None,
            analysis_lake: None,
            features_lake: None,
            regime_basis: None,
            setup_priority: None,
            regular_cache: None,
        },
        release_identity: RELEASE.into(),
        mode: ExecutionMode::Shadow,
        trial: TrialProvenance {
            universe_snapshot: "universe-restated-daily".into(),
            corporate_action_revision: "ca-restated-daily".into(),
            execution_model_version: "realistic_fill.v3".into(),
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
    /// Every input the ticks of this rig took, in order (`TickReport::applied`): runtime
    /// generation 29 stores none.
    applied: Vec<RuntimeInput>,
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
            applied: Vec::new(),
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

    /// The boot took every daily feed from its first fact: every boot is a first boot (runtime
    /// generation 29 keeps no journal of what an earlier runner applied), and no history read
    /// at the boot's own instant is restated.
    fn assert_daily_from_first_fact(&self) {
        let opened: Vec<String> = self
            .runner()
            .daily_feeds()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert!(opened.iter().any(|name| name == FEED), "{opened:?}");
        assert!(self.runner().restated_daily().is_empty());
    }

    /// Boots a runner now (the wall clock), a new process when one ran
    /// before, and ticks it once a second later; returns the tick.
    fn boot_and_tick(&mut self, lake: &Path, history: &History) -> TickReport {
        let at = wall() + self.ahead_ns;
        // Initialization used the wall clock. A scenario can boot days ahead;
        // acquire its real fixture lease and clock evidence at that instant,
        // rather than stretching an earlier process's lease.
        self.runner.take();
        drop(self.runtime.take());
        self.open_runtime(at);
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
        self.applied.extend(inputs_of(&report));
        report
    }

    /// Ticks the running runner a daily probe interval later: the feed reads
    /// the partition's newest generation.
    fn tick_after_probe(&mut self) -> TickReport {
        self.ahead_ns += DAILY_PROBE_NS + NS;
        self.tick_at(wall() + self.ahead_ns)
    }

    fn tick_at(&mut self, at: i64) -> TickReport {
        let report = self.tick_reporting(at);
        assert!(
            report.refusals.is_empty(),
            "{:?} {:?}",
            report.refused,
            report.refusals
        );
        report
    }

    /// [`Rig::tick_at`], its producer refusals the caller's to judge.
    fn tick_reporting(&mut self, at: i64) -> TickReport {
        self.clock.0 = time(at);
        let runtime = self.runtime.as_mut().expect("runtime");
        let runner = self.runner.as_mut().expect("runner");
        let report = runner
            .tick(runtime, &mut self.clock, TickBudget { inputs: BUDGET })
            .unwrap_or_else(|error| panic!("the tick failed: {error:?}"));
        assert!(report.refused.is_none(), "{:?}", report.refused);
        self.applied.extend(inputs_of(&report));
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

/// The inputs `report`'s tick took, daily facts and calendar closes alike (`TickReport::inputs`
/// counts both and cannot prove re-delivery).
fn inputs_of(report: &TickReport) -> Vec<RuntimeInput> {
    report
        .applied
        .iter()
        .map(|(_, _, input)| input.clone())
        .collect()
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

/// SB-40 (lead 46, P0; 2026-10-12): the boot drains its daily sources by
/// ingest instant, and a `bars.v1` partition's every row carries its
/// generation's commit instant. A preceding month re-committed after the
/// current one — C0-3/4 rewrote US 2026-09 at 04:06 on 10-12, after the
/// 10-10 evening's October; and in the first days of a month
/// `us_daily_backfill` writes last month's partition in the same morning run
/// as this month's — used to reach the weekly roll-up after the newer days,
/// which refused them (`RevisionWindowClosed` → `PARTIAL_BATCH`): `OHLCV.W1`
/// read `DEGRADED` for every candidate that requires it, all week. The pinned
/// history now delivers before its market's active feed: a first boot serves
/// the week `HEALTHY` and its ticks report no lane fault on `us-w1`, for a
/// rewrite eight hours or one minute after the current month's commit.
#[test]
fn a_month_committed_after_the_current_one_reaches_the_week_first() {
    for (case, after) in [
        ("8 h (C0-3/4, 10-12)", 8 * HOUR),
        ("1 min (a month's first days)", MINUTE),
    ] {
        // As the golden below: two full sessions ahead, the history ending on
        // a Monday, a Tuesday or a Friday (both latest weeks fresh at the
        // next open), and — so the boot pins two months — its last day in the
        // month of the next session, past that month's third day.
        let days = sessions_from(wall(), 40);
        let (day, next) = days
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
            .find(|(day, next)| {
                day.2 - day.1 == 23_400 * NS
                    && next.2 - next.1 == 23_400 * NS
                    && day.2 > wall() + 10 * MINUTE
                    && day.0.month() == next.0.month()
                    && day.0.day() > 3
                    && matches!(
                        day.0.weekday(),
                        chrono::Weekday::Mon | chrono::Weekday::Tue | chrono::Weekday::Fri
                    )
            })
            .expect("two full sessions ahead in one month");
        let history = History::new(next.1);
        assert_eq!(history.to(), day.0);
        let lake = Temp::new();
        let evening = history.ingested_evening();
        commit_months(&lake.0, "us-daily", &history, false, Some(evening));
        // The preceding month again, later than the current month's commit
        // and before the boot.
        let first = day.0.with_day(1).expect("the month's first day");
        let previous = first.pred_opt().expect("a day before");
        let partition = format!(
            "market=US/tf=D1/period={:04}-{:02}",
            previous.year(),
            previous.month()
        );
        let rewritten = (evening + after).min(next.1 - 45 * MINUTE);
        assert!(
            rewritten > evening,
            "{case}: the rewrite follows the current month"
        );
        recommit_month(
            &lake.0,
            "us-history-backfill",
            &history,
            &partition,
            rewritten,
        );

        let mut rig = Rig::new();
        rig.ahead_ns = next.1 - 30 * MINUTE - wall();
        let mut reports = vec![rig.boot_and_tick(&lake.0, &history)];
        let mut at = wall() + rig.ahead_ns;
        for _ in 0..200 {
            let last = reports.last().expect("a report");
            if !last.catching_up && last.inputs == 0 {
                break;
            }
            at += NS;
            reports.push(rig.tick_at(at));
        }
        let faults: Vec<_> = reports
            .iter()
            .flat_map(|report| report.lane_faults.iter())
            .filter(|note| note.route == "us-w1")
            .collect();
        assert!(
            faults.is_empty(),
            "{case}: the weekly lane refused: {faults:?}"
        );
        let held = rig.held();
        assert_eq!(
            held.truth["OHLCV.W1"].0.as_deref(),
            Some("Healthy"),
            "{case}: the week is served: {:?}",
            held.truth["OHLCV.W1"]
        );
        assert_eq!(held.daily.len(), history.days.len(), "{case}: the D1 lane");
    }
}

/// A restart after a generation restating every month of the history holds
/// what a first boot at that instant holds, and takes the daily feed from
/// its first fact; a restart before any rewrite keeps the journal's cursor.
#[test]
fn a_restart_after_the_lake_restated_the_history_holds_it() {
    let lake = Temp::new();
    // Cold-boot parity requires equivalent provider observations. Keep both
    // generations before a full session opens, when two D1 observations are
    // fresh. The late-commit case below separately tests retained journal
    // evidence against a cold boot that has only one fresh observation.
    //
    // The history ends on a Monday, a Tuesday or a Friday: then the two
    // latest weeks are both within `us-w1`'s 175,500 s of session time at the
    // next open (the older one is 5 sessions + at most 2 old), so `LAKE_D1`
    // (hysteresis 2) serves `OHLCV.W1` HEALTHY on a first boot and the weekly
    // parity below compares a served week. Ending on a Wednesday or a
    // Thursday, the older week is 8 or 9 sessions old, `W1` stays MISSING on
    // both sides and the parity held whatever the restart did to the weekly
    // route — which is how a restart that faulted it (2026-10-03, a
    // re-delivered month older than the weekly lane's correction window)
    // passed on those days and failed on the others.
    let days = sessions_from(wall(), 20);
    let (_, next) = days
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .find(|(day, next)| {
            day.2 - day.1 == 23_400 * NS
                && next.2 - next.1 == 23_400 * NS
                && day.2 > wall() + 10 * MINUTE
                && matches!(
                    day.0.weekday(),
                    chrono::Weekday::Mon | chrono::Weekday::Tue | chrono::Weekday::Fri
                )
        })
        .expect("two full sessions ahead");
    let history = History::new(next.1);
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
    rig.ahead_ns = next.1 - 30 * MINUTE - wall();
    let first = rig.boot_and_tick(&lake.0, &history);
    let first_inputs = inputs_of(&first);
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

    // A restart before any rewrite is a first boot: nothing restated, the
    // feed's month delivered again.
    let before = rig.boot_and_tick(&lake.0, &history);
    rig.assert_daily_from_first_fact();
    assert!(before.inputs > 0, "the month is delivered again");
    assert_eq!(rig.held().daily, booted.daily);

    // The lake restates every month: the same rows, and an instrument's the
    // universe does not name — as the US history backfill did.
    commit_months(
        &lake.0,
        "us-daily-backfill",
        &history,
        true,
        Some(next.1 - 15 * MINUTE),
    );
    rig.ahead_ns = next.1 - 10 * MINUTE - wall();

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
    rig.assert_daily_from_first_fact();
    let after_inputs = inputs_of(&after);
    let closes = |inputs: &[RuntimeInput]| {
        inputs
            .iter()
            .filter_map(|input| match input {
                RuntimeInput::SessionClose {
                    market,
                    session_close_ns,
                } => Some((*market, *session_close_ns)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first_closes = closes(&first_inputs);
    let after_closes = closes(&after_inputs);
    assert!(
        after_closes
            .iter()
            .all(|close| !first_closes.contains(close)),
        "restatement does not apply an already applied session close twice"
    );
    let daily = |inputs: Vec<RuntimeInput>| {
        inputs
            .into_iter()
            .filter_map(|input| match input {
                RuntimeInput::Fact { fact } if fact.route == "us-d1" => Some(fact),
                RuntimeInput::SessionClose { .. } => None,
                other => panic!("unexpected input {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    let first_daily = daily(first_inputs);
    let after_daily = daily(after_inputs);
    assert_eq!(
        after_daily.len(),
        first_daily.len(),
        "all original daily observations are re-delivered"
    );
    assert!(
        after_daily
            .iter()
            .zip(&first_daily)
            .all(|(after, first)| after.same_datum(first)),
        "re-delivered daily observations preserve source, available clock, revision, quality and values"
    );
    let restarted = rig.held();
    assert_eq!(
        restarted.daily.len(),
        history.days.len(),
        "the history is held: {restarted:?}"
    );
    assert_eq!(
        restarted.latest_daily,
        Some(history.last_close()),
        "daily facts first/restart={}/{}, all inputs={}/{}, calendar closes={}/{}",
        first_daily.len(),
        after_daily.len(),
        first.inputs,
        after.inputs,
        first_closes.len(),
        after_closes.len()
    );
    assert_eq!(restarted.breakout, Some(true));

    // Exactly what a first boot over the same lake holds at that instant.
    let mut fresh = Rig::new();
    fresh.ahead_ns = next.1 - 8 * MINUTE - wall();
    fresh.boot_and_tick(&lake.0, &history);
    let cold = fresh.held();
    // The weekly parity compares a served week, never two MISSING routes.
    assert_eq!(
        cold.truth["OHLCV.W1"].0.as_deref(),
        Some("Healthy"),
        "a first boot serves the week: {:?}",
        cold.truth["OHLCV.W1"]
    );
    assert_eq!(
        digest(&serde_json::to_vec(&restarted.daily).unwrap()),
        digest(&serde_json::to_vec(&cold.daily).unwrap()),
        "daily history parity"
    );
    assert_eq!(
        digest(&serde_json::to_vec(&restarted.weekly).unwrap()),
        digest(&serde_json::to_vec(&cold.weekly).unwrap()),
        "weekly history parity"
    );
    assert_eq!(restarted.truth, cold.truth, "common truth parity");
    assert_eq!(restarted.latest_daily, cold.latest_daily);
    assert_eq!(restarted.breakout, cold.breakout);

    // And again at a further restart over the same lake.
    rig.boot_and_tick(&lake.0, &history);
    rig.assert_daily_from_first_fact();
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
    rig.assert_daily_from_first_fact();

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
    restated_month_boundary_recovery(false, false, false);
}

/// A later commit cannot turn the stale preceding session into a clean
/// observation. Supplying that real row must not lower hysteresis or invent
/// a second success when only the latest daily observation is fresh.
#[test]
fn one_fresh_daily_observation_does_not_fake_provider_recovery() {
    restated_month_boundary_recovery(true, false, false);
}

/// A restart the same day as the first boot owns no proof of the recovery the earlier process
/// saw (runtime generation 29 keeps no journal): over a late restatement it holds what a cold
/// boot holds — one fresh observation, no recovery faked.
#[test]
fn a_restart_after_a_late_same_day_restatement_fakes_no_recovery() {
    restated_month_boundary_recovery(true, true, false);
}

/// A higher revision that lowers the quality is the one taken, whatever the restart held.
#[test]
fn a_higher_revision_quality_correction_is_taken_at_the_restart() {
    restated_month_boundary_recovery(true, true, true);
}

/// A running feed's older correction reaches computation history even though
/// serving truth keeps the latest D1. No backfill/restart supplies the correction.
#[test]
fn an_unchanged_older_daily_revision_reaches_the_running_derivation() {
    use stock_domain::quality::Quality;
    use stock_host::composition::derive::BAR_INPUT_DIGEST;
    const FULL: i64 = 23_400 * NS;
    let days = sessions_from(wall(), 40);
    let (previous, d, s) = days
        .windows(3)
        .find(|pair| {
            pair[0].0.month() == pair[1].0.month()
                && pair[1].2 - pair[1].1 == FULL
                && pair[2].2 - pair[2].1 == FULL
                && pair[2].1 > wall() + HOUR
        })
        .map(|pair| (pair[0], pair[1], pair[2]))
        .unwrap();
    let history = History::new(s.1);
    let lake = Temp::new();
    commit_months(
        &lake.0,
        "original",
        &history,
        false,
        Some(history.ingested_evening()),
    );
    let mut rig = Rig::new();
    rig.ahead_ns = s.1 - 30 * MINUTE - wall();
    rig.boot_and_tick(&lake.0, &history);
    let before = rig
        .runner()
        .truth()
        .view(MarketId::Us, INSTRUMENT, 0, rig.clock.0.unix_ns)
        .unwrap();
    let commit = s.1 - 15 * MINUTE;
    commit_changed_months(
        &lake.0,
        "corrected",
        &history,
        true,
        Some(commit),
        Some((previous.1, Quality::Healthy)),
    );
    let report = rig.tick_at(commit + DAILY_PROBE_NS + NS);
    assert!(!report.catching_up);
    assert!(
        inputs_of(&report).iter().any(|input| matches!(
            input,
            RuntimeInput::Fact { fact }
                if fact.instrument == INSTRUMENT && fact.revision == 1
                    && fact.occurred_at_ns == previous.2
                    && fact.available_at_ns == commit && fact.ingested_at_ns == commit
        )),
        "the correction is a real recorded source receipt in this tick"
    );
    let corrected = rig
        .runner()
        .bars()
        .completed(INSTRUMENT, Timeframe::D1)
        .find(|bar| bar.provenance.occurred_at_ns == previous.2)
        .unwrap();
    assert_eq!(
        corrected.provenance.revision, 1,
        "the original running store takes the older revision"
    );
    assert_eq!(corrected.provenance.available_at_ns, commit);
    let after = rig
        .runner()
        .truth()
        .view(MarketId::Us, INSTRUMENT, 0, rig.clock.0.unix_ns)
        .unwrap();
    assert_eq!(
        after.facts[&CapabilityId("OHLCV.D1".into())].occurred_at_ns,
        d.2,
        "history intake does not replace latest serving truth"
    );
    for capability in [ATR_14, BREAKOUT] {
        let id = CapabilityId(capability.into());
        let (old, new) = (&before.facts[&id], &after.facts[&id]);
        assert_eq!(new.values, old.values);
        assert_eq!(new.flags, old.flags);
        assert_eq!(new.quality, old.quality);
        assert_eq!(new.occurred_at_ns, old.occurred_at_ns);
        assert_eq!(new.available_at_ns, commit);
        assert_eq!(new.revision, old.revision + 1);
        assert_ne!(new.codes[BAR_INPUT_DIGEST], old.codes[BAR_INPUT_DIGEST]);
    }
    rig.tick_at(commit + 2 * DAILY_PROBE_NS + 2 * NS);
    let again = rig
        .runner()
        .truth()
        .view(MarketId::Us, INSTRUMENT, 0, rig.clock.0.unix_ns)
        .unwrap();
    for capability in [ATR_14, BREAKOUT] {
        let id = CapabilityId(capability.into());
        assert_eq!(
            again.facts[&id], after.facts[&id],
            "another tick does not manufacture another revision"
        );
    }
}

fn restated_month_boundary_recovery(
    late_commit: bool,
    first_boot_same_day: bool,
    degraded_revision: bool,
) {
    const FULL: i64 = 23_400 * NS;
    // The first pair of full sessions `(D, S)` whose `D` ends after now:
    // every instant of the run is ahead of the wall clock.
    let days = sessions_from(wall(), 80);
    let (d, s) = days
        .windows(3)
        .find(|pair| {
            pair[0].0.month() != pair[1].0.month()
                && pair[1].2 - pair[1].1 == FULL
                && pair[2].2 - pair[2].1 == FULL
                && pair[1].2 > wall() + 10 * MINUTE
        })
        .map(|pair| (pair[1], pair[2]))
        .expect("the first full session of a new month and its successor ahead");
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
    let first_boot = if first_boot_same_day {
        s.1 - 30 * MINUTE
    } else {
        history.ingested_evening() + 10 * MINUTE
    };
    rig.ahead_ns = first_boot - wall();
    rig.boot_and_tick(&lake.0, &history);
    assert_eq!(
        rig.held().latest_daily,
        Some(d.2),
        "the initial provider observations prove recovery"
    );

    // The normal restatement proves two fresh observations before S opens.
    // A late restatement has only one fresh observation and remains missing.
    let commit = if late_commit {
        s.1 + 4 * HOUR
    } else {
        s.1 - HOUR
    };
    commit_changed_months(
        &lake.0,
        "us-daily-backfill",
        &history,
        true,
        Some(commit),
        degraded_revision.then(|| {
            (
                history.days.last().unwrap().1,
                stock_domain::quality::Quality::Degraded,
            )
        }),
    );

    if late_commit && !first_boot_same_day {
        // A fresh state directory: the restart below is a cold boot.
        rig = Rig::new();
    }

    // The runner reboots four hours into S and catches the feed up, one
    // fact a tick: the tick that decides applies the month's last fact
    // (`SPY`'s bar of D) and takes `AAPL`'s view at its instant.
    let calls: Calls = Rc::default();
    rig.ahead_ns = s.1 + 4 * HOUR - wall();
    let booted = rig.reboot_with(&lake.0, &history, Box::new(Recorder(Rc::clone(&calls))));
    rig.assert_daily_from_first_fact();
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
    // A late restatement leaves one fresh observation at the reboot, whatever the earlier
    // process saw: no recovery — unless its higher revision states the bar DEGRADED, a datum
    // served as such.
    let expected = (!late_commit || degraded_revision).then_some(d.2);
    assert_eq!(
        decided,
        [expected],
        "daily readiness reflects the two real observations, never a fabricated recovery"
    );
    let previous_close = history.days[history.days.len() - 2].2;
    let observations: Vec<_> = rig
        .applied
        .clone()
        .into_iter()
        .filter_map(|input| match input {
            RuntimeInput::Fact { fact }
                if fact.instrument == INSTRUMENT && fact.ingested_at_ns == commit =>
            {
                Some(fact)
            }
            _ => None,
        })
        .collect();
    assert!(
        observations
            .iter()
            .any(|fact| fact.occurred_at_ns == previous_close),
        "the prior month's last session was actually taken with its commit clock"
    );
    assert!(
        observations.iter().any(|fact| fact.occurred_at_ns == d.2),
        "the current month's last session was actually taken with its commit clock"
    );
    assert!(
        observations
            .windows(2)
            .all(|pair| (pair[0].occurred_at_ns, pair[0].revision)
                < (pair[1].occurred_at_ns, pair[1].revision)),
        "tied commits deliver older sessions and their stored revisions before newer ones"
    );
    let held = rig.held();
    let quality = if degraded_revision {
        "Degraded"
    } else if late_commit {
        "Missing"
    } else {
        "Healthy"
    };
    assert_eq!(held.truth["OHLCV.D1"].0.as_deref(), Some(quality));
    assert_eq!(held.latest_daily, expected);
    if degraded_revision {
        let corrected = observations
            .iter()
            .filter(|fact| fact.occurred_at_ns == d.2)
            .max_by_key(|fact| fact.revision)
            .unwrap();
        assert_eq!(corrected.revision, 1);
        assert_eq!(corrected.quality, stock_domain::quality::Quality::Degraded);
        assert_eq!(
            held.truth[BREAKOUT].0.as_deref(),
            Some("Degraded"),
            "derived quality follows the current corrected history"
        );
    }
    assert_eq!(
        held.breakout,
        Some(true),
        "a restated history becoming knowable refreshes canonical derived inputs"
    );

    // Not for one tick: an hour later common truth still serves it.
    rig.tick_with(at + HOUR, BUDGET);
    let later = rig.held();
    assert_eq!(later.truth["OHLCV.D1"].0.as_deref(), Some(quality));
    assert_eq!(later.latest_daily, expected);
}

/// A daily row the running feed's next generation holds and the conversion
/// refuses — a correction of an older session at price scale 6, finer than
/// the US scale and the lake's finest — is that instrument's session, not the
/// feed's (`lake_daily.rs`, "A refused row"): the probe reopens the
/// generation, says the row (`DAILY_ROW_REFUSED`, the instrument, the session
/// and why), and the store reads that instrument's `D1` only after the
/// session — a window reaching it is refused with the session, never read
/// with the session missing — while the universe's other instrument of the
/// same partition reads every bar.
#[test]
fn a_refused_row_of_the_running_feed_is_said_and_contained_to_its_instrument() {
    use stock_host::composition::BarsUnavailable;
    const FULL: i64 = 23_400 * NS;
    let days = sessions_from(wall(), 40);
    let (previous, d, s) = days
        .windows(3)
        .find(|pair| {
            pair[0].0.month() == pair[1].0.month()
                && pair[1].2 - pair[1].1 == FULL
                && pair[2].2 - pair[2].1 == FULL
                && pair[2].1 > wall() + HOUR
        })
        .map(|pair| (pair[0], pair[1], pair[2]))
        .unwrap();
    let history = History::new(s.1);
    let lake = Temp::new();
    commit_months(
        &lake.0,
        "original",
        &history,
        false,
        Some(history.ingested_evening()),
    );
    let mut rig = Rig::new();
    rig.ahead_ns = s.1 - 30 * MINUTE - wall();
    rig.boot_and_tick(&lake.0, &history);
    let held = rig.runner().bars().completed_len(INSTRUMENT, Timeframe::D1);
    assert!(held > 2);
    let other = rig.runner().bars().completed_len(LAST, Timeframe::D1);

    let commit = s.1 - 15 * MINUTE;
    commit_edited_months(&lake.0, "refused", &history, false, Some(commit), &|row| {
        if row.instrument_id == INSTRUMENT && row.ts_ns == previous.1 {
            row.revision = 1;
            row.price_scale = 6;
            row.pit_available_at_ns = commit;
        }
    });
    let report = rig.tick_reporting(commit + DAILY_PROBE_NS + NS);
    let said: Vec<&String> = report
        .refusals
        .iter()
        .filter(|refusal| refusal.contains("DAILY_ROW_REFUSED"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", report.refusals);
    assert!(
        said[0].starts_with(&format!(
            "daily_feed: DAILY_ROW_REFUSED: {FEED}: 1 D1 row(s)"
        )) && said[0].contains(&format!("{INSTRUMENT} {}", previous.0))
            && said[0].contains("finer than the US price scale 4"),
        "{said:?}"
    );
    let bars = rig.runner().bars();
    assert_eq!(
        bars.refused_sessions(INSTRUMENT)
            .map(|(session, _)| session)
            .collect::<Vec<_>>(),
        [previous.0]
    );
    // Only the session after it: `D`.
    let read: Vec<i64> = bars
        .completed(INSTRUMENT, Timeframe::D1)
        .map(|bar| bar.provenance.occurred_at_ns)
        .collect();
    assert_eq!(read, [d.2]);
    match bars.bars(INSTRUMENT, Timeframe::D1, 2) {
        Err(BarsUnavailable::Refused {
            session,
            have,
            need,
            ..
        }) => assert_eq!((session, have, need), (previous.0, 1, 2)),
        other => panic!("{other:?}"),
    }
    assert_eq!(bars.completed_len(LAST, Timeframe::D1), other);
    assert!(bars.bars(LAST, Timeframe::D1, other).is_ok());

    // Said once: the next probe over the same generation refuses nothing
    // (`Rig::tick_at` holds the tick to no producer refusal).
    rig.tick_at(commit + 2 * DAILY_PROBE_NS + 2 * NS);
}

/// 2026-10-27 lead (`lake_daily.rs`, "A provisional row"): KIS's US daily bar fetched mid
/// after-hours (the 07:00 / 07:15 KST passes, ET 18:00-18:15) still counts extended-session
/// prints — 648 US scenarios of 10-27 were built on such bars of 10-26 — so the ingest writes a
/// bar received before its close + 15 h `DEGRADED`. A running runner reads none of it: the
/// generation that brings it is opened and the lane, common truth and every decided view keep the
/// session before; the session enters them (its breakout included) with its final revision — the
/// 20:20 KST pass (ET 07:20), the first fetch after the rule's instant, `HEALTHY` and so the next
/// revision even with the same prices. A boot inside that window warms without it too.
#[test]
fn a_provisional_us_daily_row_reaches_no_lane_or_decision_until_its_final_revision() {
    const FULL: i64 = 23_400 * NS;
    let days = sessions_from(wall(), 40);
    let (previous, d, s) = days
        .windows(3)
        .find(|pair| {
            pair[0].0.month() == pair[1].0.month()
                && pair[1].2 - pair[1].1 == FULL
                && pair[2].2 - pair[2].1 == FULL
                && pair[1].1 > wall() + HOUR
                && pair[2].1 - pair[1].2 > 16 * HOUR
        })
        .map(|pair| (pair[0], pair[1], pair[2]))
        .expect("three full sessions ahead, a night between the last two");
    let history = History::new(s.1);
    assert_eq!(history.to(), d.0, "the history ends on D");
    let lake = Temp::new();
    // The evening of the session before D: every bar through it, final.
    commit_expanded_months(
        &lake.0,
        "us-daily-final",
        &history,
        false,
        Some(previous.2 + 30 * MINUTE),
        &|row| {
            if row.ts_ns == d.1 {
                Vec::new()
            } else {
                vec![row]
            }
        },
    );
    let calls: Calls = Rc::default();
    let mut rig = Rig::new();
    rig.ahead_ns = d.1 - 30 * MINUTE - wall();
    let mut at = rig.reboot_with(&lake.0, &history, Box::new(Recorder(Rc::clone(&calls))));
    loop {
        at += NS;
        if !rig.tick_at(at).catching_up {
            break;
        }
    }
    assert_eq!(rig.held().latest_daily, Some(previous.2));

    // 07:15 KST under EDT: D's bar 2 h 15 min after its close, mid after-hours.
    let provisional_at = d.2 + 2 * HOUR + 15 * MINUTE;
    let provisional = move |mut row: BarRow| {
        if row.ts_ns == d.1 {
            row.quality = "DEGRADED".into();
            row.pit_available_at_ns = provisional_at;
        }
        row
    };
    commit_expanded_months(
        &lake.0,
        "us-daily",
        &history,
        false,
        Some(provisional_at + 5 * MINUTE),
        &|row| vec![provisional(row)],
    );
    let mut at = provisional_at + 5 * MINUTE + DAILY_PROBE_NS + NS;
    for _ in 0..4 {
        rig.tick_at(at);
        at += NS;
    }
    let lane = |rig: &Rig| -> Vec<(i64, u32, i64)> {
        rig.runner()
            .bars()
            .completed(INSTRUMENT, Timeframe::D1)
            .map(|bar| {
                (
                    bar.provenance.occurred_at_ns,
                    bar.provenance.revision,
                    bar.provenance.available_at_ns,
                )
            })
            .collect()
    };
    let before = lane(&rig);
    assert_eq!(before.len(), history.days.len() - 1, "D is not in the lane");
    assert_eq!(before.last().map(|bar| bar.0), Some(previous.2));
    let held = rig.held();
    assert_eq!(
        held.latest_daily,
        Some(previous.2),
        "D's provisional bar is no fact"
    );
    assert_ne!(held.breakout, Some(true), "D's breakout is not read off it");
    let decided = |calls: &Calls| -> Vec<Option<i64>> {
        calls
            .borrow()
            .iter()
            .flatten()
            .filter(|(instrument, _)| instrument == INSTRUMENT)
            .map(|(_, daily)| *daily)
            .collect()
    };
    let first = decided(&calls);
    assert!(!first.is_empty(), "{INSTRUMENT} is decided");
    assert!(
        !first.contains(&Some(d.2)),
        "no decision read D's provisional bar: {first:?}"
    );
    // A boot inside the window warms the history without it as well.
    let mut warm = BarStore::from_capabilities(&builtin())
        .with_calendar(boot_inputs().calendar_handle(MarketId::Us))
        .expect("the boot calendar");
    let report = LakeDailyBackfill::new(
        &boot_inputs(),
        DailyHistory {
            root: lake.0.clone(),
            market: MarketId::Us,
            route: "us-d1".into(),
            provider: provider("LAKE_D1"),
            ingest: IngestClock::GenerationCommit,
            instruments: BTreeSet::from([INSTRUMENT.to_string(), LAST.to_string()]),
            from: history.from(),
            to: history.to(),
        },
    )
    .expect("the backfill")
    .backfill(&mut warm, provisional_at + 10 * MINUTE)
    .expect("warmed");
    assert_eq!(report.provisional, BTreeMap::from([(d.0, 2)]));
    assert!(report.refused.is_empty());

    // The final pass: D's rows again, revision 1, HEALTHY, received at ET 07:20 — the
    // provisional revision 0 kept beside them.
    let final_at = d.2 + 15 * HOUR + 20 * MINUTE;
    assert!(final_at + 3 * DAILY_PROBE_NS < s.1, "before S opens");
    commit_expanded_months(
        &lake.0,
        "us-daily-final",
        &history,
        false,
        Some(final_at + MINUTE),
        &|row| {
            if row.ts_ns != d.1 {
                return vec![row];
            }
            let mut last = row.clone();
            last.revision = 1;
            last.pit_available_at_ns = final_at;
            vec![provisional(row), last]
        },
    );
    let mut at = final_at + MINUTE + DAILY_PROBE_NS + NS;
    for _ in 0..4 {
        rig.tick_at(at);
        at += NS;
    }
    let after = lane(&rig);
    assert_eq!(after.len(), history.days.len(), "D entered the lane");
    assert_eq!(
        after.last(),
        Some(&(d.2, 1, final_at)),
        "at its final revision"
    );
    let held = rig.held();
    assert_eq!(held.latest_daily, Some(d.2));
    assert_eq!(held.breakout, Some(true), "D's breakout, off its final bar");
    assert!(
        decided(&calls).contains(&Some(d.2)),
        "a decision reads D's final bar: {:?}",
        decided(&calls)
    );
}

/// Lead 2026-10-27, the install after the US close (05:30 KST): a boot after D's close and before
/// D's provisional row, over a lake holding the session before D at its final revision (revision
/// 1, received at its close + 15 h 20 min, the provisional revision 0 beside it), serves that
/// session as the lane's latest bar at the final revision and common truth reads it — so a
/// scenario built before on its provisional statement meets the restated bar on the boot's first
/// discovery pass (`discovery/scenario.rs` "A restated basis"; the planner's side is
/// `setup_discovery.rs`), not only once D's final arrives.
#[test]
fn a_boot_after_the_close_serves_the_session_before_at_its_final_revision() {
    const FULL: i64 = 23_400 * NS;
    let days = sessions_from(wall(), 40);
    let (previous, d, s) = days
        .windows(3)
        .find(|pair| {
            pair[0].0.month() == pair[1].0.month()
                && pair[1].2 - pair[1].1 == FULL
                && pair[2].2 - pair[2].1 == FULL
                && pair[1].1 > wall() + HOUR
                && pair[2].1 - pair[1].2 > 16 * HOUR
        })
        .map(|pair| (pair[0], pair[1], pair[2]))
        .expect("three full sessions ahead, a night between the last two");
    let history = History::new(s.1);
    assert_eq!(history.to(), d.0, "the history ends on D");
    let provisional_at = previous.2 + 2 * HOUR + 15 * MINUTE;
    let final_at = previous.2 + 15 * HOUR + 20 * MINUTE;
    assert!(
        final_at < d.1,
        "the session before D is final before D opens"
    );
    let lake = Temp::new();
    commit_expanded_months(
        &lake.0,
        "us-daily-final",
        &history,
        false,
        Some(final_at + MINUTE),
        &|row| {
            if row.ts_ns == d.1 {
                return Vec::new();
            }
            if row.ts_ns != previous.1 {
                return vec![row];
            }
            let mut first = row.clone();
            first.quality = "DEGRADED".into();
            first.pit_available_at_ns = provisional_at;
            let mut last = row;
            last.revision = 1;
            last.pit_available_at_ns = final_at;
            vec![first, last]
        },
    );
    let calls: Calls = Rc::default();
    let mut rig = Rig::new();
    rig.ahead_ns = d.2 + 30 * MINUTE - wall();
    let mut at = rig.reboot_with(&lake.0, &history, Box::new(Recorder(Rc::clone(&calls))));
    loop {
        at += NS;
        if !rig.tick_at(at).catching_up {
            break;
        }
    }
    let last = rig
        .runner()
        .bars()
        .completed(INSTRUMENT, Timeframe::D1)
        .last()
        .map(|bar| {
            (
                bar.provenance.occurred_at_ns,
                bar.provenance.revision,
                bar.provenance.available_at_ns,
            )
        });
    assert_eq!(
        last,
        Some((previous.2, 1, final_at)),
        "the session before D, final"
    );
    assert_eq!(rig.held().latest_daily, Some(previous.2));
}
